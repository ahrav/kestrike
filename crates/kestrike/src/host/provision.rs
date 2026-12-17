//! A lab host's provision: the principal key file, the host key and an assignment the host signs itself, which
//! the lab build's `init` writes once a host for the configuration it is given. The module compiles for tests
//! and under the lab cfg alone, and [`lab_provision`], under the lab cfg alone, is the one way a binary reaches
//! it. The provision reads the configuration and never writes it.
//!
//! Invariants:
//!
//! - PLACES-BEFORE-LOCK: [`Provision::admitted`] writes nothing and takes no lock. It refuses a configuration
//!   whose own path or whose `keys` path names a staging name of the record writer or an entry of the owner's
//!   state directory ([`entry`]), and one that reaches either file through a directory another user can write
//!   or through a path at or below a `proc` file system, where a link names a process's own view: the two
//!   paths then name one file each for the writer and for every start.
//! - ONLY-WHEN-ABSENT: [`Provision::written`] writes a file only where its name links nothing, the two files of
//!   the state directory under the owner lock, and replaces no file, so a second run changes no byte. It
//!   creates no directory.
//! - ONE-WRITER: each file goes through the bind module's record writer: a staging file beside its place,
//!   created exclusively and closed to group and others ahead of its first byte, synced, renamed into place,
//!   and the directory synced behind the rename. The principal key file is written first.
//! - WHAT-STANDS: a write that failed is reported by what its name links behind it. A name that links nothing is
//!   a file not written. A name that links a file is a publication whose rename ran and whose sync failed: the
//!   file stands and is unconfirmed, and is not reported as absent. A run that keeps a file syncs that file's
//!   directory, so a later run confirms a publication an earlier one left unconfirmed.
//! - PROVISION-LOADS: the key file's bytes are ones the key source's rules accepted for the configuration's
//!   clients and its PUT grant, ahead of the lock; the assignment's bytes are the signer's, which verifies what
//!   it signed.
//!
//! The keys are lab constants, [`lab_key`] of each principal: the file holds no secret, and a cell may carry it
//! to a client.
//!
//! The writer's rule for a later change, which the provision never makes: a change of the keys is a whole new
//! key file under a name no configuration has named, synced with its directory, and then one replacement of the
//! configuration whose `keys` line names the new file, a synced file renamed into place with its directory
//! synced (READ-ONCE of [`super::keys`]). The earlier key file stays until every process that started before
//! the replacement has ended and the directory sync behind the replacement has succeeded; until then both key
//! files stand. The configuration, each key file and the directories that lead to them stand on storage that
//! outlasts a boot and honours a sync.

use std::ffi::OsStr;
use std::fmt;
use std::io;
use std::os::unix::ffi::OsStrExt;
use std::os::unix::fs::MetadataExt;
use std::path::{Path, PathBuf};

use sha2::{Digest, Sha256};

use super::config::{Config, user};
use super::keys::{KeysError, PrincipalKeys};
use crate::bind::{
    ASSIGNMENT_NAME, AUTHORITY_NAME, HOST_KEY_NAME, Host, LOCK_NAME, MAPPINGS_NAME, Mappings,
    OwnerLock, REFUSAL_PREFIX, UNCONFIRMED_PREFIX, check_record_name,
    private_canonical_outside_proc,
};
use crate::entropy::EntropyError;
use crate::failover::admission::AdmissionError;
use crate::failover::assignment::{Assignment, AssignmentError, Content};
use crate::failover::identity::{Generation, Incarnation};
use crate::net::KEY_LEN;
use crate::soak::store::STORE_DIR;

/// The label [`lab_key`] hashes ahead of the principal.
const KEY_LABEL: &[u8] = b"kestrike-lab-principal-key-v1";

/// The fields of a lab assignment beside its instance and its volume, each a constant.
const ISSUER: &str = "kestrike-lab";
const LAB: &str = "lab";
const SHARD: &str = "shard-1";
const ID: [u8; 16] = *b"kestrike-lab-own";

