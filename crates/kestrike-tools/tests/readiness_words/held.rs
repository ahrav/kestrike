//! The row check holds a word row's keys and an entries row's `ids` against the row's document. A
//! failure line names the table, the row's index, its case, the document, the cut or key and the word,
//! identifying the row to edit after a document change.

use std::cell::OnceCell;
use std::collections::HashMap;
use std::path::{Component, Path};

use kestrike_tools::json::{self, Value};
use kestrike_tools::python;
use kestrike_tools::readiness;
use kestrike_tools::text::{self, Text};

use super::cuts::{Cut, Fault, Found, Reading, Step, cut_element, cut_reading};
use super::read::{Form, Keys, Row, read_file};
use super::{markdown, shown, source, top};

/// `document` reads `path` relative to the tree's top as UTF-8 and returns the text as
/// [`reading`] returns it. A row's cuts and keys read the result.
///
/// # Errors
///
/// `document` returns `Err` for an absolute path, an empty, `.` or `..` component, a non-regular file, invalid
/// UTF-8, the refusal of [`readiness::runbook_file`] for a runbook, and the refusal of [`reading`].
pub(crate) fn document(path: &str) -> Result<String, String> {
    document_in(&top(), path)
}

/// `written` reads the Rust source at `path` relative to the tree's top as the file stands, with
/// its comments, and normalizes `\r\n` and `\r` to `\n`. A hand case that reads a comment, a doc
/// comment included, reads the file through `written`; `document` keeps each literal's words.
///
/// # Errors
///
/// `written` returns `Err` for a `path` with another suffix than `.rs`, an absolute path, an empty, `.`
/// or `..` component, a non-regular file and invalid UTF-8.
pub(crate) fn written(path: &str) -> Result<String, String> {
    if !path.ends_with(".rs") {
        return Err("the path names no `.rs` file".to_owned());
    }
    source_in(&top(), path).map(text::newlines)
}

pub(super) fn document_in(root: &Path, path: &str) -> Result<String, String> {
    reading(path, source_in(root, path)?)
}

pub(crate) fn flat(path: &str) -> Result<Reading, String> {
    flat_in(&top(), path)
}

pub(super) fn flat_in(root: &Path, path: &str) -> Result<Reading, String> {
    Ok(read_as(path, source_in(root, path)?)?.joined())
}

/// `read_as` returns the reading of the document at `path` with its mask. `text` holds the line
/// endings of its file. A Rust file is read as [`source::code`] gives it, with each literal's
/// content veiled. Every other text has `\r\n` and `\r` read as `\n`: a Markdown document that
/// [`markdown::shown`] passes veils each link's destination and each fence's info string, and
/// every other text veils nothing.
pub(super) fn read_as(path: &str, text: String) -> Result<Reading, String> {
    if path.ends_with(".rs") {
        return source::code(&text);
    }
    let text = text::newlines(text);
    if path.ends_with(".md") {
        let veils = markdown::shown(&text)?;
        Ok(Reading::veiled(text, &veils).page())
    } else {
        Ok(Reading::plain(text))
    }
}

fn source_in(root: &Path, path: &str) -> Result<String, String> {
    let relative = Path::new(path);
    if relative.is_absolute() {
        return Err("the path is absolute".to_owned());
    }
    if relative
        .components()
        .any(|part| part == Component::ParentDir)
    {
        return Err("the path holds ..".to_owned());
    }
    if path.split('/').any(|part| part.is_empty() || part == ".") {
        return Err("the path holds an empty or `.` component".to_owned());
    }
    if let Some(name) = runbook_name(path) {
        return readiness::runbook_file(
            &Text::from(name),
            &Text::from(path),
            root,
            readiness::INPUT_LIMIT,
        )
        .map(|(_, text)| text)
        .map_err(|refusal| refusal.to_string());
    }
    read_file(root, relative)
}

