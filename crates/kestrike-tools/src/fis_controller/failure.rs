//! [`Failure`] classifies the errors of an episode's steps, and [`SystemError`] holds a failed system
//! call as Python's `str` of an `OSError` words it.

use std::fmt;
use std::io;
use std::path::Path;

use crate::hardware_host::{Observer, ObserverError};
use crate::host_stop::Interrupted;
use crate::host_stop_controller::os_error_class;
use crate::plants::files::strerror;
use crate::python::repr_float;
use crate::text::Text;

/// A failed system call, held as its error number and the text Python's `str` gives an `OSError`:
/// `[Errno N] <the system's text>`, then `: '<name>'` for a call that names one file and
/// `: '<name>' -> '<other>'` for one that names two. An error with no number is its text alone.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct SystemError {
    errno: Option<i32>,
    text: Text,
}

impl SystemError {
    /// The error of a call that named `names`, each written as Python's `repr` of its text.
    pub fn of(error: &io::Error, names: &[&Path]) -> Self {
        Self::worded(error.raw_os_error(), &strerror(error), names)
    }

    /// An error of the number `errno` whose text is `words`.
    pub fn worded(errno: Option<i32>, words: &str, names: &[&Path]) -> Self {
        let mut text = Text::new();
        if let Some(code) = errno {
            text.push_str(&format!("[Errno {code}] "));
        }
        text.push_str(words);
        for (at, name) in names.iter().enumerate() {
            text.push_str(if at == 0 { ": " } else { " -> " });
            text.push_str(&Text::from_os(name.as_os_str()).repr());
        }
        Self { errno, text }
    }

    /// An error of the number `errno` whose text is `words`, code points and all.
    fn of_text(errno: i32, words: &Text) -> Self {
        let mut text = Text::from(format!("[Errno {errno}] "));
        text.push_text(words);
        Self {
            errno: Some(errno),
            text,
        }
    }

    pub fn errno(&self) -> Option<i32> {
        self.errno
    }
}

impl fmt::Display for SystemError {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        self.text.fmt(f)
    }
}

impl std::error::Error for SystemError {}

/// Why a step ended without its result.
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum Failure {
    /// A system call failed.
    System(SystemError),
    /// A rule refuses what the step met: the lane's rules, the seconds
    /// [`Deadlines::new`](super::Deadlines::new) takes, an out-of-order step request, an
    /// `--aws` command that does not split into words, or an effect window or a terminal window
    /// whose whole seconds pass the largest float; the text says which.
    Refused(Text),
    /// A length passes the range of the step that takes it: a sleep past the range of the clock's
    /// sleep, a call limit above 2,147,483,647 ms when `starts` returns `true`, or a wait for the
    /// case whose whole seconds pass the largest float; the text says which.
    Overflow(Text),
    /// A reply, a file or a record the step reads has no shape the step takes; the text says which.
    Unreadable(Text),
    /// `Value` carries `cannot convert float NaN to integer` when the phase bound is NaN. Only
    /// the rounding of the phase bound returns it.
    Value(Text),
    /// The signal record raised the signal.
    Interrupted(Interrupted),
}

impl fmt::Display for Failure {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self {
            Self::System(error) => error.fmt(f),
            Self::Refused(text)
            | Self::Overflow(text)
            | Self::Unreadable(text)
            | Self::Value(text) => text.fmt(f),
            Self::Interrupted(signal) => write!(f, "{signal} arrived"),
        }
    }
}

impl std::error::Error for Failure {}

