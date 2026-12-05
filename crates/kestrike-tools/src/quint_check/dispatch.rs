//! [`FAMILIES`] holds one line for each registered family, in ascending order of name. A family of
//! [`SCRIPT_FAMILIES`] without a registry entry receives a refusal that names the family; any other name
//! but `session` is an unknown family.

use std::ffi::{OsStr, OsString};
use std::path::Path;
use std::sync::LazyLock;

use regex::Regex;

use super::{Case, Command, Error, Pairs, merged, read_text, refused, repr_list, session};
use crate::python::WORD;

/// The values a family's argv takes beside its case: the Quint program, the case's evidence directory,
/// the port of the Apalache server a `tlc` case translates through, and the witness names of the family's
/// model.
pub struct Call<'a> {
    pub quint: &'a OsStr,
    pub directory: &'a Path,
    pub port: Option<u16>,
    pub witnesses: &'a [String],
}

/// [`Loaded::load`] reads witness names from `model` for the family's `cases`; `binds_traces` marks a
/// family whose replay binds committed traces.
pub struct Family {
    pub name: &'static str,
    pub constants: &'static [(&'static str, &'static str)],
    pub model: Option<&'static str>,
    pub binds_traces: bool,
    pub cases: fn(&[String]) -> Result<Vec<Case>, Error>,
    pub inputs: fn(&Case, &Path) -> Result<Pairs, Error>,
    pub command: fn(&Case, &Call<'_>) -> Result<Vec<OsString>, Error>,
}

pub static FAMILIES: &[Family] = &[Family {
    name: "session",
    constants: &session::CONSTANTS,
    model: Some("session.qnt"),
    binds_traces: false,
    cases: session::cases,
    inputs: session::inputs,
    command: session::command,
}];

/// The families the runner declares beside `session`, in ascending order.
pub static SCRIPT_FAMILIES: LazyLock<Vec<&str>> = LazyLock::new(|| {
    let mut families: Vec<&str> = ORDER
        .iter()
        .flat_map(|(_, families)| families.iter().copied())
        .collect();
    families.sort_unstable();
    families
});

/// After the `session` cases, the runner visits modules in array order. Each entry pairs a module with the
/// families its cases hold.
pub const ORDER: [(&str, &[&str]); 41] = [
    ("detect_route", &["detect", "route"]),
    ("tenure", &["tenure"]),
    ("prefix", &["prefix"]),
    ("coverage", &["coverage"]),
    ("capture", &["capture"]),
    ("preserve", &["preserve"]),
    ("suffix", &["suffix"]),
    ("fill", &["fill"]),
    ("watchdog", &["watchdog"]),
    ("put", &["put"]),
    ("identity", &["identity"]),
    ("board", &["board"]),
    ("read", &["read"]),
    ("burst", &["burst"]),
    ("escrow", &["escrow"]),
    ("mempool", &["mempool"]),
    ("custody", &["custody"]),
    ("settle", &["settle"]),
    ("episode", &["episode"]),
    ("claims", &["claims"]),
    ("pool", &["pool"]),
    ("gate", &["gate"]),
    ("grace", &["grace"]),
    ("window", &["window"]),
    ("visit", &["visit"]),
    ("reclaim", &["reclaim"]),
    ("extent", &["extent"]),
    ("watermark", &["watermark"]),
    ("loss", &["loss"]),
    ("lookup", &["lookup"]),
    ("allowance", &["allowance"]),
    ("report", &["report"]),
    ("creation", &["creation"]),
    ("standbys", &["standbys"]),
    ("parked", &["parked"]),
    ("register", &["register"]),
    ("marklog", &["marklog"]),
    ("saturation", &["saturation"]),
    ("keyops", &["keyops"]),
    ("join", &["join"]),
    ("binder", &["binder"]),
];

/// `line` returns the `FAMILIES` entry matching `family`. When `name` is `Some`, `line` prefixes the
/// refusal message with `"{name}: "`.
///
/// # Errors
///
/// `line` returns [`Error::Refused`] when `FAMILIES` has no entry for `family`.
pub fn line(name: Option<&str>, family: &str) -> Result<&'static Family, Error> {
    if let Some(line) = FAMILIES.iter().find(|line| line.name == family) {
        return Ok(line);
    }
    let lead = name.map_or_else(String::new, |name| format!("{name}: "));
    Err(refused(if SCRIPT_FAMILIES.contains(&family) {
        format!("{lead}the {family} family has no line in the library's dispatch")
    } else {
        format!("{lead}unknown family {family}")
    }))
}

/// # Errors
///
/// `family_checks` returns [`Error::Refused`] when `FAMILIES` has no entry for `case.family`.
pub fn family_checks(case: &Case) -> Result<&'static Family, Error> {
    line(Some(&case.name), &case.family)
}

/// # Errors
///
/// `constants` returns [`Error::Refused`] when `FAMILIES` has no entry for `case.family`.
pub fn constants(case: &Case) -> Result<Pairs, Error> {
    Ok(merged(family_checks(case)?.constants, &case.settings))
}

/// `inputs` gives the texts a case checks by name.
///
/// # Errors
///
/// `inputs` returns [`Error::Refused`] for a family without a line, a setting that names no constant of the
/// family, a setting on a typecheck or a replay, and a replay of a family whose replay binds committed
/// traces, in that order, and then the errors of the family's `inputs`.
pub fn inputs(case: &Case, source: &Path) -> Result<Pairs, Error> {
    inputs_of(family_checks(case)?, case, source)
}

