//! The frozen validator prints Python 3.9 error messages after `cannot read` and `decided nothing`.
//! This module pairs each message of [`crate::python_errors`] with its exception's class and writes
//! the `UnicodeEncodeError` of a file name.

use std::ffi::OsStr;
use std::io;
use std::os::unix::ffi::OsStrExt as _;
use std::path::Path;

use crate::chaos_contract::locale;
use crate::json::Text;
use crate::paths::pure_os;
use crate::python_errors::{os_error_class, os_error_text, unicode_decode_text};
use crate::text::text;

/// An exception as the script prints it: `error.__class__.__name__` and `str(error)`.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Raised {
    pub class: &'static str,
    pub words: Text,
}

impl Raised {
    pub fn new(class: &'static str, words: impl Into<Text>) -> Self {
        Self {
            class,
            words: words.into(),
        }
    }

    /// `<class>: <words>`, the words cut to 200 code points as `str(error)[:200]` cuts them.
    pub fn line(&self) -> Text {
        let cut = Text::from_code_points(self.words.code_points().take(200))
            .expect("the code points of a text");
        text!(self.class, ": ", cut)
    }
}

/// `SYSTEM_CLASSES` holds `OSError` and the subclasses [`os_error_class`] names.
pub const SYSTEM_CLASSES: [&str; 15] = [
    "BlockingIOError",
    "BrokenPipeError",
    "ChildProcessError",
    "ConnectionAbortedError",
    "ConnectionRefusedError",
    "ConnectionResetError",
    "FileExistsError",
    "FileNotFoundError",
    "InterruptedError",
    "IsADirectoryError",
    "NotADirectoryError",
    "OSError",
    "PermissionError",
    "ProcessLookupError",
    "TimeoutError",
];

pub fn system(error: &io::Error, name: Option<&Text>) -> Raised {
    match error.raw_os_error() {
        Some(code) => Raised::new(os_error_class(code), os_error_text(code, name)),
        None => Raised::new("OSError", error.to_string()),
    }
}

/// `system_at` is [`system`] with the pure POSIX form of `path` as the file's name, the form
/// Python's `pathlib` gives the path it hands a system call.
pub fn system_at(error: &io::Error, path: &Path) -> Raised {
    let pure = pure_os(path.as_os_str().as_bytes());
    system(error, Some(&locale::decode(OsStr::from_bytes(&pure))))
}

/// `undecodable` gives the `UnicodeDecodeError` of a strict UTF-8 decoding of `data`.
pub fn undecodable(data: &[u8]) -> Option<Raised> {
    unicode_decode_text(data).map(|words| Raised::new("UnicodeDecodeError", words))
}

/// The `IsADirectoryError` Python's `open` raises for a directory, which the operating system's
/// read-only open accepts.
pub fn directory(name: &Text) -> Raised {
    system(&io::Error::from_raw_os_error(libc::EISDIR), Some(name))
}

/// The `ValueError` Python raises for a path that holds a NUL.
pub fn embedded_nul() -> Raised {
    Raised::new("ValueError", "embedded null byte")
}

/// `unencodable` gives the `UnicodeEncodeError` of [`locale::encode`] for a `name` the process's
/// codec rejects, and `None` when encoding succeeds.
pub fn unencodable(name: &Text) -> Option<Raised> {
    locale::encode(name).err()
}
