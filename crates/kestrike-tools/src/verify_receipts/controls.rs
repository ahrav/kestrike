//! Line N of a Miri lane's `controls.txt`, counted from 1, selects the log `control-<N>.txt`. The
//! test name selects the last matching declared diagnostic. `judged` derives `named`,
//! `diagnostic`, and `failed` from the log starting at its sole libtest start line if that line
//! names the test.

use std::path::Path;

use super::completion::interrupted;
use super::evidence::{named, opened, read_open};
use super::fault::Fault;
use super::shared::READ_LIMIT;
use super::values::{items, key, member, members, said};
use crate::json::{Integer, Object, Text, Value};
use crate::python;
use crate::text::{is_space, newlines, text};

/// `CONTROL_FAILED` matches the prefix of Cargo's rerun hint after a test failure.
const CONTROL_FAILED: &str = "error: test failed, to rerun pass ";

/// `started` returns the name on a libtest start line: `line` opens with `test `, then a name
/// of one or more code points outside Python's white space, then ` ...`.
fn started(line: &str) -> Option<&str> {
    let rest = line.strip_prefix("test ")?;
    let end = rest.find(|c: char| is_space(u32::from(c)))?;
    (end > 0 && rest[end..].starts_with(" ...")).then(|| &rest[..end])
}

/// `passed` holds for a line that opens with `test result: ok.`, and for a start line whose
/// outcome is ` ok` or ` ignored` with only Python's white space behind it.
fn passed(line: &str) -> bool {
    if line.starts_with("test result: ok.") {
        return true;
    }
    let Some(name) = started(line) else {
        return false;
    };
    let outcome = &line["test ".len() + name.len() + " ...".len()..];
    [" ok", " ignored"]
        .iter()
        .filter_map(|word| outcome.strip_prefix(word))
        .any(|rest| rest.chars().all(|c| is_space(u32::from(c))))
}

fn record(test: Value, exit: Value, flags: [bool; 4]) -> Value {
    let mut run = Object::new();
    run.insert("test", test);
    run.insert("exit", exit);
    for (name, flag) in ["recorded", "named", "diagnostic", "failed"]
        .into_iter()
        .zip(flags)
    {
        run.insert(name, Value::Bool(flag));
    }
    Value::Object(run)
}

fn exit_code(field: &str) -> Option<u64> {
    let digits = (1..=9).contains(&field.len()) && field.bytes().all(|byte| byte.is_ascii_digit());
    digits.then(|| field.parse().ok()).flatten()
}

/// `stopped` identifies inconclusive control runs: an interrupted exit, 125, and the 129 and 137
/// of a run that SIGHUP or SIGKILL ends.
fn stopped(exit: &Value) -> bool {
    let equals = |code: u64| python::equal(exit, &Value::Integer(Integer::from(code)));
    interrupted(exit) || equals(125) || equals(129) || equals(137)
}

/// `log_text` reads the log of line `index` as text, with U+FFFD for each byte sequence outside
/// UTF-8 and `\r\n` and `\r` read as `\n`. `log_text` returns an empty string for missing paths
/// and nonregular files.
fn log_text(evidence: &Path, index: usize) -> Result<String, Fault> {
    let name = format!("control-{index}.txt");
    let path = named(evidence, &name);
    let Some(file) = opened(evidence, &name)? else {
        return Ok(String::new());
    };
    let status = file
        .metadata()
        .map_err(|error| Fault::system(&path, &error))?;
    if !status.is_file() {
        return Ok(String::new());
    }
    let bytes = read_open(file, &path, READ_LIMIT)?;
    Ok(newlines(String::from_utf8_lossy(&bytes).into_owned()))
}

