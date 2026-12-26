//! The rc11 judgment checks each declared test's recorded command, exit status and herd7 output
//! against its declaration, after the relation rules and the identity check pass.
//!
//! The judgment credits a test only for one completed result with exit status 0, exactly one
//! `Test NAME <header>` line, one each of the `States`, verdict, `Witnesses`, witness count,
//! `Condition`, `Observation` and `Hash=` lines, the declared header, condition and outcome, and
//! counts that witness that outcome.

use std::collections::{BTreeMap, BTreeSet};
use std::fmt;
use std::io;
use std::os::unix::ffi::{OsStrExt, OsStringExt};
use std::path::Path;
use std::sync::LazyLock;

use regex::Regex;

use super::Set;
use super::identity::{check_identity, litmus_digests};
use super::reads::{Reads, exists, is_linked, listing};
use super::relation::relation_defects;
use crate::genmc::refusal::{
    Code, Error, INTERRUPTED, Refusal, lines, member, openable, parse_json, single, strings, texts,
};
use crate::json::{Integer, Object, Value};
use crate::paths::{join, parts, pure_os, resolve};
use crate::python::{DIGIT, WORD, ascii_digits, decimal, equal, int, repr};
use crate::text::{Text, newlines};

/// A credited test's outcome and the witness and state counts herd7 printed for it.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Judged {
    pub outcome: String,
    pub positive: Integer,
    pub negative: Integer,
    pub states: Integer,
}

impl Judged {
    pub fn value(&self) -> Value {
        let mut result = Object::new();
        result.insert("outcome", Value::String(self.outcome.as_str().into()));
        result.insert("positive", Value::Integer(self.positive.clone()));
        result.insert("negative", Value::Integer(self.negative.clone()));
        result.insert("states", Value::Integer(self.states.clone()));
        Value::Object(result)
    }
}

#[derive(Debug)]
pub enum Failure {
    /// A rule's refusal, with its code, reason and completion.
    Refused(Refusal),
    /// Evidence or a declaration of another shape than the rules read; the text names the fault.
    Malformed(String),
    /// A failed lookup, open or read, which ends a command with no report.
    Os(io::Error),
    /// A recorded path whose resolution meets a link loop, which ends a command with exit 1.
    Crash(String),
}

impl fmt::Display for Failure {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self {
            Self::Refused(refusal) => refusal.fmt(f),
            Self::Malformed(text) | Self::Crash(text) => f.write_str(text),
            Self::Os(error) => error.fmt(f),
        }
    }
}

impl From<Refusal> for Failure {
    fn from(refusal: Refusal) -> Self {
        Self::Refused(refusal)
    }
}

impl From<Error> for Failure {
    fn from(error: Error) -> Self {
        let class = |class: &str, text: &str| format!("{class}({})", Text::from(text).repr());
        match error {
            Error::Refusal(refusal) => Self::Refused(refusal),
            Error::Os(error) => Self::Os(error),
            Error::Key(key) => Self::Malformed(format!("KeyError({key})")),
            Error::Type(text) => Self::Malformed(class("TypeError", &text)),
            Error::Value(text) => Self::Malformed(class("ValueError", &text)),
            Error::Runtime(text) => Self::Malformed(class("RecursionError", &text)),
            Error::Index(text) => Self::Malformed(class("IndexError", &text)),
            Error::Loop(text) => Self::Crash(text),
        }
    }
}

fn tool_failure(reason: String) -> Failure {
    Failure::Refused(Refusal::new(Code::ToolFailure, reason))
}

fn refused(code: Code, reason: String) -> Failure {
    Failure::Refused(Refusal::new(code, reason))
}

static ONE_WORD: LazyLock<Regex> = LazyLock::new(|| anchored(&format!("({}+)", *WORD)));
static STATES: LazyLock<Regex> = LazyLock::new(|| anchored(&format!("States ({}+)", *DIGIT)));
static VERDICT: LazyLock<Regex> = LazyLock::new(|| anchored("(Loop )?(Ok|No)"));
static WITNESSES: LazyLock<Regex> = LazyLock::new(|| anchored("Witnesses"));
static COUNTS: LazyLock<Regex> =
    LazyLock::new(|| anchored(&format!("Positive: ({0}+) Negative: ({0}+)", *DIGIT)));
