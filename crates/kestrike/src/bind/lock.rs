//! The owner lock: one exclusive lock per owner state directory, which that
//! owner's binding, release and run share. Owners on one host use distinct
//! directories, so distinct locks.
//!
//! - OWNER-DIRECTORY: an owner lock opens its state path once and keeps that
//!   descriptor. Its lock entry and every record it reads, writes or removes
//!   resolve in the descriptor's directory. Its `state_dir` is the canonical
//!   path of the supplied `state_dir`, which [`OwnerLock::acquire`] resolves
//!   after taking the lock, and `acquire` returns the lock when that path and
//!   the supplied path each name the held directory by device and inode at
//!   their respective lookups.
//! - LOCK-FILE: the `bind.lock` file is its directory's owner's, with mode
//!   `0o600`, so no other user can open it and hold the lock against the
//!   directory's owner. `acquire` makes no entry where one stands: it
//!   pins that entry without following a link, reads the entry's type on
//!   the pin, refuses a link and every other entry that is no regular
//!   file with no open for data, and opens a regular file for writing
//!   alone through the pin, by the pin's `/proc/thread-self/fd` path, so
//!   with procfs mounted at `/proc`.
//!   An unprivileged owner needs the owner write bit for that open, so
//!   `acquire` sets the directory owner's lock file to `0o600` before the
//!   open when its mode lacks that bit. The change goes through the pin's
//!   path when the pinned file has a link count of one and resides on the
//!   directory's mount.
//!   `acquire` sets the owner write bit before opening the file only when
//!   the calling thread's effective user is the file's owner: setting the
//!   bit before the open helps the file's owner alone. A caller whose
//!   effective user differs from the file's owner opens the file with its
//!   existing mode.
//!   Where none stands, a caller that is the directory's owner makes the
//!   file, with that mode and by a create that fails where an entry
//!   stands by then; any other caller is refused with nothing made, so
//!   root leaves no file of its own in another user's directory. Ahead of
//!   that pin it refuses, with [`OverflowUserRefusal`], a directory
//!   whose owner reads as the kernel's overflow user ID: every user the
//!   caller's user namespace leaves unmapped reads as that ID, so a lock
//!   file that reads it too shows no owner of the directory. On the
//!   descriptor it opened it refuses, with [`LockOwnerRefusal`], a file
//!   whose owner is another user than the opened directory's, whoever the
//!   caller is, so root takes a lock the directory's owner made. Behind
//!   that check it refuses a lock file that is no inode of its own, one
//!   with another count of names than one or on another mount than the
//!   directory, and leaves its mode as it stood: a second name of a
//!   record would give the change of mode that record's inode. Behind
//!   both checks and ahead of the lock's attempt it sets, on the same
//!   descriptor, a mode other than `0o600` to `0o600`: a lock file of the
//!   directory's owner that an earlier acquisition left at a wider mode
//!   is tightened by the first acquisition that opens it, one the lock's
//!   holder then refuses included, and refuses no caller for its mode.
//!   With the lock in hand it reads the mode back on that descriptor and
//!   refuses, giving the lock back, a file on which a group or other
//!   permission bit still stands: a file system can take a change of
//!   mode without an error and not make it. The change of mode keeps out
//!   later opens only. A descriptor that another user opened while the
//!   file stood at a wider mode stays open, and that user still takes
//!   the lock through it: it then refuses later acquisitions, and reads
//!   to each of them as a holder. `acquire` neither sees nor closes such
//!   a descriptor. That no other process has the lock file open is the
//!   operator's to show, by the read of the lock file's descriptors in
//!   `docs/runbooks/failover/RB-bind-volume.md`.
//! - LOCK-NAME: the directory owner keeps `bind.lock` in place while a
//!   process may hold the lock. `acquire` leaves `bind.lock` in place
//!   whether it creates the entry or finds it. Holding the file's lock,
//!   `acquire` checks whether `bind.lock` in the held directory still
//!   names the locked file. If the name links another file or no file,
//!   `acquire` unlocks the file after each mismatch and returns an error
//!   carrying [`LockNameRefusal`] after `LOCK_TRIES` consecutive
//!   mismatches. `acquire` then places a read lock on `DIRECTORY_BYTE`
//!   of the held directory and returns an error carrying
//!   [`DirectoryLockRefusal`] if another open of the directory holds a
//!   conflicting lock on that byte. A holder retains its
//!   `DIRECTORY_BYTE` read lock after removal, renaming, or replacement
//!   of `bind.lock`.
//!
//! Each PCI address has one exclusive device lock, `<bdf>.lock`, named by the
//! address's canonical sysfs name. Every holder of a
//! device lock, an owner's bind or release or a running SPDK driver, must use
//! the same lock directory for host-wide device exclusion. Each acquisition
//! opens the lock directory once and checks through that descriptor that it
//! is a directory, that its mode has all group and other permission bits
//! cleared, and that its owner matches the owner of `/proc/thread-self`.
//! procfs reports the calling thread's effective user ID as that owner, so
//! the check compares against the caller's effective user. Each acquisition
//! opens the lock entry through the descriptor's `/proc/thread-self/fd`
//! path, which resolves the descriptor's number in the calling thread's
//! descriptor table and binds the lookup to the checked directory when
//! procfs is mounted at `/proc`. An entry that stands there is pinned and
//! opened as the owner lock's is, for writing alone behind the pin's read
//! of its type, with no change of its mode ahead of the open: the owner
//! lock alone gives its file's owner the write bit there. An absent one is
//! made by a create that fails where an entry stands by then.
//! The kernel reports both user IDs in the caller's user namespace, and
//! every user that namespace leaves unmapped reads as the kernel's overflow
//! user ID, so `acquire` refuses an expected owner equal to that ID. The
//! caller's user must differ from that ID, and the caller must be able to
//! read `/proc/sys/kernel/overflowuid`, which must reside on procfs. The
//! lock directory's mount affects the directory owner reported to the
//! caller: an ID-mapped mount can show another user's directory with the
//! caller's owner.
//! With those bits clear, a process adds, removes or
//! replaces an entry there only as the directory's owner or with a
//! capability that overrides file permissions.
//!
//! The type, mode and owner checks cover the lock directory alone and govern
//! acquisition: a held lock stays held whatever mode or owner the directory
//! takes while it is held. The caller must protect the lock directory's
//! ancestors against replacement: a user who can replace an ancestor can
//! redirect the lock path to another directory, which passes the check only
//! when its owner matches the owner of `/proc/thread-self` and its group and
//! other permission bits are clear. `acquire` creates a missing lock directory as
//! its caller, so a user who can rename an entry of an ancestor can also move
//! a held lock's directory aside, and the next acquisition of the same
//! address then takes its lock in a new directory while the first holder
//! keeps its own. The caller keeps each `<bdf>.lock` entry bound to the same
//! file from the time acquisition opens the entry until acquisition returns a
//! guard and while any guard holds that lock, including under maintenance that
//! runs as the directory's owner. A binder and a driver share a lock directory
//! only when its owner matches each caller's `/proc/thread-self` owner. Each
//! process must satisfy the owner check even when a capability grants it
//! access to the lock entry.
//!
//! The device lock directory also holds the host's one route-step lock,
//! `route-step.lock` ([`RouteStepLock`]), a name no PCI address spells.
//!
//! - ROUTE-STEP: every replay of an ENI's network state, in a release and
//!   in a failed bind's rollback, holds the lock from ahead of its read of
//!   the host's routes to behind its last route command
//!   (`Binder::restore_net_at`), so a replay's route commands write over no
//!   route that another owner's route commands wrote: of two replays at
//!   once the second reads the first one's routes and appends beside
//!   them, where its read lists them (`HostRoutes` in `eni.rs` states what
//!   a read can leave out).
//!   A bind of an ENI holds the lock from ahead of its last capture of the
//!   interface to the end of the interface's move to `vfio-pci`
//!   (`Binder::move_recorded`), so no replay of another owner runs its
//!   route step in between: the detach takes the interface's addresses off
//!   the host, and where no other interface of the host holds an address
//!   the kernel removes with it each main-table route whose preferred
//!   source is that address, on whatever device, and refuses such a route
//!   from then on. A route of another owner's replay that names such a
//!   source therefore stands at that capture, which refuses the bind
//!   where its listings show the route (`HostRoutes` in `eni.rs` states
//!   what two listings that agree can still leave out), or is asked of the kernel behind the
//!   detach, which refuses it, and the replay then fails with its record
//!   kept. The lock orders the replays and the binds that take it and is
//!   no snapshot of the host's routes.
//!   Each of the three, a release's replay, a rollback's replay and a
//!   bind's capture and move, takes the lock last, behind its owner lock
//!   and each device lock that its release or bind holds, and acquires no
//!   lock under it. It waits. Its holder waits for no lock, and a waiter
//!   holds only its owner lock and device locks, which refuse at once:
//!   it closes no cycle. A bind lets its hold go ahead of its own
//!   rollback, whose replay takes the lock on another open file. Its
//!   entry is held to one name ahead of the lock
//!   request: a second name of it can be the entry of a device lock the
//!   caller holds, and a request on that file would wait for the caller
//!   itself. A file mounted at the entry is the caller's to keep out, as
//!   the directory's entries are: where a mount makes the entry one file
//!   with a lock the caller holds, the request ends at the wait's bound
//!   with the `network` step failed, a replay's with its record kept, and
//!   does not wait without end. It waits, where the owner lock and the
//!   device locks refuse at once: a refusal would come behind the driver
//!   restores, and would fail all releases but one where every owner of a
//!   host is stopped at once. The wait ends at 180 seconds
//!   ([`ROUTE_STEP_WAIT`]) with `TimedOut`, which fails the replay's
//!   `network` step with its record kept, and a bind's ahead of its last
//!   capture, with the interface unmoved. That bounds the wait and not
//!   the hold. The request that waits runs on a thread of its own, so a
//!   wait that ran out leaves one thread parked in its request until the
//!   lock frees or the process ends.
//!   `Binder::restore_net` stops on any [`RouteStepRefusal`] because
//!   every device name maps to the same host lock.
//!   A replay keeps the lock for one route read and the route commands
//!   behind it, each `ip` run inside the tool runner's deadline and reap
//!   (`LIMITS` in `tool.rs`), and, where the step fails, the read of the
//!   device's state. A bind keeps it for the ENI's second check, which is
//!   one whole resolution of the ENI: its rounds of metadata requests and
//!   its `ip` listings, inside the resolution's own deadline and one
//!   round behind it (`Host::resolve_eni_while` in `eni.rs` states the
//!   sequence and `DISCOVERY_LIMIT` the deadline), and, on a refusal
//!   ahead of the listings' end, the reap of each `ip` it then kills,
//!   for up to the tool runner's cleanup bound, a deadline that the
//!   runner reads between its waits: behind it the bind leaves that
//!   `ip` unreaped, the first run of a settled listing run of the system
//!   kernel's `start_settled_listing` or the address listing's plain
//!   listing run of its `start_listing`, each a listing run that writes
//!   nothing and holds no file of the lock
//!   (`Drop for Running` in `tool.rs`).
//!   It keeps it through the read of the loaded
//!   modules and the three driver writes of the move, which the kernel
//!   alone bounds: a bind whose unbind does not return keeps the lock. A
//!   holder that is stopped and not ended keeps the lock: while it does,
//!   each other owner's replay waits its
//!   180 seconds and then fails its `network` step with its record kept,
//!   and each other owner's bind of an ENI fails that step with the
//!   interface unmoved.
//!   Each `ip` that
//!   writes a replay's routes is started holding the lock's open file
//!   (`Kernel::run_holding`; an implementation of `Kernel` that does not
//!   override that method is refused there and starts no `ip`) and keeps
//!   it to its exit. So the lock stands
//!   until the replay has returned and every such `ip` has exited, also
//!   where the replay's process ended first or its tool runner gave the
//!   `ip` up unreaped: no other replay makes its route read, and no bind
//!   its last capture of an ENI, while one of them can still write. An
//!   `ip` that does not exit keeps the lock, and
//!   each waiter then ends at its bound. A replay's guard ends its hold by
//!   closing its descriptor and never unlocks: an unlock through one
//!   descriptor of the open file would end the lock for the `ip` that
//!   holds another. The kernel frees the lock when the last descriptor of
//!   that open file closes. A bind's hold ([`RouteStepHold`]) hands its
//!   file to no program and unlocks as it drops, so a copy of its open
//!   file in another process, as a child that an embedding process forks
//!   holds one until its exec, keeps no lock behind the hold: the bind's
//!   own rollback takes the lock on another open file and would wait for
//!   such a copy. The acquisition holds the directory
//!   to the device locks' checks and opens its entry through the checked
//!   descriptor, as [`DeviceLock::acquire`] does: an entry that stands is
//!   pinned, its type is read on the pin and a regular file is opened for
//!   writing alone through the pin, and an absent entry is made by a
//!   create that fails where an entry stands by then. So two holders share
//!   one lock only where they share the device lock directory.

