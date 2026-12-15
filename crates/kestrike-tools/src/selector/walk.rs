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
use std::os::unix::fs::OpenOptionsExt;
use std::path::{Component, Path, PathBuf};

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

/// `open` opens each directory of `name` with [`FOLDER`] and the file with `O_NONBLOCK`, which
/// makes the open of a FIFO return at once, and `O_NOCTTY`, which keeps a terminal from becoming
/// the process's controlling terminal. `open` skips `.` components.
///
/// # Errors
///
/// `open` returns [`Unopened::Unnamed`] ahead of any open, [`Unopened::Linked`] for the first
/// component that is a symbolic link, and [`Unopened::System`] for every other error, including
/// a NUL byte in a component.
pub(super) fn open(root: &Path, name: &Path) -> Result<File, Unopened> {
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
    let mut folder = File::options()
        .read(true)
        .custom_flags(FOLDER)
        .open(root)
        .map_err(Unopened::System)?;
    let mut reached = PathBuf::new();
    for part in folders {
        reached.push(part);
        folder = entry(&folder, part, FOLDER, &reached)?;
    }
    reached.push(last);
    entry(&folder, last, libc::O_NONBLOCK | libc::O_NOCTTY, &reached)
}

#[cfg(test)]
#[path = "walk_tests.rs"]
mod tests;
