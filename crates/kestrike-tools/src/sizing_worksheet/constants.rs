//! [`constant`] reads a Rust constant's whole-number value from its single production declaration:
//! in the file that names it, or among the files of that file's crate for a path that starts with
//! `crate::`.
//!
//! [`constant`] reads these forms of the initializer text the lister emits: decimal digits, names
//! joined by
//! `::`, a cast as its target type applied to its parenthesized operand, and each binary operation
//! of `+`, `-`, `*`, `/`, `<<` and `>>` inside its own parentheses with one space on each side of
//! the operator. Every value is a `u128`. A result outside `0..=u128::MAX` gives none. A text gives
//! none as a whole where it holds a raw identifier, a Python 3.9 keyword used as a name (except an
//! initial `True`, `False`, or `None`), a nonzero
//! numeral with a leading zero, or a name that is no identifier of Python 3.9: its first code
//! point fails [`starts_identifier`] or another fails [`continues_identifier`]. Among the names the
//! lister writes, these hold a code point that Unicode assigned after 13.0, or U+200C, U+200D,
//! U+30FB or U+FF65. An initial `True`, `False`, or `None` has no value.
//!
//! A constant's name in an `item` row and the word boundaries of the crate scan take the word
//! class of Python 3.9 over the code points that Unicode 13.0 had assigned: the item pattern
//! passes over an `item` row whose name holds a letter that Unicode assigned later, and the scan
//! reads a word boundary between such a letter and `const` or a name.

use std::collections::{BTreeSet, HashMap};
use std::fs;
use std::io;
use std::os::unix::fs::OpenOptionsExt;
use std::path::{Path, PathBuf};
use std::sync::{Arc, LazyLock};

use regex::Regex;

use super::MAX_EXPRESSION;
use super::expression::KEYWORDS;
use crate::classes::compiled;
use crate::hit_gate::{Form, Kind, Refusal, read_file, read_open};
use crate::json::{Object, Value};
#[cfg(doc)]
use crate::measurement_frame::resolve;
use crate::measurement_frame::{Anchor, Sources, classed, rust_declarations, spelled_path};
use crate::ownership::is_file;
use crate::python::{WORD, continues_identifier, is_word, starts_identifier};
use crate::text::{Text, is_space, text};

/// `MAX_OPEN` limits the number of simultaneously open parentheses across a declaration path,
/// starting with the first expression.
const MAX_OPEN: usize = 200;

/// `DEPTH` limits how many declarations a name-resolution path can include, counting the first.
const DEPTH: u32 = 8;

/// Each entry pairs a cast target with the largest operand value the cast preserves; `usize` and
/// `isize` hold 64 bits.
const CASTS: [(&str, u128); 12] = [
    ("u8", u8::MAX as u128),
    ("u16", u16::MAX as u128),
    ("u32", u32::MAX as u128),
    ("u64", u64::MAX as u128),
    ("u128", u128::MAX),
    ("i8", i8::MAX as u128),
    ("i16", i16::MAX as u128),
    ("i32", i32::MAX as u128),
    ("i64", i64::MAX as u128),
    ("i128", i128::MAX as u128),
    ("usize", u64::MAX as u128),
    ("isize", i64::MAX as u128),
];

/// A constant's `item` row contains `const`, an optional `pub` or `pub(...)` ahead of it, and the
/// name, one or more code points of [`WORD`], the word class of Python 3.9 over the code points
/// that Unicode 13.0 had assigned.
static CONSTANT_ITEM: LazyLock<Regex> = LazyLock::new(|| {
    compiled(&format!(
        r"\A(?:pub(?:\([^)]*\))? )?const {}+\z",
        WORD.as_str()
    ))
});

const SURROGATE: &str = "surrogates not allowed";

/// `Item` stores a production `const` item's row text and the text after ` = ` in the file's last
/// `value` row for that item, if the lister wrote one.
#[derive(Debug)]
struct Item {
    symbol: Text,
    value: Option<Arc<Text>>,
}

type Items = HashMap<Text, Vec<Item>>;

type Holders = HashMap<Text, Vec<Text>>;

type Found = Vec<(Text, Option<Arc<Text>>)>;

/// `Constants` caches the answers for one root and one blob limit: an anchor's problem by its path
/// text and symbol, a file's production constants by its path text, and a crate's files by constant
/// name under the text of the crate's directory, so two spellings of one directory hold two tables.
/// Each table retains its first successful answer per key for the
/// `Constants` instance's lifetime: `files` holds the first `Items` successfully produced for each
/// path, and `anchors` holds the first [`Anchor`] stored for each `(path, symbol)` pair: a
/// `classed` result, or the refusal of a path that does not resolve below the root or resolves to
/// a name that is `.rs` alone or ends in anything other than `.rs`. A fault leaves the pair's
/// entry empty. `crates`
/// holds the first table
/// read under each text of a crate's directory. A lookup of a file's constants or of a crate's files
/// propagates
/// refusals and faults from reads, listings, and walks. A lookup of an anchor keeps the problem
/// `resolve` returns, the sentence of a refused read among them, and propagates the faults of
/// `resolve`. `unlisted` holds, by a path's text, the first problem found for a path that resolves
/// outside the root or whose resolved name is `.rs` alone or
/// ends in anything other than `.rs`, by a lookup of the file's constants where no table of
/// `files` stood for the
/// path or by an anchor's check; a later lookup of that path text for which `files` holds no
/// table, and an anchor on it for which `anchors` holds no answer, get the same problem. A table
/// that `files` holds for a path stands ahead of a problem kept for that path later: a lookup is
/// answered from the table, and meets the problem only at the anchor of a declaration of the
/// table for which `anchors` holds no answer. The first call binds the root and blob limit
/// of its `Sources`. A call with a different root or blob limit returns a fault. Every `Sources`
/// with the bound root and blob limit shares the cached answers, and each crate-wide lookup finds
/// the crate's directory again before it reads the table. A cache hit reuses the stored answer
/// without starting a child, regardless of the Cargo command or child limit
/// of the asking `Sources`.
#[derive(Debug, Default)]
pub struct Constants {
    bound: Option<(PathBuf, u64)>,
    anchors: HashMap<(Text, Text), Anchor>,
    files: HashMap<Text, Arc<Items>>,
    unlisted: HashMap<Text, Text>,
    crates: HashMap<Text, Arc<Holders>>,
}

