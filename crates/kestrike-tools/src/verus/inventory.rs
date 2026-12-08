//! [`check_inventory`] checks the trust inventory `verification/verus/inventory.json` under a top
//! against the declaration and the sources the declaration and the inventory name, and returns the
//! refusal of the first step that fails. [`check_inventory`] reads each file once: a digested file's
//! bytes give its digest, a trusted row's quoted text and its scanned text, and the declaration and
//! the inventory give their digests from the file contents [`read_document`] retains. A trusted row's
//! span and an escape's place count code points of the decoded text.

use std::collections::{HashMap, HashSet};
use std::ffi::{OsStr, OsString};
use std::fs::File;
use std::io::{self, Read};
use std::os::unix::ffi::OsStrExt;
use std::path::{Path, PathBuf};
use std::sync::LazyLock;

use regex::Regex;

use super::declaration::{check_declaration, source_names};
use super::modules::{Sources, check_items};
use crate::classes::{SPACE, compiled};
use crate::genmc::refusal::{Error, parse_json, tool_failure};
use crate::genmc::sources::walk;
use crate::json::{Object, Value};
use crate::ownership::{Opened, PathError, open_regular};
use crate::paths::{parts_os, resolve};
use crate::python::{WORD, hexdigest, is_word, repr};
use crate::rust_text::{NotUtf8, Unreadable, code_text, source_decoded, source_text};
use crate::text::{Text, newlines, strip_str};

const INVENTORY: &str = "verification/verus/inventory.json";
const SRC: &str = "verification/verus/src";
const CLASSES: [&str; 4] = ["verified", "trusted", "excluded", "tested"];

/// `ESCAPE` matches the eight candidate escape forms; [`escapes`] checks their word boundaries.
static ESCAPE: LazyLock<Regex> = LazyLock::new(|| {
    compiled(&format!(
        r"(?:admit|assume|assume_termination|external_body|exec_spec_unverified){SPACE}*[!(\[\])]|assume_specification|verifier{SPACE}*(?:::|\(){SPACE}*external|verus_verify{SPACE}*\({SPACE}*external|axiom{SPACE}+fn|inline_air_stmt|externals_available_without_declaration|not{SPACE}*\({SPACE}*verus_keep_ghost"
    ))
});

/// `BOUNDED` matches the whole text of each of the five escape forms that end at a word boundary.
static BOUNDED: LazyLock<Regex> = LazyLock::new(|| {
    compiled(&format!(
        r"\A(?:assume_specification|axiom{SPACE}+fn|inline_air_stmt|externals_available_without_declaration|not{SPACE}*\({SPACE}*verus_keep_ghost)\z"
    ))
});

/// `STRICT` matches a strict form at the start of the text, followed by a code point outside [`WORD`]
/// or by the text's end. The class consumes that code point.
static STRICT: LazyLock<Regex> = LazyLock::new(|| {
    let word = &*WORD;
    compiled(&format!(
        r"\A(?:(?:verifier{SPACE}*(?:::|\()|verus_verify{SPACE}*\(){SPACE}*)?(?:admit|assume|external_body|assume_specification|assume_termination|externals_available_without_declaration|axiom{SPACE}+fn|external_fn_specification)(?:[^{word}]|\z)"
    ))
});

/// A JSON document parsed from one read of its file, with that read's text and whether the opened
/// descriptor was a regular file.
pub struct Document {
    path: PathBuf,
    value: Value,
    regular: bool,
    text: String,
}

impl Document {
    pub fn value(&self) -> &Value {
        &self.value
    }
}