static CONDITION: LazyLock<Regex> = LazyLock::new(|| anchored("Condition (.+)"));
static OBSERVED: LazyLock<Regex> =
    LazyLock::new(|| anchored(&format!("({}+) ({1}+) ({1}+)", *WORD, *DIGIT)));
const INVALID_LITERAL: &str = "invalid literal for int() with base 10: ";
static HASH: LazyLock<Regex> = LazyLock::new(|| anchored("Hash=[0-9a-f]+"));

fn anchored(pattern: &str) -> Regex {
    Regex::new(&format!(r"\A(?:{pattern})\z")).expect("a valid pattern")
}

/// A recorded command's graph directory and the path components ahead of the committed litmus path.
type Root = (String, Vec<String>);

/// `path_parts` is the parts Python's `PurePosixPath.parts` gives `path`: its root, where it has one,
/// then its other components.
fn path_parts(path: &str) -> Vec<String> {
    let (root, names) = parts(path);
    let mut parts: Vec<String> = Vec::new();
    if !root.is_empty() {
        parts.push(root.to_owned());
    }
    parts.extend(names.into_iter().map(str::to_owned));
    parts
}

/// `check_command` refuses an `argv` other than the identified herd7 with exactly the declared
/// options, then `-show prop -o DIR` and the test's committed litmus file. On the lane's host
/// (`host` true) the file must resolve, links followed, to the committed file under `top`; elsewhere
/// its last parts must be the committed file's repository path. It returns the graph directory and the
/// parts ahead of that repository path.
///
/// # Errors
///
/// `check_command` returns a tool failure for another command, [`Failure::Crash`] for a path whose
/// resolution meets a link loop, and [`Failure::Malformed`] for a record or options of another shape.
pub fn check_command(
    top: &Path,
    set: &Set,
    name: &str,
    expected: &Value,
    record: &Value,
    argv: &[String],
    host: bool,
) -> Result<Root, Failure> {
    let options = member(expected, "options")?;
    let count = crate::python::len(options)
        .ok_or_else(|| Error::Type("the declared options have no length".to_owned()))?;
    let litmus: Vec<String> = set
        .litmus
        .split('/')
        .map(str::to_owned)
        .chain([format!("{name}.litmus")])
        .collect();
    let tail = argv.get(1 + count..).unwrap_or_default();
    let refused = || match texts(options, "a declared option") {
        Ok(joined) => tool_failure(format!(
            "{name} ran {}, not herd7 {} -show prop -o DIR {name}.litmus",
            repr(&strings(argv)),
            Text::join(" ", &joined)
        )),
        Err(error) => Failure::from(error),
    };
    if argv.len() < 2
        || Value::String(argv[0].as_str().into()) != *member(member(record, "binary")?, "path")?
        || !argv
            .get(1..1 + count)
            .is_some_and(|given| equal(&strings(given), options))
        || tail.len() != 5
        || tail[..3] != ["-show", "prop", "-o"]
    {
        return Err(refused());
    }
    let given = tail[4].as_str();
    let parts = path_parts(given);
    let committed = if host {
        let committed = top.join(set.litmus).join(format!("{name}.litmus"));
        resolved(openable(Path::new(given))?)? == resolved(&committed)?
    } else {
        parts.len() >= litmus.len() && parts[parts.len() - litmus.len()..] == litmus[..]
    };
    if !committed {
        return Err(refused());
    }
    Ok((
        tail[3].clone(),
        parts[..parts.len().saturating_sub(litmus.len())].to_vec(),
    ))
}

fn resolved(path: &Path) -> Result<std::path::PathBuf, Failure> {
    resolve(path).map_err(|error| {
        let words = error.to_string();
        if error.raw_os_error().is_some() {
            Failure::Os(error)
        } else if words.starts_with("links nest more than") {
            Failure::Malformed(format!(
                "RecursionError({})",
                Text::from(words.as_str()).repr()
            ))
        } else {
            Failure::Crash(words)
        }
    })
}

