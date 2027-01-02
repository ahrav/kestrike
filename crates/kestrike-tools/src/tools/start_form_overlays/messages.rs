//! What the tool reads of a build: Cargo's JSON messages, one a line, and of them each compiler
//! message at the level `error`. An error's place is one of its primary spans, or, where each of
//! them stands outside the laid files, the call site of a macro expansion one of them reports,
//! followed outward until a
//! laid file holds it. The tool reads the messages and no word of Cargo's own text, so a build that
//! fails with no such message gives no error here and its caller words the failure by the exit.
//!
//! Of a build that ended well with no such message the tool reads what shows that it compiled the
//! row's overlay: the one closing line of the build, as its last message and with its success,
//! and the one artifact line of the
//! row's own unit, the library test target of its package ([`unit`]), and the outputs and the
//! files that the unit's record names ([`sources`]). The record is the dependency file the
//! compiler writes beside the unit's `.rmeta` file, with a rule for that file. It names each file
//! the compiler read.
//!
//! A file is known by where it stands and not by its path's text: each path a span names is
//! brought to one form ([`formed`]) ahead of every match with the row's laid paths, and a row's
//! line prints that form. A name of the record is held to the file system beside that form: it
//! counts for a file of the start tree where the file system reaches that
//! file by it, so a name whose `..` stands behind a link, and that reads as a laid file by its
//! text alone, names none.

use std::fs;
use std::os::unix::fs::MetadataExt;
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
    /// Whether the message states the row's library root as its target's ([`rooted`]). Cargo's
    /// message names the target of the unit that gave it, by name, kind and root, and no
    /// profile, so it tells the row's library from every other package's unit and not the
    /// library from its test form; the build that the tool starts compiles the library in its
    /// test form alone.
    pub(super) own: bool,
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
/// the build ran in, whose path [`formed`] takes from the front of a file's path. An error that
/// two units give, one of them the row's own, stands once for each.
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
            own: rooted(row, tree, &read),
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

/// What the artifact line of the row's unit names as its `.rmeta` file.
#[derive(Debug, PartialEq, Eq)]
pub(super) enum Named {
    /// One `.rmeta` file whose name opens with `lib`, with the unit's record.
    One(Written),
    /// One `.rmeta` file whose name does not open with `lib`: the record's name is the file's
    /// without that opening, so the tool knows no record for it.
    Unprefixed(PathBuf),
    /// No `.rmeta` file, or several.
    Other,
}

/// What a build's messages state of the row's own unit, the library test target of its package.
#[derive(Debug, PartialEq, Eq)]
pub(super) struct Unit {
    /// The debug assertions of the unit's profile, as its artifact line states them, and `None`
    /// where the line states none.
    pub(super) assertions: Option<bool>,
    /// The `.rmeta` file the unit's artifact line names.
    pub(super) named: Named,
}

/// Whether `line`, a message of Cargo's, states the row's library root inside the start tree at
/// `tree` as its `target.src_path` ([`formed`]): the root tells the row's library from every
/// other package's unit.
fn rooted(row: &Row<'_>, tree: &Path, line: &Value) -> bool {
    let root = member(line, "target").and_then(|target| string(target, "src_path"));
    root.and_then(|root| formed(tree, root)).as_deref() == Some(row.root)
}

/// The lines of a build's `messages` that open with `{` and read as JSON, in Cargo's order.
fn parsed(messages: &str) -> Vec<Value> {
    let lines = messages.lines().filter(|line| line.starts_with('{'));
    lines.filter_map(|line| json::parse(line).ok()).collect()
}

/// What a member of a message states as true or false, and `None` for any other value.
fn flag(value: Option<&Value>) -> Option<bool> {
    match value {
        Some(Value::Bool(stated)) => Some(*stated),
        _ => None,
    }
}