/// `read_document` opens `path`, following links, reads it whole as UTF-8 and parses its text with each
/// `\r\n` and lone `\r` read as `\n`.
///
/// # Errors
///
/// `read_document` returns [`Error::Runtime`] for nesting past the reader's depth or past [`NESTING`],
/// and the tool failure
/// `unreadable <path>: <words>` for a failed open or read, bytes outside UTF-8 and other JSON the reader
/// refuses.
pub fn read_document(path: &Path) -> Result<Document, Error> {
    let unreadable = |words: String| {
        tool_failure(format!(
            "unreadable {}: {words}",
            Text::from_os(path.as_os_str())
        ))
    };
    let read = || -> io::Result<(bool, String)> {
        let mut file = File::open(path)?;
        let regular = file.metadata()?.is_file();
        let mut text = String::new();
        file.read_to_string(&mut text)?;
        Ok((regular, text))
    };
    let (regular, text) = read().map_err(|error| unreadable(error.to_string()))?;
    let value = match parse_json(&newlines(text.clone())) {
        Err(Error::Value(words)) => return Err(unreadable(words)),
        parsed => parsed?,
    };
    nested_within(&value, path)?;
    Ok(Document {
        path: path.to_path_buf(),
        value,
        regular,
        text,
    })
}

/// `NESTING` is the Verus judge's bound on the nesting of arrays and objects in a document it reads,
/// the same value as the bound on the declaration of the judge's `identity` word.
const NESTING: usize = 256;

/// `nested_within` counts the outermost array or object of `value`, read from `path`, as level 1.
///
/// # Errors
///
/// `nested_within` returns [`Error::Runtime`] with `<path> nests deeper than 256 levels` where an
/// array or an object stands deeper than [`NESTING`] levels.
fn nested_within(value: &Value, path: &Path) -> Result<(), Error> {
    let mut open = vec![(value, 1_usize)];
    while let Some((value, level)) = open.pop() {
        if matches!(value, Value::Array(_) | Value::Object(_)) && level > NESTING {
            return Err(Error::Runtime(format!(
                "{} nests deeper than {NESTING} levels",
                Text::from_os(path.as_os_str())
            )));
        }
        match value {
            Value::Array(items) => open.extend(items.iter().map(|item| (item, level + 1))),
            Value::Object(members) => {
                open.extend(members.iter().map(|(_, member)| (member, level + 1)));
            }
            _ => {}
        }
    }
    Ok(())
}

/// `joined` joins `name` to `top` as a pure POSIX path: an absolute `name` replaces `top`, two leading
/// slashes stay as `//`, and empty and `.` components drop.
fn joined(top: &Path, name: &OsStr) -> PathBuf {
    let (root, names) = parts_os(name.as_bytes());
    let mut path = if root.is_empty() {
        top.to_path_buf()
    } else {
        PathBuf::from(OsStr::from_bytes(root))
    };
    path.extend(names.into_iter().map(OsStr::from_bytes));
    path
}

/// `named` is [`joined`] for a name of the declaration or the inventory.
///
/// # Errors
///
/// `named` returns [`Error::Value`] for a name that holds a surrogate outside U+DC80 to U+DCFF, which
/// encodes to no bytes.
fn named(top: &Path, name: &Text) -> Result<PathBuf, Error> {
    let bytes = name
        .to_os()
        .ok_or_else(|| Error::Value(format!("{} names no file", name.repr())))?;
    Ok(joined(top, &bytes))
}

/// `os` reads a lookup's error of kind [`io::ErrorKind::Other`], a link loop at a resolved path or
/// directories nested past the walk's depth, as [`Error::Runtime`], and every other error as
/// [`Error::Os`].
fn os(error: io::Error) -> Error {
    match error.kind() {
        io::ErrorKind::Other => Error::Runtime(error.to_string()),
        _ => Error::Os(error),
    }
}

fn opened(error: PathError) -> Error {
    Error::Os(io::Error::new(error.error().kind(), error))
}

