//! Cell commands check the recorded EBS volume against the admitted serial through the owner lock, and name the volume by its serial in each resolution and bind request.
//!
//! A release runs the product's release on a copy of the admitted record in a handoff directory of the state directory. One tenure of the state directory's owner lock spans the admission, the product's release and the removal of the cell's record, so the record the product restores and unlinks is the one that tenure admitted. `Restoring` carries that release's writes. It limits them to the admitted record's address and to that record's `driver_override` values, and writes the saved `driver_override` of a controller on the kernel driver only when the admitted serial resolves to the recorded address and namespace: at one read for a controller it found there; for a controller it bound itself, at a first read whatever time its caller gives, and at a later read inside that time.
//!
//! - HANDOFF-DIRECTORY: `handed` opens the created `HANDOFF` directory once. The copy write, product release, and cleanup resolve file names relative to that descriptor.

use std::cell::Cell;
use std::ffi::CStr;
use std::fs::{self, DirBuilder, File, OpenOptions};
use std::io;
use std::net::Ipv4Addr;
use std::os::fd::AsRawFd;
use std::os::unix::ffi::OsStrExt;
use std::os::unix::fs::{DirBuilderExt, MetadataExt, OpenOptionsExt};
use std::path::{Path, PathBuf};
use std::sync::MutexGuard;
use std::time::{Duration, Instant};

use super::super::super::disk::{SpdkAttachError, SpdkConfig, SpdkDisk};
use super::measure::{
    Ahead, CONTROLLERS, Left, MODEL_OR_PAIR, NO_END, NODE_POLL, Unlocated, marked,
};
use super::owner::{Refused, mount_root};
use super::record::Binding;
use super::state;
use super::tools::sha256_of;
use crate::bind::{
    self, BindError, BindRequest, Controller, IdentityError, Mappings, MappingsError, NvmeBinding,
    VfioPosture, WcManifest, serial_of,
};
pub(crate) use crate::bind::{Kernel, Started, SysfsKernel};
use crate::failover::evidence::Pair;
use crate::native::ArenaRegistration;
use crate::storage::recovery::{Area, AreaRefusal};
use crate::storage::test_platform::TestPlatform;
use crate::storage::{AttachFacts, Crc32c, PersistenceProfile, ReservationLimits, Storage};

pub(crate) fn kinds_subcommand(_: super::subcommands::Kinds) -> ! {
    super::said::entered();
    super::said::written(&super::subcommands::list());
    std::process::exit(super::subcommands::LISTED)
}

/// `by_kind` returns the EBS binder for every workload kind. Its `attached` method checks the requested kind against `KIND` and reports the requested name on mismatch.
pub(crate) fn by_kind(
    _: &dyn Fn(&str) -> Option<std::ffi::OsString>,
    _: &str,
    binder: Binder,
) -> Result<Box<dyn super::measure::Steps>, String> {
    Ok(Box::new(binder))
}

pub(crate) fn labelled(_: &dyn Fn(&str) -> Option<std::ffi::OsString>) {}

/// `quiet` is the read of the stop mark ahead of an environment. The start commit holds no proof of a quiet controller, so the start form's read is [`marked`]'s whole, and a mark of this boot refuses the start.
pub(crate) fn quiet(_: &Host, _: &Recorded, state: &Path, boot: &str) -> Result<(), String> {
    marked(state, boot)
}

pub(crate) fn claimed(_: &Host, _: &Recorded) -> Result<(), Refused> {
    Ok(())
}

pub(crate) const KIND: &str = "ebs";
const KERNEL_DRIVER: &str = "nvme";
const MANIFEST_BYTES: u64 = 1 << 20;
pub(crate) const HANDOFF: &str = "cell-release";
const HANDOFF_ENTRIES: [&CStr; 3] = [c"mappings", c"mappings.tmp", c"bind.lock"];
/// `discarded` renames the mappings file to `DISCARD` in the state directory.
pub(crate) const DISCARD: &str = "cell-discard";
/// Commands holding the owner lock report `DISCARD_HELD` when they leave an entry at `DISCARD`.
const DISCARD_HELD: &str = "cell-discard holds an entry: with no command of the cell running, move it to a free name outside the state directory, leave the mappings file where one stands, and run the command again";
/// The refusal's words for a record whose stored boot ID `boot_id` rejects. A record of another boot stores a well-formed ID.
const UNFORMED_BOOT: &str = "a stored boot ID that is empty or malformed";
/// The refusal's words for a record whose stored instance ID `instance_id` rejects.
const UNFORMED_INSTANCE: &str = "a stored instance ID that is empty or malformed";

#[derive(Debug)]
pub(crate) struct OwnerLock(pub(crate) bind::OwnerLock);

#[derive(Debug, Clone)]
pub(crate) struct Host(pub(crate) bind::Host);

/// `Recorded` holds the volume section of a mappings record beside the whole record it was read from or written in. Two values are equal only where their whole records are, so a record admitted against an earlier `Recorded` is that record in every section.
#[derive(Debug, Clone, PartialEq, Eq)]
pub(crate) struct Recorded {
    nvme: NvmeBinding,
    serial: String,
    whole: Mappings,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub(crate) struct Resolved(Controller);

#[derive(Debug, Clone, PartialEq, Eq)]
pub(crate) struct Manifest {
    wc: WcManifest,
    sha256: String,
}

#[derive(Debug, Clone)]
pub(crate) struct Binder {
    host: Host,
    state_dir: PathBuf,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub(crate) struct Unbound {
    pub(crate) why: String,
    pub(crate) unrestored: bool,
    pub(crate) manifest: bool,
}

pub(crate) fn attached(kind: &str) -> Result<(), String> {
    match kind == KIND {
        true => Ok(()),
        false => Err(format!(
            "kind {kind}: the measure command attaches {KIND} alone"
        )),
    }
}

pub(crate) fn without_eni(var: &dyn Fn(&str) -> Option<std::ffi::OsString>) -> Result<(), String> {
    match var("KESTRIKE_CELL_ENI") {
        None => Ok(()),
        Some(_) => Err("KESTRIKE_CELL_ENI: the measure command binds no ENI".to_owned()),
    }
}

fn lower_hex(text: &str) -> bool {
    (text.bytes()).all(|byte| byte.is_ascii_digit() || (b'a'..=b'f').contains(&byte))
}

fn instance_id(text: &str) -> bool {
    (text.strip_prefix("i-"))
        .is_some_and(|digits| matches!(digits.len(), 8 | 17) && lower_hex(digits))
}

pub(crate) fn boot_id(text: &str) -> bool {
    let mut groups = text.split('-');
    let formed = |width: usize| {
        (groups.next()).is_some_and(|group| group.len() == width && lower_hex(group))
    };
    [8, 4, 4, 4, 12].into_iter().all(formed) && groups.next().is_none()
}

impl OwnerLock {
    /// While holding the lock on `state`, `acquire` attempts to restore `DISCARD` to the mappings name if `DISCARD` decodes as a mappings record. If both names are occupied, `acquire` preserves both entries.
    ///
    /// # Errors
    ///
    /// `acquire` returns the lock's error. For a restore error other than `NotFound` or `AlreadyExists`, it drops the lock and returns that error.
    pub(crate) fn acquire(state: &Path) -> io::Result<Self> {
        let lock = bind::OwnerLock::acquire(state).map(Self)?;
        let dir = held_state(&lock);
        let (named, moved) = (bind::mappings_path(&dir), dir.join(DISCARD));
        let Ok((held, Ok(_))) = parked(&moved) else {
            return Ok(lock);
        };
        #[cfg(test)]
        handing(Handing::Read);
        match back(&held, &moved, &named) {
            Back::Returned | Back::Taken => Ok(lock),
            Back::Unmoved(error) if error.kind() == io::ErrorKind::NotFound => Ok(lock),
            Back::Unmoved(error) | Back::Unconfirmed(error) => Err(error),
            Back::Foreign => {
                let foreign = format!("another entry took {DISCARD} behind its read");
                Err(io::Error::other(foreign))
            }
            Back::Replaced => {
                let replaced = "another entry took the mappings name behind the return from";
                Err(io::Error::other(format!("{replaced} {DISCARD}")))
            }
        }
    }
}

impl Host {
    pub(crate) fn system() -> Self {
        Self(bind::Host::system())
    }

    pub(crate) fn sys(&self) -> &Path {
        &self.0.sys
    }

    pub(crate) fn dev(&self) -> &Path {
        &self.0.dev
    }

    pub(crate) fn instance_and_boot(&self) -> Option<(String, String)> {
        let (instance, boot) = self.0.shown_instance_and_boot()?;
        (instance_id(&instance) && boot_id(&boot)).then_some((instance, boot))
    }

    pub(crate) fn in_initial_pid_namespace(&self) -> io::Result<bool> {
        self.0.in_initial_pid_namespace()
    }

    pub(crate) fn on_kernel(&self, bdf: &str) -> bool {
        self.0.driver(bdf).as_deref() == Some(KERNEL_DRIVER)
    }

    pub(crate) fn on_vfio(&self, bdf: &str) -> bool {
        self.0.driver(bdf).as_deref() == Some(bind::VFIO)
    }

    /// `holds` returns `true` when the serial of `record` resolves to the address in `record` with the recorded namespace number, sector size and capacity.
    fn holds(&self, record: &Recorded) -> bool {
        (self.resolved(record.serial())).is_ok_and(|live| live.sits_at(record))
    }

    pub(crate) fn resolved(&self, serial: &str) -> Result<Resolved, String> {
        (self.0.resolve(serial))
            .map(Resolved)
            .map_err(|error| format!("{error:?}"))
    }

    pub(crate) fn untyped_identity(&self) -> Option<(&'static str, (u16, u16))> {
        let expected = self.0.controller_identity();
        Some((expected.model, expected.pci))
    }

    pub(crate) fn located(&self, serial: &str) -> Result<Resolved, Unlocated> {
        self.0.resolve(serial).map(Resolved).map_err(|error| {
            let unread = match &error {
                IdentityError::NotFound => Some(CONTROLLERS),
                IdentityError::NotEbs => Some(MODEL_OR_PAIR),
                IdentityError::Attribute(name) => Some(*name),
                _ => None,
            };
            Unlocated {
                answer: format!("{error:?}"),
                absent: matches!(error, IdentityError::Namespaces(0)),
                unread: unread.map(str::to_owned),
            }
        })
    }

    fn shown(&self, serial: &str) -> Result<Option<Resolved>, IdentityError> {
        match self.0.resolve(serial) {
            Err(IdentityError::NotFound) => Ok(None),
            found => found.map(|controller| Some(Resolved(controller))),
        }
    }
}

#[inline(always)]
pub(crate) fn attach<'l>(
    host: &Host,
    lock: &'l OwnerLock,
    registration: &mut ArenaRegistration<'_>,
    config: SpdkConfig,
    own: Pair,
    limits: ReservationLimits,
) -> Result<SpdkDisk<'l>, SpdkAttachError> {
    SpdkDisk::attach_qualification(&host.0, &lock.0, registration, config, own, limits)
}

pub(crate) fn authority_pair(authority: &crate::storage::ServingAuthority) -> Option<Pair> {
    let _ = authority;
    Some(crate::storage::gate_fixture::own())
}

type Seal = Crc32c;

pub(crate) fn seal(storage: &Storage<TestPlatform>) -> Option<Seal> {
    let _ = storage;
    Some(Crc32c::detect())
}

pub(crate) fn area(
    profile: PersistenceProfile,
    units: u64,
    facts: &AttachFacts,
) -> Result<Area, AreaRefusal> {
    let _ = facts;
    Area::new(profile, units)
}

/// The authority a cold open attaches under, which carries `layout` to the attach in a tree whose attach binds a layout.
pub(crate) fn cold_authority(
    authority: crate::storage::ServingAuthority,
    layout: crate::failover::records::Layout,
) -> crate::storage::ServingAuthority {
    let _ = layout;
    authority
}

pub(crate) fn generation_wait(authority: &crate::storage::ServingAuthority) -> std::time::Duration {
    let _ = authority;
    std::time::Duration::ZERO
}

#[cfg(test)]
pub(crate) fn warm_sourced(authority: &crate::storage::ServingAuthority) -> bool {
    let _ = authority;
    false
}

/// One try at the capture mutex for a membership change, with a poisoned mutex settled.
pub(crate) fn membership(
    storage: &Storage<TestPlatform>,
) -> Result<MutexGuard<'_, crate::storage::recovery::Capture>, crate::storage::GateError> {
    storage.pool().capture_membership_lock()
}

pub(crate) fn joined(volume: &mut crate::storage::VolumeConfig, join: u32) -> Result<(), String> {
    let _ = volume;
    match join {
        0 => Ok(()),
        _ => Err("write_join: the start form joins no checkpoint units".to_owned()),
    }
}

pub(crate) fn joins(join: u32) -> bool {
    join == 0
}

#[cfg(test)]
pub(crate) fn watermarks(
    low_units: u64,
    min_free_slots: usize,
    retired_units: u64,
) -> crate::storage::VolumeWatermarks {
    crate::storage::VolumeWatermarks {
        low_units,
        min_free_slots,
        retired_units,
    }
}

/// The limits of a suffix log that a case opens: the four values given, which are the members the start commit's limits hold, with `flush_ns` in that type's `u64`.
#[cfg(test)]
pub(crate) fn suffix_limits(
    flush_ns: u32,
    queue_blocks: usize,
    oldest_ns: u64,
    uncertified: u64,
) -> crate::storage::recovery::suffix::SuffixLimits {
    crate::storage::recovery::suffix::SuffixLimits {
        flush_ns: u64::from(flush_ns),
        queue_blocks,
        oldest_ns,
        uncertified,
    }
}

pub(crate) fn checkpoint_run<P: crate::storage::Platform, D: crate::storage::Disk>(
    volume: &crate::storage::Volume<'_, '_, P, D>,
) -> u32 {
    let _ = volume;
    1
}

pub(crate) fn stage_run<P: crate::storage::Platform, D: crate::storage::Disk>(
    volume: &mut crate::storage::Volume<'_, '_, P, D>,
    possible: &crate::storage::checkpoint::PossiblyNamed,
    stage: &mut crate::storage::checkpoint::StagedCheckpoint,
    (unit, count): (u32, u32),
) -> Result<(), crate::storage::UnitRefused> {
    match count {
        1 => volume.stage_unit_write(possible, stage, unit),
        _ => Err(crate::storage::UnitRefused::Range),
    }
}

pub(crate) fn run_written(slot: u32, unit: u32, count: u32) -> crate::storage::UnitDone {
    let _ = count;
    crate::storage::UnitDone::Written { slot, unit }
}

pub(crate) fn payload_written(report: &crate::storage::VolumeReport) -> (u64, u64) {
    (report.writes_submitted, report.writes_submitted)
}

macro_rules! forward_single_reach {
    () => {};
}
pub(crate) use forward_single_reach;

/// `Capped`'s `Disk` impl in `cell/cap.rs` invokes `forward_write_list!`.
macro_rules! forward_write_list {
    () => {};
}
pub(crate) use forward_write_list;

/// `Dry`'s `Disk` impl in `cell/shape.rs` invokes `dry_ring!`.
macro_rules! dry_ring {
    () => {};
}
pub(crate) use dry_ring;

macro_rules! forward_reaping_pick {
    () => {};
}
pub(crate) use forward_reaping_pick;

#[cfg(test)]
macro_rules! refusal_cases {
    ($($case:item)*) => {};
}
#[cfg(test)]
pub(crate) use refusal_cases;

/// `volume_alone` returns the volume entry of a record that holds one, holds no ENI entry, and was bound from the kernel driver `nvme`.
fn volume_alone(mappings: &Mappings) -> Result<&NvmeBinding, String> {
    if mappings.eni.is_some() {
        return Err("the mappings file records an ENI".to_owned());
    }
    let nvme = (mappings.nvme.as_ref()).ok_or("the mappings file records no volume")?;
    if nvme.original_driver != KERNEL_DRIVER {
        return Err("the mappings file records another original driver than nvme".to_owned());
    }
    Ok(nvme)
}

fn standing(
    mappings: &Mappings,
    check: Result<(), MappingsError>,
) -> Result<(Recorded, bool), String> {
    let nvme = volume_alone(mappings)?;
    let serial = serial_of(&nvme.volume).ok_or("the mappings file records no volume ID")?;
    let recorded = Recorded {
        nvme: nvme.clone(),
        serial,
        whole: mappings.clone(),
    };
    match check {
        Ok(()) => Ok((recorded, true)),
        Err(MappingsError::Boot) if boot_id(&mappings.boot) => Ok((recorded, false)),
        Err(MappingsError::Boot) => Err(format!("the mappings file: {UNFORMED_BOOT}")),
        Err(error) => Err(format!("the mappings file: {error:?}")),
    }
}

pub(crate) fn held(
    lock: &OwnerLock,
    (instance, boot): (&str, &str),
) -> Result<Option<(Recorded, bool)>, String> {
    let mappings = match lock.0.mappings() {
        Ok(mappings) => mappings,
        Err(MappingsError::Io(error)) if error.kind() == io::ErrorKind::NotFound => {
            let parked = |refused| format!("the mappings file: no file, and {refused}");
            return discard_vacant(lock).map(|()| None).map_err(parked);
        }
        Err(error) => return Err(format!("the mappings file: {error:?}")),
    };
    let check = mappings.check_current(instance, boot);
    standing(&mappings, check).map(Some)
}

