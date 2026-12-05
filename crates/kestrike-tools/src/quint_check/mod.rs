//! The Quint runner builds the inputs of each [`Case`]: its texts and its argv. [`Loaded`] reads the
//! models whose witness names the families' cases take, and gives the cases in the runner's order.
//!
//! The runner refuses a case whose family has no line in [`dispatch::FAMILIES`]. [`Error::Refused`]
//! displays the runner's refusal sentence verbatim, and the runner returns [`Error::Read`] with the
//! file's path when reading or UTF-8 decoding fails.

use std::fmt;
use std::fs;
use std::io;
use std::path::{Path, PathBuf};

use crate::text::newlines;

pub mod case;
pub mod dispatch;
pub mod forms;
pub mod projection;
pub mod session;

#[cfg(test)]
mod case_tests;
#[cfg(test)]
mod dispatch_tests;
#[cfg(test)]
mod forms_tests;
#[cfg(test)]
mod pin_tests;
#[cfg(test)]
mod projection_tests;
#[cfg(test)]
mod recorded_tests;
#[cfg(test)]
mod session_tests;

pub use case::{Case, Command, Expected, Fields};
pub use dispatch::{Call, Family, Loaded, check_argv, command, constants, family_checks, inputs};
pub use projection::{Projection, projection_cases};

/// Names with their values, in order, each name once.
pub type Pairs = Vec<(String, String)>;

#[derive(Debug)]
pub enum Error {
    Refused(String),
    /// Reading `path` or decoding its bytes as UTF-8 failed. A decoding failure has kind
    /// [`io::ErrorKind::InvalidData`].
    Read {
        path: PathBuf,
        error: io::Error,
    },
}

impl fmt::Display for Error {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self {
            Self::Refused(sentence) => f.write_str(sentence),
            Self::Read { path, error } => write!(f, "{}: {error}", path.display()),
        }
    }
}

impl std::error::Error for Error {}

pub(crate) fn refused(sentence: String) -> Error {
    Error::Refused(sentence)
}

/// `read_text` reads all of `path` and normalizes `\r\n` and `\r` to `\n`.
///
/// # Errors
///
/// `read_text` returns [`Error::Read`] if reading `path` or decoding its contents as UTF-8 fails.
pub fn read_text(path: &Path) -> Result<String, Error> {
    let bytes = fs::read(path).map_err(|error| Error::Read {
        path: path.to_owned(),
        error,
    })?;
    decode(path, bytes)
}

/// # Errors
///
/// For invalid UTF-8, `decode` returns [`Error::Read`] with an underlying [`io::ErrorKind::InvalidData`]
/// error.
pub fn decode(path: &Path, bytes: Vec<u8>) -> Result<String, Error> {
    String::from_utf8(bytes)
        .map(newlines)
        .map_err(|error| Error::Read {
            path: path.to_owned(),
            error: io::Error::new(io::ErrorKind::InvalidData, error.utf8_error()),
        })
}

/// `merged` preserves `base` order. For each `(name, value)` in `over`, `merged` updates the first
/// matching pair in place or appends `(name, value)` if the name is new.
pub fn merged(base: &[(&str, &str)], over: &[(String, String)]) -> Pairs {
    let mut pairs: Pairs = base
        .iter()
        .map(|&(name, value)| (name.to_owned(), value.to_owned()))
        .collect();
    for (name, value) in over {
        match pairs.iter_mut().find(|(known, _)| known == name) {
            Some((_, held)) => held.clone_from(value),
            None => pairs.push((name.clone(), value.clone())),
        }
    }
    pairs
}

/// `repr_list` writes `items` as Python's `repr` writes a list of strings.
pub(crate) fn repr_list<'a>(items: impl IntoIterator<Item = &'a str>) -> String {
    let items: Vec<String> = items
        .into_iter()
        .map(|item| crate::text::Text::from(item).repr())
        .collect();
    format!("[{}]", items.join(", "))
}