use std::ffi::OsStr;
use std::fs::{self, DirBuilder, File};
use std::io;
use std::os::fd::{AsFd, AsRawFd, BorrowedFd};
use std::os::unix::fs::{DirBuilderExt, MetadataExt, PermissionsExt};
use std::path::{Path, PathBuf};
use std::sync::{Arc, mpsc};
use std::thread;
use std::time::Duration;

use kept_threads::{Kept, forget_payload};

use super::behind_open::Opened;
use super::held_directory::{Alias, HeldDirectory, opened_path, reopened_write_only};
use super::mappings::{
    Family, KeptStaging, MAPPINGS_NAME, Mappings, MappingsError, NvmeBinding, canonical_bdf, sweep,
};

/// The owner-directory staging sweep uses these families to identify complete staged records eligible for
/// removal: `mappings`, `authority`, `authority-refused-<digest>`, and `authority-unconfirmed-<digest>`, where
/// `<digest>` matches `[0-9a-f]{64}`.
pub(super) const OWNER_RECORDS: [Family<'static>; 2] = [
    Mappings::FAMILY,
    Family {
        names: &authority_record,
        bound: crate::failover::record::RECORD_BYTES as u64,
        whole: &whole_authority,
    },
];

pub(super) fn owner_record(name: &[u8]) -> bool {
    OWNER_RECORDS.iter().any(|family| (family.names)(name))
}

fn authority_record(name: &[u8]) -> bool {
    let digest = [super::REFUSAL_PREFIX, super::UNCONFIRMED_PREFIX]
        .iter()
        .find_map(|prefix| name.strip_prefix(prefix.as_bytes()));
    name == super::AUTHORITY_NAME.as_bytes()
        || digest.is_some_and(|hex| {
            hex.len() == 64
                && hex
                    .iter()
                    .all(|&b| b.is_ascii_digit() || (b'a'..=b'f').contains(&b))
        })
}

/// `swept_name` is true for a staging name of [`OWNER_RECORDS`]: a record name that one of those families
/// recognizes as it stands, followed by the staging suffix byte for byte. The owner-directory sweep unlinks an
/// eligible file at such a name alone and keeps an entry of every other spelling, so a caller that must not lose
/// a file to an acquisition of the owner lock holds the file's name against this rule. The predicate reads the
/// name and no file: it is also true for an entry the sweep would keep, such as a link or a file of two names.
#[cfg(any(test, feature = "measure"))]
pub(crate) fn swept_name(name: &[u8]) -> bool {
    let record = name.strip_suffix(super::mappings::STAGING_SUFFIX.as_bytes());
    record.is_some_and(owner_record)
}

/// For a digest-named stage, removal requires the stage's record name to match `refusal_name` or
/// `unconfirmed_name` computed from the decoded record's binding and incarnation.
fn whole_authority(stem: &[u8], file: &File) -> io::Result<bool> {
    let bound = crate::failover::record::RECORD_BYTES as u64;
    let bytes = Mappings::read_opened(file, bound, |_| true)?;
    let Ok(record) = crate::failover::record::LocalRecord::decode(&bytes) else {
        return Ok(false);
    };
    let (binding, incarnation) = (record.binding(), record.pair().key.incarnation());
    Ok(stem == super::AUTHORITY_NAME.as_bytes()
        || stem == super::authority::refusal_name(binding, incarnation).as_bytes()
        || stem == super::authority::unconfirmed_name(binding, incarnation).as_bytes())
}

pub const DEVICE_LOCKS: &str = "/run/kestrike-bind";

/// ROUTE-STEP: the route-step lock's entry in the device lock directory. A device lock's entry is a canonical PCI address and `.lock`, which this name is not.
pub(super) const ROUTE_STEP_LOCK: &str = "route-step.lock";

/// ROUTE-STEP: how long an acquisition of the route-step lock waits for the lock. It bounds the wait and not the hold: a replay keeps the lock as long as its route step and the route-writing programs it started last, and a bind as long as its last capture and its move of an ENI.
pub(super) const ROUTE_STEP_WAIT: Duration = Duration::from_secs(180);

/// ROUTE-STEP: the handles of the threads whose lock request was still waiting when its caller's bound ran out. A later wait that runs out joins the ones that have finished.
static OUTLASTED: Kept<()> = Kept::new();

const OVERFLOW_UID: &str = "/proc/sys/kernel/overflowuid";

pub const LOCK_NAME: &str = "bind.lock";

/// LOCK-FILE: the mode of an owner lock's file.
const LOCK_MODE: u32 = 0o600;

pub(super) const LOCK_TRIES: u32 = 4;

pub(super) const DIRECTORY_BYTE: libc::off_t = 1;

/// `path_still_names` returns `true` when the entry at `path` has the same device and inode as `held`. It
/// reads the entry without following a final symbolic link, so a link at `path` to the held file returns
/// `false`. If `path` names a different inode, the holder's lock still applies to the inode of `held`.
///
/// # Errors
///
/// `path_still_names` propagates the metadata error of `held` and each lookup error of `path` except
/// `NotFound`: a path that names no entry returns `false`.
pub fn path_still_names(held: &File, path: &Path) -> io::Result<bool> {
    let own = File::metadata(held)?;
    match fs::symlink_metadata(path) {
        Ok(named) => Ok((named.dev(), named.ino()) == (own.dev(), own.ino())),
        Err(absent) if absent.kind() == io::ErrorKind::NotFound => Ok(false),
        Err(error) => Err(error),
    }
}

/// The flags of the create that makes a lock's file: the open is for writing alone, follows no final link and
/// waits on no FIFO.
const LOCK_FLAGS: libc::c_int = libc::O_WRONLY | libc::O_NOFOLLOW | libc::O_NONBLOCK;

/// The flags a lock entry that stands is pinned with: the pin follows no final link and opens nothing of the
/// entry, so the entry's type is read ahead of any open for data.
const LOCK_PIN: libc::c_int = libc::O_PATH | libc::O_NOFOLLOW;

/// Opens for writing alone the lock entry `pinned` pins, where the pin reads a regular file. The type is read
/// on the pin: an open for data shows a FIFO's reader a writer and can act on a device, and the refusal behind
/// such an open takes neither back. `name` names the entry in the error of [`reopened_write_only`].
///
/// # Errors
///
/// The error of the pin's metadata read; `ELOOP` for a symbolic link, as an open that follows no final link
/// returns; `PermissionDenied` for every other entry that is no regular file; and the error of
/// [`reopened_write_only`] for a regular file.
fn standing(name: &OsStr, pinned: &File) -> io::Result<File> {
    let kind = pinned.metadata()?.file_type();
    if kind.is_symlink() {
        return Err(io::Error::from_raw_os_error(libc::ELOOP));
    }
    if !kind.is_file() {
        return Err(io::ErrorKind::PermissionDenied.into());
    }
    #[cfg(test)]
    super::replay_control::act_ahead_of("lockEntryOpened");
    reopened_write_only(name, pinned)
}

/// Opens the entry of the device lock directory at `path` and attempts no lock. An entry that stands is pinned
/// and opened as [`standing`] opens it. An absent entry is made with `mode` by an exclusive create, and an entry
/// that stands by then is pinned in its turn. The pins and the create go through the held directory's bounded
/// open.
fn lock_entry(path: &Path, mode: u32) -> io::Result<File> {
    let name = path.file_name().unwrap_or(path.as_os_str());
    let pin = || opened_path(path, LOCK_PIN, 0);
    let file = match pin() {
        Err(absent) if absent.kind() == io::ErrorKind::NotFound => {
            #[cfg(test)]
            super::replay_control::act_ahead_of("deviceLockMade");
            let create = LOCK_FLAGS | libc::O_CREAT | libc::O_EXCL;
            match opened_path(path, create, mode) {
                Err(stands) if stands.kind() == io::ErrorKind::AlreadyExists => {
                    standing(name, &pin()?)?
                }
                made => made?,
            }
        }
        pinned => standing(name, &pinned?)?,
    };
    Ok(file)
}

