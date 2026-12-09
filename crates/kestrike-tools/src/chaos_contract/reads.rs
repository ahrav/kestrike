//! Each ask opens and reads its file as the frozen script does, so a file that changes between two
//! asks gives each ask its own bytes. [`load`] and [`read_text`] follow links and read a file of any
//! kind; [`git`] starts one Git child.

use std::collections::HashMap;
use std::ffi::{OsStr, OsString};
use std::fs::{self, File, Metadata};
use std::io::{self, Read as _};
use std::os::unix::ffi::{OsStrExt as _, OsStringExt as _};
use std::os::unix::fs::{MetadataExt as _, PermissionsExt as _};
use std::path::{Path, PathBuf};
use std::process::Stdio;

use sha1::Sha1;
use sha2::{Digest, Sha256};

use crate::chaos_contract::locale;
use crate::chaos_contract::python_json::raised;
use crate::chaos_contract::python_text::{self, Raised, system, undecodable};
use crate::chaos_judges::core::{nesting, row_digest};
use crate::environ::Environ;
use crate::git;
use crate::json::{self, Object, Text, Unfit, Value};
use crate::paths::{self, pure_os};
use crate::python::{hex, hexdigest, repr_3_9};
use crate::red_green::tree;
use crate::text::{newlines, text};

/// The nested arrays and objects that fit under Python's recursion limit of 1,000 where the script
/// reads the ledger.
pub(super) const LEDGER_DEPTH: usize = 993;
/// As [`LEDGER_DEPTH`], for the saved ledger of `--frozen`.
pub(super) const FROZEN_DEPTH: usize = 991;
/// As [`LEDGER_DEPTH`], for the ledger blob of the freeze commit.
pub(super) const BLOB_DEPTH: usize = 992;
/// As [`LEDGER_DEPTH`], for a receipt file.
pub(super) const RECEIPT_DEPTH: usize = 991;
/// As [`LEDGER_DEPTH`], for `run.json` and for a line of `history.jsonl`.
pub(super) const RECORD_DEPTH: usize = 989;
/// The nested arrays and objects of a row, the row counted, that the script's digest of the row
/// takes where it judges a receipt stale.
pub(super) const STALE_ROW_DEPTH: usize = 987;
/// As [`STALE_ROW_DEPTH`], where the script compares a row with its run's record.
pub(super) const EVIDENCE_ROW_DEPTH: usize = 988;

/// `row_digest_under` is [`row_digest`] of a `row` that nests at most `depth` arrays and objects
/// outside its `status`, the row counted.
///
/// # Errors
///
/// `row_digest_under` returns the `RecursionError` refusal of the script's encoder for a deeper row.
pub(super) fn row_digest_under(row: &Object, depth: usize) -> Result<String, Refusal> {
    let members = row
        .iter()
        .filter(|(name, _)| name.to_str() != Some("status"));
    let levels = members.map(|(_, member)| nesting(member)).max();
    if levels.unwrap_or(0).saturating_add(1) > depth {
        return Err(Refusal::failed(Text::from(
            "RecursionError: maximum recursion depth exceeded while encoding a JSON object",
        )));
    }
    Ok(row_digest(row))
}

const CHUNK: usize = 1 << 20;

/// The one line a check that ends early prints on standard error before it exits 2.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Refusal {
    line: Text,
    /// [`Refusal::failed`] keeps its `words` so a caller can print them under a lead of its own.
    raised: Option<Text>,
}

impl Refusal {
    pub fn fatal(message: Text) -> Self {
        Self {
            line: text!("validate_contract: ", message),
            raised: None,
        }
    }

    /// `failed` is the refusal of an unclassified failure, which leaves the contract's verdict
    /// undecided.
    pub fn failed(words: Text) -> Self {
        let mut refusal = Self::fatal(text!(
            "the check itself failed and decided nothing: ",
            words
        ));
        refusal.raised = Some(words);
        refusal
    }

    /// `raised_by` passes the exception's class and its words cut to 200 code points to
    /// [`Refusal::failed`].
    pub(super) fn raised_by(raised: &Raised) -> Self {
        Self::failed(raised.line())
    }

    pub fn line(&self) -> &Text {
        &self.line
    }

    pub fn raised(&self) -> Option<&Text> {
        self.raised.as_ref()
    }
}

