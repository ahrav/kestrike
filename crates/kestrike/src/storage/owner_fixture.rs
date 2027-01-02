//! A simulated storage stack for network-owner tests: an indexed storage whose objects span several fragments, a buffer arena with read-response buffers for each request slot, an attached volume over a seeded simulated disk, and published objects.

use super::AllocationId;
use super::SlotState;
use super::StorageCharges;
use super::StorageConfig;
use super::completed::Completed;
pub(crate) use super::coverage_replay_tests::{
    Names as CoverageNames, Replay as CoverageReplay, Step as CoverageStep,
};
use super::device::sim::{Capture, Captured, Event};
use super::device::{BufferArena, CommandToken, DeviceRange, Operation};
use super::layout::IO_UNIT;
pub(crate) use super::lease::INTERPOSE_BEFORE_RETAIN;
use super::owner::Storage;
use super::publish_tests::{TRIES, budget, index_config, storage_config, storage_from};
use super::record::{Crc32c, ExtentPosition, RecordIdentity, encode_header, framing};
use super::remove::{InvalidateError, Invalidation};
use super::volume_fixture::arena_with;
pub(crate) use super::writable::{INTERPOSE_BEFORE_REVALIDATION, LENT};
pub(crate) use super::writable_tests::{reserve, reserve_at, try_reserve_at, try_reserve_version};
use crate::index::IndexConfig;
use crate::index::Key;
use crate::index::{Bucket, Identity};

pub(crate) use super::device::sim::{Fault, QuiesceMode, SimControl, SimDisk, Unwind};
pub(crate) use super::evict::Commit;
pub(crate) use super::extent::work_bound;
pub(crate) use super::sequence_read_tests::{LAST as SEQUENCE_LAST, Plant};
pub(crate) use super::test_platform::TestPlatform;
pub(crate) use super::volume_fixture::{
    BUFFER, DEPTH, Device, MEDIA, SESSION, TICK, attach_shaped, device_with, open_polled,
    read_back, writes,
};

/// A storage of eight slots with four read operation records, whose objects hold up to three buffers of body and 64 bytes of metadata, each with up to `object_rights` rights.
pub(crate) fn storage(object_rights: usize) -> Storage<TestPlatform> {
    storage_with(object_rights, CHUNK_LEN)
}

/// Record chunk length of [`storage`].
pub(crate) const CHUNK_LEN: u32 = 8192;

/// Body cap of [`storage`]'s objects: three read buffers.
pub(crate) const BODY_CAP: u32 = 3 * BUFFER;

/// [`storage`] whose volume reads one command ahead: a read may hold a second command outstanding, from its first command on.
pub(crate) fn storage_reading_ahead(object_rights: usize) -> Storage<TestPlatform> {
    storage_reading_ahead_by(object_rights, 1)
}

/// [`storage`] whose volume reads `read_ahead` commands ahead of a read's current one.
pub(crate) fn storage_reading_ahead_by(
    object_rights: usize,
    read_ahead: u8,
) -> Storage<TestPlatform> {
    storage_configured(object_rights, 8192, read_ahead)
}

/// [`storage`] with a record chunk of `chunk_len` bytes.
fn storage_with(object_rights: usize, chunk_len: u32) -> Storage<TestPlatform> {
    storage_configured(object_rights, chunk_len, 0)
}

fn storage_configured(
    object_rights: usize,
    chunk_len: u32,
    read_ahead: u8,
) -> Storage<TestPlatform> {
    storage_shaped(object_rights, chunk_len, read_ahead, 64)
}

/// [`storage`] whose objects carry up to `metadata_cap` metadata bytes.
pub(crate) fn storage_with_metadata(metadata_cap: usize) -> Storage<TestPlatform> {
    storage_shaped(8, 8192, 0, metadata_cap)
}

/// [`storage_with_metadata`] over 512 units with one sequence arena root,
/// so an object whose metadata spans several extents is placed as a
/// sequence.
pub(crate) fn sequence_storage_with_metadata(metadata_cap: usize) -> Storage<TestPlatform> {
    sequence_storage_shaped(
        metadata_cap,
        Shape {
            units: 512,
            slots: 8,
        },
    )
}

/// As [`sequence_storage_with_metadata`], with the volume's units and slots
/// set by `shape`.
pub(crate) fn sequence_storage_shaped(metadata_cap: usize, shape: Shape) -> Storage<TestPlatform> {
    let config = sequence_config(metadata_cap, shape);
    indexed(&config, super::publish_tests::BATCH_MAX, shape.slots)
}

/// A storage over `shape` with one sequence arena root whose objects carry
/// up to `body_cap` body bytes and 64 bytes of metadata, so an object whose
/// body spans several extents is placed as a sequence. Its watermarks are
/// [`floor_marks`] of the largest such object.
pub(crate) fn sequence_storage_with_body(body_cap: usize, shape: Shape) -> Storage<TestPlatform> {
    sequence_storage_for_puts(body_cap, shape, (4, PUTS, PUTS as usize))
}

/// [`sequence_storage_with_body`] with `read_ops` read records. The single index shard holds `fills` fill records. `low_units` covers `puts` largest-object promises, one per permitted PUT. Fills past the eight whose two lease credits each the fixture's lease limit holds raise that limit to two credits a fill and one a read record.
pub(crate) fn sequence_storage_for_puts(
    body_cap: usize,
    shape: Shape,
    limits: (u32, u32, usize),
) -> Storage<TestPlatform> {
    sequence_storage_retiring(body_cap, shape, limits, (2, 1))
}

/// `charges` counts largest-object charges in the retired allowance; `units` adds individual storage units.
pub(crate) fn sequence_storage_retiring(
    body_cap: usize,
    shape: Shape,
    (read_ops, puts, fills): (u32, u32, usize),
    (charges, units): (u64, u64),
) -> Storage<TestPlatform> {
    sequence_storage_changed(
        body_cap,
        shape,
        (read_ops, puts, fills),
        (charges, units),
        |_| {},
    )
}

pub(crate) fn sequence_storage_changed(
    body_cap: usize,
    shape: Shape,
    (read_ops, puts, fills): (u32, u32, usize),
    (charges, units): (u64, u64),
    joins: impl FnOnce(&mut super::VolumeConfig),
) -> Storage<TestPlatform> {
    let mut config = sequence_config_reading(64, shape, read_ops);
    config.body_cap = body_cap;
    joins(&mut config.volume);
    if fills > config.lease_limit / 2 {
        config.lease_limit = 2 * fills + read_ops as usize;
    }
    config.volume.maintenance = None;
    let largest = largest_charge(&config);
    let allowance = charges * largest + units;
    config.volume.maintenance = Some(floor_marks(&config, puts, allowance));
    sharded(
        &config,
        super::publish_tests::BATCH_MAX,
        &[shape.slots],
        &[fills],
    )
}

fn sequence_config(metadata_cap: usize, shape: Shape) -> StorageConfig {
    sequence_config_reading(metadata_cap, shape, 4)
}

fn sequence_config_reading(metadata_cap: usize, shape: Shape, read_ops: u32) -> StorageConfig {
    let mut config = sized_config((8, CHUNK_LEN, 0, metadata_cap), read_ops, shape);
    config.volume.block_roots = 1;
    config
}

/// Each index shard can exhaust its `fills` fill records while the other shard still has free records.
pub(crate) fn two_shard_sequence_storage(
    metadata_cap: usize,
    shape: Shape,
    fills: usize,
) -> Storage<TestPlatform> {
    let config = sequence_config(metadata_cap, shape);
    sharded(
        &config,
        super::publish_tests::BATCH_MAX,
        &[crate::index::shard_room(shape.slots, 2); 2],
        &[fills; 2],
    )
}

fn storage_shaped(
    object_rights: usize,
    chunk_len: u32,
    read_ahead: u8,
    metadata_cap: usize,
) -> Storage<TestPlatform> {
    storage_sized(
        (object_rights, chunk_len, read_ahead, metadata_cap),
        super::publish_tests::BATCH_MAX,
        4,
        FIXTURE,
    )
}

/// A storage's volume units and object slots.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) struct Shape {
    pub(crate) units: usize,
    pub(crate) slots: usize,
}

/// The metadata prefix of [`storage_prefixed_as`] and [`storage_warm_as`], in units: the root area, the activation
/// record, three slots of two units and a delta region of nine blocks.
pub(crate) const PREFIX_UNITS: u64 = 24;

/// The shape of [`storage`]: 128 units and eight slots.
pub(crate) const FIXTURE: Shape = Shape {
    units: 128,
    slots: 8,
};

/// [`storage`] over `shape`'s units and slots with records chunked every
/// `chunk_len` bytes.
pub(crate) fn storage_shaped_as(shape: Shape, chunk_len: u32) -> Storage<TestPlatform> {
    storage_sized(
        (8, chunk_len, 0, 64),
        super::publish_tests::BATCH_MAX,
        4,
        shape,
    )
}

