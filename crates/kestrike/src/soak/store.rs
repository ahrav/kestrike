//! The soak's host-local store and the session it derives from it.
//!
//! The soak attaches one volume with no off-volume store, so it keeps the shard record in its own state
//! directory: one file per record under `soak-store`, a private directory of the state directory's owner, each
//! file holding the record's version and encoding in one of its two slots. A create writes the file through the
//! crate's atomic writer. An exact-version write syncs the file's data, loads the record, checks its version,
//! writes the record's current slot back and syncs it when that slot is outside `settled`, and then overwrites the
//! other slot in place and syncs the file's data. It is a conditional write on one record while one store value
//! writes the files (DIRECTORY-LOCK); [`session`] takes the state directory's held owner lock, which gives the soak
//! that exclusion among runs for its whole run. Each run bumps `E` through the store client and takes its session from that
//! acknowledged bump, so no two runs that share the store share a session (`NoEpochReuse`).
//!
//! SETTLED-READ: a read returns a record after the device holds its slot. The store client raises its durable
//! watermark to each version it reads. A slot whose data sync failed can remain in the page cache as clean pages,
//! which a later sync skips. [`LocalStore::read_settled`] therefore writes the slot it returns over itself and syncs
//! the file's data on the first read of a record through a store. It repeats the write-back on the first read of
//! the record after a read of the same key returns `Ok(None)` or an error, or a write to that key returns
//! `NotCommitted` or `Unknown`. A committed write's data sync establishes the slot's durability, so the next read
//! can use the slot without a write-back. The write-back carries the bytes the read returned and relies, as the
//! watermark log does, on the device writing a sector atomically: a crash during the write-back leaves each sector
//! of the slot with the bytes the device held or the bytes the read returned. On a device that can leave a sector of
//! an interrupted write with other bytes, a crash during the write-back can leave the record's current slot failing
//! its digest. The file then loads the other slot, whose version lies below a watermark that marks the current
//! slot's version, and every later open refuses the record as a regression. The watermark's reload rewrites the
//! watermark file in place at every open and relies on atomic sector writes in the same way.
//!
//! DIRECTORY-LOCK: one store value writes a directory's records at a time, and the directory lock holds that.
//! [`LocalStore::over`] opens the held directory through its descriptor and takes an exclusive `flock` on that open
//! without waiting. The store value keeps the lock until it drops. While it lives, [`LocalStore::over`] fails for
//! the same directory, in this process and in another, with a `WouldBlock` error whose text names the directory.
//! Each store value keeps in `settled` the offset and version of the slot it put on the device. When the
//! current slot differs from `settled` in offset or version, the store writes it back and syncs it before returning
//! it from a read or overwriting the other slot in an exact-version write.
//!
//! A create can return `Unknown` after renaming the record into the directory. Where the create ended ahead of its
//! directory sync, the store keeps the key in `unnamed` and syncs the store directory before a read settles the key
//! or an exact-version write overwrites the other slot of its record. Where a directory sync for the key returned
//! an error, in the create or in that later sync, the store keeps the key in `unsynced`: a file system can report a
//! failed directory writeback once and answer the next sync with success while the entry is still off the device.
//! The store value returns `Unavailable` for each read of an `unsynced` key and `Refusal::Unsent` for each write.
//!
//! The store stays with the volume for the volume's whole life. The first run over a state directory with no
//! shard record and no watermark creates shard 1 at `g = 1`, `E = 0`, and so does a run that finds an absent shard
//! record beside a watermark holding no mark for it, the state a first run leaves when it stops before its shard
//! create. A shard record without its watermark, or a watermark that holds a mark for the absent shard record,
//! refuses. Every record and the watermark must be a file of this user with mode 0600. A volume whose roots hold a session at or
//! above the store's next one refuses its bootstrap `StaleSession`.
//!
//! HELD-DIRECTORY: [`Hold::take`] retains the store directory descriptor when the open succeeds, as a
//! [`HeldDir`]. The store client and its watermark log name every record, staging file and the watermark through
//! that descriptor, so each open, create, rename and directory sync reaches the directory the check admitted. After
//! the directory is renamed, or another directory takes its name, the client keeps reading and writing the directory
//! it opened. After a rename or replacement, the retained descriptor still refers to the directory
//! [`Hold::take`] opened.
//!
//! The owner lock's exclusion and the sessions' uniqueness hold for a store directory that stays under its name in
//! the locked state directory from the first open through the last use of a client. A later run finds the store by
//! that name, so it reads no session or label that a client wrote to a directory renamed away from it, and a
//! directory moved under another state directory is reached under that directory's lock as well. A volume whose
//! roots hold a session at or above the next run's refuses that run's bootstrap `StaleSession`.

use std::collections::{BTreeMap, BTreeSet};
use std::fs::{DirBuilder, File, Metadata, OpenOptions, TryLockError};
use std::io;
use std::num::{NonZeroU16, NonZeroU32};
use std::os::fd::AsRawFd;
use std::os::unix::fs::{DirBuilderExt, FileExt, MetadataExt, OpenOptionsExt};
use std::path::{Path, PathBuf};
use std::sync::Arc;

use sha2::{Digest, Sha256};

use crate::bind::{Mappings, NvmeBinding, OwnerLock, Place, Unconfirmed, Unsynced};
use crate::failover::records::{Ancestry, Host, Namespace, Reach, ShardRecord, VolumeId};
use crate::failover::single_reach::SingleReachCheck;
use crate::net::ownership::{Shard, ShardGeneration};
use crate::storage::device::{Exclusion, Unattached, exclusion, unattached};
use crate::storage::store::{
    Client, FileLog, ITEM_LIMIT, Item, Key, Linked, Outcome, Refusal, Store, StoreError,
    Unavailable, Version, Watermark, WatermarkLog, Write,
};
use crate::storage::{OpenReason, Session};

/// The soak store's directory under the state directory.
pub const STORE_DIR: &str = "soak-store";

/// The operator step for a store refusal that every later run repeats.
const RESTORE: &str = "restore the soak store that last attached this volume, or bind a replacement volume into a new state directory";

/// A link-count refusal during reload means the watermark file decoded successfully.
const UNLINK: &str = "the file decodes, so keep it: remove its other names, which `find -samefile` lists on its mount, and run again";

/// `UNLINK_RECORD` gives the operator step when [`LocalStore::open`] rejects a record file with more than one hard
/// link.
const UNLINK_RECORD: &str =
    "remove its other names, which `find -samefile` lists on its mount, and run again";

/// The step for a shard record this binary's codec refuses. A record of another format version refuses by its length
/// or version, and restoring the store keeps that format, so the run needs the binary that wrote it or a new state
/// directory; a record of this format that refuses is damaged, and only a new state directory replaces it.
const FORMAT: &str = "if another format version wrote the record, run the binary that wrote it; otherwise bind a replacement volume into a new state directory";

/// The bytes of a slot before its value: the version `u64`, the value's length `u32` and the SHA-256 of the slot's
/// offset `u64`, the version, the length and the value, integers big-endian.
const SLOT_HEAD: usize = 8 + 4 + 32;

/// The offset of a record file's second slot: the first 64 KiB boundary past the longest first slot, so on a system
/// whose page and filesystem block are at most 64 KiB the two slots share no page or block, and a write to one leaves
/// every byte of the other.
const SECOND: u64 = (SLOT_HEAD + ITEM_LIMIT).next_multiple_of(64 << 10) as u64;

/// A directory held open by a path descriptor, which every clone shares. [`HeldDir::at`] names an entry through
/// the descriptor, so the name resolves in the directory that was opened whatever its own name links to later.
#[derive(Clone)]
pub(super) struct HeldDir(Arc<File>);

