//! Persistent authority preparation under the attachment's owner lock.

use super::mappings::Unconfirmed;
use super::record_step::RecordStep;
use super::{HeldDirectory, Host, Imds, Mappings, Metadata, NvmeBinding, OwnerLock};
use crate::failover::admission::{
    self, AdmissionError, FreshError, LocalEntry, LocalStep, MetadataFault, Unwritten,
};
use crate::failover::assignment::{self, AuthenticatedAssignment};
use crate::failover::identity::{Incarnation, Key, is_az};
use crate::failover::record::{Binding, LocalRecord, RECORD_BYTES, RecordError};
use sha2::{Digest, Sha256};
use std::ffi::OsStr;
use std::fs;
use std::os::unix::fs::MetadataExt;
use std::path::Path;

pub(crate) const AUTHORITY_NAME: &str = "authority";
pub(crate) const HOST_KEY_NAME: &str = "host.key";
pub(crate) const ASSIGNMENT_NAME: &str = "assignment";

/// State directory refusals quote the rule that [`authority_directory`] enforces.
pub(crate) const STATE_DIRECTORY_RULE: &str = "a 0700 directory of this user under ancestors only root or this user can write, outside /run and /var/run, on ext2, ext3, ext4, XFS, Btrfs, F2FS, bcachefs or overlayfs";

pub(crate) fn state_file_cause(error: AdmissionError) -> String {
    use crate::failover::assignment::AssignmentError;
    let cause = match error {
        AdmissionError::HostKey => {
            "host.key, the key that verifies the assignment, is absent or is no private 32-byte file of this user"
        }
        AdmissionError::Assignment(AssignmentError::Length) => {
            "assignment, signed by host.key for this instance, volume and attachment, is absent, unreadable, of another length than an assignment's, or no private file of this user"
        }
        AdmissionError::Assignment(AssignmentError::Version) => {
            "assignment holds a version this binary does not read"
        }
        AdmissionError::Assignment(AssignmentError::Tag) => {
            "assignment's tag does not verify under host.key: the two files are not of one signing, or one of them changed"
        }
        AdmissionError::Assignment(AssignmentError::Field) => {
            "assignment holds a field this binary refuses"
        }
        AdmissionError::Record => {
            "authority, this attachment's local record, is absent from the state directory"
        }
        AdmissionError::Key => {
            "authority holds another key incarnation than the assignment names for this attachment"
        }
        AdmissionError::RecordCodec(_) => {
            "authority, this attachment's local record, or an authority-refused record beside it, is no private file of this user, cannot be read or does not decode"
        }
        AdmissionError::Binding => {
            "authority, an authority-refused record beside it, or mappings names another instance, volume, attachment, boot or device entry than the assignment, this host and the connect's own read"
        }
        AdmissionError::Volume => {
            "mappings cannot be read, holds no NVMe mapping, or names another volume than the assignment"
        }
        AdmissionError::Unattached => {
            "mappings records a device whose kind, identity, namespace or geometry the driver does not attach, or a device of single reach, for which this build writes no authority"
        }
        AdmissionError::Retained => {
            "an authority-refused record of this attachment and key incarnation stands in the state directory"
        }
        AdmissionError::AttemptConsumed => {
            "the shard record counts an attempt of this attachment (E above 0), so the fresh path writes no authority"
        }
        AdmissionError::DurableWrite(Unwritten { entry, step, cause }) => {
            return match (entry, entry.file()) {
                (LocalEntry::Staged | LocalEntry::Replaced, Some(file)) => {
                    format!(
                        "{file} in the state directory is an entry the write did not make: {cause}"
                    )
                }
                _ => format!("{entry} in the state directory: its {step} failed: {cause}"),
            };
        }
        AdmissionError::Metadata(fault) => {
            let service = "the instance metadata service";
            return match fault {
                MetadataFault::NoAnswer(cause) => {
                    format!("{service} gave no answer for instance-id: {cause}")
                }
                MetadataFault::Status(status) => {
                    format!("{service} answered the read of instance-id with status {status}")
                }
                MetadataFault::NotUnderstood(cause) => {
                    format!("{service}'s answer for instance-id does not parse: {cause}")
                }
            };
        }
        AdmissionError::StateDirectory => {
            return format!(
                "the state directory was not shown to meet its rule: {STATE_DIRECTORY_RULE}"
            );
        }
        AdmissionError::OverflowUser => {
            "the kernel's overflow user ID (/proc/sys/kernel/overflowuid) could not be read, so no owner of the state directory can be judged"
        }
        AdmissionError::Instance => {
            "the host's own instance and boot IDs could not be read, or the host, the instance metadata service and the assignment name different instances"
        }
        AdmissionError::Az => {
            "the instance metadata service's availability zone is no zone name, or is another zone than the assignment names"
        }
        AdmissionError::DeleteOnTermination => {
            "assignment's delete-on-termination setting disagrees with the attachment's reach"
        }
        AdmissionError::Entropy => "no host ID could be drawn for authority",
    };
    cause.to_owned()
}

/// Durable assignment/record agreement used by the production driver.
#[derive(Debug)]
pub(crate) struct AttachAuthority {
    record: LocalRecord,
    /// The mapped device entry of the locked mappings file that the connect is checked against: the admission's read
    /// for an attach, the restart's own read for a restart.
    mapped: NvmeBinding,
}
impl AttachAuthority {
    pub(crate) fn pair(&self) -> crate::failover::evidence::Pair {
        self.record.pair()
    }

    pub(crate) fn mapped(&self) -> &NvmeBinding {
        &self.mapped
    }

    pub(crate) fn into_record(self) -> LocalRecord {
        self.record
    }

    pub(crate) fn matches(&self, other: &Self) -> bool {
        self.record == other.record && self.mapped == other.mapped
    }

    #[cfg(test)]
    pub(crate) fn of(record: LocalRecord, mapped: NvmeBinding) -> Self {
        Self { record, mapped }
    }
}

#[cfg(test)]
pub(crate) fn private_read(path: &Path, bound: usize, owner: u32) -> std::io::Result<Vec<u8>> {
    Mappings::read_bytes(path, bound as u64, |meta| {
        meta.mode() & 0o777 == 0o600 && meta.uid() == owner
    })
}

#[cfg(test)]
thread_local! {
    /// How many times the calling test thread has asked [`private_read_in`] for the `assignment` file. It is a
    /// count alone: nothing the reader returns depends on it.
    pub(super) static ASSIGNMENT_READS: std::cell::Cell<usize> = const { std::cell::Cell::new(0) };
    /// How many times the calling test thread has asked [`private_read_in`] for the `host.key` file, a count
    /// alone as well.
    pub(super) static KEY_READS: std::cell::Cell<usize> = const { std::cell::Cell::new(0) };
}

fn private_read_in(
    directory: &HeldDirectory,
    name: &str,
    bound: usize,
    owner: u32,
) -> std::io::Result<Vec<u8>> {
    #[cfg(test)]
    if name == ASSIGNMENT_NAME {
        ASSIGNMENT_READS.set(ASSIGNMENT_READS.get() + 1);
    }
    #[cfg(test)]
    if name == HOST_KEY_NAME {
        KEY_READS.set(KEY_READS.get() + 1);
    }
    Mappings::read_bytes_in(directory, OsStr::new(name), bound as u64, |meta| {
        meta.mode() & 0o777 == 0o600 && meta.uid() == owner
    })
}