fn admitted_record(
    lock: &OwnerLock,
    (instance, boot): (&str, &str),
    serial: &str,
    whole: Option<&Recorded>,
) -> Result<(Mappings, Recorded), Refused> {
    let mappings = lock.0.mappings().map_err(|_| Refused::new("mappings"))?;
    let check = mappings.check_current(instance, boot);
    match standing(&mappings, check) {
        Ok((nvme, true))
            if nvme.serial() == serial && whole.is_none_or(|expected| *expected == nvme) =>
        {
            Ok((mappings, nvme))
        }
        Ok((_, true)) => Err(Refused::new("mappings-volume")),
        _ => Err(Refused::new("mappings")),
    }
}

pub(crate) fn admitted_volume(
    lock: &OwnerLock,
    pair: (&str, &str),
    serial: &str,
    whole: Option<&Recorded>,
) -> Result<Recorded, Refused> {
    admitted_record(lock, pair, serial, whole).map(|(_, nvme)| nvme)
}

/// `Handing` identifies the release's test-hook checkpoints.
#[cfg(test)]
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) enum Handing {
    /// `release_under` reaches `Checked` after its check of the owner lock's path and before its read of the stop mark.
    Checked,
    /// `handed` reaches `Created` after creating `HANDOFF` and before opening it.
    Created,
    /// `handed` reaches `Held` before writing the mappings file.
    Held,
    /// `discarded` reaches `Moved` after renaming the mappings file to `DISCARD` and before reading the renamed file.
    Moved,
    /// `discarded` reaches `Read` after reading the entry at `DISCARD` and before the next rename or unlink.
    Read,
    /// `back` reaches `Returned` after renaming `DISCARD` to the mappings name and before reading the entry at that name.
    Returned,
}

#[cfg(test)]
type HandingHook = Box<dyn FnMut(Handing)>;

#[cfg(test)]
thread_local! {
    pub(crate) static HANDING: std::cell::RefCell<Option<HandingHook>> =
        const { std::cell::RefCell::new(None) };
}

/// `state` identifies the parent state directory; `dir` identifies the opened `HANDOFF` directory within it.
///
/// While `dir` remains open, the path from `anchored` identifies the same directory even if its `HANDOFF` entry is renamed or replaced.
pub(crate) struct Handoff {
    state: File,
    dir: File,
}

fn descriptor_path(file: &File) -> PathBuf {
    PathBuf::from(format!("/proc/thread-self/fd/{}", file.as_raw_fd()))
}

impl Handoff {
    pub(crate) fn anchored(&self) -> PathBuf {
        descriptor_path(&self.dir)
    }
}

fn handoff_cleared(handoff: &Handoff) -> io::Result<()> {
    handoff_cleared_with(&handoff.state, &handoff.dir, &mount_root)
}

/// `handoff_opened` looks up `HANDOFF` relative to `state`'s descriptor, returns `None` if the entry is missing, and rejects a symbolic link at that name.
///
/// # Errors
///
/// `handoff_opened` returns `NotADirectory` for a symbolic link or other non-directory entry and propagates remaining open errors.
pub(crate) fn handoff_opened(state: &File) -> io::Result<Option<File>> {
    let flags = libc::O_DIRECTORY | libc::O_NOFOLLOW;
    let name = descriptor_path(state).join(HANDOFF);
    match OpenOptions::new().read(true).custom_flags(flags).open(name) {
        Ok(dir) => Ok(Some(dir)),
        Err(error) if error.kind() == io::ErrorKind::NotFound => Ok(None),
        Err(error) if error.raw_os_error() == Some(libc::ELOOP) => {
            Err(io::ErrorKind::NotADirectory.into())
        }
        Err(error) => Err(error),
    }
}

pub(crate) fn private_to(meta: &fs::Metadata, owner: u32) -> bool {
    (meta.uid() == 0 || meta.uid() == owner) && meta.mode() & 0o022 == 0
}

fn mount_of(file: &File) -> io::Result<u64> {
    let mut found = std::mem::MaybeUninit::<libc::statx>::zeroed();
    let flags = libc::AT_EMPTY_PATH | libc::AT_STATX_DONT_SYNC;
    let (fd, mask) = (file.as_raw_fd(), libc::STATX_MNT_ID);
    // SAFETY: the path is a NUL-terminated empty string, `file` keeps its descriptor open across the call, and `found` is writable for one `statx` record.
    if unsafe { libc::statx(fd, c"".as_ptr(), flags, mask, found.as_mut_ptr()) } != 0 {
        return Err(io::Error::last_os_error());
    }
    // SAFETY: all-zero bytes are a valid `statx` record, so the zeroed record is initialized whether or not the call wrote to it.
    let found = unsafe { found.assume_init() };
    match found.stx_mask & mask != 0 {
        true => Ok(found.stx_mnt_id),
        false => Err(io::ErrorKind::Unsupported.into()),
    }
}

fn handoff_own(meta: &fs::Metadata) -> bool {
    // SAFETY: The `geteuid` contract permits an unconditional call.
    let user = unsafe { libc::geteuid() };
    meta.uid() == user && meta.mode() & 0o7777 == 0o700
}

fn handoff_admitted(state: &File, dir: &File) -> io::Result<()> {
    let (held, made) = (state.metadata()?, dir.metadata()?);
    if !(private_to(&made, held.uid()) && handoff_own(&made)) {
        return Err(io::ErrorKind::PermissionDenied.into());
    }
    if mount_of(state)? != mount_of(dir)? {
        return Err(io::ErrorKind::ResourceBusy.into());
    }
    if let Some(entry) = fs::read_dir(descriptor_path(dir))?.next() {
        entry?;
        return Err(io::ErrorKind::DirectoryNotEmpty.into());
    }
    Ok(())
}

/// `handoff_cleared_with` validates `dir` and all its entries before the first unlink. Validation requires mode 0700, ownership by the effective UID, and a directory distinct from any mount root. Each entry must have a name in `HANDOFF_ENTRIES` and a type other than directory. A validation error leaves every entry in place.
///
/// HANDOFF-DIRECTORY: `handoff_cleared_with` unlinks entries through `dir`'s descriptor, then removes `HANDOFF` from `state`'s directory only if its device and inode match those of `dir`.
///
/// # Errors
///
/// `handoff_cleared_with` returns `AlreadyExists` and keeps the entry when `HANDOFF` has another device or inode than `dir`. It returns `NotFound` when `HANDOFF` is missing while `dir` keeps a link.
pub(crate) fn handoff_cleared_with(
    state: &File,
    dir: &File,
    mounted: &dyn Fn(&File) -> io::Result<bool>,
) -> io::Result<()> {
    let meta = dir.metadata()?;
    if !handoff_own(&meta) {
        return Err(io::ErrorKind::PermissionDenied.into());
    }
    if mounted(dir)? {
        return Err(io::ErrorKind::ResourceBusy.into());
    }
    let mut names = Vec::new();
    for entry in fs::read_dir(descriptor_path(dir))? {
        let entry = entry?;
        let name = entry.file_name();
        let own = |own: &&&CStr| own.to_bytes() == name.as_bytes();
        let Some(own) = HANDOFF_ENTRIES.iter().find(own) else {
            return Err(io::ErrorKind::DirectoryNotEmpty.into());
        };
        if entry.file_type()?.is_dir() {
            return Err(io::ErrorKind::IsADirectory.into());
        }
        names.push(*own);
    }
    for name in names {
        // SAFETY: `name` is a NUL-terminated constant, and `dir` holds the directory's descriptor open across the call.
        if unsafe { libc::unlinkat(dir.as_raw_fd(), name.as_ptr(), 0) } != 0 {
            return Err(io::Error::last_os_error());
        }
    }
    let name = descriptor_path(state).join(HANDOFF);
    match fs::symlink_metadata(&name) {
        Ok(named) if (named.dev(), named.ino()) == (meta.dev(), meta.ino()) => {}
        Ok(_) => return Err(io::ErrorKind::AlreadyExists.into()),
        Err(error) if error.kind() == io::ErrorKind::NotFound => {
            return match dir.metadata()?.nlink() {
                0 => Ok(()),
                _ => Err(error),
            };
        }
        Err(error) => return Err(error),
    }
    match fs::remove_dir(&name) {
        Err(error) if error.kind() != io::ErrorKind::NotFound => Err(error),
        _ => Ok(()),
    }
}

/// `discarded` moves the mappings file of the state directory `lock` holds to `DISCARD` and reads the entry at `DISCARD` through one descriptor. It calls `record_discarded` only when the mappings read from `DISCARD` equal `record` and `DISCARD` still names the file read. If the name check finds a different entry or fails, `discarded` returns an error immediately. If the entry reads as another record or is unread, or `record_discarded` fails, `discarded` attempts to restore the mappings name through `back`.
///
/// # Errors
///
/// If the first `state::aside` call returns `AlreadyExists`, `discarded` reports that `DISCARD` holds an entry. For every other error from that call, `discarded` reports the mappings file as unread and includes the `MappingsError::Io` diagnostic.
fn discarded(lock: &OwnerLock, record: &Mappings) -> Result<(), String> {
    let dir = held_state(lock);
    let (named, moved) = (bind::mappings_path(&dir), dir.join(DISCARD));
    match state::aside(&named, &moved) {
        Ok(()) => {}
        Err(error) if error.kind() == io::ErrorKind::AlreadyExists => {
            return Err(format!("the mappings file: {DISCARD_HELD}"));
        }
        Err(error) => {
            let unread = MappingsError::Io(error);
            return Err(format!("the mappings file: unread, {unread:?}"));
        }
    }
    #[cfg(test)]
    handing(Handing::Moved);
    let read = parked(&moved);
    #[cfg(test)]
    handing(Handing::Read);
    let kind = |error: &io::Error| format!("{:?}", error.kind());
    let (held, refused) = match read {
        Ok((held, Ok(standing))) if standing == *record => match names(&moved, &held) {
            Ok(true) => match record_discarded(lock) {
                Ok(()) => return Ok(()),
                Err(error) => (held, format!("the mappings file: {}", kind(&error))),
            },
            Ok(false) => {
                let other = "holds another entry than the record read";
                return Err(format!("the mappings file: {DISCARD} {other}"));
            }
            Err(error) => {
                let unread = "is unread behind the record's read";
                let unread = format!("{DISCARD} {unread}: {}", kind(&error));
                return Err(format!("the mappings file: {unread}"));
            }
        },
        Ok((held, Ok(_))) => (held, "the mappings file: mappings-replaced".to_owned()),
        Ok((held, Err(error))) => (held, format!("the mappings file: unread, {error:?}")),
        Err(error) => {
            let unread = MappingsError::Io(error);
            let untried = format!("no return from {DISCARD} was tried");
            return Err(format!("the mappings file: unread, {unread:?}; {untried}"));
        }
    };
    let left = match back(&held, &moved, &named) {
        Back::Returned => return Err(refused),
        Back::Unmoved(error) if error.kind() == io::ErrorKind::NotFound => return Err(refused),
        Back::Taken => {
            format!("the mappings name holds a later entry, and the entry read stays at {DISCARD}")
        }
        Back::Unmoved(error) => {
            let failed = "to the mappings name failed";
            format!("the return from {DISCARD} {failed}: {}", kind(&error))
        }
        Back::Foreign => {
            format!("another entry took {DISCARD} behind the read and stands there")
        }
        Back::Replaced => {
            let replaced = "another entry took the mappings name behind the return from";
            format!("{replaced} {DISCARD} and stands there")
        }
        Back::Unconfirmed(error) => {
            let unconfirmed = "the return to the mappings name is unconfirmed";
            format!("{unconfirmed}: {}", kind(&error))
        }
    };
    Err(format!("{refused}; {left}"))
}

fn parked(moved: &Path) -> io::Result<(File, Result<Mappings, MappingsError>)> {
    use std::io::Read;
    let flags = libc::O_PATH | libc::O_NOFOLLOW;
    let held = (OpenOptions::new().read(true))
        .custom_flags(flags)
        .open(moved)?;
    let invalid = || MappingsError::Io(io::ErrorKind::InvalidData.into());
    let meta = held.metadata()?;
    if !meta.is_file() || meta.len() > FORMAT_3_BYTES {
        return Ok((held, Err(invalid())));
    }
    let mut text = String::new();
    let opened = (OpenOptions::new().read(true))
        .custom_flags(libc::O_NONBLOCK)
        .open(descriptor_path(&held));
    let read = opened.and_then(|file| file.take(FORMAT_3_BYTES + 1).read_to_string(&mut text));
    let record = match read {
        Ok(read) if read as u64 <= FORMAT_3_BYTES => native(&text),
        Ok(_) => Err(invalid()),
        Err(error) => Err(MappingsError::Io(error)),
    };
    Ok((held, record))
}

fn names(path: &Path, held: &File) -> io::Result<bool> {
    let (named, own) = (fs::symlink_metadata(path)?, held.metadata()?);
    Ok((named.dev(), named.ino()) == (own.dev(), own.ino()))
}

enum Back {
    /// `named` holds the entry and its directory is synced.
    Returned,
    /// An existing entry at `named` blocked the rename.
    Taken,
    /// The read of the entry at `moved`, or the rename to `named`, failed with this error.
    Unmoved(io::Error),
    /// `back` left the entry at `moved` in place because it referred to a different file than `held`.
    Foreign,
    /// After the rename, `named` referred to a different file than `held`, and `back` left that file at `named`.
    Replaced,
    /// After the rename, the read of the entry at `named` or the directory's sync failed with this error.
    Unconfirmed(io::Error),
}

/// `back` renames `moved` to `named` when `moved` and `held` refer to the same file. `Back::Returned` means `back` verified that `named` referred to that file after the rename and synced the parent directory of `named`.
fn back(held: &File, moved: &Path, named: &Path) -> Back {
    match names(moved, held) {
        Ok(true) => {}
        Ok(false) => return Back::Foreign,
        Err(error) => return Back::Unmoved(error),
    }
    match state::aside(moved, named) {
        Ok(()) => {}
        Err(error) if error.kind() == io::ErrorKind::AlreadyExists => return Back::Taken,
        Err(error) => return Back::Unmoved(error),
    }
    #[cfg(test)]
    handing(Handing::Returned);
    match names(named, held) {
        Ok(true) => {}
        Ok(false) => return Back::Replaced,
        Err(error) => return Back::Unconfirmed(error),
    }
    match Mappings::sync_directory_of(named) {
        Ok(()) => Back::Returned,
        Err(error) => Back::Unconfirmed(error),
    }
}

pub(crate) fn discard_vacant(lock: &OwnerLock) -> Result<(), String> {
    match fs::symlink_metadata(held_state(lock).join(DISCARD)) {
        Err(error) if error.kind() == io::ErrorKind::NotFound => Ok(()),
        Ok(_) => Err(DISCARD_HELD.to_owned()),
        Err(error) => Err(format!("{DISCARD} is unread: {:?}", error.kind())),
    }
}

fn handoff_held(lock: &OwnerLock) -> io::Result<Handoff> {
    let state = (OpenOptions::new().read(true))
        .custom_flags(libc::O_DIRECTORY)
        .open(held_state(lock))?;
    if let Some(stale) = handoff_opened(&state)? {
        handoff_cleared_with(&state, &stale, &mount_root)?;
    }
    (DirBuilder::new().mode(0o700)).create(descriptor_path(&state).join(HANDOFF))?;
    #[cfg(test)]
    handing(Handing::Created);
    let dir = handoff_opened(&state)?.ok_or(io::ErrorKind::NotFound)?;
    handoff_admitted(&state, &dir)?;
    #[cfg(test)]
    handing(Handing::Held);
    Ok(Handoff { state, dir })
}

#[cfg(test)]
fn handing(point: Handing) {
    HANDING.with_borrow_mut(|hook| {
        if let Some(hook) = hook {
            hook(point);
        }
    });
}

fn handed(lock: &OwnerLock, record: &Mappings) -> Result<Handoff, String> {
    let kind = |error: io::Error| format!("{:?}", error.kind());
    let handoff = handoff_held(lock).map_err(kind)?;
    let Err(unwritten) = record.write(&bind::mappings_path(&handoff.anchored())) else {
        return Ok(handoff);
    };
    match handoff_cleared(&handoff) {
        Ok(()) => Err(kind(unwritten)),
        Err(left) => Err(format!(
            "{}, and its removal: {}",
            kind(unwritten),
            kind(left)
        )),
    }
}

pub(crate) fn reusable(lock: &OwnerLock, host: &Host, manifest: &Manifest) -> Result<(), String> {
    let mappings = (lock.0.mappings()).map_err(|error| format!("the mappings file: {error:?}"))?;
    if mappings.wc != manifest.wc {
        return Err("the standing binding records another manifest".to_owned());
    }
    (host.0.check_wc(&manifest.wc)).map_err(|error| format!("{error:?}"))
}

pub(crate) fn stale_step(requested_on_kernel: bool, same_volume: bool) -> Binding {
    match requested_on_kernel && same_volume {
        true => Binding::RemoveThenBind,
        false => Binding::Refuse,
    }
}

pub(crate) fn cleared(
    step: Binding,
    lock: &OwnerLock,
    stale: Option<&Recorded>,
) -> Result<(), String> {
    match (step, stale) {
        (Binding::RemoveThenBind, Some(stale)) => discarded(lock, stale.whole()),
        (Binding::RemoveThenBind, None) => Err("the mappings file: no record was read".to_owned()),
        _ => Ok(()),
    }
}

fn owner_ruled(owner: u32) -> bool {
    let overflow = fs::read_to_string("/proc/sys/kernel/overflowuid").ok();
    super::measure::owner_apart(owner, overflow.as_deref())
}

pub(crate) fn prepare_state_dir(state: &Path, owner: u32) -> io::Result<()> {
    if !owner_ruled(owner) {
        return Err(io::ErrorKind::PermissionDenied.into());
    }
    bind::prepare_state_dir(state, owner)
}

