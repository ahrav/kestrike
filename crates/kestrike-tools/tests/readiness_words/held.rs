//! The row check holds a word row's keys and an entries row's `ids` against the row's document. A
//! failure line names the table, the row's index, its case, the document, the cut or key and the word,
//! identifying the row to edit after a document change.

use std::cell::OnceCell;
use std::collections::HashMap;
use std::path::{Component, Path};

use kestrike_tools::json::{self, Value};
use kestrike_tools::python;
use kestrike_tools::text::{self, Text};

use super::cuts::{Cut, Fault, Region, Step, cut_all, cut_element};
use super::read::{Form, Keys, Row, read_file};
use super::{shown, top};

/// `document` reads `path` relative to the tree's top as UTF-8, normalizes `\r\n` and `\r` to
/// `\n`, and returns the text as [`without_comments`] returns it. A row's cuts and keys read the
/// result.
///
/// # Errors
///
/// `document` returns `Err` for an absolute path, a `..` component, a non-regular file, invalid
/// UTF-8, and the refusal of [`without_comments`].
pub(crate) fn document(path: &str) -> Result<String, String> {
    document_in(&top(), path)
}

pub(super) fn document_in(root: &Path, path: &str) -> Result<String, String> {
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
    let text = read_file(&root.join(relative)).map(text::newlines)?;
    without_comments(path, text)
}

/// `without_comments` returns `text` as it stands: for a `path` that does not end in `.md`, and
/// for a Markdown `text` that holds no `<!--`. The reader removes nothing from a document, so each
/// row reads the lines the file holds, and a Markdown document holds no text that a rendered page
/// hides in a comment.
///
/// # Errors
///
/// For a `path` that ends in `.md` whose `text` holds `<!--`, inside a fenced block or outside
/// one, the error names the first line that holds it, counted from 1. `text` ends its lines with
/// line feeds.
pub(crate) fn without_comments(path: &str, text: String) -> Result<String, String> {
    if !path.ends_with(".md") {
        return Ok(text);
    }
    match text.find("<!--") {
        None => Ok(text),
        Some(at) => Err(format!(
            "line {} holds `<!--`; a Markdown document that the word tables read holds no HTML \
             comment and no comment opener, inside a fenced block or outside one, so the writer \
             takes it out of the document",
            text[..at].matches('\n').count() + 1
        )),
    }
}

struct Read {
    text: Result<String, String>,
    parsed: OnceCell<Result<Value, String>>,
}

impl Read {
    fn parsed(&self) -> Result<&Value, String> {
        let text = self.text.as_ref().map_err(Clone::clone)?;
        self.parsed
            .get_or_init(|| {
                json::parse_unique(text)
                    .map_err(|error| format!("the document is no JSON: {error}"))
            })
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
        self.read.entry(path.to_owned()).or_insert_with(|| Read {
            text: document_in(root, path),
            parsed: OnceCell::new(),
        })
    }

    /// When the first cut is `Cut::Member`, `region` applies the cuts to the document's cached JSON
    /// value; otherwise it applies them to the document's text.
    fn region(&mut self, path: &str, region: &[Cut]) -> Result<Region, String> {
        let read = self.get(path);
        let text = read.text.as_ref().map_err(Clone::clone)?;
        match region.first() {
            Some(first @ Cut::Member(_)) => {
                let value = read
                    .parsed()
                    .map_err(|reason| format!("{first}: {reason}"))?;
                cut_element(value, region).map_err(|failure| failure.line)
            }
            _ => cut_all(text, region),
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

fn words(region: Result<Region, String>, keys: &Keys) -> Vec<String> {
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
        Region::Text(text) => Some(text.as_str()),
        Region::Value(_) => None,
    };
    let textual = |key: &str, mark: &str| format!("key {key} {mark:?}: the region is no text");
    if *nonempty {
        match text {
            Some(text) if !text.is_empty() => {}
            Some(_) => failures.push("key nonempty: the region is empty".to_owned()),
            None => failures.push("key nonempty: the region is no text".to_owned()),
        }
    }
    for mark in within {
        match contains(&region, mark) {
            Ok(true) => {}
            Ok(false) => failures.push(format!("key in {mark:?}: absent from the region")),
            Err(failure) => failures.push(format!("key in {mark:?}: {failure}")),
        }
    }
    for mark in out {
        match contains(&region, mark) {
            Ok(false) => {}
            Ok(true) => failures.push(format!("key out {mark:?}: present in the region")),
            Err(failure) => failures.push(format!("key out {mark:?}: {failure}")),
        }
    }
    for (mark, asked) in count {
        match text.map(|text| text.matches(mark.as_str()).count()) {
            Some(stands) if stands == *asked => {}
            Some(stands) => failures.push(format!(
                "key count {mark:?}: stands {stands} times, and {asked} are asked"
            )),
            None => failures.push(textual("count", mark)),
        }
    }
    if let Some(asked) = equals {
        let found = match &region {
            Region::Text(text) => Value::String(Text::from(text.as_str())),
            Region::Value(value) => value.clone(),
        };
        if !python::equal(&found, asked) {
            failures.push(format!(
                "key equals {}: the region is {}",
                json::line(asked),
                shortened(&json::line(&found))
            ));
        }
    }
    let mut last: Option<(usize, &str)> = None;
    for mark in order {
        match text.map(|text| text.find(mark.as_str())) {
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
    let starting: fn(&str, &str) -> bool = |text, mark| text.starts_with(mark);
    let ending: fn(&str, &str) -> bool = |text, mark| text.ends_with(mark);
    let edges = [("starts", starts, starting), ("ends", ends, ending)];
    for (key, mark, holds) in edges {
        let Some(mark) = mark else { continue };
        match text {
            Some(text) if holds(text, mark) => {}
            Some(text) => failures.push(format!(
                "key {key} {mark:?}: the region is {:?}",
                shortened(text)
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

fn contains(region: &Region, mark: &str) -> Result<bool, String> {
    match region {
        Region::Text(text) => Ok(text.contains(mark)),
        Region::Value(Value::Array(items)) => {
            let mark = Value::String(Text::from(mark));
            Ok(items.iter().any(|item| python::same(item, &mark)))
        }
        Region::Value(Value::Object(object)) => Ok(object.get(mark).is_some()),
        Region::Value(_) => Err("the region is no text, list or object".to_owned()),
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
        Ok(Region::Value(Value::Array(items))) => items,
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
