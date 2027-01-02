//! Cell commands check the recorded EBS volume against the admitted serial through the owner lock, and name an EBS volume in each resolution and bind request.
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
use super::measure::{Ahead, Left, MODEL, NO_END, NODE_POLL, PAIR, Unlocated, marked};
use super::owner::{Refused, mount_root};
use super::record::Binding;
use super::state;
use super::tools::sha256_of;
use crate::bind::{
    self, BindError, BindRequest, Controller, DeviceKind, DeviceRequest, IdentityError, Mappings,
    MappingsError, NvmeBinding, VfioPosture, WcManifest, serial_of,
};
pub(crate) use crate::bind::{Census, Kernel, Started, SysfsKernel};
use crate::failover::evidence::Pair;
use crate::native::ArenaRegistration;
use crate::storage::recovery::{Area, AreaRefusal};
use crate::storage::test_platform::TestPlatform;
use crate::storage::{AttachFacts, Crc32c, PersistenceProfile, ReservationLimits, Storage};

mod kinds;
#[cfg_attr(
    not(test),
    expect(
        unused_imports,
        reason = "the composed measure, a module of the test build, alone calls `by_kind` and `labelled`"
    )
)]
pub(crate) use kinds::{by_kind, kinds_subcommand, labelled};

pub(crate) mod proof;
pub(crate) use proof::{claimed, quiet};
#[cfg(test)]
mod quiet_tests;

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
pub(crate) struct Recorded(NvmeBinding, Mappings);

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
        (self.0.resolve(&DeviceRequest::stated(None, serial, None)))
            .map(Resolved)
            .map_err(|error| format!("{error:?}"))
    }

    pub(crate) fn untyped_identity(&self) -> Option<(&'static str, (u16, u16))> {
        None
    }

    pub(crate) fn located(&self, serial: &str) -> Result<Resolved, Unlocated> {
        self.0
            .resolve(&DeviceRequest::stated(None, serial, None))
            .map(Resolved)
            .map_err(unlocated)
    }

    fn shown(&self, serial: &str) -> Result<Option<Resolved>, IdentityError> {
        match self.0.resolve(&DeviceRequest::stated(None, serial, None)) {
            Err(IdentityError::NotFound) => Ok(None),
            found => found.map(|controller| Some(Resolved(controller))),
        }
    }
}

fn unlocated(error: IdentityError) -> Unlocated {
    let unread = match &error {
        IdentityError::Attribute(name) => Some(*name),
        IdentityError::KindModel { read: None, .. } => Some(MODEL),
        IdentityError::KindPci { read: None, .. } => Some(PAIR),
        _ => None,
    };
    Unlocated {
        answer: format!("{error:?}"),
        absent: matches!(
            error,
            IdentityError::NotFound | IdentityError::Namespaces(0)
        ),
        unread: unread.map(str::to_owned),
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
    SpdkDisk::attach_without_authority(&host.0, &lock.0, registration, config, own, limits)
}

pub(crate) fn authority_pair(authority: &crate::storage::ServingAuthority) -> Option<Pair> {
    crate::storage::gate_fixture::token_pair(authority)
}

type Seal = (Crc32c, crate::storage::device::BlockWrite);

pub(crate) fn seal(storage: &Storage<TestPlatform>) -> Option<Seal> {
    Some((Crc32c::detect(), storage.block_write()?))
}

pub(crate) fn area(
    profile: PersistenceProfile,
    units: u64,
    facts: &AttachFacts,
) -> Result<Area, AreaRefusal> {
    Area::new(profile, units, facts.block_write)
}

/// The authority a cold open attaches under, which carries `layout` to the attach in a tree whose attach binds a layout.
pub(crate) fn cold_authority(
    authority: crate::storage::ServingAuthority,
    layout: crate::failover::records::Layout,
) -> crate::storage::ServingAuthority {
    authority.laid_out(layout)
}

pub(crate) fn generation_wait(authority: &crate::storage::ServingAuthority) -> std::time::Duration {
    std::time::Duration::from_micros(authority.generation_wait_us())
}

#[cfg(test)]
pub(crate) fn warm_sourced(authority: &crate::storage::ServingAuthority) -> bool {
    authority.warm().is_some()
}

/// One try at the capture mutex for a membership change, with a poisoned mutex settled.
pub(crate) fn membership(
    storage: &Storage<TestPlatform>,
) -> Result<MutexGuard<'_, crate::storage::recovery::Capture>, crate::storage::GateError> {
    storage.pool().capture_membership_guard()
}

pub(crate) fn joined(volume: &mut crate::storage::VolumeConfig, join: u32) -> Result<(), String> {
    volume.write_join = join;
    Ok(())
}

pub(crate) fn joins(join: u32) -> bool {
    let _ = join;
    true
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
        apart_units: u64::MAX,
        read_units: 0,
        spare_rights: 0,
    }
}

/// The limits of a suffix log that a case opens: the four values given, under a pacing deadline of 50 ms from an open block's first record.
#[cfg(test)]
pub(crate) fn suffix_limits(
    flush_ns: u32,
    queue_blocks: usize,
    oldest_ns: u64,
    uncertified: u64,
) -> crate::storage::recovery::suffix::SuffixLimits {
    crate::storage::recovery::suffix::SuffixLimits {
        flush_ns,
        queue_blocks,
        oldest_ns,
        uncertified,
        rest_ns: 50_000_000,
    }
}

pub(crate) fn checkpoint_run<P: crate::storage::Platform, D: crate::storage::Disk>(
    volume: &crate::storage::Volume<'_, '_, P, D>,
) -> u32 {
    volume.checkpoint_run()
}

pub(crate) fn stage_run<P: crate::storage::Platform, D: crate::storage::Disk>(
    volume: &mut crate::storage::Volume<'_, '_, P, D>,
    possible: &crate::storage::checkpoint::PossiblyNamed,
    stage: &mut crate::storage::checkpoint::StagedCheckpoint,
    (unit, count): (u32, u32),
) -> Result<(), crate::storage::UnitRefused> {
    volume.stage_unit_run(possible, stage, (unit, count))
}

pub(crate) fn run_written(slot: u32, unit: u32, count: u32) -> crate::storage::UnitDone {
    crate::storage::UnitDone::Written { slot, unit, count }
}

pub(crate) fn payload_written(report: &crate::storage::VolumeReport) -> (u64, u64) {
    (report.writes_submitted, report.write_members)
}

#[cfg(test)]
mod verdict_tests {
    use super::super::ops::{Op, Outcome};
    use super::super::owner::{CellRig, Opened, Storages, stop};
    use super::super::owner_tests::{
        KEYS, Scratch, all, clean_stop, drive, opened, private, put, shape, zero,
    };
    use super::super::sim::Sim;
    use super::super::state;
    use super::{area, seal};
    use crate::failover::records::ACTIVATION_UNIT;
    use crate::storage::Disk;
    use crate::storage::PersistenceProfile;
    use crate::storage::device::BlockWrite;
    use crate::storage::recovery::AreaRefusal;
    use crate::storage::test_platform::TestPlatform;
    use crate::storage::volume_fixture::OneBlock;

    #[test]
    fn the_seal_holds_no_verdict_until_the_storage_does_and_then_the_storage_s() {
        let storage = crate::storage::owner_fixture::storage(2);
        assert!(seal(&storage).is_none());
        for write in [BlockWrite::Sealed, BlockWrite::Atomic] {
            storage.set_block_write(write).unwrap();
            assert_eq!(seal(&storage).map(|(_, held)| held), Some(write));
        }
    }

    /// The fixture's 4096-byte unit distinguishes the two verdicts: `Area::new` accepts it under `Atomic` and returns `AreaRefusal::SealedUnit` under `Sealed`.
    #[test]
    fn the_area_is_built_under_the_block_write_verdict_of_the_attach_facts() {
        let mut facts = crate::storage::volume_fixture::facts_for(1 << 22, 16_384);
        let profile = PersistenceProfile::derive(&facts).expect("the fixture's profile derives");
        let units = ACTIVATION_UNIT + 1;
        facts.block_write = BlockWrite::Atomic;
        let atomic = area(profile.clone(), units, &facts).map(|area| area.block_write());
        assert_eq!(atomic, Ok(BlockWrite::Atomic));
        facts.block_write = BlockWrite::Sealed;
        let sealed = area(profile, units, &facts).map(|area| area.block_write());
        assert_eq!(sealed, Err(AreaRefusal::SealedUnit { unit: 4096 }));
    }