impl Failure {
    /// `classed` returns `<class>: <text>`. The class is the `OSError` subclass of a system error's
    /// number, `OSError` for a system error without a number, `Stop` for a refusal,
    /// `OverflowError`, `Unreadable`, `ValueError` or `KeyboardInterrupt`. The text keeps each code
    /// point of the failure's text.
    pub fn classed(&self) -> Text {
        let class = match self {
            Self::System(error) => error.errno().map_or("OSError", os_error_class),
            Self::Refused(_) => "Stop",
            Self::Overflow(_) => "OverflowError",
            Self::Unreadable(_) => "Unreadable",
            Self::Value(_) => "ValueError",
            Self::Interrupted(_) => "KeyboardInterrupt",
        };
        let mut classed = Text::from(class);
        classed.push_str(": ");
        match self {
            Self::System(error) => classed.push_text(&error.text),
            Self::Refused(text)
            | Self::Overflow(text)
            | Self::Unreadable(text)
            | Self::Value(text) => {
                classed.push_text(text);
            }
            Self::Interrupted(_) => classed.push_str(&self.to_string()),
        }
        classed
    }
}

impl From<SystemError> for Failure {
    fn from(error: SystemError) -> Self {
        Self::System(error)
    }
}

impl From<Interrupted> for Failure {
    fn from(signal: Interrupted) -> Self {
        Self::Interrupted(signal)
    }
}

/// An observer log's failure by its kind: a signal is [`Failure::Interrupted`]; a log or an event of
/// another shape, and a field nested past what a read takes, are [`Failure::Unreadable`]; a lock
/// another holder kept past the limit is the system error of its refused attempt, worded as the
/// observer's error names the wait; a failed open of the log is the system error naming the log's
/// path, and a log that is no regular file and no directory is the error naming none; an unlock or a close that failed
/// behind an append's whole line is the failure of the step's own error; every other failure is
/// the system
/// error it carries, which names no file.
pub fn observer_failure(error: ObserverError, observer: &Observer) -> Failure {
    let named = |cause: &io::Error| cause.raw_os_error() != Some(libc::ESPIPE);
    match (error, observer.path()) {
        (ObserverError::Written { error, .. }, _) => observer_failure(*error, observer),
        (ObserverError::Open(cause), Some(path)) if named(&cause) => {
            Failure::System(SystemError::of(&cause, &[path]))
        }
        (ObserverError::Interrupted(signal), _) => Failure::Interrupted(signal),
        (ObserverError::Held { log, errno, limit }, _) => {
            let mut words = Text::from("the observer log ");
            words.push_text(&log);
            words.push_str(&format!(
                " stayed locked for {} s",
                repr_float(limit.as_secs_f64())
            ));
            Failure::System(SystemError::of_text(errno, &words))
        }
        (
            ObserverError::Directory(cause)
            | ObserverError::Open(cause)
            | ObserverError::Lock(cause)
            | ObserverError::Clock(cause)
            | ObserverError::Read(cause)
            | ObserverError::Node(cause)
            | ObserverError::Write(cause),
            _,
        ) => Failure::System(SystemError::of(&cause, &[])),
        (ObserverError::Undecodable { log }, _) => {
            Failure::Unreadable(logged("the observer log ", &log, " is no UTF-8"))
        }
        (ObserverError::TooLong { log, most }, _) => Failure::Unreadable(logged(
            "the observer log ",
            &log,
            &format!(" is longer than {most} bytes"),
        )),
        (ObserverError::Malformed { log, error }, _) => Failure::Unreadable(logged(
            "the observer log ",
            &log,
            &format!(" is malformed: {error}"),
        )),
        (ObserverError::Line { log, error }, _) => Failure::Unreadable(logged(
            "a line of the observer log ",
            &log,
            &format!(" is no JSON: {error}"),
        )),
        (ObserverError::Unterminated { log }, _) => Failure::Unreadable(logged(
            "the observer log ",
            &log,
            " ends in a line that no line feed ends",
        )),
        (error @ (ObserverError::Depth { .. } | ObserverError::Event(_)), _) => {
            Failure::Unreadable(Text::from(error.to_string()))
        }
    }
}

/// `before`, the log's name with its code points, then `after`.
fn logged(before: &str, log: &Text, after: &str) -> Text {
    let mut text = Text::from(before);
    text.push_text(log);
    text.push_str(after);
    text
}