/// `judge_test` checks one test's herd7 output `text` and exit status `exit` against `declared`.
/// `judge_test` trims each line of `text` and skips lines that become empty.
///
/// # Errors
///
/// In this order: an exit of 124, 130 or 143 is incomplete with the completion `timeout`, another
/// nonzero exit is a tool failure, a line starting with `Warning` is incomplete, and a required line
/// pattern that matches zero lines or several is a tool failure. A `Loop` verdict is incomplete. A
/// header that differs from the declared header is a mismatch. A condition that differs from the
/// declared condition and observation counts that differ from the witness counts are tool failures.
/// An outcome that differs from the declared outcome, and counts that fail to witness the outcome,
/// are mismatches.
pub fn judge_test(
    name: &str,
    declared: &Value,
    text: &str,
    exit: &Integer,
) -> Result<Judged, Failure> {
    if INTERRUPTED.iter().any(|code| *exit == Integer::from(*code)) {
        return Err(Failure::Refused(Refusal::with_completion(
            Code::Incomplete,
            format!("{name} was interrupted (exit {exit})"),
            "timeout",
        )));
    }
    if *exit != Integer::from(0u64) {
        return Err(tool_failure(format!("{name} exited {exit}")));
    }
    let lines: Vec<String> = lines(text)
        .iter()
        .map(|line| crate::text::strip_str(line).to_owned())
        .filter(|line| !line.is_empty())
        .collect();
    if let Some(warning) = lines.iter().find(|line| line.starts_with("Warning")) {
        return Err(refused(
            Code::Incomplete,
            format!("{name} warns {}", Text::from(warning.as_str()).repr()),
        ));
    }
    let groups = |pattern: &Regex, what: &str, from: &[String]| -> Result<Vec<String>, Failure> {
        let found = single(from, pattern, name, what)?;
        Ok(found
            .iter()
            .map(|group| group.map_or(String::new(), |group| group.as_str().to_owned()))
            .collect())
    };
    let behind = |prefix: String| -> Vec<String> {
        lines
            .iter()
            .filter_map(|line| line.strip_prefix(&prefix).map(str::to_owned))
            .collect()
    };
    let header = groups(&ONE_WORD, "Test", &behind(format!("Test {name} ")))?;
    let states = count(&groups(&STATES, "States", &lines)?[1])?;
    let verdict = groups(&VERDICT, "verdict", &lines)?;
    groups(&WITNESSES, "Witnesses", &lines)?;
    let witnesses = groups(&COUNTS, "witness count", &lines)?;
    let (positive, negative) = (count(&witnesses[1])?, count(&witnesses[2])?);
    let condition = groups(&CONDITION, "Condition", &lines)?;
    let observation = groups(
        &OBSERVED,
        "Observation",
        &behind(format!("Observation {name} ")),
    )?;
    groups(&HASH, "Hash", &lines)?;
    let (looped, verdict_word) = (&verdict[1], &verdict[2]);
    if !looped.is_empty() {
        return Err(refused(
            Code::Incomplete,
            format!("{name} reports Loop {verdict_word}: the unrolling bound cut the exploration"),
        ));
    }
    let declared_text = |key: &str| -> Result<Text, Failure> {
        Ok(
            crate::genmc::refusal::text(member(declared, key)?, &format!("the declared {key}"))?
                .clone(),
        )
    };
    let header_word = &header[1];
    let declared_header = declared_text("header")?;
    if declared_header != header_word.as_str() {
        return Err(refused(
            Code::Mismatch,
            format!("{name} answers {header_word}, declared {declared_header}"),
        ));
    }
    let declared_condition = declared_text("condition")?;
    if declared_condition != condition[1].as_str() {
        return Err(tool_failure(format!(
            "{name} checks {}, declared {}",
            Text::from(condition[1].as_str()).repr(),
            declared_condition.repr()
        )));
    }
    let (outcome, observed_positive, observed_negative) =
        (observation[1].clone(), &observation[2], &observation[3]);
    if (count(observed_positive)?, count(observed_negative)?)
        != (positive.clone(), negative.clone())
    {
        return Err(tool_failure(format!(
            "{name} observation counts differ from its witnesses"
        )));
    }
    let declared_outcome = declared_text("outcome")?;
    if declared_outcome != outcome.as_str() {
        return Err(refused(
            Code::Mismatch,
            format!("{name} is {outcome}, declared {declared_outcome}"),
        ));
    }
    let zero = Integer::from(0u64);
    if outcome == "Sometimes" && !(verdict_word == "Ok" && positive > zero && negative > zero) {
        return Err(refused(
            Code::Mismatch,
            format!(
                "{name} Sometimes needs Ok with both counts above zero, not {verdict_word} {positive} {negative}"
            ),
        ));
    }
    if outcome == "Sometimes" && states < Integer::from(2u64) {
        return Err(refused(
            Code::Mismatch,
            format!("{name} Sometimes needs two final states, not States {states}"),
        ));
    }
    if outcome == "Never"
        && !(verdict_word == "No" && positive == zero && negative > zero && states > zero)
    {
        return Err(refused(
            Code::Mismatch,
            format!(
                "{name} Never needs No with zero positives over a nonempty domain, not {verdict_word} {positive} {negative}"
            ),
        ));
    }
    Ok(Judged {
        outcome,
        positive,
        negative,
        states,
    })
}