    #[test]
    fn zeroing_under_the_sealed_verdict_leaves_no_saved_state() {
        let _facts = OneBlock::hold(BlockWrite::Sealed);
        let scratch = Scratch::new();
        let arena = shape().arena(TestPlatform::heap(4096));
        let mut rig = Sim::new(&arena, shape().bytes);
        let storages = Storages::default();
        let (record, mut tenure) = opened(&mut rig, scratch.path(), &storages);
        assert_eq!((record.open, record.owner_file), (Opened::Cold, false));
        let filled = drive(&mut rig, scratch.path(), &mut tenure, &all(Op::Fill));
        assert_eq!(filled, vec![Outcome::Acked; KEYS as usize]);
        clean_stop(&mut rig, tenure).unwrap();
        let disk = rig.driver().unwrap();
        let held = disk.attach_facts().map(|facts| facts.block_write);
        rig.stop_driver(disk).unwrap();
        assert_eq!(held, Some(BlockWrite::Sealed));
        assert!(state::read(scratch.path(), state::OWNER).unwrap().is_some());
        let store = scratch.path().join(crate::soak::STORE_DIR);
        private(&store);
        put(&store.join("watermark"), b"x").unwrap();
        let prefix = shape().layout().unwrap().units as usize * crate::storage::IO_UNIT;
        let marked = prefix + 4 * crate::storage::IO_UNIT;
        rig.media.borrow_mut()[..marked].fill(0xA5);
        let payload = rig.media.borrow()[prefix..].to_vec();

        zero(&mut rig, scratch.path(), &shape()).unwrap();
        assert!(rig.media.borrow()[..prefix].iter().all(|&byte| byte == 0));
        assert!(rig.media.borrow()[prefix..] == payload[..]);
        assert_eq!(state::read(scratch.path(), state::OWNER).unwrap(), None);
        assert!(!store.exists());
        assert!(!scratch.path().join("soak-store.removed").exists());
        let storages = Storages::default();
        let (record, tenure) = opened(&mut rig, scratch.path(), &storages);
        assert_eq!(
            (record.open, record.owner_file, record.fallback),
            (Opened::Cold, false, false)
        );
        assert!(rig.media.borrow()[..prefix].iter().any(|&byte| byte != 0));
        stop(&mut rig, tenure).unwrap();
    }
}

/// `Capped`'s `Disk` impl in `cell/cap.rs` invokes `forward_single_reach!`.
macro_rules! forward_single_reach {
    () => {
        fn single_reach(&self) -> Option<crate::storage::SingleReach<'_>> {
            self.disk.single_reach()
        }

        fn drained(&self) -> bool {
            self.disk.drained()
        }

        fn lost(&self) -> bool {
            self.disk.lost()
        }

        fn loss_word(&self) -> Option<crate::storage::LossWord> {
            self.disk.loss_word()
        }
    };
}
pub(crate) use forward_single_reach;

/// `Capped`'s `Disk` impl in `cell/cap.rs` invokes `forward_write_list!`.
macro_rules! forward_write_list {
    () => {
        fn long_write(&self) -> u32 {
            self.disk.long_write()
        }

        fn long_read(&self) -> u32 {
            self.disk.long_read()
        }

        unsafe fn submit_write_list(
            &mut self,
            token: crate::storage::CommandToken,
            device: crate::storage::DeviceRange,
            pieces: &[crate::storage::DmaRange],
        ) -> Result<(), crate::storage::SubmitRefusal> {
            self.admit(device)?;
            #[cfg(test)]
            if self.unlisted {
                let reason = crate::storage::RefusalReason::Unsupported;
                return Err(crate::storage::SubmitRefusal { reason, code: None });
            }
            // SAFETY: For an admitted `device`, the caller must satisfy the inner driver's `submit_write_list` preconditions for the unchanged `token`, `device`, and `pieces`.
            unsafe { self.disk.submit_write_list(token, device, pieces) }?;
            commanded(1);
            (self.out).sent(token, device, || self.disk.geometry().queue_depth);
            Ok(())
        }

        fn service_waits(&self) -> bool {
            self.disk.service_waits()
        }

        fn statistics_handle(&self) -> Option<crate::storage::StatisticsHandle> {
            self.disk.statistics_handle()
        }

        fn ring(&mut self) -> u32 {
            self.disk.ring()
        }

        fn write_lane(&mut self, lane: Option<(u32, u64)>) {
            self.disk.write_lane(lane);
        }
    };
}
pub(crate) use forward_write_list;

/// `Dry`'s `Disk` impl in `cell/shape.rs` invokes `dry_ring!`.
macro_rules! dry_ring {
    () => {
        fn ring(&mut self) -> u32 {
            0
        }
    };
}
pub(crate) use dry_ring;

/// `Capped`'s `Disk` impl in `cell/cap.rs` invokes `forward_reaping_pick!`.
macro_rules! forward_reaping_pick {
    () => {
        fn pick_arrived(&mut self, sink: &mut crate::storage::CompletionSink<'_>) -> usize {
            self.disk.pick_arrived(sink)
        }
    };
}
pub(crate) use forward_reaping_pick;

#[cfg(test)]
mod forward_tests;

