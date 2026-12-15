//! [`check_inventory`] checks the trust inventory `verification/verus/inventory.json` under a top
//! against the declaration and the sources the declaration and the inventory name, and returns the
//! refusal of the first step that fails. [`check_inventory`] reads each joined path once: a digested
//! file's bytes give its digest, a trusted row's quoted text and its scanned text, and the declaration
//! and the inventory give their digests from the file contents [`read_document`] retains. A file
//! reached by two joined paths is read once for each. A trusted row's span and an escape's place count
//! code points of the decoded text, and spans and scanned texts are keyed by the resolved path as each
//! name spells it.

use std::borrow::Cow;
use std::collections::hash_map::Entry;
use std::collections::{HashMap, HashSet};
use std::ffi::{OsStr, OsString};
use std::fs::File;
use std::io::{self, Read};
use std::os::unix::ffi::OsStrExt;
use std::path::{Path, PathBuf};
use std::sync::LazyLock;

use regex::Regex;
use sha2::{Digest, Sha256};

use super::declaration::{NESTING, check_declaration, nesting, source_names};
use super::modules::{Sources, check_items};
use crate::classes::{SPACE, compiled};
use crate::fixtures::close;
use crate::genmc::refusal::{Error, parse_json, tool_failure};
use crate::genmc::sources::walk;
use crate::json::{Object, Value};
use crate::ownership::{Opened, open_regular};
use crate::paths::{parts_os, resolve_spelled_text};
use crate::python::{WORD, hex, hexdigest, is_word, repr};
use crate::rust_text::{NotUtf8, Unreadable, code_text, source_decoded, source_text};
use crate::text::{Text, newlines, strip_str};

pub(super) const DECLARATION: &str = "verification/verus/expected.json";
pub(super) const INVENTORY: &str = "verification/verus/inventory.json";
const SRC: &str = "verification/verus/src";
const CLASSES: [&str; 4] = ["verified", "trusted", "excluded", "tested"];