impl Constants {
    pub fn new() -> Self {
        Self::default()
    }

    fn bound(&mut self, sources: &Sources) -> Result<(), Refusal> {
        let (root, limit) = self
            .bound
            .get_or_insert_with(|| (sources.root().to_path_buf(), sources.blob_limit()));
        if root != sources.root() {
            return Err(Refusal::fault(text!(
                "the constants of the root ",
                Text::from_os(root.as_os_str()).repr(),
                " are asked for under the root ",
                Text::from_os(sources.root().as_os_str()).repr()
            )));
        }
        if *limit != sources.blob_limit() {
            return Err(Refusal::fault(text!(
                "the constants read under the blob limit ",
                limit.to_string(),
                " are asked for under the blob limit ",
                sources.blob_limit().to_string()
            )));
        }
        Ok(())
    }
}

/// `anchored` returns the problem [`resolve`] gives for the producer anchor of `path` and `symbol`,
/// or `None` for a production declaration. A read of the file that [`resolve`] refuses is such a
/// problem, and `constants` keeps it like any other. A `path` whose resolved name is `.rs` alone or
/// ends in
/// anything other than `.rs` has the problem `source <path> resolves to <target>, which is no
/// Rust file`. `anchored` returns the resolution problem if `path` fails to resolve.
///
/// A call can start Git, Cargo to build the lister, and the lister, under the conditions of
/// [`resolve`]: the call is each
/// child's only waiter
/// until the call reaps the child, SIGCHLD stays at its default disposition or at a handler without
/// `SA_NOCLDWAIT`, and SIGPIPE stays ignored until the call returns.
///
/// # Errors
///
/// `anchored` returns a fault for a root or a blob limit other than the one `constants` holds. The
/// faults of [`resolve`] pass through.
pub(super) fn anchored(
    sources: &mut Sources,
    constants: &mut Constants,
    path: &Text,
    symbol: &Text,
) -> Result<Option<Text>, Refusal> {
    kept(sources, constants, path, symbol).map(Anchor::problem)
}

/// `kept` classifies (`path`, `symbol`) as a producer anchor and caches the resulting [`Anchor`]
/// in `constants`. Where `constants` holds no answer for the pair and holds a problem that
/// [`unlisted`] or an earlier anchor's check kept for the text of `path`, the anchor is refused
/// with that problem, whatever `path` then resolves to. `kept` keeps the problem [`unrusted`]
/// gives, and through [`unlisted`] the problem of a path that resolves outside the root, under
/// the path's text as well as under the pair, so a second symbol of the path and a
/// lookup of its constants get the first answer. Where `constants` holds the file's table from
/// an earlier lookup, that table still answers a lookup first.
fn kept(
    sources: &mut Sources,
    constants: &mut Constants,
    path: &Text,
    symbol: &Text,
) -> Result<Anchor, Refusal> {
    constants.bound(sources)?;
    let key = (path.clone(), symbol.clone());
    if let Some(class) = constants.anchors.get(&key) {
        return Ok(class.clone());
    }
    if let Some(problem) = constants.unlisted.get(path) {
        return Ok(Anchor::Refused(problem.clone()));
    }
    let class = match spelled_path(sources.root(), path) {
        Err(problem) => Anchor::Refused(unlisted(sources, constants, path).unwrap_or(problem)),
        Ok((_, target)) => match unrusted(path, &target) {
            Some(problem) => {
                constants.unlisted.insert(path.clone(), problem.clone());
                Anchor::Refused(problem)
            }
            None => {
                let mut anchor = Object::new();
                anchor.insert("path", Value::String(path.clone()));
                anchor.insert("symbol", Value::String(symbol.clone()));
                classed(sources, &Value::Object(anchor), true, None, Some(&target))?
            }
        },
    };
    constants.anchors.insert(key, class.clone());
    Ok(class)
}

/// `unrusted` returns the problem of a source at `path` whose resolved text `target` names no Rust
/// file: its last name is `.rs` alone or ends in anything other than `.rs`.
fn unrusted(path: &Text, target: &Text) -> Option<Text> {
    let last = target.as_bytes().rsplit(|byte| *byte == b'/').next();
    let last = last.unwrap_or_default();
    (!(last.len() > ".rs".len() && last.ends_with(b".rs"))).then(|| {
        text!(
            "source ",
            path,
            " resolves to ",
            target,
            ", which is no Rust file"
        )
    })
}

/// `unlisted` returns the problem of `path` as it resolves and keeps it in `constants`, so a later
/// lookup of `path` gets the first answer whatever the path then resolves to: the problem
/// `spelled_path` gives for a path that resolves outside the root of `sources`, or the problem
/// [`unrusted`] gives for one that resolves below it. [`production`] asks only where `constants`
/// holds no table of the file, so a table kept by an earlier lookup stands ahead of a problem
/// kept here later. A path that `spelled_path` cannot resolve has no problem here: the read of
/// the file names its own where the system's own lookup of the cited text fails too, and reads
/// the file where it does not, as for a text whose expansion through its links passes the
/// system's path limit.
fn unlisted(sources: &Sources, constants: &mut Constants, path: &Text) -> Option<Text> {
    if let Some(problem) = constants.unlisted.get(path) {
        return Some(problem.clone());
    }
    let problem = match spelled_path(sources.root(), path) {
        Ok((_, target)) => unrusted(path, &target)?,
        // `spelled_path` gives both of its problems as text. The containment problem is this
        // sentence whole; the problem of a path that does not resolve goes on behind the path
        // with `does not resolve` and a reason, which can end in the same words.
        Err(outside) if outside == text!("path ", path, " is outside the repository") => outside,
        Err(_) => return None,
    };
    constants.unlisted.insert(path.clone(), problem.clone());
    Some(problem)
}

