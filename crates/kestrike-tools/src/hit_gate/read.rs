//! The bounded read of one regular file: one open of the path, then the status, the kind and the size of
//! the opened file before any byte of it is read, the read of at most one byte past that size, and the
//! refusal of a file that read longer than its size. The open follows links and never blocks, so a named
//! pipe or a device at the path opens and is refused as no regular file.
//!
//! The opened file is closed once on every path, and a failed close stands in place of every outcome
//! after the open, a refusal included. Each sentence names the file as `<what> <path>`, with the path
//! written in the [`Form`] the caller names.

use std::fs::{File, OpenOptions};
use std::io::{self, Read};
use std::os::unix::fs::OpenOptionsExt;
use std::path::Path;

use super::constants::READ_LIMIT;
use super::refusal::Refusal;
use crate::fixtures::close;
use crate::plants::files::strerror;
use crate::text::{Text, text};

/// The form a path takes in a refusal's sentence.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Form {
    /// The path as Python's `repr` writes a string: `'scripts/x.json'`.
    Text,
    /// The path as Python's `repr` writes a path object: `PosixPath('scripts/x.json')`.
    Path,
}

/// `<what> <path>`, the path written in `form`.
fn named(path: &Path, form: Form, what: &Text) -> Text {
    let repr = Text::from_os(path.as_os_str()).repr();
    match form {
        Form::Text => text!(what, " ", repr),
        Form::Path => text!(what, " PosixPath(", repr, ")"),
    }
}

/// `read_file` opens `path` read-only with `O_NONBLOCK` and reads the opened file with [`read_open`].
/// `limit` is [`READ_LIMIT`] where the caller names none.
///
/// # Errors
///
/// A [`Refusal::refused`] `<what> <path> is unreadable: <reason>` when the open fails, the reason being
/// the system's text, a NUL byte in the path included; then each refusal of [`read_open`].
pub fn read_file(
    path: &Path,
    form: Form,
    what: &Text,
    limit: Option<u64>,
) -> Result<Vec<u8>, Refusal> {
    let file = OpenOptions::new()
        .read(true)
        .custom_flags(libc::O_NONBLOCK)
        .open(path)
        .map_err(|error| {
            Refusal::refused(text!(
                named(path, form, what),
                " is unreadable: ",
                strerror(&error)
            ))
        })?;
    read_open(file, path, form, what, limit)
}

/// `read_open` returns the bytes of `file`, opened from `path`, when it is a regular file of at most
/// `limit` bytes ([`READ_LIMIT`] where the caller names none). It reads the size from the opened file's
/// status, asks for one byte past it, and returns a shorter read as it stands. It closes `file`.
///
/// # Errors
///
/// In order: a [`Refusal::fault`] when the status cannot be read; a [`Refusal::refused`]
/// `<what> <path> is not a regular file`, then `<what> <path> exceeds <limit> bytes` when the size passes
/// `limit`, neither reading a byte; a fault when the read fails; and `<what> <path> grew while it was
/// read` when the read returns more bytes than the size. A fault for a failed close replaces each of
/// these.
pub fn read_open(
    file: File,
    path: &Path,
    form: Form,
    what: &Text,
    limit: Option<u64>,
) -> Result<Vec<u8>, Refusal> {
    read_open_with(file, path, form, what, limit, &read_at_most)
}

/// The read of at most a count of bytes of an open file, to its end where that comes first.
type Reader<'r> = &'r dyn Fn(&File, u64) -> io::Result<Vec<u8>>;

/// At most `most` bytes of `file`, read until that count or the end. An interrupted read is retried.
fn read_at_most(file: &File, most: u64) -> io::Result<Vec<u8>> {
    let mut data = Vec::with_capacity(usize::try_from(most).unwrap_or(0));
    file.take(most).read_to_end(&mut data)?;
    Ok(data)
}

/// `read_open_with` reads as [`read_open`] does, with `read` in place of the read of the file's bytes.
fn read_open_with(
    file: File,
    path: &Path,
    form: Form,
    what: &Text,
    limit: Option<u64>,
    read: Reader<'_>,
) -> Result<Vec<u8>, Refusal> {
    let name = || named(path, form, what);
    let outcome = read_sized(&file, &name, limit.unwrap_or(READ_LIMIT), read);
    close(file)
        .map_err(|error| Refusal::fault(text!(name(), " cannot be closed: ", strerror(&error))))?;
    let (data, size) = outcome?;
    let read = u64::try_from(data.len()).expect("a length fits a u64");
    if read > size {
        return Err(Refusal::refused(text!(name(), " grew while it was read")));
    }
    Ok(data)
}

/// The bytes `read` gives for the open file and the size its status read, when it is a regular file of
/// at most `limit` bytes.
fn read_sized(
    file: &File,
    name: &dyn Fn() -> Text,
    limit: u64,
    read: Reader<'_>,
) -> Result<(Vec<u8>, u64), Refusal> {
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
    Ok((data, size))
}

#[cfg(test)]
#[path = "read_tests.rs"]
mod tests;
