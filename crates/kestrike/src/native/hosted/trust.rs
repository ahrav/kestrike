//! The rule of trust a hosted start holds its directories and its mappings file to: the program `kestrike-client` for its state directory, its records and its mappings, and a linked [`start`](super::start) for the mappings it is given.
//!
//! Invariants owned by this module:
//!
//! - ONE RULE OF OWNER: a start takes its devices and its peers' next hops from the mappings file, so that file, the directory it stands in and every directory above it are ones only root and the starting thread's user own and can write, and no path to them reads an entry of a proc file system. An owner that reads as the kernel's overflow user ID is one an unmapped user may be, and is trusted for no directory and no file. Both starts call the functions here and neither holds a copy of the rule.
//! - A CLIENT'S INVENTORY: a hosted start is a client's, and a client binds its network interface alone, so the mappings a start decodes record that interface and no storage controller. The native environment may attach every device an inventory records, an owner's controller among them, and the list of those devices is made with no role; the two starts are where the role is known, so both hold the mappings they decoded to [`client_inventory`], under the lock and ahead of every native stage.

use std::fs::File;
use std::os::fd::AsFd;
use std::os::unix::fs::MetadataExt;
use std::path::{Path, PathBuf};

use crate::bind::{
    HeldDirectory, Host, Mappings, MappingsError, OtherDirectory, OwnerLock, PathFault, Trusted,
};

/// The rule of trust one step holds its directories, its records and the
/// mappings file to: root and the step's user, each only where it differs
/// from the kernel's overflow user ID. The step's user is the calling
/// thread's effective user, which procfs reports as the owner of
/// `/proc/thread-self`, as the device lock and the host's file rules read
/// it: `/proc/self` names the thread group's leader, whose credentials
/// can differ from the thread's that opens and makes the step's files. A
/// step reads the rule once.
///
/// # Errors
///
/// The line of a user or an overflow user ID that cannot be read.
pub(crate) fn trust() -> Result<Trusted, String> {
    let own = std::fs::metadata("/proc/thread-self");
    let own = own.map_err(|error| format!("this thread's user: {error}"))?;
    Trusted::read(own.uid()).map_err(|error| format!("the rule of owner: {error}"))
}

/// Whether `path`, as spelled, is at or below `/proc` or a proc mount point
/// of `mounts`.
fn in_proc(mounts: &[PathBuf], path: &Path) -> bool {
    path.starts_with("/proc") || mounts.iter().any(|mount| path.starts_with(mount))
}

pub(super) struct Admitted {
    /// The directory's canonical path.
    pub(super) path: PathBuf,
    /// `held` contains a duplicate of the descriptor the walk judged or the error from `HeldDirectory::duplicate`.
    pub(super) held: std::io::Result<HeldDirectory>,
}

#[cfg(test)]
type Walked = Box<dyn FnMut(&Path)>;

#[cfg(test)]
thread_local! {
    /// After the walk, [`private`] passes `directory` to the calling thread's registered hook, even if the walk refused the path.
    pub(crate) static WALKED: std::cell::RefCell<Option<Walked>> =
        const { std::cell::RefCell::new(None) };
    /// The next [`followed`] call on this thread returns this errno.
    pub(crate) static UNFOLLOWED: std::cell::Cell<Option<i32>> = const { std::cell::Cell::new(None) };
}

/// `followed` has the kernel resolve `directory` as spelled. The walk reads each link's text itself, so a link
/// the kernel declines to follow, as on a `nosymfollow` mount, fails here with the lookup's error.
fn followed(directory: &Path) -> std::io::Result<()> {
    #[cfg(test)]
    if let Some(errno) = UNFOLLOWED.take() {
        return Err(std::io::Error::from_raw_os_error(errno));
    }
    std::fs::metadata(directory).map(drop)
}

/// Refuses `directory` unless only owners `trusted` admits own and can
/// write it and every directory above it, each on a local file system
/// type, and unless its path reads no entry of a proc file system of
/// `host`'s mount table: such an entry, as `/proc/self/cwd`, names another
/// directory to each process that reads it. Returns the admitted
/// directory's canonical path.
pub(super) fn private(host: &Host, directory: &Path, trusted: Trusted) -> Result<Admitted, String> {
    let mounts = host.proc_mounts();
    let mounts = mounts.map_err(|error| format!("the mount table: {error}"))?;
    let admitted = trusted.judged_outside_proc(directory, &mounts);
    let admitted = admitted.map(|(path, judged)| Admitted {
        path,
        held: followed(directory).and_then(|()| HeldDirectory::duplicate(judged.as_fd())),
    });
    #[cfg(test)]
    WALKED.with_borrow_mut(|walked| walked.iter_mut().for_each(|walked| walked(directory)));
    admitted.map_err(|refused| {
        let entry = refused.path;
        let unexamined = |line: String| match &refused.cause {
            Some(error) => format!("{line}: {error}"),
            None => line,
        };
        let absent = |error: &std::io::Error| error.kind() == std::io::ErrorKind::NotFound;
        match refused.fault {
            PathFault::Proc => format!(
                "{entry:?} is an entry of a proc file system, which names another directory to another process"
            ),
            PathFault::Unread if refused.cause.as_ref().is_some_and(absent) => {
                format!("{entry:?} names no entry")
            }
            PathFault::Unread => unexamined(unread(&entry)),
            PathFault::FileSystem(kind) => format!(
                "{entry:?} is to stand on a local file system type: its file system's type reads {kind:#x}"
            ),
            PathFault::Owner(owner) => format!(
                "{entry:?} is to be owned by root or this user: its owner reads user {owner}"
            ),
            PathFault::Overflow(owner) => format!(
                "{entry:?} is to be owned by root or this user: its owner reads user {owner}, the kernel's overflow user ID, which an unmapped user shows"
            ),
            PathFault::Writable(mode) => format!(
                "{entry:?} is to be writable by root and this user alone: its mode reads {mode:04o}"
            ),
            PathFault::Unresolved => unexamined(format!(
                "{entry:?} could not be resolved: its canonical form, the current directory or a link's target is unreadable, or the path passes more links than the kernel follows"
            )),
        }
    })
}