#[cfg(test)]
macro_rules! refusal_cases {
    ($($case:item)*) => {
        $(
            #[cfg(debug_assertions)]
            $case
        )*
    };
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
    if nvme.kind != DeviceKind::Ebs {
        return Err("the mappings file records a device of another kind".to_owned());
    }
    if serial_of(&nvme.volume).as_deref() != Some(nvme.serial.as_str()) {
        return Err("the mappings file records a serial of another volume ID".to_owned());
    }
    let recorded = Recorded(nvme.clone(), mappings.clone());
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

pub(crate) fn prepare_state_dir(state: &Path, owner: u32) -> io::Result<()> {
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

/// `recorded_serial` returns `Ok(None)` for a missing mappings record of `state`, and `Err` for a record whose stored boot ID fails `boot_id` or whose stored instance ID fails `instance_id`.
/// It returns `Ok(Some(serial))` for a format 4 record that `standing` admits or a valid format 3 record, and `Err` for every other record.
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

/// `exercised` returns `Err` if the stored boot ID fails `boot_id` or the stored instance ID fails `instance_id`. When both IDs pass, `exercised` returns the serial of a format 4 record that `volume_alone` admits. An `ebs` or `hdd` record holds the serial of its volume ID. For any cache name, an `nvme` record holds its stated serial in the form `bind::is_serial` accepts.
fn exercised(mappings: &Mappings) -> Result<String, String> {
    if !boot_id(&mappings.boot) {
        return Err("the mappings record: a stored boot ID that is empty or malformed".to_owned());
    }
    if !instance_id(&mappings.instance) {
        return Err(format!("the mappings record: {UNFORMED_INSTANCE}"));
    }
    let nvme = volume_alone(mappings)?;
    let (held, rule) = match nvme.kind {
        DeviceKind::Ebs | DeviceKind::Hdd => (
            serial_of(&nvme.volume).as_deref() == Some(nvme.serial.as_str()),
            "a serial of another volume ID",
        ),
        DeviceKind::Nvme => (
            bind::is_serial(&nvme.serial),
            "a serial outside a stated serial's form",
        ),
    };
    match held {
        true => Ok(nvme.serial.clone()),
        false => Err(format!("the mappings file records {rule}")),
    }
}

/// `exercise_serial` is the read ahead of the exercise's `fill` and `check`. It returns `Ok(None)` for a missing mappings record of `state` and `Ok(Some(serial))` for a format 4 record that `exercised` admits or a valid format 3 record. It returns `Err` for every other record.
pub(crate) fn exercise_serial(state: &Path) -> Result<Option<String>, String> {
    mappings_serial(state, exercised)
}

pub(crate) fn attached_volume(state: &Path) -> Result<Option<String>, String> {
    let volume = Cell::new(None);
    let read = mappings_serial(state, |mappings| {
        let serial = exercised(mappings)?;
        let nvme = volume_alone(mappings)?;
        let reach = bind::identity_reach(nvme.kind, nvme.pci);
        let attached = reach == crate::failover::records::Reach::Attached;
        volume.set(attached.then(|| nvme.volume.clone()));
        Ok(serial)
    })?;
    read.ok_or("the mappings record: none stands")?;
    Ok(volume.into_inner())
}

fn native(text: &str) -> Result<Mappings, MappingsError> {
    Mappings::decoded(text.as_bytes().to_vec()).map(|(record, _)| record)
}

fn parsed(text: &str) -> Result<Mappings, MappingsError> {
    Mappings::parsed(text)
}

const EBS_PCI: &str = "1d0f:8061";
const NO_VOLUME_ID: &str = "no-volume-id";

/// A format 3 record states no kind, serial or PCI pair for its volume, and the format 4 reader requires all three.
/// `format_4_of` supplies the kind `ebs`, `EBS_PCI` and the serial of the volume ID, so that reader decides whether
/// a format 3 record reads whole. A volume line of another form takes the serial `NO_VOLUME_ID`, which `standing`
/// refuses.
fn format_4_of(text: &str) -> Option<String> {
    let format = text.lines().find(|line| *line == "format=3")?;
    let version = format.as_ptr().addr() - text.as_ptr().addr() + "format=".len();
    let mut restated = String::new();
    if text.lines().any(|line| line.starts_with("nvme.")) {
        let volume = (text.lines()).find_map(|line| line.strip_prefix("nvme.volume="));
        let serial = volume.and_then(serial_of);
        let serial = serial.as_deref().unwrap_or(NO_VOLUME_ID);
        restated = format!("nvme.kind=ebs\nnvme.serial={serial}\nnvme.pci={EBS_PCI}\n");
    }
    // The conversion preserves the original line endings, including a bare final CR and trailing blank lines.
    restated.push_str(&text[..version]);
    restated.push('4');
    restated.push_str(&text[version + 1..]);
    Some(restated)
}

fn restated(text: &str) -> Result<Option<Mappings>, String> {
    Ok(format_4_of(text).and_then(|text| parsed(&text).ok()))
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

pub(crate) fn staging_refused(error: &io::Error) -> bool {
    bind::Unconfirmed::of(error) == Some(bind::Unconfirmed::Staging)
}

pub(crate) fn staged_record(name: &[u8]) -> Option<&[u8]> {
    bind::staged_record(name)
}

pub(crate) fn swept(name: &[u8]) -> bool {
    bind::swept_name(name)
}

pub(crate) fn install_refused(error: &io::Error) -> bool {
    bind::Unconfirmed::of(error) == Some(bind::Unconfirmed::Installed)
}

pub(crate) fn installed_unsynced(error: &io::Error) -> bool {
    bind::Unsynced::of(error)
}

pub(crate) fn records_refused(panic: &(dyn std::any::Any + Send)) -> bool {
    panic.is::<crate::soak::RecordsRefused>()
}

/// `written` writes `bytes` to `path` through the record writer and returns the written file beside the writer's
/// answer behind its rename, so the file is handed back also where that answer is an error. An outer error
/// precedes a completed rename and hands no file back.
pub(crate) fn written(path: &Path, bytes: &[u8]) -> io::Result<(File, io::Result<()>)> {
    let mut told = |line: String| super::said::said(format_args!("{line}"));
    Mappings::write_kept_answered(path, bytes, &mut told)
}

pub(crate) fn held_state(lock: &OwnerLock) -> PathBuf {
    lock.0.directory().anchored()
}

pub(crate) fn state_held(lock: Option<&OwnerLock>, state: &Path) -> Result<(), String> {
    let Some(lock) = lock else {
        return Ok(());
    };
    let named = fs::symlink_metadata(state).and_then(|named| lock.0.directory().is(&named));
    match named {
        Ok(true) => Ok(()),
        Ok(false) => {
            Err("the state directory's path names another directory than the locked one".to_owned())
        }
        Err(error) => Err(format!("the state directory: {:?}", error.kind())),
    }
}

pub(crate) fn removed(dir: &Path, name: &str) -> io::Result<()> {
    Mappings::remove_in(&bind::HeldDirectory::open(dir)?, name.as_ref())
}

fn record_discarded(lock: &OwnerLock) -> io::Result<()> {
    Mappings::discard_in(lock.0.directory(), DISCARD.as_ref())
}

pub(crate) fn state_admitted(lock: &OwnerLock) -> Result<(), String> {
    (lock.0.check_authority_directory())
        .map(drop)
        .map_err(|error| format!("{error:?}"))
}

#[cfg(test)]
pub(crate) fn scratch_base(base: PathBuf) -> PathBuf {
    bind::fixture::disk_base(base)
}

#[cfg(test)]
pub(crate) type Roots = bind::authority_tests::Roots;

#[cfg(test)]
pub(crate) fn volatile_at(root: PathBuf) -> Roots {
    Roots::named(vec![root])
}

#[cfg(test)]
pub(crate) type Typed = bind::authority_tests::Typed;

#[cfg(test)]
pub(crate) fn typed_as(dir: &Path, answer: Result<libc::c_long, i32>) -> Typed {
    Typed::new(dir, answer)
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

/// The measure command's kinds accept a stated serial or a volume ID as a device serial.
pub(crate) fn serial_admitted(serial: &str) -> bool {
    bind::is_serial(serial) || bind::is_volume_id(serial)
}

/// `vol-0123` and `vol0123` both normalize to the EBS controller serial `vol0123`. Other device serials retain their original text.
pub(crate) fn serial_normal(serial: &str) -> String {
    serial_of(serial).unwrap_or_else(|| serial.to_owned())
}

/// `private_state_dir` checks that only root or `owner` can write `state` or its ancestors or retarget a link on
/// the way to it. The error names an entry that breaks the rule.
pub(crate) fn private_state_dir(state: &Path, owner: u32) -> Result<(), PathBuf> {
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
        let saved = self.record.0.original_override.as_deref().unwrap_or("\n");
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

    fn start_listing<'k>(
        &'k self,
        program: &str,
        args: &[&str],
        stdout: Option<usize>,
    ) -> io::Result<Box<dyn Started + 'k>> {
        self.kernel.start_listing(program, args, stdout)
    }

    fn start_settled_listing<'k>(
        &'k self,
        program: &str,
        args: &[&str],
        census: Option<Box<Census<'k>>>,
    ) -> io::Result<Box<dyn Started + 'k>> {
        self.kernel.start_settled_listing(program, args, census)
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

    fn open_device(&self, node: &Path, claim: bool) -> io::Result<File> {
        self.kernel.open_device(node, claim)
    }

    fn device_geometry(&self, device: &File) -> io::Result<(u32, u64)> {
        self.kernel.device_geometry(device)
    }

    fn block_size(&self, device: &File) -> io::Result<u32> {
        self.kernel.block_size(device)
    }

    fn set_block_size(&self, device: &File, size: u32) -> io::Result<()> {
        self.kernel.set_block_size(device, size)
    }

    fn sync_device(&self, device: &File) -> io::Result<()> {
        self.kernel.sync_device(device)
    }
}

fn request<'r>(serial: &'r str, wc: &'r WcManifest, allow_no_iommu: bool) -> BindRequest<'r> {
    BindRequest {
        device: Some(DeviceRequest::stated(None, serial, None)),
        eni: None,
        posture: VfioPosture { allow_no_iommu },
        wc,
        others: &[],
    }
}

#[cfg(test)]
pub(crate) fn requests_a_volume_alone(serial: &str, manifest: &Manifest) -> bool {
    let request = request(serial, &manifest.wc, false);
    let named = DeviceRequest {
        kind: DeviceKind::Ebs,
        volume: serial,
        serial: None,
    };
    request.device == Some(named) && request.eni.is_none() && request.others.is_empty()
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
            Ok(mappings) => Ok(mappings.nvme.clone().map(|nvme| Recorded(nvme, mappings))),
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
        &self.0.serial
    }

    pub(crate) fn bdf(&self) -> &str {
        &self.0.bdf
    }

    pub(crate) fn nsid(&self) -> u32 {
        self.0.nsid
    }

    pub(crate) fn capacity(&self) -> u64 {
        self.0.capacity
    }

    fn whole(&self) -> &Mappings {
        &self.1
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
        self.0.nsid == expected.0.nsid
            && self.0.sector_size == expected.0.sector_size
            && self.0.capacity == expected.0.capacity
    }
}

#[cfg(test)]
pub(crate) use crate::bind::record_step::{RecordStep, SCRIPT, Script, Scripted};

#[cfg(test)]
pub(crate) fn eio_on(dir: &Path) -> Scripted {
    let meta = fs::metadata(dir).unwrap();
    Scripted::ErrnoOn {
        errno: libc::EIO,
        device: meta.dev(),
        inode: meta.ino(),
    }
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
        let records = bind::fixture::mountinfo(table, "/");
        let task = self.0.proc.join("thread-self");
        fs::create_dir_all(&task).unwrap();
        fs::write(task.join("mountinfo"), records).unwrap();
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
            nvme.serial = serial.to_owned();
            nvme.bdf = bdf.to_owned();
        }
        Self(other)
    }

    pub(crate) fn of_another_kind(&self) -> Option<Self> {
        let mut other = self.0.clone();
        other.nvme.as_mut()?.kind = DeviceKind::Nvme;
        Some(Self(other))
    }

    pub(crate) fn of_one_host(&self) -> Option<Self> {
        let mut other = self.0.clone();
        other.nvme.as_mut()?.kind = DeviceKind::Hdd;
        Some(Self(other))
    }

    pub(crate) fn restated(&self, serial: &str) -> Option<Self> {
        let mut other = self.0.clone();
        other.nvme.as_mut()?.serial = serial.to_owned();
        Some(Self(other))
    }

    pub(crate) fn refusal_of_format_3(key: &str, value: &str) -> String {
        format!("the mappings record of format 3: {key}={value}")
    }

    pub(crate) fn in_format_3(text: &str) -> Option<Option<String>> {
        let _ = text;
        None
    }

    pub(crate) fn write_in_the_other_format(&self, state: &Path) {
        let path = bind::mappings_path(state);
        self.0.write(&path).unwrap();
        let text = fs::read_to_string(&path).unwrap();
        let added = ["nvme.kind=", "nvme.serial=", "nvme.pci="];
        let (version, fields) = text.split_once('\n').unwrap();
        assert!(version.ends_with("=4"), "{version}");
        let lines: Vec<&str> = (fields.lines())
            .filter(|line| !added.iter().any(|key| line.starts_with(key)))
            .collect();
        let version = version.replace("=4", "=3");
        fs::write(&path, format!("{version}\n{}\n", lines.join("\n"))).unwrap();
    }
}

#[cfg(test)]
pub(crate) fn moved(recorded: &Recorded, bdf: &str) -> Recorded {
    let mut moved = recorded.clone();
    moved.0.bdf = bdf.to_owned();
    moved
}

#[cfg(test)]
pub(crate) fn controller_of(recorded: &Recorded, (nsid, capacity): (u32, u64)) -> Resolved {
    let held = &recorded.0;
    Resolved(Controller {
        bdf: held.bdf.clone(),
        namespace: "nvme1n1".to_owned(),
        nsid,
        sector_size: held.sector_size,
        capacity,
        kind: held.kind,
        serial: held.serial.clone(),
        pci: held.pci,
    })
}

