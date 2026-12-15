//! `killed` reports what the `lane-supervise --end FILE` end file establishes about status 137.
//! It opens the file once, reads the entry's type at the opened descriptor and takes at most
//! [`TAKEN`] bytes through that descriptor.

use std::ffi::OsStr;
use std::fs::File;
use std::io::{self, Read};
use std::os::unix::fs::OpenOptionsExt;
use std::path::Path;

use crate::python_errors::strerror;
use crate::tools::lane_supervise::end::Line;

/// `TAKEN` is one byte more than the longest line, `signal 255` and its line feed, so a longer
/// file reads as no line.
const TAKEN: u64 = 12;

const SIGKILL: u8 = 9;

/// A shell reports this exit status for a command that SIGKILL ended.
const KILLED: u8 = 128 + SIGKILL;

#[derive(Debug, PartialEq, Eq)]
enum Found {
    Absent,
    /// `Unread` carries the reason `killed` could not obtain a usable read. A read error discards
    /// any partial result.
    Unread(String),
    /// At most [`TAKEN`] bytes from the start of a regular file.
    Bytes(Vec<u8>),
}

fn reason(error: &io::Error) -> String {
    match error.raw_os_error() {
        Some(code) => format!("[Errno {code}] {}", strerror(code)),
        None => error.to_string(),
    }
}

/// `O_NOFOLLOW` fails the open of a link at the last component. Under `O_NONBLOCK` the open of a
/// FIFO returns without a writer, and the type check then refuses the FIFO. Only `ENOENT` reads
/// as an absent file.
fn found(file: &OsStr) -> Found {
    let opened = File::options()
        .read(true)
        .custom_flags(libc::O_NOFOLLOW | libc::O_NONBLOCK | libc::O_NOCTTY)
        .open(file);
    let file = match opened {
        Ok(file) => file,
        Err(error) if error.raw_os_error() == Some(libc::ENOENT) => return Found::Absent,
        Err(error) => return Found::Unread(reason(&error)),
    };
    match file.metadata() {
        Err(error) => Found::Unread(reason(&error)),
        Ok(entry) if !entry.is_file() => Found::Unread("it is no regular file".to_owned()),
        Ok(_) => held(&file),
    }
}

fn held(source: impl Read) -> Found {
    let mut bytes = Vec::new();
    match source.take(TAKEN).read_to_end(&mut bytes) {
        Ok(_) => Found::Bytes(bytes),
        Err(error) => Found::Unread(reason(&error)),
    }
}

fn said(name: &OsStr, found: &Found) -> String {
    let name = Path::new(name).display();
    let unknown = "which of the command and its supervisor SIGKILL ended is unknown";
    let stated = match found {
        Found::Absent => {
            return format!(
                "{name} ended with 137 and no end file: SIGKILL ended the supervisor ahead of \
                 its command's start\n"
            );
        }
        Found::Unread(reason) => {
            return format!(
                "{name} ended with 137, and its end file was not read ({reason}): {unknown}\n"
            );
        }
        Found::Bytes(bytes) if bytes.is_empty() => {
            return format!(
                "{name} ended with 137 and no end of its command stated: SIGKILL ended the \
                 supervisor, and the command may still run\n"
            );
        }
        Found::Bytes(bytes) => Line::read(bytes),
    };
    match stated {
        Some(Line::Signal(SIGKILL)) => format!(
            "{name} ended with 137: SIGKILL ended the command, and its supervisor stated that \
             end\n"
        ),
        Some(Line::Exit(KILLED)) => format!(
            "{name} ended with 137: the command exited 137, and its supervisor stated that end\n"
        ),
        Some(line) => format!(
            "{name} ended with 137 behind the stated end {line} of its command: SIGKILL ended \
             the supervisor behind that statement\n"
        ),
        None => format!("{name} ended with 137, and its end file states no end: {unknown}\n"),
    }
}

/// `killed` prefixes each report with the displayed `name` and terminates the report with a
/// newline.
pub fn killed(name: &OsStr, file: &OsStr) -> String {
    said(name, &found(file))
}

#[cfg(test)]
#[path = "killed_tests.rs"]
mod tests;
