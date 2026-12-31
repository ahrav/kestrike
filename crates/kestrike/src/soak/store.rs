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
//! which a later sync skips. When a key is outside `settled` and outside `entered`, [`LocalStore::read_settled`]
//! replaces the record's file with a synced copy. When a key is in `entered` but outside `settled`, `read_settled`
//! writes the current slot over itself and syncs the file's data. A key leaves `settled` when a read of the key
//! returns `Ok(None)` or an error, or a write to that key returns `NotCommitted` or `Unknown`.
//! A committed write's data sync establishes the slot's durability, so the next read
//! can use the slot without a write-back. The write-back carries the bytes the read returned and relies, as the
//! watermark log does, on the device writing a sector atomically: a crash during the write-back leaves each sector
//! of the slot with the bytes the device held or the bytes the read returned. On a device that can leave a sector of
//! an interrupted write with other bytes, a crash during the write-back can leave the record's current slot failing
//! its digest. The file then loads the other slot, whose version lies below a watermark that marks the current
//! slot's version, and every later open refuses the record as a regression.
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
//! If a create's directory sync fails, the new entry's crash durability remains uncertain, so the create unlinks
//! the record name it published.
//!
//! The store stays with the volume for the volume's whole life. The first run over a state directory with no
//! shard record and no watermark creates shard 1 at `g = 1`, `E = 0`, and so does a run that finds an absent shard
//! record beside a watermark holding no mark for it, the state a first run leaves when it stops before its shard
//! create. A shard record without its watermark, or a watermark that holds a mark for the absent shard record,
//! refuses. So does a store with no shard record and no watermark whose watermark's displaced name holds an
//! entry that is not a log with no mark: a first run seeds no watermark beside it (`seedable`).
//! Every record and the watermark must be a file of this user with mode 0600 and no other bit: a bit
//! of the group or of others refuses the file, and so does a set-user-ID, a set-group-ID or a sticky bit. A
//! volume whose roots hold a session at or above the store's next one refuses its bootstrap `StaleSession`.
//!
//! Before each cycle, the operator wipes the volume's entire metadata prefix.
//!
//! HELD-DIRECTORY: [`Hold::take`] retains the store directory descriptor when the open succeeds, as a
//! [`HeldDir`]. The store client and its watermark log name every record, staging file and the watermark through
//! one [`HeldDir`], so each open, create, rename and directory sync reaches the directory the check admitted. The
//! record and staging names resolve relative to the held directory descriptor. After
//! the directory is renamed, or another directory takes its name, the client keeps reading and writing the directory
//! its [`HeldDir`] refers to.
//!
//! RECORD-MOUNT: every record file that [`LocalStore::open`] returns stands on the mount of the store's
//! [`HeldDir`]. The open reads the mount ID of the opened file and of the held directory by `statx` on each open
//! descriptor and requires the two IDs to match. A file mounted at a record's name stands on another mount than
//! the directory, so the open refuses it with `InvalidData` ahead of every slot write and sync. The open also
//! returns `InvalidData` when a `statx` answer omits the mount ID. A store directory that is a mount point, or
//! that the held descriptor reached through a bind mount, has its record files opened on that descriptor's mount.
//! `HeldDirectory::regular_placed` enforces RECORD-MOUNT for record files and the watermark that [`FileLog`] opens.
//!
//! The owner lock's exclusion and the sessions' uniqueness hold for a store directory that stays under its name in
//! the locked state directory from the first open through the last use of a client. A later run finds the store by
//! that name, so it reads no session or label that a client wrote to a directory renamed away from it, and a
//! directory moved under another state directory is reached under that directory's lock as well. A volume whose
//! roots hold a session at or above the next run's refuses that run's bootstrap `StaleSession`.
//!
//! `Mappings::kept_in` stages each store record in an `O_TMPFILE` file of the held directory and links it via
//! `/proc/thread-self/fd`. The store directory's file system must support `O_TMPFILE`, and `/proc/thread-self/fd`
//! must be accessible.

use std::collections::{BTreeMap, BTreeSet};
use std::ffi::{OsStr, OsString};
use std::fs::{File, Metadata, TryLockError};
use std::io;
use std::num::{NonZeroU16, NonZeroU32};
use std::os::fd::{AsFd, AsRawFd};
use std::os::unix::fs::{FileExt, MetadataExt};
use std::path::{Path, PathBuf};
use std::sync::Arc;

use sha2::{Digest, Sha256};

use crate::bind::record_step::{RecordStep, step};
#[cfg(any(test, kestrike_lab))]
use crate::bind::{AUTHORITY_NAME, REFUSAL_PREFIX, UNCONFIRMED_PREFIX, staged_record};
use crate::bind::{
    DISPLACED_SUFFIX, DisplacedTaken, Family, KEPT_ACT, KeptStaging, Mappings, Misplaced,
    NvmeBinding, OwnerLock, Place, STAGING_SUFFIX, Unconfirmed, Unlooked, Unsynced,
    canonical_number, sweep_at,
};
#[cfg(any(test, kestrike_lab))]
use crate::failover::attachments::InstanceId;
#[cfg(any(test, kestrike_lab))]
use crate::failover::reconcile::{ReconcileError, Reconciler, first_volume};
use crate::failover::records::{Ancestry, Host, Namespace, Reach, ShardRecord, VolumeId};
#[cfg(any(test, kestrike_lab))]
use crate::failover::records::{ERA, Layout, VolumeRecord};
use crate::failover::single_reach::SingleReachCheck;
#[cfg(any(test, kestrike_lab))]
use crate::host::plan::INTERVALS;
use crate::net::ownership::{Shard, ShardGeneration};
use crate::storage::device::{Exclusion, Unattached, exclusion, unattached};
#[cfg(any(test, kestrike_lab))]
use crate::storage::page_coverage::page_len;
#[cfg(any(test, feature = "measure", kestrike_lab))]
use crate::storage::store::Admitted;
#[cfg(any(test, kestrike_lab))]
use crate::storage::store::{Ask, CallTimes, Pace, ReadFailure};
use crate::storage::store::{
    Client, FileLog, ITEM_LIMIT, Instance, Item, Key, Linked, LogReading, Outcome, Read, Refusal,
    Regression, Store, StoreError, Unavailable, Version, Watermark, WatermarkLog, Write, private,
    unshared,
};
use crate::storage::{FormatId, OpenReason, Session, StoreLabel};

/// The soak store's directory under the state directory.
pub const STORE_DIR: &str = "soak-store";

/// The operator step for a store refusal that every later run repeats.
pub(super) const RESTORE: &str = "restore the soak store that last attached this volume, or bind a replacement volume into a new state directory";

/// A link-count refusal during reload means the watermark file decoded successfully.
const UNLINK: &str = "the file decodes, so keep it: remove its other names, which `find -samefile` lists on its mount, and run again";

/// `UNLINK_RECORD` gives the operator step when [`LocalStore::open`] rejects a record file with more than one hard
/// link.
const UNLINK_RECORD: &str =
    "remove its other names, which `find -samefile` lists on its mount, and run again";

const PRIVATE_WATERMARK: &str = "where the file is this store's own watermark, give it this user and mode 0600 (`chown` and `chmod 600`) and run again; otherwise restore the soak store that last attached this volume, or bind a replacement volume into a new state directory";

/// For [`UnreadFormat`], running the writer binary preserves the log's marks.
const WRITER: &str = "run the binary that wrote it; the log stands as it was written";

/// The step behind the record writer's refusal over an entry at the watermark's displaced name. The writer's
/// text tells the move of that entry and the condition of the move, and names no place for the entry. In a
/// soak store the step is the one a reset's refusal over such an entry gives, less the reset's own run: under
/// the writer's condition, a rename to an unused name on the store's file system, outside the store
/// directory, whose every entry a lab build's reset removes, and in a place that reset does not empty, and a
/// sync of both directories, so the move is on the device ahead of the next open. An open that refuses over
/// the entry runs no reset, and the step tells none.
const MOVED_OUT: &str = "under the condition above and no other, rename that entry to an unused name on the store's file system, outside the store directory and in a place that a lab build's reset does not empty, and sync the store directory and the directory of the new name";

pub(super) const PRIVATE_STORE: &str = "where the directory is this volume's soak store, give it this user and mode 0700 (`chown` and `chmod 700`) and run again; a symbolic link or another file at that name is no store: restore the soak store that last attached this volume, or bind a replacement volume into a new state directory";

const PRIVATE_RECORD: &str = "where the file is this store's own record, give it this user and mode 0600 (`chown` and `chmod 600`) and run again; otherwise restore the soak store that last attached this volume, or bind a replacement volume into a new state directory";

const UNPLACED: &str = "keep each file at that name and beneath a mount on it as it stands, restore nothing and start no further run: escalate with this line, the kernel release (`uname -r`) and what `findmnt` prints for that name";

const UNREAD_RECORD: &str = "a record file whose slots hold no whole record, as a record cut short or zeroed is, does not come back by a further run: restore the soak store that last attached this volume, or bind a replacement volume into a new state directory";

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

const RECORD_LIMIT: u64 = SECOND + (SLOT_HEAD + ITEM_LIMIT) as u64;

/// A staged record is a create: one slot at offset 0 holding [`Version::FIRST`], the file ending where that slot
/// ends. The sweep keeps a file with a second slot or a later version, since either falls outside that format. The
/// staged file's name supplies the key for [`names_key`].
const KEYED_RECORD: Family<'static> = Family {
    names: &|name| key_of(name).is_some(),
    bound: (SLOT_HEAD + ITEM_LIMIT) as u64,
    whole: &|stem, file| {
        let Some(key) = key_of(stem) else {
            return Ok(false);
        };
        let length = file.metadata()?.len();
        Ok(read_slot(file, 0)?.is_some_and(|item| {
            item.version == Version::FIRST
                && length == (SLOT_HEAD + item.value.len()) as u64
                && names_key(&key, &item.value)
        }))
    },
};

