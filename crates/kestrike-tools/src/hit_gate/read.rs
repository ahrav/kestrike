//! The bounded read of one regular file: one open of the path, then the status, the kind and the size of
//! the opened file before any byte of it is read, the read of at most one byte past that size, and the
//! refusal of a file that read longer than its size. The open follows links and never blocks, so a named
//! pipe or a device at the path opens and is refused as no regular file.
//!
//! The opened file is closed once on every path, and a failed close stands in place of every outcome
//! after the open, a refusal included. Each sentence names the file as `<what> <path>`, with the path
//! written in the [`Form`] the caller names.

use std::ffi::OsString;
use std::fs::{File, OpenOptions};
use std::io::{self, Read};
use std::os::unix::ffi::{OsStrExt, OsStringExt};
use std::os::unix::fs::OpenOptionsExt;
use std::path::{Path, PathBuf};

use super::constants::READ_LIMIT;
use super::refusal::Refusal;
use crate::fixtures::close;
use crate::paths::pure_os;
use crate::plants::files::strerror;
use crate::text::{Text, text};

/// The form of the path a caller names: a string, or a path object, whose text is its pure POSIX form.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Form {
    /// The path stands as given and is written as Python's `repr` writes a string: `'scripts//x.json'`.
    Text,
    /// The path stands in its pure POSIX form, with empty and `.` components dropped, a root of exactly
    /// two slashes kept and an empty path read as `.`; it is written as Python's `repr` writes a path
    /// object: `PosixPath('scripts/x.json')`.
    Path,
}

/// `path` as `form` holds it: as given, or in its pure POSIX form.
fn spelled(path: &Path, form: Form) -> PathBuf {
    match form {
        Form::Text => path.to_path_buf(),
        Form::Path => PathBuf::from(OsString::from_vec(pure_os(path.as_os_str().as_bytes()))),
    }
}

/// `<what> <path>`, the path written in `form`.
fn named(path: &Path, form: Form, what: &Text) -> Text {
    let repr = Text::from_os(spelled(path, form).as_os_str()).repr();
    match form {
        Form::Text => text!(what, " ", repr),
        Form::Path => text!(what, " PosixPath(", repr, ")"),
    }
}

/// `read_file` opens `path` as `form` holds it, read-only with `O_NONBLOCK`, and reads the opened file
/// with [`read_open`]. `limit` is [`READ_LIMIT`] where the caller names none.
///
/// # Errors
///
/// A [`Refusal::refused`] `<what> <path> is unreadable: <reason>` when the open fails, the reason being
/// the system's text, or the standard library's for a path that holds a NUL byte; then each refusal of
/// [`read_open`].
pub fn read_file(
    path: &Path,
    form: Form,
    what: &Text,
    limit: Option<u64>,
) -> Result<Vec<u8>, Refusal> {
    let file = OpenOptions::new()
        .read(true)
        .custom_flags(libc::O_NONBLOCK)
        .open(spelled(path, form))
        .map_err(|error| {
            Refusal::refused(text!(
                named(path, form, what),
                " is unreadable: ",
                strerror(&error)
            ))
        })?;
    read_open(file, path, form, what, limit)
}

/// `read_open` returns the bytes of `file` when it is a regular file of at most `limit` bytes
/// ([`READ_LIMIT`] where the caller names none). The caller opened `file` read-only from `path` as `form`
/// holds it, and has read none of it, so the read starts at offset 0; `path` names the file in a
/// refusal. The read takes the size from the opened file's status, asks for one byte past it, and returns
/// a shorter read as it stands. It closes `file`.
///
/// # Errors
///
/// In order: a [`Refusal::fault`] when the status cannot be read; a [`Refusal::refused`]
/// `<what> <path> is not a regular file`, then `<what> <path> exceeds <limit> bytes` when the size passes
/// `limit`, neither reading a byte; a fault when the read fails or its bytes do not fit in memory; and
/// `<what> <path> grew while it was read` when the read returns more bytes than the size. A fault for a
/// failed close replaces each of these.
pub fn read_open(
    file: File,
    path: &Path,
    form: Form,
    what: &Text,
    limit: Option<u64>,
) -> Result<Vec<u8>, Refusal> {
    read_open_with(file, path, form, what, limit, &read_at_most, &close)
}

/// The read of at most a count of bytes of an open file, to its end where that comes first.
type Reader<'r> = &'r dyn Fn(&File, u64) -> io::Result<Vec<u8>>;

/// The close of an open file, which reports a failed `close(2)`.
type Closer<'c> = &'c dyn Fn(File) -> io::Result<()>;

/// At most `most` bytes of `file`, read until that count or the end, into room reserved for all of them.
/// An interrupted read is retried.
fn read_at_most(file: &File, most: u64) -> io::Result<Vec<u8>> {
    let mut data = Vec::new();
    data.try_reserve_exact(usize::try_from(most).unwrap_or(usize::MAX))
        .map_err(|_| {
            io::Error::new(io::ErrorKind::OutOfMemory, "the bytes do not fit in memory")
        })?;
    file.take(most).read_to_end(&mut data)?;
    Ok(data)
}

/// `read_open_with` reads as [`read_open`] does, with `read` in place of the read of the file's bytes and
/// `close` in place of its close.
fn read_open_with(
    file: File,
    path: &Path,
    form: Form,
    what: &Text,
    limit: Option<u64>,
    read: Reader<'_>,
    close: Closer<'_>,
) -> Result<Vec<u8>, Refusal> {
    let name = || named(path, form, what);
    let outcome = read_sized(&file, &name, limit.unwrap_or(READ_LIMIT), read);
    close(file)
        .map_err(|error| Refusal::fault(text!(name(), " cannot be closed: ", strerror(&error))))?;
    outcome
}

/// The bytes `read` gives for the open file when it is a regular file of at most `limit` bytes that
/// reads no longer than its size.
fn read_sized(
    file: &File,
    name: &dyn Fn() -> Text,
    limit: u64,
    read: Reader<'_>,
) -> Result<Vec<u8>, Refusal> {
    let info = file.metadata().map_err(|error| {
        Refusal::fault(text!(name(), " has no status to read: ", strerror(&error)))
    })?;
    if !info.file_type().is_file() {
        return Err(Refusal::refused(text!(name(), " is not a regular file")));
    }
    let size = info.len();
    if size > limit {
        return Err(Refusal::refused(text!(
            name(),
            " exceeds ",
            limit.to_string(),
            " bytes"
        )));
    }
    let data = read(file, size.saturating_add(1))
        .map_err(|error| Refusal::fault(text!(name(), " cannot be read: ", strerror(&error))))?;
    if u64::try_from(data.len()).expect("a length fits a u64") > size {
        return Err(Refusal::refused(text!(name(), " grew while it was read")));
    }
    Ok(data)
}

#[cfg(test)]
#[path = "read_tests.rs"]
mod tests;
