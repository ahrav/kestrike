use std::ffi::CString;
use std::fs::File;
use std::io::{self, Read as _};
use std::os::fd::BorrowedFd;
use std::os::unix::ffi::OsStrExt as _;
use std::os::unix::fs::OpenOptionsExt as _;
use std::path::Path;

use crate::chaos_replay::opened_at;
use crate::json::Text;

#[derive(Debug)]
pub enum ReadError {
    /// The opened entry is a FIFO, a device, a socket or a directory.
    Irregular(Text),
    /// The file holds more bytes than the bound, which the error carries.
    Large(Text, u64),
    /// An open, status call, or read failed. `O_NOFOLLOW` rejects a symbolic link in the final path
    /// component.
    System(io::Error),
}

impl std::fmt::Display for ReadError {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        match self {
            Self::Irregular(path) => write!(f, "{path} is no regular file"),
            Self::Large(path, bound) => write!(f, "{path} holds more than {bound} bytes"),
            Self::System(error) => error.fmt(f),
        }
    }
}

impl std::error::Error for ReadError {}

/// `read_regular` opens `path` once with `O_RDONLY | O_NOFOLLOW | O_NONBLOCK`, through `openat` on
/// `directory` where one is given, tests the kind on the open descriptor and reads at most `bound + 1`
/// bytes, so the returned data holds at most `bound` bytes regardless of the reported file size.
///
/// # Errors
///
/// [`ReadError::Irregular`] for an entry that is no regular file, [`ReadError::Large`] for more bytes
/// than `bound`, and [`ReadError::System`] for a failed open, status call or read.
pub fn read_regular(
    directory: Option<BorrowedFd<'_>>,
    path: &Path,
    bound: u64,
) -> Result<Vec<u8>, ReadError> {
    let flags = libc::O_RDONLY | libc::O_NOFOLLOW | libc::O_NONBLOCK;
    let opened = match directory {
        Some(directory) => CString::new(path.as_os_str().as_bytes())
            .map_err(io::Error::from)
            .and_then(|name| opened_at(directory, &name, flags))
            .map(File::from),
        None => File::options().read(true).custom_flags(flags).open(path),
    };
    let file = opened.map_err(ReadError::System)?;
    let named = || Text::from_os(path.as_os_str());
    if !file.metadata().map_err(ReadError::System)?.is_file() {
        return Err(ReadError::Irregular(named()));
    }
    let mut data = Vec::new();
    file.take(bound.saturating_add(1))
        .read_to_end(&mut data)
        .map_err(ReadError::System)?;
    if u64::try_from(data.len()).map_or(true, |read| read > bound) {
        return Err(ReadError::Large(named(), bound));
    }
    Ok(data)
}

#[cfg(test)]
#[path = "read_tests.rs"]
mod tests;