/// A storage on the attach shape `attach` whose largest object is one whole extent: the shape's read operations, read
/// commands, read-ahead, metadata commands and write join, over [`FIXTURE`]'s slots and the payload units of eight
/// of the shape's buffers, room for eight whole extents. Its caps admit a body of up to one extent's payload and
/// metadata of zero bytes, its `low_units` is the structural floor of [`PUTS`] promises, and each object admits a
/// read right for each read operation in `attach`.
pub(crate) fn storage_of_extents(attach: super::AttachShape) -> Storage<TestPlatform> {
    let extent = attach.buffer_bytes as usize / IO_UNIT;
    let units = 8 * extent;
    let mut volume = crate::storage::test_volume(units * IO_UNIT, FIXTURE.slots);
    (volume.read_ops, volume.read_commands) = (attach.read_ops, attach.read_commands);
    (volume.read_ahead, volume.metadata_commands) = (attach.read_ahead, attach.metadata_commands);
    volume.write_join = attach.write_join;
    volume.alloc_search_words = work_bound(units as u64, FIXTURE.slots, extent as u64);
    let fixture = storage_config(FIXTURE.slots);
    let mut config = StorageConfig {
        body_cap: super::EXTENT_PAYLOAD as usize,
        metadata_cap: Some(0),
        object_rights: fixture.object_rights.max(attach.read_ops as usize),
        volume,
        ..fixture
    };
    let largest = largest_charge(&config);
    config.volume.maintenance = Some(floor_marks(&config, PUTS, largest));
    indexed(&config, super::publish_tests::BATCH_MAX, FIXTURE.slots)
}

/// [`storage_shaped_as`] over a metadata prefix of [`PREFIX_UNITS`] units, which holds a records layout of three
/// two-unit slots and a delta region past them.
pub(crate) fn storage_prefixed_as(shape: Shape, chunk_len: u32) -> Storage<TestPlatform> {
    let config = prefixed(sized_config((8, chunk_len, 0, 64), 4, shape));
    indexed(&config, super::publish_tests::BATCH_MAX, shape.slots)
}

/// `config` with its volume's metadata prefix grown to [`PREFIX_UNITS`] units ahead of the same payload.
fn prefixed(mut config: StorageConfig) -> StorageConfig {
    grow_prefix(&mut config.volume, PREFIX_UNITS);
    config
}

/// Grows `volume`'s metadata prefix to `units` units ahead of the same payload.
///
/// # Panics
///
/// When `units` is below the prefix `volume` holds.
pub(crate) fn grow_prefix(volume: &mut super::VolumeConfig, units: u64) {
    let added = units
        .checked_sub(volume.metadata_units)
        .expect("the prefix grows");
    volume.raw_bytes += added as usize * super::IO_UNIT;
    volume.metadata_units = units;
}

/// [`storage_prefixed_as`] whose recovery limits admit a warm attach: a warm read holds `checkpoint::WINDOWS` live jobs
/// plus one job per destination, so `volume.recovery.jobs` is `WINDOWS + 2`, which covers the fixture's one destination
/// and one more job, and `volume.recovery.adopt` lets one tick receive the terminals of that many jobs.
pub(crate) fn storage_warm_as(shape: Shape, chunk_len: u32) -> Storage<TestPlatform> {
    let mut config = prefixed(sized_config((8, chunk_len, 0, 64), 4, shape));
    let jobs = (super::checkpoint::WINDOWS + 2) as u32;
    (config.volume.recovery.jobs, config.volume.recovery.adopt) = (jobs, jobs);
    indexed(&config, super::publish_tests::BATCH_MAX, shape.slots)
}

/// [`storage_shaped_as`] whose volume keeps one read command, so a read
/// that holds it leaves every other read of the volume waiting.
pub(crate) fn storage_reading_one_command(shape: Shape, chunk_len: u32) -> Storage<TestPlatform> {
    storage_with_read_share(shape, chunk_len, 4, 1)
}

/// [`storage_shaped_as`] with `read_ops` read operation records, of which
/// at most `read_commands` hold a device command at once; the others wait
/// for a command to free.
pub(crate) fn storage_with_read_share(
    shape: Shape,
    chunk_len: u32,
    read_ops: u32,
    read_commands: u32,
) -> Storage<TestPlatform> {
    storage_sharing_reads(shape, chunk_len, (read_ops, read_commands), 0)
}

/// [`storage_with_read_share`] whose volume reads `read_ahead` commands ahead of a read's current one.
pub(crate) fn storage_sharing_reads(
    shape: Shape,
    chunk_len: u32,
    (read_ops, read_commands): (u32, u32),
    read_ahead: u8,
) -> Storage<TestPlatform> {
    let mut config = sized_config((8, chunk_len, read_ahead, 64), read_ops, shape);
    config.volume.read_commands = read_commands;
    indexed(&config, super::publish_tests::BATCH_MAX, shape.slots)
}

/// [`storage`] whose index admits batches of `batch_max` keys and whose
/// volume keeps `read_ops` read operation records and
/// `min(read_ops, DEPTH - 2)` read commands, so at least two of the fixture
/// device's `DEPTH` queue slots stay with writes.
pub(crate) fn storage_windowed(batch_max: usize, read_ops: u32) -> Storage<TestPlatform> {
    storage_sized((8, 8192, 0, 64), batch_max, read_ops, FIXTURE)
}

fn storage_sized(
    object: (usize, u32, u8, usize),
    batch_max: usize,
    read_ops: u32,
    shape: Shape,
) -> Storage<TestPlatform> {
    indexed(
        &sized_config(object, read_ops, shape),
        batch_max,
        shape.slots,
    )
}

pub(crate) fn storage_apart(
    shape: Shape,
    read_ops: u32,
    body_cap: usize,
    (allowance, apart, spare_rights): (u64, u64, usize),
    object_rights: usize,
) -> Storage<TestPlatform> {
    let mut config = sized_config((object_rights, CHUNK_LEN, 0, 64), read_ops, shape);
    config.body_cap = body_cap;
    config.volume.maintenance = None;
    let largest = largest_charge(&config);
    config.volume.maintenance = Some(super::VolumeWatermarks {
        apart_units: apart * largest,
        read_units: largest,
        spare_rights,
        ..floor_marks(&config, PUTS, allowance * largest)
    });
    sharded(
        &config,
        super::publish_tests::BATCH_MAX,
        &[shape.slots],
        &[PUTS as usize],
    )
}

pub(crate) fn storage_leasing(lease_limit: usize) -> Storage<TestPlatform> {
    let config = StorageConfig {
        lease_limit,
        ..sized_config((8, CHUNK_LEN, 0, 64), 4, FIXTURE)
    };
    indexed(&config, super::publish_tests::BATCH_MAX, FIXTURE.slots)
}

fn sized_config(
    (object_rights, chunk_len, read_ahead, metadata_cap): (usize, u32, u8, usize),
    read_ops: u32,
    shape: Shape,
) -> StorageConfig {
    let mut volume = crate::storage::test_volume(shape.units * super::IO_UNIT, shape.slots);
    volume.read_ops = read_ops;
    // Two queue slots stay with writes, one for each peer's PUT; the one metadata slot comes out of the read share.
    volume.read_commands = read_ops.min(u32::from(DEPTH) - 2) - 1;
    volume.read_ahead = read_ahead;
    volume.record = super::record::RecordConfig { chunk_len };
    let mut config = StorageConfig {
        body_cap: BODY_CAP as usize,
        metadata_cap: Some(metadata_cap),
        object_rights,
        volume,
        ..storage_config(shape.slots)
    };
    let largest = largest_charge(&config);
    config.volume.maintenance = Some(floor_marks(&config, PUTS, largest));
    config
}

thread_local! {
    /// While `UNPLACED` is `true`, a warm load leaves the members of a part in the order of their installs, as a build
    /// ahead of the order in parts did.
    pub(crate) static UNPLACED: std::cell::Cell<bool> = const { std::cell::Cell::new(false) };
}

/// The PUTs the default fixtures cover: their `low_units` is the structural
/// floor of this many promises, [`storage`]'s index grants this many fill
/// records, and the owner tests' `OWNER.put.puts` equals it.
pub(crate) const PUTS: u32 = 2;

/// Watermarks for `config` whose retired allowance `T` is `retired_units`
/// and whose `low_units` is the structural floor of `puts` PUTs;
/// `min_free_slots` is one.
///
/// # Panics
///
/// If `config` with those watermarks fails validation, or the floor is
/// undefined.
pub(crate) fn floor_marks(
    config: &StorageConfig,
    puts: u32,
    retired_units: u64,
) -> super::VolumeWatermarks {
    let mut probe = *config;
    probe.volume.maintenance = None;
    let mut marks = super::VolumeWatermarks {
        low_units: probe
            .validate()
            .expect("a valid configuration")
            .placeable_ceiling(),
        min_free_slots: 1,
        retired_units,
        apart_units: u64::MAX,
        read_units: 0,
        spare_rights: 0,
    };
    probe.volume.maintenance = Some(marks);
    marks.low_units = probe
        .validate()
        .expect("a valid configuration")
        .structural_floor(puts)
        .expect("a floor within the payload units");
    marks
}

/// The charged units of `config`'s largest object, record headers and padding included, as validation computes them.
pub(crate) fn largest_charge(config: &StorageConfig) -> u64 {
    config
        .validate()
        .expect("a valid configuration")
        .largest_geometry()
        .total_units()
}