fn embedded_nul() -> Refusal {
    Refusal::raised_by(&python_text::embedded_nul())
}

/// The links the frozen script under Python 3.9.25 resolves, one inside the target of the next,
/// at an argument check of its `main`. One link more ends the script in a `RecursionError`.
pub(super) const ARGUMENT_LINKS: usize = 992;
/// As [`ARGUMENT_LINKS`], three frames deeper: where a check resolves a path for its place
/// under the root, or the receipt directory.
pub(super) const CHECK_LINKS: usize = 989;

/// `Probe` walks a path with the steps of [`paths::resolve`] and counts the links it enters one
/// inside the target of the previous link. `seen` maps each link the walk enters to its resolved
/// path, or to `None` while the walk is inside its target.
struct Probe {
    seen: HashMap<Vec<u8>, Option<Vec<u8>>>,
    links: usize,
}

impl Probe {
    /// `walk` resolves `rest` from `path` with `depth` links entered. It gives the path and
    /// `true`, or the path and `false` where it stops at a link it is inside of or cannot read,
    /// and `None` when `depth >= self.links` and the link is absent from `seen`.
    fn walk(
        &mut self,
        mut path: Vec<u8>,
        mut rest: &[u8],
        depth: usize,
    ) -> Option<(Vec<u8>, bool)> {
        if let Some(stripped) = rest.strip_prefix(b"/") {
            rest = stripped;
            path = b"/".to_vec();
        }
        while !rest.is_empty() {
            let (name, tail) = match rest.iter().position(|&byte| byte == b'/') {
                Some(at) => (&rest[..at], &rest[at.saturating_add(1)..]),
                None => (rest, &rest[rest.len()..]),
            };
            rest = tail;
            if name.is_empty() || name == b"." {
                continue;
            }
            if name == b".." {
                path = above(&path);
                continue;
            }
            let next = paths::join(&path, name);
            let link = fs::symlink_metadata(OsStr::from_bytes(&next))
                .is_ok_and(|status| status.file_type().is_symlink());
            if !link {
                path = next;
                continue;
            }
            match self.seen.get(&next) {
                Some(Some(target)) => {
                    path = target.clone();
                    continue;
                }
                Some(None) => return Some((paths::join(&next, rest), false)),
                None => {}
            }
            if depth >= self.links {
                return None;
            }
            let Ok(target) = fs::read_link(OsStr::from_bytes(&next)) else {
                return Some((next, false));
            };
            self.seen.insert(next.clone(), None);
            let target = target.as_os_str().as_bytes();
            let (resolved, complete) = self.walk(path, target, depth.saturating_add(1))?;
            if !complete {
                return Some((paths::join(&resolved, rest), false));
            }
            path = resolved;
            self.seen.insert(next, Some(path.clone()));
        }
        Some((path, true))
    }
}

/// `above` returns `..` for an empty `path`, one more `..` behind a path that ends in `..`, and
/// otherwise the path without its last component, with the slashes before that component removed
/// unless they are the whole rest.
fn above(path: &[u8]) -> Vec<u8> {
    if path.is_empty() {
        return b"..".to_vec();
    }
    let cut = path
        .iter()
        .rposition(|&byte| byte == b'/')
        .map_or(0, |at| at.saturating_add(1));
    let (head, last) = path.split_at(cut);
    let stripped = match head.iter().rposition(|&byte| byte != b'/') {
        Some(at) => &head[..at.saturating_add(1)],
        None => head,
    };
    if last == b".." {
        paths::join(&paths::join(stripped, b".."), b"..")
    } else {
        stripped.to_vec()
    }
}