fn count(digits: &str) -> Result<Integer, Failure> {
    decimal(digits).map_err(|error| Failure::from(Error::Value(error)))
}

/// `decoded` reads `bytes` as UTF-8 with `\r\n` and a lone `\r` read as `\n`, the text Python's
/// `read_text` gives.
fn decoded(bytes: &[u8]) -> Result<String, Error> {
    std::str::from_utf8(bytes)
        .map(|text| newlines(text.to_owned()))
        .map_err(|error| Error::Value(error.to_string()))
}

/// # Errors
///
/// `read_json` returns the tool failure `unreadable <path>: <words>` for a failed read, bytes outside
/// UTF-8 and a parse fault, and [`Error::Runtime`] for nesting past the reader's depth.
pub fn read_json(reads: &mut Reads, path: &Path) -> Result<Value, Error> {
    let unreadable = |words: &dyn fmt::Display| {
        Error::Refusal(Refusal::new(
            Code::ToolFailure,
            format!("unreadable {}: {words}", Text::from_os(path.as_os_str())),
        ))
    };
    let bytes = reads.bytes(path).map_err(|error| unreadable(&error))?;
    let text = decoded(bytes).map_err(|error| unreadable(&error))?;
    match parse_json(&text) {
        Err(Error::Value(words)) => Err(unreadable(&words)),
        parsed => parsed,
    }
}