/// Holds an opened lock entry to a regular file.
fn regular(file: File) -> io::Result<File> {
    if !file.metadata()?.is_file() {
        return Err(io::ErrorKind::PermissionDenied.into());
    }
    Ok(file)
}

fn locked(file: File) -> io::Result<File> {
    let file = regular(file)?;
    file.try_lock()?;
    Ok(file)
}

/// `alone_on` places an open-file-description read lock on `byte` of `held`, which `held` keeps until its last
/// copy closes. It returns `false` when `F_OFD_GETLK` for a write lock on that byte names a lock of another
/// open file description.
pub(super) fn alone_on(held: &File, byte: libc::off_t) -> io::Result<bool> {
    let mut mark = libc::flock {
        l_type: libc::F_RDLCK as libc::c_short,
        l_whence: libc::SEEK_SET as libc::c_short,
        l_start: byte,
        l_len: 1,
        l_pid: 0,
    };
    let fd = held.as_raw_fd();
    // SAFETY: `F_OFD_SETLK` reads one `flock` record, and `mark` lives through the call.
    if unsafe { libc::fcntl(fd, libc::F_OFD_SETLK, &raw const mark) } != 0 {
        return Err(io::Error::last_os_error());
    }
    mark.l_type = libc::F_WRLCK as libc::c_short;
    // SAFETY: `F_OFD_GETLK` reads and writes one `flock` record, and `mark` is writable through the call.
    if unsafe { libc::fcntl(fd, libc::F_OFD_GETLK, &raw mut mark) } != 0 {
        return Err(io::Error::last_os_error());
    }
    Ok(libc::c_int::from(mark.l_type) == libc::F_UNLCK)
}

/// `Taker` names the process that asks for an owner lock, by its process ID and the inode of its PID namespace's
/// file. The holds of the lock unlock in that process alone (LOCK-END). A process ID is one process's within
/// its PID namespace alone: a copy forked as the first process of a nested namespace reads the ID of a taker
/// that is the first process of its own. The namespace's file tells those two apart, so while the taker lives
/// no forked copy of it reads as the taker.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
struct Taker {
    process: u32,
    space: u64,
}

impl Taker {
    /// The calling process, or `None` where the file of its PID namespace cannot be read. It is the file whose
    /// inode `Host::in_initial_pid_namespace` reads under its host's `proc` root; a lock reads its own process's,
    /// under `/proc`.
    fn here() -> Option<Self> {
        let space = fs::metadata("/proc/self/ns/pid").ok()?.ino();
        let process = std::process::id();
        Some(Self { process, space })
    }

    /// Whether the calling process reads as `taker`. A taker that could not be read is no process, and a
    /// calling process that cannot be read is no taker.
    fn is_here(taker: Option<Self>) -> bool {
        taker.is_some() && Self::here() == taker
    }
}

/// `DirectoryHold` owns the descriptor that carries an owner lock's read lock on [`DIRECTORY_BYTE`]. An
/// [`OwnerLock`] and its [`OwnerLockShare`]s share one `DirectoryHold` through an `Arc`, and its `Drop` runs
/// when the last of them drops.
#[derive(Debug)]
struct DirectoryHold {
    held: File,
    /// The process that asked for the lock, which alone gives it back by an unlock. `None` where it could not
    /// be read: the lock then ends at the last close.
    taker: Option<Taker>,
}

impl Drop for DirectoryHold {
    fn drop(&mut self) {
        // A drop in a forked copy of the taker closes the copy's descriptor and leaves the lock to the process
        // whose guard lives.
        if !Taker::is_here(self.taker) {
            return;
        }
        let mark = libc::flock {
            l_type: libc::F_UNLCK as libc::c_short,
            l_whence: libc::SEEK_SET as libc::c_short,
            l_start: DIRECTORY_BYTE,
            l_len: 1,
            l_pid: 0,
        };
        // A successful unlock releases the read lock on `DIRECTORY_BYTE` for every descriptor sharing the open
        // file description, including copies inherited across `fork`. If the unlock fails, the kernel releases
        // the lock when the last descriptor closes.
        // SAFETY: `F_OFD_SETLK` reads one `flock` record, and `mark` lives through the call.
        let _ = unsafe { libc::fcntl(self.held.as_raw_fd(), libc::F_OFD_SETLK, &raw const mark) };
    }
}

/// `FileHold` owns the open file that carries an owner lock's lock of `bind.lock`. An [`OwnerLock`] and its
/// [`OwnerLockShare`]s share one `FileHold` through an `Arc`, and its `Drop` runs when the last of them drops.
/// An acquisition builds it as soon as it has the lock, so the drop of a refused acquisition's hold gives the
/// lock back as the returned lock's last drop does.
#[derive(Debug)]
struct FileHold {
    file: File,
    /// The process that asked for the lock, which alone gives it back by an unlock. `None` where it could not
    /// be read: the lock then ends at the last close.
    taker: Option<Taker>,
}

impl Drop for FileHold {
    fn drop(&mut self) {
        // A successful unlock ends the lock for every descriptor of the open file, so a copy of it in another
        // process, as a child forked while a guard was open holds one until its exec, keeps no lock behind the
        // last guard or share. The taker alone unlocks: a drop in a forked copy of that process closes the
        // copy's descriptor and leaves the lock to the process whose guard lives. An unlock that fails, and a
        // taker that cannot be read, leave the lock to the close that follows, which ends it once no copy
        // stands.
        if Taker::is_here(self.taker) {
            let _ = self.file.unlock();
        }
    }
}

/// ROUTE-STEP: takes the lock on `file` as [`locked`] does, but waits for it, up to `bound`, while another open file
/// holds it. Ahead of the request it holds the entry to one name: a second name of the file can be the entry of a
/// device lock this caller holds, and a request on that file would wait for the caller itself.
///
/// A lock that is free is taken by a request that does not wait, on the calling thread. Where another open file
/// holds it, the request that waits runs on a thread of its own, which owns `file`, and the caller waits for that
/// thread's answer for `bound` at the most. A wait that a signal interrupts is taken up again. At the bound the
/// caller answers `TimedOut` and leaves the thread in its request: when the lock comes to that thread later, it
/// closes the file at once, which ends the lock, and ends. Such a thread is parked until the lock frees or the
/// process ends; its handle is kept and joined later, never dropped.
fn waited(file: File, bound: Duration) -> io::Result<File> {
    let file = regular(file)?;
    if file.metadata()?.nlink() != 1 {
        return Err(io::Error::new(
            io::ErrorKind::PermissionDenied,
            format!("the entry {ROUTE_STEP_LOCK} has another count of names than one"),
        ));
    }
    match file.try_lock() {
        Ok(()) => return Ok(file),
        Err(fs::TryLockError::WouldBlock) => {}
        Err(fs::TryLockError::Error(error)) => return Err(error),
    }
    let (answer, answered) = mpsc::sync_channel(1);
    let request = move || {
        let taken = loop {
            match file.lock() {
                Err(error) if error.kind() == io::ErrorKind::Interrupted => {}
                taken => break taken,
            }
        };
        // A caller whose bound ran out hears nothing: the file is dropped with the answer, which closes it and ends
        // the lock this request took.
        let _ = answer.send(taken.map(|()| file));
    };
    let waiter = thread::Builder::new()
        .name("route-step-lock".to_owned())
        .spawn(request)?;
    match answered.recv_timeout(bound) {
        Err(mpsc::RecvTimeoutError::Timeout) => {
            OUTLASTED.keep_and_join_finished(Some(waiter), forget_payload);
            Err(io::Error::new(
                io::ErrorKind::TimedOut,
                format!("its holder kept it past the wait's bound of {bound:?}"),
            ))
        }
        answer => {
            forget_payload(waiter.join());
            answer
                .unwrap_or_else(|_| Err(io::Error::other("the lock request ended with no answer")))
        }
    }
}

/// `OwnerLock` holds one state directory's lock until the last of it and its [shares](Self::share) drops.
///
/// [`directory`](Self::directory) identifies the directory whose `bind.lock` entry this lock opened.
///
/// LOCK-END: when the last of the `OwnerLock` and its shares drops in the process that asked for the lock, the
/// drop unlocks `bind.lock` and the directory's byte; until then the lock reads as held. Behind an unlock that
/// succeeds, a copy of the lock's open files in another process keeps no lock: a child that a thread of the
/// process forks while a guard is open holds such copies until its exec, and a program that embeds the
/// library can fork one during a start that is then refused. The drop discards an unlock's error, and it
/// unlocks nothing where the asking process could not be read at the take or cannot be read at the drop, as
/// under a root with no `/proc`: the lock then ends when the last descriptor of its open file closes, a
/// copy's in a child among them.
///
/// The asking process is known by its process ID and its PID namespace, both read ahead of the first lock
/// request. A drop in a forked copy of that process closes the copy's descriptors and unlocks nothing, so the
/// lock stays with the process whose guard lives. The image of a guard or share in such a copy holds no
/// lock: the asking process's last drop ends the lock under it, and no method of the guard checks which
/// process calls it. A forked copy that is to read or write under the lock takes a guard of its own first.
///
/// A guard or share that is never dropped keeps the lock until its process ends, and a copy in a child then
/// keeps it until that child's exec or exit. Among the places that keep one so: the owner binary's `settled`
/// forgets its guard behind a held release and behind a device it left, the hosted client's `guarded` keeps
/// a share for the process's life, the hosted start's `polling` keeps its guard behind a release that did
/// not run to its end or that ended with its network function in reach, and the measurement commands'
/// `yielded` forgets its guard behind a driver's stop that is unproven.
///
/// ONE-STATE-OWNER: the lock excludes another `acquire` while the directory's `bind.lock` entry names the locked
/// file. LOCK-NAME: After locking, `acquire` checks whether the entry still names the locked file.
/// Operators must keep `bind.lock` in place and pointing to the locked
/// file while a holder may run. If the entry disappears or names another file, the next `acquire` can lock a
/// different file.
///
/// The file lock excludes other processes. Within the process the lock stays on one thread: it is not `Sync`, so
/// readers and the one records writer that borrow it shared, such as the fresh path's local records beside the driver
/// its connect attaches, run on the thread that holds it and never at once.
///
/// ```compile_fail,E0277
/// fn shared_across_threads<T: Sync>() {}
/// shared_across_threads::<kestrike::bind::OwnerLock>();
/// ```
#[derive(Debug)]
pub struct OwnerLock {
    _file: Arc<FileHold>,
    _held: Arc<DirectoryHold>,
    directory: HeldDirectory,
    /// The user the lock file is held to, whose staged records a sweep of the directory judges.
    owner: u32,
    state_dir: PathBuf,
    named: PathBuf,
    kept: Vec<KeptStaging>,
    lent: std::cell::OnceCell<NvmeBinding>,
    _one_thread: std::marker::PhantomData<std::cell::Cell<()>>,
}

