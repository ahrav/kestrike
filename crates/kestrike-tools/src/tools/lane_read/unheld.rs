//! `unheld` checks the workspace lane's `unheld.txt` against the lane script's `MOUNT_CASE` list.
//! Its exit 0 tells the lane that five listed tests each passed with their bodies run.
//! `kept` checks that a regular file's bytes have a given SHA-256.

use std::ffi::OsStr;
use std::fs::File;
use std::os::unix::fs::OpenOptionsExt;
use std::path::Path;

use crate::python::hexdigest;
use crate::text::newlines;
use crate::tools::json_field::document::{Stop, read, read_error};
use crate::verify_receipts::{
    READ_LIMIT, bounded_read, case_lines, mount_cases, passed_once, repeated, stands_once,
};

const CASES: usize = 5;

/// The start of the line a case that mounts prints once its body ran, ahead of the case's name.
const BODY: &str = "body ran ";

/// A test's path: two or more words of ASCII letters, digits and `_`, joined by `::`.
fn exact(name: &str) -> bool {
    let word = |part: &str| {
        !part.is_empty() && (part.bytes()).all(|byte| byte.is_ascii_alphanumeric() || byte == b'_')
    };
    name.contains("::") && name.split("::").all(word)
}

/// `gap` returns the lane's failure line for the first broken rule, or `None`. The rules, in order:
/// `script` declares `MOUNT_CASE`; the list holds five names; each is a test's path; each stands
/// once; `output` holds each name's `test <name> ... ok` and `body ran <name>` lines once each;
/// `output` holds ten lines that are a case's line in any outcome, as the credit's [`case_lines`]
/// reads one, or start with `body ran `, so no such line of another case stands.
pub fn gap(script: &str, output: &str) -> Option<String> {
    let Some(cases) = mount_cases(script) else {
        return Some("scripts/rust-lane.sh names no MOUNT_CASE, the cases that mount".to_owned());
    };
    if cases.len() != CASES {
        let count = cases.len();
        let mount = if count == 1 {
            "case that mounts"
        } else {
            "cases that mount"
        };
        return Some(format!("MOUNT_CASE lists {count} {mount}, not five"));
    }
    if let Some(name) = cases.iter().find(|name| !exact(name)) {
        return Some(format!(
            "MOUNT_CASE lists '{name}', which is no exact name of a test"
        ));
    }
    if let Some(name) = repeated(&cases) {
        return Some(format!("MOUNT_CASE lists {name} twice"));
    }
    let ran =
        |case: &str| passed_once(output, case) && stands_once(output, &format!("{BODY}{case}"));
    if let Some(unrun) = cases.iter().find(|case| !ran(case)) {
        return Some(format!(
            "the case {unrun} did not run its body and pass once outside the hold"
        ));
    }
    let bodies = (output.split('\n')).filter(|line| line.starts_with(BODY));
    let found = case_lines(output).count() + bodies.count();
    let listed = cases.len();
    (found != 2 * listed).then(|| {
        format!(
            "unheld.txt holds {found} outcome and body lines, more than one of each for each of \
             the {listed} cases that mount"
        )
    })
}

/// `unheld` returns an empty string when [`gap`] returns `None` for the contents of `script` and
/// `file`.
///
/// # Errors
///
/// When [`gap`] returns a failure line, `unheld` returns a `Stop` for exit status 1 with that
/// line on standard output. It refuses a `script` or a `file` that cannot be read as UTF-8.
pub fn unheld(script: &OsStr, file: &OsStr) -> Result<String, Stop> {
    let script = newlines(read(script)?);
    match gap(&script, &read(file)?) {
        None => Ok(String::new()),
        Some(gap) => Err(Stop::exit(1, "").after(format!("{gap}\n"))),
    }
}

/// `kept` returns an empty string when `file` opens as a regular file of at most [`READ_LIMIT`]
/// bytes whose SHA-256 equals `digest`.
///
/// # Errors
///
/// `kept` returns a `Stop` when `digest` is not 64 lowercase hexadecimal digits, when the open of
/// `file` fails, when [`bounded_read`] returns an error for the opened file, and when the bytes
/// have another SHA-256.
pub fn kept(file: &OsStr, digest: &OsStr) -> Result<String, Stop> {
    kept_within(file, digest, READ_LIMIT)
}

/// `kept_within` validates `digest` before opening `file`. `O_NOFOLLOW` makes the open reject a
/// symbolic link at the final path component, and `O_NONBLOCK` makes the open of a FIFO return at
/// once.
fn kept_within(file: &OsStr, digest: &OsStr, limit: u64) -> Result<String, Stop> {
    let hexadecimal = |byte: u8| matches!(byte, b'0'..=b'9' | b'a'..=b'f');
    let named = (digest.to_str())
        .filter(|digits| digits.len() == 64 && digits.bytes().all(hexadecimal))
        .ok_or_else(|| {
            Stop::refused(format!(
                "the digest '{}' is not 64 lowercase hexadecimal digits",
                Path::new(digest).display()
            ))
        })?;
    let shown = Path::new(file).display();
    let opened = File::options()
        .read(true)
        .custom_flags(libc::O_NOFOLLOW | libc::O_NONBLOCK | libc::O_NOCTTY)
        .open(file)
        .map_err(|error| Stop::refused(read_error(&shown, &error)))?;
    let bytes = bounded_read(opened, limit)
        .map_err(|unread| Stop::refused(format!("{shown}: {unread}")))?;
    let held = hexdigest(&bytes);
    if held == named {
        Ok(String::new())
    } else {
        Err(Stop::refused(format!(
            "{shown} holds bytes of the SHA-256 {held}, not {named}"
        )))
    }
}

#[cfg(test)]
#[path = "unheld_tests.rs"]
mod tests;
