//! The record of one TLC run of a model and the rules that read its declared outcome: the exit status
//! TLC gives it, whether it completes, and the property a mutation case kills.

use std::ffi::OsStr;
use std::sync::LazyLock;

use regex::Regex;

use super::{Error, device, identity, lifecycle, loss_fence, recovery, reopen};
use crate::classes;
use crate::python;
use crate::text::Text;

/// Each profile with the tiers it runs, in order.
pub const PROFILES: [(&str, &[&str]); 2] = [("pr", &["pr"]), ("scheduled", &["pr", "scheduled"])];

pub const COMPLETED: &str = "Model checking completed. No error has been found.";

/// Each setting's name with its value text, in the order a case writes them. Each declared case holds a
/// name once, and a caller that builds a case keeps each name once.
pub type Settings = Vec<(String, String)>;

/// One TLC run and the one outcome that passes it.
///
/// `base` names the configuration template file, and `module` names the root module TLC checks. `coverage`
/// names the actions a passing positive run executes. `target` is the module file that `mutation`, an
/// anchor and its replacement, edits in the case's copy. `ends` names the actions one of which takes the
/// last step of a violation case's counterexample. `liveness` checks the temporal properties once, on the
/// complete state graph, and requires `symmetry` false, since symmetry can hide a violating cycle.
/// `tier` places the case in [`PROFILES`].
///
/// `spec` names the specification the configuration selects. A nonempty `invariant` sets the
/// configuration's invariants to `TypeOK` followed by that name, or to `TypeOK` alone where the name is
/// `TypeOK`. `extra` is text appended to the configuration, and `symmetry` retains the template's
/// `SYMMETRY` statement.
///
/// Equality compares `settings` in order. This module's rules require a case that passed
/// [`Case::checked`].
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Case {
    pub name: String,
    pub base: String,
    pub module: String,
    pub target: String,
    pub coverage: Vec<String>,
    pub settings: Settings,
    pub spec: String,
    pub invariant: Option<String>,
    pub extra: String,
    pub symmetry: bool,
    pub expected: String,
    pub mutation: Option<(String, String)>,
    pub ends: Vec<String>,
    pub liveness: bool,
    pub tier: String,
}

impl Case {
    /// `new` sets `spec` to `"Spec"`, `expected` to [`COMPLETED`] and `tier` to `"pr"`; `settings`,
    /// `extra` and `ends` start empty, `invariant` and `mutation` as `None`, and `symmetry` and
    /// `liveness` as `false`.
    pub fn new(name: &str, base: &str, module: &str, target: &str, coverage: &[&str]) -> Self {
        Self {
            name: name.to_owned(),
            base: base.to_owned(),
            module: module.to_owned(),
            target: target.to_owned(),
            coverage: owned(coverage),
            settings: Settings::new(),
            spec: "Spec".to_owned(),
            invariant: None,
            extra: String::new(),
            symmetry: false,
            expected: COMPLETED.to_owned(),
            mutation: None,
            ends: Vec::new(),
            liveness: false,
            tier: "pr".to_owned(),
        }
    }

    /// `checked` returns `self` when each name in `ends` and `coverage` consists of one or more word
    /// characters of Python 3.9, and `ends` is empty for a liveness case and for a temporal outcome.
    ///
    /// # Errors
    ///
    /// `checked` returns [`Error::Refused`] for the first field (`ends`, then `coverage`) containing an
    /// invalid action name, with the field written as a tuple's `repr`; then for a nonempty `ends` on a
    /// liveness case or a temporal outcome, whose counterexample is a lasso with no last step.
    pub fn checked(self) -> Result<Self, Error> {
        for (field, names) in [("ends", &self.ends), ("coverage", &self.coverage)] {
            if !names.iter().all(|name| ACTION.is_match(name)) {
                return Err(Error::Refused(Text::from(format!(
                    "{}: {field} {} is not a tuple of action names",
                    self.name,
                    tuple_repr(names)
                ))));
            }
        }
        if !self.ends.is_empty()
            && (self.liveness
                || ["Error: Temporal property", "Error: Temporal properties"]
                    .iter()
                    .any(|prefix| self.expected.starts_with(prefix)))
        {
            return Err(Error::Refused(Text::from(format!(
                "{}: ends names a last step, and a temporal counterexample is a lasso",
                self.name
            ))));
        }
        Ok(self)
    }
}

/// Whether the runner and the judge credit `case` only behind TLC's back-to-state line
/// ([`super::ends_in_lasso`]): a temporal violation of the loss fence or the reopen model.
pub fn needs_lasso(case: &Case) -> bool {
    matches!(case.target.as_str(), loss_fence::TARGET | reopen::TARGET)
        && case.expected.starts_with("Error: Temporal property ")
}

static ACTION: LazyLock<Regex> =
    LazyLock::new(|| classes::compiled(&format!(r"\A{}+\z", *python::WORD)));