#[derive(Debug)]
pub enum Unlent {
    Mappings(MappingsError),
    Mapped,
    Twice,
}

/// If [`OwnerLock`] implements `Sync`, two `AmbiguousIfSync` implementations apply and the lookup becomes ambiguous.
/// Stable rustdoc accepts any compile error for the `OwnerLock` doctest, including a stale path.
#[cfg(test)]
const _: () = {
    trait AmbiguousIfSync<A> {
        fn item() {}
    }
    impl<T: ?Sized> AmbiguousIfSync<()> for T {}
    impl<T: ?Sized + Sync> AmbiguousIfSync<u8> for T {}
    let _ = <OwnerLock as AmbiguousIfSync<_>>::item;
};

impl OwnerLock {
    /// `acquire` attempts the lock immediately. It opens `state_dir` once, following a final symbolic link,
    /// and keeps that descriptor: it opens `bind.lock` in the descriptor's directory. Once it holds the lock
    /// it resolves the canonical path of `state_dir` and stores that path in the lock.
    ///
    /// # Errors
    ///
    /// `acquire` returns the first applicable error:
    ///
    /// - The error of `std::path::absolute` on `state_dir`.
    /// - The open error of `state_dir`, such as `NotFound` for an absent path and `ENOTDIR` for a path that
    ///   leads to a non-directory. The kernel resolves the spelling as given: `ENAMETOOLONG` for `PATH_MAX`
    ///   bytes or more, `EACCES` for a final link it declines under `fs.protected_symlinks`, and `ELOOP` for a
    ///   link on a `nosymfollow` mount.
    /// - `PermissionDenied` where the held directory's own descriptor reads a file system type that
    ///   `local_fs::local` refuses, or where that read fails, ahead of any `bind.lock` entry.
    /// - If the metadata read on the opened directory fails, the caller receives that error.
    /// - If opening `/proc/sys/kernel/overflowuid` fails, the returned error preserves the open error's kind.
    ///   If the open succeeds and the read of the opened file's file system type fails with `NotFound`, the
    ///   caller receives `Other`, and if the file resides on a file system other than procfs, the caller
    ///   receives `InvalidData`. If the read of its text then fails with `NotFound`, the caller receives
    ///   `Other`. If the file holds text other than decimal digits and one line feed, the caller receives
    ///   `InvalidData`. Each of these errors carries [`OverflowUserRefusal`], and its message names the path.
    /// - If the directory's owner is the kernel's overflow user ID, the caller receives `PermissionDenied`
    ///   carrying [`OverflowUserRefusal`] before `acquire` opens the lock entry.
    /// - When `bind.lock` is absent, `acquire` first reads `/proc/thread-self` and returns the read error if
    ///   the read fails. If the caller differs from the directory's owner, `acquire` returns
    ///   `PermissionDenied` before creating `bind.lock`.
    /// - For an entry that stands, the error of its pin, which follows no final link, then the error of the
    ///   pin's metadata read; then, read on the pin with no open for data, `ELOOP` for a symbolic link and
    ///   `PermissionDenied` for every other entry that is no regular file, a FIFO with or without a reader
    ///   among them; then the error of a regular file's open for writing through the pin: `Other` where the
    ///   pin's `/proc/thread-self/fd` path names no entry, `Interrupted` where `EINTR` ends the open and
    ///   each of its retries, and `InvalidData` that carries the held directory's `Misplaced::Unread` where
    ///   the opened file is another than the pin's or stands on another mount, or where a read of either's
    ///   identity fails, or of either's mount with another error than `Unsupported`.
    ///   Before opening the pinned regular file for writing, if the file and directory have the same owner
    ///   and the file's owner write bit is clear, `acquire` returns the error of the read of
    ///   `/proc/thread-self`, whose owner is the calling thread's effective user. `acquire` sets the owner
    ///   write bit before opening the file only when the calling thread's effective user is the file's owner.
    ///   For that caller, `acquire` returns the `statx` error of the file's mount
    ///   read or of the directory's, `Unsupported` if either `statx` result omits the mount ID or inode,
    ///   `PermissionDenied` if the file's link count differs from one or the
    ///   file and directory are on different mounts, or any error from changing the file's mode through the pin.
    ///   A caller whose effective user differs from the file's owner opens the file with its existing mode.
    ///   Then the error of the entry's metadata read, then,
    ///   for an opened lock file, `PermissionDenied` that carries [`LockOwnerRefusal`] where its owner is
    ///   another user than the opened directory's, then the `statx` error of its mount's read or of the
    ///   directory's and `Unsupported` where the kernel reports no mount ID, then `PermissionDenied`
    ///   where it has another count of names than one or stands on another mount than the directory,
    ///   then the error of the mode's change where its mode is not `0o600` and the caller may not
    ///   change it. Then `WouldBlock` while another holder has the lock.
    /// - The error of the locked file's metadata read, then `PermissionDenied` where the mode it reads
    ///   holds a group or other permission bit behind that change, as on a file system that takes a
    ///   change of mode without an error and does not make it.
    /// - The error of `fs::canonicalize` on `state_dir`, then the lookup error of the canonical path or of
    ///   `state_dir`, each `NotFound` for a path that names no entry by then.
    /// - `Other` when the final entry of the canonical path or the directory resolved from `state_dir` differs
    ///   from the held directory, as after a rename of the state directory during the call.
    ///
    /// When a check that follows the lock fails, `acquire` gives the lock file's lock back by an unlock and
    /// returns the check's error. The mode's change precedes the lock, so a call that the lock's holder refuses
    /// with `WouldBlock` has made it. A successful unlock ends the lock for each process that inherited the open
    /// file. `acquire` discards a failed unlock's error and unlocks nothing where it could not read which
    /// process it runs in, and the lock then ends when the last descriptor of the open file closes. A
    /// `bind.lock` entry the call created stays in the opened directory. The lock that `acquire` returns ends
    /// the same way and under the same two limits, by the unlock that the last drop of the `OwnerLock` and its
    /// shares attempts (LOCK-END).
    ///
    /// Once every check has passed, `acquire` sweeps the held directory's staging names of `OWNER_RECORDS` and
    /// stores the sweep report on the lock. [`take_kept`](Self::take_kept) returns the report. `acquire`
    /// returns the lock whatever the sweep reports.
    pub fn acquire(state_dir: &Path) -> io::Result<Self> {
        Self::acquire_for(state_dir, None, true)
    }

    pub(crate) fn acquire_unswept(state_dir: &Path) -> io::Result<Self> {
        Self::acquire_for(state_dir, None, false)
    }

    pub(crate) fn vacant(state_dir: &Path) -> bool {
        let absent = |directory: &HeldDirectory, name: &str| {
            let looked = directory.link_metadata(OsStr::new(name));
            looked.is_err_and(|error| error.kind() == io::ErrorKind::NotFound)
        };
        HeldDirectory::open(state_dir).is_ok_and(|directory| {
            directory.is_local()
                && absent(&directory, LOCK_NAME)
                && absent(&directory, MAPPINGS_NAME)
        })
    }

    pub(crate) fn acquire_held(held: &HeldDirectory, state_dir: &Path) -> io::Result<Self> {
        let named = std::path::absolute(state_dir)?;
        Self::acquire_in(held.try_clone()?, state_dir, named, None, true, true)
    }

    /// `acquire_below` locks the directory at the last name of `state_dir` below the held `root`, as
    /// [`acquire`](Self::acquire) does where `make` holds and as `acquire_unswept` does where it does not. It
    /// follows no link at that name, and `state_dir` has to lead to the directory it locked.
    pub(crate) fn acquire_below(
        root: &HeldDirectory,
        state_dir: &Path,
        make: bool,
    ) -> io::Result<Self> {
        let named = std::path::absolute(state_dir)?;
        let directory = super::owners_root::own_directory(root, state_dir)?;
        Self::acquire_in(directory, state_dir, named, None, make, make)
    }

    /// [`acquire_below`](Self::acquire_below) with `make`, but for the sweep: the directory's staging names
    /// stand as the acquisition found them until [`sweep`](Self::sweep) runs. A caller that takes the locks
    /// of several directories and is to remove nothing where one of them is refused sweeps behind its last
    /// acquisition.
    #[cfg(any(test, kestrike_lab))]
    pub(crate) fn acquire_below_ahead_of_sweep(
        root: &HeldDirectory,
        state_dir: &Path,
    ) -> io::Result<Self> {
        let named = std::path::absolute(state_dir)?;
        let directory = super::owners_root::own_directory(root, state_dir)?;
        Self::acquire_in(directory, state_dir, named, None, true, false)
    }

    /// [`acquire`](Self::acquire) with `owner` as the user the lock file is to be owned by, so a test can
    /// exercise the refusal of another owner's lock file in a directory of its own.
    #[cfg(test)]
    pub(super) fn acquire_expecting_owner(state_dir: &Path, owner: u32) -> io::Result<Self> {
        Self::acquire_for(state_dir, Some(owner), true)
    }

    /// [`acquire`](Self::acquire), with the opened directory's owner as the lock file's expected owner where
    /// `owner` is `None`. If the lock file is absent, `make = true` creates it; `make = false` returns a
    /// `NotFound` error that names the lock file. With `make = false`, a successful acquisition leaves the
    /// staging entries untouched.
    fn acquire_for(state_dir: &Path, owner: Option<u32>, make: bool) -> io::Result<Self> {
        // `Path::parent` returns an empty path for a bare file name. `HeldDirectory::open` needs `.` to open
        // the current directory in that case.
        let given = if state_dir.as_os_str().is_empty() {
            Path::new(".")
        } else {
            state_dir
        };
        let named = std::path::absolute(given)?;
        #[cfg(test)]
        super::replay_control::act_ahead_of("ownerLockOpen");
        let directory = HeldDirectory::open(given)?;
        Self::acquire_in(directory, given, named, owner, make, make)
    }

