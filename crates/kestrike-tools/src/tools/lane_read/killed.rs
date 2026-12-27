//! `killed` reports what the `lane-supervise --end FILE` end file establishes about status 137.
//! On Linux it reads the file through [`entry`], which reopens only regular files for reading,
//! and takes at most [`TAKEN`] bytes.

use std::ffi::OsStr;
#[cfg(any(target_os = "linux", test))]
use std::io::{self, Read};
use std::path::Path;

#[cfg(target_os = "linux")]
use super::unheld::{DESCRIPTORS, Entry, Unopened, entry, on_procfs};
#[cfg(any(target_os = "linux", test))]
use crate::python_errors::strerror;
use crate::tools::lane_supervise::end::Line;

/// `TAKEN` is one byte more than the longest line, `signal 255` and its line feed, so a longer
/// file reads as no line.
#[cfg(any(target_os = "linux", test))]
const TAKEN: u64 = 12;

const SIGKILL: u8 = 9;

/// A shell reports this exit status for a command that SIGKILL ended.
const KILLED: u8 = 128 + SIGKILL;

#[derive(Debug, PartialEq, Eq)]
#[cfg_attr(not(any(target_os = "linux", test)), expect(dead_code))]
enum Found {
    Absent,
    /// `Unread` carries the reason `killed` could not obtain a usable read. A read error discards
    /// any partial result.
    Unread(String),
    /// At most [`TAKEN`] bytes from the start of a regular file.
    Bytes(Vec<u8>),
}

#[cfg(any(target_os = "linux", test))]
fn reason(error: &io::Error) -> String {
    match error.raw_os_error() {
        Some(code) => format!("[Errno {code}] {}", strerror(code)),
        None => error.to_string(),
    }
}

#[cfg(target_os = "linux")]
fn found(file: &OsStr) -> Found {
    found_within(Path::new(DESCRIPTORS), on_procfs, file)
}

#[cfg(target_os = "linux")]
fn found_within(
    descriptors: &Path,
    procfs: impl Fn(&std::fs::File) -> io::Result<bool>,
    file: &OsStr,
) -> Found {
    reading(entry(descriptors, procfs, file))
}

#[cfg(target_os = "linux")]
fn reading(opened: Result<Entry, Unopened>) -> Found {
    match opened {
        Ok(Entry::Regular(file)) => held(&file),
        Ok(Entry::Other(_)) => Found::Unread("it is no regular file".to_owned()),
        Err(Unopened::Named(error)) if error.raw_os_error() == Some(libc::ENOENT) => Found::Absent,
        Err(Unopened::Named(error) | Unopened::Status(error) | Unopened::Reopened(error)) => {
            Found::Unread(reason(&error))
        }
        Err(Unopened::Refused(words)) => Found::Unread(words),
    }
}

/// [`entry`] uses `O_PATH` and `/proc/self/fd`, which Linux provides.
#[cfg(not(target_os = "linux"))]
fn found(_file: &OsStr) -> Found {
    Found::Unread("the word killed needs Linux".to_owned())
}

#[cfg(any(target_os = "linux", test))]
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
