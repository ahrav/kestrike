//! The entries of the state directory that a run removes or replaces, and the walk that keeps an input apart from them.
//!
//! An admitted run unlinks entries of the state directory: the record that an earlier run of its run and cycle left, the cell's record and samples, and the soak store's files, which the zeroing's store removal and the frame's store recovery reach by the store's names. Each acquisition of the owner lock, the admission's first, also sweeps an empty or a whole file of its own user at a staging name of the binder's owner records. [`Kept`] is what one gate of the command reads of that directory through one descriptor: the directory's own device and inode, and those of each entry the directory keeps, with the entries below a directory it keeps, and each directory view that it listed in full, by device, inode and mount ID. [`Kept::opened`] walks an input's path from the root under held descriptors and hands out the file at its last name, opened for reading, only where no level of the route is such an entry or takes a kept name in the state directory.
//!
//! The module owns two rules. A listed entry is judged by its name alone, through [`kept_name`], and its device and inode are taken with no link followed: no entry of the state directory is resolved, whatever it links to, but the names that [`Kept::read`] is handed: the run's record, the fixed names and the soak store's three names, each also under the suffix `.tmp`. The file such a name resolves to is reserved, and below a directory that one of the soak store's names resolves to, every entry that the mount view the name resolves to shows. Two mounts of one directory are two views, equal in device and inode, and each is listed. Not every name at which a step acts is among the names looked up: the soak store's two markers, `soak-store.retiring` and `soak-store.keeping`, and the binder's swept staging names are compared as they are spelled, of which `mappings.tmp` alone is also looked up, as the mappings record's name under the suffix `.tmp`, and the name that a removal takes an entry aside to is kept where it starts as a store's name or a batch record's name does, and where it is this process's aside of `cell-record` or `cell-samples`; the asides of the other names are not kept. And both gates read an input through [`Kept::opened`], so the second gate refuses every route that the first refuses, and an input is known at both by the device and inode of the descriptor it was opened by.
//!
//! The walk's loop is this module's, since what it judges at each level is another rule than the cell's walk holds, which refuses every route that enters the state directory. Its two steps are the cell's: `entry` opens one name under a held descriptor with no link followed, and `queued` lays a route's names out.

use std::cell::RefCell;
use std::collections::HashSet;
use std::ffi::OsStr;
use std::fs::{File, Metadata, OpenOptions};
use std::io;
use std::os::unix::fs::{MetadataExt, OpenOptionsExt};
use std::path::Path;

use super::super::cell::commands::{LINKS, within};
use super::super::cell::device::identified;
use super::super::cell::measure::owned;
use super::super::cell::workload::{entry, queued};
use super::record;

/// The device and inode of a file.
pub(super) type Identity = (u64, u64);

fn identity(meta: &Metadata) -> Identity {
    (meta.dev(), meta.ino())
}

/// The levels of directories that a listing reads, 4: a directory at a kept name of the state directory, or one that a soak store's name resolves to, is the first level, and a directory at a fifth refuses the listing. The directories the cell keeps there, the soak stores and the handoff directory, hold files and no tree that deep.
pub(super) const DEPTH: usize = 4;

/// The most entries one listing reads, 4096: the state directory's own, kept and free, those below the directories it keeps, and those below a directory that a soak store's name resolves to, through a mount view that the listing had not read in full. All count against the one bound.
pub(super) const ENTRIES: usize = 4096;

/// A case's step inside [`Kept::read`], which is handed the name of an entry of the state directory.
pub(super) type Step = Box<dyn FnMut(&OsStr)>;

thread_local! {
    /// The step runs behind each entry of the state directory whose device and inode the listing took, with that entry's name, and ahead of the entry's judgement.
    pub(super) static LISTED: RefCell<Option<Step>> = const { RefCell::new(None) };
    /// The step runs ahead of the read of the device and inode of each entry of the state directory, with that entry's name.
    pub(super) static READING: RefCell<Option<Step>> = const { RefCell::new(None) };
}

/// Runs a case's step of `hook`, where the thread holds one, with `name`.
fn stepped(hook: &'static std::thread::LocalKey<RefCell<Option<Step>>>, name: &OsStr) {
    hook.with_borrow_mut(|step| {
        if let Some(step) = step {
            step(name);
        }
    });
}