/// The keys of a format 3 mappings record that binds a volume alone: the seven head keys, then the seven volume
/// keys.
const FORMAT_3_KEYS: [&str; 14] = [
    "format",
    "instance",
    "boot",
    "wc.kernel",
    "wc.config_sha256",
    "wc.patch",
    "wc.modules",
    "nvme.volume",
    "nvme.bdf",
    "nvme.nsid",
    "nvme.sector_size",
    "nvme.capacity",
    "nvme.original_driver",
    "nvme.original_override",
];

/// The byte bound of a mappings record of format 3: 34 bytes per peer's next hop and 1 MiB for the other lines.
const FORMAT_3_BYTES: u64 = crate::net::MAX_PEERS as u64 * 34 + (1 << 20);

/// A canonical PCI address, `dddd:bb:dd.f` in lowercase hexadecimal with the device below 32 and the function below 8.
fn canonical_bdf(bdf: &str) -> bool {
    let bytes = bdf.as_bytes();
    let hex = |range: std::ops::Range<usize>| {
        (bytes[range].iter()).all(|b| b.is_ascii_digit() || (b'a'..=b'f').contains(b))
    };
    bytes.len() == 12
        && (bytes[4], bytes[7], bytes[10]) == (b':', b':', b'.')
        && hex(0..4)
        && hex(5..7)
        && (b'0'..=b'1').contains(&bytes[8])
        && hex(8..10)
        && (b'0'..=b'7').contains(&bytes[11])
}

/// `format_3_serial` requires exactly one line per key in `FORMAT_3_KEYS` and exactly one `=` per line. `instance` has the form `instance_id` accepts and `boot` the form `boot_id` accepts. `wc.modules` is empty or a `;`-separated list whose every entry `bind::WcModule::parse` accepts, and `nvme.original_driver` equals `KERNEL_DRIVER`. It returns
/// the serial of `nvme.volume`.
fn format_3_serial(text: &str) -> Result<String, String> {
    let refused = |why: String| format!("the mappings record of format 3: {why}");
    let mut values: [Option<&str>; 14] = [None; 14];
    for line in text.lines() {
        let (key, value) =
            (line.split_once('=')).ok_or_else(|| refused("a line with no key".to_owned()))?;
        let at = (FORMAT_3_KEYS.iter().position(|known| *known == key))
            .ok_or_else(|| refused(format!("the key {key}")))?;
        if value.contains('=') || values[at].replace(value).is_some() {
            return Err(refused(format!("the line of {key}")));
        }
    }
    let value = |at: usize| values[at].ok_or_else(|| refused(format!("no {}", FORMAT_3_KEYS[at])));
    let valid = |at: usize, holds: &dyn Fn(&str) -> bool| match value(at)? {
        given if holds(given) => Ok(given),
        given => Err(refused(format!("{}={given}", FORMAT_3_KEYS[at]))),
    };
    valid(0, &|format| format == "3")?;
    valid(1, &instance_id)?;
    valid(2, &boot_id)?;
    (3..6).try_for_each(|at| value(at).map(drop))?;
    let listed = |modules: &str| {
        modules
            .split(';')
            .all(|module| bind::WcModule::parse(module).is_some())
    };
    valid(6, &|modules| modules.is_empty() || listed(modules))?;
    valid(8, &canonical_bdf)?;
    valid(9, &|nsid| nsid.parse::<u32>().is_ok())?;
    valid(10, &|sector| sector.parse::<u32>().is_ok())?;
    valid(11, &|capacity| capacity.parse::<u64>().is_ok())?;
    valid(12, &|driver| driver == KERNEL_DRIVER)?;
    value(13)?;
    serial_of(value(7)?).ok_or_else(|| refused("the volume ID".to_owned()))
}

fn mappings_serial(
    state: &Path,
    admit: impl Fn(&Mappings) -> Result<String, String>,
) -> Result<Option<String>, String> {
    unlocked(state, |path| match Mappings::read_regular(path) {
        Err(MappingsError::Io(error)) if error.kind() == io::ErrorKind::NotFound => Ok(None),
        Err(MappingsError::Version) => {
            let bytes = Mappings::read_bytes(path, FORMAT_3_BYTES, |_| true)
                .map_err(|error| format!("the mappings record: {:?}", error.kind()))?;
            let text = String::from_utf8(bytes).map_err(|_| "the mappings record: UTF-8")?;
            format_3_serial(&text).map(Some)
        }
        Err(error) => Err(format!("the mappings record: {error:?}")),
        Ok(mappings) => admit(&mappings).map(Some),
    })
}

pub(crate) fn unlocked<T>(
    state: &Path,
    read: impl Fn(&Path) -> Result<Option<T>, String>,
) -> Result<Option<T>, String> {
    let (named, moved) = (bind::mappings_path(state), state.join(DISCARD));
    if let Some(found) = read(&named)? {
        return Ok(Some(found));
    }
    let vacant = matches!(fs::symlink_metadata(&named), Err(error) if error.kind() == io::ErrorKind::NotFound);
    if !vacant || matches!(read_whole(&moved), Ok(None)) {
        return Ok(None);
    }
    match read(&moved)? {
        Some(found) => Ok(Some(found)),
        None => read(&named),
    }
}

/// `recorded_serial` returns `Ok(None)` for a missing mappings record of `state`. For a format 3 record it checks the
/// stored boot ID with `boot_id` and the stored instance ID with `instance_id` before `standing`, and returns
/// `Ok(Some(serial))` when both pass and `standing` admits the record. It returns `Err` for every other record.
pub(crate) fn recorded_serial(state: &Path) -> Result<Option<String>, String> {
    mappings_serial(state, |mappings| {
        if !boot_id(&mappings.boot) {
            return Err(format!("the mappings record: {UNFORMED_BOOT}"));
        }
        if !instance_id(&mappings.instance) {
            return Err(format!("the mappings record: {UNFORMED_INSTANCE}"));
        }
        standing(mappings, Ok(())).map(|(recorded, _)| recorded.serial().to_owned())
    })
}

/// `exercise_serial` is the read ahead of the exercise's `fill` and `check`. The start form's record holds no kind, so the read is `recorded_serial`.
pub(crate) fn exercise_serial(state: &Path) -> Result<Option<String>, String> {
    recorded_serial(state)
}

/// `attached_volume` returns `Ok(None)` for every mappings record that `recorded_serial` accepts.
///
/// # Errors
///
/// `attached_volume` returns `Err` for a missing mappings record and for a record that `recorded_serial` refuses.
pub(crate) fn attached_volume(state: &Path) -> Result<Option<String>, String> {
    recorded_serial(state)?.ok_or("the mappings record: none stands")?;
    Ok(None)
}

fn native(text: &str) -> Result<Mappings, MappingsError> {
    parsed(text)
}

/// `parsed` reads `text` with the start commit's `Mappings::read`, which takes a path, since that commit's parser of
/// a text is private to its module. It writes `text` to an anonymous memory file and hands over that file's
/// `/proc/self/fd` path. A failure of the memory file or of the write is `MappingsError::Io`.
fn parsed(text: &str) -> Result<Mappings, MappingsError> {
    use std::io::Write;
    let mut image = super::tools::anonymous(libc::MFD_CLOEXEC).map_err(MappingsError::Io)?;
    (image.write_all(text.as_bytes())).map_err(MappingsError::Io)?;
    Mappings::read(Path::new(&format!("/proc/self/fd/{}", image.as_raw_fd())))
}

const STATED: [&str; 3] = ["nvme.kind=", "nvme.serial=", "nvme.pci="];

/// A format 5 record holds one `MARKS` line for each device it records: `nvme.mark` for its volume and `eni.mark`
/// for its ENI.
const MARKS: [&str; 2] = ["nvme.mark=", "eni.mark="];

/// `stated_whole` returns true where the three values that a format 4 record states for its volume are well formed.
/// `kind` is `ebs`, `nvme` or `hdd`. `serial` is 1 to 20 printable ASCII bytes with no space and no `=`, or `vol`
/// and hexadecimal digits of any count. `pci` is two numbers of four lowercase hexadecimal digits joined by `:`.
fn stated_whole(kind: &str, serial: &str, pci: &str) -> bool {
    let hex = |part: &str| {
        part.len() == 4 && (part.bytes()).all(|byte| matches!(byte, b'0'..=b'9' | b'a'..=b'f'))
    };
    let printable = |byte: u8| (b'!'..=b'~').contains(&byte) && byte != b'=';
    let stated = (1..=20).contains(&serial.len()) && serial.bytes().all(printable);
    matches!(kind, "ebs" | "nvme" | "hdd")
        && (stated || serial_of(serial).as_deref() == Some(serial))
        && (pci.split_once(':')).is_some_and(|(vendor, device)| hex(vendor) && hex(device))
}

/// `format_3_of` rewrites the format 4 record `text` into format 3, the one format that the start commit reads:
/// `format=4` becomes `format=3`, the `STATED` lines go with their line endings, and every other byte stays. Beside
/// the rewritten text it returns the volume's stated kind and serial, or `None` for a record of no volume.
///
/// It returns `None` for the whole where no line reads `format=4`, where a `STATED` line stands twice, where a
/// volume lacks one of the three, where a record of no volume holds one, and where `stated_whole` returns false.
fn format_3_of(text: &str) -> Option<(String, Option<(&str, &str)>)> {
    let at = |line: &str| line.as_ptr().addr() - text.as_ptr().addr();
    let format = (text.lines()).find(|line| matches!(*line, "format=4" | "format=5"))?;
    let version = at(format) + "format=".len();
    let mut stated: [Option<&str>; 3] = [None; 3];
    let mut marks: [Option<&str>; 2] = [None; 2];
    let mut recorded = [false; 2];
    for line in text.lines() {
        let field = STATED.iter().position(|key| line.starts_with(key));
        let device = MARKS.iter().position(|key| line.starts_with(key));
        match (field, device) {
            (Some(field), _) if stated[field].replace(line).is_some() => return None,
            (_, Some(device)) if marks[device].replace(line).is_some() => return None,
            (None, None) => {
                recorded[0] |= line.starts_with("nvme.");
                recorded[1] |= line.starts_with("eni.");
            }
            _ => {}
        }
    }
    let volume = recorded[0];
    for (device, line) in marks.iter().enumerate() {
        let owed = format == "format=5" && recorded[device];
        let mark = line.map(|line| &line[MARKS[device].len()..]);
        let whole = |mark: &str| {
            mark.parse::<u64>()
                .is_ok_and(|read| read.to_string() == mark)
        };
        let held = match mark {
            Some(mark) => owed && whole(mark),
            None => !owed,
        };
        if !held {
            return None;
        }
    }
    let value = |field: usize| stated[field].map(|line| &line[STATED[field].len()..]);
    let fields = match (value(0), value(1), value(2)) {
        (Some(kind), Some(serial), Some(pci)) if volume && stated_whole(kind, serial, pci) => {
            Some((kind, serial))
        }
        (None, None, None) if !volume => None,
        _ => return None,
    };
    let mut cuts = vec![(version, version + 1, "3")];
    for line in stated.into_iter().chain(marks).flatten() {
        let end = at(line) + line.len();
        let ending = match &text[end..] {
            rest if rest.starts_with("\r\n") => 2,
            rest if rest.starts_with('\n') => 1,
            _ => 0,
        };
        cuts.push((at(line), end + ending, ""));
    }
    cuts.sort_unstable();
    let mut restated = String::with_capacity(text.len());
    let mut from = 0;
    for (start, end, with) in cuts {
        restated.push_str(&text[from..start]);
        restated.push_str(with);
        from = end;
    }
    restated.push_str(&text[from..]);
    Some((restated, fields))
}

/// `restated` reads the format 4 record `text` through `format_3_of` and holds the stated kind and serial to the
/// volume that `parsed` returns. It returns `Ok(None)` where `format_3_of` rewrites nothing and where the rewritten
/// text does not parse.
///
/// # Errors
///
/// `restated` returns the refusal of `volume_alone`, and one of its own where the stated kind is not `ebs` or the
/// stated serial is not the one that the record's volume ID gives.
fn restated(text: &str) -> Result<Option<Mappings>, String> {
    let Some((restated, stated)) = format_3_of(text) else {
        return Ok(None);
    };
    let Ok(mappings) = parsed(&restated) else {
        return Ok(None);
    };
    let nvme = volume_alone(&mappings)?;
    if let Some((kind, serial)) = stated {
        if kind != "ebs" {
            return Err("the mappings file records a device of another kind".to_owned());
        }
        if serial_of(&nvme.volume).as_deref() != Some(serial) {
            return Err("the mappings file records a serial of another volume ID".to_owned());
        }
    }
    Ok(Some(mappings))
}

fn read_whole(path: &Path) -> Result<Option<Mappings>, String> {
    let Ok(bytes) = Mappings::read_bytes(path, FORMAT_3_BYTES, |_| true) else {
        return Ok(None);
    };
    let Ok(text) = String::from_utf8(bytes) else {
        return Ok(None);
    };
    match parsed(&text) {
        Err(MappingsError::Version) => restated(&text),
        read => Ok(read.ok()),
    }
}

/// `stop_serial` returns the serial of the mappings record of `state` that reads whole, under any stored boot ID and
/// instance ID. Where that record holds anything but one `ebs` volume bound from the driver `nvme`, `stop_serial`
/// returns a refusal. Where no mappings file stands it reads the record at `DISCARD`, and where no record reads
/// whole it returns `Ok(None)`.
pub(crate) fn stop_serial(state: &Path) -> Result<Option<String>, String> {
    let Some(mappings) = unlocked(state, read_whole)? else {
        return Ok(None);
    };
    let (recorded, _) = standing(&mappings, Ok(()))?;
    Ok(Some(recorded.serial().to_owned()))
}

pub(crate) fn read_bytes(
    path: &Path,
    bound: u64,
    accept: impl FnOnce(&fs::Metadata) -> bool,
) -> io::Result<Vec<u8>> {
    Mappings::read_bytes(path, bound, accept)
}

pub(crate) type Files = Mappings;

pub(crate) fn staging_refused(_error: &io::Error) -> bool {
    false
}

pub(crate) fn staged_record(name: &[u8]) -> Option<&[u8]> {
    name.strip_suffix(b".tmp")
}

pub(crate) fn swept(_name: &[u8]) -> bool {
    false
}

pub(crate) fn install_refused(_error: &io::Error) -> bool {
    false
}

pub(crate) fn installed_unsynced(_error: &io::Error) -> bool {
    false
}

pub(crate) fn records_refused(_panic: &(dyn std::any::Any + Send)) -> bool {
    false
}

/// `stepped` runs `call` as the step `at` of [`written`]. A test build first reads the record writer's script of
/// the calling thread, as the start commit's writer does at each of its own steps: the script's observer runs,
/// the step is recorded as reached with the outcome scripted for this occurrence, and a scripted errno fails
/// the step ahead of `call`. A short outcome panics at every step.
fn stepped<T>(
    _at: bind::record_step::RecordStep,
    call: impl FnOnce() -> io::Result<T>,
) -> io::Result<T> {
    #[cfg(test)]
    {
        let scripted = SCRIPT.with(|script| {
            let mut script = script.borrow_mut();
            let script = script.as_mut()?;
            (script.observe)(_at);
            let next = script.outcomes.iter().position(|(step, _)| *step == _at);
            let outcome = next.map(|next| script.outcomes.remove(next).1);
            script.reached.push((_at, outcome));
            outcome
        });
        match scripted {
            Some(Scripted::Errno(errno)) => return Err(io::Error::from_raw_os_error(errno)),
            Some(Scripted::Short(_)) => panic!("a short outcome is scripted at {_at:?}"),
            Some(Scripted::Pass) | None => {}
        }
    }
    call()
}

/// `Staged` passes each write of the staging file through the step `Write`, so a write of no byte reaches no
/// step, as under the start commit's writer.
struct Staged<'f>(&'f File);

impl io::Write for Staged<'_> {
    fn write(&mut self, bytes: &[u8]) -> io::Result<usize> {
        let mut file = self.0;
        stepped(bind::record_step::RecordStep::Write, || {
            io::Write::write(&mut file, bytes)
        })
    }

    fn flush(&mut self) -> io::Result<()> {
        Ok(())
    }
}

/// `written` writes `bytes` to `path` through the harness's own writer and returns the written file beside the
/// result of the directory's open and sync behind the rename, so the file is handed back also where that
/// result is an error. An outer error precedes a completed rename and hands no file back.
///
/// The writer takes the steps of the start commit's `Mappings::write_kept` in that writer's order and with its
/// mode, but for its unlink and its cleanup. It reaches that writer's first step, `TemporaryUnlink`, for the
/// script's count of a publication's steps alone and unlinks nothing there, so a file of another writer that
/// stands at the staging name ahead of the write is not removed. It creates the staging file at `path` with
/// `.tmp` behind it exclusively: an entry that stands at the staging name refuses the write with
/// `AlreadyExists` and stays, a file that an ended write left there included. It writes the bytes, syncs the
/// file, renames it over `path`, and opens and syncs the directory. Behind a failed write, file sync or rename
/// it unlinks the staging name where one look, with no link followed, reads the device and inode of the file
/// this call created; the look and the unlink are two calls, and an entry that takes the staging name between
/// them is unlinked. Behind the rename it unlinks nothing and takes no look at `path`.
pub(crate) fn written(path: &Path, bytes: &[u8]) -> io::Result<(File, io::Result<()>)> {
    use bind::record_step::RecordStep;
    let mut staging = path.as_os_str().to_owned();
    staging.push(".tmp");
    let staging = PathBuf::from(staging);
    let _ = stepped(RecordStep::TemporaryUnlink, || Ok(()));
    let file = stepped(RecordStep::Create, || {
        OpenOptions::new()
            .write(true)
            .create_new(true)
            .mode(0o600)
            .custom_flags(libc::O_NOFOLLOW)
            .open(&staging)
    })?;
    let renamed = io::Write::write_all(&mut Staged(&file), bytes)
        .and_then(|()| stepped(RecordStep::FileSync, || file.sync_all()))
        .and_then(|()| stepped(RecordStep::Rename, || fs::rename(&staging, path)));
    if let Err(error) = renamed {
        let own = fs::symlink_metadata(&staging).and_then(|entry| Ok((entry, file.metadata()?)));
        if own.is_ok_and(|(entry, own)| (entry.dev(), entry.ino()) == (own.dev(), own.ino())) {
            let _ = fs::remove_file(&staging);
        }
        return Err(error);
    }
    Ok((file, Mappings::sync_directory_of(path)))
}