/// `ESCAPE` matches each candidate escape form, and [`escapes`] checks the word boundaries of a match.
/// Groups 1 and 2 capture the forms that also need a boundary behind them.
static ESCAPE: LazyLock<Regex> = LazyLock::new(|| {
    compiled(&format!(
        r"(?:admit|assume|assume_termination|external_body|exec_spec_unverified){SPACE}*[!(\[\])]|(assume_specification)|verifier{SPACE}*(?:::|\(){SPACE}*external|verus_verify{SPACE}*\({SPACE}*external|(axiom{SPACE}+fn|inline_air_stmt|externals_available_without_declaration|not{SPACE}*\({SPACE}*verus_keep_ghost)"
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

    pub(super) fn held(&self) -> Option<(OsString, Cow<'_, [u8]>)> {
        self.regular.then(|| {
            let bytes = Cow::Borrowed(self.text.as_bytes());
            (self.path.clone().into_os_string(), bytes)
        })
    }
}

/// `read_document` opens `path`, following links, reads it whole as UTF-8, parses the text with each
/// `\r\n` and lone `\r` read as `\n`, and then checks its nesting over the text.
///
/// # Errors
///
/// `read_document` returns the tool failure `unreadable <path>: <words>` for a failed open or read,
/// bytes outside UTF-8 and JSON the reader refuses, the reader's other errors, and then
/// [`Error::Runtime`] for an array or an object opened past [`NESTING`] levels.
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
        let mut bytes = Vec::new();
        blocks(&mut file, |block| bytes.extend_from_slice(block))?;
        let text = io::read_to_string(bytes.as_slice())?;
        close(file)?;
        Ok((regular, text))
    };
    let (regular, text) = read().map_err(|error| unreadable(error.to_string()))?;
    let value = match parse_json(&newlines(text.clone())) {
        Err(Error::Value(words)) => return Err(unreadable(words)),
        parsed => parsed?,
    };
    if nesting(&text) > NESTING {
        return Err(Error::Runtime(format!(
            "{} nests deeper than {NESTING} levels",
            Text::from_os(path.as_os_str())
        )));
    }
    Ok(Document {
        path: path.to_path_buf(),
        value,
        regular,
        text,
    })
}

/// `joined` joins `name` to `top` as a pure POSIX path: an absolute `name` replaces `top`, two leading
/// slashes stay as `//`, and empty and `.` components drop.
pub(super) fn joined(top: &Path, name: &OsStr) -> PathBuf {
    let (root, names) = parts_os(name.as_bytes());
    let mut path = if root.is_empty() {
        top.to_path_buf()
    } else {
        PathBuf::from(OsStr::from_bytes(root))
    };
    path.extend(names.into_iter().map(OsStr::from_bytes));
    path
}

/// `spelled` joins `name` to the text of `top` by the steps of [`joined`], with each kept component as
/// `name` spells it.
fn spelled(top: &Path, name: &Text) -> Text {
    let (root, _) = parts_os(name.as_bytes());
    let mut path = if root.is_empty() {
        Text::from_os(top.as_os_str())
    } else {
        Text::from_os(OsStr::from_bytes(root))
    };
    let slash = u32::from(b'/');
    let mut part = Text::new();
    for code in name.code_points().chain([slash]) {
        if code != slash {
            part.push_code_point(code).expect("a code point of a text");
            continue;
        }
        if !part.is_empty() && part != "." {
            if !path.is_empty() && !path.as_bytes().ends_with(b"/") {
                path.push_str("/");
            }
            path.push_text(&part);
        }
        part = Text::new();
    }
    path
}

/// A source a step reads: the path it opens, and that path as the walk decodes it or as the declaration
/// or the inventory spells it.
struct Source {
    path: PathBuf,
    spelled: Text,
}

/// `named` is [`spelled`] for a name of the declaration or the inventory, with the path it encodes to.
///
/// # Errors
///
/// `named` returns [`Error::Value`] for a name that holds a surrogate outside U+DC80 to U+DCFF, which
/// encodes to no bytes.
fn named(top: &Path, name: &Text) -> Result<Source, Error> {
    let spelled = spelled(top, name);
    let bytes = spelled
        .to_os()
        .ok_or_else(|| Error::Value(format!("{} names no file", name.repr())))?;
    Ok(Source {
        path: PathBuf::from(bytes),
        spelled,
    })
}

/// `os` reads a lookup's error of kind [`io::ErrorKind::Other`], a link loop at a resolved path or
/// directories nested past the walk's depth, as [`Error::Runtime`], and every other error as
/// [`Error::Os`].
pub(super) fn os(error: io::Error) -> Error {
    match error.kind() {
        io::ErrorKind::Other => Error::Runtime(error.to_string()),
        _ => Error::Os(error),
    }
}

/// `scanned_sources` returns every entry under `verification/verus/src` whose name ends in `.rs`, a
/// directory or a link among them, sorted component by component with each component compared by the
/// code points of [`Text::from_os`], and then each name of the declaration's `sources` joined to `top`,
/// in the order of the sorted names. A name the declaration lists twice stands twice. Each path comes
/// with its text: a walked path as [`Text::from_os`] decodes it, a declared one as [`spelled`] joins it.
///
/// # Errors
///
/// `scanned_sources` returns the errors of [`walk`] through [`os`] and of [`named`], and [`Error::Os`] under a link's path where the lookup of its target fails outside `ENOENT`, `ENOTDIR`, `EBADF` and `ELOOP`.
pub fn scanned_sources(top: &Path, expected: &Value) -> Result<Vec<(PathBuf, Text)>, Error> {
    Ok(sources(top, expected, false)?
        .into_iter()
        .map(|source| (source.path, source.spelled))
        .collect())
}

/// `encodable_sources` is [`scanned_sources`] over the declared names that [`named`] encodes to bytes.
///
/// # Errors
///
/// `encodable_sources` returns the errors of [`walk`] through [`os`].
pub(super) fn encodable_sources(
    top: &Path,
    expected: &Value,
) -> Result<Vec<(PathBuf, Text)>, Error> {
    Ok(sources(top, expected, true)?
        .into_iter()
        .map(|source| (source.path, source.spelled))
        .collect())
}

fn sources(top: &Path, expected: &Value, encodable: bool) -> Result<Vec<Source>, Error> {
    let walked = walk(&top.join(SRC)).map_err(os)?;
    for path in walked.iter().filter(|path| path.is_symlink()) {
        match std::fs::metadata(path).map_err(|error| (error.raw_os_error(), error)) {
            Err((Some(libc::ENOENT | libc::ENOTDIR | libc::EBADF | libc::ELOOP), _)) | Ok(_) => {}
            Err((_, error)) => {
                let shown = format!("{}: {error}", Text::from_os(path.as_os_str()));
                return Err(Error::Os(io::Error::new(error.kind(), shown)));
            }
        }
    }
    let mut found: Vec<Source> = walked
        .into_iter()
        .filter(|path| path.as_os_str().as_bytes().ends_with(b".rs"))
        .map(|path| Source {
            spelled: Text::from_os(path.as_os_str()),
            path,
        })
        .collect();
    found.sort_by_cached_key(|source| {
        source
            .path
            .components()
            .map(|part| Text::from_os(part.as_os_str()))
            .collect::<Vec<Text>>()
    });
    let mut names = source_names(expected).unwrap_or_default();
    names.sort();
    for name in names {
        match named(top, name) {
            Ok(source) => found.push(source),
            Err(_) if encodable => {}
            Err(error) => return Err(error),
        }
    }
    Ok(found)
}

/// `spelled_sources` returns the texts of [`scanned_sources`] in its order, each declared name as
/// [`spelled`] joins it, whether or not the name encodes to bytes.
///
/// # Errors
///
/// `spelled_sources` returns the errors of [`walk`] through [`os`].
pub(super) fn spelled_sources(top: &Path, expected: &Value) -> Result<Vec<Text>, Error> {
    let mut texts: Vec<Text> = sources(top, &Value::Null, false)?
        .into_iter()
        .map(|source| source.spelled)
        .collect();
    let mut names = source_names(expected).unwrap_or_default();
    names.sort();
    texts.extend(names.into_iter().map(|name| spelled(top, name)));
    Ok(texts)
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
        let malformed = || {
            tool_failure(format!(
                "inventory row {} needs string item, class and source fields and a string text",
                repr(row)
            ))
        };
        let Value::Object(fields) = row else {
            return Err(malformed());
        };
        let text = |key: &str| match fields.get(key) {
            Some(Value::String(text)) => Ok(text),
            _ => Err(malformed()),
        };
        let quote = match fields.get("text") {
            None => None,
            Some(Value::String(quote)) => Some(quote),
            Some(_) => return Err(malformed()),
        };
        Ok(Row {
            item: text("item")?,
            class: text("class")?,
            source: text("source")?,
            quote,
        })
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

/// `Texts` maps the bytes of each joined path read so far to the source's text or its [`NotUtf8`]
/// refusal.
type Texts = HashMap<OsString, Result<String, NotUtf8>>;

/// `Given` maps a joined path to the bytes its caller read from that path's regular file.
pub(super) type Given<'b> = HashMap<OsString, Cow<'b, [u8]>>;

/// `check_inventory` reads `verification/verus/expected.json` and `verification/verus/inventory.json`
/// under `top` by [`read_document`] and checks, in order: the declaration; the inventory's shape; the
/// least declared source without a digest and the least digest no row names; each digest, by
/// [`digested`]; each row, by [`trusted`]; each scanned source's escapes; and the credited names, by
/// [`check_items`].
///
/// # Errors
///
/// `check_inventory` returns the first refusal of those steps, and the errors of the reads and the
/// lookups they make.
pub fn check_inventory(top: &Path) -> Result<(), Error> {
    let declaration = read_document(&top.join(DECLARATION))?;
    check_declaration(declaration.value())?;
    let inventory = read_document(&top.join(INVENTORY))?;
    checked(top, &declaration, &inventory)
}

/// `checked` runs the steps of [`check_inventory`] behind its two reads, over `declaration` and
/// `inventory` as read.
fn checked(top: &Path, declaration: &Document, inventory: &Document) -> Result<(), Error> {
    let expected = declaration.value();
    check_declaration(expected)?;
    check_held(
        top,
        expected,
        inventory,
        declaration.held().into_iter().collect(),
    )
}

/// `check_held` checks `inventory` against `expected`, a declaration that [`check_declaration`] admits,
/// in order: the inventory's shape; the least declared source without a digest and the least digest no
/// row names; each digest, by [`digested`]; each row, by [`trusted`]; each scanned source's escapes;
/// and the credited names, by [`check_items`]. `check_held` reuses the bytes `held` and `inventory`
/// hold for a path as that path's read.
///
/// # Errors
///
/// `check_held` returns the first refusal of those steps, and the errors of the reads and the lookups
/// they make.
pub(super) fn check_held<'b>(
    top: &Path,
    expected: &Value,
    inventory: &'b Document,
    mut held: Given<'b>,
) -> Result<(), Error> {
    held.extend(inventory.held());
    let (digests, rows) = shape(inventory.value())?;
    let tests = match expected {
        Value::Object(declared) => declared.get("tests"),
        _ => None,
    };
    let (Some(names), Some(Value::Object(tests))) = (source_names(expected), tests) else {
        unreachable!("check_declaration admits a list of sources and an object of tests alone");
    };
    let digested_names: HashSet<&Text> = digests.iter().map(|(name, _)| name).collect();
    if let Some(name) = names
        .iter()
        .filter(|name| !digested_names.contains(*name))
        .min()
    {
        return Err(tool_failure(format!(
            "the declaration declares {name}, which the inventory does not digest"
        )));
    }
    let named_sources: HashSet<&Text> = rows.iter().map(|row| row.source).collect();
    if let Some(name) = digested_names
        .iter()
        .filter(|name| !named_sources.contains(*name))
        .min()
    {
        return Err(tool_failure(format!(
            "the inventory digests {name}, which no row names"
        )));
    }
    let listed = sources(top, expected, false);
    let kept = read_later(top, &names, &rows, listed.as_deref().unwrap_or_default());
    let (mut texts, unkept) =
        digested(top, digests, &held, |path| kept.contains(path.as_os_str()))?;
    let spans = trusted(top, &digested_names, &rows, &mut texts)?;
    let mut scanned = Sources::new();
    for source in sources(top, expected, false)? {
        let text = checked_text(&mut texts, &unkept, &source)?;
        let resolved = resolve_spelled_text(&source.spelled).map_err(os)?;
        let code = code_text(text, &source.path).map_err(|error| {
            tool_failure(format!(
                "{}:{} opens a block comment that never closes",
                source.spelled,
                error.line()
            ))
        })?;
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
                source.spelled
            )));
        }
        scanned.insert(resolved, code);
    }
    check_items(top, tests, &scanned)
}

