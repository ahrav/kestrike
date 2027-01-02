//! The warm bootstrap's read wiring over simulated media a running writer left: a tenure captures its entries and
//! writes them as a checkpoint through its own unit commands, a successor attaches with the warm source its record
//! names, probes the root pair, reads the slot and the suffix blocks through the metadata cells on the recovery
//! helpers, and installs the load with no root write; every failure keeps the media and the record.

use std::rc::Rc;

use super::super::super::checkpoint::{PossiblyNamed, READ_LEN, StagedCheckpoint};
use super::super::super::device::Operation;
use super::super::super::device::sim::{Fault, Media, SimControl, media};
use super::super::super::ledger::EngineBudget;
use super::super::super::lenses::Binding;
use super::super::super::lookup::LookupError;
use super::super::super::lookup_tests::lookup;
use super::super::super::portable::scripted::ScriptedClock;
use super::super::super::publish_tests::key;
use super::super::super::readiness::State;
use super::super::super::record::{
    Crc32c, ExtentPosition, HeaderMismatch, RecordConfig, RecordIdentity, claim_header,
    encode_header,
};
use super::super::super::recovery::capture_tests::drain;
use super::super::super::recovery::checkpoint::{Checkpoint, ROW_LEN, SlotLoad, UnitDamage};
use super::super::super::recovery::delta::{
    Block, BlockHole, Cause, Identity, Record, UNIT_LEN, identity_of,
};
use super::super::super::recovery::delta_replay::Hole;
use super::super::super::recovery::delta_tests::{
    fed, packed_as, packed_at, packed_sectored_at, remove,
};
use super::super::super::recovery::suffix_tests::effects;
use super::super::super::recovery::{CaptureEntry, LoadCause, LoadRefusal};
use super::super::super::store_tests::{record, shard};
use super::super::super::test_platform::TestPlatform;
use super::super::super::volume_fixture::fenced;
use super::super::super::volume_fixture::{
    BUFFER, DEPTH, Device, TICK, TestVolume, arena_with, config_for, facts, read_back,
};
use super::super::super::{IO_UNIT, MetadataOutcome, ReadStatus, Storage, Volume};
use super::super::bootstrap_tests::{arena_maintaining, submitted, submitted_in};
use super::super::helpers::PARK;
use super::super::journal_tests::prefixed_storage_with as storage_with;
use super::super::report::WarmReport;
use super::tests::{
    Edit, decoded_from, first_publish, live, read_or_miss, relaunch_in, replayed, resident,
    root_probes, served, settle, units,
};
use super::{WarmSource, read_len};
use crate::failover::records::{Ancestry, Layout, NamedCheckpoint, ShardRecord, Suffix};
use crate::storage::device::sim::sim_attached;

/// The narrow storage whose recovery limits hold a job for every read window and destination, as attach requires of a
/// warm source.
pub(super) fn sourced() -> Storage<TestPlatform> {
    storage_with(|volume| {
        volume.recovery.jobs = (super::super::super::checkpoint::WINDOWS + 1) as u32;
        volume.recovery.adopt = volume.recovery.jobs;
    })
}

/// The records layout over the test prefix of [`PREFIX_UNITS`](super::super::super::owner_fixture::PREFIX_UNITS)
/// units: three slots of `slot_units`, the rest the delta region.
fn layout(slot_units: u32) -> Layout {
    Layout {
        units: super::super::super::owner_fixture::PREFIX_UNITS,
        slots: 3,
        slot_units,
        entries: (slot_units - 1) * crate::failover::records::UNIT_ENTRIES as u32,
    }
}

/// A tenure's media: `count` published objects, their entries captured and written as checkpoint 9 into the slot the
/// tenure's possibly-named set reserved, through the tenure's own unit commands; the writer's session and its free and
/// placeable units.
fn checkpointed(
    count: u8,
) -> (
    Media,
    Vec<CaptureEntry>,
    NamedCheckpoint,
    Layout,
    u64,
    (u64, u64),
) {
    let storage = storage_with(|volume| volume.metadata_commands = 2);
    checkpointed_on(
        &storage,
        layout(2),
        (1..=count).map(|n| (key(n), vec![n; 40])),
    )
}

/// As in [`checkpointed`], the tenure on `storage` publishes `objects` and writes the checkpoint into a slot of
/// `layout`.
pub(super) fn checkpointed_on(
    storage: &Storage<TestPlatform>,
    layout: Layout,
    objects: impl IntoIterator<Item = (crate::index::Key, Vec<u8>)>,
) -> (
    Media,
    Vec<CaptureEntry>,
    NamedCheckpoint,
    Layout,
    u64,
    (u64, u64),
) {
    let store = media(super::super::super::volume_fixture::MEDIA);
    let buffers = arena_maintaining(2, super::super::super::volume_fixture::maintenance_len());
    let authority = crate::storage::ServingAuthority::fixture().laid_out(layout);
    let mut dev = Device::attached(storage, &buffers, Rc::clone(&store), authority);
    let mut count = 0;
    for (key, body) in objects {
        drop(
            super::super::super::publication_tests::publish(storage, &mut dev, &key, &body)
                .unwrap(),
        );
        let mut budget = super::super::super::budget::WorkBudget::new(1 << 20);
        storage
            .service_fills(crate::index::ShardIndex(0), 8, &mut budget)
            .unwrap();
        count += 1;
    }
    storage.start_capture(1024, true, 1024).unwrap();
    let entries = drain(storage);
    assert_eq!(entries.len(), count);
    let session = dev.volume.authority.session().get();
    let mut possible = PossiblyNamed::new((shard(), session), layout, None);
    let checkpoint = Checkpoint {
        shard: shard(),
        session,
        capture: 9,
    };
    let mut stage = StagedCheckpoint::new(
        (Crc32c::detect(), dev.volume.metadata.area.block_write()),
        &mut possible,
        (checkpoint, &entries),
        &EngineBudget::unlimited(),
    )
    .unwrap();
    assert!(
        stage.units().len() <= layout.slot_units as usize,
        "the entries fit the slot"
    );
    for unit in 0..stage.units().len() as u32 {
        dev.volume
            .stage_unit_write(&possible, &mut stage, unit)
            .unwrap();
        let mut out = Vec::with_capacity(16);
        let done = (0..1000)
            .find_map(|_| {
                super::super::super::volume_fixture::step(&mut dev.volume, &dev.control, &mut out);
                dev.volume.take_unit()
            })
            .expect("the unit write ends");
        assert_eq!(
            done,
            super::super::checkpoint::UnitDone::Written {
                slot: stage.slot(),
                unit,
                count: 1
            }
        );
    }
    let named = stage.named();
    let before = units(storage);
    (store, entries, named, layout, session, before)
}

/// The shard record naming `named` at `cut` with `ancestry`, under the test shard at the fixture generation.
pub(super) fn manifest(
    named: NamedCheckpoint,
    cut: u64,
    ancestry: &[Suffix],
    generation: u64,
) -> ShardRecord {
    ShardRecord {
        generation: crate::net::ownership::ShardGeneration::new(generation).unwrap(),
        checkpoint: Some(named),
        cut,
        ancestry: Ancestry::new(ancestry).unwrap(),
        ..record()
    }
}

/// Relaunches `store` on a fresh narrow storage whose attach carries the warm source `source` builds from the
/// record it is given and the attach's session, over an arena of `maintenance` maintenance buffers, and runs
/// `body`. The helpers park, so each job spans a tick.
fn relaunch_sourced<R>(
    store: &Media,
    maintenance: u32,
    source: impl FnOnce(&crate::storage::Session) -> Option<WarmSource>,
    body: impl for<'s> FnOnce(&'s Storage<TestPlatform>, &mut TestVolume<'s, '_>, &SimControl) -> R,
) -> R {
    relaunch_sourced_on(sourced(), store, maintenance, source, body)
}

/// [`relaunch_sourced`] on `storage`.
pub(super) fn relaunch_sourced_on<R>(
    storage: Storage<TestPlatform>,
    store: &Media,
    maintenance: u32,
    source: impl FnOnce(&crate::storage::Session) -> Option<WarmSource>,
    body: impl for<'s> FnOnce(&'s Storage<TestPlatform>, &mut TestVolume<'s, '_>, &SimControl) -> R,
) -> R {
    relaunched(storage, (store, maintenance, true), source, body)
}

/// [`relaunch_sourced_on`], whose body starts before the root gate's probes when `gated` is false.
fn relaunched<R>(
    storage: Storage<TestPlatform>,
    (store, maintenance, gated): (&Media, u32, bool),
    source: impl FnOnce(&crate::storage::Session) -> Option<WarmSource>,
    body: impl for<'s> FnOnce(&'s Storage<TestPlatform>, &mut TestVolume<'s, '_>, &SimControl) -> R,
) -> R {
    use super::super::super::recovery::Labeled;
    relaunched_under(
        storage,
        (store, maintenance, gated),
        Labeled::Shared,
        source,
        body,
    )
}

fn relaunched_under<R>(
    storage: Storage<TestPlatform>,
    medium: (&Media, u32, bool),
    label: super::super::super::recovery::Labeled,
    source: impl FnOnce(&crate::storage::Session) -> Option<WarmSource>,
    body: impl for<'s> FnOnce(&'s Storage<TestPlatform>, &mut TestVolume<'s, '_>, &SimControl) -> R,
) -> R {
    relaunched_headed(storage, medium, (label, None), source, body)
}

fn relaunched_headed<R>(
    storage: Storage<TestPlatform>,
    (store, maintenance, gated): (&Media, u32, bool),
    (label, head): (
        super::super::super::recovery::Labeled,
        Option<super::super::super::recovery::Head>,
    ),
    source: impl FnOnce(&crate::storage::Session) -> Option<WarmSource>,
    body: impl for<'s> FnOnce(&'s Storage<TestPlatform>, &mut TestVolume<'s, '_>, &SimControl) -> R,
) -> R {
    let buffers = if maintenance == 1 {
        arena_with(4, 9)
    } else {
        arena_maintaining(maintenance, 4096)
    };
    let mut authority = crate::storage::ServingAuthority::fixture()
        .labeled(label)
        .headed(head);
    authority.warm = source(&authority.session).map(Box::new);
    let (mut volume, control) =
        super::super::super::volume_fixture::attach_under(&storage, &buffers, store, authority)
            .expect("attach");
    let parking = Parking::on();
    if gated {
        to_the_root_gate(&mut volume, &control);
    }
    let result = body(&storage, &mut volume, &control);
    drop(parking);
    result
}

/// Parks the terminals of each helper pool that this thread makes while the value lives. Its drop, by a panic as by a
/// return, leaves the thread's [`PARK`] as the value found it.
struct Parking(bool);

impl Parking {
    fn on() -> Self {
        Self(PARK.replace(true))
    }
}

impl Drop for Parking {
    fn drop(&mut self) {
        PARK.set(self.0);
    }
}

/// The device byte ranges of every read the device accepted that ends past the root area, inside the metadata prefix
/// or past it, so a read past the named slot shows in the trace, and so does a read that starts inside the root area
/// and runs past its end.
fn prefix_reads(control: &SimControl) -> Vec<(u64, u32)> {
    let reads = device_reads(control).into_iter();
    reads
        .filter(|(start, len)| start + u64::from(*len) > root_area())
        .collect()
}

/// The device byte ranges of every read the device accepted that starts inside the root area, in submission order: a
/// warm attach's are the root gate's two probes, which a test compares with [`root_probes`].
fn root_reads(control: &SimControl) -> Vec<(u64, u32)> {
    let reads = device_reads(control).into_iter();
    reads.filter(|(start, _)| *start < root_area()).collect()
}

/// The token and device start of every read the device accepted past the root area: the warm attach's slot and
/// suffix reads.
fn slot_submitted(control: &SimControl) -> Vec<(super::super::super::device::CommandToken, u64)> {
    let reads = submitted(control, Operation::Read).into_iter();
    reads.filter(|(_, start)| *start >= root_area()).collect()
}

/// The device starts of [`slot_submitted`]'s reads.
fn slot_starts(control: &SimControl) -> Vec<u64> {
    slot_submitted(control)
        .into_iter()
        .map(|(_, start)| start)
        .collect()
}

/// The writes the device accepted, by the device's own counter.
///
/// # Panics
///
/// When the capture leaves out a command that the device accepted. An event past the capture's bound is dropped, so a
/// count or a list read from such a capture can lack a write or a repeated read.
fn writes(control: &SimControl) -> usize {
    let capture = control.capture();
    let [reads, writes] = [Operation::Read, Operation::Write]
        .map(|op| (submitted_in(&capture, op).count(), control.accepted(op)));
    assert!(
        !capture.overflow && reads.0 == reads.1 && writes.0 == writes.1,
        "premise: the capture holds every command the device accepted: overflow {}, captured and accepted reads \
         {reads:?}, writes {writes:?}",
        capture.overflow
    );
    writes.1
}

/// The byte length of the root area.
fn root_area() -> u64 {
    crate::failover::records::ROOT_UNITS * IO_UNIT as u64
}

/// The device byte ranges of every read the device accepted.
fn device_reads(control: &SimControl) -> Vec<(u64, u32)> {
    use super::super::super::device::sim::Captured;
    control
        .capture()
        .events
        .iter()
        .filter_map(|event| match event {
            Captured::Submitted {
                operation: Operation::Read,
                device,
                ..
            } => Some((device.start(), device.byte_len())),
            _ => None,
        })
        .collect()
}

/// Polls a warm attach through its root gate's probes, at most 64 polls: once both probes of the root area reached
/// the device, it ticks the device once more, so the volume's next poll takes probe B's terminal and, past the gate,
/// begins its warm read in the same metadata step. A body then sees the read as a warm attach's first slot read. An
/// attach that leaves its initializing states first, or reaches no second probe within the polls, goes to the body
/// as it stands, whose assertions judge it.
fn to_the_root_gate(volume: &mut TestVolume<'_, '_>, control: &SimControl) {
    for _ in 0..64 {
        control.tick(64);
        if root_reads(control).len() == 2 || !volume.readiness().initializing() {
            return;
        }
        let _ = volume.poll_storage(0, &mut Vec::with_capacity(16));
    }
}

fn raised(volume: &TestVolume<'_, '_>) -> Option<Vec<(u64, u64)>> {
    (volume.certified()).map(|ends| ends.as_slice().to_vec())
}

/// Ticks `volume` through its warm read and install, at most 128 ticks.
pub(super) fn load(volume: &mut TestVolume<'_, '_>, control: &SimControl) {
    for _ in 0..128 {
        if !volume.readiness().initializing() {
            return;
        }
        super::tests::tick(volume, control);
    }
}

/// A successor whose record names the checkpoint reads the root area through the root gate's two probes alone, one
/// block at each root slot, and the slot's units through the metadata cells, each read inside the layout's units and
/// one unit long under the test's one-unit maintenance buffers, writes nothing to the device, and serves every
/// captured entry at `Live` with the writer's free units; the recovery report counts the installed entries and no
/// loss, an opened adoption phase that adopted at least one helper terminal, helper peaks above zero and within the
/// attach's recovery limits, and held units equal to the payload units the restored extents take.
#[test]
fn a_warm_source_reads_the_named_slot_through_the_metadata_cells_and_writes_nothing() {
    let (store, entries, named, layout, _, writer) = checkpointed(3);
    let before = store.borrow().clone();
    relaunch_sourced(
        &store,
        1,
        |session| {
            WarmSource::new(
                &manifest(named, 0, &[], session.generation().get()),
                layout,
                session,
                &fenced(&[]),
            )
        },
        |storage, volume, control| {
            load(volume, control);
            assert_eq!(volume.metadata_outcome(), MetadataOutcome::Open);
            assert_eq!(volume.readiness(), State::Loaded);
            assert_eq!(writes(control), 0, "the warm path writes no device unit");
            let reads = prefix_reads(control);
            let slot = (crate::failover::records::FIRST_SLOT_UNIT
                + u64::from(named.slot) * u64::from(layout.slot_units))
                * IO_UNIT as u64;
            assert_eq!(
                reads,
                (0..u64::from(named.units))
                    .map(|unit| (slot + unit * IO_UNIT as u64, IO_UNIT as u32))
                    .collect::<Vec<_>>(),
                "one read per named unit, each inside the slot"
            );
            let slot_reads = reads.len();
            assert_eq!(control.named_reads(), slot_reads, "each under a name");
            assert_eq!(
                root_reads(control),
                root_probes(volume),
                "the root gate's two probes are the only reads of the root area"
            );
            assert_eq!(units(storage), writer);
            assert_eq!(resident(storage), entries.len());
            let report = volume.recovery_report().warm;
            assert_eq!(
                (
                    report.installed,
                    report.omitted,
                    report.failed_units,
                    report.unread_units
                ),
                (3, 0, 0, 0)
            );
            let recovery = volume.recovery_report();
            let limits = storage.recovery;
            assert!(
                (1..=limits.jobs).contains(&recovery.peak_jobs),
                "{recovery:?}"
            );
            assert!(
                (IO_UNIT as u64..=limits.input_bytes as u64).contains(&recovery.peak_input_bytes),
                "{recovery:?}"
            );
            assert!(
                (1..=limits.output_bytes as u64).contains(&recovery.peak_output_bytes),
                "{recovery:?}"
            );
            let adoption = recovery.phase(super::super::RecoveryPhase::Adoption);
            assert!(
                adoption.start.is_some() && adoption.operations >= 1,
                "{adoption:?}"
            );
            let payload = storage.pool().descriptor().geometry.payload_units();
            assert_eq!(recovery.held_units, payload - units(storage).0);
            assert_eq!(raised(volume), Some(vec![]), "no predecessor suffix");
            live(storage, volume);
            for n in 1..=3 {
                assert_eq!(
                    served(storage, volume, control, n),
                    [&key(n)[..4], &[n; 40][..]].concat()
                );
            }
            assert_eq!(control.named_reads(), slot_reads, "a hit has no name");
            assert_eq!(
                store.borrow()[..16 * IO_UNIT],
                before[..16 * IO_UNIT],
                "the prefix is unchanged"
            );
        },
    );
}

/// A read window is the largest power of two of whole units the maintenance buffer and the device transfer admit, at
/// most [`READ_LEN`]; with two 4096-byte maintenance buffers two reads are outstanding at once and the load is the
/// same.
#[test]
fn a_short_maintenance_buffer_shortens_the_reads_and_the_load_is_unchanged() {
    assert_eq!(read_len(4096, 1 << 20), IO_UNIT as u64);
    assert_eq!(read_len(16384, 1 << 20), 16384);
    assert_eq!(read_len(12288, 1 << 20), 8192);
    assert_eq!(read_len(1 << 20, 1 << 20), READ_LEN);
    assert_eq!(read_len(1 << 20, 6144), 4096);
    assert_eq!(read_len(512, 512), IO_UNIT as u64, "the floor is one unit");
    let (store, entries, named, layout, _, writer) = checkpointed(3);
    relaunch_sourced(
        &store,
        2,
        |session| {
            WarmSource::new(
                &manifest(named, 0, &[], session.generation().get()),
                layout,
                session,
                &fenced(&[]),
            )
        },
        |storage, volume, control| {
            load(volume, control);
            assert_eq!(volume.metadata_outcome(), MetadataOutcome::Open);
            assert_eq!(prefix_reads(control).len(), named.units as usize);
            assert_eq!(units(storage), writer);
            assert_eq!(resident(storage), entries.len());
        },
    );
}

pub(super) const WIDE: usize = 400;

pub(super) const WIDE_LAYOUT: Layout = Layout {
    units: 64,
    slots: 3,
    slot_units: 12,
    entries: 11 * crate::failover::records::UNIT_ENTRIES as u32,
};

/// Each of the `WIDE_BLOCKS` suffix blocks removes a distinct entry from the wide checkpoint.
const WIDE_BLOCKS: u64 = 18;

/// The key pair every [`wide`] storage hashes its index under, so each run routes the wide keys alike.
const WIDE_HASH: (u64, u64) = (0x5749_4445_5F4B_3030, 0x5749_4445_5F4B_3031);

pub(crate) fn wide(
    limits: impl FnOnce(&mut super::super::helpers::RecoveryLimits),
) -> Storage<TestPlatform> {
    wide_with(|volume| limits(&mut volume.recovery))
}

pub(super) fn wide_with(
    edit: impl FnOnce(&mut super::super::VolumeConfig),
) -> Storage<TestPlatform> {
    use super::super::super::config::StorageConfig;
    use super::super::super::publish_tests::{PAGE, index_config, storage_config, storage_from};
    let (shards, fills) = ([WIDE], [2]);
    let index = crate::index::IndexConfig {
        fills: &fills,
        ..index_config(&shards, (1, 1), 1)
    };
    let mut config = StorageConfig {
        lease_limit: 16,
        ..storage_config(WIDE)
    };
    config.volume = crate::storage::test_volume(2 * WIDE * IO_UNIT, WIDE);
    super::super::super::owner_fixture::grow_prefix(&mut config.volume, WIDE_LAYOUT.units);
    let jobs = (super::super::super::checkpoint::WINDOWS + 1) as u32;
    (config.volume.recovery.jobs, config.volume.recovery.adopt) = (jobs, jobs);
    edit(&mut config.volume);
    let mut storage = storage_from(&config, &index, TestPlatform::heap(PAGE));
    let (k0, k1) = WIDE_HASH;
    storage.install_hasher(crate::index::KeyHasher::with_key_pair(k0, k1));
    storage.platform.ticks(&[Some(1)]);
    storage
}

#[test]
fn every_wide_storage_routes_each_wide_key_alike() {
    let routes = |storage: &Storage<TestPlatform>| {
        let index = storage.index().expect("premise: an indexed storage");
        let route = |n| {
            let mut funds = crate::storage::budget::WorkBudget::new(64);
            (index.hasher).route(&wide_key(n), &index.geometry, &mut funds)
        };
        (1..=WIDE as u16).map(route).collect::<Vec<_>>()
    };
    let first = routes(&wide(|_| {}));
    assert!(
        first.iter().all(Result::is_ok),
        "premise: every wide key routes"
    );
    assert_eq!(
        routes(&wide(|_| {})),
        first,
        "a second storage hashes under the same key pair"
    );
}

pub(super) fn wide_key(n: u16) -> crate::index::Key {
    let mut key = [0xA5; 32];
    key[..2].copy_from_slice(&n.to_le_bytes());
    key
}

/// `wide_tenure` checkpoints [`WIDE`] objects with [`WIDE_LAYOUT`] and appends [`WIDE_BLOCKS`] suffix blocks. It
/// returns the keys the suffix blocks remove as the fourth tuple element.
pub(crate) fn wide_tenure() -> (Media, NamedCheckpoint, Suffix, Vec<crate::index::Key>) {
    use super::super::super::recovery::delta::Block;
    let objects = (1..=WIDE as u16).map(|n| (wide_key(n), vec![n as u8; 40]));
    let (store, entries, named, layout, session, _) =
        checkpointed_on(&wide(|_| {}), WIDE_LAYOUT, objects);
    for (lsn, entry) in (0..WIDE_BLOCKS).zip(&entries) {
        let first = Block {
            shard: shard(),
            session,
            lsn,
        };
        let removal = Record::Remove {
            identity: identity_of(entry),
            cause: Cause::Invalidate,
        };
        plant_suffix(&store, &layout, lsn, &packed_at(first, [(lsn, &removal)]));
    }
    let suffix = Suffix {
        session,
        start: 0,
        certified: WIDE_BLOCKS,
        end: WIDE_BLOCKS,
    };
    let removed = entries.iter().take(WIDE_BLOCKS as usize);
    (
        store,
        named,
        suffix,
        removed.map(|entry| entry.key).collect(),
    )
}

/// When `reserving` is true, the driver reserves the command share from [`limits`](super::super::gate_fixture::limits).
#[derive(Debug, Clone, Copy)]
pub(crate) struct Table {
    pub(crate) depth: u16,
    pub(crate) reserving: bool,
    pub(crate) staggered: bool,
}

/// `held` measures peak outstanding reads at the device; `peak` comes from `recovery_report().warm_reads_peak`.
/// `inversions` counts the slot reads the device released at an earlier tick than the read submitted just before
/// them. `served` lists each `n` whose [`wide_key`] a lookup at `Live` finds, with the bytes its read completed with.
#[derive(Debug, PartialEq, Eq)]
pub(crate) struct Deep {
    pub(crate) held: usize,
    pub(crate) peak: u32,
    inversions: usize,
    installed: u64,
    resident: usize,
    units: (u64, u64),
    reads: Vec<(u64, u32)>,
    writes: usize,
    served: Vec<(u16, Vec<u8>)>,
}

/// The device holds each slot read for at least `HELD_TICKS` ticks after submission.
const HELD_TICKS: u32 = 3;

fn maintained(maintenance: u32) -> crate::storage::BufferArena<TestPlatform> {
    super::super::super::volume_fixture::pools_maintained(
        TestPlatform::heap(4096),
        (4, BUFFER),
        (9, BUFFER),
        (maintenance, 4096),
        2,
    )
}

/// During warm open, the device holds each slot read for [`HELD_TICKS`] ticks after submission, and a staggered
/// table's read for up to two ticks more.
pub(crate) fn held_open(
    storage: Storage<TestPlatform>,
    (store, named, suffix): (&Media, NamedCheckpoint, Suffix),
    buffers: &crate::storage::BufferArena<TestPlatform>,
    table: Table,
) -> Deep {
    use super::super::super::device::sim::SimConfig;
    let mut authority = crate::storage::ServingAuthority::fixture();
    let record = manifest(named, 0, &[suffix], authority.session.generation().get());
    let source = WarmSource::new(&record, WIDE_LAYOUT, &authority.session, &fenced(&[]));
    authority.warm = source.map(Box::new);
    let config = SimConfig {
        queue_depth: u32::from(table.depth),
        ..config_for(7)
    };
    let (disk, control) = sim_attached(config, Rc::clone(store), facts(BUFFER));
    let parking = Parking::on();
    let deep = if table.reserving {
        let share = super::super::gate_fixture::limits().commands();
        let (disk, _registry) = super::super::gate_fixture::reserving(disk);
        let volume = attached(&storage, buffers, disk, authority, table.depth);
        held(volume, &control, &storage, (share, table.staggered))
    } else {
        let volume = attached(&storage, buffers, disk, authority, table.depth);
        held(volume, &control, &storage, (0, table.staggered))
    };
    drop(parking);
    deep
}

fn attached<'s, 'a, D: super::super::super::device::Disk>(
    storage: &'s Storage<TestPlatform>,
    buffers: &'a crate::storage::BufferArena<TestPlatform>,
    disk: D,
    authority: crate::storage::ServingAuthority,
    depth: u16,
) -> Volume<'s, 'a, TestPlatform, D> {
    let clock = ScriptedClock::trusted();
    let mut budget = EngineBudget::new(1 << 25);
    Volume::attach(
        storage,
        buffers,
        disk,
        clock,
        authority,
        depth,
        TICK,
        &mut budget,
    )
    .map_err(|(error, _)| error)
    .expect("attach")
}

fn held<'s, D: super::super::super::device::Disk>(
    mut volume: Volume<'s, '_, TestPlatform, D>,
    control: &SimControl,
    storage: &'s Storage<TestPlatform>,
    (share, staggered): (u32, bool),
) -> Deep {
    let (mut holds, mut seen, mut held) = (Vec::new(), 0, 0);
    // The tick at which the device released each slot read, by the read's place in the submission order.
    let mut released = Vec::new();
    for at in 0..4096u32 {
        if !volume.readiness().initializing() {
            break;
        }
        holds.retain(|&(token, due, index)| {
            let ended = at >= due;
            if ended {
                control.release(token);
                released.push((index, at));
            }
            !ended
        });
        super::tests::tick(&mut volume, control);
        let reporting = u32::from(volume.authority.report.is_some());
        let table = volume.table_report();
        assert!(
            table.free_slots + reporting >= share,
            "tick {at}: the reservation share's {share} slots stay free: {table:?}"
        );
        let claimed = volume.metadata.commands.iter().flatten().count() as u32;
        if claimed > 0 {
            // While the volume initializes, a claimed metadata cell holds a bootstrap probe or a warm `Target::Slot` read. Under `ReadShare::Lent`, `write_room` lends read slots only when every metadata cell is free.
            let unclaimed = volume.storage.metadata_commands.saturating_sub(claimed);
            assert_eq!(
                volume.write_room(),
                volume.write_share() + unclaimed,
                "tick {at}: {claimed} claimed cells lend no read slot"
            );
        }
        let submitted = slot_submitted(control);
        for (index, &(token, _)) in submitted.iter().enumerate().skip(seen) {
            control.hold(token);
            let lag = if staggered {
                HELD_TICKS + index as u32 % 3
            } else {
                HELD_TICKS
            };
            holds.push((token, at + lag, index));
        }
        seen = submitted.len();
        held = held.max(control.outstanding());
    }
    assert_eq!(volume.metadata_outcome(), MetadataOutcome::Open);
    released.sort_unstable();
    assert_eq!(
        released.len(),
        seen,
        "premise: the device released every slot read it held"
    );
    let inversions = (released.windows(2))
        .filter(|pair| pair[1].1 < pair[0].1)
        .count();
    let lends = super::super::super::device::ReadShare::Lent;
    assert_eq!(volume.read_share, lends, "premise");
    assert_eq!(
        volume.write_room(),
        volume.write_share() + volume.storage.metadata_commands + volume.read_commands - 1,
        "behind the open the idle read share lends every slot but one"
    );
    let mut reads = prefix_reads(control);
    reads.sort_unstable();
    let report = volume.recovery_report();
    let (resident, units, writes) = (resident(storage), units(storage), writes(control));
    live(storage, &mut volume);
    let mut reader = storage.register().unwrap();
    let served = (1..=WIDE as u16).filter_map(|n| {
        let read = read_or_miss(&mut reader, &mut volume, control, &wide_key(n));
        read.map(|bytes| (n, bytes))
    });
    Deep {
        held,
        peak: report.warm_reads_peak,
        inversions,
        installed: report.warm.installed,
        resident,
        units,
        reads,
        writes,
        served: served.collect(),
    }
}

/// The checkpoint and suffix together supply enough reads to saturate `READ_DEPTH`. Peak outstanding reads equal the
/// smallest of five bounds: `READ_DEPTH`, the table's depth less a reserving driver's share, the maintenance buffers,
/// the windows the output bound holds and the windows the input bound holds. Each row makes one of them the least, and
/// each row's jobs limit exceeds both of that row's window counts. The device's peak in-flight read count and the
/// recovery report's peak both equal that minimum, and the reservation share stays free at every tick. The device
/// holds each read for [`HELD_TICKS`] ticks, so it can hold more reads than each row's least bound. Every tested
/// open installs the same entries from the same reads as the one-buffer open, even when reads complete out of
/// submission order: at `Live`, a lookup finds each key the suffix leaves and misses each key a suffix block removes,
/// and the read of each key it finds completes with the bytes the writer published under it.
/// A warm open performs only reads on the device.
#[test]
fn a_warm_open_keeps_the_least_of_its_bounds_in_reads_outstanding_and_installs_what_a_one_buffer_open_does()
 {
    use super::super::super::checkpoint::READ_DEPTH;
    use super::super::helpers::OUTPUT_PER_BYTE;
    let (store, named, suffix, removed) = wide_tenure();
    let kept = (1..=WIDE as u16).filter(|&n| !removed.contains(&wide_key(n)));
    let kept: Vec<u16> = kept.collect();
    assert_eq!(kept.len(), WIDE - WIDE_BLOCKS as usize, "premise");
    let tenure = (&store, named, suffix);
    let reads = named.units as usize + WIDE_BLOCKS as usize;
    assert!(reads > READ_DEPTH, "{reads} reads");
    let plain = Table {
        depth: DEPTH,
        reserving: false,
        staggered: false,
    };
    let one = held_open(wide(|_| {}), tenure, &maintained(1), plain);
    assert_eq!(
        (one.held, one.peak, one.inversions),
        (1, 1, 0),
        "one buffer reads one window at a time, each read landing before the next is submitted"
    );
    assert_eq!(
        (one.installed, one.resident),
        (kept.len() as u64, kept.len())
    );
    let keys = |deep: &Deep| deep.served.iter().map(|&(n, ..)| n).collect::<Vec<u16>>();
    assert_eq!(keys(&one), kept, "each key the suffix leaves, and no other");
    for (n, bytes) in &one.served {
        let published =
            super::super::super::publication_tests::payload(&wide_key(*n), &[*n as u8; 40]);
        assert_eq!(bytes, &published, "key {n}: the bytes the writer published");
    }
    assert_eq!((one.reads.len(), one.writes), (reads, 0));
    let deep = Table { depth: 24, ..plain };
    let shared = Table {
        reserving: true,
        ..plain
    };
    let staggered = Table {
        staggered: true,
        ..plain
    };
    let share = super::super::gate_fixture::limits().commands() as usize;
    for (maintenance, input, output, table, bound) in [
        (12, 20, 20, plain, "the table's depth"),
        (20, 24, 24, deep, "READ_DEPTH"),
        (12, 20, 20, shared, "the reservation share"),
        (3, 20, 20, plain, "the buffers"),
        (
            12,
            20,
            2,
            plain,
            "the table's depth over two windows of output",
        ),
        (
            12,
            2,
            20,
            plain,
            "the table's depth over two windows of input",
        ),
        (3, 2, 2, plain, "the buffers over two windows"),
        (20, 2, 2, deep, "READ_DEPTH"),
        (
            12,
            2,
            2,
            staggered,
            "the table's depth over two windows, reads landing out of order",
        ),
        (
            12,
            20,
            20,
            staggered,
            "the table's depth, reads landing out of order",
        ),
    ] {
        let room = usize::from(table.depth) - if table.reserving { share } else { 0 };
        let mut bounds = [READ_DEPTH, room, maintenance as usize];
        bounds.sort_unstable();
        assert!(
            bounds[0] < bounds[1],
            "{bound}: one bound is the least: {bounds:?}"
        );
        let least = bounds[0];
        assert!(
            TICK.submit_burst as usize * HELD_TICKS as usize > least,
            "{bound}: the device can hold more than {least} reads"
        );
        if bound == "READ_DEPTH" {
            assert_eq!(least, READ_DEPTH, "{bounds:?}");
        }
        let storage = wide(|limits| {
            limits.input_bytes = input * IO_UNIT;
            limits.output_bytes = output * IO_UNIT * OUTPUT_PER_BYTE;
        });
        assert!(
            storage.recovery.jobs as usize > input.max(output),
            "{bound}"
        );
        let deep = held_open(storage, tenure, &maintained(maintenance), table);
        assert_eq!(
            (deep.held, deep.peak as usize),
            (least, least),
            "{bound} binds at {least}"
        );
        assert_eq!(keys(&deep), kept, "{bound}: the keys the suffix leaves");
        assert_eq!(
            deep.inversions > 0,
            table.staggered,
            "{bound}: a staggered table alone lands a read ahead of one submitted before it: {} inversions",
            deep.inversions
        );
        assert_eq!(
            Deep {
                held: one.held,
                peak: one.peak,
                inversions: one.inversions,
                ..deep
            },
            one,
            "{bound}: the same entries from the same reads as a one-buffer open"
        );
    }
}

/// What a warm open of the wide tenure under a pacing recovery I/O share showed.
#[derive(Debug, PartialEq, Eq)]
struct Paced {
    /// The least count of ticks between two slot reads reaching the device, the bucket's first read apart.
    spacing: Option<u64>,
    /// The most reads the device held at once, and the recovery report's peak.
    held: (usize, u32),
    reads: usize,
    installed: u64,
    resident: usize,
    writes: usize,
}

/// `paced_open` opens the wide tenure with `maintenance` buffers. The device holds each slot read for `hold` ticks.
/// Each owner's recovery I/O budget is `2 * IO_UNIT` bytes per `2 * drain` ticks.
fn paced_open(maintenance: u32, (drain, hold): (u64, u64), owners: u32) -> Paced {
    use super::super::super::device::sim::SimConfig;
    let (store, named, suffix, _) = wide_tenure();
    let storage = wide(|limits| {
        limits.io = super::super::super::recovery::HostShare {
            bytes: u64::from(owners) * 2 * IO_UNIT as u64,
            interval: 2 * drain,
            owners,
        };
    });
    assert!(
        storage.metadata_commands < maintenance,
        "premise: the buffers carry more reads than the metadata share of the table"
    );
    let buffers = maintained(maintenance);
    let mut authority = crate::storage::ServingAuthority::fixture();
    let record = manifest(named, 0, &[suffix], authority.session.generation().get());
    let source = WarmSource::new(&record, WIDE_LAYOUT, &authority.session, &fenced(&[]));
    authority.warm = source.map(Box::new);
    let config = SimConfig {
        queue_depth: u32::from(DEPTH),
        ..config_for(7)
    };
    let (disk, control) = sim_attached(config, Rc::clone(&store), facts(BUFFER));
    let parking = Parking::on();
    let mut volume = attached(&storage, &buffers, disk, authority, DEPTH);
    let (mut holds, mut seen, mut held) = (Vec::new(), 0usize, 0usize);
    let (mut last, mut spacing) = (None::<u64>, None::<u64>);
    for now in 1..=20_000u64 {
        if !volume.readiness().initializing() {
            break;
        }
        holds.retain(|&(token, due)| {
            let ended = now >= due;
            if ended {
                control.release(token);
            }
            !ended
        });
        control.tick(64);
        let _ = volume.poll_storage(now, &mut Vec::with_capacity(16));
        if let Some((ran, released)) = volume
            .metadata
            .helpers
            .as_mut()
            .and_then(|helpers| helpers.parked())
        {
            released.extend(ran.drain(..));
        }
        let submitted = slot_submitted(&control);
        for &(token, _) in submitted.iter().skip(seen) {
            control.hold(token);
            holds.push((token, now + hold));
            if let Some(last) = last {
                spacing = Some(spacing.map_or(now - last, |least: u64| least.min(now - last)));
            }
            last = Some(now);
        }
        seen = submitted.len();
        held = held.max(control.outstanding());
    }
    drop(parking);
    assert_eq!(volume.metadata_outcome(), MetadataOutcome::Open);
    let report = volume.recovery_report();
    Paced {
        spacing,
        held: (held, report.warm_reads_peak),
        reads: prefix_reads(&control).len(),
        installed: report.warm.installed,
        resident: resident(&storage),
        writes: writes(&control),
    }
}

/// WARM-DEPTH beside a pacing recovery I/O share. The share admits one slot read every `DRAIN` ticks, and the device
/// holds each read three such spans and one tick more, so the reads outstanding reach the three maintenance buffers,
/// above the table's metadata share, while each read reaches the device no sooner than `DRAIN` ticks after the read
/// before it. The open reads each unit and block once, writes nothing and installs what the suffix leaves. With the
/// share ignored the same open submits two reads in one tick.
#[test]
fn a_warm_open_under_a_pacing_recovery_io_share_spaces_its_reads_and_holds_its_buffers_count_outstanding()
 {
    use super::super::super::recovery::io_share::IGNORE;
    const DRAIN: u64 = 5;
    const BUFFERS: u32 = 3;
    let (_, named, _, _) = wide_tenure();
    let reads = named.units as usize + WIDE_BLOCKS as usize;
    let kept = WIDE - WIDE_BLOCKS as usize;
    let paced = paced_open(BUFFERS, (DRAIN, 3 * DRAIN + 1), 2);
    assert_eq!(
        paced,
        Paced {
            spacing: Some(DRAIN),
            held: (BUFFERS as usize, BUFFERS),
            reads,
            installed: kept as u64,
            resident: kept,
            writes: 0,
        },
        "the share spaces the reads one drain apart, and the buffers bound the reads outstanding"
    );
    IGNORE.with(|plant| plant.set(true));
    let ignored = paced_open(BUFFERS, (DRAIN, 3 * DRAIN + 1), 2);
    IGNORE.with(|plant| plant.set(false));
    assert_eq!(
        (ignored.spacing, ignored.held, ignored.reads),
        (Some(0), (BUFFERS as usize, BUFFERS), reads),
        "control: an ignored share submits two reads in one tick"
    );
}

#[test]
fn a_warm_open_under_a_recovery_io_share_of_one_owner_submits_two_reads_in_one_tick() {
    const DRAIN: u64 = 5;
    const BUFFERS: u32 = 3;
    let (_, named, _, _) = wide_tenure();
    let reads = named.units as usize + WIDE_BLOCKS as usize;
    let kept = WIDE - WIDE_BLOCKS as usize;
    let whole = paced_open(BUFFERS, (DRAIN, 3 * DRAIN + 1), 1);
    assert_eq!(
        whole,
        Paced {
            spacing: Some(0),
            held: (BUFFERS as usize, BUFFERS),
            reads,
            installed: kept as u64,
            resident: kept,
            writes: 0,
        },
        "the one owner's part of two units an interval spaces no read of its load"
    );
}

/// A device that fails a slot read, or a stop during the read, leaves the unit unread: the load installs nothing,
/// the attempt ends `Unloadable(Unreadable)` with the media and the pool unchanged and no device write, and a later
/// attach over the same media loads warm.
#[test]
fn a_failed_slot_read_counts_as_unread_and_installs_nothing() {
    use super::super::super::device::DeviceStatus;
    use super::super::super::device::sim::Fault;
    let (store, entries, named, layout, _, writer) = checkpointed(3);
    let before = store.borrow().clone();
    for maintenance in [1, 4] {
        let depth = maintenance.min(named.units);
        relaunch_sourced(
            &store,
            maintenance,
            |session| {
                WarmSource::new(
                    &manifest(named, 0, &[], session.generation().get()),
                    layout,
                    session,
                    &fenced(&[]),
                )
            },
            |storage, volume, control| {
                let mut out = Vec::with_capacity(16);
                let mut faulted = false;
                for _ in 0..128 {
                    if !volume.readiness().initializing() {
                        break;
                    }
                    if !faulted && let Some(&(token, _)) = slot_submitted(control).first() {
                        control.fault(token, Fault::Status(DeviceStatus::Kernel(-5)));
                        faulted = true;
                    }
                    control.tick(64);
                    let _ = volume.poll_storage(0, &mut out);
                    if let Some((ran, released)) = volume
                        .metadata
                        .helpers
                        .as_mut()
                        .and_then(|helpers| helpers.parked())
                    {
                        released.extend(ran.drain(..));
                    }
                }
                assert!(faulted, "a read was faulted");
                assert_eq!(
                    volume.metadata_outcome(),
                    MetadataOutcome::Unloadable(LoadRefusal::Unreadable)
                );
                assert_eq!(volume.readiness(), State::Withheld);
                assert_eq!(writes(control), 0);
                assert_eq!(resident(storage), 0, "nothing installed");
                let report = volume.recovery_report();
                assert_eq!(
                    report.warm.unread_units, 1,
                    "the loss record names the unread unit"
                );
                assert_eq!(report.warm_reads_peak, depth, "{maintenance} buffers");
                assert_eq!(store.borrow()[..], before[..], "the media are unchanged");
            },
        );
        relaunch_sourced(
            &store,
            maintenance,
            |session| {
                WarmSource::new(
                    &manifest(named, 0, &[], session.generation().get()),
                    layout,
                    session,
                    &fenced(&[]),
                )
            },
            |storage, volume, control| {
                load(volume, control);
                assert_eq!(volume.metadata_outcome(), MetadataOutcome::Open);
                assert_eq!(units(storage), writer);
                assert_eq!(resident(storage), entries.len());
            },
        );
    }
}

/// A device status fault on the read at each position of a warm attach over a three-object checkpoint and one planted
/// suffix block leaves that unit or block unread: the attempt ends `Unloadable(Unreadable)` with no device write, no
/// resident entry, no slot of the pool holding a row, no pair in the index and the media unchanged, and a clean
/// attach after it loads warm. The faulted attach retries no read,
/// issues every other read of the clean attach, and reports the one unit or block unread, a faulted block alone
/// missed and no suffix overlong: a hold by the volume's drop rule. The attach with no fault submits the suffix
/// block's read, then one read per slot unit, so the sweep faults each of those reads once under each of its two
/// counts of maintenance buffers, one and four.
#[test]
fn a_failed_read_at_each_position_of_a_warm_attach_installs_nothing() {
    use super::super::super::device::DeviceStatus;
    use super::super::super::device::sim::Fault;
    let (store, entries, named, layout, session, _) = checkpointed(3);
    let removed = entries
        .iter()
        .find(|entry| entry.key == key(2))
        .expect("key 2 was captured");
    let block = super::super::super::recovery::delta::Block {
        shard: shard(),
        session,
        lsn: 0,
    };
    let records = [Record::Remove {
        identity: super::super::super::recovery::delta::identity_of(removed),
        cause: Cause::Invalidate,
    }];
    plant_suffix(&store, &layout, 0, &packed_as(block, &records));
    let suffix = Suffix {
        session,
        start: 0,
        certified: 1,
        end: 1,
    };
    let source = |session: &crate::storage::Session| {
        WarmSource::new(
            &manifest(named, 0, &[suffix], session.generation().get()),
            layout,
            session,
            &fenced(&[]),
        )
    };
    let before = store.borrow().clone();
    let clean = |maintenance| {
        relaunch_sourced(&store, maintenance, source, |storage, volume, control| {
            load(volume, control);
            let reads = slot_starts(control);
            assert_eq!(writes(control), 0, "the clean attach writes nothing");
            assert_eq!(volume.metadata_outcome(), MetadataOutcome::Open);
            assert_eq!(
                resident(storage),
                entries.len() - 1,
                "the suffix removes key 2"
            );
            live(storage, volume);
            let mut reader = storage.register().unwrap();
            assert!(
                matches!(lookup(&mut reader, &key(2), 4), Err(LookupError::Missing)),
                "the suffix removes key 2"
            );
            for n in [1, 3] {
                assert_eq!(
                    served(storage, volume, control, n),
                    [&key(n)[..4], &[n; 40][..]].concat()
                );
            }
            reads
        })
    };
    for maintenance in [1, 4] {
        let reads = clean(maintenance);
        assert_eq!(reads.len(), 3, "the suffix block, then each slot unit");
        let region =
            (layout.units - super::super::super::recovery::delta::blocks(&layout)) * IO_UNIT as u64;
        let slot = (crate::failover::records::FIRST_SLOT_UNIT
            + u64::from(named.slot) * u64::from(layout.slot_units))
            * IO_UNIT as u64;
        assert_eq!(
            reads[0], region,
            "the suffix block is read first: {reads:?}"
        );
        assert_eq!(
            reads[1..],
            (0..u64::from(named.units))
                .map(|unit| slot + unit * IO_UNIT as u64)
                .collect::<Vec<_>>(),
            "then one read per named unit of the slot"
        );
        let mut faulted = Vec::new();
        for n in 1..=reads.len() {
            relaunch_sourced(&store, maintenance, source, |storage, volume, control| {
                let mut fault = None;
                for _ in 0..128 {
                    if !volume.readiness().initializing() {
                        break;
                    }
                    if fault.is_none()
                        && let Some(&(token, start)) = slot_submitted(control).get(n - 1)
                    {
                        control.fault(token, Fault::Status(DeviceStatus::Kernel(-5)));
                        fault = Some(start);
                    }
                    super::tests::tick(volume, control);
                }
                let fault = fault.expect("the read is submitted and faulted");
                faulted.push(fault);
                assert_eq!(
                    slot_starts(control),
                    reads,
                    "read {n}: the failed read is not retried and every later read is issued"
                );
                assert_eq!(
                    volume.recovery_report().warm_reads_peak as usize,
                    reads.len().min(maintenance as usize),
                    "read {n}: over {maintenance} buffers the faulted read stands beside every read the buffers hold"
                );
                let report = volume.recovery_report().warm;
                let expected = if fault >= region {
                    (0, 1, 1, None)
                } else {
                    let unit = ((fault - slot) / IO_UNIT as u64) as u32;
                    (1, 0, 0, Some(UnitDamage::Unread { unit }))
                };
                assert_eq!(
                    (
                        report.unread_units,
                        report.suffix_unread,
                        report.suffix_missed,
                        report.first_damage
                    ),
                    expected,
                    "read {n}: the faulted unit or block alone is unread, and a faulted block alone is missed"
                );
                assert_eq!(report.suffix_overlong, 0, "read {n}: no overlong suffix");
                assert!(
                    !volume.recovery.warm_droppable(),
                    "read {n}: the volume's drop rule reads a hold"
                );
                assert_eq!(
                    volume.metadata_outcome(),
                    MetadataOutcome::Unloadable(LoadRefusal::Unreadable),
                    "read {n}"
                );
                assert_eq!(volume.readiness(), State::Withheld, "read {n}");
                assert_eq!(writes(control), 0, "read {n}");
                assert_eq!(resident(storage), 0, "read {n}: nothing installed");
                assert_eq!(
                    member_rows(storage).len(),
                    0,
                    "read {n}: no slot of the refused storage holds a row"
                );
                assert_eq!(
                    index_pairs(storage),
                    [],
                    "read {n}: the index of the refused storage holds no pair"
                );
            });
            assert!(
                *store.borrow() == before,
                "read {n}: the media are unchanged"
            );
            assert_eq!(
                clean(maintenance),
                reads,
                "after read {n}, a clean attach loads warm"
            );
            assert!(
                *store.borrow() == before,
                "after read {n}: the clean attach leaves the media unchanged"
            );
        }
        assert_eq!(
            faulted, reads,
            "the sweep faults every read of the clean attach once"
        );
    }
}

/// Control of [`writes`]. A capture cut ahead of the attach's slot reads holds none of them and would hold no write
/// either, so the captured commands alone read as an attach that wrote nothing. The count refuses such a capture.
#[test]
#[should_panic(expected = "premise: the capture holds every command the device accepted")]
fn control_a_capture_cut_at_its_bound_fails_the_count_of_writes() {
    let (store, _, named, layout, _, _) = checkpointed(3);
    let source = |session: &crate::storage::Session| {
        let record = manifest(named, 0, &[], session.generation().get());
        WarmSource::new(&record, layout, session, &fenced(&[]))
    };
    relaunch_sourced(&store, 1, source, |_, volume, control| {
        control.set_capture_bound(control.capture().events.len());
        load(volume, control);
        assert_eq!(volume.metadata_outcome(), MetadataOutcome::Open);
        assert!(
            slot_starts(control).is_empty(),
            "the cut capture shows no slot read"
        );
        assert_eq!(writes(control), 0);
    });
}

/// A device that refuses a slot read's submit for good leaves the unit unread: the refusal returns the read's charge
/// and clears its cell, the attempt ends `Unloadable(Unreadable)` with no device write, no restored entry, the media
/// unchanged and the pool holding no job or charge once its terminals landed, and a later attach over the same media
/// loads warm.
#[test]
fn a_slot_read_refused_for_good_at_submit_counts_as_unread_and_installs_nothing() {
    use super::super::super::checkpoint::FAILED_READS;
    use super::super::super::device::{RefusalReason, SubmitRefusal};
    let objects = (1..=100u16).map(|n| (wide_key(n), vec![n as u8; 40]));
    let (store, entries, named, layout, _, writer) =
        checkpointed_on(&wide(|_| {}), WIDE_LAYOUT, objects);
    assert!(named.units >= 4, "the slot spans {} reads", named.units);
    let before = store.borrow().clone();
    let source = |session: &crate::storage::Session| {
        WarmSource::new(
            &manifest(named, 0, &[], session.generation().get()),
            layout,
            session,
            &fenced(&[]),
        )
    };
    let first = (crate::failover::records::FIRST_SLOT_UNIT
        + u64::from(named.slot) * u64::from(layout.slot_units))
        * IO_UNIT as u64;
    let roomy = || {
        wide(|limits| {
            limits.input_bytes = 16 * IO_UNIT;
            limits.output_bytes = 16 * IO_UNIT * super::super::helpers::OUTPUT_PER_BYTE;
        })
    };
    for maintenance in [1, 4] {
        let depth = (maintenance as usize).min(named.units as usize);
        relaunch_sourced_on(
            roomy(),
            &store,
            maintenance,
            source,
            |storage, volume, control| {
                let failed = FAILED_READS.get();
                control.refuse_next(SubmitRefusal {
                    reason: RefusalReason::InvalidRange,
                    code: None,
                });
                let _ = volume.poll_storage(0, &mut Vec::with_capacity(16));
                assert!(volume.metadata.reading.is_some(), "the warm read began");
                assert_eq!(FAILED_READS.get() - failed, 1);
                assert_eq!(
                    volume.report.metadata_refused, 1,
                    "the slot read's submit was refused"
                );
                let reads = prefix_reads(control);
                assert!(
                    reads.iter().all(|&(start, _)| start != first),
                    "the refused read never reached the device: {reads:?}"
                );
                assert_eq!(reads.len(), depth - 1, "{maintenance} buffers");
                load(volume, control);
                assert_eq!(
                    volume.metadata_outcome(),
                    MetadataOutcome::Unloadable(LoadRefusal::Unreadable)
                );
                assert_eq!(volume.readiness(), State::Withheld);
                let report = volume.recovery_report();
                assert_eq!(report.warm.unread_units, 1);
                let line = volume.open_reason().to_string();
                assert!(
                    line.ends_with(" first_unit_read=Refused(InvalidRange) first_lsn_read=-"),
                    "the line names the refusal of the one read that reached no device: {line}"
                );
                let beside = (maintenance as usize).min(named.units as usize - 1);
                assert_eq!(
                    report.warm_reads_peak as usize, beside,
                    "{maintenance} buffers"
                );
                assert_eq!(writes(control), 0);
                assert_eq!(resident(storage), 0, "nothing installed");
                assert!(
                    volume.metadata.commands.iter().all(Option::is_none),
                    "no cell holds the refused read"
                );
                let held =
                    (volume.metadata.helpers.as_ref()).map(super::super::helpers::Helpers::held);
                assert!(
                    held.is_none_or(|(jobs, charge)| jobs == 0 && charge == Default::default()),
                    "the pool holds no job or charge: {held:?}"
                );
            },
        );
        assert_eq!(store.borrow()[..], before[..], "the media are unchanged");
        relaunch_sourced_on(
            roomy(),
            &store,
            maintenance,
            source,
            |storage, volume, control| {
                load(volume, control);
                assert_eq!(volume.metadata_outcome(), MetadataOutcome::Open);
                assert_eq!(units(storage), writer);
                assert_eq!(resident(storage), entries.len());
            },
        );
    }
}

/// A helper that panics on a slot job fails the decode: the attempt ends `MetadataFailed` with the readiness
/// `Withheld`, installs nothing, writes nothing, and the media and the record stay for a later attach, which loads
/// warm.
#[test]
fn a_panicking_slot_job_fails_the_warm_load_closed_and_keeps_the_media() {
    let (store, entries, named, layout, _, writer) = checkpointed(3);
    let before = store.borrow().clone();
    for maintenance in [1, 4] {
        super::super::helpers::PANIC.with(|panic| panic.set(true));
        relaunch_sourced(
            &store,
            maintenance,
            |session| {
                WarmSource::new(
                    &manifest(named, 0, &[], session.generation().get()),
                    layout,
                    session,
                    &fenced(&[]),
                )
            },
            |storage, volume, control| {
                let depth = maintenance.min(named.units);
                if depth > 1 {
                    // The poll behind the root gate submits every slot read, and the device holds the last one, so the
                    // owner adopts the helper's panic while that sibling read is at the device.
                    let _ = volume.poll_storage(0, &mut Vec::with_capacity(16));
                    let slots = slot_submitted(control);
                    assert_eq!(
                        slots.len(),
                        depth as usize,
                        "the slot reads are at the device"
                    );
                    let &(sibling, _) = slots.last().expect("a slot read");
                    control.hold(sibling);
                    let failed = |volume: &mut TestVolume<'_, '_>| {
                        (volume.metadata.reading.as_mut())
                            .is_some_and(|reading| reading.reader.decode().done())
                    };
                    for _ in 0..64 {
                        if failed(volume) {
                            break;
                        }
                        super::tests::tick(volume, control);
                    }
                    assert!(failed(volume), "the owner adopted the helper's panic");
                    let reading = volume.metadata.reading.as_ref().expect("the read runs");
                    assert!(
                        !reading.reader.done(),
                        "the reader waits for the sibling read"
                    );
                    assert_eq!(
                        control.outstanding(),
                        1,
                        "the sibling read is at the device"
                    );
                    assert_eq!(volume.metadata_outcome(), MetadataOutcome::Bootstrapping);
                    assert_eq!(volume.readiness(), State::Loading);
                    assert_eq!((resident(storage), writes(control)), (0, 0));
                    control.release(sibling);
                }
                load(volume, control);
                super::super::helpers::PANIC.with(|panic| panic.set(false));
                assert_eq!(
                    volume.recovery_report().warm_reads_peak,
                    depth,
                    "{maintenance} buffers"
                );
                assert_eq!(
                    control.delivered(Operation::Read),
                    2 + depth as usize,
                    "the root gate's two probes and every slot read ended"
                );
                assert_eq!(volume.metadata_outcome(), MetadataOutcome::MetadataFailed);
                assert_eq!(volume.readiness(), State::Withheld);
                assert_eq!(writes(control), 0);
                assert_eq!(resident(storage), 0);
                assert_eq!(volume.recovery_report().warm.installed, 0);
                assert_eq!(store.borrow()[..], before[..]);
            },
        );
        super::super::helpers::PANIC.with(|panic| panic.set(false));
        relaunch_sourced(
            &store,
            maintenance,
            |session| {
                WarmSource::new(
                    &manifest(named, 0, &[], session.generation().get()),
                    layout,
                    session,
                    &fenced(&[]),
                )
            },
            |storage, volume, control| {
                load(volume, control);
                assert_eq!(volume.metadata_outcome(), MetadataOutcome::Open);
                assert_eq!(units(storage), writer);
                assert_eq!(resident(storage), entries.len());
            },
        );
    }
}

/// A warm attach through the production attach whose helper CPU set the kernel refuses fails the read pool's start:
/// the attempt ends `MetadataFailed` with no pool, no slot read, no restored entry and the media unchanged.
#[test]
#[cfg(not(loom))]
fn a_refused_helper_placement_ends_a_sourced_warm_attach_before_any_slot_read() {
    let (store, _, named, layout, _, _) = checkpointed(3);
    let before = store.borrow().clone();
    let allowed = super::super::CpuSet::current().unwrap();
    let outside = (0..super::super::MAX_CPUS)
        .rev()
        .find(|&cpu| !allowed.contains(cpu))
        .expect("some CPU index lies outside the allowed set");
    let storage = storage_with(|volume| {
        volume.recovery.jobs = (super::super::super::checkpoint::WINDOWS + 1) as u32;
        volume.recovery.adopt = volume.recovery.jobs;
        volume.recovery.cpus = super::super::CpuSet::from_cpus(&[outside]).unwrap();
    });
    let source = |session: &crate::storage::Session| {
        WarmSource::new(
            &manifest(named, 0, &[], session.generation().get()),
            layout,
            session,
            &fenced(&[]),
        )
    };
    relaunch_sourced_on(storage, &store, 1, source, |storage, volume, control| {
        load(volume, control);
        assert_eq!(volume.metadata_outcome(), MetadataOutcome::MetadataFailed);
        assert!(volume.metadata.helpers.is_none(), "no pool started");
        assert_eq!(prefix_reads(control), [], "no slot read reached the device");
        assert_eq!(writes(control), 0);
        assert_eq!(resident(storage), 0);
    });
    assert!(*store.borrow() == before, "the media is unchanged");
}

/// A withdrawal while a sourced warm attach's slot read is at the device cancels the read pool, so its threads end
/// while the withdrawn volume lives on, nothing installs and the media keep the predecessor's bytes.
#[test]
#[cfg(not(loom))]
fn a_withdrawal_with_a_slot_read_in_flight_ends_the_read_helpers() {
    let (store, _, named, layout, _, _) = checkpointed(3);
    let before = store.borrow().clone();
    let source = |session: &crate::storage::Session| {
        WarmSource::new(
            &manifest(named, 0, &[], session.generation().get()),
            layout,
            session,
            &fenced(&[]),
        )
    };
    for maintenance in [1, 4] {
        let depth = (maintenance as usize).min(named.units as usize);
        relaunch_sourced_on(
            sourced(),
            &store,
            maintenance,
            source,
            |storage, volume, control| {
                let ended = |volume: &TestVolume<'_, '_>| {
                    (volume.metadata.helpers.as_ref())
                        .is_some_and(super::super::helpers::Helpers::ended)
                };
                let _ = volume.poll_storage(0, &mut Vec::with_capacity(16));
                assert_eq!(
                    prefix_reads(control).len(),
                    depth,
                    "the first slot reads are at the device over {maintenance} buffers"
                );
                assert!(volume.metadata.reading.is_some(), "the read is in flight");
                assert!(
                    volume.metadata.helpers.is_some(),
                    "the attach started its read pool"
                );
                assert!(!ended(volume), "the read helpers run until the withdrawal");
                assert_eq!(storage.withdraw(), State::Withheld);
                let deadline = std::time::Instant::now() + std::time::Duration::from_secs(5);
                while std::time::Instant::now() < deadline && !ended(volume) {
                    super::tests::tick(volume, control);
                    std::thread::sleep(std::time::Duration::from_millis(5));
                }
                assert!(ended(volume), "the withdrawn attempt's read helpers ended");
                assert_eq!(
                    resident(storage),
                    0,
                    "the withdrawn attempt installed nothing"
                );
                assert_eq!(writes(control), 0);
            },
        );
        assert!(*store.borrow() == before, "the media is unchanged");
    }
}

/// Closing the volume, losing the device, or withdrawing authority while the slot reads are in flight leaves zero
/// resident entries and preserves the media, and a later attach over the same media loads warm. Over four maintenance
/// buffers each cut yields the same `(metadata_outcome, readiness)` as with one buffer: a close
/// `(Bootstrapping, Closed)` and a device loss `(Bootstrapping, Withheld)`, each with every cell empty. After a
/// withdrawal the device's accepted read count stays constant.
#[test]
fn a_close_a_device_loss_or_a_withdrawal_with_several_slot_reads_in_flight_installs_nothing() {
    use super::super::super::checkpoint::{COPIES, FAILED_READS};
    use super::super::super::device::sim::Captured;
    use super::super::super::device::{Classification, RefusalReason, SubmitRefusal};
    use super::super::volume_tests::refused;
    use crate::failover::serving::{Cause, Event};
    let objects = (1..=200u16).map(|n| (wide_key(n), vec![n as u8; 40]));
    let (store, entries, named, layout, _, writer) =
        checkpointed_on(&wide(|_| {}), WIDE_LAYOUT, objects);
    assert!(named.units > 4, "the slot spans {} reads", named.units);
    let before = store.borrow().clone();
    let source = |session: &crate::storage::Session| {
        WarmSource::new(
            &manifest(named, 0, &[], session.generation().get()),
            layout,
            session,
            &fenced(&[]),
        )
    };
    let roomy = || {
        wide(|limits| {
            limits.input_bytes = 16 * IO_UNIT;
            limits.output_bytes = 16 * IO_UNIT * super::super::helpers::OUTPUT_PER_BYTE;
        })
    };
    let full = SubmitRefusal {
        reason: RefusalReason::QueueFull,
        code: None,
    };
    let gone = SubmitRefusal {
        reason: RefusalReason::DeviceGone,
        code: None,
    };
    // The second loss arm leaves the device answering and turns the next submit away `DeviceGone`, so the loss
    // shows at a late submit of the attempt.
    let ends = [
        (Cut::Close, false, State::Closed),
        (Cut::Gone, false, State::Withheld),
        (Cut::Gone, true, State::Withheld),
        (Cut::Withdraw, false, State::Withheld),
    ];
    for (cut, late, readiness) in ends {
        for maintenance in [1, 4] {
            let (flight, staged) = if maintenance == 1 { (1, 0) } else { (2, 2) };
            relaunch_sourced_on(
                roomy(),
                &store,
                maintenance,
                source,
                |storage, volume, control| {
                    let _ = volume.poll_storage(0, &mut Vec::with_capacity(16));
                    if staged > 0 {
                        control.tick(staged as u32);
                        control.refuse_next(full);
                        let _ = volume.poll_storage(0, &mut Vec::with_capacity(16));
                    }
                    assert_eq!(
                        (
                            prefix_reads(control).len(),
                            control.outstanding(),
                            volume.metadata.staged as usize
                        ),
                        (flight + staged, flight, staged),
                        "{cut:?}: {flight} slot reads at the device and {staged} staged over {maintenance} buffers"
                    );
                    let failed = FAILED_READS.get();
                    let refused_before = volume.report().metadata_refused;
                    match cut {
                        Cut::Close => _ = volume.close(),
                        Cut::Gone if late => control.refuse_next(gone),
                        Cut::Gone => control.set_gone(),
                        _ => _ = volume.authority_event(Event::Withdraw(Cause::Planned)),
                    }
                    let submitted = control.accepted(Operation::Read);
                    let before = refused(control);
                    let copies = COPIES.get();
                    if cut == Cut::Withdraw {
                        let held = |cells: &[Option<super::super::metadata::Command<'_>>]| {
                            (cells.iter().flatten())
                                .filter(|command| command.outstanding())
                                .count()
                        };
                        let beside_root = super::super::metadata::ROOT + 1;
                        assert_eq!(
                            held(&volume.metadata.commands[beside_root..]),
                            if maintenance == 1 { 0 } else { flight },
                            "{cut:?} over {maintenance} buffers: premise: over one buffer the device holds \
                             the root cell's read, and over four it holds reads of cells beside the root cell"
                        );
                        let _ = volume.poll_storage(0, &mut Vec::with_capacity(16));
                        assert_eq!(
                            (
                                volume.readiness(),
                                held(&volume.metadata.commands),
                                control.outstanding()
                            ),
                            (State::Loading, flight, flight),
                            "{cut:?} over {maintenance} buffers: a turn of the withdrawn tenure keeps the \
                             {flight} slot reads the device holds in their cells and the bootstrap loading"
                        );
                    }
                    if late && staged > 0 {
                        let _ = volume.poll_storage(0, &mut Vec::with_capacity(16));
                        assert_eq!(
                            volume.table.report().admission,
                            crate::storage::Admission::Lost,
                            "the command table records the refused submit as its loss"
                        );
                        assert_eq!((control.outstanding(), volume.is_lost()), (flight, true));
                        assert!(volume.metadata.commands.iter().all(Option::is_none));
                    }
                    load(volume, control);
                    for _ in 0..32 {
                        super::tests::tick(volume, control);
                    }
                    if late && staged > 0 {
                        let capture = control.capture();
                        assert!(!capture.overflow);
                        let delivered = capture.events[control.lost_at().unwrap()..].iter().filter(|event| {
                            matches!(event, Captured::Delivered { status, .. } if status.classify(IO_UNIT as u32) == Classification::Success)
                        });
                        assert_eq!(delivered.count(), flight, "successful late deliveries");
                        assert_eq!(COPIES.get(), copies, "late terminals copy nothing");
                    }
                    assert_eq!(
                        (volume.metadata_outcome(), volume.readiness()),
                        (MetadataOutcome::Bootstrapping, readiness),
                        "{cut:?} over {maintenance} buffers"
                    );
                    assert_eq!(
                        control.accepted(Operation::Read),
                        submitted,
                        "{cut:?}: no read reaches the device behind the cut"
                    );
                    assert_eq!(
                        (refused(control) - before, volume.is_lost()),
                        (usize::from(late), cut == Cut::Gone),
                        "{cut:?}, late {late}: the one late submit the device turns away shows the loss, and no submit follows it"
                    );
                    assert_eq!(
                        volume.report().metadata_refused - refused_before,
                        u64::from(late),
                        "{cut:?}, late {late}, buffers {maintenance}: no further submit reaches the command table"
                    );
                    let cells = volume.metadata.commands.iter();
                    assert!(
                        cells.flatten().next().is_none(),
                        "{cut:?}: a cell holds a read"
                    );
                    assert_eq!(resident(storage), 0, "{cut:?}: nothing installed");
                    assert_eq!(
                        FAILED_READS.get(),
                        failed,
                        "{cut:?}: no failure reaches the reader"
                    );
                    let warm = volume.recovery_report().warm;
                    assert_eq!(
                        (warm.installed, warm.unread_units, warm.suffix_unread),
                        (0, 0, 0),
                        "{cut:?}, late {late}: the interrupted attempt reports no installed or unread units"
                    );
                    assert_eq!(writes(control), 0, "{cut:?}");
                    let peak = volume.recovery_report().warm_reads_peak as usize;
                    assert_eq!(peak, flight + staged, "{cut:?}");
                },
            );
            assert!(*store.borrow() == before, "{cut:?}: the media is unchanged");
            relaunch_sourced_on(
                roomy(),
                &store,
                maintenance,
                source,
                |storage, volume, control| {
                    load(volume, control);
                    assert_eq!(volume.metadata_outcome(), MetadataOutcome::Open, "{cut:?}");
                    assert_eq!(units(storage), writer);
                    assert_eq!(resident(storage), entries.len());
                },
            );
        }
    }
}

/// The device byte at which the suffix block `lsn` of `layout`'s delta region starts.
fn block_start(layout: &Layout, lsn: u64) -> usize {
    let region = super::super::super::recovery::delta::blocks(layout);
    (layout.units - region + lsn % region) as usize * IO_UNIT
}

/// Writes `units` as the suffix blocks from LSN `first` of `layout`'s delta region into `store`.
pub(super) fn plant_suffix(
    store: &Media,
    layout: &Layout,
    first: u64,
    units: &[Box<[u8; UNIT_LEN]>],
) {
    for (lsn, unit) in (first..).zip(units) {
        let prefix = block_start(layout, lsn);
        store.borrow_mut()[prefix..prefix + IO_UNIT].copy_from_slice(&unit[..]);
    }
}

/// A maker of suffix inserts over a checkpoint of `entries`: its insert takes the caller's `key(n)`, the next slot
/// no entry holds, at incarnation 1, and the next payload unit past the end of every entry's extents. For distinct
/// `n` whose keys no entry holds, no entry and no other insert of the maker shares its key, slot or unit.
pub(super) fn inserting(entries: &[CaptureEntry]) -> impl FnMut(u8) -> Record + '_ {
    let taken = |bits: &u64| {
        let extent = super::ExtentLocator::from_bits(*bits);
        extent.start_unit() + u64::from(extent.len_units())
    };
    let end = entries.iter().flat_map(|entry| &entry.extents).map(taken);
    let end = end.max().expect("the entries hold extents");
    let held: Vec<usize> = entries.iter().map(CaptureEntry::slot).collect();
    let free = (0u64..).filter(move |&slot| !held.contains(&(slot as usize)));
    let mut free = free.zip(end..);
    move |n| {
        let (slot, unit) = free.next().expect("a slot the writer left free");
        let extent = super::ExtentLocator::new(unit, 1).unwrap();
        Record::Insert(CaptureEntry {
            key: key(n),
            allocation: slot << 32 | 1,
            extents: vec![extent.bits()],
            ..entries[0].clone()
        })
    }
}

/// The predecessor's suffix removes one checkpoint entry: the suffix blocks are read first, the removed entry misses
/// at `Live` with its units free, the others serve, and a tail hole certifies the suffix to the hole; a suffix already
/// certified to that end raises nothing, and a damaged suffix block below the certified end refuses `StaleWrite` with
/// nothing installed.
#[test]
fn a_suffix_remove_reaches_the_warm_load_and_the_predecessor_suffix_is_certified_to_its_hole() {
    let (store, entries, named, layout, session, writer) = checkpointed(3);
    let removed = entries
        .iter()
        .find(|entry| entry.key == key(2))
        .expect("key 2 was captured");
    let block = super::super::super::recovery::delta::Block {
        shard: shard(),
        session,
        lsn: 0,
    };
    let records = [Record::Remove {
        identity: super::super::super::recovery::delta::identity_of(removed),
        cause: Cause::Invalidate,
    }];
    let blocks = packed_as(block, &records);
    assert_eq!(blocks.len(), 1);
    plant_suffix(&store, &layout, 0, &blocks);
    let removed_units = u64::from(super::ExtentLocator::from_bits(removed.extents[0]).len_units());
    let suffix = Suffix {
        session,
        start: 0,
        certified: 0,
        end: 3,
    };
    let source = |named, ancestry: Vec<Suffix>| {
        move |session: &crate::storage::Session| {
            WarmSource::new(
                &manifest(named, 0, &ancestry, session.generation().get()),
                layout,
                session,
                &fenced(&[]),
            )
        }
    };
    relaunch_sourced(
        &store,
        1,
        source(named, vec![suffix]),
        |storage, volume, control| {
            assert_eq!(raised(volume), None, "ahead of its commit");
            load(volume, control);
            assert_eq!(volume.metadata_outcome(), MetadataOutcome::Open);
            let reads = prefix_reads(control);
            let region_start = (layout.units
                - super::super::super::recovery::delta::blocks(&layout))
                * IO_UNIT as u64;
            assert!(
                reads[..3].iter().all(|(start, _)| *start >= region_start),
                "the suffix blocks are read first: {reads:?}"
            );
            assert_eq!(
                reads.len(),
                5 + named.units as usize,
                "three suffix blocks, each slot unit, and the tail's block and the block behind it once more: {reads:?}"
            );
            let issues = |lsn: u64| {
                let at = region_start + lsn * IO_UNIT as u64;
                reads.iter().filter(|read| read.0 == at).count()
            };
            assert_eq!(
                [0, 1, 2].map(issues),
                [1, 2, 2],
                "block 1 holds the suffix's first hole: {reads:?}"
            );
            assert_eq!(resident(storage), 2);
            assert_eq!(
                units(storage).0,
                writer.0 + removed_units,
                "the removed entry's units are free"
            );
            assert_eq!(
                raised(volume),
                Some(vec![(session, 1)]),
                "blocks 1 and 2 are the unflushed tail, so the suffix certifies to the first hole"
            );
            assert_eq!(
                raised(volume),
                Some(vec![(session, 1)]),
                "a second call returns the load's ends again"
            );
            let report = volume.recovery_report().warm;
            assert_eq!(
                (report.suffix_tails, report.suffix_damage, report.installed),
                (1, 0, 2)
            );
            live(storage, volume);
            let mut reader = storage.register().unwrap();
            assert!(matches!(
                lookup(&mut reader, &key(2), 4),
                Err(LookupError::Missing)
            ));
            for n in [1, 3] {
                assert_eq!(
                    served(storage, volume, control, n),
                    [&key(n)[..4], &[n; 40][..]].concat()
                );
            }
        },
    );
    let whole = Suffix {
        certified: 1,
        end: 1,
        ..suffix
    };
    relaunch_sourced(
        &store,
        1,
        source(named, vec![whole]),
        |storage, volume, control| {
            load(volume, control);
            assert_eq!(volume.metadata_outcome(), MetadataOutcome::Open);
            assert_eq!(resident(storage), 2);
            assert_eq!(
                raised(volume),
                Some(vec![]),
                "a suffix already certified to its end raises nothing"
            );
        },
    );
    let damaged = Suffix {
        certified: 1,
        ..suffix
    };
    let mut torn = blocks[0].clone();
    torn[UNIT_LEN / 2] ^= 0xFF;
    plant_suffix(&store, &layout, 0, &[torn]);
    let before = store.borrow().clone();
    relaunch_sourced(
        &store,
        1,
        source(named, vec![damaged]),
        |storage, volume, control| {
            load(volume, control);
            assert_eq!(
                volume.metadata_outcome(),
                MetadataOutcome::Unloadable(LoadRefusal::StaleWrite),
                "a hole below the certified end is damage"
            );
            assert_eq!(resident(storage), 0);
            assert_eq!(writes(control), 0);
            assert_eq!(volume.recovery_report().warm.suffix_damage, 1);
            assert_eq!(store.borrow()[..], before[..]);
        },
    );
}

#[derive(Debug, PartialEq, Eq)]
struct Aliased {
    outcome: MetadataOutcome,
    tails: u32,
    damage: u32,
    installed: u64,
    resident: usize,
    served: Vec<u8>,
}

/// `aliased_open` holds the first read starting at `shared` for four ticks and injects `Fault::CorruptSuccess` into
/// that read. It returns the open and the most reads of `shared` at the device at once.
fn aliased_open(
    store: &Media,
    (named, layout): (NamedCheckpoint, Layout),
    ancestry: &[Suffix],
    (maintenance, shared): (u32, u64),
) -> (Aliased, usize) {
    use super::super::super::device::sim::Captured;
    let ancestry = ancestry.to_vec();
    let source = move |session: &crate::storage::Session| {
        WarmSource::new(
            &manifest(named, 0, &ancestry, session.generation().get()),
            layout,
            session,
            &fenced(&[]),
        )
    };
    relaunch_sourced(store, maintenance, source, |storage, volume, control| {
        let (mut first, mut confirmed, mut most) = (None, false, 0);
        for at in 0..128u32 {
            if !volume.readiness().initializing() {
                break;
            }
            if let Some((token, due)) = first
                && at == due
            {
                control.release(token);
            }
            super::tests::tick(volume, control);
            let reads = slot_submitted(control).into_iter();
            let reads: Vec<_> = reads.filter(|&(_, start)| start == shared).collect();
            if let (None, Some(&(token, _))) = (first, reads.first()) {
                control.hold(token);
                control.fault(token, Fault::CorruptSuccess);
                first = Some((token, at + 4));
            }
            if let (false, Some(&(token, _))) = (confirmed, reads.get(2)) {
                control.fault(token, Fault::CorruptSuccess);
                confirmed = true;
            }
            let events = control.capture().events;
            let ended = |token| {
                events.iter().any(|event| {
                    matches!(event, Captured::Delivered { token: ended, .. } if *ended == token)
                })
            };
            let held = reads.iter().filter(|&&(token, _)| !ended(token)).count();
            most = most.max(held);
        }
        assert!(
            first.is_some() && confirmed,
            "the open reads the shared range for each suffix and the first hole once more"
        );
        let report = volume.recovery_report().warm;
        let outcome = volume.metadata_outcome();
        let served = if outcome == MetadataOutcome::Open {
            live(storage, volume);
            let mut reader = storage.register().unwrap();
            let served = (1..=3).filter(|&n| match lookup(&mut reader, &key(n), 4) {
                Ok(_) => true,
                Err(LookupError::Missing) => false,
                Err(other) => panic!("key {n}: {other:?}"),
            });
            served.collect()
        } else {
            Vec::new()
        };
        let open = Aliased {
            outcome,
            tails: report.suffix_tails,
            damage: report.suffix_damage,
            installed: report.installed,
            resident: resident(storage),
            served,
        };
        (open, most)
    })
}

/// The delta region maps LSN `l` and `l + region` to one block, so two suffixes of an ancestry read one device range.
/// The four-buffer warm open serializes reads of the shared range, so the corrupt bytes of its first read land on the
/// LSN that read was issued for, and the open ends as a one-buffer open does.
#[test]
fn two_suffixes_reading_one_block_end_a_four_buffer_open_as_a_one_buffer_open_does() {
    let (store, entries, named, layout, session, _) = checkpointed(3);
    let region = super::super::super::recovery::delta::blocks(&layout);
    assert_eq!(
        block_start(&layout, 0),
        block_start(&layout, region),
        "premise"
    );
    let removed = entries.iter().find(|entry| entry.key == key(2));
    let removed = removed.expect("key 2 was captured");
    let earlier = Suffix {
        session,
        start: 0,
        certified: 0,
        end: 1,
    };
    let later = Suffix {
        session,
        start: region,
        certified: region + 1,
        end: region + 1,
    };
    let block = Block {
        shard: shard(),
        session: later.session,
        lsn: region,
    };
    let blocks = packed_as(block, &[remove(removed, Cause::Invalidate)]);
    plant_suffix(&store, &layout, region, &blocks);
    let shared = block_start(&layout, 0) as u64;
    let ancestry = [earlier, later];
    let (one, _) = aliased_open(&store, (named, layout), &ancestry, (1, shared));
    assert_eq!(
        one,
        Aliased {
            outcome: MetadataOutcome::Open,
            tails: 1,
            damage: 0,
            installed: 2,
            resident: 2,
            served: vec![1, 3],
        },
        "the corrupt read is the earlier suffix's uncertified block, and the later suffix's block removes key 2"
    );
    let (deep, most) = aliased_open(&store, (named, layout), &ancestry, (4, shared));
    assert_eq!(deep, one, "four buffers end as one buffer does");
    assert_eq!(
        most, 1,
        "one read of the shared range at the device at a time"
    );
}

/// A failed suffix read leaves the final entry set partial, so a load whose suffix inserts pass the entry cap ends
/// `Unreadable` with `warm.cause == None`. The first suffix block adds two entries to the slot's three, exceeding the
/// cap of four, so a suffix of that block alone ends `Entries` with `LoadCause::Limit`. When both suffix reads succeed,
/// the same load ends `Entries` with `LoadCause::Limit`, and a slot whose own entries pass the cap keeps `Entries` with
/// `LoadCause::Limit` beside the failed read.
#[test]
fn a_final_set_past_the_entry_cap_beside_a_failed_suffix_read_ends_unreadable() {
    use super::super::super::device::DeviceStatus;
    use super::super::super::device::sim::Fault;
    use super::super::super::recovery::LoadCause;
    use super::super::super::recovery::delta::Block;
    use super::super::super::recovery::delta_tests::packed_at;
    let (store, entries, named, layout, session, _) = checkpointed(3);
    let mut inserted = inserting(&entries);
    let (a, b, c) = (inserted(10), inserted(11), inserted(12));
    let block = |lsn| Block {
        shard: shard(),
        session,
        lsn,
    };
    let first = packed_at(block(0), [(0, &a), (1, &b)]);
    let second = packed_at(block(1), [(2, &c)]);
    assert_eq!((first.len(), second.len()), (1, 1), "one block each");
    plant_suffix(&store, &layout, 0, &[first[0].clone(), second[0].clone()]);
    let region = layout.units - super::super::super::recovery::delta::blocks(&layout);
    let missed = (region + 1) * IO_UNIT as u64;
    let whole = Suffix {
        session,
        start: 0,
        certified: 2,
        end: 2,
    };
    let loaded = |cap: u32, suffix: Suffix, fails: bool| {
        let capped = Layout {
            entries: cap,
            ..layout
        };
        let source = naming(named, capped, vec![suffix]);
        relaunch_sourced(&store, 1, source, |_, volume, control| {
            let mut faulted = false;
            for _ in 0..128 {
                if !volume.readiness().initializing() {
                    break;
                }
                let read = slot_submitted(control)
                    .into_iter()
                    .find(|(_, at)| *at == missed);
                if fails
                    && !faulted
                    && let Some((token, _)) = read
                {
                    control.fault(token, Fault::Status(DeviceStatus::Kernel(-5)));
                    faulted = true;
                }
                super::tests::tick(volume, control);
            }
            assert_eq!(
                faulted, fails,
                "cap {cap}: the second suffix block's read was faulted where the run fails it"
            );
            assert_eq!(
                device_reads(control).contains(&(missed, IO_UNIT as u32)),
                suffix.end == 2,
                "cap {cap}: the second suffix block has a read of its own where the suffix holds it"
            );
            let warm = volume.recovery_record().warm;
            assert_eq!(
                warm.slot_superseded, 0,
                "cap {cap}: every insert names a key and a slot of its own"
            );
            (volume.metadata_outcome(), warm.cause, warm.suffix_missed)
        })
    };
    let refused = |refusal| MetadataOutcome::Unloadable(refusal);
    let first_block = Suffix {
        certified: 1,
        end: 1,
        ..whole
    };
    assert_eq!(
        loaded(4, first_block, false),
        (refused(LoadRefusal::Entries), Some(LoadCause::Limit), 0),
        "three slot entries and the first block's two inserts pass a cap of four"
    );
    assert_eq!(
        loaded(4, whole, true),
        (refused(LoadRefusal::Unreadable), None, 1),
        "three slot entries and two suffix inserts pass a cap of four behind the failed read"
    );
    assert_eq!(
        loaded(4, whole, false),
        (refused(LoadRefusal::Entries), Some(LoadCause::Limit), 0),
        "the load read whole"
    );
    assert_eq!(
        loaded(2, whole, true),
        (refused(LoadRefusal::Entries), Some(LoadCause::Limit), 1),
        "three slot entries pass a cap of two beside the failed read"
    );
}

/// A record naming no checkpoint yields no source. A source whose layout spans more or fewer units than the metadata
/// prefix refuses `NamedSlot`, since its payload locators count from the end of the layout's units; recovery limits below one read window's charge, below one destination guard's bytes, or with fewer
/// jobs than the reader's windows and destinations refuse `RecoveryLimits`, each before any command; limits exactly at
/// each bound attach.
#[test]
fn attach_refuses_a_warm_source_the_prefix_or_the_recovery_limits_cannot_hold() {
    use super::super::super::checkpoint::WINDOWS;
    use super::super::AttachError;
    let (_, _, named, layout, _, _) = checkpointed(1);
    let session = crate::storage::ServingAuthority::fixture().session;
    assert!(
        WarmSource::new(&record(), layout, &session, &fenced(&[])).is_none(),
        "no checkpoint, no source"
    );
    let manifest = manifest(named, 0, &[], session.generation().get());
    let source = |layout| WarmSource::new(&manifest, layout, &session, &fenced(&[])).unwrap();
    let attach = |storage: &Storage<TestPlatform>, layout: Layout| {
        let buffers = arena_with(4, 9);
        let capacity = (storage.pool().descriptor().geometry.volume_units() * IO_UNIT as u64)
            .max(super::super::super::volume_fixture::MEDIA);
        let config = super::super::super::device::sim::SimConfig {
            capacity,
            ..config_for(7)
        };
        let (disk, _) = sim_attached(
            config,
            media(capacity),
            super::super::super::volume_fixture::facts_for(capacity, BUFFER),
        );
        let mut authority = crate::storage::ServingAuthority::fixture();
        authority.warm = Some(Box::new(source(layout)));
        Volume::attach(
            storage,
            &buffers,
            disk,
            ScriptedClock::trusted(),
            authority,
            DEPTH,
            TICK,
            &mut EngineBudget::new(1 << 30),
        )
        .map(|_| ())
        .map_err(|(error, _)| error)
    };
    let wide = Layout {
        units: 64,
        ..layout
    };
    assert_eq!(
        attach(&sourced(), wide),
        Err(AttachError::NamedSlot {
            units: 64,
            metadata_units: super::super::super::owner_fixture::PREFIX_UNITS
        })
    );
    let short = Layout { units: 8, ..layout };
    assert_eq!(
        attach(&sourced(), short),
        Err(AttachError::NamedSlot {
            units: 8,
            metadata_units: super::super::super::owner_fixture::PREFIX_UNITS
        }),
        "a layout shorter than the prefix refuses too"
    );
    let refused = |result| matches!(result, Err(AttachError::RecoveryLimits { .. }));
    let jobs = (WINDOWS + 1) as u32;
    let with = |edit: &dyn Fn(&mut super::super::helpers::RecoveryLimits)| {
        storage_with(|volume| {
            (volume.recovery.jobs, volume.recovery.adopt) = (jobs, jobs);
            edit(&mut volume.recovery);
        })
    };
    let window = super::super::helpers::Charge::decode(IO_UNIT);
    let at_bounds =
        with(&|limits| (limits.input_bytes, limits.output_bytes) = (window.input, window.output));
    assert_eq!(
        attach(&at_bounds, layout),
        Ok(()),
        "limits at one window and the jobs bound attach"
    );
    // Over 8192-byte maintenance buffers the read window spans two metadata blocks, so limits one byte short of the
    // window pass the one-block floor every attach checks and only the warm window check refuses them, with the
    // window's length as `unit`.
    let attach_wide = |storage: &Storage<TestPlatform>| {
        let buffers = arena_maintaining(2, 8192);
        let mut authority = crate::storage::ServingAuthority::fixture();
        authority.warm = Some(Box::new(source(layout)));
        let store = media(super::super::super::volume_fixture::MEDIA);
        super::super::super::volume_fixture::attach_under(storage, &buffers, &store, authority)
            .map(|_| ())
    };
    let wide = super::super::helpers::Charge::decode(8192);
    for (input, output) in [(wide.input - 1, wide.output), (wide.input, wide.output - 1)] {
        let short = with(&|limits| (limits.input_bytes, limits.output_bytes) = (input, output));
        assert_eq!(
            attach_wide(&short),
            Err(AttachError::RecoveryLimits { unit: 8192 }),
            "a window's input {input} or output {output} below its charge refuses at the warm check"
        );
    }
    let exact =
        with(&|limits| (limits.input_bytes, limits.output_bytes) = (wide.input, wide.output));
    assert_eq!(
        attach_wide(&exact),
        Ok(()),
        "limits at the wide window's charge attach"
    );
    let few_jobs = with(&|limits| (limits.jobs, limits.adopt) = (jobs - 1, jobs - 1));
    assert!(
        refused(attach(&few_jobs, layout)),
        "fewer jobs than the windows and the destination refuses"
    );
    // Slots enough that one destination's guard bitmaps outgrow a window, so the guard sets the input bound.
    let slots = 40 * 1024;
    let large = |input: usize| {
        let config = super::super::super::config::StorageConfig {
            lease_limit: 16,
            volume: super::super::super::volume::VolumeConfig {
                recovery: super::super::helpers::RecoveryLimits {
                    jobs,
                    adopt: jobs,
                    input_bytes: input,
                    output_bytes: window.output,
                    ..super::super::test_recovery()
                },
                ..super::super::test_volume_with(IO_UNIT * 64, 10_400, slots)
            },
            ..super::super::super::publish_tests::storage_config(slots)
        };
        let limits = [slots];
        let index = super::super::super::publish_tests::index_config(&limits, (1, 1), 1);
        let index = crate::index::IndexConfig {
            fills: &[2],
            ..index
        };
        let storage = super::super::super::publish_tests::storage_from(
            &config,
            &index,
            TestPlatform::heap(super::super::super::publish_tests::PAGE),
        );
        storage.platform.ticks(&[Some(1)]);
        storage
    };
    // The large storage's prefix is 10,400 units, so its source's layout spans them.
    let spanning = Layout {
        units: 10_400,
        ..layout
    };
    let probe = large(usize::MAX / 2);
    let guard = super::Planned::on(&probe, (IO_UNIT as u32, BUFFER), &source(spanning))
        .unwrap()
        .charges()
        .1;
    assert!(
        guard > window.input,
        "the guard {guard} outgrows the window"
    );
    let short = attach(&large(guard - 1), spanning);
    assert!(
        refused(short),
        "input bytes one short of the guard refuse: {short:?}"
    );
    assert_eq!(
        attach(&large(guard), spanning),
        Ok(()),
        "input bytes at the guard attach"
    );
}

/// The conversion's expiry contract is the shard's configured clock contract: the captured pairs the writer encoded
/// under it convert to live deadlines and every entry installs, and an attach whose clock names another scale refuses
/// `ClockScale` before any command, so no checkpoint of a shard is read under another scale.
#[test]
fn a_warm_load_converts_expiry_under_the_shards_configured_contract() {
    use super::super::super::portable::ClockScale;
    let (store, entries, named, layout, _, _) = checkpointed(2);
    relaunch_sourced(
        &store,
        1,
        |session| {
            WarmSource::new(
                &manifest(named, 0, &[], session.generation().get()),
                layout,
                session,
                &fenced(&[]),
            )
        },
        |storage, volume, control| {
            load(volume, control);
            assert_eq!(volume.metadata_outcome(), MetadataOutcome::Open);
            assert_eq!(resident(storage), entries.len());
            let warm = volume.recovery_report().warm;
            assert_eq!((warm.omitted, warm.expired), (0, 0), "every pair converts");
            live(storage, volume);
            let mut reader = storage.register().unwrap();
            let lease = lookup(&mut reader, &key(1), 4).expect("served");
            assert_eq!(
                read_back(volume, control, &lease).status,
                ReadStatus::Complete
            );
        },
    );
    let storage = storage_with(|volume| {
        volume.clock.scale = ClockScale::UtcStepped;
        let jobs = (super::super::super::checkpoint::WINDOWS + 1) as u32;
        (volume.recovery.jobs, volume.recovery.adopt) = (jobs, jobs);
    });
    let buffers = arena_with(4, 9);
    let mut authority = crate::storage::ServingAuthority::fixture();
    let session = &authority.session;
    let source = WarmSource::new(
        &manifest(named, 0, &[], session.generation().get()),
        layout,
        session,
        &fenced(&[]),
    )
    .unwrap();
    authority.warm = Some(Box::new(source));
    let refused =
        super::super::super::volume_fixture::attach_under(&storage, &buffers, &store, authority)
            .map(|_| ());
    assert!(
        matches!(refused, Err(super::super::AttachError::ClockScale { .. })),
        "{refused:?}"
    );
}

/// Each staged slot read holds one window's charge and each destination job the decode's guard bytes on the helpers,
/// so the live charge observed across the read's ticks reaches a window and, beside it, exactly the guard; a source
/// whose named checkpoint spans more units than the layout's slot refuses at the stage `Unloadable(Limits)` with the
/// readiness withheld, no device command and the media unchanged.
#[test]
fn every_slot_read_holds_a_window_charge_and_every_destination_job_a_guard_charge() {
    let (store, _, named, layout, _, _) = checkpointed(3);
    let source = WarmSource::new(
        &manifest(named, 0, &[], 1),
        layout,
        &crate::storage::ServingAuthority::fixture().session,
        &fenced(&[]),
    )
    .unwrap();
    let guard = super::Planned::on(&sourced(), (IO_UNIT as u32, BUFFER), &source)
        .unwrap()
        .charges()
        .1;
    assert!(guard > 0 && guard < IO_UNIT);
    relaunch_sourced(
        &store,
        1,
        |session| {
            WarmSource::new(
                &manifest(named, 0, &[], session.generation().get()),
                layout,
                session,
                &fenced(&[]),
            )
        },
        |_, volume, control| {
            let mut out = Vec::with_capacity(16);
            let mut seen = Vec::new();
            for _ in 0..128 {
                if !volume.readiness().initializing() {
                    break;
                }
                control.tick(64);
                let _ = volume.poll_storage(0, &mut out);
                if let Some(helpers) = volume.metadata.helpers.as_mut() {
                    seen.push(helpers.held().1.input);
                    if let Some((ran, released)) = helpers.parked() {
                        released.extend(ran.drain(..));
                    }
                }
            }
            assert_eq!(volume.metadata_outcome(), MetadataOutcome::Open);
            assert!(
                seen.iter().any(|&input| input >= IO_UNIT),
                "a staged read holds a window: {seen:?}"
            );
            assert!(
                seen.iter()
                    .all(|&input| [0, guard].contains(&(input % IO_UNIT))),
                "every live charge is whole windows and at most one destination guard: {seen:?}"
            );
            assert!(
                seen.iter().any(|&input| input % IO_UNIT == guard),
                "a destination job holds the guard bytes {guard}: {seen:?}"
            );
        },
    );
    let before = store.borrow().clone();
    let oversized = NamedCheckpoint {
        units: layout.slot_units + 1,
        ..named
    };
    relaunch_sourced(
        &store,
        1,
        |session| {
            WarmSource::new(
                &manifest(oversized, 0, &[], session.generation().get()),
                layout,
                session,
                &fenced(&[]),
            )
        },
        |storage, volume, control| {
            load(volume, control);
            assert_eq!(
                volume.metadata_outcome(),
                MetadataOutcome::Unloadable(LoadRefusal::Limits)
            );
            assert_eq!(volume.readiness(), State::Withheld);
            assert_eq!(prefix_reads(control).len(), 0);
            assert!(
                !volume.warm_decided(),
                "a refusal before the stage records no account"
            );
            assert_eq!(writes(control), 0);
            assert_eq!(resident(storage), 0);
            assert_eq!(store.borrow()[..], before[..]);
        },
    );
}

#[test]
fn a_covered_key_in_the_sources_coverage_is_omitted_and_an_invalidation_after_the_commit_removes_a_restored_key()
 {
    let (store, entries, named, layout, _, writer) = checkpointed(3);
    let units_of = |n: u8| {
        let entry = entries.iter().find(|entry| entry.key == key(n)).unwrap();
        u64::from(super::ExtentLocator::from_bits(entry.extents[0]).len_units())
    };
    relaunch_sourced(
        &store,
        1,
        |session| {
            WarmSource::new(
                &manifest(named, 0, &[], session.generation().get()),
                layout,
                session,
                &fenced(&[key(2)]),
            )
        },
        |storage, volume, control| {
            load(volume, control);
            assert_eq!(volume.metadata_outcome(), MetadataOutcome::Open);
            assert_eq!(volume.recovery_report().warm.omitted, 1);
            assert_eq!(resident(storage), 2);
            assert_eq!(
                (units(storage).0, first_publish(storage, volume)),
                (writer.0, units_of(2)),
                "the covered entry keeps its units until the first Publish returns them"
            );
            let mut budget = super::super::super::budget::WorkBudget::new(1 << 20);
            // The warm load requires the tenure's suffix, so the invalidation is recorded once the log opens.
            super::suffix_sim_tests::record_changes(
                storage,
                volume.authority.session().get(),
                &layout,
            );
            storage
                .invalidate(&key(3), 4, &mut budget)
                .expect("the restored binding is published");
            live(storage, volume);
            let mut reader = storage.register().unwrap();
            for n in [2, 3] {
                assert!(
                    matches!(lookup(&mut reader, &key(n), 4), Err(LookupError::Missing)),
                    "key {n} misses"
                );
            }
            assert_eq!(
                served(storage, volume, control, 1),
                [&key(1)[..4], &[1; 40][..]].concat()
            );
        },
    );
}

#[test]
fn an_attach_carrying_a_warm_source_restores_from_the_attach_to_the_commit() {
    let (store, _, named, layout, _, _) = checkpointed(3);
    relaunch_sourced(
        &store,
        1,
        |session| {
            WarmSource::new(
                &manifest(named, 0, &[], session.generation().get()),
                layout,
                session,
                &fenced(&[]),
            )
        },
        |_, volume, control| {
            let mut seen = [false; 3];
            for _ in 0..128 {
                if !volume.readiness().initializing() {
                    break;
                }
                let metadata = &volume.metadata;
                let phase = [
                    metadata.warm_source.is_some(),
                    metadata.reading.is_some(),
                    metadata.warm.is_some(),
                ];
                assert!(
                    volume.warms(),
                    "source pending, slot read, load staged: {phase:?}"
                );
                for (seen, at) in seen.iter_mut().zip(phase) {
                    *seen |= at;
                }
                super::tests::tick(volume, control);
            }
            assert_eq!(volume.readiness(), State::Loaded);
            assert_eq!(seen, [true; 3], "the run passed through every phase");
        },
    );
    relaunch_sourced(
        &store,
        1,
        |_| None,
        |_, volume, control| {
            assert!(!volume.warms());
            super::tests::tick(volume, control);
            assert!(!volume.warms(), "a cold attach restores nothing");
        },
    );
}

/// Attach charges a warm source's envelope, the reader's estimate plus the warm estimate of the layout's entries, to
/// the caller's engine budget beside its own arrays, and the volume's share of the budget is that envelope: a budget
/// one byte short of the total refuses `Envelope` before any command, and the attempt charges its actual estimates
/// within the share.
#[test]
fn attach_charges_the_warm_envelope_to_the_engine_budget() {
    use super::super::super::checkpoint::READ_DEPTH;
    use super::super::super::device::PoolKind;
    let (store, entries, named, layout, _, _) = checkpointed(3);
    // Each row's maintenance pool and the buffers of it another holder has taken ahead of the attach.
    let rows = [
        (1u32, 0u32),
        (4, 0),
        (12, 0),
        (16, 0),
        (20, 0),
        (20, 12),
        (24, 4),
    ];
    assert!(
        rows.iter()
            .any(|&(pool, taken)| taken > 0 && pool - taken < READ_DEPTH as u32)
            && rows
                .iter()
                .any(|&(pool, taken)| taken > 0 && pool - taken > READ_DEPTH as u32),
        "premise: a row with taken buffers leaves fewer free than the depth, and one leaves more"
    );
    for (pool, taken) in rows {
        let storage = sourced();
        let buffers = arena_maintaining(pool, 4096);
        let held: Vec<_> = (0..taken)
            .map(|_| buffers.acquire(PoolKind::Maintenance).expect("premise"))
            .collect();
        let maintenance = pool - taken;
        assert_eq!(
            buffers.report(PoolKind::Maintenance).free,
            maintenance,
            "premise: {maintenance} of {pool} buffers are free"
        );
        let source = |session: &crate::storage::Session| {
            WarmSource::new(
                &manifest(named, 0, &[], session.generation().get()),
                layout,
                session,
                &fenced(&[]),
            )
        };
        let authority = |warm: bool| {
            let mut authority = crate::storage::ServingAuthority::fixture();
            authority.warm = warm
                .then(|| source(&authority.session).map(Box::new))
                .flatten();
            authority
        };
        let charge = |warm: bool| {
            let (disk, _) = sim_attached(config_for(7), Rc::clone(&store), facts(BUFFER));
            let clock = ScriptedClock::trusted();
            Volume::attach_charge(
                &storage,
                &buffers,
                &disk,
                &*clock,
                &authority(warm),
                DEPTH,
                TICK,
            )
            .unwrap()
        };
        let planned = super::Planned::on(
            &storage,
            (IO_UNIT as u32, BUFFER),
            &source(&authority(false).session).unwrap(),
        )
        .unwrap();
        let envelope = planned.envelope;
        let reader = super::super::super::checkpoint::SlotReader::estimate(
            &layout,
            (named, 0, &[]),
            (&planned.limits, planned.destinations),
            (planned.read_len, planned.windows),
        )
        .unwrap();
        let recovery = storage.recovery;
        assert_eq!(
            (
                recovery.input_bytes,
                recovery.output_bytes,
                planned.read_len
            ),
            (16_384, 393_216, 4096),
            "premise: the limits hold four window charges of 4,096 input and 98,304 output bytes"
        );
        let command = size_of::<Option<super::super::metadata::Command<'static>>>();
        let cells = (pool as usize).min(READ_DEPTH) - 1;
        let expected = charge(true);
        let beyond = expected - charge(false) - cells * command;
        assert!(
            beyond >= envelope - reader,
            "every part of the envelope beside the reader's is charged whole: {beyond} of {envelope}, reader {reader}"
        );
        let once = envelope - beyond;
        assert!(
            (4 * 4096..=4 * (4096 + 98_304)).contains(&once),
            "the four windows are charged once: {once} bytes of the envelope stand in the limits' sum, at least the \
             windows' buffers and at most their charges, over {maintenance} free buffers of {pool}"
        );
        drop(held);
        assert_eq!(buffers.report(PoolKind::Maintenance).free, pool);
        assert_eq!(
            charge(true),
            expected,
            "the charge over {pool} buffers is one with {taken} of them taken and with none"
        );
        let spare = sourced();
        let attach = |storage, limit: usize| {
            let (disk, control) = sim_attached(config_for(7), Rc::clone(&store), facts(BUFFER));
            let mut budget = EngineBudget::new(limit);
            let attached = Volume::attach(
                storage,
                &buffers,
                disk,
                ScriptedClock::trusted(),
                authority(true),
                DEPTH,
                TICK,
                &mut budget,
            );
            (attached.map_err(|(error, _)| error), budget, control)
        };
        let cold = charge(false);
        let (refused, budget, _) = attach(&spare, cold - 1);
        assert!(
            matches!(refused, Err(super::super::AttachError::Envelope(_))),
            "a budget one byte short of the cold plan refuses"
        );
        assert_eq!(budget.used(), 0, "a refused attach charges nothing");
        let (held, budget, control) = attach(&spare, expected - 1);
        let mut volume =
            held.expect("a budget one byte short of the warm plan holds the cold plan");
        let survey = super::super::metadata::survey_reads(
            spare.read_commands,
            spare.metadata_commands,
            pool,
        );
        let reads = super::super::metadata::cells(spare.metadata_commands, survey, None);
        assert_eq!(
            (
                budget.used(),
                volume.budget.limit(),
                volume.metadata.commands.len()
            ),
            (cold, 0, reads),
            "the cold plan's charge and cells"
        );
        load(&mut volume, &control);
        let refusal = MetadataOutcome::Unloadable(LoadRefusal::Memory);
        let warm = volume.recovery_report().warm;
        assert_eq!(
            (volume.metadata_outcome(), warm.cause, warm.cold_root),
            (refusal, Some(LoadCause::Limit), true)
        );
        let past = super::tests::past_the_root_gate(&volume, &control);
        assert_eq!(
            (past, resident(&spare)),
            (0, 0),
            "no read past the root probes"
        );
        drop(volume);
        let (attached, budget, control) = attach(&storage, expected);
        let mut volume = attached.expect("the exact budget attaches");
        assert_eq!(
            volume.metadata.commands.len(),
            (super::super::metadata::READS + 1 + cells).max(super::super::metadata::UNITS[1] + 1),
            "command cells over a pool of {pool} buffers"
        );
        assert_eq!(budget.used(), expected);
        assert_eq!(charge(true), expected, "the estimate after attach");
        assert_eq!(
            volume.budget.limit(),
            envelope,
            "the volume's share is the envelope"
        );
        let parking = Parking::on();
        load(&mut volume, &control);
        drop(parking);
        assert_eq!(volume.metadata_outcome(), MetadataOutcome::Open);
        assert_eq!(resident(&storage), entries.len());
        assert!(volume.budget.used() <= envelope);
    }
}

#[test]
fn the_warm_envelope_is_the_same_with_no_key_covered_and_with_every_key_of_the_checkpoint() {
    let (_, entries, named, layout, _, _) = checkpointed(3);
    let storage = sourced();
    let session = crate::storage::ServingAuthority::fixture().session;
    let record = manifest(named, 0, &[], session.generation().get());
    let keys: Vec<[u8; 32]> = entries.iter().map(|entry| entry.key).collect();
    let planned = |covered: &[[u8; 32]]| {
        let source = WarmSource::new(&record, layout, &session, &fenced(covered)).unwrap();
        let planned = super::Planned::on(&storage, (IO_UNIT as u32, BUFFER), &source).unwrap();
        (planned.envelope, source.coverage.heap_bytes())
    };
    let ((cold, bare), (held, tables)) = (planned(&[]), planned(&keys));
    assert!(
        tables > bare,
        "premise: held intervals grow the coverage's tables"
    );
    assert_eq!(
        held, cold,
        "the envelope holds no byte of the coverage's tables"
    );
}

#[test]
fn an_attach_over_the_cold_plan_retains_the_source_with_an_empty_coverage() {
    let (store, entries, named, layout, _, _) = checkpointed(3);
    let buffers = arena_maintaining(4, 4096);
    let keys: Vec<[u8; 32]> = entries.iter().map(|entry| entry.key).collect();
    let covered = fenced(&keys);
    let (tables, bare) = (covered.heap_bytes(), fenced(&[]).heap_bytes());
    assert!(
        tables > bare,
        "premise: held intervals grow the copy's tables"
    );
    let authority = || {
        let mut authority = crate::storage::ServingAuthority::fixture();
        let record = manifest(named, 0, &[], authority.session.generation().get());
        authority.warm =
            WarmSource::new(&record, layout, &authority.session, &covered).map(Box::new);
        authority
    };
    let attach = |short: usize| {
        let storage = sourced();
        let (disk, _) = sim_attached(config_for(7), Rc::clone(&store), facts(BUFFER));
        let clock = ScriptedClock::trusted();
        let warm = Volume::attach_charge(
            &storage,
            &buffers,
            &disk,
            &*clock,
            &authority(),
            DEPTH,
            TICK,
        )
        .unwrap();
        let mut budget = EngineBudget::new(warm - short);
        let attached = Volume::attach(
            &storage,
            &buffers,
            disk,
            clock,
            authority(),
            DEPTH,
            TICK,
            &mut budget,
        );
        let volume = attached.map_err(|(error, _)| error).expect("a plan fits");
        let held = volume.metadata.warm_source.as_ref().expect("a source");
        let intervals = keys
            .iter()
            .map(|key| held.0.coverage.intervals_of(key).len());
        (
            volume.budget.limit() > 0,
            held.0.coverage.heap_bytes(),
            intervals.sum::<usize>(),
        )
    };
    assert_eq!(attach(0), (true, tables, keys.len()), "the warm plan");
    assert_eq!(attach(1), (false, bare, 0), "the cold plan");
}

#[test]
fn a_warm_load_drops_its_clones_of_the_coverage_once_every_conversion_landed() {
    let (store, entries, named, layout, _, _) = checkpointed(3);
    let covered = entries[1].key;
    let fenced = fenced(&[covered]);
    relaunch_sourced(
        &store,
        1,
        |session| {
            WarmSource::new(
                &manifest(named, 0, &[], session.generation().get()),
                layout,
                session,
                &fenced,
            )
        },
        |storage, volume, control| {
            super::tests::reach(volume, control, super::Stage::Convert);
            let warm = volume.metadata.warm.as_ref().unwrap();
            assert!(
                std::sync::Arc::ptr_eq(warm.coverage.as_ref().unwrap(), &fenced),
                "the attempt reads the fencing's own table"
            );
            load(volume, control);
            assert_eq!(volume.metadata_outcome(), MetadataOutcome::Open);
            assert_eq!(
                resident(storage),
                entries.len() - 1,
                "the conversions judged the covered entry by the coverage"
            );
            assert_eq!(
                std::sync::Arc::strong_count(&fenced),
                1,
                "the open volume keeps no clone of the coverage"
            );
            assert!(volume.budget.used() <= volume.budget.limit());
        },
    );
}

#[test]
fn the_plan_and_the_reader_count_the_same_bytes_for_a_suffix() {
    let (_, _, named, layout, writer, _) = checkpointed(3);
    let storage = sourced();
    let session = crate::storage::ServingAuthority::fixture().session;
    let suffix = Suffix {
        session: writer,
        start: 0,
        certified: 0,
        end: 3,
    };
    let index = storage.index().unwrap();
    let counted = |ancestry: &[Suffix]| {
        let record = manifest(named, 0, ancestry, session.generation().get());
        let source = WarmSource::new(&record, layout, &session, &fenced(&[])).unwrap();
        let planned = super::Planned::on(&storage, (IO_UNIT as u32, BUFFER), &source).unwrap();
        let reader = super::super::super::checkpoint::SlotReader::with_read_len(
            (Crc32c::detect(), crate::storage::device::BlockWrite::Atomic),
            &layout,
            shard(),
            (named, 0, ancestry),
            session.get(),
            (planned.limits, &EngineBudget::unlimited()),
            (index.hasher.clone(), planned.destinations),
            (planned.read_len, planned.windows),
        )
        .unwrap();
        (planned.envelope, reader.bytes())
    };
    let ((bare, slot), (suffixed, replayed)) = (counted(&[]), counted(&[suffix]));
    assert!(
        replayed > slot,
        "the suffix's blocks grow the reader's bytes"
    );
    assert_eq!(
        suffixed - bare,
        replayed - slot,
        "the plan charges the suffix what the reader counts for it"
    );
}

/// A slot that starts inside a read window touches one window more than its length in windows, a suffix adds one
/// live chunk per destination, and an entry stitched across a boundary between two windows adds one chunk, so the
/// attach envelope holds a load of the layout's entries in one chunk per window the reader actually reads, plus one,
/// per destination, and one per boundary between those windows.
#[test]
fn the_warm_envelope_holds_a_chunk_for_every_window_the_slot_touches_and_the_suffix() {
    let (_, _, named, layout, _, _) = checkpointed(3);
    let storage = sourced();
    let session = crate::storage::ServingAuthority::fixture().session;
    let record = manifest(named, 0, &[], session.generation().get());
    let source = WarmSource::new(&record, layout, &session, &fenced(&[])).unwrap();
    let read_len = 2 * IO_UNIT as u64;
    let planned = super::Planned::on(&storage, (read_len as u32, BUFFER), &source).unwrap();
    assert_eq!(planned.read_len, read_len);
    let index = storage.index().unwrap();
    let mut reader = super::super::super::checkpoint::SlotReader::with_read_len(
        (Crc32c::detect(), crate::storage::device::BlockWrite::Atomic),
        &layout,
        shard(),
        (named, 0, &[]),
        session.get(),
        (planned.limits, &EngineBudget::unlimited()),
        (index.hasher.clone(), planned.destinations),
        (read_len, planned.windows),
    )
    .unwrap();
    let mut reads = 0;
    while reader.next_read().is_some() {
        reads += 1;
    }
    let slot_bytes = u64::from(named.units) * IO_UNIT as u64;
    assert_eq!(
        reads,
        slot_bytes.div_ceil(read_len) as usize + 1,
        "the slot starts inside a window"
    );
    let destinations = planned.destinations;
    let lanes = storage.recovery.helpers.max(1) as usize;
    let payload_units = storage.pool().descriptor().geometry.payload_units();
    let slots = storage.pool().descriptor().slot_count;
    let load = (
        (layout.entries as usize).min(slots),
        (reads + 1) * destinations + (reads - 1),
        destinations,
    );
    let groups = super::groups_of(&index.geometry).1;
    let warm = super::warm_estimate(
        load,
        payload_units,
        (lanes, groups, index.geometry.inventory().geometry_bytes),
        0,
    )
    .unwrap();
    assert!(
        planned.envelope >= reader.bytes() + warm,
        "envelope {} below the reader's {} and the warm {warm}",
        planned.envelope,
        reader.bytes()
    );
}

/// `split_compact` returns the decoded load, the read plan, and the reader's estimate. Each data unit before the last
/// holds 48 rows, so a one-unit read splits each 48-row unit. Entries cycle through the four destinations.
fn split_compact(
    storage: &Storage<TestPlatform>,
    template: &CaptureEntry,
) -> (Vec<u8>, NamedCheckpoint, Layout, super::Planned, usize) {
    use super::super::super::checkpoint::tests::{Inline, layout as slot_layout, prefix};
    use super::super::super::recovery::checkpoint::HELD;
    use super::super::super::recovery::compact_unit_tests::compact_slot;
    let index = storage.index().unwrap();
    let destinations = index.geometry.enabled().len();
    assert_eq!(destinations, 4);
    let write = crate::storage::device::BlockWrite::Atomic;
    let mut keys: [Vec<[u8; 32]>; 4] = Default::default();
    for n in 0u64.. {
        if keys.iter().all(|keys| keys.len() >= 62) {
            break;
        }
        let mut key = [0x3c; 32];
        key[..8].copy_from_slice(&n.to_le_bytes());
        let mut words = [0; crate::index::LANES];
        (index.hasher).fingerprints(std::slice::from_ref(&key), &mut words);
        keys[crate::index::reduce(words[0], destinations)].push(key);
    }
    let entries: Vec<CaptureEntry> = (0..246)
        .map(|at: usize| CaptureEntry {
            key: keys[at % 4][at / 4],
            allocation: (at as u64) << 32 | 1,
            extents: vec![
                crate::storage::extent::ExtentLocator::new(20 + at as u64, 1)
                    .unwrap()
                    .bits(),
            ],
            ..template.clone()
        })
        .collect();
    let layout = slot_layout(7);
    assert_eq!(layout.entries, 246);
    let session = template.session;
    let checkpoint = Checkpoint {
        shard: shard(),
        session,
        capture: 9,
    };
    let mut plan = vec![(0, 48); 5];
    plan.push((0, 6));
    let units = compact_slot(write, checkpoint, &entries, &plan);
    let named = NamedCheckpoint {
        slot: 2,
        session,
        capture: 9,
        units: units.len() as u32,
    };
    let bytes = prefix(&layout, named.slot, &units);
    let authority = crate::storage::ServingAuthority::fixture().session;
    let record = manifest(named, 0, &[], authority.generation().get());
    let source = WarmSource::new(&record, layout, &authority, &fenced(&[])).unwrap();
    let planned = super::Planned::on(storage, (IO_UNIT as u32, BUFFER), &source).unwrap();
    assert_eq!(planned.read_len, IO_UNIT as u64);
    let mut slot = super::super::super::checkpoint::SlotReader::with_read_len(
        (Crc32c::detect(), write),
        &layout,
        shard(),
        (named, 0, &[]),
        authority.get(),
        (planned.limits, &EngineBudget::unlimited()),
        (index.hasher.clone(), planned.destinations),
        (planned.read_len, planned.windows),
    )
    .unwrap();
    HELD.set(Some(Vec::new()));
    while !slot.done() {
        let range = slot.next_read().unwrap();
        let start = range.start() as usize;
        slot.complete(range, &bytes[start..start + range.byte_len() as usize]);
    }
    let estimate = slot.bytes();
    let lanes = storage.recovery.helpers.max(1) as usize;
    let payload_units = storage.pool().descriptor().geometry.payload_units();
    let windows = 13;
    let chunks = (windows + 1) * destinations + (windows - 1);
    let groups = super::groups_of(&index.geometry).1;
    let shared = index.geometry.inventory().geometry_bytes;
    let warm = super::warm_estimate(
        (246, chunks, destinations),
        payload_units,
        (lanes, groups, shared),
        0,
    );
    assert_eq!(
        Some(planned.envelope),
        warm.map(|warm| estimate + warm),
        "the plan counts 13 windows over 4 destinations: the 8 its reads touch and the 5 that split"
    );
    let wide = slot_layout(1000);
    let at = |units: u32| {
        let named = NamedCheckpoint { units, ..named };
        let record = manifest(named, 0, &[], authority.generation().get());
        let source = WarmSource::new(&record, wide, &authority, &fenced(&[])).unwrap();
        let planned = super::Planned::on(storage, (IO_UNIT as u32, BUFFER), &source).unwrap();
        let opened = super::super::super::checkpoint::SlotReader::with_read_len(
            (Crc32c::detect(), write),
            &wide,
            shard(),
            (named, 0, &[]),
            authority.get(),
            (planned.limits, &EngineBudget::unlimited()),
            (index.hasher.clone(), planned.destinations),
            (planned.read_len, super::super::super::checkpoint::WINDOWS),
        );
        opened.unwrap().bytes() as i128
    };
    let step = |units: u32| at(units + 1) - at(units);
    assert_eq!(
        (step(7) - step(12), step(10) - step(12), step(2) - step(12)),
        (1600, -8 * 1600, 1600),
        "the reader's estimate counts 384 bytes a destination and one 64-byte `Arc` block for each read `split_reads` counts"
    );
    let load = slot.load();
    let held = HELD.take().unwrap();
    let splits = held.iter().filter(|&&(_, skip, _)| skip > 0).count();
    assert_eq!(
        splits, 5,
        "every read of a data unit before the last splits: {held:?}"
    );
    assert_eq!((load.verdict, load.slot_found), (Ok(()), 246));
    let touched = units.len() + 1;
    let chunks: usize = load.shards.iter().map(Vec::len).sum();
    assert!(
        chunks > (touched + 1) * destinations + touched - 1,
        "the load's {chunks} chunks pass one window a read"
    );
    let split = super::super::super::recovery::checkpoint::split_reads(
        named.units,
        layout.slot_units,
        touched,
    );
    let windows = touched + split;
    assert!(
        chunks < (windows + 1) * destinations + windows,
        "the load's {chunks} chunks stay within the plan's"
    );
    (bytes, named, layout, planned, estimate)
}

#[test]
fn a_compact_slot_whose_reads_split_stages_within_the_planned_envelope_and_installs_every_entry() {
    use super::super::super::checkpoint::tests::layout as slot_layout;
    let four_shards = || {
        use super::super::super::publish_tests::{
            PAGE, index_config, storage_config, storage_from,
        };
        let index = crate::index::IndexConfig {
            fills: &[2; 4],
            ..index_config(&[124; 4], (1, 1), 1)
        };
        let mut config = storage_config(300);
        super::super::super::owner_fixture::grow_prefix(&mut config.volume, slot_layout(7).units);
        let jobs = (super::super::super::checkpoint::WINDOWS + 5) as u32;
        (config.volume.recovery.jobs, config.volume.recovery.adopt) = (jobs, jobs);
        let storage = storage_from(&config, &index, TestPlatform::heap(PAGE));
        storage.platform.ticks(&[Some(1)]);
        storage
    };
    let (store, entries, _) = super::tests::written_in(four_shards, 1);
    let storage = four_shards();
    let (bytes, named, layout, planned, estimate) = split_compact(&storage, &entries[0]);
    let first = crate::failover::records::FIRST_SLOT_UNIT as usize
        + named.slot as usize * layout.slot_units as usize;
    let slot = first * IO_UNIT..(first + named.units as usize) * IO_UNIT;
    store.borrow_mut()[slot.clone()].copy_from_slice(&bytes[slot]);
    let source = |session: &crate::storage::Session| {
        let record = manifest(named, 0, &[], session.generation().get());
        WarmSource::new(&record, layout, session, &fenced(&[]))
    };
    relaunched(
        storage,
        (&store, 1, true),
        source,
        |storage, volume, control| {
            for _ in 0..8 {
                if volume.metadata.reading.is_some() {
                    break;
                }
                super::tests::tick(volume, control);
            }
            assert!(volume.metadata.reading.is_some(), "the warm read began");
            assert_eq!(
                (volume.budget.limit(), volume.budget.used()),
                (planned.envelope, estimate),
                "the warm bootstrap charges the reader's estimate to a budget of the planned envelope"
            );
            load(volume, control);
            assert_eq!(volume.metadata_outcome(), MetadataOutcome::Open);
            assert_eq!(volume.readiness(), State::Loaded);
            assert_eq!(resident(storage), 246);
        },
    );
}

/// Each predecessor suffix certifies to the lowest hole inside its own LSN range, or to its recorded end when none
/// lies there, and a suffix already certified to that end raises nothing: a tail hole in the earlier suffix leaves the
/// later certified to its end, a hole in the later leaves the earlier at its end, and a cut above a suffix's start
/// reads it from the cut.
#[test]
fn each_suffix_certifies_to_its_own_first_hole_or_its_end() {
    use super::super::super::recovery::delta::BlockHole;
    use super::super::super::recovery::delta_replay::{Hole, SuffixReport};
    let (first, second) = (
        crate::net::ownership::session_of(7, 2),
        crate::net::ownership::session_of(7, 4),
    );
    let ancestry = Ancestry::new(&[
        Suffix {
            session: first,
            start: 0,
            certified: 1,
            end: 4,
        },
        Suffix {
            session: second,
            start: 4,
            certified: 4,
            end: 8,
        },
    ])
    .unwrap();
    let layout = layout(2);
    let tail = |lsn| SuffixReport {
        tails: vec![Hole {
            lsn,
            cause: BlockHole::Chunk,
        }],
        ..SuffixReport::default()
    };
    let cases = [
        (SuffixReport::default(), 0, vec![(first, 4), (second, 8)]),
        (tail(2), 0, vec![(first, 2), (second, 8)]),
        (tail(6), 0, vec![(first, 4), (second, 6)]),
        (tail(1), 0, vec![(second, 8)]),
        (
            SuffixReport {
                unread: vec![5],
                ..SuffixReport::default()
            },
            0,
            vec![(first, 4), (second, 5)],
        ),
        (tail(2), 3, vec![(first, 4), (second, 8)]),
    ];
    for (report, cut, raised) in cases {
        assert_eq!(
            super::certified(&ancestry, cut, &layout, &report),
            raised,
            "{report:?} from cut {cut}"
        );
    }
}

/// A slot read still at the device when the attempt ends lands on a cancelled pool: its late terminal copies no byte
/// into the abandoned reader, and the ended attempt writes nothing.
#[test]
fn a_slot_read_landing_after_the_attempt_ended_copies_nothing() {
    use super::super::super::checkpoint::COPIES;
    let (store, _, named, layout, _, _) = checkpointed(3);
    for maintenance in [1, 4] {
        let depth = (maintenance as usize).min(named.units as usize);
        relaunch_sourced(
            &store,
            maintenance,
            |session| {
                WarmSource::new(
                    &manifest(named, 0, &[], session.generation().get()),
                    layout,
                    session,
                    &fenced(&[]),
                )
            },
            |_, volume, control| {
                // A tick runs the device before the volume's poll, so the poll that first submits a slot read leaves it
                // at the device.
                for _ in 0..16 {
                    super::tests::tick(volume, control);
                    if !slot_submitted(control).is_empty() {
                        break;
                    }
                }
                assert_eq!(
                    (
                        control.delivered(Operation::Read),
                        slot_submitted(control).len()
                    ),
                    (2, depth),
                    "the root gate's two probes landed and the slot reads are in flight"
                );
                volume.end(MetadataOutcome::MetadataFailed);
                let copies = COPIES.with(std::cell::Cell::get);
                for _ in 0..16 {
                    super::tests::tick(volume, control);
                }
                assert_eq!(
                    control.delivered(Operation::Read),
                    2 + depth,
                    "the slot reads landed"
                );
                assert_eq!(
                    COPIES.with(std::cell::Cell::get),
                    copies,
                    "the late terminal copies nothing"
                );
                assert_eq!(volume.metadata_outcome(), MetadataOutcome::MetadataFailed);
                assert_eq!(writes(control), 0);
            },
        );
    }
}

/// A warm load through the production attach whose slot reads exceed a recovery I/O share of two units per ten
/// ticks, whose bucket holds one unit of bulk room beside the suffix reserve, with two maintenance buffers that would
/// carry two reads at once: each slot read reaches the device no sooner than five ticks, one unit's drain, after the
/// read before it, and a run whose device completes nothing for 35 ticks issues every read its buffers carry, since
/// the bucket drains with the clock whatever completed. Each slot unit is read once, and the load serves every
/// captured entry at `Live` with the writer's units. With the share ignored the spacing fails.
#[test]
fn a_warm_load_above_the_recovery_io_share_defers_its_slot_reads_and_installs_every_entry() {
    use super::super::super::recovery::io_share::IGNORE;
    const INTERVAL: u64 = 10;
    // The ticks one unit takes to drain from a bucket whose part is two units per interval.
    const DRAIN: u64 = INTERVAL / 2;
    let (store, entries, named, layout, _, writer) = checkpointed(3);
    assert!(named.units >= 2, "the slot spans more than one read");
    let run = |stall: u64| -> Result<(), String> {
        let storage = storage_with(|volume| {
            volume.metadata_commands = 2;
            volume.recovery.jobs = (super::super::super::checkpoint::WINDOWS + 1) as u32;
            volume.recovery.adopt = volume.recovery.jobs;
            volume.recovery.io = super::super::super::recovery::HostShare {
                bytes: 4 * IO_UNIT as u64,
                interval: INTERVAL,
                owners: 2,
            };
        });
        let source = |session: &crate::storage::Session| {
            WarmSource::new(
                &manifest(named, 0, &[], session.generation().get()),
                layout,
                session,
                &fenced(&[]),
            )
        };
        relaunch_sourced_on(storage, &store, 2, source, |storage, volume, control| {
            let (mut last, mut seen) = (None::<u64>, 0usize);
            for now in 1..=2_000u64 {
                if !volume.readiness().initializing() {
                    break;
                }
                if now > stall {
                    control.tick(64);
                }
                let _ = volume.poll_storage(now, &mut Vec::with_capacity(16));
                if let Some((ran, released)) = volume
                    .metadata
                    .helpers
                    .as_mut()
                    .and_then(|helpers| helpers.parked())
                {
                    released.extend(ran.drain(..));
                }
                for _ in seen..prefix_reads(control).len() {
                    if let Some(last) = last.filter(|last| now - last < DRAIN) {
                        return Err(format!(
                            "tick {now}: a slot read {} ticks after the read before it",
                            now - last
                        ));
                    }
                    last = Some(now);
                }
                seen = prefix_reads(control).len();
                // The bucket drains with the clock whether or not a read completed.
                if stall > 0 && now == stall && seen != named.units as usize {
                    return Err(format!(
                        "tick {now}: {seen} reads issued with nothing completed"
                    ));
                }
            }
            let report = volume.recovery_report();
            if report.io_peak_bytes > 2 * IO_UNIT as u64 || report.io_saturated_windows == 0 {
                return Err(format!("{report:?}"));
            }
            assert_eq!(volume.metadata_outcome(), MetadataOutcome::Open);
            let mut reads = prefix_reads(control);
            assert_eq!(
                reads.len(),
                named.units as usize,
                "each slot unit is read once"
            );
            reads.dedup();
            assert_eq!(reads.len(), named.units as usize);
            assert_eq!(units(storage), writer);
            assert_eq!(
                resident(storage),
                entries.len(),
                "every captured entry installs"
            );
            assert_eq!(
                volume.recovery_report().warm.installed,
                entries.len() as u64
            );
            Ok(())
        })
    };
    assert_eq!(run(0), Ok(()));
    assert_eq!(
        run(35),
        Ok(()),
        "a device that completes nothing for 35 ticks"
    );
    IGNORE.with(|plant| plant.set(true));
    let ignored = run(0);
    IGNORE.with(|plant| plant.set(false));
    assert!(
        ignored
            .as_ref()
            .is_err_and(|error| error.contains("ticks after the read before it")),
        "control: an ignored share issues a slot read before the bucket drained: {ignored:?}"
    );
}

/// Slot reads take the recovery I/O share as they reach the device: while the device turns every submit away as full
/// for five intervals from the attach's first tick, both slot reads wait staged in the two metadata cells and each
/// refusal returns its charge. A tick ends its submits at the first one the device queue refuses as full, so the first cell's submit reaches the device at every tick of the span and the second waits behind it. The tick after the
/// last scripted refusal is consumed, the first read reaches the device, and the second waits until the first read's
/// bytes drain from the share's bucket, which holds one slot read beside the suffix reserve, so the two staged reads
/// never land together. The load installs every captured entry with the writer's units.
#[test]
fn slot_reads_staged_behind_a_full_device_queue_keep_the_share_s_spacing() {
    use super::super::super::device::sim::Origin;
    use super::super::super::device::{RefusalReason, SubmitRefusal};
    const INTERVAL: u64 = 10;
    let (store, entries, named, layout, _, writer) = checkpointed(3);
    assert_eq!(named.units, 2, "the slot spans two one-unit reads");
    let storage = storage_with(|volume| {
        volume.metadata_commands = 2;
        volume.recovery.jobs = (super::super::super::checkpoint::WINDOWS + 1) as u32;
        volume.recovery.adopt = volume.recovery.jobs;
        volume.recovery.io = super::super::super::recovery::HostShare {
            bytes: 4 * IO_UNIT as u64,
            interval: INTERVAL,
            owners: 2,
        };
    });
    let source = |session: &crate::storage::Session| {
        WarmSource::new(
            &manifest(named, 0, &[], session.generation().get()),
            layout,
            session,
            &fenced(&[]),
        )
    };
    let full = SubmitRefusal {
        reason: RefusalReason::QueueFull,
        code: None,
    };
    relaunch_sourced_on(storage, &store, 2, source, |storage, volume, control| {
        let (mut ticks, mut queued, mut reopened) = (Vec::new(), 0usize, None);
        for now in 1..=2_000u64 {
            if !volume.readiness().initializing() {
                break;
            }
            let consumed = control.refused(Origin::Script);
            if now < 1 + 5 * INTERVAL {
                // One refusal queued at each tick's start refuses the first staged cell's submit, which ends that tick's submits.
                while queued < consumed + 1 {
                    control.refuse_next(full);
                    queued += 1;
                }
            } else if reopened.is_none() && consumed == queued {
                reopened = Some(now);
            }
            control.tick(64);
            let _ = volume.poll_storage(now, &mut Vec::with_capacity(16));
            if let Some((ran, released)) = volume
                .metadata
                .helpers
                .as_mut()
                .and_then(|helpers| helpers.parked())
            {
                released.extend(ran.drain(..));
            }
            ticks.resize(prefix_reads(control).len(), now);
            if now == 5 * INTERVAL {
                assert!(
                    ticks.is_empty(),
                    "the device accepted no slot read while full"
                );
                assert!(
                    volume.metadata.commands.iter().flatten().count() >= 2,
                    "both slot reads wait staged behind the full queue"
                );
            }
        }
        assert!(
            control.refused(Origin::Script) >= 5 * INTERVAL as usize - 1,
            "the device refused the first staged read at every tick of the full span"
        );
        let reopened = reopened.expect("the scripted refusals were consumed");
        assert_eq!(
            ticks[0], reopened,
            "the first read reaches the device once it accepts again: {ticks:?}"
        );
        assert!(
            ticks[1] - ticks[0] >= INTERVAL / 2,
            "the second staged read waits one read's drain from the share's bucket: {ticks:?}"
        );
        assert_eq!(volume.metadata_outcome(), MetadataOutcome::Open);
        assert_eq!(
            ticks.len(),
            named.units as usize,
            "each slot unit is read once"
        );
        assert_eq!(units(storage), writer);
        assert_eq!(
            resident(storage),
            entries.len(),
            "every captured entry installs"
        );
    });
}

/// A warm source whose slot read and the suffix reserve exceed the owner's part of the recovery I/O share refuses the
/// attach, since a bucket of that part could not hold the read.
#[test]
fn attach_refuses_a_warm_source_whose_slot_read_exceeds_the_recovery_io_share() {
    let (store, _, named, layout, _, _) = checkpointed(3);
    let storage = storage_with(|volume| {
        volume.recovery.jobs = (super::super::super::checkpoint::WINDOWS + 1) as u32;
        volume.recovery.adopt = volume.recovery.jobs;
        volume.recovery.io = super::super::super::recovery::HostShare {
            bytes: 2 * IO_UNIT as u64 + 8192,
            interval: 1,
            owners: 2,
        };
    });
    let buffers = arena_maintaining(2, 8192);
    let mut authority = crate::storage::ServingAuthority::fixture();
    authority.warm = WarmSource::new(
        &manifest(named, 0, &[], authority.session.generation().get()),
        layout,
        &authority.session,
        &fenced(&[]),
    )
    .map(Box::new);
    let refused =
        super::super::super::volume_fixture::attach_under(&storage, &buffers, &store, authority)
            .map(|_| ());
    assert_eq!(
        refused,
        Err(crate::storage::AttachError::RecoveryLimits { unit: 8192 }),
        "an 8 KiB slot read plus the reserve exceeds each of two owners' 8 KiB part of a 16 KiB share"
    );
}

/// During warm attach, the first job's guard charge leaves the input budget one byte short of two read windows.
/// From the tick of the 500-tick helper terminal stall at which the pool holds one window plus the guard charge, it
/// holds them with two slot reads issued. Each reservation stays within the input bound. Behind the release the load
/// opens with the writer's free units and three resident entries, and each of the three published keys serves its
/// object's bytes, so the three residents are the published objects. The device accepts no write from the attach to
/// the end of that load. The `OVER_RESERVE` plant, a reservation that ignores the bounds, fails the bound check.
#[test]
fn a_warm_load_whose_helpers_stall_fills_its_helper_bound_and_installs_every_entry() {
    let (store, entries, named, layout, _, writer) = checkpointed(3);
    let source = |session: &crate::storage::Session| {
        WarmSource::new(
            &manifest(named, 0, &[], session.generation().get()),
            layout,
            session,
            &fenced(&[]),
        )
    };
    // The window charge and guard bytes of the reader attach builds for this source.
    let (window, guard) = relaunch_sourced(&store, 2, source, |_, volume, _| {
        let _ = volume.poll_storage(1, &mut Vec::with_capacity(16));
        let reading = volume
            .metadata
            .reading
            .as_mut()
            .expect("the warm read began");
        (reading.window.input, reading.reader.decode().guard_bytes())
    });
    assert!(
        named.units >= 2 && window >= guard,
        "the slot spans a second read, which the bound below refuses"
    );
    let storage = sourced();
    let mut limits = storage.recovery;
    limits.input_bytes = 2 * window + guard - 1;
    let filled = window + guard;
    let storage = storage_with(|volume| volume.recovery = limits);
    let stall = |storage, store: &Media| {
        relaunch_sourced_on(storage, store, 2, source, |storage, volume, control| {
            let mut reached = None;
            for now in 1..=500u64 {
                control.tick(64);
                let _ = volume.poll_storage(now, &mut Vec::with_capacity(16));
                let (jobs, held) = volume
                    .metadata
                    .helpers
                    .as_ref()
                    .map_or((0, Default::default()), |h| h.held());
                assert!(
                    jobs <= limits.jobs && held.input <= limits.input_bytes,
                    "tick {now}: {jobs} jobs and {} input bytes",
                    held.input
                );
                let reads = prefix_reads(control).len();
                assert!(
                    reads <= 2,
                    "tick {now}: {reads} slot reads issued over two buffers"
                );
                if held.input == filled {
                    reached = reached.or(Some(now));
                }
                if let Some(at) = reached {
                    assert_eq!(
                        (held.input, reads),
                        (filled, 2),
                        "tick {now}: the pool held a window and the guard at tick {at} and holds them with two slot reads issued"
                    );
                }
                assert!(
                    volume.readiness().initializing(),
                    "tick {now}: the load waits"
                );
                assert_eq!(writes(control), 0);
            }
            assert!(
                reached.is_some(),
                "the stalled pool holds a window and the guard"
            );
            load(volume, control);
            assert_eq!(
                writes(control),
                0,
                "the device accepted no write to the end of the load"
            );
            assert_eq!(volume.metadata_outcome(), MetadataOutcome::Open);
            assert_eq!(units(storage), writer);
            assert_eq!(resident(storage), entries.len());
            live(storage, volume);
            let mut reader = storage.register().unwrap();
            for n in 1..=3 {
                assert_eq!(
                    read_or_miss(&mut reader, volume, control, &key(n)),
                    Some([&key(n)[..4], &[n; 40][..]].concat()),
                    "key {n} serves the bytes its object published"
                );
            }
        });
    };
    stall(storage, &store);
    super::super::helpers::OVER_RESERVE.with(|plant| plant.set(true));
    let over = std::panic::catch_unwind(std::panic::AssertUnwindSafe(|| {
        stall(storage_with(|volume| volume.recovery = limits), &store)
    }));
    super::super::helpers::OVER_RESERVE.with(|plant| plant.set(false));
    assert!(
        !PARK.get(),
        "the unwound attach leaves the thread's pools unparked, as it found them"
    );
    let message = over
        .err()
        .and_then(|payload| payload.downcast::<String>().ok());
    assert!(
        message
            .as_deref()
            .is_some_and(|m| m.contains("input bytes")),
        "control: a pool that ignores its bounds passes its input-byte bound: {message:?}"
    );
}

/// Root slot A's golden root of encoding version `0x8003`, which a volume whose slots start at unit 1 carries.
const PREVIOUS_ROOT: &[u8] = include_bytes!("../../sim/fixtures/root-empty-range.block");

/// Rewrites `store`, which a tenure wrote under `layout`, as a volume of root encoding `0x8003` holds the same units:
/// every unit from the activation unit to the prefix's end moves down [`ROOT_UNITS`] units, so slot `k` starts at unit
/// `1 + k·S` and the delta region follows the slots; the prefix's last [`ROOT_UNITS`] units read zero, and root A's
/// `0x8003` root takes unit 0.
///
/// [`ROOT_UNITS`]: crate::failover::records::ROOT_UNITS
fn earlier_layout(store: &Media, layout: &Layout) {
    let from = crate::failover::records::ACTIVATION_UNIT as usize * IO_UNIT;
    let end = layout.units as usize * IO_UNIT;
    let mut bytes = store.borrow_mut();
    bytes.copy_within(from..end, 0);
    bytes[end - from..end].fill(0);
    bytes[..PREVIOUS_ROOT.len()].copy_from_slice(PREVIOUS_ROOT);
}

/// The source of a record that names `named` at cut 0 with `ancestry` under `layout`.
fn naming(
    named: NamedCheckpoint,
    layout: Layout,
    ancestry: Vec<Suffix>,
) -> impl FnOnce(&crate::storage::Session) -> Option<WarmSource> {
    move |session| {
        WarmSource::new(
            &manifest(named, 0, &ancestry, session.generation().get()),
            layout,
            session,
            &fenced(&[]),
        )
    }
}

/// ROOT-GATE: a root pair that does not show another format lets the warm attach go on to its load, which loads every
/// entry: both roots with a damaged version field, which leaves each crc unmatched and no valid root of this version
/// beside them; a whole `0x8003` root in slot A beside slot B's valid root of this version; and a root A whose probe
/// read fails. Each attach reads both roots, root B's block at the offset the first case damages, writes nothing and
/// leaves the media as the case set it.
#[test]
fn a_warm_attach_past_a_damaged_foreign_or_unreadable_root_goes_on_to_its_load() {
    let (store, entries, named, layout, _, _) = checkpointed(3);
    let clean = store.borrow().clone();
    let damaged = |bytes: &mut Vec<u8>| {
        bytes[8] ^= 0x01;
        bytes[IO_UNIT + 8] ^= 0x01;
    };
    let foreign = |bytes: &mut Vec<u8>| bytes[..PREVIOUS_ROOT.len()].copy_from_slice(PREVIOUS_ROOT);
    let unchanged = |_: &mut Vec<u8>| {};
    for (case, plant, fault) in [
        ("damaged version", damaged as fn(&mut Vec<u8>), false),
        ("foreign beside valid", foreign, false),
        ("unreadable", unchanged, true),
    ] {
        let mut bytes = clean.clone();
        plant(&mut bytes);
        *store.borrow_mut() = bytes;
        let before = store.borrow().clone();
        relaunched(
            sourced(),
            (&store, 1, !fault),
            naming(named, layout, Vec::new()),
            |storage, volume, control| {
                if fault {
                    fail_root_a_read(volume, control);
                }
                load(volume, control);
                assert_eq!(volume.metadata_outcome(), MetadataOutcome::Open, "{case}");
                assert_eq!(resident(storage), entries.len(), "{case}");
                let reads = root_reads(control);
                assert_eq!(reads, root_probes(volume), "{case}");
                assert_eq!(
                    reads[1].0, IO_UNIT as u64,
                    "{case}: root B's probe reads the block the damaged case changes"
                );
                assert_eq!(writes(control), 0, "{case}");
            },
        );
        assert!(*store.borrow() == before, "{case}: the media is unchanged");
    }
}

/// What a warm attach's volume holds of its root gate. `forwarded_root` reads the one verdict the bootstrap took for
/// each slot, and `root_returned` whether the slot's own read returned its bytes. Slot A's damaged block yields
/// `Refused(Invalid)` beside slot B's `Root`, each behind a returned read, and equally where the device refused the
/// read's first submit as busy and took its retry. A slot A read that fails, and one whose submit the device refuses
/// for good, yield `Unread` behind no returned read. Each forwarding plant replaces slot A's `Invalid` verdict and
/// leaves the read as returned, so a planted `Unread` differs from a failed read's, behind a busy refusal as well.
/// Each load opens.
#[test]
fn the_root_gate_forwards_one_verdict_for_each_slot_and_a_plant_replaces_an_invalid_one() {
    use super::super::super::device::{RefusalReason, SubmitRefusal};
    use super::super::super::recovery::{Slot, Undecodable};
    use super::super::super::volume_fixture::{BootstrapPlant, RootProbe, forwarded_root, planted};
    #[derive(Clone, Copy, PartialEq)]
    enum Read {
        Returns,
        Fails,
        Busy,
        Refused,
    }
    let (store, entries, named, layout, _, _) = checkpointed(3);
    store.borrow_mut()[200] ^= 0x01;
    let invalid = RootProbe::Refused(Undecodable::Invalid);
    let other_layout = RootProbe::Refused(Undecodable::ForeignLayout);
    let (unread, layout_plant) = (
        BootstrapPlant::InvalidAsUnread,
        BootstrapPlant::InvalidAsOtherLayout,
    );
    let refuse =
        |control: &SimControl, reason| control.refuse_next(SubmitRefusal { reason, code: None });
    for (case, plant, read, slot_a, (failed, refused)) in [
        ("as decoded", None, Read::Returns, invalid, (0, 0)),
        (
            "a failed read",
            None,
            Read::Fails,
            RootProbe::Unread,
            (1, 0),
        ),
        ("a busy submit", None, Read::Busy, invalid, (0, 1)),
        (
            "a refused submit",
            None,
            Read::Refused,
            RootProbe::Unread,
            (0, 1),
        ),
        (
            "planted unread",
            Some(unread),
            Read::Returns,
            RootProbe::Unread,
            (0, 0),
        ),
        (
            "planted unread, busy",
            Some(unread),
            Read::Busy,
            RootProbe::Unread,
            (0, 1),
        ),
        (
            "planted layout",
            Some(layout_plant),
            Read::Returns,
            other_layout,
            (0, 0),
        ),
    ] {
        let returned = !matches!(read, Read::Fails | Read::Refused);
        let forwarded = |volume: &TestVolume<'_, '_>| {
            [Slot::A, Slot::B].map(|slot| forwarded_root(volume, slot))
        };
        let attach = || {
            relaunched(
                sourced(),
                (&store, 1, false),
                naming(named, layout, Vec::new()),
                |storage, volume, control| {
                    assert_eq!(forwarded(volume), [None, None], "{case}: ahead of the gate");
                    let none = [Slot::A, Slot::B].map(|slot| volume.root_returned(slot));
                    assert_eq!(none, [false, false], "{case}: ahead of the gate");
                    match read {
                        Read::Returns => {}
                        Read::Fails => fail_root_a_read(volume, control),
                        Read::Busy => refuse(control, RefusalReason::QueueFull),
                        Read::Refused => refuse(control, RefusalReason::InvalidRange),
                    }
                    load(volume, control);
                    assert_eq!(volume.metadata_outcome(), MetadataOutcome::Open, "{case}");
                    assert_eq!(resident(storage), entries.len(), "{case}");
                    assert_eq!(
                        forwarded(volume),
                        [Some(slot_a), Some(RootProbe::Root)],
                        "{case}"
                    );
                    assert_eq!(
                        [Slot::A, Slot::B].map(|slot| volume.root_returned(slot)),
                        [returned, true],
                        "{case}"
                    );
                    let report = volume.report();
                    assert_eq!(
                        (report.metadata_failed, report.metadata_refused),
                        (failed, refused),
                        "{case}"
                    );
                },
            );
        };
        match plant {
            Some(plant) => planted(plant, attach),
            None => attach(),
        }
    }
}

/// A forwarding plant replaces the first verdict a warm bootstrap takes for a slot, and the root gate decides its
/// pair on the replaced verdict. Under a committed label on an atomic area a zeroed root area ends `BlankDevice`
/// behind the scan's eight reads; under `InvalidAsUnread` the same media hold `SlotUnreadable` at slot A, and under
/// `InvalidAsOtherLayout` they refuse `FormatMismatch`, each behind the two nominal reads alone. Each later verdict
/// of a slot passes as decoded: armed once the scan's first candidate read is submitted, either plant leaves the
/// zeroed area at `BlankDevice`, and armed over the whole attach of the medium's own roots, either plant leaves it
/// `Open` behind the same eight reads, whose candidates decode `Invalid`.
#[test]
fn a_forwarding_plant_replaces_the_first_verdict_of_a_slot_and_the_gate_decides_on_it() {
    use super::super::super::recovery::{Labeled, Slot};
    use super::super::super::volume_fixture::{BootstrapPlant, planted};
    let (store, _, named, layout, _, _) = checkpointed(3);
    let own = relaunch_sourced(
        &store,
        1,
        naming(named, layout, Vec::new()),
        |_, volume, control| {
            load(volume, control);
            assert_eq!(volume.metadata_outcome(), MetadataOutcome::Open);
            volume.format_id().expect("the medium's format")
        },
    );
    let label = Labeled::Committed(own);
    let blocks = |count: u64| -> Vec<(u64, u32)> { (0..count).map(|n| (n * 4096, 4096)).collect() };
    let attach = || labeled_attach(&store, label, (named, layout), None);
    let (unread, other_layout) = (
        BootstrapPlant::InvalidAsUnread,
        BootstrapPlant::InvalidAsOtherLayout,
    );
    let twice = super::super::sealed_sim_tests::read_twice(&blocks(8), &blocks(2));
    assert_eq!(attach(), (MetadataOutcome::Open, twice.clone()));
    for plant in [unread, other_layout] {
        assert_eq!(
            planted(plant, attach),
            (MetadataOutcome::Open, twice.clone()),
            "{plant:?}: the candidates of the medium's own roots"
        );
    }
    store.borrow_mut()[..root_area() as usize].fill(0);
    let blank = [blocks(8), blocks(8)].concat();
    assert_eq!(attach(), (MetadataOutcome::BlankDevice, blank.clone()));
    assert_eq!(
        planted(unread, attach),
        (MetadataOutcome::SlotUnreadable { slot: Slot::A }, blocks(2))
    );
    assert_eq!(
        planted(other_layout, attach),
        (MetadataOutcome::FormatMismatch, blocks(2))
    );
    for plant in [unread, other_layout] {
        let ended = relaunched_under(
            sourced(),
            (&store, 1, true),
            label,
            naming(named, layout, Vec::new()),
            |_, volume, control| {
                for _ in 0..64 {
                    if root_reads(control).len() > 2 {
                        break;
                    }
                    super::tests::tick(volume, control);
                }
                assert_eq!(root_reads(control), blocks(3), "{plant:?}: the scan began");
                planted(plant, || load(volume, control));
                (volume.metadata_outcome(), root_reads(control))
            },
        );
        assert_eq!(
            ended,
            (MetadataOutcome::BlankDevice, blank.clone()),
            "{plant:?}: armed behind both nominal verdicts"
        );
    }
}

#[derive(Debug, PartialEq)]
struct Widened {
    /// The slot A and slot B records when slot A's wider read is submitted.
    gate: [super::super::Forwarded; 2],
    /// The slot A and slot B records when the attach ends, each beside `forwarded_root`'s verdict for that slot.
    end: [(
        super::super::Forwarded,
        Option<super::super::super::volume_fixture::RootProbe>,
    ); 2],
    outcome: MetadataOutcome,
    reads: Vec<(u64, u32)>,
}

fn widened(plant: Option<super::super::Plant>) -> Widened {
    use super::super::super::device::BlockWrite;
    use super::super::super::recovery::{Labeled, Slot};
    use super::super::super::volume_fixture::{OneBlock, forwarded_root, planted};
    use super::super::sealed_sim_tests::wide_root;
    let _facts = OneBlock::hold(BlockWrite::Sealed);
    let (store, _, named, layout, _, _) = checkpointed(3);
    let own = relaunch_sourced(
        &store,
        1,
        naming(named, layout, Vec::new()),
        |_, volume, control| {
            load(volume, control);
            assert_eq!(volume.metadata_outcome(), MetadataOutcome::Open);
            volume.format_id().expect("the medium's format")
        },
    );
    store.borrow_mut()[..root_area() as usize].fill(0);
    store.borrow_mut()[..12_288].copy_from_slice(&wide_root(12_288, false, Slot::A));
    relaunched_under(
        sourced(),
        (&store, 1, false),
        Labeled::Committed(own),
        naming(named, layout, Vec::new()),
        |_, volume, control| {
            for _ in 0..64 {
                if root_reads(control).len() > 2 {
                    break;
                }
                super::tests::tick(volume, control);
            }
            assert_eq!(
                root_reads(control).len(),
                3,
                "premise: slot A's wider read is submitted"
            );
            let gate = [Slot::A, Slot::B].map(|slot| volume.forwarded(slot).clone());
            match plant {
                Some(plant) => planted(plant, || load(volume, control)),
                None => load(volume, control),
            }
            let end = [Slot::A, Slot::B]
                .map(|slot| (volume.forwarded(slot).clone(), forwarded_root(volume, slot)));
            Widened {
                gate,
                end,
                outcome: volume.metadata_outcome(),
                reads: root_reads(control),
            }
        },
    )
}

#[test]
fn a_root_slot_with_more_than_one_forwarded_verdict_yields_no_single_one() {
    use super::super::super::recovery::{Probed, Undecodable};
    use super::super::Forwarded;
    let invalid: Probed = Some(Err(Undecodable::Invalid));
    let blank: Probed = Some(Err(Undecodable::Blank));
    let widened = widened(None);
    assert_eq!(
        widened.gate,
        [Forwarded::Once(invalid), Forwarded::Once(blank)],
        "behind each slot's first verdict"
    );
    assert_eq!(
        widened.end,
        [(Forwarded::Repeated, None), (Forwarded::Repeated, None)],
        "behind each slot's second verdict"
    );
    assert_eq!(
        widened.reads,
        [(0, 4096), (4096, 4096), (8192, 4096), (12_288, 4096)],
        "each slot's own block, slot A's third block and slot B's block at the longer layout's position"
    );
    assert_eq!(widened.outcome, MetadataOutcome::FormatMismatch);
}

/// A forwarding plant passes a slot's second verdict unchanged: armed after both nominal verdicts in [`widened`],
/// `InvalidAsUnread` and `InvalidAsOtherLayout` each give the unplanted attach's records, outcome and root reads.
#[test]
fn a_forwarding_plant_armed_behind_both_nominal_verdicts_leaves_each_second_verdict_as_decoded() {
    use super::super::Plant;
    let unplanted = widened(None);
    assert_eq!(unplanted.outcome, MetadataOutcome::FormatMismatch);
    for plant in [Plant::InvalidAsUnread, Plant::InvalidAsOtherLayout] {
        assert_eq!(widened(Some(plant)), unplanted, "{plant:?}");
    }
}

/// ROOT-GATE: a whole root of another version beside a slot whose probe read failed leaves the pair undecided, so the
/// warm attach holds `SlotUnreadable` at the failed slot with no request: on media an earlier build formatted, under
/// a record naming a checkpoint with a data unit and under one naming an empty capture, and on this build's media
/// with a `0x8003` root in slot A beside slot B's valid root. Each attach reads the two roots alone, writes nothing
/// and leaves the media as it was. The earlier build's media attached again with both reads succeeding refuses
/// `ForeignFormat`.
#[test]
fn a_warm_attach_holds_at_an_unreadable_root_beside_a_whole_root_of_another_version() {
    use super::super::super::device::DeviceStatus;
    use super::super::super::device::sim::Fault;
    let earlier = |store: &Media, layout: &Layout| earlier_layout(store, layout);
    let mixed = |store: &Media, _: &Layout| {
        store.borrow_mut()[..PREVIOUS_ROOT.len()].copy_from_slice(PREVIOUS_ROOT);
    };
    type Plant = fn(&Media, &Layout);
    for (case, entries, plant, another) in [
        ("a data unit", 3, earlier as Plant, true),
        ("an empty capture", 0, earlier, true),
        ("a valid root beside it", 3, mixed, false),
    ] {
        let (store, _, named, layout, _, _) = checkpointed(entries);
        plant(&store, &layout);
        let before = store.borrow().clone();
        relaunched(
            sourced(),
            (&store, 1, false),
            naming(named, layout, Vec::new()),
            |storage, volume, control| {
                let mut faulted = false;
                for _ in 0..64 {
                    let _ = volume.poll_storage(0, &mut Vec::with_capacity(16));
                    let reads = submitted(control, Operation::Read);
                    if let Some(&(token, _)) = reads.iter().find(|(_, start)| *start != 0) {
                        control.fault(token, Fault::Status(DeviceStatus::Kernel(-5)));
                        faulted = true;
                        break;
                    }
                    control.tick(64);
                }
                assert!(faulted, "{case}: root B's probe read was faulted");
                load(volume, control);
                assert_eq!(
                    volume.metadata_outcome(),
                    MetadataOutcome::SlotUnreadable {
                        slot: crate::storage::Slot::B
                    },
                    "{case}"
                );
                assert_eq!(volume.readiness(), State::Withheld, "{case}");
                assert_eq!(resident(storage), 0, "{case}");
                assert_eq!(root_reads(control), root_probes(volume), "{case}");
                assert_eq!(prefix_reads(control), [], "{case}");
                assert_eq!(writes(control), 0, "{case}");
            },
        );
        assert!(*store.borrow() == before, "{case}: the media is unchanged");
        if another {
            relaunch_sourced(
                &store,
                1,
                naming(named, layout, Vec::new()),
                |storage, volume, control| {
                    load(volume, control);
                    refused_at_the_root_gate(storage, volume, control);
                },
            );
        }
    }
}

/// Whether `volume` ended at its root gate on media an earlier build formatted: `ForeignFormat` at root A's `0x8003`
/// root, the readiness withheld, nothing resident, and the two root probes of the root area the attach's only reads,
/// with no write.
fn refused_at_the_root_gate(
    storage: &Storage<TestPlatform>,
    volume: &Volume<'_, '_, TestPlatform, impl super::super::super::device::Disk>,
    control: &SimControl,
) {
    assert_eq!(
        format!("{:?}", volume.metadata_outcome()),
        "ForeignFormat { slot: A, version: 32771 }",
        "the root gate refuses the earlier format"
    );
    assert_eq!(volume.readiness(), State::Withheld);
    assert_eq!(resident(storage), 0);
    assert_eq!(
        root_reads(control),
        root_probes(volume),
        "the root pair is read"
    );
    assert_eq!(prefix_reads(control), [], "no read follows the refusal");
    assert_eq!(writes(control), 0);
}

/// ROOT-GATE: on media whose slots start at unit 1 under a `0x8003` root, a warm attach reads the root pair before
/// any slot read: root A holds a whole root of another version and neither slot a valid root of this one, so a
/// record naming a checkpoint with a data unit refuses `ForeignFormat` with nothing read past the root area, no
/// write and the media unchanged. The same media before the move loads all three entries.
#[test]
fn a_warm_attach_on_the_earlier_layout_refuses_a_checkpoint_with_a_data_unit() {
    let (store, entries, named, layout, _, _) = checkpointed(3);
    assert_eq!(named.units, 2, "the checkpoint holds a data unit");
    relaunch_sourced(
        &store,
        1,
        naming(named, layout, Vec::new()),
        |storage, volume, control| {
            load(volume, control);
            assert_eq!(volume.metadata_outcome(), MetadataOutcome::Open);
            assert_eq!(resident(storage), entries.len());
        },
    );
    earlier_layout(&store, &layout);
    let before = store.borrow().clone();
    relaunch_sourced(
        &store,
        1,
        naming(named, layout, Vec::new()),
        |storage, volume, control| {
            load(volume, control);
            refused_at_the_root_gate(storage, volume, control);
        },
    );
    assert!(*store.borrow() == before, "the media is unchanged");
}

/// ROOT-GATE: on media whose slots start at unit 1 under a `0x8003` root, a record that names a one-unit checkpoint
/// (an empty capture), with no suffix, with a suffix whose blocks lie at or above its certified end, or with a suffix
/// certified past a block that lies [`ROOT_UNITS`] units lower, refuses `ForeignFormat` at the root gate: a warm
/// attach that would open such a volume empty, or refuse it `StaleWrite`, now reads its format first. Each attach
/// reads the root pair alone, writes nothing and leaves the media unchanged, the `0x8003` root included; before the
/// move the same record loads the unit and the block.
///
/// [`ROOT_UNITS`]: crate::failover::records::ROOT_UNITS
#[test]
fn a_warm_attach_on_the_earlier_layout_refuses_an_empty_checkpoint_at_the_root_gate() {
    let (store, entries, named, layout, session, _) = checkpointed(0);
    assert_eq!((named.units, entries.len()), (1, 0), "an empty capture");
    let (_, others, ..) = checkpointed(1);
    let block = super::super::super::recovery::delta::Block {
        shard: shard(),
        session,
        lsn: 0,
    };
    let records = [Record::Remove {
        identity: super::super::super::recovery::delta::identity_of(&others[0]),
        cause: Cause::Invalidate,
    }];
    let blocks = packed_as(block, &records);
    assert_eq!(blocks.len(), 1);
    plant_suffix(&store, &layout, 0, &blocks);
    let certified = Suffix {
        session,
        start: 0,
        certified: 1,
        end: 1,
    };
    let tail = Suffix {
        certified: 0,
        ..certified
    };
    relaunch_sourced(
        &store,
        1,
        naming(named, layout, vec![certified]),
        |_, volume, control| {
            load(volume, control);
            assert_eq!(volume.metadata_outcome(), MetadataOutcome::Open);
            let report = volume.recovery_report().warm;
            assert_eq!(
                (report.failed_units, report.suffix_damage),
                (0, 0),
                "before the move the unit and the block load"
            );
        },
    );
    earlier_layout(&store, &layout);
    let before = store.borrow().clone();
    for ancestry in [Vec::new(), vec![tail], vec![certified]] {
        relaunch_sourced(
            &store,
            1,
            naming(named, layout, ancestry),
            |storage, volume, control| {
                load(volume, control);
                refused_at_the_root_gate(storage, volume, control);
            },
        );
    }
    assert!(*store.borrow() == before, "the media is unchanged");
}

#[test]
fn a_warm_sealed_attach_judges_a_root_of_a_longer_unit_on_the_bytes_its_one_read_holds() {
    use super::super::super::device::BlockWrite;
    use super::super::super::recovery::sealed_tests::reseal;
    use super::super::super::recovery::{FormatId, Root, Slot, encode};
    use super::super::super::volume_fixture::OneBlock;
    let _facts = OneBlock::hold(BlockWrite::Sealed);
    let (store, _, named, layout, _, _) = checkpointed(3);
    let wide = super::super::super::recovery::Layout {
        unit: 8192,
        metadata_units: layout.units,
    };
    let mut block = vec![0; 8192];
    let root = Root::reset(
        3,
        crate::storage::TEST_CLOCK.encode(),
        crate::storage::TEST_FEED.encode(),
    );
    encode(
        Crc32c::detect(),
        wide,
        FormatId([0x42; 16]),
        &root,
        Slot::A,
        &mut block,
    );
    block[8..10].copy_from_slice(&0x8003u16.to_le_bytes());
    reseal(&mut block);
    store.borrow_mut()[..8192].copy_from_slice(&block);
    relaunch_sourced(
        &store,
        1,
        naming(named, layout, Vec::new()),
        |storage, volume, control| {
            load(volume, control);
            assert_eq!(volume.metadata_outcome(), MetadataOutcome::Open);
            assert_eq!(volume.readiness(), State::Loaded);
            assert_eq!(resident(storage), 3, "the named checkpoint's entries load");
            assert_eq!(
                root_reads(control),
                [(0, 4096), (4096, 4096)],
                "a load that opens makes the gate's read of each root slot alone"
            );
            assert!(
                !volume.recovery_report().warm.cold_root,
                "a load that opens stores no cold answer"
            );
            assert_eq!(writes(control), 0);
        },
    );
}

/// A warm attach returns, in order, the metadata outcome, the reported `cold_root` value, the root reads, and the
/// number of submitted writes.
type Rooted = (MetadataOutcome, bool, Vec<(u64, u32)>, usize);

/// When `unread` is true, `rooted_under` faults slot B's probe with `DeviceStatus::Kernel(-5)` before calling `load`.
fn rooted_under(
    store: &Media,
    (named, layout): (NamedCheckpoint, Layout),
    under: (u32, crate::storage::recovery::Labeled),
    unread: bool,
) -> Rooted {
    rooted_with(store, (named, layout, Vec::new()), under, unread)
}

fn refused_under(
    store: &Media,
    (named, layout, session): (NamedCheckpoint, Layout, u64),
    under: (u32, crate::storage::recovery::Labeled),
    unread: bool,
) -> Rooted {
    let torn: Media = Rc::new(std::cell::RefCell::new(store.borrow().clone()));
    plant_suffix(&torn, &layout, 0, &[Box::new([0xA5; UNIT_LEN])]);
    let damaged = Suffix {
        session,
        start: 0,
        certified: 1,
        end: 1,
    };
    rooted_with(&torn, (named, layout, vec![damaged]), under, unread)
}

fn rooted_with(
    store: &Media,
    (named, layout, ancestry): (NamedCheckpoint, Layout, Vec<Suffix>),
    (attempt, label): (u32, crate::storage::recovery::Labeled),
    unread: bool,
) -> Rooted {
    let storage = sourced();
    let buffers = arena_with(4, 9);
    let session = crate::storage::recovery::session_at(1, attempt);
    let mut authority = crate::storage::ServingAuthority::fixture_under(session).labeled(label);
    authority.warm = naming(named, layout, ancestry)(&authority.session).map(Box::new);
    let (mut volume, control) =
        super::super::super::volume_fixture::attach_under(&storage, &buffers, store, authority)
            .expect("attach");
    let parking = Parking::on();
    if unread {
        fail_root_read(&mut volume, &control, 0);
    }
    load(&mut volume, &control);
    drop(parking);
    (
        volume.metadata_outcome(),
        volume.recovery_report().warm.cold_root,
        root_reads(&control),
        writes(&control),
    )
}

/// Fails root A's probe read: polls a warm attach that has not reached its root gate until the read at byte 0 is
/// submitted, at most 64 polls, and faults that read before the device completes it.
fn fail_root_a_read(volume: &mut TestVolume<'_, '_>, control: &SimControl) {
    use super::super::super::device::DeviceStatus;
    use super::super::super::device::sim::Fault;
    for _ in 0..64 {
        if let Some(&(token, 0)) = submitted(control, Operation::Read).first() {
            control.fault(token, Fault::Status(DeviceStatus::Kernel(-5)));
            return;
        }
        let _ = volume.poll_storage(0, &mut Vec::with_capacity(16));
    }
    panic!("the attach issued no read at byte 0");
}

fn fail_root_read(volume: &mut TestVolume<'_, '_>, control: &SimControl, skip: usize) {
    use super::super::super::device::DeviceStatus;
    use super::super::super::device::sim::Fault;
    for _ in 0..64 {
        let _ = volume.poll_storage(0, &mut Vec::with_capacity(16));
        let reads = submitted(control, Operation::Read);
        let past = reads.iter().filter(|(_, start)| *start != 0).nth(skip);
        if let Some(&(token, _)) = past {
            control.fault(token, Fault::Status(DeviceStatus::Kernel(-5)));
            return;
        }
        control.tick(64);
    }
    panic!("the attach issued no read {skip} past byte 0");
}

fn cold_under(
    store: &Media,
    (attempt, label): (u32, crate::storage::recovery::Labeled),
    unread: Option<usize>,
) -> MetadataOutcome {
    let copy: Media = Rc::new(std::cell::RefCell::new(store.borrow().clone()));
    let storage = sourced();
    let buffers = arena_with(4, 9);
    let session = crate::storage::recovery::session_at(1, attempt);
    let authority = crate::storage::ServingAuthority::fixture_under(session).labeled(label);
    let (mut volume, control) =
        super::super::super::volume_fixture::attach_under(&storage, &buffers, &copy, authority)
            .expect("attach");
    if let Some(skip) = unread {
        fail_root_read(&mut volume, &control, skip);
    }
    super::super::bootstrap_tests::run(&mut volume, &control)
}

#[test]
fn a_warm_attach_stores_the_cold_answer_for_a_slot_a_whose_one_block_checksum_alone_passes() {
    use super::super::super::device::BlockWrite;
    use super::super::super::recovery::sealed_tests::reseal;
    use super::super::super::recovery::{Labeled, Layout as Blocks};
    use super::super::super::volume_fixture::{OneBlock, decoded_roots};
    const ATTEMPT: u32 = 40;
    let pair = [(0, 4096), (4096, 4096)];
    let cold_pass = [
        (0, 4096),
        (4096, 4096),
        (4096, 4096),
        (8192, 4096),
        (12_288, 4096),
        (16_384, 4096),
        (8192, 4096),
        (12_288, 4096),
        (16_384, 4096),
        (0, 4096),
    ];
    for area in [BlockWrite::Sealed, BlockWrite::Atomic] {
        let _facts = (area == BlockWrite::Sealed).then(|| OneBlock::hold(area));
        let (store, _, named, layout, capturing, _) = checkpointed(3);
        let narrow = Blocks {
            unit: 4096,
            metadata_units: layout.units,
        };
        let [_, Some((format, root))] = decoded_roots(&store, narrow) else {
            panic!("{area:?}: premise: slot B holds the tenure's root")
        };
        let session = crate::storage::recovery::session_at(1, ATTEMPT).get();
        assert!(root.generation < session, "{area:?}: premise");
        {
            let mut bytes = store.borrow_mut();
            bytes[12..16].copy_from_slice(&8192u32.to_le_bytes());
            reseal(&mut bytes[..IO_UNIT]);
        }
        let before = store.borrow().clone();
        for label in [Labeled::Shared, Labeled::Committed(format)] {
            let case = format!("{area:?} under {label:?}");
            let under = (ATTEMPT, label);
            let (warm, cold_root, reads, wrote) =
                rooted_under(&store, (named, layout), under, false);
            if area == BlockWrite::Atomic && label != Labeled::Shared {
                let refused = (MetadataOutcome::FormatMismatch, 0);
                assert_eq!(
                    (warm, wrote),
                    refused,
                    "{case}: slot A records another unit"
                );
                assert!(*store.borrow() == before, "{case}: the media is unchanged");
                continue;
            }
            assert_eq!((warm, wrote), (MetadataOutcome::Open, 0), "{case}");
            assert!(*store.borrow() == before, "{case}: the media is unchanged");
            let forced = cold_under(&store, under, None);
            let (resets, expected) = match area {
                BlockWrite::Sealed => (MetadataOutcome::Open, [&pair[..], &cold_pass[..]].concat()),
                BlockWrite::Atomic => (MetadataOutcome::FormatMismatch, pair.to_vec()),
            };
            assert_eq!(
                forced, resets,
                "{case}: the cold attach over the same bytes"
            );
            let second: &[(u64, u32)] = match (area, label) {
                (BlockWrite::Sealed, Labeled::Committed(_)) => &[(0, 4096)],
                _ => &[],
            };
            assert_eq!(
                reads,
                [&pair[..], second].concat(),
                "{case}: a load that opens reads the pair, and under a committed label on a sealed area slot A a second time"
            );
            assert_eq!(
                cold_root,
                area == BlockWrite::Atomic && forced == MetadataOutcome::Open,
                "{case}: a load that opens on a sealed area stores no cold answer"
            );
            let (refused, cold_root, reads, wrote) =
                refused_under(&store, (named, layout, capturing), under, false);
            let stale = MetadataOutcome::Unloadable(LoadRefusal::StaleWrite);
            assert_eq!((refused, wrote), (stale, 0), "{case}: a damaged suffix");
            assert_eq!(
                cold_root,
                forced == MetadataOutcome::Open,
                "{case}: behind the refusal the stored answer is the cold attach's"
            );
            assert_eq!(
                reads,
                [&pair[..], second, &expected[pair.len()..]].concat(),
                "{case}: behind the refusal"
            );
        }
        let (warm, cold_root, reads, wrote) =
            rooted_under(&store, (named, layout), (ATTEMPT, Labeled::Shared), true);
        assert_eq!((warm, wrote), (MetadataOutcome::Open, 0), "{area:?}");
        assert!(!cold_root, "{area:?}: an unread slot B stores false");
        assert_eq!(
            reads, pair,
            "{area:?}: an unread slot B ends the root reads"
        );
        let shared = (ATTEMPT, Labeled::Shared);
        let (refused, cold_root, reads, wrote) =
            refused_under(&store, (named, layout, capturing), shared, true);
        let stale = MetadataOutcome::Unloadable(LoadRefusal::StaleWrite);
        assert_eq!((refused, wrote), (stale, 0), "{area:?}: a damaged suffix");
        assert!(
            !cold_root,
            "{area:?}: the gate's unread slot B is no cold answer behind the refusal"
        );
        assert_eq!(
            reads, pair,
            "{area:?}: no root is read again behind an unread slot B"
        );
        let slot_b = match area {
            BlockWrite::Sealed => 1,
            BlockWrite::Atomic => 0,
        };
        let forced = cold_under(&store, (ATTEMPT, Labeled::Shared), Some(slot_b));
        assert_eq!(
            forced,
            MetadataOutcome::SlotUnreadable {
                slot: crate::storage::Slot::B
            },
            "{area:?}: the cold attach whose probe of slot B fails"
        );
    }
}

#[test]
fn on_an_atomic_area_a_pair_the_cold_decision_refuses_passes_the_warm_gate_and_stores_false() {
    use super::super::super::recovery::{FormatId, Labeled, Layout as Blocks, Root, Slot, encode};
    use super::super::super::volume_fixture::decoded_roots;
    const ATTEMPT: u32 = 40;
    let under = (ATTEMPT, Labeled::Shared);
    let session = crate::storage::recovery::session_at(1, ATTEMPT).get();
    let (store, _, named, layout, _, _) = checkpointed(3);
    let narrow = Blocks {
        unit: 4096,
        metadata_units: layout.units,
    };
    let [Some((format, root)), Some(peer)] = decoded_roots(&store, narrow) else {
        panic!("premise: both slots hold the tenure's root")
    };
    assert_eq!((format, &root), (peer.0, &peer.1), "premise: one root");
    assert!(root.generation < session, "premise: below the session");
    let clean = store.borrow().clone();
    let place = |format: FormatId, root: &Root, slot: Slot| {
        let mut block = vec![0; IO_UNIT];
        encode(Crc32c::detect(), narrow, format, root, slot, &mut block);
        let at = slot.block() as usize * IO_UNIT;
        store.borrow_mut()[at..at + IO_UNIT].copy_from_slice(&block);
    };
    let tied = Root {
        journal: 0..1,
        ..root.clone()
    };
    let at_the_session = Root {
        generation: session,
        history: session,
        ..root.clone()
    };
    type Plant<'p> = &'p dyn Fn();
    let rows: [(&str, Plant<'_>, bool, MetadataOutcome); 5] = [
        (
            "one root in both slots",
            &|| {},
            false,
            MetadataOutcome::Open,
        ),
        (
            "tied roots",
            &|| place(format, &tied, Slot::B),
            false,
            MetadataOutcome::TiedRoots,
        ),
        (
            "a root at the session",
            &|| place(format, &at_the_session, Slot::A),
            false,
            MetadataOutcome::StaleSession,
        ),
        (
            "two format IDs",
            &|| place(FormatId([0x42; 16]), &root, Slot::A),
            false,
            MetadataOutcome::FormatMismatch,
        ),
        (
            "an unread slot B",
            &|| {},
            true,
            MetadataOutcome::SlotUnreadable { slot: Slot::B },
        ),
    ];
    for (case, plant, unread, cold) in rows {
        *store.borrow_mut() = clean.clone();
        plant();
        let before = store.borrow().clone();
        let (warm, cold_root, reads, wrote) = rooted_under(&store, (named, layout), under, unread);
        assert_eq!(
            (warm, wrote),
            (MetadataOutcome::Open, 0),
            "{case}: the pair passes the warm gate and the load opens"
        );
        assert_eq!(reads, [(0, 4096), (4096, 4096)], "{case}");
        assert!(*store.borrow() == before, "{case}: the media is unchanged");
        let forced = cold_under(&store, under, unread.then_some(0));
        assert_eq!(forced, cold, "{case}: the cold attach over the same bytes");
        assert_eq!(
            cold_root,
            forced == MetadataOutcome::Open,
            "{case}: the stored answer is the cold attach's"
        );
    }
}

#[test]
fn a_cold_root_read_refused_for_good_at_submit_stores_false_and_the_load_ends_with_its_refusal() {
    use super::super::super::device::{BlockWrite, RefusalReason, SubmitRefusal};
    use super::super::super::volume_fixture::OneBlock;
    let _facts = OneBlock::hold(BlockWrite::Sealed);
    let (store, _, named, layout, session, _) = checkpointed(3);
    plant_suffix(&store, &layout, 0, &[Box::new([0xA5; UNIT_LEN])]);
    let damaged = Suffix {
        session,
        start: 0,
        certified: 1,
        end: 1,
    };
    relaunch_sourced(
        &store,
        1,
        naming(named, layout, vec![damaged]),
        |storage, volume, control| {
            for _ in 0..128 {
                if volume.metadata.refused.is_some() {
                    break;
                }
                super::tests::tick(volume, control);
            }
            assert!(
                volume.metadata.refused.is_some(),
                "premise: the refused load awaits the cold root reads"
            );
            assert_eq!(volume.metadata_outcome(), MetadataOutcome::Bootstrapping);
            control.refuse_next(SubmitRefusal {
                reason: RefusalReason::InvalidRange,
                code: None,
            });
            load(volume, control);
            assert_eq!(
                volume.report.metadata_refused, 1,
                "the first cold root read's submit was refused"
            );
            assert_eq!(
                volume.metadata_outcome(),
                MetadataOutcome::Unloadable(LoadRefusal::StaleWrite)
            );
            assert_eq!(resident(storage), 0, "the refused load installs nothing");
            assert_eq!(
                root_reads(control),
                root_probes(volume),
                "the refused read ends the root reads"
            );
            assert!(!volume.recovery_report().warm.cold_root);
            assert_eq!(writes(control), 0);
        },
    );
}

fn tight_share() -> Storage<TestPlatform> {
    storage_with(|volume| {
        volume.metadata_commands = 2;
        volume.recovery.jobs = (super::super::super::checkpoint::WINDOWS + 1) as u32;
        volume.recovery.adopt = volume.recovery.jobs;
        volume.recovery.io = super::super::super::recovery::HostShare {
            bytes: 2 * IO_UNIT as u64,
            interval: 10,
            owners: 1,
        };
    })
}

fn damaged_suffix(store: &Media, layout: &Layout, session: u64) -> Suffix {
    plant_suffix(store, layout, 0, &[Box::new([0xA5; UNIT_LEN])]);
    Suffix {
        session,
        start: 0,
        certified: 1,
        end: 1,
    }
}

fn cold_root_read_ticks(ignore_share: bool) -> Result<Vec<u64>, String> {
    use super::super::super::device::BlockWrite;
    use super::super::super::recovery::io_share::IGNORE;
    use super::super::super::volume_fixture::OneBlock;
    let _facts = OneBlock::hold(BlockWrite::Sealed);
    let (store, _, named, layout, session, _) = checkpointed(3);
    let damaged = damaged_suffix(&store, &layout, session);
    let source = naming(named, layout, vec![damaged]);
    IGNORE.with(|plant| plant.set(ignore_share));
    let ticks = relaunch_sourced_on(tight_share(), &store, 2, source, |_, volume, control| {
        let (mut ticks, mut staged) = (Vec::new(), 0u64);
        for now in 1..=2_000u64 {
            if !volume.readiness().initializing() {
                break;
            }
            control.tick(64);
            let _ = volume.poll_storage(now, &mut Vec::with_capacity(16));
            if let Some((ran, released)) = volume
                .metadata
                .helpers
                .as_mut()
                .and_then(|helpers| helpers.parked())
            {
                released.extend(ran.drain(..));
            }
            let waiting = volume.metadata.refused.is_some()
                && volume.metadata.commands[super::super::metadata::ROOT]
                    .as_ref()
                    .is_some_and(|command| command.buffer.is_some());
            staged += u64::from(waiting);
            ticks.extend((ticks.len()..root_reads(control).len()).map(|_| now));
        }
        let stale = MetadataOutcome::Unloadable(LoadRefusal::StaleWrite);
        if volume.metadata_outcome() != stale {
            return Err(format!("{:?}", volume.metadata_outcome()));
        }
        if !volume.recovery_report().warm.cold_root {
            return Err("the cold decision refused".to_owned());
        }
        let report = volume.recovery_report();
        if !ignore_share && (report.io_peak_bytes > 2 * IO_UNIT as u64 || staged == 0) {
            return Err(format!("{staged} staged ticks, {report:?}"));
        }
        Ok(ticks)
    });
    IGNORE.with(|plant| plant.set(false));
    ticks
}

#[test]
fn behind_a_refusal_each_cold_root_read_waits_for_its_charge_of_the_recovery_io_share() {
    const DRAIN: u64 = 5;
    let ticks = cold_root_read_ticks(false).expect("the refused load ends with its cold answer");
    assert_eq!(
        ticks.len(),
        11,
        "the gate's two root reads, the cold decision's five, a second read of each candidate and the confirming read"
    );
    let spaced = |ticks: &[u64]| ticks.windows(2).all(|pair| pair[1] - pair[0] >= DRAIN);
    assert!(
        spaced(&ticks[2..]),
        "each cold root read, the two nominal reads among them, follows the read before it by one unit's drain: {ticks:?}"
    );
    assert!(
        ticks[2] - ticks[1] >= DRAIN,
        "the first cold root read is charged behind the load's reads: {ticks:?}"
    );
    let ignored = cold_root_read_ticks(true).expect("the same load with the share ignored");
    assert_eq!(ignored.len(), 11);
    assert!(
        !spaced(&ignored[2..]),
        "with the share ignored the cold root reads follow each other at once: {ignored:?}"
    );
}

#[test]
fn a_cold_root_read_the_device_turns_away_returns_its_charge_to_the_recovery_io_share() {
    use super::super::super::device::{BlockWrite, RefusalReason, SubmitRefusal};
    use super::super::super::recovery::IoClass;
    use super::super::super::volume_fixture::OneBlock;
    let _facts = OneBlock::hold(BlockWrite::Sealed);
    let (store, _, named, layout, session, _) = checkpointed(3);
    let damaged = damaged_suffix(&store, &layout, session);
    let source = naming(named, layout, vec![damaged]);
    relaunch_sourced_on(tight_share(), &store, 2, source, |_, volume, control| {
        let mut now = 0;
        while volume.metadata.refused.is_none() && now < 2_000 {
            now += 1;
            control.tick(64);
            let _ = volume.poll_storage(now, &mut Vec::with_capacity(16));
            if let Some((ran, released)) = volume
                .metadata
                .helpers
                .as_mut()
                .and_then(|helpers| helpers.parked())
            {
                released.extend(ran.drain(..));
            }
        }
        assert!(volume.metadata.refused.is_some(), "premise: {now}");
        now += 100;
        let before = volume.report.metadata_refused;
        control.refuse_next(SubmitRefusal {
            reason: RefusalReason::InvalidRange,
            code: None,
        });
        for _ in 0..8 {
            if volume.report.metadata_refused != before {
                break;
            }
            control.tick(64);
            let _ = volume.poll_storage(now, &mut Vec::with_capacity(16));
        }
        assert_eq!(
            volume.report.metadata_refused,
            before + 1,
            "the device turned a cold root read away at tick {now}"
        );
        assert_eq!(
            volume.metadata_outcome(),
            MetadataOutcome::Unloadable(LoadRefusal::StaleWrite)
        );
        assert!(!volume.recovery_report().warm.cold_root);
        let (share, _) = volume.recovery_io();
        assert!(
            share.admit(now, IO_UNIT as u64, IoClass::Bulk),
            "the bucket's one unit of bulk room is free again at the same tick"
        );
    });
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum Cut {
    Close,
    Gone,
    Withdraw,
    Health,
    Expire,
}

fn cut_behind_a_refusal(
    cut: Cut,
    cold_reads: usize,
    failing: bool,
) -> (MetadataOutcome, bool, usize, usize) {
    use super::super::super::device::BlockWrite;
    use super::super::super::volume_fixture::OneBlock;
    let _facts = OneBlock::hold(BlockWrite::Sealed);
    let (store, _, named, layout, session, _) = checkpointed(3);
    let damaged = damaged_suffix(&store, &layout, session);
    let source = naming(named, layout, vec![damaged]);
    relaunch_sourced(&store, 1, source, |_, volume, control| {
        for _ in 0..256 {
            if root_reads(control).len() == 2 + cold_reads {
                break;
            }
            super::tests::tick(volume, control);
        }
        assert_eq!(
            (root_reads(control).len(), volume.metadata.refused.is_some()),
            (2 + cold_reads, true),
            "premise: {cut:?}: the cold root read is in flight behind the refusal"
        );
        assert!(
            volume.metadata.commands[super::super::metadata::ROOT].is_some(),
            "premise: {cut:?}: the root cell holds the read"
        );
        match cut {
            Cut::Close => _ = volume.close(),
            Cut::Gone => control.set_gone(),
            Cut::Withdraw => {
                use crate::failover::serving::{Cause, Event};
                let _ = volume.authority_event(Event::Withdraw(Cause::Planned));
            }
            Cut::Health => _ = volume.storage.withdraw(),
            Cut::Expire => {
                use crate::failover::serving::Event;
                let _ = volume.authority_event(Event::Expire { now: 0 });
            }
        }
        if failing {
            use super::super::super::device::DeviceStatus;
            use super::super::super::device::sim::Fault;
            let reads = submitted(control, Operation::Read);
            let &(token, _) = reads.last().expect("the read in flight");
            control.fault(token, Fault::Status(DeviceStatus::Kernel(-5)));
        }
        for _ in 0..32 {
            super::tests::tick(volume, control);
        }
        (
            volume.metadata_outcome(),
            volume.recovery_report().warm.cold_root,
            root_reads(control).len(),
            writes(control),
        )
    })
}

#[test]
fn a_stop_or_a_device_loss_with_a_cold_root_read_in_flight_ends_the_refused_load_held() {
    use crate::failover::serving::State as Serving;
    use crate::host::fallback::{Account, Held, Verdict, decide};
    let rows = [
        (Cut::Close, false, &[1, 2, 5, 7][..]),
        (Cut::Gone, false, &[1, 2, 4, 5, 7][..]),
        (Cut::Withdraw, false, &[1, 2, 4, 5, 7][..]),
        (Cut::Health, false, &[1, 2, 4, 5, 7][..]),
        (Cut::Health, true, &[1, 3, 5, 7][..]),
    ];
    let mut answered = Vec::new();
    for (cut, failing, in_flight) in rows {
        for &cold_reads in in_flight {
            let case =
                format!("{cut:?} with cold root read {cold_reads} in flight, failing {failing}");
            let (outcome, cold_root, reads, wrote) = cut_behind_a_refusal(cut, cold_reads, failing);
            assert_eq!((reads, wrote), (2 + cold_reads, 0), "{case}");
            let account = Account {
                outcome,
                cause: Some(super::super::super::LoadCause::Saved),
                unread_units: 0,
                failed_read: false,
                unread_blocks: 0,
                authority: Serving::Serving,
                identity: true,
                covered: true,
                cold_root,
                spent: false,
            };
            if matches!(outcome, MetadataOutcome::Unloadable(_))
                || cold_root
                || decide(&account) != Verdict::Hold(Held::Outcome)
            {
                answered.push((case, outcome, cold_root));
            }
        }
    }
    assert_eq!(
        answered,
        Vec::new(),
        "each cut ends with no refusal as its outcome and no cold answer"
    );
}

#[derive(Debug, Clone, Copy, PartialEq)]
enum Confirmed {
    Whole,
    Failed,
    Short,
    Stalled,
    Latched,
    LatchedAtPick,
    Clocked(usize),
    Cut(Cut),
}

fn confirming_read_ends(ending: Confirmed) -> (MetadataOutcome, bool, bool, State) {
    use super::super::super::device::sim::Fault;
    use super::super::super::device::{BlockWrite, DeviceStatus};
    use super::super::super::volume_fixture::OneBlock;
    let _facts = OneBlock::hold(BlockWrite::Sealed);
    let (store, _, named, layout, session, _) = checkpointed(3);
    let damaged = damaged_suffix(&store, &layout, session);
    let source = naming(named, layout, vec![damaged]);
    relaunch_sourced(&store, 1, source, |_, volume, control| {
        for _ in 0..512 {
            let reads = root_reads(control).len();
            if reads == 11 {
                break;
            }
            if reads == 10 && ending == Confirmed::Latched {
                control.latch_gone_at_accept();
            }
            super::tests::tick(volume, control);
        }
        let reads = submitted(control, Operation::Read);
        let &(token, start) = reads.last().expect("a read");
        assert_eq!(
            (root_reads(control).len(), start, control.pending()),
            (11, 0, 1),
            "premise: {ending:?}: the device holds the confirming read of slot A's first block"
        );
        let halted = volume.readiness();
        assert_eq!(
            (halted, volume.is_lost()),
            match ending {
                Confirmed::Latched => (State::Withheld, true),
                _ => (State::Loading, false),
            },
            "{ending:?}: a loss latched at the accepted submit halts the volume on that tick"
        );
        let readings = Rc::new(std::cell::Cell::new(0));
        match ending {
            Confirmed::Whole | Confirmed::Latched => {}
            Confirmed::LatchedAtPick => control.latch_gone_at_pick(),
            Confirmed::Clocked(at) => {
                use super::super::gate_fixture::{Latching, ZeroClock};
                let delivered = control.delivered(Operation::Read) + 1;
                let inner = std::mem::replace(&mut volume.authority.clock, Box::new(ZeroClock));
                volume.authority.clock = Box::new(Latching {
                    inner,
                    control: control.clone(),
                    armed: Rc::new(std::cell::Cell::new(Some((delivered, at)))),
                    readings: Rc::clone(&readings),
                });
            }
            Confirmed::Failed => control.fault(token, Fault::Status(DeviceStatus::Kernel(-5))),
            Confirmed::Short => control.fault(token, Fault::Status(DeviceStatus::Kernel(2048))),
            Confirmed::Stalled => control.hold(token),
            Confirmed::Cut(Cut::Close) => _ = volume.close(),
            Confirmed::Cut(Cut::Gone) => control.set_gone(),
            Confirmed::Cut(Cut::Withdraw) => {
                use crate::failover::serving::{Cause, Event};
                let _ = volume.authority_event(Event::Withdraw(Cause::Planned));
            }
            Confirmed::Cut(Cut::Health) => _ = volume.storage.withdraw(),
            Confirmed::Cut(Cut::Expire) => {
                use crate::failover::serving::Event;
                let _ = volume.authority_event(Event::Expire { now: 0 });
            }
        }
        for _ in 0..32 {
            super::tests::tick(volume, control);
        }
        assert_eq!(
            (root_reads(control).len(), writes(control)),
            (11, 0),
            "{ending:?}: the confirming read is the last root command and nothing is written"
        );
        if let Confirmed::Clocked(at) = ending {
            assert!(
                readings.get() >= at.max(3),
                "premise: {ending:?}: {} readings behind the confirming read's delivery",
                readings.get()
            );
        }
        (
            volume.metadata_outcome(),
            volume.recovery_report().warm.cold_root,
            volume.is_lost(),
            volume.readiness(),
        )
    })
}

#[test]
fn the_cold_answer_permits_only_behind_the_confirming_reads_whole_completion() {
    let refused = MetadataOutcome::Unloadable(LoadRefusal::StaleWrite);
    let unanswered = MetadataOutcome::Bootstrapping;
    let rows = [
        (Confirmed::Whole, (refused, true, false, State::Withheld)),
        (Confirmed::Failed, (refused, false, false, State::Withheld)),
        (Confirmed::Short, (refused, false, false, State::Withheld)),
        (
            Confirmed::Stalled,
            (unanswered, false, false, State::Loading),
        ),
        (
            Confirmed::Latched,
            (unanswered, false, true, State::Withheld),
        ),
        (
            Confirmed::LatchedAtPick,
            (unanswered, false, true, State::Withheld),
        ),
        (
            Confirmed::Cut(Cut::Gone),
            (unanswered, false, true, State::Withheld),
        ),
        (
            Confirmed::Cut(Cut::Close),
            (unanswered, false, false, State::Closed),
        ),
        (
            Confirmed::Cut(Cut::Withdraw),
            (unanswered, false, false, State::Withheld),
        ),
        (
            Confirmed::Cut(Cut::Health),
            (unanswered, false, false, State::Withheld),
        ),
        (
            Confirmed::Cut(Cut::Expire),
            (unanswered, false, false, State::Withheld),
        ),
    ];
    let ended: Vec<_> = (rows.iter())
        .map(|&(ending, _)| (ending, confirming_read_ends(ending)))
        .collect();
    assert_eq!(
        ended,
        rows.to_vec(),
        "(outcome, cold answer, volume lost, readiness)"
    );
}

#[test]
fn a_loss_the_serving_clock_latches_at_the_confirmations_authority_sample_stores_no_answer() {
    let refused = MetadataOutcome::Unloadable(LoadRefusal::StaleWrite);
    let unanswered = MetadataOutcome::Bootstrapping;
    let rows = [
        (
            Confirmed::Clocked(0),
            (refused, true, false, State::Withheld),
        ),
        (
            Confirmed::Clocked(1),
            (unanswered, false, true, State::Withheld),
        ),
        (
            Confirmed::Clocked(2),
            (unanswered, false, true, State::Withheld),
        ),
        (
            Confirmed::Clocked(3),
            (refused, false, true, State::Withheld),
        ),
    ];
    let ended: Vec<_> = (rows.iter())
        .map(|&(ending, _)| (ending, confirming_read_ends(ending)))
        .collect();
    assert_eq!(
        ended,
        rows.to_vec(),
        "(outcome, cold answer, volume lost, readiness) by the reading behind the confirming read's delivery that latches the loss: the deadline sample ahead of the terminal, the confirmation's authority sample, the first reading behind the stored answer"
    );
}

#[test]
fn a_device_loss_seen_behind_a_stored_cold_answer_clears_the_answer() {
    use super::super::super::device::{BlockWrite, RefusalReason, SubmitRefusal};
    use super::super::super::volume_fixture::OneBlock;
    let _facts = OneBlock::hold(BlockWrite::Sealed);
    for at_submit in [false, true] {
        let (store, _, named, layout, session, _) = checkpointed(3);
        let damaged = damaged_suffix(&store, &layout, session);
        let source = naming(named, layout, vec![damaged]);
        relaunch_sourced(&store, 1, source, |_, volume, control| {
            let refused = MetadataOutcome::Unloadable(LoadRefusal::StaleWrite);
            for _ in 0..512 {
                if volume.metadata_outcome() != MetadataOutcome::Bootstrapping {
                    break;
                }
                super::tests::tick(volume, control);
            }
            assert_eq!(volume.metadata_outcome(), refused);
            assert!(
                volume.recovery_report().warm.cold_root,
                "premise: the answer"
            );
            assert_eq!(root_reads(control).len(), 11, "premise");
            if at_submit {
                control.refuse_next(SubmitRefusal {
                    reason: RefusalReason::DeviceGone,
                    code: None,
                });
                let buffer = (volume.arena)
                    .acquire(crate::storage::PoolKind::Maintenance)
                    .expect("a maintenance buffer");
                let block = crate::storage::DeviceRange::new(0, 4096).unwrap();
                let rejected = volume.table.submit_read(buffer, block).unwrap_err();
                assert_eq!(
                    rejected.refusal,
                    crate::storage::Refusal::Device(SubmitRefusal {
                        reason: RefusalReason::DeviceGone,
                        code: None,
                    }),
                    "the submit meets the loss"
                );
                assert_eq!(
                    volume.table.report().admission,
                    crate::storage::Admission::Lost,
                    "the table is lost ahead of the tick"
                );
            } else {
                control.set_gone();
            }
            super::tests::tick(volume, control);
            assert!(
                volume.is_lost(),
                "at a submit {at_submit}: the next poll reads the loss"
            );
            assert_eq!(volume.metadata_outcome(), refused);
            assert!(
                !volume.recovery_report().warm.cold_root,
                "at a submit {at_submit}: the lost volume's report holds no cold answer"
            );
        });
    }
}

/// Under `Labeled::Committed`, `Labeled::Pending` or `Labeled::Unlabeled`, a sealed warm attach whose two nominal slots
/// are invalid reads slot A at its recorded unit. When both nominal slots and all slot B
/// candidates are blank, the attach returns `MetadataOutcome::BlankDevice` for `Labeled::Committed` and
/// `MetadataOutcome::OtherDevice` for the other two. A whole 8192-byte root at either slot ends the attach with the
/// cold attach's validation refusal, and a failed candidate read yields `MetadataOutcome::SlotUnreadable { slot:
/// Slot::B }`. On refusal, the attach leaves the medium unwritten.
#[test]
fn a_sealed_warm_attach_under_a_label_reads_the_wider_roots_before_it_reads_two_invalid_slots_as_blank()
 {
    use super::super::super::device::BlockWrite;
    use super::super::super::recovery::{Labeled, Slot};
    use super::super::super::volume_fixture::OneBlock;
    use super::super::sealed_older_root_tests::{ADMITTED, REFUSED, older_root};
    use super::super::sealed_sim_tests::{refusals, wide_root};
    let _facts = OneBlock::hold(BlockWrite::Sealed);
    let (store, _, named, layout, _, _) = checkpointed(3);
    let own = relaunch_sourced(
        &store,
        1,
        naming(named, layout, Vec::new()),
        |_, volume, control| {
            load(volume, control);
            assert_eq!(volume.metadata_outcome(), MetadataOutcome::Open);
            volume.format_id().expect("the medium's format")
        },
    );
    let nominal = vec![(0, 4096), (4096, 4096)];
    let attach = |store: &Media, label: Labeled, fault: Option<u64>| {
        labeled_attach(store, label, (named, layout), fault.map(|at| (at, 0)))
    };
    assert_eq!(
        attach(&store, Labeled::Committed(own), None),
        (MetadataOutcome::Open, nominal.clone()),
        "a valid pair whose load opens takes the gate's two reads alone"
    );
    let headed = media(super::super::super::volume_fixture::MEDIA);
    headed.borrow_mut().copy_from_slice(&store.borrow());
    headed.borrow_mut()[..4096].copy_from_slice(&wide_root(8192, false, Slot::A)[..4096]);
    assert_eq!(
        attach(&headed, Labeled::Committed(own), None),
        (MetadataOutcome::Open, [&nominal[..], &[(0, 4096)]].concat()),
        "a slot A header of a longer unit beside the valid slot B opens behind a second read of slot A"
    );
    let blank = |store: &Media| {
        let blank = media(super::super::super::volume_fixture::MEDIA);
        blank.borrow_mut().copy_from_slice(&store.borrow());
        blank.borrow_mut()[..root_area() as usize].fill(0);
        blank
    };
    let scanned: Vec<(u64, u32)> = [0, 4096, 8192, 12_288, 16_384].map(|at| (at, 4096)).into();
    let labels = [
        Labeled::Committed(own),
        Labeled::Pending(own),
        Labeled::Unlabeled,
    ];
    let zeroed = blank(&store);
    for label in labels {
        let ended = match label {
            Labeled::Committed(_) => MetadataOutcome::BlankDevice,
            _ => MetadataOutcome::OtherDevice,
        };
        let reads = match label {
            Labeled::Committed(_) => [&scanned[..], &scanned[..]].concat(),
            _ => scanned.clone(),
        };
        assert_eq!(
            attach(&zeroed, label, None),
            (ended, reads),
            "{label:?}: blank, and a committed label reads each block a second time"
        );
        assert_eq!(
            attach(&zeroed, label, Some(12_288)),
            (
                MetadataOutcome::SlotUnreadable { slot: Slot::B },
                scanned[..4].to_vec()
            ),
            "{label:?}: a failed candidate read stops the scan"
        );
        assert_eq!(
            refused_attach(&zeroed, label, (named, layout), 8192),
            (
                MetadataOutcome::SlotUnreadable { slot: Slot::B },
                scanned[..3].to_vec()
            ),
            "{label:?}: a candidate read the device refuses for good at submit"
        );
    }
    for other_version in [false, true] {
        let at_a = blank(&store);
        at_a.borrow_mut()[..8192].copy_from_slice(&wide_root(8192, other_version, Slot::A));
        let at_b = blank(&store);
        at_b.borrow_mut()[8192..16_384].copy_from_slice(&wide_root(8192, other_version, Slot::B));
        let longer_a = blank(&store);
        longer_a.borrow_mut()[..12_288].copy_from_slice(&wide_root(12_288, other_version, Slot::A));
        let cases = [
            (&at_a, Slot::A, [0, 4096, 8192].as_slice()),
            (&longer_a, Slot::A, [0, 4096, 8192, 12_288].as_slice()),
            (&at_b, Slot::B, [0, 4096, 8192, 12_288].as_slice()),
        ];
        for (medium, slot, reads) in cases {
            let before = medium.borrow().clone();
            let reads: Vec<(u64, u32)> = reads.iter().map(|&at| (at, 4096)).collect();
            for label in labels {
                assert_eq!(
                    attach(medium, label, None),
                    (refusals(other_version, slot), reads.clone()),
                    "{label:?}: a whole root at slot {slot:?}, another version {other_version}"
                );
            }
            assert!(*medium.borrow() == before, "the medium is unchanged");
        }
        for label in labels {
            assert_eq!(
                refused_attach(&longer_a, label, (named, layout), 4096),
                (
                    MetadataOutcome::SlotUnreadable { slot: Slot::A },
                    nominal.clone()
                ),
                "{label:?}: the wider slot A piece refused for good at submit stops the probes, another version {other_version}"
            );
            assert_eq!(
                refused_attach(&at_a, label, (named, layout), 4096),
                (
                    MetadataOutcome::SlotUnreadable { slot: Slot::B },
                    nominal.clone()
                ),
                "{label:?}: the wider layout's slot B read refused for good at submit behind a slot A that the nominal reads verified, another version {other_version}"
            );
            assert_eq!(
                refused_attach(&at_b, label, (named, layout), 8192),
                (
                    MetadataOutcome::SlotUnreadable { slot: Slot::B },
                    scanned[..3].to_vec()
                ),
                "{label:?}: the continuation candidate refused for good at submit stops the probes, another version {other_version}"
            );
        }
        for label in labels {
            for (medium, root) in [(&at_a, "an 8192-byte"), (&longer_a, "a 12,288-byte")] {
                assert_eq!(
                    labeled_attach(medium, label, (named, layout), Some((4096, 0))),
                    (
                        MetadataOutcome::SlotUnreadable { slot: Slot::B },
                        nominal.clone()
                    ),
                    "{label:?}: a failed nominal slot B read behind the header of {root} slot A root stops the probes at the two nominal reads, another version {other_version}"
                );
                assert_eq!(
                    refused_attach(medium, label, (named, layout), 0),
                    (
                        MetadataOutcome::SlotUnreadable { slot: Slot::B },
                        vec![(0, 4096)]
                    ),
                    "{label:?}: a nominal slot B read refused for good at submit behind the header of {root} slot A root stops the probes at the nominal slot A read, another version {other_version}"
                );
            }
            assert_eq!(
                labeled_attach(&longer_a, label, (named, layout), Some((8192, 0))),
                (
                    MetadataOutcome::SlotUnreadable { slot: Slot::A },
                    vec![(0, 4096), (4096, 4096), (8192, 4096)]
                ),
                "{label:?}: a failed wider slot A piece stops the probes, another version {other_version}"
            );
            assert_eq!(
                labeled_attach(&at_a, label, (named, layout), Some((8192, 0))),
                (
                    MetadataOutcome::SlotUnreadable { slot: Slot::B },
                    vec![(0, 4096), (4096, 4096), (8192, 4096)]
                ),
                "{label:?}: a failed slot B read of the wider layout behind its verified slot A stops the probes, another version {other_version}"
            );
            assert_eq!(
                labeled_attach(&at_b, label, (named, layout), Some((12_288, 0))),
                (
                    MetadataOutcome::SlotUnreadable { slot: Slot::B },
                    scanned[..4].to_vec()
                ),
                "{label:?}: a failed continuation of a candidate stops the probes, another version {other_version}"
            );
        }
        let both = blank(&store);
        both.borrow_mut()[..8192].copy_from_slice(&at_a.borrow()[..8192]);
        both.borrow_mut()[8192..16_384].copy_from_slice(&at_b.borrow()[8192..16_384]);
        for label in labels {
            assert_eq!(
                labeled_attach(&both, label, (named, layout), Some((12_288, 0))),
                (
                    MetadataOutcome::SlotUnreadable { slot: Slot::B },
                    vec![(0, 4096), (4096, 4096), (8192, 4096), (12_288, 4096)]
                ),
                "{label:?}: a failed continuation of the wider slot B behind its verified slot A stops the probes, another version {other_version}"
            );
        }
        let mut torn = wide_root(8192, other_version, Slot::A);
        torn[5000] ^= 1;
        let torn_a = blank(&store);
        torn_a.borrow_mut()[..8192].copy_from_slice(&torn);
        let beside_b = blank(&store);
        beside_b.borrow_mut()[..8192].copy_from_slice(&torn);
        beside_b.borrow_mut()[8192..16_384].copy_from_slice(&wide_root(
            8192,
            other_version,
            Slot::B,
        ));
        let after_torn: Vec<(u64, u32)> =
            [0, 4096, 8192, 12_288, 16_384].map(|at| (at, 4096)).into();
        for label in labels {
            let ended = match label {
                Labeled::Committed(_) => MetadataOutcome::SlotUnreadable { slot: Slot::A },
                _ => MetadataOutcome::OtherDevice,
            };
            assert_eq!(
                attach(&torn_a, label, None),
                (ended, after_torn.clone()),
                "{label:?}: a torn wider slot A with no candidate root, another version {other_version}"
            );
            assert_eq!(
                attach(&beside_b, label, None),
                (refusals(other_version, Slot::B), after_torn[..4].to_vec()),
                "{label:?}: a whole candidate root behind a torn wider slot A, another version {other_version}"
            );
        }
        assert_eq!(
            attach(&at_b, Labeled::Shared, None),
            (MetadataOutcome::Open, nominal.clone()),
            "the shared label keeps its two nominal reads at the gate, and the load opens on them"
        );
    }
    let traced = |medium: &Media, label: Labeled| {
        let before = medium.borrow().clone();
        let seen = relaunched_under(
            sourced(),
            (medium, 1, false),
            label,
            naming(named, layout, Vec::new()),
            |storage, volume, control| {
                for _ in 0..1024 {
                    if !volume.readiness().initializing() {
                        break;
                    }
                    super::tests::tick(volume, control);
                }
                let reads = device_reads(control);
                assert_eq!(
                    control.capture().accepted,
                    reads.len() as u64,
                    "{label:?}: every command the device accepted is a read"
                );
                assert_eq!(writes(control), 0, "{label:?}: no write");
                (volume.metadata_outcome(), resident(storage), reads)
            },
        );
        assert!(
            *medium.borrow() == before,
            "{label:?}: the medium is unchanged"
        );
        seen
    };
    let image = |heads: &[(usize, u32, bool, Slot)], damaged: Option<usize>| {
        let medium = blank(&store);
        for &(at, unit, other_version, slot) in heads {
            let head = older_root(unit, other_version, slot);
            medium.borrow_mut()[at..at + 4096].copy_from_slice(&head[..4096]);
        }
        if let Some(at) = damaged {
            medium.borrow_mut()[at] = 0xA5;
        }
        medium
    };
    let pieces = |from: u64, to: u64| (from / 4096..to / 4096).map(|piece| piece * 4096);
    let starts = |parts: &[&[u64]]| -> Vec<(u64, u32)> {
        parts.concat().into_iter().map(|at| (at, 4096)).collect()
    };
    let later = |unit: u64| pieces(8192, unit).collect::<Vec<u64>>();
    let slot_b = pieces(20_480, 40_960).collect::<Vec<u64>>();
    let (probes, scan) = ([0, 4096], [8192, 12_288, 16_384]);
    let mismatch = Some(MetadataOutcome::FormatMismatch);
    let through_b = image(&[(0, ADMITTED, false, Slot::A)], None);
    let (from, to) = (ADMITTED as usize, 2 * ADMITTED as usize);
    through_b.borrow_mut()[from..to].copy_from_slice(&older_root(ADMITTED, true, Slot::B));
    let slot_b_whole = pieces(262_144, 524_288).collect::<Vec<u64>>();
    let rows = [
        (
            "a slot A that records 36,864 bytes and verifies",
            image(&[(0, 36_864, false, Slot::A)], None),
            mismatch,
            starts(&[&probes, &later(36_864), &[36_864]]),
        ),
        (
            "a slot A of another version that records 36,864 bytes and verifies",
            image(&[(0, 36_864, true, Slot::A)], None),
            Some(refusals(true, Slot::A)),
            starts(&[&probes, &later(36_864), &[36_864]]),
        ),
        (
            "a slot A header that records 36,864 bytes over a failed crc32c",
            image(&[(0, 36_864, false, Slot::A)], Some(20_000)),
            None,
            starts(&[&probes, &later(36_864), &scan, &[36_864]]),
        ),
        (
            "a slot A that records 32,768 bytes and verifies",
            image(&[(0, 32_768, false, Slot::A)], None),
            mismatch,
            starts(&[&probes, &later(32_768), &[32_768]]),
        ),
        (
            "a slot A header that records 32,768 bytes over a failed crc32c",
            image(&[(0, 32_768, false, Slot::A)], Some(20_000)),
            None,
            starts(&[&probes, &later(32_768), &scan, &[32_768]]),
        ),
        (
            "a slot A that records 20,480 bytes and verifies, beside a blank block at byte 20,480",
            image(&[(0, 20_480, false, Slot::A)], None),
            mismatch,
            starts(&[&probes, &later(20_480), &[20_480]]),
        ),
        (
            "a slot A that records 20,480 bytes and verifies, beside a header at byte 20,480 that records 24,576 bytes",
            image(
                &[
                    (0, 20_480, false, Slot::A),
                    (20_480, 24_576, false, Slot::B),
                ],
                None,
            ),
            mismatch,
            starts(&[&probes, &later(20_480), &[20_480]]),
        ),
        (
            "a slot A header that records 20,480 bytes over a failed crc32c, beside a header at byte 20,480 that records 24,576 bytes",
            image(
                &[
                    (0, 20_480, false, Slot::A),
                    (20_480, 24_576, false, Slot::B),
                ],
                Some(10_000),
            ),
            None,
            starts(&[&probes, &later(20_480), &scan, &[20_480]]),
        ),
        (
            "a slot A that records 20,480 bytes and verifies, beside a header of that unit at byte 20,480",
            image(
                &[
                    (0, 20_480, false, Slot::A),
                    (20_480, 20_480, false, Slot::B),
                ],
                None,
            ),
            mismatch,
            starts(&[&probes, &later(20_480), &slot_b]),
        ),
        (
            "a slot A header that records 20,480 bytes over a failed crc32c, beside a header of that unit at byte 20,480",
            image(
                &[
                    (0, 20_480, false, Slot::A),
                    (20_480, 20_480, false, Slot::B),
                ],
                Some(10_000),
            ),
            None,
            starts(&[&probes, &later(20_480), &scan, &slot_b]),
        ),
        (
            "a slot A header that records 262,144 bytes over the medium's bytes",
            image(&[(0, ADMITTED, false, Slot::A)], None),
            None,
            starts(&[&probes, &later(262_144), &scan, &[262_144]]),
        ),
        (
            "a slot A header that records 262,144 bytes over a failed crc32c, beside a whole slot B of another version at byte 262,144",
            through_b,
            Some(refusals(true, Slot::B)),
            starts(&[&probes, &later(262_144), &scan, &slot_b_whole]),
        ),
        (
            "a slot A header that records 266,240 bytes",
            image(&[(0, REFUSED, false, Slot::A)], None),
            None,
            starts(&[&probes, &scan]),
        ),
    ];
    let activation = 32_768..36_864;
    let over = |reads: &[(u64, u32)]| -> Vec<(u64, u32)> {
        (reads.iter().copied())
            .filter(|&(start, len)| {
                start < activation.end && start + u64::from(len) > activation.start
            })
            .collect()
    };
    let loaded = traced(&store, Labeled::Shared);
    assert_eq!(
        loaded,
        (
            MetadataOutcome::Open,
            3,
            starts(&[&probes, &[36_864, 40_960]])
        ),
        "the shared label loads the medium with the two nominal probes and the named slot's two units"
    );
    assert_eq!(
        over(&loaded.2),
        Vec::new(),
        "the shared label's load reads no byte of the activation unit"
    );
    for (case, medium, ended, reads) in rows {
        for label in labels {
            let ended = ended.unwrap_or(match label {
                Labeled::Committed(_) => MetadataOutcome::SlotUnreadable { slot: Slot::A },
                _ => MetadataOutcome::OtherDevice,
            });
            assert_eq!(
                traced(&medium, label),
                (ended, 0, reads.clone()),
                "{label:?}: {case}"
            );
        }
        assert_eq!(
            traced(&medium, Labeled::Shared),
            loaded,
            "the shared label: {case}"
        );
    }
}

#[test]
fn a_sealed_warm_attach_under_a_label_reads_a_damaged_version_slot_as_invalid_and_loads_only_beside_its_label_s_root()
 {
    use super::super::super::device::BlockWrite;
    use super::super::super::recovery::{FormatId, Labeled, Slot};
    use super::super::super::volume_fixture::OneBlock;
    use super::super::sealed_sim_tests::{refusals, wide_root};
    let _facts = OneBlock::hold(BlockWrite::Sealed);
    let (store, _, named, layout, _, _) = checkpointed(3);
    let own = relaunch_sourced(
        &store,
        1,
        naming(named, layout, Vec::new()),
        |_, volume, control| {
            load(volume, control);
            assert_eq!(volume.metadata_outcome(), MetadataOutcome::Open);
            volume.format_id().expect("the medium's format")
        },
    );
    let other = FormatId([!own.0[0]; 16]);
    assert_ne!(other, own, "premise: another format ID");
    let planted = |slots: &[usize]| {
        let medium = media(super::super::super::volume_fixture::MEDIA);
        medium.borrow_mut().copy_from_slice(&store.borrow());
        for &at in slots {
            medium.borrow_mut()[at + 8] ^= 0x01;
        }
        medium
    };
    let attach = |medium: &Media, label: Labeled, fault: Option<u64>| {
        labeled_attach(medium, label, (named, layout), fault.map(|at| (at, 0)))
    };
    let nominal = vec![(0, 4096), (4096, 4096)];
    let at_a = planted(&[0]);
    let at_b = planted(&[IO_UNIT]);
    let both = planted(&[0, IO_UNIT]);
    for (medium, peer, name) in [(&at_a, Slot::B, "slot A"), (&at_b, Slot::A, "slot B")] {
        let before = medium.borrow().clone();
        assert_eq!(
            attach(medium, Labeled::Committed(own), None),
            (
                MetadataOutcome::Open,
                [&nominal[..], &[(peer.other().block() * 4096, 4096)]].concat()
            ),
            "a damaged {name} beside a valid root carrying the committed label is read a second time"
        );
        let damaged = MetadataOutcome::SlotUnreadable { slot: peer.other() };
        for (label, ended) in [
            (Labeled::Unlabeled, MetadataOutcome::OtherDevice),
            (Labeled::Pending(own), MetadataOutcome::OtherDevice),
            (Labeled::Committed(other), damaged),
        ] {
            assert_eq!(
                attach(medium, label, None),
                (ended, nominal.clone()),
                "{label:?}: a damaged {name} beside a valid root"
            );
        }
        let unread = match peer {
            Slot::A => 0,
            Slot::B => IO_UNIT as u64,
        };
        for label in [
            Labeled::Committed(own),
            Labeled::Unlabeled,
            Labeled::Pending(own),
        ] {
            assert_eq!(
                attach(medium, label, Some(unread)),
                (
                    MetadataOutcome::SlotUnreadable { slot: peer },
                    nominal.clone()
                ),
                "{label:?}: a damaged {name} beside an unreadable slot"
            );
        }
        assert_eq!(
            attach(medium, Labeled::Shared, None),
            (MetadataOutcome::Open, nominal.clone()),
            "the shared label: a damaged {name} goes on to its load"
        );
        assert!(
            *medium.borrow() == before,
            "{name}: the medium is unchanged"
        );
    }
    let scanned: Vec<(u64, u32)> = [0, 4096, 8192, 12_288, 16_384].map(|at| (at, 4096)).into();
    let wider = planted(&[0, IO_UNIT]);
    wider.borrow_mut()[8192..16_384].copy_from_slice(&wide_root(8192, true, Slot::B));
    let before = (both.borrow().clone(), wider.borrow().clone());
    for label in [
        Labeled::Committed(own),
        Labeled::Pending(own),
        Labeled::Unlabeled,
    ] {
        let ended = match label {
            Labeled::Committed(_) => MetadataOutcome::SlotUnreadable { slot: Slot::A },
            _ => MetadataOutcome::OtherDevice,
        };
        assert_eq!(
            attach(&both, label, None),
            (ended, scanned.clone()),
            "{label:?}: two damaged slots and no wider root"
        );
        assert_eq!(
            attach(&both, label, Some(12_288)),
            (
                MetadataOutcome::SlotUnreadable { slot: Slot::B },
                scanned[..4].to_vec()
            ),
            "{label:?}: two damaged slots and a failed candidate read"
        );
        assert_eq!(
            attach(&wider, label, None),
            (refusals(true, Slot::B), scanned[..4].to_vec()),
            "{label:?}: two damaged slots and a whole root of another version at byte 8192"
        );
    }
    assert_eq!(
        attach(&both, Labeled::Shared, None),
        (MetadataOutcome::Open, nominal),
        "the shared label: two damaged slots keep their two nominal reads at the gate, and the load opens on them"
    );
    assert!(
        (both.borrow().clone(), wider.borrow().clone()) == before,
        "the media are unchanged"
    );
}

/// For sealed roots with different format IDs, `Committed(own)` restores three entries when the `other` root is one generation older than the matching root. It returns `OtherDevice` when the generations match or the `other` root is one generation newer. In all three cases, `Pending(own)` and `Unlabeled` return `FormatMismatch`, while `Shared` restores three entries. Every attach reads both nominal root slots and performs zero writes.
#[test]
fn a_sealed_warm_attach_under_a_committed_label_loads_beside_a_lower_root_of_another_id_and_ends_format_mismatch_at_or_above_it()
 {
    use std::cmp::Ordering;

    use super::super::super::device::BlockWrite;
    use super::super::super::recovery::{FormatId, Labeled, Root, Slot};
    use super::super::super::volume_fixture::{OneBlock, decoded_roots};
    use super::super::sealed_sim_tests::place_sectored_over;
    let _facts = OneBlock::hold(BlockWrite::Sealed);
    let (store, _, named, layout, _, _) = checkpointed(3);
    let slots = super::super::super::recovery::Layout {
        unit: IO_UNIT as u32,
        metadata_units: layout.units,
    };
    let [Some((own, in_a)), Some((in_b_id, in_b))] = decoded_roots(&store, slots) else {
        panic!("premise: the tenure's sealed roots")
    };
    assert_eq!(in_b_id, own, "premise: one format ID");
    let other = FormatId([!own.0[0]; 16]);
    let nominal = vec![(0, 4096), (4096, 4096)];
    let reset = |generation| {
        Root::reset(
            generation,
            crate::storage::TEST_CLOCK.encode(),
            crate::storage::TEST_FEED.encode(),
        )
    };
    let attach = |medium: &Media, label: Labeled| {
        relaunched_under(
            sourced(),
            (medium, 1, false),
            label,
            naming(named, layout, Vec::new()),
            |storage, volume, control| {
                load(volume, control);
                (
                    (
                        volume.metadata_outcome(),
                        resident(storage),
                        writes(control),
                        root_reads(control),
                    ),
                    volume.format_id(),
                )
            },
        )
    };
    for (slot, matching) in [(Slot::A, &in_b), (Slot::B, &in_a)] {
        for order in [Ordering::Less, Ordering::Equal, Ordering::Greater] {
            let root = match order {
                Ordering::Less => reset(matching.generation - 1),
                Ordering::Equal => matching.clone(),
                Ordering::Greater => reset(matching.generation + 1),
            };
            let medium = media(super::super::super::volume_fixture::MEDIA);
            medium.borrow_mut().copy_from_slice(&store.borrow());
            place_sectored_over(&medium, layout.units, other, &root, slot);
            assert_eq!(
                decoded_roots(&medium, slots)[slot.block() as usize],
                Some((other, root)),
                "premise: the planted root decodes under the area's layout"
            );
            let before = medium.borrow().clone();
            let loaded = (MetadataOutcome::Open, 3, 0, nominal.clone());
            let refused = |outcome| (outcome, 0, 0, nominal.clone());
            let committed = match order {
                Ordering::Less => loaded.clone(),
                _ => refused(MetadataOutcome::FormatMismatch),
            };
            let (ended, reported) = attach(&medium, Labeled::Committed(own));
            assert_eq!(ended, committed, "{slot:?} {order:?}: the committed label");
            if order == Ordering::Less {
                assert_eq!(
                    reported,
                    Some(own),
                    "{slot:?}: the open reports the label's format ID"
                );
            }
            for label in [Labeled::Pending(own), Labeled::Unlabeled] {
                assert_eq!(
                    attach(&medium, label).0,
                    refused(MetadataOutcome::FormatMismatch),
                    "{slot:?} {order:?}: {label:?}"
                );
            }
            assert_eq!(
                attach(&medium, Labeled::Shared).0,
                loaded,
                "{slot:?} {order:?}: the shared label"
            );
            assert!(
                *medium.borrow() == before,
                "{slot:?} {order:?}: the medium is unchanged"
            );
        }
    }
}

#[test]
fn a_sealed_warm_attach_under_a_label_reads_an_older_root_above_the_cap_where_the_cold_attach_reads_it()
 {
    use super::super::super::device::BlockWrite;
    use super::super::super::recovery::{Labeled, Slot};
    use super::super::super::volume_fixture::OneBlock;
    use super::super::sealed_older_root_tests::{ADMITTED, older_root, pieces};
    use super::super::sealed_sim_tests::{CANDIDATES, refusals};
    let _facts = OneBlock::hold(BlockWrite::Sealed);
    let (store, _, named, layout, _, _) = checkpointed(3);
    let own = relaunch_sourced(
        &store,
        1,
        naming(named, layout, Vec::new()),
        |_, volume, control| {
            load(volume, control);
            volume.format_id().expect("the medium's format")
        },
    );
    let over = |root: &[u8]| {
        let medium = media(super::super::super::volume_fixture::MEDIA);
        medium.borrow_mut().copy_from_slice(&store.borrow());
        medium.borrow_mut()[..root_area() as usize].fill(0);
        medium.borrow_mut()[..root.len()].copy_from_slice(root);
        medium
    };
    let sized =
        |starts: &[u64]| -> Vec<(u64, u32)> { starts.iter().map(|&at| (at, 4096)).collect() };
    let labels = [
        Labeled::Committed(own),
        Labeled::Pending(own),
        Labeled::Unlabeled,
    ];
    for unit in [32_768, ADMITTED] {
        let peer = u64::from(unit);
        assert!(
            peer >= root_area(),
            "premise: slot B of this unit lies past the root area"
        );
        let wider = pieces(unit, 0);
        for other_version in [false, true] {
            let root = older_root(unit, other_version, Slot::A);
            let whole = over(&root);
            let mut changed = root.clone();
            changed[5000] ^= 1;
            let torn = over(&changed);
            let before = (whole.borrow().clone(), torn.borrow().clone());
            for label in labels {
                let case = format!("{label:?}, unit {unit}, another version {other_version}");
                assert_eq!(
                    labeled_reads(&whole, label, (named, layout), None),
                    (
                        refusals(other_version, Slot::A),
                        sized(&[&wider[..], &[peer]].concat())
                    ),
                    "{case}: slot A's pieces, then slot B where the root's layout puts it"
                );
                let ended = match label {
                    Labeled::Committed(_) => MetadataOutcome::SlotUnreadable { slot: Slot::A },
                    _ => MetadataOutcome::OtherDevice,
                };
                assert_eq!(
                    labeled_reads(&torn, label, (named, layout), None),
                    (
                        ended,
                        sized(&[&wider[..], &CANDIDATES[..], &[peer]].concat())
                    ),
                    "{case}: torn, with no root in any candidate or at byte {unit}"
                );
            }
            assert!(
                (whole.borrow().clone(), torn.borrow().clone()) == before,
                "unit {unit}, another version {other_version}: the media are unchanged"
            );
        }
    }
}

fn refused_attach(
    store: &Media,
    label: super::super::super::recovery::Labeled,
    (named, layout): (NamedCheckpoint, Layout),
    after: u64,
) -> (MetadataOutcome, Vec<(u64, u32)>) {
    use super::super::super::device::{RefusalReason, SubmitRefusal};
    relaunched_under(
        sourced(),
        (store, 1, after != 0),
        label,
        naming(named, layout, Vec::new()),
        |storage, volume, control| {
            let mut armed = false;
            for _ in 0..128 {
                if !volume.readiness().initializing() {
                    break;
                }
                if !armed && root_reads(control).iter().any(|&(at, _)| at == after) {
                    control.refuse_next(SubmitRefusal {
                        reason: RefusalReason::InvalidRange,
                        code: None,
                    });
                    armed = true;
                }
                super::tests::tick(volume, control);
            }
            assert!(armed, "the read at byte {after} was submitted");
            assert_eq!(
                control.refused(super::super::super::device::sim::Origin::Script),
                1,
                "{label:?}: the device used the one scripted refusal behind the read at byte {after}"
            );
            assert!(
                prefix_reads(control).is_empty(),
                "{label:?}: no read past the root area"
            );
            assert_eq!(resident(storage), 0, "{label:?}: nothing restored");
            assert_eq!(writes(control), 0, "{label:?}: no write");
            (volume.metadata_outcome(), root_reads(control))
        },
    )
}

/// `fault` selects a read by its starting byte offset. A refusal confines reads to the root area and leaves
/// `resident(storage)` at zero. Every attach keeps the write count at zero.
fn labeled_attach(
    store: &Media,
    label: super::super::super::recovery::Labeled,
    (named, layout): (NamedCheckpoint, Layout),
    fault: Option<(u64, usize)>,
) -> (MetadataOutcome, Vec<(u64, u32)>) {
    let (outcome, reads) = labeled_reads(store, label, (named, layout), fault);
    if outcome != MetadataOutcome::Open {
        assert!(
            reads
                .iter()
                .all(|(start, len)| start + u64::from(*len) <= root_area()),
            "{label:?}: no read past the root area"
        );
    }
    let rooted = reads.into_iter().filter(|(start, _)| *start < root_area());
    (outcome, rooted.collect())
}

/// Returns the attach's outcome and every device read in submission order, those past the root area included.
fn labeled_reads(
    store: &Media,
    label: super::super::super::recovery::Labeled,
    (named, layout): (NamedCheckpoint, Layout),
    fault: Option<(u64, usize)>,
) -> (MetadataOutcome, Vec<(u64, u32)>) {
    use super::super::super::device::DeviceStatus;
    use super::super::super::device::sim::Fault;
    relaunched_under(
        sourced(),
        (store, 1, fault.is_none()),
        label,
        naming(named, layout, Vec::new()),
        |storage, volume, control| {
            let mut faulted = fault.is_none();
            for _ in 0..512 {
                if !volume.readiness().initializing() {
                    break;
                }
                if !faulted
                    && let Some((at, nth)) = fault
                    && let Some(&(token, _)) = submitted(control, Operation::Read)
                        .iter()
                        .filter(|(_, start)| *start == at)
                        .nth(nth)
                {
                    control.fault(token, Fault::Status(DeviceStatus::Kernel(-5)));
                    faulted = true;
                }
                super::tests::tick(volume, control);
            }
            assert!(faulted, "the planted fault met its read");
            if volume.metadata_outcome() != MetadataOutcome::Open {
                assert_eq!(resident(storage), 0, "{label:?}: nothing restored");
            }
            assert_eq!(writes(control), 0, "{label:?}: no write");
            (volume.metadata_outcome(), device_reads(control))
        },
    )
}

#[test]
fn a_sealed_warm_attach_under_a_label_decodes_each_nominal_root_block_once() {
    use super::super::super::device::BlockWrite;
    use super::super::super::recovery::{Labeled, PROBES, Slot};
    use super::super::super::volume_fixture::OneBlock;
    use super::super::sealed_sim_tests::wide_root;
    let _facts = OneBlock::hold(BlockWrite::Sealed);
    let (store, _, named, layout, _, _) = checkpointed(3);
    let own = relaunch_sourced(
        &store,
        1,
        naming(named, layout, Vec::new()),
        |_, volume, control| {
            load(volume, control);
            volume.format_id().expect("the medium's format")
        },
    );
    let headed = media(super::super::super::volume_fixture::MEDIA);
    headed.borrow_mut().copy_from_slice(&store.borrow());
    headed.borrow_mut()[..4096].copy_from_slice(&wide_root(8192, false, Slot::A)[..4096]);
    let decodes = |medium: &Media, label: Labeled| {
        let before = PROBES.get();
        let (outcome, reads) = labeled_attach(medium, label, (named, layout), None);
        (outcome, reads.len(), PROBES.get() - before)
    };
    for label in [Labeled::Committed(own), Labeled::Shared] {
        assert_eq!(
            decodes(&store, label),
            (MetadataOutcome::Open, 2, 2),
            "{label:?}: two nominal reads, each block decoded once"
        );
        let reads = match label {
            Labeled::Shared => 2,
            _ => 3,
        };
        assert_eq!(
            decodes(&headed, label),
            (MetadataOutcome::Open, reads, 3),
            "{label:?}: a slot A header of a longer unit is folded once and judged once on its block, and its second read under a committed label decodes nothing"
        );
    }
}

type ChargedReads = Vec<((u64, u32), u64)>;

/// Every poll reads the clock at 0, so the recovery I/O share's one window holds every charge. Starting with the first
/// gate probe, each accepted read's peak gives the cumulative bytes charged through submission. When `refuse` is
/// `Some(start)`, the device permanently rejects the next submission after the first root read at `start`.
fn charged_root_reads(
    store: &Media,
    label: super::super::super::recovery::Labeled,
    (named, layout): (NamedCheckpoint, Layout),
    refuse: Option<u64>,
) -> (MetadataOutcome, ChargedReads, u64) {
    use super::super::super::device::{RefusalReason, SubmitRefusal};
    relaunched_under(
        sourced(),
        (store, 1, false),
        label,
        naming(named, layout, Vec::new()),
        |storage, volume, control| {
            let mut armed = refuse.is_none();
            let mut charged = Vec::new();
            for _ in 0..512 {
                if !volume.readiness().initializing() {
                    break;
                }
                if !armed
                    && refuse
                        .is_some_and(|after| root_reads(control).iter().any(|&(at, _)| at == after))
                {
                    control.refuse_next(SubmitRefusal {
                        reason: RefusalReason::InvalidRange,
                        code: None,
                    });
                    armed = true;
                }
                super::tests::tick(volume, control);
                let rooted = root_reads(control);
                assert!(
                    rooted.len() <= charged.len() + 1,
                    "{label:?}: one poll submits at most one root read"
                );
                if let Some(&read) = rooted.get(charged.len()) {
                    charged.push((read, volume.recovery_report().io_peak_bytes));
                }
            }
            assert!(armed, "{label:?}: the planted refusal met its read");
            assert_eq!(
                control.refused(super::super::super::device::sim::Origin::Script),
                usize::from(refuse.is_some()),
                "{label:?}: the device refused the one scripted submission, and none without a script"
            );
            assert!(
                !volume.readiness().initializing(),
                "{label:?}: the attach ended inside its 512 polls: {charged:?}"
            );
            let outcome = volume.metadata_outcome();
            if outcome != MetadataOutcome::Open {
                assert_eq!(
                    charged.len(),
                    device_reads(control).len(),
                    "{label:?}: an attach that does not open starts every read in the root area"
                );
                assert_eq!(resident(storage), 0, "{label:?}: nothing restored");
            }
            assert_eq!(writes(control), 0, "{label:?}: no write");
            let peak = volume.recovery_report().io_peak_bytes;
            (outcome, charged, peak)
        },
    )
}

/// Under `Labeled::Committed`, `Labeled::Pending` or `Labeled::Unlabeled`, a sealed warm attach charges 4096 bytes to
/// the recovery I/O share for each root read after the gate's two nominal probes: slot A's continuation in
/// `Phase::Widen`, the slot B read at the offset a verified longer slot A specifies, and each piece of a slot B
/// candidate. A permanent submission refusal refunds the read's 4096-byte charge.
#[test]
fn a_sealed_warm_attach_under_a_label_charges_each_root_read_past_the_gates_two_probes_to_the_recovery_io_share()
 {
    use super::super::super::device::BlockWrite;
    use super::super::super::recovery::{Labeled, Slot};
    use super::super::super::volume_fixture::OneBlock;
    use super::super::sealed_sim_tests::{refusals, wide_root};
    let _facts = OneBlock::hold(BlockWrite::Sealed);
    let (store, _, named, layout, _, _) = checkpointed(3);
    let own = relaunch_sourced(
        &store,
        1,
        naming(named, layout, Vec::new()),
        |_, volume, control| {
            load(volume, control);
            volume.format_id().expect("the medium's format")
        },
    );
    let blank = || {
        let blank = media(super::super::super::volume_fixture::MEDIA);
        blank.borrow_mut().copy_from_slice(&store.borrow());
        blank.borrow_mut()[..root_area() as usize].fill(0);
        blank
    };
    let zeroed = blank();
    let at_a = blank();
    at_a.borrow_mut()[..8192].copy_from_slice(&wide_root(8192, false, Slot::A));
    let longer_a = blank();
    longer_a.borrow_mut()[..12_288].copy_from_slice(&wide_root(12_288, false, Slot::A));
    let at_b = blank();
    at_b.borrow_mut()[8192..16_384].copy_from_slice(&wide_root(8192, false, Slot::B));
    let at_both = blank();
    at_both.borrow_mut()[..8192].copy_from_slice(&wide_root(8192, false, Slot::A));
    at_both.borrow_mut()[8192..16_384].copy_from_slice(&wide_root(8192, false, Slot::B));
    let unread = |slot| Some(MetadataOutcome::SlotUnreadable { slot });
    type Row<'a> = (
        &'a str,
        &'a Media,
        Option<u64>,
        Option<MetadataOutcome>,
        &'a [(u64, u64)],
        u64,
    );
    let rows: [Row<'_>; 8] = [
        (
            "a whole 8192-byte root at slot A, whose second block the nominal slot B read holds",
            &at_a,
            None,
            Some(refusals(false, Slot::A)),
            &[(0, 0), (4096, 0), (8192, 4096)],
            4096,
        ),
        (
            "a whole 12,288-byte root at slot A",
            &longer_a,
            None,
            Some(refusals(false, Slot::A)),
            &[(0, 0), (4096, 0), (8192, 4096), (12_288, 8192)],
            8192,
        ),
        (
            "a whole 8192-byte root at a slot B candidate",
            &at_b,
            None,
            Some(refusals(false, Slot::B)),
            &[(0, 0), (4096, 0), (8192, 4096), (12_288, 8192)],
            8192,
        ),
        (
            "a blank root area",
            &zeroed,
            None,
            None,
            &[
                (0, 0),
                (4096, 0),
                (8192, 4096),
                (12_288, 8192),
                (16_384, 12_288),
            ],
            12_288,
        ),
        (
            "a whole 8192-byte root at slot A and at the slot B it relocates",
            &at_both,
            None,
            Some(refusals(false, Slot::A)),
            &[(0, 0), (4096, 0), (8192, 4096), (12_288, 8192)],
            8192,
        ),
        (
            "slot A's continuation refused for good at its submit",
            &longer_a,
            Some(4096),
            unread(Slot::A),
            &[(0, 0), (4096, 0)],
            0,
        ),
        (
            "the wider layout's slot B read refused for good at its submit",
            &at_a,
            Some(4096),
            unread(Slot::B),
            &[(0, 0), (4096, 0)],
            0,
        ),
        (
            "a slot B candidate refused for good at its submit",
            &zeroed,
            Some(8192),
            unread(Slot::B),
            &[(0, 0), (4096, 0), (8192, 4096)],
            4096,
        ),
    ];
    for label in [
        Labeled::Committed(own),
        Labeled::Pending(own),
        Labeled::Unlabeled,
    ] {
        let blank_end = match label {
            Labeled::Committed(_) => MetadataOutcome::BlankDevice,
            _ => MetadataOutcome::OtherDevice,
        };
        for (case, medium, refuse, ended, charged, peak) in rows {
            let mut charged: ChargedReads = (charged.iter())
                .map(|&(start, peak)| ((start, 4096), peak))
                .collect();
            let mut peak = peak;
            if ended.is_none() && matches!(label, Labeled::Committed(_)) {
                for at in 0..charged.len() {
                    peak += 4096;
                    charged.push((charged[at].0, peak));
                }
            }
            assert_eq!(
                charged_root_reads(medium, label, (named, layout), refuse),
                (ended.unwrap_or(blank_end), charged, peak),
                "{label:?}: {case}"
            );
        }
    }
}

#[test]
fn an_atomic_warm_scan_at_a_12288_byte_unit_charges_its_whole_later_root_read_to_the_recovery_io_share()
 {
    use super::super::super::recovery::Labeled;
    const UNIT: u32 = 12_288;
    let (store, named, layout, own) = imaged(UNIT);
    let _unit = super::super::super::volume_fixture::Unit::hold(UNIT);
    store.borrow_mut()[..root_area() as usize].fill(0);
    assert_eq!(
        charged_root_reads(&store, Labeled::Committed(own), (named, layout), None),
        (
            MetadataOutcome::BlankDevice,
            vec![
                ((0, UNIT), 0),
                ((12_288, UNIT), 0),
                ((24_576, UNIT), 12_288),
                ((0, UNIT), 24_576),
                ((12_288, UNIT), 36_864),
                ((24_576, UNIT), 49_152)
            ],
            49_152
        )
    );
}

#[test]
fn an_atomic_warm_attach_under_a_committed_label_charges_each_later_root_block_of_a_pair_that_passes_the_gate()
 {
    use super::super::super::recovery::Labeled;
    let (store, _, named, layout, _, _) = checkpointed(3);
    let own = relaunch_sourced(
        &store,
        1,
        naming(named, layout, Vec::new()),
        |_, volume, control| {
            load(volume, control);
            volume.format_id().expect("the medium's format")
        },
    );
    let (outcome, charged, peak) =
        charged_root_reads(&store, Labeled::Committed(own), (named, layout), None);
    let again = (2..8u64).map(|block| ((block * 4096, 4096), (block + 5) * 4096));
    let blocks: ChargedReads = (0..8u64)
        .map(|block| ((block * 4096, 4096), block.saturating_sub(1) * 4096))
        .chain(again)
        .collect();
    assert_eq!(
        (outcome, charged),
        (MetadataOutcome::Open, blocks),
        "the gate's two probes run outside the share, each of the root area's six later blocks charges its 4096 bytes at each of its two reads, and the attach whose own roots pass the gate goes on to open"
    );
    assert_eq!(
        peak,
        12 * 4096,
        "the share of one owner charges the two reads of each of the six root blocks and no read of the load"
    );
}

#[test]
fn a_sealed_warm_attach_under_a_label_spaces_its_charged_root_reads_under_a_share_that_binds() {
    use super::super::super::device::BlockWrite;
    use super::super::super::recovery::{HostShare, Labeled};
    use super::super::super::volume_fixture::OneBlock;
    const INTERVAL: u64 = 10;
    const DRAIN: u64 = INTERVAL / 2;
    let _facts = OneBlock::hold(BlockWrite::Sealed);
    let (store, _, named, layout, _, _) = checkpointed(3);
    let own = relaunch_sourced(
        &store,
        1,
        naming(named, layout, Vec::new()),
        |_, volume, control| {
            load(volume, control);
            volume.format_id().expect("the medium's format")
        },
    );
    store.borrow_mut()[..root_area() as usize].fill(0);
    let storage = storage_with(|volume| {
        volume.recovery.jobs = (super::super::super::checkpoint::WINDOWS + 1) as u32;
        volume.recovery.adopt = volume.recovery.jobs;
        volume.recovery.io = HostShare {
            bytes: 2 * IO_UNIT as u64,
            interval: INTERVAL,
            owners: 1,
        };
    });
    let (outcome, reads, report) = relaunched_under(
        storage,
        (&store, 1, false),
        Labeled::Committed(own),
        naming(named, layout, Vec::new()),
        |_, volume, control| {
            let mut reads = Vec::new();
            for now in 1..=512u64 {
                if !volume.readiness().initializing() {
                    break;
                }
                control.tick(64);
                let _ = volume.poll_storage(now, &mut Vec::with_capacity(16));
                let submitted = device_reads(control);
                assert!(
                    submitted.len() <= reads.len() + 1,
                    "one poll submits at most one read"
                );
                if let Some(&(start, _)) = submitted.get(reads.len()) {
                    reads.push((start, now));
                }
            }
            assert!(
                !volume.readiness().initializing(),
                "the attach ended inside its 512 polls: {reads:?}"
            );
            (volume.metadata_outcome(), reads, volume.recovery_report())
        },
    );
    let starts: Vec<u64> = reads.iter().map(|&(start, _)| start).collect();
    assert_eq!(
        (outcome, starts),
        (
            MetadataOutcome::BlankDevice,
            vec![0, 4096, 8192, 12_288, 16_384, 0, 4096, 8192, 12_288, 16_384]
        ),
        "premise: the blank root area takes the gate's two probes, the three candidate pieces and a second read of each of the five blocks, as under the ample share: {reads:?}"
    );
    let gaps: Vec<u64> = reads.windows(2).map(|pair| pair[1].1 - pair[0].1).collect();
    assert!(
        gaps[0] < DRAIN && gaps[1] < DRAIN,
        "the gate's second probe and the first charged piece wait for no drain: {reads:?}"
    );
    assert!(
        gaps[2..].iter().all(|&gap| gap == DRAIN),
        "each later charged read waits the {DRAIN} ticks one 4096-byte charge takes to drain from a part of two units per {INTERVAL} ticks, and no longer, with one poll a tick and a device that completes each read ahead of the next poll: {reads:?}"
    );
    assert_eq!(
        (report.io_peak_bytes, report.io_saturated_windows > 0),
        (2 * IO_UNIT as u64, true),
        "no window charges more than the part's two units, where the ample share's one window holds all three pieces, and a window refused a charge: {report:?}"
    );
}

/// On an atomic area, a warm attach under a committed label classifies the root pair using a 4096-byte read at each of
/// offsets 0 and 4096: the medium's own roots open after reading the root area's eight blocks; a zeroed root area ends `BlankDevice` after reading each of its eight blocks twice; both slots with a damaged
/// version field end `Unsupported` at slot A; a whole `0x8003` root in slot A beside a zeroed slot B ends
/// `ForeignFormat`. Each refusal confines its reads to the root area, leaves `resident(storage)` at zero, keeps the
/// write count at zero and leaves the medium unchanged.
#[test]
fn an_atomic_warm_attach_under_a_committed_label_refuses_its_root_pair_before_any_slot_read() {
    use super::super::super::recovery::{Labeled, Slot};
    let (store, _, named, layout, _, _) = checkpointed(3);
    let own = relaunch_sourced(
        &store,
        1,
        naming(named, layout, Vec::new()),
        |_, volume, control| {
            load(volume, control);
            assert_eq!(volume.metadata_outcome(), MetadataOutcome::Open);
            volume.format_id().expect("the medium's format")
        },
    );
    let label = Labeled::Committed(own);
    let blocks = |count: u64| -> Vec<(u64, u32)> { (0..count).map(|n| (n * 4096, 4096)).collect() };
    assert_eq!(
        labeled_attach(&store, label, (named, layout), None),
        (
            MetadataOutcome::Open,
            super::super::sealed_sim_tests::read_twice(&blocks(8), &blocks(2))
        )
    );
    let clean = store.borrow().clone();
    for (at, read) in [(12_288, 4), (20_480, 6)] {
        assert_eq!(
            labeled_attach(&store, label, (named, layout), Some((at, 0))),
            (
                MetadataOutcome::SlotUnreadable { slot: Slot::B },
                blocks(read)
            ),
            "a failed read at byte {at} beside a matching root is no pass"
        );
        assert!(
            *store.borrow() == clean,
            "a failed read at byte {at}: the medium is unchanged"
        );
    }
    for (at, slot, sealed) in [
        (0, Slot::A, false),
        (IO_UNIT as u64, Slot::B, false),
        (IO_UNIT as u64, Slot::B, true),
    ] {
        *store.borrow_mut() = clean.clone();
        if sealed {
            let root = super::super::super::recovery::Root::reset(
                3,
                crate::storage::TEST_CLOCK.encode(),
                crate::storage::TEST_FEED.encode(),
            );
            let other = super::super::super::recovery::FormatId([0x5a; 16]);
            super::super::sealed_sim_tests::place_sectored(&store, other, &root, Slot::B);
        }
        let before = store.borrow().clone();
        assert_eq!(
            labeled_attach(&store, label, (named, layout), Some((at, 0))),
            (MetadataOutcome::SlotUnreadable { slot }, blocks(2)),
            "an unread nominal slot beside a matching root leaves the other positions unverified"
        );
        assert!(*store.borrow() == before, "the medium is unchanged");
    }
    *store.borrow_mut() = clean.clone();
    let zeroed = |bytes: &mut Vec<u8>| bytes[..root_area() as usize].fill(0);
    let damaged = |bytes: &mut Vec<u8>| {
        bytes[8] ^= 0x01;
        bytes[IO_UNIT + 8] ^= 0x01;
    };
    let previous = |bytes: &mut Vec<u8>| {
        bytes[..root_area() as usize].fill(0);
        bytes[..PREVIOUS_ROOT.len()].copy_from_slice(PREVIOUS_ROOT);
    };
    let rooted = |bytes: &mut Vec<u8>, format| {
        use super::super::super::volume_fixture::root_of_unit;
        bytes[..root_area() as usize].fill(0);
        let root = root_of_unit(8192, format, 3, Slot::B);
        bytes[8192..16_384].copy_from_slice(&root);
    };
    let elsewhere = |bytes: &mut Vec<u8>| {
        rooted(bytes, super::super::super::recovery::FormatId([0x5a; 16]));
    };
    let own_elsewhere = |bytes: &mut Vec<u8>| rooted(bytes, own);
    let beside = |bytes: &mut Vec<u8>, format| {
        use super::super::super::volume_fixture::root_of_unit;
        let root = root_of_unit(16_384, format, 3, Slot::B);
        bytes[16_384..32_768].copy_from_slice(&root);
    };
    let mixed = |bytes: &mut Vec<u8>| {
        beside(bytes, super::super::super::recovery::FormatId([0x5a; 16]));
    };
    let own_beside = |bytes: &mut Vec<u8>| beside(bytes, own);
    let own_behind = |bytes: &mut Vec<u8>| {
        elsewhere(bytes);
        beside(bytes, own);
    };
    let previous_a =
        |bytes: &mut Vec<u8>| bytes[..PREVIOUS_ROOT.len()].copy_from_slice(PREVIOUS_ROOT);
    let version = u16::from_le_bytes([clean[8] ^ 0x01, clean[9]]);
    for (case, plant, ended, reads) in [
        (
            "blank",
            &zeroed as &dyn Fn(&mut Vec<u8>),
            MetadataOutcome::BlankDevice,
            [blocks(8), blocks(8)].concat(),
        ),
        (
            "a matching slot B beside a whole root of another version at byte 0",
            &previous_a,
            MetadataOutcome::Unsupported {
                slot: Slot::A,
                version: 0x8003,
            },
            blocks(2),
        ),
        (
            "a root at another layout's position",
            &elsewhere,
            MetadataOutcome::OtherDevice,
            [blocks(8), blocks(8)].concat(),
        ),
        (
            "the label's own root behind another device's, each at another position",
            &own_behind,
            MetadataOutcome::FormatMismatch,
            blocks(8),
        ),
        (
            "the label's own root at another layout's position",
            &own_elsewhere,
            MetadataOutcome::FormatMismatch,
            blocks(4),
        ),
        (
            "a matching root beside another enrollment's root at another position",
            &mixed,
            MetadataOutcome::FormatMismatch,
            blocks(8),
        ),
        (
            "a matching root beside the label's own root at another position",
            &own_beside,
            MetadataOutcome::FormatMismatch,
            blocks(8),
        ),
        (
            "damaged version",
            &damaged,
            MetadataOutcome::Unsupported {
                slot: Slot::A,
                version,
            },
            blocks(2),
        ),
        (
            "another version",
            &previous,
            MetadataOutcome::ForeignFormat {
                slot: Slot::A,
                version: 0x8003,
            },
            blocks(2),
        ),
    ] {
        let mut bytes = clean.clone();
        plant(&mut bytes);
        *store.borrow_mut() = bytes;
        let before = store.borrow().clone();
        assert_eq!(
            labeled_attach(&store, label, (named, layout), None),
            (ended, reads),
            "{case}"
        );
        assert!(*store.borrow() == before, "{case}: the medium is unchanged");
        if case == "the label's own root behind another device's, each at another position" {
            for (at, read) in [(12_288, 4), (16_384, 5), (20_480, 6)] {
                assert_eq!(
                    labeled_attach(&store, label, (named, layout), Some((at, 0))),
                    (
                        MetadataOutcome::SlotUnreadable { slot: Slot::B },
                        blocks(read)
                    ),
                    "a failed read at byte {at} is no other device"
                );
            }
        }
        if case == "blank" {
            for (at, read) in [(12_288, 4), (20_480, 6)] {
                assert_eq!(
                    labeled_attach(&store, label, (named, layout), Some((at, 0))),
                    (
                        MetadataOutcome::SlotUnreadable { slot: Slot::B },
                        blocks(read)
                    ),
                    "a failed read at byte {at} is no blank device"
                );
            }
        }
    }
    for under in [Labeled::Pending(own), Labeled::Unlabeled] {
        let own_ends = match under {
            Labeled::Pending(_) => MetadataOutcome::FormatMismatch,
            _ => MetadataOutcome::OtherDevice,
        };
        for (plant, ended) in [
            (
                &elsewhere as &dyn Fn(&mut Vec<u8>),
                MetadataOutcome::OtherDevice,
            ),
            (&own_elsewhere, own_ends),
        ] {
            let mut bytes = clean.clone();
            plant(&mut bytes);
            *store.borrow_mut() = bytes;
            assert_eq!(
                labeled_attach(&store, under, (named, layout), None),
                (ended, blocks(4)),
                "{under:?}"
            );
        }
        let mut bytes = clean.clone();
        zeroed(&mut bytes);
        *store.borrow_mut() = bytes;
        assert_eq!(
            labeled_attach(&store, under, (named, layout), Some((12_288, 0))).0,
            MetadataOutcome::SlotUnreadable { slot: Slot::B },
            "{under:?}: a failed read of another position is no pass"
        );
    }
    let prefixed_root = |format, root: &super::super::super::recovery::Root, slot: Slot| {
        use super::super::super::volume_fixture::root_block;
        let mut block = root_block(4096, format, root, slot);
        block[16..24].copy_from_slice(&8u64.to_le_bytes());
        super::super::super::recovery::sealed_tests::reseal(&mut block);
        block
    };
    let reset = super::super::super::recovery::Root::reset(
        3,
        crate::storage::TEST_CLOCK.encode(),
        crate::storage::TEST_FEED.encode(),
    );
    let refused_payload = super::super::super::recovery::Root {
        journal: std::ops::Range { start: 5, end: 3 },
        ..reset.clone()
    };
    let other = super::super::super::recovery::FormatId([0x5a; 16]);
    let ended = MetadataOutcome::FormatMismatch;
    for (slot, format) in [(Slot::B, other), (Slot::A, other), (Slot::B, own)] {
        for damage in ["none", "torn", "a journal of 5..3"] {
            let mut block = match damage {
                "a journal of 5..3" => prefixed_root(format, &refused_payload, slot),
                _ => prefixed_root(format, &reset, slot),
            };
            if damage == "torn" {
                block[300] ^= 1;
            }
            let mut bytes = clean.clone();
            let at = slot.block() as usize * IO_UNIT;
            bytes[at..at + IO_UNIT].copy_from_slice(&block);
            *store.borrow_mut() = bytes;
            let before = store.borrow().clone();
            let rooted = blocks(2)[1 - slot.block() as usize];
            let twice = super::super::sealed_sim_tests::read_twice(&blocks(8), &[rooted]);
            let opened = match damage {
                "none" => (ended, blocks(2)),
                _ => (MetadataOutcome::Open, twice),
            };
            assert_eq!(
                labeled_attach(&store, label, (named, layout), None),
                opened,
                "{slot:?} under another prefix, damage {damage}"
            );
            assert!(*store.borrow() == before, "the medium is unchanged");
        }
    }
    for format in [other, own] {
        *store.borrow_mut() = clean.clone();
        super::super::sealed_sim_tests::place_sectored(&store, format, &reset, Slot::B);
        let before = store.borrow().clone();
        assert_eq!(
            labeled_attach(&store, label, (named, layout), None),
            (ended, blocks(2)),
            "a sealed root in slot B, read whole, beside the matching slot A"
        );
        assert!(*store.borrow() == before, "the medium is unchanged");
    }
    *store.borrow_mut() = clean.clone();
    super::super::sealed_sim_tests::place_sectored(&store, other, &refused_payload, Slot::B);
    let before = store.borrow().clone();
    assert_eq!(
        labeled_attach(&store, label, (named, layout), None),
        (
            MetadataOutcome::Unsupported {
                slot: Slot::B,
                version: 0x8005
            },
            blocks(2)
        ),
        "a sealed slot B whose payload the decoder refuses reads as a whole block of another version"
    );
    assert!(*store.borrow() == before, "the medium is unchanged");
    for format in [other, own] {
        *store.borrow_mut() = clean.clone();
        super::super::sealed_sim_tests::place_sectored(&store, format, &reset, Slot::A);
        let before = store.borrow().clone();
        assert_eq!(
            labeled_attach(&store, label, (named, layout), None),
            (ended, blocks(2)),
            "a sealed root in slot A, read whole, beside the matching slot B"
        );
        assert!(*store.borrow() == before, "the medium is unchanged");
    }
    for (fault, slot) in [(0, Slot::A), (IO_UNIT as u64, Slot::B)] {
        let mut bytes = clean.clone();
        let peer = match slot {
            Slot::A => IO_UNIT..2 * IO_UNIT,
            Slot::B => 0..IO_UNIT,
        };
        bytes[peer].fill(0);
        *store.borrow_mut() = bytes;
        let before = store.borrow().clone();
        assert_eq!(
            labeled_attach(&store, label, (named, layout), Some((fault, 0))),
            (MetadataOutcome::SlotUnreadable { slot }, blocks(2)),
            "a failed nominal read at slot {slot:?} beside a zeroed peer"
        );
        assert!(
            *store.borrow() == before,
            "slot {slot:?}: the medium is unchanged"
        );
    }
}

#[cfg(all(target_os = "linux", target_pointer_width = "64"))]
mod grids {
    use super::super::super::super::device::BlockWrite;
    use super::super::super::super::recovery::label_tests::grids::{
        Grid, Held, WARM_COMMITTED, WARM_REFUSED, cell, held_over, outcome, pairs, root, slot,
    };
    use super::super::super::super::recovery::{FormatId, Labeled, Root, Slot};
    use super::super::super::super::volume_fixture::OneBlock;
    use super::super::super::sealed_sim_tests::{sectored, wide_root};
    use super::*;

    fn hold<const N: usize>(cases: impl Fn(FormatId) -> [(Labeled, &'static Grid); N]) {
        for write in [BlockWrite::Atomic, BlockWrite::Sealed] {
            let _facts = (write == BlockWrite::Sealed).then(|| OneBlock::hold(write));
            hold_on(write, &cases);
        }
    }

    fn hold_on<const N: usize>(
        write: BlockWrite,
        cases: impl Fn(FormatId) -> [(Labeled, &'static Grid); N],
    ) {
        let (store, _, named, layout, _, _) = checkpointed(3);
        let own = relaunch_sourced(
            &store,
            1,
            naming(named, layout, Vec::new()),
            |_, volume, control| {
                load(volume, control);
                volume.format_id().expect("the medium's format")
            },
        );
        let formats = (own, FormatId([0x5a; 16]));
        let (clock, feed) = (crate::storage::TEST_CLOCK, crate::storage::TEST_FEED);
        let reset = Root::reset(3, clock.encode(), feed.encode());
        let fars: Vec<(u64, Vec<u8>)> = match write {
            BlockWrite::Atomic => [8192, 12_288, 16_384]
                .map(|unit| (unit as u64, root(own, 3, layout.units, Slot::B, unit)))
                .into(),
            BlockWrite::Sealed => vec![(8192, wide_root(8192, false, Slot::B))],
        };
        let clean = store.borrow().clone();
        for (label, grid) in cases(own) {
            for (held_a, held_b) in pairs().filter(|&pair| pair != (Held::Unread, Held::Unread)) {
                let mut bytes = clean.clone();
                let mut unread = None;
                for (at, held) in [(Slot::A, held_a), (Slot::B, held_b)] {
                    let start = at.block() as usize * IO_UNIT;
                    let bytes_held = match write {
                        BlockWrite::Atomic => slot(held, formats, 3, layout.units, at, IO_UNIT),
                        BlockWrite::Sealed => {
                            let of = |format| sectored(layout.units, format, &reset, at);
                            held_over(held, of(formats.0), of(formats.1))
                        }
                    };
                    match bytes_held {
                        Some(root) => bytes[start..start + IO_UNIT].copy_from_slice(&root),
                        None => unread = Some((at, start as u64)),
                    }
                }
                *store.borrow_mut() = bytes;
                let before = store.borrow().clone();
                let ended = match (cell(grid, held_a, held_b), unread) {
                    ("load", Some((slot, _))) if write == BlockWrite::Atomic => {
                        MetadataOutcome::SlotUnreadable { slot }
                    }
                    (word, _) => outcome(word),
                };
                let fault = unread.map(|(_, start)| (start, 0));
                assert_eq!(
                    labeled_attach(&store, label, (named, layout), fault).0,
                    ended,
                    "{write:?}, {label:?}: {held_a:?} in slot A, {held_b:?} in slot B"
                );
                assert!(
                    *store.borrow() == before,
                    "{write:?}, {label:?}: {held_a:?} in slot A, {held_b:?} in slot B: the medium is unchanged"
                );
                if label != Labeled::Committed(own)
                    || !matches!(
                        ended,
                        MetadataOutcome::OtherDevice | MetadataOutcome::BlankDevice
                    )
                {
                    continue;
                }
                let paired = store.borrow().clone();
                for unit in [8192, 12_288, 16_384] {
                    let far = root(own, 3, layout.units, Slot::B, unit);
                    let damaged = MetadataOutcome::SlotUnreadable { slot: Slot::B };
                    for (flipped, ends) in [(unit - 1, damaged), (0, ended)] {
                        store.borrow_mut()[unit..2 * unit].copy_from_slice(&far);
                        store.borrow_mut()[unit + flipped] ^= 1;
                        assert_eq!(
                            labeled_attach(&store, label, (named, layout), None).0,
                            ends,
                            "{write:?}: {held_a:?} in slot A, {held_b:?} in slot B, byte {flipped} of the root at {unit}"
                        );
                        store.borrow_mut().copy_from_slice(&paired);
                    }
                }
                if ended == MetadataOutcome::BlankDevice {
                    continue;
                }
                for (at_far, far) in &fars {
                    assert_eq!(
                        labeled_attach(&store, label, (named, layout), Some((*at_far, 0))).0,
                        MetadataOutcome::SlotUnreadable { slot: Slot::B },
                        "{write:?}: {held_a:?} in slot A, {held_b:?} in slot B, byte {at_far} unread"
                    );
                    let start = *at_far as usize;
                    store.borrow_mut()[start..start + far.len()].copy_from_slice(far);
                    assert_eq!(
                        labeled_attach(&store, label, (named, layout), None).0,
                        MetadataOutcome::FormatMismatch,
                        "{write:?}: {held_a:?} in slot A, {held_b:?} in slot B, a whole root at byte {at_far}"
                    );
                    store.borrow_mut().copy_from_slice(&paired);
                }
            }
        }
    }

    #[test]
    fn a_warm_attach_under_a_committed_label_ends_every_pair_of_slots_as_its_grid_states() {
        hold(|own| [(Labeled::Committed(own), &WARM_COMMITTED)]);
    }

    #[test]
    fn a_warm_attach_under_a_pending_label_and_under_none_ends_every_pair_of_slots_as_its_grid_states()
     {
        hold(|own| {
            [
                (Labeled::Pending(own), &WARM_REFUSED),
                (Labeled::Unlabeled, &WARM_REFUSED),
            ]
        });
    }
}

#[test]
fn a_close_during_an_atomic_warm_attach_s_read_of_another_position_ends_it_slot_unreadable() {
    use super::super::super::device::sim::QuiesceMode;
    use super::super::super::recovery::{Labeled, Slot};
    let (store, _, named, layout, _, _) = checkpointed(3);
    let own = relaunch_sourced(
        &store,
        1,
        naming(named, layout, Vec::new()),
        |_, volume, control| {
            load(volume, control);
            volume.format_id().expect("the medium's format")
        },
    );
    let before = store.borrow().clone();
    let ended = relaunched_under(
        sourced(),
        (&store, 1, true),
        Labeled::Committed(own),
        naming(named, layout, Vec::new()),
        |storage, volume, control| {
            let held = (0..64).find_map(|_| {
                super::tests::tick(volume, control);
                let reads = submitted(control, Operation::Read);
                reads.iter().find(|(_, start)| *start == 8192).copied()
            });
            let (token, _) = held.expect("the scan's read at byte 8,192");
            control.hold(token);
            control.set_quiesce(QuiesceMode::Reset);
            for _ in 0..4 {
                let _ = volume.close();
                super::tests::tick(volume, control);
            }
            assert!(storage.is_closed(), "a stopped scan closes admission");
            assert!(
                prefix_reads(control).is_empty(),
                "no read past the root area"
            );
            assert_eq!(resident(storage), 0, "nothing restored");
            assert_eq!(writes(control), 0, "no write");
            (volume.metadata_outcome(), volume.format())
        },
    );
    let unread = MetadataOutcome::SlotUnreadable { slot: Slot::B };
    assert_eq!(ended, (unread, Err(unread)));
    assert!(*store.borrow() == before, "the medium is unchanged");
}

/// The medium holds three checkpointed entries. Each root starts at byte offset `slot.block() * unit`.
fn imaged(
    unit: u32,
) -> (
    Media,
    NamedCheckpoint,
    Layout,
    super::super::super::recovery::FormatId,
) {
    use super::super::super::recovery::{Slot, encode};
    use super::super::super::volume_fixture::{Unit, decoded_roots};
    let built = if unit.is_power_of_two() {
        unit
    } else {
        IO_UNIT as u32
    };
    let held = Unit::hold(built);
    let (store, _, named, layout, _, _) = checkpointed(3);
    drop(held);
    let blocks = |unit| super::super::super::recovery::Layout {
        unit,
        metadata_units: layout.units,
    };
    let written = decoded_roots(&store, blocks(built));
    let own = (written[0].as_ref())
        .expect("the tenure's root in slot A")
        .0;
    if built != unit {
        let mut bytes = store.borrow_mut();
        bytes[..root_area() as usize].fill(0);
        for (slot, root) in [Slot::A, Slot::B].into_iter().zip(written) {
            let (format, root) = root.expect("the tenure's root");
            let at = slot.block() as usize * unit as usize;
            let block = &mut bytes[at..at + unit as usize];
            encode(Crc32c::detect(), blocks(unit), format, &root, slot, block);
        }
    }
    (store, named, layout, own)
}

/// `past` records whether a read reached beyond the root area.
#[derive(Debug, PartialEq, Eq)]
struct Warmed {
    outcome: MetadataOutcome,
    restored: usize,
    writes: usize,
    past: bool,
}

/// `warmed` builds an image of three checkpointed entries on a device of `unit`-byte atomic blocks. `plant` modifies
/// the image before `warmed` attaches warm under the medium's committed format label. `fault` pairs a read's
/// starting byte offset with the fault planted on that read.
fn warmed(
    unit: u32,
    plant: impl FnOnce(&mut [u8]),
    fault: Option<(u64, super::super::super::device::sim::Fault)>,
) -> Warmed {
    warmed_headed(unit, None, plant, fault)
}

fn warmed_headed(
    unit: u32,
    head: Option<super::super::super::recovery::Head>,
    plant: impl FnOnce(&mut [u8]),
    fault: Option<(u64, super::super::super::device::sim::Fault)>,
) -> Warmed {
    use super::super::super::recovery::Labeled;
    let (store, named, layout, own) = imaged(unit);
    let _unit = super::super::super::volume_fixture::Unit::hold(unit);
    plant(&mut store.borrow_mut()[..]);
    let before = store.borrow().clone();
    let seen = relaunched_headed(
        sourced(),
        (&store, 1, false),
        (Labeled::Committed(own), head),
        naming(named, layout, Vec::new()),
        |storage, volume, control| {
            let mut pending = fault;
            for _ in 0..64 {
                let Some((at, planted)) = pending else {
                    break;
                };
                let _ = volume.poll_storage(0, &mut Vec::with_capacity(16));
                if let Some(&(token, _)) = submitted(control, Operation::Read)
                    .iter()
                    .find(|(_, start)| *start == at)
                {
                    control.fault(token, planted);
                    pending = None;
                }
                control.tick(1);
            }
            assert!(pending.is_none(), "the planted fault met its read");
            load(volume, control);
            Warmed {
                outcome: volume.metadata_outcome(),
                restored: resident(storage),
                writes: writes(control),
                past: !prefix_reads(control).is_empty(),
            }
        },
    );
    assert!(*store.borrow() == before, "the medium is unchanged");
    seen
}

/// `fault` targets the slot B read at byte 16,384.
fn widest(
    plant: impl FnOnce(&mut [u8]),
    fault: Option<super::super::super::device::sim::Fault>,
) -> Warmed {
    warmed(16_384, plant, fault.map(|fault| (16_384, fault)))
}

/// Both faults cause recovery to treat slot B as unreadable.
const UNREAD: [super::super::super::device::sim::Fault; 2] = {
    use super::super::super::device::DeviceStatus;
    use super::super::super::device::sim::Fault;
    [
        Fault::Status(DeviceStatus::Kernel(-5)),
        Fault::Short { units: 1 },
    ]
};

/// At a 16,384-byte unit every other layout's root position starts inside slot A, so slot A's framing bytes rule
/// each out and an unread slot B leaves no candidate open.
#[test]
fn a_widest_unit_s_matching_slot_a_beside_an_unread_slot_b_opens_warm() {
    for fault in UNREAD {
        assert_eq!(
            widest(|_| {}, Some(fault)),
            Warmed {
                outcome: MetadataOutcome::Open,
                restored: 3,
                writes: 0,
                past: true,
            },
            "{fault:?}"
        );
    }
}

/// The 12,288-byte layout's slot B starts inside slot A and ends inside slot B, so a whole root of another
/// enrollment there is plausible from slot A's bytes alone and stays unverified while slot B is unread. The planted
/// root spans both 16,384-byte slots. With `tail` set to `0xA5`, its nonzero byte at offset 22,288 lies in slot B.
#[test]
fn a_widest_unit_s_plausible_root_at_byte_12288_holds_the_open_until_its_tail_is_read() {
    use super::super::super::recovery::sealed_tests::reseal;
    use super::super::super::recovery::{FormatId, Slot};
    use super::super::super::volume_fixture::root_of_unit;
    let plant = |tail: u8| {
        move |bytes: &mut [u8]| {
            let mut root = root_of_unit(12_288, FormatId([0x5a; 16]), 3, Slot::B);
            root[10_000] = tail;
            reseal(&mut root);
            bytes[12_288..24_576].copy_from_slice(&root);
            reseal(&mut bytes[..16_384]);
        }
    };
    let held = |outcome| Warmed {
        outcome,
        restored: 0,
        writes: 0,
        past: false,
    };
    for tail in [0xA5, 0] {
        assert_eq!(
            widest(plant(tail), None),
            held(MetadataOutcome::FormatMismatch),
            "tail byte {tail:#x}: read whole"
        );
        for fault in UNREAD {
            assert_eq!(
                widest(plant(tail), Some(fault)),
                held(MetadataOutcome::SlotUnreadable { slot: Slot::B }),
                "tail byte {tail:#x}: slot B's read under {fault:?}"
            );
        }
    }
}

#[test]
fn a_nominal_slot_beside_a_matching_root_ends_unsupported_on_another_version_and_loads_above_a_lower_root_of_another_id_at_each_unit()
 {
    use std::cmp::Ordering;

    use super::super::super::recovery::sealed_tests::reseal;
    use super::super::super::recovery::{FormatId, Root, Slot, decode, encode};
    use super::super::super::volume_fixture::root_of_unit;
    let refused = |outcome| Warmed {
        outcome,
        restored: 0,
        writes: 0,
        past: false,
    };
    let unsupported = |slot, version| refused(MetadataOutcome::Unsupported { slot, version });
    let opened = || Warmed {
        outcome: MetadataOutcome::Open,
        restored: 3,
        writes: 0,
        past: true,
    };
    fn versioned(block: &mut [u8], version: u16) {
        block[8..10].copy_from_slice(&version.to_le_bytes());
    }
    let other = FormatId([0x5a; 16]);
    for unit in [4096u32, 8192, 12_288, 16_384] {
        for slot in [Slot::A, Slot::B] {
            type Edit = fn(&mut [u8]);
            let cases: [(&str, Option<Ordering>, Edit, Warmed); 12] = [
                (
                    "a whole root of another version",
                    None,
                    |block| {
                        versioned(block, 0x8003);
                        reseal(block);
                    },
                    unsupported(slot, 0x8003),
                ),
                (
                    "a whole block of another version under another role",
                    None,
                    |block| {
                        versioned(block, 0x8003);
                        block[10] = 2;
                        reseal(block);
                    },
                    unsupported(slot, 0x8003),
                ),
                (
                    "a whole root of another version that records another unit",
                    None,
                    |block| {
                        versioned(block, 0x8003);
                        let recorded: u32 = if block.len() == 4096 { 20_480 } else { 4096 };
                        block[12..16].copy_from_slice(&recorded.to_le_bytes());
                        reseal(block);
                    },
                    unsupported(slot, 0x8003),
                ),
                (
                    "a whole block of another version under another role that records another unit",
                    None,
                    |block| {
                        versioned(block, 0x8003);
                        block[10] = 2;
                        let recorded: u32 = if block.len() == 4096 { 20_480 } else { 4096 };
                        block[12..16].copy_from_slice(&recorded.to_le_bytes());
                        reseal(block);
                    },
                    unsupported(slot, 0x8003),
                ),
                (
                    "a whole block of this version under another role that records another unit",
                    None,
                    |block| {
                        block[10] = 2;
                        let recorded: u32 = if block.len() == 4096 { 20_480 } else { 4096 };
                        block[12..16].copy_from_slice(&recorded.to_le_bytes());
                        reseal(block);
                    },
                    opened(),
                ),
                (
                    "a whole block of the sealed layout's version that records the area's unit",
                    None,
                    |block| {
                        versioned(block, 0x8005);
                        reseal(block);
                    },
                    unsupported(slot, 0x8005),
                ),
                (
                    "a whole block of the sealed layout's version that records another unit",
                    None,
                    |block| {
                        versioned(block, 0x8005);
                        let recorded: u32 = if block.len() == 4096 { 20_480 } else { 4096 };
                        block[12..16].copy_from_slice(&recorded.to_le_bytes());
                        reseal(block);
                    },
                    unsupported(slot, 0x8005),
                ),
                (
                    "another version over a failed crc32c",
                    None,
                    |block| {
                        versioned(block, 0x8003);
                        reseal(block);
                        block[300] ^= 1;
                    },
                    opened(),
                ),
                (
                    "a root of this version under another recorded prefix and another format ID",
                    None,
                    |_| {},
                    refused(MetadataOutcome::FormatMismatch),
                ),
                (
                    "a valid root of another format ID under the area's prefix, one generation below the matching root",
                    Some(Ordering::Less),
                    |_| {},
                    opened(),
                ),
                (
                    "a valid root of another format ID under the area's prefix that ties the matching root",
                    Some(Ordering::Equal),
                    |_| {},
                    refused(MetadataOutcome::FormatMismatch),
                ),
                (
                    "a valid root of another format ID under the area's prefix, one generation above the matching root",
                    Some(Ordering::Greater),
                    |_| {},
                    refused(MetadataOutcome::FormatMismatch),
                ),
            ];
            for (case, ranked, edit, ended) in cases {
                let plant = |bytes: &mut [u8]| {
                    let at = slot.block() as usize * unit as usize;
                    let mut block = root_of_unit(unit, other, 3, slot);
                    if let Some(order) = ranked {
                        let layout = super::super::super::recovery::Layout {
                            unit,
                            metadata_units: super::super::super::owner_fixture::PREFIX_UNITS,
                        };
                        let beside = slot.other().block() as usize * unit as usize;
                        let matching = &bytes[beside..beside + unit as usize];
                        let (_, matching) =
                            decode(Crc32c::detect(), layout, matching, slot.other())
                                .expect("the matching root in the other nominal slot");
                        let reset = |generation| {
                            Root::reset(
                                generation,
                                crate::storage::TEST_CLOCK.encode(),
                                crate::storage::TEST_FEED.encode(),
                            )
                        };
                        let root = match order {
                            Ordering::Less => reset(matching.generation - 1),
                            Ordering::Equal => matching,
                            Ordering::Greater => reset(matching.generation + 1),
                        };
                        encode(Crc32c::detect(), layout, other, &root, slot, &mut block);
                    }
                    edit(&mut block);
                    bytes[at..at + unit as usize].copy_from_slice(&block);
                };
                assert_eq!(
                    warmed(unit, plant, None),
                    ended,
                    "unit {unit}, slot {slot:?}: {case}"
                );
            }
        }
    }
}

fn longer_slot_a(bytes: &mut [u8], len: u32, unit: u32) {
    use super::super::super::recovery::sealed_tests::reseal;
    use super::super::super::recovery::{FormatId, Slot};
    use super::super::super::volume_fixture::root_of_unit;
    let (len, b) = (len as usize, unit as usize);
    let mut root = root_of_unit(len as u32, FormatId([0x5a; 16]), 3, Slot::A);
    root[8..10].copy_from_slice(&0x8003u16.to_le_bytes());
    bytes[..b].copy_from_slice(&root[..b]);
    bytes[(2 * b).min(len)..len].fill(0);
    reseal(&mut bytes[..len]);
}

const LONGER: [u32; 4] = [20_480, 24_576, 28_672, 32_768];

#[test]
fn a_whole_slot_a_of_20480_to_32768_bytes_beside_a_matching_slot_b_ends_a_labeled_warm_attach_unsupported()
 {
    use super::super::super::recovery::Slot;
    for unit in [4096u32, 8192, 12_288, 16_384] {
        for len in LONGER {
            let third_block_read = unit == 12_288 && len > 24_576;
            assert_eq!(
                warmed(unit, |bytes| longer_slot_a(bytes, len, unit), None),
                Warmed {
                    outcome: MetadataOutcome::Unsupported {
                        slot: Slot::A,
                        version: 0x8003,
                    },
                    restored: 0,
                    writes: 0,
                    past: third_block_read,
                },
                "unit {unit}, slot A of {len} bytes: a read past the root area is the area's third block alone"
            );
        }
    }
}

#[test]
fn a_slot_a_of_20480_to_32768_bytes_with_a_failed_checksum_beside_a_matching_slot_b_opens_warm() {
    type Edit = fn(&mut [u8]);
    let edits: [(&str, Edit); 3] = [
        ("one bit changed at byte 300", |bytes| bytes[300] ^= 1),
        ("the second sector of another write", |bytes| {
            bytes[512..1024].fill(0xA5);
        }),
        ("the first sector zeroed", |bytes| bytes[..512].fill(0)),
    ];
    for unit in [4096u32, 8192, 12_288, 16_384] {
        for len in LONGER {
            for (case, edit) in edits {
                let plant = |bytes: &mut [u8]| {
                    longer_slot_a(bytes, len, unit);
                    edit(bytes);
                };
                assert_eq!(
                    warmed(unit, plant, None),
                    Warmed {
                        outcome: MetadataOutcome::Open,
                        restored: 3,
                        writes: 0,
                        past: true,
                    },
                    "unit {unit}, slot A of {len} bytes: {case}"
                );
            }
        }
    }
}

#[test]
fn a_labeled_warm_attach_behind_a_format_over_a_20480_byte_layout_opens_warm() {
    use super::super::super::recovery::sealed_tests::reseal;
    use super::super::super::recovery::{FormatId, Slot};
    use super::super::super::volume_fixture::root_of_unit;
    for unit in [4096u32, 8192, 12_288, 16_384] {
        let plant = |bytes: &mut [u8]| {
            let mut earlier = root_of_unit(20_480, FormatId([0x5a; 16]), 3, Slot::B);
            earlier[8..10].copy_from_slice(&0x8003u16.to_le_bytes());
            reseal(&mut earlier);
            let from = (2 * unit as usize).max(20_480);
            bytes[from..32_768].copy_from_slice(&earlier[from - 20_480..12_288]);
        };
        assert_eq!(
            warmed(unit, plant, None),
            Warmed {
                outcome: MetadataOutcome::Open,
                restored: 3,
                writes: 0,
                past: true,
            },
            "unit {unit}"
        );
    }
}

#[test]
fn a_labeled_atomic_warm_attach_over_its_own_roots_reads_the_root_area_s_blocks_and_no_more() {
    use super::super::super::recovery::Labeled;
    use super::super::super::volume_fixture::Unit;
    for unit in [4096u32, 8192, 12_288, 16_384] {
        let (store, named, layout, own) = imaged(unit);
        let _unit = Unit::hold(unit);
        let size = u64::from(unit);
        let blocks = |from: u64| (from..32_768u64.div_ceil(size)).map(|n| (n * size, unit));
        assert_eq!(
            labeled_attach(&store, Labeled::Committed(own), (named, layout), None),
            (
                MetadataOutcome::Open,
                blocks(0).chain(blocks(2)).collect::<Vec<_>>()
            ),
            "unit {unit}"
        );
    }
    let (store, named, layout, own) = imaged(16_384);
    let _unit = Unit::hold(16_384);
    assert_eq!(
        labeled_attach(
            &store,
            Labeled::Committed(own),
            (named, layout),
            Some((16_384, 0))
        ),
        (MetadataOutcome::Open, vec![(0, 16_384), (16_384, 16_384)]),
        "a 16,384-byte unit, the read of slot B failed"
    );
}

#[test]
fn a_labeled_atomic_warm_attach_beside_an_unread_slot_b_over_nonzero_bytes_ends_unreadable_below_16384_bytes_and_opens_at_16384()
 {
    use super::super::super::recovery::{Labeled, Slot};
    use super::super::super::volume_fixture::Unit;
    for unit in [4096u32, 8192, 12_288, 16_384] {
        let (store, named, layout, own) = imaged(unit);
        let _unit = Unit::hold(unit);
        let block = u64::from(unit);
        let mut words = crate::storage::seeded::SplitMix64::new(0x0B1A_4C0D_E5EE_D00B);
        for word in store.borrow_mut()[unit as usize..32_768]
            .as_chunks_mut::<8>()
            .0
        {
            *word = words.next_u64().to_le_bytes();
        }
        let before = store.borrow().clone();
        let ended = match unit {
            16_384 => MetadataOutcome::Open,
            _ => MetadataOutcome::SlotUnreadable { slot: Slot::B },
        };
        assert_eq!(
            labeled_attach(
                &store,
                Labeled::Committed(own),
                (named, layout),
                Some((block, 0))
            ),
            (ended, vec![(0, unit), (block, unit)]),
            "unit {unit}: the read of slot B failed, and the device holds no zero byte run from slot B to the root area's end"
        );
        assert!(
            *store.borrow() == before,
            "unit {unit}: the medium is unchanged"
        );
    }
}

#[test]
fn a_whole_slot_a_of_20480_to_32768_bytes_beside_a_slot_b_with_no_root_ends_a_labeled_warm_attach_unsupported_under_each_head()
 {
    use super::super::super::recovery::sealed_tests::reseal;
    use super::super::super::recovery::{FormatId, Head, HeadSlots, Labeled, Slot};
    let first = Labeled::Committed(FormatId([0x44; 16]));
    let heads = [
        None,
        Some(Head {
            slots: HeadSlots::Zeros,
            first,
        }),
        Some(Head {
            slots: HeadSlots::Roots(FormatId([0x5a; 16]), None),
            first,
        }),
        Some(Head {
            slots: HeadSlots::Other,
            first,
        }),
    ];
    for unit in [4096u32, 8192, 12_288, 16_384] {
        for len in LONGER {
            for zeroed in [false, true] {
                for head in heads {
                    let plant = |bytes: &mut [u8]| {
                        longer_slot_a(bytes, len, unit);
                        let b = unit as usize;
                        bytes[b..2 * b].fill(0);
                        if !zeroed {
                            let mut words =
                                crate::storage::seeded::SplitMix64::new(0x510F_B0DE_C0DE_0B0B);
                            for word in bytes[b..2 * b].as_chunks_mut::<8>().0 {
                                *word = words.next_u64().to_le_bytes();
                            }
                        }
                        reseal(&mut bytes[..len as usize]);
                    };
                    assert_eq!(
                        warmed_headed(unit, head, plant, None),
                        Warmed {
                            outcome: MetadataOutcome::Unsupported {
                                slot: Slot::A,
                                version: 0x8003,
                            },
                            restored: 0,
                            writes: 0,
                            past: false,
                        },
                        "unit {unit}, slot A of {len} bytes, slot B zeroed {zeroed}, {head:?}"
                    );
                }
            }
        }
    }
}

#[test]
fn a_root_at_another_layout_s_position_ends_a_labeled_warm_attach_at_an_8192_byte_unit() {
    use super::super::super::recovery::{FormatId, Slot};
    use super::super::super::volume_fixture::root_of_unit;
    let refused = |outcome| Warmed {
        outcome,
        restored: 0,
        writes: 0,
        past: false,
    };
    let own = imaged(8192).3;
    for format in [FormatId([0x5a; 16]), own] {
        for old in [4096u32, 16_384] {
            let plant = |bytes: &mut [u8]| {
                let at = old as usize;
                bytes[at..2 * at].copy_from_slice(&root_of_unit(old, format, 3, Slot::B));
            };
            assert_eq!(
                warmed(8192, plant, None),
                refused(MetadataOutcome::FormatMismatch),
                "a root in slot B of the {old}-byte layout"
            );
        }
    }
}

#[derive(Clone, Copy)]
enum ScanCut {
    Fault(super::super::super::device::sim::Fault),
    Close,
    RefuseNext,
}

#[test]
fn a_warm_bootstrap_at_a_12288_byte_unit_reads_the_activation_unit_in_block_2_alone_and_writes_nothing()
 {
    use super::super::super::device::sim::{Fault, QuiesceMode};
    use super::super::super::device::{DeviceStatus, RefusalReason, SubmitRefusal};
    use super::super::super::recovery::sealed_tests::reseal;
    use super::super::super::recovery::{FormatId, Labeled, Slot};
    use super::super::super::volume_fixture::root_of_unit;
    use crate::failover::records::{ACTIVATION_UNIT, FIRST_SLOT_UNIT};
    const UNIT: u32 = 12_288;
    let activation = ACTIVATION_UNIT as usize * IO_UNIT..FIRST_SLOT_UNIT as usize * IO_UNIT;
    let (store, named, layout, own) = imaged(UNIT);
    store.borrow_mut()[activation.clone()].fill(0xA7);
    let _unit = super::super::super::volume_fixture::Unit::hold(UNIT);
    let clean = store.borrow().clone();
    let run = |label: Labeled, cut: Option<(u64, ScanCut)>| {
        relaunched_under(
            sourced(),
            (&store, 1, false),
            label,
            naming(named, layout, Vec::new()),
            |storage, volume, control| {
                let mut pending = cut;
                for _ in 0..256 {
                    if !volume.readiness().initializing() {
                        break;
                    }
                    if let Some((at, how)) = pending
                        && let Some(&(token, _)) = submitted(control, Operation::Read)
                            .iter()
                            .find(|(_, start)| *start == at)
                    {
                        match how {
                            ScanCut::Fault(fault) => control.fault(token, fault),
                            ScanCut::RefuseNext => control.refuse_next(SubmitRefusal {
                                reason: RefusalReason::InvalidRange,
                                code: None,
                            }),
                            ScanCut::Close => {
                                control.hold(token);
                                control.set_quiesce(QuiesceMode::Reset);
                                for _ in 0..4 {
                                    let _ = volume.close();
                                    super::tests::tick(volume, control);
                                }
                            }
                        }
                        pending = None;
                    }
                    super::tests::tick(volume, control);
                }
                assert!(pending.is_none(), "the cut met its read");
                let reads = device_reads(control);
                assert_eq!(
                    control.capture().accepted,
                    reads.len() as u64,
                    "every command the device accepted is a read"
                );
                assert_eq!(writes(control), 0, "no write request");
                (volume.metadata_outcome(), resident(storage), reads)
            },
        )
    };
    let roots: Vec<(u64, u32)> = (0..3)
        .map(|block| (block * u64::from(UNIT), UNIT))
        .collect();
    let rooted = |unit: u32, format: FormatId| {
        move |bytes: &mut [u8]| {
            let at = unit as usize;
            bytes[at..2 * at].copy_from_slice(&root_of_unit(unit, format, 3, Slot::B));
        }
    };
    let none = |_: &mut [u8]| {};
    let blank = |bytes: &mut [u8]| bytes[..root_area() as usize].fill(0);
    let far = rooted(16_384, FormatId([0x5a; 16]));
    let far_own = rooted(16_384, own);
    let near = rooted(8192, FormatId([0x5a; 16]));
    let damaged = |bytes: &mut [u8]| {
        bytes[8] ^= 0x01;
        bytes[UNIT as usize + 8] ^= 0x01;
    };
    let previous = |bytes: &mut [u8]| {
        let unit = UNIT as usize;
        bytes[8..10].copy_from_slice(&0x8003u16.to_le_bytes());
        reseal(&mut bytes[..unit]);
        bytes[unit..2 * unit].fill(0);
    };
    let version = u16::from_le_bytes([clean[8] ^ 0x01, clean[9]]);
    let committed = Labeled::Committed(own);
    let unread = MetadataOutcome::SlotUnreadable { slot: Slot::B };
    let fail = ScanCut::Fault(Fault::Status(DeviceStatus::Kernel(-5)));
    let short = |units| ScanCut::Fault(Fault::Short { units });
    let (slot_b, block_2) = (u64::from(UNIT), 2 * u64::from(UNIT));
    type Row<'a> = (
        &'a str,
        Labeled,
        &'a dyn Fn(&mut [u8]),
        Option<(u64, ScanCut)>,
        MetadataOutcome,
        usize,
    );
    let rows: [Row<'_>; 16] = [
        ("a load", committed, &none, None, MetadataOutcome::Open, 3),
        (
            "a load under the shared label",
            Labeled::Shared,
            &none,
            None,
            MetadataOutcome::Open,
            2,
        ),
        (
            "a blank root area",
            committed,
            &blank,
            None,
            MetadataOutcome::BlankDevice,
            3,
        ),
        (
            "a blank root area under a pending label",
            Labeled::Pending(own),
            &blank,
            None,
            MetadataOutcome::OtherDevice,
            3,
        ),
        (
            "a blank root area under no label",
            Labeled::Unlabeled,
            &blank,
            None,
            MetadataOutcome::OtherDevice,
            3,
        ),
        (
            "another enrollment's root in the 16,384-byte layout's slot B",
            committed,
            &far,
            None,
            MetadataOutcome::FormatMismatch,
            3,
        ),
        (
            "the label's own root in the 16,384-byte layout's slot B",
            committed,
            &far_own,
            None,
            MetadataOutcome::FormatMismatch,
            3,
        ),
        (
            "another enrollment's root in the 8,192-byte layout's slot B",
            committed,
            &near,
            None,
            MetadataOutcome::SlotUnreadable { slot: Slot::A },
            2,
        ),
        (
            "a damaged version field in both nominal slots",
            committed,
            &damaged,
            None,
            MetadataOutcome::Unsupported {
                slot: Slot::A,
                version,
            },
            2,
        ),
        (
            "a whole root of another version in slot A beside a blank slot B",
            committed,
            &previous,
            None,
            MetadataOutcome::ForeignFormat {
                slot: Slot::A,
                version: 0x8003,
            },
            2,
        ),
        (
            "a failed read of slot B",
            committed,
            &none,
            Some((slot_b, fail)),
            unread,
            2,
        ),
        (
            "a failed read of block 2",
            committed,
            &none,
            Some((block_2, fail)),
            unread,
            3,
        ),
        (
            "a read of block 2 that moves no unit",
            committed,
            &none,
            Some((block_2, short(0))),
            unread,
            3,
        ),
        (
            "a read of block 2 that moves its first unit alone",
            committed,
            &far,
            Some((block_2, short(1))),
            unread,
            3,
        ),
        (
            "a stopped read of block 2",
            committed,
            &none,
            Some((block_2, ScanCut::Close)),
            unread,
            3,
        ),
        (
            "a read of block 2 that the device refuses for good at its submit, armed behind slot B's probe",
            committed,
            &none,
            Some((slot_b, ScanCut::RefuseNext)),
            unread,
            2,
        ),
    ];
    for (case, label, plant, cut, ended, rooting) in rows {
        let mut bytes = clean.clone();
        plant(&mut bytes[..]);
        *store.borrow_mut() = bytes;
        let before = store.borrow().clone();
        assert!(
            before[activation.clone()].iter().all(|&byte| byte == 0xA7),
            "{case}: premise: the activation unit holds its pattern"
        );
        let (outcome, restored, reads) = run(label, cut);
        let loads = ended == MetadataOutcome::Open;
        assert_eq!(
            (outcome, restored),
            (ended, if loads { 3 } else { 0 }),
            "{case}"
        );
        assert!(
            store.borrow()[activation.clone()] == before[activation.clone()],
            "{case}: the activation unit's bytes are unchanged"
        );
        assert!(*store.borrow() == before, "{case}: the medium is unchanged");
        let again = match ended {
            MetadataOutcome::Open => &roots[2..rooting],
            MetadataOutcome::BlankDevice => &roots[..rooting],
            _ => &roots[..0],
        };
        let rooted = [&roots[..rooting], again].concat();
        let (probes, slots) = reads.split_at(rooted.len().min(reads.len()));
        assert_eq!(
            probes, rooted,
            "{case}: the root area's reads, on a load a second read of block 2, and ahead of a blank-device end a second read of each block"
        );
        let named: &[(u64, u32)] = if loads {
            &[(activation.end as u64, 2 * IO_UNIT as u32)]
        } else {
            &[]
        };
        assert_eq!(
            slots, named,
            "{case}: the reads behind the root area's: on a load, the named slot's two units in one read"
        );
        let over: Vec<(u64, u32)> = (reads.iter().copied())
            .filter(|&(start, len)| {
                start < activation.end as u64 && start + u64::from(len) > activation.start as u64
            })
            .collect();
        let twice: Vec<(u64, u32)> = (again.iter().copied())
            .filter(|&(start, _)| start == roots[2].0)
            .collect();
        assert_eq!(
            over,
            [&roots[2..rooting], &twice[..]].concat(),
            "{case}: the commands that overlap the activation unit"
        );
    }
}

/// A record whose suffix is recorded longer than the layout's delta region refuses `Unloadable(Unreadable)`, ahead of
/// the refusal a failed data unit brings: the replay lists the region's end unread, and the stage reads an unread
/// block before it reads the loss. The media holds its slots from unit 1 under a `0x8003` root whose version field is
/// damaged, so the root pair shows no other format and the attach goes on to its load, where every unit of the named
/// slot fails its identity. A record naming the checkpoint with a data unit refuses `StaleWrite` with no suffix and
/// with a suffix as long as the region, and `Unreadable` with a suffix one block longer. A record naming an empty
/// capture opens with nothing resident under the first two and refuses `Unreadable` under the third. No suffix names
/// a certified block, so a block that fails its identity ends a tail and is no damage. Each attach reads the root
/// pair, writes nothing and leaves the media unchanged.
#[test]
fn a_suffix_recorded_longer_than_the_delta_region_refuses_unreadable_ahead_of_a_lost_slot() {
    let region = super::super::super::recovery::delta::blocks(&layout(2));
    let mut seen = Vec::new();
    for (count, units) in [(3, 2), (0, 1)] {
        let (store, _, named, layout, session, _) = checkpointed(count);
        assert_eq!(named.units, units, "the checkpoint's units");
        earlier_layout(&store, &layout);
        store.borrow_mut()[8] ^= 0x01;
        let before = store.borrow().clone();
        for end in [None, Some(region), Some(region + 1)] {
            let ancestry = end.map(|end| Suffix {
                session,
                start: 0,
                certified: 0,
                end,
            });
            let outcome = relaunch_sourced(
                &store,
                1,
                naming(named, layout, Vec::from_iter(ancestry)),
                |storage, volume, control| {
                    load(volume, control);
                    assert_eq!(resident(storage), 0, "{count} entries to {end:?}");
                    assert_eq!(
                        root_reads(control),
                        root_probes(volume),
                        "{count} entries to {end:?}"
                    );
                    assert_eq!(writes(control), 0, "{count} entries to {end:?}");
                    volume.metadata_outcome()
                },
            );
            assert!(*store.borrow() == before, "the media is unchanged");
            seen.push((count, end, outcome));
        }
    }
    let stale = MetadataOutcome::Unloadable(LoadRefusal::StaleWrite);
    let unreadable = MetadataOutcome::Unloadable(LoadRefusal::Unreadable);
    assert_eq!(
        seen,
        [
            (3, None, stale),
            (3, Some(region), stale),
            (3, Some(region + 1), unreadable),
            (0, None, MetadataOutcome::Open),
            (0, Some(region), MetadataOutcome::Open),
            (0, Some(region + 1), unreadable),
        ],
        "the outcome of each checkpoint under each suffix end, over a region of {region} blocks"
    );
}

#[test]
fn a_suffix_past_its_region_records_saved_and_counts_each_failed_or_short_block_read_missed() {
    use super::super::super::device::DeviceStatus;
    use super::super::super::device::sim::Fault;
    use super::super::super::recovery::LoadCause;
    let (store, _, named, layout, session, _) = checkpointed(3);
    let blocks = super::super::super::recovery::delta::blocks(&layout);
    let region = (layout.units - blocks) * IO_UNIT as u64;
    let at = |lsn: u64| region + lsn * IO_UNIT as u64;
    let failed = Fault::Status(DeviceStatus::Kernel(-5));
    let short = Fault::Short { units: 0 };
    let lied = Fault::CorruptSuccess;
    let saved = Some(LoadCause::Saved);
    let cases = [
        (blocks + 1, vec![], (1, 0, 1), saved),
        (blocks + 1, vec![(at(2), lied)], (2, 1, 1), saved),
        (blocks + 1, vec![(at(1), failed)], (2, 1, 1), saved),
        (blocks + 1, vec![(at(1), short)], (2, 1, 1), saved),
        (
            blocks + 1,
            vec![(at(0), failed), (at(2), short)],
            (3, 2, 1),
            saved,
        ),
        (blocks, vec![(at(1), failed)], (1, 1, 0), None),
    ];
    let before = store.borrow().clone();
    for (case, (end, faults, counts, cause)) in cases.into_iter().enumerate() {
        let suffix = Suffix {
            session,
            start: 0,
            certified: 0,
            end,
        };
        let source = naming(named, layout, vec![suffix]);
        relaunch_sourced(&store, 1, source, |storage, volume, control| {
            let mut faulted = Vec::new();
            for _ in 0..128 {
                if !volume.readiness().initializing() {
                    break;
                }
                for (token, start) in slot_submitted(control) {
                    let fault = faults.iter().find(|(at, _)| *at == start);
                    if let (Some(&(_, fault)), false) = (fault, faulted.contains(&start)) {
                        control.fault(token, fault);
                        faulted.push(start);
                    }
                }
                super::tests::tick(volume, control);
            }
            let planned: Vec<u64> = faults.iter().map(|(at, _)| *at).collect();
            assert_eq!(
                faulted, planned,
                "case {case}: each planned read is faulted"
            );
            let starts = slot_starts(control);
            let read = |lsn: u64| starts.iter().filter(|&&start| start == at(lsn)).count();
            let lies = faults.iter().filter(|(_, fault)| *fault == lied).count();
            let returned = faults.iter().all(|(start, _)| *start != at(0));
            let again = |lsn: u64| match lsn {
                0 => returned,
                _ => faults.len() == lies,
            };
            assert!(
                (0..blocks).all(|lsn| read(lsn) == 1 + usize::from(again(lsn))),
                "case {case}: each block is read alone; the block of a first hole that its read returned is read twice, and so is each block behind that tail where no read failed: {starts:?}"
            );
            let refusal = LoadRefusal::Unreadable;
            assert_eq!(
                volume.metadata_outcome(),
                MetadataOutcome::Unloadable(refusal),
                "case {case}"
            );
            let warm = volume.recovery_report().warm;
            assert_eq!(
                (warm.suffix_unread, warm.suffix_missed, warm.suffix_overlong),
                counts,
                "case {case}: unread, missed and overlong"
            );
            assert_eq!(
                warm.disputed_blocks, lies as u64,
                "case {case}: the blocks whose two reads returned other bytes"
            );
            assert_eq!(warm.cause, cause, "case {case}");
            let printed = match cause {
                Some(cause) => format!("LoadRefusal::{refusal:?} cause={cause:?}"),
                None => format!("LoadRefusal::{refusal:?}"),
            };
            let lowest = (0..blocks).find(|&lsn| faults.iter().any(|(start, _)| *start == at(lsn)));
            let second = (0..blocks).filter(|&lsn| again(lsn)).count();
            // The lowest unread block's one faulted read: the kernel result -5, a transfer of 0 bytes, or a
            // completed read whose bytes the second read did not return.
            let ended = |lsn: u64| match faults.iter().find(|(start, _)| *start == at(lsn)) {
                Some((_, fault)) if *fault == failed => "Kernel(-5)",
                Some((_, fault)) if *fault == short => "Short(0)",
                _ => "-",
            };
            let account = match lowest {
                Some(lsn) => format!(
                    " unread_units=0 first_unread_unit=- unread_blocks={} first_unread_lsn={lsn} \
                     disputed_units=0 disputed_blocks={lies} second_reads={second} first_unit_read=- \
                     first_lsn_read={}",
                    faults.len(),
                    ended(lsn)
                ),
                None => String::new(),
            };
            assert_eq!(
                volume.open_reason().to_string(),
                format!("{printed}{account}"),
                "case {case}: the account of the planted failed, short and lying reads"
            );
            assert_eq!(volume.readiness(), State::Withheld, "case {case}");
            assert_eq!(writes(control), 0, "case {case}");
            assert_eq!(resident(storage), 0, "case {case}: nothing installed");
        });
        assert!(
            *store.borrow() == before,
            "case {case}: the media is unchanged"
        );
    }
}

/// The restart at `E = 1` of an attachment with no hold, over a record that names a checkpoint: the authentic
/// recovery, whose warm source is the name. The same record under a standing hold refuses `Unconfirmed` first, with
/// no device call and no bump.
fn restart_over_a_raced_name(slot: u32, capture: u32, units: u32) -> WarmSource {
    use crate::failover::restart::tests as restart_fixture;
    use crate::failover::single_reach::SingleReachCheck;
    use crate::failover::single_reach::tests::{
        Locals, Script, instance, restart_for, restart_store, single,
    };
    let base = single(restart_fixture::shard_record(1), instance());
    let named = NamedCheckpoint {
        slot,
        session: crate::net::ownership::session_of(base.generation.get() as u32, 2),
        capture,
        units,
    };
    let raced = ShardRecord {
        checkpoint: Some(named),
        cut: 0,
        ..base
    };
    let store = restart_store(raced);
    let mut script = Script::new(restart_fixture::own());
    let held = Locals::holding(restart_fixture::sample().0.unwrap(), true);
    let refused = restart_for(restart_fixture::restart().holder, instance())
        .run(
            &mut super::super::super::store_tests::client(&store),
            &held,
            &mut script,
        )
        .map(drop)
        .expect_err("under the hold the restart refuses the name");
    assert_eq!(refused.check, SingleReachCheck::Unconfirmed);
    assert!(script.calls().is_empty(), "no device call under the hold");
    assert_eq!(
        restart_fixture::shard_now(&store),
        raced,
        "no bump under the hold"
    );
    let (restarted, _) = restart_for(restart_fixture::restart().holder, instance())
        .run(
            &mut super::super::super::store_tests::client(&store),
            &restart_fixture::sample(),
            &mut script,
        )
        .expect("the new process's restart reaches the fencing boundary");
    assert_eq!(
        restarted.session().target().attempts,
        2,
        "the restart bumps from E = 1"
    );
    let source = restarted
        .warm()
        .expect("the restart's warm source is the checkpoint the record names")
        .clone();
    assert_eq!(source.named, named);
    source
}

fn load_of(
    store: &Media,
    named: NamedCheckpoint,
    layout: Layout,
) -> (MetadataOutcome, State, usize, (u64, u32)) {
    relaunch_sourced(
        store,
        1,
        |session| {
            WarmSource::new(
                &manifest(named, 0, &[], session.generation().get()),
                layout,
                session,
                &fenced(&[]),
            )
        },
        |storage, volume, control| {
            load(volume, control);
            let report = volume.recovery_report().warm;
            (
                volume.metadata_outcome(),
                volume.readiness(),
                resident(storage),
                (report.installed, report.failed_units),
            )
        },
    )
}

fn unwritten_name(held: NamedCheckpoint, layout: &Layout, units: u32) -> NamedCheckpoint {
    NamedCheckpoint {
        slot: (held.slot + 1) % layout.slots,
        capture: held.capture + 1,
        units,
        ..held
    }
}

#[test]
fn a_name_of_two_units_with_no_bytes_on_the_device_is_the_authentic_recovery_s_warm_source_and_its_load_refuses()
 {
    let (store, _, held, layout, session, _) = checkpointed(0);
    assert_eq!(session, crate::net::ownership::session_of(1, 2));
    let raced = unwritten_name(held, &layout, 2);
    let source = restart_over_a_raced_name(raced.slot, raced.capture, raced.units);
    assert_eq!(source.named.units, 2);
    let before = store.borrow().clone();
    let (outcome, readiness, resident, counts) = load_of(&store, raced, layout);
    assert_eq!(
        outcome,
        MetadataOutcome::Unloadable(LoadRefusal::StaleWrite),
        "every unit of the named slot fails its identity"
    );
    assert_eq!(readiness, State::Withheld);
    assert_eq!((resident, counts.0), (0, 0), "no entry is installed");
    assert!(*store.borrow() == before, "the media is unchanged");
}

#[test]
fn a_name_of_one_unit_with_no_bytes_on_the_device_is_the_authentic_recovery_s_warm_source_and_its_load_opens_empty()
 {
    let (store, _, held, layout, session, _) = checkpointed(0);
    assert_eq!(session, crate::net::ownership::session_of(1, 2));
    let raced = unwritten_name(held, &layout, 1);
    let source = restart_over_a_raced_name(raced.slot, raced.capture, raced.units);
    assert_eq!(source.named.units, 1);
    let before = store.borrow().clone();
    let (outcome, readiness, resident, counts) = load_of(&store, raced, layout);
    assert_eq!(outcome, MetadataOutcome::Open, "unit 0 holds counts alone");
    assert_eq!(readiness, State::Loaded);
    assert_eq!(
        (resident, counts),
        (0, (0, 1)),
        "the read returned, unit 0 failed its identity, and no entry is installed"
    );
    assert!(*store.borrow() == before, "the media is unchanged");
}

#[test]
fn a_name_whose_identity_seeded_bytes_match_is_the_authentic_recovery_s_warm_source_and_its_load_restores_an_entry()
 {
    let (store, entries, held, layout, session, _) = checkpointed(1);
    assert_eq!(session, crate::net::ownership::session_of(1, 2));
    assert_eq!(entries.len(), 1);
    let source = restart_over_a_raced_name(held.slot, held.capture, held.units);
    assert_eq!(source.named.capture, held.capture);
    let (outcome, readiness, resident, counts) = load_of(&store, held, layout);
    assert_eq!(outcome, MetadataOutcome::Open);
    assert_eq!(readiness, State::Loaded);
    assert_eq!(
        (resident, counts),
        (1, (1, 0)),
        "the seeded unit passes the identity check and its entry is restored"
    );
}

/// The recovery module's source, whose documentation holds the corruption table.
const CORRUPTION_TABLE: &str = include_str!("../recovery/mod.rs");

/// The corruption table's header line and the separator line under it, each whole.
const TABLE_HEAD: [&str; 2] = [
    "//! | Row | Unit and reader | Damage and outcome | Class | Action | Tests |",
    "//! |---|---|---|---|---|---|",
];

/// The labels of the corruption table's rows that bear on a warm attach, in the table's order: of the lines of the
/// table in `source`, which run from behind its header line and separator to the first line that is no table line, the
/// first backticked word of each row whose label starts neither `root-` nor `activation-`. A table line is a line of
/// the module's documentation whose text opens with a bar behind any indent, so a row that stands one space further
/// in than the others is read as a row.
///
/// # Panics
///
/// When `source` holds no line equal to the header line, or the line behind it is not the separator, or a row's first
/// cell opens with no backticked label.
fn warm_attach_rows(source: &str) -> Vec<&str> {
    let mut lines = source.lines().skip_while(|&line| line != TABLE_HEAD[0]);
    assert_eq!(
        [lines.next(), lines.next()],
        TABLE_HEAD.map(Some),
        "the corruption table's header line and its separator"
    );
    let rows = lines.map_while(|line| {
        let text = line.strip_prefix("//!")?;
        text.trim_start().strip_prefix('|')
    });
    let rows = rows.map(|row| {
        let label = row.trim_start().strip_prefix('`');
        let (label, _) = (label.and_then(|label| label.split_once('`')))
            .unwrap_or_else(|| panic!("a table row opens with no backticked label: {row}"));
        label
    });
    rows.filter(|label| !label.starts_with("root-") && !label.starts_with("activation-"))
        .collect()
}

/// How a case of the attach table stands to its row: how it makes the row's damage, or why the table leaves the row
/// out. A walked case may also change the certified end, the entry cap or the checkpoint's session that the attach
/// is handed.
enum Mark {
    /// The case changes bytes of a written unit or block, or fails or shortens a read.
    Damage(Walk),
    /// The case encodes a whole unit or block with valid checksums and writes it into the medium.
    Planted(Walk),
    /// The table does not walk the row, for the reason given.
    NotWalked(&'static str),
}

/// One case of the attach table: a warm-attach row of the corruption table, by its label, and the case's mark.
struct Case {
    row: &'static str,
    mark: Mark,
}

/// What a walked case does and what the attach over it shows.
struct Walk {
    touched: Touched,
    /// Applies the case to the medium and to what the attach is handed.
    apply: fn(&Written, &mut Given),
    /// The attach's outcome; its counts, which are the entries installed, the damage set, the untouched set, and
    /// the untouched entries the attach did not install; and the form of that cost. Under a drop those entries are
    /// given up where a clear follows, and under a hold they are not lost.
    shows: (MetadataOutcome, [usize; 4], Form),
    /// Whether the attach shows the row's class: by its recovery report and, for a block row, by the suffix's first
    /// hole as a slot reader of the test decodes the medium the attach read. The class of three rows also requires
    /// that reader's verdict and the entries of its final set: a refusal by a final set of 51 for `attach-unreadable`,
    /// and a passed guard with a final set of 3 for the unit rows `header-session` and `attach-stale-write`.
    /// [`Written::attach`] holds that reader's suffix counts to the report's.
    class: fn(&Shown) -> bool,
}

/// What a walked case changes, plants or leaves unread, which gives its damage set.
enum Touched {
    /// Units of the named slot: the damage set is the entries with a row on them. Unit 0 holds counts and no row.
    Units(&'static [u32]),
    /// A suffix block, by its LSN: the damage set is the entries its record inserts or removes.
    Block(u64),
}

/// The form of what a row costs, by the volume's own rule over the recovery report (`warm_droppable`).
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum Form {
    /// The attach opens and installs every untouched entry.
    Installs,
    /// The attach refuses with a recorded cause of saved state or a limit and nothing unread: droppable by the
    /// volume's rule. A clear of the named checkpoint and a cold reopen, which the obligation record
    /// `refused-warm-load-reopens-cold` holds, are conditional on the host's gates and on a store clear that passes;
    /// the untouched entries are given up where they follow. The table runs no fallback and reads no clear.
    Drop,
    /// The attach refuses and holds: nothing lost, no warm service until a read succeeds.
    Hold,
}

/// The rows a data unit of a slot holds at most, one for each entry of the table's checkpoint.
const UNIT_ROWS: usize = crate::failover::records::UNIT_ENTRIES as usize;

/// The history the attach table writes before each case, on the atomic layout: a checkpoint of 50 entries, the first
/// [`UNIT_ROWS`] on data unit 1 of the named slot and the other nine on data unit 2, written through the tenure's own
/// unit commands, and a suffix of the tenure's session of four blocks of one record each: an insert, the eviction of
/// the checkpoint's sixth row, and two more inserts.
struct Written {
    store: Media,
    /// The checkpoint's entries in row order.
    rows: Vec<CaptureEntry>,
    /// The suffix's records: block `lsn` holds `records[lsn]`.
    records: Vec<Record>,
    named: NamedCheckpoint,
    layout: Layout,
    session: u64,
}

/// What a case hands the attach beside the medium: the checkpoint and the suffix its shard record names, the layout
/// with its entry cap, and the read to fault, by its device start. The fault is one that completes no unit, [`FAILED`]
/// or [`SHORT`]: the test's own reader fails the read at that start whatever the fault.
#[derive(Clone, Copy)]
struct Given {
    named: NamedCheckpoint,
    layout: Layout,
    suffix: Suffix,
    fault: Option<(u64, Fault)>,
}

/// What one attach of the table showed.
#[derive(Debug)]
struct Shown {
    outcome: MetadataOutcome,
    /// The entries the pool holds resident behind the attach.
    resident: usize,
    /// The slots of the pool that hold a row behind the attach, by a walk of every slot's step word.
    rows: usize,
    /// The occupied pairs of the storage's index behind the attach.
    pairs: usize,
    /// The installed set: behind an open attach the identities a capture pass drains, and behind an attach that
    /// refused the identities of the rows that the slots of the pool hold.
    installed: Vec<Identity>,
    /// The volume's own drop rule over the recovery report.
    droppable: bool,
    warm: WarmReport,
    /// The suffix's first hole, as a slot reader of the test decodes the medium the attach read.
    hole: Option<Hole>,
    /// The verdict of that reader's load under the attach's entry cap, whether a rule of the final set decided
    /// its refusal, and the entries of that load's final set.
    read: Option<(Result<(), LoadRefusal>, bool, usize)>,
}

impl Shown {
    /// What `volume` shows once its attach left its initializing states, beside what the load `read`, which a slot
    /// reader of the test decoded from the medium the attach read, gives: the suffix's first hole, the verdict and
    /// the entries of its final set.
    fn of(
        storage: &Storage<TestPlatform>,
        volume: &TestVolume<'_, '_>,
        read: Option<&SlotLoad>,
    ) -> Self {
        let outcome = volume.metadata_outcome();
        let installed = if outcome == MetadataOutcome::Open {
            storage.start_capture(1024, true, 1024).unwrap();
            drain(storage).iter().map(identity_of).collect()
        } else {
            member_rows(storage).iter().map(identity_of).collect()
        };
        let hole = read.and_then(|load| load.suffix.damage.first().or(load.suffix.tails.first()));
        let read = read.map(|load| {
            let entries = load.shards.iter().flatten().map(|chunk| chunk.len());
            (load.verdict, load.refused_by_final_set(), entries.sum())
        });
        Self {
            outcome,
            resident: resident(storage),
            rows: member_rows(storage).len(),
            pairs: index_pairs(storage).len(),
            installed,
            droppable: volume.recovery.warm_droppable(),
            warm: volume.recovery_record().warm,
            hole: hole.copied(),
            read,
        }
    }
}

impl Written {
    /// Writes the history on fresh media: the checkpoint through the tenure writer of the warm simulation tests,
    /// under a fresh session of generation 1 and with no replacement, and the suffix blocks of that session.
    fn new() -> Self {
        let session = crate::storage::next_session();
        let wrote = session.get();
        let content = |n: u8| [&key(n)[..4], &[n; 40][..]].concat();
        let (tenure, _) = super::sim_tests::tenure_replacing(session, 50, content, None);
        let (store, rows, named) = (tenure.media, tenure.entries, tenure.named);
        let (layout, session) = (super::sim_tests::layout(), wrote);
        assert_eq!(named.units, 3, "unit 0 and two data units");
        let mut inserted = inserting(&rows);
        let evicted = remove(&rows[5], Cause::Evict);
        let records = vec![inserted(60), evicted, inserted(61), inserted(62)];
        drop(inserted);
        let written = Self {
            store,
            rows,
            records,
            named,
            layout,
            session,
        };
        for (lsn, record) in (0..).zip(&written.records) {
            written.put_block(lsn, lsn, record);
        }
        written
    }

    /// Writes `record` alone, under `sequence`, as the suffix block `lsn` of the tenure's session.
    fn put_block(&self, lsn: u64, sequence: u64, record: &Record) {
        let block = Block {
            shard: shard(),
            session: self.session,
            lsn,
        };
        let packed = packed_at(block, [(sequence, record)]);
        assert_eq!(packed.len(), 1, "one block a record");
        plant_suffix(&self.store, &self.layout, lsn, &packed);
    }

    /// The device byte at which unit `unit` of the named slot starts.
    fn unit(&self, unit: u32) -> usize {
        let unit = self.layout.prefix_unit(self.named.slot, unit);
        unit.expect("a unit of the named slot") as usize * IO_UNIT
    }

    /// The device byte at which the suffix block `lsn` starts.
    fn block(&self, lsn: u64) -> usize {
        block_start(&self.layout, lsn)
    }

    /// Inverts the medium's byte at `at`.
    fn flip(&self, at: usize) {
        self.store.borrow_mut()[at] ^= 0xFF;
    }

    /// Plants unit `unit` of the named slot as a whole unit with valid checksums: `edit` changes the written unit's
    /// payload and the identity and position its header names, and the header is encoded again over the result.
    fn plant(
        &self,
        unit: u32,
        edit: impl FnOnce(&mut [u8], &mut RecordIdentity, &mut ExtentPosition),
    ) {
        let config = RecordConfig {
            chunk_len: UNIT_LEN as u32,
        };
        let config = config.validate().expect("a unit is a valid chunk length");
        let mut store = self.store.borrow_mut();
        let bytes = &mut store[self.unit(unit)..][..UNIT_LEN];
        let written = claim_header(Crc32c::detect(), &config, bytes);
        let written = written.expect("the written unit's header verifies");
        let (layout, mut identity) = (written.layout, written.identity);
        let mut position = ExtentPosition::FIRST;
        edit(
            &mut bytes[layout.header_bytes()..],
            &mut identity,
            &mut position,
        );
        encode_header(Crc32c::detect(), &layout, &identity, position, bytes).unwrap();
    }

    /// What the attach is handed where a case changes nothing of it: the written checkpoint and the suffix certified
    /// to its end.
    fn given(&self) -> Given {
        let end = self.records.len() as u64;
        Given {
            named: self.named,
            layout: self.layout,
            suffix: Suffix {
                session: self.session,
                start: 0,
                certified: end,
                end,
            },
            fault: None,
        }
    }

    /// The entries an attach over the undamaged history installs, from the rows and the records: each row, then each
    /// insert, that no record removes.
    fn clean(&self) -> Vec<Identity> {
        let effects = self.records.iter().map(effects);
        let removed: Vec<Identity> = effects.clone().filter_map(|(gone, _)| gone).collect();
        let inserted = effects.filter_map(|(_, entry)| entry.map(identity_of));
        let rows = self.rows.iter().map(identity_of);
        rows.chain(inserted)
            .filter(|entry| !removed.contains(entry))
            .collect()
    }

    /// The damage set of `walk`, from the rows and the records.
    fn damaged(&self, walk: &Walk) -> Vec<Identity> {
        match walk.touched {
            Touched::Units(units) => {
                let rows = units.iter().flat_map(|&unit| {
                    let data = (unit as usize).checked_sub(1);
                    data.and_then(|data| self.rows.chunks(UNIT_ROWS).nth(data))
                });
                rows.flatten().map(identity_of).collect()
            }
            Touched::Block(lsn) => {
                let (removed, inserted) = effects(&self.records[lsn as usize]);
                removed
                    .into_iter()
                    .chain(inserted.map(identity_of))
                    .collect()
            }
        }
    }

    /// A case's footprint: the units of the named slot and the suffix blocks whose bytes differ from `before`, the
    /// medium ahead of the case, or at which the read `fault` names starts, each in ascending order.
    ///
    /// # Panics
    ///
    /// When a device unit outside the named slot and the delta region differs or is the one to fault, or the case
    /// changed the medium's length.
    fn footprint(&self, before: &[u8], fault: Option<(u64, Fault)>) -> (Vec<u32>, Vec<u64>) {
        let store = self.store.borrow();
        assert_eq!(
            before.len(),
            store.len(),
            "the case keeps the medium's length"
        );
        let pairs = before.chunks(IO_UNIT).zip(store.chunks(IO_UNIT));
        let differs = pairs.enumerate().filter(|(_, (was, is))| was != is);
        let changed = differs.map(|(unit, _)| unit * IO_UNIT);
        let mut starts: Vec<usize> = changed.chain(fault.map(|(at, _)| at as usize)).collect();
        starts.sort_unstable();
        starts.dedup();
        let region = super::super::super::recovery::delta::blocks(&self.layout);
        let (mut units, mut blocks) = (Vec::new(), Vec::new());
        for start in starts {
            if let Some(unit) = (0..self.named.units).find(|&unit| self.unit(unit) == start) {
                units.push(unit);
            } else if let Some(lsn) = (0..region).find(|&lsn| self.block(lsn) == start) {
                blocks.push(lsn);
            } else {
                panic!("device byte {start} lies outside the named slot and the delta region");
            }
        }
        (units, blocks)
    }

    /// Applies `walk`'s case to the medium and to what the attach is handed, and holds the case to its footprint:
    /// the units and blocks whose bytes it changed or whose read it faults are those `walk.touched` counts. The
    /// footprint reads the slot and the layout the history was written on, so the case keeps the placement the
    /// attach is handed: the slot, its unit count and the layout but its entry cap.
    ///
    /// # Panics
    ///
    /// When the case changes that placement, or the footprint differs from `walk.touched`, as [`Self::footprint`]
    /// reads it.
    fn applied(&self, row: &str, walk: &Walk) -> Given {
        let before = self.store.borrow().clone();
        let mut given = self.given();
        (walk.apply)(self, &mut given);
        let placed = |given: &Given| {
            let layout = given.layout;
            let layout = (layout.units, layout.slots, layout.slot_units);
            (given.named.slot, given.named.units, layout)
        };
        assert_eq!(
            placed(&given),
            placed(&self.given()),
            "{row}: the case keeps the slot, the unit count and the layout but its entry cap"
        );
        let counted = match walk.touched {
            Touched::Units(units) => (units.to_vec(), Vec::new()),
            Touched::Block(lsn) => (Vec::new(), vec![lsn]),
        };
        assert_eq!(
            self.footprint(&before, given.fault),
            counted,
            "{row}: the case changes or leaves unread the units and blocks it counts as its damage"
        );
        given
    }

    /// Runs the reading attach over the medium as `given` names it, faulting the read `given.fault` names, and
    /// returns what it showed once it left its initializing states, withheld where it refuses. The attach changes
    /// nothing: it issues no device write, leaves the medium's bytes as they were, and raises no certified end, the
    /// one change of the shard record a warm load asks of its owner. The shard record is a value the attach reads
    /// through its warm source, with no store behind it, so its equality before and after holds by construction.
    /// The load [`Given::decoded`] reads from the same medium counts the
    /// suffix's damage holes, tails, dropped inserts, unread markers and missed blocks as the attach's report does,
    /// so the first hole it gives is a hole of a decode that agrees with the attach in those five counts.
    fn attach(&self, given: &Given) -> Shown {
        self.attach_on(given, super::sim_tests::storage(1))
    }

    fn attach_on(&self, given: &Given, wide: Storage<TestPlatform>) -> Shown {
        let before = self.store.borrow().clone();
        let record = manifest(given.named, 0, &[given.suffix], 1);
        let kept = record;
        let source = |session: &crate::storage::Session| {
            assert_eq!(session.generation().get(), 1, "the record's generation");
            WarmSource::new(&record, given.layout, session, &fenced(&[]))
        };
        let shown = relaunch_sourced_on(
            wide,
            &self.store,
            1,
            source,
            |storage, volume, control| {
                let mut fault = given.fault;
                for _ in 0..128 {
                    if !volume.readiness().initializing() {
                        break;
                    }
                    if let Some((at, planted)) = fault
                        && let Some((token, _)) = slot_submitted(control)
                            .into_iter()
                            .find(|read| read.1 == at)
                    {
                        control.fault(token, planted);
                        fault = None;
                    }
                    super::tests::tick(volume, control);
                }
                assert_eq!(fault, None, "the read to fault was submitted");
                let readiness = volume.readiness();
                assert!(
                    !readiness.initializing(),
                    "the attach left its initializing states"
                );
                if matches!(volume.metadata_outcome(), MetadataOutcome::Unloadable(_)) {
                    assert_eq!(readiness, State::Withheld, "a refused attach is withheld");
                }
                assert_eq!(writes(control), 0, "the attach issues no device write");
                let opened = volume.metadata_outcome() == MetadataOutcome::Open;
                assert_eq!(
                    raised(volume),
                    opened.then(Vec::new),
                    "an attach that opens raises no certified end, and one that ended short of it has no value"
                );
                let reader = volume.authority.session().get();
                let load = given.decoded(storage, reader, &before);
                let shown = Shown::of(storage, volume, Some(&load));
                let (suffix, warm) = (&load.suffix, &shown.warm);
                assert_eq!(
                    (
                        warm.suffix_damage as usize,
                        warm.suffix_tails as usize,
                        warm.suffix_dropped as usize,
                        warm.suffix_unread as usize,
                        warm.suffix_missed,
                    ),
                    (
                        suffix.damage.len(),
                        suffix.tails.len(),
                        suffix.dropped as usize,
                        suffix.unread.len(),
                        suffix.missed,
                    ),
                    "the attach's report counts the suffix as the test's reader decodes it"
                );
                shown
            },
        );
        assert!(
            *self.store.borrow() == before,
            "the medium's bytes are unchanged"
        );
        assert_eq!(record, kept, "the shard record value is unchanged");
        shown
    }
}

impl Given {
    /// The load a slot reader of the test decodes for the reader session `reader` from `prefix`, the medium's
    /// bytes, of what `self` names: one unit a read, as the attach reads, with the read `self.fault` names failed.
    /// The reader checks entries under the sibling module's limits with the entry cap of `self.layout`, which is
    /// the attach's own cap. The table reads the suffix's first hole from this load, and its verdict and the entries
    /// of its final set for `attach-unreadable` and for `header-session` and `attach-stale-write`, whose slot keeps
    /// no whole entry behind a guard that passed. For a failed block read that hole gives the block: its cause is
    /// this reader's own failed read, and the attach's evidence of the cause is its report's unread-marker and
    /// missed-block counts.
    fn decoded(&self, storage: &Storage<TestPlatform>, reader: u64, prefix: &[u8]) -> SlotLoad {
        let named = (&self.layout, self.named, &[self.suffix][..]);
        let unread = self.fault.map(|(at, _)| at);
        let reader = (reader, self.layout.entries as usize);
        decoded_from(storage, named, reader, (prefix, IO_UNIT as u64, unread))
    }
}

/// Holds what an attach showed against its case and the reference the written rows and records give: the untouched
/// set is each entry of [`Written::clean`] outside the case's damage set. It counts an insert behind a damaged block
/// and leaves out the entry whose tombstone that block held, which is damage; the replay table's untouched set does
/// the reverse. The table counts and judges no cost: a
/// refusal that installs no untouched entry passes where the case states it.
///
/// # Errors
///
/// The first reading that differs, in this order: a row that refuses leaves no resident entry, no slot of the
/// pool holding a row and no pair in the index; the outcome is the
/// case's; an open attach installs exactly the untouched set, each entry once, so no entry of the damage set; the
/// four counts and the form are the case's, and the recovery report counts as many entries installed as the pool
/// holds resident; the attach's report and the medium's first hole, as the test's reader decodes it, show
/// the row's class, with that reader's verdict and the number of entries of its final set for `attach-unreadable`,
/// `header-session` and `attach-stale-write`.
fn judged(walk: &Walk, written: &Written, shown: &Shown) -> Result<[usize; 4], String> {
    let damage = written.damaged(walk);
    let clean = written.clean().into_iter();
    let untouched: Vec<Identity> = clean.filter(|entry| !damage.contains(entry)).collect();
    let (outcome, stated, cost) = walk.shows;
    let refuses = outcome != OPEN;
    if refuses && (shown.resident != 0 || shown.rows != 0 || shown.pairs != 0) {
        let (resident, rows, pairs) = (shown.resident, shown.rows, shown.pairs);
        return Err(format!(
            "a row that refuses installs nothing: {resident} entries are resident, {rows} slots hold a row and the \
             index holds {pairs} pairs"
        ));
    }
    if shown.outcome != outcome {
        return Err(format!("the attach ends {:?}", shown.outcome));
    }
    // The entries of `of` that `from` lacks, by allocation.
    let lacking = |of: &[Identity], from: &[Identity]| -> Vec<u64> {
        let lacks = of.iter().filter(|entry| !from.contains(entry));
        lacks.map(|entry| entry.allocation).collect()
    };
    let left = lacking(&untouched, &shown.installed);
    let outside = lacking(&shown.installed, &untouched);
    let once = shown.installed.len() == untouched.len();
    if !refuses && !(outside.is_empty() && left.is_empty() && once) {
        return Err(format!(
            "an open attach installs the untouched set alone: {} entries installed outside it, {} of its {} not \
             installed, by allocation {outside:x?} and {left:x?}, of {} drained",
            outside.len(),
            left.len(),
            untouched.len(),
            shown.installed.len()
        ));
    }
    let counts = [shown.resident, damage.len(), untouched.len(), left.len()];
    let form = match (refuses, shown.droppable) {
        (false, _) => Form::Installs,
        (true, true) => Form::Drop,
        (true, false) => Form::Hold,
    };
    if (counts, form) != (stated, cost) {
        return Err(format!("the counts and the form are {counts:?} {form:?}"));
    }
    if shown.warm.installed != shown.resident as u64 {
        return Err(format!(
            "the counts and the form are {counts:?} {form:?}, and the recovery report counts {} entries installed",
            shown.warm.installed
        ));
    }
    if !(walk.class)(shown) {
        return Err(format!(
            "the attach's report and the medium's first hole as the test's reader decodes it do not show the row's \
             class: the report {:?}; the first hole {:?}; the reader's verdict, whether a rule of the final set \
             decided its refusal and the number of entries of that set {:?}",
            shown.warm, shown.hole, shown.read
        ));
    }
    Ok(counts)
}

/// Offsets from the documentation of the record header, of the checkpoint payload and of the delta block. In a unit:
/// the header's version, key and `body_len`, and the payload behind a 116-byte header. In a data unit's payload: the
/// rows behind its four count bytes and four zero bytes, and a row's session field. In a block: the first record's
/// body, behind the payload's ten bytes of sequence and part count and the part's 16-byte header.
const VERSION_AT: usize = 8;
const KEY_AT: usize = 16;
const BODY_LEN_AT: usize = 76;
const PAYLOAD_AT: usize = 116;
const ROWS_AT: usize = 8;
const ROW_SESSION_AT: usize = 40;
const RECORD_AT: usize = PAYLOAD_AT + 10 + 16;

/// A read the device fails, and one that returns no unit.
const FAILED: Fault = Fault::Status(super::super::super::device::DeviceStatus::Kernel(-5));
const SHORT: Fault = Fault::Short { units: 0 };
const STALE: MetadataOutcome = MetadataOutcome::Unloadable(LoadRefusal::StaleWrite);
const UNREADABLE: MetadataOutcome = MetadataOutcome::Unloadable(LoadRefusal::Unreadable);
const OPEN: MetadataOutcome = MetadataOutcome::Open;

/// The header mismatch of `unit`, where it is the slot's first damage.
fn header_of(shown: &Shown, unit: u32) -> Option<HeaderMismatch> {
    match shown.warm.first_damage {
        Some(UnitDamage::Header { unit: at, mismatch }) if at == unit => Some(mismatch),
        _ => None,
    }
}

/// The suffix counts of the recovery report: the holes that are damage, the holes that are tails, the inserts
/// dropped behind a first hole, and the unread markers.
fn holes(shown: &Shown) -> (u32, u32, u64, u64) {
    let warm = &shown.warm;
    let unread = warm.suffix_unread;
    (
        warm.suffix_damage,
        warm.suffix_tails,
        warm.suffix_dropped,
        unread,
    )
}

/// Whether the suffix's first hole is block `lsn`, a hole for `cause`.
fn hole_is(shown: &Shown, lsn: u64, cause: BlockHole) -> bool {
    shown.hole == Some(Hole { lsn, cause })
}

/// The attach table: one case for each warm-attach row of the corruption table, in the table's order. A header row
/// is walked on a checkpoint unit, and the rows `block-header` to `suffix-dropped` walk the delta block. The sealed
/// clauses of `unit-chunk` and `block-chunk` are not walked: every case runs the atomic layout, and the standing
/// sealed tests hold them. No case makes its hole by a REPLACE whose new entry fails its check.
const CASES: [Case; 27] = [
    Case {
        row: "header-framing",
        mark: Mark::Damage(Walk {
            touched: Touched::Units(&[2]),
            apply: |written, _| written.flip(written.unit(2) + VERSION_AT),
            shows: (OPEN, [43, 9, 43, 0], Form::Installs),
            class: |shown| matches!(header_of(shown, 2), Some(HeaderMismatch::Version { .. })),
        }),
    },
    // The header's check reads the lengths ahead of the header crc, so one inverted byte of `body_len` in a written
    // unit gives the class with no reseal.
    Case {
        row: "header-lengths",
        mark: Mark::Damage(Walk {
            touched: Touched::Units(&[2]),
            apply: |written, _| written.flip(written.unit(2) + BODY_LEN_AT),
            shows: (OPEN, [43, 9, 43, 0], Form::Installs),
            class: |shown| matches!(header_of(shown, 2), Some(HeaderMismatch::Lengths { .. })),
        }),
    },
    // A key byte changed with no reseal fails the header crc ahead of the identity, here on the unit of 41 rows.
    Case {
        row: "header-checksum",
        mark: Mark::Damage(Walk {
            touched: Touched::Units(&[1]),
            apply: |written, _| written.flip(written.unit(1) + KEY_AT),
            shows: (OPEN, [12, 41, 12, 0], Form::Installs),
            class: |shown| matches!(header_of(shown, 1), Some(HeaderMismatch::HeaderCrc { .. })),
        }),
    },
    // Data unit 2 as the capture before the named one wrote it. An edit with no reseal fails the header crc ahead of
    // the identity, so the case encodes the header again over the earlier identity.
    Case {
        row: "header-identity",
        mark: Mark::Planted(Walk {
            touched: Touched::Units(&[2]),
            apply: |written, _| {
                written.plant(2, |_, identity, _| {
                    identity.allocation -= 1 << 32;
                    identity.version -= 1;
                })
            },
            shows: (OPEN, [43, 9, 43, 0], Form::Installs),
            class: |shown| matches!(header_of(shown, 2), Some(HeaderMismatch::Allocation { .. })),
        }),
    },
    // The record names a checkpoint of a session of the next generation and each unit of the slot is that
    // checkpoint's, so the identity matches and the reader does not admit the session. Every unit fails: the damage
    // set is every row, and the untouched set the suffix's three inserts. The record is of generation 1 and the
    // named session of the next, a name the store's clear refuses: the three are not installed and no clear follows.
    Case {
        row: "header-session",
        mark: Mark::Planted(Walk {
            touched: Touched::Units(&[0, 1, 2]),
            apply: |written, given| {
                given.named.session += 1 << 32;
                for unit in 0..3 {
                    written.plant(unit, |_, identity, _| identity.session += 1 << 32);
                }
            },
            shows: (STALE, [0, 50, 3, 3], Form::Drop),
            class: |shown| {
                let first = header_of(shown, 0);
                let foreign = matches!(first, Some(HeaderMismatch::ForeignSession { .. }));
                let passed = shown.read == Some((Ok(()), false, 3));
                foreign && shown.warm.failed_units == 3 && passed
            },
        }),
    },
    // Data unit 2 under a header that names a payload offset of 4096, encoded again so that its crc checks: the
    // position is compared behind the crc and the identity.
    Case {
        row: "header-position",
        mark: Mark::Planted(Walk {
            touched: Touched::Units(&[2]),
            apply: |written, _| written.plant(2, |_, _, position| position.offset = 4096),
            shows: (OPEN, [43, 9, 43, 0], Form::Installs),
            class: |shown| matches!(header_of(shown, 2), Some(HeaderMismatch::Offset { .. })),
        }),
    },
    Case {
        row: "unit-header",
        mark: Mark::Damage(Walk {
            touched: Touched::Units(&[1]),
            apply: |written, _| written.flip(written.unit(1)),
            shows: (OPEN, [12, 41, 12, 0], Form::Installs),
            class: |shown| matches!(header_of(shown, 1), Some(HeaderMismatch::Magic { .. })),
        }),
    },
    // The first key byte of the unit's first row changes behind a header that verifies, so a unit decode that left
    // the chunk comparison out would install the unit's nine rows.
    Case {
        row: "unit-chunk",
        mark: Mark::Damage(Walk {
            touched: Touched::Units(&[2]),
            apply: |written, _| written.flip(written.unit(2) + PAYLOAD_AT + ROWS_AT),
            shows: (OPEN, [43, 9, 43, 0], Form::Installs),
            class: |shown| shown.warm.first_damage == Some(UnitDamage::Chunk { unit: 2 }),
        }),
    },
    // A reserved byte of the data unit's payload is nonzero under a chunk crc that checks.
    Case {
        row: "unit-data-content",
        mark: Mark::Planted(Walk {
            touched: Touched::Units(&[2]),
            apply: |written, _| written.plant(2, |payload, _, _| payload[6] = 1),
            shows: (OPEN, [43, 9, 43, 0], Form::Installs),
            class: |shown| shown.warm.first_damage == Some(UnitDamage::Content { unit: 2 }),
        }),
    },
    // Unit 0 records four units where the record names three. Unit 0 holds no row, so the damage set is empty and
    // the refusal installs no entry of the undamaged history.
    Case {
        row: "unit-count",
        mark: Mark::Planted(Walk {
            touched: Touched::Units(&[0]),
            apply: |written, _| written.plant(0, |payload, _, _| payload[16] += 1),
            shows: (STALE, [0, 0, 52, 52], Form::Drop),
            class: |shown| {
                let (recorded, named) = (4, 3);
                shown.warm.first_damage == Some(UnitDamage::Units { recorded, named })
            },
        }),
    },
    Case {
        row: "unit-0-counts",
        mark: Mark::Planted(Walk {
            touched: Touched::Units(&[0]),
            apply: |written, _| written.plant(0, |payload, _, _| payload[9] = 1),
            shows: (STALE, [0, 0, 52, 52], Form::Drop),
            class: |shown| shown.warm.first_damage == Some(UnitDamage::Content { unit: 0 }),
        }),
    },
    Case {
        row: "unit-unread",
        mark: Mark::Damage(Walk {
            touched: Touched::Units(&[1]),
            apply: |written, given| given.fault = Some((written.unit(1) as u64, FAILED)),
            shows: (UNREADABLE, [0, 41, 12, 12], Form::Hold),
            class: |shown| {
                let unread = UnitDamage::Unread { unit: 1 };
                let unit = shown.warm.first_damage == Some(unread) && shown.warm.unread_units == 1;
                unit && shown.warm.cause.is_none()
            },
        }),
    },
    // Data unit 2 holds eight of its nine rows under checksums that check, so three intact units hold one row fewer
    // than unit 0 counts.
    Case {
        row: "slot-contradiction",
        mark: Mark::Planted(Walk {
            touched: Touched::Units(&[2]),
            apply: |written, _| {
                written.plant(2, |payload, _, _| {
                    payload[0] -= 1;
                    let last = ROWS_AT + usize::from(payload[0]) * ROW_LEN;
                    payload[last..last + ROW_LEN].fill(0);
                })
            },
            shows: (STALE, [0, 9, 43, 43], Form::Drop),
            class: |shown| {
                let content = UnitDamage::Content { unit: 2 };
                shown.warm.first_damage == Some(content) && shown.warm.failed_units == 0
            },
        }),
    },
    Case {
        row: "slot-repeat",
        mark: Mark::NotWalked(
            "an arrival-order class: no byte of the medium makes a unit arrive twice or out of order",
        ),
    },
    // The block of the eviction loses its magic below the certified end. Its record names a row that the undamaged
    // history removes, so the untouched set is every entry that history installs.
    Case {
        row: "block-header",
        mark: Mark::Damage(Walk {
            touched: Touched::Block(1),
            apply: |written, _| written.flip(written.block(1)),
            shows: (STALE, [0, 1, 52, 52], Form::Drop),
            class: |shown| {
                let Some(Hole { lsn: 1, cause }) = shown.hole else {
                    return false;
                };
                let magic = matches!(cause, BlockHole::Header(HeaderMismatch::Magic { .. }));
                holes(shown) == (1, 0, 2, 0) && magic
            },
        }),
    },
    Case {
        row: "block-chunk",
        mark: Mark::Damage(Walk {
            touched: Touched::Block(3),
            apply: |written, _| written.flip(written.block(3) + RECORD_AT),
            shows: (STALE, [0, 1, 51, 51], Form::Drop),
            class: |shown| holes(shown) == (1, 0, 0, 0) && hole_is(shown, 3, BlockHole::Chunk),
        }),
    },
    // The suffix's last block, at the certified end, holds its insert whole under a sequence number that does not
    // continue block 2's. The block passes its identity and crc checks and its parts do not chain, so the hole is
    // damage where a block that fails its chunk crc is the tail, as `suffix-tail` walks.
    Case {
        row: "block-content",
        mark: Mark::Planted(Walk {
            touched: Touched::Block(3),
            apply: |written, given| {
                given.suffix.certified = 3;
                written.put_block(3, 9, &written.records[3]);
            },
            shows: (STALE, [0, 1, 51, 51], Form::Drop),
            class: |shown| holes(shown) == (1, 0, 0, 0) && hole_is(shown, 3, BlockHole::Content),
        }),
    },
    // The read of block 0 returns no unit.
    Case {
        row: "block-unread",
        mark: Mark::Damage(Walk {
            touched: Touched::Block(0),
            apply: |written, given| given.fault = Some((written.block(0) as u64, SHORT)),
            shows: (UNREADABLE, [0, 1, 51, 51], Form::Hold),
            class: |shown| {
                let unread = hole_is(shown, 0, BlockHole::Unread);
                let missed = shown.warm.suffix_missed == 1 && shown.warm.cause.is_none();
                holes(shown) == (1, 0, 2, 1) && unread && missed
            },
        }),
    },
    // The hole lies at the certified end, ahead of a block that passes its checks.
    Case {
        row: "suffix-damage",
        mark: Mark::Damage(Walk {
            touched: Touched::Block(2),
            apply: |written, given| {
                given.suffix.certified = 2;
                written.flip(written.block(2) + RECORD_AT);
            },
            shows: (STALE, [0, 1, 51, 51], Form::Drop),
            class: |shown| holes(shown) == (1, 0, 1, 0) && hole_is(shown, 2, BlockHole::Chunk),
        }),
    },
    // The hole lies at the certified end and is the suffix's last block: the unflushed tail. The insert it held is
    // the damage set, and the records before it apply.
    Case {
        row: "suffix-tail",
        mark: Mark::Damage(Walk {
            touched: Touched::Block(3),
            apply: |written, given| {
                given.suffix.certified = 3;
                written.flip(written.block(3) + RECORD_AT);
            },
            shows: (OPEN, [51, 1, 51, 0], Form::Installs),
            class: |shown| holes(shown) == (0, 1, 0, 0) && hole_is(shown, 3, BlockHole::Chunk),
        }),
    },
    Case {
        row: "suffix-closed",
        mark: Mark::NotWalked(
            "an ancestry class: the table's record names one suffix, and the stop needs a later suffix of another session",
        ),
    },
    // The suffix's first block is the hole, and the two inserts behind it are dropped and named.
    Case {
        row: "suffix-dropped",
        mark: Mark::Damage(Walk {
            touched: Touched::Block(0),
            apply: |written, _| written.flip(written.block(0) + RECORD_AT),
            shows: (STALE, [0, 1, 51, 51], Form::Drop),
            class: |shown| holes(shown) == (1, 0, 2, 0) && hole_is(shown, 0, BlockHole::Chunk),
        }),
    },
    // The first row of data unit 2 carries the key of the first row of data unit 1 under checksums that check, so
    // the guard finds a shared key.
    Case {
        row: "guard-refusal",
        mark: Mark::Planted(Walk {
            touched: Touched::Units(&[2]),
            apply: |written, _| {
                let shared = written.rows[0].key;
                written.plant(2, |payload, _, _| {
                    payload[ROWS_AT..][..32].copy_from_slice(&shared)
                })
            },
            shows: (
                MetadataOutcome::Unloadable(LoadRefusal::Key),
                [0, 9, 43, 43],
                Form::Drop,
            ),
            class: |shown| {
                shown.warm.first_damage.is_none() && shown.warm.cause == Some(LoadCause::Saved)
            },
        }),
    },
    // The row's second clause. The layout caps the entries at the slot's own 50, so the slot's rows stay within the
    // cap. The case's premises: with every read whole the history's final set of 52 refuses `Entries`, a drop, and
    // the final set of 51 with the last suffix block outside the suffix refuses `Entries` too. With that block
    // inside the suffix and its read failed the final set is the same 51: the load the test's reader decodes under
    // the same cap with the same read failed refuses `Entries` by its final set, and at the attach that verdict
    // yields to `Unreadable`. The case states the form of the failed read; under this cap an attach whose reads all
    // succeed refuses `Entries`, the drop of the first premise.
    Case {
        row: "attach-unreadable",
        mark: Mark::Damage(Walk {
            touched: Touched::Block(3),
            apply: |written, given| {
                given.layout.entries = 50;
                let entries = MetadataOutcome::Unloadable(LoadRefusal::Entries);
                let capped = |final_set| Some((Err(LoadRefusal::Entries), true, final_set));
                let whole = written.attach(given);
                let drops = (whole.outcome, whole.droppable);
                assert_eq!(drops, (entries, true), "the cap drops");
                assert_eq!(whole.read, capped(52), "the whole history's final set");
                let mut short = *given;
                (short.suffix.certified, short.suffix.end) = (3, 3);
                let cut = written.attach(&short);
                assert_eq!(cut.outcome, entries, "the cap binds");
                assert_eq!(
                    cut.read,
                    capped(51),
                    "the final set with the last block cut"
                );
                given.fault = Some((written.block(3) as u64, FAILED));
            },
            shows: (UNREADABLE, [0, 1, 51, 51], Form::Hold),
            class: |shown| {
                let unread = hole_is(shown, 3, BlockHole::Unread);
                let missed = shown.warm.suffix_missed == 1 && shown.warm.cause.is_none();
                let capped = shown.read == Some((Err(LoadRefusal::Entries), true, 51));
                holes(shown) == (1, 0, 0, 1) && unread && missed && capped
            },
        }),
    },
    // The row's third clause: both data units fail their chunk crc, so the slot keeps no whole entry.
    Case {
        row: "attach-stale-write",
        mark: Mark::Damage(Walk {
            touched: Touched::Units(&[1, 2]),
            apply: |written, _| {
                written.flip(written.unit(1) + PAYLOAD_AT + ROWS_AT);
                written.flip(written.unit(2) + PAYLOAD_AT + ROWS_AT);
            },
            shows: (STALE, [0, 50, 3, 3], Form::Drop),
            class: |shown| {
                let saved = shown.warm.cause == Some(LoadCause::Saved);
                let passed = shown.read == Some((Ok(()), false, 3));
                shown.warm.failed_units == 2 && saved && passed
            },
        }),
    },
    // The suffix's last block, at the certified end, is the sealed encoding's block of the same shard, session and
    // LSN. Of the row's two standing behaviors the case states the drop: the recorded cause is `Limit` with nothing
    // unread, droppable by the volume's rule. A clear of the named checkpoint is conditional on the host's gates and
    // on a store clear that passes, and the case reads none. The other, the hold of a host restart that runs no
    // fallback, with the same checkpoint named, is what the corruption table's row states, and the table does not
    // walk it.
    Case {
        row: "attach-other-encoding",
        mark: Mark::Planted(Walk {
            touched: Touched::Block(3),
            apply: |written, given| {
                given.suffix.certified = 3;
                let block = Block {
                    shard: shard(),
                    session: written.session,
                    lsn: 3,
                };
                let sealed = packed_sectored_at(block, 3, &written.records[3..]);
                plant_suffix(&written.store, &written.layout, 3, &sealed);
            },
            shows: (
                MetadataOutcome::Unloadable(LoadRefusal::OtherEncoding),
                [0, 1, 51, 51],
                Form::Drop,
            ),
            class: |shown| {
                let key = hole_is(shown, 3, BlockHole::Header(HeaderMismatch::Key));
                holes(shown) == (0, 1, 0, 0) && key && shown.warm.cause == Some(LoadCause::Limit)
            },
        }),
    },
    // The first row of data unit 2 is an entry of a session of the next generation, which the reader does not
    // admit, under checksums that check.
    Case {
        row: "withheld-entry",
        mark: Mark::Planted(Walk {
            touched: Touched::Units(&[2]),
            apply: |written, _| {
                let foreign = (written.session + (1 << 32)).to_le_bytes();
                let session = ROWS_AT + ROW_SESSION_AT;
                written.plant(2, |payload, _, _| {
                    payload[session..][..8].copy_from_slice(&foreign)
                })
            },
            shows: (
                MetadataOutcome::Unloadable(LoadRefusal::Unrestorable),
                [0, 9, 43, 43],
                Form::Drop,
            ),
            class: |shown| {
                shown.warm.slot_withheld == 1 && shown.warm.cause == Some(LoadCause::Saved)
            },
        }),
    },
];

/// The attach table: for each warm-attach row of the corruption table, what a warm attach over that row's damage
/// installs and what it leaves out, as counts. The case list is held to the table: it names the rows the test reads
/// from the recovery module's source, in order, so a row with no case fails here. An attach over the undamaged
/// history installs the 52 entries the rows and records give. Each walked case writes the history anew, applies its
/// damage, which [`Written::applied`] holds to the units and blocks the case counts as its damage set, runs the
/// reading attach and holds what it shows to the case through [`judged`]: the outcome, the entries
/// installed, the damage set, the untouched set, the untouched entries left out, and the form by the volume's own
/// drop rule. Every attach issues no device write, leaves the medium's bytes as they were and raises no certified
/// end. The test prints one line a row.
#[test]
fn each_warm_attach_row_of_the_corruption_table_installs_and_leaves_out_what_its_case_counts() {
    let rows: Vec<&str> = CASES.iter().map(|case| case.row).collect();
    assert_eq!(
        rows,
        warm_attach_rows(CORRUPTION_TABLE),
        "one case for each warm-attach row of the corruption table, in the table's order"
    );
    let undamaged = Walk {
        touched: Touched::Units(&[]),
        apply: |_, _| {},
        shows: (OPEN, [52, 0, 52, 0], Form::Installs),
        class: |shown| {
            let clean = holes(shown) == (0, 0, 0, 0) && shown.hole.is_none();
            shown.warm.first_damage.is_none() && clean
        },
    };
    let walked = |row: &str, walk: &Walk| {
        let written = Written::new();
        let given = written.applied(row, walk);
        let shown = written.attach(&given);
        judged(walk, &written, &shown).unwrap_or_else(|differs| panic!("{row}: {differs}"))
    };
    walked("the undamaged history", &undamaged);
    for case in &CASES {
        let (mark, walk) = match &case.mark {
            Mark::Damage(walk) => ("damage", walk),
            Mark::Planted(walk) => ("planted unit", walk),
            Mark::NotWalked(reason) => {
                println!("{:<22} not walked: {reason}", case.row);
                continue;
            }
        };
        let [installed, damage, untouched, left] = walked(case.row, walk);
        let (outcome, _, form) = walk.shows;
        let cost = match form {
            Form::Installs => "left out",
            Form::Drop => {
                "not installed: droppable by the volume's rule, given up where the host's gates and the store's clear pass"
            }
            Form::Hold => "held back: a hold, nothing lost, no warm service until a read succeeds",
        };
        println!(
            "{:<22} {mark:<13} {:<28} installed {installed:>2}, damage set {damage:>2}, untouched {untouched:>2}, {left:>2} {cost}",
            case.row,
            format!("{outcome:?}"),
        );
    }
}

/// Control of the case list's comparison. A row whose label stands without backticks, added to the recovery module's
/// table, has no case; the reading of the table refuses it and leaves it out of no list.
#[test]
#[should_panic(expected = "a table row opens with no backticked label:  unit-new | ")]
fn control_a_row_of_the_corruption_table_with_a_plain_label_fails_the_reading_of_the_table() {
    let head = TABLE_HEAD.join("\n");
    let row = "//! | unit-new | Checkpoint unit | Damage | `unit-new` | skip | `a_test` |";
    let planted = CORRUPTION_TABLE.replacen(&head, &format!("{head}\n{row}"), 1);
    assert_ne!(
        planted, CORRUPTION_TABLE,
        "premise: the row stands in the table"
    );
    warm_attach_rows(&planted);
}

/// Control of the reading's end. A row that stands one space further in than the table's rows, added behind the
/// last of them, is a row of the rendered table and has no case. The reading gives its label behind the table's own,
/// so the case list's comparison fails for it.
#[test]
fn control_a_row_behind_the_last_row_of_the_corruption_table_with_a_wider_indent_is_read_as_a_row()
{
    let rows = CORRUPTION_TABLE
        .lines()
        .skip_while(|&line| line != TABLE_HEAD[0]);
    let last = rows.take_while(|line| line.starts_with("//! |")).last();
    let last = last.expect("the table's last row");
    let row = "//!  | `unit-new` | Checkpoint unit | Damage | `unit-new` | skip | `a_test` |";
    let planted = CORRUPTION_TABLE.replacen(last, &format!("{last}\n{row}"), 1);
    assert_ne!(
        planted, CORRUPTION_TABLE,
        "premise: the row stands behind the table's last row"
    );
    let mut labels = warm_attach_rows(CORRUPTION_TABLE);
    labels.push("unit-new");
    assert_eq!(
        warm_attach_rows(&planted),
        labels,
        "the reading gives the added row's label behind the table's own"
    );
}

/// The 4,096-byte recovery input budget covers one window charge.
#[test]
fn each_walked_row_of_the_attach_table_shows_its_case_under_limits_of_one_window_charge() {
    let one = || {
        super::sim_tests::storage_changed(|config| {
            let recovery = &mut config.volume.recovery;
            (recovery.input_bytes, recovery.output_bytes) = (4096, 98_304);
        })
    };
    for case in &CASES {
        let (Mark::Damage(walk) | Mark::Planted(walk)) = &case.mark else {
            continue;
        };
        let written = Written::new();
        let given = written.applied(case.row, walk);
        let shown = written.attach_on(&given, one());
        let counts = judged(walk, &written, &shown);
        let counts = counts.unwrap_or_else(|differs| panic!("{}: {differs}", case.row));
        assert_eq!(counts, walk.shows.1, "{}", case.row);
    }
}

/// The attach of what `given` names over `written`'s medium as the sibling module stages a decoded load: the volume
/// assumes the load [`Given::decoded`] reads from the medium, once the planted `edit` changed it. What it shows
/// stands beside the first hole and the verdict of that load with no edit.
fn assumed(written: &Written, given: &Given, edit: Edit) -> Shown {
    let prefix = written.store.borrow().clone();
    let load = |storage: &Storage<TestPlatform>, reader| {
        let mut load = given.decoded(storage, reader, &prefix);
        edit(&mut load);
        load
    };
    let wide = || super::sim_tests::storage(1);
    relaunch_in(
        wide,
        &written.store,
        &[],
        load,
        |storage, volume, control| {
            settle(volume, control);
            let reader = volume.authority.session().get();
            let read = given.decoded(storage, reader, &prefix);
            Shown::of(storage, volume, Some(&read))
        },
    )
}

/// The walk of the table's case of `row`.
///
/// # Panics
///
/// When the table holds no walked case of `row`.
fn walk_of(row: &str) -> &'static Walk {
    let case = CASES.iter().find(|case| case.row == row);
    let Some(Mark::Damage(walk) | Mark::Planted(walk)) = case.map(|case| &case.mark) else {
        panic!("{row} is a walked case of the table");
    };
    walk
}

/// Control of the attach table. A volume assumes the load a slot reader decodes under the damage of the rows
/// `suffix-damage` and `block-unread`, each behind one planted edit of the load: the damage hole is recorded as the
/// suffix's tail, which marks the load installable, and the unread block is cleared from the load with its hole and
/// its count of one missed block. The unedited loads refuse as their cases state, and the judge accepts them. Each
/// edited load stages with no missed block and installs its entries, and the table's judge fails by its first
/// reading, that a row that refuses installs nothing.
#[test]
fn control_a_load_planted_installable_under_a_damage_hole_or_an_unread_block_fails_the_attach_table()
 {
    let planted: [(&str, Edit); 2] = [
        ("suffix-damage", |load| {
            let hole = load.suffix.damage.pop().expect("the damage hole");
            load.suffix.tails.push(hole);
        }),
        ("block-unread", |load| {
            assert_eq!(load.suffix.missed, 1, "the load counts its unread block");
            load.suffix.unread.clear();
            load.suffix.damage.clear();
            load.suffix.missed = 0;
        }),
    ];
    for (row, edit) in planted {
        let walk = walk_of(row);
        let written = Written::new();
        let given = written.applied(row, walk);
        let unedited = assumed(&written, &given, |_| {});
        assert_eq!(
            (unedited.outcome, unedited.resident),
            (walk.shows.0, 0),
            "{row}: the unedited load refuses and installs nothing"
        );
        assert_eq!(
            judged(walk, &written, &unedited),
            Ok(walk.shows.1),
            "{row}: the judge accepts the unedited load"
        );
        let shown = assumed(&written, &given, edit);
        assert_eq!(
            (shown.outcome, shown.warm.suffix_missed),
            (OPEN, 0),
            "{row}: the edited load stages with no missed block and opens"
        );
        let refused = judged(walk, &written, &shown).expect_err("the judge fails the planted load");
        assert!(
            refused.starts_with("a row that refuses installs nothing"),
            "{row}: {refused}"
        );
    }
}

/// A change of one field of what an attach showed.
type Misreading = fn(&mut Shown);

/// The judge's refusal of the attach of `row`'s case read with one field changed: the case's attach as the table
/// runs it, which the judge accepts with the case's counts, then `edit` of what the attach showed.
fn misread(row: &str, edit: Misreading) -> String {
    let walk = walk_of(row);
    let written = Written::new();
    let given = written.applied(row, walk);
    let mut shown = written.attach(&given);
    assert_eq!(
        judged(walk, &written, &shown),
        Ok(walk.shows.1),
        "{row}: the judge accepts the attach as it showed"
    );
    edit(&mut shown);
    judged(walk, &written, &shown).expect_err("the judge fails the edited reading")
}

/// The second clause of the volume's drop rule, which no row of the attach table decides: a refusal with a recorded
/// cause of saved state holds where a block or a unit went unread. Over the history of `guard-refusal`, whose
/// planted row refuses `Key` and is droppable with every read whole, the read of suffix block 0 fails, and then
/// the read of unit 0 of the named slot. Each attach refuses `Key` with the recorded cause `Saved`, installs
/// nothing, counts the block missed or the unit unread, and is not droppable.
#[test]
fn a_refusal_with_a_recorded_cause_holds_where_a_block_or_a_unit_went_unread() {
    let walk = walk_of("guard-refusal");
    let written = Written::new();
    let mut given = written.applied("guard-refusal", walk);
    let whole = written.attach(&given);
    assert_eq!(
        judged(walk, &written, &whole),
        Ok(walk.shows.1),
        "with every read whole the row is droppable"
    );
    for (at, unread) in [(written.block(0), (1, 0)), (written.unit(0), (0, 1))] {
        given.fault = Some((at as u64, FAILED));
        let held = written.attach(&given);
        assert_eq!((held.outcome, held.resident), (walk.shows.0, 0), "{at}");
        assert_eq!(
            (
                held.warm.cause,
                held.warm.suffix_missed,
                held.warm.unread_units
            ),
            (Some(LoadCause::Saved), unread.0, unread.1),
            "{at}: the recorded cause stands beside the unread count"
        );
        assert!(!held.droppable, "{at}: a read failed, so the refusal holds");
    }
}

/// Control of the judge's second reading, the outcome. The attach of `suffix-damage` refuses `StaleWrite`; read as
/// a refusal `Unreadable`, with nothing else changed, it fails the judge by the outcome.
#[test]
fn control_a_refusal_read_with_another_outcome_fails_the_attach_table_by_its_outcome() {
    let refused = misread("suffix-damage", |shown| shown.outcome = UNREADABLE);
    assert_eq!(refused, "the attach ends Unloadable(Unreadable)");
}

/// Control of the judge's third reading, the installed set of an open attach. The attach of `unit-chunk` opens and
/// installs its 43 untouched entries; read with one of them left out of the installed set, or with one of them in it
/// twice, or with one of them in the place of another, a list of the set's own length, it fails the judge by the set.
#[test]
fn control_an_open_attach_read_without_an_untouched_entry_fails_the_attach_table_by_its_installed_set()
 {
    let refused = misread("unit-chunk", |shown| {
        shown.installed.pop().expect("an installed entry");
    });
    assert!(
        refused.starts_with(
            "an open attach installs the untouched set alone: 0 entries installed outside it, 1 of its 43 not installed"
        ),
        "{refused}"
    );
    let refused = misread("unit-chunk", |shown| {
        shown.installed.extend_from_within(..1);
    });
    assert_eq!(
        refused,
        "an open attach installs the untouched set alone: 0 entries installed outside it, 0 of its 43 not installed, \
         by allocation [] and [], of 44 drained"
    );
    let refused = misread("unit-chunk", |shown| {
        shown.installed.pop().expect("an installed entry");
        shown.installed.extend_from_within(..1);
    });
    assert!(
        refused.starts_with(
            "an open attach installs the untouched set alone: 0 entries installed outside it, 1 of its 43 not installed"
        ) && refused.ends_with(", of 43 drained"),
        "{refused}"
    );
}

/// Control of the judge's fourth reading, the counts and the form. The attach of `suffix-damage` refuses and is
/// droppable by the volume's rule; read as not droppable, it fails the judge by the form, a hold where the case
/// states a drop. Read with a recovery report of one entry installed beside a pool that holds none, it fails by the
/// counts, and so does the open attach of `unit-chunk` read with a report of one entry fewer than its pool holds.
#[test]
fn control_a_droppable_refusal_read_as_a_hold_fails_the_attach_table_by_its_counts_and_form() {
    let refused = misread("suffix-damage", |shown| shown.droppable = false);
    assert_eq!(refused, "the counts and the form are [0, 1, 51, 51] Hold");
    let refused = misread("suffix-damage", |shown| shown.warm.installed = 1);
    assert_eq!(
        refused,
        "the counts and the form are [0, 1, 51, 51] Drop, and the recovery report counts 1 entries installed"
    );
    let refused = misread("unit-chunk", |shown| shown.warm.installed = 42);
    assert_eq!(
        refused,
        "the counts and the form are [43, 9, 43, 0] Installs, and the recovery report counts 42 entries installed"
    );
}

/// Control of the judge's fifth reading, the row's class. The attach of `unit-chunk` reports a failed chunk check
/// of data unit 2 as the slot's first damage, and the test's reader decodes block 2 of `suffix-damage` as the
/// suffix's first hole; read with no first damage, or with no first hole, each fails the judge by the class.
#[test]
fn control_a_report_read_without_its_first_damage_or_hole_fails_the_attach_table_by_its_class() {
    let edits: [(&str, Misreading); 2] = [
        ("unit-chunk", |shown| shown.warm.first_damage = None),
        ("suffix-damage", |shown| shown.hole = None),
    ];
    for (row, edit) in edits {
        let refused = misread(row, edit);
        assert!(
            refused.starts_with(
                "the attach's report and the medium's first hole as the test's reader decodes it do not show the row's class"
            ),
            "{row}: {refused}"
        );
    }
}

pub(crate) use super::super::super::recovery::checkpoint_tests::canonical;

/// The checkpoint row of each present member of `storage`, in [`canonical`] order, with a capture pass in flight or
/// none. The read leaves the pool's count of gate holds as it was, by which the owner's maintenance wakes. It panics
/// where the capture mutex is held.
pub(crate) fn member_rows(storage: &Storage<TestPlatform>) -> Vec<CaptureEntry> {
    let pool = storage.pool();
    let capture = pool.capture_lock().expect("the capture mutex is free");
    let mut access = pool.lock().expect("the pool gate is sound");
    let mut tables = access.tables();
    let members = (0..pool.records().len()).filter(|slot| pool.capture_step(&capture, *slot) != 0);
    let rows = members.map(|slot| {
        pool.capture_entry(&mut tables, slot)
            .expect("a member's row")
            .0
    });
    canonical(rows.collect())
}

/// The occupied pairs of `storage`'s index, each with its shard and the slot identity it names, every bucket of
/// every shard in order. It panics where the storage is no longer live.
pub(crate) fn index_pairs(storage: &Storage<TestPlatform>) -> Vec<Binding> {
    let mut pairs = Vec::new();
    let read = storage.bindings_into(&mut pairs);
    read.expect("the storage is live");
    pairs
}

/// The counter of the pass in flight and the first slot that its walk has not visited: `None` with no pass in flight
/// and behind an abandoned one.
pub(crate) fn walk_at(storage: &Storage<TestPlatform>) -> Option<(u32, usize)> {
    let capture = storage
        .pool()
        .capture_lock()
        .expect("the capture mutex is free");
    let cursor = capture.cursor().ok()?;
    Some((capture.counter(), cursor))
}

/// Whether the side list of the pass in flight holds `rows`, in the order of their removal, and no other row.
pub(crate) fn side_list_holds(storage: &Storage<TestPlatform>, rows: &[CaptureEntry]) -> bool {
    let capture = storage.pool().capture_lock();
    let capture = capture.expect("the capture mutex is free");
    *capture.side_kept() == rows.to_vec().into()
}

/// `Ok` where `bytes`, one unit, decode as delta block `lsn` of `session` with each record that stands whole in it. A
/// pad passes, and so does a block that opens or ends inside a record.
pub(crate) fn block_decodes(bytes: &[u8], session: u64, lsn: u64) -> Result<(), BlockHole> {
    use super::super::super::recovery::delta::{Assembler, decode};
    let block = Block {
        shard: shard(),
        session,
        lsn,
    };
    let parts = decode(Crc32c::detect(), block, session, bytes, Vec::new())?;
    let mut assembler = Assembler::default();
    let mut parts = parts.into_iter();
    parts.try_for_each(|part| fed(&mut assembler, part).map(drop))
}

/// The delta block `lsn` of `session` that continues the session's log at record number `seq` with `record`.
pub(crate) fn next_block(session: u64, (lsn, seq): (u64, u64), record: &Record) -> Vec<u8> {
    let first = Block {
        shard: shard(),
        session,
        lsn,
    };
    let blocks = packed_at(first, [(seq, record)]);
    assert_eq!(blocks.len(), 1, "the record fits one block");
    blocks[0].to_vec()
}

#[path = "warm_lost_unit_tests.rs"]
mod lost_unit_tests;

#[path = "warm_read_ahead_tests.rs"]
mod ahead;
#[path = "warm_read_last_unit_tests.rs"]
mod last_unit;
#[path = "warm_wrong_read_tests.rs"]
mod wrong_reads;
