//! [`copy`] copies a directory tree, skipping the top-level entry `receipts`, keeping links as links
//! and refusing a FIFO, a socket or a device.

use std::fs::{self, DirBuilder, OpenOptions};
use std::io;
use std::os::unix::fs::{DirBuilderExt, OpenOptionsExt, PermissionsExt, symlink};
use std::path::Path;

use crate::ownership::PathError;

/// `copy` makes the directory `to` and fills it from `from`, leaving out `from`'s entry `receipts`: a link
/// becomes a link to the same target, a regular file a new file of the same bytes and permission bits,
/// and a directory a recursively filled directory of creation mode 0700, under the process umask.
///
/// # Errors
///
/// `copy` returns a `PathError` that names the path on an I/O failure, or when it meets a FIFO, a socket
/// or a device among the entries to copy.
pub(super) fn copy(from: &Path, to: &Path) -> Result<(), PathError> {
    copy_directory(from, to, 0)
}

const DEPTH: usize = 497;

#[cfg(test)]
type Hook = Box<dyn FnMut(&Path)>;

#[cfg(test)]
thread_local! {
    /// [`copy_file`] calls the installed hook on the copying thread with the source path after
    /// verifying that the open source is a regular file and before opening the target.
    pub(super) static COPYING: std::cell::RefCell<Option<Hook>> =
        const { std::cell::RefCell::new(None) };
}

fn copy_directory(from: &Path, to: &Path, depth: usize) -> Result<(), PathError> {
    if depth >= DEPTH {
        return Err(PathError::new(
            from,
            io::Error::new(
                io::ErrorKind::InvalidInput,
                "lies 497 directory levels below chaos/ or deeper, which the copy refuses",
            ),
        ));
    }
    DirBuilder::new()
        .mode(0o700)
        .create(to)
        .map_err(|error| PathError::new(to, error))?;
    let entries = fs::read_dir(from)
        .and_then(|entries| entries.collect::<io::Result<Vec<_>>>())
        .map_err(|error| PathError::new(from, error))?;
    for entry in entries {
        let name = entry.file_name();
        if depth == 0 && name == "receipts" {
            continue;
        }
        let (source, target) = (entry.path(), to.join(&name));
        let kind = entry
            .file_type()
            .map_err(|error| PathError::new(&source, error))?;
        if kind.is_symlink() {
            let link = fs::read_link(&source).map_err(|error| PathError::new(&source, error))?;
            symlink(&link, &target).map_err(|error| PathError::new(&target, error))?;
        } else if kind.is_dir() {
            copy_directory(&source, &target, depth + 1)?;
        } else if kind.is_file() {
            copy_file(&source, &target)?;
        } else {
            return Err(PathError::new(&source, special()));
        }
    }
    Ok(())
}

/// `copy_file` opens `source` once and checks its kind, copies its bytes and reads its mode through that
/// descriptor. `O_NOFOLLOW` rejects a replacement link at the open, and `O_NONBLOCK` lets the open of a
/// FIFO complete without a writer, so the kind check refuses it.
pub(super) fn copy_file(source: &Path, target: &Path) -> Result<(), PathError> {
    let mut reader = OpenOptions::new()
        .read(true)
        .custom_flags(libc::O_NOFOLLOW | libc::O_NONBLOCK)
        .open(source)
        .map_err(|error| PathError::new(source, error))?;
    let status = reader
        .metadata()
        .map_err(|error| PathError::new(source, error))?;
    if !status.is_file() {
        return Err(PathError::new(source, special()));
    }
    #[cfg(test)]
    COPYING.with_borrow_mut(|hook| {
        if let Some(hook) = hook {
            hook(source);
        }
    });
    let mut writer = OpenOptions::new()
        .write(true)
        .create_new(true)
        .mode(0o600)
        .open(target)
        .map_err(|error| PathError::new(target, error))?;
    io::copy(&mut reader, &mut writer).map_err(|error| PathError::new(source, error))?;
    writer
        .set_permissions(fs::Permissions::from_mode(
            status.permissions().mode() & 0o7777,
        ))
        .map_err(|error| PathError::new(target, error))
}

fn special() -> io::Error {
    io::Error::new(
        io::ErrorKind::InvalidInput,
        "is a FIFO, a socket or a device, which the copy refuses",
    )
}
