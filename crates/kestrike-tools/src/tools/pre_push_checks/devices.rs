//! The question a recursive removal of a tree asks ahead of its first step: whether it would take
//! files that its caller did not make there, by [`strayed`].
//!
//! Invariant: a tree in which a file system was mounted loses no file of that file system, and a
//! directory that was moved, with a link or another directory left at its name, is not removed
//! through that name. The removals, `git worktree remove` and `fs::remove_dir_all`, go through
//! every directory below their own and read no device, and Git's goes through a link at the
//! worktree's own name, so a caller asks ahead of both and removes nothing where the answer names
//! an entry. Git's removal empties a second directory in the same way, the one that Git keeps for
//! the worktree in the repository's own, so the question is asked of that one as well, and of the
//! two files that join it to the worktree: the worktree's `.git`, by which Git finds that directory,
//! and the directory's `gitdir`, by which it finds the worktree.
//!
//! Its callers are the worktrees of the pre-push checks and the scratch copy of the receipt
//! verifier's command `row`. Each asks once the leaders of the children that it started in the
//! tree have ended, and keeps a tree in which it did not see that, with no question asked. The
//! row judge has also stopped the group of each. The pre-push checks stop a group on a signal
//! alone, and else probe their Cargo rows' groups behind the removal. Each caller also asks
//! ahead of files that it writes into the tree itself, where a process ran there before.
//!
//! Limits: a process that still runs then, one that left its group or one of a check's own group,
//! can mount a file system or move a name between the question and the removals, which is not
//! seen. A bind mount of the tree's own file system has the tree's device: it passes, and its
//! files go with the tree, so far as the removal comes: the mount's own directory cannot be
//! removed, and the tree can stay behind in part. What a process moved from elsewhere on the same
//! file system to a place below the tree goes with it: the question asks of devices, and not who
//! made an entry. A directory that was moved with nothing left at its name reads as one
//! that is gone: no removal goes by that name, and the directory goes with the tree only where it
//! was moved to a place inside the first one. A caller that still needs the tree asks for that as
//! well.

use std::cell::{Cell, OnceCell};
use std::ffi::OsStr;
use std::fs::{self, File};
use std::io::{self, ErrorKind, Read};
use std::os::unix::ffi::OsStrExt;
use std::os::unix::fs::{MetadataExt, OpenOptionsExt};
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
    ///
    /// # Errors
    ///
    /// The entry at `path` cannot be opened, or is a link or no directory.
    pub(crate) fn at(path: PathBuf) -> io::Result<Self> {
        let held = File::options()
            .read(true)
            .custom_flags(libc::O_DIRECTORY | libc::O_NOFOLLOW)
            .open(&path)?;
        let made = held.metadata()?;
        Ok(Self {
            path,
            device: made.dev(),
            inode: made.ino(),
            _held: held,
        })
    }

    /// `found` says whether the directory that was made stands at its name: `Some(false)` for
    /// another entry there, a link to it among them, and `None` for no entry.
    ///
    /// # Errors
    ///
    /// The status of the entry cannot be read.
    pub(crate) fn found(&self) -> Result<Option<bool>, PathError> {
        let found = present(&self.path, fs::symlink_metadata(&self.path))?;
        Ok(found.map(|found| self.is(&found)))
    }

    /// Whether `found` is the status of the directory that was made.
    fn is(&self, found: &fs::Metadata) -> bool {
        (found.dev(), found.ino()) == (self.device, self.inode)
    }

    /// `stands` says whether the directory that was made stands at its name, and `false` where
    /// nothing does and the caller no longer `needs` it. No entry of it is listed.
    ///
    /// # Errors
    ///
    /// A directory of another device stands there, or another entry; nothing does where the caller
    /// `needs` it; or the entry's status cannot be read.
    fn stands(&self, needs: bool) -> Result<bool, Stray> {
        let path = || self.path.clone();
        match present(&self.path, fs::symlink_metadata(&self.path))? {
            None if needs => Err(Stray::Gone(path())),
            None => Ok(false),
            Some(found) if self.is(&found) => Ok(true),
            Some(found) if found.is_dir() && found.dev() != self.device => {
                Err(Stray::Crossed(path()))
            }
            Some(_) => Err(Stray::Moved(path())),
        }
    }
}

