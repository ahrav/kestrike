//! The words of `judge-row` and the end of a run.

use std::ffi::OsString;
use std::fs;
use std::path::{Path, PathBuf};

use super::NAME;
use super::decide::Outcome;
use super::ledger::row;
use crate::args::{Check, Kind, Opt, Parsed, Prefixes, Reader, any};
use crate::text::{Text, escaped};
use crate::tools::json_field::document::{Stop, finish};

/// The ledger a row is read from, relative to the tree's top.
const LEDGER: &str = "verification/ledger.json";

/// The cargo target of the library's unit tests, which stands for a command line that names no
/// target.
const LIBRARY: &str = "lib";

/// The cargo targets of `kestrike` a row's tests build in.
pub const TARGETS: [&str; 4] = [LIBRARY, "storage_unit", "net_unit", "failover_unit"];

/// The tests a row selects: full paths, matched exactly, in one cargo target of `kestrike`.
#[derive(Debug, PartialEq, Eq)]
pub struct Selection {
    pub target: String,
    pub tests: Vec<String>,
}

impl Selection {
    /// Whether the tests build in the library's own test target.
    pub fn library(&self) -> bool {
        self.target == LIBRARY
    }

    /// The name by which Cargo's `Running` line gives the target's test executable.
    pub fn executable(&self) -> &str {
        if self.library() {
            return "kestrike";
        }
        &self.target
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
/// test, and a row, lane, target, receipt or `--mutant` given twice or, but for the target and
/// `--mutant`, left out.
pub fn request(args: &[OsString]) -> Result<Request, String> {
    let values = match Reader::new(NAME, "", "", Prefixes::Refuse, &OPTIONS).parse(args) {
        Parsed::Run(values) => values,
        Parsed::Help(text) | Parsed::Refused { text, .. } => {
            let reason = text.trim();
            let opening = format!("{NAME}: error: ");
            return Err(reason.strip_prefix(&opening).unwrap_or(reason).to_owned());
        }
    };
    let text = |word: &OsString| word.to_string_lossy().into_owned();
    let one = |name: &str| match values.all(name) {
        [word] => Ok(word),
        words => Err(format!("{name} stands {} times, not once", words.len())),
    };
    let tests: Vec<String> = values.all("--test").iter().map(text).collect();
    let twice = (1..tests.len()).find(|&at| tests[..at].contains(&tests[at]));
    // A flag keeps no count of its occurrences, so the words themselves are counted.
    let mutants = args.iter().filter(|word| *word == "--mutant").count();
    let target = match values.all("--target") {
        [] => LIBRARY.to_owned(),
        _ => text(one("--target")?),
    };
    if tests.is_empty() {
        return Err("--test stands 0 times, and a row selects a test".to_owned());
    }
    if let Some(at) = twice {
        return Err(format!("--test names {} twice", tests[at]));
    }
    if mutants > 1 {
        return Err(format!("--mutant stands {mutants} times, not once"));
    }
    one("--lane")?;
    Ok(Request {
        row: text(one("row")?),
        selection: Selection { target, tests },
        receipt: PathBuf::from(one("--receipt")?),
        mutant: values.flag("--mutant"),
    })
}

/// `judged` reads the words and the row they name from the ledger under `top`. It starts no
/// lane, so a command line in the grammar is refused for its lane word as every other lane
/// word is.
///
/// # Errors
///
/// The reason of a refusal, which leaves no receipt: a command line of another form, a ledger
/// that cannot be read or holds no such row, and the lane word `workspace`.
pub fn judged(top: &Path, args: &[OsString]) -> Result<(Outcome, String), String> {
    let request = request(args)?;
    let ledger = fs::read_to_string(top.join(LEDGER))
        .map_err(|error| format!("{LEDGER} cannot be read: {error}"))?;
    row(&ledger, &request.row)?;
    Err("the judge runs no lane 'workspace'".to_owned())
}

/// `ending` is how a run that `judged` returned ends: a credited run as its line, every other
/// verdict as its exit code behind its line, and a refusal as exit 2 with its reason, on one
/// line, behind the tool's name on standard error.
pub fn ending(judged: Result<(Outcome, String), String>) -> Result<String, Stop> {
    match judged {
        Ok((Outcome::Credited, line)) => Ok(line),
        Ok((outcome, line)) => Err(Stop::exit(outcome.exit(), "").after(line)),
        Err(reason) => Err(Stop {
            code: Outcome::Failure.exit(),
            stdout: String::new(),
            stderr: escaped(&reason),
            named: true,
        }),
    }
}

/// `run` ends as [`ending`] ends [`judged`]: `judge-row: ` and the refusal's reason on standard
/// error, exit 2 and no receipt.
pub fn run(top: &Path, args: &[OsString]) -> u8 {
    finish(NAME, || ending(judged(top, args)))
}
