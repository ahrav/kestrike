//! `unheld` checks the workspace lane's `unheld.txt` against the lane script's `MOUNT_CASE` list.
//! `kept` checks that a regular file's bytes have a given SHA-256.

use std::ffi::OsStr;
#[cfg(target_os = "linux")]
use std::{ffi::CString, fs::File, io, os::unix::ffi::OsStrExt, path::Path};

#[cfg(target_os = "linux")]
use crate::python::hexdigest;
#[cfg(target_os = "linux")]
use crate::tools::json_field::document::read_error;
use crate::tools::json_field::document::{Stop, read};
#[cfg(target_os = "linux")]
pub(super) use crate::verify_receipts::{DESCRIPTORS, on_procfs};
use crate::verify_receipts::{
    MOUNT_CASE, case_lines, listed_cases, passed_once, repeated, stands_once,
};
#[cfg(target_os = "linux")]
use crate::verify_receipts::{READ_LIMIT, Unreopened, bounded_read, open_at, reopened_within};

const CASES: usize = 58;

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
///
/// - `script` declares `MOUNT_CASE`.
/// - `MOUNT_CASE` lists [`CASES`] names.
/// - Each name is a test's path.
/// - Each name appears exactly once in `MOUNT_CASE`.
/// - `output` holds each name's `test <name> ... ok` and `body ran <name>` lines once each.
/// - Every `output` line that [`case_lines`] recognizes as a case line or that starts with `body ran ` is one of
///   the two required lines of a listed name.
pub fn gap(script: &str, output: &str) -> Option<String> {
    let Some(cases) = listed_cases(script, MOUNT_CASE) else {
        return Some("scripts/rust-lane.sh names no MOUNT_CASE, the cases that mount".to_owned());
    };
    if cases.len() != CASES {
        let count = cases.len();
        let mount = if count == 1 {
            "case that mounts"
        } else {
            "cases that mount"
        };
        return Some(format!("MOUNT_CASE lists {count} {mount}, not fifty-eight"));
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
    let script = read(script)?.replace("\r\n", "\n");
    match gap(&script, &read(file)?) {
        None => Ok(String::new()),
        Some(gap) => Err(Stop::exit(1, "").after(format!("{gap}\n"))),
    }
}

/// `kept` returns an empty string when `file` names a regular file of at most [`READ_LIMIT`]
/// bytes whose SHA-256 equals `digest`.
///
/// # Errors
///
/// `kept` returns a `Stop` when `digest` is not 64 lowercase hexadecimal digits, when `file` does
/// not open or names a link, when [`DESCRIPTORS`] does not open as a directory of a procfs, when
/// the descriptor's entry there names another file than `file`, when [`bounded_read`] returns an
/// error for the file, and when the bytes have another SHA-256.
#[cfg(target_os = "linux")]
pub fn kept(file: &OsStr, digest: &OsStr) -> Result<String, Stop> {
    kept_within(Path::new(DESCRIPTORS), on_procfs, file, digest, READ_LIMIT)
}

/// The read uses `O_PATH` and `/proc/self/fd`, which Linux provides, so on every other system
/// `kept` refuses each call.
///
/// # Errors
///
/// `kept` returns a `Stop` for exit status 1 whose line names Linux.
#[cfg(not(target_os = "linux"))]
pub fn kept(_file: &OsStr, _digest: &OsStr) -> Result<String, Stop> {
    Err(Stop::refused("the word unheld-kept needs Linux"))
}

#[cfg(target_os = "linux")]
pub(super) enum Entry {
    /// A regular file, reopened for reading.
    Regular(File),
    /// An entry of another type, held through `O_PATH`.
    Other(File),
}

#[cfg(target_os = "linux")]
pub(super) enum Unopened {
    /// `Named` carries the error from opening the name with `O_PATH`.
    Named(io::Error),
    /// `Status` carries the error from querying metadata on the `O_PATH` descriptor.
    Status(io::Error),
    /// The reopen for reading or the status call on its descriptor failed.
    Reopened(io::Error),
    /// The message identifies a descriptor-directory open failure, a procfs check failure, or a
    /// device/inode mismatch.
    Refused(String),
}

/// `O_PATH | O_NOFOLLOW` pins the final component itself, including a symlink. `entry` checks the
/// pinned entry's type and reopens only regular files for reading. For a symlink, `entry` returns
/// `ELOOP` to match a read open under `O_NOFOLLOW`. The procfs check and the reopen use the same
/// open directory. The reopened file must have the device and inode numbers of the pinned entry,
/// so a caller reads the bytes of the inode whose type `entry` read.
#[cfg(target_os = "linux")]
pub(super) fn entry(
    descriptors: &Path,
    procfs: impl Fn(&File) -> io::Result<bool>,
    file: &OsStr,
) -> Result<Entry, Unopened> {
    let name = CString::new(file.as_bytes()).map_err(|_| {
        Unopened::Named(io::Error::new(
            io::ErrorKind::InvalidInput,
            "file name contained an unexpected NUL byte",
        ))
    })?;
    let held = loop {
        match open_at(None, &name, libc::O_PATH) {
            Err(error) if error.kind() == io::ErrorKind::Interrupted => {}
            opened => break opened.map_err(Unopened::Named)?,
        }
    };
    let named = held.metadata().map_err(Unopened::Status)?;
    if named.file_type().is_symlink() {
        return Err(Unopened::Named(io::Error::from_raw_os_error(libc::ELOOP)));
    }
    if !named.is_file() {
        return Ok(Entry::Other(held));
    }
    match reopened_within(descriptors, procfs, &held, &named) {
        Ok(opened) => Ok(Entry::Regular(opened)),
        Err(Unreopened::System(error)) => Err(Unopened::Reopened(error)),
        Err(Unreopened::Refused(words)) => Err(Unopened::Refused(words)),
    }
}

/// `kept_within` requires 64 lowercase hexadecimal digits in `digest` before opening `file`.
/// [`bounded_read`] requires a regular file before reading any bytes.
#[cfg(target_os = "linux")]
fn kept_within(
    descriptors: &Path,
    procfs: impl Fn(&File) -> io::Result<bool>,
    file: &OsStr,
    digest: &OsStr,
    limit: u64,
) -> Result<String, Stop> {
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
    let opened = match entry(descriptors, procfs, file) {
        Ok(Entry::Regular(opened) | Entry::Other(opened)) => opened,
        Err(Unopened::Named(error) | Unopened::Status(error) | Unopened::Reopened(error)) => {
            return Err(Stop::refused(read_error(&shown, &error)));
        }
        Err(Unopened::Refused(words)) => return Err(Stop::refused(format!("{shown}: {words}"))),
    };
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
pub(crate) mod tests;