/// # Errors
///
/// `rust_constants` returns a fault for a root or a blob limit other than the one `constants` holds.
/// A refusal of the read or of the lister becomes `Rust source <path>: <sentence>`, with `path` as
/// given. A production `value` row without ` = ` returns a fault, and the faults of the read and
/// the lister pass through. `rust_constants` refuses a file whose bytes are not UTF-8 with
/// `Rust source <path>: the bytes are not UTF-8 from byte <offset>`, where the offset is the length
/// of the file's longest UTF-8 prefix.
fn rust_constants(
    sources: &mut Sources,
    constants: &mut Constants,
    path: &Text,
) -> Result<Arc<Items>, Refusal> {
    constants.bound(sources)?;
    if let Some(items) = constants.files.get(path) {
        return Ok(Arc::clone(items));
    }
    let named = Text::from("Rust source");
    let wrapped = |refusal: Refusal| match refusal.kind() {
        Kind::Refused => Refusal::refused(text!("Rust source ", path, ": ", refusal.sentence())),
        Kind::Fault => refusal,
    };
    let data = match path.to_os() {
        Some(name) => read_file(
            Path::new(&name),
            Form::Text,
            &named,
            Some(sources.blob_limit()),
        )
        .map_err(wrapped)?,
        None => {
            return Err(wrapped(Refusal::refused(text!(
                named,
                " ",
                path.repr(),
                " is unreadable: ",
                SURROGATE
            ))));
        }
    };
    let content =
        std::str::from_utf8(&data).map_err(|error| wrapped(Refusal::refused(undecoded(&error))))?;
    let rows = rust_declarations(sources, content).map_err(wrapped)?;
    let listed = |kind: &'static str| {
        rows.iter()
            .filter(move |row| *row.build() == "production" && *row.kind() == kind)
    };
    let mut values = HashMap::new();
    for row in listed("value") {
        let split = row.text().to_str().and_then(|line| line.split_once(" = "));
        let Some((ahead, behind)) = split else {
            return Err(Refusal::fault(text!(
                "the lister wrote the value row ",
                row.text().repr(),
                " with no ` = `"
            )));
        };
        values.insert(Text::from(ahead), Arc::new(Text::from(behind)));
    }
    let mut items = Items::new();
    for row in listed("item") {
        let line = row.text().to_str();
        let Some(line) = line.filter(|line| CONSTANT_ITEM.is_match(line)) else {
            continue;
        };
        let Some((_, name)) = line.rsplit_once(' ') else {
            continue;
        };
        items.entry(Text::from(name)).or_default().push(Item {
            symbol: row.text().clone(),
            value: values.get(row.text()).cloned(),
        });
    }
    let items = Arc::new(items);
    constants.files.insert(path.clone(), Arc::clone(&items));
    Ok(items)
}

/// `production` pairs `path` with the value text of each `const` item of the file at `path` under
/// `name` whose anchor is [`Anchor::Production`], in the lister's row order. It skips an item
/// whose anchor is [`Anchor::Excluded`] or [`Anchor::Unplaced`], and refuses an item whose anchor
/// is [`Anchor::Refused`] with `Rust source <path>: <problem>`.
/// An item's
/// value text is the
/// text after ` = ` in the last production `value` row whose prefix before ` = ` equals the item's
/// row text, or `None` without such a row. When a matching row exists, items with the same row text
/// share the same `Arc<Text>`. `production` refuses a file whose path resolves outside the root of
/// `sources`, or to a name that is `.rs` alone or ends
/// in anything other than `.rs` by that name, with `Rust source <path>: <problem>` and the problem
/// of [`unlisted`], ahead of the file's read and of the lister, unless `constants` holds the
/// file's table from an earlier lookup.
fn production(
    sources: &mut Sources,
    constants: &mut Constants,
    path: &Text,
    name: &Text,
) -> Result<Found, Refusal> {
    constants.bound(sources)?;
    let refused = |problem: Text| Refusal::refused(text!("Rust source ", path, ": ", problem));
    if !constants.files.contains_key(path)
        && let Some(problem) = unlisted(sources, constants, path)
    {
        return Err(refused(problem));
    }
    let items = rust_constants(sources, constants, path)?;
    let mut found = Vec::new();
    for item in items.get(name).into_iter().flatten() {
        match kept(sources, constants, path, &item.symbol)? {
            Anchor::Production => found.push((path.clone(), item.value.clone())),
            Anchor::Excluded(_) | Anchor::Unplaced(_) => {}
            Anchor::Refused(problem) => return Err(refused(problem)),
        }
    }
    Ok(found)
}