/// `read_later` returns the joined path of each declared name and each trusted row's source that
/// [`named`] admits, and each path of `listed`.
fn read_later(
    top: &Path,
    names: &[&Text],
    rows: &[Row<'_>],
    listed: &[Source],
) -> HashSet<OsString> {
    names
        .iter()
        .copied()
        .chain(
            rows.iter()
                .filter(|row| *row.class == "trusted")
                .map(|row| row.source),
        )
        .filter_map(|name| named(top, name).ok())
        .map(|source| source.path.into_os_string())
        .chain(
            listed
                .iter()
                .map(|source| source.path.clone().into_os_string()),
        )
        .collect()
}

/// `Held` is one joined path's digest and the first name that joins there, with its bytes where a later
/// step reads them.
struct Held<'d> {
    digest: String,
    name: Text,
    bytes: Option<Cow<'d, [u8]>>,
}

/// `Unkept` maps each joined path whose bytes `digested` dropped to its checked digest and its name.
type Unkept = HashMap<OsString, (String, Text)>;

/// `digested` checks each name of `digests`, in ascending order, joins `top` at a regular file whose
/// SHA-256 matches its digest. An entry of `given` gives its bytes to the name that joins `top` at the
/// entry's path. `digested` hashes each joined path once, from the bytes of its first read. The
/// returned `Texts` holds the decoded text or the [`NotUtf8`] refusal of each joined path for which
/// `kept` is true, and the returned [`Unkept`] the digest of each other path.
///
/// # Errors
///
/// `digested` returns the refusal `inventory source <name> changed since its digest was reviewed` for
/// the first name that fails, and [`Error::Os`] for a failed lookup, open or read, under the name's
/// spelled path.
fn digested<'d>(
    top: &Path,
    digests: &Object,
    given: &'d Given<'_>,
    kept: impl Fn(&Path) -> bool,
) -> Result<(Texts, Unkept), Error> {
    let mut read: HashMap<OsString, Held<'d>> = HashMap::new();
    let mut names: Vec<&(Text, Value)> = digests.iter().collect();
    names.sort_by(|(left, _), (right, _)| left.cmp(right));
    for (name, digest) in names {
        let changed = || {
            tool_failure(format!(
                "inventory source {name} changed since its digest was reviewed"
            ))
        };
        let Ok(source) = named(top, name) else {
            return Err(changed());
        };
        let held = match read.entry(source.path.clone().into_os_string()) {
            Entry::Occupied(entry) => entry.into_mut(),
            Entry::Vacant(entry) => {
                let keep = kept(&source.path);
                let (digest, bytes) = match given.get(source.path.as_os_str()) {
                    Some(bytes) => {
                        let bytes: &'d [u8] = bytes;
                        (hexdigest(bytes), keep.then_some(Cow::Borrowed(bytes)))
                    }
                    None => {
                        let failed = |error: &io::Error| spelled_os(&source, error);
                        let opened = match open_regular(&source.path) {
                            Err(error)
                                if error.error().raw_os_error() == Some(libc::EWOULDBLOCK) =>
                            {
                                leased(&source.path).map_err(|error| failed(error.error()))?
                            }
                            other => other.map_err(|error| failed(error.error()))?,
                        };
                        let Opened::File(mut file) = opened else {
                            return Err(changed());
                        };
                        let held = if keep {
                            let mut bytes = Vec::new();
                            file.read_to_end(&mut bytes)
                                .map_err(|error| failed(&error))?;
                            (hexdigest(&bytes), Some(Cow::Owned(bytes)))
                        } else {
                            let mut hasher = Sha256::new();
                            blocks(&mut file, |block| hasher.update(block))
                                .map_err(|error| failed(&error))?;
                            (hex(&hasher.finalize()), None)
                        };
                        close(file).map_err(|error| failed(&error))?;
                        held
                    }
                };
                entry.insert(Held {
                    digest,
                    name: name.clone(),
                    bytes,
                })
            }
        };
        if !matches!(digest, Value::String(digest) if *digest == held.digest.as_str()) {
            return Err(changed());
        }
    }
    let (mut texts, mut unkept) = (Texts::new(), Unkept::new());
    for (path, held) in read {
        if let Some(bytes) = held.bytes {
            let text = source_decoded(Path::new(&path), bytes.into_owned());
            texts.insert(path, text);
        } else {
            unkept.insert(path, (held.digest, held.name));
        }
    }
    Ok((texts, unkept))
}