pub(crate) fn held_state(lock: &OwnerLock) -> PathBuf {
    lock.0.state_dir().to_owned()
}

pub(crate) fn state_held(_lock: Option<&OwnerLock>, _state: &Path) -> Result<(), String> {
    Ok(())
}

pub(crate) fn removed(dir: &Path, name: &str) -> io::Result<()> {
    let path = dir.join(name);
    match Mappings::discard(&path) {
        Err(error) if error.kind() == io::ErrorKind::NotFound => Mappings::sync_directory_of(&path),
        done => done,
    }
}

fn record_discarded(lock: &OwnerLock) -> io::Result<()> {
    Mappings::discard(&lock.0.state_dir().join(DISCARD))
}

pub(crate) fn state_admitted(lock: &OwnerLock) -> Result<(), String> {
    let owner = (lock.0.check_authority_directory()).map_err(|error| format!("{error:?}"))?;
    match state_type(lock.0.state_dir()) {
        Ok(kind) if owner_ruled(owner) && !matches!(kind, libc::TMPFS_MAGIC | RAMFS_MAGIC) => {
            Ok(())
        }
        Ok(_) | Err(_) => Err("StateDirectory".to_owned()),
    }
}

/// The kernel defines `RAMFS_MAGIC` in `include/uapi/linux/magic.h`.
const RAMFS_MAGIC: libc::c_long = 0x8584_58f6;

fn state_type(dir: &Path) -> io::Result<libc::c_long> {
    let flags = libc::O_PATH | libc::O_DIRECTORY | libc::O_NOFOLLOW;
    let held = OpenOptions::new()
        .read(true)
        .custom_flags(flags)
        .open(dir)?;
    #[cfg(test)]
    if let Some((at, answer)) = TYPED.get() {
        let meta = held.metadata()?;
        if at == (meta.dev(), meta.ino()) {
            return answer.map_err(io::Error::from_raw_os_error);
        }
    }
    let mut found = std::mem::MaybeUninit::<libc::statfs>::zeroed();
    // SAFETY: `held` keeps its descriptor open across the call, and `found` is writable for one `statfs` record.
    if unsafe { libc::fstatfs(held.as_raw_fd(), found.as_mut_ptr()) } != 0 {
        return Err(io::Error::last_os_error());
    }
    // SAFETY: `statfs` holds integers alone, so the zeroed record is initialized whatever the call wrote.
    Ok(unsafe { found.assume_init() }.f_type)
}

#[cfg(test)]
type Answer = ((u64, u64), Result<libc::c_long, i32>);

#[cfg(test)]
thread_local! {
    static TYPED: Cell<Option<Answer>> = const { Cell::new(None) };
}

#[cfg(test)]
pub(crate) fn scratch_base(base: PathBuf) -> PathBuf {
    base
}

#[cfg(test)]
pub(crate) struct Roots(());

#[cfg(test)]
pub(crate) fn volatile_at(_root: PathBuf) -> Roots {
    Roots(())
}

#[cfg(test)]
pub(crate) struct Typed(());

#[cfg(test)]
impl Drop for Typed {
    fn drop(&mut self) {
        TYPED.set(None);
    }
}

#[cfg(test)]
pub(crate) fn typed_as(dir: &Path, answer: Result<libc::c_long, i32>) -> Typed {
    let meta = fs::metadata(dir).unwrap();
    TYPED.set(Some(((meta.dev(), meta.ino()), answer)));
    Typed(())
}

/// [`spawn_quiet`] is the one constructor of a `Quiet`, so a borrow of one shows that its lender holds the spawn guard.
pub(crate) struct Quiet {
    _spawn_guard: MutexGuard<'static, u32>,
}

/// The returned `Quiet` holds the spawn guard until drop. Drop it before calling another function that acquires the guard.
#[must_use = "the spawn guard ends where this value drops"]
pub(crate) fn spawn_quiet() -> Quiet {
    Quiet {
        _spawn_guard: bind::fixture::spawn_quiet(),
    }
}

/// The `Quiet` borrow keeps the spawn guard live throughout `command.spawn()`.
pub(crate) fn spawned(
    _quiet: &mut Quiet,
    command: &mut std::process::Command,
) -> io::Result<std::process::Child> {
    command.spawn()
}

/// The `Quiet` borrow keeps the spawn guard live throughout `libc::unshare(flags)`.
///
/// # Safety
///
/// On success with `CLONE_FILES`, the calling thread uses a private descriptor table. The same descriptor number can then identify different open files on different threads. Owners and borrowers must use each descriptor in the table containing its entry; owners must close it in that table. The caller is responsible for the effect of every other flag in `flags` on the calling thread.
#[cfg(test)]
#[must_use = "a result other than 0 is a refused call"]
pub(crate) unsafe fn unshared(_quiet: &mut Quiet, flags: libc::c_int) -> libc::c_int {
    // SAFETY: The caller's contract covers the effect of `flags` on this thread.
    unsafe { libc::unshare(flags) }
}

/// `serial_admitted` is the volume ID rule: the start form's measure command has the EBS kind alone.
pub(crate) fn serial_admitted(serial: &str) -> bool {
    bind::is_volume_id(serial)
}

/// `vol-0123` and `vol0123` both normalize to the EBS controller serial `vol0123`. Other device serials retain their original text.
pub(crate) fn serial_normal(serial: &str) -> String {
    serial_of(serial).unwrap_or_else(|| serial.to_owned())
}

/// `private_state_dir` checks that only root or `owner` can write `state` or its ancestors or retarget a link on
/// the way to it. The error names an entry that breaks the rule.
pub(crate) fn private_state_dir(state: &Path, owner: u32) -> Result<(), PathBuf> {
    if !owner_ruled(owner) {
        return Err(state.to_owned());
    }
    bind::private_state_dir(state, owner)
}

impl Manifest {
    pub(crate) fn read(path: &Path, owner: u32) -> Result<Self, String> {
        use std::os::unix::fs::MetadataExt;
        let private = |meta: &fs::Metadata| meta.uid() == owner && meta.mode() & 0o022 == 0;
        let bytes = Mappings::read_bytes(path, MANIFEST_BYTES, private)
            .map_err(|error| format!("{:?}", error.kind()))?;
        let sha256 = sha256_of(&bytes);
        let text = String::from_utf8(bytes).map_err(|_| "not UTF-8")?;
        let wc = WcManifest::parse(&text).map_err(|error| format!("{error:?}"))?;
        Ok(Self { wc, sha256 })
    }

    pub(crate) fn sha256(&self) -> &str {
        &self.sha256
    }
}

/// `Unshown` records why `shown_by` refused a read or stopped reading.
enum Unshown {
    /// `ahead` returned `false` after `sighted` returned.
    Ended,
    /// `linked` returned `false` after `sighted` returned.
    Unlinked,
    /// The read's answer where `sighted` marked it as final or `waits` is `false`. After a retry, the time waited was under the window's length.
    Answered(String),
    /// `(within, waited)` from the check that found `waited >= within`, and the last read's answer.
    Past((Duration, Duration), String),
    /// `(within, waited)` from a retry whose match came with `waited >= within`.
    Late((Duration, Duration)),
}

/// Each read's `Ahead` checks `ahead()`. When `waits` is true, every call except the first call of the first read also requires `waited < within`. After each read, `shown_by` requires `ahead()` and then `linked()` to accept the result. An initial match succeeds regardless of elapsed time; a retry match requires `waited < within`. For a retryable error with `waits` true and time remaining, `kernel.settle` waits for the smaller of `NODE_POLL` and `within - waited`. `shown_by` retries only if the next `spent()` check finds `waited < within`.
///
/// # Errors
///
/// After a read, `shown_by` returns `Unshown::Ended` if `ahead()` is false, then `Unshown::Unlinked` if `linked()` is false. A retry match returns `Unshown::Late` if `waited >= within`. A retryable answer with `waits` true returns `Unshown::Past` if the final check before retry finds `waited >= within`. For any other answer, `shown_by` returns `Unshown::Past` if the read was a retry and `waited >= within`; otherwise it returns `Unshown::Answered`.
fn shown_by(
    kernel: &impl Kernel,
    waits: bool,
    ahead: Ahead<'_>,
    spent: impl Fn() -> (Duration, Duration),
    sighted: impl Fn(Ahead<'_>) -> Result<(), (String, bool)>,
    linked: impl Fn() -> bool,
) -> Result<(), Unshown> {
    let mut retry = false;
    loop {
        let first = Cell::new(true);
        let window = || {
            ahead()
                && (first.replace(false) && !retry || !waits || {
                    let (within, waited) = spent();
                    waited < within
                })
        };
        let read = sighted(&window);
        if !ahead() {
            return Err(Unshown::Ended);
        }
        if !linked() {
            return Err(Unshown::Unlinked);
        }
        let (answer, listing) = match read {
            Ok(()) if !retry => return Ok(()),
            Ok(()) => {
                let (within, waited) = spent();
                return match waited < within {
                    true => Ok(()),
                    false => Err(Unshown::Late((within, waited))),
                };
            }
            Err(unsighted) => unsighted,
        };
        if !(waits && listing) {
            let late = retry.then(&spent);
            return Err(match late.filter(|(within, waited)| waited >= within) {
                Some(late) => Unshown::Past(late, answer),
                None => Unshown::Answered(answer),
            });
        }
        let (within, waited) = spent();
        if waited < within {
            kernel.settle((within - waited).min(NODE_POLL));
        }
        let (within, waited) = spent();
        if waited >= within {
            return Err(Unshown::Past((within, waited), answer));
        }
        retry = true;
    }
}

fn past(unshown: &str, (within, waited): (Duration, Duration), last: &str) -> String {
    let (ms, spent) = (within.as_millis(), waited.as_millis());
    format!(
        "{unshown} inside the {ms} ms its caller had left behind the release's own bind, in {spent} ms of waiting: {last}"
    )
}

pub(crate) struct Restoring<'r, K = SysfsKernel> {
    host: &'r Host,
    record: &'r Recorded,
    kernel: K,
    left: Left<'r>,
    window: Cell<Option<(Instant, Option<Instant>)>>,
    bound: Cell<bool>,
    unbound: Cell<bool>,
}

impl<'r> Restoring<'r> {
    pub(crate) fn of(host: &'r Host, record: &'r Recorded, left: Left<'r>) -> Self {
        Self::through(host, record, SysfsKernel, left)
    }
}

impl<'r, K: Kernel> Restoring<'r, K> {
    pub(crate) fn through(host: &'r Host, record: &'r Recorded, kernel: K, left: Left<'r>) -> Self {
        Self {
            host,
            record,
            kernel,
            left,
            window: Cell::new(None),
            bound: Cell::new(false),
            unbound: Cell::new(false),
        }
    }

    /// `written` accepts the recorded address for the `vfio-pci` unbind file or the kernel driver's bind file. For the recorded controller's `driver_override`, `written` accepts `KERNEL_DRIVER` when the driver link shows an unbound controller and `self` has yet to bind it. When the link shows the kernel driver, `written` accepts the saved override (`"\n"` if absent) once `shown` returns `Ok` if `self` previously bound the controller, and if `self.host.holds(self.record)` returns `true` otherwise. All other override requests return an error. When `self` previously bound the controller and the link shows the kernel driver, `written` writes the saved override once `shown` returns `Ok`, before it returns that error. When `self` forwarded the `vfio-pci` unbind, has yet to bind the controller and the link shows an unbound controller, `written` writes `KERNEL_DRIVER` as the override and the recorded address to the kernel driver's bind file before it returns that error. If a fresh read of the link then shows the kernel driver and `shown` returns `Ok`, `written` also writes the saved override. When `shown` returns `Err`, the saved override stays unwritten and the error carries the words of `shown`.
    pub(crate) fn written(&self, path: &Path, value: &str) -> io::Result<()> {
        let bdf = self.record.bdf();
        let overrides = path == self.host.0.pci(bdf).join("driver_override");
        let controls = [
            self.host.0.unbind_file(bind::VFIO),
            self.host.0.bind_file(KERNEL_DRIVER),
        ];
        let control = controls.iter().any(|file| path == file);
        if !(overrides || control || path.ends_with("driver_override")) {
            let why = "the write names another control file than the release's two";
            return Err(io::Error::new(io::ErrorKind::InvalidInput, why));
        }
        if !(overrides || (control && value == bdf)) {
            let why = "the write names another address than the record's";
            return Err(io::Error::new(io::ErrorKind::InvalidInput, why));
        }
        let saved = self
            .record
            .nvme
            .original_override
            .as_deref()
            .unwrap_or("\n");
        let link = self.host.0.driver_link(bdf);
        let (fits, on_kernel) = match link.as_ref().map(Option::as_deref) {
            Some(None) => (!self.bound.get() && value == KERNEL_DRIVER, false),
            Some(Some(KERNEL_DRIVER)) => (value == saved, true),
            _ => (false, false),
        };
        if overrides && !fits {
            let unfit = "the override does not fit the driver link of the recorded address";
            let taken = if on_kernel && self.bound.get() {
                Some(self.shown())
            } else if link == Some(None) && self.unbound.get() && !self.bound.get() {
                self.kernel.write(path, KERNEL_DRIVER)?;
                self.kernel.write(&controls[1], bdf)?;
                self.bound.set(true);
                Some(match self.host.0.driver_link(bdf).flatten().as_deref() {
                    Some(KERNEL_DRIVER) => self.shown(),
                    _ => Err(UNTAKEN.to_owned()),
                })
            } else {
                None
            };
            let why = match taken {
                Some(Ok(())) => {
                    self.kernel.write(path, saved)?;
                    unfit.to_owned()
                }
                Some(Err(unshown)) => {
                    format!("{unfit}; {unshown}, and the saved override stays unwritten")
                }
                None => unfit.to_owned(),
            };
            return Err(io::Error::new(io::ErrorKind::InvalidData, why));
        }
        if overrides && on_kernel {
            let unshown = |why: String| io::Error::new(io::ErrorKind::InvalidData, why);
            match self.bound.get() {
                true => self.shown().map_err(unshown)?,
                false if self.host.holds(self.record) => {}
                false => return Err(unshown(UNHELD.to_owned())),
            }
        }
        self.kernel.write(path, value)?;
        if path == self.host.0.bind_file(KERNEL_DRIVER) && value == bdf {
            self.bound.set(true);
        }
        if path == controls[0].as_path() {
            self.unbound.set(true);
        }
        Ok(())
    }

    /// `window` returns the window that its first call opens: the kernel seam's reading, and that reading plus `left.remaining()`, or `None` where the sum overflows.
    fn window(&self) -> (Instant, Option<Instant>) {
        let opened = || {
            let now = self.kernel.now();
            let window = (now, now.checked_add(self.left.remaining()));
            self.window.set(Some(window));
            window
        };
        self.window.get().unwrap_or_else(opened)
    }

    fn spent(&self) -> (Duration, Duration) {
        let (opened, end) = self.window();
        let within = end.map_or(Duration::ZERO, |end| end.saturating_duration_since(opened));
        (within, self.kernel.now().saturating_duration_since(opened))
    }

    fn sighted(&self, ahead: Ahead<'_>) -> Result<(), (String, bool)> {
        if !ahead() {
            let ended = "the read's window ended ahead of resolution";
            return Err((ended.to_owned(), false));
        }
        match self.host.shown(self.record.serial()) {
            Ok(Some(live)) if live.sits_at(self.record) => Ok(()),
            Ok(Some(live)) if live.bdf() != self.record.bdf() => {
                Err(("another address".to_owned(), false))
            }
            Ok(Some(_)) => Err(("another namespace or geometry".to_owned(), true)),
            Ok(None) => Err(("no controller of the admitted serial".to_owned(), true)),
            Err(error) => Err((format!("{error:?}"), true)),
        }
    }

    fn shown(&self) -> Result<(), String> {
        let linked = || self.host.on_kernel(self.record.bdf());
        // The window opens ahead of the first read, so that read's time counts against the caller's time.
        self.window();
        let read = shown_by(
            &self.kernel,
            self.bound.get(),
            NO_END,
            || self.spent(),
            |ahead| self.sighted(ahead),
            linked,
        );
        read.map_err(|unshown| match unshown {
            Unshown::Ended => ENDED.to_owned(),
            Unshown::Unlinked => UNLINKED.to_owned(),
            Unshown::Answered(answer) => format!("{UNSHOWN}: the read answered {answer}"),
            Unshown::Past(span, answer) => {
                past(UNSHOWN, span, &format!("the last read answered {answer}"))
            }
            Unshown::Late(span) => past(UNSHOWN, span, LATE_SHOWN),
        })
    }
}

const UNHELD: &str = "the recorded address holds another volume than the recorded one";
const UNSHOWN: &str = "the recorded address does not show the admitted volume";
const UNLINKED: &str =
    "the driver link of the recorded address shows no kernel driver behind the identity's read";
const UNTAKEN: &str =
    "the kernel driver's bind behind the guard's unbind does not show on the driver link";
const ENDED: &str = "the caller's end has passed behind the release's own bind";
const LATE_SHOWN: &str =
    "the read that showed the admitted volume returned at or past the window's end";

