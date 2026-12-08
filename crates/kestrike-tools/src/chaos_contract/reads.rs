//! The validator's reads: [`Files`] reads each path once for the life of a check, under
//! [`EVIDENCE_BOUND`], and answers its digests and its mode from that read; its JSON object comes from
//! that read or, after a digest ask, from a second read whose SHA-256 equals the first's.
//! [`Files::bytes`] reopens a path whose first read gave a SHA-256. [`load`] and [`read_text`]
//! follow links and read under [`LEDGER_BOUND`]; [`git`] refuses an embedded NUL before it attempts
//! to start one Git child.

use std::collections::HashMap;
use std::collections::hash_map::Entry as Slot;
use std::ffi::{OsStr, OsString};
use std::fs::{self, File, Metadata};
use std::io::{self, Read as _};
use std::os::unix::ffi::{OsStrExt as _, OsStringExt as _};
use std::os::unix::fs::{OpenOptionsExt as _, PermissionsExt as _};
use std::path::{Path, PathBuf};

use sha1::Sha1;
use sha2::Sha256;

use crate::chaos_judges::core::{EVIDENCE_BYTES, LEDGER_BYTES, NESTING, ParseError, nesting};
use crate::environ::Environ;
use crate::git;
use crate::json::{self, Object, Text, Unfit, Value};
use crate::paths::{self, pure_os};
use crate::python::hexdigest;
use crate::red_green::tree;
use crate::text::{newlines, text};

/// The bound on the ledger, a frozen ledger, the project file and a claim file.
pub const LEDGER_BOUND: u64 = LEDGER_BYTES;
/// `EVIDENCE_BOUND` limits Git output and reads of files outside the scope of [`LEDGER_BOUND`].
pub const EVIDENCE_BOUND: u64 = EVIDENCE_BYTES;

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

    pub fn line(&self) -> &Text {
        &self.line
    }

    pub fn raised(&self) -> Option<&Text> {
        self.raised.as_ref()
    }
}

fn embedded_nul() -> Refusal {
    Refusal::failed(Text::from("ValueError: embedded null byte"))
}

/// `resolved` resolves `path` as [`paths::resolve`] does.
///
/// # Errors
///
/// `resolved` returns a `decided nothing` refusal. It reports `ValueError` for an embedded NUL,
/// `OSError` for a resolver error with an OS error code, and `RuntimeError` for other resolver errors.
pub(super) fn resolved(path: &Path) -> Result<PathBuf, Refusal> {
    if path.as_os_str().as_bytes().contains(&0) {
        return Err(embedded_nul());
    }
    paths::resolve(path).map_err(|error: io::Error| {
        let class = if error.raw_os_error().is_some() {
            "OSError: "
        } else {
            "RuntimeError: "
        };
        Refusal::failed(text!(class, error.to_string()))
    })
}

pub(super) fn memory(unfit: Unfit) -> Refusal {
    Refusal::failed(text!("MemoryError: ", unfit.to_string()))
}

fn large(shown: Text, bound: u64) -> Refusal {
    Refusal::fatal(text!(
        shown,
        " holds more than ",
        bound.to_string(),
        " bytes"
    ))
}

fn pure(path: &OsStr) -> PathBuf {
    PathBuf::from(OsString::from_vec(pure_os(path.as_bytes())))
}

#[derive(Debug)]
struct Entry {
    /// The mode Git records for the entry, or the empty text where it records none.
    mode: &'static str,
    /// The SHA-256 of a regular file's bytes.
    sha256: Option<String>,
    /// The SHA-1 and the SHA-256 blob ids of a link's target or a regular file's bytes.
    blobs: Option<(String, String)>,
    object: Parse,
}

#[derive(Debug)]
enum Parse {
    /// A regular file whose read served a digest ask alone.
    Unasked,
    Done(Option<Object>),
}

fn bare(mode: &'static str) -> Entry {
    Entry {
        mode,
        sha256: None,
        blobs: None,
        object: Parse::Done(None),
    }
}