/// `declared` returns one pair for each production declaration of the constant `name` in the Rust
/// file at `path`, in the lister's row order: `path` as given, and the declaration's value text or
/// `None`. A declaration's value text is the text after ` = ` in the last production `value` row
/// whose prefix before ` = ` equals the declaration's row text, so declarations with the same row
/// text carry the same value text, and a declaration without such a row carries `None`. A production
/// declaration is a `const` item of a
/// build without `test` for which [`resolve`] returns no problem.
/// `path` is the text of an absolute, resolved path below the root of `sources`, as
/// `spelled_path` of the measurement frame gives it: a component of the input's anchor that
/// survives the resolution keeps the anchor's spelling, and a link gives its target's decoded text.
/// [`resolve`] places the file by that text. A relative or
/// unresolved `path` reaches the file reader as given, and the reader uses the process's working
/// directory for a relative path, while [`resolve`] checks `path` under the root of `sources`. The
/// read of the file stands under the blob limit of `sources`.
///
/// A call can start Git, Cargo to build the lister, and the lister, under the conditions of
/// [`resolve`]: the call is each
/// child's only waiter
/// until the call reaps the child, SIGCHLD stays at its default disposition or at a handler without
/// `SA_NOCLDWAIT`, and SIGPIPE stays ignored until the call returns.
///
/// # Errors
///
/// `declared` returns a fault for a root or a blob limit other than the one `constants` holds and
/// for a production `value` row without ` = `. A refusal of bytes that are not UTF-8, of the
/// read or of the lister while `declared` collects the file's constants becomes
/// `Rust source <path>: <sentence>`, with `path` as given. A refusal that [`resolve`] meets while
/// it checks a declaration's anchor, of the file's read, of the lister or of the walk of the
/// file's parent modules, becomes `Rust source <path>: <problem>` with that anchor's problem.
/// Where that walk ends with the file itself unplaced, the anchor is [`Anchor::Unplaced`] and
/// `declared` skips the declaration. The faults
/// of the read, the lister and [`resolve`] pass through.
/// `declared` refuses a file whose path resolves to a name that is `.rs` alone or does not end in
/// `.rs` with
/// `Rust source <path>: source <path> resolves to <target>, which is no Rust file`, ahead of the
/// file's read and of the lister.
/// `declared` refuses a file whose path resolves outside the root of `sources` with
/// `Rust source <path>: path <path> is outside the repository`, ahead of the file's read and of
/// the lister.
/// `declared` refuses on [`Anchor::Refused`] with its problem and skips on [`Anchor::Excluded`].
pub fn declared(
    sources: &mut Sources,
    constants: &mut Constants,
    path: &Text,
    name: &Text,
) -> Result<Vec<(Text, Option<Text>)>, Refusal> {
    let found = production(sources, constants, path, name)?;
    Ok(found
        .into_iter()
        .map(|(path, value)| (path, value.map(|value| (*value).clone())))
        .collect())
}

/// `crate_constants` files the path text of each Rust file of the crate that holds `path` under
/// each name that `\bconst\s+([A-Z][A-Z0-9_]*)\b` finds in the file's text. Under one name the files
/// stand in the order of their names below the crate's directory, compared name by name. The crate
/// is the nearest ancestor of `path` strictly below the root of `sources`
/// that holds a regular file `Cargo.toml`; without one the table is empty. Each read of a file
/// stands under the blob limit of `sources`. The table holds the files that [`walked`] finds. The
/// walk makes its kind queries while the directory's listing is open, and queries a symlink's
/// status and tests a `.rs` name once that listing is closed. The
/// regular-file test of a `.rs` name that fails with `EACCES` or `EPERM` is a fault.
///
/// # Errors
///
/// `crate_constants` returns a fault for a root or a blob limit other than the one `constants`
/// holds, and propagates file-read refusals and walk faults unchanged. `crate_constants` refuses a
/// file of the crate whose bytes are not UTF-8 with `Rust source <file>: the bytes are not UTF-8
/// from byte <offset>`, where `<file>` is the crate path `shown` followed by `/` and each
/// successive component of the file's relative path, and the offset is the length of the file's
/// longest UTF-8 prefix. `crate_constants` opens each file of the crate at its turn without
/// following a link in the file's own name. If that name is a symbolic link, `crate_constants`
/// refuses with `Rust source <file>: the entry is a symbolic link, and the scan of a crate reads
/// regular files alone` and the link's target stays unopened. Every other failure of that open
/// gives the refusal the read of that file gives, or a fault if that read then succeeds.
/// `crate_constants` refuses an entry that [`walked`] returns as [`Entry::Linked`] with `Rust
/// source <file>: the entry is a symbolic link to a directory, and the scan of a crate descends
/// directories alone`, at the link's turn in the order of the names. `crate_constants` refuses an
/// entry that [`walked`] returns as [`Entry::Denied`] with `Rust source <entry>: the entry's
/// <query> is denied, and the scan of a crate reads every entry below the crate's directory:
/// <error>`, at the entry's turn in that order, where `<query>` is `listing`, `kind` or `status`,
/// `<error>` is the system's text for the error code, and `<entry>` is `shown` alone for the
/// crate's own directory.
fn crate_constants(
    sources: &mut Sources,
    constants: &mut Constants,
    path: &Text,
) -> Result<Arc<Holders>, Refusal> {
    constants.bound(sources)?;
    let Some((directory, shown)) = crate_directory(sources.root(), path)? else {
        return Ok(Arc::default());
    };
    if let Some(holders) = constants.crates.get(&shown) {
        return Ok(Arc::clone(holders));
    }
    let found = walked(&directory, listed, fs::DirEntry::file_type, fs::metadata)?;
    let holders = Arc::new(filed(found, &shown, sources.blob_limit())?);
    constants.crates.insert(shown, Arc::clone(&holders));
    Ok(holders)
}