pub(crate) fn detached(disk: SpdkDisk<'_>, undone: &crate::native::Unregistered) -> bool {
    disk.detach(undone).is_ok()
}

/// `filtered` installs `filter` on the calling thread, which keeps it for the rest of its life.
#[cfg(test)]
pub(crate) fn filtered(filter: &[libc::sock_filter]) {
    crate::seccomp::install(filter, 0);
}

pub(crate) fn volume_on(
    cpus: crate::storage::CpuSet,
    payload: usize,
    units: u64,
    slots: usize,
) -> crate::storage::VolumeConfig {
    crate::storage::test_volume_on(cpus, payload, units, slots)
}

pub(crate) fn warm_reads_peak<P: crate::storage::Platform, D: crate::storage::Disk>(
    volume: &crate::storage::Volume<'_, '_, P, D>,
) -> Option<u32> {
    Some(volume.recovery_report().warm_reads_peak)
}

/// The cell's device directory, held by one descriptor. [`DeviceDir::open`] opens the entry at the directory's name itself (`O_NOFOLLOW`), and [`DeviceDir::path`] stays anchored to the held directory even if its original name refers to another entry.
#[derive(Debug)]
pub(crate) struct DeviceDir(bind::HeldDirectory);

impl DeviceDir {
    /// `open` returns `Ok(None)` on `NotFound` and propagates all other errors, including errors for a symlink or other non-directory entry at `dir`.
    pub(crate) fn open(dir: &Path) -> io::Result<Option<Self>> {
        let parent = bind::HeldDirectory::containing(dir);
        match parent.and_then(|(parent, name)| parent.subdirectory(name)) {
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
        self.0.anchored()
    }
}

pub(crate) const FORMAT_IDS: bool = true;

pub(crate) fn format_id<P: crate::storage::Platform, D: crate::storage::Disk>(
    volume: &crate::storage::Volume<'_, '_, P, D>,
) -> Option<u128> {
    (volume.format_id()).map(|format| u128::from_be_bytes(format.bytes()))
}

pub(crate) fn patch_sets() -> (Option<&'static str>, &'static str) {
    (spdk_sys::INSTALL_PATCHES, spdk_sys::COMMIT_PATCHES)
}

pub(crate) fn attach_budget(kind: &str) -> usize {
    match kind {
        "nvme" | "hdd" => 1 << 30,
        _ => super::owner::ENGINE_BUDGET,
    }
}

pub(crate) const CLOCK: crate::storage::ClockContract = crate::storage::ClockContract {
    scale: crate::storage::ClockScale::UtcSmeared,
    max_uncertainty_ns: 10_000_000,
    rate_error_ppb: 200_000,
    provenance: 1,
};
pub(crate) const CLOCK_READ_ATTEMPTS: u32 = 4;
pub(crate) const CLOCK_BRACKET_NS: u64 = 1_000_000;
pub(crate) const CLOCK_WORDS: &str = "segment or scripted";

pub(crate) fn clock_segment(word: Option<&str>) -> Option<bool> {
    match word {
        None | Some("segment") => Some(true),
        Some("scripted") => Some(false),
        Some(_) => None,
    }
}

pub(crate) fn segment_at(
    segment: &Path,
    marker: &Path,
    stopped: &dyn Fn() -> bool,
) -> Result<crate::storage::SegmentV2, String> {
    let opened = crate::storage::SegmentV2::open_waiting(
        segment,
        marker,
        CLOCK.scale,
        CLOCK_READ_ATTEMPTS,
        CLOCK_BRACKET_NS,
        crate::storage::portable::START_WAIT,
        stopped,
        CLOCK.max_uncertainty_ns,
    );
    opened.map_err(|error| format!("the shipped clock provider: {error:?}"))
}

pub(crate) fn segment(
    stopped: &dyn Fn() -> bool,
) -> Result<Box<dyn crate::storage::PhysicalClock>, String> {
    use crate::storage::portable::{DEFAULT_MARKER, DEFAULT_SEGMENT};
    let (segment, marker) = (Path::new(DEFAULT_SEGMENT), Path::new(DEFAULT_MARKER));
    Ok(Box::new(segment_at(segment, marker, stopped)?))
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
    volume: &crate::storage::Volume<'_, '_, TestPlatform, D>,
) -> Option<String> {
    let (cause, reason) = {
        let warm = &volume.recovery_report().warm;
        (warm.cause, warm.reason)
    };
    if cause != Some(crate::storage::LoadCause::Clock) {
        return None;
    }
    if let Some(crate::storage::Trust::Untrusted(cause)) = volume.report().clock.trust {
        return Some(format!("{cause:?}"));
    }
    reason.map(|reason| format!("warm load {reason:?}"))
}

/// The refusal class and the clock reason of `volume`'s warm load, each as the report's own word.
pub(crate) fn warm_refusal<D: crate::storage::Disk>(
    volume: &crate::storage::Volume<'_, '_, TestPlatform, D>,
) -> (Option<String>, Option<String>) {
    let warm = &volume.recovery_report().warm;
    (
        warm.cause.map(|cause| format!("{cause:?}")),
        warm.reason.map(|reason| format!("{reason:?}")),
    )
}

pub(crate) fn label(records: Option<&Records>) -> &'static str {
    use crate::failover::records::LabelState;
    let Some(records) = records else {
        return "shared";
    };
    match records.enrolled().and_then(|read| read.value().label) {
        None => "unlabeled",
        Some(label) if label.state == LabelState::Committed => "committed",
        Some(_) => "pending",
    }
}

pub(crate) fn members_of(shape: &crate::storage::AttachShape) -> serde_json::Value {
    serde_json::json!({
        "read_ops": shape.read_ops,
        "read_commands": shape.read_commands,
        "read_ahead": shape.read_ahead,
        "buffer_bytes": shape.buffer_bytes,
        "table_depth": shape.table_depth,
        "metadata_commands": shape.metadata_commands,
        "write_join": shape.write_join,
    })
}

/// The grant of the host's plan for the rates stated of a run's volume, beside the reservation limits the run's owner serves under. A rated run derives the bounds of its attach from the two: the command table and its shares, the read-ahead, the storage poll, the buffers and the open writes. A run that states no rate derives them from the plan of no rate.
#[derive(Debug, Clone, Copy, PartialEq)]
pub(crate) struct Rated {
    pub(crate) host: crate::storage::HostGrant,
    pub(crate) limits: ReservationLimits,
}

/// The two variables a refusal of the volume's rates names.
pub(crate) const RATES: &str = "KESTRIKE_CELL_VOLUME_IOPS, KESTRIKE_CELL_VOLUME_BYTES_PER_SEC";

/// The grant of the plan of an owner's start on the kind `kind` whose volume states `rates`, the operations and the bytes of a second, under `limits`. `None` where no rate is stated. [`Plan::starting`](crate::host::plan::Plan::starting) decides: a rate that an owner's start refuses is refused here in the plan's words, and a rate it plans is taken.
///
/// # Errors
///
/// Each error starts with [`RATES`]: a kind the product plans no start for, then the plan's refusal.
pub(crate) fn granted(
    kind: &str,
    rates: Option<(u64, u64)>,
    limits: ReservationLimits,
) -> Result<Option<Rated>, String> {
    granted_by(kind, rates, limits, crate::host::plan::Plan::starting)
}

/// The text of a composed workload file less its member `composition` and the attach budget that the member states, where `var` sends the run to the product's owner over the workload's tape.
///
/// # Errors
///
/// The member's refusal by its key, and a share above 0: that run plays no invalidation and no replace.
pub(crate) fn composed(
    var: &dyn Fn(&str) -> Option<std::ffi::OsString>,
    bytes: &[u8],
) -> Result<Option<String>, String> {
    match super::counted::plays(var) {
        true => super::composition::played(bytes),
        false => Ok(None),
    }
}

/// Judges the words of the owner that the run turns, at the input check and in the usage's place of `KESTRIKE_CELL_OWNER`: `owner_worded` of `cell/counted.rs`.
///
/// # Errors
///
/// That function's refusal of the owner's word or of a word beside it.
pub(crate) fn owner_worded(var: &dyn Fn(&str) -> Option<std::ffi::OsString>) -> Result<(), String> {
    super::counted::owner_worded(var)
}

/// Refuses a set `KESTRIKE_CELL_OWNER` at the composed measure's input check, in the usage's place of the variable and so ahead of the compare and whatever the end's word holds: the composed measure starts no owner of the product's. A word other than `product` is refused by the rule of the one word, and `product` because no composed run starts that owner. Unset, the words are judged as [`owner_worded`] judges them, which refuses each word that stands beside `product` alone.
///
/// # Errors
///
/// Each names its variable: an owner's value that is not UTF-8, a word other than `product`, `product`, and with the owner unset the refusal of [`owner_worded`].
#[cfg(test)]
pub(crate) fn composed_owner(
    var: &dyn Fn(&str) -> Option<std::ffi::OsString>,
) -> Result<(), String> {
    use super::counted::{OWNER, PRODUCT};
    use super::inputs::Reader;
    let Some(word) = Reader(var).set(OWNER)? else {
        return owner_worded(var);
    };
    Reader::held(OWNER, &word, "the one word is product", word == PRODUCT)?;
    let unserved = "the composed measure starts no owner of the product's";
    Err(Reader::refused(OWNER, &word, unserved))
}