/// `resolved` resolves `path` as [`paths::resolve`] does, where its walk has at most `links`
/// nested symlinks along any target expansion.
///
/// # Errors
///
/// `resolved` returns a `decided nothing` refusal. It reports `ValueError` for an embedded NUL,
/// and Python 3.9.25's `RecursionError` when the walk encounters an unseen symlink with
/// `links` symlink expansions still active. This check precedes `paths::resolve_naming`. It reports the
/// class of [`system`] for a resolver error with an OS error code, with the name of the link where
/// [`paths::resolve_naming`] gives one, and `RuntimeError` for other
/// resolver errors. For a `paths::Loop` with a path from [`paths::resolve_naming`], the message is
/// `Symlink loop from ` followed by the `repr` of that path, the words of Python's
/// `Path.resolve`, cut to 200 code points as the script cuts an exception's words.
pub(super) fn resolved(path: &Path, links: usize) -> Result<PathBuf, Refusal> {
    if path.as_os_str().as_bytes().contains(&0) {
        return Err(embedded_nul());
    }
    let mut probe = Probe {
        seen: HashMap::new(),
        links,
    };
    if probe
        .walk(Vec::new(), path.as_os_str().as_bytes(), 0)
        .is_none()
    {
        return Err(Refusal::failed(Text::from(
            "RecursionError: maximum recursion depth exceeded while calling a Python object",
        )));
    }
    paths::resolve_naming(path).map_err(|(error, link)| {
        if error.raw_os_error().is_some() {
            let link = link.map(|link| locale::decode(OsStr::from_bytes(&link)));
            return Refusal::raised_by(&system(&error, link.as_ref()));
        }
        let looped = error
            .get_ref()
            .is_some_and(|inner| inner.is::<paths::Loop>());
        match link {
            Some(end) if looped => {
                let end = Value::String(locale::decode(OsStr::from_bytes(&end)));
                let words = text!("Symlink loop from ", repr_3_9(&end));
                Refusal::raised_by(&Raised::new("RuntimeError", words))
            }
            _ => Refusal::failed(text!("RuntimeError: ", error.to_string())),
        }
    })
}

/// `memory` reports a failed reservation as Python's `MemoryError` with empty exception text.
pub(super) fn memory(_unfit: Unfit) -> Refusal {
    Refusal::raised_by(&exhausted())
}

fn exhausted() -> Raised {
    Raised::new("MemoryError", "")
}

/// `unread` returns `Ok` with the `decided nothing` refusal for a `MemoryError`, which no handler
/// of the script takes, and `Err` with `raised` for each other exception.
pub(super) fn unread(raised: Raised) -> Result<Refusal, Raised> {
    if raised.class == "MemoryError" {
        Ok(Refusal::raised_by(&raised))
    } else {
        Err(raised)
    }
}

fn pure(path: &OsStr) -> PathBuf {
    PathBuf::from(OsString::from_vec(pure_os(path.as_bytes())))
}

/// `bytes_of` reads the file `path` names through its pure path, following links, to its end.
///
/// # Errors
///
/// `bytes_of` gives the exception Python's `open` and `read` raise: `UnicodeEncodeError` for a name
/// no file name encodes, `ValueError` for an embedded NUL, the system's error, which names the
/// pure path for a failed open and for a directory, and `MemoryError` for a read whose
/// reservation fails. A `read` that the system fails with `ENOMEM` is a system's error.
pub(super) fn bytes_of(path: &Text) -> Result<Vec<u8>, Raised> {
    bytes_at(&locale::encode(path)?)
}

/// `bytes_at` is [`bytes_of`] for a path given as its bytes. A caller that listed a directory or
/// asked a path's status passes those bytes, so its read opens the file its status call named.
pub(super) fn bytes_at(name: &OsStr) -> Result<Vec<u8>, Raised> {
    if name.as_bytes().contains(&0) {
        return Err(python_text::embedded_nul());
    }
    let name = pure(name);
    let shown = locale::decode(name.as_os_str());
    let named = |error: io::Error| system(&error, Some(&shown));
    let mut file = File::open(&name).map_err(named)?;
    if file.metadata().map_err(named)?.is_dir() {
        return Err(python_text::directory(&shown));
    }
    let mut data = Vec::new();
    file.read_to_end(&mut data)
        .map_err(|error| read_failed(&error))?;
    Ok(data)
}

/// `read_failed` gives `MemoryError` for a buffer reservation the read could not make, an
/// out-of-memory error with no OS error code, and the system's error for each other failure.
fn read_failed(error: &io::Error) -> Raised {
    if error.kind() == io::ErrorKind::OutOfMemory && error.raw_os_error().is_none() {
        exhausted()
    } else {
        system(error, None)
    }
}

