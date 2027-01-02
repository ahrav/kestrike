//! The root directory holds the shared drive's record, and `owner.<k>` below it holds the record of owner `k`'s
//! network function.
//!
//! - DRIVE-ALONE: while an `owner.<k>` holds a record, the root's record names a controller alone.
//! - FUNCTION-ALONE: below a drive's record, `owner.<k>` names one network function alone.
//! - ONE-DIRECTORY: two `owner.<k>` of one root record two different ENIs.
//! - INSIDE-NO-OTHER: an ancestor may have a mappings entry only when the state directory is `owner.<k>` and
//!   that ancestor is its parent with a controller record. A first bind is held to it from both sides: it takes no
//!   directory below such an entry, and none above another owner's directory that its command names.
//! - ONE-CLAIM-ABOVE: no bind leaves a device recorded both in its own directory and in one above it. A first bind
//!   keeps it by INSIDE-NO-OTHER, with no read of the record above. A bind over its own record of an earlier boot
//!   stands below a record that came later, so it reads each record above and goes on beside those that share no
//!   device with it ([`unclaimed_above`]). A record above that does not read refuses it, since nothing then shows
//!   which devices that record names.
//! - ROOT-MARK: the process of a root's owners lays one mark of the boot, in the root. A bind and a release in
//!   `owner.<k>` judge the marks of the directory above it as they judge their own, under the lock of
//!   `owner.<k>` and whatever that directory records. A start that lays the root's mark and takes the lock of
//!   `owner.<k>` behind it reads the record that stands there for as long as the mark does.
//! - OWN-DIRECTORY: the process of a root's owners and the start that lifts its mark open `owner.<k>` through the root
//!   they hold and follow no link there. A directory that a link leads to has another name, so a binder that is
//!   given the link reads no mark of the root.
//!
//! [`check`] reads the other directories without their locks, so two concurrent binds in one root can each miss
//! the other's record. A bind over its own record of an earlier boot reads the records above its directory again
//! under the locks of its devices, which every bind that records one of them takes ahead of its record.

use std::ffi::OsStr;
use std::fs;
use std::io;
use std::os::unix::ffi::OsStrExt;
use std::path::{Path, PathBuf};

use super::AUTHORITY_NAME;
use super::binder::{BindError, BindRequest, OtherRecord, mappings_path};
use super::boot_mark::{BootMarkRefusal, judged_marks};
use super::held_directory::HeldDirectory;
use super::host::Host;
use super::lock::OwnerLock;
#[cfg(any(test, kestrike_lab))]
use super::mappings::MAPPINGS_NAME;
use super::mappings::{Mappings, MappingsError};
use crate::failover::record::{LocalRecord, RECORD_BYTES};
use crate::storage::AttachShape;

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum RootRule {
    DriveAlone,
    FunctionAlone,
    /// The state directory lies inside the one that the refusal names, which holds a mappings entry.
    Inside,
    /// The state directory lies above the one that the refusal names, which the command gave as another owner's.
    Above,
}

pub struct OwnerPlace<'p> {
    pub root: &'p Path,
    pub index: u8,
    /// The root's record, which names a controller.
    pub drive: Mappings,
}

fn owner_index(directory: &Path) -> Option<u8> {
    let name = directory.file_name().map(OsStr::as_bytes);
    let index = name.and_then(|name| name.strip_prefix(b"owner."));
    (index.and_then(super::canonical_number::<u8>))
        .filter(|index| *index < AttachShape::NVME_OWNERS)
}

fn owners(root: &Path) -> impl Iterator<Item = PathBuf> + '_ {
    (0..AttachShape::NVME_OWNERS).map(|index| root.join(format!("owner.{index}")))
}

/// `recorded_volumes` returns the volume names in the local records of `root` and of each `owner.<k>` below it.
///
/// # Errors
///
/// `recorded_volumes` returns `InvalidData` if decoding fails. It skips missing records and propagates other
/// directory-open and record-read errors.
pub(crate) fn recorded_volumes(root: &Path) -> io::Result<Vec<String>> {
    let mut volumes = Vec::new();
    for directory in std::iter::once(root.to_owned()).chain(owners(root)) {
        let read = HeldDirectory::open(&directory).and_then(|directory| {
            let name = OsStr::new(AUTHORITY_NAME);
            Mappings::read_bytes_in(&directory, name, RECORD_BYTES as u64, |_| true)
        });
        match read {
            Ok(bytes) => {
                let record = LocalRecord::decode(&bytes);
                let record = record.map_err(|_| io::Error::from(io::ErrorKind::InvalidData))?;
                volumes.push(record.binding().volume.clone());
            }
            Err(absent) if absent.kind() == io::ErrorKind::NotFound => {}
            Err(error) => return Err(error),
        }
    }
    Ok(volumes)
}

