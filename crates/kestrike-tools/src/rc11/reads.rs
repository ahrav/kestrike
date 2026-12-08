//! [`Reads`] caches the first successful read of each path, so the digest a receipt records and the
//! text a judgment checks come from the same bytes.

use std::collections::BTreeMap;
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
    /// `bytes` propagates open and read errors and reads again on the next call for `path`.
    pub fn bytes(&mut self, path: &Path) -> io::Result<&[u8]> {
        if !self.files.contains_key(path) {
            let read = std::fs::read(path)?;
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