/// `text_of` decodes the bytes of [`bytes_of`] as strict UTF-8 and reads `\r\n` and `\r` as `\n`.
///
/// # Errors
///
/// `text_of` propagates errors from [`bytes_of`] and returns `UnicodeDecodeError` for invalid UTF-8.
pub(super) fn text_of(path: &Text) -> Result<String, Raised> {
    text_at(&locale::encode(path)?)
}

/// `text_at` is [`text_of`] for a path given as its bytes, read by [`bytes_at`].
pub(super) fn text_at(name: &OsStr) -> Result<String, Raised> {
    String::from_utf8(bytes_at(name)?)
        .map(newlines)
        .map_err(|error| {
            undecodable(error.as_bytes())
                .unwrap_or_else(|| Raised::new("UnicodeDecodeError", error.to_string()))
        })
}

/// `document` reads `text` as one JSON document, where a member named twice keeps its first place and
/// its last value. `document` returns the inner error [`raised`] gives under `depth`.
///
/// # Errors
///
/// The outer error is a reservation the JSON reader cannot make.
pub(super) fn document(text: &str, depth: usize) -> Result<Result<Value, Raised>, Unfit> {
    let read = json::try_parse(text)?;
    Ok(match raised(text, read.as_ref().err(), depth) {
        Some(raised) => Err(raised),
        None => read.map_err(|error| Raised::new("ValueError", error.to_string())),
    })
}

/// The private-use code point that opens each mark of [`blob_document`].
const MARK: char = '\u{E000}';
/// The two letters behind a [`MARK`] that stands for the code point itself.
const KEPT: &str = "zz";

/// The reader's place in a blob across its runs of UTF-8.
#[derive(Default)]
struct Place {
    quoted: bool,
    /// Directly behind a string's backslash.
    escaped: bool,
    /// `high` stays set after a high-surrogate escape and across the next string backslash so the
    /// JSON reader can join a following low-surrogate escape.
    high: bool,
}

/// `stuffed` appends `valid`, a run of a blob's UTF-8, to `marked`. It writes each raw [`MARK`],
/// and each escape `\ue000` behind a string's backslash in either case of its `e`, as a raw
/// [`MARK`] followed by [`KEPT`]. It writes the escape of U+DC80 to U+DCFF that stands behind no
/// escape of a high surrogate as [`mark`] writes the byte the surrogate stands for, so the escape
/// and the raw byte are one spelling for the JSON reader, which keeps the last value of a member
/// named twice.
fn stuffed(valid: &str, place: &mut Place, marked: &mut String) {
    let mut rest = valid;
    while let Some(letter) = rest.chars().next() {
        rest = &rest[letter.len_utf8()..];
        let behind = std::mem::take(&mut place.escaped);
        let high = std::mem::take(&mut place.high);
        if letter == MARK {
            marked.push(MARK);
            marked.push_str(KEPT);
        } else if behind {
            let digits = rest.get(..4).filter(|digits| {
                letter == 'u' && digits.bytes().all(|digit| digit.is_ascii_hexdigit())
            });
            match digits.and_then(|digits| u32::from_str_radix(digits, 16).ok()) {
                Some(code) if code == u32::from(MARK) => {
                    marked.pop();
                    marked.push(MARK);
                    marked.push_str(KEPT);
                }
                Some(code @ 0xDC80..=0xDCFF) if !high => {
                    marked.pop();
                    mark(u8::try_from(code & 0xFF).unwrap_or(u8::MAX), marked);
                }
                Some(code) => {
                    marked.push(letter);
                    marked.push_str(&rest[..4]);
                    place.high = (0xD800..=0xDBFF).contains(&code);
                }
                None => marked.push(letter),
            }
            if digits.is_some() {
                rest = &rest[4..];
            }
        } else {
            match letter {
                '"' => place.quoted = !place.quoted,
                '\\' if place.quoted => {
                    place.escaped = true;
                    place.high = high;
                }
                _ => {}
            }
            marked.push(letter);
        }
    }
}

fn mark(byte: u8, marked: &mut String) {
    const DIGITS: &[u8; 16] = b"0123456789abcdef";
    marked.push(MARK);
    marked.push(char::from(DIGITS[usize::from(byte >> 4)]));
    marked.push(char::from(DIGITS[usize::from(byte & 15)]));
}