/// `filed` builds the table of [`crate_constants`] from the entries `found` that [`walked`]
/// returned for the crate directory `shown`, and returns the refusal of the first entry in their
/// order that [`crate_constants`] refuses. Each read stands under `limit`.
fn filed(
    found: Vec<(Vec<Text>, PathBuf, Entry)>,
    shown: &Text,
    limit: u64,
) -> Result<Holders, Refusal> {
    let named = Text::from("Rust source");
    let limit = Some(limit);
    let mut holders = Holders::new();
    for (names, file, entry) in found {
        let mut held = shown.clone();
        for name in &names {
            held.push_str("/");
            held.push_text(name);
        }
        let opened = match entry {
            Entry::Source => fs::OpenOptions::new()
                .read(true)
                .custom_flags(libc::O_NONBLOCK | libc::O_NOFOLLOW)
                .open(&file),
            Entry::Denied(query, code) => {
                return Err(Refusal::refused(text!(
                    "Rust source ",
                    &held,
                    ": the entry's ",
                    query,
                    " is denied, and the scan of a crate reads every entry below the crate's \
                     directory: ",
                    io::Error::from_raw_os_error(code).to_string()
                )));
            }
            Entry::Linked => {
                return Err(Refusal::refused(text!(
                    "Rust source ",
                    &held,
                    ": the entry is a symbolic link to a directory, and the scan of a crate \
                     descends directories alone"
                )));
            }
        };
        let data = match opened {
            Ok(opened) => read_open(opened, &file, Form::Path, &named, limit)?,
            Err(error) if error.raw_os_error() == Some(libc::ELOOP) => {
                return Err(Refusal::refused(text!(
                    "Rust source ",
                    &held,
                    ": the entry is a symbolic link, and the scan of a crate reads regular files \
                     alone"
                )));
            }
            Err(_) => {
                let changed = || {
                    let shown = Text::from_os(file.as_os_str()).repr();
                    Refusal::fault(text!(shown, " changed while the crate's scan opened it"))
                };
                let read = read_file(&file, Form::Path, &named, limit);
                return Err(read.err().unwrap_or_else(changed));
            }
        };
        let content = std::str::from_utf8(&data).map_err(|error| {
            Refusal::refused(text!("Rust source ", &held, ": ", undecoded(&error)))
        })?;
        for name in constant_names(content) {
            holders
                .entry(Text::from(name))
                .or_default()
                .push(held.clone());
        }
    }
    Ok(holders)
}

fn undecoded(error: &std::str::Utf8Error) -> Text {
    text!("the bytes are not UTF-8 from byte ", error.valid_up_to())
}

/// `parts` splits `path` into its root (`/`, `//`, or the empty string) and its names, skipping
/// empty names and `.` names.
fn parts(path: &Text) -> (&'static str, Vec<Text>) {
    let slash = u32::from('/');
    let mut names = Vec::new();
    let mut name = Vec::new();
    for code in path.code_points().chain([slash]) {
        if code != slash {
            name.push(code);
            continue;
        }
        let part = Text::from_code_points(name.drain(..))
            .expect("each code point of a text is at most U+10FFFF");
        if !part.is_empty() && part != "." {
            names.push(part);
        }
    }
    (crate::paths::root(path.as_bytes()), names)
}

/// `crate_directory` returns the nearest ancestor of `path` below `root` whose `Cargo.toml` is a
/// regular file, links followed, with the ancestor's text. The ancestors are lexical, and the walk
/// up ends at the first one that is `root` or lies outside it.
fn crate_directory(root: &Path, path: &Text) -> Result<Option<(PathBuf, Text)>, Refusal> {
    let (anchor, names) = parts(path);
    let (top, above) = parts(&Text::from_os(root.as_os_str()));
    if anchor != top || !names.starts_with(&above) {
        return Ok(None);
    }
    for end in (above.len() + 1..names.len()).rev() {
        let parent = &names[..end];
        let mut shown = Text::from(anchor);
        shown.push_text(&Text::join("/", parent));
        let Some(directory) = shown.to_os().map(PathBuf::from) else {
            continue;
        };
        if regular(&directory.join("Cargo.toml"))? {
            return Ok(Some((directory, shown)));
        }
    }
    Ok(None)
}

/// `regular` holds for a path whose status, links followed, names a regular file.
///
/// # Errors
///
/// `regular` returns a fault for a status error outside `crate::ownership::ignored`.
fn regular(path: &Path) -> Result<bool, Refusal> {
    is_file(path).map_err(|error| Refusal::fault(Text::from(error.to_string())))
}

/// `listed` returns the entries of `folder` in the order the system lists them.
fn listed(folder: &Path) -> io::Result<Vec<fs::DirEntry>> {
    fs::read_dir(folder)?.collect()
}

