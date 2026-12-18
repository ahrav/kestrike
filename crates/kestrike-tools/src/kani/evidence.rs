//! The reader of a Kani run's evidence directory.
//!
//! [`Evidence`] keeps the first successful [`Entry`] of each name, so a judgment and the receipt it
//! derives hash the bytes the judgment read. The directory itself may be a link; the reader takes
//! the type of the name below it from the name's own status, so a link at the name is refused and
//! a FIFO, a socket, a device or a directory reads as [`Entry::Irregular`] before any open. It
//! opens a regular file with `O_NOFOLLOW` and `O_NONBLOCK`, which refuse a link and return from a
//! FIFO that took the name between the status and the open.
//!
//! The reader takes a file's length from the opened descriptor and refuses a read whose count of
//! bytes differs from that length. The length check accepts same-length rewrites even with a
//! single writer of the directory.

use std::cell::RefCell;
use std::collections::BTreeMap;
use std::ffi::{OsStr, OsString};
use std::fs::{self, File, OpenOptions};
use std::io::{self, Read};
use std::os::unix::ffi::OsStrExt;
use std::os::unix::fs::OpenOptionsExt;
use std::path::{Path, PathBuf};
use std::rc::Rc;

use crate::genmc::input::parse_json;
use crate::genmc::refusal::{Code, Error, Refusal, tool_failure};
use crate::json::Value;
use crate::python::hexdigest;
use crate::text::{Text, newlines};

/// The reader accepts an evidence file whose opened descriptor reports a length of at most 1 GiB,
/// and refuses one that reports more before it reads a byte.
pub const READ_BOUND: u64 = 1 << 30;

#[derive(Debug)]
pub enum Entry {
    /// The status or the open of the name failed with `ENOENT` or `ENOTDIR`: the name or the
    /// directory is absent, or a component of the directory's path is no directory.
    Absent,
    /// The name holds an entry other than a regular file or a link.
    Irregular,
    /// A regular file: the bytes of its one read and their SHA-256.
    File { bytes: Vec<u8>, sha256: String },
    /// A regular file whose bytes [`Evidence::take`] handed to its caller: the SHA-256 of its one
    /// read.
    Digest { sha256: String },
}

/// One evidence directory, as its caller spells it, and the entry of each name read below it.
pub struct Evidence {
    path: PathBuf,
    read: RefCell<BTreeMap<OsString, Rc<Entry>>>,
}

impl Evidence {
    pub fn new(path: &Path) -> Self {
        Self {
            path: path.to_path_buf(),
            read: RefCell::new(BTreeMap::new()),
        }
    }

    pub fn path(&self) -> &Path {
        &self.path
    }

    /// `entry` caches the first successful `Entry` for each `name` and reads `name` only where the
    /// cache holds no entry for it.
    ///
    /// # Errors
    ///
    /// `entry` returns the tool failure `<name> is a symbolic link in the evidence directory` for a
    /// name whose status shows a symbolic link or whose open fails with `ELOOP`,
    /// `<name> is larger than <READ_BOUND> bytes` for a file whose opened descriptor reports a
    /// length above the bound, `<name> names no entry of the evidence directory` for a name that is
    /// empty, `.`, `..` or holds a `/`, and [`Error::Os`] for a status or an open of the name that
    /// fails with an error other than `ENOENT` or `ENOTDIR`, for a failed status of the opened
    /// descriptor, for a failed read, for a buffer of the reported length and one byte that cannot
    /// be reserved, and for a failed close after a whole read. `ENOENT` and `ENOTDIR` give
    /// [`Entry::Absent`], an entry the cache keeps. A read whose count of bytes differs from the
    /// length the opened descriptor reported gives the tool failure
    /// `<name> changed while it was read`. After an error, the next call for `name` repeats
    /// validation and retries `read_entry` if `name` passes.
    pub fn entry(&self, name: &OsStr) -> Result<Rc<Entry>, Error> {
        plain(name)?;
        if let Some(entry) = self.read.borrow().get(name) {
            return Ok(Rc::clone(entry));
        }
        let entry = Rc::new(read_entry(&self.path, name)?);
        self.read
            .borrow_mut()
            .insert(name.to_os_string(), Rc::clone(&entry));
        Ok(entry)
    }

    pub fn file(&self, name: &str) -> Result<Option<Rc<Entry>>, Error> {
        let entry = self.entry(OsStr::new(name))?;
        Ok(matches!(*entry, Entry::File { .. }).then_some(entry))
    }