/// A worktree that a caller added to a repository and will remove by Git.
pub(crate) struct Worktree {
    /// Its directory, which the caller made ahead of the add.
    pub(crate) tree: Made,
    /// Whether an add passed, so that Git keeps a directory for it.
    added: Cell<bool>,
    /// The directory that Git keeps for it in the repository's own, once [`Worktree::registered`]
    /// has read it.
    pub(crate) registration: OnceCell<Made>,
}

/// The most bytes that a file which joins a worktree to its directory of Git is read for: a path of
/// the longest the system takes and the words about it.
const POINTER_BYTES: u64 = libc::PATH_MAX as u64 + 16;

/// What stands ahead of the path in a worktree's `.git` file. The file `gitdir` holds the path alone.
const GIT_FILE: &[u8] = b"gitdir: ";

/// `pointed` is the path that the file `link` names behind the words `ahead`.
///
/// # Errors
///
/// The file cannot be opened or read, is a link or no regular file, or names no path.
fn pointed(link: &Path, ahead: &[u8]) -> io::Result<Vec<u8>> {
    let file = File::options()
        .read(true)
        .custom_flags(libc::O_NOFOLLOW | libc::O_NONBLOCK | libc::O_NOCTTY)
        .open(link)?;
    let mut text = Vec::new();
    if file.metadata()?.is_file() {
        file.take(POINTER_BYTES).read_to_end(&mut text)?;
    }
    let named = text.strip_prefix(ahead);
    let named = named.and_then(|named| named.strip_suffix(b"\n"));
    let named = named.filter(|named| !named.is_empty());
    let unnamed = || io::Error::new(ErrorKind::InvalidData, "it names no directory of Git");
    Ok(named.ok_or_else(unnamed)?.to_vec())
}

impl Worktree {
    pub(crate) fn new(tree: Made) -> Self {
        Self {
            tree,
            added: Cell::new(false),
            registration: OnceCell::new(),
        }
    }

    /// `registered` is the directory that Git keeps for the worktree, by its own name in the
    /// repository, from the file `.git` that the add left in the worktree. A path of that file that
    /// leads through a link gives the directory at its end. A caller calls it
    /// behind an add that passed and ahead of the first child in the worktree, which could
    /// rewrite that file; every later call returns what that one read. Where that one failed, no
    /// child has run, and [`strayed`] reads the file again.
    ///
    /// # Errors
    ///
    /// The file cannot be read or names no directory, or that directory cannot be opened.
    pub(crate) fn registered(&self) -> Result<&Made, PathError> {
        self.added.set(true);
        if let Some(kept) = self.registration.get() {
            return Ok(kept);
        }
        let link = self.tree.path.join(".git");
        let named = pointed(&link, GIT_FILE).map_err(|error| PathError::new(&link, error))?;
        // Git writes the path from the root, or from the worktree where it is set to. The second
        // leads through the worktree, which can be moved, so its resolution is what is held.
        let path = self.tree.path.join(OsStr::from_bytes(&named));
        let kept = fs::canonicalize(&path).and_then(Made::at);
        let kept = kept.map_err(|error| PathError::new(&path, error))?;
        Ok(self.registration.get_or_init(|| kept))
    }