/// The lab key of `principal`: SHA-256 over [`KEY_LABEL`] and the principal's four little-endian bytes. It is a
/// constant of the principal's number and no secret.
fn lab_key(principal: u32) -> [u8; KEY_LEN] {
    let mut digest = Sha256::new();
    digest.update(KEY_LABEL);
    digest.update(principal.to_le_bytes());
    digest.finalize().into()
}

/// Which of a configuration's two files a refusal names.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum Place {
    Configuration,
    Keys,
}

impl fmt::Display for Place {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.write_str(match self {
            Self::Configuration => "the configuration",
            Self::Keys => "the principal key file",
        })
    }
}

/// Why the provision refused a configuration, ahead of the owner lock and of any write.
#[derive(Debug, Clone, PartialEq, Eq)]
enum Unplaced {
    /// The caller's user or the mount table's `proc` mounts cannot be read.
    Host,
    /// The state directory fails the walk: the first path the walk refused.
    State(PathBuf),
    /// The path is not absolute or names no file.
    Path(Place),
    /// The file's name is a staging name of the record writer, which a record write removes.
    Staging(Place),
    /// A directory above the file fails the walk: the first path that another user can write or retarget, that
    /// cannot be read, or that stands at or below a `proc` file system.
    Above(Place, PathBuf),
    /// The file stands in the state directory under a name the owner uses there.
    Entry(Place),
    /// The key source refused the keys of the configuration's clients under its PUT grant.
    Keys(KeysError),
}

impl fmt::Display for Unplaced {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self {
            Self::Host => f.write_str("the caller's user or the mount table cannot be read"),
            Self::State(path) => write!(f, "the state directory is refused at {}", path.display()),
            Self::Path(place) => write!(f, "the path of {place} is not absolute or names no file"),
            Self::Staging(place) => {
                write!(
                    f,
                    "the name of {place} is a staging name, which a record write removes"
                )
            }
            Self::Above(place, path) => {
                write!(f, "the path of {place} is refused at {}", path.display())
            }
            Self::Entry(place) => {
                write!(
                    f,
                    "the name of {place} is an entry of the owner's state directory"
                )
            }
            Self::Keys(refusal) => write!(f, "the clients' keys are refused: {refusal:?}"),
        }
    }
}

/// Whether `name` is an entry the owner uses in its state directory, in any ASCII case: the owner lock's file,
/// the host key, the assignment, the authority record, the mappings, the store directory, or a retained record
/// by its prefix. A record's staging name is refused ahead of this, wherever its file stands.
fn entry(name: &OsStr) -> bool {
    let name = name.as_bytes();
    let own = [
        LOCK_NAME,
        HOST_KEY_NAME,
        ASSIGNMENT_NAME,
        AUTHORITY_NAME,
        MAPPINGS_NAME,
        STORE_DIR,
    ];
    let opens = |prefix: &&str| {
        (name.get(..prefix.len())).is_some_and(|head| head.eq_ignore_ascii_case(prefix.as_bytes()))
    };
    own.iter()
        .any(|entry| name.eq_ignore_ascii_case(entry.as_bytes()))
        || [REFUSAL_PREFIX, UNCONFIRMED_PREFIX].iter().any(opens)
}

/// PLACES-BEFORE-LOCK for one of the two paths, against the state directory's canonical form `state`.
fn placed(
    place: Place,
    path: &Path,
    state: &Path,
    user: u32,
    procs: &[PathBuf],
) -> Result<(), Unplaced> {
    let (above, name) = match (path.parent(), path.file_name()) {
        (Some(above), Some(name)) if path.is_absolute() => (above, name),
        _ => return Err(Unplaced::Path(place)),
    };
    if check_record_name(name).is_err() {
        return Err(Unplaced::Staging(place));
    }
    let above = private_canonical_outside_proc(above, user, procs)
        .map_err(|refused| Unplaced::Above(place, refused))?;
    if above == state && entry(name) {
        return Err(Unplaced::Entry(place));
    }
    Ok(())
}

/// One of the three files the provision writes, in the order it writes them.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum File {
    Keys,
    HostKey,
    Assignment,
}