/// `scanned_sources` returns every entry under `verification/verus/src` whose name ends in `.rs`, a
/// directory or a link among them, sorted component by component with each component compared by the
/// code points of [`Text::from_os`], and then each name of the declaration's `sources` joined to `top`,
/// in the order of the sorted names. A name the declaration lists twice stands twice.
///
/// # Errors
///
/// `scanned_sources` returns the errors of [`walk`] through [`os`] and of [`named`].
pub fn scanned_sources(top: &Path, expected: &Value) -> Result<Vec<PathBuf>, Error> {
    let mut paths: Vec<PathBuf> = walk(&top.join(SRC))
        .map_err(os)?
        .into_iter()
        .filter(|path| path.as_os_str().as_bytes().ends_with(b".rs"))
        .collect();
    paths.sort_by_cached_key(|path| {
        path.components()
            .map(|part| Text::from_os(part.as_os_str()))
            .collect::<Vec<Text>>()
    });
    let mut names = source_names(expected).unwrap_or_default();
    names.sort();
    for name in names {
        paths.push(named(top, name)?);
    }
    Ok(paths)
}

/// `source_digests` returns the `sources` map of `inventory`, which [`shape`] admits.
///
/// # Errors
///
/// `source_digests` returns a tool failure where the inventory fails [`shape`], a malformed row
/// included.
pub fn source_digests(inventory: &Document) -> Result<&Object, Error> {
    Ok(shape(inventory.value())?.0)
}

/// `shape` returns the inventory's `sources` and `rows` where it is an object whose `sources` is an
/// object of strings and whose `rows` is an array, each row an object with string `item`, `class` and
/// `source` members and, where present, a string `text`.
///
/// # Errors
///
/// `shape` returns a tool failure for the inventory or for the first row of another shape.
fn shape(inventory: &Value) -> Result<(&Object, Vec<Row<'_>>), Error> {
    let (digests, rows) = match inventory {
        Value::Object(inventory) => (inventory.get("sources"), inventory.get("rows")),
        _ => (None, None),
    };
    let (Some(Value::Object(digests)), Some(Value::Array(rows))) = (digests, rows) else {
        return Err(unshaped());
    };
    if !digests
        .iter()
        .all(|(_, digest)| matches!(digest, Value::String(_)))
    {
        return Err(unshaped());
    }
    let rows = rows.iter().map(|row| {
        let text = |key: &str| match row {
            Value::Object(fields) => match fields.get(key) {
                Some(Value::String(text)) => Some(Some(text)),
                None if key == "text" => Some(None),
                _ => None,
            },
            _ => None,
        };
        match (text("item"), text("class"), text("source"), text("text")) {
            (Some(Some(item)), Some(Some(class)), Some(Some(source)), Some(quote)) => Ok(Row {
                item,
                class,
                source,
                quote,
            }),
            _ => Err(tool_failure(format!(
                "inventory row {} needs string item, class and source fields and a string text",
                repr(row)
            ))),
        }
    });
    Ok((digests, rows.collect::<Result<_, _>>()?))
}

struct Row<'v> {
    item: &'v Text,
    class: &'v Text,
    source: &'v Text,
    quote: Option<&'v Text>,
}

fn unshaped() -> Error {
    tool_failure("the inventory needs a sources map of digests and a rows list".to_owned())
}

/// `Texts` maps each source path read so far to the source's text or its [`NotUtf8`] refusal.
type Texts = HashMap<OsString, Result<String, NotUtf8>>;

