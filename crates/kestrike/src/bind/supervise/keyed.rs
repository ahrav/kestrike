//! The shell's one read of its host's identity: the host key and the verified assignment of the supervised
//! state directory, taken under the owner lock ahead of the first start.
//!
//! Invariants owned by this module:
//!
//! - ONE-READ: the shell calls [`read`] once in a supervision, ahead of its first start. The call takes the
//!   owner lock of the state directory with no wait and reads `host.key` and `assignment` once, through the
//!   lock's own reader behind its directory check (`OwnerLock::keyed_assignment`), so the key it returns is
//!   the one the assignment's tag verified under. No other function of the shell reads either file, and no
//!   start of a child repeats the read. The read writes nothing of its own. The lock's acquisition writes
//!   what every acquisition of it does: it makes the lock's file where none stands and its caller is the
//!   directory's owner, sets the mode of a lock file that stands to `0o600`, and sweeps the staging entries
//!   of the lock's records.
//! - HELD-DIRECTORY: the read takes the owner lock in the directory the supervisor's record holds
//!   (`OwnerLock::acquire_held`), so the lock's file, the two files and the mappings record resolve in the
//!   directory whose lock the supervisor took, whatever the state directory's path names by then. The
//!   acquisition holds the path to that directory as well: where the path names another directory by then,
//!   or none, it refuses, and the read refuses as [`Refused::Lock`], the class of every refusal of the
//!   acquisition.
//! - GUARD-ENDS-AHEAD: the lock's guard is a local of [`read`] and ends ahead of its return, and the lock's
//!   descriptor closes with it. The shell therefore holds no owner lock when it starts a child, no child
//!   inherits one, and a child's own acquisition meets none of its supervisor's.
//! - AS-INTENDED: under the same lock the assignment's instance is held to the instance the supervision
//!   names for its attachment, and its volume to the volume the state directory's mappings record binds and
//!   to the volume the supervision names, whose statuses alone the shell counts. So a key is returned only
//!   beside an assignment of that instance and that volume. That the instance is the one the process runs
//!   on is no part of the read: a child's own admission confirms it.
//! - CLASS-NAMED: a refusal is a [`Refused`], whose text names the step that refused and holds no byte of a
//!   file. A held lock is a refusal as every other is: the read has no form without the lock. The type
//!   holds the steps of the agent's construction behind a read that passed as well (`agent`), so one type
//!   names every way a supervisor ends with no agent. The shell
//!   says a refusal through `Shell::say`, on the stream a supervision hands it for its own lines
//!   (`Supervision::err`), and writes nothing of it into the record, whose kinds of line gain none. The line
//!   is the prefix of every line of the shell, `agent none:` and the class's word, closed by one line feed
//!   as each line of the shell is. A class's word holds no line feed and no carriage return, so the refusal
//!   is one line to a reader that splits at the line feed alone.
//! - ABSENT-NAMED: three refusals name what a later start can find otherwise, each apart from the refusal of
//!   its class and under that class's word. [`Refused::Held`] is the lock that another holder has, the
//!   acquisition's `WouldBlock` and no other failure of it. [`Refused::NoKey`] and [`Refused::NoAssignment`]
//!   are a `host.key` and an `assignment` at whose name no entry stands. The read's own refusal does not
//!   tell an absent file from one that stands and does not read, so behind a refusal of the class `host key`
//!   or `assignment`, which the lock's reader gives only once its directory check has passed, and under
//!   the same lock, the read looks once at that entry's own metadata in the held directory
//!   (`HeldDirectory::link_metadata`): the look opens nothing for data, follows no link and is no second
//!   read of the file. `NotFound` alone is absent. An entry of any kind that stands, a dangling link among
//!   them, and a look that fails otherwise keep the class's own refusal. A file that arrives between the
//!   read and the look reads as standing and keeps its class. What the shell does with the three is
//!   STARTS-ASSIGNED of `shell`.

use std::ffi::OsStr;
use std::fmt;
use std::io;
use std::path::Path;

use super::super::OwnerLock;
use super::super::held_directory::HeldDirectory;
use super::super::{ASSIGNMENT_NAME, HOST_KEY_NAME};
use crate::failover::admission::AdmissionError;
use crate::failover::assignment::{AssignmentError, AuthenticatedAssignment};
use crate::failover::attachments::InstanceId;
use crate::failover::records::VolumeId;

