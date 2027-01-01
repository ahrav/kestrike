use std::ffi::OsString;
use std::path::Path;
use std::time::{Duration, SystemTime, UNIX_EPOCH};

use super::run::{OUTPUT_BYTES, Run, decoded, read, within};
use super::select::{encoded, package_root, spelling};
use super::{CRASH, INTERRUPTED, REJECTED, REPRODUCED, Stop, WATCHDOG};
use crate::json::{Integer, Object, Value};
use crate::python;
use crate::red_green::expected::opening;
use crate::red_green::runner::RESULTS;
use crate::selector::{self, parse_summaries};
use crate::text::{Text, text};

/// The longest watchdog `attempt` waits, in nanoseconds: the largest `f64` whose count of
/// microseconds, rounded up, stays under `LLONG_MAX / 1000`, the bound at which Python's lock refuses
/// a timeout. After the child starts, `attempt` rejects every longer watchdog.
const LONGEST_WAIT: f64 = 9_223_372_036_854_773_760.0;

pub fn attempt(
    run: &mut Run<'_>,
    executable: &Path,
    number: usize,
    ignored: bool,
    watchdog: f64,
) -> Result<(), Stop> {
    let step = format!("attempt-{number}");
    if !(watchdog.is_finite() && watchdog > 0.0) {
        return Err(Stop::Fault(text!(
            step,
            ": the watchdog ",
            python::repr_float(watchdog),
            " is no positive finite number of seconds"
        )));
    }
    let root = package_root(run, &step)?;
    let test = run.request().test.clone();
    test.to_os()
        .ok_or_else(|| Stop::Fault(text!(step, ": the test ID holds a surrogate")))?;
    let mut spelled = vec![
        spelling(run, executable),
        Text::from("--exact"),
        test.clone(),
        Text::from("--test-threads=1"),
    ];
    if ignored {
        spelled.push(Text::from("--ignored"));
    }
    let argv: Vec<OsString> = spelled.iter().map(encoded).collect();
    spelled[0] = run.public(&spelled[0]);
    let started = now();
    let words: Vec<Value> = spelled.into_iter().map(Value::String).collect();
    let mut entry = Object::new();
    entry.insert("attempt", Value::Integer(Integer::from(number)));
    entry.insert("command", Value::Array(words));
    entry.insert("started", Value::Float(started));
    let index = joined(run, &step, entry)?;
    let waitable = watchdog * 1e9 <= LONGEST_WAIT;
    let limit = if waitable {
        Duration::from_secs_f64(watchdog)
    } else {
        Duration::ZERO
    };
    let ran = within(run, &step, &argv, &root, Some(limit));
    let entry = entry_at(run, index);
    let seconds = || elapsed(started, now());
    let (status, out) = match ran {
        Ok(_) if !waitable => {
            return Err(Stop::refused(
                REJECTED,
                text!(
                    "attempt ",
                    number,
                    " cannot wait out the ",
                    python::repr_float(watchdog),
                    " s watchdog, which passes the longest wait"
                ),
            ));
        }
        Ok((Some(status), out)) => (status, out),
        Ok((None, _)) => {
            entry.insert("seconds", seconds());
            entry.insert("status", string("watchdog"));
            return Err(Stop::refused(
                WATCHDOG,
                text!(
                    "attempt ",
                    number,
                    " exceeded the ",
                    python::repr_float(watchdog),
                    " s watchdog"
                ),
            ));
        }
        Err(refusal @ Stop::Refused { .. }) => {
            // A refusal with another code than the interruption's is no end by a signal's
            // record: the open of one of the attempt's outputs turned the attempt down, ahead
            // of the look at the signal. Its entry reads as the record's `result` then opens,
            // with the words of a rejected input.
            let status = match refusal {
                Stop::Refused {
                    code: INTERRUPTED, ..
                } => "interrupted",
                _ => RESULTS[REJECTED as usize],
            };
            entry.insert("seconds", seconds());
            entry.insert("status", string(status));
            return Err(refusal);
        }
        Err(fault) => return Err(fault),
    };
    entry.insert("seconds", seconds());
    entry.insert("exit", Value::Integer(integer(status)));
    judged(entry, &step, number, &test, status, &out)
}

/// The lines of `output` that open with `test result:`, split at the breaks of
/// [`Text::line_ranges`]. An `output` that holds a surrogate gives no summary; [`decoded`] returns
/// none.
/// The trailing space in `test result: ` distinguishes summaries from test status lines beginning
/// with `test result::`.
pub(crate) fn summaries(output: &Text) -> Vec<Text> {
    let Some(whole) = output.to_str() else {
        return Vec::new();
    };
    output
        .line_ranges()
        .map(|range| &whole[range])
        .filter(|line| line.starts_with("test result: "))
        .map(Text::from)
        .collect()
}

