//! `receipt.json` matches Python's `json.dumps(record, indent=2, sort_keys=True)` followed by a newline.
//!
//! Each leg reports wall time in seconds rounded to three decimal places.

use std::path::Path;

use super::evidence::Evidence;
use super::options::Options;
use crate::json::{self, Integer, NonFinite, Object, Value};
use crate::python;
use crate::text::{Text, text};

/// One run of the runner for a leg: its exit, the last line of its standard output, its wall time and
/// its evidence.
#[derive(Clone, Debug, PartialEq)]
pub struct Leg {
    pub exit: i32,
    pub verdict: Text,
    pub seconds: f64,
    pub evidence: Evidence,
    /// The streams whose output holds the expected text, set by
    /// [`base_reason`](super::reasons::base_reason): `Some` after it searched a reported failure with both
    /// attempt outputs read, empty where no stream holds the text, and `None` for every other outcome.
    /// `record` writes the member for the leg named `base` alone.
    pub expect_streams: Option<Vec<&'static str>>,
}

#[derive(Clone, Debug, PartialEq)]
pub struct Record<'a> {
    pub options: &'a Options,
    /// The full commit ID the base leg ran.
    pub base: &'a Text,
    /// The full commit ID the head leg ran.
    pub head: &'a Text,
    /// Each carried path with its blob ID at the head.
    pub carried: &'a [(Text, Text)],
    /// The resolved directory both legs build in.
    pub cargo_target_dir: &'a Path,
    /// Each script the legs run, by file name, with the SHA-256 of its bytes.
    pub scripts: &'a [(&'a str, String)],
    /// The tool executable's SHA-256 digest.
    pub executable: Option<&'a str>,
    /// Each leg run, by its name, `base` or `head`.
    pub legs: &'a [(&'a str, Leg)],
    /// `None` for a proven run.
    pub reason: Option<&'a Text>,
    pub command: &'a Text,
}

fn string(text: &Text) -> Value {
    Value::String(text.clone())
}

fn integer(value: i32) -> Value {
    let digits = value.unsigned_abs().to_string();
    Value::Integer(Integer::from_digits(value < 0, &digits).expect("an i32 has at most ten digits"))
}

fn object<'a>(members: impl IntoIterator<Item = (&'a str, Value)>) -> Value {
    let mut object = Object::new();
    for (key, value) in members {
        object.insert(key, value);
    }
    Value::Object(object)
}

fn digest(data: &[u8]) -> Value {
    Value::String(Text::from(python::hexdigest(data)))
}

/// The variable whose value a leg's `artifact.json` records as the codegen-unit count of the leg's
/// release build.
const UNITS: &str = "CARGO_PROFILE_RELEASE_CODEGEN_UNITS";

/// The codegen-unit count that `artifact`, the bytes of a leg's `artifact.json`, records for the leg's
/// build: the text of [`UNITS`] in the document's `environment` object. It is `None` where the bytes
/// are no UTF-8 JSON document, the document or its `environment` is no object, or the member is absent
/// or no text.
fn recorded_units(artifact: &[u8]) -> Option<Text> {
    let document = json::parse(std::str::from_utf8(artifact).ok()?).ok()?;
    let Value::Object(document) = document else {
        return None;
    };
    let Some(Value::Object(environment)) = document.get("environment") else {
        return None;
    };
    match environment.get(UNITS) {
        Some(Value::String(units)) => Some(units.clone()),
        _ => None,
    }
}

fn leg(name: &str, leg: &Leg) -> Value {
    let seconds = python::round(&Value::Float(leg.seconds), 3).expect("a float rounds");
    let units = match &leg.evidence {
        Evidence::Read(readings) => recorded_units(&readings.data),
        Evidence::Absent | Evidence::Unreadable(_) => None,
    };
    let (artifact, sha256, outputs, error) = match &leg.evidence {
        Evidence::Absent => (Value::Null, Value::Null, object([]), None),
        Evidence::Unreadable(text) => (Value::Null, Value::Null, object([]), Some(string(text))),
        Evidence::Read(readings) => (
            string(&Text::from_os(readings.artifact.as_os_str())),
            digest(&readings.data),
            object(readings.read().map(|(stream, data)| (stream, digest(data)))),
            None,
        ),
    };
    let mut entry = vec![
        ("exit", integer(leg.exit)),
        ("verdict", string(&leg.verdict)),
        ("seconds", seconds),
        ("artifact", artifact),
        ("sha256", sha256),
        ("codegen_units", units.map_or(Value::Null, Value::String)),
        ("attempt_sha256", outputs),
    ];
    entry.extend(error.map(|error| ("evidence_error", error)));
    if let Some(streams) = leg.expect_streams.as_ref().filter(|_| name == "base") {
        let streams = streams
            .iter()
            .map(|stream| Value::String(Text::from(*stream)));
        entry.push(("expect_streams", Value::Array(streams.collect())));
    }
    object(entry)
}

/// `result` is the receipt's `result`: `proven`, or `refused: REASON`.
pub fn result(reason: Option<&Text>) -> Text {
    reason.map_or_else(|| Text::from("proven"), |reason| text!("refused: ", reason))
}

/// # Errors
///
/// `record` returns [`NonFinite`] if the watchdog value or any leg's `seconds` is NaN or infinite.
pub fn record(record: &Record) -> Result<String, NonFinite> {
    let options = record.options;
    let carried = record
        .carried
        .iter()
        .map(|(path, blob)| object([("path", string(path)), ("blob", string(blob))]));
    let scripts = record
        .scripts
        .iter()
        .map(|(name, digest)| (*name, Value::String(Text::from(digest.as_str()))));
    let executable = record
        .executable
        .map_or(Value::Null, |digest| Value::String(Text::from(digest)));
    let legs = record
        .legs
        .iter()
        .map(|(name, entry)| (*name, leg(name, entry)));
    let result = result(record.reason);
    let target_dir = Text::from_os(record.cargo_target_dir.as_os_str());
    let value = object([
        ("package", string(&options.package)),
        ("target", string(&options.target)),
        ("test", string(&options.test)),
        ("expect", string(&options.expect)),
        ("release", Value::Bool(options.release)),
        ("watchdog_seconds", Value::Float(options.watchdog)),
        ("base", string(record.base)),
        ("head", string(record.head)),
        ("carried", Value::Array(carried.collect())),
        ("cargo_target_dir", string(&target_dir)),
        ("scripts", object(scripts)),
        ("tool", object([("executable", executable)])),
        ("legs", object(legs)),
        ("result", string(&result)),
        ("command", string(record.command)),
    ]);
    let mut written = json::indented(&value)?;
    written.push('\n');
    Ok(written)
}

#[cfg(test)]
#[path = "record_tests.rs"]
mod tests;