/// `judged` reads the flags `named`, `diagnostic` and `failed` of the run of `test` from `log`.
/// The run is the log from its one start line on where that line names `test`, and the empty text
/// otherwise. A run that shows a test passing or ignored, or a passing summary, sets neither
/// `diagnostic` nor `failed`. For a run without a pass marker, `judged` sets `failed` when it
/// finds `CONTROL_FAILED` and either finds no diagnostic or finds the first diagnostic before the
/// first `CONTROL_FAILED`.
fn judged(log: &str, test: &str, diagnostic: Option<&str>) -> [bool; 3] {
    let mut at = 0;
    let mut starts = log.split_inclusive('\n').filter_map(|line| {
        let start = at;
        at += line.len();
        started(line).map(|name| (start, name))
    });
    let named = match (starts.next(), starts.next()) {
        (Some((start, name)), None) if name == test => Some(start),
        _ => None,
    };
    let run = named.map_or("", |at| &log[at..]);
    let passed = run.split('\n').any(passed);
    let found = diagnostic.and_then(|diagnostic| run.find(diagnostic));
    let failed = run.find(CONTROL_FAILED);
    [
        named.is_some(),
        found.is_some() && !passed,
        failed.is_some() && !passed && found < failed,
    ]
}

/// `control_runs` reads `controls.txt` of `evidence` as UTF-8 text and returns one record for each
/// of its lines, in order, with the members `test`, `exit`, `recorded`, `named`, `diagnostic` and
/// `failed`. A missing `controls.txt` gives no record. A line that is not three fields between
/// tabs, or whose second field is not 1 to 9 ASCII digits, yields a record with `test` and `exit`
/// null and the four flags false. Any other line gives its test, its exit as a number, `recorded`
/// for a third field of `found`, and the flags `judged` reads from the line's log with the last
/// matching control's diagnostic. `control_runs` reads `control-<N>.txt` for a well-formed line N
/// up to the count of `controls`, and a later line's log reads as empty.
///
/// # Errors
///
/// `control_runs` returns a fault where `controls` is no list of objects that each hold a `test`
/// that can serve as a key and a `diagnostic`, where a run's selected diagnostic is Python-truthy
/// but is not text, where `controls.txt` is a link, cannot be read within [`READ_LIMIT`] or is no
/// UTF-8, and where a log is a link or cannot be read within that limit.
pub fn control_runs(evidence: &Path, controls: &Value) -> Result<Vec<Value>, Fault> {
    let controls = items(controls, "the controls")?;
    let mut diagnostics = Vec::new();
    for control in controls {
        let test = member(control, "test")?;
        diagnostics.push((key(test)?, member(control, "diagnostic")?));
    }
    let path = named(evidence, "controls.txt");
    let Some(file) = opened(evidence, "controls.txt")? else {
        return Ok(Vec::new());
    };
    let roster = String::from_utf8(read_open(file, &path, READ_LIMIT)?)
        .map(newlines)
        .map_err(|error| {
            Fault::new(
                "UnicodeDecodeError",
                text!(path, ": ", error.utf8_error().to_string()),
            )
        })?;
    let malformed = || record(Value::Null, Value::Null, [false; 4]);
    let mut runs = Vec::new();
    for (at, line) in Text::from(roster.as_str()).line_ranges().enumerate() {
        let fields: Vec<&str> = roster[line].split('\t').collect();
        let &[test, exit, recorded] = fields.as_slice() else {
            runs.push(malformed());
            continue;
        };
        let Some(exit) = exit_code(exit) else {
            runs.push(malformed());
            continue;
        };
        let log = if at < controls.len() {
            log_text(evidence, at + 1)?
        } else {
            String::new()
        };
        let declared = diagnostics
            .iter()
            .rev()
            .find(|(name, _)| matches!(name, Value::String(name) if *name == test))
            .map(|(_, diagnostic)| *diagnostic);
        let diagnostic = match declared {
            Some(Value::String(diagnostic)) => diagnostic.to_str().filter(|held| !held.is_empty()),
            Some(other) if python::truthy(other) => {
                return Err(Fault::new(
                    "TypeError",
                    format!(
                        "the diagnostic of the control {test} is a {}, no text",
                        python::type_name(other)
                    ),
                ));
            }
            _ => None,
        };
        let [named, diagnostic, failed] = judged(&log, test, diagnostic);
        runs.push(record(
            Value::String(test.into()),
            Value::Integer(Integer::from(exit)),
            [recorded == "found", named, diagnostic, failed],
        ));
    }
    Ok(runs)
}