fn record(directory: &Path) -> Result<Option<Mappings>, MappingsError> {
    match Mappings::ruled_at(directory) {
        Ok(record) => Ok(Some(record)),
        Err(MappingsError::Io(absent)) if absent.kind() == io::ErrorKind::NotFound => Ok(None),
        Err(error) => Err(error),
    }
}

/// `drive_above` returns the parent, `k`, and the parent's record when `directory` is named `owner.<k>`, `k` is
/// a canonical `u8` below `AttachShape::NVME_OWNERS`, and the record names a controller.
pub fn drive_above(directory: &Path) -> Result<Option<OwnerPlace<'_>>, MappingsError> {
    let Some((root, index)) = directory.parent().zip(owner_index(directory)) else {
        return Ok(None);
    };
    let drive = record(root)?.filter(|record| record.nvme.is_some());
    Ok(drive.map(|drive| OwnerPlace { root, index, drive }))
}

/// OWN-DIRECTORY: `own_directory` opens the directory at the last name of `state_dir` below the held `root`.
///
/// # Errors
///
/// `NotADirectory` for a link, one that leads nowhere among them, and for every other entry that is no directory.
/// The other errors are those of [`HeldDirectory::subdirectory`].
pub(super) fn own_directory(root: &HeldDirectory, state_dir: &Path) -> io::Result<HeldDirectory> {
    let (_, name) = HeldDirectory::split(state_dir)?;
    root.subdirectory(name).map_err(|error| match error.kind() {
        kind @ io::ErrorKind::NotADirectory => {
            let other = "a link or another entry that is no directory stands at its name";
            io::Error::new(kind, other)
        }
        _ => error,
    })
}

/// `recorded_owners` returns each `k` whose `owner.<k>` below the directory that `root` holds has an entry at the
/// record's name. The caller reads the entry.
///
/// # Errors
///
/// An `owner.<k>` that [`own_directory`] does not open and an entry whose metadata does not read return their error
/// behind the path of that directory.
#[cfg(any(test, kestrike_lab))]
pub(crate) fn recorded_owners(root: &OwnerLock) -> io::Result<Vec<u32>> {
    let mut recorded = Vec::new();
    for (owner, state) in (0..).zip(owners(root.state_dir())) {
        let entry = own_directory(root.directory(), &state)
            .and_then(|directory| directory.link_metadata(OsStr::new(MAPPINGS_NAME)));
        match entry {
            Ok(_) => recorded.push(owner),
            Err(absent) if absent.kind() == io::ErrorKind::NotFound => {}
            Err(error) => {
                let named = format!("{}: {error}", state.display());
                return Err(io::Error::new(error.kind(), named));
            }
        }
    }
    Ok(recorded)
}

/// ROOT-MARK: `unmarked` admits a directory that is no `owner.<k>` with no look above it.
///
/// # Errors
///
/// `Marked` with [`BootMarkRefusal::Above`], which holds the directory above `owner.<k>` and the refusal of a mark
/// there that is not stale or does not read, or `Step` where that directory does not open or list.
pub(super) fn unmarked(lock: &OwnerLock, boot: Option<&str>) -> Result<(), BindError> {
    let own = lock.state_dir();
    let Some((above, _)) = own.parent().zip(owner_index(own)) else {
        return Ok(());
    };
    let unopened = |error| BootMarkRefusal::Step("the directory above", error);
    let root = lock.directory().parent().map_err(unopened);
    root.and_then(|root| judged_marks(&root, boot).map(drop))
        .map_err(|refusal| {
            BindError::Marked(BootMarkRefusal::Above(above.to_owned(), Box::new(refusal)))
        })
}

fn broken(state_dir: &Path, rule: RootRule) -> Result<(), BindError> {
    let state_dir = state_dir.to_owned();
    Err(BindError::Root { state_dir, rule })
}

/// Refuses with `Root(Inside)` the first directory above `own`, `root` apart, whose entry at the record's name
/// `admits` does not take.
///
/// # Errors
///
/// That refusal, and `Mappings` where the look at a name fails otherwise than with `NotFound`.
fn outside(
    own: &Path,
    root: Option<&Path>,
    admits: impl Fn(&Path) -> bool,
) -> Result<(), BindError> {
    for above in own.ancestors().skip(1).filter(|above| Some(*above) != root) {
        match fs::symlink_metadata(mappings_path(above)) {
            Err(absent) if absent.kind() == io::ErrorKind::NotFound => {}
            Err(error) => return Err(BindError::Mappings(MappingsError::Io(error))),
            Ok(_) if admits(above) => {}
            Ok(_) => return broken(above, RootRule::Inside),
        }
    }
    Ok(())
}