impl fmt::Display for File {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.write_str(match self {
            Self::Keys => "the principal key file",
            Self::HostKey => "the host key",
            Self::Assignment => "the assignment",
        })
    }
}

/// Why a provision under the owner lock ended short. Every variant but the last two stands ahead of the first
/// write.
#[derive(Debug, Clone, PartialEq, Eq)]
enum Unprovisioned {
    /// The owner lock's check of its state directory refused.
    Directory(AdmissionError),
    /// The mappings cannot be read or record no NVMe volume.
    Mappings,
    /// The mappings were written on another instance than the one the provision signs for.
    Instance,
    /// The look at this file's name failed otherwise than by finding nothing.
    Look(File),
    /// An assignment stands and no host key does: a new key would leave the assignment unverifiable.
    Orphaned,
    /// The host key that stands is no private file of 32 bytes of the directory's owner.
    HostKey,
    /// The system's entropy refused a draw for the host key.
    Entropy(EntropyError),
    /// The signer refused the assignment's fields.
    Assignment(AssignmentError),
    /// WHAT-STANDS: the write failed and the file's name links nothing.
    Unwritten(File, io::ErrorKind),
    /// WHAT-STANDS: a sync failed and the file's name links a file, whose publication is unconfirmed.
    Unconfirmed(File, io::ErrorKind),
}

impl fmt::Display for Unprovisioned {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self {
            Self::Directory(refusal) => write!(f, "the state directory is refused: {refusal:?}"),
            Self::Mappings => f.write_str("the mappings cannot be read or record no volume"),
            Self::Instance => f.write_str("the mappings are of another instance than this host"),
            Self::Look(file) => write!(f, "the name of {file} cannot be read"),
            Self::Orphaned => f.write_str(
                "an assignment stands with no host key, and a new key would not verify it",
            ),
            Self::HostKey => f.write_str("the host key is no private file of 32 bytes"),
            Self::Entropy(refusal) => write!(f, "the host key's entropy failed: {refusal:?}"),
            Self::Assignment(refusal) => write!(f, "the assignment is not signed: {refusal:?}"),
            Self::Unwritten(file, kind) => write!(f, "{file} is not written: {kind}"),
            Self::Unconfirmed(file, kind) => write!(
                f,
                "{file} stands in its place and its publication is unconfirmed, since a sync failed ({kind}); it is not kept as absent, and the next run syncs its directory"
            ),
        }
    }
}

/// ONE-WRITER and WHAT-STANDS for one file: `write` where the file is `absent`, and otherwise `sync`, the sync
/// of the kept file's directory. An error is reported by what `stands` finds behind it. Returns whether the
/// file was written.
fn settled(
    file: File,
    absent: bool,
    write: impl FnOnce() -> io::Result<()>,
    sync: impl FnOnce() -> io::Result<()>,
    stands: impl FnOnce() -> bool,
) -> Result<bool, Unprovisioned> {
    let done = if absent { write() } else { sync() };
    match done {
        Ok(()) => Ok(absent),
        Err(error) if stands() => Err(Unprovisioned::Unconfirmed(file, error.kind())),
        Err(error) => Err(Unprovisioned::Unwritten(file, error.kind())),
    }
}

/// A provision whose places [`Provision::admitted`] accepted: the key file's path and its bytes.
#[derive(Debug)]
struct Provision {
    keys: PathBuf,
    text: Vec<u8>,
}

/// The lab assignment of the host `instance` for `volume`: the instance as its own owner, and every other
/// field a constant.
fn lab_assignment(instance: &str, volume: String) -> Assignment {
    Assignment {
        id: ID,
        generation: Generation(1),
        issuer: ISSUER.into(),
        instance: instance.into(),
        volume,
        az: LAB.into(),
        shard: SHARD.into(),
        owner: instance.into(),
        partition: LAB.into(),
        color: LAB.into(),
        attachment: LAB.into(),
        incarnation: Incarnation::new(1).expect("incarnation 1"),
        content: Content::Format,
        delete_on_termination: None,
        rollout: Generation(1),
    }
}