/// `blob_document` decodes `blob` as UTF-8 with `surrogateescape` and reads it as [`document`] reads
/// a text. For invalid UTF-8, it gives the JSON reader each invalid byte as [`MARK`] followed by
/// the byte's two hexadecimal digits and each [`MARK`] of the blob as [`stuffed`] writes it, and
/// each string of the value read takes the byte's surrogate or the code point in their place.
///
/// # Errors
///
/// The outer error is a reservation the JSON reader cannot make.
pub(super) fn blob_document(blob: &[u8], depth: usize) -> Result<Result<Value, Raised>, Unfit> {
    if let Ok(text) = std::str::from_utf8(blob) {
        return document(text, depth);
    }
    let mut marked = String::new();
    let mut place = Place::default();
    for chunk in blob.utf8_chunks() {
        stuffed(chunk.valid(), &mut place, &mut marked);
        for byte in chunk.invalid() {
            place.escaped = false;
            place.high = false;
            mark(*byte, &mut marked);
        }
    }
    Ok(document(&marked, depth)?.map(restored))
}

/// `restored` gives `value` with [`unmarked`] applied to each string and each member's name.
fn restored(value: Value) -> Value {
    match value {
        Value::String(text) => Value::String(unmarked(&text)),
        Value::Array(items) => Value::Array(items.into_iter().map(restored).collect()),
        Value::Object(object) => {
            let mut members = Object::new();
            for (name, member) in object.into_members() {
                members.insert(unmarked(&name), restored(member));
            }
            Value::Object(members)
        }
        other => other,
    }
}

/// `unmarked` gives `text` with each [`MARK`] and the two code points behind it read as the
/// surrogate U+DC00 plus the byte they write as hexadecimal digits, or as [`MARK`] alone where
/// they are no two hexadecimal digits.
fn unmarked(text: &Text) -> Text {
    let mut codes = text.code_points();
    let mut restored = Vec::new();
    while let Some(code) = codes.next() {
        if code != u32::from(MARK) {
            restored.push(code);
            continue;
        }
        let mut digit = || {
            let digit = codes.next().and_then(char::from_u32);
            digit.and_then(|digit| digit.to_digit(16))
        };
        match (digit(), digit()) {
            (Some(high), Some(low)) => restored.push(0xDC00 | (high << 4) | low),
            _ => restored.push(code),
        }
    }
    Text::from_code_points(restored).expect("the code points of a text and surrogates")
}

fn file_mode(status: &Metadata) -> &'static str {
    if status.permissions().mode() & 0o100 != 0 {
        tree::EXECUTABLE
    } else {
        tree::FILE
    }
}

/// `status` gives the pure path of `path` with its `lstat`, and `None` where `lstat` fails.
///
/// # Errors
///
/// A path with a NUL ends the check.
fn status(path: &Path) -> Result<Option<(PathBuf, Metadata)>, Refusal> {
    if path.as_os_str().as_bytes().contains(&0) {
        return Err(embedded_nul());
    }
    let name = pure(path.as_os_str());
    Ok(fs::symlink_metadata(&name)
        .ok()
        .map(|status| (name, status)))
}

/// `hashed` feeds `file` to `digest` in chunks to its end and gives the hexadecimal digest.
fn hashed<D: Digest>(mut file: File, mut digest: D) -> io::Result<String> {
    let mut chunk = vec![0; CHUNK];
    loop {
        match file.read(&mut chunk) {
            Ok(0) => return Ok(hex(&digest.finalize())),
            Ok(count) => digest.update(&chunk[..count]),
            Err(error) if error.kind() == io::ErrorKind::Interrupted => {}
            Err(error) => return Err(error),
        }
    }
}

/// `Files` checks the filesystem anew for each request.
#[derive(Debug, Default)]
pub struct Files {}

impl Files {
    pub fn new() -> Self {
        Self::default()
    }

    /// `sha256_file` returns the SHA-256 of the bytes of a regular file at the final path component,
    /// and `None` for a link, every other file type and a failed status call, open or read.
    ///
    /// # Errors
    ///
    /// `sha256_file` returns the `ValueError` refusal if `path` contains a NUL byte.
    pub fn sha256_file(&mut self, path: &Path) -> Result<Option<String>, Refusal> {
        let Some((name, status)) = status(path)? else {
            return Ok(None);
        };
        if !status.is_file() {
            return Ok(None);
        }
        let digest = File::open(&name).and_then(|file| hashed(file, Sha256::new()));
        Ok(digest.ok())
    }

