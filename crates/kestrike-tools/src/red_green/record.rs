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

/// The variables whose values a leg's `artifact.json` records as the codegen-unit count and the LTO
/// setting of the leg's release build.
const UNITS: &str = "CARGO_PROFILE_RELEASE_CODEGEN_UNITS";
const LTO: &str = "CARGO_PROFILE_RELEASE_LTO";

/// The variables whose values the receipt quotes: settings of the compiler, of Cargo and of a loom run.
/// Any other variable that the runner records is named alone, since its value can be private and a pull
/// request quotes the receipt.
const QUOTED: [&str; 12] = [
    "RUSTFLAGS",
    "CARGO_ENCODED_RUSTFLAGS",
    "RUSTUP_TOOLCHAIN",
    "RUST_MIN_STACK",
    "CARGO_BUILD_TARGET",
    "CARGO_UNSTABLE_BUILD_STD",
    "CARGO_PROFILE_DEV_OPT_LEVEL",
    "CARGO_PROFILE_DEV_DEBUG",
    UNITS,
    LTO,
    "LOOM_MAX_PREEMPTIONS",
    "LOOM_MAX_BRANCHES",
];

/// The `environment` object of `artifact`, the bytes of a leg's `artifact.json`: the variables that the
/// runner recorded of the leg's own. It is `None` where the bytes are no UTF-8 JSON document, or the
/// document or its `environment` is no object.
fn recorded_environment(artifact: &[u8]) -> Option<Object> {
    let document = json::parse(std::str::from_utf8(artifact).ok()?).ok()?;
    let Value::Object(document) = document else {
        return None;
    };
    match document.get("environment") {
        Some(Value::Object(environment)) => Some(environment.clone()),
        _ => None,
    }
}

/// The names of `environment` as the receipt holds them: each with its value where [`QUOTED`] holds the
/// name, and with null where it does not. It is null where a member is no text: the runner writes none,
/// and the receipt's writer refuses some of them.
fn shown(environment: &Object) -> Value {
    let mut named = Object::new();
    for (name, value) in environment.iter() {
        if !matches!(value, Value::String(_)) {
            return Value::Null;
        }
        let quoted = QUOTED.iter().any(|quoted| *name == *quoted);
        named.insert(
            name.clone(),
            if quoted { value.clone() } else { Value::Null },
        );
    }
    Value::Object(named)
}

fn leg(name: &str, leg: &Leg) -> Value {
    let seconds = python::round(&Value::Float(leg.seconds), 3).expect("a float rounds");
    let environment = leg
        .evidence
        .readings()
        .and_then(|readings| recorded_environment(&readings.data));
    let setting = |name| match environment.as_ref().and_then(|found| found.get(name)) {
        Some(Value::String(value)) => Value::String(value.clone()),
        _ => Value::Null,
    };
    let (units, lto) = (setting(UNITS), setting(LTO));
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
        ("codegen_units", units),
        ("lto", lto),
        (
            "environment",
            environment.as_ref().map_or(Value::Null, shown),
        ),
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