fn blobs(data: &[u8]) -> (String, String) {
    (tree::blob_id::<Sha1>(data), tree::blob_id::<Sha256>(data))
}

fn file_mode(status: &Metadata) -> &'static str {
    if status.permissions().mode() & 0o100 != 0 {
        tree::EXECUTABLE
    } else {
        tree::FILE
    }
}

/// `open` returns at once for a FIFO, leaves the controlling terminal as it is, and with `follow` false
/// fails with `ELOOP` where the last name is a link.
fn open(path: &Path, follow: bool) -> io::Result<File> {
    let last = if follow { 0 } else { libc::O_NOFOLLOW };
    File::options()
        .read(true)
        .custom_flags(last | libc::O_NONBLOCK | libc::O_NOCTTY)
        .open(path)
}

enum Contents {
    /// The open descriptor refers to a file type other than a regular file.
    Irregular,
    /// The file holds more than the bound.
    Large,
    Bytes(Metadata, Vec<u8>),
}

/// `contents` tests the kind on the open descriptor and reads at most `bound + 1` bytes of a regular
/// file.
///
/// # Errors
///
/// The status call or the read fails.
fn contents(file: File, bound: u64) -> io::Result<Contents> {
    let status = file.metadata()?;
    if !status.is_file() {
        return Ok(Contents::Irregular);
    }
    let mut data = Vec::new();
    file.take(bound.saturating_add(1)).read_to_end(&mut data)?;
    if u64::try_from(data.len()).map_or(true, |count| count > bound) {
        return Ok(Contents::Large);
    }
    Ok(Contents::Bytes(status, data))
}

/// `read` opens `path` once, refuses a link at the last name at the open, and reads a regular file of
/// at most `bound` bytes. A failed open, status call or read gives the entry of [`unopened`]. The
/// second member holds the bytes of a regular file.
///
/// # Errors
///
/// A regular file past `bound` ends the check.
fn read(path: &Path, bound: u64, parse: bool) -> Result<(Entry, Option<Vec<u8>>), Refusal> {
    Ok(
        match open(path, false).and_then(|file| contents(file, bound)) {
            Ok(Contents::Bytes(status, data)) => (
                Entry {
                    mode: file_mode(&status),
                    sha256: Some(hexdigest(&data)),
                    blobs: Some(blobs(&data)),
                    object: if parse {
                        Parse::Done(object_of(&data)?)
                    } else {
                        Parse::Unasked
                    },
                },
                Some(data),
            ),
            Ok(Contents::Large) => return Err(large(Text::from_os(path.as_os_str()), bound)),
            Ok(Contents::Irregular) => (bare(""), None),
            Err(_) => (unopened(path), None),
        },
    )
}

/// `unopened` classifies `path` by `lstat`: a link gets [`tree::LINK`] and, where `read_link` succeeds,
/// the blob ids of the target's bytes; a regular file gets its mode and no digest; every other entry and
/// a failed `lstat` get the empty mode.
fn unopened(path: &Path) -> Entry {
    match fs::symlink_metadata(path) {
        Ok(status) if status.file_type().is_symlink() => Entry {
            mode: tree::LINK,
            sha256: None,
            blobs: fs::read_link(path)
                .ok()
                .map(|target| blobs(target.as_os_str().as_bytes())),
            object: Parse::Done(None),
        },
        Ok(status) if status.is_file() => bare(file_mode(&status)),
        _ => bare(""),
    }
}

/// `parsed` reads strict UTF-8 as one JSON document, where a member named twice keeps its first place
/// and its last value, and refuses nesting past [`NESTING`].
///
/// # Errors
///
/// The outer error is a reservation the JSON reader cannot make.
pub(super) fn parsed(data: &[u8]) -> Result<Result<Value, ParseError>, Unfit> {
    let text = match std::str::from_utf8(data) {
        Ok(text) => text,
        Err(error) => return Ok(Err(ParseError::Unicode(error.valid_up_to()))),
    };
    let value = match json::try_parse(text)? {
        Ok(value) => value,
        Err(error) => {
            return Ok(Err(match error.reason() {
                json::DEPTH_REASON => ParseError::Deep,
                json::DIGITS_REASON => ParseError::Digits(error),
                _ => ParseError::Syntax(error),
            }));
        }
    };
    if nesting(&value) > NESTING {
        return Ok(Err(ParseError::Deep));
    }
    Ok(Ok(value))
}