/// One host-ID draw from `fill`: the filled bytes, all-zero ones included, so [`LocalRecord::fresh`] owns the redraw of a zero host ID; `None` when `fill` fails.
pub(super) fn host_id_draw(
    fill: impl FnOnce(&mut [u8; 16]) -> Result<(), crate::entropy::EntropyError>,
) -> Option<[u8; 16]> {
    let mut bytes = [0; 16];
    fill(&mut bytes).ok().map(|()| bytes)
}

pub(crate) const REFUSAL_PREFIX: &str = "authority-refused-";

fn attached(mapped: &NvmeBinding) -> Result<(), AdmissionError> {
    if crate::storage::device::serves_kind(mapped.kind, mapped.pci)
        && crate::storage::device::attaches_binding(mapped)
    {
        Ok(())
    } else {
        Err(AdmissionError::Unattached)
    }
}

/// The single-reach hold's file names start with this prefix.
pub(crate) const UNCONFIRMED_PREFIX: &str = "authority-unconfirmed-";

/// The zero separators preserve field boundaries in the hash input.
pub(super) fn refusal_name(binding: &Binding, incarnation: Incarnation) -> String {
    let mut digest = Sha256::new();
    digest.update(b"fresh-refusal-v1");
    for value in [&binding.instance, &binding.volume, &binding.attachment] {
        digest.update(value.as_bytes());
        digest.update([0]);
    }
    digest.update(incarnation.get().to_le_bytes());
    format!("{REFUSAL_PREFIX}{}", super::wc::hex(digest.finalize()))
}

pub(super) fn unconfirmed_name(binding: &Binding, incarnation: Incarnation) -> String {
    let mut digest = Sha256::new();
    digest.update(b"fresh-unconfirmed-v1");
    for value in [&binding.instance, &binding.volume, &binding.attachment] {
        digest.update(value.as_bytes());
        digest.update([0]);
    }
    digest.update(incarnation.get().to_le_bytes());
    format!("{UNCONFIRMED_PREFIX}{}", super::wc::hex(digest.finalize()))
}

fn unwritten(name: &str, step: LocalStep, cause: &std::io::Error) -> AdmissionError {
    let entry = match name {
        name if name.starts_with(REFUSAL_PREFIX) => LocalEntry::Refusal,
        name if name.starts_with(UNCONFIRMED_PREFIX) => LocalEntry::Unconfirmed,
        _ => match (Unconfirmed::of(cause), cause.kind()) {
            (Some(Unconfirmed::Staging), _) | (None, std::io::ErrorKind::AlreadyExists) => {
                LocalEntry::Staged
            }
            (Some(_), _) => LocalEntry::Replaced,
            (None, _) => LocalEntry::Authority,
        },
    };
    AdmissionError::DurableWrite(Unwritten {
        entry,
        step,
        cause: cause.into(),
    })
}

const fn failed_step(reached: RecordStep) -> LocalStep {
    match reached {
        RecordStep::Create | RecordStep::Write | RecordStep::Link => LocalStep::Write,
        RecordStep::FileSync | RecordStep::DirectoryOpen | RecordStep::DirectorySync => {
            LocalStep::Sync
        }
        RecordStep::Rename | RecordStep::Exchange => LocalStep::Rename,
        RecordStep::Unlink | RecordStep::Probe => LocalStep::Removal,
    }
}

fn hold_name(record: &LocalRecord) -> String {
    unconfirmed_name(record.binding(), record.pair().key.incarnation())
}

/// Checks that the state directory is a 0700 directory of the calling thread's user whose path the binder's walk
/// (`Trusted::judged`) admits, with a canonical form outside `/run` and `/var/run`, and returns that user's ID
/// when [`durable_type`] accepts the file system type result.
/// The returned descriptor refers to the same open directory as the descriptor used for the identity and file
/// system type checks.
///
/// The walk holds the directory it ends at, and the owner, mode and type judged are that descriptor's.
/// [`volatile`] checks the canonical path against `/run` and `/var/run` by path prefix and directory identity.
/// Behind the walk, the entry `state_dir` names, read as `lstat` reads it, must be the directory the walk ended
/// at, by device and inode: a link the path ends at, and another directory put at the path behind the walk, are
/// refused. That reading compares an identity and judges no owner, mode or type.
///
/// # Errors
///
/// The state directory check can report `OverflowUser` or `StateDirectory`.
///
/// `held_authority_directory` returns `StateDirectory` when the walk refuses its path, a caller whose own user is
/// the overflow user ID among its refusals; when the walk ends at no directory, or at one that fails the owner or
/// mode check; when [`volatile`] reads the canonical path as volatile; when the path's last entry is another
/// than that directory; and when a lookup fails: of `/proc/thread-self`, of the held directory's metadata, of the
/// path's last entry, or of the canonical path or a directory above it. After a prefix miss,
/// `held_authority_directory` returns `StateDirectory` if either root lookup fails with an error other than
/// `NotFound`. `held_authority_directory` also returns `StateDirectory` if [`durable_type`] rejects the file
/// system type result.
pub(crate) fn held_authority_directory(
    state_dir: &Path,
) -> Result<(u32, HeldDirectory), AdmissionError> {
    let refused = |_| AdmissionError::StateDirectory;
    let (owner, walked) = admitted_directory(state_dir)?;
    let named = fs::symlink_metadata(state_dir).map_err(refused)?;
    if !walked.is(&named).map_err(refused)? {
        return Err(AdmissionError::StateDirectory);
    }
    durable_type(walked.file_system_type())?;
    Ok((owner, walked))
}

#[cfg(test)]
pub(crate) fn authority_directory(state_dir: &Path) -> Result<u32, AdmissionError> {
    held_authority_directory(state_dir).map(|(owner, _)| owner)
}

/// `durable_type` rejects failed type reads and file system types that [`tmpfs_or_ramfs`] identifies.
pub(super) fn durable_type(
    kind: std::io::Result<super::local_fs::Magic>,
) -> Result<(), AdmissionError> {
    durable(kind.map(tmpfs_or_ramfs))
}

/// `tmpfs_or_ramfs` classifies the supplied `f_type`. An overlay reports its own file system type, and a disk file
/// system on a RAM block device reports the disk file system's type. The operator must verify backing durability
/// in both cases.
pub(super) fn tmpfs_or_ramfs(kind: super::local_fs::Magic) -> bool {
    matches!(kind, libc::TMPFS_MAGIC | RAMFS_MAGIC)
}

/// The kernel defines `RAMFS_MAGIC` in `include/uapi/linux/magic.h`.
pub(super) const RAMFS_MAGIC: super::local_fs::Magic = 0x8584_58f6;

#[cfg(test)]
thread_local! {
    /// The calls of [`caller`] that the calling test thread made.
    pub(super) static CALLER_READS: std::cell::Cell<usize> = const { std::cell::Cell::new(0) };
}