impl HeldDir {
    /// Opens the directory at `path` as the device lock opens its directory: a path descriptor of a directory,
    /// with a symbolic link or a non-directory as the final component failing `ELOOP` or `ENOTDIR`.
    fn open(path: &Path) -> io::Result<Self> {
        crate::bind::open_directory(path).map(|held| Self(Arc::new(held)))
    }

    /// The path of this directory through the calling thread's descriptor table. The path names the directory
    /// while the descriptor in the path remains open on that directory.
    fn itself(&self) -> PathBuf {
        PathBuf::from(format!("/proc/thread-self/fd/{}", self.0.as_raw_fd()))
    }

    /// The path of the entry `name` of this directory through the calling thread's descriptor table. It names
    /// this directory while a clone of this value lives.
    ///
    /// # Panics
    ///
    /// When `name` is not one plain path component: empty, `.` or `..`, or holding `/` or a NUL byte. Every caller
    /// passes a constant or a name built from a typed key, so such a name is a defect of this module.
    fn at(&self, name: &str) -> PathBuf {
        let plain = !matches!(name, "" | "." | "..") && !name.contains(['/', '\0']);
        assert!(plain, "{name:?} is not one path component");
        self.itself().join(name)
    }
}

/// What one open of [`STORE_DIR`] through the locked state directory found: the directory, held; `None` where the
/// name held no entry; or the open's error.
pub(super) struct Hold(io::Result<Option<HeldDir>>);

impl Hold {
    pub(super) fn take(lock: &OwnerLock) -> Self {
        let named = lock.directory().anchored().join(STORE_DIR);
        Self(match HeldDir::open(&named) {
            Ok(dir) => Ok(Some(dir)),
            Err(error) if error.kind() == io::ErrorKind::NotFound => Ok(None),
            Err(error) => Err(error),
        })
    }

    /// The metadata of the held directory, read through its descriptor, or `None` where the hold found no entry.
    ///
    /// # Errors
    ///
    /// `metadata` reconstructs a stored open error from its OS code when available and from its `ErrorKind`
    /// otherwise. A descriptor metadata read propagates its own error.
    pub(super) fn metadata(&self) -> io::Result<Option<Metadata>> {
        match &self.0 {
            Ok(Some(dir)) => dir.0.metadata().map(Some),
            Ok(None) => Ok(None),
            Err(error) => Err(match error.raw_os_error() {
                Some(code) => io::Error::from_raw_os_error(code),
                None => error.kind().into(),
            }),
        }
    }
}

/// `Locked` pairs a soak run's owner lock with the run's one open of its store directory, taken under that lock.
pub struct Locked<'l> {
    lock: &'l OwnerLock,
    store: Hold,
}

impl<'l> Locked<'l> {
    pub(super) fn under(lock: &'l OwnerLock) -> Self {
        let store = Hold::take(lock);
        Self { lock, store }
    }

    pub(super) fn store(&self) -> &Hold {
        &self.store
    }

    pub(super) fn into_store(self) -> Hold {
        self.store
    }
}

impl std::ops::Deref for Locked<'_> {
    type Target = OwnerLock;

    fn deref(&self) -> &OwnerLock {
        self.lock
    }
}

/// Records in the held directory `dir`, one file per key named by the key. Each file belongs to the user `owner`, has
/// mode 0600 and exactly one hard link, and holds two slots, at offset zero and at [`SECOND`]. A slot the file ends before or inside, or one whose
/// version is zero, whose length passes [`ITEM_LIMIT`] or whose digest fails, holds no item; the record is the item
/// of the highest version among the slots that hold one, and a file whose slots hold no item fails to load with
/// `InvalidData`.
pub(super) struct LocalStore {
    dir: HeldDir,
    owner: u32,
    /// SETTLED-READ: each key whose current slot this store put on the device, by a completed write-back or by its
    /// own committed write, while every later read of the key returned a record and every later write committed.
    settled: BTreeMap<Key, (u64, Version)>,
    /// `unnamed` tracks keys whose create returned `Outcome::Unknown` and whose directory entry still needs a sync.
    unnamed: BTreeSet<Key>,
    /// A directory sync failure in [`LocalStore::named`] or [`LocalStore::created`] moves the key to `unsynced`.
    /// [`LocalStore::read_settled`] then returns an error for the key and `write` returns `Refusal::Unsent`.
    unsynced: BTreeSet<Key>,
    /// DIRECTORY-LOCK: `_locked` holds the store directory lock for the lifetime of `LocalStore`.
    _locked: DirectoryLock,
}

impl LocalStore {
    /// # Errors
    ///
    /// [`DirectoryLock::of`]'s.
    fn over(dir: HeldDir, owner: u32) -> io::Result<Self> {
        let locked = DirectoryLock::of(&dir)?;
        Ok(Self {
            dir,
            owner,
            settled: BTreeMap::new(),
            unnamed: BTreeSet::new(),
            unsynced: BTreeSet::new(),
            _locked: locked,
        })
    }

    fn path(&self, key: &Key) -> PathBuf {
        let name = match key {
            Key::Shard(shard) => format!("shard-{}", shard.get()),
            Key::Volume(volume) => format!("volume-{}", volume.as_str()),
            Key::Page(shard, page) => format!("page-{}-{page}", shard.get()),
            Key::Standbys(zone) => format!("standbys-{}", zone.0),
            Key::Replacement(shard) => format!("replacement-{}", shard.get()),
        };
        self.dir.at(&name)
    }

    /// The record file at `path`, open for reading and, with `write`, for writing, or `None` when no file is there.
    /// Opening a final symbolic link fails with `ELOOP`, a FIFO opens without blocking, and an opened file other than
    /// a regular file of the user `owner` with mode 0600, exactly one hard link and a length of at most [`SECOND`] plus
    /// the longest slot's bytes fails with `InvalidData`. Any other open error returns unchanged: with `write`, that includes EISDIR for a directory
    /// and EACCES for a file without write permission, and without `write` a directory returns `InvalidData`.
    fn open(&self, path: &Path, write: bool) -> io::Result<Option<File>> {
        let file = match OpenOptions::new()
            .read(true)
            .write(write)
            .custom_flags(libc::O_NOFOLLOW | libc::O_NONBLOCK)
            .open(path)
        {
            Ok(file) => file,
            Err(error) if error.kind() == io::ErrorKind::NotFound => return Ok(None),
            Err(error) => return Err(error),
        };
        self.admits(path, &file)?;
        Ok(Some(file))
    }

    /// # Errors
    ///
    /// `admits` propagates metadata errors and returns `InvalidData` when a file violates the record requirements:
    /// regular file, UID `owner`, permission bits 0600, one hard link, and length at most
    /// `SECOND + (SLOT_HEAD + ITEM_LIMIT)` bytes. For more than one hard link the error carries [`LinkedRecord`].
    fn admits(&self, path: &Path, file: &File) -> io::Result<()> {
        let meta = file.metadata()?;
        let private = meta.mode() & 0o777 == 0o600 && meta.uid() == self.owner;
        if !meta.is_file() || !private || meta.len() > SECOND + (SLOT_HEAD + ITEM_LIMIT) as u64 {
            return Err(io::ErrorKind::InvalidData.into());
        }
        match meta.nlink() {
            1 => Ok(()),
            0 => Err(io::ErrorKind::InvalidData.into()),
            _ => {
                let name = path.file_name().unwrap_or_default().to_string_lossy();
                let cause = LinkedRecord(name.into_owned());
                Err(io::Error::new(io::ErrorKind::InvalidData, cause))
            }
        }
    }

