//! The question a recursive removal of a tree asks ahead of its first step: whether it would take
//! files that its caller did not make there, by [`strayed`].
//!
//! Invariant: a tree in which a file system was mounted loses no file of that file system, and a
//! directory that was moved, with a link or another directory left at its name, is not removed
//! through that name. The removals, `git worktree remove` and `fs::remove_dir_all`, go through
//! every directory below their own and read no device, and Git's goes through a link at the
//! worktree's own name, so a caller asks ahead of both and removes nothing where the answer names
//! an entry. Git's removal empties a second directory in the same way, the one that Git keeps for
//! the worktree in the repository's own, so the question is asked of that one as well.
//!
//! Its callers are the worktrees of the pre-push checks and the scratch copy of the receipt
//! verifier's command `row`. Each asks once the leaders of the children that it started in the
//! tree have ended, and keeps a tree in which it did not see that, with no question asked. The
//! row judge has also stopped the group of each. The pre-push checks stop a group on a signal
//! alone, and else probe their Cargo rows' groups behind the removal.
//!
//! Limits: a process that still runs then, one that left its group or one of a check's own group,
//! can mount a file system or move a name between the question and the removals, which is not
//! seen. A bind mount of the tree's own file system has the tree's device: it passes, and its
//! files go with the tree. A directory that was moved with nothing left at its name reads as one
//! that is gone: no removal goes by that name, and the directory goes with the tree only where it
//! was moved to a place inside the first one.

use std::cell::OnceCell;
use std::ffi::OsStr;
use std::fs::{self, File};
use std::io::{self, ErrorKind};
use std::os::unix::ffi::OsStrExt;
use std::os::unix::fs::MetadataExt;
use std::path::{Path, PathBuf};

use crate::ownership::PathError;

/// A directory that a caller made, or had Git make, and will remove: its path, and the device
/// and the inode that stood there at its making.
pub(crate) struct Made {
    pub(crate) path: PathBuf,
    pub(crate) device: u64,
    inode: u64,
    /// The directory itself, open: its inode number names no later entry while it is held.
    _held: File,
}

impl Made {
    /// `at` opens the directory that has just been made at `path`.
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

/// A worktree that a caller added to a repository and will remove by Git.
pub(crate) struct Worktree {
    /// Its directory, which the caller made ahead of the add.
    pub(crate) tree: Made,
    /// The directory that Git keeps for it in the repository's own, once [`Worktree::registered`]
    /// has read it.
    pub(crate) registration: OnceCell<Made>,
}

impl Worktree {
    pub(crate) fn new(tree: Made) -> Self {
        Self {
            tree,
            registration: OnceCell::new(),
        }
    }

    /// `registered` reads which directory Git keeps for the worktree, from the file `.git` that
    /// the add left in it. A caller calls it once, behind an add that passed and ahead of the
    /// first child in the worktree, which could rewrite that file.
    ///
    /// # Errors
    ///
    /// The file cannot be read or names no directory, or that directory cannot be opened.
    pub(crate) fn registered(&self) -> Result<(), PathError> {
        let link = self.tree.path.join(".git");
        let unread = |error| PathError::new(&link, error);
        let text = fs::read(&link).map_err(unread)?;
        let named = text.strip_prefix(b"gitdir: ");
        let named = named.and_then(|named| named.strip_suffix(b"\n"));
        let named = named.ok_or_else(|| unread(ErrorKind::InvalidData.into()))?;
        // Git writes the path from the root, or from the worktree where it is set to.
        let path = self.tree.path.join(OsStr::from_bytes(named));
        let kept = Made::at(path.clone()).map_err(|error| PathError::new(&path, error))?;
        self.registration.get_or_init(|| kept);
        Ok(())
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

/// `strayed` asks the question for `worktree` and for the directory `outer` that the caller
/// removes with the worktree in it, where there is one: the first directory of another device at
/// or below the outermost of the two, by [`crossed`], and else the same for the directory that
/// Git keeps for the worktree, against that directory's own device; and else the first of the
/// three that [`moved`] names. `None` lets the removals run.
pub(crate) fn strayed(outer: Option<&Made>, worktree: &Worktree) -> Option<Stray> {
    let (tree, registration) = (&worktree.tree, worktree.registration.get());
    let asked = || {
        for top in [Some(outer.unwrap_or(tree)), registration]
            .into_iter()
            .flatten()
        {
            if let Some(entry) = crossed(&top.path, top.device, &fs::DirEntry::metadata)? {
                return Ok(Some(Stray::Crossed(entry)));
            }
        }
        for made in [outer, Some(tree), registration].into_iter().flatten() {
            if moved(made)? {
                return Ok(Some(Stray::Moved(made.path.clone())));
            }
        }
        Ok(None)
    };
    asked().unwrap_or_else(|unread| Some(Stray::Unread(unread)))
}

/// `present` is what a read of the entry at `path` gave, and `None` where nothing stands there.
///
/// # Errors
///
/// The read failed for another reason, a denied one among them: what stands there is not known.
fn present<T>(path: &Path, read: io::Result<T>) -> Result<Option<T>, PathError> {
    match read {
        Err(error) if error.kind() == ErrorKind::NotFound => Ok(None),
        read => read.map(Some).map_err(|error| PathError::new(path, error)),
    }
}

/// `moved` holds where another entry stands at the name of `made` than the directory that was
/// made there, a link to it among them. A name at which nothing stands is passed over.
///
/// # Errors
///
/// The status of the entry cannot be read.
fn moved(made: &Made) -> Result<bool, PathError> {
    let found = present(&made.path, fs::symlink_metadata(&made.path))?;
    Ok(found.is_some_and(|found| (found.dev(), found.ino()) != (made.device, made.inode)))
}

/// `crossed` is the first directory at or below `directory` that stands on another device than
/// `device`, and `None` where none does. The directories that one holds are read ahead of a step
/// into any of them, no link is followed, and no directory of another device is listed. An entry
/// that is no directory is passed over: no removal goes below it, and the system refuses to
/// unlink a file on which another one is mounted. An entry that is gone is passed over as well.
/// `status` reads a directory below `directory` by its entry, a link not followed.
///
/// # Errors
///
/// The status of a directory cannot be read or a directory cannot be listed, one that this
/// process may not list among them: the tree is then not known to hold no other file system.
fn crossed(
    directory: &Path,
    device: u64,
    status: &dyn Fn(&fs::DirEntry) -> io::Result<fs::Metadata>,
) -> Result<Option<PathBuf>, PathError> {
    let mut pending = Vec::new();
    let top = present(directory, fs::symlink_metadata(directory))?;
    if let Some(top) = top.filter(fs::Metadata::is_dir) {
        if top.dev() != device {
            return Ok(Some(directory.to_owned()));
        }
        pending.push(directory.to_owned());
    }
    while let Some(next) = pending.pop() {
        for entry in present(&next, fs::read_dir(&next))?.into_iter().flatten() {
            let entry = entry.map_err(|error| PathError::new(&next, error))?;
            let kind = present(&next, entry.file_type())?;
            if !kind.is_some_and(|kind| kind.is_dir()) {
                continue;
            }
            let path = entry.path();
            match present(&path, status(&entry))? {
                Some(found) if found.dev() != device => return Ok(Some(path)),
                Some(_) => pending.push(path),
                None => {}
            }
        }
    }
    Ok(None)
}

#[cfg(all(test, target_os = "linux"))]
#[path = "devices_tests.rs"]
pub(super) mod tests;