/// [`granted`] with `start` as the constructor that decides on the rates.
///
/// # Errors
///
/// Those of [`granted`].
pub(crate) fn granted_by(
    kind: &str,
    rates: Option<(u64, u64)>,
    limits: ReservationLimits,
    start: crate::host::plan::sizing::Planner,
) -> Result<Option<Rated>, String> {
    let Some((operations, bytes)) = rates else {
        return Ok(None);
    };
    let refused = |why: String| format!("{RATES}: {why}");
    let kind = DeviceKind::parse(kind)
        .ok_or_else(|| refused(format!("the product plans no start for the kind {kind}")))?;
    let rates = (Some(operations), Some(bytes));
    let plan = plan_of(kind, rates, Some(limits), start);
    let host = plan.map_err(|plan| refused(plan.to_string()))?.grant();
    Ok(Some(Rated { host, limits }))
}

/// The plan a run over a device of `kind` derives the bounds of its attach from: the plan of the rates `rated` holds, under its limits, or the plan of no rate. [`Plan::of`](crate::host::plan::Plan::of) makes it, which plans the table of a rate that [`granted`] admitted.
///
/// # Errors
///
/// The plan's refusal, in its words.
fn planned(kind: DeviceKind, rated: Option<&Rated>) -> Result<crate::host::plan::Plan, String> {
    let (rates, limits) = match rated {
        Some(rated) => (
            (rated.host.operations, rated.host.bytes),
            Some(rated.limits),
        ),
        None => ((None, None), None),
    };
    let plan = plan_of(kind, rates, limits, crate::host::plan::Plan::of);
    plan.map_err(|refused| refused.to_string())
}

/// The plan that `plan` makes of a start over a device of `kind` whose volume states `rates`, under `limits` where they are given and under the plan's own where they are not.
fn plan_of(
    kind: DeviceKind,
    rates: (Option<u64>, Option<u64>),
    limits: Option<ReservationLimits>,
    plan: crate::host::plan::sizing::Planner,
) -> Result<crate::host::plan::Plan, crate::host::plan::Refused> {
    let row = bind::identities().find(|&(listed, _, _)| listed == kind);
    let mapped = NvmeBinding {
        volume: String::new(),
        bdf: String::new(),
        nsid: 1,
        sector_size: 512,
        capacity: 0,
        original_driver: String::new(),
        original_override: None,
        kind,
        serial: String::new(),
        pci: row.map_or((0, 0), |(_, _, pci)| pci),
    };
    crate::host::plan::sizing::rated(&mapped, rates, limits, plan)
}

/// The plan of a start over a device of `kind` whose volume states no rate.
fn unrated(kind: DeviceKind) -> crate::host::plan::Plan {
    planned(kind, None).expect("each kind plans with no rate stated")
}

/// # Errors
///
/// The refusal of [`planned`]. A kind plans with no rate stated.
pub(crate) fn shape_of(
    kind: DeviceKind,
    rated: Option<&Rated>,
) -> Result<crate::storage::AttachShape, String> {
    Ok(planned(kind, rated)?.shaped().shape)
}

/// The memory node of `processor`, where the host states one.
pub(crate) fn node_of(processor: u32) -> Option<u32> {
    bind::node_of(&bind::Host::system(), processor)
}

/// The platform of a storage on the memory node `node`: its mappings lie on the node they are bound to. A run
/// whose processor names no node takes a heap that binds nothing.
pub(crate) fn platform_on(node: Option<u32>) -> TestPlatform {
    node.map_or_else(|| TestPlatform::heap(4096), |_| TestPlatform::linux())
}

/// The storage poll of the host's plan for a volume of `kind`.
///
/// # Errors
///
/// The refusal of [`planned`].
pub(crate) fn tick(
    kind: &str,
    rated: Option<&Rated>,
) -> Result<crate::storage::TickConfig, String> {
    let Some(kind) = DeviceKind::parse(kind) else {
        return Ok(super::super::TICK);
    };
    Ok(planned(kind, rated)?.tick())
}

/// The read and write buffers of the host's plan for a volume of `kind`.
///
/// # Errors
///
/// The refusal of [`planned`].
pub(crate) fn buffers(kind: &str, rated: Option<&Rated>) -> Result<Option<(u32, u32)>, String> {
    let Some(kind) = DeviceKind::parse(kind) else {
        return Ok(None);
    };
    let shaped = planned(kind, rated)?.shaped();
    Ok(Some((shaped.read_buffers, shaped.write_buffers)))
}

pub(crate) fn read_buffer(kind: &str, rated: Option<&Rated>) -> Result<Option<u32>, String> {
    let Some(kind) = DeviceKind::parse(kind) else {
        return Ok(None);
    };
    Ok(Some(planned(kind, rated)?.shaped().read_buffer_bytes))
}

/// # Errors
///
/// The refusal of [`planned`].
pub(crate) fn puts(kind: &str, rated: Option<&Rated>) -> Result<Option<u32>, String> {
    let Some(kind) = DeviceKind::parse(kind) else {
        return Ok(None);
    };
    Ok(Some(planned(kind, rated)?.shaped().puts))
}

/// `keeps` reports whether the plan configures kept tails, regardless of the place count.
pub(crate) fn keeps(kind: &str, rated: Option<&Rated>) -> Result<bool, String> {
    let Some(kind) = DeviceKind::parse(kind) else {
        return Ok(false);
    };
    Ok(planned(kind, rated)?.kept_tails().is_some())
}

pub(crate) fn shares(kind: &str, rated: Option<&Rated>) -> Result<bool, String> {
    let Some(kind) = DeviceKind::parse(kind) else {
        return Ok(false);
    };
    Ok(planned(kind, rated)?.shares_tails())
}

pub(crate) fn shortens(kind: &str) -> bool {
    DeviceKind::parse(kind).is_some_and(crate::storage::AttachShape::shortens_removals)
}

/// # Errors
///
/// The refusal of [`planned`].
pub(crate) fn gets(kind: &str, rated: Option<&Rated>) -> Result<Option<u32>, String> {
    let Some(kind) = DeviceKind::parse(kind) else {
        return Ok(None);
    };
    Ok(Some(planned(kind, rated)?.shaped().gets))
}

/// The bytes a second of a capture pass of the host's plan for a volume of `kind`.
pub(crate) fn paced(kind: &str) -> u64 {
    use crate::storage::AttachShape;
    let paced = |kind| AttachShape::pass_share(kind).0;
    DeviceKind::parse(kind).map_or(AttachShape::SHARED_PASS.0, paced)
}

pub(crate) fn region(kind: &str) -> u64 {
    use crate::storage::AttachShape;
    let kind = DeviceKind::parse(kind).unwrap_or(AttachShape::UNMAPPED);
    AttachShape::least_region(kind)
}

/// The parts the host's plan lays the payload of a volume of `kind` in.
pub(crate) fn parts(kind: &str) -> u32 {
    DeviceKind::parse(kind).map_or(1, crate::storage::AttachShape::payload_parts)
}

/// Whether one host alone reaches the devices of `kind`, as each row of the identity table for the kind states.
fn alone(kind: DeviceKind) -> bool {
    use crate::failover::records::Reach;
    let mut rows = bind::identities().filter(|&(row, ..)| row == kind);
    rows.all(|(kind, _, pci)| bind::identity_reach(kind, pci) != Reach::Shared)
}

/// One turn of the host's plan for a volume of `kind`: the datagrams it receives, and the bytes it copies into the storage, which the plan sets to that batch and one fragment more.
pub(crate) fn arrival_turn(kind: &str) -> Option<(u32, usize)> {
    let batch = unrated(DeviceKind::parse(kind)?).dataplane().batch;
    let fragment = crate::net::FRAGMENT_LEN as usize;
    let copy_bytes = batch.checked_add(1)?.checked_mul(fragment)?;
    Some((u32::try_from(batch).ok()?, copy_bytes))
}

pub(crate) fn body_checks(kind: &str) -> Option<(u32, bool)> {
    let plan = unrated(DeviceKind::parse(kind)?);
    Some((plan.body_checks(), plan.body_check_shortfall().is_some()))
}

pub(crate) fn share(kind: &str) -> Option<crate::storage::HostShare> {
    DeviceKind::parse(kind).map(|kind| crate::host::plan::sizing::share(&unrated(kind)))
}

#[cfg(test)]
pub(crate) fn stored_share(kind: &str) -> Option<crate::storage::HostShare> {
    let plan = unrated(DeviceKind::parse(kind)?);
    let storage = plan.storage(TestPlatform::heap(4096)).ok()?;
    Some(storage.recovery.io)
}

/// # Errors
///
/// The refusal of [`planned`].
pub(crate) fn selected(
    kind: &str,
    rated: Option<&Rated>,
) -> Result<Option<serde_json::Value>, String> {
    let Some(kind) = DeviceKind::parse(kind) else {
        return Ok(None);
    };
    Ok(Some(members_of(&shape_of(kind, rated)?)))
}

