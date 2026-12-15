//! An end file contains `exit <code>` for a command that exited or `signal <number>` for a command
//! that a signal ended, followed by one line feed. [`Line::read`] accepts exactly the byte
//! sequences that [`Line::text`] produces.

use std::fmt;
use std::os::unix::process::ExitStatusExt;
use std::process::ExitStatus;

/// `Line` represents a command's termination status in an end file.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Line {
    Exit(u8),
    Signal(u8),
}

impl Line {
    /// `Line::of` returns `None` for stopped or continued commands. A wait status holds an exit
    /// code in eight bits and a signal's number in seven, so both fit `u8`.
    pub fn of(status: ExitStatus) -> Option<Self> {
        match (status.code(), status.signal()) {
            (Some(code), _) => u8::try_from(code).ok().map(Self::Exit),
            (None, Some(signal)) => u8::try_from(signal).ok().map(Self::Signal),
            (None, None) => None,
        }
    }

    pub fn text(self) -> String {
        format!("{self}\n")
    }

    /// `Line::read` accepts `exit` or `signal`, one space, a number from 0 to 255 in decimal
    /// digits without a sign or a leading zero, and one line feed. It returns `None` for every
    /// other input.
    pub fn read(bytes: &[u8]) -> Option<Self> {
        let (word, number) = std::str::from_utf8(bytes)
            .ok()?
            .strip_suffix('\n')?
            .split_once(' ')?;
        let number = number.parse().ok()?;
        let line = match word {
            "exit" => Self::Exit(number),
            "signal" => Self::Signal(number),
            _ => return None,
        };
        (line.text().as_bytes() == bytes).then_some(line)
    }
}

impl fmt::Display for Line {
    fn fmt(&self, shown: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self {
            Self::Exit(code) => write!(shown, "exit {code}"),
            Self::Signal(number) => write!(shown, "signal {number}"),
        }
    }
}

#[cfg(test)]
#[path = "end_tests.rs"]
mod tests;
