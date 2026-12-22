//! A rule selects a file by its name below a root directory that the caller supplies, and reads
//! it once. The reader opens the root as the caller spells it and then each component of the name
//! on the descriptor of the directory above it, with no link followed. The bytes a rule judges
//! are those of that one read, and the file stands inside the root's tree while no writer renames
//! a directory of that tree during the read: the caller keeps every other writer out of the tree.
//! A component that is a symbolic link is a fault that names it.
//!
//! [`read_committed`] follows symbolic links when reading checkout files.

use std::fs::File;
use std::os::unix::fs::OpenOptionsExt;
use std::path::{Path, PathBuf};

use super::fault::Fault;
use super::register::kind_at;
use super::shared::{Unread, bounded_read, spelled};
pub(super) use super::walk::Status;
use super::walk::{self, Unopened};
use crate::json::Text;
use crate::text::text;

pub(super) fn named(evidence: &Path, name: &str) -> PathBuf {
    spelled(&evidence.join(name))
}

fn open(root: &Path, name: &Path, status: Status) -> Result<File, Unopened> {
    walk::open_with(&spelled(root), name, false, status, &mut |_| {})
}

/// `fault` is the fault of the file `name` below `root` that [`open`] left unopened: an `OSError`
/// `<path>: <the link's path below the root> is a symbolic link` for a linked component, a
/// `ValueError` for a name that names no file below `root`, and the system fault of any other
/// failed call, which names the whole path.
fn fault(root: &Path, name: &Path, unopened: Unopened) -> Fault {
    let path = spelled(&root.join(name));
    match unopened {
        Unopened::Linked(reached) => Fault::new(
            "OSError",
            text!(
                *path,
                ": ",
                Text::from_os(reached.as_os_str()).repr(),
                " is a symbolic link"
            ),
        ),
        Unopened::Unnamed => Fault::new(
            "ValueError",
            text!(
                Text::from_os(name.as_os_str()).repr(),
                " names no file below ",
                *spelled(root)
            ),
        ),
        Unopened::System(error) | Unopened::Status(error) | Unopened::Reopened(error) => {
            Fault::system(&path, &error)
        }
    }
}

/// `opened` is the file [`open`] opens at `name` below `root`, or `None` where the open finds no
/// entry there: `ENOENT`, or `ENOTDIR` for a path through a file.
///
/// # Errors
///
/// `opened` returns the fault of [`fault`] for every other failed open, including when a
/// component of `name` is a symbolic link, and for a failed `status` call under every `errno`,
/// `ENOENT` and `ENOTDIR` included.
pub(super) fn opened(root: &Path, name: impl AsRef<Path>) -> Result<Option<File>, Fault> {
    opened_with(root, name, kind_at)
}

pub(super) fn opened_with(
    root: &Path,
    name: impl AsRef<Path>,
    status: Status,
) -> Result<Option<File>, Fault> {
    let name = name.as_ref();
    found(root, name, open(root, name, status))
}

pub(super) fn found(
    root: &Path,
    name: &Path,
    opened: Result<File, Unopened>,
) -> Result<Option<File>, Fault> {
    match opened {
        Ok(file) => Ok(Some(file)),
        Err(Unopened::System(error))
            if matches!(error.raw_os_error(), Some(libc::ENOENT | libc::ENOTDIR)) =>
        {
            Ok(None)
        }
        Err(unopened) => Err(fault(root, name, unopened)),
    }
}

/// `read_open` returns at most `limit` bytes of `file`, which [`bounded_read`] closes.
///
/// # Errors
///
/// `read_open` returns an unread fault, which names `path`, if the file is nonregular, its size
/// exceeds `limit`, or [`bounded_read`] encounters an I/O error.
pub(super) fn read_open(file: File, path: &Path, limit: u64) -> Result<Vec<u8>, Fault> {
    bounded_read(file, limit).map_err(|unread| Fault::unread(path, &unread))
}

/// # Errors
///
/// `read_once` returns the fault of [`fault`] if [`open`] fails, including when a component of
/// `name` is a symbolic link or no entry stands at `name` below `root`, and the fault of
/// [`read_open`].
pub(super) fn read_once(root: &Path, name: impl AsRef<Path>, limit: u64) -> Result<Vec<u8>, Fault> {
    read_once_with(root, name, limit, kind_at)
}

pub(super) fn read_once_with(
    root: &Path,
    name: impl AsRef<Path>,
    limit: u64,
    status: Status,
) -> Result<Vec<u8>, Fault> {
    let name = name.as_ref();
    let file = open(root, name, status).map_err(|unopened| fault(root, name, unopened))?;
    read_open(file, &spelled(&root.join(name)), limit)
}

/// `read_or_none` is [`read_once`] for a caller that takes a file it cannot read as a file it
/// does not hold: `None` for every fault of the open and of the read but one.
///
/// # Errors
///
/// `read_or_none` returns the fault of [`read_open`] for a read buffer that finds no room
/// ([`Unread::NoRoom`]). Such a read says nothing of the file, so no caller takes it as a
/// file that is absent or changed.
pub(super) fn read_or_none(
    root: &Path,
    name: impl AsRef<Path>,
    limit: u64,
) -> Result<Option<Vec<u8>>, Fault> {
    let name = name.as_ref();
    let Ok(file) = open(root, name, kind_at) else {
        return Ok(None);
    };
    match bounded_read(file, limit) {
        Ok(bytes) => Ok(Some(bytes)),
        Err(unread @ Unread::NoRoom(_)) => Err(Fault::unread(&spelled(&root.join(name)), &unread)),
        Err(_) => Ok(None),
    }
}

/// `read_committed` reads a file of the checkout at `path` once and follows symbolic links. It
/// opens the file with `O_NONBLOCK` and `O_NOCTTY`, as [`open`] does, so the open of a FIFO
/// waits for no writer and [`read_open`] refuses the FIFO as a file that is not regular.
///
/// # Errors
///
/// `read_committed` returns a system fault if the open fails and the fault of [`read_open`].
pub(super) fn read_committed(path: &Path, limit: u64) -> Result<Vec<u8>, Fault> {
    let file = File::options()
        .read(true)
        .custom_flags(libc::O_NONBLOCK | libc::O_NOCTTY)
        .open(path)
        .map_err(|error| Fault::system(path, &error))?;
    read_open(file, path, limit)
}