/// `caller` reads the calling thread's user, which procfs reports as the owner of `/proc/thread-self`
/// (`/proc/self` names the thread-group leader, whose credentials can differ), and the rule's trusted owners for
/// it. An admission reads the pair once and judges every path of it by that one reading. That says which user
/// every entry was admitted for, and not that the thread still has that user when the admission returns.
fn caller() -> Result<(u32, super::binder::Trusted), AdmissionError> {
    #[cfg(test)]
    CALLER_READS.set(CALLER_READS.get() + 1);
    let owner = fs::metadata("/proc/thread-self")
        .map_err(|_| AdmissionError::StateDirectory)?
        .uid();
    let trusted = super::binder::Trusted::read(owner).map_err(|_| AdmissionError::OverflowUser)?;
    Ok((owner, trusted))
}

/// `walk` walks `path` for the user `trusted` was read for. The walk refuses every path for a user that is the
/// overflow user ID. `walk` returns the walk's canonical path and the descriptor the walk holds of the entry
/// it ends at, a directory or another entry that is no link.
fn walk(
    trusted: super::binder::Trusted,
    path: &Path,
) -> Result<(std::path::PathBuf, fs::File), AdmissionError> {
    trusted
        .judged(path)
        .map_err(|_| AdmissionError::StateDirectory)
}

/// `admitted_directory` reads the calling thread's user ([`caller`]) and judges `state_dir` for it as
/// [`admitted_for`] does. It returns that user with the directory the walk holds.
pub(super) fn admitted_directory(state_dir: &Path) -> Result<(u32, HeldDirectory), AdmissionError> {
    let (owner, trusted) = caller()?;
    admitted_for(owner, trusted, state_dir).map(|walked| (owner, walked))
}

/// `admitted_for` walks `state_dir` as [`walk`] does and judges the directory the walk ends at on the
/// descriptor the walk holds: it must be `owner`'s, with mode 0700. The walk's canonical path is then compared
/// with the volatile roots. Each caller applies [`durable_type`] to its own descriptor's file system type.
fn admitted_for(
    owner: u32,
    trusted: super::binder::Trusted,
    state_dir: &Path,
) -> Result<HeldDirectory, AdmissionError> {
    use std::os::fd::AsFd;
    let refused = |_| AdmissionError::StateDirectory;
    let (path, end) = walk(trusted, state_dir)?;
    let walked = HeldDirectory::duplicate(end.as_fd()).map_err(refused)?;
    let meta = walked.metadata().map_err(refused)?;
    if meta.uid() != owner || meta.mode() & 0o777 != 0o700 {
        return Err(AdmissionError::StateDirectory);
    }
    durable(volatile(&path))?;
    Ok(walked)
}

/// The directories whose contents a reboot discards.
const VOLATILE_ROOTS: [&str; 2] = ["/run", "/var/run"];

/// A valid canonical path uses fewer than `PATH_MAX` bytes. Each component below `/` needs at least two bytes
/// including its separator, so the path names at most `DEEPEST` directories including `/`.
const DEEPEST: usize = libc::PATH_MAX as usize / 2;

#[cfg(test)]
thread_local! {
    /// When set, `STAND_IN_ROOTS` overrides [`VOLATILE_ROOTS`] for the calling test thread.
    pub(super) static STAND_IN_ROOTS: std::cell::RefCell<Option<Vec<std::path::PathBuf>>> =
        const { std::cell::RefCell::new(None) };
}

fn over_roots<T>(judge: impl FnOnce(&[&Path]) -> T) -> T {
    #[cfg(test)]
    if let Some(roots) = STAND_IN_ROOTS.with_borrow(Clone::clone) {
        let roots: Vec<&Path> = roots.iter().map(AsRef::as_ref).collect();
        return judge(&roots);
    }
    judge(&VOLATILE_ROOTS.map(Path::new))
}

fn durable(volatile: std::io::Result<bool>) -> Result<(), AdmissionError> {
    match volatile {
        Ok(false) => Ok(()),
        Ok(true) | Err(_) => Err(AdmissionError::StateDirectory),
    }
}

/// `identities` returns the device and inode of the directory each root leads to. Root lookups follow symbolic
/// links. `identities` skips roots whose lookup returns `NotFound`.
///
/// # Errors
///
/// `identities` returns the first root lookup error other than `NotFound`.
fn identities(roots: &[&Path]) -> std::io::Result<Vec<(u64, u64)>> {
    let mut identities = Vec::with_capacity(roots.len());
    for root in roots {
        match fs::metadata(root) {
            Ok(meta) => identities.push((meta.dev(), meta.ino())),
            Err(error) if error.kind() == std::io::ErrorKind::NotFound => {}
            Err(error) => return Err(error),
        }
    }
    Ok(identities)
}

/// `volatile` returns whether the absolute path `path` lies in a volatile root. Both checks use `path` as written.
/// The identity check looks up `path` and each ancestor.
///
/// The prefix check matches when `path` starts with all path components of a root. The identity check matches
/// when `path` or one of its ancestors has the same device and inode as a root. Both metadata lookups follow
/// symbolic links. The identity check recognizes a case variant of a root's name in a case-insensitive directory,
/// a second mount of a root, and the target of a root that is a link.
///
/// The identity check skips roots whose metadata lookup returns `NotFound`.
///
/// The identity check compares `path` and its ancestors with the roots themselves. For a bind mount of
/// `/run/kestrike` at `/srv/kestrike`, the identity check visits `/srv/kestrike`, `/srv`, and `/`, so `volatile`
/// returns `Ok(false)` for `/srv/kestrike`.
///
/// # Errors
///
/// After a miss of the prefix check, `volatile` returns the first root lookup error other than `NotFound`. During
/// its scan of `path` and the directories above it, it returns the first lookup error it meets.
pub(super) fn volatile(path: &Path) -> std::io::Result<bool> {
    if named_volatile(path) {
        return Ok(true);
    }
    let identities = over_roots(identities)?;
    for ancestor in path.ancestors() {
        let meta = fs::metadata(ancestor)?;
        if identities.contains(&(meta.dev(), meta.ino())) {
            return Ok(true);
        }
    }
    Ok(false)
}

/// Whether `path`, as written, starts with all path components of a volatile root. It looks nothing up.
pub(crate) fn named_volatile(path: &Path) -> bool {
    over_roots(|roots| roots.iter().any(|root| path.starts_with(root)))
}

/// `held_volatile` returns whether `directory`, or a directory above it, has the same device and inode as a
/// volatile root.
pub(super) fn held_volatile(directory: &HeldDirectory) -> std::io::Result<bool> {
    held_within(directory, DEEPEST)
}

pub(super) fn held_within(directory: &HeldDirectory, levels: usize) -> std::io::Result<bool> {
    held_by(directory, levels, HeldDirectory::parent)
}

pub(super) fn held_by(
    directory: &HeldDirectory,
    levels: usize,
    mut parent: impl FnMut(&HeldDirectory) -> std::io::Result<HeldDirectory>,
) -> std::io::Result<bool> {
    let identities = over_roots(identities)?;
    let mut place = directory.place()?;
    let mut above: Option<HeldDirectory> = None;
    for _ in 0..levels {
        if identities.contains(&(place.dev, place.ino)) {
            return Ok(true);
        }
        let opened = parent(above.as_ref().unwrap_or(directory))?;
        let up = opened.place()?;
        if up == place {
            return Ok(false);
        }
        place = up;
        above = Some(opened);
    }
    Err(std::io::Error::from_raw_os_error(libc::ENAMETOOLONG))
}

