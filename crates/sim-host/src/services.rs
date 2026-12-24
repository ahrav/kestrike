use std::path::Path;
use std::time::Duration;

use serde::de::MapAccess;
use serde::{Deserialize, Serialize};
use serde_json::{Value, json};

use crate::hosts::CLOCK_SKEW_S;
use crate::lenient::{self, Lenient, Shape};
use crate::publish::{self, Outcome};
use crate::report::{Object, kept_text, parse, stored};
use crate::store::{Bounded, Bucket};
use crate::{assignment, host, status};

pub(crate) struct Reading {
    pub(crate) object: Object<Vec<u8>>,
    pub(crate) observed: u64,
}

pub(crate) fn read(
    bucket: &Bucket,
    scratch: &Path,
    key: &str,
    bound: u64,
    wait: Duration,
) -> Result<Reading, String> {
    let object = match stored(bucket, key)? {
        None => Object::Absent,
        Some(0) => Object::Read(Vec::new()),
        Some(size) if size > bound => {
            Object::Unreadable(format!("holds {size} bytes, more than {bound}"))
        }
        Some(_) => {
            let path = scratch.join(key.replace('/', "_"));
            let read = bucket
                .read_bounded(key, &path, bound, wait)
                .map_err(|error| format!("{key}: {error}"))?;
            match read {
                Bounded::Read(bytes) => Object::Read(bytes),
                Bounded::Gone => Object::Absent,
                Bounded::Past => Object::Unreadable(format!("holds more than {bound} bytes")),
            }
        }
    };
    Ok(Reading {
        object,
        observed: host::now_s(),
    })
}

#[derive(Debug, PartialEq)]
pub(crate) enum Raised {
    Nothing,
    Missing(String),
    Flagged(Value),
}

#[derive(Deserialize, Default)]
#[serde(default)]
struct Stored {
    format: Lenient<u64>,
    head: Lenient<String>,
    interval: Lenient<u64>,
    outcome: Lenient<String>,
    reason: Lenient<String>,
    written: Lenient<u64>,
}

impl Shape for Stored {
    fn of_map<'de, A: MapAccess<'de>>(map: A) -> Result<Option<Self>, A::Error> {
        lenient::object(map)
    }
}

#[derive(Debug, PartialEq, Serialize)]
pub(crate) struct Publisher {
    error: Option<String>,
    head: Value,
    interval: Value,
    outcome: Value,
    reason: Value,
    stale: Value,
    written: Value,
}

fn unknown() -> Value {
    Value::from("unknown")
}

impl Publisher {
    fn unread(error: Option<String>) -> Self {
        Self {
            error,
            head: unknown(),
            interval: unknown(),
            outcome: unknown(),
            reason: unknown(),
            stale: unknown(),
            written: unknown(),
        }
    }
}

fn text(member: &Lenient<String>) -> Value {
    match member {
        Lenient::Typed(text) => Value::from(kept_text(text)),
        Lenient::Absent | Lenient::Null => Value::Null,
        Lenient::Other => unknown(),
    }
}

fn written(member: &Lenient<u64>, observed: u64) -> Result<u64, &'static str> {
    match member.get() {
        None => Err("it holds no written second"),
        Some(&written) if written > observed.saturating_add(CLOCK_SKEW_S) => {
            Err("it is written ahead of the report's clock")
        }
        Some(&written) => Ok(written),
    }
}

const CYCLE_MAX: f64 = assignment::SECONDS_MAX as f64;

fn record<T: Shape>(reading: &Reading) -> Object<T> {
    match &reading.object {
        Object::Read(bytes) if std::str::from_utf8(bytes).is_err() => {
            Object::Unreadable("does not parse: it holds bytes that are no UTF-8".into())
        }
        object => parse(object),
    }
}