/// `runbook_name` returns the name of the runbook at `path`, the file's name without `.md`, for a
/// `path` under [`readiness::RUNBOOKS`] that ends in `.md`. The readiness check reads such a file
/// through [`readiness::runbook_file`], and a row reads it the same way: through a walk that follows
/// a link at no component below the root, as at most [`readiness::INPUT_LIMIT`] bytes, and as UTF-8.
fn runbook_name(path: &str) -> Option<&str> {
    let file = path.strip_prefix(readiness::RUNBOOKS)?;
    file.rsplit('/').next()?.strip_suffix(".md")
}

/// `reading` returns the text of the document at `path` that a row's cuts and keys read. `text`
/// holds the line endings of its file.
///
/// For a `path` that ends in `.rs`, the result is the code [`source::code`] gives, with one blank
/// in place of each character of each comment. Every other `text` has `\r\n` and `\r` read as
/// `\n`: for a `path` that ends in `.md`, the result is that text once [`markdown::shown`] passes
/// it, and for every other `path` it is that text.
///
/// # Errors
///
/// `reading` returns the refusal of [`markdown::shown`] or of [`source::code`], which names a line
/// of `text` counted from 1.
pub(crate) fn reading(path: &str, text: String) -> Result<String, String> {
    read_as(path, text).map(Reading::into_text)
}

struct Read {
    source: Result<String, String>,
    text: Result<Reading, String>,
    parsed: OnceCell<Result<Value, String>>,
}

impl Read {
    fn parsed(&self) -> Result<&Value, String> {
        let text = self.text.as_ref().map_err(Clone::clone)?;
        self.parsed
            .get_or_init(|| text.json())
            .as_ref()
            .map_err(Clone::clone)
    }
}

/// `Documents` reads each requested path under `root` once and parses its text at most once.
pub(super) struct Documents<'a> {
    root: &'a Path,
    read: HashMap<String, Read>,
}

impl<'a> Documents<'a> {
    pub(super) fn new(root: &'a Path) -> Self {
        Self {
            root,
            read: HashMap::new(),
        }
    }

    fn get(&mut self, path: &str) -> &Read {
        let root = self.root;
        self.read.entry(path.to_owned()).or_insert_with(|| {
            let source = source_in(root, path);
            Read {
                text: source.clone().and_then(|text| read_as(path, text)),
                source: source.map(text::newlines),
                parsed: OnceCell::new(),
            }
        })
    }

    /// `region` applies the cuts to one of the document's texts. When the first cut is
    /// `Cut::Member`, it reads the cached JSON value of the document's reading. When the first cut
    /// is `Cut::Written`, the later cuts read the file's text as it stands, and every place of a
    /// mark holds. Every other region reads the document's reading.
    fn region(&mut self, path: &str, region: &[Cut]) -> Result<Found, String> {
        let read = self.get(path);
        if let Some((first @ Cut::Written, rest)) = region.split_first() {
            let source = read.source.as_ref().map_err(Clone::clone)?;
            if source.is_empty() {
                return Err(format!("{first}: the cut leaves an empty text"));
            }
            return cut_reading(&Reading::plain(source.clone()), rest);
        }
        let text = read.text.as_ref().map_err(Clone::clone)?;
        match region.first() {
            Some(first @ Cut::Member(_)) => {
                let value = read
                    .parsed()
                    .map_err(|reason| format!("{first}: {reason}"))?;
                cut_element(value, region).map_err(|failure| failure.line)
            }
            _ => cut_reading(text, region),
        }
    }
}

/// `held` checks `row` against the documents of the tree. A hand row holds, since the reader
/// checked its form.
///
/// # Errors
///
/// `held` returns `Err` with one line per reported failure. Each line identifies the table, the row's
/// index, its case and its document.
pub(crate) fn held(row: &Row) -> Result<(), Vec<String>> {
    let failures = held_in(&top(), row);
    if failures.is_empty() {
        Ok(())
    } else {
        Err(failures)
    }
}

pub(super) fn held_in(root: &Path, row: &Row) -> Vec<String> {
    held_on(&mut Documents::new(root), row)
}

