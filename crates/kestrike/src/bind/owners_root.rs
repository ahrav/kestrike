//! The root directory holds the shared drive's record, and `owner.<k>` below it holds the record of owner `k`'s
//! network function.
//!
//! - DRIVE-ALONE: while an `owner.<k>` holds a record, the root's record names a controller alone.
//! - FUNCTION-ALONE: below a drive's record, `owner.<k>` names one network function alone.
//! - ONE-DIRECTORY: two `owner.<k>` of one root record two different ENIs.
//! - INSIDE-NO-OTHER: an ancestor may have a mappings entry only when the state directory is `owner.<k>` and
//!   that ancestor is its parent with a controller record.
//! - ROOT-MARK: the process of a root's owners lays one mark of the boot, in the root. A bind and a release in
//!   `owner.<k>` judge the marks of the directory above it as they judge their own, under the lock of
//!   `owner.<k>` and whatever that directory records. A start that lays the root's mark and takes the lock of
//!   `owner.<k>` behind it reads the record that stands there for as long as the mark does.
//! - OWN-DIRECTORY: the process of a root's owners and the start that lifts its mark open `owner.<k>` through the root
//!   they hold, follow no link there and take no directory of another mount than the root's. A directory that a
//!   link leads to has another name, so a binder that is given the link reads no mark of the root. A directory
//!   that is mounted at the name is another tree's: its lock, its mark and its records are not the root's.
//!
//! [`check`] reads the other directories without their locks, so two concurrent binds in one root can each miss
//! the other's record.

use std::ffi::OsStr;
use std::fs;
use std::io;
use std::os::fd::AsFd;
use std::os::unix::ffi::OsStrExt;
use std::path::{Path, PathBuf};

