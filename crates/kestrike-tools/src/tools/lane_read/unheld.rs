//! `unheld` checks the workspace lane's `unheld.txt` against the lane script's `MOUNT_CASE` list.
//! Its exit 0 tells the lane that seven listed tests each passed with their bodies run.
//! `kept` checks that a regular file's bytes have a given SHA-256.

use std::ffi::OsStr;
#[cfg(target_os = "linux")]
use std::{
    ffi::CString,
    fs::File,
    io,
    os::fd::{AsRawFd, FromRawFd, OwnedFd, RawFd},
    os::unix::fs::{MetadataExt, OpenOptionsExt},
    path::Path,
};

#[cfg(target_os = "linux")]
use crate::python::hexdigest;
use crate::text::newlines;
#[cfg(target_os = "linux")]
use crate::tools::json_field::document::read_error;
use crate::tools::json_field::document::{Stop, read};
#[cfg(target_os = "linux")]
use crate::verify_receipts::{READ_LIMIT, bounded_read};
use crate::verify_receipts::{case_lines, mount_cases, passed_once, repeated, stands_once};

const CASES: usize = 7;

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
/// `script` declares `MOUNT_CASE`; the list holds seven names; each is a test's path; each stands
/// once; `output` holds each name's `test <name> ... ok` and `body ran <name>` lines once each;
/// `output` holds fourteen lines that are a case's line in any outcome, as the credit's [`case_lines`]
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
        return Some(format!("MOUNT_CASE lists {count} {mount}, not seven"));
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

/// The directory whose entries name this process's descriptors.
#[cfg(target_os = "linux")]
pub(super) const DESCRIPTORS: &str = "/proc/self/fd";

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

/// `on_procfs` reads the filesystem type of the open `directory` with `fstatfs` and compares it
/// with `PROC_SUPER_MAGIC`.
///
/// # Errors
///
/// The error of a failed `fstatfs`.
#[cfg(target_os = "linux")]
pub(super) fn on_procfs(directory: &File) -> io::Result<bool> {
    let mut found = std::mem::MaybeUninit::<libc::statfs>::zeroed();
    // SAFETY: `found` is writable for one `statfs`, and the descriptor is open for the borrow of
    // `directory`.
    let read = unsafe { libc::fstatfs(directory.as_raw_fd(), found.as_mut_ptr()) };
    if read != 0 {
        return Err(io::Error::last_os_error());
    }
    // SAFETY: the zeroed bytes are a valid `statfs`, which the `fstatfs` that returned 0 filled.
    let found = unsafe { found.assume_init() };
    Ok(i128::from(found.f_type) == i128::from(libc::PROC_SUPER_MAGIC))
}

/// `reopened` opens the entry `number` of the open directory `descriptors` for reading, with
/// `O_NONBLOCK` and `O_NOCTTY`. The name resolves from the held directory, so the open reaches
/// the directory whose filesystem the caller read.
///
/// # Errors
///
/// The error of a failed `openat`.
#[cfg(target_os = "linux")]
fn reopened(descriptors: &File, number: RawFd) -> io::Result<File> {
    let name = CString::new(number.to_string()).expect("a decimal number holds no NUL");
    let flags = libc::O_RDONLY | libc::O_NONBLOCK | libc::O_NOCTTY | libc::O_CLOEXEC;
    // SAFETY: `name` is NUL-terminated and outlives the call, `descriptors` is open for its
    // borrow, and the flags open an existing entry, so `openat` takes no mode.
    let opened = unsafe { libc::openat(descriptors.as_raw_fd(), name.as_ptr(), flags) };
    if opened < 0 {
        return Err(io::Error::last_os_error());
    }
    // SAFETY: a return of 0 or more is a new descriptor that this call alone owns.
    Ok(File::from(unsafe { OwnedFd::from_raw_fd(opened) }))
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
    /// The `O_PATH` open or the status call on its descriptor failed. A link gives `ELOOP`.
    Named(io::Error),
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
    let held = File::options()
        .read(true)
        .custom_flags(libc::O_PATH | libc::O_NOFOLLOW)
        .open(file)
        .map_err(Unopened::Named)?;
    let named = held.metadata().map_err(Unopened::Named)?;
    if named.file_type().is_symlink() {
        return Err(Unopened::Named(io::Error::from_raw_os_error(libc::ELOOP)));
    }
    if !named.is_file() {
        return Ok(Entry::Other(held));
    }
    let needed = |words: String| {
        Unopened::Refused(format!(
            "{} {words}, which the read needs",
            descriptors.display()
        ))
    };
    let directory = File::options()
        .read(true)
        .custom_flags(libc::O_DIRECTORY | libc::O_NOFOLLOW)
        .open(descriptors)
        .map_err(|error| match error.raw_os_error() {
            Some(libc::ENOENT) => needed("does not resolve".to_owned()),
            _ => needed(format!("does not open as a directory ({error})")),
        })?;
    match procfs(&directory) {
        Ok(true) => {}
        Ok(false) => return Err(needed("is no directory of a procfs".to_owned())),
        Err(error) => {
            return Err(needed(format!(
                "did not give its filesystem's type ({error})"
            )));
        }
    }
    let opened = reopened(&directory, held.as_raw_fd()).map_err(Unopened::Reopened)?;
    let found = opened.metadata().map_err(Unopened::Reopened)?;
    if (found.dev(), found.ino()) != (named.dev(), named.ino()) {
        return Err(Unopened::Refused(format!(
            "the entry of its descriptor in {} names another file",
            descriptors.display()
        )));
    }
    Ok(Entry::Regular(opened))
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
        Err(Unopened::Named(error) | Unopened::Reopened(error)) => {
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
