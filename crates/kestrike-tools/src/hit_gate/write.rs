//! `write_receipt` checks the path three times, creates a sibling file exclusively in the path's
//! directory, writes the text, sets its mode, syncs and closes the sibling, and renames the sibling over
//! the path.
//!
//! When the path's last component names an entry other than a regular file, or the path's directory
//! is a symbolic link, `write_receipt` refuses before it creates the sibling and leaves the entry as it
//! is. Path resolution follows a link above that directory. Only the rename changes the destination:
//! until the rename, an absent destination stays absent and an existing file keeps its contents. On a
//! failure after creating the sibling, `write_receipt` attempts to remove it and reports a failed
//! removal. The sync covers the sibling alone: after a host crash the path can hold its earlier state,
//! and the sibling can remain beside it.

use std::ffi::OsStr;
use std::fs::{self, File, OpenOptions, Permissions};
use std::io::{self, Write};
use std::os::unix::ffi::OsStrExt;
use std::os::unix::fs::{OpenOptionsExt, PermissionsExt};
use std::path::{Path, PathBuf};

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
/// `.` and eight letters drawn from the kernel's random bytes, with the last component cut where the
/// whole would pass the 255 bytes that a name can hold; `write_receipt` draws again while the
/// name is taken or is the path's own, at most 10,000 times, and leaves a taken name's file as it is.
///
/// The link check, the entry check, the sibling's create, the rename and the removal each resolve the
/// path by name, so each refusal describes the path as its check found it. The caller trusts the path's
/// directory, each directory above it and, for a relative path, the working directory: a writer of one
/// of them can change what a later step finds.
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
/// written: <step>: <error>`. `<error>` is the system's text where the failed call returns an error
/// code, without the standard library's `(os error N)` suffix, and the error's own text otherwise: the
/// standard library's for a NUL byte in the path, `it names no umask` for a thread status with no
/// readable `Umask:` line, and `no free name was found` when every drawn sibling name is taken. `<step>`
/// names the failed operation:
/// `the directory's status`, `the entry's status`, `the sibling's create`, `the mask's read`, `the
/// write`, `the mode`, `the sync`, `the close` or `the rename`. A text longer than the soft file size
/// limit fails `the write` with `EFBIG` before `write_receipt` writes any bytes, and a failed query of
/// that limit fails `the write` with the query's system text. On a failure after
/// creating the sibling, `write_receipt` attempts to remove it; if the removal fails, the sentence ends
/// in `; the sibling <sibling> is not removed: <error>`.
pub fn write_receipt(path: &Path, text: &str) -> Result<(), Refusal> {
    replaced(path, text, None)
}

/// `write_at_mode` is [`write_receipt`] with `mode` as the file's mode, which the open sibling takes
/// ahead of the rename: the file at `path` has at no time another one than it had or than `mode`.
/// The sibling is asked for at mode 0600, which the mask can narrow, and takes `mode` behind its bytes.
///
/// # Errors
///
/// The errors of [`write_receipt`], with no read of the mask.
pub(crate) fn write_at_mode(path: &Path, text: &str, mode: Permissions) -> Result<(), Refusal> {
    replaced(path, text, Some(mode))
}

/// The writer of [`write_receipt`], and of [`write_at_mode`] where it is given a mode.
fn replaced(path: &Path, text: &str, mode: Option<Permissions>) -> Result<(), Refusal> {
    let bytes = path.as_os_str().as_bytes();
    // A successful lookup of a parent that ends in `..` finds a directory and misses a link crossed on
    // the way to it, so the `..` refusal precedes every lookup.
    if parts_os(bytes).1.contains(&&b".."[..]) {
        return Err(Refusal::refused(text!(
            "--output ",
            repr(path),
            " holds a `..` step; name the path without one"
        )));
    }
    let parent_bytes = parent_os(bytes);
    let parent = Path::new(OsStr::from_bytes(&parent_bytes));
    let linked = is_link(parent).map_err(|error| {
        Refusal::fault(faulted(
            path,
            ("the directory's status", error.into_error()),
        ))
    })?;
    if linked {
        return Err(Refusal::refused(text!(
            "--output ",
            repr(path),
            " lies in ",
            repr(parent),
            ", a symbolic link"
        )));
    }
    let target_bytes = pure_os(bytes);
    let target = Path::new(OsStr::from_bytes(&target_bytes));
    match fs::symlink_metadata(target) {
        Ok(found) if !found.file_type().is_file() => {
            return Err(Refusal::refused(text!(
                "--output ",
                repr(path),
                " names an existing entry that is not a regular file"
            )));
        }
        Ok(_) => {}
        Err(error) if error.raw_os_error() == Some(libc::ENOENT) => {}
        Err(error) => {
            return Err(Refusal::fault(faulted(path, ("the entry's status", error))));
        }
    }
    staged(
        path,
        target,
        text,
        mode,
        fits,
        File::sync_all,
        |from, to| fs::rename(from, to),
    )
}