/// Whether the state directory keeps an entry of the name `name`: a name that starts as this module's records do, compared byte for byte, a name that the cell's `owned` rule reserves with the tree below it, or a staging name at which the acquisition of the owner lock sweeps a file, by the binder's own rule, `swept_name`: `mappings.tmp`, `authority.tmp`, and `authority-refused-` or `authority-unconfirmed-` with 64 lowercase hexadecimal digits and `.tmp`. The cell's `owned` rule reserves each of those staging names as well: it asks the same rule of the binder for a path's first name, as that name is spelled. The predicate reads the name and no file.
fn kept_name(name: &OsStr) -> bool {
    let bytes = name.as_encoded_bytes();
    bytes.starts_with(record::PREFIX.as_bytes())
        || owned(Path::new(""), Path::new(name))
        || crate::bind::swept_name(bytes)
}

/// A path descriptor of the directory at `path`. A symbolic link at the last name is followed.
pub(super) fn directory(path: &Path) -> io::Result<File> {
    let flags = libc::O_PATH | libc::O_DIRECTORY;
    OpenOptions::new().read(true).custom_flags(flags).open(path)
}

/// Why [`Kept::read`] gives no listing of a state directory. Its text names the bound that the directory passes, for the command's refusal of the state directory.
#[derive(Debug, PartialEq, Eq)]
pub(super) enum Unlisted {
    /// The listing read more than [`ENTRIES`] entries: the directory's own, those below the directories it keeps, and those below a directory that one of the soak store's names resolves to.
    Entries,
    /// A directory at a kept name, or one that a soak store's name resolves to, inside the state directory or outside it, holds a tree deeper than [`DEPTH`] levels of directories.
    Depth,
    /// The directory, an entry of it or a lookup in it gave an error of this kind. A kept directory that another directory replaced between its listing and its open gives `InvalidData`, and so does a directory that one of the soak store's names resolved to and that another replaced between the lookup and its open, and a directory of the listing whose mount ID the kernel does not give.
    Unread(io::ErrorKind),
}

impl From<io::Error> for Unlisted {
    fn from(error: io::Error) -> Self {
        Self::Unread(error.kind())
    }
}

impl std::fmt::Display for Unlisted {
    fn fmt(&self, out: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        match self {
            Self::Entries => write!(
                out,
                "it holds more than {ENTRIES} entries, its own and those below the directories it keeps"
            ),
            Self::Depth => write!(
                out,
                "a directory it keeps holds more than {DEPTH} levels of directories"
            ),
            Self::Unread(kind) => write!(out, "it cannot be listed: {kind:?}"),
        }
    }
}

/// What a gate holds of the state directory: the directory's own device and inode, those of every entry that a route of an input must not pass, and each directory view that the listing read in full.
///
/// An input is refused by device and inode alone, with no mount ID: a hard link of a kept file and a second mount of a kept directory have the kept entry's numbers. A view is a directory as one mount shows it, by the device, the inode and the mount ID of the descriptor it was listed through. It decides one thing, whether a directory that one of the soak store's names resolves to is listed: two mounts of one directory are equal in device and inode and can show other entries, as below a name that a mount covers in one of them.
///
/// A state directory that is yet to be made gives [`Kept::default`], which holds none of the three: no entry is listed and no level of a route is that directory, so the first gate then refuses an input by the input's own last name alone. The second gate, inside the admission's probe and again behind the admission, each time behind the directory's creation, is the one that lists it.
#[derive(Debug, Default)]
pub(super) struct Kept {
    own: Option<Identity>,
    reserved: HashSet<Identity>,
    views: HashSet<(u64, u64, u64)>,
}