/// `judge` judges the evidence directory `evidence` against `expected` and the litmus files under
/// `top`, on the lane's host where `host` is true, reading each file once through `reads`. It checks
/// the relation rules before it reads any evidence, then `identity.json` against the declaration,
/// then each declared test in sorted order, and stops at the first refusal.
///
/// # Errors
///
/// `judge` returns a tool failure whose reason starts with `relation defect: ` where the relation
/// rules report defects, a tool failure that names a link at `identity.json` or at a `herd-*` name
/// and one where `read_json` cannot read `identity.json`, [`Failure::Os`] for a failed lookup, listing
/// or run-file read, [`Failure::Malformed`] for evidence of another shape, and [`Failure::Crash`] for a
/// recorded path whose resolution meets a link loop.
pub fn judge(
    top: &Path,
    set: &Set,
    evidence: &Path,
    expected: &Value,
    host: bool,
    reads: &mut Reads,
) -> Result<BTreeMap<String, Judged>, Failure> {
    let defects = relation_defects(expected, set.form, &mut |name| {
        let path = top.join(set.litmus).join(format!("{name}.litmus"));
        let bytes = reads.bytes(&path).map_err(|error| error.to_string())?;
        decoded(bytes).map_err(|error| error.to_string())
    });
    if !defects.is_empty() {
        return Err(tool_failure(format!(
            "relation defect: {}",
            defects.join("; ")
        )));
    }
    let identity = member_path(evidence, "identity.json");
    let record = match reads.unlinked(&identity) {
        Err(error) if is_linked(&error) => return Err(linked(&identity)),
        Err(error) => {
            return Err(tool_failure(format!(
                "unreadable {}: {error}",
                Text::from_os(identity.as_os_str())
            )));
        }
        Ok(_) => read_json(reads, &identity)?,
    };
    check_identity(expected, &record, &mut || litmus_digests(top, set, reads))?;
    let Value::Object(tests) = member(expected, "tests")? else {
        unreachable!("relation_defects refuses tests that are no object");
    };
    let mut outputs: BTreeSet<Text> = BTreeSet::new();
    for name in listing(evidence).map_err(Failure::Os)? {
        let name = name.as_encoded_bytes();
        if let Some(stem) = name
            .strip_prefix(b"herd-")
            .and_then(|rest| rest.strip_suffix(b".txt"))
        {
            outputs.insert(Text::from_os(std::ffi::OsStr::from_bytes(stem)));
        }
    }
    let extra: Vec<Value> = outputs
        .into_iter()
        .filter(|output| tests.get_text(output).is_none())
        .map(Value::String)
        .collect();
    if !extra.is_empty() {
        return Err(tool_failure(format!(
            "outputs for undeclared tests {}",
            repr(&Value::Array(extra))
        )));
    }
    let mut names: Vec<(&str, &Value)> = tests
        .iter()
        .map(|(name, declared)| {
            (
                name.to_str().expect("relation_defects found an ASCII name"),
                declared,
            )
        })
        .collect();
    names.sort_by_key(|(name, _)| *name);
    let mut results = BTreeMap::new();
    let mut roots = BTreeSet::new();
    for (name, declared) in names {
        let file = |kind: &str| member_path(evidence, &format!("herd-{name}.{kind}"));
        let (text_path, exit_path, argv_path) = (file("txt"), file("exit"), file("argv"));
        let found = |path: &Path| exists(path).map_err(Failure::Os);
        if !found(&text_path)? || !found(&exit_path)? || !found(&argv_path)? {
            return Err(tool_failure(format!("{name} has no recorded run")));
        }
        let argv = text_lines(reads, &argv_path)?;
        roots.insert(check_command(
            top, set, name, expected, &record, &argv, host,
        )?);
        if roots.len() > 1 {
            return Err(tool_failure(format!(
                "{name} ran under another graph directory or checkout than the tests before it"
            )));
        }
        let exit = read_bytes(reads, &exit_path)?;
        let exit = exit_code(exit)
            .map_err(|error| tool_failure(format!("{name} records no exit code: {error}")))?;
        let output = read_bytes(reads, &text_path)?;
        let output = newlines(String::from_utf8_lossy(output).into_owned());
        results.insert(name.to_owned(), judge_test(name, declared, &output, &exit)?);
    }
    Ok(results)
}

fn read_bytes<'r>(reads: &'r mut Reads, path: &Path) -> Result<&'r [u8], Failure> {
    reads.unlinked(path).map_err(|error| {
        if is_linked(&error) {
            linked(path)
        } else {
            Failure::Os(error)
        }
    })
}

pub(super) fn member_path(directory: &Path, name: &str) -> std::path::PathBuf {
    member_path_os(directory, std::ffi::OsStr::new(name))
}

pub(super) fn member_path_os(directory: &Path, name: &std::ffi::OsStr) -> std::path::PathBuf {
    let joined = pure_os(&join(directory.as_os_str().as_bytes(), name.as_bytes()));
    std::path::PathBuf::from(std::ffi::OsString::from_vec(joined))
}

pub(super) fn linked(path: &Path) -> Failure {
    tool_failure(format!(
        "{} is a symbolic link",
        Text::from_os(path.as_os_str())
    ))
}

pub(super) fn over_pins(bound: String) -> Failure {
    tool_failure(format!("pins.txt holds {bound}"))
}

fn exit_code(bytes: &[u8]) -> Result<Integer, String> {
    let text = decoded(bytes).map_err(|error| error.to_string())?;
    let stripped = crate::text::strip_str(&text);
    int(&Value::String(ascii_digits(stripped).into())).map_err(|error| {
        if error.starts_with(INVALID_LITERAL) {
            format!("{INVALID_LITERAL}{}", Text::from(stripped).repr())
        } else {
            error
        }
    })
}

/// `text_lines` splits the UTF-8 text at `path` as Python's `str.splitlines` splits it.
fn text_lines(reads: &mut Reads, path: &Path) -> Result<Vec<String>, Failure> {
    Ok(lines(&decoded(read_bytes(reads, path)?)?))
}

#[cfg(test)]
#[path = "judgment_tests.rs"]
mod tests;