    /// `tree_mode` is the mode Git records for the entry: a link, a regular file with the owner's
    /// execute bit, another regular file, or the empty text for every other entry and a failed status
    /// call.
    ///
    /// # Errors
    ///
    /// `tree_mode` returns the `ValueError` refusal if `path` contains a NUL byte.
    pub fn tree_mode(&mut self, path: &Path) -> Result<&'static str, Refusal> {
        Ok(match status(path)? {
            Some((_, status)) if status.file_type().is_symlink() => tree::LINK,
            Some((_, status)) if status.is_file() => file_mode(&status),
            _ => "",
        })
    }

    /// `blob_id` is the Git object id of a link's target or a regular file's bytes, under SHA-256 where
    /// `like` holds 64 code points and SHA-1 otherwise; `unreadable` for every other entry and a failed
    /// status call, open or read. The header of a regular file states the size its status call gave.
    ///
    /// # Errors
    ///
    /// `blob_id` returns the `ValueError` refusal if `path` contains a NUL byte.
    pub fn blob_id(&mut self, path: &Path, like: &Text) -> Result<String, Refusal> {
        let wide = like.len() == 64;
        let unreadable = || "unreadable".to_owned();
        let Some((name, status)) = status(path)? else {
            return Ok(unreadable());
        };
        let id = if status.file_type().is_symlink() {
            fs::read_link(&name).map(|target| {
                let data = target.as_os_str().as_bytes();
                if wide {
                    tree::blob_id::<Sha256>(data)
                } else {
                    tree::blob_id::<Sha1>(data)
                }
            })
        } else if status.is_file() {
            let header = format!("blob {}\0", status.size());
            File::open(&name).and_then(|file| {
                if wide {
                    hashed(file, Sha256::new().chain_update(&header))
                } else {
                    hashed(file, Sha1::new().chain_update(&header))
                }
            })
        } else {
            return Ok(unreadable());
        };
        Ok(id.unwrap_or_else(|_| unreadable()))
    }

    /// `read_object` gives the JSON object of a regular file's bytes with their SHA-256. It gives
    /// `None` for a path with a NUL, a link, another file type, a failed read, invalid UTF-8 or JSON,
    /// nesting beyond [`RECORD_DEPTH`] and a JSON value of another type.
    ///
    /// # Errors
    ///
    /// `read_object` returns the `MemoryError` refusal for a failed JSON reader allocation.
    pub fn read_object(&mut self, path: &Path) -> Result<Option<(Object, String)>, Refusal> {
        if path.as_os_str().as_bytes().contains(&0) {
            return Ok(None);
        }
        let Some((name, status)) = status(path)? else {
            return Ok(None);
        };
        if !status.is_file() {
            return Ok(None);
        }
        let data = match bytes_at(name.as_os_str()).map_err(unread) {
            Ok(data) => data,
            Err(Ok(refusal)) => return Err(refusal),
            Err(Err(_)) => return Ok(None),
        };
        let Ok(decoded) = std::str::from_utf8(&data) else {
            return Ok(None);
        };
        let decoded = newlines(decoded.to_owned());
        Ok(match document(&decoded, RECORD_DEPTH).map_err(memory)? {
            Ok(Value::Object(object)) => Some((object, hexdigest(&data))),
            _ => None,
        })
    }
}

/// `load` reads the file `path` names, following symbolic links, and returns its JSON object and the
/// digest of its bytes.
///
/// # Errors
///
/// `cannot read <path>: <class>: <words>` with the exception of [`text_of`] or of [`document`] under
/// [`LEDGER_DEPTH`], its words cut to 200 code points; `<path> is not a JSON object`; the `decided
/// nothing` refusal for a failed JSON reader allocation. `<path>` is the argument as given.
pub fn load(path: &Text) -> Result<(Object, String), Refusal> {
    load_under(path, LEDGER_DEPTH)
}