#[derive(Clone, Copy, Debug, PartialEq, Eq, PartialOrd, Ord)]
enum Entry {
    /// An entry whose `listing`, `kind` or `status` query, the one named, failed with the held
    /// error code, `EACCES` or `EPERM`. The variant stands first, so it sorts ahead of another
    /// mark of the same entry.
    Denied(&'static str, i32),
    /// A name that ends in `.rs` and whose status, links followed, is a regular file.
    Source,
    /// An entry whose own kind is a symbolic link and whose status, links followed, is a directory.
    Linked,
}

fn denied(query: &'static str, error: &io::Error) -> Option<Entry> {
    let code = error.raw_os_error()?;
    matches!(code, libc::EACCES | libc::EPERM).then_some(Entry::Denied(query, code))
}

/// `walked` returns each regular file, links followed, whose name ends in `.rs` in `directory`
/// and in the directories below it, each entry there that is a symbolic link to a directory, and
/// each entry there whose listing, kind or status fails with `EACCES` or `EPERM`,
/// each with its names below `directory` and its [`Entry`], sorted together by those names.
/// `list` returns the entries of a directory, `kind` reports a symlink as a symlink, and `status`
/// returns a path's status, links followed. The walk takes one pending directory at a time and
/// makes two passes over its entries, each in the order `list` returned them. The first pass
/// queries `kind` for each entry and records the result with the entry's path and name; an error
/// of `kind` other than `EACCES` and `EPERM` and outside `crate::ownership::ignored` ends the
/// calls to `kind` in that directory. The
/// first pass drops each `DirEntry` as it consumes it, which closes the directory stream the
/// entries hold, so each call to `status` and each regular-file test runs with the listed
/// directory closed. The second pass adds each entry whose kind is a directory to the pending
/// directories, asks `status` for an entry whose kind is a symlink, returns that entry as
/// [`Entry::Linked`] where the status is a directory and stays out of it,
/// and tests each `.rs` name for a regular file. For an error of `kind`, or of `status` for a
/// symlink, that is `EACCES` or `EPERM`, the second pass returns the entry as [`Entry::Denied`]
/// and reads on. If
/// listing a directory fails with `EACCES` or `EPERM`, the walk returns that directory as
/// [`Entry::Denied`], with no name where it is `directory` itself. The walk takes
/// next the directory it found last, depth first, and returns the first fault it meets in that order.
///
/// # Errors
///
/// `walked` returns a fault for a directory-listing error other than `EACCES` and `EPERM`, for
/// an error of `kind` that the second pass reads, or of `status` for a symlink, other than those
/// two and outside `crate::ownership::ignored`, and for an error from `is_file` on a `.rs` entry.
/// Within a directory the fault is the first one in the order of the entries. After returning an
/// entry as [`Entry::Denied`], the walk applies the same rules to each later query.
fn walked(
    directory: &Path,
    list: impl Fn(&Path) -> io::Result<Vec<fs::DirEntry>>,
    kind: impl Fn(&fs::DirEntry) -> io::Result<fs::FileType>,
    status: impl Fn(PathBuf) -> io::Result<fs::Metadata>,
) -> Result<Vec<(Vec<Text>, PathBuf, Entry)>, Refusal> {
    let fault = |error: io::Error, path: &Path| {
        Refusal::fault(text!(
            Text::from_os(path.as_os_str()).repr(),
            ": ",
            error.to_string()
        ))
    };
    let mut pending = vec![(directory.to_path_buf(), Vec::new())];
    let mut found = Vec::new();
    while let Some((folder, names)) = pending.pop() {
        let entries = match list(&folder) {
            Ok(entries) => entries,
            Err(error) => match denied("listing", &error) {
                Some(entry) => {
                    found.push((names, folder, entry));
                    continue;
                }
                None => return Err(fault(error, &folder)),
            },
        };
        let mut taken = Vec::new();
        for entry in entries {
            let kind = kind(&entry).map_err(|error| ("kind", error));
            let last = kind.as_ref().is_err_and(|(query, error)| {
                !crate::ownership::ignored(error) && denied(query, error).is_none()
            });
            taken.push((entry.path(), entry.file_name(), kind));
            if last {
                break;
            }
        }
        for (path, name, kind) in taken {
            let mut inner = names.clone();
            inner.push(Text::from_os(&name));
            let entering = kind.and_then(|kind| {
                if kind.is_dir() {
                    pending.push((path.clone(), inner.clone()));
                } else if kind.is_symlink()
                    && status(path.clone())
                        .map_err(|error| ("status", error))?
                        .is_dir()
                {
                    found.push((inner.clone(), path.clone(), Entry::Linked));
                }
                Ok(())
            });
            match entering {
                Ok(()) => {}
                Err((_, error)) if crate::ownership::ignored(&error) => {}
                Err((query, error)) => match denied(query, &error) {
                    Some(entry) => found.push((inner.clone(), path.clone(), entry)),
                    None => return Err(fault(error, &path)),
                },
            }
            if name.as_encoded_bytes().ends_with(b".rs") && regular(&path)? {
                found.push((inner, path, Entry::Source));
            }
        }
    }
    found.sort();
    Ok(found)
}

/// `constant_names` returns each name that `\bconst\s+([A-Z][A-Z0-9_]*)\b` captures in `content`.
/// A word character at either boundary is one of [`is_word`], the word class of Python 3.9 over the
/// code points that Unicode 13.0 had assigned, and white space is [`is_space`].
fn constant_names(content: &str) -> BTreeSet<&str> {
    let named = |c: char| c.is_ascii_uppercase() || c.is_ascii_digit() || c == '_';
    let mut found = BTreeSet::new();
    found.extend(
        content
            .match_indices("const")
            .filter(|(at, _)| !content[..*at].chars().next_back().is_some_and(is_word))
            .filter_map(|(at, keyword)| {
                let behind = &content[at + keyword.len()..];
                let name = behind.trim_start_matches(|c: char| is_space(u32::from(c)));
                if name.len() == behind.len() || !name.starts_with(|c: char| c.is_ascii_uppercase())
                {
                    return None;
                }
                let end = name.find(|c: char| !named(c)).unwrap_or(name.len());
                let (name, rest) = name.split_at(end);
                (!rest.starts_with(is_word)).then_some(name)
            }),
    );
    found
}

#[derive(Clone, Copy)]
enum Operator {
    Add,
    Subtract,
    Multiply,
    Divide,
    Left,
    Right,
}

impl Operator {
    /// `apply` returns `None` where the result leaves `0..=u128::MAX` and for a zero divisor. A
    /// left shift of a nonzero value by 128 or more leaves that range, and a right shift by 128
    /// or more gives 0.
    fn apply(self, left: u128, right: u128) -> Option<u128> {
        match self {
            Self::Add => left.checked_add(right),
            Self::Subtract => left.checked_sub(right),
            Self::Multiply => left.checked_mul(right),
            Self::Divide => left.checked_div(right),
            Self::Left if left == 0 => Some(0),
            Self::Left => u32::try_from(right)
                .ok()
                .filter(|&count| count <= left.leading_zeros())
                .map(|count| left << count),
            Self::Right => Some(
                u32::try_from(right)
                    .ok()
                    .and_then(|count| left.checked_shr(count))
                    .unwrap_or(0),
            ),
        }
    }
}

/// One node of a read value text. `open` counts the parentheses open at a name along the path of
/// declarations, so the parser starts at that count when reading the name's own text.
enum Node {
    /// Decimal digits, `None` past `u128::MAX`.
    Number(Option<u128>),
    /// A bare name, or the last name of a path whose first name is `crate`.
    Constant {
        name: Text,
        scope: Scope,
        open: usize,
    },
    /// A name outside ASCII alone or in a path, `True`, `False` or `None` as a first name, or a
    /// path whose first name is other than `crate`: a leaf without a value.
    Unread,
    /// A cast, with the largest value of its target in [`CASTS`] or `None` for another target.
    Cast {
        held: Option<u128>,
        operand: Box<Node>,
    },
    Binary {
        operator: Operator,
        left: Box<Node>,
        right: Box<Node>,
    },
}

enum Token {
    /// Decimal digits, `None` past `u128::MAX`.
    Digits(Option<u128>),
    Name(Text),
    /// A name outside ASCII, or `True`, `False` or `None` as a first name.
    Unread,
}

struct Reader<'t> {
    rest: &'t str,
}

