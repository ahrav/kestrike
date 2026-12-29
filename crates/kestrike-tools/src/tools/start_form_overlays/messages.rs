//! What the tool reads of a build: Cargo's JSON messages, one a line, and of them each compiler
//! message at the level `error`. An error's place is one of its primary spans, or, where each of
//! them stands outside the laid files, the call site of a macro expansion one of them reports,
//! followed outward until a
//! laid file holds it. The tool reads the messages and no word of Cargo's own text, so a build that
//! fails with no such message gives no error here and its caller words the failure by the exit.

use super::table::Row;
use crate::json::{self, Value};
use crate::text::escaped;

/// Where an error stands.
#[derive(Debug, PartialEq, Eq)]
pub(super) enum Place {
    /// A laid file, by the path `HEAD` holds it at, and the line.
    Laid(String, u64),
    /// A file that is not laid, as the start tree names it, and the line.
    Outside(String, u64),
    /// The error names no place.
    Nowhere,
}

/// One error of a build.
#[derive(Debug, PartialEq, Eq)]
pub(super) struct Fault {
    /// `error[CODE]: MESSAGE`, or `error: MESSAGE` where the compiler gives no code, with each
    /// character that is no printing one escaped, so the text is one line.
    pub(super) text: String,
    pub(super) place: Place,
}

fn member<'a>(value: &'a Value, key: &str) -> Option<&'a Value> {
    match value {
        Value::Object(object) => object.get(key),
        _ => None,
    }
}

fn string<'a>(value: &'a Value, key: &str) -> Option<&'a str> {
    match member(value, key)? {
        Value::String(text) => text.to_str(),
        _ => None,
    }
}

/// The file and the first line of a span.
fn stated(span: &Value) -> Option<(&str, u64)> {
    let file = string(span, "file_name")?;
    let Value::Integer(line) = member(span, "line_start")? else {
        return None;
    };
    let (negative, digits) = line.parts();
    let line = digits.parse().ok().filter(|_| !negative)?;
    Some((file, line))
}

/// `placed` returns the place of a compiler message of `row`'s build: the first of its primary
/// spans that a laid file holds; else, in the order of the primary spans, the first call site of a
/// span's macro expansions that a laid file holds; else the first primary span as the start tree
/// names it; and [`Place::Nowhere`] for a message with no primary span or one whose first primary
/// span states no file and line. A span that is not primary places nothing.
fn placed(row: &Row<'_>, message: &Value) -> Place {
    let primaries: Vec<&Value> = match member(message, "spans") {
        Some(Value::Array(spans)) => spans
            .iter()
            .filter(|span| matches!(member(span, "is_primary"), Some(Value::Bool(true))))
            .collect(),
        _ => Vec::new(),
    };
    let laid = |span: &Value| {
        let (file, line) = stated(span)?;
        Some(Place::Laid(row.at_head(file)?, line))
    };
    if let Some(place) = primaries.iter().find_map(|span| laid(span)) {
        return place;
    }
    for primary in &primaries {
        let mut span = *primary;
        while let Some(site @ Value::Object(_)) =
            member(span, "expansion").and_then(|expansion| member(expansion, "span"))
        {
            if let Some(place) = laid(site) {
                return place;
            }
            span = site;
        }
    }
    match primaries.first().and_then(|primary| stated(primary)) {
        Some((file, line)) => Place::Outside(file.to_owned(), line),
        None => Place::Nowhere,
    }
}

/// `faults` returns the errors that the build's `messages` hold, in Cargo's order, each once: a
/// line that opens with `{` and reads as a JSON object whose `reason` is `compiler-message` and
/// whose message's `level` is `error`. Every other line is passed over.
pub(super) fn faults(row: &Row<'_>, messages: &str) -> Vec<Fault> {
    let mut found: Vec<Fault> = Vec::new();
    for line in messages.lines().filter(|line| line.starts_with('{')) {
        let Ok(read) = json::parse(line) else {
            continue;
        };
        let Some(message) = member(&read, "message") else {
            continue;
        };
        let error = string(&read, "reason") == Some("compiler-message")
            && string(message, "level") == Some("error");
        if !error {
            continue;
        }
        let said = string(message, "message").unwrap_or_default();
        let code = member(message, "code").and_then(|code| string(code, "code"));
        let text = match code {
            Some(code) => format!("error[{code}]: {said}"),
            None => format!("error: {said}"),
        };
        let fault = Fault {
            text: escaped(&text),
            place: placed(row, message),
        };
        if !found.contains(&fault) {
            found.push(fault);
        }
    }
    found
}
