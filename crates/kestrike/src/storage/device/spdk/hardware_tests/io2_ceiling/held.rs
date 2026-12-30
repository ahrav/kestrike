//! The state directory a run holds: its guard, its owner lock, and the checks made through their descriptors.
//!
//! - ONE-DIRECTORY: the owner lock is taken through the guard's descriptor, so its file is opened in the guarded directory, and made there where none stands, whatever the state path names by then. The state path is compared with that directory once, directly behind the acquisition, and a path that names another one at that read refuses the run. A path moved later is not found here.

use std::os::unix::fs::MetadataExt;
use std::path::Path;

use super::super::cell::binding::{self, Host, OwnerLock};
use super::super::cell::measure::{Device, marked, state_rule};
use super::super::cell::record::IDENTITY;
use super::super::cell::state;
use super::super::io2::measure::{AdmittedDir, GUARDED_ELSEWHERE};
use super::super::io2::tenure::identity;

/// Holds the locked directory `held` to the cell's rule of a state directory, a directory outside `/run` of mode 0700 that `owner` owns, and to no owner file and no identity record in it. Only a missing entry reads as absent. An owner file would authorize a warm open of a volume whose bytes are fio's. An identity record is the claim of a run that can have passed its probe and not yet bound the volume, which the run's own mark would not refuse.
pub(super) fn held_admitted(held: &Path, owner: u32) -> Result<(), String> {
    let stated = |why: String| format!("KESTRIKE_CELL_STATE: {why}");
    state_rule(&held.join("."), owner).map_err(stated)?;
    let absent = |name: &str, stands: &str| match std::fs::symlink_metadata(held.join(name)) {
        Err(error) if error.kind() == std::io::ErrorKind::NotFound => Ok(()),
        Err(error) => Err(stated(format!("{name}: {:?}", error.kind()))),
        Ok(_) => Err(stated(format!(
            "{name} stands in the state directory, {stands}"
        ))),
    };
    absent(
        state::OWNER,
        "and this entry writes the volume and retires no owner file: the cell's pass that empties the state directory comes first",
    )?;
    absent(
        IDENTITY,
        "the claim of a run of the cell that can have passed its probe and not yet bound the volume: the cell's pass that empties the state directory comes first",
    )
}

/// The guard on the directory at `state` and its owner lock, which `acquire` takes through the guard's descriptor. Ahead of the acquisition, which opens the lock's file and makes it where none stands, the guarded directory is held to the cell's rule of mode and `owner`, to standing apart from the cell's device directory `device`, and to `unlocked`. Behind it the state path is compared once, as [ONE-DIRECTORY](self) states: the pair holds the directory and not its name.
///
/// # Errors
///
/// The refusal of the guard, of one of the three checks or of the acquisition, [`NAMED_ELSEWHERE`] where the state path leads elsewhere by then, and [`GUARDED_ELSEWHERE`] where the lock's directory is not read as the guarded one. Each releases what was taken.
pub(super) fn guarded_lock_beside(
    state: &Path,
    owner: u32,
    device: &Path,
    unlocked: impl FnOnce(&Path) -> Result<(), String>,
    acquire: impl FnOnce(&Path) -> std::io::Result<OwnerLock>,
) -> Result<(AdmittedDir, OwnerLock), String> {
    let guard = AdmittedDir::at(state)?;
    state_rule(&guard.held().join("."), owner)
        .map_err(|why| format!("KESTRIKE_CELL_STATE: {why}"))?;
    held_apart(&guard, device)?;
    unlocked(&guard.held())?;
    let lock = acquire(&guard.held())
        .map_err(|error| format!("KESTRIKE_CELL_STATE: the owner lock: {:?}", error.kind()))?;
    let guarded = guard.identity();
    let named = std::fs::symlink_metadata(state).ok();
    let named = named.map(|named| (named.dev(), named.ino()));
    match (
        guarded.is_some() && identity(&lock) == guarded,
        named == guarded,
    ) {
        (true, true) => Ok((guard, lock)),
        (true, false) => Err(NAMED_ELSEWHERE.to_owned()),
        (false, _) => Err(GUARDED_ELSEWHERE.to_owned()),
    }
}

/// The refusal of a run whose state path leads, behind the acquisition, to another directory than its guard's, or to none.
const NAMED_ELSEWHERE: &str =
    "KESTRIKE_CELL_STATE: the path leads to another directory than the run's guard";

/// `probe` behind a read of the cell's mark of an unproven stop in the locked directory. A mark that the cell's `marked` refuses, one of this boot among them, ends the run with the device unread, and so do a mark that cannot be read and an entry at its name that is no regular file, which is not opened by this read, the admission's only one. The cell's own reads of the mark in the run open it for data behind a read of its type on a pin in this tree, and by its name ahead of that read in the start tree. `host` gives the boot's id, and a host that gives none is refused.
pub(super) fn unmarked<'p>(
    host: &'p Host,
    probe: impl FnOnce(&OwnerLock) -> Result<Device, String> + 'p,
) -> impl FnOnce(&OwnerLock) -> Result<Device, String> + 'p {
    move |lock| {
        let (_, boot) = host.instance_and_boot().ok_or("the host's identity")?;
        let held = binding::held_state(lock);
        // An open for data runs a device's driver. This tree's cell reads the mark's type on a pin ahead of such an open. The start tree's cell opens the name for data and reads the type on the opened descriptor, so there this read of the type by its name is the only one ahead of that open.
        match std::fs::symlink_metadata(held.join("cell-unstopped")) {
            Ok(mark) if mark.is_file() => {}
            Ok(_) => return Err("cell-unstopped: an entry that is no regular file".to_owned()),
            Err(error) if error.kind() == std::io::ErrorKind::NotFound => {}
            Err(error) => return Err(format!("cell-unstopped: {:?}", error.kind())),
        }
        marked(&held, &boot)?;
        probe(lock)
    }
}

/// Refuses a guarded directory that the cell's overlap rule reads as overlapping `device`, the cell's device directory, or cannot read.
fn held_apart(guard: &AdmittedDir, device: &Path) -> Result<(), String> {
    use super::super::cell::owner::{Overlap, overlap};
    match overlap(&guard.held().join("."), device) {
        Overlap::Apart => Ok(()),
        Overlap::DeviceUnread(kind) => Err(format!(
            "KESTRIKE_CELL_STATE: device-directory view {kind:?}"
        )),
        Overlap::Overlapping => Err(format!(
            "KESTRIKE_CELL_STATE: the directory the run holds: a directory apart from the device directory {}: none at, inside or holding it",
            device.display()
        )),
        Overlap::StateUnread(kind) => Err(format!(
            "KESTRIKE_CELL_STATE: the directory the run holds: a path that resolves: the read gave {kind:?}"
        )),
    }
}