/// The turn of the owner that the host plans over a volume of one kind.
#[cfg(test)]
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) struct OwnerTurn {
    /// The work of one maintenance call, in multiples of the storage's least.
    pub(crate) maintain: u32,
    /// The microseconds the maintenance stage rests behind a call that found no more work.
    pub(crate) rest_us: u64,
    pub(crate) puts: u32,
    pub(crate) small_puts: u32,
    pub(crate) run_waiters: u32,
    pub(crate) run_wait_us: u64,
    pub(crate) requests: u32,
    pub(crate) kind: DeviceKind,
}

/// The turn of the host's plan for a volume of `kind`, or `None` for a kind the plan holds no row of.
#[cfg(test)]
pub(crate) fn owner_turn(kind: &str) -> Option<OwnerTurn> {
    let plan = unrated(DeviceKind::parse(kind)?);
    let put = plan.owner.put;
    Some(OwnerTurn {
        maintain: plan.shaped().maintain,
        rest_us: crate::net::MAINTAIN_REST_US,
        puts: put.puts,
        small_puts: put.small_puts,
        run_waiters: put.run_waiters,
        run_wait_us: put.run_wait_us,
        requests: plan.owner.request_slots,
        kind: DeviceKind::parse(kind)?,
    })
}

/// The turn of the plan of `rated`'s rates for a volume of `kind`, or of no rate.
#[cfg(test)]
pub(crate) fn owner_turn_rated(
    kind: &str,
    rated: Option<&Rated>,
) -> Result<Option<OwnerTurn>, String> {
    let Some(parsed) = DeviceKind::parse(kind) else {
        return Ok(None);
    };
    let plan = planned(parsed, rated)?;
    let put = plan.owner.put;
    Ok(Some(OwnerTurn {
        maintain: plan.shaped().maintain,
        rest_us: crate::net::MAINTAIN_REST_US,
        puts: put.puts,
        small_puts: put.small_puts,
        run_waiters: put.run_waiters,
        run_wait_us: put.run_wait_us,
        requests: plan.owner.request_slots,
        kind: parsed,
    }))
}

/// A fill's claim of its run that keeps the attempt where the storage hands it back, as the owner's claim does.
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
    attempt.reserve_or_keep(admitted, metadata, body, tries, budget)
}

/// Whether the pool's run bound proves that no free run holds the units of `admitted`.
#[cfg(test)]
pub(crate) fn proves_no_run(
    storage: &Storage<TestPlatform>,
    admitted: &crate::storage::Admitted,
) -> bool {
    storage.proves_no_run(admitted.units())
}

/// The work the plan's owner funds one maintenance call over `storage` with.
#[cfg(test)]
pub(crate) fn maintain_work(storage: &Storage<TestPlatform>, multiple: u32) -> usize {
    crate::host::plan::maintain_work(storage, multiple)
}

/// `config` with the watermarks the host's plan gives an owner of `puts` PUTs and `requests` request slots over
/// `keys` keys, validated, and those watermarks' members as a record states them.
#[cfg(test)]
pub(crate) fn plan_marked(
    config: crate::storage::StorageConfig,
    keys: usize,
    marked: (u32, (u32, u32)),
    kind: DeviceKind,
) -> Result<
    (
        crate::storage::ValidatedConfig,
        serde_json::Value,
        crate::storage::Rest,
    ),
    String,
> {
    use crate::storage::{AttachShape, Rest};
    let share = (
        AttachShape::free_slot_share(kind),
        AttachShape::suffix_gathered(kind),
    );
    let bare = config
        .validate()
        .map_err(|error| format!("storage config: {error:?}"))?;
    let units = bare.geometry().payload_units();
    let rest = AttachShape::rest(kind, units, bare.volume().slot_count);
    let rested = crate::host::plan::watermarked(config, (keys, 0), marked, share, rest);
    let (rest, (_, config)) = match rested {
        Ok(rested) => (rest, rested),
        Err(_) => {
            let bare = crate::host::plan::watermarked(config, (keys, 0), marked, share, Rest::NONE);
            (Rest::NONE, bare?)
        }
    };
    let stated = config.volume().maintenance.map(|marks| {
        serde_json::json!({
            "low_units": marks.low_units,
            "min_free_slots": marks.min_free_slots,
            "retired_units": marks.retired_units,
            "apart_units": marks.apart_units,
            "read_units": marks.read_units,
            "spare_rights": marks.spare_rights,
        })
    });
    Ok((config, serde_json::json!(stated), rest))
}

/// The events one poll of the owner over `volume` may push.
pub(crate) fn events<D: crate::storage::Disk>(
    volume: &crate::storage::Volume<'_, '_, TestPlatform, D>,
) -> usize {
    crate::net::tick_events(&volume.read_shape())
}

/// What an owner runs a volume under, as [`product`] derives it from the host's plan for the attached device. The
/// volume gives its own by `run_bounds`.
pub(crate) use crate::storage::RunBounds as Bounds;

/// `None` for a driver that states no kind, for one the plan's shape cannot lower to and for a kind whose plan under `rated` is refused.
pub(crate) fn product<D: crate::storage::Disk>(
    volume: &mut crate::storage::Volume<'_, '_, TestPlatform, D>,
    rated: Option<&Rated>,
) -> Option<Bounds> {
    use crate::storage::{AttachShape, DriverGrant, ReadShape};
    let reads = volume.read_shape();
    let table = volume.table_mut();
    let facts = table.attach_facts()?;
    let (kind, most) = (facts.kind, facts.open_writes());
    let limits = table.reservation_limits();
    let plan = planned(kind, rated).ok()?;
    let driver = DriverGrant::of(table.geometry(), limits);
    let asked = DriverGrant {
        queue: DriverGrant::expected(kind, None).queue,
        ..driver
    };
    let derived = |driver| {
        AttachShape::derive(Some(kind), driver, super::owner::CHUNK_LEN, &plan.grant()).ok()
    };
    let asked = derived(&asked)?;
    let shaped = match driver.queue < u32::from(asked.shape.table_depth) {
        true => derived(&driver)?,
        false => asked,
    };
    let (shape, tick) = (
        shaped.shape,
        crate::host::plan::lowered_tick(plan.tick(), &shaped),
    );
    Some(Bounds {
        queue_pairs: plan.spdk().queue_pairs,
        table_depth: u32::from(shape.table_depth),
        read_ops: shape.read_ops,
        read_commands: shape.read_commands,
        read_ahead: shape.read_ahead,
        metadata_commands: shape.metadata_commands,
        write_commands: shaped.write_commands,
        open_writes: shaped.open_writes.min(most),
        write_join: shape.write_join,
        buffer_bytes: shape.buffer_bytes,
        read_buffers: shaped.read_buffers,
        write_buffers: shaped.write_buffers,
        maintenance_buffers: shaped.maintenance_buffers(),
        submit_burst: tick.submit_burst,
        terminal_burst: tick.terminal_burst,
        validate_bytes: tick.validate_bytes,
        events: crate::net::tick_events(&ReadShape {
            read_ops: shape.read_ops,
            ..reads
        }),
    })
}

/// Holds `volume` to the open writes of the host's plan, as the serving start does behind its attach.
pub(crate) fn bounded<D: crate::storage::Disk>(
    volume: &mut crate::storage::Volume<'_, '_, TestPlatform, D>,
    rated: Option<&Rated>,
) {
    if let Some(product) = product(volume, rated) {
        volume.bound_open_writes(product.open_writes);
    }
}

/// Holds `volume` to the open writes of the plan of `rated`'s rates where the attach's rig bounded it. A rig whose shape is the host's plan bounds its volume by the plan of no rate, and an attach leaves the bound unset on every other volume, which then keeps none.
pub(crate) fn rebounded<D: crate::storage::Disk>(
    volume: &mut crate::storage::Volume<'_, '_, TestPlatform, D>,
    rated: &Rated,
) {
    let open_writes = volume.run_bounds().open_writes;
    if open_writes != u32::MAX {
        bounded(volume, Some(rated));
    }
}

/// The two objects a run's record states: the bounds the owner over `volume` ran under and the product's own.
pub(crate) fn compared<D: crate::storage::Disk>(
    volume: &mut crate::storage::Volume<'_, '_, TestPlatform, D>,
    rated: Option<&Rated>,
) -> Option<(serde_json::Value, serde_json::Value)> {
    let (ran, product) = (volume.run_bounds(), product(volume, rated)?);
    Some((serde_json::json!(ran), serde_json::json!(product)))
}

pub(crate) fn shape_admitted<D: crate::storage::Disk>(
    storage: &Storage<TestPlatform>,
    arena: &crate::storage::BufferArena<TestPlatform>,
    disk: &D,
    depth: u16,
    rated: Option<&Rated>,
) -> Option<bool> {
    use crate::storage::device::ShapeHeld;
    use crate::storage::{AttachShape, HostGrant};
    let facts = disk.attach_facts();
    let kind = facts.map(|facts| facts.kind);
    let planned = || kind.map_or(HostGrant::UNSTATED, HostGrant::planned);
    let host = rated.map_or_else(planned, |rated| rated.host);
    let driver = (disk.geometry(), disk.reservation_limits());
    let held = ShapeHeld::of(storage, arena);
    let shaped = AttachShape::admit_derived(&held, driver, kind, depth, &host);
    let paired = match super::device::granted(facts) {
        Some((requested, queue)) => queue.pairs >= requested,
        None => kind.is_none_or(|kind| AttachShape::queue_pairs(kind) == 1),
    };
    Some(paired && shaped.is_ok_and(|shaped| shaped.shape.table_depth == depth))
}