    /// `take` returns the entry [`Evidence::entry`] gives for `name` and leaves the cache holding a
    /// file's [`Entry::Digest`] in its place, so the receipt binds the digest of the bytes the caller
    /// took. `take` copies the bytes of an [`Entry::File`] that another caller still holds.
    ///
    /// # Errors
    ///
    /// `take` returns the errors of [`Evidence::entry`].
    pub fn take(&self, name: &OsStr) -> Result<Entry, Error> {
        let entry = self.entry(name)?;
        let sha256 = match &*entry {
            Entry::File { sha256, .. } | Entry::Digest { sha256 } => sha256.clone(),
            Entry::Absent => return Ok(Entry::Absent),
            Entry::Irregular => return Ok(Entry::Irregular),
        };
        let digest = Rc::new(Entry::Digest { sha256 });
        self.read.borrow_mut().insert(name.to_os_string(), digest);
        Ok(
            Rc::try_unwrap(entry).unwrap_or_else(|shared| match &*shared {
                Entry::File { bytes, sha256 } => Entry::File {
                    bytes: bytes.clone(),
                    sha256: sha256.clone(),
                },
                Entry::Digest { sha256 } => Entry::Digest {
                    sha256: sha256.clone(),
                },
                Entry::Absent => Entry::Absent,
                Entry::Irregular => Entry::Irregular,
            }),
        )
    }

    /// `json` normalizes newlines in the UTF-8 text before parsing it.
    ///
    /// # Errors
    ///
    /// `json` returns the tool failure `unreadable <path>: <words>` for [`Entry::Absent`],
    /// [`Entry::Irregular`], [`Entry::Digest`] (a file whose bytes [`Evidence::take`] handed to its
    /// caller), invalid UTF-8, or [`Error::Value`] from `parse_json`. It propagates
    /// [`Error::Runtime`] for nesting deeper than [`crate::json::MAX_DEPTH`] and the errors of
    /// [`Evidence::entry`].
    pub fn json(&self, name: &str) -> Result<Value, Error> {
        let path = self.path.join(name);
        let unreadable = |words: &dyn std::fmt::Display| {
            Error::Refusal(Refusal::new(
                Code::ToolFailure,
                format!("unreadable {}: {words}", path.display()),
            ))
        };
        let entry = self.entry(OsStr::new(name))?;
        let bytes = match &*entry {
            Entry::File { bytes, .. } => bytes,
            Entry::Absent => {
                return Err(unreadable(&io::Error::from_raw_os_error(libc::ENOENT)));
            }
            Entry::Irregular => return Err(unreadable(&"no regular file")),
            Entry::Digest { .. } => return Err(unreadable(&"its bytes were taken")),
        };
        let text = std::str::from_utf8(bytes).map_err(|error| unreadable(&error))?;
        match parse_json(&newlines(text.to_owned())) {
            Err(Error::Value(words)) => Err(unreadable(&words)),
            parsed => parsed,
        }
    }

    /// # Errors
    ///
    /// `names` returns an empty vector if `read_dir` reports `ENOENT` or `ENOTDIR`. It returns
    /// [`Error::Os`] for other `read_dir` errors and for errors during iteration.
    pub fn names(&self) -> Result<Vec<OsString>, Error> {
        let listed = match fs::read_dir(&self.path) {
            Ok(listed) => listed,
            Err(error) if gone(&error) => return Ok(Vec::new()),
            Err(error) => return Err(Error::Os(error)),
        };
        let mut names = Vec::new();
        for entry in listed {
            names.push(entry.map_err(Error::Os)?.file_name());
        }
        Ok(names)
    }
}

fn gone(error: &io::Error) -> bool {
    matches!(
        error.raw_os_error(),
        Some(libc::ENOENT) | Some(libc::ENOTDIR)
    )
}

fn read_entry(directory: &Path, name: &OsStr) -> Result<Entry, Error> {
    Ok(match read_file(directory, name, READ_BOUND)? {
        Found::Absent => Entry::Absent,
        Found::Irregular => Entry::Irregular,
        Found::Bytes(bytes) => {
            let sha256 = hexdigest(&bytes);
            Entry::File { bytes, sha256 }
        }
    })
}

#[derive(Debug)]
pub(super) enum Found {
    Absent,
    Irregular,
    Bytes(Vec<u8>),
}

/// `read_file` returns [`Found::Bytes`] with the contents of the regular file `name` of `directory`
/// where the opened descriptor reports a length of at most `bound` bytes, the read gives that many
/// bytes and the close succeeds. It returns [`Found::Absent`] where the status or the open of the
/// name fails with `ENOENT` or `ENOTDIR`: the name or `directory` is absent, or a component of
/// `directory` is no directory. It returns [`Found::Irregular`] where the status of the name shows
/// a FIFO, a socket, a device or a directory, or the status of the opened descriptor shows another
/// type than a regular file. `read_file` repeats a read that fails as interrupted.
///
/// # Errors
///
/// `read_file` returns these tool failures:
///
/// - `<name> names no entry of the evidence directory` for a name that is empty, `.`, `..` or
///   holds a `/`;
/// - `<name> is a symbolic link in the evidence directory` for a name whose status shows a
///   symbolic link or whose open fails with `ELOOP`;
/// - `<name> is larger than <bound> bytes` for a file whose opened descriptor reports a length
///   above `bound`;
/// - `<name> changed while it was read` for a read whose count of bytes differs from the length
///   the opened descriptor reported.
///
/// It returns [`Error::Os`] where a status or the open fails with another error, where the buffer
/// for the reported length and one byte cannot be reserved, where the read fails (the last of
/// [`INTERRUPTIONS`] interrupted reads in a row included), and where the close of the descriptor
/// fails after a whole read. After every outcome other than a whole read, a refused read included,
/// `read_file` drops the close's error and returns that outcome.
pub(super) fn read_file(directory: &Path, name: &OsStr, bound: u64) -> Result<Found, Error> {
    read_file_closed(directory, name, bound, crate::fixtures::close)
}