/// # Errors
///
/// `inputs_of` returns [`Error::Refused`] for unknown setting names, settings on `Typecheck` or `Replay`,
/// or `Replay` when `family.binds_traces` is true, in that order. It then propagates errors from
/// `family.inputs`.
pub fn inputs_of(family: &Family, case: &Case, source: &Path) -> Result<Pairs, Error> {
    let mut unknown: Vec<&str> = case
        .settings
        .iter()
        .map(|(name, _)| name.as_str())
        .filter(|name| !family.constants.iter().any(|(known, _)| known == name))
        .collect();
    if !unknown.is_empty() {
        unknown.sort_unstable();
        return Err(refused(format!(
            "{}: settings {} name no {} constant",
            case.name,
            repr_list(unknown),
            case.family
        )));
    }
    let command = case.command;
    if !case.settings.is_empty() && matches!(command, Command::Typecheck | Command::Replay) {
        return Err(refused(format!(
            "{}: a {} applies no settings",
            case.name,
            command.as_str()
        )));
    }
    if command == Command::Replay && family.binds_traces {
        return Err(refused(format!(
            "{}: a {} replay binds committed traces, and the library binds none",
            case.name, case.family
        )));
    }
    (family.inputs)(case, source)
}

/// # Errors
///
/// `command` returns [`Error::Refused`] for a family without a line, the errors of the family's `command`
/// and the refusals of [`check_argv`].
pub fn command(case: &Case, call: &Call<'_>) -> Result<Vec<OsString>, Error> {
    let argv = (family_checks(case)?.command)(case, call)?;
    check_argv(case, &argv)?;
    Ok(argv)
}

/// For `tlc` cases, `check_argv` uses the word after the first `--step`. A missing or trailing `--step`
/// yields `None`.
///
/// # Errors
///
/// `check_argv` returns [`Error::Refused`] for a `tlc` case whose step is set and is not that word, and
/// for a `tlc` case whose recipe is set when that word is not `recipe`.
pub fn check_argv(case: &Case, argv: &[OsString]) -> Result<(), Error> {
    if case.command != Command::Tlc {
        return Ok(());
    }
    let at = argv
        .iter()
        .position(|word| word == "--step")
        .map_or(argv.len(), |at| at + 1);
    let word = argv.get(at).map(OsString::as_os_str);
    if let Some(step) = case.step()
        && word != Some(OsStr::new(step))
    {
        return Err(refused(format!(
            "{}: the {} command drops the case's step {step}",
            case.name, case.family
        )));
    }
    if !case.recipe.is_empty() && word != Some(OsStr::new("recipe")) {
        return Err(refused(format!(
            "{}: the {} command drops the case's recipe",
            case.name, case.family
        )));
    }
    Ok(())
}

static WITNESS: LazyLock<Regex> = LazyLock::new(|| {
    Regex::new(&format!(r"(?m)^  val (witness{}+) =", *WORD)).expect("the pattern compiles")
});

/// `witnesses` returns names matching `witness` followed by one or more `WORD` characters in declarations
/// beginning with `val <name> =`, indented by two spaces, in file order.
pub fn witnesses(model: &str) -> Vec<String> {
    WITNESS
        .captures_iter(model)
        .filter_map(|found| found.get(1).map(|name| name.as_str().to_owned()))
        .collect()
}

/// `Loaded` holds the witness names of each registered family whose line names a model.
pub struct Loaded {
    witnesses: Vec<(&'static str, Vec<String>)>,
}

impl Loaded {
    /// `load` reads every model named in [`FAMILIES`] before returning `Loaded`.
    ///
    /// # Errors
    ///
    /// `load` returns the [`Error::Read`] of the first model that cannot be read as text.
    pub fn load(source: &Path) -> Result<Self, Error> {
        let mut witnesses = Vec::new();
        for line in FAMILIES {
            if let Some(model) = line.model {
                witnesses.push((line.name, self::witnesses(&read_text(&source.join(model))?)));
            }
        }
        Ok(Self { witnesses })
    }

    /// `witnesses_of` returns an empty slice when the family's `model` is `None`.
    pub fn witnesses_of(&self, family: &str) -> &[String] {
        self.witnesses
            .iter()
            .find(|(name, _)| *name == family)
            .map_or(&[], |(_, witnesses)| witnesses.as_slice())
    }

    /// `cases` collects the `session` cases first, then collects cases for each module in [`ORDER`] from the
    /// line of its first registered family.
    ///
    /// # Errors
    ///
    /// `cases` returns the first error of a family's `cases`.
    pub fn cases(&self) -> Result<Vec<Case>, Error> {
        let modules =
            std::iter::once(&["session"][..]).chain(ORDER.iter().map(|&(_, families)| families));
        let mut cases = Vec::new();
        for families in modules {
            if let Some(line) = FAMILIES.iter().find(|line| families.contains(&line.name)) {
                cases.extend((line.cases)(self.witnesses_of(line.name))?);
            }
        }
        Ok(cases)
    }

    /// # Errors
    ///
    /// `cases_of` returns the refusal of [`line`] and the errors of [`Loaded::cases`].
    pub fn cases_of(&self, family: &str) -> Result<Vec<Case>, Error> {
        line(None, family)?;
        let mut cases = self.cases()?;
        cases.retain(|case| case.family == family);
        Ok(cases)
    }

    /// # Errors
    ///
    /// `command` propagates errors from the family's command builder and from `check_argv`.
    pub fn command(
        &self,
        case: &Case,
        quint: &OsStr,
        directory: &Path,
        port: Option<u16>,
    ) -> Result<Vec<OsString>, Error> {
        let call = Call {
            quint,
            directory,
            port,
            witnesses: self.witnesses_of(&case.family),
        };
        command(case, &call)
    }
}