/// [`storage`] over `units` units whose clean reserve `reserve` derives from the charged units of the largest object; `T` is that charge and `low_units` the structural floor of [`PUTS`] PUTs.
pub(crate) fn storage_marked(
    units: usize,
    reserve: impl FnOnce(u64) -> u64,
) -> Storage<TestPlatform> {
    let shape = Shape { units, ..FIXTURE };
    let mut config = sized_config((8, CHUNK_LEN, 0, 64), 4, shape);
    let largest = largest_charge(&config);
    config.volume.reserve_units = reserve(largest);
    config.volume.maintenance = Some(floor_marks(&config, PUTS, largest));
    indexed(&config, super::publish_tests::BATCH_MAX, shape.slots)
}

/// The default watermarks use the largest object's validated charge and the structural floor for [`PUTS`] PUTs; returning `None` disables watermark maintenance.
pub(crate) fn storage_watched(
    marks: impl FnOnce(super::VolumeWatermarks) -> Option<super::VolumeWatermarks>,
) -> Storage<TestPlatform> {
    storage_watched_over(FIXTURE.slots, marks)
}

pub(crate) fn storage_watched_over(
    slots: usize,
    marks: impl FnOnce(super::VolumeWatermarks) -> Option<super::VolumeWatermarks>,
) -> Storage<TestPlatform> {
    let shape = Shape { slots, ..FIXTURE };
    let mut config = sized_config((8, CHUNK_LEN, 0, 64), 4, shape);
    config.volume.maintenance = config.volume.maintenance.and_then(marks);
    indexed(&config, super::publish_tests::BATCH_MAX, slots)
}

/// The engine charges of [`storage`]'s configuration, and that storage
/// initialized with its engine budget at `engine` bytes, ticked as
/// [`storage`] ticks.
pub(crate) fn storage_budgeted(
    engine: impl FnOnce(StorageCharges) -> usize,
) -> (
    StorageCharges,
    Result<Storage<TestPlatform>, super::InitFailure>,
) {
    let mut config = sized_config((8, CHUNK_LEN, 0, 64), 4, FIXTURE);
    let (fill_records, shards) = ([PUTS as usize], [FIXTURE.slots]);
    let index = IndexConfig {
        fills: &fill_records,
        batch_max: super::publish_tests::BATCH_MAX,
        ..index_config(&shards, (1, 1), 1)
    };
    let validated = config.validate().unwrap();
    let geometry = index.validate(&validated).unwrap();
    let charges = StorageCharges::of(&validated, Some(&geometry)).unwrap();
    config.engine_budget = engine(charges);
    let validated = config.validate().unwrap();
    let geometry = index.validate(&validated).unwrap();
    let placement = super::PlacementConfig { control_home: 0 };
    let platform = TestPlatform::heap(super::publish_tests::PAGE);
    let storage = Storage::initialize_indexed(&validated, geometry, &placement, platform);
    (charges, storage.map(ticked))
}

/// [`storage_windowed`] at the fixture's batch size whose one index shard
/// keeps `fills` fill records, so that many fills of distinct keys are in
/// progress at once.
pub(crate) fn storage_filling(read_ops: u32, fills: usize) -> Storage<TestPlatform> {
    let config = sized_config((8, CHUNK_LEN, 0, 64), read_ops, FIXTURE);
    sharded(
        &config,
        super::publish_tests::BATCH_MAX,
        &[FIXTURE.slots],
        &[fills],
    )
}

/// The fixture supports `fills` concurrent fills of distinct keys.
pub(crate) fn storage_filling_watched(
    fills: usize,
    slots: usize,
    min_free_slots: usize,
) -> Storage<TestPlatform> {
    storage_filling_allowed(fills, slots, min_free_slots, 8)
}

/// [`storage_filling_watched`] whose retired allowance is `allowed` charges of its largest object.
pub(crate) fn storage_filling_allowed(
    fills: usize,
    slots: usize,
    min_free_slots: usize,
    allowed: u64,
) -> Storage<TestPlatform> {
    let shape = Shape { units: 512, slots };
    let mut config = sized_config((8, CHUNK_LEN, 0, 64), 4, shape);
    config.lease_limit = config.lease_limit.max(2 * fills + 4);
    config.volume.maintenance = None;
    let allowance = allowed * largest_charge(&config);
    let marks = floor_marks(&config, PUTS, allowance);
    config.volume.maintenance = Some(super::VolumeWatermarks {
        min_free_slots,
        ..marks
    });
    sharded(&config, super::publish_tests::BATCH_MAX, &[slots], &[fills])
}

/// [`storage_filling`] at `read_ops` read records whose index keeps a fill record for each of `puts` PUTs and whose
/// `low_units` is the structural floor of `puts` promises, for an owner whose PUT cap passes [`PUTS`].
pub(crate) fn storage_for_puts(read_ops: u32, puts: u32) -> Storage<TestPlatform> {
    let mut config = sized_config((8, CHUNK_LEN, 0, 64), read_ops, FIXTURE);
    let largest = largest_charge(&config);
    config.volume.maintenance = Some(floor_marks(&config, puts, largest));
    sharded(
        &config,
        super::publish_tests::BATCH_MAX,
        &[FIXTURE.slots],
        &[puts as usize],
    )
}

pub(crate) fn storage_joining(write_join: u32) -> Storage<TestPlatform> {
    let mut config = sized_config((8, CHUNK_LEN, 0, 64), 4, FIXTURE);
    config.lease_limit = config.lease_limit.max(2 * PUTS as usize);
    config.volume.write_join = write_join;
    indexed(&config, super::publish_tests::BATCH_MAX, FIXTURE.slots)
}

pub(crate) fn storage_sharing_tails(object_rights: usize) -> Storage<TestPlatform> {
    let mut config = prefixed(sized_config((object_rights, CHUNK_LEN, 0, 64), 4, FIXTURE));
    config.lease_limit = config.lease_limit.max(2 * PUTS as usize);
    config.volume.shared_tails = true;
    config.volume.kept_tails = FIXTURE.slots;
    let storage = indexed(&config, super::publish_tests::BATCH_MAX, FIXTURE.slots);
    storage.pool().tail_units().permit();
    storage.pool().tail_units().formed();
    storage
}

fn indexed(config: &StorageConfig, batch_max: usize, slots: usize) -> Storage<TestPlatform> {
    sharded(config, batch_max, &[slots], &[PUTS as usize])
}

/// A storage over `config` whose index shard `s` holds `slots[s]` slots and
/// `fills[s]` fill records, its clock reading tick 1.
fn sharded(
    config: &StorageConfig,
    batch_max: usize,
    slots: &[usize],
    fills: &[usize],
) -> Storage<TestPlatform> {
    let index = IndexConfig {
        fills,
        batch_max,
        ..index_config(slots, (1, 1), 1)
    };
    storage_from_configs(config, &index)
}

pub(crate) fn unindexed(slot_count: usize) -> Storage<TestPlatform> {
    let validated = super::publish_tests::storage_config(slot_count)
        .validate()
        .unwrap();
    let placement = super::PlacementConfig { control_home: 0 };
    let platform = TestPlatform::heap(super::publish_tests::PAGE);
    Storage::initialize(&validated, &placement, platform).unwrap()
}

/// A storage over heap memory built from `config` and `index`, its clock always reading tick 1, for a test that derives every limit itself.
///
/// # Panics
///
/// If either configuration fails validation or the storage fails to initialize.
pub(crate) fn storage_from_configs(
    config: &StorageConfig,
    index: &IndexConfig<'_>,
) -> Storage<TestPlatform> {
    ticked(storage_from(
        config,
        index,
        TestPlatform::heap(super::publish_tests::PAGE),
    ))
}

/// An arena of `read` read-response buffers and four receive-write buffers.
pub(crate) fn arena(read: u32) -> BufferArena<TestPlatform> {
    arena_with(read, 4)
}

/// Publishes `payload` under `key`, its first `metadata` bytes as metadata, through `device`, dropping the publisher's lease.
pub(crate) fn publish<'s>(
    storage: &'s Storage<TestPlatform>,
    device: &mut Device<'s, '_>,
    key: &Key,
    metadata: usize,
    payload: &[u8],
) {
    publish_until(storage, device, key, metadata, payload, u64::MAX);
}

pub(crate) fn publish_until<'s>(
    storage: &'s Storage<TestPlatform>,
    device: &mut Device<'s, '_>,
    key: &Key,
    metadata: usize,
    payload: &[u8],
    deadline: u64,
) {
    let mut fill = reserve(storage, key, metadata, payload.len() - metadata).expect("a fill");
    device.fill(&mut fill, payload);
    let lease = fill
        .publish(&mut device.volume, deadline, TRIES, &mut budget())
        .expect("published");
    drop(lease);
    device.persist_journal();
}

pub(crate) fn expiry_cursor(storage: &Storage<TestPlatform>) -> usize {
    let live = storage.live_pool().unwrap();
    let mut access = live.lock().unwrap();
    access.tables().state.cursor_expiry
}

pub(crate) fn residents(storage: &Storage<TestPlatform>) -> usize {
    storage
        .pool_report()
        .unwrap()
        .ledger
        .unwrap()
        .slots
        .resident
}