/// `Files` refuses a path with a NUL before the lookup and keeps the first read of every other path,
/// a failed read and a refusal included, for the life of one check. The key and the opened name are the
/// pure POSIX form of [`pure_os`], so two spellings of one form share one read.
#[derive(Debug, Default)]
pub struct Files {
    entries: HashMap<PathBuf, Result<Entry, Refusal>>,
}

impl Files {
    pub fn new() -> Self {
        Self::default()
    }

    fn entry(&mut self, path: &Path) -> Result<&Entry, Refusal> {
        if path.as_os_str().as_bytes().contains(&0) {
            return Err(embedded_nul());
        }
        self.entries
            .entry(pure(path.as_os_str()))
            .or_insert_with_key(|name| read(name, EVIDENCE_BOUND, false).map(|(entry, _)| entry))
            .as_ref()
            .map_err(Refusal::clone)
    }

    /// `sha256_kept` gives the SHA-256 of [`Files::sha256_file`] with the bytes it was taken from where
    /// this call makes the path's first read, and with the bytes of [`Files::bytes`] where an earlier
    /// ask made that read.
    ///
    /// # Errors
    ///
    /// As [`Files::sha256_file`].
    pub fn sha256_kept(
        &mut self,
        path: &Path,
    ) -> Result<(Option<String>, Option<Vec<u8>>), Refusal> {
        let name = pure(path.as_os_str());
        if path.as_os_str().as_bytes().contains(&0) || self.entries.contains_key(&name) {
            return Ok((self.sha256_file(path)?, self.bytes(path)?));
        }
        let (entry, data) = match read(&name, EVIDENCE_BOUND, false) {
            Ok((entry, data)) => (Ok(entry), data),
            Err(refusal) => (Err(refusal), None),
        };
        let entry = self.entries.entry(name).or_insert(entry);
        Ok((entry.as_ref().map_err(Refusal::clone)?.sha256.clone(), data))
    }

    /// `sha256_file` returns the SHA-256 of the bytes of a regular file at the final path component,
    /// and `None` for a link, every other file type and a failed read.
    ///
    /// # Errors
    ///
    /// A path with a NUL, and a regular file past [`EVIDENCE_BOUND`], end the check.
    pub fn sha256_file(&mut self, path: &Path) -> Result<Option<String>, Refusal> {
        Ok(self.entry(path)?.sha256.clone())
    }

