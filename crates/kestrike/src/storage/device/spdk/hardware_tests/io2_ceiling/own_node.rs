//! The block node of the run's own, which `fio-run` is handed in the place of the caller's name.
//!
//! - LEADS-TO-THE-HELD: the node stands in the directory that the run's lock holds, which is of mode 0700 and the user's, and it has the number of the node that the run holds open. The kernel gives that number to no other device until the run lets go of it, so each open of the node reaches the held device, whatever stands at the caller's name by then. A name under procfs would lead to the held descriptor itself, but `fio-run` refuses one, and it takes no descriptor.
//! - NO-ENTRY-REPLACED: an entry that stands at the node's name refuses the run and stays. A run that was killed can have left it, with a fio that still writes through it, so no later run takes it away.
//! - REMOVED-AT-EACH-END: the node leaves with the value that holds its name, at a refusal and a panic as well. Its removal ends no writer: one that has opened it keeps its descriptor.

use std::fs::File;
use std::io::{Error, ErrorKind};
use std::os::fd::AsRawFd;
use std::os::unix::ffi::OsStrExt;
use std::os::unix::fs::MetadataExt;
use std::path::{Path, PathBuf};

use super::super::cell::binding::{self, OwnerLock};
use super::super::cell::measure::state_rule;

/// The node's name in the state directory. It names no run and no cycle, so a node that a killed run left refuses every later one in the directory.
pub(super) const OWN_NODE: &str = "cell-raw-node";

/// What is refused where an entry has the name.
const STANDS: &str = "it stands in the state directory, where a run that was killed can have left it, and this entry takes away no node that it did not make";

/// An entry's type and mode, its device number and its owner, with no link followed at its name.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(super) struct Standing {
    pub(super) mode: u32,
    pub(super) rdev: u64,
    pub(super) owner: u32,
}

/// What makes a block node at a path with a device number and reads back what stands there, or says why none does. [`made`] is the kernel's. A case hands in its own, since a process makes no device node unless it is root on the host.
pub(super) type Make<'m> = &'m dyn Fn(&Path, u64) -> Result<Standing, String>;

/// Whether the mount that holds `directory` opens no device node.
fn nodev(directory: &Path) -> std::io::Result<bool> {
    let directory = File::open(directory)?;
    let mut found = std::mem::MaybeUninit::<libc::statvfs>::zeroed();
    // SAFETY: `found` is writable for one `statvfs` record.
    if unsafe { libc::fstatvfs(directory.as_raw_fd(), found.as_mut_ptr()) } != 0 {
        return Err(Error::last_os_error());
    }
    // SAFETY: the record was zeroed, and all-zero bytes are a valid `statvfs` record.
    let found = unsafe { found.assume_init() };
    Ok(found.f_flag & libc::ST_NODEV != 0)
}

/// Makes the block node `at` of mode 0600 and the number `rdev`, in the place of no entry, and reads it back. A node that cannot be read back is removed.
///
/// # Errors
///
/// A mount that opens no device node, ahead of the node's making; a name that stands; and what the host answers otherwise.
pub(super) fn made(at: &Path, rdev: u64) -> Result<Standing, String> {
    let directory = at.parent().ok_or("no directory")?;
    match nodev(directory) {
        Ok(false) => {}
        Ok(true) => {
            return Err(
                "the state directory's mount is nodev, so no node in it opens a device".to_owned(),
            );
        }
        Err(error) => return Err(format!("the state directory's mount: {:?}", error.kind())),
    }
    let name = std::ffi::CString::new(at.as_os_str().as_bytes())
        .map_err(|_| "a path with a NUL byte".to_owned())?;
    // SAFETY: `name` ends in NUL and outlives the call, which reads its two other arguments by value.
    if unsafe { libc::mknod(name.as_ptr(), libc::S_IFBLK | 0o600, rdev) } != 0 {
        let error = Error::last_os_error();
        return Err(match error.kind() {
            ErrorKind::AlreadyExists => STANDS.to_owned(),
            kind => format!("the host makes no block node there: {kind:?}"),
        });
    }
    let standing = |meta: std::fs::Metadata| Standing {
        mode: meta.mode(),
        rdev: meta.rdev(),
        owner: meta.uid(),
    };
    std::fs::symlink_metadata(at)
        .map(standing)
        .map_err(|error| {
            drop(std::fs::remove_file(at));
            format!("the node that was made is unread: {:?}", error.kind())
        })
}

/// The run's own node, from its making to its removal.
pub(super) struct OwnNode {
    /// The name that the writer is handed, below the state path: `fio-run` takes no name that leads through a descriptor.
    handed: PathBuf,
    /// The same name in the directory that the lock holds, or nothing behind the removal.
    at: Option<PathBuf>,
}

impl OwnNode {
    /// Makes the node in the directory of `lock`, which the state path `state` has to name, with the number `rdev` of the node that the run holds open, by `make`. The directory is held to the cell's rule of mode and `owner` here, and what was made to a block node of mode 0600, that number and that owner.
    ///
    /// # Errors
    ///
    /// The refusal of each, by the state's variable. None leaves a node that this call made.
    pub(super) fn made_by(
        make: Make<'_>,
        (state, lock): (&Path, Option<&OwnerLock>),
        owner: u32,
        rdev: u64,
    ) -> Result<Self, String> {
        let stated = |why: &str| format!("KESTRIKE_CELL_STATE: {why}");
        let refused = |why: &str| stated(&format!("{OWN_NODE}: {why}"));
        let held = match lock {
            Some(lock) => binding::held_state(lock),
            None => return Err(refused("no owner lock holds the directory")),
        };
        state_rule(&held.join("."), owner).map_err(|why| stated(&why))?;
        binding::state_held(lock, state).map_err(|why| stated(&why))?;
        // `fio-run` refuses a device name with one of these behind the mark, with an exit that is not told from a fio left running.
        let untaken = |one: &char| matches!(one, ';' | '#') || one.is_ascii_control();
        if let Some(one) = state.to_string_lossy().chars().find(untaken) {
            return Err(stated(&format!(
                "its path holds {one:?}: fio-run is handed the run's own node below it as its device, and takes no name with ';', '#' or a control character"
            )));
        }
        let at = held.join(OWN_NODE);
        match std::fs::symlink_metadata(&at) {
            Err(error) if error.kind() == ErrorKind::NotFound => {}
            Err(error) => return Err(refused(&format!("{:?}", error.kind()))),
            Ok(_) => return Err(refused(STANDS)),
        }
        let standing = make(&at, rdev).map_err(|why| refused(&why))?;
        let node = Self {
            handed: state.join(OWN_NODE),
            at: Some(at),
        };
        let own = Standing {
            mode: libc::S_IFBLK | 0o600,
            rdev,
            owner,
        };
        match standing == own {
            true => Ok(node),
            false => Err(refused(
                "what was made reads as no block node of mode 0600 with the held device's number and the owner of the state directory",
            )),
        }
    }

    /// The name that the writer is handed.
    pub(super) fn handed(&self) -> &Path {
        &self.handed
    }

    /// Removes the node, and says where it may still stand.
    pub(super) fn removed(mut self) -> Result<(), String> {
        let at = self.at.take();
        at.map_or(Ok(()), std::fs::remove_file).map_err(|error| {
            format!(
                "the run's own node {OWN_NODE} was not removed from the state directory: {:?}",
                error.kind()
            )
        })
    }
}

impl Drop for OwnNode {
    fn drop(&mut self) {
        if let Some(at) = self.at.take() {
            drop(std::fs::remove_file(at));
        }
    }
}