fn plain(name: &OsStr) -> Result<(), Error> {
    let bytes = name.as_bytes();
    if bytes.is_empty() || bytes == b"." || bytes == b".." || bytes.contains(&b'/') {
        return Err(tool_failure(format!(
            "{} names no entry of the evidence directory",
            Text::from_os(name)
        )));
    }
    Ok(())
}

fn read_file_closed(
    directory: &Path,
    name: &OsStr,
    bound: u64,
    close: impl FnOnce(File) -> io::Result<()>,
) -> Result<Found, Error> {
    plain(name)?;
    let shown = Text::from_os(name);
    let link = || {
        tool_failure(format!(
            "{shown} is a symbolic link in the evidence directory"
        ))
    };
    let path = directory.join(name);
    match fs::symlink_metadata(&path) {
        Ok(found) if found.file_type().is_symlink() => return Err(link()),
        Ok(found) if !found.is_file() => return Ok(Found::Irregular),
        Ok(_) => {}
        Err(error) if gone(&error) => return Ok(Found::Absent),
        Err(error) => return Err(Error::Os(error)),
    }
    let opened = OpenOptions::new()
        .read(true)
        .custom_flags(libc::O_NOFOLLOW | libc::O_NONBLOCK | libc::O_NOCTTY)
        .open(path);
    let file = match opened {
        Ok(file) => file,
        Err(error) if error.raw_os_error() == Some(libc::ELOOP) => return Err(link()),
        Err(error) if gone(&error) => return Ok(Found::Absent),
        Err(error) => return Err(Error::Os(error)),
    };
    read_opened(file, &shown, bound, close)
}

fn read_opened(
    file: File,
    shown: &Text,
    bound: u64,
    close: impl FnOnce(File) -> io::Result<()>,
) -> Result<Found, Error> {
    let read = file.metadata().and_then(|status| {
        if status.is_file() {
            read_within(&file, status.len(), bound)
        } else {
            Ok(Ended::Irregular)
        }
    });
    let closed = close(file);
    match read.map_err(Error::Os)? {
        Ended::Whole(bytes) => {
            closed.map_err(Error::Os)?;
            Ok(Found::Bytes(bytes))
        }
        Ended::Irregular => Ok(Found::Irregular),
        Ended::Larger => Err(tool_failure(format!(
            "{shown} is larger than {bound} bytes"
        ))),
        Ended::Changed => Err(tool_failure(format!("{shown} changed while it was read"))),
    }
}

enum Ended {
    Whole(Vec<u8>),
    Irregular,
    Larger,
    Changed,
}

/// `read_within` requests one extra byte to detect content beyond the reported `length`.
fn read_within(reader: impl Read, length: u64, bound: u64) -> io::Result<Ended> {
    if length > bound {
        return Ok(Ended::Larger);
    }
    let room = usize::try_from(length)
        .ok()
        .and_then(|length| length.checked_add(1))
        .ok_or(io::ErrorKind::OutOfMemory)?;
    let bytes = filled(reader, room)?;
    Ok(if bytes.len() as u64 == length {
        Ended::Whole(bytes)
    } else {
        Ended::Changed
    })
}

const INTERRUPTIONS: u32 = 32;

/// `Patient` ends its stream at the last of `INTERRUPTIONS` interrupted reads in a row and keeps
/// that error in `spent`, so `read_to_end` returns and `filled` reports the error.
struct Patient<R> {
    inner: R,
    interrupted: u32,
    spent: Option<io::Error>,
}

impl<R: Read> Read for Patient<R> {
    fn read(&mut self, buffer: &mut [u8]) -> io::Result<usize> {
        loop {
            match self.inner.read(buffer) {
                Err(error) if error.kind() == io::ErrorKind::Interrupted => {
                    self.interrupted = self.interrupted.saturating_add(1);
                    if self.interrupted >= INTERRUPTIONS {
                        self.spent = Some(error);
                        return Ok(0);
                    }
                }
                read => {
                    self.interrupted = 0;
                    return read;
                }
            }
        }
    }
}

fn filled(reader: impl Read, room: usize) -> io::Result<Vec<u8>> {
    let mut bytes = Vec::new();
    bytes
        .try_reserve_exact(room)
        .map_err(|_| io::ErrorKind::OutOfMemory)?;
    let mut patient = Patient {
        inner: reader,
        interrupted: 0,
        spent: None,
    };
    patient.by_ref().take(room as u64).read_to_end(&mut bytes)?;
    match patient.spent {
        Some(error) => Err(error),
        None => Ok(bytes),
    }
}

#[cfg(test)]
#[path = "evidence_tests.rs"]
mod tests;