    /// `acquire_in` locks `directory` and applies each check that [`acquire`](Self::acquire) makes after its
    /// open, with `given` as the state path and `named` as its absolute form. It sweeps the staging names
    /// where `sweep` holds.
    fn acquire_in(
        directory: HeldDirectory,
        given: &Path,
        named: PathBuf,
        owner: Option<u32>,
        make: bool,
        sweep: bool,
    ) -> io::Result<Self> {
        if !directory.is_local() {
            return Err(io::ErrorKind::PermissionDenied.into());
        }
        #[cfg(test)]
        super::replay_control::act_ahead_of("ownerLockFile");
        let owner = match owner {
            Some(owner) => owner,
            None => directory.metadata()?.uid(),
        };
        // LOCK-FILE: every user the caller's user namespace leaves unmapped reads as the overflow ID, so a directory and a lock file that both read it can be two users'. Refused ahead of the lock entry's open.
        let overflow = overflow_uid()?;
        if owner == overflow {
            return Err(OverflowUserRefusal::error(
                Path::new(OVERFLOW_UID),
                OverflowUserCause::ExpectedOwner(owner),
                format!(
                    "owner lock refused: its directory's owner {owner} is the kernel's overflow user ID"
                ),
            ));
        }
        let name = OsStr::new(LOCK_NAME);
        // LOCK-END: the taker is read ahead of the first lock request, so a copy of the process that is forked
        // inside the acquisition and goes on with it builds its holds for this process and unlocks nothing.
        let taker = Taker::here();
        let mut tries = 0;
        let (hold, canonical) = loop {
            tries += 1;
            // LOCK-FILE: the pin makes no file. A file is made only where none stands, by a caller that is the directory's owner.
            let file = match directory.entry(name, LOCK_PIN, 0) {
                Err(absent) if absent.kind() == io::ErrorKind::NotFound && make => {
                    Self::made(&directory, owner)?
                }
                Err(absent) if absent.kind() == io::ErrorKind::NotFound => {
                    let unlocked = format!(
                        "the directory holds no lock file {LOCK_NAME}, so no bind, release, client or owner has taken its lock"
                    );
                    return Err(io::Error::new(io::ErrorKind::NotFound, unlocked));
                }
                pinned => Self::stood(&directory, &pinned?, owner)?,
            };
            // LOCK-FILE: the owner is read from the descriptor the lock is taken on, ahead of the lock.
            let found = file.metadata()?;
            if found.is_file() && found.uid() != owner {
                let refusal = LockOwnerRefusal {
                    owner: found.uid(),
                    directory: owner,
                };
                return Err(io::Error::new(io::ErrorKind::PermissionDenied, refusal));
            }
            // LOCK-FILE: the mode is set on the opened descriptor ahead of the lock's attempt, so a lock file whose lock another open holds is tightened by the call that holder refuses.
            if found.is_file() {
                // LOCK-FILE: the change of mode reaches the inode the entry names, so the entry is held to an inode of its own first: a second name of a record would have that record's mode changed.
                Self::sole(found.nlink(), directory.shares_mount(&file)?)?;
                #[cfg(test)]
                super::replay_control::act_ahead_of("ownerLockMode");
                Self::tightened(&file, found.mode())?;
            }
            let hold = FileHold {
                file: locked(file)?,
                taker,
            };
            let refused = match Self::checked(given, &directory, &hold.file) {
                Ok(Some(canonical)) => break (hold, canonical),
                Ok(None) => None,
                Err(error) => Some(error),
            };
            drop(hold);
            match refused {
                Some(error) => return Err(error),
                None if tries == LOCK_TRIES => {
                    return Err(io::Error::other(LockNameRefusal { tries }));
                }
                None => {}
            }
        };
        #[cfg(test)]
        super::replay_control::act_ahead_of("ownerLockDirectory");
        // A refusal of the directory's lock drops `hold`, which gives the lock file's lock back.
        let held = Self::held(&directory, taker)?;
        let mut lock = Self {
            _file: Arc::new(hold),
            _held: held,
            directory,
            owner,
            state_dir: canonical,
            named,
            kept: Vec::new(),
            lent: std::cell::OnceCell::new(),
            _one_thread: std::marker::PhantomData,
        };
        if sweep {
            lock.kept = lock.sweep();
        }
        Ok(lock)
    }

    /// Sweeps the held directory's staging names of `OWNER_RECORDS` and returns the sweep's report, as
    /// [`acquire`](Self::acquire) does behind its checks and [`take_kept`](Self::take_kept) returns it there.
    #[must_use]
    pub(crate) fn sweep(&self) -> Vec<KeptStaging> {
        let (directory, owner) = (&self.directory, self.owner);
        let own = |_: &[u8], staged: &File| Mappings::staged_beside(directory, owner, staged);
        let [mappings, authority] = OWNER_RECORDS;
        sweep(
            directory,
            &[
                Family {
                    whole: &own,
                    ..mappings
                },
                authority,
            ],
        )
    }

    /// LOCK-FILE: makes the lock file of `directory`, where the caller's pin found no entry, for a caller that
    /// is `owner`, the user the directory's lock file is held to. The create fails where an entry stands by
    /// then. [`stood`](Self::stood) applies the same [`owner_writable`](Self::owner_writable) step to the
    /// initial pin and the pin obtained after `AlreadyExists`.
    ///
    /// # Errors
    ///
    /// The error of the read of `/proc/thread-self`, whose owner is the calling thread's effective user;
    /// `PermissionDenied`, with no file made, for a caller that is another user than `owner`; the create's
    /// error. On `AlreadyExists`, `made` propagates errors from pinning the entry or from [`stood`](Self::stood).
    fn made(directory: &HeldDirectory, owner: u32) -> io::Result<File> {
        let caller = Self::caller()?;
        if caller != owner {
            let absent = format!(
                "the directory of user {owner} holds no lock file {LOCK_NAME}, and user {caller} makes none there"
            );
            return Err(io::Error::new(io::ErrorKind::PermissionDenied, absent));
        }
        let name = OsStr::new(LOCK_NAME);
        let create = LOCK_FLAGS | libc::O_CREAT | libc::O_EXCL;
        #[cfg(test)]
        super::replay_control::act_ahead_of("ownerLockMade");
        match directory.entry(name, create, LOCK_MODE) {
            Err(stands) if stands.kind() == io::ErrorKind::AlreadyExists => {
                Self::stood(directory, &directory.entry(name, LOCK_PIN, 0)?, owner)
            }
            made => made,
        }
    }

    /// The calling thread's effective user, which procfs reports as the owner of `/proc/thread-self`.
    fn caller() -> io::Result<u32> {
        Ok(fs::metadata("/proc/thread-self")?.uid())
    }

    /// LOCK-FILE: `stood` gives the initial pin and the pin obtained after `AlreadyExists` the same
    /// [`owner_writable`](Self::owner_writable) step before the open.
    fn stood(directory: &HeldDirectory, pinned: &File, owner: u32) -> io::Result<File> {
        Self::owner_writable(directory, pinned, owner)?;
        standing(OsStr::new(LOCK_NAME), pinned)
    }

    /// LOCK-FILE: holds a lock file to an inode of its own, from what the descriptor the caller opened reads:
    /// `links`, the names of its inode, and `mounted`, whether it stands on the mount of the directory it was
    /// opened in.
    ///
    /// # Errors
    ///
    /// `PermissionDenied` for an inode with another count of names than one, then for one on another mount.
    pub(super) fn sole(links: u64, mounted: bool) -> io::Result<()> {
        let refused = |why: String| Err(io::Error::new(io::ErrorKind::PermissionDenied, why));
        if links != 1 {
            return refused(format!(
                "the lock file {LOCK_NAME} has {links} names, and a lock file has one"
            ));
        }
        if !mounted {
            return refused(format!(
                "the lock file {LOCK_NAME} stands on another mount than its directory"
            ));
        }
        Ok(())
    }

    /// LOCK-FILE: An unprivileged owner needs the owner write bit to open the lock file for writing.
    /// `owner_writable` grants owner write access through the pin before the open. `owner_writable` uses the
    /// pin's `/proc/thread-self/fd` path because `fchmod` rejects `O_PATH` descriptors. `owner_writable`
    /// requires [`sole`](Self::sole) before the mode change.
    ///
    /// `owner_writable` changes the mode before the open only when the calling thread's effective user is the
    /// file's owner. A non-owner who relies on the group or other write bit would lose that access to a mode
    /// of `0o600`. That caller opens the file with the mode as it stood, and [`tightened`](Self::tightened)
    /// sets the mode on the opened descriptor.
    ///
    /// # Errors
    ///
    /// `owner_writable` propagates errors from the pin's metadata read, [`caller`](Self::caller), the mount
    /// read, [`sole`](Self::sole) and the mode change.
    fn owner_writable(directory: &HeldDirectory, pinned: &File, owner: u32) -> io::Result<()> {
        let found = pinned.metadata()?;
        if !found.is_file() || found.uid() != owner || found.mode() & 0o200 != 0 {
            return Ok(());
        }
        if Self::caller()? != found.uid() {
            return Ok(());
        }
        Self::sole(found.nlink(), directory.shares_mount(pinned)?)?;
        let through = format!("/proc/thread-self/fd/{}", pinned.as_raw_fd());
        fs::set_permissions(through, fs::Permissions::from_mode(LOCK_MODE))
    }

    /// LOCK-FILE: sets the mode of `file`, a lock file of the expected owner that the caller opened and whose
    /// mode read `mode` at that open, to `0o600` where it is another.
    fn tightened(file: &File, mode: u32) -> io::Result<()> {
        if mode & 0o7777 == LOCK_MODE {
            return Ok(());
        }
        file.set_permissions(fs::Permissions::from_mode(LOCK_MODE))
    }

    /// LOCK-FILE: judges `mode`, which a lock file's descriptor reads behind the change of its mode to `0o600`.
    ///
    /// # Errors
    ///
    /// `PermissionDenied` where a group or other permission bit stands in `mode`.
    pub(super) fn closed(mode: u32) -> io::Result<()> {
        if mode & 0o077 == 0 {
            return Ok(());
        }
        let open = format!(
            "the lock file {LOCK_NAME} reads mode {:o} behind its change to {LOCK_MODE:o}",
            mode & 0o7777
        );
        Err(io::Error::new(io::ErrorKind::PermissionDenied, open))
    }