impl<K: Kernel> Kernel for Restoring<'_, K> {
    fn write(&self, path: &Path, value: &str) -> io::Result<()> {
        self.written(path, value)
    }

    fn start<'k>(&'k self, program: &str, args: &[&str]) -> io::Result<Box<dyn Started + 'k>> {
        self.kernel.start(program, args)
    }

    fn solicit(&self, netdev: &str, hop: Ipv4Addr) -> io::Result<()> {
        self.kernel.solicit(netdev, hop)
    }

    fn settle(&self, interval: Duration) {
        self.kernel.settle(interval);
    }

    fn now(&self) -> Instant {
        self.kernel.now()
    }

    fn open_group(&self, path: &Path) -> io::Result<File> {
        self.kernel.open_group(path)
    }

    fn group_status(&self, group: &File) -> io::Result<u32> {
        self.kernel.group_status(group)
    }
}

fn request<'r>(serial: &'r str, wc: &'r WcManifest, allow_no_iommu: bool) -> BindRequest<'r> {
    BindRequest {
        volume: Some(serial),
        eni: None,
        posture: VfioPosture { allow_no_iommu },
        wc,
        others: &[],
    }
}

#[cfg(test)]
pub(crate) fn requests_a_volume_alone(serial: &str, manifest: &Manifest) -> bool {
    let request = request(serial, &manifest.wc, false);
    request.volume == Some(serial) && request.eni.is_none() && request.others.is_empty()
}

impl Binder {
    pub(crate) fn new(host: Host, state_dir: PathBuf) -> Self {
        Self { host, state_dir }
    }

    pub(crate) fn host(&self) -> &Host {
        &self.host
    }

    pub(crate) fn state_dir(&self) -> &Path {
        &self.state_dir
    }

    fn product_at<K: Kernel>(&self, state_dir: PathBuf, kernel: K) -> bind::Binder<K> {
        bind::Binder {
            host: self.host.0.clone(),
            kernel,
            state_dir,
        }
    }

    pub(crate) fn bind(
        &self,
        serial: &str,
        manifest: &Manifest,
        allow_no_iommu: bool,
    ) -> Result<Option<Recorded>, Unbound> {
        let request = request(serial, &manifest.wc, allow_no_iommu);
        match (self.product_at(self.state_dir.clone(), SysfsKernel)).bind(&request) {
            Ok(mappings) => Ok((mappings.nvme.clone()).and_then(|nvme| {
                serial_of(&nvme.volume).map(|serial| Recorded {
                    nvme,
                    serial,
                    whole: mappings,
                })
            })),
            Err(error) => Err(Unbound {
                why: error.to_string(),
                unrestored: matches!(error, BindError::Unrestored(_)),
                manifest: matches!(error, BindError::Wc(_)),
            }),
        }
    }

    /// `release` acquires the state directory's owner lock, checks the stop mark through `marked`, and admits the mappings record for `serial` and optional `whole`. Resolution of `serial` must return `IdentityError::NotFound`, which means no controller listed for `serial`, or a controller matching the admitted record's address and namespace. `release` runs the product's release on a handoff copy and removes the cell's record only if that record still matches the admitted record. After its check of the owner lock's path, `release_under` reads the stop mark and clears, creates and fills the handoff directory in the directory that `held_state` names for the lock.
    ///
    /// # Errors
    ///
    /// If `release` refuses the request before calling the product's release, it leaves the cell's record and every device unchanged. An owner lock, host identity, stop mark, admission or resolution refusal returns before `handed` runs, so a handoff directory of an earlier run stays in place. A refusal by the product's release before its `mappings` removal step keeps the cell's record, whether or not the handoff copy exists. A failure of that step keeps the cell's record while the copy exists, which is the case when the product failed to unlink it. `release` removes the cell's record when the product's release returned `Ok`, or returned its `Step` error for `mappings` with the copy gone; a record that then reads as another one stays in place and is refused as `mappings-replaced`. After the product's release, `release` removes the handoff directory or names the failed removal.
    pub(crate) fn release(
        &self,
        serial: &str,
        whole: Option<&Recorded>,
        left: Left<'_>,
    ) -> Result<Recorded, String> {
        let lock = OwnerLock::acquire(&self.state_dir)
            .map_err(|error| format!("release: the owner lock: {:?}", error.kind()))?;
        self.release_under(lock, serial, whole, left)
    }

    pub(crate) fn release_under(
        &self,
        lock: OwnerLock,
        serial: &str,
        whole: Option<&Recorded>,
        left: Left<'_>,
    ) -> Result<Recorded, String> {
        let state = held_state(&lock);
        if !fs::canonicalize(&self.state_dir).is_ok_and(|own| own == lock.0.state_dir()) {
            return Err("release: the owner lock is of another state directory".to_owned());
        }
        #[cfg(test)]
        handing(Handing::Checked);
        let (instance, boot) =
            (self.host.instance_and_boot()).ok_or("release: the host's identity")?;
        marked(&state, &boot).map_err(|blocked| format!("release: {blocked}"))?;
        let (record, admitted) = admitted_record(&lock, (&instance, &boot), serial, whole)
            .map_err(|refused| format!("release: the mappings file: {}", refused.code))?;
        let live = (self.host.shown(serial))
            .map_err(|error| format!("release: the admitted serial: {error:?}"))?;
        if live.is_some_and(|live| !live.sits_at(&admitted)) {
            let why = "release: the admitted serial resolves at another address or namespace";
            return Err(why.to_owned());
        }
        discard_vacant(&lock)
            .map_err(|refused| format!("release: the mappings file: {refused}"))?;
        let handoff = handed(&lock, &record)
            .map_err(|refused| format!("release: the handoff directory: {refused}"))?;
        let dir = handoff.anchored();
        let copy = bind::mappings_path(&dir);
        let restoring = Restoring::of(&self.host, &admitted, left);
        let released = self.product_at(dir.clone(), restoring).release(&[]);
        // The product reaches the `mappings` removal step after restoring every recorded device. If that step fails, `release` uses the handoff copy's absence to decide whether to discard the matching cell record.
        let gone = matches!(fs::symlink_metadata(&copy), Err(error) if error.kind() == io::ErrorKind::NotFound);
        let unlinked = matches!(
            &released,
            Err(BindError::Step {
                step: "mappings",
                ..
            })
        );
        let removed = match released.is_ok() || (unlinked && gone) {
            true => discarded(&lock, &record),
            false => Ok(()),
        };
        let cleared = handoff_cleared(&handoff).map_err(|error| {
            let kind = error.kind();
            format!("the handoff directory behind the product's release: {kind:?}")
        });
        let failed: Vec<String> = [
            released.map_err(|error| error.to_string()),
            removed,
            cleared,
        ]
        .into_iter()
        .filter_map(Result::err)
        .collect();
        match failed.is_empty() {
            true => Ok(admitted),
            false => Err(format!("release: {}", failed.join("; "))),
        }
    }
}

impl Recorded {
    pub(crate) fn serial(&self) -> &str {
        &self.serial
    }

    pub(crate) fn bdf(&self) -> &str {
        &self.nvme.bdf
    }

    pub(crate) fn nsid(&self) -> u32 {
        self.nvme.nsid
    }

    pub(crate) fn capacity(&self) -> u64 {
        self.nvme.capacity
    }

    fn whole(&self) -> &Mappings {
        &self.whole
    }
}

impl Resolved {
    pub(crate) fn namespace(&self) -> &str {
        &self.0.namespace
    }

    pub(crate) fn bdf(&self) -> &str {
        &self.0.bdf
    }

    pub(crate) fn capacity(&self) -> u64 {
        self.0.capacity
    }

    pub(crate) fn sits_at(&self, expected: &Recorded) -> bool {
        self.0.bdf == expected.bdf() && self.same_namespace(expected)
    }

    pub(crate) fn same_namespace(&self, expected: &Recorded) -> bool {
        self.0.nsid == expected.nvme.nsid
            && self.0.sector_size == expected.nvme.sector_size
            && self.0.capacity == expected.nvme.capacity
    }
}

#[cfg(test)]
pub(crate) use crate::bind::record_step::{RecordStep, SCRIPT, Script, Scripted};

#[cfg(test)]
pub(crate) fn eio_on(_dir: &Path) -> Scripted {
    Scripted::Errno(libc::EIO)
}

#[cfg(test)]
pub(crate) const BOOT: &str = "6f2a9a1c-0000-4000-8000-000000000002";
#[cfg(test)]
pub(crate) const INSTANCE: &str = "i-0123456789abcdef0";

#[cfg(test)]
pub(crate) fn output_quiet(
    command: &mut std::process::Command,
) -> io::Result<std::process::Output> {
    bind::fixture::output_quiet(command)
}

#[cfg(test)]
pub(crate) fn mappings_path(state: &Path) -> PathBuf {
    bind::mappings_path(state)
}

impl Host {
    #[cfg(test)]
    pub(crate) fn rooted(root: &Path, instance: &str, boot: &str) -> Self {
        let (sys, proc) = (root.join("sys"), root.join("proc"));
        let identity = sys.join("devices/virtual/dmi/id");
        let random = proc.join("sys/kernel/random");
        fs::create_dir_all(&identity).unwrap();
        fs::create_dir_all(&random).unwrap();
        fs::create_dir_all(proc.join("self")).unwrap();
        fs::write(identity.join("board_asset_tag"), instance).unwrap();
        fs::write(random.join("boot_id"), boot).unwrap();
        let size = sys.join("kernel/mm/hugepages/hugepages-2048kB");
        fs::create_dir_all(&size).unwrap();
        fs::create_dir_all(proc.join("sys/vm")).unwrap();
        fs::write(proc.join("sys/vm/nr_overcommit_hugepages"), "0\n").unwrap();
        fs::write(size.join("nr_overcommit_hugepages"), "0\n").unwrap();
        fs::write(size.join("surplus_hugepages"), "0\n").unwrap();
        let host = Self(bind::Host {
            root: root.to_owned(),
            sys,
            proc,
            dev: root.join("dev"),
            ..bind::Host::system()
        });
        host.mounts("/dev/root / xfs rw 0 0\nsysfs /sys sysfs rw 0 0\n");
        host
    }

    #[cfg(test)]
    pub(crate) fn mounts(&self, table: &str) {
        fs::write(self.0.proc.join("self/mounts"), table).unwrap();
    }