impl Provision {
    /// PLACES-BEFORE-LOCK and PROVISION-LOADS for `config`, read from `path`, on `host`.
    ///
    /// # Errors
    ///
    /// In order: `Host`; `State`; for the configuration and then for the key file, `Path`, `Staging`, `Above`
    /// and `Entry`; then `Keys`.
    fn admitted(path: &Path, config: &Config, host: &Host) -> Result<Self, Unplaced> {
        let user = user().map_err(|_| Unplaced::Host)?;
        let procs = host.proc_mounts().map_err(|_| Unplaced::Host)?;
        let state =
            private_canonical_outside_proc(&config.state, user, &procs).map_err(Unplaced::State)?;
        placed(Place::Configuration, path, &state, user, &procs)?;
        placed(Place::Keys, &config.keys, &state, user, &procs)?;
        let principals: Vec<u32> = (config.clients.iter())
            .map(|client| client.principal)
            .collect();
        let mut text = Vec::new();
        for principal in &principals {
            let digits: String = (lab_key(*principal).iter())
                .map(|byte| format!("{byte:02x}"))
                .collect();
            text.extend_from_slice(format!("{principal}={digits}\n").as_bytes());
        }
        PrincipalKeys::parsed(&text, &principals, &config.put).map_err(Unplaced::Keys)?;
        Ok(Self {
            keys: config.keys.clone(),
            text,
        })
    }

    /// ONLY-WHEN-ABSENT, ONE-WRITER and WHAT-STANDS under `lock`, the owner lock of the configuration's state
    /// directory, with `entropy` as the source of a new host key's 32 bytes, two draws of 16. Returns whether
    /// it wrote the principal key file, the host key and the assignment, in that order, the order it writes
    /// them in. The assignment names `instance`, the host's own, and the volume of the mappings under `lock`.
    ///
    /// # Errors
    ///
    /// Ahead of the first write, in order: `Directory`; `Mappings`; `Instance`; `Look` for the key file, the
    /// host key and the assignment; `Orphaned`; `Entropy` for a host key to draw, or `HostKey` for one to
    /// read; `Assignment`. Then, for each file in the order written, `Unwritten` or `Unconfirmed`.
    fn written(
        &self,
        lock: &OwnerLock,
        instance: &str,
        mut entropy: impl FnMut(&mut [u8; 16]) -> Result<(), EntropyError>,
    ) -> Result<[bool; 3], Unprovisioned> {
        let owner = lock
            .check_authority_directory()
            .map_err(Unprovisioned::Directory)?;
        let mappings = lock.mappings().map_err(|_| Unprovisioned::Mappings)?;
        let volume = (mappings.nvme.as_ref())
            .map(|nvme| nvme.volume.clone())
            .ok_or(Unprovisioned::Mappings)?;
        if mappings.instance != instance {
            return Err(Unprovisioned::Instance);
        }
        let directory = lock.directory();
        let (host_key, assignment) = (OsStr::new(HOST_KEY_NAME), OsStr::new(ASSIGNMENT_NAME));
        let absent = |file, look: io::Result<std::fs::Metadata>| match look {
            Ok(_) => Ok(false),
            Err(error) if error.kind() == io::ErrorKind::NotFound => Ok(true),
            Err(_) => Err(Unprovisioned::Look(file)),
        };
        let no_keys = absent(File::Keys, std::fs::symlink_metadata(&self.keys))?;
        let no_key = absent(File::HostKey, directory.link_metadata(host_key))?;
        let unassigned = absent(File::Assignment, directory.link_metadata(assignment))?;
        if no_key && !unassigned {
            return Err(Unprovisioned::Orphaned);
        }
        // Every byte the writes need is made ahead of the first write, so a refusal leaves no file written.
        let mut key = [0; 32];
        if no_key {
            for half in key.as_chunks_mut::<16>().0 {
                entropy(half).map_err(Unprovisioned::Entropy)?;
            }
        } else if unassigned {
            let private =
                |meta: &std::fs::Metadata| meta.mode() & 0o777 == 0o600 && meta.uid() == owner;
            key = Mappings::read_bytes_in(directory, host_key, 32, private)
                .ok()
                .and_then(|bytes| bytes.try_into().ok())
                .ok_or(Unprovisioned::HostKey)?;
        }
        let signed = match unassigned {
            true => lab_assignment(instance, volume).sign(&key),
            false => Ok(Vec::new()),
        }
        .map_err(Unprovisioned::Assignment)?;
        let in_state = |name| move || directory.link_metadata(name).is_ok();
        let kept = || Mappings::sync_in(directory);
        Ok([
            settled(
                File::Keys,
                no_keys,
                || Mappings::write_bytes(&self.keys, &self.text),
                || Mappings::sync_directory_of(&self.keys),
                || std::fs::symlink_metadata(&self.keys).is_ok(),
            )?,
            settled(
                File::HostKey,
                no_key,
                || Mappings::write_bytes_in(directory, host_key, &key),
                kept,
                in_state(host_key),
            )?,
            settled(
                File::Assignment,
                unassigned,
                || Mappings::write_bytes_in(directory, assignment, &signed),
                kept,
                in_state(assignment),
            )?,
        ])
    }

