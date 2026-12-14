//! The two judgments of `fuzz-credit`. A run earns credit only by its last counts line, the line
//! of its log that opens with `fuzz: <target> `, and the record changes only for a credited run.

use std::ffi::{OsStr, OsString};
use std::fs;
use std::path::Path;
use std::sync::LazyLock;

use regex::Regex;

use super::NAME;
use crate::genmc::input::read_replaced;
use crate::json::{self, Integer, Object, Value};
use crate::python::{DIGIT, WORD, int_text, type_name};
use crate::text::Text;
use crate::tools::json_field::document::{Stop, backslashed, finish, load};

pub const USAGE: &str = "\
usage: fuzz-credit control LOG CODE
       fuzz-credit target RECORD LOG TARGET SEEDS RUNS";

/// The line the worker prints once it has audited the planted violation and torn the run down.
const AUDITED: &str = "fuzz: audited and tore down planted: planted: complete violation";

/// The words of libFuzzer's report of the signal that ends the control.
const CRASHED: &str = "deadly signal";

/// `control` treats 124 (timeout), 125, and 129, 130, 137 and 143 (SIGHUP, SIGINT, SIGKILL and
/// SIGTERM) as inconclusive.
const STOPPED: [u64; 6] = [124, 125, 129, 130, 137, 143];

/// A key and its count on a counts line: a word, `=` and decimal digits.
static COUNT: LazyLock<Regex> = LazyLock::new(|| {
    Regex::new(&format!("({}+)=({}+)", *WORD, *DIGIT)).expect("the pattern compiles")
});

/// The text of the log at `path`, read as UTF-8 with each ill-formed sequence replaced.
fn log(path: &OsStr) -> Result<String, Stop> {
    read_replaced(Path::new(path))
        .map_err(|error| Stop::refused(format!("{}: {error}", Path::new(path).display())))
}

/// Python's `int(text)` of an operand; `what` names the operand in a refusal.
fn integer(text: &Text, what: &str) -> Result<Integer, Stop> {
    let shown = backslashed(text);
    let digits = text
        .to_str()
        .ok_or_else(|| Stop::refused(format!("{what} {shown} is no integer")))?;
    int_text(digits).map_err(|reason| Stop::refused(format!("{what}: {reason}")))
}

/// `control` returns `Ok` when `code` is nonzero and outside [`STOPPED`], and the first `AUDITED`
/// match precedes the first `CRASHED` match in the log at `path`.
///
/// # Errors
///
/// The `fuzz-credit control` command exits with status 1 and leaves stdout and stderr empty if
/// the run exits with status 0 or a status in [`STOPPED`], either marker is missing, or the first
/// `CRASHED` match precedes the first `AUDITED` match. It
/// refuses a log that cannot be read and a `code` that is no integer.
pub fn control(path: &OsStr, code: &Text) -> Result<String, Stop> {
    let text = log(path)?;
    let code = integer(code, "the exit code")?;
    let audited = match (text.find(AUDITED), text.find(CRASHED)) {
        (Some(audit), Some(crash)) => audit < crash,
        _ => false,
    };
    let own =
        code != Integer::from(0u64) && STOPPED.iter().all(|stop| code != Integer::from(*stop));
    if own && audited {
        Ok(String::new())
    } else {
        Err(Stop::exit(1, ""))
    }
}

/// `past` tells whether `count` is above `seeds` and one. A sum that has more digits than an
/// [`Integer`] holds is above every count.
fn past(count: &Integer, seeds: &Integer) -> bool {
    Integer::sum([seeds, &Integer::from(1u64)]).is_some_and(|bound| *count > bound)
}

