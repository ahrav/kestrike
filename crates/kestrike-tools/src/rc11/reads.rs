//! [`Reads`] caches the first successful read of each path, so the digest a receipt records and the
//! text a judgment checks come from the same bytes. [`exists`] and [`listing`] answer a lookup and a
//! directory listing as Python's `Path.exists` and `Path.glob` answer them.

use std::collections::BTreeMap;
use std::ffi::OsString;
use std::io::{self, Read};
use std::os::unix::fs::OpenOptionsExt;
use std::path::{Path, PathBuf};

use crate::plants::files::strerror;
use crate::python::hexdigest;
use crate::text::Text;

/// The bytes of each path read so far, keyed by the path as the caller named it, and the [`Refusal`]
/// of each path whose [`Reads::unlinked`] call failed.
#[derive(Default)]
pub struct Reads {
    files: BTreeMap<PathBuf, Vec<u8>>,
    refused: BTreeMap<PathBuf, Option<(io::ErrorKind, String)>>,
}

/// The failure of a [`Reads::unlinked`] call: `Linked` for `ELOOP`, and `Failed` with the error in
/// the words of [`os_words`] for every other error.
pub enum Refusal {
    Linked,
    Failed(io::Error),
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

    /// `refusal` gives the [`Refusal`] of the last failed [`Reads::unlinked`] call on `path`, and
    /// `None` where no such call has failed.
    pub fn refusal(&self, path: &Path) -> Option<Refusal> {
        self.refused.get(path).map(|failed| match failed {
            None => Refusal::Linked,
            Some((kind, words)) => Refusal::Failed(io::Error::new(*kind, words.clone())),
        })
    }

    /// `unlinked` returns cached bytes for `path`. On a cache miss it opens `path` with `O_NOFOLLOW`
    /// and caches the bytes after a successful read; `O_NOFOLLOW` applies to the final component.
    ///
    /// # Errors
    ///
    /// On a cache miss `unlinked` records the [`Refusal`] of `path` when the open or the read fails. It
    /// wraps
    /// `ELOOP`, the error of an open whose final component is a symbolic link, in an error holding
    /// [`Linked`], and formats every other error with [`os_words`].
    pub fn unlinked(&mut self, path: &Path) -> io::Result<&[u8]> {
        if !self.files.contains_key(path) {
            let mut bytes = Vec::new();
            std::fs::OpenOptions::new()
                .read(true)
                .custom_flags(libc::O_NOFOLLOW)
                .open(path)
                .and_then(|mut file| file.read_to_end(&mut bytes))
                .map_err(|error| {
                    let (failed, error) = if error.raw_os_error() == Some(libc::ELOOP) {
                        (None, io::Error::other(Linked))
                    } else {
                        let error = os_words(&error, path);
                        (Some((error.kind(), error.to_string())), error)
                    };
                    self.refused.insert(path.to_path_buf(), failed);
                    error
                })?;
            self.files.insert(path.to_path_buf(), bytes);
        }
        Ok(&self.files[path])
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

/// `listing` gives the names of the entries of `directory` in byte order, and an empty list where
/// [`exists`] gives `false` for `directory`, which it calls ahead of the open. A failed open of kind
/// `NotFound`, `NotADirectory` or `PermissionDenied`, or with `ELOOP`, yields an empty list.
///
/// # Errors
///
/// `listing` returns the error of [`exists`], and formats any other failed open and a failed read of
/// an entry with [`os_words`].
pub fn listing(directory: &Path) -> io::Result<Vec<OsString>> {
    if !exists(directory)? {
        return Ok(Vec::new());
    }
    let entries = match std::fs::read_dir(directory) {
        Ok(entries) => entries,
        Err(error)
            if matches!(
                error.kind(),
                io::ErrorKind::NotFound
                    | io::ErrorKind::NotADirectory
                    | io::ErrorKind::PermissionDenied
            ) || error.raw_os_error() == Some(libc::ELOOP) =>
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

#[derive(Debug)]
pub struct Linked;

impl std::fmt::Display for Linked {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.write_str("a symbolic link")
    }
}

impl std::error::Error for Linked {}

pub fn is_linked(error: &io::Error) -> bool {
    error.get_ref().is_some_and(|inner| inner.is::<Linked>())
}