    /// The record at `path`, or `None` when no file is there.
    fn load(&self, path: &Path) -> io::Result<Option<Item>> {
        self.open(path, false)?
            .map(|file| current(&file).map(|(_, item)| item))
            .transpose()
    }

    /// SETTLED-READ: `read_settled` returns the record for `key` once the device holds its slot. For a key outside
    /// `settled`, the write-back and data sync establish durability even when the slot reads from clean cache pages.
    ///
    /// # Errors
    ///
    /// `read_settled` propagates errors from [`LocalStore::open`], [`current`], the write-back's write and sync, and
    /// [`LocalStore::named`]. It returns `InvalidData` if the record's name stops identifying the opened file
    /// before the write-back, and an error for a key in `unsynced`. On any error, `settled` excludes the key.
    fn read_settled(&mut self, key: &Key) -> io::Result<Option<Item>> {
        let kept = self.settled.remove(key);
        if self.unsynced.contains(key) {
            return Err(io::Error::other("a directory sync of the record failed"));
        }
        let path = self.path(key);
        let Some(file) = self.open(&path, true)? else {
            return Ok(None);
        };
        let (at, item) = current(&file)?;
        if kept != Some((at, item.version)) {
            if !standing(&path, &file)? {
                return Err(io::ErrorKind::InvalidData.into());
            }
            #[cfg(not(test))]
            let back = true;
            #[cfg(test)]
            let back = !tests::failed_sync::planted();
            if back {
                write_slot(&file, &slot(at, &item), at)?;
            }
            sync_slots(&file)?;
            self.named(key, &path)?;
        }
        self.settled.insert(*key, (at, item.version));
        #[cfg(test)]
        let item = tests::failed_sync::returned(item);
        Ok(Some(item))
    }

    /// For a key in `unnamed`, `named` syncs the store directory before a read settles the key or an exact-version
    /// write overwrites the other slot of its record.
    ///
    /// # Errors
    ///
    /// If opening or syncing the directory fails, `named` returns the error and moves the key and every key of
    /// `unnamed` to `unsynced`: one sync covers every entry of the directory.
    fn named(&mut self, key: &Key, path: &Path) -> io::Result<()> {
        if self.unnamed.remove(key)
            && let Err(error) = Mappings::sync_directory_of(path)
        {
            self.unsynced.insert(*key);
            self.unsynced.append(&mut self.unnamed);
            return Err(error);
        }
        Ok(())
    }

    /// `created` writes `value` as the record of `key` at [`Version::FIRST`] through the crate's atomic writer. It
    /// returns the slot's offset and version once [`LocalStore::admits`] passes the file the writer installed.
    ///
    /// # Errors
    ///
    /// `created` returns the writer's error and the error of [`LocalStore::admits`]. A writer error that carries
    /// [`Unsynced`] or [`Unconfirmed::Installed`] puts the key and every key of `unnamed` in `unsynced`: the
    /// create's directory sync covers every entry, and the error leaves their durability uncertain. Every other
    /// writer error puts the key in `unnamed`.
    fn created(&mut self, key: &Key, path: &Path, value: &[u8]) -> io::Result<(u64, Version)> {
        let item = Item {
            version: Version::FIRST,
            value: value.to_vec(),
        };
        let file = match Mappings::write_private(path, &slot(0, &item)) {
            Ok(file) => file,
            Err(error) => {
                let installed = Unconfirmed::of(&error) == Some(Unconfirmed::Installed);
                if Unsynced::of(&error) || installed {
                    self.unsynced.insert(*key);
                    self.unsynced.append(&mut self.unnamed);
                } else {
                    self.unnamed.insert(*key);
                }
                return Err(error);
            }
        };
        self.unnamed.remove(key);
        self.admits(path, &file)?;
        Ok((0, item.version))
    }
}

/// `LinkedRecord` identifies the `InvalidData` error that [`LocalStore::open`] returns for a record file with more
/// than one hard link. Its field holds the record file's name.
#[derive(Debug)]
struct LinkedRecord(String);

impl LinkedRecord {
    fn of(error: &io::Error) -> bool {
        (error.get_ref()).is_some_and(|cause| cause.is::<Self>())
    }
}

impl std::fmt::Display for LinkedRecord {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        write!(f, "the record file {} has more than one hard link", self.0)
    }
}

impl std::error::Error for LinkedRecord {}

/// DIRECTORY-LOCK: `flock` associates the exclusive lock with the store directory's open file description.
struct DirectoryLock(File);

impl DirectoryLock {
    /// # Errors
    ///
    /// `of` propagates errors from opening [`HeldDir::itself`], reading either file's metadata and `try_lock`. It
    /// returns `InvalidData` when the two opens differ in device or inode, and `WouldBlock` carrying [`Taken`]
    /// when another open of the directory holds the lock.
    fn of(dir: &HeldDir) -> io::Result<Self> {
        let held = dir.itself();
        let file = OpenOptions::new()
            .read(true)
            .custom_flags(libc::O_DIRECTORY)
            .open(&held)?;
        let (own, kept) = (file.metadata()?, dir.0.metadata()?);
        if (own.dev(), own.ino()) != (kept.dev(), kept.ino()) {
            return Err(io::ErrorKind::InvalidData.into());
        }
        match file.try_lock() {
            Ok(()) => Ok(Self(file)),
            Err(TryLockError::WouldBlock) => {
                let named = std::fs::read_link(&held).unwrap_or(held);
                Err(io::Error::new(io::ErrorKind::WouldBlock, Taken(named)))
            }
            Err(TryLockError::Error(error)) => Err(error),
        }
    }
}

impl Drop for DirectoryLock {
    fn drop(&mut self) {
        // `flock` ties the lock to the open file description, which a forked child shares until it executes. The
        // explicit unlock releases the lock while such a child still holds the description.
        let _ = self.0.unlock();
    }
}

#[derive(Debug)]
struct Taken(PathBuf);

impl std::fmt::Display for Taken {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        write!(
            f,
            "the store directory {} is locked by another store value, and one store value writes a store directory at a time",
            self.0.display()
        )
    }
}

impl std::error::Error for Taken {}

/// `standing` returns `true` only when the final directory entry at `path` identifies the open `file`, by device
/// and inode, and both metadata reads report one hard link.
///
/// # Errors
///
/// An entry lookup yielding `NotFound` returns `Ok(false)`. `standing` propagates all remaining entry lookup
/// errors and every `file.metadata()` error.
fn standing(path: &Path, file: &File) -> io::Result<bool> {
    #[cfg(test)]
    if let Some(errno) = UNREAD.take() {
        return Err(io::Error::from_raw_os_error(errno));
    }
    let named = match std::fs::symlink_metadata(path) {
        Ok(named) => named,
        Err(error) if error.kind() == io::ErrorKind::NotFound => return Ok(false),
        Err(error) => return Err(error),
    };
    let held = file.metadata()?;
    Ok(named.nlink() == 1
        && held.nlink() == 1
        && (named.dev(), named.ino()) == (held.dev(), held.ino()))
}

#[cfg(test)]
thread_local! {
    /// The next call of `standing` on this thread takes the errno and returns it as its error.
    static UNREAD: std::cell::Cell<Option<i32>> = const { std::cell::Cell::new(None) };
}