impl Kept {
    /// `read` lists the state directory that `dir` holds and reserves the device and inode of each entry whose name [`kept_name`] accepts, read with no link followed. Below such an entry that is a directory it reserves every entry, and descends each directory among them, to [`DEPTH`] levels of directories, 4, the entry itself being the first. It reads at most [`ENTRIES`] entries, 4096, in all.
    ///
    /// `acted` are the names the gate looks up, each with the word whether it is one of the soak store's names: the name of the run's record, the fixed names at which the command or a step of the cell that it calls removes or replaces an entry, and the store's three names, each also under the suffix `.tmp`. They are not every name at which a step acts: the store's two markers, among others, are compared as they are spelled. Each is also looked up in the directory through any link at it, and the file it resolves to is reserved: a directory that folds case resolves such a name to an entry it lists under another spelling, which the comparison of bytes in [`kept_name`] passes where the two spellings differ in what it compares: anywhere in a fixed name, and in the prefix of a name that it keeps by a prefix.
    ///
    /// Where one of the store's names resolves to a directory, `read` reserves every entry below it as it does below a kept directory that it lists: each entry read with no link followed, the directory being the first of the [`DEPTH`] levels, inside the one count of [`ENTRIES`], and the directory it lists held to the device and inode that the lookup read. It leaves that listing out only where the same mount view of the directory, by the device, the inode and the mount ID of the descriptor it would list through, was listed in full by then, as the store directory that the state directory's own listing descended: a directory that is reserved by then was listed with the entries below it through the view that reserved it, since the store's names are looked up ahead of the other names, and another mount of it is another view, which is listed. The state directory's own first listing keeps the entries of a kept name alone and is no full listing, so a store's name that resolves to the state directory itself has it listed in full. The lookup of another name reserves the one file it resolves to and nothing below it.
    ///
    /// # Errors
    ///
    /// [`Unlisted::Entries`] and [`Unlisted::Depth`] where the listing passes a bound, and [`Unlisted::Unread`] with the kind of the error of the directory's read, of an entry's or of a lookup's. It is `Unread` with `InvalidData` where the kernel gives no mount ID for a directory that the listing descends or that a store's name resolves to: such a directory is never left out on its device and inode alone. An entry that the directory's read gave and that is gone by the time its device and inode are read is `Unread` with `NotFound` where the listing would reserve it, at a kept name of the state directory, below a directory it keeps or below a directory that one of the store's names resolves to: such an entry moved aside inside the listing and put back behind it would stand unreserved. At a free name of the state directory an entry that is gone is no entry, and a name of `acted` that resolves to none adds none.
    pub(super) fn read(dir: &File, acted: &[(String, bool)]) -> Result<Self, Unlisted> {
        let own = identity(&dir.metadata()?);
        let mut kept = Self {
            own: Some(own),
            reserved: HashSet::new(),
            views: HashSet::new(),
        };
        let mut left = ENTRIES;
        kept.listed(dir, 1, &mut left)?;
        // The store's names are looked up first: until another name is looked up, every directory that is reserved was listed, through the view that reserved it.
        let (stores, others): (Vec<_>, Vec<_>) = acted.iter().partition(|(_, store)| *store);
        for (name, store) in stores.into_iter().chain(others) {
            let named = within(dir).join(name);
            let meta = match std::fs::metadata(&named) {
                Ok(meta) => meta,
                Err(error) if error.kind() == io::ErrorKind::NotFound => continue,
                Err(error) => return Err(error.into()),
            };
            kept.reserved.insert(identity(&meta));
            if *store && meta.is_dir() {
                let below = directory(&named)?;
                let view = identified(&below)?;
                // The directory listed next is the one whose device and inode the lookup reserved.
                if (view.0, view.1) != identity(&meta) {
                    return Err(Unlisted::Unread(io::ErrorKind::InvalidData));
                }
                // A view that was listed in full is not listed again. Another mount of the directory is another view and is listed, whatever is reserved of the directory by its device and inode.
                if !kept.views.contains(&view) {
                    kept.listed(&below, 2, &mut left)?;
                }
            }
        }
        Ok(kept)
    }

