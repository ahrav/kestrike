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

use std::ffi::OsStr;
use std::fs::Permissions;
use std::io::{self, Write};
use std::os::unix::fs::PermissionsExt;

use super::super::held_directory::HeldDirectory;
use super::super::mappings::STAGING_SUFFIX;

/// The name of the report file in the state directory.
pub const REPORT_NAME: &str = "report";

#[cfg(test)]
thread_local! {
    /// The bytes of each report that an [`install`] of the calling thread renamed into place, in the
    /// installs' order: what a supervision's writer installed, kept by the install itself and apart from
    /// what a reader of the file saw between two installs. A case empties the list and takes it.
    pub(super) static INSTALLED: std::cell::RefCell<Vec<Vec<u8>>> =
        const { std::cell::RefCell::new(Vec::new()) };
}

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
    #[cfg(test)]
    if installed.is_ok() {
        INSTALLED.with_borrow_mut(|installed| installed.push(report.to_vec()));
    }
    installed
}