/// `target` credits the timed run of `name` whose log stands at `log`: it sets `campaign` of
/// the record at `record` for the target `campaign`, and the target's member of `parsers` for
/// another, to the seeds, the runs and seconds of `runs`, and each count of the run's last
/// counts line, and writes the record back on one line.
///
/// # Errors
///
/// `target` ends with exit 1 and one line on standard error, leaving the record as it stood,
/// where the log holds no counts line, where the run did not pass its seeds and the one empty
/// input libFuzzer adds without a failure, and where no generated input passed the oracle. It
/// refuses a log or a record that cannot be read, operands that are no integers, a record that
/// is no JSON object, a `parsers` that is no object, and a record that cannot be written.
pub fn target(
    record: &OsStr,
    log_path: &OsStr,
    name: &Text,
    seeds: &Text,
    runs: &Text,
) -> Result<String, Stop> {
    let seeds = integer(seeds, "the seeds")?;
    let runs = runs.split();
    let text = log(log_path)?;
    // A name that is no UTF-8 opens no line of a log read as UTF-8.
    let opening = name.to_str().map(|name| format!("fuzz: {name} "));
    let last = opening.and_then(|opening| {
        text.split_inclusive('\n')
            .rfind(|line| line.starts_with(&opening))
    });
    let Some(line) = last else {
        return Err(Stop::exit(1, "it printed no counts line"));
    };
    let mut counts: Vec<(String, Integer)> = Vec::new();
    for found in COUNT.captures_iter(line) {
        let count = int_text(&found[2]).map_err(Stop::refused)?;
        match counts.iter_mut().find(|(key, _)| *key == found[1]) {
            Some((_, held)) => *held = count,
            None => counts.push((found[1].to_owned(), count)),
        }
    }
    let count = |key: &str| {
        counts
            .iter()
            .find(|(held, _)| held == key)
            .map(|(_, count)| count)
    };
    let zero = Integer::from(0u64);
    let first = runs
        .first()
        .ok_or_else(|| Stop::refused("the runs name no count"))?;
    let ran = integer(first, "the runs")?;
    if !past(&ran, &seeds)
        || count("failure") != Some(&zero)
        || !past(count("executed").unwrap_or(&zero), &seeds)
    {
        return Err(Stop::exit(
            1,
            "it did not run past its seeds without a failure",
        ));
    }
    if count("nonseed_pass").unwrap_or(&zero) <= &zero {
        return Err(Stop::exit(1, "no generated input passed the oracle"));
    }
    let mut document = load(record)?;
    let seconds = runs
        .get(1)
        .ok_or_else(|| Stop::refused("the runs name no seconds"))?;
    let mut result = Object::new();
    result.insert("seeds", Value::Integer(seeds));
    result.insert("runs", Value::Integer(ran));
    result.insert("seconds", Value::Integer(integer(seconds, "the seconds")?));
    for (key, count) in counts {
        result.insert(key.as_str(), Value::Integer(count));
    }
    let Value::Object(members) = &mut document else {
        return Err(Stop::refused(format!(
            "the record is a {}, not an object",
            type_name(&document)
        )));
    };
    if *name == "campaign" {
        members.insert("campaign", Value::Object(result));
    } else {
        if members.get("parsers").is_none() {
            members.insert("parsers", Value::Object(Object::new()));
        }
        match members.get_mut("parsers") {
            Some(Value::Object(parsers)) => parsers.insert(name.clone(), Value::Object(result)),
            Some(other) => {
                return Err(Stop::refused(format!(
                    "the record's parsers is a {}, not an object",
                    type_name(other)
                )));
            }
            None => unreachable!("the record holds parsers from the insertion above"),
        }
    }
    fs::write(record, json::line(&document))
        .map_err(|error| Stop::refused(format!("{}: {error}", Path::new(record).display())))?;
    Ok(String::new())
}

/// The ending of `fuzz-credit` for `args`.
///
/// # Errors
///
/// `answer` returns exit 2 with the usage for a command line of another form, and the ending of
/// [`control`] or [`target`].
pub fn answer(args: &[OsString]) -> Result<String, Stop> {
    let word = args.first().and_then(|word| word.to_str());
    match (word, args.get(1..).unwrap_or_default()) {
        (Some("control"), [log, code]) => control(log, &Text::from_os(code)),
        (Some("target"), [record, log, name, seeds, runs]) => target(
            record,
            log,
            &Text::from_os(name),
            &Text::from_os(seeds),
            &Text::from_os(runs),
        ),
        _ => Err(Stop::exit(2, USAGE)),
    }
}

/// `run` ends as [`finish`] ends [`answer`] on `args`.
pub fn run(_top: &Path, args: &[OsString]) -> u8 {
    finish(NAME, || answer(args))
}