/// Publishes under `key` an object of `count` extents through `device`:
/// a fill of its last [`SEQUENCE_LAST`] bytes, so the index names the
/// object, then the extents before it placed and every extent's record
/// written by the fixture, `plant` writing one extent differently. Returns
/// the object's payload, metadata first.
pub(crate) fn publish_sequence<'s>(
    storage: &'s Storage<TestPlatform>,
    device: &mut Device<'s, '_>,
    key: &Key,
    count: u32,
    metadata: usize,
    plant: Option<Plant>,
) -> Vec<u8> {
    let mut fill = reserve(storage, key, metadata, SEQUENCE_LAST - metadata).expect("a fill");
    device.fill(&mut fill, &[0; SEQUENCE_LAST]);
    let lease = fill
        .publish(&mut device.volume, u64::MAX, TRIES, &mut budget())
        .expect("published");
    let id = lease.id();
    drop(lease);
    super::sequence_read_tests::plant_sequence(
        storage,
        &device.control,
        id,
        *key,
        count,
        metadata,
        plant,
    )
}

pub(crate) fn set_clock(storage: &Storage<TestPlatform>, samples: &[Option<u64>]) {
    storage.platform.ticks(samples);
}

/// A reader of the blocks of `session` in `shard`'s suffix, given each with its LSN and the bytes of its unit, in LSN
/// order. It gives the records that a block holds whole, and `None` when the unit does not verify as that block, its
/// payload's checksum included, when the bytes do not decode as it, when the block does not continue the sequence of
/// the one read ahead of it, when it opens or ends inside a record, and when it is a pad, which holds no record. A
/// caller ends its read at the first `None`.
///
/// The check by [`verifies`](super::recovery::delta::verifies) stands apart from the decoder's own. It holds a block's
/// envelope and checksum, and neither the block's content nor how its parts are put together.
pub(crate) fn whole_suffix_records(
    (shard, session): (crate::net::ownership::Shard, u64),
) -> impl FnMut(u64, &[u8]) -> Option<Vec<super::warm_sim::SuffixRecord>> {
    use super::recovery::delta::{Assembler, Block, decode, verifies};
    let (crc, write) = (Crc32c::detect(), super::device::BlockWrite::Atomic);
    let mut assembler = Assembler::default();
    move |lsn, block| {
        let expected = Block {
            shard,
            session,
            lsn,
        };
        if !verifies(crc, write, expected, session, block) {
            return None;
        }
        let parts = decode(crc, expected, session, block, Vec::new()).ok()?;
        let closed = (parts.last()).is_some_and(|(head, _)| head.index + 1 == head.count);
        assembler.admit(&parts).ok()?;
        let mut records = Vec::new();
        for part in parts {
            records.extend(super::recovery::delta_tests::fed(&mut assembler, part).ok()?);
        }
        closed.then_some(records)
    }
}

/// The blocks of `session` in `shard`'s suffix that hold `records` in order from delta block `lsn` on, one unit each, the
/// first record at sequence `seq`. A record that the rest of a block cannot hold goes on in the next block, which so
/// opens inside it.
pub(crate) fn suffix_blocks(
    (shard, session, lsn): (crate::net::ownership::Shard, u64, u64),
    seq: u64,
    records: &[super::warm_sim::SuffixRecord],
) -> Vec<Box<[u8; IO_UNIT]>> {
    let first = super::recovery::delta::Block {
        shard,
        session,
        lsn,
    };
    super::recovery::delta_tests::packed_at(first, (seq..).zip(records))
}

/// A valid pad as delta block `lsn` of `session` in `shard`'s suffix, a command of its own. It holds no record, and a load
/// reads on behind it.
pub(crate) fn suffix_pad(
    (shard, session, lsn): (crate::net::ownership::Shard, u64, u64),
) -> Box<[u8; IO_UNIT]> {
    let block = super::recovery::delta::Block {
        shard,
        session,
        lsn,
    };
    let write = super::device::BlockWrite::Atomic;
    super::recovery::delta_tests::pad_unit(write, block, 0, |_| {})
}

/// `unit` with another payload's checksum in its header, where it holds delta block `lsn` of `session` in `shard`'s
/// suffix, and `None` where it does not verify as that block. The decoder refuses the result by the checksum alone: the
/// header passes each of its checks, which come first, and the payload's bytes are the unit's own.
pub(crate) fn missummed(
    (shard, session, lsn): (crate::net::ownership::Shard, u64, u64),
    unit: &[u8],
) -> Option<Box<[u8; IO_UNIT]>> {
    use super::recovery::delta::{Block, BlockHole, decode, room, seal, verifies};
    let (crc, write) = (Crc32c::detect(), super::device::BlockWrite::Atomic);
    let block = Block {
        shard,
        session,
        lsn,
    };
    if !verifies(crc, write, block, session, unit) {
        return None;
    }
    let payload = &unit[IO_UNIT - room()..];
    let mut other = payload.to_vec();
    other[0] ^= 1;
    let mut missummed = seal(crc, block, &other);
    missummed[IO_UNIT - room()..].copy_from_slice(payload);
    let refused = decode(crc, block, session, &missummed[..], Vec::new()).err();
    assert_eq!(refused, Some(BlockHole::Chunk), "the checksum alone fails");
    Some(missummed)
}

/// Until the returned guard drops, the decoder of suffix blocks on the calling thread admits a block by its magic
/// alone, whatever its checksums hold.
pub(crate) fn admit_by_magic() -> impl Drop {
    super::recovery::sealed_tests::magic_alone()
}

pub(crate) fn ask_sweep(storage: &Storage<TestPlatform>) {
    storage.live_pool().unwrap().ask_sweep();
}

/// The records that `block`, the bytes of one unit, holds complete as delta block `lsn` of `session` in `shard`'s
/// suffix, and whether the block ends at a record's end. `None` when the bytes do not decode as that block. A part of a
/// record whose rest lies in another block gives no record and hides none beside it.
///
/// It takes a block written under [`BlockWrite::Atomic`](super::device::BlockWrite::Atomic) alone. A valid block written
/// under `Sealed` gives `None`, whatever records it holds, so over a device of that form this read shows no absence.
///
/// Over `Atomic` blocks, a case that says that a record stands in no block of the media asks this read of each block:
/// [`whole_block_records`](super::warm_sim::whole_block_records) gives nothing for a block that opens or ends inside a
/// record, whatever complete records the block holds.
pub(crate) fn complete_block_records(
    (shard, session, lsn): (crate::net::ownership::Shard, u64, u64),
    block: &[u8],
) -> Option<(Vec<super::warm_sim::SuffixRecord>, bool)> {
    use super::recovery::delta::{Assembler, Block, decode};
    let expected = Block {
        shard,
        session,
        lsn,
    };
    let parts = decode(Crc32c::detect(), expected, session, block, Vec::new()).ok()?;
    let closed = (parts.last()).is_some_and(|(head, _)| head.index + 1 == head.count);
    let (mut assembler, mut records) = (Assembler::default(), Vec::new());
    // Behind a reset the assembler drops the parts of a record that an earlier block opened.
    assembler.reset();
    for part in parts {
        records.extend(super::recovery::delta_tests::fed(&mut assembler, part).ok()?);
    }
    Some((records, closed))
}

pub(crate) fn sweep_owed(storage: &Storage<TestPlatform>) -> usize {
    let owed = &storage.live_pool().unwrap().sweep_owed;
    owed.load(std::sync::atomic::Ordering::Relaxed)
}

pub(crate) fn sweep_from_a_resident(storage: &Storage<TestPlatform>) {
    let live = storage.live_pool().unwrap();
    let resident = live.records().iter().position(|record| {
        let ident = record.ident.load(std::sync::atomic::Ordering::Relaxed);
        super::word::state(ident) == SlotState::Resident
    });
    let mut access = live.lock().unwrap();
    access.tables().state.cursor_expiry = resident.expect("a resident");
    access.release();
}

/// Holds shard 0's gate until the guard drops, so its next try refuses `Contended`.
pub(crate) fn hold_shard(storage: &Storage<TestPlatform>) -> impl Drop + '_ {
    super::attempt_tests::gate(storage).try_lock().unwrap()
}

/// Poisons shard 0's gate, as an unwinding holder would.
pub(crate) fn poison_shard(storage: &Storage<TestPlatform>) {
    super::attempt_tests::gate(storage)
        .try_lock()
        .unwrap()
        .poison();
}

pub(crate) fn poison_pool(storage: &Storage<TestPlatform>) {
    let live = storage.live_pool().unwrap();
    let _ = std::panic::catch_unwind(std::panic::AssertUnwindSafe(|| {
        let _held = live.try_lock().unwrap();
        panic!("a holder panicked");
    }));
}

pub(crate) fn with_pool_held<R>(storage: &Storage<TestPlatform>, during: impl FnOnce() -> R) -> R {
    let held = storage.live_pool().unwrap().try_lock().unwrap();
    let out = during();
    held.release();
    out
}

/// Leaves one payload unit reserved in the extent allocator, recorded in no
/// slot, and returns whether it did: `false` when the storage is past its
/// `Live` phase, the pool gate is held or poisoned, or the allocator
/// refuses.
pub(crate) fn leak_unit(storage: &Storage<TestPlatform>) -> bool {
    let Some(live) = storage.live_pool() else {
        return false;
    };
    let Ok(mut access) = live.try_lock_quiet() else {
        return false;
    };
    let limit = live.image.extent_bound;
    let leaked = access
        .tables()
        .extents()
        .reserve(1, 0, limit, &mut budget())
        .is_ok();
    access.release();
    leaked
}

