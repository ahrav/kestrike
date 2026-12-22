//! The rule of trust a hosted start holds its directories and its mappings file to: the program `kestrike-client` for its state directory, its records and its mappings, and a linked [`start`](super::start) for the mappings it is given.
//!
//! Invariants owned by this module:
//!
//! - ONE RULE OF OWNER: a start takes its devices and its peers' next hops from the mappings file, so that file, the directory it stands in and every directory above it are ones only root and the starting thread's user own and can write, and no path to them reads an entry of a proc file system. An owner that reads as the kernel's overflow user ID is one an unmapped user may be, and is trusted for no directory and no file. Both starts call the functions here and neither holds a copy of the rule.
//! - A REFUSAL NAMES THE ONE STATE IT FOUND: the two functions that take a host, [`private`] and [`outside_proc`], each tell several states apart, so each returns the kind of the state it found with that state's sentence, as the [`MappingsRefusal`] a linked start hands up. The mount table's one read stands behind both, so one place names its kind. [`trust`] and [`client_inventory`] each refuse under one kind and return a sentence alone, and their caller names the kind.
//! - A CLIENT'S INVENTORY: a hosted start is a client's, and a client binds its network interface alone, so the mappings a start decodes record that interface and no storage controller. The native environment may attach every device an inventory records, an owner's controller among them, and the list of those devices is made with no role; the two starts are where the role is known, so both hold the mappings they decoded to [`client_inventory`], under the lock and ahead of every native stage.

use std::os::unix::fs::MetadataExt;
use std::path::{Path, PathBuf};

use super::config::{MappingsKind, MappingsRefusal};
use crate::bind::{Host, Mappings, Trusted};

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
pub(super) fn trust() -> Result<Trusted, String> {
    let own = std::fs::metadata("/proc/thread-self");
    let own = own.map_err(|error| format!("this thread's user: {error}"))?;
    Trusted::read(own.uid()).map_err(|error| format!("the rule of owner: {error}"))
}

/// Whether `path`, as spelled, is at or below `/proc` or a proc mount point
/// of `mounts`.
fn in_proc(mounts: &[PathBuf], path: &Path) -> bool {
    path.starts_with("/proc") || mounts.iter().any(|mount| path.starts_with(mount))
}

/// Refuses `directory` unless only owners `trusted` admits own and can
/// write it and every directory above it, each on a local file system
/// type, and unless its path reads no entry of a proc file system of
/// `host`'s mount table: such an entry, as `/proc/self/cwd`, names another
/// directory to each process that reads it. Returns the admitted
/// directory's canonical path.
///
/// The refusal of an entry outside a proc file system is one sentence for
/// every part of the rule that entry can fail: that it stands, its file
/// system's type, its owner and who can write it. Both starts print that
/// one sentence, behind their own name for the directory.
///
/// # Errors
///
/// The sentence of the one state found, under its kind: `Host` for a mount
/// table that cannot be read, `Proc` for an entry of a proc file system,
/// `Directory` for an entry that fails the rule. The linked start hands the
/// kind up with the sentence; the client program prints the sentence alone,
/// for its state directory too.
pub(super) fn private(
    host: &Host,
    directory: &Path,
    trusted: Trusted,
) -> Result<PathBuf, MappingsRefusal> {
    let mounts = mount_table(host)?;
    let admitted = trusted.canonical_outside_proc(directory, &mounts);
    admitted.map_err(|entry| {
        if in_proc(&mounts, &entry) {
            return MappingsRefusal {
                kind: MappingsKind::Proc,
                sentence: format!(
                    "{entry:?} is an entry of a proc file system, which names another directory to another process"
                ),
            };
        }
        MappingsRefusal {
            kind: MappingsKind::Directory,
            sentence: format!(
                "{entry:?} is to stand on a local file system type, owned and writable by root and this user alone"
            ),
        }
    })
}

/// The proc mount points of `host`'s mount table.
///
/// # Errors
///
/// The sentence of a table that cannot be read, under the kind `Host`.
fn mount_table(host: &Host) -> Result<Vec<PathBuf>, MappingsRefusal> {
    host.proc_mounts().map_err(|error| MappingsRefusal {
        kind: MappingsKind::Host,
        sentence: format!("the mount table: {error}"),
    })
}

/// Refuses `entry`, the canonical path of an admitted directory joined
/// with one name, where it is at or below a proc mount point of `host`'s
/// mount table, as a proc file mounted on the entry is: it reads as
/// another file to each process that opens it.
///
/// # Errors
///
/// The sentence of the one state found, under its kind: `Host` for a mount
/// table that cannot be read, `Proc` for an entry of a proc file system.
pub(super) fn outside_proc(host: &Host, entry: &Path) -> Result<(), MappingsRefusal> {
    let mounts = mount_table(host)?;
    if in_proc(&mounts, entry) {
        return Err(MappingsRefusal {
            kind: MappingsKind::Proc,
            sentence: format!(
                "{entry:?} is an entry of a proc file system, which reads as another file to another process"
            ),
        });
    }
    Ok(())
}

/// Whether `entry`, a record or the mappings file, is one that an owner
/// `trusted` admits owns and no other user can write: the rule the
/// directories are held to, for the file a start takes its facts from.
pub(super) fn owned(entry: &std::fs::Metadata, trusted: Trusted) -> bool {
    trusted.admits(entry.uid()) && entry.mode() & 0o022 == 0
}

/// Refuses `mappings` unless they are a client's inventory: its network
/// interface and no storage controller. An inventory that records a
/// controller is an owner's, whose environment may attach that controller,
/// and one that records no interface gives a client no port.
///
/// # Errors
///
/// The line of each rule the inventory met, the controller's first, joined
/// by `; `: a controller beside no interface reads both.
pub(super) fn client_inventory(mappings: &Mappings) -> Result<(), String> {
    let rules = [
        (
            mappings.nvme.is_some(),
            "the inventory records a storage controller, so it is an owner's: a client binds its network interface alone",
        ),
        (
            mappings.eni.is_none(),
            "the inventory records no network interface",
        ),
    ];
    let met: Vec<&str> = rules
        .into_iter()
        .filter_map(|(met, line)| met.then_some(line))
        .collect();
    if met.is_empty() {
        return Ok(());
    }
    Err(met.join("; "))
}
