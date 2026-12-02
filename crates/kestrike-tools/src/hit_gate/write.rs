//! `write_receipt` checks the path three times, creates a sibling file exclusively in the path's
//! directory, sets its mode, writes the text, syncs and closes the sibling, and renames the sibling over
//! the path.
//!
//! When the path's last component names an entry other than a regular file, or the path's directory
//! is a symbolic link, `write_receipt` refuses before it creates the sibling and leaves the entry as it
//! is. Path resolution follows a link above that directory. Only the rename changes the destination:
//! until the rename, an absent destination stays absent and an existing file keeps its contents. On a
//! failure after creating the sibling, `write_receipt` attempts to remove it and reports a failed
//! removal. The sync covers the sibling alone: after a host crash the path can hold its earlier state,
//! and the sibling can remain beside it. The parent check, the entry check and the rename each resolve
//! the path by name, so each refusal describes the path when its check runs. `write_receipt` trusts the
//! directory of the path: a writer of that directory can replace the sibling or the destination between
//! two of its steps.

use std::ffi::OsStr;
use std::fs::{self, File, OpenOptions, Permissions};
use std::io::{self, Write};
use std::os::unix::ffi::OsStrExt;
use std::os::unix::fs::{OpenOptionsExt, PermissionsExt};
use std::path::Path;

use super::refusal::Refusal;
use crate::fixtures::{close, fits};
use crate::ownership::is_link;
use crate::paths::{parent_os, parts_os, pure_os};
use crate::plants::files::strerror;
use crate::plants::umask;
use crate::temp_dir::{TempDirError, fresh, random_letters};
use crate::text::{Text, text};