/// The step that refused and left the supervisor with no agent (CLASS-NAMED): a step of the read, or behind
/// a read that passed, a step of the agent's construction.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(super) enum Refused {
    /// The owner lock was not taken: its acquisition failed otherwise than on another holder, or the state
    /// directory's path names another directory than the supervisor's record holds.
    Lock,
    /// Another holder has the owner lock (ABSENT-NAMED).
    Held,
    /// The state directory failed the lock's directory check.
    Directory,
    /// `host.key` stands and did not read as a private file of the directory's owner that holds a key.
    Key,
    /// No entry stands at the name `host.key` (ABSENT-NAMED).
    NoKey,
    /// `assignment` stands and did not read as a private file of the directory's owner at an assignment's
    /// length.
    Assignment,
    /// No entry stands at the name `assignment` (ABSENT-NAMED).
    NoAssignment,
    /// The assignment's bytes were refused behind their read: by their version, by their tag under the host
    /// key, or by a field behind a tag that verified.
    Verification,
    /// The assignment names another instance than the supervision names for its attachment.
    Instance,
    /// The mappings record did not read, binds no volume, or binds another volume than the assignment names;
    /// or the assignment names another volume than the supervision.
    Volume,
    /// The agent's constructor refused the time namespace of the supervisor's process.
    TimeNamespace,
    /// The agent's constructor built no detector over its bounds.
    Watch,
    /// The draw of the agent's boot nonce or of the report writer's failed.
    Nonce,
}

impl fmt::Display for Refused {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.write_str(match self {
            Self::Lock | Self::Held => "lock",
            Self::Directory => "state directory",
            Self::Key | Self::NoKey => "host key",
            Self::Assignment | Self::NoAssignment => "assignment",
            Self::Verification => "verification",
            Self::Instance => "instance",
            Self::Volume => "volume",
            Self::TimeNamespace => "time namespace",
            Self::Watch => "watch",
            Self::Nonce => "nonce",
        })
    }
}

/// The class of a refusal of the lock's keyed read, which refuses for its directory check, for the host key
/// and for the assignment alone. It is applied to that one read: another source of an admission error
/// names its classes itself.
fn keyed_refusal(refused: AdmissionError) -> Refused {
    match refused {
        AdmissionError::HostKey => Refused::Key,
        AdmissionError::Assignment(AssignmentError::Length) => Refused::Assignment,
        AdmissionError::Assignment(_) => Refused::Verification,
        _ => Refused::Directory,
    }
}

/// The refusal of the keyed read under `lock` as ABSENT-NAMED names it: `refused` itself, but for a refusal
/// of the class `host key` or `assignment` over a name at which the one look finds no entry.
fn by_its_entry(lock: &OwnerLock, refused: Refused) -> Refused {
    let (name, absent) = match refused {
        Refused::Key => (HOST_KEY_NAME, Refused::NoKey),
        Refused::Assignment => (ASSIGNMENT_NAME, Refused::NoAssignment),
        other => return other,
    };
    match lock.directory().link_metadata(OsStr::new(name)) {
        Err(looked) if looked.kind() == io::ErrorKind::NotFound => absent,
        _ => refused,
    }
}

#[cfg(test)]
thread_local! {
    /// The guard a planted read kept, for its control to release.
    pub(super) static KEPT: std::cell::RefCell<Option<OwnerLock>> =
        const { std::cell::RefCell::new(None) };
}

/// The host key of the state directory `held`, which the path `state` names, and the assignment that
/// verified under it, read once under the owner lock, which the call takes with no wait and releases ahead
/// of its return (ONE-READ, HELD-DIRECTORY, GUARD-ENDS-AHEAD). The assignment names `instance` and `volume`,
/// the instance and the volume of the supervision (AS-INTENDED).
///
/// # Errors
///
/// The [`Refused`] of the step that refused. Nothing of the files is returned beside it.
pub(super) fn read(
    held: &HeldDirectory,
    state: &Path,
    (instance, volume): (InstanceId, VolumeId),
) -> Result<([u8; 32], AuthenticatedAssignment), Refused> {
    let lock = OwnerLock::acquire_held(held, state).map_err(|refused| match refused.kind() {
        io::ErrorKind::WouldBlock => Refused::Held,
        _ => Refused::Lock,
    })?;
    let read = intended(&lock, instance, volume);
    #[cfg(test)]
    if super::shell::PLANT.get() == Some(super::shell::Plant::KeepsTheGuard) {
        KEPT.set(Some(lock));
        return read;
    }
    drop(lock);
    read
}

/// The read under `lock`: the key and the verified assignment, where the assignment names `instance`, the
/// volume the locked directory's mappings record binds, and `volume` (AS-INTENDED).
fn intended(
    lock: &OwnerLock,
    instance: InstanceId,
    volume: VolumeId,
) -> Result<([u8; 32], AuthenticatedAssignment), Refused> {
    let keyed = lock.keyed_assignment().map_err(keyed_refusal);
    let (key, assignment) = keyed.map_err(|refused| by_its_entry(lock, refused))?;
    let named = assignment.fields();
    if named.instance != instance.as_str() {
        return Err(Refused::Instance);
    }
    let mapped = lock.mappings().ok().and_then(|mappings| mappings.nvme);
    match mapped {
        Some(nvme) if nvme.volume == named.volume && named.volume == volume.as_str() => {
            Ok((key, assignment))
        }
        _ => Err(Refused::Volume),
    }
}