    /// `checked` requires the caller to hold the lock on `file`. It returns the canonical path of `given`
    /// when `file` reads a mode no other user can open it by, that path and `given` each name `directory`
    /// and the `bind.lock` entry of `directory` is `file`.
    fn checked(
        given: &Path,
        directory: &HeldDirectory,
        file: &File,
    ) -> io::Result<Option<PathBuf>> {
        #[cfg(test)]
        super::replay_control::act_ahead_of("ownerLockHeld");
        // LOCK-FILE: the mode is read back on the locked descriptor, since the change's return is no proof of it.
        Self::closed(file.metadata()?.mode())?;
        let canonical = fs::canonicalize(given)?;
        #[cfg(test)]
        super::replay_control::act_ahead_of("ownerLockNames");
        let labelled = opened_path(&canonical, libc::O_PATH | libc::O_NOFOLLOW, 0)?;
        let reached = opened_path(given, libc::O_PATH, 0)?;
        OtherDirectory::unless_same(directory, &reached)?;
        if OtherDirectory::unless_same(directory, &labelled).is_err() {
            return Err(io::Error::other(OTHER_DIRECTORY));
        }
        #[cfg(test)]
        super::replay_control::act_ahead_of("ownerLockLook");
        let named = match directory.links(OsStr::new(LOCK_NAME), file) {
            Err(absent) if absent.kind() == io::ErrorKind::NotFound => false,
            named => named?,
        };
        Ok(named.then_some(canonical))
    }

    fn held(directory: &HeldDirectory, taker: Option<Taker>) -> io::Result<Arc<DirectoryHold>> {
        let held = directory.readable()?;
        match alone_on(&held, DIRECTORY_BYTE)? {
            true => Ok(Arc::new(DirectoryHold { held, taker })),
            false => Err(io::Error::new(
                io::ErrorKind::WouldBlock,
                DirectoryLockRefusal,
            )),
        }
    }

    /// [`acquire`](Self::acquire) saves `fs::canonicalize(state_dir)` and returns the lock when that path
    /// names the held directory by device and inode. `fs::canonicalize` of the same `state_dir` gives the
    /// same text while the directory and its ancestors keep their names and each link of the path keeps its
    /// target, so the text comparisons in `held_dir_with`, `release_under` and `released_within` of the test
    /// build's measurement cell hold.
    /// After a rename, the saved path can resolve to a different entry or fail to resolve; the lock's own
    /// lookups go through [`directory`](Self::directory).
    pub(crate) fn state_dir(&self) -> &Path {
        &self.state_dir
    }

    /// `named` returns the absolute form of the path supplied to `acquire` or, after `reached_by`, to
    /// `reached_by`. Both keep the path's symbolic links as written.
    pub(crate) fn named(&self) -> &Path {
        &self.named
    }

    pub(crate) fn reached_by(mut self, named: &Path) -> io::Result<Self> {
        self.named = std::path::absolute(named)?;
        Ok(self)
    }

    pub fn directory(&self) -> &HeldDirectory {
        &self.directory
    }

    /// `is_at` checks that `path` resolves to the directory this lock holds.
    ///
    /// # Errors
    ///
    /// `is_at` returns the lookup error of `path` or of the held directory, and an `Other` error
    /// carrying [`OtherDirectory`] when `path` resolves to another entry.
    pub(crate) fn is_at(&self, path: &Path) -> io::Result<()> {
        let named = opened_path(path, libc::O_PATH, 0)?;
        OtherDirectory::unless_same(&self.directory, &named)
    }

    /// The share holds the lock's file and the directory's descriptor with the `OwnerLock`, so the lock stays
    /// behind the `OwnerLock`'s drop, and the last of them to drop ends it as LOCK-END states.
    pub(crate) fn share(&self) -> OwnerLockShare {
        OwnerLockShare {
            _file: Arc::clone(&self._file),
            _held: Arc::clone(&self._held),
        }
    }

    /// `held_copy` duplicates the descriptor that carries the read lock on [`DIRECTORY_BYTE`]. The duplicate
    /// shares that descriptor's open file description, as a copy inherited across `fork` does.
    #[cfg(test)]
    pub(super) fn held_copy(&self) -> io::Result<File> {
        self._held.held.try_clone()
    }

    /// `file_copy` duplicates the descriptor that carries the lock of `bind.lock`. The duplicate shares that
    /// descriptor's open file, as a copy inherited across `fork` does.
    #[cfg(test)]
    pub(super) fn file_copy(&self) -> io::Result<File> {
        self._file.file.try_clone()
    }

    /// `take_kept` returns the staging entries the acquisition sweep retained, and leaves the lock holding none.
    pub fn take_kept(&mut self) -> Vec<KeptStaging> {
        std::mem::take(&mut self.kept)
    }

    /// Reads the `mappings` entry of the directory the lock holds, through the lock's descriptor of that
    /// directory, so the binding a driver attaches is the one this lock serializes. Each call reads the entry as
    /// it then stands.
    ///
    /// # Errors
    ///
    /// `Io` for an absent or unreadable file, with `ELOOP` for a final symbolic link and `InvalidData` for a
    /// non-regular, oversized or non-UTF-8 file, then the parse errors of [`Mappings::read`].
    pub fn mappings(&self) -> Result<Mappings, MappingsError> {
        Mappings::ruled_in(&self.directory, &self.state_dir)
    }

    /// [`entered`](Self::entered) uses `entry` as a fallback NVMe mapping for this lock.
    ///
    /// # Errors
    ///
    /// Returns `Mappings` if `mappings()` fails, `Mapped` if the file supplies an NVMe mapping, and
    /// `Twice` if the lock already holds a lent entry.
    pub fn lend_entry(&self, entry: NvmeBinding) -> Result<(), Unlent> {
        let mappings = self.mappings().map_err(Unlent::Mappings)?;
        if mappings.nvme.is_some() {
            return Err(Unlent::Mapped);
        }
        self.lent.set(entry).map_err(|_| Unlent::Twice)
    }

    /// Returns [`mappings`](Self::mappings) with the lent entry as the NVMe mapping when the file holds none.
    pub(crate) fn entered(&self) -> Result<Mappings, MappingsError> {
        let mut mappings = self.mappings()?;
        if mappings.nvme.is_none() {
            mappings.nvme = self.lent.get().cloned();
        }
        Ok(mappings)
    }

    /// [`mappings`](Self::mappings) where `accept` admits the metadata of the file the read opened, so a rule of
    /// owner and mode judges the descriptor whose bytes are decoded.
    ///
    /// # Errors
    ///
    /// The errors of [`mappings`](Self::mappings), and `Io` of kind `InvalidData` for metadata `accept` refuses.
    pub(crate) fn mappings_where(
        &self,
        accept: impl FnOnce(&fs::Metadata) -> bool,
    ) -> Result<Mappings, MappingsError> {
        Mappings::read_in_where(&self.directory, OsStr::new(MAPPINGS_NAME), accept)
    }

    pub(crate) fn mappings_pin(&self) -> io::Result<(File, io::Result<super::local_fs::Magic>)> {
        let pin = self.directory.pinned(OsStr::new(MAPPINGS_NAME))?;
        let kind = super::binder::file_system_type(pin.as_fd());
        Ok((pin, kind))
    }

    pub(crate) fn mappings_of(
        pin: &File,
        accept: impl FnOnce(&fs::Metadata) -> bool,
    ) -> Result<Mappings, MappingsError> {
        Mappings::read_pinned(OsStr::new(MAPPINGS_NAME), pin, accept)
    }

    /// `mappings_digested_of` returns the record that `pin` holds and the SHA-256 digest of the exact bytes it
    /// decoded.
    pub(crate) fn mappings_digested_of(
        pin: &File,
        accept: impl FnOnce(&fs::Metadata) -> bool,
    ) -> Result<(Mappings, String), MappingsError> {
        Mappings::read_digested_pinned(OsStr::new(MAPPINGS_NAME), pin, accept)
    }
}

#[derive(Debug)]
pub(crate) struct OwnerLockShare {
    _file: Arc<FileHold>,
    _held: Arc<DirectoryHold>,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct DirectoryLockRefusal;

impl DirectoryLockRefusal {
    pub fn of(error: &io::Error) -> Option<Self> {
        error.get_ref()?.downcast_ref::<Self>().copied()
    }
}

impl std::fmt::Display for DirectoryLockRefusal {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.write_str(
            "another open of the state directory holds the owner lock's byte of the directory: \
             a holder lives, or two acquisitions read each other and both gave way, so try again",
        )
    }
}

impl std::error::Error for DirectoryLockRefusal {}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct LockNameRefusal {
    pub tries: u32,
}

impl LockNameRefusal {
    pub fn of(error: &io::Error) -> Option<Self> {
        error.get_ref()?.downcast_ref::<Self>().copied()
    }
}

impl std::fmt::Display for LockNameRefusal {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        let Self { tries } = self;
        write!(
            f,
            "the lock file {LOCK_NAME} was removed, moved aside or replaced under each of {tries} tries at its lock"
        )
    }
}

impl std::error::Error for LockNameRefusal {}

/// [`OwnerLock::acquire`] returns it inside an error of kind `Other`.
#[derive(Clone, Copy, PartialEq, Eq)]
pub(crate) struct OtherDirectory {
    /// The device and inode of the held directory.
    pub(crate) held: (u64, u64),
    /// The device and inode of the checked entry.
    pub(crate) named: (u64, u64),
    /// The mount IDs of the held directory and of the checked entry, where the two are one inode on two mounts.
    pub(crate) mounts: Option<(u64, u64)>,
}

impl OtherDirectory {
    /// `of` returns a copy of `OtherDirectory` when `error` carries it as its immediate payload.
    pub(crate) fn of(error: &io::Error) -> Option<Self> {
        error.get_ref()?.downcast_ref::<Self>().copied()
    }

    fn unless_same(directory: &HeldDirectory, named: &File) -> io::Result<()> {
        let mounts = match directory.alias(named)? {
            Alias::Same => return Ok(()),
            Alias::Other => None,
            Alias::Mounts(held, named) => Some((held, named)),
        };
        let place = |entry: fs::Metadata| (entry.dev(), entry.ino());
        Err(io::Error::other(Self {
            held: place(directory.metadata()?),
            named: place(named.metadata()?),
            mounts,
        }))
    }
}

const OTHER_DIRECTORY: &str = "the state path names another directory than the one its lock holds";