impl OwnerLock {
    /// A restart pairs `record` with the matching device entry from the locked mappings file. The outer error is the
    /// file's: its read error, or `MappingsError::Instance` or `MappingsError::Boot` for a file that names
    /// another instance or another boot (`Mappings::check_current`).
    ///
    /// # Errors
    ///
    /// `AdmissionError::Instance`, ahead of the file's read, when the host shows no instance and boot as the
    /// binder stamps them (`Host::shown_instance_and_boot`): an ID's file cannot be read, a mount covers its
    /// lookup, or the thread's mount table cannot be read or fails its check. `AdmissionError::Binding`, behind
    /// the file's own refusals, when `record` names another instance than the host's, and when the file holds no
    /// device entry of `record`'s volume.
    pub(crate) fn restart_authority(
        &self,
        host: &Host,
        record: LocalRecord,
    ) -> Result<Result<AttachAuthority, AdmissionError>, super::MappingsError> {
        let Some((instance, boot)) = host.shown_instance_and_boot() else {
            return Ok(Err(AdmissionError::Instance));
        };
        let mut mappings = self.mappings()?;
        mappings.check_current(&instance, &boot)?;
        let binding = record.binding();
        if binding.instance != instance {
            return Ok(Err(AdmissionError::Binding));
        }
        let Some(mapped) = mappings
            .nvme
            .take()
            .filter(|nvme| nvme.volume == binding.volume)
        else {
            return Ok(Err(AdmissionError::Binding));
        };
        Ok(Ok(AttachAuthority { record, mapped }))
    }

    /// Writes `record` as the state directory's local record; a test seeds a connect's record through it.
    #[cfg(test)]
    pub(crate) fn persist_local(&mut self, record: &LocalRecord) -> Result<(), AdmissionError> {
        self.check_authority_directory()?;
        self.write_local(record)
    }
    /// The one writer of the local record, which production code reaches through the fresh path and the unnamed
    /// host's enrollment.
    ///
    /// The caller ran `check_authority_directory` in this preparation and holds the owner lock. The crate writes `authority` and `mappings` only under that lock, and the directory check found every ancestor owned by root or the directory's owner with no group or other write bit, so only root or that owner can replace the directory. The write resolves the record's name in the directory the lock holds, so the record lands there whatever directory the path names by then.
    fn write_local(&self, record: &LocalRecord) -> Result<(), AdmissionError> {
        self.write_record_file(AUTHORITY_NAME, record)
    }

    fn write_record_file(&self, name: &str, record: &LocalRecord) -> Result<(), AdmissionError> {
        let bytes = record.encode().map_err(AdmissionError::RecordCodec)?;
        let mut reached = RecordStep::Create;
        Mappings::write_private_reached(self.directory(), OsStr::new(name), &bytes, &mut reached)
            .map_err(|error| unwritten(name, failed_step(reached), &error))
    }
    /// The local record: `None` for an absent file, otherwise the decoded sector of a private regular file of `owner` of at most one sector.
    ///
    /// # Errors
    ///
    /// `RecordCodec(Length)` for a file that exists and whose metadata cannot be read, that fails those checks, or that cannot be read.
    fn read_local(
        &self,
        owner: u32,
    ) -> Result<Option<Result<LocalRecord, RecordError>>, AdmissionError> {
        self.read_record_file(owner, AUTHORITY_NAME)
    }

    fn read_record_file(
        &self,
        owner: u32,
        name: &str,
    ) -> Result<Option<Result<LocalRecord, RecordError>>, AdmissionError> {
        let unreadable = AdmissionError::RecordCodec(RecordError::Length);
        match self.directory().link_metadata(OsStr::new(name)) {
            Err(error) if error.kind() == std::io::ErrorKind::NotFound => return Ok(None),
            Err(_) => return Err(unreadable),
            Ok(_) => {}
        }
        let bytes =
            private_read_in(self.directory(), name, RECORD_BYTES, owner).map_err(|_| unreadable)?;
        Ok(Some(LocalRecord::decode(&bytes)))
    }

    fn retained_refusal(
        &self,
        owner: u32,
        binding: &Binding,
        incarnation: Incarnation,
    ) -> Result<bool, AdmissionError> {
        let Some(record) = self.read_record_file(owner, &refusal_name(binding, incarnation))?
        else {
            return Ok(false);
        };
        let record = record.map_err(AdmissionError::RecordCodec)?;
        if record.binding() != binding || record.pair().key.incarnation() != incarnation {
            return Err(AdmissionError::Binding);
        }
        Ok(true)
    }

    /// The hold stands while any entry carries its name, whatever the entry's type or bytes.
    fn hold_stands(&self, record: &LocalRecord) -> Result<bool, crate::failover::restart::Local> {
        self.check_authority_directory()
            .map_err(|_| crate::failover::restart::Local::Unreadable)?;
        let name = hold_name(record);
        let probed = super::record_step::step(RecordStep::Probe, || {
            self.directory().link_metadata(OsStr::new(&name))
        });
        let absent = match probed {
            Ok(_) => return Ok(true),
            Err(error) if error.kind() == std::io::ErrorKind::NotFound => {
                Mappings::sync_in(self.directory())
            }
            Err(error) => Err(error),
        };
        absent
            .map(|()| false)
            .map_err(|_| crate::failover::restart::Local::Unreadable)
    }

    fn write_hold(&self, record: &LocalRecord) -> Result<(), AdmissionError> {
        self.check_authority_directory()?;
        self.write_record_file(&hold_name(record), record)
    }

    /// Removes the hold of `record` durably; an absent hold counts as removed once the directory syncs.
    ///
    /// If the removal fails and the probe behind it returns `NotFound`, recovery calls `write_record_file`, and calls
    /// `create_hold` at the hold's name when `write_record_file` fails.
    fn discard_hold(&self, record: &LocalRecord) -> Result<(), AdmissionError> {
        use super::record_step::step;
        self.check_authority_directory()?;
        let name = hold_name(record);
        let entry = OsStr::new(&name);
        let probe = || step(RecordStep::Probe, || self.directory().link_metadata(entry));
        let removed = match probe() {
            Err(error) if error.kind() == std::io::ErrorKind::NotFound => {
                Mappings::sync_in(self.directory())
            }
            Err(error) => Err(error),
            Ok(_) => self.unlink_hold(entry).inspect_err(|_| {
                let _ = match probe() {
                    Ok(_) => Ok(()),
                    Err(error) if error.kind() == std::io::ErrorKind::NotFound => self
                        .write_record_file(&name, record)
                        .or_else(|_| self.create_hold(entry, record)),
                    Err(_) => self.create_hold(entry, record),
                };
            }),
        };
        removed.map_err(|error| unwritten(&name, LocalStep::Removal, &error))
    }

    /// If `name` names an entry when `create_hold` attempts exclusive creation, `create_hold` preserves the entry
    /// and returns `AdmissionError::DurableWrite`.
    fn create_hold(&self, name: &OsStr, record: &LocalRecord) -> Result<(), AdmissionError> {
        use super::record_step::{StepWriter, step};
        use std::io::Write;
        let bytes = record.encode().map_err(AdmissionError::RecordCodec)?;
        let flags = libc::O_WRONLY | libc::O_CREAT | libc::O_EXCL;
        let mut reached = RecordStep::Create;
        let written = step(RecordStep::Create, || {
            self.directory().entry(name, flags, 0o600)
        })
        .and_then(|file| {
            StepWriter(&file).write_all(&bytes)?;
            reached = RecordStep::FileSync;
            step(RecordStep::FileSync, || file.sync_all())
        })
        .and_then(|()| Mappings::sync_in(self.directory()));
        written.map_err(|error| unwritten(UNCONFIRMED_PREFIX, failed_step(reached), &error))
    }

