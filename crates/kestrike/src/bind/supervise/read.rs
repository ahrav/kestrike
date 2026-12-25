//! The shell's one read of its host's identity: the host key and the verified assignment of the supervised
//! state directory, taken under the owner lock ahead of the first start.
//!
//! Invariants owned by this module:
//!
//! - ONE-READ: the shell calls [`keyed`] once in a supervision, ahead of its first start. The call takes the
//!   owner lock of the state directory with no wait and reads `host.key` and `assignment` once, through the
//!   lock's own reader behind its directory check (`OwnerLock::keyed_assignment`), so the key it returns is
//!   the one the assignment's tag verified under. No other function of the shell reads either file, and no
//!   start of a child repeats the read. The read writes nothing of its own. The lock's acquisition writes
//!   what every acquisition of it does: it makes the lock's file where none stands and its caller is the
//!   directory's owner, sets the mode of a lock file that stands to `0o600`, and sweeps the staging entries
//!   of the lock's records.
//! - PATH-ANEW: the read takes the state directory by its path, as the owner lock's acquisition does, and
//!   not by the descriptor the supervisor's record holds: the acquisition opens the path once more and
//!   resolves the lock's file, the two files and the mappings record in the directory that open reached.
//!   Where the path names no directory by then, the read refuses as [`Refused::Lock`]. Where it names
//!   another directory than the one the record holds, the lock taken, what its acquisition writes
//!   (ONE-READ) and every byte read are that directory's: the read refuses by what it finds there, or returns
//!   that directory's key and assignment beside a record of the first. Neither changes a start.
//! - GUARD-ENDS-AHEAD: the lock's guard is a local of [`keyed`] and ends ahead of its return, and the lock's
//!   descriptor closes with it. The shell therefore holds no owner lock when it starts a child, no child
//!   inherits one, and a child's own acquisition meets none of its supervisor's.
//! - VOLUME-BOUND: under the same lock the assignment's volume is held to the volume the state directory's
//!   mappings record binds, so a key is returned only beside an assignment of that volume. The read takes
//!   nothing of a supervision but its state directory: it judges no instance, since a supervision names
//!   none, and it does not compare the volume a supervision names for its record's lines.
//! - CLASS-NAMED: a refusal is a [`Refused`], whose text names the step that refused and holds no byte of a
//!   file. A held lock is a refusal as every other is: the read has no form without the lock. The shell
//!   says a refusal through `Shell::say`, on the stream a supervision hands it for its own lines
//!   (`Supervision::err`), and writes nothing of it into the record, whose kinds of line are `start`, `end`,
//!   `line` and `cut`. The line is the prefix of every line of the shell, `agent none:` and the class's
//!   word, closed by one line feed as each line of the shell is. A class's word holds no line feed and no
//!   carriage return, so the refusal is one line to a reader that splits at the line feed alone.

use std::fmt;
use std::path::Path;

use super::super::OwnerLock;
use crate::failover::admission::AdmissionError;
use crate::failover::assignment::{AssignmentError, AuthenticatedAssignment};

/// The step of the read that refused (CLASS-NAMED).
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(super) enum Refused {
    /// The owner lock was not taken: another process holds it, or its acquisition failed.
    Lock,
    /// The state directory failed the lock's directory check.
    Directory,
    /// `host.key` did not read as a private file of the directory's owner that holds a key.
    Key,
    /// `assignment` did not read as a private file of the directory's owner at an assignment's length.
    Assignment,
    /// The assignment's bytes were refused behind their read: by their version, by their tag under the host
    /// key, or by a field behind a tag that verified.
    Verification,
    /// The mappings record did not read, binds no volume, or binds another volume than the assignment names.
    Volume,
}

impl fmt::Display for Refused {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.write_str(match self {
            Self::Lock => "lock",
            Self::Directory => "state directory",
            Self::Key => "host key",
            Self::Assignment => "assignment",
            Self::Verification => "verification",
            Self::Volume => "volume",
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

#[cfg(test)]
thread_local! {
    /// The guard a planted read kept, for its control to release.
    pub(super) static KEPT: std::cell::RefCell<Option<OwnerLock>> =
        const { std::cell::RefCell::new(None) };
}

/// The host key of `state` and the assignment that verified under it, read once under the owner lock, which
/// the call takes with no wait and releases ahead of its return (ONE-READ, GUARD-ENDS-AHEAD, VOLUME-BOUND).
///
/// # Errors
///
/// The [`Refused`] of the step that refused. Nothing of the files is returned beside it.
pub(super) fn keyed(state: &Path) -> Result<([u8; 32], AuthenticatedAssignment), Refused> {
    let lock = OwnerLock::acquire(state).map_err(|_| Refused::Lock)?;
    let read = bound(&lock);
    #[cfg(test)]
    if super::shell::PLANT.get() == Some(super::shell::Plant::KeepsTheGuard) {
        KEPT.set(Some(lock));
        return read;
    }
    drop(lock);
    read
}

/// The read under `lock`: the key and the verified assignment, where the assignment names the volume the
/// locked directory's mappings record binds (VOLUME-BOUND).
fn bound(lock: &OwnerLock) -> Result<([u8; 32], AuthenticatedAssignment), Refused> {
    let (key, assignment) = lock.keyed_assignment().map_err(keyed_refusal)?;
    let mapped = lock.mappings().ok().and_then(|mappings| mappings.nvme);
    match mapped {
        Some(nvme) if nvme.volume == assignment.fields().volume => Ok((key, assignment)),
        _ => Err(Refused::Volume),
    }
}