fn unread(entry: &Path) -> String {
    format!(
        "{entry:?} is to stand: it could not be opened, or its file system's type, owner and mode could not be read"
    )
}

fn proc_entry(entry: &Path) -> String {
    format!(
        "{entry:?} is an entry of a proc file system, which reads as another file to another process"
    )
}

pub(super) fn pinned(lock: &OwnerLock, entry: &Path) -> Result<std::io::Result<File>, String> {
    let (pin, kind) = match lock.mappings_pin() {
        Ok(pinned) => pinned,
        Err(error) => return Ok(Err(error)),
    };
    match kind {
        Ok(libc::PROC_SUPER_MAGIC) => Err(proc_entry(entry)),
        Ok(_) => Ok(Ok(pin)),
        Err(_) => Err(unread(entry)),
    }
}

pub(super) fn two_mounts(state: &Path, state_mount: u64, bound: &Path, bound_mount: u64) -> String {
    format!(
        "the state directory {state:?} and the mappings' directory {bound:?} are one directory on two mounts, mount {state_mount} and mount {bound_mount}: a start shares one lock between the two paths only where both reach the directory through one mount"
    )
}

pub(super) fn elsewhere(path: &Path, other: OtherDirectory) -> String {
    let ((judged_dev, judged_ino), (named_dev, named_ino)) = (other.held, other.named);
    if let Some((judged, named)) = other.mounts {
        return format!(
            "{path:?} came to lead to another directory between this step's walk of the path and its lock: the walk judged inode {judged_ino} of device {judged_dev:#x} on mount {judged}, and the path leads to that inode on mount {named}"
        );
    }
    format!(
        "{path:?} came to lead to another directory between this step's walk of the path and its lock: the walk judged inode {judged_ino} of device {judged_dev:#x}, and the path leads to inode {named_ino} of device {named_dev:#x}"
    )
}

/// Refuses `entry`, the canonical path of an admitted directory joined
/// with one name, where it is at or below a proc mount point of `host`'s
/// mount table, as a proc file mounted on the entry is: it reads as
/// another file to each process that opens it.
pub(super) fn outside_proc(host: &Host, entry: &Path) -> Result<(), String> {
    let mounts = host.proc_mounts();
    let mounts = mounts.map_err(|error| format!("the mount table: {error}"))?;
    if in_proc(&mounts, entry) {
        return Err(proc_entry(entry));
    }
    Ok(())
}

/// Whether `entry`, a record or the mappings file, is one that an owner
/// `trusted` admits owns and no other user can write: the rule the
/// directories are held to, for the file a start takes its facts from.
pub(super) fn owned(entry: &std::fs::Metadata, trusted: Trusted) -> bool {
    trusted.admits(entry.uid()) && entry.mode() & 0o022 == 0
}

/// `held_by` formats `entry`'s owner and mode for an access-rejection message.
pub(super) fn held_by(entry: &std::fs::Metadata) -> String {
    let (owner, mode) = (entry.uid(), entry.mode() & 0o7777);
    format!("it is user {owner}'s, with mode {mode:04o}")
}

/// Refuses `mappings` unless they are a client's inventory: its network
/// interface and no storage controller. An inventory that records a
/// controller is an owner's, whose environment may attach that controller,
/// and one that records no interface gives a client no port.
///
/// # Errors
///
/// The line of each rule the inventory met, the controller's first, joined
/// by `; `: a controller beside no interface reads both.
pub(super) fn client_inventory(mappings: &Mappings) -> Result<(), String> {
    let rules = [
        (
            mappings.nvme.is_some(),
            "the inventory records a storage controller, so it is an owner's: a client binds its network interface alone",
        ),
        (
            mappings.eni.is_none(),
            "the inventory records no network interface",
        ),
    ];
    let met: Vec<&str> = rules
        .into_iter()
        .filter_map(|(met, line)| met.then_some(line))
        .collect();
    if met.is_empty() {
        return Ok(());
    }
    Err(met.join("; "))
}

/// `ruled_mappings` checks the trust rule on the same file it reads from `lock`'s directory.
///
/// # Errors
///
/// `ruled_mappings` returns an outer `Err` when the file fails the trust rule.
pub(crate) fn ruled_mappings(
    lock: &OwnerLock,
    named: &Path,
    trusted: Trusted,
) -> Result<Result<Mappings, MappingsError>, String> {
    let mut ruled = None;
    let mappings = lock.mappings_where(|entry| {
        #[cfg(test)]
        super::JUDGED.with_borrow_mut(|judged| judged.iter_mut().for_each(|judged| judged(entry)));
        let admits = owned(entry, trusted);
        ruled = (!admits).then(|| held_by(entry));
        admits
    });
    match ruled {
        Some(held_by) => Err(format!(
            "the mappings file {named:?} is to be a regular file that root or this user owns and no other user can write: {held_by}"
        )),
        None => Ok(mappings),
    }
}