    fn unlink_hold(&self, name: &OsStr) -> std::io::Result<()> {
        use super::record_step::step;
        let directory = step(RecordStep::DirectoryOpen, || self.directory().readable())?;
        step(RecordStep::Unlink, || self.directory().unlink(name))?;
        super::record_step::sync_directory(&directory)
    }

    fn stored_identity(&self, record: &LocalRecord) -> Result<(), AdmissionError> {
        let owner = self.check_authority_directory()?;
        let stored = self
            .read_local(owner)?
            .ok_or(AdmissionError::Record)?
            .map_err(AdmissionError::RecordCodec)?;
        if stored.binding() != record.binding()
            || stored.pair().key.incarnation() != record.pair().key.incarnation()
        {
            return Err(AdmissionError::Binding);
        }
        Ok(())
    }

    /// `check_authority_directory` applies [`authority_directory`]'s rule to the locked directory. The check reads
    /// the file system type from the held descriptor and walks two paths, links as written. It walks the
    /// canonical path the acquisition saved ([`state_dir`](Self::state_dir)) and requires that walk to end at
    /// the directory the lock holds, by device and inode. The walk holds the directory it ends at and judges
    /// owner and mode on that descriptor, and the comparison is of that descriptor with the lock's: it
    /// resolves no name. Device and inode show that the two descriptors hold one directory and no more: a
    /// mount that maps IDs can report another owner through one of them. So the check holds the owner and mode
    /// that the lock's own descriptor reported at the check's start to the same rule, the calling thread's user
    /// and mode 0700. The check reads that user once ([`caller`]) and judges both walks and both readings of an
    /// owner by it. The walk follows a link the saved path ends at, so behind the comparison the
    /// saved path's own entry, read as `lstat` reads it, must be that directory as well: the locked directory
    /// moved aside with a link to it at its saved path is refused. That reading compares an identity, judges
    /// nothing and can only refuse. Ahead of the walk the check judges the path the lock was given by
    /// ([`named`](Self::named)) by the rule's walk alone ([`walk`]), each entry on the way and each link's
    /// target as that walk judges an entry, so a lock given through a directory or a link another user can
    /// change is refused. The entry that walk ends at, a directory or another entry that is no link, is one
    /// more entry to it and no state directory, and it is not compared with the lock's: the path's owner and
    /// root may lead their own link elsewhere behind the acquisition, and the lock's records stay in the
    /// directory it holds. Where the given path is the saved path, one walk reads both. A lock whose
    /// [`named`](Self::named) form is the entry of a descriptor of the calling thread
    /// (`/proc/thread-self/fd/<n>`, the form [`HeldDirectory::anchors`] tells) was given by no path of the file
    /// system and has none to judge. `named` is the absolute form of the given path, so a spelling that form
    /// folds into the entry, as `/proc/thread-self/fd/<n>/.`, counts, and one it keeps apart, as a trailing `/`
    /// or a `..`, is walked as given. The locality and durability checks use the same file system type reading.
    /// A failed read or a type that `local_fs::local` rejects yields `StateDirectory` before the durability
    /// check. These checks establish the directory and path conditions only at the time of the reads. The
    /// lock's record reads, writes and removals that follow the check resolve their names in the held
    /// directory, whatever directory the path names by then.
    ///
    /// A held descriptor that reads `tmpfs` or `ramfs` is refused with `StateDirectory` where no earlier refusal
    /// stands, since a reboot discards a memory file system wherever it is mounted. `local_fs::local` rejects
    /// `ramfs`. It accepts `tmpfs`, and so does `OwnerLock::acquire` through `HeldDirectory::is_local`, so
    /// [`durable_type`] refuses `tmpfs` here, behind the identity check.
    ///
    /// Before walking a path, the check rejects a saved path that [`volatile`] classifies as volatile and a
    /// held directory that [`held_volatile`] classifies as volatile. `volatile` checks the saved path first:
    /// replacing an ancestor can redirect the walk outside the volatile root. `held_volatile` follows the held
    /// directory's ancestry even when the saved path names a different directory. Behind the saved path's walk,
    /// [`volatile`] reads that walk's canonical path against the volatile roots. Each reading describes the names
    /// and directories at its own lookups.
    pub(crate) fn check_authority_directory(&self) -> Result<u32, AdmissionError> {
        let refused = |_| AdmissionError::StateDirectory;
        let held = self.directory().metadata().map_err(refused)?;
        let kind = self.directory().file_system_type().map_err(refused)?;
        if !super::local_fs::local(kind) {
            return Err(AdmissionError::StateDirectory);
        }
        durable(volatile(self.state_dir()))?;
        durable(held_volatile(self.directory()))?;
        #[cfg(test)]
        super::replay_control::act_ahead_of("directoryWalk");
        let (owner, trusted) = caller()?;
        let given = self.named();
        if !HeldDirectory::anchors(given) && given != self.state_dir() {
            walk(trusted, given)?;
        }
        let walked = admitted_for(owner, trusted, self.state_dir())?;
        #[cfg(test)]
        super::replay_control::act_ahead_of("directoryIdentity");
        let private = held.uid() == owner && held.mode() & 0o777 == 0o700;
        if !private || !walked.is(&held).map_err(refused)? {
            return Err(AdmissionError::StateDirectory);
        }
        let saved = fs::symlink_metadata(self.state_dir()).map_err(refused)?;
        if !walked.is(&saved).map_err(refused)? {
            return Err(AdmissionError::StateDirectory);
        }
        durable_type(Ok(kind))?;
        #[cfg(test)]
        super::replay_control::act_ahead_of("directoryChecked");
        Ok(owner)
    }

