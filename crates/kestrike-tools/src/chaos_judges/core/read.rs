use std::ffi::CString;
use std::fs::File;
use std::io::{self, Read as _};
use std::os::fd::BorrowedFd;
use std::os::unix::ffi::OsStrExt as _;
use std::os::unix::fs::OpenOptionsExt as _;
use std::path::Path;

use crate::chaos_replay::opened_at;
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

/// `read_regular` opens `path` once with `O_RDONLY | O_NOFOLLOW | O_NONBLOCK`, through `openat` on
/// `directory` where one is given, tests the kind on the open descriptor and reads at most `bound + 1`
/// bytes, so the returned data holds at most `bound` bytes regardless of the reported file size.
///
/// # Errors
///
/// [`ReadError::Irregular`] for an opened entry that is no regular file, [`ReadError::Large`] for more
/// bytes than `bound`, and [`ReadError::System`] for a failed open, status call or read. An open that
/// fails with `EINTR` triggers another open attempt. A failed close of the opened descriptor is a
/// [`ReadError::System`] that takes the place of the status call's, the kind's or the read's error.
pub fn read_regular(
    directory: Option<BorrowedFd<'_>>,
    path: &Path,
    bound: u64,
) -> Result<Vec<u8>, ReadError> {
    let flags = libc::O_RDONLY | libc::O_NOFOLLOW | libc::O_NONBLOCK;
    let opened = match directory {
        Some(directory) => CString::new(path.as_os_str().as_bytes())
            .map_err(io::Error::from)
            .and_then(|name| retried(|| opened_at(directory, &name, flags)))
            .map(File::from),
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

/// An interrupted open fails before the caller acquires a descriptor, so `retried` can repeat the call.
fn retried<T>(mut open: impl FnMut() -> io::Result<T>) -> io::Result<T> {
    loop {
        match open() {
            Err(error) if error.kind() == io::ErrorKind::Interrupted => {}
            other => return other,
        }
    }
}

#[cfg(test)]
#[path = "read_tests.rs"]
mod tests;
