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

pub(crate) fn publisher(reading: &Reading, now: u64) -> (Publisher, Raised) {
    let missing = |reason: &str| {
        let reason = kept_text(reason);
        (
            Publisher::unread(Some(reason.clone())),
            Raised::Missing(reason),
        )
    };
    let record = match parse::<Stored>(&reading.object) {
        Object::Read(record) => record,
        Object::Absent => return (Publisher::unread(None), Raised::Nothing),
        Object::Unreadable(reason) => return missing(&reason),
    };
    if record.format.get() != Some(&1) {
        return missing("its format is not 1");
    }
    let Some(&written) = record.written.get() else {
        return missing("it holds no written second");
    };
    if written > reading.observed.saturating_add(CLOCK_SKEW_S) {
        return missing("it is written ahead of the report's clock");
    }
    let Some(outcome) = record.outcome.get().and_then(|name| Outcome::parse(name)) else {
        return missing("it holds no outcome of a publisher's record");
    };
    let Some(&interval) = record.interval.get() else {
        return missing("it holds no interval of whole seconds");
    };
    let stale = (1..=assignment::SECONDS_MAX)
        .contains(&interval)
        .then(|| status::older(written, publish::stale_after(interval), now));
    let row = Publisher {
        error: None,
        head: text(&record.head),
        interval: interval.into(),
        outcome: outcome.name().into(),
        reason: text(&record.reason),
        stale: stale.map_or_else(unknown, Value::from),
        written: written.into(),
    };
    let failing = matches!(
        outcome,
        Outcome::Refused | Outcome::Skipped | Outcome::Failed
    );
    let raised = if failing || stale == Some(true) {
        Raised::Flagged(json!({
            "head": row.head, "outcome": row.outcome, "reason": row.reason,
            "stale": row.stale, "written": row.written,
        }))
    } else {
        Raised::Nothing
    };
    (row, raised)
}

#[cfg(test)]
#[path = "services_tests.rs"]
mod tests;