/// Panics when the storage is past `Live` or the pool gate is held.
pub(crate) fn edit_tables<R>(
    storage: &Storage<TestPlatform>,
    edit: impl FnOnce(&mut super::tables::Tables<'_>) -> R,
) -> R {
    let live = storage.live_pool().expect("a live pool");
    let mut access = live.try_lock_quiet().expect("a free pool gate");
    let out = edit(&mut access.tables());
    access.release();
    out
}

pub(crate) fn with_maintenance_held<R>(
    storage: &Storage<TestPlatform>,
    during: impl FnOnce() -> R,
) -> R {
    let _held = storage.maintain.gate.try_lock().unwrap();
    during()
}

/// Poisons the root's maintenance gate, as an unwinding maintenance call would. The gate lies in the root mapping,
/// which a finalization releases, so this refuses a storage that is not live ahead of the accessor, whose own
/// check of that precondition is a debug assertion.
pub(crate) fn poison_maintenance(storage: &Storage<TestPlatform>) {
    assert!(
        storage.is_live(),
        "a live storage whose root mapping holds the maintenance gate"
    );
    storage.maintenance_gate().try_lock().unwrap().poison();
}

pub(crate) fn cut_next_publication() {
    super::publication::CUT.with(|cut| cut.set(Some(super::publication::Cut::AfterEvenPreSettle)));
}

pub(crate) fn arena_sized(read: u32, read_len: u32) -> BufferArena<TestPlatform> {
    super::volume_fixture::arena_sized(read, read_len, 4)
}

/// Clock samples `storage`'s platform has handed out so far.
pub(crate) fn samples_taken(storage: &Storage<TestPlatform>) -> usize {
    storage.platform.samples_taken()
}

pub(crate) fn last_sample(storage: &Storage<TestPlatform>) -> Option<u64> {
    storage.platform.last_sample()
}

/// Invalidates `key`'s object.
pub(crate) fn invalidate(
    storage: &Storage<TestPlatform>,
    key: &Key,
) -> Result<Invalidation, InvalidateError> {
    super::attempt_tests::invalidate(storage, key)
}

/// The token of the last read command the device accepted, if any.
pub(crate) fn last_read(control: &SimControl) -> Option<CommandToken> {
    control.events().iter().rev().find_map(|event| match event {
        Event::Submitted(token, Operation::Read) => Some(*token),
        _ => None,
    })
}

/// `write_tokens` returns the write tokens of the events that `control`'s bounded log retains, in submission order.
/// [`SimControl::evicted`] gives the index of the first retained event.
pub(crate) fn write_tokens(control: &SimControl) -> Vec<CommandToken> {
    writes_logged_from(control, control.evicted())
}

/// `writes_logged_from` returns write tokens in submission order, starting at event index `from` as counted by
/// [`SimControl::logged`]. The cursor must come from the same device and log epoch as `control` at the time of the
/// call.
///
/// # Panics
///
/// `writes_logged_from` panics if the bounded log already dropped an event at or past `from`, or if `from` is past
/// the log's end.
pub(crate) fn writes_logged_from(control: &SimControl, from: u64) -> Vec<CommandToken> {
    let evicted = control.evicted();
    let logged = control.logged();
    assert!(
        from <= logged,
        "the cursor {from} is past the log's end at {logged}"
    );
    assert!(
        evicted <= from,
        "the event log dropped {} events at or past {from}",
        evicted - from
    );
    let held = usize::try_from(from - evicted).expect("the log's length fits usize");
    control
        .events()
        .iter()
        .skip(held)
        .filter_map(|event| match event {
            Event::Submitted(token, Operation::Write) => Some(*token),
            _ => None,
        })
        .collect()
}

/// Yields each write of `capture` whose device range starts at or past byte `from`, in submission order. An
/// overflowed capture lacks events the device saw, so the selector refuses it ahead of the first write it yields.
pub(crate) fn captured_writes_from(
    capture: &Capture,
    from: u64,
) -> impl Iterator<Item = (CommandToken, DeviceRange)> {
    assert!(!capture.overflow, "the device's capture overflowed");
    capture.events.iter().filter_map(move |event| match *event {
        Captured::Submitted {
            token,
            operation: Operation::Write,
            device,
            ..
        } if device.start() >= from => Some((token, device)),
        _ => None,
    })
}

/// Write tokens the device accepted at or past byte `from`, in submission order: with `from` the payload's first byte, the payload writes alone.
///
/// # Panics
///
/// `writes_from` panics if the capture overflowed, or if it holds fewer writes than the device accepted, as one that
/// was cleared behind an accepted write does.
pub(crate) fn writes_from(control: &SimControl, from: u64) -> Vec<CommandToken> {
    let capture = control.capture();
    assert!(
        captured_writes_from(&capture, 0).count() == control.accepted(Operation::Write),
        "the device's capture lacks a write the device accepted"
    );
    captured_writes_from(&capture, from)
        .map(|(token, _)| token)
        .collect()
}

pub(crate) fn read_tokens(control: &SimControl) -> Vec<CommandToken> {
    control
        .events()
        .iter()
        .filter_map(|event| match event {
            Event::Submitted(token, Operation::Read) => Some(*token),
            _ => None,
        })
        .collect()
}

/// A storage like [`storage`] whose record chunk is `chunk_len` bytes, and an arena of `read` read-response buffers of `read_len` bytes.
pub(crate) fn narrow(
    chunk_len: u32,
    read: u32,
    read_len: u32,
) -> (Storage<TestPlatform>, BufferArena<TestPlatform>) {
    (
        storage_with(8, chunk_len),
        super::volume_fixture::arena_sized(read, read_len, 4),
    )
}

/// A storage like [`storage`] over 768 units and four slots whose largest
/// object has three extents, the shape [`publish_sequence`] plants into.
pub(crate) fn sequence_storage() -> Storage<TestPlatform> {
    sequence_storage_reading(3, 0)
}

/// [`sequence_storage`] over 256 units for each of the `extents` extents its
/// largest object has, on a volume that reads `read_ahead` commands ahead
/// and whose read share holds every command one read may hold.
pub(crate) fn sequence_storage_reading(extents: usize, read_ahead: u8) -> Storage<TestPlatform> {
    let units = 256 * extents;
    let slots = 4;
    let (fill_records, shards) = ([PUTS as usize], [slots]);
    let index = IndexConfig {
        fills: &fill_records,
        batch_max: super::publish_tests::BATCH_MAX,
        ..index_config(&shards, (1, 1), 1)
    };
    let mut volume = crate::storage::test_volume(units * super::IO_UNIT, slots);
    volume.alloc_search_words = super::extent::work_bound(units as u64, 4, 64);
    volume.block_roots = 1;
    volume.read_ops = 4;
    volume.read_ahead = read_ahead;
    volume.read_commands = (4u32.min(u32::from(DEPTH) - 3)).max(u32::from(read_ahead) + 1);
    volume.record = super::record::RecordConfig {
        chunk_len: CHUNK_LEN,
    };
    let mut config = StorageConfig {
        engine_budget: 1 << 26,
        body_cap: (extents - 1) * super::geometry::EXTENT_PAYLOAD as usize + SEQUENCE_LAST,
        metadata_cap: Some(40),
        lease_limit: 8,
        object_rights: 8,
        volume,
        ..storage_config(slots)
    };
    // The floor of `PUTS` PUTs lies below the units a three-extent object
    // leaves free, so no GET triggers a reclaim.
    let largest = largest_charge(&config);
    config.volume.maintenance = Some(floor_marks(&config, PUTS, largest));
    let storage = storage_from(
        &config,
        &index,
        TestPlatform::heap(super::publish_tests::PAGE),
    );
    storage.platform.ticks(&[Some(1)]);
    storage
}

/// A device of `capacity` bytes over `storage` whose command table holds
/// `depth` commands and whose read commands each span `span` bytes.
pub(crate) fn device_shaped<'s, 'a>(
    storage: &'s Storage<TestPlatform>,
    buffers: &'a BufferArena<TestPlatform>,
    depth: u16,
    span: u32,
    capacity: u64,
) -> Device<'s, 'a> {
    let (volume, control) =
        super::volume_fixture::attach_sized(storage, buffers, depth, span, capacity)
            .expect("an attached volume");
    Device { volume, control }
}

/// A storage like [`storage`] whose keys share one hash chain, so a forged fingerprint makes a lookup find another key's object.
pub(crate) fn one_chain_storage() -> Storage<TestPlatform> {
    let mut storage = storage(8);
    super::publish_tests::install_seam(&mut storage, super::publish_tests::one_chain);
    storage
}

/// Gives `owner`'s published object the fingerprint of `stranger`, so a lookup of `stranger` finds it and its read ends with a key mismatch.
pub(crate) fn forge(storage: &Storage<TestPlatform>, owner: &Key, stranger: &Key) {
    let mut reader = storage.register().expect("a registration");
    let lease = reader
        .lookup(owner, TRIES, &mut budget())
        .expect("the owner's object");
    let slot = lease.id().slot_index();
    drop(lease);
    drop(reader);
    let fingerprint = storage.route(stranger).expect("a route").fingerprint();
    storage.live_pool().expect("a live pool").records()[slot].set_fingerprint(fingerprint);
}

/// Replaces slot `slot`'s identity word with `word` and returns the word it
/// held, for a test that plants a binding to a slot holding nothing and
/// restores it.
pub(crate) fn swap_ident(storage: &Storage<TestPlatform>, slot: usize, word: u64) -> u64 {
    let records = storage.live_pool().expect("a live pool").records();
    records[slot]
        .ident
        .swap(word, std::sync::atomic::Ordering::AcqRel)
}

/// `set_state` preserves the slot's incarnation, flags and count so tests
/// can plant a binding to a retired slot.
pub(crate) fn set_state(storage: &Storage<TestPlatform>, slot: usize, state: SlotState) {
    storage
        .live_pool()
        .expect("a live pool")
        .set_state(slot, state);
}

/// Moves slot `holder` to `Filling` over the direct extent slot `of` holds,
/// so two slots hold one extent while every index binding stays as it was.
/// The caller passes an `of` that holds a direct locator.
pub(crate) fn hold_extent_of(storage: &Storage<TestPlatform>, holder: usize, of: usize) {
    let live = storage.live_pool().expect("a live pool");
    let records = live.records();
    records[holder].set_locator(records[of].locator());
    live.set_state(holder, SlotState::Filling);
}

/// Clears `ABANDONED` from slot `slot`'s word.
pub(crate) fn clear_abandoned(storage: &Storage<TestPlatform>, slot: usize) {
    let live = storage.live_pool().expect("a live pool");
    live.edit_word(slot, |held| held & !super::word::ABANDONED);
}

pub(crate) fn with_duplicate_binding<R>(
    storage: &Storage<TestPlatform>,
    key: &Key,
    planted: impl FnOnce() -> R,
) -> R {
    let (bucket, _, _) = key_chain(storage, key);
    let identity = bucket.identities().next().expect("a bound bucket");
    with_planted(bucket, identity, planted)
}

pub(crate) fn with_shadow_binding<R>(
    storage: &Storage<TestPlatform>,
    key: &Key,
    id: AllocationId,
    planted: impl FnOnce() -> R,
) -> R {
    let (bucket, _, tag) = key_chain(storage, key);
    with_planted(bucket, Identity::new(tag, id), planted)
}

/// `key`'s base bucket in `storage`'s index, the summary word of the chain that bucket heads, and the key's tag.
pub(crate) fn key_chain<'s>(
    storage: &'s Storage<TestPlatform>,
    key: &Key,
) -> (&'s Bucket, &'s std::sync::atomic::AtomicU64, u16) {
    let route = storage.route(key).expect("a route");
    let index = storage.index().expect("an index");
    let shard = index.image.shard(route.shard()).expect("a shard");
    // SAFETY: the storage's live index holds this image and the mapping it was laid out for, owned and initialized
    // while the storage is live, which `index` checked, and every shared field of a bucket and of a summary is an
    // atomic.
    let tables = unsafe { shard.tables(&index.mapping) };
    let (buckets, summaries) = (tables.buckets, tables.summaries);
    (
        &buckets[route.bucket()],
        &summaries[route.bucket()],
        route.tag(),
    )
}

