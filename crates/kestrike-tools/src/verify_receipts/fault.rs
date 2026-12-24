//! When an input prevents a judgment, a [`Fault`] holds the class under which the verifier reports
//! that end and the reason, which names the file or the member that stopped the judgment. The
//! caller ends the command as a crash.

use std::fmt;
use std::io;
use std::path::Path;

use super::shared::{Crash, Unread, system};
use crate::json::{Text, Value};
use crate::ownership::PathError;
use crate::python;
use crate::python::os_error_class;
use crate::text::text;

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Fault {
    class: &'static str,
    reason: Text,
}

impl Fault {
    pub fn new(class: &'static str, reason: impl Into<Text>) -> Self {
        Self {
            class,
            reason: reason.into(),
        }
    }

    /// `system` is the fault of a system call that failed on `path`: the class Python gives the
    /// error's number, and the reason `[Errno N] <the system's text>: <path>`.
    pub fn system(path: &Path, error: &io::Error) -> Self {
        let name = python::repr_3_9(&Value::String(Text::from_os(path.as_os_str())));
        Self::new(
            error.raw_os_error().map_or("OSError", os_error_class),
            system(error, Some(&name)),
        )
    }

    /// `unread` is the fault of a read of `path` that the bounded reader ended: `ValueError` for a
    /// file it refuses and `OSError` for a failed call and for a read buffer that finds no room,
    /// with the path ahead of the reader's text.
    pub fn unread(path: &Path, unread: &Unread) -> Self {
        let class = match unread {
            Unread::Refused(_) => "ValueError",
            Unread::System(_) | Unread::NoRoom(_) => "OSError",
        };
        Self::new(class, text!(*path, ": ", unread.to_string()))
    }

    pub fn class(&self) -> &'static str {
        self.class
    }

    pub fn reason(&self) -> &Text {
        &self.reason
    }
}

impl fmt::Display for Fault {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        write!(f, "{}: {}", self.class, self.reason)
    }
}

impl std::error::Error for Fault {}

impl From<Crash> for Fault {
    fn from(crash: Crash) -> Self {
        Self::new("Crash", crash.sentence().clone())
    }
}

impl From<PathError> for Fault {
    fn from(error: PathError) -> Self {
        Self::system(error.path(), error.error())
    }
}