pub fn check_inventory(top: &Path, declaration: &Document) -> Result<(), Error> {
    let expected = declaration.value();
    check_declaration(expected)?;
    let inventory = read_document(&top.join(INVENTORY))?;
    let (digests, rows) = shape(inventory.value())?;
    let tests = match expected {
        Value::Object(declared) => declared.get("tests"),
        _ => None,
    };
    let (Some(names), Some(Value::Object(tests))) = (source_names(expected), tests) else {
        unreachable!("check_declaration admits a list of sources and an object of tests alone");
    };
    if let Some(name) = names
        .into_iter()
        .filter(|name| digests.get_text(name).is_none())
        .min()
    {
        return Err(tool_failure(format!(
            "the declaration declares {name}, which the inventory does not digest"
        )));
    }
    let sources: HashSet<&Text> = rows.iter().map(|row| row.source).collect();
    if let Some(name) = digests
        .iter()
        .map(|(name, _)| name)
        .filter(|name| !sources.contains(name))
        .min()
    {
        return Err(tool_failure(format!(
            "the inventory digests {name}, which no row names"
        )));
    }
    let mut texts = digested(top, digests, &[declaration, &inventory])?;
    let spans = trusted(top, digests, &rows, &mut texts)?;
    let mut scanned = Sources::new();
    for path in scanned_sources(top, expected)? {
        let text = text(&mut texts, &path)?;
        let resolved = resolve(&path).map_err(os)?.into_os_string();
        let code = code_text(text, &path).map_err(|error| tool_failure(error.to_string()))?;
        let quotes = spans.get(&resolved).map_or(&[][..], Vec::as_slice);
        if let Some((start, quoted)) = escape(&code, quotes) {
            let number = code[..start].matches('\n').count() + 1;
            let line = strip_str(text.split('\n').nth(number - 1).unwrap_or_default());
            let words = if quoted {
                "matches a form strict mode rejects, which no trusted row may exempt"
            } else {
                "escapes verification outside the trust inventory"
            };
            return Err(tool_failure(format!(
                "{}:{number} {words}: {line}",
                Text::from_os(path.as_os_str())
            )));
        }
        scanned.insert(Text::from_os(&resolved), code);
    }
    check_items(top, tests, &scanned)
}

/// `digested` checks, in the order of the names of `digests`, that each name joins `top` at a regular
/// file whose SHA-256 matches its digest. The returned `Texts` maps each path read to its decoded text
/// or its [`NotUtf8`] refusal. A document of `documents` read from a regular file gives its bytes to
/// the name that joins `top` at its path.
///
/// # Errors
///
/// `digested` returns the refusal `inventory source <name> changed since its digest was reviewed` for
/// the first name that fails, and [`Error::Os`] for a failed lookup, open or read.
fn digested(top: &Path, digests: &Object, documents: &[&Document]) -> Result<Texts, Error> {
    let mut read: HashMap<OsString, Vec<u8>> = documents
        .iter()
        .filter(|document| document.regular)
        .map(|document| {
            let bytes = document.text.as_bytes().to_vec();
            (document.path.clone().into_os_string(), bytes)
        })
        .collect();
    let mut names: Vec<&(Text, Value)> = digests.iter().collect();
    names.sort_by(|(left, _), (right, _)| left.cmp(right));
    for (name, digest) in names {
        let changed = || {
            tool_failure(format!(
                "inventory source {name} changed since its digest was reviewed"
            ))
        };
        let Ok(path) = named(top, name) else {
            return Err(changed());
        };
        let key = path.clone().into_os_string();
        if !read.contains_key(&key) {
            let Opened::File(mut file) = open_regular(&path).map_err(opened)? else {
                return Err(changed());
            };
            let mut bytes = Vec::new();
            file.read_to_end(&mut bytes)
                .map_err(|error| opened(PathError::new(&path, error)))?;
            read.insert(key.clone(), bytes);
        }
        let held = hexdigest(&read[&key]);
        if !matches!(digest, Value::String(digest) if *digest == held.as_str()) {
            return Err(changed());
        }
    }
    Ok(read
        .into_iter()
        .map(|(path, bytes)| {
            let text = source_decoded(Path::new(&path), bytes);
            (path, text)
        })
        .collect())
}