pub(crate) const WAITS: &str = "Recovery::Waits";

pub(crate) fn ended_code(ended: crate::failover::report::Ended) -> String {
    format!("Exit::{ended:?}")
}

struct Written<'c, C>(&'c C);

impl<C: crate::storage::Coded> std::fmt::Display for Written<'_, C> {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        self.0.write_code(f)
    }
}

pub(crate) fn retire_code(check: &impl crate::storage::Coded) -> String {
    let text = Written(check).to_string();
    let name = text.split(' ').next().unwrap_or_default();
    let retire = ended_code(crate::failover::report::Ended::Retire);
    format!("{retire} {name}")
}

pub(crate) fn gated_returned(code: &str) -> bool {
    use crate::failover::evidence::NotSole;
    use crate::failover::report::Ended;
    use crate::failover::restart::Check;
    use crate::storage::{MetadataOutcome, OpenReason};
    let holding = Check::NotHolding(NotSole::ForeignHolder);
    let stale = OpenReason::Metadata(MetadataOutcome::StaleSession);
    code == WAITS
        || code == ended_code(Ended::Retired)
        || code == retire_code(&holding)
        || code == stale.to_string()
}

#[cfg(test)]
pub(crate) use crate::failover::records::Reach;
use crate::soak::{CLOSED_READS, SoakFailure, Step};
pub(crate) use crate::soak::{Draw, Records, Tenancy, begin_replay, draw, format, window_open};

/// `read_step` runs the soak's read step and counts in `closed` the consecutive due reads that found the record
/// window closed. A renewing read resets the count, and a read that is not due leaves it.
///
/// # Errors
///
/// The soak's read step's errors, and [`SoakFailure::Unrenewed`] at `CLOSED_READS` consecutive closed reads, the
/// bound at which the soak ends a run whose window stays closed.
pub(crate) fn read_step<P: crate::storage::Platform, D: crate::storage::Disk>(
    volume: &mut crate::storage::Volume<'_, '_, P, D>,
    records: &mut Records,
    closed: &mut u32,
) -> Result<(), SoakFailure> {
    let store = match crate::soak::read_step(volume, records)? {
        Step::Idle => return Ok(()),
        Step::Renewed => {
            *closed = 0;
            return Ok(());
        }
        Step::Closed { store } => store,
    };
    *closed = closed.saturating_add(1);
    let reads = *closed;
    match reads >= CLOSED_READS {
        true => Err(SoakFailure::Unrenewed { reads, store }),
        false => Ok(()),
    }
}

macro_rules! head_form {
    ($($tokens:tt)*) => {
        $($tokens)*
    };
}
pub(crate) use head_form;

pub(crate) fn serving() -> (crate::net::serving::Serving, Option<String>) {
    let said = format!("owner serving until {:?} or SIGTERM", Duration::MAX);
    (crate::net::serving::Serving::installed(), Some(said))
}

mod held_log;
pub(crate) use held_log::HeldLog;

mod bounded;
pub(crate) use bounded::{bounded_limits, draw_bounded, serving_member, window_ended};

mod journal;
pub(crate) use journal::Journal;

pub(crate) use super::arrival::{Arrival, Buffers, over as arrival_over};
pub(crate) use crate::storage::KeptBytes;
#[cfg(test)]
pub(crate) use crate::storage::Rest;

/// The pass that `tended` of `cell/ops.rs` gives the log's stage: the consecutive turns that may skip the stage and the microseconds since it last ran, as the product's owner holds them for its maintenance stage.
pub(crate) const LOG_PASS: (u32, u64) = (
    crate::net::MAINTAIN_PASS_TURNS,
    crate::net::MAINTAIN_PASS_US,
);

/// The kind of a turn that a case writes by hand: the one the attach shape takes where a mapping states none.
#[cfg(test)]
pub(crate) const UNMAPPED: DeviceKind = crate::storage::AttachShape::UNMAPPED;

/// Whether a publication's refusal is the suffix log's, whatever shortage the log states.
pub(crate) fn history_refused(error: &crate::storage::FillPublishError) -> bool {
    matches!(error, crate::storage::FillPublishError::History(_))
}

/// Sets the bytes of a kept tail on the volume's config, as a shape's plan in `cell/owner.rs` states them where the host's plan keeps tails for the kind.
pub(crate) fn kept_tail(volume: &mut crate::storage::VolumeConfig, bytes: KeptBytes) {
    volume.kept_bytes = bytes;
}

/// The part of the test process's shared memory that a large case takes ahead of all it builds, by the host plan's cases.
#[cfg(test)]
pub(crate) fn holding_mib(mib: u32) -> crate::host::plan::tests::SharedMemory {
    crate::host::plan::tests::holding_mib(mib)
}

/// The lends that the volume's write commands checked, as its report counts them.
pub(crate) fn lends_checked<D: crate::storage::Disk>(
    volume: &crate::storage::warm_cycle::RigVolume<'_, '_, D>,
) -> u64 {
    volume.counters().lends_checked
}

/// The storage's invalidation of `key` that spares a resident whose version `spares` answers true for.
pub(crate) fn invalidated(
    storage: &Storage<TestPlatform>,
    key: &[u8; 32],
    spares: impl Fn(crate::storage::CacheVersion) -> bool,
    tries: usize,
    budget: &mut crate::storage::WorkBudget,
) -> Result<crate::storage::Invalidation, crate::storage::InvalidateError> {
    storage.invalidate_sparing(key, spares, tries, budget)
}

/// Seats the calling thread on `set` under the local memory policy, as `CpuSet::seat_current` answers it.
pub(crate) fn seated(set: &crate::storage::CpuSet) -> io::Result<Option<io::Error>> {
    set.seat_current()
}

/// A cold tenure's volume lends ahead of its certified end, which starts at 0.
pub(crate) fn cold_lent<P: crate::storage::Platform, D: crate::storage::Disk>(
    volume: &mut crate::storage::Volume<'_, '_, P, D>,
) {
    volume.lend_ahead(true);
    volume.certify_to(0);
}

/// Writes the key pair that the storage's capture states into a clean stop's cut, where it states one.
pub(crate) fn cut_keyed(
    storage: &Storage<TestPlatform>,
    cut: &mut crate::storage::checkpoint::Cut,
) {
    if let Some(pair) = storage.capture_key_pair() {
        cut.key(pair);
    }
}

/// Has the storage's platform unmap at its drop the ranges that its kernel backing still maps, for a storage that an input check builds for a figure.
pub(crate) fn returning(storage: &Storage<TestPlatform>) {
    storage.platform.returning();
}

/// [`returning`] for the platform of an arena that an input check builds for a figure.
pub(crate) fn arena_returning(arena: &crate::storage::BufferArena<TestPlatform>) {
    arena.platform().returning();
}

/// Rests the storage's marks by `rest` until its certified end, as `Storage::rest_until_certified` answers it.
#[cfg(test)]
pub(crate) fn rested(
    storage: &Storage<TestPlatform>,
    rest: Rest,
) -> Result<(), impl std::fmt::Debug> {
    storage.rest_until_certified(rest)
}

/// Whether a maintenance report's domain is short of a mark, by the storage's own rule.
#[cfg(test)]
pub(crate) fn domain_short(domain: &crate::storage::DomainReport) -> bool {
    domain.short()
}

/// The slots that fills hold, which a maintenance report's domain counts apart from its free slots.
#[cfg(test)]
pub(crate) fn filling_slots(domain: &crate::storage::DomainReport) -> usize {
    domain.filling_slots
}

/// Sets on the volume's config whether its tails are shared, as a shape's plan in `cell/owner.rs` states it for a record that shares them.
pub(crate) fn shared_tail(volume: &mut crate::storage::VolumeConfig, shared: bool) {
    volume.shared_tails = shared;
}

/// Copies the next entry of the storage's capture into a clean stop's cut with the read mark and the tail unit that the capture hands beside it: one step of the walk that `staged` of `cell/owner.rs` makes. The outer error is the capture's, and the inner one is the cut's refusal of the entry.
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
    let walked = storage.capture_walk(counter, 1, |entry, captured| {
        copied = cut.push_captured(entry, captured, budget);
    });
    walked.map_err(|unvisited| unvisited.error)?;
    Ok(copied)
}

/// Nothing: the head form ends the queue of a simulated drive through the drive's control, behind the driver's drop, in [`queue_ended`].
#[cfg(test)]
pub(crate) fn queue_reset(
    _control: &crate::storage::device::sim::SimControl,
    _disk: &mut impl crate::storage::Disk,
) {
}

/// Ends the queue of a simulated drive whose driver was dropped, so that no copy of its control still runs a command of that queue.
#[cfg(test)]
pub(crate) fn queue_ended(control: &crate::storage::device::sim::SimControl) {
    control.drop_pending();
}

/// Hands the bytes of the running test executable to `each` in file order, as the crate's reader of that executable does.
#[cfg(test)]
pub(crate) fn executable_blocks(each: impl FnMut(&[u8])) -> io::Result<()> {
    crate::exact_child::executable_blocks(each)
}