/// `control_gaps` returns why the runs under `controls` of `receipt` leave a declared control
/// without credit. If the recorded tests do not form a prefix of the declared tests, that is the
/// one gap, since line N selects `control-<N>.txt` by position. Otherwise, each declared control
/// gives the first of: no recorded run; a `named` that is false by Python's truth; an exit equal
/// to 0 or satisfying `stopped`, or a `diagnostic` that is false by Python's truth; a `failed` that is
/// false by Python's truth; and a `recorded` other than `true`. A test recorded twice counts by
/// its last run. `control_gaps` treats a missing or Python-falsy `receipt.controls` as an empty
/// run list.
///
/// # Errors
///
/// `control_gaps` returns a fault if `receipt` is not an object, if a truthy `receipt.controls`
/// value or the declared `controls` value is not a list of objects with a `test` member, if the
/// prefix matches and any recorded or declared test cannot serve as a key, and if a run lacks
/// `exit` or `diagnostic` at the rule that reads it.
pub fn control_gaps(receipt: &Value, controls: &Value) -> Result<Vec<Text>, Fault> {
    let runs = match members(receipt)?.get("controls") {
        Some(runs) if python::truthy(runs) => items(runs, "the receipt's controls")?,
        _ => &[],
    };
    let test_of = |holder: &Value| member(holder, "test").cloned();
    let recorded: Vec<Value> = runs.iter().map(test_of).collect::<Result<_, _>>()?;
    let declared: Vec<Value> = items(controls, "the controls")?
        .iter()
        .map(test_of)
        .collect::<Result<_, _>>()?;
    let prefix = recorded.len() <= declared.len()
        && recorded
            .iter()
            .zip(&declared)
            .all(|(run, control)| python::same(run, control));
    if !prefix {
        return Ok(vec![text!(
            "controls.txt names ",
            python::repr_3_9(&Value::Array(recorded)),
            ", not a prefix of the inventory's controls ",
            python::repr_3_9(&Value::Array(declared))
        )]);
    }
    for test in &recorded {
        key(test)?;
    }
    let flag = |run: &Value, name: &str| matches!(run, Value::Object(run) if run.get(name).is_some_and(python::truthy));
    let mut gaps = Vec::new();
    for test in &declared {
        let test = key(test)?;
        let name = said(test);
        let last = runs
            .iter()
            .zip(&recorded)
            .rev()
            .find(|(_, recorded)| python::same(recorded, test));
        let Some((run, _)) = last else {
            gaps.push(text!("control ", name, " has no recorded failing run"));
            continue;
        };
        if !flag(run, "named") {
            gaps.push(text!(
                "control ",
                name,
                "'s log holds no single run of that test"
            ));
            continue;
        }
        let exit = member(run, "exit")?;
        let diagnostic = python::truthy(member(run, "diagnostic")?);
        let zero = python::equal(exit, &Value::Integer(Integer::from(0u64)));
        if zero || stopped(exit) || !diagnostic {
            gaps.push(text!(
                "control ",
                name,
                " exited ",
                said(exit),
                " with its diagnostic ",
                *if diagnostic { "found" } else { "absent" },
                " in its log"
            ));
        } else if !flag(run, "failed") {
            gaps.push(text!(
                "control ",
                name,
                "'s log shows no failed test executable"
            ));
        } else if !matches!(member(run, "recorded"), Ok(Value::Bool(true))) {
            gaps.push(text!(
                "control ",
                name,
                "'s controls.txt line records its diagnostic absent, its log holds it"
            ));
        }
    }
    Ok(gaps)
}