fn with_planted<R>(bucket: &Bucket, identity: Identity, planted: impl FnOnce() -> R) -> R {
    let pair = bucket.plant(identity).expect("an unfilled bucket");
    let result = planted();
    bucket.clear(pair);
    result
}

pub(crate) fn shadow_resident<'s>(
    storage: &'s Storage<TestPlatform>,
    control: &SimControl,
    key: &Key,
    payload: &[u8],
    session: u64,
) -> Completed<'s, TestPlatform> {
    let mut allocation = storage
        .reserve(Some(0), Some(payload.len()), &mut budget())
        .expect("a reservation");
    allocation.mark_written();
    let Ok(completed) = allocation.complete_under(
        *key,
        u64::MAX,
        super::tables::Naming {
            session,
            version: 0,
        },
        &mut budget(),
    ) else {
        panic!("a completed owner");
    };
    let id = completed.id();
    let bytes = super::volume_fixture::record_bytes(storage, *key, id, session, &[], payload);
    let locator = storage.live_pool().expect("a live pool").records()[id.slot_index()].locator();
    control.write_device(super::volume_fixture::device_byte(storage, locator), &bytes);
    set_refs(storage, id.slot_index(), 1);
    completed
}

pub(crate) fn set_refs(storage: &Storage<TestPlatform>, slot: usize, refs: usize) {
    storage
        .live_pool()
        .expect("a live pool")
        .set_refs(slot, refs);
}

/// Rewrites `key`'s record header with `session`, its first `metadata`
/// payload bytes framed as metadata and the rest as body, and recomputed
/// checksums, while preserving its key, allocation, payload length and
/// payload bytes.
pub(crate) fn reseal(
    storage: &Storage<TestPlatform>,
    control: &SimControl,
    key: &Key,
    session: u64,
    metadata: u32,
) {
    let mut reader = storage.register().expect("a registration");
    let lease = reader
        .lookup(key, TRIES, &mut budget())
        .expect("the key's object");
    let id = lease.id();
    drop(lease);
    drop(reader);
    let locator = storage.live_pool().expect("a live pool").records()[id.slot_index()].locator();
    let start = super::volume_fixture::device_byte(storage, locator);
    let mut bytes = control.device(start, locator.len_units() as usize * IO_UNIT);
    let (_, _, was_metadata, was_body) = framing(&bytes).expect("a framed record");
    let layout = storage
        .record
        .layout(metadata, was_metadata + was_body - metadata);
    let version = storage.live_pool().expect("a live pool").versions()[id.slot_index()]
        .load(std::sync::atomic::Ordering::Relaxed);
    let identity = RecordIdentity {
        key: *key,
        allocation: id.record_tag(),
        session,
        version,
    };
    encode_header(
        Crc32c::detect(),
        &layout,
        &identity,
        ExtentPosition::FIRST,
        &mut bytes,
    )
    .expect("encodes");
    control.write_device(start, &bytes[..layout.header_bytes()]);
}

/// Reads `key`'s object through `device` and keeps its first verified chunk, which holds one read-response buffer while it lives, beside the read's handle. A read of several commands then waits for a grant of its second.
pub(crate) fn held_chunk<'s, 'a>(
    storage: &'s Storage<TestPlatform>,
    device: &mut Device<'s, 'a>,
    key: &Key,
) -> (super::ReadOp, super::ValidatedChunk<'a>) {
    let mut reader = storage.register().expect("a registration");
    let lease = reader
        .lookup(key, TRIES, &mut budget())
        .expect("the object");
    let op = device.volume.read(lease, u64::MAX).expect("a read");
    let mut out = Vec::with_capacity(16);
    let mut held = None;
    for _ in 0..64 {
        super::volume_fixture::step(&mut device.volume, &device.control, &mut out);
        for event in out.drain(..) {
            match event {
                super::ReadEvent::Chunk { op: of, chunk, .. } if of == op && held.is_none() => {
                    held = Some(chunk)
                }
                _ => {}
            }
        }
    }
    (op, held.expect("a chunk"))
}

/// A storage over `platform` whose one index shard holds `keys` visible keys and whose volume holds `slots` object slots, so a test can fill the index before the volume.
fn storage_keyed(
    platform: TestPlatform,
    sizes: (usize, u64),
    body_cap: usize,
    metadata_cap: usize,
    limits: (usize, usize, usize),
) -> Storage<TestPlatform> {
    storage_keyed_filling(platform, sizes, (body_cap, metadata_cap), limits, 4)
}

/// [`storage_keyed`] whose index grants `fills` fill records, so `fills` fills stand open at once.
fn storage_keyed_filling(
    platform: TestPlatform,
    (payload_bytes, metadata_units): (usize, u64),
    (body_cap, metadata_cap): (usize, usize),
    (keys, slots, lease_limit): (usize, usize, usize),
    fills: usize,
) -> Storage<TestPlatform> {
    let (fill_records, limits) = ([fills], [keys]);
    let index = IndexConfig {
        fills: &fill_records,
        ..index_config(&limits, (1, 1), 1)
    };
    let mut volume = crate::storage::test_volume_with(payload_bytes, metadata_units, slots);
    volume.read_ops = 4;
    volume.read_commands = 4;
    let mut config = StorageConfig {
        body_cap,
        metadata_cap: Some(metadata_cap),
        lease_limit,
        volume,
        ..storage_config(8)
    };
    let largest = largest_charge(&config);
    // A retired allowance of two largest charges holds the versions a key
    // refilled in place retires before service returns them.
    config.volume.maintenance = Some(floor_marks(&config, PUTS, 2 * largest));
    ticked(storage_from(&config, &index, platform))
}

pub(crate) fn heap_storage_on(payload_bytes: usize, body_cap: usize) -> Storage<TestPlatform> {
    heap_storage_with_metadata_on(payload_bytes, body_cap, 64)
}

/// `storage_over` uses [`heap_storage_on`]'s configuration with a supplied
/// platform so tests can inspect its log or arm failures before construction.
pub(crate) fn storage_over(
    platform: TestPlatform,
    payload_bytes: usize,
    body_cap: usize,
) -> Storage<TestPlatform> {
    let limits = (8, 8, storage_config(8).lease_limit);
    storage_keyed(
        platform,
        (payload_bytes, crate::storage::TEST_METADATA_UNITS),
        body_cap,
        64,
        limits,
    )
}

/// The metadata prefix of a storage a hardware test attaches over an EBS volume: two root slots and six more blocks of the 16 KiB atomic unit the EBS profile derives.
pub(crate) const HARDWARE_METADATA_UNITS: u64 = 32;