    pub(crate) fn proc(&self) -> &Path {
        &self.0.proc
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
#[cfg(test)]
pub(crate) enum Check {
    Current,
    Boot,
    Instance,
    Version,
}

#[cfg(test)]
#[derive(Debug, Clone)]
pub(crate) struct Record(Mappings);

#[cfg(test)]
impl Record {
    pub(crate) fn sample() -> Self {
        Self(bind::mappings_tests::sample(None))
    }

    pub(crate) fn pair(&self) -> (&str, &str) {
        (&self.0.instance, &self.0.boot)
    }

    pub(crate) fn write(&self, state: &Path) {
        self.0.write(&bind::mappings_path(state)).unwrap();
    }

    pub(crate) fn manifest(&self) -> Manifest {
        Manifest {
            wc: self.0.wc.clone(),
            sha256: sha256_of(b""),
        }
    }

    pub(crate) fn standing(&self, check: Check) -> Result<(Recorded, bool), String> {
        let check = match check {
            Check::Current => Ok(()),
            Check::Boot => Err(MappingsError::Boot),
            Check::Instance => Err(MappingsError::Instance),
            Check::Version => Err(MappingsError::Version),
        };
        standing(&self.0, check)
    }

    pub(crate) fn approved_on(&self, host: &Host) -> Self {
        let mut other = self.0.clone();
        let written = |path: PathBuf, bytes: &[u8]| {
            fs::create_dir_all(path.parent().unwrap()).unwrap();
            fs::write(path, bytes).unwrap();
        };
        let config = b"CONFIG_VFIO=y\nCONFIG_VFIO_NOIOMMU=y\n# CONFIG_IOMMUFD is not set\nCONFIG_VFIO_PCI=m\n";
        let kernel = other.wc.kernel.clone();
        written(
            host.0.proc.join("sys/kernel/osrelease"),
            format!("{kernel}\n").as_bytes(),
        );
        written(
            host.0
                .under_root(Path::new(&format!("/boot/config-{kernel}"))),
            config,
        );
        other.wc.config_sha256 = sha256_of(config);
        fs::create_dir_all(host.0.sys.join("class/iommu")).unwrap();
        for module in &mut other.wc.modules {
            let image = format!("\x7fELF\0srcversion={}\0", module.srcversion);
            written(host.0.under_root(&module.file), image.as_bytes());
            module.sha256 = sha256_of(image.as_bytes());
            let loaded = host.0.sys.join("module").join(&module.name);
            written(loaded.join("initstate"), b"live\n");
            written(
                loaded.join("srcversion"),
                format!("{}\n", module.srcversion).as_bytes(),
            );
        }
        Self(other)
    }

    pub(crate) fn with_eni(&self) -> Self {
        let mut other = self.0.clone();
        other.eni = Some(bind::mappings_tests::eni(1));
        Self(other)
    }

    pub(crate) fn without_volume(&self) -> Self {
        let mut other = self.0.clone();
        other.nvme = None;
        Self(other)
    }

    pub(crate) fn restored_to(&self, driver: &str) -> Self {
        let mut other = self.0.clone();
        if let Some(nvme) = other.nvme.as_mut() {
            nvme.original_driver = driver.to_owned();
        }
        Self(other)
    }

    pub(crate) fn of_another_manifest(&self) -> Self {
        let mut other = self.0.clone();
        other.wc.kernel.push_str("-other");
        Self(other)
    }

    pub(crate) fn swapped(&self, serial: &str, bdf: &str) -> Self {
        let mut other = self.0.clone();
        if let Some(nvme) = other.nvme.as_mut() {
            nvme.volume = serial.replacen("vol", "vol-", 1);
            nvme.bdf = bdf.to_owned();
        }
        Self(other)
    }

    pub(crate) fn of_another_kind(&self) -> Option<Self> {
        None
    }

    pub(crate) fn of_one_host(&self) -> Option<Self> {
        None
    }

    pub(crate) fn restated(&self, serial: &str) -> Option<Self> {
        let _ = serial;
        None
    }

    pub(crate) fn refusal_of_format_3(key: &str, value: &str) -> String {
        let _ = value;
        match key {
            "nvme.original_driver" => {
                "the mappings file records another original driver than nvme".to_owned()
            }
            _ => format!("the mappings record: Format({key:?})"),
        }
    }

    pub(crate) fn in_format_3(text: &str) -> Option<Option<String>> {
        Some(format_3_of(text).map(|(converted, _)| converted))
    }

    pub(crate) fn write_in_the_other_format(&self, state: &Path) {
        let path = bind::mappings_path(state);
        self.0.write(&path).unwrap();
        let text = fs::read_to_string(&path).unwrap();
        let (version, fields) = text.split_once('\n').unwrap();
        assert!(version.ends_with("=3"), "{version}");
        let version = version.replace("=3", "=4");
        let serial = (self.0.nvme.as_ref()).and_then(|nvme| serial_of(&nvme.volume));
        let added = serial.map_or_else(String::new, |serial| {
            format!("nvme.kind=ebs\nnvme.serial={serial}\nnvme.pci=1d0f:8061\n")
        });
        let at = fields.find("eni.").unwrap_or(fields.len());
        let (nvme, eni) = fields.split_at(at);
        fs::write(&path, format!("{version}\n{nvme}{added}{eni}")).unwrap();
    }
}

#[cfg(test)]
pub(crate) fn moved(recorded: &Recorded, bdf: &str) -> Recorded {
    let mut moved = recorded.clone();
    moved.nvme.bdf = bdf.to_owned();
    moved
}

#[cfg(test)]
pub(crate) fn controller_of(recorded: &Recorded, (nsid, capacity): (u32, u64)) -> Resolved {
    let held = &recorded.nvme;
    Resolved(Controller {
        bdf: held.bdf.clone(),
        namespace: "nvme1n1".to_owned(),
        nsid,
        sector_size: held.sector_size,
        capacity,
    })
}

pub(crate) fn detached(mut disk: SpdkDisk<'_>, undone: &crate::native::Unregistered) -> bool {
    disk.detach(undone)
}

/// `filtered` installs `filter` on the calling thread, which keeps it for the rest of its life.
#[cfg(test)]
pub(crate) fn filtered(filter: &[libc::sock_filter]) {
    let program = libc::sock_fprog {
        len: u16::try_from(filter.len()).expect("a filter's statements fit a u16 count"),
        filter: filter.as_ptr().cast_mut(),
    };
    let (set, unused): (libc::c_ulong, libc::c_ulong) = (1, 0);
    // SAFETY: `prctl` reads its four operands after the option as `unsigned long` values, the `c_ulong` type of each operand here, and `PR_SET_NO_NEW_PRIVS` reads them as integers alone.
    let unprivileged =
        unsafe { libc::prctl(libc::PR_SET_NO_NEW_PRIVS, set, unused, unused, unused) };
    assert_eq!(
        unprivileged,
        0,
        "premise: this thread sets no_new_privs: {}",
        io::Error::last_os_error()
    );
    let mode = libc::c_ulong::from(libc::SECCOMP_MODE_FILTER);
    let address = (&raw const program).expose_provenance() as libc::c_ulong;
    // SAFETY: `prctl` reads its four operands after the option as `c_ulong` values. The second is the address of `program`, which points at the statements of `filter`; both live through the call, during which the kernel reads and copies them.
    let installed = unsafe { libc::prctl(libc::PR_SET_SECCOMP, mode, address, unused, unused) };
    assert_eq!(
        installed,
        0,
        "premise: this thread installs its filter: {}",
        io::Error::last_os_error()
    );
}

pub(crate) fn volume_on(
    cpus: crate::storage::CpuSet,
    payload: usize,
    units: u64,
    slots: usize,
) -> crate::storage::VolumeConfig {
    use crate::storage::{HostShare, IO_UNIT, NodeMask, RecordConfig, RecoveryLimits};
    crate::storage::VolumeConfig {
        raw_bytes: payload + units as usize * IO_UNIT,
        metadata_units: units,
        slot_count: slots,
        alloc_search_words: crate::storage::work_bound((payload / IO_UNIT) as u64, slots, 1),
        read_ops: 2,
        read_commands: 2,
        read_ahead: 0,
        metadata_commands: 1,
        metadata_retries: 2,
        clock: crate::storage::TEST_CLOCK,
        feed: crate::storage::TEST_FEED,
        block_roots: 0,
        reserve_units: 1,
        record: RecordConfig { chunk_len: 8192 },
        nodes: NodeMask::from_nodes(&[0]).expect("node zero fits"),
        maintenance: None,
        recovery: RecoveryLimits {
            cpus,
            helpers: 2,
            jobs: 4,
            input_bytes: 4 * 4096,
            output_bytes: 4 * 4096 * 24,
            adopt: 4,
            io: HostShare {
                bytes: 1 << 40,
                interval: 1,
                owners: 1,
            },
        },
    }
}

pub(crate) fn warm_reads_peak<P: crate::storage::Platform, D: crate::storage::Disk>(
    volume: &crate::storage::Volume<'_, '_, P, D>,
) -> Option<u32> {
    let _ = volume;
    None
}

/// The cell's device directory, held by one descriptor. [`DeviceDir::open`] opens the entry at the directory's name itself (`O_NOFOLLOW`), and [`DeviceDir::path`] stays anchored to the held directory even if its original name refers to another entry.
#[derive(Debug)]
pub(crate) struct DeviceDir(File);

impl DeviceDir {
    /// `open` returns `Ok(None)` on `NotFound` and propagates all other errors, including errors for a symlink or other non-directory entry at `dir`.
    pub(crate) fn open(dir: &Path) -> io::Result<Option<Self>> {
        let name = dir.file_name();
        if !name.is_some_and(|name| dir.as_os_str().as_bytes().ends_with(name.as_bytes())) {
            return Err(io::ErrorKind::InvalidInput.into());
        }
        let flags = libc::O_PATH | libc::O_DIRECTORY | libc::O_NOFOLLOW;
        match (OpenOptions::new().read(true).custom_flags(flags)).open(dir) {
            Ok(held) => Ok(Some(Self(held))),
            Err(error) if error.kind() == io::ErrorKind::NotFound => Ok(None),
            Err(error) => Err(error),
        }
    }

    pub(crate) fn metadata(&self) -> io::Result<fs::Metadata> {
        self.0.metadata()
    }

    /// The returned path resolves to the held directory while `self` lives.
    pub(crate) fn path(&self) -> PathBuf {
        descriptor_path(&self.0)
    }
}

pub(crate) const FORMAT_IDS: bool = false;

pub(crate) fn format_id<P: crate::storage::Platform, D: crate::storage::Disk>(
    volume: &crate::storage::Volume<'_, '_, P, D>,
) -> Option<u128> {
    let _ = volume;
    None
}

/// `start-form` labels both the install and commit patch sets.
pub(crate) fn patch_sets() -> (Option<&'static str>, &'static str) {
    (Some("start-form"), "start-form")
}

pub(crate) fn attach_budget(_kind: &str) -> usize {
    super::owner::ENGINE_BUDGET
}

pub(crate) const CLOCK: crate::storage::ClockContract = crate::storage::ClockContract {
    scale: crate::storage::ClockScale::UtcSmeared,
    max_uncertainty_ns: 10_000_000,
    rate_error_ppb: 200_000,
    provenance: 1,
};
pub(crate) const CLOCK_READ_ATTEMPTS: u32 = 4;
pub(crate) const CLOCK_BRACKET_NS: u64 = 1_000_000;
pub(crate) const CLOCK_WORDS: &str = "scripted";

pub(crate) fn clock_segment(word: Option<&str>) -> Option<bool> {
    match word {
        None | Some("scripted") => Some(false),
        Some(_) => None,
    }
}

/// The start commit's reader opens its files once and waits for no daemon, so `_stopped` is not asked.
pub(crate) fn segment(
    _stopped: &dyn Fn() -> bool,
) -> Result<Box<dyn crate::storage::PhysicalClock>, String> {
    use crate::storage::portable::{DEFAULT_MARKER, DEFAULT_SEGMENT};
    let (segment, marker) = (Path::new(DEFAULT_SEGMENT), Path::new(DEFAULT_MARKER));
    let opened = crate::storage::SegmentV2::open(
        segment,
        marker,
        CLOCK.scale,
        CLOCK_READ_ATTEMPTS,
        CLOCK_BRACKET_NS,
    );
    match opened {
        Ok(clock) => Ok(Box::new(clock)),
        Err(error) => Err(format!("the shipped clock provider: {error:?}")),
    }
}

pub(crate) fn clock_said(report: &crate::storage::ClockReport) -> Result<(), String> {
    use crate::storage::portable::Absent;
    let absent = [
        Absent::Untrusted,
        Absent::WidthExceeded,
        Absent::EarliestZero,
        Absent::MonotonicUnavailable,
        Absent::LiveDeadlinePassed,
        Absent::Overflow,
    ];
    let counted = absent
        .into_iter()
        .find(|&cause| report.absent.of(cause) != 0);
    match (report.trust, counted) {
        (None, _) => Err("unread".to_owned()),
        (Some(crate::storage::Trust::Untrusted(cause)), _) => Err(format!("{cause:?}")),
        (Some(crate::storage::Trust::Trusted), Some(cause)) => Err(format!("absent {cause:?}")),
        (Some(crate::storage::Trust::Trusted), None) => Ok(()),
    }
}

pub(crate) fn warm_clock<D: crate::storage::Disk>(
    _volume: &crate::storage::Volume<'_, '_, TestPlatform, D>,
) -> Option<String> {
    None
}

/// The start commit's warm report states no refusal class and no clock reason.
pub(crate) fn warm_refusal<D: crate::storage::Disk>(
    _volume: &crate::storage::Volume<'_, '_, TestPlatform, D>,
) -> (Option<String>, Option<String>) {
    (None, None)
}

pub(crate) fn label(_records: Option<&Records>) -> &'static str {
    "shared"
}

pub(crate) fn arrival_turn(_kind: &str) -> Option<(u32, usize)> {
    None
}

pub(crate) fn body_checks(_kind: &str) -> Option<(u32, bool)> {
    None
}

/// A type with no value: the start commit's crate plans no start, so no start-form run states a rate.
pub(crate) enum Rated {}

pub(crate) const RATES: &str = "KESTRIKE_CELL_VOLUME_IOPS, KESTRIKE_CELL_VOLUME_BYTES_PER_SEC";

pub(crate) fn granted(
    _kind: &str,
    rates: Option<(u64, u64)>,
    _limits: ReservationLimits,
) -> Result<Option<Rated>, String> {
    match rates {
        None => Ok(None),
        Some(_) => Err(format!(
            "{RATES}: the start commit's crate plans no start from a rate"
        )),
    }
}

pub(crate) fn composed(
    _var: &dyn Fn(&str) -> Option<std::ffi::OsString>,
    _bytes: &[u8],
) -> Result<Option<String>, String> {
    Ok(None)
}

/// Judges `KESTRIKE_CELL_OWNER` at the input check, in the usage's place of the variable: the start commit's crate holds no owner of the product's for a run to turn. A word other than `product` is refused by the rule of the one word, and `product` because the start form starts no such owner. Unset, the run turns the cell's own owner, and a word that stands beside `product` alone is refused by its name, in the head form's words.
///
/// # Errors
///
/// Each names the variable and its word: a value that is not UTF-8, a word other than `product`, and `product`. With the owner unset, the refusal of `Reader::unowned` of `cell/inputs.rs`.
pub(crate) fn owner_worded(var: &dyn Fn(&str) -> Option<std::ffi::OsString>) -> Result<(), String> {
    use super::inputs::Reader;
    let reader = Reader(var);
    let Some(word) = reader.set("OWNER")? else {
        return reader.unowned();
    };
    Reader::held("OWNER", &word, "the one word is product", word == "product")?;
    let unserved = "the start form of the cell starts no owner of the product's";
    Err(Reader::refused("OWNER", &word, unserved))
}

/// A start form whose input check reads no word of the owner admits `product`, and one that reads no word of the product's table where no owner is named admits each row of that table in the usage, which four spaces and the variable's name open. `LAID` and `PREPARES` stand in the list of those words and in no row of the table, and the check refuses them alike.
#[test]
fn a_set_owner_is_refused_at_the_input_check_and_an_unset_one_is_admitted() {
    use super::inputs_tests::{admitted, refusal};
    let scratch = super::owner_tests::Scratch::new();
    let whole = admitted(&scratch);
    assert_eq!(refusal(&whole, &[]), None);
    let refused = |word: &str, rule: &str| Some(format!("KESTRIKE_CELL_OWNER: {word}: {rule}"));
    for word in ["", "cell", "Product"] {
        let one = refused(word, "the one word is product");
        assert_eq!(refusal(&whole, &[("OWNER", word)]), one);
    }
    let unserved = "the start form of the cell starts no owner of the product's";
    let product = refusal(&whole, &[("OWNER", "product")]);
    assert_eq!(product, refused("product", unserved));
    let rows = super::inputs::USAGE.lines();
    let rows = rows.filter_map(|row| row.strip_prefix("    KESTRIKE_CELL_"));
    let table: Vec<&str> = rows.filter_map(|row| row.split(' ').next()).collect();
    assert_eq!(table.len(), 22, "the rows of the usage's table");
    for word in table.into_iter().chain(["LAID", "PREPARES"]) {
        let alone = "a word beside KESTRIKE_CELL_OWNER=product alone";
        let named = format!("KESTRIKE_CELL_{word}: {alone}");
        assert_eq!(refusal(&whole, &[(word, "20")]), Some(named));
    }
}

/// [`owner_worded`] at the composed measure's input check, in the usage's place of the variable: the start form refuses a set `KESTRIKE_CELL_OWNER` there as at the measure command's, and with the owner unset a word that stands beside `product` alone.
///
/// # Errors
///
/// Those of [`owner_worded`].
#[cfg(test)]
pub(crate) fn composed_owner(
    var: &dyn Fn(&str) -> Option<std::ffi::OsString>,
) -> Result<(), String> {
    owner_worded(var)
}

pub(crate) fn selected(
    _kind: &str,
    _rated: Option<&Rated>,
) -> Result<Option<serde_json::Value>, String> {
    Ok(None)
}

pub(crate) fn node_of(_processor: u32) -> Option<u32> {
    None
}

pub(crate) fn platform_on(_node: Option<u32>) -> TestPlatform {
    TestPlatform::heap(4096)
}

#[cfg(test)]
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) struct OwnerTurn {
    pub(crate) maintain: u32,
    pub(crate) rest_us: u64,
    pub(crate) puts: u32,
    pub(crate) small_puts: u32,
    pub(crate) run_waiters: u32,
    pub(crate) run_wait_us: u64,
    pub(crate) requests: u32,
    pub(crate) kind: Unkinded,
}

#[cfg(test)]
pub(crate) fn owner_turn(_kind: &str) -> Option<OwnerTurn> {
    None
}

#[cfg(test)]
pub(crate) fn owner_turn_rated(
    _kind: &str,
    _rated: Option<&Rated>,
) -> Result<Option<OwnerTurn>, String> {
    Ok(None)
}

pub(crate) fn claim<'s, 'a>(
    attempt: crate::storage::FillAttempt<'s, TestPlatform>,
    admitted: crate::storage::Admitted,
    (metadata, body): (Option<usize>, Option<usize>),
    tries: usize,
    budget: &mut crate::storage::WorkBudget,
) -> Result<
    crate::storage::WritableFill<'s, 'a, TestPlatform>,
    (
        crate::storage::FillReserveError,
        Option<crate::storage::FillAttempt<'s, TestPlatform>>,
    ),
> {
    let reserved = attempt.reserve_storage(admitted, metadata, body, tries, budget);
    reserved.map_err(|error| (error, None))
}

#[cfg(test)]
pub(crate) fn proves_no_run(
    _storage: &Storage<TestPlatform>,
    _admitted: &crate::storage::Admitted,
) -> bool {
    false
}

#[cfg(test)]
pub(crate) fn maintain_work(_storage: &Storage<TestPlatform>, _multiple: u32) -> usize {
    0
}

#[cfg(test)]
pub(crate) fn plan_marked(
    _config: crate::storage::StorageConfig,
    _keys: usize,
    _marked: (u32, (u32, u32)),
    _kind: Unkinded,
) -> Result<(crate::storage::ValidatedConfig, serde_json::Value, Rest), String> {
    Err("this build plans no owner".to_owned())
}

pub(crate) fn tick(
    _kind: &str,
    _rated: Option<&Rated>,
) -> Result<crate::storage::TickConfig, String> {
    Ok(super::super::TICK)
}

pub(crate) fn buffers(_kind: &str, _rated: Option<&Rated>) -> Result<Option<(u32, u32)>, String> {
    Ok(None)
}

pub(crate) fn read_buffer(_kind: &str, _rated: Option<&Rated>) -> Result<Option<u32>, String> {
    Ok(None)
}

pub(crate) fn puts(_kind: &str, _rated: Option<&Rated>) -> Result<Option<u32>, String> {
    Ok(None)
}

pub(crate) fn gets(_kind: &str, _rated: Option<&Rated>) -> Result<Option<u32>, String> {
    Ok(None)
}

pub(crate) fn paced(_kind: &str) -> u64 {
    0
}

pub(crate) fn region(_kind: &str) -> u64 {
    0
}

pub(crate) fn parts(_kind: &str) -> u32 {
    1
}

pub(crate) fn share(_kind: &str) -> Option<crate::storage::HostShare> {
    None
}

pub(crate) fn keeps(_kind: &str, _rated: Option<&Rated>) -> Result<bool, String> {
    Ok(false)
}

pub(crate) fn shares(_kind: &str, _rated: Option<&Rated>) -> Result<bool, String> {
    Ok(false)
}

pub(crate) fn shortens(_kind: &str) -> bool {
    false
}

pub(crate) fn events<D: crate::storage::Disk>(
    _volume: &crate::storage::Volume<'_, '_, TestPlatform, D>,
) -> usize {
    16
}

pub(crate) fn bounded<D: crate::storage::Disk>(
    _volume: &mut crate::storage::Volume<'_, '_, TestPlatform, D>,
    _rated: Option<&Rated>,
) {
}

pub(crate) fn rebounded<D: crate::storage::Disk>(
    _volume: &mut crate::storage::Volume<'_, '_, TestPlatform, D>,
    _rated: &Rated,
) {
}

pub(crate) fn compared<D: crate::storage::Disk>(
    _volume: &mut crate::storage::Volume<'_, '_, TestPlatform, D>,
    _rated: Option<&Rated>,
) -> Option<(serde_json::Value, serde_json::Value)> {
    None
}

pub(crate) fn shape_admitted<D: crate::storage::Disk>(
    _storage: &Storage<TestPlatform>,
    _arena: &crate::storage::BufferArena<TestPlatform>,
    _disk: &D,
    _depth: u16,
    _rated: Option<&Rated>,
) -> Option<bool> {
    None
}

pub(crate) fn gated_returned(_code: &str) -> bool {
    false
}

pub(crate) enum Reach {}

pub(crate) enum Records {}

pub(crate) struct Tenancy {
    pub(crate) authority: crate::storage::ServingAuthority,
    pub(crate) records: Option<Records>,
}

pub(crate) struct Draw(Tenancy);

impl Draw {
    pub(crate) fn take(self, _lock: &bind::OwnerLock) -> Result<Tenancy, String> {
        Ok(self.0)
    }
}

pub(crate) fn draw(lock: &mut bind::OwnerLock, _own: Pair) -> Draw {
    Draw(Tenancy {
        authority: crate::soak::tenure_authority(lock),
        records: None,
    })
}

pub(crate) fn read_step<P: crate::storage::Platform, D: crate::storage::Disk>(
    _volume: &mut crate::storage::Volume<'_, '_, P, D>,
    records: &mut Records,
    _closed: &mut u32,
) -> Result<(), crate::soak::SoakFailure> {
    match *records {}
}

pub(crate) fn format<P: crate::storage::Platform, D: crate::storage::Disk>(
    volume: &mut crate::storage::Volume<'_, '_, P, D>,
    _records: Option<&mut Records>,
) -> Result<(), crate::soak::SoakFailure> {
    volume
        .format()
        .map_err(|outcome| crate::soak::SoakFailure::Metadata { outcome })
}

pub(crate) fn begin_replay<P: crate::storage::Platform, D: crate::storage::Disk>(
    volume: &mut crate::storage::Volume<'_, '_, P, D>,
    _records: Option<&mut Records>,
) -> Result<Option<bool>, crate::soak::SoakFailure> {
    if volume.readiness() != crate::storage::Readiness::Loaded {
        return Ok(Some(false));
    }
    let feed = volume.storage().feed;
    Ok(Some(volume.begin_replay(feed, 0).is_ok()))
}

pub(crate) fn window_open<P: crate::storage::Platform, D: crate::storage::Disk>(
    _volume: &mut crate::storage::Volume<'_, '_, P, D>,
) -> bool {
    true
}

macro_rules! head_form {
    ($($tokens:tt)*) => {};
}
pub(crate) use head_form;

pub(crate) fn serving() -> (crate::net::serving::Serving, Option<String>) {
    (crate::net::serving::Serving::start(Duration::MAX), None)
}

pub(crate) enum HeldLog {}

impl HeldLog {
    pub(crate) unsafe fn begin() -> Option<Self> {
        None
    }