/// The offset of the slot of `file` that holds the record, and its item. Syncing the file's data before reading its
/// slots sends a slot written by a process that exited before its own sync returned to the device before an
/// exact-version write overwrites the other slot. The sync sends dirty pages. A slot whose own data sync failed can
/// read here from clean pages, and [`LocalStore::read_settled`] puts such a slot on the device before a read returns
/// the slot's item.
fn current(file: &File) -> io::Result<(u64, Item)> {
    sync_slots(file)?;
    let mut held: Option<(u64, Item)> = None;
    for at in [0, SECOND] {
        if let Some(item) = read_slot(file, at)?
            && held
                .as_ref()
                .is_none_or(|(_, kept)| item.version > kept.version)
        {
            held = Some((at, item));
        }
    }
    held.ok_or(io::ErrorKind::InvalidData.into())
}

/// In test builds, `write_slot` calls the thread's installed [`SlotHook`], if any, before `write_all_at` and
/// propagates any hook error.
fn write_slot(file: &File, bytes: &[u8], at: u64) -> io::Result<()> {
    #[cfg(test)]
    slot_step(
        file,
        SlotStep::Write {
            at,
            len: bytes.len(),
        },
    )?;
    #[cfg(test)]
    let bytes = tests::failed_sync::shortened(bytes);
    file.write_all_at(bytes, at)?;
    #[cfg(test)]
    slot_wrote(file, at, bytes.len());
    Ok(())
}

/// In test builds, `sync_slots` calls the thread's installed [`SlotHook`], if any, before `sync_data` and
/// propagates any hook error.
fn sync_slots(file: &File) -> io::Result<()> {
    #[cfg(test)]
    slot_step(file, SlotStep::Sync)?;
    file.sync_data()
}

#[cfg(test)]
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum SlotStep {
    Write { at: u64, len: usize },
    Sync,
}

/// Returning `Err` aborts the step before I/O and propagates the hook's error.
#[cfg(test)]
type SlotHook = Box<dyn FnMut(&File, SlotStep) -> io::Result<()>>;

#[cfg(test)]
thread_local! {
    static SLOT_STEPS: std::cell::Cell<Option<SlotHook>> = const { std::cell::Cell::new(None) };
}

#[cfg(test)]
fn slot_step(file: &File, step: SlotStep) -> io::Result<()> {
    let Some(mut hook) = SLOT_STEPS.take() else {
        return Ok(());
    };
    let heard = hook(file, step);
    SLOT_STEPS.set(Some(hook));
    heard
}

/// `WroteHook` receives the file, offset and byte count of a slot write after `write_all_at` returns `Ok`.
#[cfg(test)]
type WroteHook = Box<dyn FnMut(&File, u64, usize)>;

#[cfg(test)]
thread_local! {
    static SLOT_WROTE: std::cell::Cell<Option<WroteHook>> = const { std::cell::Cell::new(None) };
}

#[cfg(test)]
fn slot_wrote(file: &File, at: u64, len: usize) {
    if let Some(mut hook) = SLOT_WROTE.take() {
        hook(file, at, len);
        SLOT_WROTE.set(Some(hook));
    }
}

/// The item the slot at offset `at` holds, or `None` when it holds none.
fn read_slot(file: &File, at: u64) -> io::Result<Option<Item>> {
    let mut head = [0; SLOT_HEAD];
    if !read_exact_at(file, &mut head, at)? {
        return Ok(None);
    }
    let (mut version, mut len, mut digest) = ([0; 8], [0; 4], [0; 32]);
    version.copy_from_slice(&head[..8]);
    len.copy_from_slice(&head[8..12]);
    digest.copy_from_slice(&head[12..]);
    let len = u32::from_be_bytes(len) as usize;
    let Some(version) = Version::new(u64::from_be_bytes(version)).filter(|_| len <= ITEM_LIMIT)
    else {
        return Ok(None);
    };
    #[cfg(test)]
    headed(at);
    let mut value = vec![0; len];
    if !read_exact_at(file, &mut value, at + SLOT_HEAD as u64)? {
        return Ok(None);
    }
    let item = Item { version, value };
    Ok((slot_digest(at, &item) == digest).then_some(item))
}

/// Fills `buf` from offset `at` of `file`, returning `false` when the file ends first.
fn read_exact_at(file: &File, buf: &mut [u8], at: u64) -> io::Result<bool> {
    match file.read_exact_at(buf, at) {
        Ok(()) => Ok(true),
        Err(error) if error.kind() == io::ErrorKind::UnexpectedEof => Ok(false),
        Err(error) => Err(error),
    }
}

fn slot_digest(at: u64, item: &Item) -> [u8; 32] {
    Sha256::new()
        .chain_update(at.to_be_bytes())
        .chain_update(item.version.get().to_be_bytes())
        .chain_update((item.value.len() as u32).to_be_bytes())
        .chain_update(&item.value)
        .finalize()
        .into()
}

/// The bytes of the slot at offset `at` holding `item`.
fn slot(at: u64, item: &Item) -> Vec<u8> {
    let mut bytes = Vec::with_capacity(SLOT_HEAD + item.value.len());
    bytes.extend(item.version.get().to_be_bytes());
    bytes.extend((item.value.len() as u32).to_be_bytes());
    bytes.extend(slot_digest(at, item));
    bytes.extend_from_slice(&item.value);
    bytes
}

impl Store for LocalStore {
    fn read(&mut self, key: &Key) -> Result<Option<Item>, Unavailable> {
        self.read_settled(key).map_err(|_| Unavailable)
    }

    /// One class-wide value. The locked state directory is the soak store's instance boundary, and the watermark,
    /// active-volume and owner checks of [`session`] refuse a record from another directory below its mark.
    fn namespace(&self) -> Namespace {
        NAMESPACE
    }

    /// A create writes the first slot through the crate's atomic writer and commits once [`LocalStore::admits`]
    /// passes the installed file. An exact-version write puts the record's current slot on the device, by a
    /// write-back and data sync when the slot is outside `settled`, then overwrites the alternate slot and syncs the
    /// file's data. A slot write changes the bytes under every hard link of the file, so an exact-version write
    /// checks the open file's link count before writing its slot and returns `Refusal::Denied` for a count other
    /// than one. A value longer than [`ITEM_LIMIT`] returns `Refusal::Rejected` ahead of every file call. A failed
    /// open, load, base write-back or directory sync returns `Refusal::Unsent` with the alternate slot unwritten,
    /// and so does a write to a key in `unsynced`. A crash during the overwrite leaves the alternate slot's
    /// previous, torn or new bytes beside the intact record, and the file loads the record before or after the
    /// write.
    fn write(&mut self, key: &Key, write: &Write) -> Outcome {
        // SETTLED-READ: a committed write's own sync put its slot on the device. After `NotCommitted` or `Unknown` the
        // device may lack the record's current slot. While `key` is outside `settled`, `read_settled` must write back
        // and sync the slot before returning `Ok(Some(item))`.
        let kept = self.settled.remove(key);
        if self.unsynced.contains(key) {
            return Outcome::NotCommitted(Refusal::Unsent);
        }
        let (Write::Create(value) | Write::Exact { value, .. }) = write;
        if value.len() > ITEM_LIMIT {
            return Outcome::NotCommitted(Refusal::Rejected);
        }
        let path = self.path(key);
        let file = match self.open(&path, true) {
            Ok(file) => file,
            Err(error) if LinkedRecord::of(&error) => {
                return Outcome::NotCommitted(Refusal::Denied);
            }
            Err(_) => return Outcome::NotCommitted(Refusal::Unsent),
        };
        let Ok(held) = file.as_ref().map(current).transpose() else {
            return Outcome::NotCommitted(Refusal::Unsent);
        };
        let done = match (write, file.as_ref(), held) {
            (Write::Create(value), None, None) => self.created(key, &path, value),
            (Write::Exact { expect, value }, Some(file), Some((at, held)))
                if held.version == *expect =>
            {
                let Some(version) = expect.next() else {
                    return Outcome::NotCommitted(Refusal::Rejected);
                };
                let target = if at == 0 { SECOND } else { 0 };
                let item = Item {
                    version,
                    value: value.clone(),
                };
                let bytes = slot(target, &item);
                #[cfg(test)]
                if let Some(change) = LOADED.take() {
                    change();
                }
                match standing(&path, file) {
                    Ok(true) => {}
                    Ok(false) => return Outcome::NotCommitted(Refusal::Denied),
                    Err(_) => return Outcome::NotCommitted(Refusal::Unsent),
                }
                // SETTLED-READ: an unsettled base slot may exist only in clean cache pages while the target slot
                // holds the device's only copy of the record. The base slot reaches the device before the write
                // overwrites the target slot.
                let based = kept == Some((at, held.version))
                    || write_slot(file, &slot(at, &held), at)
                        .and_then(|()| sync_slots(file))
                        .is_ok();
                if !based || self.named(key, &path).is_err() {
                    return Outcome::NotCommitted(Refusal::Unsent);
                }
                write_slot(file, &bytes, target)
                    .and_then(|()| sync_slots(file))
                    .map(|()| (target, version))
            }
            (Write::Create(_) | Write::Exact { .. }, ..) => {
                return Outcome::NotCommitted(Refusal::Condition);
            }
        };
        // A failed create may leave the new record after its rename, and a failed overwrite its new slot, so a
        // failed write is an unknown outcome.
        match done {
            Ok((at, version)) => {
                self.settled.insert(*key, (at, version));
                Outcome::Committed(version)
            }
            Err(_) => Outcome::Unknown,
        }
    }
}