    /// The state directory's owner, its host key and the assignment that verifies under that key.
    fn assignment(&self) -> Result<(u32, [u8; 32], AuthenticatedAssignment), AdmissionError> {
        let owner = self.check_authority_directory()?;
        let key: [u8; 32] = private_read_in(self.directory(), HOST_KEY_NAME, 32, owner)
            .map_err(|_| AdmissionError::HostKey)?
            .try_into()
            .map_err(|_| AdmissionError::HostKey)?;
        let bytes = private_read_in(
            self.directory(),
            ASSIGNMENT_NAME,
            assignment::ASSIGNMENT_BYTES,
            owner,
        )
        .map_err(|_| AdmissionError::Assignment(assignment::AssignmentError::Length))?;
        let assignment = assignment::verify(&bytes, &key).map_err(AdmissionError::Assignment)?;
        Ok((owner, key, assignment))
    }
    /// The host's verified assignment: the `host.key` and `assignment` files of the held state directory, read
    /// behind the directory check, the assignment's tag verified under the host key. It writes nothing.
    ///
    /// # Errors
    ///
    /// The state directory check can report `OverflowUser` or `StateDirectory`.
    ///
    /// `StateDirectory`, `HostKey` and `Assignment` for the state directory, host key and assignment.
    /// `Assignment(Length)` also stands for an assignment file that cannot be read as a private regular file of
    /// the directory's owner, an absent one among them.
    pub fn verified_assignment(&self) -> Result<AuthenticatedAssignment, AdmissionError> {
        self.keyed_assignment().map(|(_, assignment)| assignment)
    }
    /// The bytes of the `host.key` file beside the assignment whose tag verified under them, from the one read of
    /// [`verified_assignment`](Self::verified_assignment). A caller inside the crate derives a host's keys from
    /// this key, so the key it derives from is the one its assignment verified under and comes from no second
    /// read of the file. It writes nothing.
    ///
    /// # Errors
    ///
    /// The errors of [`verified_assignment`](Self::verified_assignment), with no key beside any of them.
    pub(crate) fn keyed_assignment(
        &self,
    ) -> Result<([u8; 32], AuthenticatedAssignment), AdmissionError> {
        self.assignment()
            .map(|(_, key, assignment)| (key, assignment))
    }
    /// The lock's verified assignment with the binding of instance, volume and attachment that the admission
    /// checks admit for it, confirming the instance through `metadata`: the binding [`FreshRecords`] takes. It
    /// writes nothing. The pair comes from one read and one verification of the assignment, so the binding is of
    /// the assignment returned beside it.
    ///
    /// # Errors
    ///
    /// The errors of [`verified_assignment`](Self::verified_assignment); `Instance` for a host that shows no
    /// instance and boot as the binder stamps them (an ID file that cannot be read, a mount over an ID's lookup, a
    /// mount table that cannot be read or fails its check), an instance `metadata` does not confirm and an assignment
    /// that names another instance; `Volume` for a mappings file that cannot be read or holds no NVMe mapping and
    /// `Binding` for one that is not of this instance and boot; and the admission checks' errors.
    pub fn admitted_binding(
        &self,
        host: &Host,
        metadata: &dyn Metadata,
    ) -> Result<(AuthenticatedAssignment, Binding), AdmissionError> {
        let (_, _, assignment) = self.assignment()?;
        let (binding, _) = self.binding(host, metadata, &assignment)?;
        Ok((assignment, binding))
    }
    /// Prepares the authority a connect uses, confirming the instance through `metadata`: the admission checks, then the existing local record, which must be present, valid and bound to the assignment's instance, volume and attachment. It writes nothing.
    ///
    /// A present record does not by itself authorize a connect: after a fresh first acquisition, the caller connects only after its `E` compare-and-swap succeeded with an acknowledgment, and a failed or unacknowledged compare-and-swap is never followed by a connect.
    ///
    /// # Errors
    ///
    /// The state directory check can report `OverflowUser` or `StateDirectory`.
    ///
    /// `StateDirectory`, `HostKey` and `Assignment` for the state directory, host key and assignment, and `Instance` for a host that shows no instance and boot, as [`admitted_binding`](Self::admitted_binding) states, and for an instance `metadata` does not confirm; the admission checks' errors; `Binding` for a mappings file that names another instance or boot; `Record` when no `authority` file exists; `RecordCodec(Length)` for an `authority` file that cannot be inspected or read or is not a private regular file of at most one sector, and `RecordCodec` for a sector that fails decoding; `Binding` for a record bound to another instance, volume or attachment; `Key` for a record that holds another key incarnation than the assignment; `Retained` for a refused attachment.
    pub(crate) fn prepare_authority(
        &self,
        host: &Host,
        metadata: &dyn Metadata,
    ) -> Result<AttachAuthority, AdmissionError> {
        let (owner, _, assignment) = self.assignment()?;
        self.prepare_checked(owner, host, metadata, assignment)
    }
    #[cfg(test)]
    pub(crate) fn prepare_verified(
        &self,
        host: &Host,
        metadata: &dyn Metadata,
        assignment: AuthenticatedAssignment,
    ) -> Result<AttachAuthority, AdmissionError> {
        let owner = self.check_authority_directory()?;
        self.prepare_checked(owner, host, metadata, assignment)
    }
    /// Runs the fresh path's local-record step at the shard record's attempt counter `attempt`.
    ///
    /// The admission checks run first. At `attempt = 0` the step then durably writes the local record, and only after that write calls `cas`, the caller's `E: 0 -> 1` compare-and-swap. Once a valid record of the same binding and incarnation has landed, the step writes that record again with its full stored key and host ID, so a rerun at `E = 0`, one handed a stale `E = 0` included, keeps the host ID an earlier run wrote. An absent record, a sector that fails decoding and a record bound elsewhere get a newly drawn host ID. A record file that exists and cannot be read, and a record of the same binding with another key incarnation, refuse before any write. A failed `cas` leaves the record written. The step returns no record: the connect that follows reads it through `prepare_authority`.
    ///
    /// # Errors
    ///
    /// The state directory check can report `Admission(OverflowUser)` or `Admission(StateDirectory)`.
    ///
    /// `Admission` with `StateDirectory`, `HostKey`, `Assignment` or `Instance` for the state directory, host key, assignment and metadata service, and with `Instance` for a host that shows no instance and boot, as [`admitted_binding`](Self::admitted_binding) states; the admission checks' errors; `Unattached` for a mapped device the driver's attach refuses before its connect, ahead of the record read and any write; `Retained` for a refused attachment, before any write; `AttemptConsumed` when `attempt > 0`, before the record read and any write; `RecordCodec(Length)` for a record file that exists and cannot be read; `Key`; `Entropy`; `RecordCodec`; or `DurableWrite`. `Cas` with `cas`'s error after the record is written.
    pub fn prepare_fresh<C>(
        &mut self,
        host: &Host,
        attempt: u32,
        key: Key,
        cas: impl FnOnce() -> Result<(), C>,
    ) -> Result<(), FreshError<C>> {
        let (owner, _, assignment) = self.assignment()?;
        let metadata = Imds::connect(60).map_err(|_| AdmissionError::Instance)?;
        self.fresh_checked(owner, host, &metadata, &assignment, attempt, key, cas)
    }
    #[cfg(test)]
    pub(crate) fn prepare_fresh_verified<C>(
        &mut self,
        host: &Host,
        metadata: &dyn Metadata,
        assignment: &AuthenticatedAssignment,
        attempt: u32,
        key: Key,
        cas: impl FnOnce() -> Result<(), C>,
    ) -> Result<(), FreshError<C>> {
        let owner = self.check_authority_directory()?;
        self.fresh_checked(owner, host, metadata, assignment, attempt, key, cas)
    }
    /// `owner` comes from this preparation's directory check, as for `prepare_checked`.
    #[expect(clippy::too_many_arguments)]
    fn fresh_checked<C>(
        &mut self,
        owner: u32,
        host: &Host,
        metadata: &dyn Metadata,
        assignment: &AuthenticatedAssignment,
        attempt: u32,
        key: Key,
        cas: impl FnOnce() -> Result<(), C>,
    ) -> Result<(), FreshError<C>> {
        let (binding, mapped) = self.binding(host, metadata, assignment)?;
        attached(&mapped)?;
        let a = assignment.fields();
        if self.retained_refusal(owner, &binding, a.incarnation)? {
            return Err(AdmissionError::Retained.into());
        }
        let record = admission::fresh(
            binding,
            Key::attachment(a.incarnation),
            attempt,
            || self.read_local(owner),
            || host_id_draw(crate::entropy::os_entropy),
        )?;
        if record.pair().key != key {
            return Err(AdmissionError::Key.into());
        }
        self.write_local(&record)?;
        cas().map_err(FreshError::Cas)
    }
    /// The local record an attached standby enrolls its pair from, durable when this returns: the unnamed host's
    /// `persist` step, which `failover::reconcile::enroll_standby` calls before its enrollment write with `key`. For a
    /// new enrollment `key` is the key of the standby's live attach entry (KEY-PER-ATTACH), epoch 1 and the entry's
    /// number plus one as incarnation; for a replay it is the key of the pair the volume record already pins for that
    /// attach. The signed assignment carries an incarnation, and `key`'s incarnation must be it, so the record this
    /// writes is the one a later restart's admission validates. After the admission checks it keeps a valid record
    /// bound to the assignment's instance, volume and attachment whose full key is `key`, with its stored host ID,
    /// and for an absent record, a sector that fails decoding or a record bound elsewhere builds a record for that
    /// binding and `key` with a newly drawn host ID, when `key` is the assignment's attach key `Key::attachment` of
    /// its incarnation. A replay under a retained key of another epoch persists only the kept record that holds it. It writes either record through the local-record writer on every
    /// call, so a record that an earlier call renamed into place before its directory sync failed is returned only
    /// after a write whose directory sync succeeded, with the host ID that earlier call drew. The record it returns
    /// always carries `key`.
    ///
    /// # Errors
    ///
    /// The state directory check can report `OverflowUser` or `StateDirectory`.
    ///
    /// `StateDirectory`, `HostKey`, `Assignment` and `Instance`, the last also for a host that shows no instance and
    /// boot, as [`admitted_binding`](Self::admitted_binding) states, and the admission checks' errors; `Unattached`
    /// for a mapped device the driver's attach refuses before its connect, ahead of the record read; `Key` for a `key`
    /// whose incarnation is not the assignment's, `Retained` for a refused attachment, `Key` for a record of this
    /// binding with another key incarnation, `Key` for a record of this binding whose key has `key`'s incarnation
    /// under another epoch, and `Key` for a retained key of another epoch that no kept record of this binding holds,
    /// each before any write; `RecordCodec(Length)` for a record file that exists and cannot be
    /// read; `Entropy`; `RecordCodec`; or `DurableWrite`.
    pub fn persist_standby(
        &self,
        host: &Host,
        metadata: &dyn Metadata,
        key: Key,
    ) -> Result<LocalRecord, AdmissionError> {
        let (owner, _, assignment) = self.assignment()?;
        let (binding, mapped) = self.binding(host, metadata, &assignment)?;
        attached(&mapped)?;
        let a = assignment.fields();
        if key.incarnation() != a.incarnation {
            return Err(AdmissionError::Key);
        }
        if self.retained_refusal(owner, &binding, a.incarnation)? {
            return Err(AdmissionError::Retained);
        }
        let existing = self.read_local(owner)?;
        let kept = |record: &LocalRecord| record.binding() == &binding && record.pair().key == key;
        if key != Key::attachment(a.incarnation)
            && !matches!(&existing, Some(Ok(record)) if kept(record))
        {
            return Err(AdmissionError::Key);
        }
        let record = admission::kept_or_drawn(binding, key, existing, || {
            host_id_draw(crate::entropy::os_entropy)
        })?;
        if record.pair().key != key {
            return Err(AdmissionError::Key);
        }
        self.write_local(&record)?;
        Ok(record)
    }
    /// The binding the admission checks admit: the instance against the instance metadata, the mappings file's instance, boot and volume, the deletion observation and the AZ.
    ///
    /// The host's instance and boot are the pair the binder stamps (`Host::shown_instance_and_boot`): `binding`
    /// returns `Instance` where the host shows no such pair, for an ID file that cannot be read, a mount over an
    /// ID's lookup or a mount table that cannot be read or fails its check.
    fn binding(
        &self,
        host: &Host,
        metadata: &dyn Metadata,
        assignment: &AuthenticatedAssignment,
    ) -> Result<(Binding, NvmeBinding), AdmissionError> {
        let (instance, boot) = host
            .shown_instance_and_boot()
            .ok_or(AdmissionError::Instance)?;
        if metadata
            .get("instance-id")
            .map_err(|_| AdmissionError::Instance)?
            .trim()
            != instance
            || assignment.fields().instance != instance
        {
            return Err(AdmissionError::Instance);
        }
        let mut mappings = self.mappings().map_err(|_| AdmissionError::Volume)?;
        mappings
            .check_current(&instance, &boot)
            .map_err(|_| AdmissionError::Binding)?;
        let nvme = mappings.nvme.take().ok_or(AdmissionError::Volume)?;
        let az = || {
            let az = metadata
                .get("placement/availability-zone")
                .map_err(|_| AdmissionError::Az)?;
            let az = az.trim();
            if !is_az(az) {
                return Err(AdmissionError::Az);
            }
            Ok(az.to_owned())
        };
        let reach = crate::bind::identity_reach(nvme.kind, nvme.pci);
        let binding = admission::admit(assignment, &instance, az, (&nvme.volume, reach))?;
        Ok((binding, nvme))
    }
    /// `owner` comes from this preparation's directory check, which found the
    /// directory owned by `owner` with mode 0700 and every ancestor of its path
    /// as given and of its canonical form owned by root or `owner`, each
    /// directory among them with no group or other write bit; the record read
    /// requires a private regular file of that user.
    fn prepare_checked(
        &self,
        owner: u32,
        host: &Host,
        metadata: &dyn Metadata,
        assignment: AuthenticatedAssignment,
    ) -> Result<AttachAuthority, AdmissionError> {
        let (binding, mapped) = self.binding(host, metadata, &assignment)?;
        let a = assignment.fields();
        let key = Key::attachment(a.incarnation);
        let record = admission::validate_record(&binding, key, self.read_local(owner)?)?;
        if self.retained_refusal(owner, &binding, a.incarnation)? {
            return Err(AdmissionError::Retained);
        }
        Ok(AttachAuthority { record, mapped })
    }
}

