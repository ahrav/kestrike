//! [`check_log`] checks the revision log against the loaded records and, where `prior` holds a
//! non-null log, against that log. It returns the first refusal.

use super::records::{RecordKind, Records, pin};
use super::values::{is_pin, malformed};
use crate::hit_gate::{Refusal, integer};
use crate::json::{Integer, Value};
use crate::python::{equal, len, same, str_of};
use crate::text::{Text, text};

const KINDS_WRITTEN: &str = "('frame', 'statistics', 'policy')";

/// `check_log` tests the keys of `log`, then, for each kind of [`RecordKind::ALL`] in order, the
/// kind's entries in `log`, the record's version and pin, and, when `prior` holds a non-null value,
/// the kind's entries in `prior`.
pub fn check_log(records: &Records, log: &Value, prior: Option<&Value>) -> Result<(), Refusal> {
    let prior = prior.filter(|prior| !matches!(prior, Value::Null));
    let Some(lists) = kinds(log) else {
        return Err(malformed(&text!(
            "the revision log keys are not ",
            KINDS_WRITTEN
        )));
    };
    for (kind, entries) in RecordKind::ALL.into_iter().zip(lists) {
        let Some(entries) = counted(entries) else {
            return Err(malformed(&text!(
                kind.name(),
                " revisions are not versions 1 to n with their digests"
            )));
        };
        last(records, kind, entries)?;
        if let Some(prior) = prior {
            earlier(kind, entries, prior)?;
        }
    }
    Ok(())
}

fn kinds(log: &Value) -> Option<[&Value; 3]> {
    let Value::Object(log) = log else {
        return None;
    };
    if log.len() != RecordKind::ALL.len() {
        return None;
    }
    let [Some(frame), Some(statistics), Some(policy)] =
        RecordKind::ALL.map(|kind| log.get(kind.name()))
    else {
        return None;
    };
    Some([frame, statistics, policy])
}

fn counted(entries: &Value) -> Option<&[Value]> {
    let Value::Array(entries) = entries else {
        return None;
    };
    let ordered = !entries.is_empty()
        && entries.iter().all(is_pin)
        && entries.iter().enumerate().all(|(at, entry)| {
            let place = Value::Integer(Integer::from(at + 1));
            matches!(entry, Value::Object(pin) if pin.get("version").is_some_and(|version| equal(version, &place)))
        });
    ordered.then_some(entries.as_slice())
}

fn last(records: &Records, kind: RecordKind, entries: &[Value]) -> Result<(), Refusal> {
    let record = records.get(kind);
    let version = match record.document() {
        Value::Object(document) => document.get("version"),
        _ => None,
    };
    let one = Integer::from(1_u64);
    if version.is_some_and(|version| integer(version, Some(&one), None)) {
        let pinned = pin(records, kind)?;
        if entries.last().is_some_and(|entry| equal(entry, &pinned)) {
            return Ok(());
        }
    }
    let written = version.map_or_else(|| Text::from("None"), str_of);
    Err(malformed(&text!(
        kind.name(),
        " version ",
        written,
        " with SHA-256 ",
        record.sha256(),
        " is not its last logged revision"
    )))
}

fn earlier(kind: RecordKind, entries: &[Value], prior: &Value) -> Result<(), Refusal> {
    let Value::Object(prior) = prior else {
        return Err(Refusal::fault(Text::from(
            "the earlier revision log is no object",
        )));
    };
    let Some(held) = prior.get(kind.name()) else {
        return Err(Refusal::fault(text!(
            "the earlier revision log lists no ",
            kind.name()
        )));
    };
    if len(held).is_none() {
        return Err(Refusal::fault(text!(
            "the earlier revision log's ",
            kind.name(),
            " entries have no length"
        )));
    }
    let start = match held {
        Value::Array(held) => {
            held.len() <= entries.len()
                && held
                    .iter()
                    .zip(entries)
                    .all(|(held, entry)| same(entry, held))
        }
        _ => false,
    };
    if start {
        return Ok(());
    }
    Err(malformed(&text!(
        "the ",
        kind.name(),
        " revisions rewrite or drop an entry the earlier log holds"
    )))
}

#[cfg(test)]
#[path = "log_tests.rs"]
mod tests;