/// A failed step's name and its error.
type Failed = (&'static str, io::Error);

/// `write_receipt` replaces the regular file at `path`, or creates the file where `path` names no
/// entry, with the UTF-8 bytes of `text`, at mode 0666 less the calling thread's umask.
///
/// The checks act on `path` as a pure POSIX path: `write_receipt` ignores empty and `.` components and
/// a trailing slash, and treats an empty path as `.`. The sibling's name is `.`, the last component,
/// `.` and eight letters drawn from the kernel's random bytes; `write_receipt` draws again while the
/// name is taken, at most 10,000 times, and leaves a taken name's file as it is.
///
/// # Errors
///
/// Each sentence writes `path` as given by [`Text::repr`]. In order, `write_receipt` returns
/// [`Refusal::refused`] with ``--output <path> holds a `..` step; name the path without one`` for a
/// path with a `..` component; `--output <path> lies in <parent>, a symbolic link` for a parent that is
/// a symbolic link, a dangling one included; and `--output <path> names an existing entry that is not a
/// regular file` for an entry at the path that is no regular file. The second check passes an absent
/// parent, a parent below a file, a parent whose lookup meets a link loop, and a parent that holds a
/// NUL byte.
///
/// `write_receipt` returns [`Refusal::fault`] for any other failure, with `--output <path> is not
/// written: <step>: <error>`. `<error>` is the system's text of the failed call, or the library's
/// own words where no system call failed: a NUL byte in the path, or no free sibling name. `<step>`
/// names the failed operation:
/// `the directory's status`, `the entry's status`, `the sibling's create`, `the mask's read`, `the
/// mode`, `the write`, `the sync`, `the close` or `the rename`. A text longer than the soft file size
/// limit fails `the write` with `EFBIG` before `write_receipt` writes any bytes. On a failure after
/// creating the sibling, `write_receipt` attempts to remove it; if the removal fails, the sentence ends
/// in `; the sibling <sibling> is not removed: <error>`.
pub fn write_receipt(path: &Path, text: &str) -> Result<(), Refusal> {
    let given = Text::from_os(path.as_os_str()).repr();
    let bytes = path.as_os_str().as_bytes();
    // Where `..` directly precedes the last component, `..` is the parent's last component and
    // `is_link` reads it as no link, so the `..` refusal runs ahead of the link check.
    if parts_os(bytes).1.contains(&&b".."[..]) {
        return Err(Refusal::refused(text!(
            "--output ",
            given,
            " holds a `..` step; name the path without one"
        )));
    }
    let parent_bytes = parent_os(bytes);
    let parent = Path::new(OsStr::from_bytes(&parent_bytes));
    let linked = is_link(parent).map_err(|error| {
        Refusal::fault(faulted(
            &given,
            ("the directory's status", error.into_error()),
        ))
    })?;
    if linked {
        return Err(Refusal::refused(text!(
            "--output ",
            given,
            " lies in ",
            Text::from_os(parent.as_os_str()).repr(),
            ", a symbolic link"
        )));
    }
    let target_bytes = pure_os(bytes);
    let target = Path::new(OsStr::from_bytes(&target_bytes));
    match fs::symlink_metadata(target) {
        Ok(found) if !found.file_type().is_file() => {
            return Err(Refusal::refused(text!(
                "--output ",
                given,
                " names an existing entry that is not a regular file"
            )));
        }
        Ok(_) => {}
        Err(error) if error.raw_os_error() == Some(libc::ENOENT) => {}
        Err(error) => {
            return Err(Refusal::fault(faulted(
                &given,
                ("the entry's status", error),
            )));
        }
    }
    staged(&given, target, text, fits, File::sync_all, |from, to| {
        fs::rename(from, to)
    })
}

fn faulted(given: &str, (step, error): Failed) -> Text {
    text!(
        "--output ",
        given,
        " is not written: ",
        step,
        ": ",
        strerror(&error)
    )
}

/// `staged` writes `text` to a new sibling of `target`, a pure POSIX path, and renames the sibling over
/// `target`. `fits` checks the length of `text`. `given` is the original output path's `repr`.
fn staged(
    given: &str,
    target: &Path,
    text: &str,
    fits: impl FnOnce(usize) -> io::Result<()>,
    sync: impl FnOnce(&File) -> io::Result<()>,
    rename: impl FnOnce(&Path, &Path) -> io::Result<()>,
) -> Result<(), Refusal> {
    let target_bytes = target.as_os_str().as_bytes();
    let parent_bytes = parent_os(target_bytes);
    let parent = Path::new(OsStr::from_bytes(&parent_bytes));
    let mut prefix = b".".to_vec();
    prefix.extend_from_slice(target.file_name().map_or(&[][..], OsStrExt::as_bytes));
    prefix.push(b'.');
    let create = |sibling: &Path| {
        OpenOptions::new()
            .write(true)
            .create_new(true)
            .mode(0o600)
            .custom_flags(libc::O_NOFOLLOW)
            .open(sibling)
    };
    let (sibling, file) = fresh(&prefix, parent, random_letters, create).map_err(|error| {
        let error = match error {
            TempDirError::Random(error) => error,
            TempDirError::Create(error) => error.into_error(),
            TempDirError::Exhausted => io::Error::other("no free name was found"),
        };
        Refusal::fault(faulted(given, ("the sibling's create", error)))
    })?;
    let written = filled(file, text, fits, sync)
        .and_then(|()| rename(&sibling, target).map_err(|error| ("the rename", error)));
    written.map_err(|failed| {
        let mut sentence = faulted(given, failed);
        if let Err(removal) = fs::remove_file(&sibling) {
            sentence.push_str("; the sibling ");
            sentence.push_str(&Text::from_os(sibling.as_os_str()).repr());
            sentence.push_str(" is not removed: ");
            sentence.push_str(&strerror(&removal));
        }
        Refusal::fault(sentence)
    })
}

/// `filled` sets `file`'s mode to 0666 less the calling thread's umask, writes `text` once `fits`
/// accepts its byte length, then calls `sync` on `file`. `filled` closes `file` before returning, even
/// on error, and a failed close takes precedence over a failed write or sync.
fn filled(
    mut file: File,
    text: &str,
    fits: impl FnOnce(usize) -> io::Result<()>,
    sync: impl FnOnce(&File) -> io::Result<()>,
) -> Result<(), Failed> {
    let mask = umask().map_err(|error| ("the mask's read", error))?;
    file.set_permissions(Permissions::from_mode(0o666 & !mask))
        .map_err(|error| ("the mode", error))?;
    let written = fits(text.len())
        .and_then(|()| file.write_all(text.as_bytes()))
        .map_err(|error| ("the write", error))
        .and_then(|()| sync(&file).map_err(|error| ("the sync", error)));
    close(file)
        .map_err(|error| ("the close", error))
        .and(written)
}

#[cfg(test)]
#[path = "write_tests.rs"]
mod tests;