impl crate::failover::restart::LocalSource for OwnerLock {
    fn local(&self) -> Result<LocalRecord, crate::failover::restart::Local> {
        self.local_where(&|_| Ok(()))
    }

    /// The stored record, with `live` judged between its decode and the read of its refusal marker. The lock looks
    /// the marker up under the stored record's own binding and key incarnation and holds no attachment of the
    /// caller's to compare, so `live` is what ties a retained refusal to the attachment the caller runs for: a
    /// record `live` refuses returns that error with no marker read.
    fn local_where(
        &self,
        live: &dyn Fn(&LocalRecord) -> Result<(), crate::failover::restart::Local>,
    ) -> Result<LocalRecord, crate::failover::restart::Local> {
        use crate::failover::restart::Local;
        let owner = self
            .check_authority_directory()
            .map_err(|_| Local::Unreadable)?;
        match self.read_local(owner) {
            Ok(Some(record)) => {
                let record = record.map_err(Local::Invalid)?;
                live(&record)?;
                if self
                    .retained_refusal(owner, record.binding(), record.pair().key.incarnation())
                    .map_err(|_| Local::Unreadable)?
                {
                    return Err(Local::Retained);
                }
                Ok(record)
            }
            Ok(None) => Err(Local::Absent),
            Err(_) => Err(Local::Unreadable),
        }
    }
}

