//! The rule of trust a hosted start holds its directories and its mappings file to: the program `kestrike-client` for its state directory, its records and its mappings, and a linked [`start`](super::start) for the mappings it is given.
//!
//! Invariants owned by this module:
//!
//! - ONE RULE OF OWNER: a start takes its devices and its peers' next hops from the mappings file, so that file, the directory it stands in and every directory above it are ones only root and the starting thread's user own and can write, and no path to them reads an entry of a proc file system. An owner that reads as the kernel's overflow user ID is one an unmapped user may be, and is trusted for no directory and no file. Both starts call the functions here and neither holds a copy of the rule.
//! - A CLIENT'S INVENTORY: a hosted start is a client's, and a client binds its network interface alone, so the mappings a start decodes record that interface and no storage controller. The native environment may attach every device an inventory records, an owner's controller among them, and the list of those devices is made with no role. The rule's function is the bring-up's, [`client_inventory`], which holds every start whose stage brings no device to it ahead of the arena and the environment. This module names that function for the two starts, whose own hold stands earlier: on the mappings they decoded, under the lock and ahead of every native stage, so each refuses with its own line and gives its locks back.

use std::fs::File;
use std::os::fd::AsFd;
use std::os::unix::fs::MetadataExt;
use std::path::{Path, PathBuf};

pub(super) use super::super::bringup::client_inventory;
use crate::bind::local_fs::{Magic, local};
pub(super) use crate::bind::owned;
use crate::bind::{
    HeldDirectory, Mappings, MappingsError, OtherDirectory, OwnerLock, OwnerPlace, PathFault,
    Trusted, Unruled, drive_above,
};

/// The mappings alone show the same devices for a client's interface and for one owner's below a shared drive,
/// so `client_record` also reads the record above the lock's directory.
pub(super) fn client_record(lock: &OwnerLock, mappings: &Mappings) -> Result<(), String> {
    client_inventory(mappings)?;
    match drive_above(lock.state_dir()) {
        Ok(None) => Ok(()),
        Ok(Some(OwnerPlace { root, .. })) => Err(format!(
            "the record stands in an owner's directory of the drive that the record in {root:?} names: a client binds a network interface of its own"
        )),
        Err(error) => Err(format!(
            "the record above its directory did not read, so the start cannot tell an owner's interface from a client's: {error:?}"
        )),
    }
}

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

pub(super) struct Admitted {
    /// The directory's canonical path.
    pub(super) path: PathBuf,
    /// `held` contains a duplicate of the descriptor the walk judged or the error from `HeldDirectory::duplicate`.
    pub(super) held: std::io::Result<HeldDirectory>,
}

/// A refusal of the walk or of the pinned entry. It prints as its sentence prints, under a caller's width and precision as well, and a caller that returns a line takes it as one.
pub(super) struct Faulted {
    /// Whether the refused entry is one of a proc file system, the one fault that the linked start names as a kind of its own.
    pub(super) proc: bool,
    sentence: String,
}

impl std::fmt::Display for Faulted {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        std::fmt::Display::fmt(&self.sentence, f)
    }
}

impl From<Faulted> for String {
    fn from(faulted: Faulted) -> Self {
        faulted.sentence
    }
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

/// The walk requires that only owners admitted by `trusted` own or can write `directory` or any of its ancestors.
/// The walk rejects proc file system entries because paths such as `/proc/self/cwd` can resolve to different directories for different processes.
/// It reads each entry's file system type from the descriptor it opened for that entry.
pub(super) fn private(directory: &Path, trusted: Trusted) -> Result<Admitted, Faulted> {
    let admitted = trusted.judged_outside_proc(directory);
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
        let proc = matches!(
            refused.fault,
            PathFault::Proc | PathFault::FileSystem(libc::PROC_SUPER_MAGIC)
        );
        let sentence = match refused.fault {
            PathFault::Proc | PathFault::FileSystem(libc::PROC_SUPER_MAGIC) => format!(
                "{entry:?} is an entry of a proc file system, which names another directory to another process"
            ),
            PathFault::Unread if refused.cause.as_ref().is_some_and(absent) => {
                format!("{entry:?} names no entry")
            }
            PathFault::Unread => unexamined(unread(&entry)),
            PathFault::FileSystem(kind) => foreign(&entry, kind),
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
        };
        Faulted { proc, sentence }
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

fn foreign(entry: &Path, kind: Magic) -> String {
    format!(
        "{entry:?} is to stand on a local file system type: its file system's type reads {kind:#x}"
    )
}

/// The directory walk and `pinned` enforce the same local file system requirement. `pinned` checks the type reported for the mappings descriptor it returns.
pub(super) fn pinned(lock: &OwnerLock, entry: &Path) -> Result<std::io::Result<File>, Faulted> {
    let (pin, kind) = match lock.mappings_pin() {
        Ok(pinned) => pinned,
        Err(error) => return Ok(Err(error)),
    };
    let faulted = |proc, sentence| Err(Faulted { proc, sentence });
    match kind {
        Ok(libc::PROC_SUPER_MAGIC) => faulted(true, proc_entry(entry)),
        Ok(kind) if !local(kind) => faulted(false, foreign(entry, kind)),
        Ok(_) => Ok(Ok(pin)),
        Err(_) => faulted(false, unread(entry)),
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

/// `held_by` formats `entry`'s owner and mode for an access-rejection message.
pub(super) fn held_by(entry: &std::fs::Metadata) -> String {
    held(entry.uid(), entry.mode() & 0o7777)
}

fn held(owner: u32, mode: u32) -> String {
    format!("it is user {owner}'s, with mode {mode:04o}")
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
    let mappings = trusted.ruled(named, |rule| {
        lock.mappings_where(|entry| {
            #[cfg(test)]
            super::JUDGED
                .with_borrow_mut(|judged| judged.iter_mut().for_each(|judged| judged(entry)));
            rule(entry)
        })
    });
    let unruled = match &mappings {
        Err(MappingsError::Io(error)) => Unruled::of(error),
        _ => None,
    };
    match unruled {
        Some(Unruled { owner, mode, .. }) => Err(format!(
            "the mappings file {named:?} is to be a regular file that root or this user owns and no other user can write: {}",
            held(*owner, *mode)
        )),
        None => Ok(mappings),
    }
}