/// The EBS profile's atomic unit in bytes.
pub(crate) const HARDWARE_UNIT: u32 = 16384;

/// [`heap_storage_with_metadata_on`] whose metadata prefix is [`HARDWARE_METADATA_UNITS`] long, for a test that attaches an EBS volume.
pub(crate) fn hardware_storage_on(
    payload_bytes: usize,
    body_cap: usize,
    metadata_cap: usize,
) -> Storage<TestPlatform> {
    hardware_storage_sized(payload_bytes, body_cap, metadata_cap, (8, 8))
}

/// [`hardware_storage_on`] of room `keys`: its index shard holds `keys` visible keys, and its volume one object slot more, which the watermarks keep free. `keys` is the most visible keys it can hold, an upper bound: it holds up to `keys` objects that are each published once, where the payload holds their bytes, in a room above 28 a bucket chain of its index that is full through its one overflow bucket, at 14 keys a bucket, can refuse a new key below that count, and it refuses a further fill at that count.
///
/// # Panics
///
/// Where `keys` is zero, which leaves the volume the one slot its watermarks keep free; where `keys + 1` passes `usize`; and where the index and the slot table of that room pass the storage's engine budget.
pub(crate) fn hardware_storage_holding(
    payload_bytes: usize,
    body_cap: usize,
    metadata_cap: usize,
    keys: usize,
) -> Storage<TestPlatform> {
    let slots = keys.checked_add(1).expect("a slot count");
    hardware_storage_sized(payload_bytes, body_cap, metadata_cap, (keys, slots))
}

/// [`hardware_storage_holding`] of room `fills` whose index grants a fill record for each of its keys, where
/// the other fixtures grant four: a fill of each key stands open at once.
pub(crate) fn hardware_storage_filling(
    payload_bytes: usize,
    body_cap: usize,
    metadata_cap: usize,
    fills: usize,
) -> Storage<TestPlatform> {
    let platform = TestPlatform::heap(super::publish_tests::PAGE);
    let slots = fills.checked_add(1).expect("a slot count");
    let limits = (fills, slots, storage_config(8).lease_limit.max(2 * fills));
    let sizes = (payload_bytes, HARDWARE_METADATA_UNITS);
    storage_keyed_filling(
        platform,
        sizes,
        (body_cap, metadata_cap),
        limits,
        fills.max(4),
    )
}

fn hardware_storage_sized(
    payload_bytes: usize,
    body_cap: usize,
    metadata_cap: usize,
    (keys, slots): (usize, usize),
) -> Storage<TestPlatform> {
    let platform = TestPlatform::heap(super::publish_tests::PAGE);
    let limits = (keys, slots, storage_config(8).lease_limit);
    storage_keyed(
        platform,
        (payload_bytes, HARDWARE_METADATA_UNITS),
        body_cap,
        metadata_cap,
        limits,
    )
}

pub(crate) fn heap_storage_with_metadata_on(
    payload_bytes: usize,
    body_cap: usize,
    metadata_cap: usize,
) -> Storage<TestPlatform> {
    let platform = TestPlatform::heap(super::publish_tests::PAGE);
    let limits = (8, 8, storage_config(8).lease_limit);
    storage_keyed(
        platform,
        (payload_bytes, crate::storage::TEST_METADATA_UNITS),
        body_cap,
        metadata_cap,
        limits,
    )
}

pub(crate) fn heap_storage_limited_on(
    payload_bytes: usize,
    body_cap: usize,
    keys: usize,
    lease_limit: usize,
) -> Storage<TestPlatform> {
    let platform = TestPlatform::heap(super::publish_tests::PAGE);
    storage_keyed(
        platform,
        (payload_bytes, crate::storage::TEST_METADATA_UNITS),
        body_cap,
        64,
        (keys, 8, lease_limit),
    )
}

/// `storage` with its clock reading tick 1 from now on.
fn ticked(storage: Storage<TestPlatform>) -> Storage<TestPlatform> {
    storage.platform.ticks(&[Some(1)]);
    storage
}

pub(crate) fn arena_on<P: super::os::Platform>(
    platform: P,
    read: u32,
    receive: u32,
) -> BufferArena<P> {
    super::volume_fixture::pools_on(platform, (read, BUFFER), (receive, BUFFER), HARDWARE_UNIT)
}

/// The number of registration records `storage` holds, its reader capacity, whether or not a reader is registered in
/// each. The records lie in the root mapping, which a finalization releases, so this refuses a storage that is not
/// live ahead of the accessor, whose own check of that precondition is a debug assertion.
pub(crate) fn registration_records(storage: &Storage<TestPlatform>) -> usize {
    assert!(
        storage.is_live(),
        "a live storage whose root mapping holds the registration records"
    );
    storage.registrations().len()
}

/// Whether the allocator's bitmap holds every unit of `units`, a first unit and a count, free, read under one pool hold.
pub(crate) fn units_free(storage: &Storage<TestPlatform>, (start, len): (u64, u32)) -> bool {
    let pool = storage.live_pool().expect("a live storage");
    let mut access = pool.lock().expect("the pool gate");
    let free = access.tables().extents().free_set();
    access.release();
    holds_run(&free, (start, len))
}

fn holds_run(free: &[(u64, u64)], (start, len): (u64, u32)) -> bool {
    let end = start + u64::from(len);
    free.iter().any(|&(at, run)| at <= start && end <= at + run)
}

/// `write_holds` reads the `(start, len)` pairs and the held-unit count under one pool lock, preserving `holds()`
/// iteration order.
pub(crate) fn write_holds(storage: &Storage<TestPlatform>) -> (Vec<(u64, u64)>, u64) {
    let pool = storage.live_pool().expect("a live storage");
    let mut access = pool.lock().expect("the pool gate");
    let mut tables = access.tables();
    let extents = tables.extents();
    let holds = (extents.holds().iter())
        .map(|held| (held.start_unit(), u64::from(held.len_units())))
        .collect();
    let units = extents.held_units();
    access.release();
    (holds, units)
}

/// The recorded hold count reaches `HOLD_LIMIT` even when the hold set contains fewer entries.
pub(crate) fn fill_holds(storage: &Storage<TestPlatform>, count: usize) {
    let pool = storage.live_pool().expect("a live storage");
    let mut access = pool.lock().expect("the pool gate");
    access.tables().extents().plant_hold_count(count as u32);
    access.release();
}

/// Returns every kept unit of a pool of one-extent objects to the free set and clears the stop of fills, as the free
/// set that the next attach builds holds them.
pub(crate) fn attach_again(storage: &Storage<TestPlatform>) {
    use std::sync::atomic::Ordering;
    let pool = storage.live_pool().expect("a live storage");
    let kept = pool.kept_units.load(Ordering::Relaxed);
    if kept == 0 {
        return;
    }
    let mut access = pool.lock().expect("the pool gate");
    let mut placed: Vec<(u64, u64)> = (pool.records().iter())
        .filter(|record| {
            let state = super::word::state(record.ident.load(Ordering::Relaxed));
            !matches!(state, SlotState::Free | SlotState::Quarantined)
        })
        .map(|record| record.locator())
        .map(|locator| (locator.start_unit(), u64::from(locator.len_units())))
        .collect();
    let mut tables = access.tables();
    let mut extents = tables.extents();
    placed.extend(
        (extents.holds().iter()).map(|held| (held.start_unit(), u64::from(held.len_units()))),
    );
    placed.extend(extents.free_set());
    placed.push((extents.payload_units(), 0));
    placed.sort_unstable();
    let (mut next, mut returned) = (0, 0);
    for (start, len) in placed {
        if start > next {
            let run =
                super::extent::ExtentLocator::new(next, (start - next) as u32).expect("a kept run");
            super::tables::release_extent(&mut extents, run, super::extent::HeldPhase::Retired, 0);
            returned += start - next;
        }
        next = start + len;
    }
    assert_eq!(
        returned, kept,
        "the kept units are the ones that nothing records"
    );
    pool.kept_units.store(0, Ordering::Relaxed);
    access.release();
}

/// The units the one-extent member `id` holds: its extent's first unit and its unit count, read under one pool hold.
pub(crate) fn held_units(storage: &Storage<TestPlatform>, id: AllocationId) -> (u64, u32) {
    let pool = storage.live_pool().expect("a live storage");
    let mut access = pool.lock().expect("the pool gate");
    let locator = access.tables().held_locator(id.slot_index());
    access.release();
    (locator.start_unit(), locator.len_units())
}

/// The portable pair `(deadline_ns, lifetime_ms)` that slot `slot` stores, read under one pool hold.
pub(crate) fn held_pair(storage: &Storage<TestPlatform>, slot: usize) -> (u64, u32) {
    let pool = storage.live_pool().expect("a live storage");
    let mut access = pool.lock().expect("the pool gate");
    let pair = access.tables().expiry(slot);
    access.release();
    (pair.deadline_ns, pair.lifetime_ms)
}

pub(crate) fn clock_width(storage: &Storage<TestPlatform>) -> u64 {
    storage.clock.max_uncertainty_ns
}