const STORE_RECORDS: [Family<'static>; 2] = [KEYED_RECORD, LABEL_RECORD];

pub(crate) fn shard_record() -> String {
    name_of(&Key::Shard(Shard::new(SHARD).expect("nonzero shard")))
}

pub(crate) fn store_record(name: &[u8]) -> bool {
    STORE_RECORDS.iter().any(|family| (family.names)(name)) || name == b"watermark"
}

/// For `Key::Page(..)`, `names_key` validates only that `value` decodes as a `CoveragePage`.
fn names_key(key: &Key, value: &[u8]) -> bool {
    use crate::failover::records::{CoveragePage, VolumeRecord};
    use crate::storage::store::Tracked;
    fn named<R: Tracked>(key: &Key, value: &[u8]) -> bool {
        R::decode(value).is_ok_and(|record| record.names(key))
    }
    match key {
        Key::Shard(_) => named::<ShardRecord>(key, value),
        Key::Page(..) => named::<CoveragePage>(key, value),
        Key::Volume(_) => named::<VolumeRecord>(key, value),
        Key::Standbys(_) => named::<crate::failover::standbys::Census>(key, value),
        Key::Replacement(_) => named::<crate::failover::loss::Receipt>(key, value),
    }
}

fn name_of(key: &Key) -> String {
    match key {
        Key::Shard(shard) => format!("shard-{}", shard.get()),
        Key::Volume(volume) => format!("volume-{}", volume.as_str()),
        Key::Page(shard, page) => format!("page-{}-{page}", shard.get()),
        Key::Standbys(zone) => format!("standbys-{}", zone.0),
        Key::Replacement(shard) => format!("replacement-{}", shard.get()),
    }
}

fn record_name(key: &Key) -> OsString {
    name_of(key).into()
}

fn key_of(name: &[u8]) -> Option<Key> {
    let rest = |prefix: &str| name.strip_prefix(prefix.as_bytes());
    let shard = |digits: &[u8]| Shard::new(canonical_number(digits)?);
    if let Some(digits) = rest("shard-") {
        return shard(digits).map(Key::Shard);
    }
    if let Some(digits) = rest("replacement-") {
        return shard(digits).map(Key::Replacement);
    }
    if let Some(digits) = rest("standbys-") {
        return canonical_number(digits)
            .map(|zone| Key::Standbys(crate::failover::standbys::Zone(zone)));
    }
    if let Some(id) = rest("volume-") {
        return VolumeId::new(std::str::from_utf8(id).ok()?).map(Key::Volume);
    }
    let page = rest("page-")?;
    let at = page.iter().position(|&byte| byte == b'-')?;
    Some(Key::Page(
        shard(&page[..at])?,
        canonical_number(&page[at + 1..])?,
    ))
}

/// A directory held open by a path descriptor, which every clone shares. Descriptor-relative lookups stay in the
/// opened directory even if its original pathname later names another directory.
#[derive(Clone)]
pub(super) struct HeldDir(Arc<File>);

impl HeldDir {
    /// Opens the directory at `path` as the device lock opens its directory: a path descriptor of a directory,
    /// with a symbolic link or a non-directory as the final component failing `ELOOP` or `ENOTDIR`.
    fn open(path: &Path) -> io::Result<Self> {
        Self::reached(crate::bind::open_directory(path)?)
    }

    /// `parent`'s descriptor keeps lookup of `name` anchored to the held directory even when a mount covers the
    /// parent's path.
    fn within(parent: &crate::bind::HeldDirectory, name: &str) -> io::Result<Self> {
        let flags = libc::O_PATH | libc::O_DIRECTORY | libc::O_NOFOLLOW;
        Self::reached(parent.entry(OsStr::new(name), flags, 0)?)
    }

    fn reached(dir: File) -> io::Result<Self> {
        let held = Self(Arc::new(dir));
        crate::bind::reaches_held(&held.itself(), held.0.as_fd())?;
        Ok(held)
    }

    /// The path of this directory through the calling thread's descriptor table. The path names the directory
    /// while the descriptor in the path remains open on that directory.
    fn itself(&self) -> PathBuf {
        PathBuf::from(format!("/proc/thread-self/fd/{}", self.0.as_raw_fd()))
    }

    fn shown(&self) -> PathBuf {
        std::fs::read_link(self.itself()).unwrap_or_else(|_| self.itself())
    }

    fn held(&self) -> io::Result<crate::bind::HeldDirectory> {
        crate::bind::HeldDirectory::duplicate(self.0.as_fd())
    }

    /// The path of the entry `name` of this directory through the calling thread's descriptor table. It names
    /// this directory while a clone of this value lives.
    ///
    /// # Panics
    ///
    /// When `name` is not one plain path component: empty, `.` or `..`, or holding `/` or a NUL byte. Every caller
    /// passes a constant or a name built from a typed key, so such a name is a defect of this module.
    #[cfg(test)]
    fn at(&self, name: impl AsRef<OsStr>) -> PathBuf {
        use std::os::unix::ffi::OsStrExt;
        let name = name.as_ref();
        let bytes = name.as_bytes();
        let plain =
            !matches!(bytes, b"" | b"." | b"..") && !bytes.contains(&b'/') && !bytes.contains(&0);
        assert!(plain, "{name:?} is not one path component");
        self.itself().join(name)
    }

    /// The names of this directory's entries.
    #[cfg(any(test, kestrike_lab))]
    fn names(&self) -> io::Result<Vec<OsString>> {
        self.held()?.names()
    }
}

/// What one open of [`STORE_DIR`] through the locked state directory found: the directory, held; `None` where the
/// name held no entry; or the open's error.
pub(super) struct Hold(io::Result<Option<HeldDir>>);

impl Hold {
    pub(super) fn take(lock: &OwnerLock) -> Self {
        Self(match HeldDir::within(lock.directory(), STORE_DIR) {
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
        self.read(|dir| dir.0.metadata())
    }

    /// # Errors
    ///
    /// `place` reconstructs a stored open error from its OS code when available and from its `ErrorKind` otherwise.
    /// For a held directory, `place` propagates errors from [`Place::of`].
    pub(super) fn place(&self) -> io::Result<Option<Place>> {
        self.read(|dir| Place::of(&dir.0))
    }

    fn read<T>(&self, read: impl FnOnce(&HeldDir) -> io::Result<T>) -> io::Result<Option<T>> {
        match &self.0 {
            Ok(Some(dir)) => read(dir).map(Some),
            Ok(None) => Ok(None),
            Err(error) => Err(match error.raw_os_error() {
                Some(code) => io::Error::from_raw_os_error(code),
                None => error.kind().into(),
            }),
        }
    }
}

/// `Locked` pairs a soak run's owner lock with the result of one open of [`STORE_DIR`] under that lock. The pair
/// keeps the opened directory alive or records that [`STORE_DIR`] was absent at open time.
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

/// `Failed` preserves the file path and I/O error for inclusion in [`StoreError`] diagnostics.
#[derive(Clone, Default)]
struct Failed(Arc<std::sync::Mutex<Option<String>>>);

impl Failed {
    fn held(&self) -> std::sync::MutexGuard<'_, Option<String>> {
        self.0
            .lock()
            .unwrap_or_else(|poisoned| poisoned.into_inner())
    }

    fn note(&self, dir: &HeldDir, name: impl AsRef<Path>, error: &io::Error) {
        let file = dir.shown().join(name);
        *self.held() = Some(format!("{}: {}", file.display(), worded(error)));
    }

    fn worded(&self, error: StoreError) -> String {
        match self.held().as_ref() {
            Some(cause) => format!("soak store: {error:?}: {cause}"),
            None => format!("soak store: {error:?}"),
        }
    }
}

/// Records in the held directory `dir`, one file per key named by the key. Each file belongs to the user `owner`, has
/// mode 0600 and exactly one hard link, stands on the mount of `dir` (RECORD-MOUNT), and holds two slots, at offset zero and at [`SECOND`]. A slot the file ends before or inside, or one whose
/// version is zero, whose length passes [`ITEM_LIMIT`] or whose digest fails, holds no item; the record is the item
/// of the highest version among the slots that hold one, and a file whose slots hold no item fails to load with
/// `InvalidData`.
pub(super) struct LocalStore {
    dir: HeldDir,
    /// `dir` and `held` refer to the same opened directory.
    held: crate::bind::HeldDirectory,
    owner: u32,
    /// The identity of `dir`, which [`Store::instance`] reports.
    instance: Instance,
    /// SETTLED-READ: each key whose current slot this store put on the device, by a completed write-back or by its
    /// own committed write, while every later read of the key returned a record and every later write committed.
    settled: BTreeMap<Key, (u64, Version)>,
    /// `unnamed` tracks keys whose create returned `Outcome::Unknown` and whose directory entry still needs a sync.
    unnamed: BTreeSet<Key>,
    /// A directory sync failure in [`LocalStore::named`] or [`LocalStore::created`] moves the key to `unsynced`.
    /// [`LocalStore::read_settled`] then returns an error for the key and `write` returns `Refusal::Unsent`.
    unsynced: BTreeSet<Key>,
    /// `entered` holds each key whose directory entry this store value wrote, in a create or in [`LocalStore::renewed`].
    entered: BTreeSet<Key>,
    failed: Failed,
    /// DIRECTORY-LOCK: `_locked` holds the store directory lock for the lifetime of `LocalStore`.
    _locked: DirectoryLock,
}

impl LocalStore {
    /// # Errors
    ///
    /// The error of the read of the directory's metadata, and [`DirectoryLock::of`]'s.
    fn over(dir: HeldDir, owner: u32) -> io::Result<Self> {
        let own = dir.0.metadata()?;
        let held = dir.held()?;
        let locked = DirectoryLock::of(&dir, &held)?;
        Ok(Self {
            dir,
            held,
            owner,
            instance: Instance::directory(own.dev(), own.ino()),
            settled: BTreeMap::new(),
            unnamed: BTreeSet::new(),
            unsynced: BTreeSet::new(),
            entered: BTreeSet::new(),
            failed: Failed::default(),
            _locked: locked,
        })
    }

    fn unsent(&self, key: &Key, error: &io::Error) -> Outcome {
        self.failed.note(&self.dir, record_name(key), error);
        Outcome::NotCommitted(Refusal::Unsent)
    }

    #[cfg(test)]
    fn path(&self, key: &Key) -> PathBuf {
        self.dir.at(name_of(key))
    }

    /// DIRECTORY-LOCK: `swept` sweeps the records' staging files while this value holds the directory lock.
    fn swept(&self) -> Vec<KeptStaging> {
        sweep_at(self.dir.0.as_fd(), &STORE_RECORDS)
    }

    /// The record file at `path`, open for reading and, with `write`, for writing, or `None` when no file is there.
    /// `open` returns `ELOOP` when the final component of `path` is a symbolic link.
    ///
    /// # Errors
    ///
    /// `Ok(None)` distinguishes a missing record from a record that fails admission. `open` propagates
    /// `InvalidData` carrying [`Misplaced`] (RECORD-MOUNT) and the errors of [`LocalStore::admits`].
    fn open(&self, name: &OsStr, write: bool) -> io::Result<Option<File>> {
        Self::open_in(&self.held, self.owner, name, write)
    }

    fn open_in(
        held: &crate::bind::HeldDirectory,
        owner: u32,
        name: &OsStr,
        write: bool,
    ) -> io::Result<Option<File>> {
        let file = match held.regular_placed(name, write) {
            Ok(file) => file,
            Err(error) if error.kind() == io::ErrorKind::NotFound => return Ok(None),
            Err(error)
                if error.kind() == io::ErrorKind::InvalidData
                    && Misplaced::of(&error).is_none() =>
            {
                return Err(unfit(name, UnfitRecord::Shared));
            }
            Err(error) => return Err(error),
        };
        #[cfg(test)]
        if let (true, Some(errno)) = (write, UNWRITABLE.get()) {
            return Err(io::Error::from_raw_os_error(errno));
        }
        Self::admitted(owner, name, &file)?;
        Ok(Some(file))
    }

    /// # Errors
    ///
    /// `admits` propagates metadata errors and returns `InvalidData` when a file violates the record requirements:
    /// regular file, UID `owner`, mode 0600 and no other bit, one hard link, and length at most
    /// `SECOND + (SLOT_HEAD + ITEM_LIMIT)` bytes. The owner and the mode are held to the watermark log's rule
    /// ([`private`]), which reads the mode under `0o7777`: a bit of the group or of others refuses the file, and
    /// so does a set-user-ID, a set-group-ID or a sticky bit. For more than one hard link the error carries
    /// [`UnfitRecord::Linked`].
    fn admits(&self, name: &OsStr, file: &File) -> io::Result<()> {
        Self::admitted(self.owner, name, file)
    }

    fn admitted(owner: u32, name: &OsStr, file: &File) -> io::Result<()> {
        let meta = file.metadata()?;
        if !private(&meta, owner) {
            return Err(unfit(name, UnfitRecord::Shared));
        }
        if meta.len() > RECORD_LIMIT {
            return Err(unfit(name, |name| UnfitRecord::Long(name, meta.len())));
        }
        match meta.nlink() {
            1 => Ok(()),
            0 => Err(unfit(name, UnfitRecord::Removed)),
            _ => Err(unfit(name, UnfitRecord::Linked)),
        }
    }

    /// The record at `path`, or `None` when no file is there.
    fn load(&self, key: &Key) -> io::Result<Option<Item>> {
        self.open(&record_name(key), false)?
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
    /// `read_settled` propagates `InvalidData` when [`LocalStore::renewed`] reads a record whose `(at, item)` pair
    /// differs from the expected pair.
    fn read_settled(&mut self, key: &Key) -> io::Result<Option<Item>> {
        let kept = self.settled.remove(key);
        if self.unsynced.contains(key) {
            return Err(io::Error::other("a directory sync of the record failed"));
        }
        let name = record_name(key);
        let Some(file) = self.open(&name, true)? else {
            return Ok(None);
        };
        let (at, item) = current(&file)?;
        if kept != Some((at, item.version)) {
            if !self.unshared(&name, &file)? {
                return Err(io::ErrorKind::InvalidData.into());
            }
            #[cfg(not(test))]
            let back = true;
            #[cfg(test)]
            let back = !tests::failed_sync::planted();
            if back && !self.entered.contains(key) {
                self.renewed(key, &file, at, &item)?;
            } else {
                if back {
                    write_slot(&file, &slot(at, &item), at)?;
                }
                sync_slots(&file)?;
                self.named(key)?;
            }
        }
        self.settled.insert(*key, (at, item.version));
        #[cfg(test)]
        let item = tests::failed_sync::returned(item);
        Ok(Some(item))
    }

    /// A sync of an unchanged directory entry can succeed after a failed writeback while the entry is still off the
    /// device.
    ///
    /// `renewed` publishes bytes from a single read of `file` only if their selected record matches `item` at `at`,
    /// and returns `InvalidData` otherwise.
    fn renewed(&mut self, key: &Key, file: &File, at: u64, item: &Item) -> io::Result<File> {
        let name = record_name(key);
        let bytes = Mappings::read_opened(file, RECORD_LIMIT, |_| true)?;
        let (read_at, read) = record_in(&bytes[..])?;
        if (read_at, &read) != (at, item) {
            return Err(io::ErrorKind::InvalidData.into());
        }
        self.cleared(&name, item);
        let renewed = Mappings::renewed_in(&self.held, (&name, STAGING_SUFFIX), &bytes, file);
        if renewed.as_ref().is_err_and(unconfirmed) {
            self.unsynced.insert(*key);
            self.unsynced.append(&mut self.unnamed);
        }
        let renewed = renewed?;
        self.unnamed.clear();
        self.admits(&name, &renewed)?;
        self.entered.insert(*key);
        Ok(renewed)
    }

    /// A renewal that stops between its exchange and its unlink leaves the replaced file at the staging name, where
    /// it blocks the next renewal. `cleared` removes a staging entry only as a second copy of `item`, the item that
    /// the record's own file holds.
    fn cleared(&self, name: &OsStr, item: &Item) {
        let mut staging = name.to_owned();
        staging.push(STAGING_SUFFIX);
        let same = (self.held.regular_placed(&staging, false)).and_then(|file| {
            self.admits(&staging, &file)?;
            Ok(current(&file)?.1 == *item)
        });
        if same.is_ok_and(|same| same) {
            let _ = step(RecordStep::Unlink, || self.held.unlink(&staging));
        }
    }

    fn unshared(&self, name: &OsStr, file: &File) -> io::Result<bool> {
        #[cfg(test)]
        if let Some(errno) = UNREAD.take() {
            return Err(io::Error::from_raw_os_error(errno));
        }
        match unshared(&self.held, name, file) {
            Ok(()) => Ok(true),
            Err(error) if error.kind() == io::ErrorKind::NotFound || Linked::of(&error) => {
                Ok(false)
            }
            Err(error) => Err(error),
        }
    }

    /// For a key in `unnamed`, `named` syncs the store directory. A successful directory sync covers every entry,
    /// so `named` clears `unnamed`.
    ///
    /// # Errors
    ///
    /// If opening the directory fails, `named` returns the error and leaves `unnamed` unchanged. If the sync fails,
    /// `named` returns the error and moves every key in `unnamed` to `unsynced`.
    fn named(&mut self, key: &Key) -> io::Result<()> {
        if !self.unnamed.contains(key) {
            return Ok(());
        }
        let readable = step(RecordStep::DirectoryOpen, || self.held.readable())?;
        if let Err(error) = Mappings::synced(Ok(readable)) {
            self.unsynced.append(&mut self.unnamed);
            return Err(error);
        }
        self.unnamed.clear();
        Ok(())
    }

    fn withdrawn(&self, name: &OsStr, written: &[u8], published: &File) {
        let own = (self.held.regular_placed(name, false)).and_then(|file| {
            let (named, own) = (file.metadata()?, published.metadata()?);
            let same = (named.dev(), named.ino()) == (own.dev(), own.ino());
            let held = Mappings::read_opened(&file, written.len() as u64, |_| true)?;
            Ok(same && held == written)
        });
        if own.is_ok_and(|own| own) {
            let _ = step(RecordStep::Unlink, || self.held.unlink(name));
        }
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
    fn created(&mut self, key: &Key, value: &[u8]) -> io::Result<(u64, Version)> {
        let item = Item {
            version: Version::FIRST,
            value: value.to_vec(),
        };
        let (name, bytes) = (record_name(key), slot(0, &item));
        let vacant = |looked: io::Error| looked.kind() == io::ErrorKind::NotFound;
        let file = match Mappings::create_kept_in(&self.held, &name, &bytes) {
            Ok(file) => file,
            Err((error, _)) if crate::bind::Taken::of(&error) => return Err(error),
            Err((error, None)) if self.held.link_metadata(&name).is_err_and(vacant) => {
                return Err(self.refused_create(error));
            }
            Err((error, published)) => {
                self.entered.insert(*key);
                if let (true, Some(published)) = (Unsynced::ran(&error), &published) {
                    self.withdrawn(&name, &bytes, published);
                }
                if unconfirmed(&error) {
                    self.unsynced.insert(*key);
                    self.unsynced.append(&mut self.unnamed);
                } else {
                    self.unnamed.insert(*key);
                }
                return Err(self.refused_create(error));
            }
        };
        self.unnamed.clear();
        self.entered.insert(*key);
        self.admits(&name, &file)?;
        Ok((0, item.version))
    }

    fn refused_create(&self, error: io::Error) -> io::Error {
        let error = unrenamed(&self.dir, error);
        if error.get_ref().is_some_and(|cause| cause.is::<Unrenamed>()) {
            super::bound::complain(format_args!("kestrike-soak: soak store: {error}"));
        }
        error
    }
}

fn unconfirmed(error: &io::Error) -> bool {
    let installed = Unconfirmed::of(error) == Some(Unconfirmed::Installed);
    Unsynced::ran(error) || Unlooked::ran(error) || installed
}

#[derive(Debug)]
struct Unrenamed(PathBuf, io::Error);

impl std::fmt::Display for Unrenamed {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        write!(
            f,
            "the store directory {} refuses a rename that keeps a standing entry (renameat2 with RENAME_NOREPLACE: {}), and the store creates a record by that rename alone: keep the state directory on a file system that takes it",
            self.0.display(),
            self.1
        )
    }
}

impl std::error::Error for Unrenamed {}

/// When a create's rename in `dir` fails with `EINVAL`, `unrenamed` returns an error whose text names `dir`.
fn unrenamed(dir: &HeldDir, error: io::Error) -> io::Error {
    match error.raw_os_error() {
        Some(libc::EINVAL) => io::Error::new(error.kind(), Unrenamed(dir.shown(), error)),
        _ => error,
    }
}

fn unfit(name: &OsStr, cause: impl FnOnce(String) -> UnfitRecord) -> io::Error {
    let name = name.to_string_lossy();
    io::Error::new(io::ErrorKind::InvalidData, cause(name.into_owned()))
}

#[derive(Debug)]
enum UnfitRecord {
    Shared(String),
    Linked(String),
    Long(String, u64),
    Removed(String),
}

impl UnfitRecord {
    fn of(error: &io::Error) -> Option<&Self> {
        error.get_ref()?.downcast_ref()
    }

    fn link_count(error: &io::Error) -> bool {
        matches!(Self::of(error), Some(Self::Linked(_) | Self::Removed(_)))
    }
}

impl std::fmt::Display for UnfitRecord {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        match self {
            Self::Shared(name) => write!(
                f,
                "the record file {name} is not a regular file of this user with mode 0600"
            ),
            Self::Linked(name) => write!(f, "the record file {name} has more than one hard link"),
            Self::Long(name, length) => write!(
                f,
                "the record file {name} holds {length} bytes, more than the {RECORD_LIMIT} of a record file"
            ),
            Self::Removed(name) => write!(f, "the record file {name} was removed behind its open"),
        }
    }
}

impl std::error::Error for UnfitRecord {}

/// DIRECTORY-LOCK: `flock` associates the exclusive lock with the store directory's open file description.
pub(crate) struct DirectoryLock(File);

impl DirectoryLock {
    /// # Errors
    ///
    /// `of` has the error conditions of [`Self::through`]. On lock contention, [`Taken`] contains
    /// [`HeldDir::shown`] of `dir`.
    fn of(dir: &HeldDir, held: &crate::bind::HeldDirectory) -> io::Result<Self> {
        Self::through(held, || dir.shown())
    }

    /// DIRECTORY-LOCK: `held` takes the lock through `store`'s descriptor of the store directory.
    ///
    /// # Errors
    ///
    /// `held` has the error conditions of [`Self::through`]. On lock contention, [`Taken`] contains the link
    /// target of `store.anchored()` if `read_link` succeeds, or the anchored path if it fails.
    pub(crate) fn held(store: &crate::bind::HeldDirectory) -> io::Result<Self> {
        Self::through(store, || {
            let held = store.anchored();
            std::fs::read_link(&held).unwrap_or(held)
        })
    }

    /// # Errors
    ///
    /// `through` propagates errors from [`crate::bind::HeldDirectory::readable`] and `try_lock`. When `try_lock`
    /// returns `WouldBlock`, `through` returns `WouldBlock` carrying [`Taken`] with the path `shown` returns.
    fn through(
        held: &crate::bind::HeldDirectory,
        shown: impl FnOnce() -> PathBuf,
    ) -> io::Result<Self> {
        let file = held.readable()?;
        match file.try_lock() {
            Ok(()) => Ok(Self(file)),
            Err(TryLockError::WouldBlock) => {
                Err(io::Error::new(io::ErrorKind::WouldBlock, Taken(shown())))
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

#[cfg(test)]
thread_local! {
    /// The next call of [`LocalStore::unshared`] on this thread takes the errno and returns it as its error.
    static UNREAD: std::cell::Cell<Option<i32>> = const { std::cell::Cell::new(None) };
    /// While this is set, each open of a standing record file for reading and writing fails with the errno
    /// on this thread, as an open of a file that reads and unlinks and takes no open for writing does.
    static UNWRITABLE: std::cell::Cell<Option<i32>> = const { std::cell::Cell::new(None) };
}

/// The offset of the slot of `file` that holds the record, and its item. Syncing the file's data before reading its
/// slots sends a slot written by a process that exited before its own sync returned to the device before an
/// exact-version write overwrites the other slot. The sync sends dirty pages. A slot whose own data sync failed can
/// read here from clean pages, and [`LocalStore::read_settled`] puts such a slot on the device before a read returns
/// the slot's item.
fn current(file: &File) -> io::Result<(u64, Item)> {
    sync_slots(file)?;
    record_in(file)
}

fn record_in(bytes: &(impl SlotBytes + ?Sized)) -> io::Result<(u64, Item)> {
    let mut held: Option<(u64, Item)> = None;
    for at in [0, SECOND] {
        if let Some(item) = read_slot(bytes, at)?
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
    #[cfg(test)]
    if tests::failed_sync::unsynced() {
        return Ok(());
    }
    file.sync_data()?;
    #[cfg(test)]
    slot_synced(file);
    Ok(())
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

#[cfg(test)]
type SyncedHook = Box<dyn FnMut(&File)>;

#[cfg(test)]
thread_local! {
    static SLOT_SYNCED: std::cell::Cell<Option<SyncedHook>> = const { std::cell::Cell::new(None) };
}

#[cfg(test)]
fn slot_synced(file: &File) {
    if let Some(mut hook) = SLOT_SYNCED.take() {
        hook(file);
        SLOT_SYNCED.set(Some(hook));
    }
}

/// The item the slot at offset `at` holds, or `None` when it holds none.
fn read_slot(bytes: &(impl SlotBytes + ?Sized), at: u64) -> io::Result<Option<Item>> {
    let mut head = [0; SLOT_HEAD];
    if !bytes.filled(&mut head, at)? {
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
    if !bytes.filled(&mut value, at + SLOT_HEAD as u64)? {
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

trait SlotBytes {
    fn filled(&self, buf: &mut [u8], at: u64) -> io::Result<bool>;
}

impl SlotBytes for File {
    fn filled(&self, buf: &mut [u8], at: u64) -> io::Result<bool> {
        read_exact_at(self, buf, at)
    }
}

impl SlotBytes for [u8] {
    fn filled(&self, buf: &mut [u8], at: u64) -> io::Result<bool> {
        let held = usize::try_from(at)
            .ok()
            .and_then(|at| self.get(at..)?.get(..buf.len()));
        Ok(held.map(|held| buf.copy_from_slice(held)).is_some())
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
        *self.failed.held() = None;
        self.read_settled(key).map_err(|error| {
            self.failed.note(&self.dir, record_name(key), &error);
            Unavailable
        })
    }

    /// One value for the whole class of file stores. It tells a file store's records from a production table's,
    /// whose namespace is the table instance's own, and tells no two store directories apart: [`Store::instance`]
    /// does that, by the directory, for the reads that a client over this store value writes on. The watermark,
    /// active-volume and owner checks of [`session`] refuse a record from another directory below its mark.
    fn namespace(&self) -> Namespace {
        NAMESPACE
    }

    /// The store directory's device and inode, the pair DIRECTORY-LOCK compares: one value for each store value
    /// over the directory, one after another under that lock, and another value for each other directory that
    /// exists beside it.
    fn instance(&self) -> Instance {
        self.instance
    }

    /// A create writes the first slot through the crate's atomic writer and commits once [`LocalStore::admits`]
    /// passes the installed file. An exact-version write puts the record's current slot on the device, by a
    /// renewal or a write-back when the key is outside `settled`, then overwrites the alternate slot and syncs the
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
        *self.failed.held() = None;
        if self.unsynced.contains(key) {
            return Outcome::NotCommitted(Refusal::Unsent);
        }
        let (Write::Create(value) | Write::Exact { value, .. }) = write;
        if value.len() > ITEM_LIMIT {
            return Outcome::NotCommitted(Refusal::Rejected);
        }
        let name = record_name(key);
        let file = match self.open(&name, true) {
            Ok(file) => file,
            Err(error) if UnfitRecord::link_count(&error) => {
                return Outcome::NotCommitted(Refusal::Denied);
            }
            Err(error) => return self.unsent(key, &error),
        };
        let held = match file.as_ref().map(current).transpose() {
            Ok(held) => held,
            Err(error) => return self.unsent(key, &error),
        };
        let done = match (write, file.as_ref(), held) {
            (Write::Create(value), None, None) => self.created(key, value),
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
                match self.unshared(&name, file) {
                    Ok(true) => {}
                    Ok(false) => return Outcome::NotCommitted(Refusal::Denied),
                    Err(error) => return self.unsent(key, &error),
                }
                // SETTLED-READ: an unsettled base slot may exist only in clean cache pages while the target slot
                // holds the device's only copy of the record. The base slot reaches the device before the write
                // overwrites the target slot.
                let settled = kept == Some((at, held.version));
                let renewed = (!settled && !self.entered.contains(key))
                    .then(|| self.renewed(key, file, at, &held));
                let file = match &renewed {
                    Some(Ok(renewed)) => renewed,
                    Some(Err(error)) => return self.unsent(key, error),
                    None => file,
                };
                let based = match settled || renewed.is_some() {
                    true => Ok(()),
                    false => write_slot(file, &slot(at, &held), at).and_then(|()| sync_slots(file)),
                };
                if let Err(error) = based.and_then(|()| self.named(key)) {
                    return self.unsent(key, &error);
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
            Err(error) if crate::bind::Taken::of(&error) => {
                Outcome::NotCommitted(Refusal::Condition)
            }
            Err(error) => {
                self.failed.note(&self.dir, record_name(key), &error);
                Outcome::Unknown
            }
        }
    }

    fn request_us(&self) -> Option<u64> {
        None
    }
}

/// STORE-PACED: a lab build's store whose requests each take `least` or longer. A request runs on the thread that
/// makes it and waits there for what is left of `least` behind its own answer. The requests that the client sends in
/// one call wait once, as those of a table's class run beside each other.
#[cfg(any(test, kestrike_lab))]
pub(crate) struct Paced<S> {
    store: S,
    least: std::time::Duration,
}

#[cfg(any(test, kestrike_lab))]
impl<S> Paced<S> {
    pub(crate) fn over(store: S, least_us: u64) -> Self {
        let least = std::time::Duration::from_micros(least_us);
        Self { store, least }
    }

    fn call<T>(&mut self, call: impl FnOnce(&mut S) -> T) -> T {
        let began = std::time::Instant::now();
        let answer = call(&mut self.store);
        let left = self.least.saturating_sub(began.elapsed());
        if !left.is_zero() {
            std::thread::sleep(left);
        }
        answer
    }
}

#[cfg(any(test, kestrike_lab))]
impl<S: Store> Store for Paced<S> {
    fn read(&mut self, key: &Key) -> Result<Option<Item>, Unavailable> {
        self.call(|store| store.read(key))
    }

    fn read_cause(&mut self, key: &Key) -> Result<Option<Item>, ReadFailure> {
        self.call(|store| store.read_cause(key))
    }

    fn read_all(&mut self, keys: &[Key]) -> Vec<Result<Option<Item>, Unavailable>> {
        self.call(|store| store.read_all(keys))
    }

    fn read_all_cause(&mut self, keys: &[Key]) -> Vec<Result<Option<Item>, ReadFailure>> {
        self.call(|store| store.read_all_cause(keys))
    }

    fn write(&mut self, key: &Key, write: &Write) -> Outcome {
        self.call(|store| store.write(key, write))
    }

    fn write_all(&mut self, writes: &[(Key, Write)]) -> Vec<Outcome> {
        self.call(|store| store.write_all(writes))
    }

    fn write_asked(&mut self, writes: &[(Key, Write)], ask: Ask) -> (Vec<Outcome>, Pace) {
        self.call(|store| store.write_asked(writes, ask))
    }

    fn request_us(&self) -> Option<u64> {
        self.store.request_us()
    }

    fn call_times(&self) -> Option<CallTimes> {
        self.store.call_times()
    }

    fn pause(&mut self, us: u64) -> Option<u64> {
        self.store.pause(us)
    }

    fn at_once(&self) -> usize {
        self.store.at_once()
    }

    fn call_bytes(&self) -> usize {
        self.store.call_bytes()
    }

    fn limit(&self, key: &Key) -> usize {
        self.store.limit(key)
    }

    fn namespace(&self) -> Namespace {
        self.store.namespace()
    }

    fn instance(&self) -> Instance {
        self.store.instance()
    }
}

pub(crate) const SHARD: u32 = 1;
/// The fleet host number of the store's one holder: the host each client of the store hands its holder, and the
/// owner an open holds the shard record to. A reader inside the crate takes it from here with no store opened.
pub(crate) const HOST: u64 = 1;
const NAMESPACE: Namespace = Namespace::new(*b"kestrike-soak-v1").expect("nonzero namespace");

fn worded(error: &io::Error) -> String {
    match Misplaced::of(error) {
        Some(_) => format!("{error}; {UNPLACED}"),
        None => error.to_string(),
    }
}

fn held_dir(lock: &OwnerLock, held: Hold) -> Result<(HeldDir, u32), String> {
    let failed = |error: io::Error| format!("soak store: {}", worded(&error));
    let ruled = |cause: std::fmt::Arguments<'_>| {
        format!(
            "soak store: the state directory must be {}: {cause}",
            crate::bind::STATE_DIRECTORY_RULE
        )
    };
    let owner = lock
        .check_authority_directory()
        .map_err(|error| ruled(format_args!("{error:?}")))?;
    #[cfg(test)]
    behind(Admission::Rule);
    let state = HeldDir::open(lock.state_dir())
        .map_err(|error| ruled(format_args!("{}", worded(&error))))?;
    #[cfg(test)]
    behind(Admission::Open);
    let meta = state.0.metadata().map_err(failed)?;
    let locked = lock
        .directory()
        .is(&meta)
        .map_err(|error| ruled(format_args!("{error}")))?;
    // The two directory checks, this one and the store directory's below, read the permission bits and no
    // special bit, where a record file's check reads both: a directory made in a set-group-ID directory
    // inherits that bit, whatever mode its creation names.
    if !locked || meta.uid() != owner || meta.mode() & 0o777 != 0o700 {
        return Err(ruled(format_args!("the opened directory differs")));
    }
    #[cfg(test)]
    behind(Admission::State);
    let shown = lock.state_dir().join(STORE_DIR);
    let shown = shown.display();
    let shared =
        || format!("soak store: {shown} is not a private directory of this user; {PRIVATE_STORE}");
    let refused_open = |error: io::Error| match error.raw_os_error() {
        Some(libc::ELOOP | libc::ENOTDIR) => shared(),
        _ => failed(error),
    };
    let (dir, made) = match held.0 {
        Ok(Some(dir)) => (dir, false),
        Ok(None) => {
            match (lock.directory()).make_directory(OsStr::new(STORE_DIR), 0o700) {
                Ok(()) => {}
                Err(error) if error.kind() == io::ErrorKind::AlreadyExists => {
                    return Err(format!(
                        "soak store: an entry took {shown} behind this run's first open of that name"
                    ));
                }
                Err(error) => return Err(failed(error)),
            }
            #[cfg(test)]
            behind(Admission::Made);
            let dir = HeldDir::within(lock.directory(), STORE_DIR).map_err(refused_open)?;
            #[cfg(test)]
            behind(Admission::Opened);
            (dir, true)
        }
        Err(error) => return Err(refused_open(error)),
    };
    #[cfg(test)]
    behind(Admission::Store);
    let other_mount =
        || format!("soak store: {shown} stands on another mount than the state directory");
    if !lock.directory().shares_mount(&dir.0).map_err(failed)? {
        return Err(other_mount());
    }
    let private = || {
        let meta = dir.0.metadata().map_err(failed)?;
        // A directory removed behind its open reads as empty and keeps its owner and mode; its link count is 0.
        if meta.nlink() == 0 {
            return Err(format!(
                "soak store: the directory this run holds at {shown} was removed"
            ));
        }
        if meta.uid() != owner || meta.mode() & 0o077 != 0 {
            return Err(shared());
        }
        Ok(())
    };
    private()?;
    if !lock.directory().shares_mount(&state.0).map_err(failed)? {
        let seen = state
            .held()
            .and_then(|state| state.subdirectory(OsStr::new(STORE_DIR)))
            .map_err(failed)?;
        let [above, held] = [&state, &dir].map(|at| Place::of(&at.0));
        let (above, seen, held) = (
            above.map_err(failed)?,
            seen.place().map_err(failed)?,
            held.map_err(failed)?,
        );
        if seen.mount != above.mount || (seen.dev, seen.ino) != (held.dev, held.ino) {
            return Err(other_mount());
        }
    }
    // The emptiness check rejects a nonempty replacement that acquired the store name between `create` and
    // `HeldDir::open` and passed the earlier checks.
    let empty = (dir.held().and_then(|held| held.names()))
        .map_err(failed)?
        .is_empty();
    if made {
        if !empty {
            return Err(format!(
                "soak store: {shown} holds an entry at the open behind its create"
            ));
        }
        #[cfg(test)]
        behind(Admission::Listed);
        // `private()` catches removal or a change to group access after the listing and before sync.
        private()?;
    }
    if !made && empty && unmade(lock, &dir).map_err(failed)? {
        return held_dir(lock, Hold(Ok(None)));
    }
    Mappings::sync_in(lock.directory()).map_err(failed)?;
    Ok((dir, owner))
}

/// A run that ends at a failed sync of the state directory leaves an empty store directory. The next sync of the
/// state directory can succeed while the store directory's entry is still off the device. `unmade` removes an empty
/// store directory so `held_dir` creates a fresh entry before syncing the state directory. `rmdir` removes only
/// empty directories.
///
/// `unmade` returns `false` and leaves the directory in place when another store value holds the directory's lock,
/// or when [`STORE_DIR`] links another directory or no entry.
fn unmade(lock: &OwnerLock, dir: &HeldDir) -> io::Result<bool> {
    let (state, name) = (lock.directory(), OsStr::new(STORE_DIR));
    let _locked = match DirectoryLock::of(dir, &dir.held()?) {
        Err(error) if error.kind() == io::ErrorKind::WouldBlock => return Ok(false),
        locked => locked?,
    };
    let named = match state.links(name, &dir.0) {
        Err(error) if error.kind() == io::ErrorKind::NotFound => false,
        named => named?,
    };
    if named {
        state.remove_directory(name)?;
    }
    Ok(named)
}

/// The caller holds the owner lock. Store creation, store opening, and state directory sync use the lock's state
/// directory descriptor. The state path supplies the descriptor for the identity, owner, and mode checks.
#[cfg(any(test, feature = "measure", kestrike_lab))]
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
    /// `Opened` marks the point after `held_dir` opens the store name and before it reads the opened directory.
    Opened,
    Store,
    /// `Listed` marks the point after `held_dir` lists the store directory it created.
    Listed,
}

/// A step and what a test runs once behind it.
#[cfg(test)]
pub(super) type Change = (Admission, Box<dyn FnOnce()>);

#[cfg(test)]
thread_local! {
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

pub(super) struct HeldLog {
    log: FileLog,
    dir: HeldDir,
    failed: Failed,
}

impl HeldLog {
    /// The log of `watermark` in `dir`, behind the sweep of the log's staging entries in `dir`, which unlinks
    /// each entry it removes and syncs the directory.
    fn in_dir(dir: &HeldDir) -> io::Result<Self> {
        let log = FileLog::in_dir(dir.0.as_fd(), "watermark")?;
        let (removed, kept) = log.swept(dir.0.as_fd());
        reported(&removed, dir);
        if !kept.is_empty() {
            let placed = !kept.iter().any(KeptStaging::misplaced);
            let reading = log.load().err();
            let reading = reading.as_ref().map(|error| (LogReading::of(error), error));
            let act = match reading {
                None | Some((LogReading::Known, _)) => KEPT_ACT.to_owned(),
                Some((LogReading::Unread(cause), _)) => format!(
                    "the watermark beside it states {cause}: keep both files in place and run the binary that wrote the watermark; where that binary keeps the entry as well, {KEPT_ACT}"
                ),
                Some((LogReading::Misplaced, error)) => worded(error),
                Some((LogReading::Failed, error)) => format!(
                    "keep both files in place: the read of the watermark beside it failed and told no format version: {error}"
                ),
            };
            let kept = KeptStaging::joined(&kept, &dir.shown(), &act);
            return Err(io::Error::other(match placed {
                true => kept,
                false => format!("{kept}; {UNPLACED}"),
            }));
        }
        let dir = dir.clone();
        Ok(Self {
            log,
            dir,
            failed: Failed::default(),
        })
    }

    fn noted(&self, called: io::Result<()>) -> io::Result<()> {
        called.inspect_err(|error| self.failed.note(&self.dir, "watermark", error))
    }

    fn seed(&mut self) -> io::Result<()> {
        let seeded = self.log.seed();
        seeded.map_err(|error| unrenamed(&self.dir, error))
    }

    #[cfg(any(test, feature = "measure", kestrike_lab))]
    fn admitted(&self) -> io::Result<Admitted> {
        self.log.admitted()
    }
}

impl WatermarkLog for HeldLog {
    fn load(&self) -> io::Result<Watermark> {
        self.log.load()
    }

    fn record(&mut self, mark: &Watermark) -> io::Result<()> {
        let recorded = self.log.record(mark);
        self.noted(recorded)
    }

    fn raise(&mut self, mark: &Watermark, keys: &[Key]) -> io::Result<()> {
        let raised = self.log.raise(mark, keys);
        self.noted(raised)
    }

    fn reload(&mut self) -> io::Result<Watermark> {
        self.log.reload()
    }
}

/// The soak store's client, which the run keeps for its label writes and its shard-record reads.
pub(super) type SoakClient = Client<LocalStore, HeldLog>;

/// The run's session, the store client it came from, and the shard record the session's bump committed.
pub(super) struct Opened<S = LocalStore, L = HeldLog> {
    pub(super) session: Session,
    pub(super) client: Client<S, L>,
    pub(super) read: crate::host::recover::Enrollment,
    pub(super) label: Option<VolumeLabel>,
}

/// `Prepared` retains the store client and the shard record read during the open as the inputs to the run's bump of `E`.
pub(super) struct Prepared<S = LocalStore, L = HeldLog> {
    client: Client<S, L>,
    read: Read<ShardRecord>,
    label: Option<VolumeLabel>,
    failed: Failed,
}

impl<S: Store, L: WatermarkLog> Prepared<S, L> {
    /// `activate` bumps `E` from the value the open read and takes the run's session from the acknowledged bump.
    ///
    /// # Errors
    ///
    /// `activate` prefixes bump errors with `soak store:`. A `soak session:` error means the store already acknowledged the bump.
    pub(super) fn activate(self) -> Result<Opened<S, L>, String> {
        let Self {
            mut client,
            read,
            label,
            failed,
        } = self;
        let bumped = client.bump(&read).map_err(|error| failed.worded(error))?;
        let read = crate::host::recover::Enrollment::of(bumped.enrolled());
        let session =
            Session::activate(bumped).map_err(|error| format!("soak session: {error:?}"))?;
        Ok(Opened {
            session,
            client,
            read,
            label,
        })
    }
}

/// The reach of the device kind and PCI identity `nvme` records: its single reach, or `Shared` for a kind whose
/// ownership mechanism is NVMe reservations.
pub(super) fn reach(nvme: &NvmeBinding) -> Reach {
    match exclusion(nvme.kind.name(), nvme.pci) {
        Some(Exclusion::SingleReach(reach)) => reach,
        Some(Exclusion::Reservations) | None => Reach::Shared,
    }
}

/// `open_held` checks the kind, the recorded identity's serial rule, the namespace ID and the geometry before creating
/// the store directory or opening any store file.
pub(super) fn open_held(
    lock: &mut OwnerLock,
    held: Hold,
    nvme: &NvmeBinding,
) -> Result<Prepared, String> {
    opened(lock, held, nvme).map_err(Unopened::text)
}

#[cfg(test)]
pub(super) fn open(lock: &mut OwnerLock, nvme: &NvmeBinding) -> Result<Opened, String> {
    let held = Hold::take(lock);
    open_held(lock, held, nvme)?.activate()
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
/// a mark for it, or present while the watermark is lost; no shard record and no watermark beside an entry at
/// the watermark's displaced name that is not a log with no mark; a shard record below the watermark, as a rolled-back
/// record is; a watermark or record that does not load; a mappings volume ID that does not parse, or a shard
/// record naming another volume or another host as owner; a shard record the codec refuses, as one of another format
/// version is; a refused or unknown store result; an exhausted session.
#[cfg(test)]
fn volume_open(lock: &mut OwnerLock, volume: &str, reach: Reach) -> Result<Opened, String> {
    let volume = VolumeId::new(volume).ok_or("soak store: the mappings' volume ID")?;
    let (dir, owner) = store_dir(lock)?;
    open_in(dir, owner, &volume, reach)
}

/// `recorded_layout` performs a lock-free, read-only lookup of the layout for `nvme.volume` in the store under
/// `state`.
///
/// # Errors
///
/// `recorded_layout` returns an error if `VolumeId::new` rejects `nvme.volume`. `recorded_layout` propagates every
/// state-directory metadata error. It treats `NotFound` as `Ok(None)` when opening the state directory or resolving
/// the store directory.
pub fn recorded_layout(
    state: &Path,
    nvme: &NvmeBinding,
) -> Result<Option<crate::failover::records::Layout>, String> {
    use crate::failover::records::{Record, VolumeRecord};
    use crate::storage::store::Tracked;
    const READ: &str = "soak store: the volume record ahead of the plan";
    let failed = |error: io::Error| format!("{READ}: {}", worded(&error));
    let absent = |error: &io::Error| error.kind() == io::ErrorKind::NotFound;
    let volume = VolumeId::new(&nvme.volume).ok_or("soak store: the mappings' volume ID")?;
    let key = Key::Volume(volume);
    let state = match HeldDir::open(state) {
        Ok(state) => state,
        Err(error) if absent(&error) => return Ok(None),
        Err(error) => return Err(failed(error)),
    };
    let owner = state.0.metadata().map_err(failed)?.uid();
    let store = (state.held()).and_then(|held| HeldDir::within(&held, STORE_DIR));
    let store = match store {
        Ok(store) => store,
        Err(error) if absent(&error) => return Ok(None),
        Err(error) => return Err(failed(error)),
    };
    let held = store.held().map_err(failed)?;
    let opened = LocalStore::open_in(&held, owner, &record_name(&key), false);
    let Some(file) = opened.map_err(failed)? else {
        return Ok(None);
    };
    let (_, item) = record_in(&file).map_err(failed)?;
    match VolumeRecord::decode(&item.value) {
        Ok(record) if record.names(&key) => Ok(Some(record.layout)),
        Ok(_) => Err(format!(
            "{READ}: the record names another volume than {}",
            nvme.volume
        )),
        Err(error) => Err(format!("{READ}: {error:?}")),
    }
}

fn unopened(error: io::Error, store: &Path) -> Unopened {
    // The reload's refusal over an entry at the watermark's displaced name, which it could not show to be a
    // copy of the watermark: its line ends in the place a soak store has for the moved entry.
    if DisplacedTaken::under(&error) {
        return Unopened::other(format!("soak watermark: {error}; {MOVED_OUT}"));
    }
    let step = match LogReading::of(&error) {
        LogReading::Unread(cause) => {
            let path = store.join("watermark");
            return Unopened::other(format!(
                "soak watermark {}: {cause}; {WRITER}",
                path.display()
            ));
        }
        LogReading::Misplaced | LogReading::Failed => {
            return Unopened::other(format!("soak watermark: {}", worded(&error)));
        }
        LogReading::Known if Linked::of(&error) => UNLINK,
        LogReading::Known if FileLog::unowned(&error) => PRIVATE_WATERMARK,
        LogReading::Known => RESTORE,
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

    fn unread(error: &io::Error) -> Self {
        let text = format!("soak store: {}", worded(error));
        if Misplaced::of(error).is_some() {
            return Self::Other(text);
        }
        let step = match UnfitRecord::of(error) {
            Some(UnfitRecord::Linked(_)) => UNLINK_RECORD,
            Some(UnfitRecord::Shared(_)) => PRIVATE_RECORD,
            Some(UnfitRecord::Long(..) | UnfitRecord::Removed(_)) => RESTORE,
            None if error.kind() == io::ErrorKind::InvalidData => UNREAD_RECORD,
            None => return Self::Other(text),
        };
        Self::Records(format!("{text}; {step}"))
    }
}

fn opened(lock: &mut OwnerLock, held: Hold, nvme: &NvmeBinding) -> Result<Prepared, Unopened> {
    let volume = attachable(nvme).map_err(Unopened::other)?;
    let (dir, owner) = held_dir(lock, held).map_err(Unopened::other)?;
    let reach = reach(nvme);
    open_typed(dir, owner, &volume, (reach, reach == Reach::Shared))
}

/// `reported` writes one line to standard error for each entry that [`LocalStore::swept`] kept.
fn reported(kept: &[KeptStaging], dir: &HeldDir) {
    if kept.is_empty() {
        return;
    }
    let directory = dir.shown();
    for kept in kept {
        let kept = kept.located(&directory, KEPT_ACT);
        super::bound::complain(format_args!("kestrike-soak: soak store: {kept}"));
    }
}

#[cfg(test)]
fn open_in(dir: HeldDir, owner: u32, volume: &VolumeId, reach: Reach) -> Result<Opened, String> {
    open_typed(dir, owner, volume, (reach, false))
        .map_err(Unopened::text)?
        .activate()
}

fn open_typed(
    dir: HeldDir,
    owner: u32,
    volume: &VolumeId,
    (reach, labels): (Reach, bool),
) -> Result<Prepared, Unopened> {
    let store = LocalStore::over(dir.clone(), owner)
        .map_err(|error| Unopened::other(format!("soak store: {error}")))?;
    let (log, first) = seeded(&store, &[shard_of(0)])?;
    let label = match labels {
        true => Some(labelled(dir, owner, first)?),
        false => None,
    };
    let (shown, failed) = (log.dir.shown(), log.failed.clone());
    let prepared = open_over((store, log), first, (&shown, failed), volume, reach)?;
    Ok(Prepared { label, ..prepared })
}

fn shard_of(owner: u8) -> Shard {
    Shard::new(SHARD + u32::from(owner)).expect("nonzero shard")
}

fn seeded(store: &LocalStore, shards: &[Shard]) -> Result<(HeldLog, bool), Unopened> {
    reported(&store.swept(), &store.dir);
    let mut log = HeldLog::in_dir(&store.dir)
        .map_err(|error| Unopened::other(format!("soak watermark: {error}")))?;
    log.failed = store.failed.clone();
    let first = first_run(store, &mut log, HeldLog::seed, shards)?;
    Ok((log, first))
}

/// Returns whether every record of `shards` is absent, the one state in which `first_run` seeds an absent
/// watermark, and seeds it only where [`seedable`] passes the watermark's displaced name.
fn first_run<L: WatermarkLog>(
    store: &LocalStore,
    log: &mut L,
    seed: fn(&mut L) -> io::Result<()>,
    shards: &[Shard],
) -> Result<bool, Unopened> {
    // A first run seeds the watermark before the client opens over it, so a shard record with no watermark
    // always means a lost log, which the client refuses.
    let mut absent = Vec::with_capacity(shards.len());
    for shard in shards {
        match store.load(&Key::Shard(*shard)) {
            Ok(item) => absent.extend(item.is_none().then_some(*shard)),
            Err(error) if Misplaced::of(&error).is_some() => return Err(Unopened::unread(&error)),
            Err(error) => {
                return Err(match log.load() {
                    Err(logged) if LogReading::of(&logged) != LogReading::Known => {
                        unopened(logged, &store.dir.shown())
                    }
                    _ => Unopened::unread(&error),
                });
            }
        }
    }
    let first = absent.len() == shards.len();
    if absent.is_empty() {
        return Ok(first);
    }
    match log.load() {
        Err(error) if first && error.kind() == io::ErrorKind::NotFound => {
            seedable(store)?;
            seed(log).map_err(|error| Unopened::other(format!("soak watermark: {error}")))?
        }
        Ok(mark) => {
            let marked = |shard: &&Shard| mark.shard_mark(**shard).is_some();
            if let Some(shard) = absent.iter().find(marked) {
                return Err(Unopened::Records(format!(
                    "soak store: shard {} is absent while the watermark holds its mark; {RESTORE}",
                    shard.get()
                )));
            }
        }
        Err(error) => return Err(unopened(error, &store.dir.shown())),
    }
    Ok(first)
}

/// The look a first run makes ahead of its seed, at the absent watermark's displaced name: `Ok` where that
/// name links nothing, or an entry that the reload over the seeded watermark removes, a log of this user
/// alone with mode 0600 and one link that holds no mark ([`FileLog::clears`] against an empty watermark). A
/// log that holds marks there is what stands of a store that ran, and a watermark seeded beside it would
/// state that no client observed a record: the reload over it refuses for the entry with the record
/// writer's text, which tells a move of the entry once the seeded watermark is shown to hold what its owner
/// last wrote.
///
/// # Errors
///
/// With nothing written: the refusal over an entry that is not shown to be a log with no mark, as a refusal
/// of the store's own records; and a look at the name, or a lookup of the log's user, that fails.
fn seedable(store: &LocalStore) -> Result<(), Unopened> {
    let displaced = format!("watermark{DISPLACED_SUFFIX}");
    let unlooked = |error: io::Error| {
        Unopened::other(format!(
            "soak watermark: the displaced name {displaced:?} cannot be judged ahead of a first run's seed, and nothing was seeded: {error}"
        ))
    };
    match store.held.link_metadata(OsStr::new(&displaced)) {
        Err(error) if error.kind() == io::ErrorKind::NotFound => return Ok(()),
        Err(error) => return Err(unlooked(error)),
        Ok(_) => {}
    }
    let format = crate::storage::store::WATERMARK_FORMAT;
    let cleared = FileLog::in_dir(store.dir.0.as_fd(), "watermark")
        .and_then(|log| Ok(log.clears(&Watermark::default(), format, FileLog::user()?)))
        .map_err(unlooked)?;
    match cleared {
        Some(_) => Ok(()),
        None => Err(Unopened::Records(format!(
            "soak store: the watermark is absent while its displaced name {displaced:?} holds an entry that is not shown to be a log with no mark, so nothing was seeded: keep that file as it stands and start no owner over the store; {RESTORE}"
        ))),
    }
}

fn owned(record: &ShardRecord, volume: &VolumeId, reach: Reach) -> Result<(), Unopened> {
    let shard = record.shard.get();
    if record.active != *volume {
        return Err(Unopened::Records(format!(
            "soak store: shard {shard} names {}, not {}; {RESTORE}",
            record.active.as_str(),
            volume.as_str()
        )));
    }
    if record.owner.get() != HOST {
        return Err(Unopened::Records(format!(
            "soak store: shard {shard} names host {} as owner, not host {HOST}; {RESTORE}",
            record.owner.get()
        )));
    }
    let recorded = record.reach;
    if recorded != reach {
        let code = OpenReason::SingleReach(SingleReachCheck::Reach(recorded));
        return Err(Unopened::Records(format!(
            "soak store: shard {shard} states {recorded:?} reach over a device of {reach:?} reach, {code}; {FORMAT}"
        )));
    }
    Ok(())
}

fn first_record(shard: Shard, volume: VolumeId, reach: Reach, page_cap: NonZeroU32) -> ShardRecord {
    ShardRecord {
        shard,
        generation: ShardGeneration::new(1).expect("generation 1"),
        active: volume,
        owner: Host::new(HOST).expect("nonzero host"),
        attempts: 0,
        spare: None,
        checkpoint: None,
        cut: 0,
        pages: NonZeroU16::MIN,
        page_cap,
        namespace: NAMESPACE,
        ancestry: Ancestry::default(),
        standby: None,
        reach,
        label: None,
        binding: None,
    }
}

fn open_over<S: Store, L: WatermarkLog>(
    (store, log): (S, L),
    first: bool,
    (shown, failed_call): (&Path, Failed),
    volume: &VolumeId,
    reach: Reach,
) -> Result<Prepared<S, L>, Unopened> {
    let shard = Shard::new(SHARD).expect("nonzero shard");
    let mut client = Client::open(store, log).map_err(|error| unopened(error, shown))?;
    let failed = |error: StoreError| Unopened::other(failed_call.worded(error));
    let own = |record: &ShardRecord| owned(record, volume, reach);
    let read = if first {
        client
            .create_shard(first_record(shard, *volume, reach, NonZeroU32::MIN))
            .map_err(failed)?
    } else {
        client
            .read_where(Key::Shard(shard), own)
            .map_err(|error| match error {
                StoreError::Codec(codec) => Unopened::Records(format!(
                    "soak store: shard {SHARD} does not decode ({codec:?}); {FORMAT}"
                )),
                StoreError::Regression(regression @ Regression::Value(_)) => {
                    Unopened::other(format!(
                        "soak store: shard {SHARD} fell below or reused the mark its watermark holds \
                         (Regression({regression:?})); {RESTORE}"
                    ))
                }
                error => failed(error),
            })??
    };
    crate::failover::restart::exhausted(read.value())
        .map_err(|refusal| Unopened::other(format!("soak store: {refusal:?}")))?;
    Ok(Prepared {
        client,
        read,
        label: None,
        failed: failed_call,
    })
}

#[cfg(test)]
fn volume_session(lock: &mut OwnerLock, volume: &str) -> Result<Session, String> {
    volume_open(lock, volume, Reach::Shared).map(|opened| opened.session)
}

/// DIRECTORY-LOCK: the clients of one store directory in this process share one [`SharedStore`], the directory's
/// store value containing the shared watermark log.
#[cfg(any(test, feature = "measure", kestrike_lab))]
#[derive(Clone)]
pub(super) struct Shared(Option<std::sync::Arc<std::sync::Mutex<SharedStore>>>);

#[cfg(any(test, feature = "measure", kestrike_lab))]
struct SharedStore {
    store: LocalStore,
    log: SharedLog,
}

/// SHARED-LOG-FAILED: an error or unwind from `call` leaves `failed` set for the remaining lifetime of the
/// `SharedLog`, and every client's store and log calls then refuse. A file system can report a failed writeback once
/// and answer the next sync with success.
#[cfg(any(test, feature = "measure", kestrike_lab))]
struct SharedLog {
    log: HeldLog,
    marks: Watermark,
    failed: bool,
}

#[cfg(any(test, feature = "measure", kestrike_lab))]
impl SharedLog {
    fn new(log: HeldLog) -> Self {
        Self {
            log,
            marks: Watermark::default(),
            failed: false,
        }
    }

    fn standing(&self) -> io::Result<()> {
        match self.failed {
            true => Err(io::Error::other(
                "an earlier write of the store's shared watermark log failed",
            )),
            false => Ok(()),
        }
    }

    fn written<T>(&mut self, call: impl FnOnce(&mut Self) -> io::Result<T>) -> io::Result<T> {
        self.standing()?;
        self.failed = true;
        let done = call(self)?;
        self.failed = false;
        Ok(done)
    }

    fn seed(&mut self) -> io::Result<()> {
        self.standing()?;
        self.covered(&Watermark::default())?;
        self.written(|shared| shared.log.seed())
    }

    /// # Errors
    ///
    /// `covered` returns `Other` if any member of `mark` falls below its live watermark.
    fn covered(&self, mark: &Watermark) -> io::Result<()> {
        match mark.covers(&self.marks) {
            true => Ok(()),
            false => Err(io::Error::other(
                "the log holds a mark that lies below one of a live client of this store or conflicts with it",
            )),
        }
    }
}

#[cfg(any(test, feature = "measure", kestrike_lab))]
impl WatermarkLog for SharedLog {
    fn load(&self) -> io::Result<Watermark> {
        self.standing()?;
        self.log.load()
    }

    fn record(&mut self, mark: &Watermark) -> io::Result<()> {
        self.standing()?;
        self.covered(mark)?;
        self.written(|shared| {
            shared.marks = mark.clone();
            shared.log.record(mark)
        })
    }

    fn raise(&mut self, mark: &Watermark, keys: &[Key]) -> io::Result<()> {
        self.standing()?;
        if !self.marks.adopt(mark, keys) {
            return Err(io::Error::other(
                "the raise conflicts with a mark that a live client of this store recorded",
            ));
        }
        self.written(|shared| shared.log.raise(&shared.marks, keys))
    }

    fn reload(&mut self) -> io::Result<Watermark> {
        self.standing()?;
        let read = self.log.admitted()?;
        self.covered(&read.mark)?;
        self.written(|shared| {
            let mark = shared.log.log.finished(read)?;
            shared.marks = mark.clone();
            Ok(mark)
        })
    }
}

/// `SHARED` maps each directory's [`Place`] to a weak reference to its mutex-protected [`SharedStore`].
#[cfg(any(test, feature = "measure", kestrike_lab))]
static SHARED: std::sync::Mutex<Vec<SharedEntry>> = std::sync::Mutex::new(Vec::new());

#[cfg(any(test, feature = "measure", kestrike_lab))]
type SharedEntry = (Place, std::sync::Weak<std::sync::Mutex<SharedStore>>);

#[cfg(any(test, feature = "measure", kestrike_lab))]
impl Shared {
    /// `over` reuses the live store for `dir` when the mount ID, device and inode match, and otherwise builds one
    /// through [`LocalStore::over`].
    ///
    /// # Errors
    ///
    /// `over` propagates the errors of [`Place::of`] and [`LocalStore::over`].
    #[cfg(any(test, feature = "measure"))]
    fn over(dir: HeldDir, owner: u32) -> Result<(Self, bool), Unopened> {
        Self::of_shards(dir, owner, &[shard_of(0)])
    }

    fn of_shards(dir: HeldDir, owner: u32, shards: &[Shard]) -> Result<(Self, bool), Unopened> {
        let failed = |error: io::Error| Unopened::other(format!("soak store: {error}"));
        let place = Place::of(&dir.0).map_err(failed)?;
        let mut values = SHARED
            .lock()
            .unwrap_or_else(|poisoned| poisoned.into_inner());
        values.retain(|(_, value)| value.strong_count() > 0);
        let live = values.iter().find(|(at, _)| *at == place);
        if let Some(value) = live.and_then(|(_, value)| value.upgrade()) {
            drop(values);
            let shared = Self(Some(value));
            let first = shared.with(|held| {
                let shown = held.store.dir.shown();
                (held.log.standing()).map_err(|error| unopened(error, &shown))?;
                first_run(&held.store, &mut held.log, SharedLog::seed, shards)
            })?;
            return Ok((shared, first));
        }
        let store = LocalStore::over(dir, owner).map_err(failed)?;
        let (log, first) = seeded(&store, shards)?;
        let log = SharedLog::new(log);
        let value = std::sync::Arc::new(std::sync::Mutex::new(SharedStore { store, log }));
        values.push((place, std::sync::Arc::downgrade(&value)));
        Ok((Self(Some(value)), first))
    }

    fn with<T>(&self, call: impl FnOnce(&mut SharedStore) -> T) -> T {
        let value = self.0.as_ref().expect("a reference until the drop");
        call(
            &mut value
                .lock()
                .unwrap_or_else(|poisoned| poisoned.into_inner()),
        )
    }
}

#[cfg(any(test, feature = "measure", kestrike_lab))]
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

#[cfg(any(test, feature = "measure", kestrike_lab))]
impl Store for Shared {
    fn read(&mut self, key: &Key) -> Result<Option<Item>, Unavailable> {
        self.with(|held| match held.log.failed {
            true => Err(Unavailable),
            false => held.store.read(key),
        })
    }

    fn write(&mut self, key: &Key, write: &Write) -> Outcome {
        self.with(|held| match held.log.failed {
            true => Outcome::NotCommitted(Refusal::Unsent),
            false => held.store.write(key, write),
        })
    }

    fn namespace(&self) -> Namespace {
        NAMESPACE
    }

    fn instance(&self) -> Instance {
        self.with(|held| held.store.instance())
    }

    fn request_us(&self) -> Option<u64> {
        None
    }
}

#[cfg(any(test, feature = "measure", kestrike_lab))]
impl WatermarkLog for Shared {
    fn load(&self) -> io::Result<Watermark> {
        self.with(|held| held.log.load())
    }

    fn record(&mut self, mark: &Watermark) -> io::Result<()> {
        self.with(|held| held.log.record(mark))
    }

    fn raise(&mut self, mark: &Watermark, keys: &[Key]) -> io::Result<()> {
        self.with(|held| held.log.raise(mark, keys))
    }

    fn reload(&mut self) -> io::Result<Watermark> {
        self.with(|held| held.log.reload())
    }
}

/// The returned client shares its [`LocalStore`] with other [`Shared`] clients for the same directory in the
/// process.
#[cfg(test)]
pub(super) fn open_shared(
    lock: &mut OwnerLock,
    nvme: &NvmeBinding,
) -> Result<Opened<Shared, Shared>, String> {
    shared_opened(lock, nvme).map_err(Unopened::text)
}

#[cfg(any(test, feature = "measure"))]
fn shared_opened(lock: &OwnerLock, nvme: &NvmeBinding) -> Result<Opened<Shared, Shared>, Unopened> {
    let volume = attachable(nvme).map_err(Unopened::other)?;
    let (dir, owner) = store_dir(lock).map_err(Unopened::other)?;
    let shown = dir.shown();
    let (store, first) = Shared::over(dir, owner)?;
    let shown = (&*shown, store.with(|held| held.store.failed.clone()));
    open_over((store.clone(), store), first, shown, &volume, reach(nvme))?
        .activate()
        .map_err(Unopened::other)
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
    let shown = dir.shown();
    let (store, _) = Shared::over(dir, owner).map_err(Unopened::text)?;
    let shard = Shard::new(SHARD).expect("nonzero shard");
    let host = Host::new(HOST).expect("nonzero host");
    let (store, log) = (
        super::scripted::Scripted(store.clone()),
        super::scripted::Scripted(store),
    );
    let client = Client::open(store, log).map_err(|error| unopened(error, &shown).text())?;
    Ok((client, (shard, host, NAMESPACE)))
}

/// `planted` replaces the bytes of the record that stands at `expect` through the file store itself, with no
/// successor rule of the typed client, so a case can give the store a loss that a client refuses.
#[cfg(test)]
pub(crate) fn planted(lock: &OwnerLock, key: Key, expect: Version, value: Vec<u8>) {
    let (dir, owner) = store_dir(lock).unwrap();
    let (mut store, _) = Shared::over(dir, owner).map_err(Unopened::text).unwrap();
    let write = Write::Exact { expect, value };
    let outcome = store.write(&key, &write);
    assert!(matches!(outcome, Outcome::Committed(_)), "{outcome:?}");
}

#[cfg(test)]
pub(crate) fn reconciler_client(
    lock: &OwnerLock,
) -> Result<
    (
        Client<impl Store + use<>, crate::storage::store::sim::MemLog>,
        Shard,
    ),
    String,
> {
    let held = Hold::take(lock);
    if matches!(held.0, Ok(None)) {
        return Err("soak store: the state directory holds no store directory".to_owned());
    }
    let (dir, owner) = held_dir(lock, held)?;
    let shown = dir.shown();
    let record = record_name(&Key::Shard(Shard::new(SHARD).expect("nonzero shard")));
    let looked = (dir.held()).and_then(|held| held.link_metadata(&record));
    if looked.is_err_and(|error| error.kind() == io::ErrorKind::NotFound) {
        return Err("the store holds no shard record".to_owned());
    }
    let (store, _) = Shared::over(dir, owner).map_err(Unopened::text)?;
    let store = crate::storage::store::sim::AsReconciler(store);
    let log = crate::storage::store::sim::MemLog::default();
    let client = Client::open(store, log).map_err(|error| unopened(error, &shown).text())?;
    Ok((client, Shard::new(SHARD).expect("nonzero shard")))
}

/// What a lab client's requests name: the store's one shard, its owner's host and its namespace.
#[cfg(any(test, kestrike_lab))]
type Named = (Shard, Host, Namespace);

/// The file store's client for a lab owner, over the store directory of the locked state directory, with the
/// store's one shard, its owner's host and its namespace. It is the test build's gated client with no scripted
/// wrapper and with a store value of its own, where that client shares one among the clients of a directory
/// in its process: it preserves the shard record's presence and contents and creates no record, so a store with no
/// shard record stays without one. The constructor takes `lock` exclusively for the client's life and returns
/// the shared view of it beside the client: the lock outlives the client, the caller reads the mappings, the
/// local records and the disk through the view while the client lives, and no second call takes the lock
/// until the client and the view are gone, so a lock has one client at a time. This borrow excludes a second
/// client over this lock value and holds neither condition below. The file lock excludes every other writer,
/// another process's among them, only while two conditions hold, each the caller's duty, which no type
/// holds. The state directory's `bind.lock` entry stays bound to the file the lock was taken on, from the
/// acquisition's open until no guard of the lock is held, under maintenance that runs as the directory's
/// owner as well: `OwnerLock::acquire` compares the entry with the file it locked once, so behind a replaced
/// entry a second acquisition locks the new file and its client reaches the same store directory. And the store
/// directory stays under its name in the locked state directory from this call's open through the client's
/// last use: a directory moved under another state directory is reached under that directory's lock as
/// well, while this client keeps writing the directory it opened.
/// Where a condition breaks while this client lives, the store directory's own lock still stands
/// (DIRECTORY-LOCK): the client's store value holds it from this call until the client drops, and a second
/// store value over the same directory, in this process or in another, fails to open meanwhile.
/// The store's exact-version write and the watermark log's slot table are right only with one writer: two
/// clients over one directory can acknowledge one bump twice or lose a mark. The client is `Send`, so a lane
/// thread of a scope the lock outlives can own it while the caller's thread keeps the view.
/// The store's requests reach files of this host alone, so one host reads and writes it.
///
/// The call itself works, and not the client's first request. It reads the mappings record of the locked
/// directory. It creates the store directory where it is absent and syncs the state directory. It opens the
/// shard record's file and, where one is there, syncs that file's data and reads the record. Over a store
/// with neither shard record nor watermark it writes the watermark's first form. It then reads the
/// watermark, writes its bytes back and syncs the file's data and the store directory, so the watermark the
/// client works under is durable ahead of its first request. A caller that owes a status ahead of its first
/// store read builds the client behind that status. Behind the store directory's open and ahead of the shard
/// record's, the call takes the store directory's lock with no wait.
///
/// Three functions are refused, each by the borrow the constructor takes: one that drops the lock ahead of
/// its client, one that calls the constructor a second time while the first client lives, and one that
/// passes a shared borrow of the lock, under which a second call would compile. The blocks are compiled
/// where this item is, under the lab cfg alone, so a run of the documentation's cases without that cfg holds
/// none of them:
///
/// ```compile_fail,E0505
/// fn outlives(mut lock: kestrike::bind::OwnerLock, nvme: &kestrike::bind::NvmeBinding) {
///     let client = kestrike::host::lab::lab_client(&mut lock, nvme, 0);
///     drop(lock);
///     drop(client);
/// }
/// ```
///
/// ```compile_fail,E0499
/// fn twice(mut lock: kestrike::bind::OwnerLock, nvme: &kestrike::bind::NvmeBinding) {
///     let first = kestrike::host::lab::lab_client(&mut lock, nvme, 0);
///     let second = kestrike::host::lab::lab_client(&mut lock, nvme, 0);
///     drop(first);
///     drop(second);
/// }
/// ```
///
/// ```compile_fail,E0308
/// fn shared(lock: &kestrike::bind::OwnerLock, nvme: &kestrike::bind::NvmeBinding) {
///     drop(kestrike::host::lab::lab_client(lock, nvme, 0));
/// }
/// ```
///
/// # Errors
///
/// In order, each as the text its caller prints to its operator, since no incarnation has begun and no open
/// line names it:
///
/// 2. A mapping the driver does not attach, with the text of the bound soak's own open, so a record whose
///    kind and identity state no ownership mechanism yields no client. Of a mapping that breaks several of
///    these, the refusal returned is the first of: a kind the driver does not attach; a volume ID that is
///    not a canonical `vol-` name, with the text `soak store: the mappings' volume ID`, which refuses a
///    spelling the driver's identity rule alone would take; a kind and serial whose identity row the driver
///    refuses for the volume; a namespace ID that names no single namespace; and a sector size and capacity
///    no attach accepts.
/// 3. A mappings record of the locked directory that does not read, that records no NVMe binding, or whose
///    NVMe binding differs from `nvme` in any field, so the binding judged equals the one that record holds
///    when the call reads it. Equal values do not show which bind or which boot produced `nvme`: the call
///    checks neither the record's instance nor its boot, so an equal binding of an earlier bind or of
///    another directory is admitted.
///
/// These three stand ahead of the store directory. Then, each with the soak store's
/// text: a state directory or a store directory the store's rule refuses; a store directory whose lock another
/// store value holds; a shard record or a watermark that does not load; a shard record absent while the
/// watermark holds its mark; and a watermark log that `Client::open` refuses.
#[cfg(kestrike_lab)]
pub fn lab_client<'l>(
    lock: &'l mut OwnerLock,
    nvme: &NvmeBinding,
    call_us: u64,
) -> Result<
    (
        &'l OwnerLock,
        Client<impl Store + Send + use<'l>, impl WatermarkLog + Send + use<'l>>,
        Named,
    ),
    String,
> {
    owner_client(lock, nvme, call_us)
}

#[cfg(any(test, kestrike_lab))]
fn servable(lock: &OwnerLock, nvme: &NvmeBinding) -> Result<(), String> {
    let single = reach(nvme);
    if single != Reach::Shared && !crate::storage::device::serves_kind(nvme.kind, nvme.pci) {
        let check = OpenReason::SingleReach(SingleReachCheck::Unsupplied);
        return Err(format!(
            "the mappings record kind {} on reach {single:?}, which this build's device acceptance does not serve: {check}",
            nvme.kind
        ));
    }
    attachable(nvme)?;
    let recorded = lock
        .mappings()
        .map_err(|error| format!("mappings: {error:?}"))?;
    if recorded.nvme.as_ref() != Some(nvme) {
        return Err(
            "soak store: the mappings of the locked state directory record another binding"
                .to_owned(),
        );
    }
    Ok(())
}

#[cfg(any(test, kestrike_lab))]
fn owner_client<'l>(
    lock: &'l mut OwnerLock,
    nvme: &NvmeBinding,
    call_us: u64,
) -> Result<
    (
        &'l OwnerLock,
        Client<impl Store + Send + use<'l>, impl WatermarkLog + Send + use<'l>>,
        Named,
    ),
    String,
> {
    let lock: &'l OwnerLock = lock;
    servable(lock, nvme)?;
    let (dir, owner) = store_dir(lock)?;
    let store = LocalStore::over(dir, owner).map_err(|error| format!("soak store: {error}"))?;
    let (log, _) = seeded(&store, &[shard_of(0)]).map_err(Unopened::text)?;
    let dir = log.dir.clone();
    let shard = Shard::new(SHARD).expect("nonzero shard");
    let host = Host::new(HOST).expect("nonzero host");
    let store = Paced::over(store, call_us);
    let client = Client::open(store, log).map_err(|error| unopened(error, &dir.shown()).text())?;
    Ok((lock, client, (shard, host, NAMESPACE)))
}

/// Owners share a single store at the drive's root. The root's `OwnerLock` must outlive `RangesStore<'l>`.
#[cfg(any(test, kestrike_lab))]
pub struct RangesStore<'l> {
    store: Shared,
    owners: u8,
    call_us: u64,
    _root: std::marker::PhantomData<&'l ()>,
}

#[cfg(kestrike_lab)]
pub type LabRangesStore<'l> = RangesStore<'l>;

#[cfg(any(test, kestrike_lab))]
impl<'l> RangesStore<'l> {
    pub fn of_one_owner(lock: &'l OwnerLock, nvme: &NvmeBinding) -> Result<Self, String> {
        servable(lock, nvme)?;
        Self::open(lock, 1)
    }

    pub fn open(root: &'l OwnerLock, owners: u8) -> Result<Self, String> {
        let (dir, owner) = store_dir(root)?;
        let shards: Vec<Shard> = (0..owners).map(shard_of).collect();
        let (store, _) = Shared::of_shards(dir, owner, &shards).map_err(Unopened::text)?;
        Ok(Self {
            store,
            owners,
            call_us: 0,
            _root: std::marker::PhantomData,
        })
    }

    pub fn paced(self, call_us: u64) -> Self {
        Self { call_us, ..self }
    }

    pub fn first_records(
        &self,
        ranges: &[(&str, Layout)],
        record: &Mappings,
    ) -> Result<(), String> {
        if ranges.len() != usize::from(self.owners) {
            return Err(format!(
                "soak store: {} ranges for {} owners",
                ranges.len(),
                self.owners
            ));
        }
        let unnamed = |what: &str| format!("soak store: {what:?} is no name that a record holds");
        let named = record.instance.as_str();
        let instance = InstanceId::new(named).ok_or_else(|| unnamed(named))?;
        let mapped = record.nvme.as_ref();
        let reach = mapped
            .map(reach)
            .ok_or("soak store: the mappings record no volume")?;
        let page_cap = u32::try_from(page_len(INTERVALS)).map_err(|error| error.to_string())?;
        let page_cap = NonZeroU32::new(page_cap).ok_or("soak store: a page of no length")?;
        let mut absent = Vec::new();
        for (owner, &(range, layout)) in (0..self.owners).zip(ranges) {
            let volume = VolumeId::new(range).ok_or_else(|| unnamed(range))?;
            let (mut client, (shard, ..)) = self.client(owner)?;
            match client.read::<ShardRecord>(Key::Shard(shard)) {
                Ok(read) => {
                    owned(read.value(), &volume, reach).map_err(Unopened::text)?;
                }
                Err(StoreError::Absent) => {
                    let record = first_record(shard, volume, reach, page_cap);
                    let own = (record.owner, ERA);
                    let first = first_volume((shard, volume), layout, own, Some(instance));
                    let left = match client.read::<VolumeRecord>(Key::Volume(volume)) {
                        Err(StoreError::Absent) => false,
                        Ok(read) if *read.value() == first => true,
                        Ok(_) => {
                            return Err(format!(
                                "soak store: shard {} is absent and {range} has a record that no first start of its range left; {RESTORE}",
                                shard.get()
                            ));
                        }
                        Err(error) => return Err(self.worded(error)),
                    };
                    absent.push((client, record, layout, left));
                }
                Err(error) => return Err(self.worded(error)),
            }
        }
        for (mut client, record, layout, left) in absent {
            let created = match left {
                true => client.create_shard(record).map_err(ReconcileError::Store),
                false => Reconciler::new(client).create_first(record, layout, ERA, Some(instance)),
            };
            created.map_err(|error| match error {
                ReconcileError::Store(error) => self.worded(error),
                error => format!(
                    "soak store: the first records of {}: {error:?}",
                    record.active.as_str()
                ),
            })?;
        }
        Ok(())
    }

    fn worded(&self, error: StoreError) -> String {
        self.store.with(|held| held.store.failed.worded(error))
    }

    pub fn client(
        &self,
        owner: u8,
    ) -> Result<
        (
            Client<impl Store + Send + use<'l>, impl WatermarkLog + Send + use<'l>>,
            Named,
        ),
        String,
    > {
        if owner >= self.owners {
            return Err(format!(
                "soak store: owner {owner} is none of the {} owners",
                self.owners
            ));
        }
        let shown = self.store.with(|held| held.store.dir.shown());
        let store = Paced::over(self.store.clone(), self.call_us);
        let client = Client::open(store, self.store.clone());
        let client = client.map_err(|error| unopened(error, &shown).text())?;
        let host = Host::new(HOST).expect("nonzero host");
        Ok((client, (shard_of(owner), host, NAMESPACE)))
    }
}

/// Whether `name` is the authority record or its staging entry, in any ASCII case, as a directory that folds
/// names by ASCII case resolves it. The state directory has no case folding, which no code checks, so the
/// spellings by ASCII case are a guard beyond that premise. A directory that gives a name a second spelling
/// by another rule, a short alias or a fold beyond ASCII, resolves spellings this does not tell and is
/// outside what a reset tells. A name that holds a byte outside ASCII is neither: [`staged_record`] reserves
/// such a name for staging through the bytes it drops, which keeps the record writer and the admission off
/// it, and a reset removes by the spellings its text lists and not by that wider reservation.
#[cfg(any(test, kestrike_lab))]
fn authority(name: &[u8]) -> bool {
    let record = staged_record(name).unwrap_or(name);
    name.is_ascii() && record.eq_ignore_ascii_case(AUTHORITY_NAME.as_bytes())
}

/// Whether `name` is one of the volume's local records in the state directory, in any ASCII case: the
/// authority record, its staging entry, a retained refusal or a single-reach hold.
#[cfg(any(test, kestrike_lab))]
fn local_record(name: &std::ffi::OsStr) -> bool {
    use std::os::unix::ffi::OsStrExt;
    let name = name.as_bytes();
    let retained = |prefix: &str| {
        (name.get(..prefix.len())).is_some_and(|head| head.eq_ignore_ascii_case(prefix.as_bytes()))
    };
    authority(name) || retained(REFUSAL_PREFIX) || retained(UNCONFIRMED_PREFIX)
}

/// The order a reset removes the store directory's entries in: the last one stands until the local records
/// are gone. The guard is told by a look and not by a spelling. `shard` and `watermark` are what the exact
/// names `shard-<SHARD>` and `watermark`, the two the next open reads, resolved to in the store directory:
/// the device and inode of each, or `None` where the name links nothing. `listed` holds the device and inode
/// of each entry of `names`, in their order. Where the shard record's name resolves, the entry it resolves to
/// goes last and the entry the watermark's name resolves to goes first: a shard record with no watermark is
/// a lost log, which the client refuses to open over whatever the watermark held, so that last entry guards
/// every cut behind the watermark's removal and ahead of its own. Where the shard record's name links nothing and the watermark's resolves, the
/// watermark's entry goes last. A watermark that holds the shard's mark is one the next open refuses, as
/// it did before the reset, and so is one that does not load; either stands until the reset's end. One that
/// loads and holds no mark keeps no refusal of its own: the next open takes such a store for a first run,
/// before the reset and behind a cut of it alike, where it refused the store for no other entry. A refusal
/// that rests on another entry, a second name of the watermark's file, a staging entry of the watermark's
/// that the open's sweep keeps, an entry its staging name resolves to under another spelling, an entry its
/// displaced name resolves to beside a watermark the open converts, a staging
/// entry the open's sweep keeps of a record a first run creates, an entry that record's staging name
/// resolves to under another spelling, or a first coverage page the create of the
/// shard refuses, is none this order
/// keeps, since it removes that entry ahead of the watermark: over
/// such a store [`emptied`] refuses the plan ahead of its first removal ([`unguarded`]). Where
/// neither name resolves, no entry guards anything and the entries keep the order they were listed in. Every
/// other entry goes between the first and the last, a file under another ASCII case of either name among
/// them: on a directory that does not fold case such a file is a stray that no open reads, and on one that
/// folds ASCII case the one listed spelling is the record, which the look resolves to. A reset that
/// stopped ahead of its first removal removed nothing.
///
/// # Errors
///
/// With no name moved: a name that resolves to an entry `listed` does not hold; and a name that resolves to
/// a file that two or more listed entries are, none of them under that name, where the listing does not tell
/// which entry the next open reads.
#[cfg(any(test, kestrike_lab))]
fn reset_order(
    names: &mut [std::ffi::OsString],
    listed: &[(u64, u64)],
    shard: Option<(u64, u64)>,
    watermark: Option<(u64, u64)>,
) -> Result<(), String> {
    // The place of the listed entry that the exact name `own` resolves to, where its look found `file`.
    let told = |own: &str, file: Option<(u64, u64)>| {
        let Some(file) = file else { return Ok(None) };
        let held: Vec<usize> = (0..names.len()).filter(|at| listed[*at] == file).collect();
        match held[..] {
            [at] => Ok(Some(at)),
            [] => Err(format!(
                "soak store: the name {own:?} resolves to an entry that the store directory's listing does not hold, and nothing is removed"
            )),
            _ => match held.iter().find(|at| names[**at] == own) {
                Some(at) => Ok(Some(*at)),
                None => {
                    let entries: Vec<_> = held.iter().map(|at| &names[*at]).collect();
                    Err(format!(
                        "soak store: the name {own:?} resolves to one file that the entries {entries:?} all are, none of them under that name, and nothing is removed"
                    ))
                }
            },
        }
    };
    let shard = told(&format!("shard-{SHARD}"), shard)?;
    let watermark = told("watermark", watermark)?;
    let (first, guard) = match shard {
        Some(_) => (watermark, shard),
        None => (None, watermark),
    };
    let mut ranked: Vec<(u8, std::ffi::OsString)> = (names.iter().enumerate())
        .map(|(at, name)| match (Some(at) == guard, Some(at) == first) {
            (true, _) => (2, name.clone()),
            (false, true) => (0, name.clone()),
            (false, false) => (1, name.clone()),
        })
        .collect();
    ranked.sort_by_key(|(rank, _)| *rank);
    for (name, (_, ranked)) in names.iter_mut().zip(ranked) {
        *name = ranked;
    }
    Ok(())
}

/// The refusal of a reset's plan over a store with no shard record, ahead of its first removal. With no
/// shard record the store's last entry is the watermark, which stands until the local records are gone and
/// so keeps every refusal of the next open that rests on the watermark's own file: one that holds the
/// absent shard's mark, and one that does not load. The look reads seven refusals of the next open that rest
/// on another entry,
/// which the plan removes ahead of the local records or among them: a second name of the watermark's file,
/// in the store directory or under a local record's name, for which the client refuses to open over the
/// watermark; a staging entry of the watermark's that the sweep of that open keeps (the look's
/// `staging_kept`), for
/// which the open refuses the store; an entry that the watermark's exact staging name
/// resolves to and that the listing holds under another spelling, which a record of the watermark cannot
/// stage over; an entry that the watermark's displaced name resolves to beside a watermark of another
/// format than this build writes, over which the conversion that open makes of the watermark refuses; a
/// staging entry that the sweep of the store's records keeps under the exact staging name of
/// a record a first run creates (the look's `stage_kept`), the shard record's, and the first coverage
/// page's where no page stands, over which the create of that record answers `Unknown`; an entry that the
/// exact staging name of such a record resolves to and that the listing holds under another spelling, which
/// that sweep does not remove and over which that create answers `Unknown` as well; and a first
/// coverage page that the session's create
/// of the shard refuses, which is one the
/// store does not open for reading and writing, as the create opens it, or does not load, its owner, its
/// mode and its link count among what the load reads, or one that is
/// not empty at its first version. A reset that stopped behind the removal of such an entry would leave a
/// store that the next open takes for a first run, beside the local records the reset had not reached. So
/// the plan is refused where it would remove the only reason of such a refusal:
///
/// - an entry the plan removes is the watermark's file under a second name, whatever the watermark holds:
///   an entry of `stored`, the store directory's listed names with the device and inode of each, other than
///   the one under the watermark's exact name, or one of `recorded`, the local records with theirs;
/// - or the watermark keeps no refusal of its own, since none stands or the one that stands has no name
///   beside its own and holds no mark of the shard where it loads, and an entry of `stored` is a staging
///   entry of the watermark's that the open's sweep keeps, or the watermark's staging name resolves to an
///   entry listed under another spelling, or the watermark is one the open converts and its displaced name
///   resolves to an entry, or the store's sweep keeps the staging entry of the shard record
///   or, with no page standing, of the first coverage page, or that record's staging name resolves to an
///   entry listed under another spelling, or the first coverage page is one the create
///   refuses.
///
/// The watermark is read by the log's own load, which sweeps no staging entry: the look unlinks nothing,
/// and a refusal of a staging entry is none of the watermark's file. A watermark does not load, as a refusal
/// of its own file, where that load returns `InvalidData`, the kind that states what the file is and holds;
/// the lookup of the user the log runs as returns no such kind. Any other error of the load is one the look
/// cannot tell to last: a failed lookup does not, and an open refused for the file's mode does. Either way it
/// keeps no plan, and the look goes on to the checks below as over a watermark that keeps no refusal of its
/// own, so where such an error lasts the look errs toward refusing a plan.
///
/// Beside an entry at the watermark's displaced name the look reads the watermark a second time, to hold
/// the entry to the watermark's marks ([`FileLog::clears`]). A read that fails shows nothing to hold the
/// entry to: where the first read or the second failed, the look refuses the plan with the line of a
/// watermark whose read failed, which holds that read's own error and gives no step for the entry, whatever
/// the other read returned.
/// `NotFound` reports a missing or replaced log. `InvalidData` reports a placement failure when it carries `Misplaced`; its other causes describe failures to load the log.
/// The look preserves all entries and refuses the plan when the watermark's pin, its load, or a staged watermark's judgment returns a placement failure.
///
/// The watermark's writer stages under one exact name, which the directory resolves, so the look resolves
/// that name through the held directory as well. Where it resolves to an entry that the listing does not
/// hold under that name, as on a directory that equates names by a rule the look's scan does not read, the
/// writer's link of its staging name meets that entry and the plan is refused; so it is where that look
/// fails otherwise than by finding nothing. The entry is told by its device and inode alone: the look claims
/// nothing of a directory's rule of equal names.
///
/// The look writes nothing: it seeds no watermark, runs no open of a client and creates or bumps
/// no record. The page is judged through the open for reading and writing that the session's create makes
/// of a page that stands, with nothing written through it, and then as the store's load and the client's
/// check of a page it finds judge it,
/// through `store`; `watermark` is the device and inode the watermark's name resolved to.
///
/// # Errors
///
/// As a line for the operator, with nothing removed: the entry the open refuses the store for, and the
/// step that lets a reset run.
#[cfg(any(test, kestrike_lab))]
fn unguarded(
    store: &LocalStore,
    watermark: Option<(u64, u64)>,
    stored: (&[std::ffi::OsString], &[(u64, u64)]),
    recorded: &[(std::ffi::OsString, (u64, u64))],
) -> Result<(), String> {
    use std::os::unix::ffi::OsStrExt;

    use crate::failover::records::{CoveragePage, Record};

    /// Whether `name`, an entry of the store directory, is a staging entry of the watermark's that the sweep
    /// of the next open keeps ([`FileLog::swept`]), causing that open to refuse the store
    /// ([`HeldLog::in_dir`]). `loads` is whether the log's load returned a watermark at this look.
    /// The look opens the entry for reading alone: it unlinks nothing and syncs nothing.
    ///
    /// The sweep removes the entry under the log's exact staging name that is a file of the sweep's user with
    /// one link, a length at most that of the longest log file, and contents that are empty, an unmarked
    /// watermark beside a log whose load succeeds or whose error `LogReading::of` classifies as `Known`, or a
    /// watermark with marks beside a log that loads and, for a converted stage, holds the same marks in the same
    /// slot count. The sweep keeps every other entry
    /// whose name reads as a staging name of the log's, another spelling of it among them. The look holds the
    /// entry's user to the user of the store's records and counts an entry it cannot read as kept. It syncs
    /// nothing: the look counts a marked entry that the adjacent log accounts for as removed, and the sweep keeps the
    /// entry behind a failed sync of the log. A failed sync is reported once and is no state of an entry, so,
    /// like an error of the log's load other than `InvalidData`, it keeps no plan. In every other difference
    /// from the sweep the look refuses a plan.
    /// [`FileLog::judged`] tells the sweep and the look whether the adjacent log accounts for the marks of an entry.
    /// Before the sweep removes a marked entry, the sweep writes the log's bytes back and syncs the log.
    /// The look counts a marked entry as removed only where `loads` is true.
    fn staging_kept(
        store: &LocalStore,
        (name, listed): (&std::ffi::OsStr, (u64, u64)),
        loads: bool,
    ) -> Result<Staging, String> {
        let log = |record: &[u8]| record.eq_ignore_ascii_case(b"watermark");
        if !staged_record(name.as_bytes()).is_some_and(log) {
            return Ok(Staging {
                kept: false,
                nonempty: false,
            });
        }
        if name.as_bytes().strip_suffix(STAGING_SUFFIX.as_bytes()) != Some(&b"watermark"[..]) {
            return Ok(Staging {
                kept: true,
                nonempty: false,
            });
        }
        let own = |entry: &std::fs::Metadata| entry.nlink() == 1 && entry.uid() == store.owner;
        let opened = store.held.regular_placed(OsStr::new(name), false);
        if let Err(error) = &opened
            && Misplaced::of(error).is_some()
        {
            return Err(unheld(error));
        }
        if let Ok(file) = &opened
            && let Ok(entry) = file.metadata()
            && (entry.dev(), entry.ino()) != listed
        {
            return Err(changed(name));
        }
        let read = opened.and_then(|file| FileLog::staged_bytes(&file, own));
        let nonempty = !read.as_ref().is_ok_and(Vec::is_empty);
        let judged = read.and_then(|bytes| match bytes.is_empty() {
            true => Ok(Some(None)),
            false => FileLog::in_dir(store.dir.0.as_fd(), "watermark")?.judged(
                store.dir.0.as_fd(),
                bytes,
                true,
            ),
        });
        match judged {
            Err(error) if Misplaced::of(&error).is_some() => Err(unplaced(&error)),
            judged => {
                let removed =
                    judged.is_ok_and(|judged| judged.is_some_and(|log| log.is_none() || loads));
                Ok(Staging {
                    kept: !removed,
                    nonempty,
                })
            }
        }
    }

    struct Staging {
        kept: bool,
        nonempty: bool,
    }

    fn unplaced(error: &io::Error) -> String {
        format!(
            "soak store: the watermark's file cannot be held to the store directory's mount, and nothing is removed: {}",
            worded(error)
        )
    }

    fn unheld(error: &io::Error) -> String {
        format!(
            "soak store: an entry of the store directory cannot be held to the directory's mount, and nothing is removed: {}",
            worded(error)
        )
    }

    fn changed(name: &std::ffi::OsStr) -> String {
        format!(
            "soak store: the entry {name:?} is another file than the one the reset listed under that name, and nothing is removed"
        )
    }

    /// The staging name of the store record `record`, where the store directory holds an entry under it that
    /// the sweep of the store's records keeps ([`LocalStore::swept`]): a create of that record cannot link
    /// its staging name over such an entry and answers `Unknown`. The judgment is that sweep's, by the proof
    /// of its family, with nothing unlinked: the sweep removes the entry that is a file of the store's user
    /// with one link, no longer than a staged record, and that is empty or a whole staged record of that
    /// name. The look counts an entry it cannot open or read as kept. The sweep removes an entry under the
    /// exact staging name alone, and an entry under another spelling of it stands behind the sweep whatever
    /// it holds, so the look counts the entry the name resolves to as kept unless the store directory's
    /// listing, `names` with the device and inode of each in `listed`, holds the opened file's device and
    /// inode under exactly that name.
    fn stage_kept(
        store: &LocalStore,
        record: &str,
        (names, listed): (&[std::ffi::OsString], &[(u64, u64)]),
    ) -> io::Result<Option<String>> {
        let family = KEYED_RECORD;
        let name = format!("{record}{STAGING_SUFFIX}");
        let file = match (store.held).regular_placed(OsStr::new(&name), false) {
            Err(error) if error.kind() == io::ErrorKind::NotFound => return Ok(None),
            Err(error) if Misplaced::of(&error).is_some() => return Err(error),
            Err(_) => return Ok(Some(name)),
            Ok(file) => file,
        };
        let removed = file.metadata().and_then(|entry| {
            let opened = (entry.dev(), entry.ino());
            let exact =
                |(held, at): (&std::ffi::OsString, &(u64, u64))| **held == *name && *at == opened;
            let spelled = names.iter().zip(listed).any(exact);
            let own = entry.uid() == store.owner && entry.nlink() == 1;
            let whole = spelled && own && entry.len() <= family.bound;
            Ok(whole && (entry.len() == 0 || (family.whole)(record.as_bytes(), &file)?))
        });
        Ok((!removed.unwrap_or(false)).then_some(name))
    }

    let stopped = "a reset that stopped behind its removal would leave a store the next open takes for a first run beside the volume's local records, so nothing is removed";
    let entry = watermark.map(|_| -> io::Result<(File, std::fs::Metadata, FileLog)> {
        let log = FileLog::in_dir(store.dir.0.as_fd(), "watermark")?;
        let pinned = log.pinned()?;
        let held = pinned.metadata()?;
        Ok((pinned, held, log))
    });
    let entry = match entry {
        None => None,
        Some(Ok(entry)) => Some(entry),
        Some(Err(error)) if Misplaced::of(&error).is_some() => return Err(unplaced(&error)),
        Some(Err(error)) => {
            return Err(format!(
                "soak store: the watermark's entry cannot be read, and nothing is removed: {error}"
            ));
        }
    };
    let held = entry.as_ref().map(|(_, held, _)| held);
    if let Some(held) = held
        && !stored.1.contains(&(held.dev(), held.ino()))
    {
        return Err(changed(OsStr::new("watermark")));
    }
    let second = held.and_then(|held| {
        let file = (held.dev(), held.ino());
        let (names, listed) = stored;
        let stored = (names.iter().zip(listed))
            .find(|(name, entry)| **entry == file && **name != *"watermark")
            .map(|(name, _)| format!("the entry {name:?} of the store directory"));
        let record = (recorded.iter())
            .find(|(_, entry)| *entry == file)
            .map(|(name, _)| format!("the entry {name:?} of the state directory"));
        stored.or(record)
    });
    if let Some(second) = second {
        return Err(format!(
            "soak store: with no shard record the next open refuses this store for {second}, a second name of the watermark's file; {stopped}: remove the watermark's other names, which `find -samefile` lists on its mount, and run the reset again"
        ));
    }
    match VolumeLabel::read(&store.dir, store.owner) {
        Ok(None | Some(StoreLabel::Nothing)) => {}
        Ok(Some(_)) => {
            return Err(format!(
                "soak store: with no shard record the next open refuses this store for its label record, which names a format; {stopped}: {RESTORE}"
            ));
        }
        Err(error) => {
            return Err(format!(
                "soak store: the label record cannot be read, and nothing is removed: {}",
                worded(&error)
            ));
        }
    }
    let shard = Shard::new(SHARD).expect("nonzero shard");
    // What the log's own load makes of the watermark's file, with no sweep of the staging entries beside it:
    // whether the watermark it returns holds the absent shard's mark, or the load's error. The decoded marks
    // end with this statement, so they do not stand beside a staged file's bytes and decode below.
    let loaded = entry.as_ref().map(|(pinned, _, log)| {
        FileLog::user()
            .and_then(|owner| log.loaded(pinned, owner))
            .map(|mark| mark.shard_mark(shard).is_some())
    });
    let reading = match &loaded {
        Some(Err(error)) => Some((LogReading::of(error), error)),
        _ => None,
    };
    if let Some((LogReading::Misplaced, error)) = reading {
        return Err(unplaced(error));
    }
    // Whether the watermark's own file keeps a refusal to the reset's end: a name of it outside what the
    // plan removes, the absent shard's mark, or a file the load refuses for what it is and holds.
    let kept = loaded.as_ref().is_some_and(|loaded| {
        held.is_some_and(|held| held.nlink() > 1)
            || match loaded {
                Ok(marked) => *marked,
                Err(error) => {
                    error.kind() == io::ErrorKind::InvalidData
                        && matches!(reading, Some((LogReading::Known, _)))
                }
            }
    });
    // The line where a read of the watermark told nothing this build holds `entry` to: `cause` where the
    // file states a version this build does not read, and the read's own `error` otherwise.
    let unjudged = |cause: Option<crate::storage::store::UnreadFormat>,
                    error: &io::Error,
                    entry: &str| match cause {
        Some(cause) => format!(
            "soak store: watermark: {cause}; with no shard record {entry} is for a build that reads that version to judge; {stopped}: keep both files in place, start no owner over the store, and run the reset of a lab build that reads that version"
        ),
        None => format!(
            "soak store: the watermark's read failed and told no format version: {error}; with no shard record {entry} may be for another build to judge, so nothing is removed: keep both files in place, start no owner over the store, and run the reset again once the watermark reads"
        ),
    };
    let held_back = |entry: &str| match reading {
        Some((LogReading::Unread(cause), error)) => Some(unjudged(Some(cause), error, entry)),
        Some((LogReading::Failed, error)) => Some(unjudged(None, error, entry)),
        _ => None,
    };
    let staging_entry =
        |name: &std::ffi::OsStr| format!("the staging entry {name:?} of the watermark");
    if kept && held_back("").is_none() {
        return Ok(());
    }
    let loads = matches!(loaded, Some(Ok(_)));
    for (name, listed) in stored.0.iter().zip(stored.1) {
        let Staging {
            kept: staged,
            nonempty,
        } = staging_kept(store, (name, *listed), loads)?;
        if (staged || nonempty)
            && let Some(line) = held_back(&staging_entry(name))
        {
            return Err(line);
        }
        if staged {
            return Err(format!(
                "soak store: with no shard record the next open refuses this store for the staging entry {name:?} of its watermark, which the sweep of that open keeps; {stopped}: remove that entry, with no owner started over the store meanwhile, and run the reset again"
            ));
        }
    }
    // The watermark's exact staging name, looked up through the held directory as the reset looks up the two
    // names the next open reads. A directory can resolve that name to an entry it lists under another
    // spelling, by a rule of equal names that the scan above does not read, and the writer's link of its
    // staging name then meets that entry. The entry the name resolves to is told by its device and inode.
    let staging = format!("watermark{STAGING_SUFFIX}");
    match step(RecordStep::Probe, || {
        store.held.link_metadata(OsStr::new(&staging))
    }) {
        Err(error) if error.kind() == io::ErrorKind::NotFound => {}
        Ok(entry) => {
            let file = (entry.dev(), entry.ino());
            let (names, listed) = stored;
            let exact = |(name, entry): (&std::ffi::OsString, &(u64, u64))| {
                **name == *staging && *entry == file
            };
            if !names.iter().zip(listed).any(exact) {
                return Err(held_back(&staging_entry(staging.as_ref())).unwrap_or_else(|| format!(
                    "soak store: with no shard record the staging name {staging:?} of the watermark resolves to an entry that the store directory lists under no such name, over which the next open cannot stage a record of the watermark; {stopped}: remove that entry, with no owner started over the store meanwhile, and run the reset again"
                )));
            }
        }
        Err(error) => {
            return Err(format!(
                "soak store: the staging name {staging:?} of the watermark cannot be looked up in the store directory, and nothing is removed: {error}"
            ));
        }
    }
    let displaced = format!("watermark{DISPLACED_SUFFIX}");
    match step(RecordStep::Probe, || {
        store.held.link_metadata(OsStr::new(&displaced))
    }) {
        Err(error) if error.kind() == io::ErrorKind::NotFound => {}
        Ok(_) => {
            let named = format!(
                "the entry that the displaced name {displaced:?} of the watermark resolves to"
            );
            // The entry is held to the watermark's marks, which the reset reads a second time below. Where
            // the look's first read failed, or the second does, no read shows what the entry is held to:
            // the reset removes nothing and tells no move of the entry, whatever the other read returned.
            if let Some(line) = held_back(&named) {
                return Err(line);
            }
            let copied = || -> io::Result<Option<(u64, u64)>> {
                let owner = FileLog::user()?;
                match &entry {
                    Some((pinned, _, log)) => {
                        let (live, format) = log.versioned(pinned, owner)?;
                        Ok(log.clears(&live, format, owner))
                    }
                    None => Ok(FileLog::in_dir(store.dir.0.as_fd(), "watermark")?.clears(
                        &Watermark::default(),
                        crate::storage::store::WATERMARK_FORMAT,
                        owner,
                    )),
                }
            };
            let copy = match copied() {
                Ok(copy) => copy,
                Err(error) if Misplaced::of(&error).is_some() => return Err(unplaced(&error)),
                Err(error) => {
                    let cause = match LogReading::of(&error) {
                        LogReading::Unread(cause) => Some(cause),
                        _ => None,
                    };
                    return Err(unjudged(cause, &error, &named));
                }
            };
            if copy.is_none() {
                return Err(format!(
                    "soak store: with no shard record the next open refuses this store for the entry that the displaced name {displaced:?} of its watermark resolves to, over which the reload of the watermark refuses; {stopped}: with no owner started over the store, and only where the watermark is the file the store's owner last wrote and holds every mark that owner raised, rename that entry to an unused name on the store's file system, outside the store directory and in a place this reset does not empty, sync the store directory and the directory of the new name, and run the reset again; where that is not shown, keep both files"
                ));
            }
            let (names, listed) = stored;
            let exact = |(name, entry): (&std::ffi::OsString, &(u64, u64))| {
                **name == *displaced && Some(*entry) == copy
            };
            if !names.iter().zip(listed).any(exact) {
                return Err(changed(displaced.as_ref()));
            }
        }
        Err(error) => {
            return Err(format!(
                "soak store: the displaced name {displaced:?} of the watermark cannot be looked up in the store directory, and nothing is removed: {error}"
            ));
        }
    }
    if kept {
        return Ok(());
    }
    // A first run stages the shard record, which is absent here, and a first coverage page that is absent or empty at
    // its first version.
    let staged = |key: Key| match stage_kept(store, &name_of(&key), stored) {
        Err(error) => Err(unheld(&error)),
        Ok(None) => Ok(()),
        Ok(Some(name)) => Err(format!(
            "soak store: with no shard record the next open refuses this store for the staging entry {name:?} of a record its first run creates or publishes again, which the sweep of that open keeps; {stopped}: remove that entry, with no owner started over the store meanwhile, and run the reset again"
        )),
    };
    staged(Key::Shard(shard))?;
    let page = record_name(&Key::Page(shard, 0));
    // The page as the create of the shard opens it, for reading and writing: a page that takes no such open
    // is one the create refuses, whatever a read of it returns. The look writes nothing through the open.
    let opened = store.open(&page, true);
    if let Ok(Some(file)) = &opened
        && let Ok(entry) = file.metadata()
    {
        let at = (entry.dev(), entry.ino());
        let (names, listed) = stored;
        if !(names.iter().zip(listed)).any(|(name, held)| *name == page && *held == at) {
            return Err(changed(&page));
        }
    }
    let opened = opened.and_then(|file| {
        file.map(|file| current(&file).map(|(_, item)| item))
            .transpose()
    });
    let removal =
        "remove that page, with no owner started over the store meanwhile, and run the reset again";
    let unread = "the failed open or read shows nothing of what the page holds: keep the page, end what refused the open, and run the reset again";
    let denied = "the refused open shows nothing of what the page holds: where the page's own mode or attributes refuse the open, remove that page, with no owner started over the store meanwhile; otherwise keep the page and end what refused the open; then run the reset again";
    let (refused, act) = match opened {
        Ok(None) => return staged(Key::Page(shard, 0)),
        Ok(Some(Item { version, value })) => {
            let empty = CoveragePage::decode(&value).is_ok_and(|page| page.blank());
            if version == Version::FIRST && empty {
                return staged(Key::Page(shard, 0));
            }
            (
                "it is no empty page at its first version".to_owned(),
                removal,
            )
        }
        Err(error) if Misplaced::of(&error).is_some() => return Err(unheld(&error)),
        Err(error) => {
            let act = match error.kind() {
                io::ErrorKind::InvalidData => removal,
                io::ErrorKind::PermissionDenied => denied,
                _ => unread,
            };
            let refused =
                format!("the store does not open it for writing or does not load it: {error}");
            (refused, act)
        }
    };
    let name = page.to_string_lossy();
    Err(format!(
        "soak store: with no shard record the next open refuses this store for its first coverage page {name:?}, which the create of the shard does not take ({refused}); {stopped}: {act}"
    ))
}

/// Empties the volume's records under the locked state directory, for the start of a lab cycle. In order,
/// behind the sync of the state directory that [`store_dir`] makes: a look at each of the two names the next
/// open reads, the shard record's and the watermark's, in the store directory, by which [`reset_order`]
/// tells the entry that stands last; the records of the store directory but
/// the last of [`reset_order`], with a sync of the store directory behind the first; the authority record and
/// its staging entry ([`authority`]), each with a sync of the state directory; a look at the authority
/// record's name, behind which the reset goes on only where the name links nothing; the refusals and holds
/// that were retained for the record ([`local_record`]), each with its sync; a sync of the store directory
/// and the removal of its last entry; and a sync of the store directory at the reset's end, whatever this
/// run removed, so a reset over an empty store directory reaches the sync an earlier one stopped ahead of.
/// Where the store's shard record stands it is that last entry and the watermark is the first to go: a
/// reset that stopped behind its first removal and ahead of its last leaves a shard record with no
/// watermark, which the next open refuses as a lost log, until a reset completes. A reset that stopped at
/// its first removal removed nothing, and the next open takes the store as it took it before the reset.
/// Where no shard record stands the last entry is
/// the watermark, which keeps the refusals of the next open that rest on its own file: one that holds the
/// shard's mark, and one that does not load, are refused by the next open as they were before the reset,
/// behind every cut. One that loads and holds no mark, or a store with no watermark, keeps no refusal of
/// its own: the next open takes such a store for a first run, before the reset and behind a cut of it alike,
/// where it refused the store for no other entry. Where it refused the store for another entry, a second
/// name of the watermark's file in the store directory or among the local records, a staging entry of the
/// watermark's that the open's sweep keeps, an entry the watermark's staging name resolves to under another
/// spelling, an entry the watermark's displaced name resolves to beside a watermark the open converts, a
/// staging entry the store's sweep keeps of a record a first run creates, an entry that record's
/// staging name resolves to under another spelling, or a first coverage
/// page that the create of the shard refuses, the reset's order would remove that entry ahead of the
/// local records or among them, and a reset that stopped behind it would leave a store the open takes for
/// a first run beside the local records it had not reached: over such a store the reset reads, ahead of its
/// first removal, whether its plan would remove the only reason of that refusal, and where it would it
/// refuses and removes nothing ([`unguarded`]), with a line that names the entry and the step that lets a
/// reset run. Which entry is the shard record or the
/// watermark is told as the open tells it, by the exact name: the reset looks each name up through the held
/// store directory with no link followed, and the entry that stands last is the listed one with the device
/// and inode that look read, so a file under another ASCII case of a record's name, which no open reads on a
/// directory that does not fold case, goes ahead of it with the other entries. It keeps the host key,
/// the assignment, the mappings, the mark of the boot and every other entry but the spellings of a local
/// record's name, and it
/// seeds nothing: the store directory stands empty
/// behind it, created where it was absent as every open of the store creates it. A local record is told by
/// its name alone ([`local_record`]): on a state directory that does not fold case, the reset also removes
/// the regular files whose names are an ASCII-case spelling of the authority record's name or a staged
/// spelling of it (the staging suffix in any ASCII case, with a trailing period behind it among them), or
/// that open with a retained record's prefix in any ASCII case. No writer of the owner's
/// makes such a name, the admission refuses the configuration and the key file under each, and only the
/// directory's user or root can place one. A name that holds a byte outside ASCII is no spelling of the
/// authority record's name or of its staged name, whatever the record writer's reservation of staging
/// names makes of it, and a file under one stands behind a reset. A sync answers for the
/// removals of its own run: it proves nothing of a removal whose sync an earlier run reported as failed,
/// which the next mount of the file system shows.
/// It removes records alone: ahead of the first removal each entry of the store directory and each local
/// record is read in its own directory with no link followed, and one that is no regular file, a link an
/// operator placed under a record's name among them, ends the reset with every entry as it stood.
/// It removes no file of `kept` under another name: each of those entries is compared, by its device and
/// inode numbers, with each file of `kept`, which a caller names by what it is, and one that is such a file
/// ends the reset with every entry as it stood and a line that names the entry and the file. A second name
/// of a file, as a hard link or a file system's alias gives one, is told by those numbers whatever its
/// spelling. Each removal checks whether the name refers to the pinned file before unlinking. If the lookup
/// finds a different file, the reset stops before unlinking the name. The lookup and the unlink are separate
/// calls.
/// `owners` holds the lock of each `owner.<k>` of a store that several owners share, in their order: the local records
/// of each go by the same rules behind the locked directory's own, and an error there opens with the owner.
/// Returns the count of entries removed.
///
/// # Errors
///
/// As text for the caller's operator, each with what stands behind it: the failures of [`store_dir`]; with
/// nothing removed, the listing's error and an entry of the store directory that cannot be read, is no
/// regular file or is a file of `kept`, and then the same of the state directory's listing and of its local records; then,
/// still with nothing removed, a look at the shard record's name or at the watermark's that fails otherwise
/// than by finding nothing, over a store with no shard record the refusal of a plan that would remove the
/// only reason for which the next open refuses the store ([`unguarded`]), and the two refusals of
/// [`reset_order`]; then the
/// first error of a removal or of a directory's sync, with the entries behind it in
/// place, which a further reset removes; and an authority record's name that still links an entry, or that
/// cannot be read, behind the record's removal, with what was retained for the record and the store's last
/// entry in place: a directory that folds names in another way than ASCII case could leave such an entry.
#[cfg(any(test, kestrike_lab))]
pub(crate) fn emptied_with(
    lock: &mut OwnerLock,
    owners: &[&OwnerLock],
    kept: &[((u64, u64), &str)],
) -> Result<usize, String> {
    // The file of `kept` that an entry is, by the numbers its metadata reads.
    let kept_as = |entry: &std::fs::Metadata| {
        let entry = (entry.dev(), entry.ino());
        (kept.iter()).find_map(|(file, what)| (*file == entry).then_some(*what))
    };
    let (dir, owner) = store_dir(lock)?;
    let held = dir.held().map_err(|error| {
        format!("soak store: the store directory cannot be held for the reset's read of its entries, and nothing is removed: {error}")
    })?;
    let mut names = dir.names().map_err(|error| {
        format!("soak store: the store directory cannot be listed, and nothing is removed: {error}")
    })?;
    // The device and inode of each entry, in the listing's order, by which the reset's order tells its guard.
    let mut listed = Vec::with_capacity(names.len());
    let mut judged = std::collections::BTreeMap::new();
    for name in &names {
        let pinned = held.placed(name);
        let read = pinned.and_then(|pinned| Ok((pinned.metadata()?, pinned)));
        let (entry, pinned) = read.map_err(|error| match Misplaced::of(&error) {
            Some(_) => format!(
                "soak store: the entry {name:?} cannot be held to the store directory's mount, and nothing is removed: {}",
                worded(&error)
            ),
            None => format!(
                "soak store: the entry {name:?} cannot be read, and nothing is removed: {error}"
            ),
        })?;
        if !entry.file_type().is_file() {
            return Err(format!(
                "soak store: the entry {name:?} of the store directory is no regular file, and a reset removes records alone"
            ));
        }
        if let Some(what) = kept_as(&entry) {
            return Err(format!(
                "soak store: the entry {name:?} of the store directory is {what} under another name, which a reset keeps; nothing is removed"
            ));
        }
        listed.push((entry.dev(), entry.ino()));
        judged.insert(name.clone(), pinned);
    }
    // The local records are read ahead of the first removal, each through the held directory with no link
    // followed.
    let state = lock.directory();
    let mut recorded = Vec::new();
    let mut local = vec![LocalRecords::read(state, &kept_as, &mut recorded)?];
    for (at, owner) in owners.iter().enumerate() {
        let read = LocalRecords::read(owner.directory(), &kept_as, &mut recorded);
        local.push(of_owner(at + 1, read)?);
    }
    // What each of the two names the next open reads resolves to: a look through the held store directory
    // with no link followed, as the entries were read.
    let resolved = |own: &str| match step(RecordStep::Probe, || held.link_metadata(OsStr::new(own)))
    {
        Ok(entry) => Ok(Some((entry.dev(), entry.ino()))),
        Err(error) if error.kind() == io::ErrorKind::NotFound => Ok(None),
        Err(error) => Err(format!(
            "soak store: the name {own:?} cannot be looked up in the store directory, and nothing is removed: {error}"
        )),
    };
    let shard = resolved(&format!("shard-{SHARD}"))?;
    let watermark = resolved("watermark")?;
    LocalStore::open_in(&held, owner, OsStr::new(LABEL), false).map_err(|error| {
        format!(
            "soak store: the label record is not one a reset removes, and nothing is removed: {}",
            worded(&error)
        )
    })?;
    if shard.is_none() {
        let store = LocalStore::over(dir.clone(), owner).map_err(|error| {
            format!("soak store: the store directory's lock is not free for a reset's read of it, and nothing is removed: {error}")
        })?;
        unguarded(&store, watermark, (&names[..], &listed[..]), &recorded)?;
    }
    reset_order(&mut names, &listed, shard, watermark)?;
    let synced = || {
        Mappings::sync_in(&held).map_err(|error| {
            format!(
                "soak store: the store directory's sync failed, so a removal ahead of it is unconfirmed; a further reset removes what stands and proves nothing of a removal whose sync failed, which the next mount of the file system shows: {error}"
            )
        })
    };
    let unlinked = |name: &std::ffi::OsString| {
        pinned_unlink(&held, name, &judged[name]).map_err(|error| {
            format!(
                "soak store: the entry {name:?} is not removed, and a further reset removes it and the entries behind it: {error}"
            )
        })
    };
    let (guard, ahead) = match names.split_last() {
        Some((guard, ahead)) => (Some(guard), ahead),
        None => (None, &names[..]),
    };
    for (at, name) in ahead.iter().enumerate() {
        unlinked(name)?;
        if at == 0 {
            synced()?;
        }
    }
    let mut removed = ahead.len();
    // What stands of the store while the local records go.
    let stands = match guard {
        Some(guard) => format!("the store's last entry {guard:?} stands"),
        None => "the store directory is empty".to_owned(),
    };
    // The authority record goes ahead of what was retained for it, so no cut leaves an authority record
    // without its refusal or its hold, and the retained refusals and holds go only behind a look that finds
    // the record's name linking nothing: a look that finds an entry, or that fails otherwise, leaves them and
    // the store's last entry standing.
    for (at, local) in local.iter().enumerate() {
        removed += of_owner(at, local.removed(&stands))?;
    }
    if let Some(guard) = guard {
        // Every removal ahead of the last entry is on the medium before that entry goes.
        synced()?;
        unlinked(guard)?;
        removed += 1;
    }
    // The sync at the reset's end runs whatever this run removed, so a reset over an empty store directory
    // reaches the sync an earlier one stopped ahead of.
    synced()?;
    Ok(removed)
}

#[cfg(test)]
pub(crate) fn emptied(lock: &mut OwnerLock, kept: &[((u64, u64), &str)]) -> Result<usize, String> {
    emptied_with(lock, &[], kept)
}

#[cfg(any(test, kestrike_lab))]
fn pinned_unlink(
    directory: &crate::bind::HeldDirectory,
    name: &std::ffi::OsStr,
    pinned: &File,
) -> io::Result<()> {
    step(RecordStep::Unlink, || {
        match directory.links(name, pinned)? {
            true => directory.unlink(name),
            false => Err(io::Error::other(
                "its name links another file than the one pinned",
            )),
        }
    })
}

#[cfg(any(test, kestrike_lab))]
type KeptAs<'k> = dyn Fn(&std::fs::Metadata) -> Option<&'k str> + 'k;

#[cfg(any(test, kestrike_lab))]
type Recorded = (std::ffi::OsString, (u64, u64));

#[cfg(any(test, kestrike_lab))]
struct LocalRecords<'d> {
    state: &'d crate::bind::HeldDirectory,
    records: Vec<std::ffi::OsString>,
    retained: Vec<std::ffi::OsString>,
    judged: std::collections::BTreeMap<std::ffi::OsString, File>,
}

#[cfg(any(test, kestrike_lab))]
impl<'d> LocalRecords<'d> {
    fn read(
        state: &'d crate::bind::HeldDirectory,
        kept_as: &KeptAs<'_>,
        recorded: &mut Vec<Recorded>,
    ) -> Result<Self, String> {
        use std::os::unix::ffi::OsStrExt;

        let mut local = state.names().map_err(|error| {
            format!(
                "local records: the state directory cannot be listed, and nothing is removed: {error}"
            )
        })?;
        local.retain(|name| local_record(name));
        let mut judged = std::collections::BTreeMap::new();
        for name in &local {
            let pinned = state.placed(name);
            let read = pinned.and_then(|pinned| Ok((pinned.metadata()?, pinned)));
            let (entry, pinned) = read.map_err(|error| match Misplaced::of(&error) {
                Some(_) => format!(
                    "local records: the entry {name:?} cannot be held to the state directory's mount, and nothing is removed: {}",
                    worded(&error)
                ),
                None => format!(
                    "local records: the entry {name:?} cannot be read, and nothing is removed: {error}"
                ),
            })?;
            if !entry.file_type().is_file() {
                return Err(format!(
                    "local records: the entry {name:?} of the state directory is no regular file, and a reset removes records alone; nothing is removed"
                ));
            }
            if let Some(what) = kept_as(&entry) {
                return Err(format!(
                    "local records: the entry {name:?} of the state directory is {what} under another name, which a reset keeps; nothing is removed"
                ));
            }
            recorded.push((name.clone(), (entry.dev(), entry.ino())));
            judged.insert(name.clone(), pinned);
        }
        let (records, retained) = (local.into_iter()).partition(|name| authority(name.as_bytes()));
        Ok(Self {
            state,
            records,
            retained,
            judged,
        })
    }

    fn gone(&self, name: &std::ffi::OsString, stands: &str) -> Result<(), String> {
        let removed = pinned_unlink(self.state, name, &self.judged[name])
            .and_then(|()| Mappings::sync_in(self.state));
        removed.map_err(|error| {
            format!(
                "local records: the entry {name:?} is not removed or its removal is unconfirmed, and {stands}; a further reset removes what stands and proves nothing of a removal whose sync failed, which the next mount of the file system shows: {error}"
            )
        })
    }

    fn removed(&self, stands: &str) -> Result<usize, String> {
        for name in &self.records {
            self.gone(name, stands)?;
        }
        let looked = step(RecordStep::Probe, || {
            self.state
                .link_metadata(std::ffi::OsStr::new(AUTHORITY_NAME))
        });
        match looked {
            Err(error) if error.kind() == io::ErrorKind::NotFound => {}
            Ok(_) => {
                return Err(format!(
                    "local records: an entry still resolves as {AUTHORITY_NAME:?} behind the removal of the authority record; what was retained for the record stands, and {stands}"
                ));
            }
            Err(error) => {
                return Err(format!(
                    "local records: the name {AUTHORITY_NAME:?} cannot be read behind the removal of the authority record; what was retained for the record stands, and {stands}: {error}"
                ));
            }
        }
        for name in &self.retained {
            self.gone(name, stands)?;
        }
        Ok(self.records.len() + self.retained.len())
    }
}

#[cfg(any(test, kestrike_lab))]
fn of_owner<T>(at: usize, done: Result<T, String>) -> Result<T, String> {
    done.map_err(|refused| match at.checked_sub(1) {
        Some(owner) => format!("owner {owner}: {refused}"),
        None => refused,
    })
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

/// The reservation limits a rig starts the driver of a [`draw_bounded`] tenancy under: 2 registrants, 2 commands,
/// and 1,000,000 us for a Report and for a Register or an Acquire. The draw's bounds take their registrant bound
/// and their Report deadline from this value, so the driver's limits and the authority's bounds agree.
#[cfg(any(test, feature = "measure"))]
pub(crate) fn bounded_limits() -> crate::storage::ReservationLimits {
    crate::storage::ReservationLimits::new(2, 2, 1_000_000, 1_000_000)
        .expect("two registrants, two commands and deadlines above zero")
}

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
            ..
        } = opened;
        let mut records = crate::host::renewal::Renewal::owning(client);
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
    drawn(lock, own, |session| {
        let limits = crate::storage::ReservationLimits::new(2, 2, 10, 10).unwrap();
        crate::storage::ServingAuthority::fixture_limits_under(limits, session)
    })
}

/// [`draw`] whose shared-reach authority is the soak's bounded tenure of `own` on
/// [`BootClock`](crate::storage::BootClock): one retry, a window of `TENANCY_WINDOW_US`, a Report period of
/// `TENANCY_PERIOD_US`, a clock error of 0, and the registrant bound and Report deadline of [`bounded_limits`].
/// The attach gate's Report opens its window, and it sends a Report each period.
#[cfg(any(test, feature = "measure"))]
pub(crate) fn draw_bounded(lock: &mut OwnerLock, own: crate::failover::evidence::Pair) -> Draw {
    drawn(lock, own, |session| {
        let limits = bounded_limits();
        let bounds = crate::failover::bounds::Bounds::new(
            limits.registrants(),
            1,
            TENANCY_WINDOW_US,
            limits.report_timeout(),
            TENANCY_PERIOD_US,
            0,
        )
        .expect("a window above the period and the deadline");
        let clock = Box::new(crate::storage::BootClock::default());
        super::bound::tenure(bounds, session, own, clock, None)
    })
}

/// A draw whose shared-reach authority `shared` builds from the session the store gives.
#[cfg(any(test, feature = "measure"))]
fn drawn(
    lock: &mut OwnerLock,
    own: crate::failover::evidence::Pair,
    shared: impl FnOnce(Session) -> crate::storage::ServingAuthority,
) -> Draw {
    let nvme = lock
        .mappings()
        .unwrap()
        .nvme
        .expect("the mappings record a volume");
    let reach = reach(&nvme);
    if reach == Reach::Shared {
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
        return Draw::Drawn(Box::new(Tenancy {
            authority: shared(session),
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

#[cfg(test)]
#[path = "store_placement_tests.rs"]
mod placement_tests;

#[cfg(test)]
#[path = "store_instance_tests.rs"]
mod instance_tests;

#[cfg(test)]
#[path = "store_own_record_tests.rs"]
mod own_record_tests;

const LABEL: &str = "label";
const LABEL_HEAD: &str = "kestrike-soak-label 1\n";
const LABEL_BYTES: u64 = (LABEL_HEAD.len() + "committed".len() + 34) as u64;

const LABEL_RECORD: Family<'static> = Family {
    names: &|name| name == LABEL.as_bytes(),
    bound: LABEL_BYTES,
    whole: &|_, file| {
        let bytes = crate::bind::Host::bytes_within(file, LABEL_BYTES)?;
        Ok(bytes.is_some_and(|bytes| label_of(&bytes).is_some()))
    },
};

fn label_text(kept: StoreLabel) -> Option<String> {
    let (state, id) = match kept {
        StoreLabel::Nothing => ("none", [0; 16]),
        StoreLabel::Pending(id) => ("pending", id.0),
        StoreLabel::Committed(id) => ("committed", id.0),
        StoreLabel::Unstated | StoreLabel::Unrecorded => return None,
    };
    let digits: String = id.iter().map(|byte| format!("{byte:02x}")).collect();
    Some(format!("{LABEL_HEAD}{state} {digits}\n"))
}

fn label_of(bytes: &[u8]) -> Option<StoreLabel> {
    let text = std::str::from_utf8(bytes).ok()?;
    let (state, digits) = (text.strip_prefix(LABEL_HEAD)?.strip_suffix('\n')?).split_once(' ')?;
    let id = u128::from_str_radix(digits, 16).ok()?.to_be_bytes();
    let kept = match state {
        "none" => StoreLabel::Nothing,
        "pending" => StoreLabel::Pending(FormatId(id)),
        "committed" => StoreLabel::Committed(FormatId(id)),
        _ => return None,
    };
    let named = id != [0; 16];
    (named != (kept == StoreLabel::Nothing) && label_text(kept).as_deref() == Some(text))
        .then_some(kept)
}

pub(super) struct VolumeLabel {
    dir: HeldDir,
    owner: u32,
    kept: StoreLabel,
}

impl VolumeLabel {
    pub(super) fn kept(&self) -> StoreLabel {
        self.kept
    }

    fn read(dir: &HeldDir, owner: u32) -> io::Result<Option<StoreLabel>> {
        let held = dir.held()?;
        let Some(file) = LocalStore::open_in(&held, owner, OsStr::new(LABEL), false)? else {
            return Ok(None);
        };
        let bytes = crate::bind::Host::bytes_within(&file, LABEL_BYTES)?;
        let kept = bytes.and_then(|bytes| label_of(&bytes));
        kept.map(Some).ok_or(io::ErrorKind::InvalidData.into())
    }

    pub(super) fn write(&mut self, kept: StoreLabel) -> io::Result<()> {
        let text = label_text(kept).ok_or(io::ErrorKind::InvalidInput)?;
        let (held, name) = (self.dir.held()?, OsStr::new(LABEL));
        let stands = LocalStore::open_in(&held, self.owner, name, true)?.is_some();
        match stands {
            true => Mappings::write_private_in(&held, name, text.as_bytes())?,
            false => Mappings::create_bytes_in(&held, name, text.as_bytes())
                .map_err(|error| unrenamed(&self.dir, error))?,
        }
        self.kept = kept;
        Ok(())
    }
}

fn labelled(dir: HeldDir, owner: u32, first: bool) -> Result<VolumeLabel, Unopened> {
    let read = VolumeLabel::read(&dir, owner).map_err(|error| Unopened::unread(&error))?;
    let mut label = VolumeLabel {
        dir,
        owner,
        kept: StoreLabel::Unrecorded,
    };
    match (read, first) {
        (Some(kept), false) | (Some(kept @ StoreLabel::Nothing), true) => label.kept = kept,
        (Some(_), true) => {
            return Err(Unopened::Records(format!(
                "soak store: the label record names a format while shard {SHARD} is absent; {RESTORE}"
            )));
        }
        (None, true) => label.write(StoreLabel::Nothing).map_err(|error| {
            Unopened::other(format!("soak store: the label record: {}", worded(&error)))
        })?,
        (None, false) => {}
    }
    Ok(label)
}