fn tuple_repr(items: &[String]) -> String {
    let written: Vec<String> = items
        .iter()
        .map(|item| Text::from(item.as_str()).repr())
        .collect();
    match written.as_slice() {
        [one] => format!("({one},)"),
        _ => format!("({})", written.join(", ")),
    }
}

pub(super) fn owned(items: &[&str]) -> Vec<String> {
    items.iter().map(|&item| item.to_owned()).collect()
}

pub(super) fn pairs(items: &[(&str, &str)]) -> Settings {
    with(&Settings::new(), items)
}

/// A name `base` holds keeps its place and takes the value of `more`; a new name goes last.
pub(super) fn with(base: &[(String, String)], more: &[(&str, &str)]) -> Settings {
    let mut settings = base.to_vec();
    for &(name, value) in more {
        match settings.iter_mut().find(|(held, _)| held == name) {
            Some((_, held)) => value.clone_into(held),
            None => settings.push((name.to_owned(), value.to_owned())),
        }
    }
    settings
}

pub(super) fn mutation(anchor: &str, replacement: &str) -> Option<(String, String)> {
    Some((anchor.to_owned(), replacement.to_owned()))
}

pub fn violation(invariant: &str) -> String {
    format!("Error: Invariant {invariant} is violated.")
}

/// TLC's exit status for each outcome a case can declare: a completed check, a deadlock, a safety
/// violation (invariant or action property) and a liveness violation.
pub const EXIT_STATUS: [(&str, u8); 5] = [
    ("Model checking completed.", 0),
    ("Error: Deadlock reached.", 11),
    ("Error: Invariant", 12),
    ("Error: Action property", 13),
    ("Error: Temporal property", 13),
];

pub fn tlc_words<'a>(
    liveness: bool,
    jar: &'a OsStr,
    workers: &'a str,
    module: &'a str,
) -> Vec<&'a OsStr> {
    let check: &[&str] = if liveness {
        &["-lncheck", "final"]
    } else {
        &[]
    };
    let run = [
        "tlc2.TLC",
        "-workers",
        workers,
        "-fp",
        "0",
        "-seed",
        "1",
        "-coverage",
        "1",
    ];
    let model = ["-config", "model.cfg", module];
    ["-Xmx4g", "-XX:+UseParallelGC", "-cp"]
        .map(OsStr::new)
        .into_iter()
        .chain([jar])
        .chain(run.map(OsStr::new))
        .chain(check.iter().map(OsStr::new))
        .chain(model.map(OsStr::new))
        .collect()
}

/// The status of the first row of [`EXIT_STATUS`] whose prefix opens `expected`.
///
/// # Errors
///
/// [`Error::NoStatus`] where no prefix opens `expected`.
pub fn exit_status(expected: &str) -> Result<u8, Error> {
    EXIT_STATUS
        .iter()
        .find(|(prefix, _)| expected.starts_with(prefix))
        .map(|&(_, status)| status)
        .ok_or_else(|| Error::NoStatus(Text::from(expected)))
}

/// Whether the status of the case's outcome is 0, for a safety and a liveness check alike.
///
/// # Errors
///
/// `completes` returns [`Error::NoStatus`] when `case.expected` matches no prefix in [`EXIT_STATUS`].
pub fn completes(case: &Case) -> Result<bool, Error> {
    Ok(exit_status(&case.expected)? == 0)
}

/// `\A` and `\z` hold the match to the whole outcome, and the name's class is `\w` of Python 3.9.
static KILLS: LazyLock<Regex> = LazyLock::new(|| {
    classes::compiled(&format!(
        r"\AError: (?:Invariant|Action property) ({}+) is violated\.\z",
        *python::WORD
    ))
});

/// The killing property of a mutation case whose whole outcome is an invariant or action-property
/// violation, else `None`.
///
/// # Errors
///
/// [`Error::Refused`] for a mutation case whose outcome opens as such a violation and is no whole one,
/// such as a violation by the initial state.
pub fn killing(case: &Case) -> Result<Option<String>, Error> {
    if case.mutation.is_none() {
        return Ok(None);
    }
    if let Some(found) = KILLS.captures(&case.expected) {
        return Ok(Some(found[1].to_owned()));
    }
    if case.expected.starts_with("Error: Invariant ")
        || case.expected.starts_with("Error: Action property ")
    {
        return Err(Error::Refused(Text::from(format!(
            "{}: the kill rules read no violated property in the outcome {}",
            case.name,
            Text::from(case.expected.as_str()).repr()
        ))));
    }
    Ok(None)
}

/// Each case name stands once in the list, and each family keeps its declared order.
pub fn cases() -> Vec<Case> {
    let mut all = lifecycle::cases();
    all.extend(identity::cases());
    all.extend(recovery::cases());
    all.extend(device::cases());
    all.extend(device::loss_cases());
    all.extend(loss_fence::cases());
    all.extend(reopen::cases());
    all
}

#[cfg(test)]
#[path = "case_tests.rs"]
mod tests;