impl std::fmt::Display for OtherDirectory {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.write_str(OTHER_DIRECTORY)
    }
}

impl std::fmt::Debug for OtherDirectory {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        std::fmt::Debug::fmt(OTHER_DIRECTORY, f)
    }
}

impl std::error::Error for OtherDirectory {}

/// The refusal of an owner lock whose file another user owns than the directory it stands in, which
/// [`OwnerLock::acquire`] returns inside an error of kind `PermissionDenied`.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct LockOwnerRefusal {
    /// The owner of the opened lock file.
    pub owner: u32,
    /// The owner the lock file is held to: the opened directory's.
    pub directory: u32,
}

impl LockOwnerRefusal {
    /// The refusal `error` carries, where it carries one.
    pub fn of(error: &io::Error) -> Option<Self> {
        error.get_ref()?.downcast_ref::<Self>().copied()
    }
}

impl std::fmt::Display for LockOwnerRefusal {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        let Self { owner, directory } = self;
        write!(
            f,
            "the lock file {LOCK_NAME} is owned by user {owner}, not by user {directory}, the owner of its directory"
        )
    }
}

impl std::error::Error for LockOwnerRefusal {}

/// A device's lock, held as long as the open file it was taken on. A caller that gives a thread its own descriptor
/// table drops the guard on that thread, since the file's descriptor stands in that table.
#[derive(Debug)]
pub struct DeviceLock {
    _file: File,
}

impl DeviceLock {
    /// Acquires `bdf`'s lock in `dir` if `dir` passes the permission checks and its owner matches the owner of
    /// `/proc/thread-self`.
    ///
    /// If the first directory open fails, `acquire` requests recursive creation with mode `0o700` and retries the
    /// open after successful creation. Creation uses the caller's filesystem user ID, and `acquire` applies the same
    /// type, mode and owner checks to the directory it opens after creation. The lookup of `<bdf>.lock` starts at the
    /// checked directory's descriptor, through its `/proc/thread-self/fd` path; `bdf` must be one path component, as
    /// a PCI address is. `acquire` uses the exact text of `bdf` to name `<bdf>.lock`, so every holder of a PCI
    /// function's lock passes its canonical sysfs name, `dddd:bb:dd.f` in lowercase hexadecimal.
    ///
    /// Every holder of an address's lock must name the same underlying directory. `acquire` checks `dir` alone, so
    /// the caller keeps `dir` and each directory above it from replacement by another user from the first
    /// acquisition's open of `dir` until no acquisition of `dir` is in progress and no guard of it is held.
    ///
    /// The caller keeps each `<bdf>.lock` entry of `dir` bound to the same file through an acquisition in progress
    /// and through each guard's lifetime, including under maintenance that runs as the directory's owner.
    ///
    /// # Errors
    ///
    /// In the order of the checks:
    ///
    /// - Errors from reading the metadata of `/proc/thread-self` propagate, including when procfs is unavailable at
    ///   `/proc` or the kernel predates Linux 3.17.
    /// - `InvalidInput` when `bdf` is not a canonical PCI address: `dddd:bb:dd.f` in lowercase hexadecimal with the
    ///   device below 32 and the function below 8.
    /// - If opening `/proc/sys/kernel/overflowuid` fails, the returned error preserves the open error's kind.
    ///   If the open succeeds and the read fails with `NotFound`, the caller receives `Other`. Both error
    ///   messages name the path.
    /// - `InvalidData` when the file opened at `/proc/sys/kernel/overflowuid` resides on a file system other than
    ///   procfs.
    /// - `InvalidData` when `/proc/sys/kernel/overflowuid` holds text other than decimal digits and one line feed.
    /// - `PermissionDenied` when the expected owner is the kernel's overflow user ID. Every check above runs before
    ///   `dir` is touched.
    /// - When the first open of `dir` fails, creation errors propagate: an existing regular file, a dangling symlink
    ///   or a symlink to a non-directory as the final component of `dir` yields `AlreadyExists`. A trailing `/` or
    ///   `/.` after a symlink makes it a traversed component, which the opens follow, and the checks then judge its
    ///   target.
    /// - The open after creation maps `ENOTDIR` and `ELOOP` to `PermissionDenied`, as for a symlink to a directory
    ///   as the final component of `dir`; its other errors propagate.
    /// - The metadata read of the descriptor: its error propagates.
    /// - `PermissionDenied`, before any lock entry is opened or made, when the descriptor's metadata shows a
    ///   non-directory, any group or other permission bit, or an owner other than the owner of `/proc/thread-self`.
    ///   The owner refusal's message names `dir`, its owner and the expected owner.
    /// - For a lock entry that stands, read on a pin of the entry with no open for data: `ELOOP` for a symlink
    ///   lock entry and `PermissionDenied` for every other entry that is no regular file, such as a FIFO with or
    ///   without a reader. Then the errors of a regular file's open for writing through the pin: `Other` where
    ///   the pin's `/proc/thread-self/fd` path names no entry, and `InvalidData` that carries the held
    ///   directory's `Misplaced::Unread` where the opened file is another than the pin's or stands on another
    ///   mount, or where a read of either's identity fails, or of either's mount with another error than
    ///   `Unsupported`. `Interrupted` where `EINTR` ends a pin, the create or that open and each of its retries.
    ///   Other pin, open and create errors propagate. Then `WouldBlock` while another holder has the lock;
    ///   other locking errors propagate.
    pub fn acquire(dir: &Path, bdf: &str) -> io::Result<Self> {
        let owner = fs::metadata("/proc/thread-self")?.uid();
        Self::acquire_for_owner(dir, bdf, owner)
    }

    fn acquire_for_owner(dir: &Path, bdf: &str, owner: u32) -> io::Result<Self> {
        if !canonical_bdf(bdf) {
            return Err(io::Error::new(
                io::ErrorKind::InvalidInput,
                format!("device lock address {bdf:?} is not a canonical PCI address"),
            ));
        }
        let file = locked(lock_directory_entry(dir, &format!("{bdf}.lock"), owner)?)?;
        Ok(Self { _file: file })
    }

    /// Both guards share the lock. The kernel releases it when the last guard drops.
    ///
    /// # Errors
    ///
    /// `share` returns an error if descriptor duplication fails.
    pub(crate) fn share(&self) -> io::Result<Self> {
        self._file.try_clone().map(|file| Self { _file: file })
    }

    /// [`acquire`](Self::acquire) with `owner` as the expected owner, so a test can exercise owner-mismatch
    /// rejection on its own directory by supplying a different UID.
    #[cfg(test)]
    pub(super) fn acquire_expecting_owner(dir: &Path, bdf: &str, owner: u32) -> io::Result<Self> {
        Self::acquire_for_owner(dir, bdf, owner)
    }
}

/// Opens the entry `name` of the device lock directory `dir` for a caller whose effective user is `owner`. It opens
/// `dir`, making it where the first open fails, holds the opened directory to the checks of [`DeviceLock::acquire`],
/// and opens the entry through that descriptor's `/proc/thread-self/fd` path: an entry that stands is pinned, its
/// type is read on the pin and a regular file is opened for writing alone through the pin, and an absent entry is
/// made with mode `0o600` by a create that fails where an entry stands by then. A device lock, the route-step lock
/// and the table's `budgets.lock` each take their lock on the file this returns, so each opens its entry in the
/// checked directory. A budget entry is a lock of the directory too, and the table opens it through a descriptor
/// of its own (`table` of `owner_budgets.rs`).
///
/// Callers supply a single normal path component as `name`: a canonical PCI address with `.lock`,
/// [`ROUTE_STEP_LOCK`], or the table's `budgets.lock`.
///
/// # Errors
///
/// Those [`DeviceLock::acquire`] lists from the read of `/proc/sys/kernel/overflowuid` to the errors of the entry's
/// pin, open and create, in that order.
pub(super) fn lock_directory_entry(dir: &Path, name: &str, owner: u32) -> io::Result<File> {
    if owner == overflow_uid()? {
        return Err(OverflowUserRefusal::error(
            Path::new(OVERFLOW_UID),
            OverflowUserCause::ExpectedOwner(owner),
            format!(
                "device lock directory {} refused: expected owner {owner} is the kernel's overflow user ID",
                dir.display()
            ),
        ));
    }
    let held = match open_directory(dir) {
        Ok(held) => held,
        Err(_) => {
            DirBuilder::new().recursive(true).mode(0o700).create(dir)?;
            // Recursive creation can succeed when `dir` is a symlink to a directory. If `open_directory`
            // encounters a symlink as the final component of `dir`, it fails with `ENOTDIR` or `ELOOP`, mapped
            // to `PermissionDenied`.
            open_directory(dir).map_err(|error| match error.raw_os_error() {
                Some(libc::ENOTDIR | libc::ELOOP) => io::ErrorKind::PermissionDenied.into(),
                _ => error,
            })?
        }
    };
    let meta = held.metadata()?;
    if !meta.is_dir() || meta.mode() & 0o077 != 0 {
        return Err(io::ErrorKind::PermissionDenied.into());
    }
    if meta.uid() != owner {
        return Err(io::Error::new(
            io::ErrorKind::PermissionDenied,
            format!(
                "device lock directory {} has owner {}, expected owner {owner}",
                dir.display(),
                meta.uid()
            ),
        ));
    }
    let path = format!("/proc/thread-self/fd/{}/{name}", held.as_raw_fd());
    lock_entry(Path::new(&path), 0o600)
}

/// ROUTE-STEP: the host's route-step lock, held as long as the open file it was taken on.
#[derive(Debug)]
pub(super) struct RouteStepLock {
    _file: File,
}

impl RouteStepLock {
    /// Takes the route-step lock in `dir`, the device lock directory, and waits for it for [`ROUTE_STEP_WAIT`] at
    /// the most while another holder has it ([`acquire_within`](Self::acquire_within)).
    ///
    /// # Errors
    ///
    /// As [`acquire_within`](Self::acquire_within).
    pub(super) fn acquire(dir: &Path) -> io::Result<Self> {
        Self::acquire_within(dir, ROUTE_STEP_WAIT)
    }