pub(crate) fn publisher(reading: &Reading) -> (Publisher, Raised) {
    let missing = |reason: &str| {
        let reason = kept_text(reason);
        (
            Publisher::unread(Some(reason.clone())),
            Raised::Missing(reason),
        )
    };
    let record = match record::<Stored>(reading) {
        Object::Read(record) => record,
        Object::Absent => return (Publisher::unread(None), Raised::Nothing),
        Object::Unreadable(reason) => return missing(&reason),
    };
    if record.format.get() != Some(&1) {
        return missing("its format is not 1");
    }
    let written = match written(&record.written, reading.observed) {
        Ok(written) => written,
        Err(reason) => return missing(reason),
    };
    let Some(outcome) = record.outcome.get().and_then(|name| Outcome::parse(name)) else {
        return missing("it holds no outcome of a publisher's record");
    };
    let Some(&interval) = record.interval.get() else {
        return missing("it holds no interval of whole seconds");
    };
    let stale = (1..=assignment::SECONDS_MAX)
        .contains(&interval)
        .then(|| status::older(written, publish::stale_after(interval), reading.observed));
    let row = Publisher {
        error: None,
        head: text(&record.head),
        interval: interval.into(),
        outcome: outcome.name().into(),
        reason: text(&record.reason),
        stale: stale.map_or_else(unknown, Value::from),
        written: written.into(),
    };
    let raised = if outcome.failing() || stale == Some(true) {
        Raised::Flagged(json!({
            "head": row.head, "outcome": row.outcome, "reason": row.reason,
            "stale": row.stale, "written": row.written,
        }))
    } else {
        Raised::Nothing
    };
    (row, raised)
}

#[derive(Deserialize, Default)]
#[serde(default)]
struct Latest {
    interval: Lenient<u64>,
    seconds: Lenient<f64>,
    written: Lenient<u64>,
}

impl Shape for Latest {
    fn of_map<'de, A: MapAccess<'de>>(map: A) -> Result<Option<Self>, A::Error> {
        lenient::object(map)
    }
}

#[derive(Debug, PartialEq, Serialize)]
pub(crate) struct Watch {
    error: Option<String>,
    interval: Value,
    seconds: Value,
    stale: Value,
    written: Value,
}

impl Watch {
    fn unread(error: Option<String>) -> Self {
        Self {
            error,
            interval: unknown(),
            seconds: unknown(),
            stale: unknown(),
            written: unknown(),
        }
    }
}

pub(crate) fn watch(reading: &Reading) -> (Watch, Raised) {
    let missing = |reason: &str| {
        let reason = kept_text(reason);
        (Watch::unread(Some(reason.clone())), Raised::Missing(reason))
    };
    let record = match record::<Latest>(reading) {
        Object::Read(record) => record,
        Object::Absent => return (Watch::unread(None), Raised::Nothing),
        Object::Unreadable(reason) => return missing(&reason),
    };
    let written = match written(&record.written, reading.observed) {
        Ok(written) => written,
        Err(reason) => return missing(reason),
    };
    let length = record.seconds.get().copied();
    let Some(seconds) = length.filter(|seconds| (0.0..=CYCLE_MAX).contains(seconds)) else {
        return missing("it holds no cycle length in seconds");
    };
    let interval = match &record.interval {
        Lenient::Typed(interval) => Some(*interval),
        Lenient::Absent => None,
        Lenient::Null | Lenient::Other => {
            return missing("it holds no interval of whole seconds");
        }
    };
    let stale = interval
        .filter(|interval| (1..=assignment::SECONDS_MAX).contains(interval))
        .map(|interval| {
            status::older(
                written,
                crate::watch::stale_after(interval, seconds),
                reading.observed,
            )
        });
    let row = Watch {
        error: None,
        interval: interval.map_or_else(unknown, Value::from),
        seconds: seconds.into(),
        stale: stale.map_or_else(unknown, Value::from),
        written: written.into(),
    };
    let raised = if stale == Some(true) {
        Raised::Flagged(json!({
            "interval": row.interval, "seconds": row.seconds, "written": row.written,
        }))
    } else {
        Raised::Nothing
    };
    (row, raised)
}

#[cfg(test)]
#[path = "services_tests.rs"]
mod tests;