/// `blocks` hands each read of `file` to `each` until the end of the file, through one buffer of 64 KiB:
/// a read of a pipe in packet mode returns one packet and drops what the buffer has no room for, and a
/// packet holds at most one page, which is at most 64 KiB on Linux.
fn blocks(file: &mut File, mut each: impl FnMut(&[u8])) -> io::Result<()> {
    let mut block = vec![0_u8; 1 << 16];
    loop {
        match file.read(&mut block) {
            Ok(0) => return Ok(()),
            Ok(count) => each(&block[..count]),
            Err(error) if error.kind() == io::ErrorKind::Interrupted => {}
            Err(error) => return Err(error),
        }
    }
}

fn spelled_os(source: &Source, error: &io::Error) -> Error {
    Error::Os(io::Error::new(
        error.kind(),
        format!("{}: {error}", source.spelled),
    ))
}

/// After a non-blocking open meets a write lease, `leased` calls [`open_regular`] again every 10 ms
/// until the open gives another result.
///
/// # Errors
///
/// `leased` returns the first error of [`open_regular`] other than `EWOULDBLOCK`.
pub(super) fn leased(path: &Path) -> Result<Opened, crate::ownership::PathError> {
    loop {
        std::thread::sleep(std::time::Duration::from_millis(10));
        match open_regular(path) {
            Err(error) if error.error().raw_os_error() == Some(libc::EWOULDBLOCK) => {}
            other => return other,
        }
    }
}