/// `load_under` is [`load`] with `depth` in the place of [`LEDGER_DEPTH`].
///
/// # Errors
///
/// As [`load`].
pub(super) fn load_under(path: &Text, depth: usize) -> Result<(Object, String), Refusal> {
    let cannot = |raised: Raised| match unread(raised) {
        Ok(refusal) => refusal,
        Err(raised) => Refusal::fatal(text!("cannot read ", path, ": ", raised.line())),
    };
    let data = bytes_of(path).map_err(cannot)?;
    let decoded = match std::str::from_utf8(&data) {
        Ok(decoded) => newlines(decoded.to_owned()),
        Err(error) => {
            let fallback = || Raised::new("UnicodeDecodeError", error.to_string());
            return Err(cannot(undecodable(&data).unwrap_or_else(fallback)));
        }
    };
    match document(&decoded, depth).map_err(memory)? {
        Ok(Value::Object(object)) => Ok((object, hexdigest(&data))),
        Ok(_) => Err(Refusal::fatal(text!(path, " is not a JSON object"))),
        Err(raised) => Err(cannot(raised)),
    }
}

/// `read_text` gives the text of a file of any kind, read to its end through the pure path with
/// links followed: strict UTF-8, with `\r\n` and `\r` read as `\n`. A FIFO with no writer blocks it.
///
/// # Errors
///
/// `cannot read <path>: <words>` with the whole words of the exception of [`text_of`].
pub fn read_text(path: &Text) -> Result<Text, Refusal> {
    text_of(path)
        .map(Text::from)
        .map_err(|raised| match unread(raised) {
            Ok(refusal) => refusal,
            Err(raised) => Refusal::fatal(text!("cannot read ", path, ": ", raised.words)),
        })
}

/// After checking `root` and `arguments` for NUL bytes, `git` attempts to start
/// `git -C <root> <arguments>` in `environ` through [`git::git_spawned`], which sets
/// `GIT_NO_REPLACE_OBJECTS=1`. The child inherits this process's standard input, as the script's
/// `subprocess.run` leaves it; the validator's tool root marks a descriptor 0 the runtime opened
/// for a process that started without one close-on-exec, so the child then starts without it.
/// `git` waits indefinitely for the child to exit. Exit 0 gives the
/// standard output bytes, and so does a child whose wait fails with `ECHILD`, as under an ignored
/// SIGCHLD, which the script's `subprocess` reads as exit 0; every other end, a signal included, gives
/// the first line of the stripped standard error, decoded with replacement characters and cut to 200
/// code points, or `git gave no reason`.
///
/// # Errors
///
/// `git` returns the `decided nothing` refusal for a root or an argument with a NUL, for a child that
/// `git::git_spawned` fails to start and for an I/O error of [`git::communicated`]. Where a buffer
/// for the child's output cannot grow, `git::communicated` kills and reaps the child, and `git`
/// returns the `MemoryError` refusal.
pub fn git(
    environ: &Environ,
    root: &Path,
    arguments: &[&OsStr],
) -> Result<Result<Vec<u8>, Text>, Refusal> {
    let root = pure(root.as_os_str());
    let mut words: Vec<&OsStr> = vec![OsStr::new("-C"), root.as_os_str()];
    words.extend_from_slice(arguments);
    if words.iter().any(|word| word.as_bytes().contains(&0)) {
        return Err(embedded_nul());
    }
    let started = git::git_spawned(environ, |git| {
        git.args(&words)
            .stdin(Stdio::inherit())
            .stdout(Stdio::piped())
            .stderr(Stdio::piped());
        Ok(())
    });
    let failed = |error| Refusal::raised_by(&system(&error, Some(&Text::from("git"))));
    let output = match git::communicated(started.map_err(failed)?) {
        Ok(output) => output,
        Err(git::Uncommunicated::Memory) => return Err(Refusal::raised_by(&exhausted())),
        Err(git::Uncommunicated::Io(error)) => return Err(failed(error)),
    };
    if output.status.is_some_and(|status| !status.success()) {
        let said = Text::from(String::from_utf8_lossy(&output.stderr).into_owned()).strip();
        let reason = match said.splitlines().first() {
            Some(first) => Text::from_code_points(first.code_points().take(200))
                .expect("the code points of a text"),
            None => Text::from("git gave no reason"),
        };
        return Ok(Err(reason));
    }
    Ok(Ok(output.stdout))
}

#[cfg(test)]
#[path = "reads_tests.rs"]
mod tests;