impl crate::failover::single_reach::HoldSource for OwnerLock {
    fn held(&self, record: &LocalRecord) -> Result<bool, crate::failover::restart::Local> {
        use crate::failover::restart::Local;
        self.stored_identity(record).map_err(|error| match error {
            AdmissionError::Binding => Local::Binding,
            AdmissionError::Record => Local::Absent,
            _ => Local::Unreadable,
        })?;
        self.hold_stands(record)
    }

    fn release_held(&self, record: &LocalRecord) -> Result<(), AdmissionError> {
        self.stored_identity(record)?;
        self.discard_hold(record)
    }
}

/// The owner lock spans the mapping check and local-record write. The records borrow the lock shared, so the fresh
/// path's driver, which borrows the same lock for its life, connects while the records stay in use.
pub struct FreshRecords<'a> {
    pub lock: &'a OwnerLock,
    pub host: &'a Host,
    pub metadata: &'a dyn Metadata,
    pub binding: Binding,
    /// If `record.pair().key` differs from the `key` argument, `persist` returns `AdmissionError::Key` before writing
    /// the record.
    pub key: Key,
}

impl FreshRecords<'_> {
    fn own_record(&self, record: &LocalRecord) -> Result<(), AdmissionError> {
        if record.binding() != &self.binding
            || record.pair().key.incarnation() != self.key.incarnation()
        {
            return Err(AdmissionError::Binding);
        }
        Ok(())
    }
}

impl crate::failover::restart::LocalSource for FreshRecords<'_> {
    fn local(&self) -> Result<LocalRecord, crate::failover::restart::Local> {
        self.local_where(&|_| Ok(()))
    }

    /// The lock's stored record, held to the binding and the key incarnation these records expect ahead of `live`
    /// and of the marker's read: a stored record of another attachment refuses `Binding`, whatever marker that
    /// attachment retained.
    fn local_where(
        &self,
        live: &dyn Fn(&LocalRecord) -> Result<(), crate::failover::restart::Local>,
    ) -> Result<LocalRecord, crate::failover::restart::Local> {
        self.lock.local_where(&|record| {
            self.own_record(record)
                .map_err(|_| crate::failover::restart::Local::Binding)?;
            live(record)
        })
    }
}

impl crate::failover::single_reach::HoldSource for FreshRecords<'_> {
    fn held(&self, record: &LocalRecord) -> Result<bool, crate::failover::restart::Local> {
        self.own_record(record)
            .map_err(|_| crate::failover::restart::Local::Binding)?;
        crate::failover::single_reach::HoldSource::held(self.lock, record)
    }

    fn release_held(&self, record: &LocalRecord) -> Result<(), AdmissionError> {
        self.own_record(record)?;
        crate::failover::single_reach::HoldSource::release_held(self.lock, record)
    }
}

impl crate::failover::fresh::LocalRecords for FreshRecords<'_> {
    /// [`LocalRecords::persist`](crate::failover::fresh::LocalRecords::persist) over the owner lock's state
    /// directory. It holds the holder, the binding and the instance metadata to the host's instance, and the
    /// mappings file to its instance and boot, as the binder stamps them (`Host::shown_instance_and_boot`). Once
    /// the directory check has passed and ahead of its write of the local record, it returns `Instance` where the
    /// host shows no such pair: an ID's file cannot be read, a mount covers its lookup, or the thread's mount table
    /// cannot be read or fails its check. It returns `Retained` for a refused attachment once the checks ahead of its read
    /// of the refusal marker have passed; an earlier error of those checks says nothing of a retained refusal.
    fn persist(
        &mut self,
        holder: &crate::failover::poll::Holder,
        attempt: u32,
        key: Key,
    ) -> Result<LocalRecord, AdmissionError> {
        let owner = self.lock.check_authority_directory()?;
        let (instance, boot) = self
            .host
            .shown_instance_and_boot()
            .ok_or(AdmissionError::Instance)?;
        if instance != holder.instance.as_str()
            || self.binding.instance != instance
            || self.binding.volume != holder.volume.as_str()
        {
            return Err(AdmissionError::Binding);
        }
        if self
            .metadata
            .get("instance-id")
            .map_err(|error| AdmissionError::Metadata(super::metadata::fault(&error)))?
            .trim()
            != instance
        {
            return Err(AdmissionError::Instance);
        }
        let mappings = self.lock.mappings().map_err(|_| AdmissionError::Volume)?;
        mappings
            .check_current(&instance, &boot)
            .map_err(|_| AdmissionError::Binding)?;
        let mapped = mappings.nvme.as_ref().ok_or(AdmissionError::Volume)?;
        if mapped.volume != self.binding.volume {
            return Err(AdmissionError::Volume);
        }
        attached(mapped)?;
        if self
            .lock
            .retained_refusal(owner, &self.binding, self.key.incarnation())?
        {
            return Err(AdmissionError::Retained);
        }
        let record = admission::fresh(
            self.binding.clone(),
            self.key,
            attempt,
            || self.lock.read_local(owner),
            || host_id_draw(crate::entropy::os_entropy),
        )?;
        if record.pair().key != key {
            return Err(AdmissionError::Key);
        }
        self.lock.write_local(&record)?;
        Ok(record)
    }

    fn retain_refusal(&mut self, record: &LocalRecord) -> Result<(), AdmissionError> {
        if record.binding() != &self.binding
            || record.pair().key.incarnation() != self.key.incarnation()
        {
            return Err(AdmissionError::Binding);
        }
        let name = refusal_name(record.binding(), record.pair().key.incarnation());
        let stands = || {
            let owner = self.lock.check_authority_directory()?;
            self.lock
                .retained_refusal(owner, record.binding(), record.pair().key.incarnation())
        };
        let write = || self.lock.write_record_file(&name, record);
        let mut retained = stands().and_then(|_| write());
        // The rename makes a marker visible ahead of the directory open and sync, either of which can fail the
        // write. After `stands()` confirms the marker, the retry proceeds directly to `write()`, and `retained`
        // keeps the first attempt's error when that write fails.
        if retained.is_err() && stands() == Ok(true) {
            retained = write().or(retained);
        }
        // The cleanup acts in the directory the lock holds, also where the directory check refused the path, and
        // an absent record counts as removed only behind that directory's sync.
        if retained.is_err() {
            Mappings::remove_in(self.lock.directory(), OsStr::new(AUTHORITY_NAME))
                .map_err(|error| unwritten(AUTHORITY_NAME, LocalStep::Removal, &error))?;
        }
        retained
    }
}

impl crate::failover::single_reach::HoldRecords for FreshRecords<'_> {
    fn hold(&mut self, record: &LocalRecord) -> Result<(), AdmissionError> {
        self.own_record(record)?;
        self.lock.write_hold(record)
    }

    fn release_hold(&mut self, record: &LocalRecord) -> Result<(), AdmissionError> {
        crate::failover::single_reach::HoldSource::release_held(self, record)
    }
}
