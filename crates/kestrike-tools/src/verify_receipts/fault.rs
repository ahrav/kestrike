//! When an input prevents a judgment, a [`Fault`] holds the class under which the verifier reports
//! that end and the reason, which names the file or the member that stopped the judgment. The
//! caller ends the command as a crash.
//!
//! A fault holds one mark beside its class and its reason: whether it stands for a reservation
//! that the allocator refused. Such a fault says nothing of the input it was read from, so a
//! judgment that turns other faults into a refusal of a lane or an entry, or judges again
//! behind them, passes this one on unchanged. The aggregate's advisory lane alone keeps it as
//! the lane's entry, which never makes the aggregate incomplete. The mark changes neither the
//! text the report prints, `<class>: <reason>` with the reservation in the reason, nor the
//! exit, 2, which are those of every other fault. [`Fault::no_room`] alone sets the mark and
//! [`Fault::found_no_room`] alone reads it.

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
    no_room: bool,
}

impl Fault {
    pub fn new(class: &'static str, reason: impl Into<Text>) -> Self {
        Self {
            class,
            reason: reason.into(),
            no_room: false,
        }
    }

    /// `no_room` is the fault of a reservation that the allocator refused, under `class` and
    /// with a `reason` that names the reservation as `<n> more bytes do not fit in memory`. It
    /// is the one place that sets the fault's mark. The fault prints as `<class>: <reason>` and
    /// ends its command at exit 2, as a fault of [`Fault::new`] does.
    pub(super) fn no_room(class: &'static str, reason: impl Into<Text>) -> Self {
        Self {
            no_room: true,
            ..Self::new(class, reason)
        }
    }

    /// `found_no_room` holds for a fault of [`Fault::no_room`] and for no other: the judgment
    /// ended at a refused reservation, which says nothing of the input.
    pub fn found_no_room(&self) -> bool {
        self.no_room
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
    /// with the path ahead of the reader's text. The fault of a read buffer that finds no room
    /// is a fault of [`Fault::no_room`].
    pub fn unread(path: &Path, unread: &Unread) -> Self {
        let reason = text!(*path, ": ", unread.to_string());
        match unread {
            Unread::Refused(_) => Self::new("ValueError", reason),
            Unread::System(_) => Self::new("OSError", reason),
            Unread::NoRoom(_) => Self::no_room("OSError", reason),
        }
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
        crash.into_fault()
    }
}

impl From<PathError> for Fault {
    fn from(error: PathError) -> Self {
        Self::system(error.path(), error.error())
    }
}