/// `trusted` checks each row in order, that its class is one of [`CLASSES`] and its source has a digest,
/// and returns the span of each `trusted` row under its source's resolved path: the one occurrence of
/// the row's `text` in its source's text, in code points.
///
/// # Errors
///
/// `trusted` returns the refusal of the first row that fails, a source's [`NotUtf8`] refusal, and the
/// errors of [`resolve`] through [`os`].
fn trusted(
    top: &Path,
    digests: &Object,
    rows: &[Row<'_>],
    texts: &mut Texts,
) -> Result<HashMap<OsString, Vec<(usize, usize)>>, Error> {
    let mut spans: HashMap<OsString, Vec<(usize, usize)>> = HashMap::new();
    for row in rows {
        let (item, class, source) = (row.item, row.class, row.source);
        if !CLASSES.iter().any(|known| *class == *known) {
            return Err(tool_failure(format!(
                "inventory row {item} has class {}",
                class.repr()
            )));
        }
        if digests.get_text(source).is_none() {
            return Err(tool_failure(format!(
                "inventory row {item} names {source}, which the inventory does not digest"
            )));
        }
        if *class != "trusted" {
            continue;
        }
        let path = named(top, source)?;
        let body = text(texts, &path)?;
        let quote = row
            .quote
            .and_then(Text::to_str)
            .filter(|quote| !quote.is_empty());
        let mut found = quote
            .into_iter()
            .flat_map(|quote| body.match_indices(quote));
        let first = found.next();
        let count = usize::from(first.is_some()) + found.count();
        let Some((at, quote)) = first.filter(|_| count == 1) else {
            return Err(tool_failure(if count == 0 {
                format!("trusted row {item} quotes text absent from {source}")
            } else {
                format!(
                    "trusted row {item} quotes text that occurs {count} times in {source}, so it names no one item"
                )
            }));
        };
        let start = body[..at].chars().count();
        let end = start + quote.chars().count();
        spans
            .entry(resolve(&path).map_err(os)?.into_os_string())
            .or_default()
            .push((start, end));
    }
    Ok(spans)
}

/// `text` returns the text `texts` holds for `path`, reading the file by [`source_text`] where `texts`
/// holds none.
///
/// # Errors
///
/// `text` reports a [`NotUtf8`] refusal through `tool_failure` and returns [`Error::Os`] for a failed
/// open or read.
fn text<'t>(texts: &'t mut Texts, path: &Path) -> Result<&'t str, Error> {
    if !texts.contains_key(path.as_os_str()) {
        let read = match source_text(path) {
            Ok(text) => Ok(text),
            Err(Unreadable::NotUtf8(refusal)) => Err(refusal),
            Err(Unreadable::Io(error)) => return Err(opened(error)),
        };
        texts.insert(path.as_os_str().to_owned(), read);
    }
    match &texts[path.as_os_str()] {
        Ok(text) => Ok(text),
        Err(refusal) => Err(tool_failure(refusal.to_string())),
    }
}

/// `escape` returns the byte offset of the first escape [`escapes`] finds in `code` that stands outside
/// every span of `spans` or that `STRICT` matches at its start, with whether a span holds it. `spans`
/// holds code-point offsets, which `escape` compares with each escape's range in code points.
fn escape(code: &str, spans: &[(usize, usize)]) -> Option<(usize, bool)> {
    if spans.is_empty() {
        return escapes(code).next().map(|(start, _)| (start, false));
    }
    let (mut byte, mut point) = (0, 0);
    for (start, end) in escapes(code) {
        point += code[byte..start].chars().count();
        byte = start;
        let last = point + code[start..end].chars().count();
        let quoted = spans.iter().any(|&(from, to)| from <= point && last <= to);
        if !quoted || STRICT.is_match(&code[start..]) {
            return Some((start, quoted));
        }
    }
    None
}

/// `escapes` yields the byte range of each match of [`ESCAPE`] in `code`, left to right, each search
/// starting behind the previous match. A match stands where the code point ahead of it is absent or
/// outside [`is_word`] and, for a [`BOUNDED`] form, the code point behind it too; the search resumes one
/// code point behind the start of every other match.
fn escapes(code: &str) -> impl Iterator<Item = (usize, usize)> + '_ {
    let mut at = 0;
    std::iter::from_fn(move || {
        while let Some(found) = ESCAPE.find_at(code, at) {
            let (start, end) = (found.start(), found.end());
            let ahead = code[..start].chars().next_back().is_some_and(is_word);
            let behind =
                BOUNDED.is_match(found.as_str()) && code[end..].chars().next().is_some_and(is_word);
            if !ahead && !behind {
                at = end;
                return Some((start, end));
            }
            at = start + code[start..].chars().next().map_or(1, char::len_utf8);
        }
        None
    })
}

#[cfg(test)]
#[path = "inventory_tests.rs"]
mod tests;