const SHARD: u32 = 1;
const HOST: u64 = 1;
const NAMESPACE: Namespace = Namespace::new(*b"kestrike-soak-v1").expect("nonzero namespace");

/// The store directory `soak-store` of the locked state directory, held open, and the user that owns it. The state
/// directory must first pass the owner lock's state-directory rule, the one attach applies to the authority files: a
/// 0700 directory of this user, under ancestors only root or this user can write, with a canonical path outside
/// `/run` and `/var/run`, whose contents survive a reboot. The state directory is then opened once and that
/// descriptor must identify the directory held by the owner lock, with a matching device and inode, and be a 0700
/// directory of this user; the store directory's create, its open and the state
/// directory's sync go through it. The store directory is created with mode `0o700` when absent and opened once;
/// the open admits a directory alone, not a symbolic link, and the opened descriptor must be owned by this
/// process's user with no group or other permission bits. The state directory is synced, so the directory's entry
/// is durable before any record write.
fn held_dir(lock: &OwnerLock, held: Hold) -> Result<(HeldDir, u32), String> {
    let failed = |error: io::Error| format!("soak store: {error}");
    let rule = "soak store: the state directory must be a 0700 directory of this user under ancestors only root or this user can write, outside /run and /var/run";
    let owner = lock
        .check_authority_directory()
        .map_err(|error| format!("{rule}: {error:?}"))?;
    #[cfg(test)]
    behind(Admission::Rule);
    let state = HeldDir::open(lock.state_dir()).map_err(|error| format!("{rule}: {error}"))?;
    #[cfg(test)]
    behind(Admission::Open);
    let meta = state.0.metadata().map_err(failed)?;
    let locked = lock
        .directory()
        .is(&meta)
        .map_err(|error| format!("{rule}: {error}"))?;
    if !locked || meta.uid() != owner || meta.mode() & 0o777 != 0o700 {
        return Err(format!("{rule}: the opened directory differs"));
    }
    #[cfg(test)]
    behind(Admission::State);
    let named = lock.directory().anchored().join(STORE_DIR);
    let shared = || {
        format!(
            "soak store: {} is not a private directory of this user",
            lock.state_dir().join(STORE_DIR).display()
        )
    };
    let refused_open = |error: io::Error| match error.raw_os_error() {
        Some(libc::ELOOP | libc::ENOTDIR) => shared(),
        _ => failed(error),
    };
    let dir = match held.0 {
        Ok(Some(dir)) => dir,
        Ok(None) => {
            match DirBuilder::new().mode(0o700).create(&named) {
                Ok(()) => {}
                Err(error) if error.kind() == io::ErrorKind::AlreadyExists => {
                    return Err(format!(
                        "soak store: an entry took {} behind this run's first open of that name",
                        lock.state_dir().join(STORE_DIR).display()
                    ));
                }
                Err(error) => return Err(failed(error)),
            }
            #[cfg(test)]
            behind(Admission::Made);
            let dir = HeldDir::open(&named).map_err(refused_open)?;
            let listed = format!("/proc/thread-self/fd/{}", dir.0.as_raw_fd());
            let mut entries = std::fs::read_dir(listed).map_err(failed)?;
            if entries.next().transpose().map_err(failed)?.is_some() {
                return Err(format!(
                    "soak store: {} holds an entry at the open behind its create",
                    lock.state_dir().join(STORE_DIR).display()
                ));
            }
            dir
        }
        Err(error) => return Err(refused_open(error)),
    };
    #[cfg(test)]
    behind(Admission::Store);
    let other_mount = || {
        format!(
            "soak store: {} stands on another mount than the state directory",
            lock.state_dir().join(STORE_DIR).display()
        )
    };
    if !lock.directory().shares_mount(&dir.0).map_err(failed)? {
        return Err(other_mount());
    }
    let meta = dir.0.metadata().map_err(failed)?;
    if meta.uid() != owner || meta.mode() & 0o077 != 0 {
        return Err(shared());
    }
    if !lock.directory().shares_mount(&state.0).map_err(failed)? {
        let seen = HeldDir::open(&state.at(STORE_DIR)).map_err(failed)?;
        let [above, seen, held] = [&state, &seen, &dir].map(|at| Place::of(&at.0));
        let (above, seen, held) = (
            above.map_err(failed)?,
            seen.map_err(failed)?,
            held.map_err(failed)?,
        );
        if seen.mount != above.mount || (seen.dev, seen.ino) != (held.dev, held.ino) {
            return Err(other_mount());
        }
    }
    Mappings::sync_directory_of(&named).map_err(failed)?;
    Ok((dir, owner))
}

/// The caller holds the owner lock. `store_dir` acquires the [`Hold`] for a single open of [`STORE_DIR`]. Its
/// callers are the test fixtures `volume_open` and `gated_client`, the tests in `store_tests.rs`, and
/// `shared_opened`.
#[cfg(any(test, feature = "measure"))]
fn store_dir(lock: &OwnerLock) -> Result<(HeldDir, u32), String> {
    held_dir(lock, Hold::take(lock))
}

/// A step of [`held_dir`] behind which a test changes what the directories' names lead to: the owner lock's rule
/// by name, the state directory's open with its check, and the store directory's open ahead of its check.
#[cfg(test)]
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(super) enum Admission {
    Rule,
    /// The state directory is open, and the check of its identity, owner and mode comes next.
    Open,
    State,
    /// `Made` marks the point after `held_dir` creates the store directory and before it opens the directory.
    Made,
    Store,
}

/// A step and what a test runs once behind it.
#[cfg(test)]
pub(super) type Change = (Admission, Box<dyn FnOnce()>);

#[cfg(test)]
thread_local! {
    /// The change the next [`store_dir`] on this thread makes behind its step.
    pub(super) static BEHIND: std::cell::Cell<Option<Change>> = const { std::cell::Cell::new(None) };
}