    /// `joined` is the directory that Git keeps for the worktree, where it stands as it was read and
    /// the two files that join the two still do: the worktree's `.git` leads to it, and its `gitdir`
    /// to the file of that name in the worktree. Git's removal finds each of the two directories by
    /// the other's file. `None` where no add passed and the worktree holds no `.git`: Git writes that
    /// file ahead of the checkout, so an add that failed or was cut behind it has registered the
    /// worktree, and without it Git's removal refuses the worktree. Where one of the two directories
    /// is gone, no file joins them, and a `.git` that leads to another directory by then has Git
    /// remove that one.
    ///
    /// # Errors
    ///
    /// The directory does not stand, by [`Made::stands`]; one of the two files leads elsewhere; or
    /// one of them cannot be read.
    fn joined(&self, needs: bool) -> Result<Option<&Made>, Stray> {
        let link = self.tree.path.join(".git");
        if !self.added.get() && present(&link, fs::symlink_metadata(&link))?.is_none() {
            return Ok(None);
        }
        let kept = self.registered()?;
        let whole = kept.stands(needs)? && self.tree.found()?.is_some();
        if !whole && present(&link, fs::symlink_metadata(&link))?.is_none() {
            return Ok(Some(kept));
        }
        let led = |file: &Path, ahead: &[u8]| -> Result<PathBuf, PathError> {
            let named = pointed(file, ahead).map_err(|error| PathError::new(file, error))?;
            let from = file.parent().unwrap_or(file);
            Ok(from.join(OsStr::from_bytes(&named)))
        };
        let to = led(&link, GIT_FILE)?;
        match present(&to, fs::metadata(&to))? {
            Some(found) if kept.is(&found) => {}
            None if !whole => {}
            _ => return Err(Stray::Parted(link, to)),
        }
        if !whole {
            return Ok(Some(kept));
        }
        // The name and the directory above it are compared, and not the file at the path: a hard
        // link to the worktree's `.git` in another directory has Git take that directory for it.
        let back = kept.path.join("gitdir");
        let to = led(&back, b"")?;
        let above = to.parent().unwrap_or(&to);
        let above = present(above, fs::metadata(above))?;
        match to.file_name() == link.file_name() && above.is_some_and(|above| self.tree.is(&above))
        {
            true => Ok(Some(kept)),
            false => Err(Stray::Parted(back, to)),
        }
    }
}

/// Why a removal is not to run, with the entry that shows it.
pub(crate) enum Stray {
    /// The directory stands on another device than the caller's did at its making.
    Crossed(PathBuf),
    /// Another entry than the directory that was made stands at its name, a link among them.
    Moved(PathBuf),
    /// Nothing stands at the name of a directory that the caller still needs.
    Gone(PathBuf),
    /// The file no longer joins the worktree to the directory that Git keeps for it: it names the
    /// second path, taken from the file's own directory where the file holds a relative one.
    /// Git's removal goes by the two files, so it would take what this one leads to, and a
    /// caller names no removal for such a worktree.
    Parted(PathBuf, PathBuf),
    /// The entry's status, or the directory's listing, cannot be read, so the question has no
    /// answer.
    Unread(PathError),
}

impl From<PathError> for Stray {
    fn from(unread: PathError) -> Self {
        Self::Unread(unread)
    }
}

/// `strayed` asks the question for `worktree` and for the directory `outer` that the caller
/// removes with the worktree in it, where there is one. It first asks of `outer`, of the worktree and
/// of the directory that Git keeps for it whether each is the one that was made, by
/// [`Made::stands`], and whether the last two are joined, by [`Worktree::joined`]: a directory that
/// another one replaced is named with none of its entries listed. A caller that still `needs` the
/// three wants each to stand. It then looks for the first directory of another device below the
/// outermost of the first two, by [`crossed`], and below Git's own, and asks the first question once
/// more behind the two walks, which take their time in a large tree: one that was replaced by then is
/// not the one that they read. `None` lets the removals run.
pub(crate) fn strayed(outer: Option<&Made>, worktree: &Worktree, needs: bool) -> Option<Stray> {
    asked(outer, worktree, needs, &fs::DirEntry::metadata).err()
}

/// `asked` is the question of [`strayed`], whose walks read a directory's entry by `status`.
fn asked(
    outer: Option<&Made>,
    worktree: &Worktree,
    needs: bool,
    status: &dyn Fn(&fs::DirEntry) -> io::Result<fs::Metadata>,
) -> Result<(), Stray> {
    let tree = &worktree.tree;
    let stand = || {
        for made in [outer, Some(tree)].into_iter().flatten() {
            made.stands(needs)?;
        }
        worktree.joined(needs)
    };
    let registration = stand()?;
    for top in [Some(outer.unwrap_or(tree)), registration]
        .into_iter()
        .flatten()
    {
        if let Some(entry) = crossed(&top.path, top.device, status)? {
            return Err(Stray::Crossed(entry));
        }
    }
    stand().map(drop)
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
            let kind = present(&entry.path(), entry.file_type())?;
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