fn repr(path: &Path) -> String {
    Text::from_os(path.as_os_str()).repr()
}

fn faulted(path: &Path, (step, error): Failed) -> Text {
    text!(
        "--output ",
        repr(path),
        " is not written: ",
        step,
        ": ",
        strerror(&error)
    )
}

/// The most bytes of the last component that a sibling's name repeats: a name holds 255 bytes, and two
/// dots and eight letters stand around the component.
const REPEATED: usize = 255 - 10;

/// `sibling` creates a file beside `target`, under a dot, the target's name within [`REPEATED`], a dot
/// and eight letters that `letters` draws. It asks for mode 0600, which the mask can narrow. It
/// draws again where the name is taken
/// and where it is `target`'s own, as the cut can make it: a text that a crash cuts short would stand
/// at the target's name.
///
/// # Errors
///
/// The errors of [`fresh`].
fn sibling(
    target: &Path,
    letters: impl FnMut(&mut [u8]) -> io::Result<()>,
) -> Result<(PathBuf, File), TempDirError> {
    let parent_bytes = parent_os(target.as_os_str().as_bytes());
    let parent = Path::new(OsStr::from_bytes(&parent_bytes));
    let name = target.file_name().map_or(&[][..], OsStrExt::as_bytes);
    let mut prefix = b".".to_vec();
    prefix.extend_from_slice(&name[..name.len().min(REPEATED)]);
    prefix.push(b'.');
    fresh(&prefix, parent, letters, |sibling| {
        if sibling.file_name() == target.file_name() {
            return Err(io::ErrorKind::AlreadyExists.into());
        }
        OpenOptions::new()
            .read(true)
            .write(true)
            .create_new(true)
            .mode(0o600)
            .custom_flags(libc::O_NOFOLLOW)
            .open(sibling)
    })
}

/// `staged` writes `text` to a new sibling of `target`, the pure POSIX form of `path`, and renames the
/// sibling over `target`. `fits` checks the length of `text`. A fault's sentence names `path`.
fn staged(
    path: &Path,
    target: &Path,
    text: &str,
    mode: Option<Permissions>,
    fits: impl FnOnce(usize) -> io::Result<()>,
    sync: impl FnOnce(&File) -> io::Result<()>,
    rename: impl FnOnce(&Path, &Path) -> io::Result<()>,
) -> Result<(), Refusal> {
    let (sibling, file) = sibling(target, random_letters).map_err(|error| {
        let error = match error {
            TempDirError::Random(error) => error,
            TempDirError::Create(error) => error.into_error(),
            TempDirError::Exhausted => io::Error::other("no free name was found"),
        };
        Refusal::fault(faulted(path, ("the sibling's create", error)))
    })?;
    let written = filled(file, text, mode, fits, sync)
        .and_then(|()| rename(&sibling, target).map_err(|error| ("the rename", error)));
    written.map_err(|failed| {
        let removal = fs::remove_file(&sibling);
        let mut sentence = faulted(path, failed);
        if let Err(removal) = removal {
            sentence.push_str("; the sibling ");
            sentence.push_str(&repr(&sibling));
            sentence.push_str(" is not removed: ");
            sentence.push_str(&strerror(&removal));
        }
        Refusal::fault(sentence)
    })
}

/// `filled` writes `text` to `file` once `fits` accepts its byte length, sets the file's mode to
/// `mode`, or without one to 0666 less the calling thread's umask, then calls `sync` on `file`. The mode
/// follows the bytes, since a write can clear a file's set-user-ID and set-group-ID bits. `filled`
/// closes `file` before returning, even on error, and a failed close takes precedence over a failed
/// write, mode or sync.
fn filled(
    mut file: File,
    text: &str,
    mode: Option<Permissions>,
    fits: impl FnOnce(usize) -> io::Result<()>,
    sync: impl FnOnce(&File) -> io::Result<()>,
) -> Result<(), Failed> {
    let mode = match mode {
        Some(mode) => mode,
        None => {
            let mask = umask().map_err(|error| ("the mask's read", error))?;
            Permissions::from_mode(0o666 & !mask)
        }
    };
    let written = fits(text.len())
        .and_then(|()| file.write_all(text.as_bytes()))
        .map_err(|error| ("the write", error))
        .and_then(|()| {
            let set = file.set_permissions(mode);
            set.map_err(|error| ("the mode", error))
        })
        .and_then(|()| sync(&file).map_err(|error| ("the sync", error)));
    close(file).map_err(|error| ("the close", error))?;
    written
}

#[cfg(test)]
#[path = "write_tests.rs"]
mod tests;
