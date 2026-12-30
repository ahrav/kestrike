//! What the tool reads of a build: Cargo's JSON messages, one a line, and of them each compiler
//! message at the level `error`. An error's place is one of its primary spans, or, where each of
//! them stands outside the laid files, the call site of a macro expansion one of them reports,
//! followed outward until a
//! laid file holds it. The tool reads the messages and no word of Cargo's own text, so a build that
//! fails with no such message gives no error here and its caller words the failure by the exit.
//!
//! A file is known by where it stands and not by its path's text: each path a span names is
//! brought to one form ([`formed`]) ahead of every match with the row's laid paths, and a row's
//! line prints that form.

use std::path::{Component, Path};

use super::table::Row;
use crate::json::{self, Value};
use crate::text::escaped;

/// Where an error stands.
#[derive(Debug, PartialEq, Eq)]
pub(super) enum Place {
    /// A laid file, by the path `HEAD` holds it at, and the line.
    Laid(String, u64),
    /// A file that is not laid, and the line: by its path inside the start tree, or, for a file
    /// outside that tree, as the compiler names it.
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

/// `formed` brings the path `file` of a compiler message to its one form inside the start tree
/// at `tree`: the tree's own path goes from its front where it ends at a member's boundary, each
/// `.` and each empty member goes, and each `..` takes the member before it. It reads no disk and
/// resolves no link. `None` for a path outside the tree, which keeps the compiler's words: one
/// that is absolute behind the first step, one that a `..` leads above the tree's root, and one
/// that names the root itself.
fn formed(tree: &Path, file: &str) -> Option<String> {
    let path = Path::new(file);
    let mut members: Vec<&str> = Vec::new();
    for member in path.strip_prefix(tree).unwrap_or(path).components() {
        match member {
            Component::CurDir => {}
            Component::ParentDir => {
                members.pop()?;
            }
            Component::Normal(name) => members.push(name.to_str()?),
            Component::RootDir | Component::Prefix(_) => return None,
        }
    }
    Some(members.join("/")).filter(|form| !form.is_empty())
}

/// The file of a span and its first line: the file's one form inside the start tree at `tree`
/// ([`formed`]), or `Err` with the compiler's words for a file outside that tree.
fn stated<'a>(tree: &Path, span: &'a Value) -> Option<(Result<String, &'a str>, u64)> {
    let file = string(span, "file_name")?;
    let Value::Integer(line) = member(span, "line_start")? else {
        return None;
    };
    let (negative, digits) = line.parts();
    let line = digits.parse().ok().filter(|_| !negative)?;
    Some((formed(tree, file).ok_or(file), line))
}

/// `placed` returns the place of a compiler message of `row`'s build in the start tree at `tree`:
/// the first of its primary
/// spans that a laid file holds; else, in the order of the primary spans, the first call site of a
/// span's macro expansions that a laid file holds; else the first primary span as [`stated`]
/// gives it; and [`Place::Nowhere`] for a message with no primary span or one whose first primary
/// span states no file and line. A span that is not primary places nothing, and a file outside
/// the start tree is no laid file, whatever its words open with.
fn placed(row: &Row<'_>, tree: &Path, message: &Value) -> Place {
    let primaries: Vec<&Value> = match member(message, "spans") {
        Some(Value::Array(spans)) => spans
            .iter()
            .filter(|span| matches!(member(span, "is_primary"), Some(Value::Bool(true))))
            .collect(),
        _ => Vec::new(),
    };
    let laid = |span: &Value| {
        let (file, line) = stated(tree, span)?;
        Some(Place::Laid(row.at_head(&file.ok()?)?, line))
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
    match primaries.first().and_then(|primary| stated(tree, primary)) {
        Some((file, line)) => Place::Outside(file.unwrap_or_else(|words| words.to_owned()), line),
        None => Place::Nowhere,
    }
}

/// `faults` returns the errors that the build's `messages` hold, in Cargo's order, each once: a
/// line that opens with `{` and reads as a JSON object whose `reason` is `compiler-message` and
/// whose message's `level` is `error`. Every other line is passed over. `tree` is the start tree
/// the build ran in, whose path [`formed`] takes from the front of a file's path.
pub(super) fn faults(row: &Row<'_>, tree: &Path, messages: &str) -> Vec<Fault> {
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
            place: placed(row, tree, message),
        };
        if !found.contains(&fault) {
            found.push(fault);
        }
    }
    found
}
