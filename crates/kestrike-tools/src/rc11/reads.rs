//! [`Reads`] caches the first successful read of each path, so the digest a receipt records and the
//! text a judgment checks come from the same bytes. [`exists`] and [`listing`] answer a lookup and a
//! directory listing as Python's `Path.exists` and `Path.glob` answer them.

use std::collections::BTreeMap;
use std::ffi::OsString;
use std::io;
use std::path::{Path, PathBuf};

use crate::plants::files::strerror;
use crate::python::hexdigest;
use crate::text::Text;

/// The bytes of each path read so far, keyed by the path as the caller named it.
#[derive(Default)]
pub struct Reads {
    files: BTreeMap<PathBuf, Vec<u8>>,
}

impl Reads {
    pub fn new() -> Self {
        Self::default()
    }

    /// `bytes` returns the bytes from the first successful read of `path`.
    ///
    /// # Errors
    ///
    /// `bytes` returns the error of the open or the read in the words of [`os_words`], and reads again
    /// on the next call for `path`.
    pub fn bytes(&mut self, path: &Path) -> io::Result<&[u8]> {
        if !self.files.contains_key(path) {
            let read = std::fs::read(path).map_err(|error| os_words(&error, path))?;
            self.files.insert(path.to_path_buf(), read);
        }
        Ok(&self.files[path])
    }

    /// `digest` is the SHA-256, in lowercase hexadecimal, of [`Reads::bytes`] of `path`.
    ///
    /// # Errors
    ///
    /// `digest` returns the errors of [`Reads::bytes`].
    pub fn digest(&mut self, path: &Path) -> io::Result<String> {
        self.bytes(path).map(hexdigest)
    }

    /// `holds` tells whether a read of `path` has succeeded.
    pub fn holds(&self, path: &Path) -> bool {
        self.files.contains_key(path)
    }

    pub fn held(&self) -> impl Iterator<Item = &Path> {
        self.files.keys().map(PathBuf::as_path)
    }
}

/// `os_words` keeps the message of an `error` with no error number. For one with a number it writes
/// `[Errno N] <system text>: <path repr>`, with [`Text::repr`] of the path, the form of Python's
/// `OSError`, and preserves `error.kind()`.
pub fn os_words(error: &io::Error, path: &Path) -> io::Error {
    let words = match error.raw_os_error() {
        Some(code) => format!(
            "[Errno {code}] {}: {}",
            strerror(error),
            Text::from_os(path.as_os_str()).repr()
        ),
        None => error.to_string(),
    };
    io::Error::new(error.kind(), words)
}

/// `exists` follows links and gives `false` where the lookup fails with `ENOENT`, `ENOTDIR`, `EBADF`
/// or `ELOOP`, the failures Python's `Path.exists` reads as absent, and for an `InvalidInput` error.
///
/// # Errors
///
/// `exists` formats the remaining errors with [`os_words`].
pub fn exists(path: &Path) -> io::Result<bool> {
    match std::fs::metadata(path) {
        Ok(_) => Ok(true),
        Err(error)
            if matches!(
                error.raw_os_error(),
                Some(libc::ENOENT | libc::ENOTDIR | libc::EBADF | libc::ELOOP)
            ) || error.kind() == io::ErrorKind::InvalidInput =>
        {
            Ok(false)
        }
        Err(error) => Err(os_words(&error, path)),
    }
}

/// `listing` gives the names of the entries of `directory` in byte order. A failed open of kind
/// `NotFound`, `NotADirectory` or `PermissionDenied` yields an empty list, as Python's `Path.glob`
/// yields no path there.
///
/// # Errors
///
/// `listing` formats any other failed open, and a failed read of an entry, with [`os_words`].
pub fn listing(directory: &Path) -> io::Result<Vec<OsString>> {
    let entries = match std::fs::read_dir(directory) {
        Ok(entries) => entries,
        Err(error)
            if matches!(
                error.kind(),
                io::ErrorKind::NotFound
                    | io::ErrorKind::NotADirectory
                    | io::ErrorKind::PermissionDenied
            ) =>
        {
            return Ok(Vec::new());
        }
        Err(error) => return Err(os_words(&error, directory)),
    };
    let mut names = Vec::new();
    for entry in entries {
        names.push(
            entry
                .map_err(|error| os_words(&error, directory))?
                .file_name(),
        );
    }
    names.sort();
    Ok(names)
}
