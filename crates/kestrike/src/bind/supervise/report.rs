//! The report file of a supervised host, in the supervisor's state directory: the bytes of the latest host
//! report sealed in the supervisor's process, replaced whole at each seal.
//!
//! Invariants owned by this module:
//!
//! - REPORT-WHOLE: [`install`] writes a seal's bytes into a new file at the report's staging name, which it
//!   creates exclusively, sets that file's mode to `0o600` on its descriptor, whatever the process's umask
//!   left of the mode its create asked for, and renames it over the report file. A reader that opens the
//!   report file's name therefore reads the bytes of one seal, the earlier one or the new one, and no part
//!   of either, in a file its owner alone reads and writes. An install that fails ahead of its rename leaves
//!   the report file as it stood and removes its staging file.
//! - LATEST-ALONE: the file holds one seal and no history, and nothing is synced, the file or the directory:
//!   the file is no record, and a crash can leave the earlier seal or none. The file can therefore be
//!   stale, and a reader judges the report it holds by the writer boot, the sequence and the stamp its bytes
//!   carry, and by nothing of the file.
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

/// Replaces the report file of `state` with `report`, the bytes of one sealed host report (REPORT-WHOLE). An
/// entry at the staging name is one an earlier install left ahead of its rename, and is removed first.
///
/// # Errors
///
/// The error of the staging file's create, of the removal of an entry that stands at its name, of the
/// change of mode, of the write or of the rename. Behind each the report file holds what it held, and the
/// staging file is removed where that removal succeeds.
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
        // A staging file whose removal fails as well is removed by the next install.
        let _ = state.unlink(&staging);
    }
    installed
}
