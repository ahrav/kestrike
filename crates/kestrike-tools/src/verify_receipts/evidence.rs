//! A rule selects a file by its name below a root directory that the caller supplies, and reads
//! it once. The reader opens the root as the caller spells it and then each component of the name
//! on the descriptor of the directory above it, with no link followed. The bytes a rule judges
//! are those of that one read, and the file stands inside the root's tree while no writer renames
//! a directory of that tree during the read: the caller keeps every other writer out of the tree.
//! A component that is a symbolic link is a fault that names it.
//!
//! [`read_committed`] follows symbolic links when reading checkout files.

use std::ffi::{CStr, OsStr};
use std::fs::File;
use std::io;
use std::os::fd::FromRawFd;
use std::os::unix::fs::OpenOptionsExt;
use std::path::{Component, Path, PathBuf};

use super::fault::Fault;
use super::register::{c_name, kind_at, open_at};
use super::shared::{bounded_read, spelled};
use crate::json::Text;
use crate::text::text;

pub(super) fn named(evidence: &Path, name: &str) -> PathBuf {
    spelled(&evidence.join(name))
}

/// The root and each directory along the path use `FOLDER`. On Linux and Android, `O_PATH` gives
/// a descriptor for lookups alone, so a directory needs search permission, as in a path lookup.
/// On other targets the directory is opened for reading and needs read permission as well.
#[cfg(any(target_os = "linux", target_os = "android"))]
const FOLDER: libc::c_int = libc::O_PATH | libc::O_DIRECTORY;
#[cfg(not(any(target_os = "linux", target_os = "android")))]
const FOLDER: libc::c_int = libc::O_DIRECTORY;

enum Unopened {
    /// The symbolic link's path below the root.
    Linked(PathBuf),
    /// `open` rejects absolute names, names containing `..`, and names with zero normal
    /// components.
    Unnamed,
    System(io::Error),
    Status(io::Error),
}

pub(super) type Status = fn(Option<&File>, &CStr) -> io::Result<libc::mode_t>;

/// `entry` opens `part` on the open directory `folder` with [`open_at`] and `flags`, and repeats
/// an open that a signal interrupts. `reached` is the entry's path below the root.
///
/// `O_NOFOLLOW` fails the open of a link with `ELOOP`. With `O_DIRECTORY` Linux fails it with
/// `ENOTDIR`, as it fails the open of a file, and the entry's own status then tells the two apart.
/// A status read that fails is the error `entry` returns.
fn entry(
    folder: &File,
    part: &OsStr,
    flags: libc::c_int,
    reached: &Path,
    status: Status,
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
            status(Some(folder), &name).map_err(Unopened::Status)? == libc::S_IFLNK
        }
        _ => false,
    };
    Err(if linked {
        Unopened::Linked(reached.to_owned())
    } else {
        Unopened::System(error)
    })
}

fn rooted(root: &Path) -> io::Result<File> {
    let path = c_name(spelled(root).as_os_str())?;
    loop {
        // SAFETY: `path` is a NUL-terminated string live for the call. The flags open an existing
        // entry, so `open` reads no mode argument.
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

/// `open` opens the file that `name` names below the directory `root`. It opens `root` in the
/// form of [`spelled`], links followed, and then each component of `name` through [`entry`]: a
/// directory with [`FOLDER`], and the file with `O_NONBLOCK`, which makes the open of a FIFO
/// return at once, and `O_NOCTTY`, which keeps a terminal from becoming the process's controlling
/// terminal. Every open below `root` carries `O_NOFOLLOW`, so the walk follows no link below
/// `root`. A `.` component names the directory it stands in.
///
/// The file is an entry of `root`'s own tree while no writer renames a directory of that tree
/// during the walk: a held directory keeps resolving its entries after a rename moves it.
fn open(root: &Path, name: &Path, status: Status) -> Result<File, Unopened> {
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
    for part in folders {
        reached.push(part);
        folder = entry(&folder, part, FOLDER, &reached, status)?;
    }
    reached.push(last);
    entry(
        &folder,
        last,
        libc::O_NONBLOCK | libc::O_NOCTTY,
        &reached,
        status,
    )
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
        Unopened::System(error) | Unopened::Status(error) => Fault::system(&path, &error),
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
    match open(root, name.as_ref(), status) {
        Ok(file) => Ok(Some(file)),
        Err(Unopened::System(error))
            if matches!(error.raw_os_error(), Some(libc::ENOENT | libc::ENOTDIR)) =>
        {
            Ok(None)
        }
        Err(unopened) => Err(fault(root, name.as_ref(), unopened)),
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