#[cfg(test)]
fn behind(step: Admission) {
    match BEHIND.take() {
        Some((at, change)) if at == step => change(),
        other => BEHIND.set(other),
    }
}

#[cfg(test)]
thread_local! {
    static LOADED: std::cell::Cell<Option<Box<dyn FnOnce()>>> = const { std::cell::Cell::new(None) };
}

#[cfg(test)]
type Headed = (u64, Box<dyn FnOnce()>);

#[cfg(test)]
thread_local! {
    /// The callback stays pending until this thread calls `headed` with the stored offset.
    static HEADED: std::cell::Cell<Option<Headed>> = const { std::cell::Cell::new(None) };
}

#[cfg(test)]
fn headed(at: u64) {
    match HEADED.take() {
        Some((slot, change)) if slot == at => change(),
        other => HEADED.set(other),
    }
}

/// The store's watermark log: a [`FileLog`] whose path names `watermark` through the held store directory, beside
/// a clone of that hold, so the path names that directory for as long as the log is in use.
pub(super) struct HeldLog {
    log: FileLog,
    _dir: HeldDir,
}

impl HeldLog {
    /// The log of `watermark` in `dir`.
    ///
    /// # Errors
    ///
    /// [`FileLog::new`]'s.
    fn in_dir(dir: &HeldDir) -> io::Result<Self> {
        let log = FileLog::new(dir.at("watermark"))?;
        let _dir = dir.clone();
        Ok(Self { log, _dir })
    }
}

impl WatermarkLog for HeldLog {
    fn load(&self) -> io::Result<Watermark> {
        self.log.load()
    }

    fn record(&mut self, mark: &Watermark) -> io::Result<()> {
        self.log.record(mark)
    }

    fn raise(&mut self, mark: &Watermark, keys: &[Key]) -> io::Result<()> {
        self.log.raise(mark, keys)
    }

    fn reload(&mut self) -> io::Result<Watermark> {
        self.log.reload()
    }
}

/// The soak store's client, which the run keeps for its label writes and its shard-record reads.
pub(super) type SoakClient = Client<LocalStore, HeldLog>;

/// The run's session, the store client it came from, and the shard record the session's bump committed.
pub(super) struct Opened<S = LocalStore> {
    pub(super) session: Session,
    pub(super) client: Client<S, HeldLog>,
    pub(super) read: crate::host::recover::Enrollment,
}

/// The reach of the device kind and PCI identity `nvme` records: its single reach, or `Shared` for a kind whose
/// ownership mechanism is NVMe reservations.
pub(super) fn reach(nvme: &NvmeBinding) -> Reach {
    match exclusion(nvme.kind.name(), nvme.pci) {
        Some(Exclusion::SingleReach(reach)) => reach,
        Some(Exclusion::Reservations) | None => Reach::Shared,
    }
}

/// `open_held` obtains the run's session for `nvme.volume` from the store under `lock`. The kind check and the
/// recorded identity's serial rule, the driver's checks before its connect, run before the store directory is
/// created and before any store file is opened. A first run creates the shard record
/// with the [`reach`] of `nvme`; every run compares the record's reach with it ahead of the bump.
pub(super) fn open_held(
    lock: &mut OwnerLock,
    held: Hold,
    nvme: &NvmeBinding,
) -> Result<Opened, String> {
    opened(lock, held, nvme).map_err(Unopened::text)
}

#[cfg(test)]
pub(super) fn open(lock: &mut OwnerLock, nvme: &NvmeBinding) -> Result<Opened, String> {
    let held = Hold::take(lock);
    open_held(lock, held, nvme)
}

fn attachable(nvme: &NvmeBinding) -> Result<VolumeId, String> {
    let broken = unattached(nvme);
    if broken == Some(Unattached::Kind) {
        return Err(refusal(Unattached::Kind, nvme));
    }
    let volume = VolumeId::new(&nvme.volume).ok_or("soak store: the mappings' volume ID")?;
    broken.map_or(Ok(volume), |rule| Err(refusal(rule, nvme)))
}

fn refusal(rule: Unattached, nvme: &NvmeBinding) -> String {
    match rule {
        Unattached::Kind => format!(
            "the mappings record kind {}, which the driver does not attach",
            nvme.kind
        ),
        Unattached::Identity => format!(
            "the mappings record kind {} with serial {:?}, whose identity row the driver refuses for volume {}",
            nvme.kind, nvme.serial, nvme.volume
        ),
        Unattached::Namespace => format!(
            "the mappings record namespace ID {:#x}, which names no single namespace",
            nvme.nsid
        ),
        Unattached::Geometry => format!(
            "the mappings record sector size {} and capacity {}, which no attach accepts",
            nvme.sector_size, nvme.capacity
        ),
    }
}

/// `session` returns the session from [`open`].
#[cfg(test)]
pub(super) fn session(lock: &mut OwnerLock, nvme: &NvmeBinding) -> Result<Session, String> {
    open(lock, nvme).map(|opened| opened.session)
}

/// The session of this run on `volume`, from the store in the state directory `lock` holds. The first run
/// creates shard 1 at `g = 1`, `E = 0` with an empty watermark; every run bumps `E` from the value it reads. The
/// lock keeps other processes off the store, and the exclusive borrow keeps a second call in this process from
/// interleaving its conditional writes with this one's. The first run creates the record with `reach`, and a run
/// refuses a record whose reach differs from `reach` ahead of the bump, with the code `SingleReachCheck::Reach` for
/// the recorded reach.
///
/// # Errors
///
/// A state directory outside the rule [`store_dir`] states, or a store directory that is not private to this user; a shard record absent while the watermark holds
/// a mark for it, or present while the watermark is lost; a shard record below the watermark, as a rolled-back
/// record is; a watermark or record that does not load; a mappings volume ID that does not parse, or a shard
/// record naming another volume or another host as owner; a shard record the codec refuses, as one of another format
/// version is; a refused or unknown store result; an exhausted session.
#[cfg(test)]
fn volume_open(lock: &mut OwnerLock, volume: &str, reach: Reach) -> Result<Opened, String> {
    let volume = VolumeId::new(volume).ok_or("soak store: the mappings' volume ID")?;
    let (dir, owner) = store_dir(lock)?;
    open_in(dir, owner, &volume, reach)
}

/// `InvalidData` and `NotFound` from `Client::open` describe the watermark log's own state, so their text ends in
/// an operator step: [`UNLINK`] for a [`Linked`] error and [`RESTORE`] for the rest.
/// Other reload I/O errors retain their original messages.
fn unopened(error: io::Error) -> Unopened {
    let step = match error.kind() {
        _ if Linked::of(&error) => UNLINK,
        io::ErrorKind::InvalidData | io::ErrorKind::NotFound => RESTORE,
        _ => return Unopened::other(format!("soak watermark: {error}")),
    };
    Unopened::Records(format!("soak watermark: {error}; {step}"))
}

/// `Records` identifies a refusal based on the store's own records.
enum Unopened {
    Records(String),
    Other(String),
}

impl Unopened {
    fn text(self) -> String {
        match self {
            Self::Records(text) | Self::Other(text) => text,
        }
    }

    fn other(text: impl Into<String>) -> Self {
        Self::Other(text.into())
    }

    fn unread(what: &str, error: &io::Error) -> Self {
        let text = format!("{what}: {error}");
        match error.kind() {
            _ if LinkedRecord::of(error) => Self::Records(format!("{text}; {UNLINK_RECORD}")),
            io::ErrorKind::InvalidData => Self::Records(text),
            _ => Self::Other(text),
        }
    }
}