/// What [`Recovery::deadline`](super::portable::recovery::Recovery::deadline) and
/// [`Recovery::retained`](super::portable::recovery::Recovery::retained) answer for `pair` under `storage`'s clock
/// contract, a checkpoint root of that contract, `reading` and the monotonic sample `before`.
pub(crate) fn pair_verdicts(
    storage: &Storage<TestPlatform>,
    (reading, before): (&super::portable::Reading, Option<u64>),
    pair: (u64, u32),
) -> [Result<u32, super::portable::recovery::Withheld>; 2] {
    let local = storage.clock;
    let recovery =
        super::portable::recovery::Recovery::new(&local.encode(), &local, reading, before);
    [recovery.deadline(pair), recovery.retained(pair)]
}

/// The tables [`Storage::holdings_into`] copies, with the judge's verdict against the index's bindings. The fields are
/// private, so the verdict describes the tables a holder reads.
#[derive(Debug)]
pub(crate) struct Holders {
    judged: Result<(), super::conservation::Fault>,
    extents: Vec<super::conservation::Extent>,
    /// The allocator's free runs as `(start, len)`.
    free_runs: Vec<(u64, u64)>,
    payload_units: u64,
}

impl Holders {
    /// `Holders::of` panics if `bindings_into` fails or `judge` returns `Fault::Unreadable` or `Fault::Malformed`;
    /// `judged` retains every other fault.
    pub(crate) fn of(storage: &Storage<TestPlatform>) -> Self {
        let mut bindings = Vec::new();
        storage
            .bindings_into(&mut bindings)
            .expect("a live storage");
        let mut holdings = super::conservation::Holdings::default();
        storage.holdings_into(&mut holdings);
        let judged = holdings.judge(&bindings);
        match judged {
            Err(super::conservation::Fault::Unreadable(reason)) => {
                panic!("the tables were not copied: {reason}")
            }
            Err(super::conservation::Fault::Malformed { slot }) => {
                panic!("slot {slot}'s word is malformed")
            }
            _ => {}
        }
        Self {
            judged,
            extents: holdings.extents,
            free_runs: holdings.free_runs,
            payload_units: holdings.payload_units,
        }
    }

    pub(crate) fn extent_count(&self) -> usize {
        let slot_held =
            |extent: &&super::conservation::Extent| extent.slot != super::conservation::LEFT_OUT;
        self.extents.iter().filter(slot_held).count()
    }

    pub(crate) fn of_run(&self, (start, len): (u64, u32)) -> Vec<u32> {
        let end = start + u64::from(len);
        (self.extents.iter())
            .filter(|extent| extent.slot != super::conservation::LEFT_OUT)
            .filter(|extent| extent.start < end && start < extent.start + extent.len)
            .map(|extent| extent.slot)
            .collect()
    }

    pub(crate) fn left_out(&self, (start, len): (u64, u32)) -> bool {
        let end = start + u64::from(len);
        (self.extents.iter())
            .filter(|extent| extent.slot == super::conservation::LEFT_OUT)
            .any(|extent| extent.start <= start && end <= extent.start + extent.len)
    }

    pub(crate) fn free(&self, run: (u64, u32)) -> bool {
        holds_run(&self.free_runs, run)
    }

    pub(crate) fn conserved(&self) -> bool {
        let held: u64 = self.extents.iter().map(|extent| extent.len).sum();
        let free: u64 = self.free_runs.iter().map(|&(_, run)| run).sum();
        self.judged.is_ok() && held + free == self.payload_units
    }
}

/// A copy whose slot word carries a reserved bit stops the snapshot before any reader acts on its tables.
#[test]
#[should_panic(expected = "slot 0's word is malformed")]
fn holders_refuse_a_copy_with_a_malformed_slot_word() {
    let storage = storage(8);
    let pool = storage.live_pool().expect("a live storage");
    pool.records()[0].ident.fetch_or(
        1 << super::word::RESERVED.trailing_zeros(),
        std::sync::atomic::Ordering::Relaxed,
    );
    let _ = Holders::of(&storage);
}

#[test]
#[should_panic(expected = "the tables were not copied: the pool gate was held or poisoned")]
fn holders_refuse_a_copy_taken_under_a_held_pool_gate() {
    let storage = storage(8);
    with_pool_held(&storage, || Holders::of(&storage));
}

#[test]
fn writes_logged_from_reads_an_empty_suffix_at_the_log_end() {
    let (_disk, control) = super::volume_fixture::device_with(7, super::volume_fixture::BUFFER);
    assert_eq!(writes_logged_from(&control, control.logged()), []);
}

#[test]
#[should_panic(expected = "past the log's end")]
fn writes_logged_from_refuses_a_cursor_past_the_log_end() {
    let (_disk, control) = super::volume_fixture::device_with(7, super::volume_fixture::BUFFER);
    let _past = writes_logged_from(&control, control.logged() + 1);
}

/// The selector refuses an overflowed capture by its own text, though the capture holds no write to yield.
#[test]
fn captured_writes_from_refuses_an_overflowed_capture() {
    let capture = Capture {
        overflow: true,
        ..Capture::default()
    };
    assert_eq!(
        super::attempt_tests::refusal(|| captured_writes_from(&capture, 0).count()),
        "the device's capture overflowed"
    );
}

/// A capture cleared behind an accepted write has not overflowed, and an empty list read from it would say that the
/// device accepted none.
#[test]
fn writes_from_refuses_a_capture_cleared_behind_an_accepted_write() {
    let (storage, arena) = (storage(8), arena_with(4, 4));
    let mut dev = Device::new(&storage, &arena);
    let mut fill = reserve(&storage, &super::publish_tests::key(1), 0, 100).expect("a fill");
    dev.fill(&mut fill, &[7; 100]);
    let accepted = dev.control.accepted(Operation::Write);
    assert!(accepted > 0, "premise: the device accepted a write");
    assert_eq!(writes_from(&dev.control, 0).len(), accepted);
    dev.control.clear_capture();
    assert_eq!(
        super::attempt_tests::refusal(|| writes_from(&dev.control, 0)),
        "the device's capture lacks a write the device accepted"
    );
}

/// `device_byte` and four helpers of the storage tests each refuse a storage that is not live by their own check,
/// ahead of any reference into a mapping a finalization releases. An accessor's debug assertion refuses one as well,
/// by a text that names no helper's mapping, and a build without debug assertions does not hold it.
///
/// The five refuse a finalizing storage whose index alone is released, in every build, and a drained one where debug
/// assertions stand. In a build without them a helper that lost its check would read a mapping the drained storage
/// has unmapped, which ends the test's process; the finalizing storage still owns the root and the control mapping,
/// the two the helpers read.
#[test]
fn five_storage_test_helpers_refuse_a_drained_storage_ahead_of_its_released_mappings() {
    use super::attempt_tests::{ready, refusal};
    use super::budget::WorkBudget;
    use super::{Finalization, Progress};
    let mut storage = ready(2);
    // The inspection visits each registration record, the lease credits, the eight slots under one gate and the two
    // fill records under another. The step behind it pays one release, the index's.
    let inspection = storage.registrations().len() + 1 + (1 + 8) + (1 + 2);
    let closing = storage.finalize(&mut WorkBudget::new(inspection + 1));
    assert!(
        matches!(
            closing,
            Ok(Finalization::Closing(Progress {
                released: 1,
                remaining: 2,
                ..
            }))
        ),
        "premise: the finalization released the index and still owns the root and the control mapping, not {closing:?}"
    );
    let locator = super::extent::ExtentLocator::new(0, 1).expect("a locator");
    let candidate = Identity::new(0, AllocationId::new(super::tables::SlotIndex(0), 1));
    let media = super::device::sim::media(MEDIA);
    let named = crate::failover::records::NamedCheckpoint {
        slot: 0,
        session: 1,
        capture: 1,
        units: 1,
    };
    let checkpoint = (super::store_tests::shard(), named);
    let hold_refusals = |storage: &Storage<TestPlatform>| {
        let refusals = [
            refusal(|| super::volume_fixture::device_byte(storage, locator)),
            refusal(|| super::publish_tests::resolved(storage, &candidate)),
            refusal(|| super::warm_sim::checkpoint_entries(storage, &media, checkpoint)),
            refusal(|| super::recovery::capture_tests::drain(storage)),
            refusal(|| super::grace_tests::cursor(storage)),
        ];
        assert_eq!(
            refusals,
            [
                "a live storage whose control mapping holds the geometry of a device byte",
                "a live storage whose control mapping holds the slot a candidate resolves to",
                "a live storage whose control mapping holds the geometry of its checkpoint entries",
                "a live storage whose control mapping holds the slot records a capture drains",
                "a live storage whose root mapping holds the grace cursor",
            ]
        );
    };
    hold_refusals(&storage);
    let drained = storage.finalize(&mut WorkBudget::new(2));
    assert_eq!(drained, Ok(Finalization::Drained));
    if cfg!(debug_assertions) {
        hold_refusals(&storage);
    }
}

/// `poison_maintenance` and `registration_records` each refuse a drained storage by their own check, ahead of any
/// reference into the root mapping the finalization released.
#[test]
fn the_fixture_s_root_readers_refuse_a_drained_storage_ahead_of_its_root_mapping() {
    use super::attempt_tests::{drained, refusal};
    let storage = drained(2);
    assert_eq!(
        refusal(|| poison_maintenance(&storage)),
        "a live storage whose root mapping holds the maintenance gate",
        "poison_maintenance"
    );
    assert_eq!(
        refusal(|| registration_records(&storage)),
        "a live storage whose root mapping holds the registration records",
        "registration_records"
    );
}