fn read(text: &str, open: usize) -> Option<Node> {
    let mut reader = Reader { rest: text };
    let node = reader.expression(open)?;
    reader.rest.is_empty().then_some(node)
}

impl Reader<'_> {
    fn eat(&mut self, expected: &str) -> bool {
        let rest = self.rest.strip_prefix(expected);
        self.rest = rest.unwrap_or(self.rest);
        rest.is_some()
    }

    /// `token` reads digits or one name. `first` holds for a name that no `::` precedes. `token`
    /// returns `None` for digits that hold a nonzero digit behind a leading zero, for a run that
    /// holds a code point for which [`continues_identifier`] returns `false`, and for a run other
    /// than ASCII digits whose first code point fails [`starts_identifier`].
    fn token(&mut self, first: bool) -> Option<Token> {
        let named = |c: char| c.is_ascii_alphanumeric() || c == '_' || !c.is_ascii();
        let end = self.rest.find(|c| !named(c)).unwrap_or(self.rest.len());
        let (token, rest) = self.rest.split_at(end);
        self.rest = rest;
        if !token.chars().all(continues_identifier) {
            return None;
        }
        if token.bytes().all(|byte| byte.is_ascii_digit()) {
            let leading = token.starts_with('0') && !token.trim_matches('0').is_empty();
            return (!token.is_empty() && !leading).then(|| Token::Digits(token.parse().ok()));
        }
        if !token.starts_with(starts_identifier) {
            return None;
        }
        if !token.is_ascii() || (first && ["True", "False", "None"].contains(&token)) {
            return Some(Token::Unread);
        }
        (!KEYWORDS.contains(&token)).then(|| Token::Name(Text::from(token)))
    }

    fn operator(&mut self) -> Option<Operator> {
        let operators = [
            (" + ", Operator::Add),
            (" - ", Operator::Subtract),
            (" * ", Operator::Multiply),
            (" / ", Operator::Divide),
            (" << ", Operator::Left),
            (" >> ", Operator::Right),
        ];
        operators
            .into_iter()
            .find_map(|(spelled, operator)| self.eat(spelled).then_some(operator))
    }

    fn deeper(open: usize) -> Option<usize> {
        Some(open + 1).filter(|open| *open <= MAX_OPEN)
    }

    fn expression(&mut self, open: usize) -> Option<Node> {
        if self.eat("(") {
            let open = Self::deeper(open)?;
            let left = self.expression(open)?;
            let operator = self.operator()?;
            let right = self.expression(open)?;
            return self.eat(")").then(|| Node::Binary {
                operator,
                left: Box::new(left),
                right: Box::new(right),
            });
        }
        let first = self.token(true)?;
        if self.eat("(") {
            let held = match first {
                Token::Digits(_) => return None,
                Token::Name(target) => CASTS
                    .iter()
                    .find(|(name, _)| target == *name)
                    .map(|&(_, held)| held),
                Token::Unread => None,
            };
            let operand = self.expression(Self::deeper(open)?)?;
            return self.eat(")").then(|| Node::Cast {
                held,
                operand: Box::new(operand),
            });
        }
        let mut path = match first {
            Token::Digits(number) => return Some(Node::Number(number)),
            name => vec![name],
        };
        while self.eat("::") {
            match self.token(false)? {
                Token::Digits(_) => return None,
                name => path.push(name),
            }
        }
        let scope = match path.as_slice() {
            [_] => Scope::File,
            [Token::Name(first), ..] if *first == "crate" => Scope::Crate,
            _ => return Some(Node::Unread),
        };
        let read = path.iter().all(|name| matches!(name, Token::Name(_)));
        Some(match path.pop() {
            Some(Token::Name(name)) if read => Node::Constant { name, scope, open },
            _ => Node::Unread,
        })
    }
}

#[derive(Clone, Copy)]
enum Scope {
    File,
    Crate,
}

/// `evaluated` looks `name` up in the file at `path` or across its crate, then reads and evaluates
/// the single declaration's value text at `depth`, with `open` parentheses already open.
fn evaluated(
    sources: &mut Sources,
    constants: &mut Constants,
    path: &Text,
    name: &Text,
    depth: u32,
    scope: Scope,
    open: usize,
) -> Result<Option<u128>, Refusal> {
    let found = match scope {
        Scope::File => production(sources, constants, path, name)?,
        Scope::Crate => {
            let holders = crate_constants(sources, constants, path)?;
            let mut found = Vec::new();
            for file in holders.get(name).into_iter().flatten() {
                found.extend(production(sources, constants, file, name)?);
            }
            found
        }
    };
    let [(source, Some(text))] = found.as_slice() else {
        return Ok(None);
    };
    if depth == 0 || text.code_points().nth(MAX_EXPRESSION).is_some() {
        return Ok(None);
    }
    let Some(node) = text.to_str().and_then(|text| read(text, open)) else {
        return Ok(None);
    };
    value(sources, constants, source, &node, depth)
}

/// `value` evaluates `node` of the value text that the file at `source` declares at `depth`. A
/// binary operation evaluates its left operand, then its right, and a cast evaluates its operand
/// whatever its target.
fn value(
    sources: &mut Sources,
    constants: &mut Constants,
    source: &Text,
    node: &Node,
    depth: u32,
) -> Result<Option<u128>, Refusal> {
    Ok(match node {
        Node::Number(number) => *number,
        Node::Constant { name, scope, open } => {
            evaluated(sources, constants, source, name, depth - 1, *scope, *open)?
        }
        Node::Unread => None,
        Node::Cast { held, operand } => value(sources, constants, source, operand, depth)?
            .filter(|operand| held.is_some_and(|held| *operand <= held)),
        Node::Binary {
            operator,
            left,
            right,
        } => {
            let left = value(sources, constants, source, left, depth)?;
            let right = value(sources, constants, source, right, depth)?;
            left.zip(right)
                .and_then(|(left, right)| operator.apply(left, right))
        }
    })
}

