//! The row check holds a word row's keys and an entries row's `ids` against the row's document. A
//! failure line names the table, the row's index, its case, the document, the cut or key and the word,
//! identifying the row to edit after a document change.

use std::cell::OnceCell;
use std::collections::HashMap;
use std::path::{Component, Path};

use kestrike_tools::json::{self, Value};
use kestrike_tools::python;
use kestrike_tools::readiness::{self, Block};
use kestrike_tools::text::{self, Text};

use super::cuts::{Cut, Fault, Region, Step, cut_all, cut_element};
use super::read::{Form, Keys, Row, read_file};
use super::{shown, top};

/// `document` applies [`without_comments`] to the text from [`source`]. A row's cuts and keys read
/// the result.
///
/// # Errors
///
/// `document` returns the errors of [`source`] and of [`without_comments`].
pub(crate) fn document(path: &str) -> Result<String, String> {
    document_in(&top(), path)
}

/// `source` reads `path` relative to the tree's top as UTF-8 and normalizes `\r\n` and `\r` to
/// `\n`. `source` preserves Markdown comments for the judge.
///
/// # Errors
///
/// `source` returns `Err` for an absolute path, a `..` component, a non-regular file and invalid
/// UTF-8.
pub(crate) fn source(path: &str) -> Result<String, String> {
    source_in(&top(), path)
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
    read_file(&root.join(relative)).map(text::newlines)
}

pub(super) fn document_in(root: &Path, path: &str) -> Result<String, String> {
    source_in(root, path).and_then(|text| without_comments(path, text))
}

/// A form of a line outside a fenced block that refuses its Markdown document.
#[derive(Clone, Copy)]
enum Refused {
    Nested,
    Raw,
    Beside,
    Trailing,
}

impl Refused {
    fn words(self) -> &'static str {
        match self {
            Self::Nested => {
                "starts with a fence run that opens no fence the reader takes; the reader takes a \
                 fence whose run starts its line behind at most three spaces"
            }
            Self::Raw => {
                "holds the tag of an element whose content a page shows as text, comment \
                 markers included; the reader follows no HTML element, and a document that \
                 needs the tag's characters writes them inside a fenced block"
            }
            Self::Beside => {
                "holds a comment's opener beside other text, behind an indentation of four or \
                 more columns, or behind a marker; a comment stands on lines of its own, \
                 starting behind at most three spaces, and a document that needs the literal \
                 opener writes it inside a fenced block"
            }
            Self::Trailing => {
                "holds text after the closer of a comment block, or `--!>`, which closes a \
                 comment on the page; a comment stands on lines of its own and closes with \
                 `-->` at its line's end"
            }
        }
    }
}

/// `led` returns `line` after its leading spaces, tabs, `>` and list markers. A list marker is
/// `-`, `+`, `*`, or one to nine digits and `.` or `)`, with a space or a tab after it.
fn led(line: &str) -> &str {
    let mut rest = line;
    loop {
        rest = rest.trim_start_matches([' ', '\t', '>']);
        let number = rest.trim_start_matches(|digit: char| digit.is_ascii_digit());
        let marker = if (1..=9).contains(&(rest.len() - number.len())) {
            number.strip_prefix(['.', ')'])
        } else {
            rest.strip_prefix(['-', '+', '*'])
        };
        match marker {
            Some(item) if item.starts_with([' ', '\t']) => rest = item,
            _ => return rest,
        }
    }
}

/// A page shows the content of each of these elements as text, comment markers included.
const RAW: [&str; 3] = ["<textarea", "<xmp", "<plaintext"];

/// `raw` returns whether `line` holds an opening tag of [`RAW`] in any case: the tag's name with a
/// space, a tab, a form feed, `/`, `>` or the line's end after it.
fn raw(line: &str) -> bool {
    let lower = line.to_ascii_lowercase();
    RAW.iter().any(|tag| {
        lower.match_indices(tag).any(|(at, _)| {
            matches!(
                lower[at + tag.len()..].chars().next(),
                None | Some(' ' | '\t' | '\x0c' | '/' | '>')
            )
        })
    })
}

/// An HTML parser closes a comment at each of these, which [`readiness::blocked`] and
/// [`readiness::uncommented`] read as text of the comment.
const ABRUPT: [&str; 3] = ["<!-->", "<!--->", "--!>"];

/// `kept_line` returns `Some(line)` for a `line` outside every block that holds no `<!--`, and
/// `None` for a comment line: a line that starts with `<!--` behind at most three spaces, holds
/// no text of [`ABRUPT`], and that [`readiness::uncommented`] leaves with spaces and tabs alone.
///
/// # Errors
///
/// `kept_line` returns `Nested` where the text that [`led`] returns for the line starts with three
/// backticks or three tildes, `Raw` where [`raw`] holds for the line, and `Beside` for every other
/// line that holds `<!--` and is no comment line.
fn kept_line(line: &str) -> Result<Option<&str>, Refused> {
    let lead = led(line);
    if lead.starts_with("```") || lead.starts_with("~~~") {
        return Err(Refused::Nested);
    }
    if raw(line) {
        return Err(Refused::Raw);
    }
    if !line.contains("<!--") {
        return Ok(Some(line));
    }
    let comment = line.trim_start_matches(' ');
    let alone = line.len() - comment.len() <= 3
        && comment.starts_with("<!--")
        && !ABRUPT.iter().any(|closer| line.contains(closer))
        && readiness::uncommented(line)
            .trim_matches([' ', '\t'])
            .is_empty();
    if alone {
        Ok(None)
    } else {
        Err(Refused::Beside)
    }
}

/// For a `path` that ends in `.md`, `without_comments` drops each line of `text` that
/// [`readiness::blocked`] places in a comment block and each comment line of [`kept_line`] outside
/// a block. Each line of a fenced block and each other line stays as written with its line feed.
/// A fenced block is one that [`readiness::blocked`] reads: where it holds a fence open after the
/// page's end of it, as after a list item whose fence no marker line closes, those lines stay as
/// written, a comment among them. For every other `path` it returns `text` unchanged. `text` ends
/// its lines with line feeds.
///
/// # Errors
///
/// The error names a line by its number in `text`, counted from 1, with the words of its
/// [`Refused`] form: a form that [`kept_line`] returns for a line outside a block, `Raw` for a
/// line of a comment block that [`raw`] holds for, and `Trailing` for a line of a comment block
/// that holds `--!>` or more than spaces and tabs after its first `-->`.
pub(crate) fn without_comments(path: &str, text: String) -> Result<String, String> {
    if !path.ends_with(".md") {
        return Ok(text);
    }
    let lines = readiness::blocked(&text);
    let last = lines.len().saturating_sub(1);
    let mut shown = String::with_capacity(text.len());
    for (number, line, block) in lines {
        let refused = |form: Refused| format!("line {} {}", number + 1, form.words());
        match block {
            Some(Block::Fence) => shown.push_str(line),
            Some(Block::Comment) => {
                if raw(line) {
                    return Err(refused(Refused::Raw));
                }
                let tail = line.split_once("-->").map_or("", |(_, tail)| tail);
                if line.contains(ABRUPT[2]) || !tail.trim_matches([' ', '\t']).is_empty() {
                    return Err(refused(Refused::Trailing));
                }
                continue;
            }
            None => match kept_line(line).map_err(refused)? {
                Some(kept) => shown.push_str(kept),
                None => continue,
            },
        }
        if number < last {
            shown.push('\n');
        }
    }
    Ok(shown)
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
