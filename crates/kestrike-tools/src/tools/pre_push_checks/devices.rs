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
//! verifier's command `row`. Each asks behind the end of the children that it started in the
//! tree: their leaders are reaped and their groups stopped, and a tree in which a child was not
//! seen to stop is kept with no question asked.
//!
//! Limits: the answer rests on that end. A process that still runs, as one that left its group,
//! can mount a file system or move a name between the question and the removals, which is not
//! seen. A bind mount of the tree's own file system has the tree's device and passes. A stacking
//! file system can give a file another device than the directory that holds it, and names an
//! entry of every tree on it. A directory that was moved with nothing left at its name is gone
//! by that name: it is no fault, and stays where it was moved.

use std::fs;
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
}

impl Made {
    /// `at` reads the directory that the caller has just made at `path`, with no link followed.
    pub(crate) fn at(path: PathBuf) -> io::Result<Self> {
        let made = fs::symlink_metadata(&path)?;
        Ok(Self {
            path,
            device: made.dev(),
            inode: made.ino(),
        })
    }
}

/// Why a removal would take what its caller did not make, with the entry that shows it.
pub(crate) enum Stray {
    /// The entry stands on another device than the directory did at its making.
    Crossed(PathBuf),
    /// Another entry than the directory that was made stands at its name, a link among them.
    Moved(PathBuf),
}

/// `strayed` asks the question for `directory` and for `below`, the directories in it that its
/// removal names to Git: the first entry of another device at or below `directory`, by
/// [`crossed`], and else the first of them at whose name another entry stands than the one made
/// there. A name at which nothing stands is passed over.
///
/// # Errors
///
/// The refusals of [`crossed`], and a directory's status that cannot be read.
pub(crate) fn strayed(directory: &Made, below: &[&Made]) -> Result<Option<Stray>, PathError> {
    if let Some(entry) = crossed(&directory.path, directory.device)? {
        return Ok(Some(Stray::Crossed(entry)));
    }
    for made in [directory].iter().chain(below) {
        match fs::symlink_metadata(&made.path) {
            Ok(found) if (found.dev(), found.ino()) == (made.device, made.inode) => {}
            Ok(_) => return Ok(Some(Stray::Moved(made.path.clone()))),
            Err(error) if error.kind() == ErrorKind::NotFound => {}
            Err(error) => return Err(PathError::new(&made.path, error)),
        }
    }
    Ok(None)
}

/// `crossed` is the first entry at or below `directory` that stands on another device than
/// `device`, and `None` where none does. The entries of a directory are read ahead of a step
/// into any of them, no link is followed, and no directory of another device is listed. An
/// entry that is gone, or that this process may not read or list, is passed over: a removal by
/// this process lists a directory ahead of what it removes in it, so it reaches nothing below
/// such an entry either.
///
/// # Errors
///
/// The status of an entry cannot be read or a directory cannot be listed for another reason.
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
            if found.dev() != device {
                return Ok(Some(entry));
            }
            if found.is_dir() {
                pending.push(entry);
            }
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
            Err(error) if unreached(&error) => Vec::new(),
            listed => listed.map_err(|error| PathError::new(&next, error))?,
        };
    }
}

#[cfg(all(test, target_os = "linux"))]
#[path = "devices_tests.rs"]
pub(super) mod tests;
