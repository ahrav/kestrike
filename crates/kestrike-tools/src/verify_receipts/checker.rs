//! A checker lane's judge derives the lane's report and receipt from the lane's evidence
//! directory. [`derive_checker_receipt`] starts the judge's tool with the command `derive` and
//! returns the receipt the tool prints, with the answer whether the lane's `report.json` holds
//! the report the tool prints.

use std::ffi::{OsStr, OsString};
use std::path::Path;

use super::evidence::named;
use super::register::strict_json;
use super::shared::{Crash, read_json, same_json};
use super::starts::{Limit, Starts, Variable};
use crate::json::Value;
use crate::judge_quint::{CI_RUN, HOST_RUN};
use crate::text::text;

/// The tag comparison lanes, one for each architecture. Both share one declaration and one judge.
pub const TAG_COMPARE: [&str; 2] = ["tag-compare-x86-64", "tag-compare-aarch64"];

/// The checker jobs whose records and receipts name a profile as their module.
pub const PROFILED: [&str; 3] = ["genmc", "kani", "tlc"];

const QUINT: &str = "quint";

/// A checker job, the path of its declaration below the top level, and the tool that judges it.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct Checker {
    job: &'static str,
    declaration: &'static str,
    tool: &'static str,
}

const fn checker(job: &'static str, declaration: &'static str, tool: &'static str) -> Checker {
    Checker {
        job,
        declaration,
        tool,
    }
}

const TAG_DECLARATION: &str = "verification/tag-compare/expected.json";
const TAG_TOOL: &str = "scan-tag-compare";

pub const CHECKERS: [Checker; 8] = [
    checker("rc11", "verification/rc11/expected.json", "judge-rc11"),
    checker("genmc", "verification/genmc/expected.json", "judge-genmc"),
    checker("verus", "verification/verus/expected.json", "judge-verus"),
    checker("kani", "verification/kani/expected.json", "judge-kani"),
    checker("tlc", "verification/tlc/expected.json", "judge-tlc"),
    checker(QUINT, "verification/quint/expected.json", "judge-quint"),
    checker(TAG_COMPARE[0], TAG_DECLARATION, TAG_TOOL),
    checker(TAG_COMPARE[1], TAG_DECLARATION, TAG_TOOL),
];

impl Checker {
    pub fn of(job: &str) -> Option<&'static Self> {
        CHECKERS.iter().find(|checker| checker.job == job)
    }

    pub fn job(&self) -> &'static str {
        self.job
    }

    pub fn declaration(&self) -> &'static str {
        self.declaration
    }

    pub fn tool(&self) -> &'static str {
        self.tool
    }

    pub fn profiled(&self) -> bool {
        PROFILED.contains(&self.job)
    }
}

/// The workflow run and attempt whose shard runs a Quint join judges.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Run {
    id: OsString,
    attempt: OsString,
}

impl Run {
    pub fn new(id: &OsStr, attempt: &OsStr) -> Self {
        Self {
            id: id.to_owned(),
            attempt: attempt.to_owned(),
        }
    }

    /// `variables` names this run in the judge's environment as a workflow run: the run's id and
    /// attempt in the two variables of [`CI_RUN`], and [`HOST_RUN`] removed, since a judge
    /// refuses an environment that names a run of each kind.
    pub(super) fn variables(&self) -> [Variable<'_>; 3] {
        [
            (CI_RUN[0], Some(&self.id)),
            (CI_RUN[1], Some(&self.attempt)),
            (HOST_RUN, None),
        ]
    }
}

/// The receipt a judge derives from a lane's evidence, and whether the lane's `report.json` is
/// the report of that judgment by [`same_json`].
#[derive(Clone, Debug, PartialEq)]
pub struct Derived {
    receipt: Value,
    reported: bool,
}

impl Derived {
    pub fn receipt(&self) -> &Value {
        &self.receipt
    }

    pub fn into_receipt(self) -> Value {
        self.receipt
    }

    pub fn reported(&self) -> bool {
        self.reported
    }
}

fn option(name: &str, value: &OsStr) -> OsString {
    let mut word = OsString::from(name);
    word.push("=");
    word.push(value);
    word
}

/// `pair` reads the output of a judge's `derive` as UTF-8 and as strict JSON: one object whose
/// only members are `receipt` and `report`, in either order.
fn pair(printed: &[u8]) -> Result<(Value, Value), String> {
    let text = str::from_utf8(printed).map_err(|error| error.to_string())?;
    let Value::Object(members) = strict_json(text)? else {
        return Err("it holds no JSON object".to_owned());
    };
    let (mut receipt, mut report) = (None, None);
    for (name, member) in members.into_members() {
        match name.to_str() {
            Some("receipt") => receipt = Some(member),
            Some("report") => report = Some(member),
            _ => return Err(format!("it holds the member {}", name.repr())),
        }
    }
    receipt
        .zip(report)
        .ok_or_else(|| "it lacks a receipt or a report".to_owned())
}

/// `derive_checker_receipt` starts `<tool> derive --evidence=<evidence>` under `limit`, with
/// `--revision=<revision>` for a given revision and `--profile=<module>` for a given module of a
/// job in [`PROFILED`], and then reads `report.json` of `evidence` once. A Quint judge started
/// with a `run` judges the shard runs of that run through its environment, as
/// [`Run::variables`] sets it; with no `run`, and for every other job, the judge has this
/// process's environment.
///
/// # Errors
///
/// `derive_checker_receipt` returns the crashes of [`Starts::output`], so a judge that exits
/// with another code than 0, writes to standard error, runs past `limit` or prints more than its
/// bytes derives no receipt. It returns the crash `<tool> derive printed no report and receipt:
/// <reason>` for an output that is no UTF-8, no strict JSON, no object, or an object with a
/// member other than the two or without one of them, and the crash of [`read_json`] for the
/// lane's `report.json`.
pub fn derive_checker_receipt(
    starts: &Starts,
    limit: Limit,
    checker: &Checker,
    module: Option<&OsStr>,
    evidence: &Path,
    revision: Option<&OsStr>,
    run: Option<&Run>,
) -> Result<Derived, Crash> {
    let mut words = vec![
        OsString::from("derive"),
        option("--evidence", evidence.as_os_str()),
    ];
    words.extend(revision.map(|revision| option("--revision", revision)));
    let profile = module.filter(|_| checker.profiled());
    words.extend(profile.map(|module| option("--profile", module)));
    let variables = run.filter(|_| checker.job == QUINT).map(Run::variables);
    let environment = variables.as_ref().map_or(&[][..], |set| &set[..]);
    let printed = starts.output(checker.tool, &words, limit, environment)?;
    let (receipt, report) = pair(&printed).map_err(|reason| {
        Crash::new(text!(
            *checker.tool,
            " derive printed no report and receipt: ",
            *reason.as_str()
        ))
    })?;
    let saved = read_json(&named(evidence, "report.json"))?;
    Ok(Derived {
        receipt,
        reported: same_json(&report, &saved),
    })
}