    /// `tree_mode` is the mode Git records for the entry: a link, a regular file with the owner's
    /// execute bit, another regular file, or the empty text for every other entry. A regular file whose
    /// bytes fail to read keeps its mode.
    ///
    /// # Errors
    ///
    /// A path with a NUL, and a regular file past [`EVIDENCE_BOUND`], end the check.
    pub fn tree_mode(&mut self, path: &Path) -> Result<&'static str, Refusal> {
        Ok(self.entry(path)?.mode)
    }

    /// `blob_id` is the Git object id of a link's target or a regular file's bytes, under SHA-256 where
    /// `like` holds 64 code points and SHA-1 otherwise; `unreadable` for every other entry and a failed
    /// read. The header counts the bytes read.
    ///
    /// # Errors
    ///
    /// A path with a NUL, and a regular file past [`EVIDENCE_BOUND`], end the check.
    pub fn blob_id(&mut self, path: &Path, like: &Text) -> Result<String, Refusal> {
        let wide = like.len() == 64;
        Ok(match &self.entry(path)?.blobs {
            Some((_, id)) if wide => id.clone(),
            Some((id, _)) => id.clone(),
            None => "unreadable".to_owned(),
        })
    }

    /// `bytes` gives the bytes of a second read of `path` where that read finds a regular file of at
    /// most [`EVIDENCE_BOUND`] bytes whose SHA-256 equals the first read's.
    ///
    /// # Errors
    ///
    /// As [`Files::sha256_file`], for the first read.
    pub fn bytes(&mut self, path: &Path) -> Result<Option<Vec<u8>>, Refusal> {
        let Some(first) = self.entry(path)?.sha256.clone() else {
            return Ok(None);
        };
        let name = pure(path.as_os_str());
        Ok(
            match open(&name, false).and_then(|file| contents(file, EVIDENCE_BOUND)) {
                Ok(Contents::Bytes(_, data)) if hexdigest(&data) == first => Some(data),
                _ => None,
            },
        )
    }

    /// `read_object` gives the JSON object of a regular file's bytes with their SHA-256, from the
    /// path's read in `Files`. Where a digest ask made that read, a second read parses the bytes, and its
    /// object stands where its SHA-256 equals the first read's. It gives `None` for a path with a NUL,
    /// a link, another file type, a failed read, invalid UTF-8 or JSON, nesting beyond [`NESTING`] and
    /// a JSON value of another type.
    ///
    /// # Errors
    ///
    /// A regular file larger than [`EVIDENCE_BOUND`] or a failed JSON reader allocation ends the check.
    pub fn read_object(&mut self, path: &Path) -> Result<Option<(Object, String)>, Refusal> {
        if path.as_os_str().as_bytes().contains(&0) {
            return Ok(None);
        }
        let name = pure(path.as_os_str());
        let entry = match self.entries.entry(name.clone()) {
            Slot::Occupied(found) => found.into_mut(),
            Slot::Vacant(slot) => {
                slot.insert(read(&name, EVIDENCE_BOUND, true).map(|(entry, _)| entry))
            }
        };
        let entry = entry.as_mut().map_err(|refusal| refusal.clone())?;
        if matches!(entry.object, Parse::Unasked) {
            let (again, _) = read(&name, EVIDENCE_BOUND, true)?;
            entry.object = if again.sha256 == entry.sha256 {
                again.object
            } else {
                Parse::Done(None)
            };
        }
        Ok(match (&entry.object, &entry.sha256) {
            (Parse::Done(Some(object)), Some(sha256)) => Some((object.clone(), sha256.clone())),
            _ => None,
        })
    }
}

/// # Errors
///
/// A failed JSON reader allocation ends the check.
fn object_of(data: &[u8]) -> Result<Option<Object>, Refusal> {
    Ok(match parsed(data).map_err(memory)? {
        Ok(Value::Object(object)) => Some(object),
        _ => None,
    })
}

/// Where `path.to_os()` succeeds and the name holds no NUL, `load` makes one `O_NONBLOCK` open of the
/// pure path, following symbolic links. It reads up to `LEDGER_BOUND + 1` bytes to detect an oversize
/// file, and on success returns the JSON object and the digest of the file's bytes.
///
/// # Errors
///
/// `cannot read <path>: <words>` for a failed open or read, an entry of a file type other than a
/// regular file, invalid UTF-8, invalid JSON and nesting beyond [`NESTING`]; `<path> holds more than
/// <bound> bytes`; `<path> is not a JSON object`; the `decided nothing` refusal for a failed JSON reader
/// allocation. `<path>` is the argument as given.
pub fn load(path: &Text) -> Result<(Object, String), Refusal> {
    let cannot = |words: Text| Refusal::fatal(text!("cannot read ", path, ": ", words));
    let data = bounded(path, cannot)?;
    match parsed(&data).map_err(memory)? {
        Ok(Value::Object(object)) => Ok((object, hexdigest(&data))),
        Ok(_) => Err(Refusal::fatal(text!(path, " is not a JSON object"))),
        Err(error) => Err(cannot(text!(error.class(), ": ", error.to_string()))),
    }
}