fn opened(lock: &mut OwnerLock, held: Hold, nvme: &NvmeBinding) -> Result<Opened, Unopened> {
    let volume = attachable(nvme).map_err(Unopened::other)?;
    let (dir, owner) = held_dir(lock, held).map_err(Unopened::other)?;
    open_typed(dir, owner, &volume, reach(nvme))
}

#[cfg(test)]
fn open_in(dir: HeldDir, owner: u32, volume: &VolumeId, reach: Reach) -> Result<Opened, String> {
    open_typed(dir, owner, volume, reach).map_err(Unopened::text)
}

fn open_typed(
    dir: HeldDir,
    owner: u32,
    volume: &VolumeId,
    reach: Reach,
) -> Result<Opened, Unopened> {
    let store = LocalStore::over(dir, owner)
        .map_err(|error| Unopened::other(format!("soak store: {error}")))?;
    let (log, first) = seeded(&store)?;
    open_over(store, log, first, volume, reach)
}

fn seeded(store: &LocalStore) -> Result<(HeldLog, bool), Unopened> {
    let mut log = HeldLog::in_dir(&store.dir)
        .map_err(|error| Unopened::other(format!("soak watermark: {error}")))?;
    let shard = Shard::new(SHARD).expect("nonzero shard");
    // A first run seeds the watermark before the client opens over it, so a shard record with no watermark
    // always means a lost log, which the client refuses.
    let first = store
        .load(&store.path(&Key::Shard(shard)))
        .map_err(|error| Unopened::unread("soak store", &error))?
        .is_none();
    if first {
        match log.load() {
            Err(error) if error.kind() == io::ErrorKind::NotFound => log
                .record(&Watermark::default())
                .map_err(|error| Unopened::other(format!("soak watermark: {error}")))?,
            Ok(mark) if mark.shard_mark(shard).is_some() => {
                return Err(Unopened::Records(format!(
                    "soak store: shard {SHARD} is absent while the watermark holds its mark; {RESTORE}"
                )));
            }
            Ok(_) => {}
            Err(error) => return Err(Unopened::unread("soak watermark", &error)),
        }
    }
    Ok((log, first))
}

fn open_over<S: Store>(
    store: S,
    log: HeldLog,
    first: bool,
    volume: &VolumeId,
    reach: Reach,
) -> Result<Opened<S>, Unopened> {
    let shard = Shard::new(SHARD).expect("nonzero shard");
    let host = Host::new(HOST).expect("nonzero host");
    let mut client = Client::open(store, log).map_err(unopened)?;
    #[cfg(any(test, feature = "measure"))]
    if reach != Reach::Shared {
        client.admit_single_reach_creates();
    }
    let failed = |error: StoreError| Unopened::other(format!("soak store: {error:?}"));
    let read = if first {
        client
            .create_shard(ShardRecord {
                shard,
                generation: ShardGeneration::new(1).expect("generation 1"),
                active: *volume,
                owner: host,
                attempts: 0,
                spare: None,
                checkpoint: None,
                cut: 0,
                pages: NonZeroU16::MIN,
                page_cap: NonZeroU32::MIN,
                namespace: NAMESPACE,
                ancestry: Ancestry::default(),
                standby: None,
                reach,
                label: None,
                binding: None,
            })
            .map_err(failed)?
    } else {
        client
            .read::<ShardRecord>(Key::Shard(shard))
            .map_err(|error| match error {
                StoreError::Codec(codec) => Unopened::Records(format!(
                    "soak store: shard {SHARD} does not decode ({codec:?}); {FORMAT}"
                )),
                error => failed(error),
            })?
    };
    if read.value().active != *volume {
        return Err(Unopened::Records(format!(
            "soak store: shard {SHARD} names {:?}, not {}; {RESTORE}",
            read.value().active,
            volume.as_str()
        )));
    }
    if read.value().owner != host {
        return Err(Unopened::Records(format!(
            "soak store: shard {SHARD} names host {} as owner, not host {HOST}; {RESTORE}",
            read.value().owner.get()
        )));
    }
    let recorded = read.value().reach;
    if recorded != reach {
        let code = OpenReason::SingleReach(SingleReachCheck::Reach(recorded));
        return Err(Unopened::Records(format!(
            "soak store: shard {SHARD} states {recorded:?} reach over a device of {reach:?} reach, {code}; {FORMAT}"
        )));
    }
    let bumped = client.bump(&read).map_err(failed)?;
    let read = crate::host::recover::Enrollment::of(bumped.enrolled());
    let session = Session::activate(bumped)
        .map_err(|error| Unopened::other(format!("soak session: {error:?}")))?;
    Ok(Opened {
        session,
        client,
        read,
    })
}

#[cfg(test)]
fn volume_session(lock: &mut OwnerLock, volume: &str) -> Result<Session, String> {
    volume_open(lock, volume, Reach::Shared).map(|opened| opened.session)
}

#[cfg(any(test, feature = "measure"))]
pub(super) struct Shared(Option<std::sync::Arc<std::sync::Mutex<LocalStore>>>);

/// `SHARED` maps each directory's device and inode to a weak reference to its mutex-protected [`LocalStore`].
#[cfg(any(test, feature = "measure"))]
static SHARED: std::sync::Mutex<Vec<SharedEntry>> = std::sync::Mutex::new(Vec::new());

#[cfg(any(test, feature = "measure"))]
type SharedEntry = ((u64, u64), std::sync::Weak<std::sync::Mutex<LocalStore>>);

#[cfg(any(test, feature = "measure"))]
impl Shared {
    /// `over` reuses the live store for `dir` when the device and inode match, and otherwise builds one through
    /// [`LocalStore::over`].
    ///
    /// # Errors
    ///
    /// `over` propagates the metadata read's error and the errors of [`LocalStore::over`].
    fn over(dir: HeldDir, owner: u32) -> io::Result<Self> {
        let meta = dir.0.metadata()?;
        let place = (meta.dev(), meta.ino());
        let mut values = SHARED
            .lock()
            .unwrap_or_else(|poisoned| poisoned.into_inner());
        values.retain(|(_, value)| value.strong_count() > 0);
        let live = values.iter().find(|(at, _)| *at == place);
        if let Some(value) = live.and_then(|(_, value)| value.upgrade()) {
            return Ok(Self(Some(value)));
        }
        let value = std::sync::Arc::new(std::sync::Mutex::new(LocalStore::over(dir, owner)?));
        values.push((place, std::sync::Arc::downgrade(&value)));
        Ok(Self(Some(value)))
    }

    fn with<T>(&self, call: impl FnOnce(&mut LocalStore) -> T) -> T {
        let value = self.0.as_ref().expect("a reference until the drop");
        call(
            &mut value
                .lock()
                .unwrap_or_else(|poisoned| poisoned.into_inner()),
        )
    }
}

#[cfg(any(test, feature = "measure"))]
impl Drop for Shared {
    fn drop(&mut self) {
        // The last reference drops the `LocalStore`, which unlocks its directory. Holding `SHARED` across that
        // drop makes `Shared::over` wait for the unlock before it builds the next value for the directory.
        let values = SHARED
            .lock()
            .unwrap_or_else(|poisoned| poisoned.into_inner());
        drop(self.0.take());
        drop(values);
    }
}

#[cfg(any(test, feature = "measure"))]
impl Store for Shared {
    fn read(&mut self, key: &Key) -> Result<Option<Item>, Unavailable> {
        self.with(|store| store.read(key))
    }

    fn write(&mut self, key: &Key, write: &Write) -> Outcome {
        self.with(|store| store.write(key, write))
    }