pub(super) fn held_on(documents: &mut Documents<'_>, row: &Row) -> Vec<String> {
    let (document, failures) = match &row.form {
        Form::Hand { .. } => return Vec::new(),
        Form::Words {
            document,
            region,
            keys,
        } => (document, words(documents.region(document, region), keys)),
        Form::Entries {
            document,
            each,
            region,
            marks,
            ids,
        } => (
            document,
            entries(documents, document, each, region, marks, ids),
        ),
    };
    failures
        .into_iter()
        .map(|failure| {
            format!(
                "{} row {} case {}: document {}: {failure}",
                row.table,
                row.index,
                shown(&row.case),
                shown(document)
            )
        })
        .collect()
}

fn words(region: Result<Found, String>, keys: &Keys) -> Vec<String> {
    let region = match region {
        Ok(region) => region,
        Err(failure) => return vec![failure],
    };
    let Keys {
        within,
        out,
        count,
        equals,
        order,
        starts,
        ends,
        nonempty,
    } = keys;
    let mut failures = Vec::new();
    let text = match &region {
        Found::Text(reading) => Some(reading),
        Found::Value(_) => None,
    };
    let textual = |key: &str, mark: &str| format!("key {key} {mark:?}: the region is no text");
    if *nonempty {
        match text {
            Some(reading) if !reading.text().is_empty() => {}
            Some(_) => failures.push("key nonempty: the region is empty".to_owned()),
            None => failures.push("key nonempty: the region is no text".to_owned()),
        }
    }
    for mark in within {
        match contains(&region, mark) {
            Ok(true) => {}
            Ok(false) if present(&region, mark) == Ok(true) => {
                failures.push(format!("key in {mark:?}: {VEILED}"));
            }
            Ok(false) => failures.push(format!("key in {mark:?}: absent from the region")),
            Err(failure) => failures.push(format!("key in {mark:?}: {failure}")),
        }
    }
    for mark in out {
        match present(&region, mark) {
            Ok(false) => {}
            Ok(true) => failures.push(format!("key out {mark:?}: present in the region")),
            Err(failure) => failures.push(format!("key out {mark:?}: {failure}")),
        }
    }
    for (mark, asked) in count {
        match text.map(|reading| reading.count(mark)) {
            Some(stands) if stands == *asked => {}
            Some(stands) => failures.push(format!(
                "key count {mark:?}: stands {stands} times, and {asked} are asked"
            )),
            None => failures.push(textual("count", mark)),
        }
    }
    if let Some(asked) = equals {
        let found = match &region {
            Found::Text(reading) => Value::String(Text::from(reading.text())),
            Found::Value(value) => value.clone(),
        };
        if !python::equal(&found, asked) {
            failures.push(format!(
                "key equals {}: the region is {}",
                json::line(asked),
                shortened(&json::line(&found))
            ));
        } else if text.is_some_and(|reading| !reading.shown()) {
            failures.push(format!("key equals {}: {VEILED_WHOLE}", json::line(asked)));
        }
    }
    let mut last: Option<(usize, &str)> = None;
    for mark in order {
        match text.map(|reading| reading.find(mark)) {
            None => failures.push(textual("order", mark)),
            Some(None) => failures.push(format!("key order {mark:?}: absent from the region")),
            Some(Some(at)) => {
                if let Some((before, earlier)) = last
                    && at <= before
                {
                    failures.push(format!(
                        "key order {mark:?}: stands at {at}, and {earlier:?} stands at {before}"
                    ));
                }
                last = Some((at, mark));
            }
        }
    }
    let starting: fn(&Reading, &str) -> bool = Reading::starts_with;
    let ending: fn(&Reading, &str) -> bool = Reading::ends_with;
    let edges = [("starts", starts, starting), ("ends", ends, ending)];
    for (key, mark, holds) in edges {
        let Some(mark) = mark else { continue };
        match text {
            Some(reading) if holds(reading, mark) => {}
            Some(reading) => failures.push(format!(
                "key {key} {mark:?}: the region is {:?}",
                shortened(reading.text())
            )),
            None => failures.push(textual(key, mark)),
        }
    }
    failures
}