use super::AUTHORITY_NAME;
use super::behind_open::Opened;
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
    Inside,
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
/// OWN-DIRECTORY: it opens `root` once and each `owner.<k>` through it by [`own_directory`], so a record that
/// stands under an owner's name in another tree is no evidence of the root's layout.
///
/// # Errors
///
/// `recorded_volumes` returns `InvalidData` if decoding fails. It skips a root and an `owner.<k>` whose name is
/// absent at the lookup, and a missing record, and propagates the other errors of the root's open, of
/// [`own_directory`] and of the record's read.
pub(crate) fn recorded_volumes(root: &Path) -> io::Result<Vec<String>> {
    let mut volumes = Vec::new();
    let held = match HeldDirectory::open(root) {
        Ok(held) => held,
        Err(absent) if absent.kind() == io::ErrorKind::NotFound => return Ok(volumes),
        Err(error) => return Err(error),
    };
    let read = |directory: &HeldDirectory| {
        let name = OsStr::new(AUTHORITY_NAME);
        Mappings::read_bytes_in(directory, name, RECORD_BYTES as u64, |_| true)
    };
    let below = owners(root).map(|state| own_directory(&held, &state).and_then(|own| read(&own)));
    for bytes in std::iter::once(read(&held)).chain(below) {
        match bytes {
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

/// OWN-DIRECTORY: the record of the owner's directory `state`, which [`own_directory`] opens below the held
/// `above`, and none where the directory's name or the record's is absent at the lookup. A directory that the
/// opener refuses, one of another mount among them, is an error and no absent record: what a mount shows at an
/// owner's name says nothing of the record below it.
fn record_below(above: &HeldDirectory, state: &Path) -> Result<Option<Mappings>, MappingsError> {
    let opened = own_directory(above, state).map_err(MappingsError::Io);
    match opened.and_then(|directory| Mappings::ruled_in(&directory, state)) {
        Ok(record) => Ok(Some(record)),
        Err(MappingsError::Io(absent)) if absent.kind() == io::ErrorKind::NotFound => Ok(None),
        Err(error) => Err(error),
    }
}

/// `drive_above` returns the parent, `k`, and the parent's record when `directory` is named `owner.<k>`, `k` is
/// a canonical `u8` below `AttachShape::NVME_OWNERS`, and the record names a controller. It reads the record of
/// the directory above by that directory's path: the parent is no owner's directory, and OWN-DIRECTORY holds
/// nothing of it.
pub fn drive_above(directory: &Path) -> Result<Option<OwnerPlace<'_>>, MappingsError> {
    let Some((root, index)) = directory.parent().zip(owner_index(directory)) else {
        return Ok(None);
    };
    let drive = record(root)?.filter(|record| record.nvme.is_some());
    Ok(drive.map(|drive| OwnerPlace { root, index, drive }))
}

/// OWN-DIRECTORY: `own_directory` opens the directory at the last name of `state_dir` below the held `root` and
/// holds it to the root's mount. It compares the directory it opened and no entry inside it.
///
/// # Errors
///
/// `NotFound` where the name is absent at the lookup, and for no error behind the open.
/// `NotADirectory` for a link, one that leads nowhere among them, and for every other entry that is no directory.
/// `InvalidData`, with both mount IDs in its text, for a directory on another mount than the root, as one that is
/// mounted at the name; the error of the two mount IDs' read, behind the words that the mounts cannot be
/// compared, with `Unsupported` where the kernel reports no mount ID, and behind the same words the error of the
/// duplicate of the opened directory's descriptor that the read takes. Behind the open a `NotFound` of that read
/// is no absent name and its `WouldBlock` is no held lock: each is `Other`, the first as [`Opened::read`] gives
/// it. The other errors are those of [`HeldDirectory::subdirectory`].
pub(crate) fn own_directory(root: &HeldDirectory, state_dir: &Path) -> io::Result<HeldDirectory> {
    let (_, name) = HeldDirectory::split(state_dir)?;
    let own = root
        .subdirectory(name)
        .map_err(|error| match error.kind() {
            kind @ io::ErrorKind::NotADirectory => {
                let other = "a link or another entry that is no directory stands at its name";
                io::Error::new(kind, other)
            }
            _ => error,
        })?;
    // The duplicate shares the opened directory's open file description, so the mount ID read through it is that
    // of the directory this returns. It closes behind the read.
    let compared = Opened::Named(name).read("statx", || {
        let below = fs::File::from(own.as_fd().try_clone_to_owned()?);
        root.mounts(&below)
    });
    match compared {
        Ok((below, above)) if below == above => Ok(own),
        Ok((below, above)) => {
            let other = format!(
                "a directory of another mount (mount ID {below}) than the root's (mount ID {above}) stands at its name"
            );
            Err(io::Error::new(io::ErrorKind::InvalidData, other))
        }
        Err(error) => {
            let unread = format!("its mount cannot be compared with the root's: {error}");
            let kind = match error.kind() {
                io::ErrorKind::WouldBlock => io::ErrorKind::Other,
                kind => kind,
            };
            Err(io::Error::new(kind, unread))
        }
    }
}

/// `recorded_owners` returns each `k` whose `owner.<k>` below the directory that `root` holds has an entry at the
/// record's name. The caller reads the entry. It skips an `owner.<k>` and a record whose name is absent at the
/// lookup, and no other: a read that fails behind an open leaves the owner unlisted by an error.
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

/// # Errors
///
/// - `Root` with the directory whose record or request breaks the rule.
/// - `OtherOwner` with the sibling directory that records the requested ENI.
/// - `Mappings` propagates errors from reading records or inspecting ancestor mappings paths, and the refusal of
///   [`own_directory`] for an `owner.<k>` below the state directory or beside it (OWN-DIRECTORY): the census takes
///   each such directory through the checked opener, below the lock's directory and below the drive's root,
///   which it opens once.
pub(super) fn check(
    host: &Host,
    lock: &OwnerLock,
    request: &BindRequest<'_>,
) -> Result<(), BindError> {
    let own = lock.state_dir();
    let broken = |state_dir: &Path, rule| {
        let state_dir = state_dir.to_owned();
        Err(BindError::Root { state_dir, rule })
    };
    for owner in owners(own) {
        match record_below(lock.directory(), &owner).map_err(BindError::Mappings)? {
            None => {}
            Some(held) if held.nvme.is_some() => return broken(&owner, RootRule::FunctionAlone),
            Some(_) if request.eni.is_some() => return broken(own, RootRule::DriveAlone),
            Some(_) => {}
        }
    }
    let drive = drive_above(own).map_err(BindError::Mappings)?;
    let root = drive.as_ref().map(|place| place.root);
    for above in own.ancestors().skip(1).filter(|above| Some(*above) != root) {
        match fs::symlink_metadata(mappings_path(above)) {
            Err(absent) if absent.kind() == io::ErrorKind::NotFound => {}
            Err(error) => return Err(BindError::Mappings(MappingsError::Io(error))),
            Ok(_) => return broken(above, RootRule::Inside),
        }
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
    let above =
        HeldDirectory::open(root).map_err(|error| BindError::Mappings(MappingsError::Io(error)))?;
    for sibling in owners(root).filter(|sibling| sibling != own) {
        let held = record_below(&above, &sibling).map_err(BindError::Mappings)?;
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