    pub(crate) unsafe fn begin_at(_latched: bool) -> Option<Self> {
        None
    }

    pub(crate) fn aside() {}
}

/// The start form's measure command draws the fixture authority, whose clock stays at 0 inside a window of `u64::MAX` microseconds, under the fixture's limits. `window_ended` and `serving_member` return `None`.
pub(crate) use draw as draw_bounded;

pub(crate) fn bounded_limits() -> ReservationLimits {
    ReservationLimits::new(2, 2, 10, 10)
        .expect("two registrants, two commands and deadlines above zero")
}

pub(crate) fn window_ended<P: crate::storage::Platform, D: crate::storage::Disk>(
    _volume: &mut crate::storage::Volume<'_, '_, P, D>,
) -> Option<&'static str> {
    None
}

pub(crate) fn serving_member() -> Option<serde_json::Value> {
    None
}

pub(crate) enum Journal {}

impl Journal {
    pub(crate) fn opened<'a, R: super::owner::CellRig<'a>>(
        _rig: &mut R,
        _volume: &mut crate::storage::warm_cycle::RigVolume<'_, 'a, R::Disk>,
        _plan: super::journal::Planned,
        _hooks: (super::journal::Clock<'_>, super::journal::Admit<'_>),
    ) -> Result<Self, super::owner::Cut> {
        Err(super::owner::Cut::new("journal: the start form opens none"))
    }

    pub(crate) fn stopped<'a, R: super::owner::CellRig<'a>>(
        &mut self,
        _rig: &mut R,
        _volume: &mut crate::storage::warm_cycle::RigVolume<'_, 'a, R::Disk>,
        _hooks: (super::journal::Clock<'_>, super::journal::Admit<'_>),
    ) -> Result<Option<super::journal::Ended>, super::owner::Cut> {
        match *self {}
    }

    pub(crate) fn certify(
        &mut self,
        _storage: &Storage<TestPlatform>,
    ) -> Result<(), super::owner::Cut> {
        match *self {}
    }

    pub(crate) fn refused(&mut self, _storage: &Storage<TestPlatform>) -> super::journal::Refused {
        match *self {}
    }

    pub(crate) fn counts(&self) -> super::journal::Counts {
        match *self {}
    }

    pub(crate) fn acked(&mut self, _records: u64, _bytes: u64) {
        match *self {}
    }

    pub(crate) fn staged(&mut self, _bytes: u64) {
        match *self {}
    }

    pub(crate) fn record(&self) -> &crate::failover::records::ShardRecord {
        match *self {}
    }

    pub(crate) fn stored(&self) -> super::journal::Stored {
        match *self {}
    }

    pub(crate) fn covered(
        &mut self,
        _key: &[u8; 32],
        _versions: (u64, u64),
    ) -> Result<bool, super::owner::Cut> {
        match *self {}
    }

    pub(crate) fn beside<D: crate::storage::Disk>(
        &mut self,
        _volume: &mut crate::storage::warm_cycle::RigVolume<'_, '_, D>,
        _starts: bool,
    ) -> Result<(), super::owner::Cut> {
        match *self {}
    }

    pub(crate) fn pace(&self) -> (u64, u32) {
        match *self {}
    }

    pub(crate) fn lends<D: crate::storage::Disk>(
        &self,
        _volume: &mut crate::storage::warm_cycle::RigVolume<'_, '_, D>,
    ) {
        match *self {}
    }

    pub(crate) fn laid(_keys: u64, _most: u64) -> Option<(u64, u64)> {
        None
    }

    pub(crate) fn regions() -> std::ops::RangeInclusive<u64> {
        1..=0
    }

    pub(crate) fn share(
        _recovery: &crate::storage::RecoveryLimits,
        _sized: (usize, usize),
        _paced: (u32, u64),
    ) -> Result<Option<crate::storage::HostShare>, String> {
        Err("journal: the start form opens none".to_owned())
    }

    pub(crate) fn planned(
        _layout: crate::failover::records::Layout,
        _storage: &Storage<TestPlatform>,
        _facts: Option<&crate::storage::AttachFacts>,
    ) -> Option<super::journal::Planned> {
        None
    }

    pub(crate) fn members(_storage: &Storage<TestPlatform>) -> usize {
        0
    }

    pub(crate) fn drained<'a, R: super::owner::CellRig<'a>>(
        &mut self,
        _rig: &mut R,
        _volume: &mut crate::storage::warm_cycle::RigVolume<'_, 'a, R::Disk>,
        _admit: super::journal::Admit<'_>,
    ) -> Result<(), super::owner::Cut> {
        match *self {}
    }

    pub(crate) fn begun<'a, R: super::owner::CellRig<'a>>(
        _rig: &mut R,
        _volume: &mut crate::storage::warm_cycle::RigVolume<'_, 'a, R::Disk>,
        _laid: (
            crate::failover::records::Layout,
            Option<&super::journal::Stored>,
        ),
        _admit: super::journal::Admit<'_>,
    ) -> Result<Self, super::owner::Cut> {
        Err(super::owner::Cut::new("journal: the start form opens none"))
    }

    pub(crate) fn last<'a, R: super::owner::CellRig<'a>>(
        &mut self,
        _rig: &mut R,
        _volume: &mut crate::storage::warm_cycle::RigVolume<'_, 'a, R::Disk>,
        _admit: super::journal::Admit<'_>,
    ) -> Result<crate::storage::warm_cycle::Captured, super::owner::Cut> {
        match *self {}
    }

    pub(crate) fn blocks(&self, _storage: &Storage<TestPlatform>) -> Option<u64> {
        match *self {}
    }

    pub(crate) fn region(&self) -> u64 {
        match *self {}
    }
}

/// The arrival of a fill's body in fragments as the start form names it: a type with no value. The start commit's crate holds no body checker, no lending fill and no edged hold, and the start form's input check refuses the word `fragments`, so no pool holds an arrival and no method here is reached.
pub(crate) enum Arrival {}

impl Arrival {
    pub(crate) fn cut(&self, _len: usize) -> Option<(super::arrival::Parts, usize)> {
        match *self {}
    }

    pub(crate) fn lay<'a>(
        &self,
        _pool: &super::ops::Pool,
        _arena: &'a crate::storage::BufferArena<TestPlatform>,
        _recovery: Option<crate::storage::CpuSet>,
    ) -> Result<Buffers<'a>, String> {
        match *self {}
    }

    pub(crate) fn offer(
        &self,
        _pool: &super::ops::Pool,
        _id: u64,
        _object: (u64, u64, usize),
    ) -> Option<usize> {
        match *self {}
    }

    pub(crate) fn begins(&self, _id: u64, _at_us: u64) -> u64 {
        match *self {}
    }

    pub(crate) fn turn(&self, _at_us: u64) {
        match *self {}
    }

    pub(crate) fn receive(&self) {
        match *self {}
    }

    pub(crate) fn hand_over(&self, _buffers: &mut Buffers<'_>) {
        match *self {}
    }

    pub(crate) fn verdicts(&self, _buffers: &mut Buffers<'_>) {
        match *self {}
    }

    pub(crate) fn lend<'s, 'a, D: crate::storage::Disk>(
        &self,
        _slot: usize,
        _buffers: &Buffers<'a>,
        _fill: &mut crate::storage::WritableFill<'s, 'a, TestPlatform>,
        _volume: &mut crate::storage::warm_cycle::RigVolume<'s, 'a, D>,
    ) -> super::arrival::Lent {
        match *self {}
    }

    pub(crate) fn dropped(&self, _slot: usize) {
        match *self {}
    }

    pub(crate) fn ended(&self, _slot: usize) {
        match *self {}
    }

    pub(crate) fn record(&self) -> (serde_json::Value, serde_json::Value) {
        match *self {}
    }

    pub(crate) fn waited(&self, _fills: u64) {
        match *self {}
    }

    pub(crate) fn closed(&self, _phase: &'static str) {
        match *self {}
    }
}

/// The buffers of an arrival as the start form names them: a type with no value, which borrows the arena as the head form's does.
pub(crate) struct Buffers<'a>(std::convert::Infallible, std::marker::PhantomData<&'a ()>);

/// The pool as given where no turn is asked or no pool stands, as the head form answers there, and else an error: the start form lays no fragment.
pub(crate) fn arrival_over(
    pool: Option<super::ops::Pool>,
    _classes: &[super::ops::Class],
    _stride: usize,
    asked: Option<(super::arrival::Turn, u64)>,
) -> Result<Option<super::ops::Pool>, String> {
    match (pool.as_ref(), asked) {
        (Some(_), Some(_)) => Err("arrival: the start form lays no fragment".to_owned()),
        _ => Ok(pool),
    }
}

/// The bytes of a kept tail as the start form names them: a marker with the one value `NONE`, since the start commit's volume keeps no tail and its crate holds no type of those bytes.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) struct KeptBytes;

impl KeptBytes {
    pub(crate) const NONE: Self = Self;
}

/// The owner's rest until its certified end as the start form names it: a marker with the one value `NONE`, since the start commit's storage rests on no certified end.
#[cfg(test)]
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) struct Rest;

#[cfg(test)]
impl Rest {
    pub(crate) const NONE: Self = Self;
}

/// The kind of a turn as the start form names it: one value, since the start commit's mappings record states no kind.
#[cfg(test)]
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) struct Unkinded;

/// No pass: the start commit's owner holds no bound of turns or of time under which a turn skips its maintenance stage, so `tended` of `cell/ops.rs`, which skips the log's stage only while its count of skipped turns is below the first number and the time since the stage last ran is below the second, runs the stage in each turn that read a time.
pub(crate) const LOG_PASS: (u32, u64) = (0, 0);

/// The one kind of a turn that a case writes by hand.
#[cfg(test)]
pub(crate) const UNMAPPED: Unkinded = Unkinded;

/// Whether a publication's refusal is the suffix log's: the start commit's variant carries no shortage.
pub(crate) fn history_refused(error: &crate::storage::FillPublishError) -> bool {
    matches!(error, crate::storage::FillPublishError::History)
}

/// Nothing: the start commit's `VolumeConfig` holds no bytes of a kept tail, and the start form's `keeps` answers false, so no plan states them.
pub(crate) fn kept_tail(_volume: &mut crate::storage::VolumeConfig, _bytes: KeptBytes) {}

/// Nothing held: the cases of the start commit share no bound of their process's memory, so a case of the start tree takes no part of one.
#[cfg(test)]
pub(crate) fn holding_mib(_mib: u32) {}

/// No lend, for every volume: the start commit's volume lends no fill and its report counts no lend.
pub(crate) fn lends_checked<D: crate::storage::Disk>(
    _volume: &crate::storage::warm_cycle::RigVolume<'_, '_, D>,
) -> u64 {
    0
}

/// The start commit's `Storage::invalidate` of `key`, which spares no resident and so asks `_spares` nothing.
pub(crate) fn invalidated(
    storage: &Storage<TestPlatform>,
    key: &[u8; 32],
    _spares: impl Fn(crate::storage::CacheVersion) -> bool,
    tries: usize,
    budget: &mut crate::storage::WorkBudget,
) -> Result<crate::storage::Invalidation, crate::storage::InvalidateError> {
    storage.invalidate(key, tries, budget)
}

/// No seat and no error: the start commit's `CpuSet` seats no thread under a memory policy, so the thread keeps the policy it has.
pub(crate) fn seated(_set: &crate::storage::CpuSet) -> io::Result<Option<io::Error>> {
    Ok(None)
}

/// Nothing: the start commit's volume lends no fill ahead of a certified end and holds no such end.
pub(crate) fn cold_lent<P: crate::storage::Platform, D: crate::storage::Disk>(
    _volume: &mut crate::storage::Volume<'_, '_, P, D>,
) {
}

/// Nothing: the start commit's capture states no key pair, and its cut holds none.
pub(crate) fn cut_keyed(
    _storage: &Storage<TestPlatform>,
    _cut: &mut crate::storage::checkpoint::Cut,
) {
}

/// Nothing: the start commit's test platform holds no such word. The start form builds the storage of an input check over a heap platform ([`platform_on`]), whose drop drains the reservations that are still live and unmaps each.
pub(crate) fn returning(_storage: &Storage<TestPlatform>) {}

/// Nothing, as [`returning`]: the start commit's arena names no platform.
pub(crate) fn arena_returning(_arena: &crate::storage::BufferArena<TestPlatform>) {}

/// `Ok`: the start commit's storage rests on no certified end, and the start form's `Rest` holds the one value `NONE`.
#[cfg(test)]
pub(crate) fn rested(
    _storage: &Storage<TestPlatform>,
    _rest: Rest,
) -> Result<(), std::convert::Infallible> {
    Ok(())
}

/// Whether a maintenance report's domain is short of a mark, by the rule of the start commit's `DomainReport::short`, which that crate keeps private: a domain with a member whose placeable units less its escrow, with the units in flight, stand below its low mark, or whose free slots with those in flight stand below its slot mark.
#[cfg(test)]
pub(crate) fn domain_short(domain: &crate::storage::DomainReport) -> bool {
    let units = domain.placeable_units.saturating_sub(domain.escrow_units) + domain.in_flight_units;
    let slots = domain.free_slots + domain.in_flight;
    domain.members > 0 && (units < domain.low_units || slots < domain.min_free_slots)
}

/// 0: the start commit's report counts no slot of a fill apart.
#[cfg(test)]
pub(crate) fn filling_slots(_domain: &crate::storage::DomainReport) -> usize {
    0
}

/// Nothing: the start commit's `VolumeConfig` holds no word of shared tails, and the start form's `shares` answers false, so no plan shares them.
pub(crate) fn shared_tail(_volume: &mut crate::storage::VolumeConfig, _shared: bool) {}

/// Copies the next entry of the storage's capture into a clean stop's cut by the start commit's `capture_visit` over one slot and `Cut::push`, which takes the entry that the capture lends: its capture hands an entry alone, with no read mark and no tail unit beside it. The outer error is the capture's, and the inner one is the cut's refusal of the entry.
pub(crate) fn cut_pushed(
    storage: &Storage<TestPlatform>,
    counter: u32,
    cut: &mut crate::storage::checkpoint::Cut,
    budget: &crate::storage::EngineBudget,
) -> Result<
    Result<(), crate::storage::recovery::checkpoint::EncodeRefusal>,
    crate::storage::CaptureError,
> {
    let mut copied = Ok(());
    storage.capture_visit(counter, 1, |entry| copied = cut.push(entry, budget))?;
    Ok(copied)
}

/// Ends the queue of a simulated drive through its driver, ahead of the driver's drop by `stop_driver` of `cell/sim.rs`: the start commit's control holds no call that drops a queue, so the driver is stopped under `QuiesceMode::Reset`, which drops each pending command and each posted completion. The reset also marks the device gone, logs `Event::Stopped` and counts one call of the driver. `control` is the control of `disk`, and a quiesce that a case scripted on it holds up to this call.
///
/// # Panics
///
/// Where the driver answers the reset with another status than `Stopped`: `control` is then no control of `disk`, and the queue of `disk` stands.
#[cfg(test)]
pub(crate) fn queue_reset(
    control: &crate::storage::device::sim::SimControl,
    disk: &mut impl crate::storage::Disk,
) {
    control.set_quiesce(crate::storage::device::sim::QuiesceMode::Reset);
    let reset = disk.quiesce();
    assert_eq!(reset, crate::storage::QuiesceStatus::Stopped);
}

/// Nothing: the start form ends the queue through the driver, ahead of its drop, in [`queue_reset`], since the start commit's simulated drive holds no call that ends a dropped driver's queue.
#[cfg(test)]
pub(crate) fn queue_ended(_control: &crate::storage::device::sim::SimControl) {}

/// Hands the bytes of the running test executable to `each` as one block, read whole from the path that `std::env::current_exe` answers: the start commit's crate holds no reader that hands them in blocks, so the start form holds this one of its own.
#[cfg(test)]
pub(crate) fn executable_blocks(mut each: impl FnMut(&[u8])) -> io::Result<()> {
    each(&std::fs::read(std::env::current_exe()?)?);
    Ok(())
}

pub(crate) fn planned_record() -> crate::failover::records::ShardRecord {
    crate::storage::store_tests::record()
}

pub(crate) use crate::storage::recovery::session_at;

#[cfg(test)]
pub(crate) fn shard_held(lock: &bind::OwnerLock) -> Result<super::replace::Held, String> {
    type Read = Result<super::replace::Held, String>;
    let given = lock;
    let lacking = "this tree's store holds no single-reach record".to_owned();
    let held: Cell<Read> = Cell::new(Err(lacking));
    head_form! {
        fn held_over(lock: &bind::OwnerLock) -> Read {
            use crate::failover::records::{LabelState, ShardRecord};
            use crate::storage::store::Key;
            let (mut client, (shard, host, _)) = crate::soak::gated_client(lock)?;
            let read = client
                .read::<ShardRecord>(Key::Shard(shard))
                .map_err(|error| format!("soak store: {error:?}"))?;
            let record = read.value();
            let committed = (record.label).filter(|label| label.state == LabelState::Committed);
            Ok(super::replace::Held {
                generation: record.generation.get(),
                owner: record.owner.get(),
                attempts: record.attempts,
                active: record.active.as_str().to_owned(),
                own: record.owner == host,
                single: record.reach != Reach::Shared,
                label: committed.map(|label| super::tools::hex(&label.id.bytes())),
            })
        }
        held.set(held_over(given));
    }
    let _ = given;
    held.into_inner()
}

#[cfg(test)]
pub(crate) const PARKS: &str =
    "storage::device::spdk::hardware_tests::cell::binding::kinds::gated_owner";

