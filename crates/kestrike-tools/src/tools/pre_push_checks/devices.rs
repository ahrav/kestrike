//! The question a recursive removal of a tree asks ahead of its first step: whether it would take
//! files that its caller did not make there, by [`strayed`].
//!
//! Invariant: a tree in which a file system was mounted loses no file of that file system, and a
//! directory that was moved, with a link or another directory left at its name, is not removed
//! through that name. The removals, `git worktree remove` and `fs::remove_dir_all`, go through
//! every directory below their own and read no device, and Git's goes through a link at the
//! worktree's own name, so a caller asks ahead of both and removes nothing where the answer names
//! an entry.
//!
//! Its callers are the worktrees of the pre-push checks and the scratch copy of the receipt
//! verifier's command `row`. Each asks once the leaders of the children that it started in the
//! tree have ended, and keeps a tree in which it did not see that, with no question asked. The
//! row judge has also stopped the group of each. The pre-push checks stop a group on a signal
//! alone, and else probe their Cargo rows' groups behind the removal.
//!
//! Limits: a process that still runs then, one that left its group or one of a check's own group,
//! can mount a file system or move a name between the question and the removals, which is not
//! seen. A bind mount of the tree's own file system has the tree's device and passes. A directory that was moved with nothing left at its name is gone
//! by that name: it is no fault, and stays where it was moved. The directory that Git keeps for
//! a worktree in the repository's own, which its removal takes as well, is not read.

use std::fs::{self, File};
use std::io::{self, Error, ErrorKind};
use std::os::unix::fs::MetadataExt;
use std::path::{Path, PathBuf};

use crate::ownership::PathError;

/// A directory that a caller made and will remove: its path, and the device and the inode that
/// stood there at its making.
pub(crate) struct Made {
    pub(crate) path: PathBuf,
    pub(crate) device: u64,
    inode: u64,
    /// The directory itself, open: its inode number names no later entry while it is held.
    _held: File,
}

impl Made {
    /// `at` opens the directory that the caller has just made at `path`.
    pub(crate) fn at(path: PathBuf) -> io::Result<Self> {
        let held = File::open(&path)?;
        let made = held.metadata()?;
        Ok(Self {
            path,
            device: made.dev(),
            inode: made.ino(),
            _held: held,
        })
    }
}

/// Why a removal is not to run, with the entry that shows it.
pub(crate) enum Stray {
    /// The directory stands on another device than the caller's did at its making.
    Crossed(PathBuf),
    /// Another entry than the directory that was made stands at its name, a link among them.
    Moved(PathBuf),
    /// The entry's status, or the directory's listing, cannot be read, so the question has no
    /// answer.
    Unread(PathError),
}

/// `strayed` asks the question for `made`, the directory that a removal takes and behind it each
/// one in it that the removal names to Git: the first directory of another device at or below the
/// first, by [`crossed`], and else the first of them that [`moved`] names. `None` lets the
/// removal run.
pub(crate) fn strayed(made: &[&Made]) -> Option<Stray> {
    let asked = || {
        if let Some(directory) = made.first()
            && let Some(entry) = crossed(&directory.path, directory.device)?
        {
            return Ok(Some(Stray::Crossed(entry)));
        }
        Ok(moved(made)?.map(|path| Stray::Moved(path.to_owned())))
    };
    asked().unwrap_or_else(|unread| Some(Stray::Unread(unread)))
}

/// `moved` is the path of the first of `made` at which another entry stands than the directory
/// that was made there, a link to it among them. A name at which nothing stands is passed over.
///
/// # Errors
///
/// The status of an entry cannot be read.
pub(crate) fn moved<'a>(made: &[&'a Made]) -> Result<Option<&'a Path>, PathError> {
    for made in made {
        match fs::symlink_metadata(&made.path) {
            Ok(found) if (found.dev(), found.ino()) == (made.device, made.inode) => {}
            Ok(_) => return Ok(Some(&made.path)),
            Err(error) if error.kind() == ErrorKind::NotFound => {}
            Err(error) => return Err(PathError::new(&made.path, error)),
        }
    }
    Ok(None)
}

/// `crossed` is the first directory at or below `directory` that stands on another device than
/// `device`, and `None` where none does. The entries of a directory are read ahead of a step
/// into any of them, no link is followed, and no directory of another device is listed. An entry
/// that is no directory is passed over: no removal goes below it, and the system refuses to
/// unlink a file on which another one is mounted. An
/// entry that is gone, or one below `directory` that this process may not read or list, is
/// passed over: a removal by
/// this process lists a directory ahead of what it removes in it, so it reaches nothing below
/// such an entry either. `directory` itself is no such entry, since a removal can name one
/// below it.
///
/// # Errors
///
/// `directory` may not be listed, or the status of an entry cannot be read or a directory cannot
/// be listed for another reason.
fn crossed(directory: &Path, device: u64) -> Result<Option<PathBuf>, PathError> {
    let unreached = |error: &Error| {
        matches!(
            error.kind(),
            ErrorKind::NotFound | ErrorKind::PermissionDenied
        )
    };
    let mut entries = vec![directory.to_owned()];
    let mut pending = Vec::new();
    loop {
        for entry in entries {
            let found = match fs::symlink_metadata(&entry) {
                Err(error) if unreached(&error) => continue,
                found => found.map_err(|error| PathError::new(&entry, error))?,
            };
            if !found.is_dir() {
                continue;
            }
            if found.dev() != device {
                return Ok(Some(entry));
            }
            pending.push(entry);
        }
        let Some(next) = pending.pop() else {
            return Ok(None);
        };
        let listed = fs::read_dir(&next).and_then(|listed| {
            listed
                .map(|entry| entry.map(|entry| entry.path()))
                .collect()
        });
        entries = match listed {
            Err(error) if error.kind() == ErrorKind::NotFound => Vec::new(),
            Err(error) if next != directory && unreached(&error) => Vec::new(),
            listed => listed.map_err(|error| PathError::new(&next, error))?,
        };
    }
}

#[cfg(all(test, target_os = "linux"))]
#[path = "devices_tests.rs"]
pub(super) mod tests;