/// `closed` holds the messages `read` of one build to their end: one closing line, a line whose
/// `reason` is `build-finished`, which is the last of them and states the `success` that
/// `succeeded` names. Cargo prints one closing line for one call, behind every other message,
/// so a second closing line and a message behind the closing line are no print of one build,
/// and messages with no closing line at their end are cut.
///
/// # Errors
///
/// `Cargo's messages hold N closing lines, and one build prints one`; `Cargo's messages hold no
/// closing line of a build that succeeded`, or `that failed`, for no closing line and for one
/// that states another end; and `Cargo's closing line is not the last of its messages`.
fn closed(read: &[Value], succeeded: bool) -> Result<(), String> {
    let closing = |line: &Value| string(line, "reason") == Some("build-finished");
    let closings = read.iter().filter(|line| closing(line)).count();
    if closings > 1 {
        return Err(format!(
            "Cargo's messages hold {closings} closing lines, and one build prints one"
        ));
    }
    let ended = |line: &Value| closing(line) && flag(member(line, "success")) == Some(succeeded);
    if !read.iter().any(ended) {
        let end = if succeeded { "succeeded" } else { "failed" };
        return Err(format!(
            "Cargo's messages hold no closing line of a build that {end}"
        ));
    }
    if !read.last().is_some_and(closing) {
        return Err("Cargo's closing line is not the last of its messages".to_owned());
    }
    Ok(())
}

/// `failed` holds the `messages` of a control build to the end of a build that failed, by
/// [`closed`]: messages that are cut behind the marker's error show no whole build.
///
/// # Errors
///
/// The words of [`closed`] for a build that failed.
pub(super) fn failed(messages: &str) -> Result<(), String> {
    closed(&parsed(messages), false)
}

/// `unit` reads from the build's `messages` what a build that compiled the row's unit prints: the
/// one closing line of the build, which has to be the last line that reads as a JSON object and
/// to state a `success` that is true ([`closed`]), and the one artifact line of the row's own unit,
/// one whose `reason` is `compiler-artifact`, whose `target.src_path` is the row's library root
/// inside the start tree at `tree` ([`formed`]) and whose `profile.test` is true. The library
/// root tells the unit from every other package's, and the test profile's mark tells it from the
/// same library compiled for another target of the package.
///
/// # Errors
///
/// The words of [`closed`] for a build that succeeded; and, behind the closing line,
/// `Cargo's messages name no artifact of the library test target at ROOT` and `Cargo's messages
/// name N artifacts of the library test target at ROOT, and the tool judges one`, since two such
/// lines can state two answers.
pub(super) fn unit(row: &Row<'_>, tree: &Path, messages: &str) -> Result<Unit, String> {
    let read = parsed(messages);
    closed(&read, true)?;
    let profile = |line: &Value, key: &str| flag(member(member(line, "profile")?, key));
    let units: Vec<&Value> = read
        .iter()
        .filter(|line| {
            string(line, "reason") == Some("compiler-artifact")
                && rooted(row, tree, line)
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
    let named = match named.as_slice() {
        &[metadata] => {
            let name = metadata.file_stem().and_then(|stem| stem.to_str());
            match name.and_then(|name| name.strip_prefix("lib")) {
                Some(name) => Named::One(Written {
                    metadata: metadata.to_owned(),
                    record: metadata.with_file_name(format!("{name}.d")),
                }),
                None => Named::Unprefixed(metadata.to_owned()),
            }
        }
        _ => Named::Other,
    };
    Ok(Unit {
        assertions: profile(line, "debug_assertions"),
        named,
    })
}

/// Whether the file system reaches the file at `form` inside the start tree at `tree` by `name`,
/// a name of a record as the compiler wrote it, relative to that tree or absolute: both name
/// one file of one device. A name that reaches no file reaches none of the tree.
fn reaches(tree: &Path, name: &str, form: &str) -> bool {
    let file = |path: PathBuf| {
        let status = fs::metadata(path).ok()?;
        Some((status.dev(), status.ino()))
    };
    let named = file(tree.join(name));
    named.is_some() && named == file(tree.join(form))
}

/// `sources` returns what the dependency file `record` names: the outputs of its rules, in the
/// order of those rules, and its files in the order of its per-file rules, each in its one form
/// inside the start tree at `tree` ([`formed`]); a file outside that tree is left out, and so is
/// a name by which the file system does not reach the file at its form ([`reaches`]). An output
/// stands as its rule writes it.
///
/// # Errors
///
/// The words of `orderings::built::ruled` for a text that is no dependency file of one build.
pub(super) fn sources<'a>(
    tree: &Path,
    record: &'a str,
) -> Result<(Vec<&'a str>, Vec<String>), String> {
    let (outputs, files) = ruled(record)?;
    let reached = |file: &String| formed(tree, file).filter(|form| reaches(tree, file, form));
    let files = files.iter().filter_map(reached).collect();
    Ok((outputs, files))
}