    /// Takes the route-step lock in `dir`, the device lock directory, and waits for it for `bound` at the most
    /// while another holder has it: another replay's guard, a bind's guard over its last capture and move of an
    /// ENI, or a program that a replay started holding the lock's file and that has not exited.
    ///
    /// `acquire_within` opens its entry, [`ROUTE_STEP_LOCK`], as [`DeviceLock::acquire`] opens a device's: in a
    /// directory held to that function's checks, with the owner of `/proc/thread-self` as the expected owner, and
    /// through the checked directory's `/proc/thread-self/fd` path. An entry that stands is pinned, its type is read
    /// on the pin and a regular file is opened for writing alone through the pin; a missing entry is made by a
    /// create that fails where an entry stands by then. The caller's duties
    /// toward `dir`, the directories above it and the lock entry are the ones `DeviceLock::acquire` states, and one
    /// more: no file is mounted at the entry. A file mounted there can be a device lock's, and the request would
    /// wait on it.
    ///
    /// The guard ends its hold by closing its descriptor and by no unlock: an unlock through one descriptor of the
    /// open file would end the lock for a program that holds another. A bind, which hands the file to no program,
    /// turns the guard into a hold that unlocks ([`unlocked_at_drop`](Self::unlocked_at_drop)).
    ///
    /// # Errors
    ///
    /// Those of [`DeviceLock::acquire`] but its `InvalidInput` and its `WouldBlock`; `PermissionDenied`, ahead of
    /// the lock request, for an opened entry that has another count of names than one; `TimedOut` where the lock's
    /// holder kept it past `bound`; the error of a thread that cannot be started for the wait; and an error of the
    /// lock request other than its interruption by a signal.
    pub(super) fn acquire_within(dir: &Path, bound: Duration) -> io::Result<Self> {
        let owner = fs::metadata("/proc/thread-self")?.uid();
        let file = waited(lock_directory_entry(dir, ROUTE_STEP_LOCK, owner)?, bound)?;
        Ok(Self { _file: file })
    }

    /// ROUTE-STEP: turns the guard into a bind's hold of the lock, which unlocks as it drops ([`RouteStepHold`]).
    /// It is only for a guard whose file no program was started holding: a replay's guard, whose file its `ip`
    /// holds, is never turned into a hold.
    pub(super) fn unlocked_at_drop(self) -> RouteStepHold {
        RouteStepHold(self)
    }
}

/// ROUTE-STEP: a bind's hold of the route-step lock, from ahead of its last capture of an ENI to the end of that
/// ENI's move. It unlocks as it drops, ahead of the close of its descriptor. A bind hands the lock's file to no
/// program, so no other descriptor of that open file is meant to keep the lock: the unlock ends the lock for each
/// of them, as for the copy a child forked from an embedding process holds until its exec. The bind's own
/// rollback then takes the lock on another open file with no wait for such a copy. A replay's guard
/// ([`RouteStepLock`]) never unlocks, since the `ip` that writes its routes holds a copy to its exit.
#[derive(Debug)]
pub(super) struct RouteStepHold(RouteStepLock);

impl Drop for RouteStepHold {
    fn drop(&mut self) {
        // An unlock that fails leaves the lock to the close that follows, which ends it once no copy stands.
        let _ = self.0._file.unlock();
    }
}

/// ROUTE-STEP: the open file the lock is taken on, for the run of a route command that is started holding it
/// (`Kernel::run_holding`).
impl AsFd for RouteStepLock {
    fn as_fd(&self) -> BorrowedFd<'_> {
        self._file.as_fd()
    }
}

/// ROUTE-STEP: `RouteStepRefusal` identifies lock acquisition failures by type while preserving the original
/// `ErrorKind`.
#[derive(Debug)]
pub(super) struct RouteStepRefusal {
    dir: PathBuf,
    failed: io::Error,
}

impl RouteStepRefusal {
    pub(super) fn of(error: &io::Error) -> bool {
        (error.get_ref()).is_some_and(|cause| cause.is::<Self>())
    }

    pub(super) fn error(dir: &Path, failed: io::Error) -> io::Error {
        let dir = dir.to_owned();
        io::Error::new(failed.kind(), Self { dir, failed })
    }
}

impl std::fmt::Display for RouteStepRefusal {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        let Self { dir, failed } = self;
        write!(f, "the route-step lock in {}: {failed}", dir.display())
    }
}

impl std::error::Error for RouteStepRefusal {}

/// Reads the user ID that the kernel reports for every user the caller's user namespace leaves unmapped. The
/// file opened at `/proc/sys/kernel/overflowuid` must reside on procfs.
pub(crate) fn overflow_uid() -> io::Result<u32> {
    #[cfg(test)]
    if let Some(path) = STAND_IN_OVERFLOW.with_borrow(Clone::clone) {
        return overflow_uid_at(&path);
    }
    overflow_uid_held(Path::new(OVERFLOW_UID))
}

#[cfg(test)]
thread_local! {
    /// When set, [`overflow_uid`] on the calling test thread reads this file in place of
    /// `/proc/sys/kernel/overflowuid`.
    pub(super) static STAND_IN_OVERFLOW: std::cell::RefCell<Option<PathBuf>> =
        const { std::cell::RefCell::new(None) };
}

#[cfg(test)]
pub(super) fn overflow_uid_at(path: &Path) -> io::Result<u32> {
    overflow_uid_read(path, None)
}

/// `overflow_uid_held` reads the overflow user ID from `path`. The opened file's `fstatfs` type must be procfs.
///
/// # Errors
///
/// `overflow_uid_held` reports both failures through [`OverflowUserRefusal`]. A filesystem type mismatch sets
/// the cause to `OverflowUserCause::Unread(io::ErrorKind::InvalidData)`; an `fstatfs` error sets it to
/// `OverflowUserCause::Unread(error.kind())`, where [`Opened::read`] returns `error`.
pub(super) fn overflow_uid_held(path: &Path) -> io::Result<u32> {
    overflow_uid_read(path, Some(libc::PROC_SUPER_MAGIC))
}

/// With `Some(kind)`, the opened file's `fstatfs` type must equal `kind`.
fn overflow_uid_read(path: &Path, kind: Option<super::local_fs::Magic>) -> io::Result<u32> {
    let unread = |error: io::Error| {
        OverflowUserRefusal::error(
            path,
            OverflowUserCause::Unread(error.kind()),
            format!("{}: {error}", path.display()),
        )
    };
    let malformed = |shown: String| {
        OverflowUserRefusal::error(
            path,
            OverflowUserCause::Malformed,
            format!("{} reads {shown}", path.display()),
        )
    };
    let bytes = HeldDirectory::regular_at(path, false)
        .and_then(|file| {
            if let Some(kind) = kind {
                let type_of = || super::local_fs::type_of(file.as_fd());
                let found = Opened::Named(path.as_os_str()).read("fstatfs", type_of)?;
                if found != kind {
                    let other = format!(
                        "its file system's type reads {found:#x}, and the kernel's file stands on type {kind:#x}"
                    );
                    return Err(io::Error::new(io::ErrorKind::InvalidData, other));
                }
            }
            let read = || super::host::Host::bytes_within(file, OVERFLOW_BYTES);
            Opened::Named(path.as_os_str()).read("read", read)
        })
        .map_err(unread)?
        .ok_or_else(|| malformed(format!("more than {OVERFLOW_BYTES} bytes")))?;
    let text = String::from_utf8(bytes).map_err(|error| malformed(format!("{error}")))?;
    text.strip_suffix('\n')
        .filter(|digits| !digits.is_empty() && digits.bytes().all(|byte| byte.is_ascii_digit()))
        .and_then(|digits| digits.parse().ok())
        .ok_or_else(|| malformed(format!("{text:?}")))
}

/// The length of `u32::MAX` in decimal digits with its line feed, the longest text of a valid overflow user ID.
const OVERFLOW_BYTES: u64 = 11;

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum OverflowUserCause {
    Unread(io::ErrorKind),
    Malformed,
    ExpectedOwner(u32),
}

impl OverflowUserCause {
    fn kind(self) -> io::ErrorKind {
        match self {
            Self::Unread(kind) => kind,
            Self::Malformed => io::ErrorKind::InvalidData,
            Self::ExpectedOwner(_) => io::ErrorKind::PermissionDenied,
        }
    }
}

/// The refusal an `io::Error` carries from a check of the kernel's overflow user ID. [`OwnerLock::acquire`],
/// [`DeviceLock::acquire`] with every other lock of its directory, and each check of a state directory through
/// `Trusted::read` return it. A failed read of the overflow user ID keeps its `io::ErrorKind`, a malformed text
/// yields `InvalidData`, and an expected owner that equals the overflow user ID yields `PermissionDenied`.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct OverflowUserRefusal {
    path: PathBuf,
    cause: OverflowUserCause,
}

impl OverflowUserRefusal {
    /// `of` returns the refusal carried by `error`, or `None` for other errors. The two `acquire` functions and
    /// `prepare_state_dir` pass the carrying error on unchanged.
    pub fn of(error: &io::Error) -> Option<Self> {
        let carried = error.get_ref()?.downcast_ref::<Carried>()?;
        Some(carried.refusal.clone())
    }

    #[cfg(test)]
    pub(crate) fn expected_owner(owner: u32) -> Self {
        Self {
            path: OVERFLOW_UID.into(),
            cause: OverflowUserCause::ExpectedOwner(owner),
        }
    }

    fn error(path: &Path, cause: OverflowUserCause, message: String) -> io::Error {
        let refusal = Self {
            path: path.to_owned(),
            cause,
        };
        io::Error::new(cause.kind(), Carried { refusal, message })
    }
}

impl std::fmt::Display for OverflowUserRefusal {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        write!(f, "path={}", self.path.display())?;
        match self.cause {
            OverflowUserCause::Unread(kind) => write!(f, " unread error={kind:?}"),
            OverflowUserCause::Malformed => f.write_str(" malformed"),
            OverflowUserCause::ExpectedOwner(owner) => write!(f, " expected-owner={owner}"),
        }
    }
}

#[derive(Debug)]
struct Carried {
    refusal: OverflowUserRefusal,
    message: String,
}

impl std::fmt::Display for Carried {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.write_str(&self.message)
    }
}

impl std::error::Error for Carried {}

/// Opens `dir` as a path descriptor of a directory: a symlink as the final component of `dir` fails with `ENOTDIR`
/// or `ELOOP`. `O_PATH` requires no read permission on `dir`, so it permits mode `0o300`.
pub(crate) fn open_directory(dir: &Path) -> io::Result<File> {
    let flags = libc::O_PATH | libc::O_DIRECTORY | libc::O_NOFOLLOW;
    opened_path(dir, flags, 0)
}