/// ONE-CLAIM-ABOVE, for a bind over its own record of an earlier boot: refuses where a record in a directory above
/// that of `lock` does not read or `claims` says that it names a device of the bind. The caller that holds the
/// bind's device locks gets an answer that stands until it lets them go: every bind takes a device's lock ahead of
/// its record of the device.
///
/// # Errors
///
/// The errors of [`outside`].
pub(super) fn unclaimed_above(
    lock: &OwnerLock,
    claims: impl Fn(&Mappings) -> bool,
) -> Result<(), BindError> {
    outside(lock.state_dir(), None, |above| {
        record(above).is_ok_and(|held| !held.is_some_and(|held| claims(&held)))
    })
}

/// INSIDE-NO-OTHER from above: whether the directory that `other` holds lies below that of `lock` and is no
/// `owner.<k>` directly below it. Each step of the climb opens `..` of a held directory and compares it by device and
/// inode, so the answer is of the directory that the caller holds, whatever a name leads to. The caller tells the
/// directory of `lock` itself apart.
///
/// # Errors
///
/// The error of a step that does not open or read: where the directory lies is then not shown.
pub(super) fn below(lock: &OwnerLock, other: &HeldDirectory) -> io::Result<bool> {
    let (own, held) = (lock.directory().metadata()?, other.metadata()?);
    let mut above = other.parent()?;
    if above.is(&own)? {
        let named = |owner: PathBuf| own_directory(lock.directory(), &owner);
        let mut owners = owners(lock.state_dir()).map(named);
        return Ok(!owners.any(|owner| owner.is_ok_and(|owner| owner.is(&held).unwrap_or(false))));
    }
    loop {
        let next = above.parent()?;
        // `..` of the root directory is the root directory.
        if next.place()? == above.place()? {
            return Ok(false);
        }
        if next.is(&own)? {
            return Ok(true);
        }
        above = next;
    }
}

/// `over` is the directory's own record of an earlier boot where the bind goes over it.
///
/// A first bind asks that no directory above its own holds an entry at the record's name, but the directory of the
/// drive that its `owner.<k>` belongs to; its consult of the other owners' records asks that none of their directories
/// lies below its own ([`below`]). A bind over `over` asks less, since both records can stand by then and refusing it
/// would leave its devices down at every boot: each record above must read and name none of the devices of `over`.
/// Either way no device that the bind records is recorded above it as well, so no device has two owners
/// (ONE-CLAIM-ABOVE).
///
/// # Errors
///
/// - `Root` with the directory whose record or request breaks the rule.
/// - `OtherOwner` with the sibling directory that records the requested ENI.
/// - `Mappings` propagates errors from reading records or inspecting ancestor mappings paths.
pub(super) fn check(
    host: &Host,
    lock: &OwnerLock,
    request: &BindRequest<'_>,
    over: Option<&Mappings>,
) -> Result<(), BindError> {
    let own = lock.state_dir();
    for owner in owners(own) {
        match record(&owner).map_err(BindError::Mappings)? {
            None => {}
            Some(held) if held.nvme.is_some() => return broken(&owner, RootRule::FunctionAlone),
            Some(_) if request.eni.is_some() => return broken(own, RootRule::DriveAlone),
            Some(_) => {}
        }
    }
    let drive = drive_above(own).map_err(BindError::Mappings)?;
    if let Some(earlier) = over {
        unclaimed_above(lock, |held| held.shares_device(earlier))?;
    } else {
        outside(own, drive.as_ref().map(|place| place.root), |_| false)?;
    }
    let Some(OwnerPlace { root, drive, .. }) = drive else {
        return Ok(());
    };
    if drive.eni.is_some() {
        return broken(root, RootRule::DriveAlone);
    }
    let Some(wanted) = request.eni.filter(|_| request.device.is_none()) else {
        return broken(own, RootRule::FunctionAlone);
    };
    for sibling in owners(root).filter(|sibling| sibling != own) {
        let held = record(&sibling).map_err(BindError::Mappings)?;
        let Some((held, function)) = held
            .as_ref()
            .and_then(|held| Some((held, &held.eni.as_ref()?.eni)))
            .filter(|(_, function)| function.id == wanted.id)
        else {
            continue;
        };
        let (instance, boot) = host.shown_instance_and_boot().ok_or(BindError::Host)?;
        let record = match held.check_current(&instance, &boot) {
            Ok(()) => OtherRecord::Running,
            Err(MappingsError::Boot) => OtherRecord::Named {
                boot: held.boot.clone(),
                at: function.bdf.clone(),
            },
            Err(_) => OtherRecord::Other,
        };
        return Err(BindError::OtherOwner {
            bdf: function.bdf.clone(),
            state_dir: sibling,
            record,
        });
    }
    Ok(())
}