    fn namespace(&self) -> Namespace {
        NAMESPACE
    }
}

/// The returned client shares its [`LocalStore`] with other [`Shared`] clients for the same directory in the
/// process.
#[cfg(test)]
pub(super) fn open_shared(
    lock: &mut OwnerLock,
    nvme: &NvmeBinding,
) -> Result<Opened<Shared>, String> {
    shared_opened(lock, nvme).map_err(Unopened::text)
}

#[cfg(any(test, feature = "measure"))]
fn shared_opened(lock: &OwnerLock, nvme: &NvmeBinding) -> Result<Opened<Shared>, Unopened> {
    let volume = attachable(nvme).map_err(Unopened::other)?;
    let (dir, owner) = store_dir(lock).map_err(Unopened::other)?;
    let store = Shared::over(dir, owner)
        .map_err(|error| Unopened::other(format!("soak store: {error}")))?;
    let (log, first) = store.with(|store| seeded(store))?;
    open_over(store, log, first, &volume, reach(nvme))
}

/// `gated_client` preserves the shard record's presence and contents. The client's lifetime is independent of
/// `lock`, so a lane thread can own the client while the caller retains the lock. `gated_client` seeds
/// `Watermark::default()` only when the shard record is absent and `log.load()` returns `NotFound`.
///
/// # Errors
///
/// `gated_client` propagates failures from `store_dir`, the shard lookup, the watermark's seeding and
/// `Client::open`. For an absent shard record, it also returns an error if `log.load()` fails with a kind other than
/// `NotFound` or the loaded watermark contains the shard's mark.
#[cfg(test)]
pub(crate) fn gated_client(
    lock: &OwnerLock,
) -> Result<
    (
        Client<impl Store + Send + use<>, impl WatermarkLog + Send + use<>>,
        (Shard, Host, Namespace),
    ),
    String,
> {
    let (dir, owner) = store_dir(lock)?;
    let store = Shared::over(dir, owner).map_err(|error| format!("soak store: {error}"))?;
    let (log, _) = store.with(|store| seeded(store)).map_err(Unopened::text)?;
    let shard = Shard::new(SHARD).expect("nonzero shard");
    let host = Host::new(HOST).expect("nonzero host");
    let (store, log) = (
        super::scripted::Scripted(store),
        super::scripted::Scripted(log),
    );
    let client = Client::open(store, log).map_err(|error| unopened(error).text())?;
    Ok((client, (shard, host, NAMESPACE)))
}

/// A fixture authority under the next session of the soak store in the locked state directory, so attaches of the
/// bound volume take increasing sessions across processes and across soak runs.
#[cfg(test)]
pub(crate) fn tenure_authority(lock: &mut OwnerLock) -> crate::storage::ServingAuthority {
    tenancy(lock, crate::storage::gate_fixture::own()).authority
}

#[cfg(any(test, feature = "measure"))]
pub(crate) type Records = crate::host::renewal::Renewal<'static>;

#[cfg(any(test, feature = "measure"))]
pub(crate) struct Tenancy {
    pub(crate) authority: crate::storage::ServingAuthority,
    pub(crate) records: Option<Records>,
}

#[cfg(any(test, feature = "measure"))]
const TENANCY_WINDOW_US: u64 = 10_000_000;
#[cfg(any(test, feature = "measure"))]
const TENANCY_PERIOD_US: u64 = 100_000;

#[cfg(any(test, feature = "measure"))]
pub(crate) struct RecordsRefused;

#[cfg(any(test, feature = "measure"))]
pub(crate) enum Draw {
    Drawn(Box<Tenancy>),
    Deferred {
        state: PathBuf,
        nvme: Box<NvmeBinding>,
        own: crate::failover::evidence::Pair,
    },
}

#[cfg(any(test, feature = "measure"))]
impl Draw {
    pub(crate) fn take(self, lock: &OwnerLock) -> Result<Tenancy, String> {
        let (opened, own) = match self {
            Self::Drawn(tenancy) => return Ok(*tenancy),
            Self::Deferred { state, nvme, own } => {
                if lock.state_dir() != state {
                    return Err(format!(
                        "soak store: a draw of {} taken under the lock of {}",
                        state.display(),
                        lock.state_dir().display()
                    ));
                }
                let mapped = lock
                    .mappings()
                    .map_err(|error| format!("mappings: {error:?}"))?;
                if mapped.nvme.as_ref() != Some(&*nvme) {
                    return Err("soak store: the mappings changed since the draw".to_owned());
                }
                (shared_opened(lock, &nvme).map_err(Unopened::text)?, own)
            }
        };
        let Opened {
            session,
            client,
            read,
        } = opened;
        let mut records = crate::host::renewal::Renewal::new(Box::leak(Box::new(client)));
        records.enroll(Some(read));
        let bounds =
            crate::failover::bounds::Bounds::new(2, 1, TENANCY_WINDOW_US, 10, TENANCY_PERIOD_US, 0)
                .expect("a window above the period and the deadline");
        let clock = Box::new(crate::storage::BootClock::default());
        let authority = super::bound::tenure(bounds, session, own, clock, Some(&records));
        Ok(Tenancy {
            authority,
            records: Some(records),
        })
    }
}

#[cfg(any(test, feature = "measure"))]
pub(crate) fn draw(lock: &mut OwnerLock, own: crate::failover::evidence::Pair) -> Draw {
    let nvme = lock
        .mappings()
        .unwrap()
        .nvme
        .expect("the mappings record a volume");
    let reach = reach(&nvme);
    if reach == Reach::Shared {
        let limits = crate::storage::ReservationLimits::new(2, 2, 10, 10).unwrap();
        let session = match shared_opened(lock, &nvme) {
            Ok(opened) => opened.session,
            Err(Unopened::Records(text)) => {
                use std::io::Write as _;
                // `RecordsRefused` remains the panic payload even if the stderr write fails.
                let _ = writeln!(io::stderr().lock(), "{text}");
                std::panic::panic_any(RecordsRefused)
            }
            Err(Unopened::Other(text)) => panic!("{text}"),
        };
        let authority = crate::storage::ServingAuthority::fixture_limits_under(limits, session);
        return Draw::Drawn(Box::new(Tenancy {
            authority,
            records: None,
        }));
    }
    Draw::Deferred {
        state: lock.state_dir().to_owned(),
        nvme: Box::new(nvme),
        own,
    }
}

#[cfg(test)]
pub(crate) fn tenancy(lock: &mut OwnerLock, own: crate::failover::evidence::Pair) -> Tenancy {
    draw(lock, own).take(lock).unwrap()
}

/// The fixture authority of [`tenure_authority`] whose machine serves the pair of the state directory's local
/// record, the pair a production attach registers and holds on the device.
#[cfg(test)]
pub(crate) fn recorded_tenure_authority(
    lock: &mut OwnerLock,
    host: &crate::bind::Host,
) -> crate::storage::ServingAuthority {
    let pair = lock
        .prepare_authority(host, &crate::bind::Imds::connect(60).unwrap())
        .unwrap()
        .pair();
    crate::storage::ServingAuthority::fixture_pair_under(
        crate::storage::ReservationLimits::new(2, 2, 10, 10).unwrap(),
        tenure_session(lock),
        pair,
    )
}

#[cfg(test)]
fn tenure_session(lock: &mut OwnerLock) -> Session {
    let nvme = lock
        .mappings()
        .unwrap()
        .nvme
        .expect("the mappings record a volume");
    open_shared(lock, &nvme).unwrap().session
}

#[cfg(test)]
#[path = "store_tests.rs"]
pub(super) mod tests;