fn shortened(text: &str) -> String {
    if text.chars().count() <= 120 {
        return text.to_owned();
    }
    let head: String = text.chars().take(60).collect();
    let tail: Vec<char> = text.chars().rev().take(60).collect();
    format!("{head} ... {}", tail.iter().rev().collect::<String>())
}

/// What an `in` key reports for a mark whose every place in the region stands veiled: inside a
/// literal's content, a link's destination or a fence's info string.
const VEILED: &str = "stands in the region only inside a literal's content, a link's destination or a \
                      fence's info string";

const VEILED_WHOLE: &str = "the region stands inside a literal's content, a link's destination or a fence's \
                            info string alone";

/// `contains` is `true` where a place of `mark` in a text region holds, and where a list holds an
/// element equal to `mark` or an object holds it as a key.
fn contains(region: &Found, mark: &str) -> Result<bool, String> {
    match region {
        Found::Text(reading) => Ok(reading.find(mark).is_some()),
        region => present(region, mark),
    }
}

/// `present` is `true` where a text region holds `mark` at any place, a veiled one included, and
/// where a list holds an element equal to `mark` or an object holds it as a key.
fn present(region: &Found, mark: &str) -> Result<bool, String> {
    match region {
        Found::Text(reading) => Ok(reading.text().contains(mark)),
        Found::Value(Value::Array(items)) => {
            let mark = Value::String(Text::from(mark));
            Ok(items.iter().any(|item| python::same(item, &mark)))
        }
        Found::Value(Value::Object(object)) => Ok(object.get(mark).is_some()),
        Found::Value(_) => Err("the region is no text, list or object".to_owned()),
    }
}

fn entries(
    documents: &mut Documents<'_>,
    document: &str,
    each: &[Step],
    region: &[Cut],
    marks: &[String],
    ids: &[String],
) -> Vec<String> {
    let each = Cut::Member(each.to_vec());
    if let Err(failure) = &documents.get(document).text {
        return vec![failure.clone()];
    }
    let items = match documents.region(document, std::slice::from_ref(&each)) {
        Ok(Found::Value(Value::Array(items))) => items,
        Ok(_) => return vec![format!("each {each}: the region is no list")],
        Err(failure) => return vec![format!("each {failure}")],
    };
    let (mut holding, mut failures, mut given) = (Vec::new(), Vec::new(), 0);
    for (at, item) in items.iter().enumerate() {
        let Value::Object(object) = item else {
            failures.push(format!("each {each}: element {at} is no object"));
            continue;
        };
        let found = match cut_element(item, region) {
            Ok(found) => found,
            Err(failure) if failure.fault == Fault::Surrogate => {
                failures.push(format!("each {each}: element {at}: {}", failure.line));
                continue;
            }
            Err(_) => continue,
        };
        given += 1;
        let mut holds = true;
        for mark in marks {
            match contains(&found, mark) {
                Ok(true) => {}
                Ok(false) => holds = false,
                Err(failure) => {
                    holds = false;
                    failures.push(format!(
                        "each {each}: element {at}: key in {mark:?}: {failure}"
                    ));
                }
            }
        }
        if holds {
            match object.get("id").and_then(|id| match id {
                Value::String(id) => id.to_str(),
                _ => None,
            }) {
                Some(id) => holding.push(id.to_owned()),
                None => failures.push(format!(
                    "each {each}: element {at} holds every mark and has no text id"
                )),
            }
        }
    }
    if failures.is_empty() && !items.is_empty() && given == 0 {
        let region: Vec<String> = region.iter().map(ToString::to_string).collect();
        failures.push(format!(
            "region [{}]: no element of the list gives it",
            region.join(", ")
        ));
    }
    if failures.is_empty() && holding != ids {
        failures.push(format!(
            "key ids {ids:?}: the elements that hold every mark of in {marks:?} are {holding:?}"
        ));
    }
    failures
}
