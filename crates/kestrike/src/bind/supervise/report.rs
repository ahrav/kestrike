//! The report file of a supervised host, in the supervisor's state directory: the bytes of the latest host
//! report sealed in the supervisor's process, replaced whole at each seal. The file is the report of that
//! one state directory's lab store, under that directory's host number, shard and key: a reader merges no
//! two directories' files and reads none as the whole host's (ONE-AGENT of `agent`).
//!
//! Invariants owned by this module:
//!
//! - REPORT-WHOLE: [`install`] writes a seal's bytes into a new file at the report's staging name, which it
//!   creates exclusively, sets that file's mode to `0o600` on its descriptor, whatever the process's umask
//!   left of the mode its create asked for, and renames it over the report file. While the host runs and the
//!   file's write-back has not failed, a reader that opens the report file's name therefore reads the bytes
//!   of one seal, the earlier one or the new one, and no part of either, in a file its owner alone reads and
//!   writes. An install that fails ahead of its rename leaves the report file as it stood, and removes its
//!   staging file where that removal succeeds. A caller runs one install of a state directory at a time:
//!   [`install`] takes no lock, and two installs at once could publish a file that one of them still writes.
//! - LATEST-ALONE: the file holds one seal and no history, and nothing is synced, the file or the directory:
//!   the file is no record. Behind a crash of the host its name can hold the earlier seal, none, or a file
//!   that is empty, cut short or of other bytes than a seal's, since a rename can reach the disk ahead of
//!   its file's bytes, and a staging entry can stand; a report's own length and tag refuse such bytes. The
//!   file can also be stale. A reader judges the report it holds by the writer boot, the sequence and the
//!   stamp its bytes carry, and by nothing of the file.
//! - NAME-APART: the report's name is no record's name and no staging name, and its staging name is the name
//!   with the record writer's staging suffix, which is the staging name of no record of the owner lock. An
//!   acquisition of that lock, which sweeps the staging entries of its records, passes over both.
//! - FIRST-KEEPS: until an install of its supervision has succeeded, the supervisor's agent looks at what
//!   stands under the report's name ahead of each install ([`first`]), and installs over no entry but one an
//!   install can have left: no entry, or a regular file that holds no byte, that begins with a report's
//!   magic or that begins with zero bytes, by its first four bytes or by all the bytes of a shorter file,
//!   which are what LATEST-ALONE says a crash can leave of a seal. Every other entry is kept as it stands, a
//!   link, a directory and a file of other bytes among them: a principal key file that a configuration
//!   placed under the name, ahead of the admission that reserves it in every state directory, begins with
//!   the digits of a principal. The install is declined with words that name the entry, the supervision
//!   goes on, and the next seal that falls due is installed once the entry is moved away. Behind one
//!   install that succeeded the agent looks no more: the file is then an install's. The look and the
//!   rename are two steps, so an entry laid under the name between them is replaced, and a file of another
//!   writer that begins as a report or with zero bytes is replaced as a report is.

use std::ffi::OsStr;
use std::fs::Permissions;
use std::io::{self, Write};
use std::os::unix::fs::{FileExt, PermissionsExt};

use super::super::held_directory::HeldDirectory;
use super::super::mappings::STAGING_SUFFIX;
use crate::failover::report::MAGIC;

/// The name of the report file in the state directory.
pub const REPORT_NAME: &str = "report";

/// Replaces the report file of `state` with `report`, the bytes of one sealed host report (REPORT-WHOLE). An
/// entry at the staging name that is no directory is one an earlier install left ahead of its rename, and is
/// removed first.
///
/// # Errors
///
/// The error of the staging file's create, of the removal of an entry that stands at its name, as for a
/// directory there, of the change of mode, of the write or of the rename. Behind each the report file holds
/// what it held, and the staging file is removed where that removal succeeds. A write at the process's
/// file size limit returns its error only where the process ignores or blocks `SIGXFSZ`, which the shell's
/// caller owes, with what a caller that blocks it owes ahead of its unblock (`supervise` of `shell`); under
/// the signal's default action the process ends in the write.
pub(super) fn install(state: &HeldDirectory, report: &[u8]) -> io::Result<()> {
    let name = OsStr::new(REPORT_NAME);
    let mut staging = name.to_owned();
    staging.push(STAGING_SUFFIX);
    let create = libc::O_WRONLY | libc::O_CREAT | libc::O_EXCL;
    let mut file = match state.entry(&staging, create, 0o600) {
        Err(stands) if stands.kind() == io::ErrorKind::AlreadyExists => {
            state.unlink(&staging)?;
            state.entry(&staging, create, 0o600)?
        }
        opened => opened?,
    };
    let installed = file
        .set_permissions(Permissions::from_mode(0o600))
        .and_then(|()| file.write_all(report))
        .and_then(|()| state.rename(&staging, name));
    if installed.is_err() {
        // A staging file whose removal fails as well stands until the next install, which removes it first.
        let _ = state.unlink(&staging);
    }
    installed
}

/// [`install`] behind the look of FIRST-KEEPS: the report file of `state` is replaced with `report` only
/// where what stands under its name is what an install can have left. The agent calls it until one call
/// has returned `Ok`, and [`install`] from then on.
///
/// # Errors
///
/// With nothing written and the entry as it stood: `InvalidData`, in words that name the entry, for a
/// regular file whose first bytes are neither a report's magic nor zero bytes; the error of the entry's
/// pin or open, in such words, as for a link, a directory or a FIFO under the name; and the error of the
/// read of the file's first bytes. Behind the look, as [`install`].
pub(super) fn first(state: &HeldDirectory, report: &[u8]) -> io::Result<()> {
    let kept = "and it is kept; a seal is installed once the entry is moved away";
    let mut head = [0; MAGIC.len()];
    let read = match state.regular(OsStr::new(REPORT_NAME), false) {
        Ok(stands) => stands.read_at(&mut head, 0)?,
        Err(absent) if absent.kind() == io::ErrorKind::NotFound => 0,
        Err(error) => {
            let unopened = format!(
                "the entry {REPORT_NAME:?} of the state directory does not open as a regular file \
                 ({error}), {kept}"
            );
            return Err(io::Error::new(error.kind(), unopened));
        }
    };
    // A read of a regular file is short only at the file's end, so a file of fewer bytes is judged by all
    // of them, and one of none is an install's.
    let head = &head[..read];
    if !MAGIC.starts_with(head) && head.iter().any(|byte| *byte != 0) {
        let unknown = format!(
            "the entry {REPORT_NAME:?} of the state directory is no host report by its first bytes, {kept}"
        );
        return Err(io::Error::new(io::ErrorKind::InvalidData, unknown));
    }
    install(state, report)
}