/// `trusted` checks each row in order, that its class is one of [`CLASSES`] and its source is a name of
/// `digested`. For each `trusted` row it returns, under its source's resolved path as the row spells
/// it, the code-point range of the one match of the row's nonempty `quote` in the source's text.
///
/// # Errors
///
/// `trusted` returns the refusal of the first row that fails, a source's [`NotUtf8`] refusal, and the
/// errors of [`resolve_spelled_text`] through [`os`].
fn trusted(
    top: &Path,
    digested: &HashSet<&Text>,
    rows: &[Row<'_>],
    texts: &mut Texts,
) -> Result<HashMap<Text, Vec<(usize, usize)>>, Error> {
    let mut spans: HashMap<Text, Vec<(usize, usize)>> = HashMap::new();
    for row in rows {
        let (item, class) = (row.item, row.class);
        if !CLASSES.iter().any(|known| *class == *known) {
            return Err(tool_failure(format!(
                "inventory row {item} has class {}",
                class.repr()
            )));
        }
        if !digested.contains(row.source) {
            return Err(tool_failure(format!(
                "inventory row {item} names {}, which the inventory does not digest",
                row.source
            )));
        }
        if *class != "trusted" {
            continue;
        }
        let source = named(top, row.source)?;
        let body = text(texts, &source)?;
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
            let named = row.source;
            return Err(tool_failure(if count == 0 {
                format!("trusted row {item} quotes text absent from {named}")
            } else {
                format!(
                    "trusted row {item} quotes text that occurs {count} times in {named}, so it names no one item"
                )
            }));
        };
        let start = body[..at].chars().count();
        let end = start + quote.chars().count();
        spans
            .entry(resolve_spelled_text(&source.spelled).map_err(os)?)
            .or_default()
            .push((start, end));
    }
    Ok(spans)
}

