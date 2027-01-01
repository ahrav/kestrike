//! What the tool reads of a build: Cargo's JSON messages, one a line, and of them each compiler
//! message at the level `error`. An error's place is one of its primary spans, or, where each of
//! them stands outside the laid files, the call site of a macro expansion one of them reports,
//! followed outward until a
//! laid file holds it. The tool reads the messages and no word of Cargo's own text, so a build that
//! fails with no such message gives no error here and its caller words the failure by the exit.
//!
//! Of a build that ended well with no such message the tool reads what shows that it compiled the
//! row's overlay: the closing line of a build that succeeded and the one artifact line of the
//! row's own unit, the library test target of its package ([`unit`]), and the outputs and the
//! files that the unit's record names ([`sources`]). The record is the dependency file the
//! compiler writes beside the unit's `.rmeta` file, with a rule for that file. It names each file
//! the compiler read and not the road a file came by: a file that a source takes in as text, by
//! `include_str!`, stands there as a module's file does.
//!
//! A file is known by its path's text and not by a read of the disk: each path a span, an
//! artifact line or a record names is brought to one form ([`formed`]) ahead of every match with
//! the row's paths, and a row's line prints that form. The limit holds in both directions: a name
//! that reaches a laid file through a link is not known as that file, and a name whose `link/..`
//! cancels in the text can read as a laid file that the file system does not reach.

use std::path::{Component, Path, PathBuf};

use super::table::Row;
use crate::json::{self, Value};
use crate::orderings::built::ruled;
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
/// resolves no link, so the form is the text's: a member that is a link goes with the `..` behind
/// it as a directory's name would. `None` for a path outside the tree, which keeps the compiler's
/// words: one that is absolute behind the first step, one that a `..` leads above the tree's
/// root, and one that names the root itself.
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

/// The one `.rmeta` file that an artifact line names, and the record beside it.
#[derive(Debug, PartialEq, Eq)]
pub(super) struct Written {
    /// The `.rmeta` file, by the name the line gives it.
    pub(super) metadata: PathBuf,
    /// The unit's record, as the line places it: beside that file, under the file's name without
    /// its `lib` and with `.d` at its end.
    pub(super) record: PathBuf,
}

/// What a build's messages state of the row's own unit, the library test target of its package.
#[derive(Debug, PartialEq, Eq)]
pub(super) struct Unit {
    /// The debug assertions of the unit's profile, as its artifact line states them, and `None`
    /// where the line states none.
    pub(super) assertions: Option<bool>,
    /// The one `.rmeta` file the unit's artifact line names, with the unit's record. `None` where
    /// the line names no such file, or several.
    pub(super) written: Option<Written>,
}

/// `unit` reads from the build's `messages` what a build that compiled the row's unit prints: the
/// closing line of a build that succeeded, a line that reads as a JSON object whose `reason` is
/// `build-finished` and whose `success` is true, and the one artifact line of the row's own unit,
/// one whose `reason` is `compiler-artifact`, whose `target.src_path` is the row's library root
/// inside the start tree at `tree` ([`formed`]) and whose `profile.test` is true. One such
/// closing line is enough, also where another closing line stands beside it: Cargo prints one
/// closing line for one call. The library
/// root tells the unit from every other package's, and the test profile's mark tells it from the
/// same library compiled for another target of the package.
///
/// # Errors
///
/// `Cargo's messages hold no closing line of a build that succeeded`; and, behind such a line,
/// `Cargo's messages name no artifact of the library test target at ROOT` and `Cargo's messages
/// name N artifacts of the library test target at ROOT, and the tool judges one`, since two such
/// lines can state two answers.
pub(super) fn unit(row: &Row<'_>, tree: &Path, messages: &str) -> Result<Unit, String> {
    let lines = messages.lines().filter(|line| line.starts_with('{'));
    let read: Vec<Value> = lines.filter_map(|line| json::parse(line).ok()).collect();
    let stated = |value: Option<&Value>| match value {
        Some(Value::Bool(stated)) => Some(*stated),
        _ => None,
    };
    let finished = |line: &Value| {
        string(line, "reason") == Some("build-finished")
            && stated(member(line, "success")) == Some(true)
    };
    if !read.iter().any(finished) {
        return Err("Cargo's messages hold no closing line of a build that succeeded".to_owned());
    }
    let profile = |line: &Value, key: &str| stated(member(member(line, "profile")?, key));
    let units: Vec<&Value> = read
        .iter()
        .filter(|line| {
            let root = member(line, "target").and_then(|target| string(target, "src_path"));
            string(line, "reason") == Some("compiler-artifact")
                && root.and_then(|root| formed(tree, root)).as_deref() == Some(row.root)
                && profile(line, "test") == Some(true)
        })
        .collect();
    let &[line] = units.as_slice() else {
        let target = format!("the library test target at {}", row.root);
        return Err(match units.len() {
            0 => format!("Cargo's messages name no artifact of {target}"),
            count => format!(
                "Cargo's messages name {count} artifacts of {target}, and the tool judges one"
            ),
        });
    };
    let named: Vec<&Path> = match member(line, "filenames") {
        Some(Value::Array(names)) => names
            .iter()
            .filter_map(|name| match name {
                Value::String(name) => name.to_str().map(Path::new),
                _ => None,
            })
            .filter(|name| name.extension().is_some_and(|ending| ending == "rmeta"))
            .collect(),
        _ => Vec::new(),
    };
    let written = match named.as_slice() {
        &[metadata] => metadata
            .file_stem()
            .and_then(|stem| stem.to_str()?.strip_prefix("lib"))
            .map(|name| Written {
                metadata: metadata.to_owned(),
                record: metadata.with_file_name(format!("{name}.d")),
            }),
        _ => None,
    };
    Ok(Unit {
        assertions: profile(line, "debug_assertions"),
        written,
    })
}

/// `sources` returns what the dependency file `record` names: the outputs of its rules, in the
/// order of those rules, and its files in the order of its per-file rules, each in its one form
/// inside the start tree at `tree` ([`formed`]); a file outside that tree is left out. The
/// compiler names a file by its path from the directory it ran in, which is the start tree for a
/// package of the tree's workspace. An output stands as its rule writes it: the compiler escapes
/// a blank of a file's name and writes an output's name as it is.
///
/// # Errors
///
/// The words of `orderings::built::ruled` for a text that is no dependency file of one build.
pub(super) fn sources<'a>(
    tree: &Path,
    record: &'a str,
) -> Result<(Vec<&'a str>, Vec<String>), String> {
    let (outputs, files) = ruled(record)?;
    let files = files.iter().filter_map(|file| formed(tree, file)).collect();
    Ok((outputs, files))
}
