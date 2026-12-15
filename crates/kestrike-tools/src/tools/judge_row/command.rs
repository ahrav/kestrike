//! The words of `judge-row` and the end of a run.

use std::ffi::OsString;
use std::path::{Path, PathBuf};

use super::NAME;
use super::decide::{CREDITED, FAILURE};
#[cfg(target_os = "linux")]
use super::steps::judged;
use crate::args::{Check, Kind, Opt, Parsed, Prefixes, Reader, any};
use crate::text::{Text, escaped};
use crate::tools::json_field::document::{Stop, finish};

/// The cargo targets of `kestrike` a row's tests build in; the first stands for a command line
/// that names none.
pub const TARGETS: [&str; 4] = ["lib", "storage_unit", "net_unit", "failover_unit"];

/// The tests a row selects: full paths, matched exactly, in one cargo target of `kestrike`.
#[derive(Debug, PartialEq, Eq)]
pub struct Selection {
    pub target: String,
    pub tests: Vec<String>,
}

impl Selection {
    /// The name by which Cargo's `Running` line gives the target's test executable.
    pub fn executable(&self) -> &str {
        match self.target.as_str() {
            "lib" => "kestrike",
            target => target,
        }
    }
}

/// An option that keeps every occurrence, so a word given twice is refused and not read as its
/// last value.
const fn each(names: &'static [&'static str], check: Check) -> Opt {
    let kind = Kind::Repeated { check };
    Opt { names, kind }
}

const OPTIONS: [Opt; 6] = [
    Opt {
        names: &["row"],
        kind: Kind::Positional,
    },
    each(&["--lane"], lane),
    each(&["--target"], target),
    each(&["--test"], test_id),
    each(&["--receipt"], any),
    Opt {
        names: &["--mutant"],
        kind: Kind::Flag,
    },
];

fn lane(word: &Text) -> Result<(), String> {
    if *word == "workspace" {
        return Ok(());
    }
    Err(format!("the judge runs no lane {}", word.repr()))
}

fn target(word: &Text) -> Result<(), String> {
    if TARGETS.iter().any(|target| *word == *target) {
        return Ok(());
    }
    Err(format!("no cargo target of a row: {}", word.repr()))
}

fn test_id(word: &Text) -> Result<(), String> {
    let letter = |letter: char| letter.is_ascii_alphanumeric() || letter == '_' || letter == ':';
    match word.to_str() {
        Some(id) if !id.is_empty() && id.chars().all(letter) => Ok(()),
        _ => Err(format!("no test id of [A-Za-z0-9_:]+: {}", word.repr())),
    }
}

/// What a command line asks for.
#[derive(Debug, PartialEq, Eq)]
pub struct Request {
    pub row: String,
    pub selection: Selection,
    pub receipt: PathBuf,
    pub mutant: bool,
}

/// `request` reads `ROW --lane workspace [--target TARGET] --test ID [--test ID]... --receipt
/// FILE [--mutant]`.
///
/// # Errors
///
/// The reason of a command line of another form: an unknown word, a lane other than
/// `workspace`, a target outside the four, a test id outside `[A-Za-z0-9_:]+` or given twice, no
/// test, and a row, lane, target or receipt given twice or, but for the target, left out.
pub fn request(args: &[OsString]) -> Result<Request, String> {
    let values = match Reader::new(NAME, "", "", Prefixes::Refuse, &OPTIONS).parse(args) {
        Parsed::Run(values) => values,
        Parsed::Help(text) | Parsed::Refused { text, .. } => {
            let line = text.trim().lines().last().unwrap_or_default();
            let opening = format!("{NAME}: error: ");
            return Err(line.strip_prefix(&opening).unwrap_or(line).to_owned());
        }
    };
    let text = |word: &OsString| word.to_string_lossy().into_owned();
    let one = |name: &str, absent: Option<&str>| match (values.all(name), absent) {
        ([word], _) => Ok(text(word)),
        ([], Some(absent)) => Ok(absent.to_owned()),
        (words, _) => Err(format!("{name} stands {} times, not once", words.len())),
    };
    let tests: Vec<String> = values.all("--test").iter().map(text).collect();
    let twice = (1..tests.len()).find(|&at| tests[..at].contains(&tests[at]));
    match (tests.is_empty(), twice) {
        (true, _) => return Err("--test stands 0 times, and a row selects a test".to_owned()),
        (_, Some(at)) => return Err(format!("--test names {} twice", tests[at])),
        _ => {}
    }
    one("--lane", None)?;
    Ok(Request {
        row: one("row", None)?,
        selection: Selection {
            target: one("--target", Some(TARGETS[0]))?,
            tests,
        },
        receipt: PathBuf::from(one("--receipt", None)?),
        mutant: values.flag("--mutant"),
    })
}

/// `judged` on a system other than Linux reads the words and refuses the run, since the copy and
/// the run of a lane need Linux.
///
/// # Errors
///
/// The reason of a command line of another form, else that the run needs Linux.
#[cfg(not(target_os = "linux"))]
pub fn judged(_top: &Path, args: &[OsString]) -> Result<(u8, String), String> {
    request(args)?;
    Err("the run of a lane needs Linux".to_owned())
}

/// `ending` is how a run that `judged` returned ends: a credited run as its line, every other
/// verdict as its exit code behind its line, and a refusal as exit 2 with its reason, on one
/// line, behind the tool's name on standard error.
pub fn ending(judged: Result<(u8, String), String>) -> Result<String, Stop> {
    match judged {
        Ok((CREDITED, line)) => Ok(line),
        Ok((exit, line)) => Err(Stop::exit(exit, "").after(line)),
        Err(reason) => Err(Stop {
            code: FAILURE,
            stdout: String::new(),
            stderr: escaped(&reason),
            named: true,
        }),
    }
}

/// `run` judges one row and exits 0 credited, 1 mismatch, 2 tool failure or drift, 3 incomplete,
/// each behind the line `<row>: <mode>: <outcome>: <detail>` on standard output and a written
/// receipt. A refusal is `judge-row: ` and its reason on standard error, exit 2 and no receipt.
pub fn run(top: &Path, args: &[OsString]) -> u8 {
    finish(NAME, || ending(judged(top, args)))
}