    /// Whether each of the three files' names links an entry now, in the order the files are written: what a
    /// provision that ended short left standing.
    fn stand(&self, lock: &OwnerLock) -> [bool; 3] {
        let in_state = |name: &str| lock.directory().link_metadata(OsStr::new(name)).is_ok();
        [
            std::fs::symlink_metadata(&self.keys).is_ok(),
            in_state(HOST_KEY_NAME),
            in_state(ASSIGNMENT_NAME),
        ]
    }
}

/// The words on which of the three files stand, by [`Provision::stand`], for a provision that ended short.
fn standing(stand: [bool; 3]) -> String {
    let files = [File::Keys, File::HostKey, File::Assignment];
    let standing: Vec<String> = (files.iter().zip(stand))
        .filter(|(_, stands)| *stands)
        .map(|(file, _)| file.to_string())
        .collect();
    match standing.is_empty() {
        true => "none of the three files stands".to_owned(),
        false => format!("of the three files these stand: {}", standing.join(", ")),
    }
}

/// A provision that [`lab_provision`] admitted, for a lab build's `init` to write under the owner lock.
#[cfg(kestrike_lab)]
#[derive(Debug)]
pub struct LabProvision(Provision);

/// The provision of a lab host for `config`, read from `path`, on `host`. It writes nothing and takes no lock
/// (PLACES-BEFORE-LOCK, PROVISION-LOADS).
///
/// # Errors
///
/// The refusal of the configuration's places or of its clients' keys, as the text its caller prints to its
/// operator: a refused configuration, ahead of the owner lock.
#[cfg(kestrike_lab)]
pub fn lab_provision(path: &Path, config: &Config, host: &Host) -> Result<LabProvision, String> {
    Provision::admitted(path, config, host)
        .map(LabProvision)
        .map_err(|refused| refused.to_string())
}

#[cfg(kestrike_lab)]
impl LabProvision {
    /// Writes, each only where absent, the principal key file, the host key from the system's entropy and the
    /// assignment signed under that key for `instance`, the host's own, which the caller reads from the host's
    /// identity, under `lock`, the owner lock of the configuration's state directory (ONLY-WHEN-ABSENT,
    /// ONE-WRITER). Returns whether it wrote each, in that order.
    ///
    /// # Errors
    ///
    /// Why the provision ended short, as the text its caller prints to its operator, with what stands on disk
    /// for a write that failed (WHAT-STANDS) and, behind it, which of the three files stand.
    pub fn write(self, lock: &OwnerLock, instance: &str) -> Result<[bool; 3], String> {
        self.0
            .written(lock, instance, crate::entropy::os_entropy)
            .map_err(|ended| format!("{ended}; {}", standing(self.0.stand(lock))))
    }
}

#[cfg(test)]
#[path = "provision_tests.rs"]
mod tests;