fn judged(
    entry: &mut Object,
    step: &str,
    number: usize,
    test: &Text,
    status: i32,
    out: &Path,
) -> Result<(), Stop> {
    let output = decoded(&read(step, out, OUTPUT_BYTES)?);
    let summary: Vec<Text> = summaries(&output)
        .into_iter()
        .filter(|line| opening(line.as_bytes(), test.as_bytes()).is_none())
        .collect();
    let listed = texts(&summary);
    entry.insert("summary", listed.clone());
    if status < 0 {
        return Err(crash(text!(
            "attempt ",
            number,
            " died from signal ",
            status.unsigned_abs().to_string()
        )));
    }
    if let [only] = summary.as_slice()
        && failed(only)
        && status != 0
    {
        return Err(Stop::refused(
            REPRODUCED,
            text!("reproduced on attempt ", number),
        ));
    }
    if status != 0 {
        return Err(crash(text!(
            "attempt ",
            number,
            " exited ",
            status,
            " without a failed-test summary"
        )));
    }
    if !matches!(summary.as_slice(), [only] if passed(only)) {
        return Err(crash(text!(
            "attempt ",
            number,
            " ended without exactly one passing test: ",
            python::repr(&listed)
        )));
    }
    let parsed = match parse_summaries(&output) {
        Ok(parsed) => parsed,
        Err(selector::Error::Refused(refusal)) => {
            return Err(crash(text!(
                "attempt ",
                number,
                " output does not parse: ",
                refusal.reason()
            )));
        }
        Err(selector::Error::Fault(sentence)) => {
            return Err(Stop::Fault(text!(step, ": ", sentence)));
        }
    };
    let names = |of: fn(&selector::Summary) -> &[String]| -> Vec<Text> {
        parsed
            .iter()
            .flat_map(|(_, counts)| of(counts).iter().map(|name| Text::from(name.as_str())))
            .collect()
    };
    let ok = names(selector::Summary::ok);
    let failures = names(selector::Summary::failed_names);
    let skipped = names(selector::Summary::ignored_names);
    let mut outcomes = Object::new();
    outcomes.insert("ok", texts(&ok));
    outcomes.insert("FAILED", texts(&failures));
    outcomes.insert("ignored_names", texts(&skipped));
    entry.insert("outcomes", Value::Object(outcomes));
    if ok != [test.clone()] || !failures.is_empty() || !skipped.is_empty() {
        return Err(crash(text!(
            "attempt ",
            number,
            " passed ",
            python::repr(&texts(&ok)),
            ", failed ",
            python::repr(&texts(&failures)),
            " and ignored ",
            python::repr(&texts(&skipped)),
            ", not exactly ",
            test.repr(),
            " once"
        )));
    }
    Ok(())
}

fn crash(reason: Text) -> Stop {
    Stop::refused(CRASH, reason)
}

fn string(text: &str) -> Value {
    Value::String(Text::from(text))
}

fn texts<'a>(items: impl IntoIterator<Item = &'a Text>) -> Value {
    Value::Array(items.into_iter().cloned().map(Value::String).collect())
}

fn integer(value: i32) -> Integer {
    Integer::from_digits(value < 0, &value.unsigned_abs().to_string())
        .expect("the digits of an i32 form an integer")
}

fn now() -> f64 {
    match SystemTime::now().duration_since(UNIX_EPOCH) {
        Ok(since) => since.as_secs_f64(),
        Err(before) => -before.duration().as_secs_f64(),
    }
}

fn elapsed(started: f64, ended: f64) -> Value {
    python::round(&Value::Float(ended - started), 3).expect("a float rounds to a float")
}

/// `joined` appends `entry` to the record's `attempts` and returns its index there.
fn joined(run: &mut Run<'_>, step: &str, entry: Object) -> Result<usize, Stop> {
    match run.record_mut().get_mut("attempts") {
        Some(Value::Array(attempts)) => {
            attempts.push(Value::Object(entry));
            Ok(attempts.len() - 1)
        }
        _ => Err(Stop::Fault(text!(
            step,
            ": the record's attempts are no list"
        ))),
    }
}

/// `entry_at` returns the entry that [`joined`] placed at `index`. `attempt` holds the run mutably from
/// that call to this one, so the entry stands at `index`.
fn entry_at<'a>(run: &'a mut Run<'_>, index: usize) -> &'a mut Object {
    let Some(Value::Array(attempts)) = run.record_mut().get_mut("attempts") else {
        unreachable!("the record's attempts stay a list within one attempt");
    };
    let Some(Value::Object(entry)) = attempts.get_mut(index) else {
        unreachable!("the entry stays at its index within one attempt");
    };
    entry
}

/// `passed` returns `true` when `line` starts with `test result: ok. 1 passed; 0 failed; 0 ignored;
/// <d> measured; <d> filtered out;`, where each `<d>` denotes one or more decimal digits.
fn passed(line: &Text) -> bool {
    line.to_str()
        .and_then(|line| line.strip_prefix("test result: ok. 1 passed; 0 failed; 0 ignored; "))
        .and_then(|rest| digits_then(rest, " measured; "))
        .and_then(|rest| digits_then(rest, " filtered out;"))
        .is_some()
}

/// `failed` returns `true` when `line` starts with `test result: FAILED. <d> passed; <n> failed;`,
/// where `<d>` denotes one or more decimal digits and `<n>` such a run whose first digit is an ASCII
/// digit from 1 to 9.
fn failed(line: &Text) -> bool {
    line.to_str()
        .and_then(|line| line.strip_prefix("test result: FAILED. "))
        .and_then(|rest| digits_then(rest, " passed; "))
        .filter(|rest| rest.starts_with(|first: char| ('1'..='9').contains(&first)))
        .and_then(|rest| digits_then(rest, " failed;"))
        .is_some()
}

/// `digits_then` strips one or more leading decimal digits and then `literal` from `text`. Each
/// literal opens with a space, which is no digit, so the longest run of digits is the only one that
/// `literal` can follow.
fn digits_then<'a>(text: &'a str, literal: &str) -> Option<&'a str> {
    let rest = text.trim_start_matches(is_digit);
    (rest.len() < text.len())
        .then_some(rest)
        .and_then(|rest| rest.strip_prefix(literal))
}

/// `is_digit` holds for a decimal digit of Unicode 13.0, as `\d` reads a `str` in Python 3.9.
fn is_digit(c: char) -> bool {
    crate::classes::is_digit(c) && !python::is_later_digit(u32::from(c))
}

#[cfg(test)]
#[path = "attempt_tests.rs"]
mod tests;
