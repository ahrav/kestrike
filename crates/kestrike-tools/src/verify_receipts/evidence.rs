//! A rule selects a file by name under the lane's evidence directory and reads it once. The open
//! fails if the final path component is a symbolic link, and the bytes a rule judges are those of
//! that one read.

use std::fs::File;
use std::os::unix::fs::OpenOptionsExt;
use std::path::{Path, PathBuf};

use super::fault::Fault;
use super::shared::{bounded_read, spelled};

pub(super) fn named(evidence: &Path, name: &str) -> PathBuf {
    spelled(&evidence.join(name))
}

/// `read_once` opens `path` for reading with `O_NOFOLLOW`, `O_NONBLOCK` and `O_NOCTTY` and returns
/// at most `limit` bytes of it through [`bounded_read`], which closes the file. `O_NONBLOCK` makes
/// the open of a FIFO return at once, and `O_NOCTTY` keeps a terminal at `path` from becoming the
/// process's controlling terminal.
///
/// # Errors
///
/// `read_once` returns a system fault if the open fails, including when the final component is a
/// symbolic link. It returns an unread fault if the file is nonregular, its size exceeds `limit`,
/// or [`bounded_read`] encounters an I/O error.
pub(super) fn read_once(path: &Path, limit: u64) -> Result<Vec<u8>, Fault> {
    let file = File::options()
        .read(true)
        .custom_flags(libc::O_NOFOLLOW | libc::O_NONBLOCK | libc::O_NOCTTY)
        .open(path)
        .map_err(|error| Fault::system(path, &error))?;
    bounded_read(file, limit).map_err(|unread| Fault::unread(path, &unread))
}
