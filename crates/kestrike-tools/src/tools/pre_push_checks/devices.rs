//! The question a recursive removal of a tree asks ahead of its first step: whether an entry of
//! the tree stands on another device than the tree's directory did at its making.
//!
//! Invariant: a tree in which a file system was mounted loses no file of that file system. The
//! removals, `git worktree remove` and `fs::remove_dir_all`, go through every directory below
//! their own and read no device, so a caller asks [`crossed`] ahead of both and removes nothing
//! where it names an entry.
//!
//! Its callers are the worktrees of the pre-push checks and the scratch copy of the receipt
//! verifier's command `row`.
//!
//! Limits: a file system that is mounted between the question and the removals is not seen, and
//! a bind mount of the tree's own file system has the tree's device and passes. A stacking file
//! system can give a file another device than the directory that holds it, and names an entry
//! of every tree on it.

use std::fs;
use std::io::{Error, ErrorKind};
use std::os::unix::fs::MetadataExt;
use std::path::{Path, PathBuf};

use crate::ownership::PathError;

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
pub(crate) fn crossed(directory: &Path, device: u64) -> Result<Option<PathBuf>, PathError> {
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