/// The config the bind step is asked at a table of `depth`, the one [`asked_of`] gives for no pairs: the start commit's config holds a queue depth and two timeouts alone, so the start form reads no record through the lock.
pub(crate) fn asked(depth: u16, _lock: &OwnerLock) -> SpdkConfig {
    super::device::asked_of(depth, None)
}

/// The queue grant as the start form names it, for the `part` that `cell/device.rs` reads off a grant. The start commit's identify data states no grant, and no value of this type can be made: its second member is of a type that has no value.
#[derive(Clone, Copy)]
pub(crate) struct Ungranted {
    pub(crate) part: u32,
    _never: std::convert::Infallible,
}

/// No grant, for all facts: the start commit's attach facts state no kind and its identify data no queue grant.
pub(crate) fn queue_granted(_facts: Option<&AttachFacts>) -> Option<(u32, Ungranted)> {
    None
}

/// Writes the member `queue` of `io` as null and answers `false`: the start commit states no grant, so no attach falls short of one.
pub(crate) fn queue_noted(
    mut io: serde_json::Value,
    _granted: Option<(u32, Ungranted)>,
) -> (serde_json::Value, bool) {
    io["queue"] = serde_json::Value::Null;
    (io, false)
}

/// Locks nothing and says nothing: the start commit's platform holds no lock of the program's pages.
pub(crate) fn lock_program(_arena: &crate::storage::BufferArena<TestPlatform>) {}

/// [`OwnerLock::acquire`] on `held`, under the retry of [`once_free`].
#[cfg(test)]
pub(super) fn acquired_once_free(held: &Path) -> io::Result<OwnerLock> {
    once_free(|| OwnerLock::acquire(held))
}

/// The lifecycle lock of `dir`, under the retry of [`once_free`].
#[cfg(test)]
pub(super) fn lifecycle_once_free(dir: &Path) -> io::Result<File> {
    once_free(|| super::commands::lifecycle(dir))
}

/// `once_free` calls `ask` at least once and returns its answer, unless that answer is `WouldBlock` and less than ten seconds have passed since the first call: it then sleeps 1 ms and asks again. The bound waits out a child process that another case of this test process started and that keeps its inherited copy of a released lock's descriptor until its `exec`.
#[cfg(test)]
fn once_free<T>(mut ask: impl FnMut() -> io::Result<T>) -> io::Result<T> {
    let first = Instant::now();
    loop {
        let answer = ask();
        let busy = (answer.as_ref()).is_err_and(|error| error.kind() == io::ErrorKind::WouldBlock);
        if !busy || first.elapsed() >= Duration::from_secs(10) {
            return answer;
        }
        std::thread::sleep(Duration::from_millis(1));
    }
}

/// The start form's own read of the two roads by which a kernel moves a huge page by itself, since the start commit's crate reads neither: the words by which a start refuses `host`, which open `registration: Frames:` and name each road the read does not show closed. Under `early`, the caller's allowance of a start with no IOMMU, it leaves the roads unread only where a guest IOMMU reads present: a start that left them unread keeps no allowance for its registrations ([`posture_started`] and [`posture_policy`]), so the start commit's registration, which looks for the guest IOMMU again, refuses at its own mode step where that look finds none. Under every other reading of the guest IOMMU, one that did not read among them, it reads both, whatever VFIO's mode reads: the start commit's registration reads that mode again and holds no check of the roads, so a mode that read off here and reads on there would hand a device a page's physical address with no road read. With no guest IOMMU and the mode off, that registration admits no posture, so the read refuses no start that could succeed. A contiguous memory area is closed where `CmaTotal` of `meminfo` reads 0, or where the text holds no line of the areas and one `Hugepagesize` line; either field is a count of kibibytes whose bytes fit a `u64`. Soft offlining is closed where `vm.enable_soft_offline` reads 0, or where the kernel has neither that switch nor `vm.memory_failure_recovery`. A file or a value of the roads that does not read shows no closed road. Each name is looked up in the directory held ahead of it, through that directory's descriptor and with no link followed, so only a name that the held directory does not hold is the kernel's own absence: `sys`, `vm` and each file below the root of `proc`. A regular file is pinned, its type is read on the pin, and it is read through the pin's path under the descriptor alias, with no wait, where it stands on the mount of its root; a pin that does not open again is an error and no absence. `memory_failure_recovery` is never opened: its entry is judged by the metadata that the held `vm` gives for its name. A road opened behind the read is not seen. It reads nothing where `early` is clear and refuses nothing there: the start commit's registration refuses a posture it does not admit at its own mode step, behind the environment's start.
pub(crate) fn posture_refused(host: &Host, early: bool) -> Option<String> {
    if !early {
        return None;
    }
    roads_read(host, Path::new(state::ALIAS)).err()
}

/// [`posture_refused`] under the allowance, with `alias` in the place of the root under which a thread opens a descriptor it holds again: a case hands it a root that does not stand.
#[cfg(test)]
pub(crate) fn posture_through(host: &Host, alias: &Path) -> Option<String> {
    roads_read(host, alias).err()
}

thread_local! {
    /// Whether the last start of this thread, a call of [`posture_started`], read both roads, found both closed and got its environment. A thread with no start holds `false`.
    static ROADS_CLOSED: Cell<bool> = const { Cell::new(false) };
}

/// What `start` makes, called only where the read of [`posture_refused`] gives no words for `host` under `early`; where it gives some, they are the refusal and `start` is not called. The roads are read here, ahead of `start`, and at no registration. Each call makes its thread's answer anew, and [`posture_policy`] reads it: from the call's first line the answer allows nothing, and it holds that the start read both roads and found both closed only once `start` has made its environment. So a start under a clear allowance, a start that left the roads unread under a guest IOMMU, a start that the read refuses and a start that `start` refuses each leave an answer that allows nothing, whatever a start ahead of them left. The crate's environment belongs to the thread that initialized it, and a registration borrows it, so a registration runs on the thread of its start and no start of another thread changes its answer.
pub(crate) fn posture_started<E>(
    host: &Host,
    early: bool,
    start: impl FnOnce() -> Result<E, Refused>,
) -> Result<E, Refused> {
    ROADS_CLOSED.set(false);
    let closed = match early {
        true => roads_read(host, Path::new(state::ALIAS)).map_err(Refused::new)?,
        false => false,
    };
    let started = start()?;
    ROADS_CLOSED.set(closed);
    Ok(started)
}

/// The policy a registration on this thread gets under `early`, the caller's allowance of a start with no IOMMU: the allowance only where the last start of this thread, a call of [`posture_started`], read both roads, found both closed and got its environment. The start commit's registration looks for the guest IOMMU again and reads no road, and its rule takes physical addresses where that look finds none, VFIO's mode reads on and the policy allows it. So where the start saw a guest IOMMU and left the roads unread, and where this thread made no start, the policy allows nothing, and a registration that finds no guest IOMMU refuses at its own mode step. The answer is a cell of the thread: no file is read here.
pub(crate) fn posture_policy(early: bool) -> crate::native::DmaPolicy {
    crate::native::DmaPolicy {
        allow_no_iommu: early && ROADS_CLOSED.get(),
    }
}

/// Whether a read under the allowance found both roads closed: `Ok(false)` where a guest IOMMU reads present and the roads stay unread, `Ok(true)` where it read both and both read closed, and the refusal's words where it read both and either does not.
fn roads_read(host: &Host, alias: &Path) -> Result<bool, String> {
    if host.0.guest_iommu() == Some(true) {
        return Ok(false);
    }
    let roads = [
        contiguous_road(&host.0.proc, alias),
        offline_road(&host.0.proc, alias),
    ];
    let roads: Vec<String> = roads.into_iter().flatten().collect();
    let opening = "registration: Frames: no IOMMU pins a huge page here, and the kernel may move one that a device addresses";
    match roads.is_empty() {
        true => Ok(true),
        false => Err(format!("{opening}: {}", roads.join("; and "))),
    }
}

/// The most bytes a read of the roads takes of one file.
const FRAME_BYTES: usize = 1 << 16;

/// The entry at `name` in the directory `held`, opened through that directory's descriptor with `flags` and no link followed at the name. `Ok(None)` where the directory holds no such name, which `openat` reports as `ENOENT` for a held directory that stands: the kernel's own absence. Every other failure is an error.
fn frame_entry(held: &File, name: &str, flags: libc::c_int) -> io::Result<Option<File>> {
    use std::os::fd::FromRawFd;
    let name = std::ffi::CString::new(name)?;
    let flags = flags | libc::O_NOFOLLOW | libc::O_CLOEXEC;
    // SAFETY: `held` keeps its descriptor open across the call, and `name` is a NUL-terminated string that lives through it.
    let opened = unsafe { libc::openat(held.as_raw_fd(), name.as_ptr(), flags) };
    if opened >= 0 {
        // SAFETY: `openat` returned a descriptor that no other value owns.
        return Ok(Some(unsafe { File::from_raw_fd(opened) }));
    }
    let error = io::Error::last_os_error();
    match error.raw_os_error() {
        Some(libc::ENOENT) => Ok(None),
        _ => Err(error),
    }
}

/// The directory that `names` lead to below `root`, held by its descriptor. `root` is opened as a directory with no link followed, and each name is then looked up in the directory held ahead of it ([`frame_entry`]) and must stand on the mount of `root` (`held_on` of `cell/measure.rs`). `Ok(None)` where a name is absent from the directory held ahead of it. A link at a name, an entry of another type and a directory of another mount are errors.
fn frame_directory(root: &Path, own: libc::c_long, names: &[&str]) -> io::Result<Option<File>> {
    let mut held = super::measure::held_directory(root, own, root)?;
    for name in names {
        let Some(next) = frame_entry(&held, name, libc::O_RDONLY | libc::O_DIRECTORY)? else {
            return Ok(None);
        };
        held = super::measure::held_on(root, own, next)?;
    }
    Ok(Some(held))
}

/// The text of the regular file at `name` in the directory `held` under `root`: `Ok(None)` where the directory holds no such name, and an error for a link, an entry of another type, a pin that does not open again under `alias`, an entry on another mount than the root's, and a text above [`FRAME_BYTES`] bytes or outside UTF-8. The steps behind the lookup are the checked reader's: `reopened` of `cell/state.rs` and `base` and `shown_on` of `cell/measure.rs`.
fn frame_text(
    (root, own): (&Path, libc::c_long),
    held: &File,
    name: &str,
    alias: &Path,
) -> io::Result<Option<String>> {
    let Some(pinned) = frame_entry(held, name, libc::O_PATH)? else {
        return Ok(None);
    };
    let file = state::reopened(pinned, name, alias)?;
    if !file.metadata()?.is_file() {
        return Err(io::Error::other("the entry is no regular file"));
    }
    let Some((_root, base)) = super::measure::base(root, own) else {
        return Err(io::Error::other("the root shows no mount"));
    };
    let bytes = super::measure::shown_on(base, file, FRAME_BYTES, |_| true)?;
    match String::from_utf8(bytes) {
        Ok(text) => Ok(Some(text)),
        Err(_) => Err(io::ErrorKind::InvalidData.into()),
    }
}

/// The road of a contiguous memory area as the text of `meminfo` under `proc` shows it, in the refusal's words: `None` where it reads closed.
fn contiguous_road(proc: &Path, alias: &Path) -> Option<String> {
    let unread = "CmaTotal of /proc/meminfo gives no reading, and a start needs it at 0";
    let own = libc::PROC_SUPER_MAGIC;
    let meminfo = frame_directory(proc, own, &[])
        .and_then(|held| frame_text((proc, own), &held.expect("the root"), "meminfo", alias));
    let Ok(Some(text)) = meminfo else {
        return Some(unread.to_owned());
    };
    // A field is one line of its name, a colon, spaces, decimal digits and ` kB`: a count of kibibytes whose bytes fit a `u64`.
    let kibibytes = |name: &str| {
        let mut values =
            (text.lines()).filter_map(|line| line.strip_prefix(name)?.strip_prefix(':'));
        let (value, None) = (values.next()?, values.next()) else {
            return None;
        };
        let count = value.strip_suffix(" kB")?.trim_start_matches(' ');
        let digits = !count.is_empty() && count.bytes().all(|digit| digit.is_ascii_digit());
        let fits = |count: &u64| digits && count.checked_mul(1024).is_some();
        count.parse::<u64>().ok().filter(fits)
    };
    let total = match text.lines().any(|line| line.starts_with("Cma")) {
        true => kibibytes("CmaTotal"),
        false => kibibytes("Hugepagesize").map(|_| 0),
    };
    match total {
        Some(0) => None,
        Some(total) => Some(format!(
            "CmaTotal: {total} kB: take numa_cma= off the kernel's command line, add cma=0 there and boot the host"
        )),
        None => Some(unread.to_owned()),
    }
}

/// Whether the held `vm` holds the entry of the handling of memory failures, by its metadata alone and with no open: `Ok(false)` where `vm` holds no such name, `Ok(true)` for a regular file on the device of `vm`, and an error for anything else.
fn handling(vm: &File) -> io::Result<bool> {
    let mut found = std::mem::MaybeUninit::<libc::stat>::zeroed();
    let name = c"memory_failure_recovery";
    let flags = libc::AT_SYMLINK_NOFOLLOW;
    // SAFETY: `vm` keeps its descriptor open across the call, `name` is a NUL-terminated string, and `found` is writable for one `stat` record.
    if unsafe { libc::fstatat(vm.as_raw_fd(), name.as_ptr(), found.as_mut_ptr(), flags) } != 0 {
        let error = io::Error::last_os_error();
        return match error.raw_os_error() {
            Some(libc::ENOENT) => Ok(false),
            _ => Err(error),
        };
    }
    // SAFETY: the call returned 0, so it wrote the record.
    let found = unsafe { found.assume_init() };
    let regular = found.st_mode & libc::S_IFMT == libc::S_IFREG;
    match regular && found.st_dev == vm.metadata()?.dev() {
        true => Ok(true),
        false => Err(io::Error::other(
            "the entry is no file of the held directory",
        )),
    }
}

/// The road of soft offlining as the two entries of `sys/vm` under `proc` show it, in the refusal's words: `None` where it reads closed. `vm` is held ahead of both lookups, and each entry is looked up through its descriptor. The switch is read as the kernel writes it, one digit and at most one line feed; a padded value gives no reading here, where the crate's reader trims white space, so the start form refuses where the head form reads `0`. The entry of the handling is judged by [`handling`]: a regular file on the device of the held `vm` is the handling present, no entry at its name is the handling absent, and anything else is no reading. A regular file mounted over the entry reads as the handling present where it stands on the device of `vm`, since the device number does not tell it from the kernel's own, and as no reading where it stands on another device; both refuse, and only an absent name reads as no handling.
fn offline_road(proc: &Path, alias: &Path) -> Option<String> {
    let unread = "vm.enable_soft_offline gives no reading, and a start needs it at 0";
    let own = libc::PROC_SUPER_MAGIC;
    let Ok(Some(vm)) = frame_directory(proc, own, &["sys", "vm"]) else {
        return Some(unread.to_owned());
    };
    match frame_text((proc, own), &vm, "enable_soft_offline", alias) {
        Ok(Some(text)) => match text.strip_suffix('\n').unwrap_or(&text) {
            "0" => None,
            "1" => Some("vm.enable_soft_offline = 1: set vm.enable_soft_offline=0".to_owned()),
            _ => Some(unread.to_owned()),
        },
        Ok(None) => match handling(&vm) {
            Ok(false) => None,
            Ok(true) => Some(
                "a kernel that offlines pages softly and has no vm.enable_soft_offline: boot a kernel that has it and set vm.enable_soft_offline=0"
                    .to_owned(),
            ),
            Err(_) => Some(unread.to_owned()),
        },
        Err(_) => Some(unread.to_owned()),
    }
}

/// The config a bind step is asked at a table of `depth`: the queue depth that `queue_depth` of `cell/device.rs` gives and no word of `_pairs`, since the start commit's config holds a queue depth and two timeouts alone.
pub(crate) fn asked_of(depth: u16, _pairs: Option<u32>) -> SpdkConfig {
    SpdkConfig {
        queue_depth: super::device::queue_depth(depth),
        ..super::super::CONFIG
    }
}

/// No run, for every volume: the start commit's volume joins no writes into runs, so none waits for a flush.
#[inline]
pub(crate) fn waiting_runs<D: crate::storage::Disk>(
    _volume: &crate::storage::Volume<'_, '_, TestPlatform, D>,
) -> u32 {
    0
}

/// Nothing: the start commit's `VolumeConfig` holds neither switch. Both act on joined writes alone, and the start form's plan refuses every join: the start commit's volume places a record at the best fit of its free-run index and holds no run.
pub(crate) fn fitted(
    _volume: &mut crate::storage::VolumeConfig,
    _best_fit: bool,
    _hold_full: bool,
) {
}

/// Nothing: the start commit's `VolumeConfig` holds no `payload_parts`. The start form's plan selects no shape and its `parts` answers 1 for every kind, so the one value that could reach this call is the one part the start commit's volume lays its payload in.
pub(crate) fn parted(_volume: &mut crate::storage::VolumeConfig, _parts: u32) {}

/// Neither switch, for every kind: the start commit holds no attach shape, so no row states one.
pub(crate) fn fit(_kind: &str) -> (bool, bool) {
    (false, false)
}

/// `none` as given, for every kind: the start commit holds no attach shape, so no row states the bytes of a kept tail. It holds no type of those bytes either, so the function takes and returns any type.
pub(crate) fn kept_bytes<T>(_kind: &str, none: T) -> T {
    none
}

/// `validated` as given: the start commit holds no host plan and its volume keeps no tails.
pub(crate) fn kept(
    _config: crate::storage::StorageConfig,
    validated: crate::storage::ValidatedConfig,
    _index: &crate::index::ValidatedIndex,
    _total: usize,
) -> crate::storage::ValidatedConfig {
    validated
}