/// `checked_text` is [`text`] for a scanned source. For a path of `unkept` that `texts` lacks, it reads
/// the bytes once and holds their text in `texts` only where their SHA-256 is the digest `unkept` holds.
///
/// # Errors
///
/// `checked_text` returns the refusal `inventory source <name> changed since its digest was reviewed`
/// for other bytes, [`Error::Os`] for a failed open, read or close, and the errors of [`text`].
fn checked_text<'t>(
    texts: &'t mut Texts,
    unkept: &Unkept,
    source: &Source,
) -> Result<&'t str, Error> {
    let key = source.path.as_os_str();
    if let Some((digest, name)) = unkept.get(key).filter(|_| !texts.contains_key(key)) {
        let failed = |error: io::Error| spelled_os(source, &error);
        let mut file = File::open(&source.path).map_err(failed)?;
        let mut bytes = Vec::new();
        let read = blocks(&mut file, |block| bytes.extend_from_slice(block));
        close(file).map_err(failed)?;
        read.map_err(failed)?;
        if hexdigest(&bytes) != *digest {
            return Err(tool_failure(format!(
                "inventory source {name} changed since its digest was reviewed"
            )));
        }
        texts.insert(key.to_owned(), source_decoded(&source.path, bytes));
    }
    text(texts, source)
}

/// `text` returns the text `texts` holds for the path of `source`, reading the file by [`source_text`]
/// where `texts` holds none.
///
/// # Errors
///
/// `text` reports a [`NotUtf8`] refusal through `tool_failure` under the source's spelled path and
/// returns [`Error::Os`] for a failed open or read.
fn text<'t>(texts: &'t mut Texts, source: &Source) -> Result<&'t str, Error> {
    let key = source.path.as_os_str();
    if !texts.contains_key(key) {
        let read = match source_text(&source.path) {
            Ok(text) => Ok(text),
            Err(Unreadable::NotUtf8(refusal)) => Err(refusal),
            Err(Unreadable::Io(error)) => return Err(spelled_os(source, error.error())),
        };
        texts.insert(key.to_owned(), read);
    }
    match &texts[key] {
        Ok(text) => Ok(text),
        Err(refusal) => Err(tool_failure(format!(
            "{} is not UTF-8: {}",
            source.spelled,
            refusal.error()
        ))),
    }
}

/// `escape` returns the byte offset of the first match of [`escapes`] in `code` that no span of
/// `spans` holds whole or that `STRICT` matches at its start, with whether a span holds it. `spans`
/// holds code-point offsets, which `escape` compares with each match's range in code points.
fn escape(code: &str, spans: &[(usize, usize)]) -> Option<(usize, bool)> {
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

fn escapes(code: &str) -> impl Iterator<Item = (usize, usize)> + '_ {
    let mut at = 0;
    let mut slots = ESCAPE.capture_locations();
    std::iter::from_fn(move || {
        while let Some(whole) = ESCAPE.captures_read_at(&mut slots, code, at) {
            let (start, end) = (whole.start(), whole.end());
            let bounded = slots.get(1).is_some() || slots.get(2).is_some();
            let ahead = code[..start].chars().next_back().is_some_and(is_word);
            let behind = bounded && code[end..].chars().next().is_some_and(is_word);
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
