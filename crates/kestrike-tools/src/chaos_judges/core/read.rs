use std::ffi::{CString, OsStr};
use std::fs::File;
use std::io::{self, Read as _};
use std::os::fd::{AsRawFd as _, BorrowedFd, FromRawFd as _};
use std::os::unix::ffi::OsStrExt as _;
use std::os::unix::fs::OpenOptionsExt as _;
use std::path::{Path, PathBuf};

use crate::fixtures::close;
use crate::json::Text;
use crate::python_errors::{os_error_class, os_error_text};
use crate::text::text;

#[derive(Debug)]
pub enum ReadError {
    /// `read_regular` returns `Irregular` for an opened entry that is neither a regular file nor a
    /// directory.
    Irregular(Text),
    Directory(Text),
    /// The file holds more bytes than the bound, which the error carries.
    Large(Text, u64),
    /// An open, status call, or read failed. The open refuses a symbolic link in the final path
    /// component with `ELOOP` and a socket with `ENXIO`.
    System(io::Error),
}

/// `class_of` names the class Python 3.9 gives an `OSError` of the error's number. For an error
/// without a number it names the class of the error's kind.
pub(super) fn class_of(error: &io::Error) -> &'static str {
    let code = error.raw_os_error().or(match error.kind() {
        io::ErrorKind::AlreadyExists => Some(libc::EEXIST),
        io::ErrorKind::NotFound => Some(libc::ENOENT),
        io::ErrorKind::PermissionDenied => Some(libc::EACCES),
        io::ErrorKind::BrokenPipe => Some(libc::EPIPE),
        _ => None,
    });
    code.map_or("OSError", os_error_class)
}

/// Without a raw OS error code, `words_of` preserves the Rust error message. With a code,
/// `words_of` formats a Python `OSError` message, appending `: ` and the file name's `repr` when
/// `named` is `Some`.
pub(super) fn words_of(error: &io::Error, named: Option<&Text>) -> Text {
    match error.raw_os_error() {
        Some(code) => Text::from(os_error_text(code, named)),
        None => Text::from(error.to_string()),
    }
}

impl ReadError {
    /// For `Irregular`, `Directory` and `Large`, `sentence` preserves every path code point,
    /// including a lone surrogate, which `Display` writes as `\udXXX`.
    pub fn sentence(&self) -> Text {
        match self {
            Self::Irregular(path) | Self::Directory(path) => text!(path, " is no regular file"),
            Self::Large(path, bound) => {
                text!(path, " holds more than ", bound.to_string(), " bytes")
            }
            Self::System(error) => Text::from(error.to_string()),
        }
    }

    /// `raised` gives the class and the `str` of the exception the script's `read_regular` raises
    /// for a read that named the file `named`. For a directory the script's exception names
    /// `descriptor`, the number of the descriptor its interpreter opened.
    pub fn raised(&self, named: &Text, descriptor: usize) -> (&'static str, Text) {
        match self {
            Self::Irregular(_) | Self::Large(..) => ("OSError", self.sentence()),
            Self::Directory(_) => {
                let words = format!("{}: {descriptor}", os_error_text(libc::EISDIR, None));
                ("IsADirectoryError", Text::from(words))
            }
            Self::System(error) => (class_of(error), words_of(error, Some(named))),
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

/// `opened_under` opens `name` for reading with `flags` through `openat` on `directory`, and starts
/// the call again where a signal interrupts it. A relative `name` resolves from the directory the
/// descriptor holds; an absolute `name` resolves from the root.
///
/// # Errors
///
/// `opened_under` returns `ENOENT` for an empty `name`, `EINVAL` for a `name` that holds a NUL byte,
/// and the open's error.
pub(super) fn opened_under(
    directory: BorrowedFd<'_>,
    name: &Path,
    flags: libc::c_int,
) -> io::Result<File> {
    open_at(directory, name.as_os_str(), libc::O_RDONLY | flags, 0)
}

/// `created_under` opens a new file for writing. A relative `name` resolves from `directory`; an
/// absolute `name` resolves from the root. The process umask can restrict the requested permissions
/// of `0o644`.
///
/// # Errors
///
/// `created_under` returns `ENOENT` for an empty `name`, `EINVAL` for an embedded NUL byte, and the
/// `openat` error on failure, including `EEXIST` if the final entry already exists.
pub(super) fn created_under(directory: BorrowedFd<'_>, name: &OsStr) -> io::Result<File> {
    let flags = libc::O_WRONLY | libc::O_CREAT | libc::O_EXCL | libc::O_NOFOLLOW;
    open_at(directory, name, flags, 0o644)
}

/// `removed_under` resolves a relative `name` from `directory` and an absolute `name` from the root.
/// If the final entry is a symlink, the function unlinks the symlink itself.
///
/// # Errors
///
/// `removed_under` returns `EINVAL` if `name` contains a NUL byte; otherwise, it propagates any
/// `unlinkat` error.
pub(super) fn removed_under(directory: BorrowedFd<'_>, name: &OsStr) -> io::Result<()> {
    let name =
        CString::new(name.as_bytes()).map_err(|_| io::Error::from_raw_os_error(libc::EINVAL))?;
    // SAFETY: `directory` is an open descriptor and `name` a NUL-terminated string, both live for
    // the call.
    match unsafe { libc::unlinkat(directory.as_raw_fd(), name.as_ptr(), 0) } {
        0 => Ok(()),
        _ => Err(io::Error::last_os_error()),
    }
}

fn open_at(
    directory: BorrowedFd<'_>,
    name: &OsStr,
    flags: libc::c_int,
    mode: libc::c_uint,
) -> io::Result<File> {
    if name.is_empty() {
        return Err(io::Error::from_raw_os_error(libc::ENOENT));
    }
    let name =
        CString::new(name.as_bytes()).map_err(|_| io::Error::from_raw_os_error(libc::EINVAL))?;
    let flags = libc::O_CLOEXEC | flags;
    loop {
        // SAFETY: `directory` is an open descriptor and `name` a NUL-terminated string, both live for
        // the call.
        let opened = unsafe { libc::openat(directory.as_raw_fd(), name.as_ptr(), flags, mode) };
        if opened >= 0 {
            // SAFETY: `opened` is a new open descriptor that this call alone owns.
            return Ok(unsafe { File::from_raw_fd(opened) });
        }
        let error = io::Error::last_os_error();
        if error.kind() != io::ErrorKind::Interrupted {
            return Err(error);
        }
    }
}

/// `read_regular` opens `path` once with `O_RDONLY | O_NOFOLLOW | O_NONBLOCK`, tests the kind on the
/// open descriptor and reads at most `bound + 1` bytes, so the returned data holds at most `bound`
/// bytes regardless of the reported file size.
///
/// With `directory` and a nonempty relative `path`, the open is an `openat` on the descriptor. A
/// relative `path` can leave the directory through `..` or an intermediate
/// symlink; an absolute `path` resolves from the root.
///
/// # Errors
///
/// [`ReadError::Directory`] for an opened directory, [`ReadError::Irregular`] for another opened entry
/// that is no regular file, [`ReadError::Large`] for more
/// bytes than `bound`, and [`ReadError::System`] for a failed open, status call or read. With
/// `directory`, an empty `path` yields `ENOENT`. A failed close of the opened descriptor is a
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
        let kind = file.metadata().map_err(ReadError::System)?.file_type();
        if kind.is_dir() {
            return Err(ReadError::Directory(named()));
        }
        if !kind.is_file() {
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
