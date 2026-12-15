//! A rule selects a file by name under the lane's evidence directory and reads it once. The open
//! fails if the final path component is a symbolic link, and the bytes a rule judges are those of
//! that one read. [`read_committed`] reads a file of the checkout, with links followed.

use std::fs::File;
use std::io;
use std::os::unix::fs::OpenOptionsExt;
use std::path::{Path, PathBuf};

use super::fault::Fault;
use super::shared::{bounded_read, spelled};

pub(super) fn named(evidence: &Path, name: &str) -> PathBuf {
    spelled(&evidence.join(name))
}

/// `O_NOFOLLOW` makes `open` reject a symbolic link at the final path component. `O_NONBLOCK`
/// makes the open of a FIFO return at once, and `O_NOCTTY` keeps a terminal at `path` from
/// becoming the process's controlling terminal.
fn open(path: &Path) -> io::Result<File> {
    File::options()
        .read(true)
        .custom_flags(libc::O_NOFOLLOW | libc::O_NONBLOCK | libc::O_NOCTTY)
        .open(path)
}

/// `opened` is the file [`open`] opens at `path`, or `None` where the open finds no entry there:
/// `ENOENT`, or `ENOTDIR` for a path through a file.
///
/// # Errors
///
/// `opened` returns a system fault for every other failed open, including when the final
/// component is a symbolic link.
pub(super) fn opened(path: &Path) -> Result<Option<File>, Fault> {
    match open(path) {
        Ok(file) => Ok(Some(file)),
        Err(error) if matches!(error.raw_os_error(), Some(libc::ENOENT | libc::ENOTDIR)) => {
            Ok(None)
        }
        Err(error) => Err(Fault::system(path, &error)),
    }
}

/// `read_open` returns at most `limit` bytes of `file`, which [`bounded_read`] closes.
///
/// # Errors
///
/// `read_open` returns an unread fault, which names `path`, if the file is nonregular, its size
/// exceeds `limit`, or [`bounded_read`] encounters an I/O error.
pub(super) fn read_open(file: File, path: &Path, limit: u64) -> Result<Vec<u8>, Fault> {
    bounded_read(file, limit).map_err(|unread| Fault::unread(path, &unread))
}

/// # Errors
///
/// `read_once` returns a system fault if [`open`] fails, including when the final component is a
/// symbolic link or no entry stands at `path`, and the fault of [`read_open`].
pub(super) fn read_once(path: &Path, limit: u64) -> Result<Vec<u8>, Fault> {
    let file = open(path).map_err(|error| Fault::system(path, &error))?;
    read_open(file, path, limit)
}

/// `read_committed` reads a file of the checkout at `path` once and follows symbolic links. It
/// opens the file with `O_NONBLOCK` and `O_NOCTTY`, as [`open`] does, so the open of a FIFO
/// waits for no writer and [`read_open`] refuses the FIFO as a file that is not regular.
///
/// # Errors
///
/// `read_committed` returns a system fault if the open fails and the fault of [`read_open`].
pub(super) fn read_committed(path: &Path, limit: u64) -> Result<Vec<u8>, Fault> {
    let file = File::options()
        .read(true)
        .custom_flags(libc::O_NONBLOCK | libc::O_NOCTTY)
        .open(path)
        .map_err(|error| Fault::system(path, &error))?;
    read_open(file, path, limit)
}
