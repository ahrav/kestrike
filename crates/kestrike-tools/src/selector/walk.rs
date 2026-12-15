//! [`open`] resolves a name below a root directory and refuses a symbolic link at each component
//! of the name. It follows links in the root's own path, then opens each component on the
//! descriptor of the directory above it with `O_NOFOLLOW`. A component that is a symbolic link is
//! [`Unopened::Linked`] with the link's path below the root.
//!
//! Containment depends on directory ancestry remaining stable during the walk: a held descriptor
//! still resolves entries in a directory that a writer moves outside the root.

use std::ffi::OsStr;
use std::fs::File;
use std::io;
use std::os::fd::FromRawFd;
use std::path::{Component, Path, PathBuf};

#[cfg(target_os = "linux")]
use crate::control_text::readable;
use crate::verify_receipts::{c_name, kind_at, open_at};

/// On Linux and Android, `O_PATH` lets the walk search directories with search permission alone.
/// Other targets open the directory for reading, which needs read permission as well.
#[cfg(any(target_os = "linux", target_os = "android"))]
const FOLDER: libc::c_int = libc::O_PATH | libc::O_DIRECTORY;
#[cfg(not(any(target_os = "linux", target_os = "android")))]
const FOLDER: libc::c_int = libc::O_DIRECTORY;

#[derive(Debug)]
pub(super) enum Unopened {
    /// The symbolic link's path below the root.
    Linked(PathBuf),
    /// The name is absolute, holds a `..` component or holds no normal component.
    Unnamed,
    System(io::Error),
}

/// `entry` retries interrupted opens. `reached` is the entry's path below the root.
///
/// `O_NOFOLLOW` fails the open of a link with `ELOOP`. With `O_DIRECTORY` Linux fails it with
/// `ENOTDIR`, as it fails the open of a file, and the entry's own status then tells the two apart.
/// If `kind_at` fails, `entry` returns its error in place of `ENOTDIR`.
fn entry(
    folder: &File,
    part: &OsStr,
    flags: libc::c_int,
    reached: &Path,
) -> Result<File, Unopened> {
    let name = c_name(part).map_err(Unopened::System)?;
    let error = loop {
        match open_at(Some(folder), &name, flags) {
            Ok(file) => return Ok(file),
            Err(error) if error.kind() == io::ErrorKind::Interrupted => {}
            Err(error) => break error,
        }
    };
    let linked = match error.raw_os_error() {
        Some(libc::ELOOP) => true,
        Some(libc::ENOTDIR) => {
            kind_at(Some(folder), &name).map_err(Unopened::System)? == libc::S_IFLNK
        }
        _ => false,
    };
    Err(if linked {
        Unopened::Linked(reached.to_owned())
    } else {
        Unopened::System(error)
    })
}

/// `rooted` follows symbolic links when opening `root`.
fn rooted(root: &Path) -> io::Result<File> {
    let path = c_name(root.as_os_str())?;
    loop {
        // SAFETY: `path` is a NUL-terminated string live for the call, and the flags open an
        // existing entry, so `open` reads its two named arguments alone.
        let descriptor =
            unsafe { libc::open(path.as_ptr(), libc::O_RDONLY | libc::O_CLOEXEC | FOLDER) };
        if descriptor >= 0 {
            // SAFETY: `descriptor` is a new open descriptor that this call alone owns.
            return Ok(unsafe { File::from_raw_fd(descriptor) });
        }
        let error = io::Error::last_os_error();
        if error.kind() != io::ErrorKind::Interrupted {
            return Err(error);
        }
    }
}

/// `open` opens each directory of `name` with [`FOLDER`] and the file with `O_NONBLOCK`, which
/// makes the open of a FIFO return at once, and `O_NOCTTY`, which keeps a terminal from becoming
/// the process's controlling terminal. `open` skips `.` components. With `directory`, the last
/// component opens with `O_DIRECTORY` as well, the requirement of a name spelled with a trailing
/// separator.
///
/// # Errors
///
/// `open` returns [`Unopened::Unnamed`] ahead of any open, [`Unopened::Linked`] for the first
/// component that is a symbolic link, and [`Unopened::System`] for every other error, including
/// a NUL byte in a component.
pub(super) fn open(
    root: &Path,
    name: &Path,
    directory: bool,
    step: &mut dyn FnMut(&Path),
) -> Result<File, Unopened> {
    let mut parts = Vec::new();
    for part in name.components() {
        match part {
            Component::Normal(part) => parts.push(part),
            Component::CurDir => {}
            _ => return Err(Unopened::Unnamed),
        }
    }
    let Some((last, folders)) = parts.split_last() else {
        return Err(Unopened::Unnamed);
    };
    let mut folder = rooted(root).map_err(Unopened::System)?;
    let mut reached = PathBuf::new();
    step(&reached);
    for part in folders {
        reached.push(part);
        folder = entry(&folder, part, FOLDER, &reached)?;
        step(&reached);
    }
    reached.push(last);
    let file = leaf(&folder, last, directory, &reached)?;
    step(&reached);
    Ok(file)
}

/// On Linux, `leaf` returns an `O_PATH` descriptor for a FIFO or device, so callers can inspect
/// its type before opening it for data.
#[cfg(target_os = "linux")]
fn leaf(folder: &File, last: &OsStr, directory: bool, reached: &Path) -> Result<File, Unopened> {
    let kind = if directory { libc::O_DIRECTORY } else { 0 };
    let held = entry(folder, last, libc::O_PATH | kind, reached)?;
    let status = held.metadata().map_err(Unopened::System)?;
    if status.file_type().is_symlink() {
        return Err(Unopened::Linked(reached.to_owned()));
    }
    if !status.is_file() {
        return Ok(held);
    }
    readable(held, &status).map_err(Unopened::System)
}

#[cfg(not(target_os = "linux"))]
fn leaf(folder: &File, last: &OsStr, directory: bool, reached: &Path) -> Result<File, Unopened> {
    let kind = if directory { libc::O_DIRECTORY } else { 0 };
    let flags = libc::O_NONBLOCK | libc::O_NOCTTY | kind;
    entry(folder, last, flags, reached)
}

#[cfg(test)]
#[path = "walk_tests.rs"]
mod tests;