pub(crate) fn planned_record() -> crate::failover::records::ShardRecord {
    use std::num::{NonZeroU16, NonZeroU32};

    use crate::failover::records::{Ancestry, Host, Reach, ShardRecord, VolumeId};
    use crate::net::ownership::{Shard, ShardGeneration};
    ShardRecord {
        shard: Shard::new(7).expect("nonzero shard"),
        generation: ShardGeneration::new(3).expect("a generation above zero"),
        active: VolumeId::new("vol-0a").expect("a volume ID"),
        owner: Host::new(PLANNED_OWNER).expect("nonzero host"),
        attempts: 0,
        spare: Some((
            VolumeId::new("vol-0b").expect("a volume ID"),
            Host::new(PLANNED_OWNER + 1).expect("nonzero host"),
        )),
        checkpoint: None,
        cut: 0,
        pages: NonZeroU16::new(2).expect("nonzero pages"),
        page_cap: NonZeroU32::new(4096).expect("a nonzero page cap"),
        namespace: crate::storage::store::sim::NAMESPACE,
        ancestry: Ancestry::default(),
        standby: None,
        reach: Reach::Shared,
        label: None,
        binding: None,
    }
}

const PLANNED_OWNER: u64 = 11;

/// The acknowledged bump activates a session at `generation` with attempt number `attempts + 1`.
pub(crate) fn session_at(generation: u64, attempts: u32) -> crate::storage::recovery::Session {
    use crate::failover::records::ShardRecord;
    use crate::net::ownership::ShardGeneration;
    use crate::storage::recovery::Session;
    use crate::storage::store::sim::{MemLog, Shared};
    use crate::storage::store::{Client, Key};
    let store = Shared::new();
    let record = ShardRecord {
        generation: ShardGeneration::new(generation).expect("a generation above zero"),
        attempts,
        ..planned_record()
    };
    let shard = record.shard;
    let created = Client::open(store.clone(), MemLog::default())
        .map(|mut client| client.create_shard(record));
    assert!(
        matches!(created, Ok(Ok(_))),
        "the simulated store takes the record"
    );
    let mut client =
        Client::open(store, MemLog::default()).expect("a client over the simulated store");
    let read = (client.read::<ShardRecord>(Key::Shard(shard))).expect("the record reads");
    let bumped = client.bump(&read).expect("the bump is acknowledged");
    Session::activate(bumped).expect("the bump activates a session")
}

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

/// The config the bind step is asked at a table of `depth`: the one [`asked_of`] gives for the queue pairs of the recorded NVMe entry's kind, or for no pairs where the lock reads no entry. If `mappings()` returns an error, `asked` uses `CONFIG.queue_pairs`.
pub(crate) fn asked(depth: u16, lock: &OwnerLock) -> SpdkConfig {
    use crate::storage::AttachShape;
    let entry = (lock.0.mappings().ok()).and_then(|mappings| mappings.nvme);
    let pairs = entry.map(|entry| AttachShape::queue_pairs(entry.kind));
    super::device::asked_of(depth, pairs)
}

/// The queue pairs that the row of the attach facts' kind asks, beside the queue the controller granted. `None` where `facts` is `None` or states no grant.
pub(crate) fn queue_granted(
    facts: Option<&AttachFacts>,
) -> Option<(u32, crate::storage::QueueGrant)> {
    use crate::storage::AttachShape;
    let facts = facts?;
    Some((
        AttachShape::queue_pairs(facts.kind),
        facts.identify.queue()?,
    ))
}

/// Writes the member `queue` of `io`, the pairs asked beside the grant's pairs, entries and commands, and answers whether the grant holds fewer pairs than asked. With no grant the member reads null and the answer is `true`.
pub(crate) fn queue_noted(
    mut io: serde_json::Value,
    granted: Option<(u32, crate::storage::QueueGrant)>,
) -> (serde_json::Value, bool) {
    let Some((requested, queue)) = granted else {
        io["queue"] = serde_json::Value::Null;
        return (io, true);
    };
    io["queue"] = serde_json::json!({
        "pairs_requested": requested,
        "pairs": queue.pairs,
        "entries": queue.entries,
        "commands": queue.commands,
    });
    (io, queue.pairs < requested)
}

/// Locks the program's pages through the platform of `arena`. A refused lock is said in one line and refuses nothing.
pub(crate) fn lock_program(arena: &crate::storage::BufferArena<TestPlatform>) {
    use crate::storage::Platform;
    if let Err(unlocked) = arena.platform().lock_program() {
        let line = format_args!("cell: the program's pages stay unlocked: {unlocked}");
        super::said::said(line);
    }
}

#[cfg(test)]
pub(super) use super::super::io2::tenure_tests::{acquired_once_free, lifecycle_once_free};

/// The words by which a start refuses `host` for its DMA posture ahead of its environment, by the crate's own admission; `None` where it admits the posture. `early` is the caller's allowance of a start with no IOMMU, which the policy takes. A refusal reads `registration: Frames:` and each road the rule of held frames does not show closed where `early` is set and the reading holds such roads, and `registration: Mode:` and the posture, its roads left out, in every other case.
pub(crate) fn posture_refused(host: &Host, early: bool) -> Option<String> {
    use crate::native::{DmaObserved, DmaPolicy};
    let observed = DmaObserved::read(&host.0);
    let policy = DmaPolicy {
        allow_no_iommu: early,
    };
    if DmaObserved::admitted(observed, policy) {
        return None;
    }
    let posture = DmaObserved {
        movable: None,
        ..observed
    };
    Some(match observed.movable.filter(|_| early) {
        Some(roads) => format!("registration: Frames: {roads}"),
        None => format!("registration: Mode: {posture:?}"),
    })
}

/// [`posture_refused`] under the allowance. The crate's reader takes no root of the descriptor alias from the cell, so `_alias` changes no answer.
#[cfg(test)]
pub(crate) fn posture_through(host: &Host, _alias: &Path) -> Option<String> {
    posture_refused(host, true)
}

/// What `start` makes, called only where [`posture_refused`] gives no words for `host` under `early`; where it gives some, they are the refusal and `start` is not called.
pub(crate) fn posture_started<E>(
    host: &Host,
    early: bool,
    start: impl FnOnce() -> Result<E, Refused>,
) -> Result<E, Refused> {
    match posture_refused(host, early) {
        Some(refused) => Err(Refused::new(refused)),
        None => start(),
    }
}

/// The policy a registration gets under `early`, the caller's allowance of a start with no IOMMU: the allowance as given. The crate's registration reads the posture and the roads of held frames itself, at each registration.
pub(crate) fn posture_policy(early: bool) -> crate::native::DmaPolicy {
    crate::native::DmaPolicy {
        allow_no_iommu: early,
    }
}

/// The config a bind step is asked at a table of `depth` for `pairs` queue pairs: the queue depth that `queue_depth` of `cell/device.rs` gives, with `pairs`, or the harness's own count of pairs for `None`, and with no report of a slow command registered.
pub(crate) fn asked_of(depth: u16, pairs: Option<u32>) -> SpdkConfig {
    SpdkConfig {
        queue_depth: super::device::queue_depth(depth),
        queue_pairs: pairs.unwrap_or(super::super::CONFIG.queue_pairs),
        timeout_io_us: None,
        ..super::super::CONFIG
    }
}

/// The runs of `volume` that wait for a flush.
#[inline]
pub(crate) fn waiting_runs<D: crate::storage::Disk>(
    volume: &crate::storage::Volume<'_, '_, TestPlatform, D>,
) -> u32 {
    volume.waiting_runs()
}

/// Sets the volume's two switches of joined writes, `best_fit` and `hold_full`. Both act under a nonzero `write_join` alone: the volume's placement leaves address order under `best_fit`, and `hold_full` changes when a flush holds the newest open run.
pub(crate) fn fitted(volume: &mut crate::storage::VolumeConfig, best_fit: bool, hold_full: bool) {
    (volume.best_fit, volume.hold_full) = (best_fit, hold_full);
}

/// Sets the parts the volume lays its payload in, which a shape's record states.
pub(crate) fn parted(volume: &mut crate::storage::VolumeConfig, parts: u32) {
    volume.payload_parts = parts;
}

/// The two switches that the attach shape's row states for `kind`, `best_fit` then `hold_full`, and neither for a word that names no kind.
pub(crate) fn fit(kind: &str) -> (bool, bool) {
    let row = crate::storage::AttachShape::named(kind);
    row.map_or((false, false), |row| (row.best_fit, row.hold_full))
}

/// The bytes of a kept tail that the attach shape's row states for `kind`, and `none` for a word that names no kind.
pub(crate) fn kept_bytes(kind: &str, none: crate::storage::KeptBytes) -> crate::storage::KeptBytes {
    let row = crate::storage::AttachShape::named(kind);
    row.map_or(none, |row| row.kept_bytes)
}

/// The validated config with the tails the host's plan keeps over `config`, which validated to `validated` and whose engine charge beside `index` is `total`; `validated` itself where the plan keeps none.
pub(crate) fn kept(
    config: crate::storage::StorageConfig,
    validated: crate::storage::ValidatedConfig,
    index: &crate::index::ValidatedIndex,
    total: usize,
) -> crate::storage::ValidatedConfig {
    crate::host::plan::keeping(config, validated, index, total).1
}