    /// Reserves the entries of `dir`: of the state directory, at `level` 1, those of a kept name, and of a directory below it, or of one that a store's name resolves to, every entry. A directory among the reserved entries is the `level`th level of directories of the listing, a directory at a kept name of the state directory or one that a store's name resolves to being the first, and is listed in turn. `left` counts the entries the listing may still read. A directory whose every entry is reserved, at a `level` above 1, is noted as a view listed in full, by the device, the inode and the mount ID of `dir`.
    fn listed(&mut self, dir: &File, level: usize, left: &mut usize) -> Result<(), Unlisted> {
        if level > 1 {
            self.views.insert(identified(dir)?);
        }
        for listed in std::fs::read_dir(within(dir))? {
            let listed = listed?;
            *left = left.checked_sub(1).ok_or(Unlisted::Entries)?;
            let name = listed.file_name();
            if level == 1 {
                stepped(&READING, &name);
            }
            let reserves = level > 1 || kept_name(&name);
            let meta = match listed.metadata() {
                Ok(meta) => meta,
                Err(error) if error.kind() == io::ErrorKind::NotFound && !reserves => continue,
                Err(error) => return Err(error.into()),
            };
            if level == 1 {
                stepped(&LISTED, &name);
            }
            if !reserves {
                continue;
            }
            self.reserved.insert(identity(&meta));
            if meta.is_dir() {
                if level > DEPTH {
                    return Err(Unlisted::Depth);
                }
                let below = entry(dir, &name)?;
                // The directory listed next is the entry whose device and inode were reserved.
                if identity(&below.metadata()?) != identity(&meta) {
                    return Err(Unlisted::Unread(io::ErrorKind::InvalidData));
                }
                self.listed(&below, level + 1, left)?;
            }
        }
        Ok(())
    }

    /// `opened` walks the absolute path `path` from the root, one name at a time under held descriptors, and returns the file at its last name, opened for reading without blocking, with the device and inode of that descriptor. A symbolic link on the way is followed, at most `LINKS` of them, an absolute target from the root and a relative one from the link's directory; `..` opens the held directory's parent.
    ///
    /// The walk returns `None` for a route that the state directory keeps an entry of. At a level that is the state directory by device and inode, by whatever path, link or mount the walk reached it, the next name is judged by [`kept_name`], and the rest of the route goes on along the walk. And at every level the entry, read with no link followed, is held against the reserved entries: a hard link of a kept file or of a kept link, and a kept directory under another mount.
    ///
    /// It returns `None` as well for a path whose last name starts as this module's records do, in whatever directory, for a path that is relative or goes on past its last name, for a last name that is a symbolic link or no regular file, and for a level that is absent or cannot be read.
    pub(super) fn opened(&self, path: &Path) -> Option<(File, Identity)> {
        self.walked(path).ok().flatten()
    }

    fn walked(&self, path: &Path) -> io::Result<Option<(File, Identity)>> {
        let Some(last) = path.file_name().map(OsStr::as_encoded_bytes) else {
            return Ok(None);
        };
        let whole = path.as_os_str().as_encoded_bytes().ends_with(last);
        if !path.is_absolute() || !whole || last.starts_with(record::PREFIX.as_bytes()) {
            return Ok(None);
        }
        let root = || directory(Path::new("/"));
        let mut names = Vec::new();
        queued(&mut names, path);
        let (mut at, mut links) = (root()?, 0);
        while let Some(name) = names.pop() {
            if name == ".." {
                at = directory(&within(&at).join(".."))?;
                continue;
            }
            let inside = self.own == Some(identity(&at.metadata()?));
            if inside && kept_name(&name) {
                return Ok(None);
            }
            let next = entry(&at, &name)?;
            let meta = next.metadata()?;
            let found = identity(&meta);
            if self.reserved.contains(&found) {
                return Ok(None);
            }
            if meta.is_symlink() {
                links += 1;
                if names.is_empty() || links > LINKS {
                    return Ok(None);
                }
                let target = std::fs::read_link(within(&at).join(&name))?;
                // The target is read at the name, so the name is looked up again behind the read and held to the link that was judged.
                if identity(&entry(&at, &name)?.metadata()?) != found {
                    return Ok(None);
                }
                if target.is_absolute() {
                    at = root()?;
                }
                queued(&mut names, &target);
            } else if !names.is_empty() {
                if !meta.is_dir() {
                    return Ok(None);
                }
                at = next;
            } else if meta.is_file() {
                let mut read = OpenOptions::new();
                let read = read.read(true).custom_flags(libc::O_NONBLOCK);
                let read = read.open(within(&next))?;
                let read_of = identity(&read.metadata()?);
                return Ok(Some((read, read_of)));
            } else {
                return Ok(None);
            }
        }
        Ok(None)
    }
}
