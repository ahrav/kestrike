use std::fs::File;
use std::io::{self, Read as _};
use std::os::fd::{AsRawFd as _, BorrowedFd};
use std::os::unix::fs::OpenOptionsExt as _;
use std::path::{Path, PathBuf};

use crate::fixtures::close;
use crate::json::Text;
use crate::text::text;

#[derive(Debug)]
pub enum ReadError {
    /// The opened entry is a FIFO, a device or a directory.
    Irregular(Text),
    /// The file holds more bytes than the bound, which the error carries.
    Large(Text, u64),
    /// An open, status call, or read failed. The open refuses a symbolic link in the final path
    /// component with `ELOOP` and a socket with `ENXIO`.
    System(io::Error),
}

impl ReadError {
    /// For `Irregular` and `Large`, `sentence` preserves every path code point, including a lone
    /// surrogate, which `Display` writes as `\udXXX`.
    pub fn sentence(&self) -> Text {
        match self {
            Self::Irregular(path) => text!(path, " is no regular file"),
            Self::Large(path, bound) => {
                text!(path, " holds more than ", bound.to_string(), " bytes")
            }
            Self::System(error) => Text::from(error.to_string()),
        }
    }
}

impl std::fmt::Display for ReadError {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        self.sentence().fmt(f)
    }
}

impl std::error::Error for ReadError {}

/// `entry_of` gives the entry of `directory` under `/proc/thread-self/fd`. The kernel resolves that
/// entry in the calling thread's descriptor table to the directory the descriptor holds, so a lookup
/// through it reaches that directory after another entry takes its name.
pub(super) fn entry_of(directory: BorrowedFd<'_>) -> PathBuf {
    PathBuf::from(format!("/proc/thread-self/fd/{}", directory.as_raw_fd()))
}

/// `opened_under` opens `name` for reading with `flags`. A relative `name` resolves through the path
/// returned by [`entry_of`]; an absolute `name` resolves from the root.
///
/// # Errors
///
/// `opened_under` returns `ENOENT` for an empty `name` and propagates the open's error.
pub(super) fn opened_under(
    directory: BorrowedFd<'_>,
    name: &Path,
    flags: libc::c_int,
) -> io::Result<File> {
    if name.as_os_str().is_empty() {
        return Err(io::Error::from_raw_os_error(libc::ENOENT));
    }
    let mut path = entry_of(directory);
    path.push(name);
    File::options().read(true).custom_flags(flags).open(path)
}

/// `read_regular` opens `path` once with `O_RDONLY | O_NOFOLLOW | O_NONBLOCK`, tests the kind on the
/// open descriptor and reads at most `bound + 1` bytes, so the returned data holds at most `bound`
/// bytes regardless of the reported file size.
///
/// With `directory` and a nonempty relative `path`, the open uses the descriptor's entry under
/// `/proc/thread-self/fd`. A relative `path` can leave the directory through `..` or an intermediate
/// symlink; an absolute `path` resolves from the root.
///
/// # Errors
///
/// [`ReadError::Irregular`] for an opened entry that is no regular file, [`ReadError::Large`] for more
/// bytes than `bound`, and [`ReadError::System`] for a failed open, status call or read. With
/// `directory`, an empty `path` yields `ENOENT`. A nonempty relative `path` yields `ENOENT` if the
/// descriptor's `/proc/thread-self/fd` entry is missing. A failed close of the opened descriptor is a
/// [`ReadError::System`] that takes the place of the status call's, the kind's or the read's error.
pub fn read_regular(
    directory: Option<BorrowedFd<'_>>,
    path: &Path,
    bound: u64,
) -> Result<Vec<u8>, ReadError> {
    let flags = libc::O_NOFOLLOW | libc::O_NONBLOCK;
    let opened = match directory {
        Some(directory) => opened_under(directory, path, flags),
        None => File::options().read(true).custom_flags(flags).open(path),
    };
    let file = opened.map_err(ReadError::System)?;
    let named = || Text::from_os(path.as_os_str());
    let read = (|| {
        if !file.metadata().map_err(ReadError::System)?.is_file() {
            return Err(ReadError::Irregular(named()));
        }
        let mut data = Vec::new();
        (&file)
            .take(bound.saturating_add(1))
            .read_to_end(&mut data)
            .map_err(ReadError::System)?;
        Ok(data)
    })();
    close(file).map_err(ReadError::System)?;
    let data = read?;
    if u64::try_from(data.len()).map_or(true, |read| read > bound) {
        return Err(ReadError::Large(named(), bound));
    }
    Ok(data)
}

#[cfg(test)]
#[path = "read_tests.rs"]
mod tests;