/// `read_text` reads `path` as [`load`] does, decodes its bytes as strict UTF-8, and reads `\r\n` and
/// `\r` as `\n`.
///
/// # Errors
///
/// The refusals of [`load`] for the read, and `cannot read <path>: <words>` for bytes that are no
/// UTF-8.
pub fn read_text(path: &Text) -> Result<Text, Refusal> {
    let cannot = |words: Text| Refusal::fatal(text!("cannot read ", path, ": ", words));
    let data = bounded(path, cannot)?;
    match String::from_utf8(data) {
        Ok(decoded) => Ok(Text::from(newlines(decoded))),
        Err(error) => {
            let error = ParseError::Unicode(error.utf8_error().valid_up_to());
            Err(cannot(text!(error.class(), ": ", error.to_string())))
        }
    }
}

fn bounded(path: &Text, cannot: impl Fn(Text) -> Refusal) -> Result<Vec<u8>, Refusal> {
    let Some(name) = path.to_os() else {
        return Err(cannot(Text::from(
            "UnicodeEncodeError: the path holds a surrogate that no file name encodes",
        )));
    };
    if name.as_bytes().contains(&0) {
        return Err(cannot(Text::from("ValueError: embedded null byte")));
    }
    let system = |error: io::Error| cannot(text!("OSError: ", error.to_string()));
    let file = open(&pure(&name), true).map_err(system)?;
    match contents(file, LEDGER_BOUND).map_err(system)? {
        Contents::Irregular => Err(cannot(Text::from(
            "OSError: the path names no regular file",
        ))),
        Contents::Large => Err(large(path.clone(), LEDGER_BOUND)),
        Contents::Bytes(_, data) => Ok(data),
    }
}

/// `regular` reads `path` as [`Files`] reads it, under [`EVIDENCE_BOUND`].
///
/// # Errors
///
/// `regular` returns the size-limit refusal for a file larger than [`EVIDENCE_BOUND`], and the
/// `decided nothing` refusal for an open or read error or a non-regular file.
pub(super) fn regular(path: &Path) -> Result<Vec<u8>, Refusal> {
    let system = |error: io::Error| Refusal::failed(text!("OSError: ", error.to_string()));
    let file = open(path, false).map_err(system)?;
    match contents(file, EVIDENCE_BOUND).map_err(system)? {
        Contents::Irregular => Err(Refusal::failed(Text::from(
            "OSError: the path names no regular file",
        ))),
        Contents::Large => Err(large(Text::from_os(path.as_os_str()), EVIDENCE_BOUND)),
        Contents::Bytes(_, data) => Ok(data),
    }
}

/// After checking `root` and `arguments` for NUL bytes, `git` attempts to start
/// `git -C <root> <arguments>` in `environ` through [`git::output`], which sets
/// `GIT_NO_REPLACE_OBJECTS=1` and gives the null device as standard input, and waits indefinitely for
/// the child to exit. Exit 0 gives the standard output bytes; every other end, a signal included, gives
/// the first line of the stripped standard error, decoded with replacement characters and cut to 200
/// code points, or `git gave no reason`.
///
/// # Errors
///
/// `git` returns the `decided nothing` refusal for a root or an argument with a NUL and for a child that
/// fails to start, and a [`Refusal`] for a child that exits successfully with more than
/// [`EVIDENCE_BOUND`] bytes on standard output.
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
    let output = git::output(environ, &words)
        .map_err(|error| Refusal::failed(text!("OSError: ", error.to_string())))?;
    if !output.status.success() {
        let said = Text::from(String::from_utf8_lossy(&output.stderr).into_owned()).strip();
        let reason = match said.splitlines().first() {
            Some(first) => Text::from_code_points(first.code_points().take(200))
                .expect("the code points of a text"),
            None => Text::from("git gave no reason"),
        };
        return Ok(Err(reason));
    }
    if u64::try_from(output.stdout.len()).map_or(true, |count| count > EVIDENCE_BOUND) {
        let shown: Vec<Text> = words.iter().map(|word| Text::from_os(word)).collect();
        return Err(Refusal::fatal(text!(
            "the output of git ",
            Text::join(" ", &shown),
            " holds more than ",
            EVIDENCE_BOUND.to_string(),
            " bytes"
        )));
    }
    Ok(Ok(output.stdout))
}

#[cfg(test)]
#[path = "reads_tests.rs"]
mod tests;