/// `constant` returns the value of the Rust constant `name` as the file at `path` names it, from
/// the single production declaration that [`declared`] finds in that file. `path` is the text of an
/// absolute, resolved path below the root of `sources`, as `spelled_path` of the measurement frame
/// gives it for the input's anchor. A relative or
/// unresolved `path` reaches the file reader as given, and the reader uses the process's working
/// directory for a relative path, while [`resolve`] checks `path` under the root of `sources`. Each
/// read of a Rust file stands under the blob limit of `sources`. A bare name in a value
/// text is the constant of the declaring file, and a path whose first name is `crate` is the single
/// production declaration of its last name among the files of the declaring file's crate, each one
/// declaration deeper. The crate's files are those its walk finds. The walk makes its kind
/// queries while the directory's listing is open, and queries a symlink's status and tests a
/// `.rs` name once that listing is closed. The regular-file test of a
/// `.rs` name that fails with `EACCES` or `EPERM` is a fault. The crate's table files a name that starts with an ASCII upper-case letter
/// and continues with ASCII upper-case letters, digits and `_`, so a path whose last name has
/// another form has no value. A path of declarations holds at most eight of them and at most 200
/// parentheses open at once, and each value text holds at most
/// [`MAX_EXPRESSION`](super::MAX_EXPRESSION) code points. `constant` returns `None` for a name
/// with no such declaration or with several, for
/// a declaration without a value text, past those bounds, and for a text outside the forms it reads.
/// `constant` looks up each declaration before checking those bounds,
/// so `constant` propagates any refusal or fault from the ninth lookup.
/// Inside a text, each of these has no value: a cast whose target is outside `u8` to `u128`, `i8`
/// to `i128`, `usize` and `isize`, or whose operand is above the target's largest value, with
/// `usize` and `isize` at 64 bits; decimal digits, a sum, a product or a left shift
/// above `u128::MAX`; a difference below zero; a zero divisor; a path whose first name is other
/// than `crate`; and a name or a path with a name outside ASCII. Each of these texts is outside
/// those forms: a text with a raw identifier; digits with a nonzero digit behind a leading zero; a
/// name that is no identifier of Python 3.9, whose first code point fails [`starts_identifier`]
/// or another fails [`continues_identifier`], among the lister's names one with a code point
/// that Unicode assigned after 13.0 or with U+200C, U+200D, U+30FB or U+FF65; and a name among the
/// keywords of Python 3.9, except `True`, `False` or `None` as a first name, which has
/// no value. `constant` looks up and evaluates a constant again at each reference to it.
///
/// A call can start Git, Cargo to build the lister, and the lister, under the conditions of
/// [`resolve`]: the call
/// is each child's only waiter
/// until the call reaps the child, SIGCHLD stays at its default disposition or at a handler without
/// `SA_NOCLDWAIT`, and SIGPIPE stays ignored until the call returns.
///
/// # Errors
///
/// `constant` returns a fault for a root or a blob limit other than the one `constants` holds, for
/// a production `value` row without ` = `, and where the status of a `Cargo.toml` above `path` or
/// above a file that declares a constant on the path of declarations
/// fails with an error other than `ENOENT`, `ENOTDIR`, `EBADF` or `ELOOP`. A refusal of a Rust
/// file's read or listing while `constant` collects that file's constants becomes
/// `Rust source <path>: <sentence>`, with `path` as given, and the
/// refusal of a read of a crate's file passes through unchanged. While `constant` builds a
/// crate's table, it refuses a file the walk returned whose own name is a symbolic link with
/// `Rust source <file>: the entry is a symbolic link, and the scan of a crate reads regular files
/// alone`, and an entry that is a symbolic link to a directory with `Rust source <file>: the entry
/// is a symbolic link to a directory, and the scan of a crate descends directories alone`, and
/// an entry whose listing, kind or status fails with `EACCES` or `EPERM` with `Rust source
/// <entry>: the entry's <query> is denied, and the scan of a crate reads every entry below the
/// crate's directory: <error>`; later
/// lookups for the same crate reuse its table after `Constants` caches a successful scan.
/// `constant` refuses a file of the
/// crate whose bytes are not UTF-8 with `Rust source <file>: the bytes are not UTF-8 from byte
/// <offset>`, and likewise a file whose constants it collects. A refusal that [`resolve`] meets
/// while it checks a declaration's anchor, of the file's read, of the lister or of the walk of the
/// file's parent modules, becomes `Rust source <path>: <problem>` with that anchor's problem.
/// Where that walk ends with the file itself unplaced, the anchor is [`Anchor::Unplaced`] and
/// `constant` skips the declaration. The faults of the reads, the walk
/// of a crate, the lister and [`resolve`] pass through.
/// `constant` refuses a file whose path resolves to a name that is `.rs` alone or does not end in
/// `.rs` with
/// `Rust source <path>: source <path> resolves to <target>, which is no Rust file`, ahead of the
/// file's read and of the lister.
/// `constant` refuses a file whose path resolves outside the root of `sources` with
/// `Rust source <path>: path <path> is outside the repository`, ahead of the file's read and of
/// the lister.
/// `constant` refuses on [`Anchor::Refused`] with its problem and skips on [`Anchor::Excluded`].
pub fn constant(
    sources: &mut Sources,
    constants: &mut Constants,
    path: &Text,
    name: &Text,
) -> Result<Option<u128>, Refusal> {
    evaluated(sources, constants, path, name, DEPTH, Scope::File, 0)
}

#[cfg(test)]
#[path = "constants_tests.rs"]
mod tests;
