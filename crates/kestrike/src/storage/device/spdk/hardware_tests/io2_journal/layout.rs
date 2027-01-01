//! The plan of the journal tenure: its layout, the storage over it and the bounds of its suffix. The layout is the cell's with journal blocks for a stated count of fill records in the place of the cell's delta units, the volume is planned over that layout's units, and the pool over the shape's keys.
//!
//! - JOURNAL-HOLDS-ITS-RECORDS: [`blocks`] is at or above the delta blocks that a count of fill records takes, whatever keys they fill, so the journal region of a tenure planned for a count has room for the records of that many fills. The log also refuses an append whose last block would pass `QUEUE_BLOCKS` unwritten blocks, the open block counted once, whatever room the region has; a record that fits the room of the last allowed block passes that bound, and the log's other refusals still hold for it. A capture pass that starts while the log's open block holds a record seals that block short, and each such pass takes at most one block above [`blocks`].
//! - ONE-RESERVATION: the reserved step and the uncertified bound of [`Planned::bounds`] are the layout's journal blocks, so the suffix's opening reserves the whole region, and the tenure certifies and extends nothing behind it.

use super::super::cell::ops::SHARDS;
use super::super::cell::owner::{CHUNK_LEN, ENGINE_BUDGET, Shape};
use crate::failover::records::{Layout, MAX_ROOT_UNIT, delta_blocks, prefix_floor};
use crate::index::{IndexConfig, Ratio, ShardLimits, ValidatedIndex};
use crate::storage::block_order::{ROOT_BYTES, block_bytes, block_order};
use crate::storage::checkpoint::{SuffixBounds, SuffixLimits};
use crate::storage::device::BlockWrite;
use crate::storage::owner_fixture::TestPlatform;
use crate::storage::recovery::delta::{PART_HEADER, room_under};
use crate::storage::{
    EXTENT_PAYLOAD, IO_UNIT, PlacementConfig, Storage, StorageConfig, ValidatedConfig,
};

use super::volume_form::{joined, volume_on};

/// The bytes of a REMOVE body and of an INSERT body ahead of its extent words, as the delta codec writes them. A fill that displaces a member, the visible object of its key's fingerprint, appends both in one REPLACE, the widest record of a fill; a fill that displaces none appends the INSERT alone. Working values: a case holds [`blocks`] to the product's packing of REPLACE records.
const REMOVE_BYTES: usize = 57;
const INSERT_BYTES: usize = 72;

/// The payload bytes of a block that [`blocks`] counts for no record: the block's ten bytes ahead of its first part, one more part's header where a record continues into the block, and a tail too short for a part's header and a byte.
const BLOCK_SPARE: usize = 10 + 2 * PART_HEADER;

/// The reading of its clock that a tenure's storage is built at.
pub(super) const FIRST_NS: u64 = 1;

/// The flush interval of the tenure's log, in nanoseconds of the storage's clock: the largest value the limits hold in both trees, which no open block reaches on the tenure's clock, so a block seals when it is full or at a capture pass's start and never by its age. The clock stands still at [`FIRST_NS`] but under the paced rig of `pass` and in the check behind a run, whose steps move it by one nanosecond for each [`POLLS_A_NS`] polls of the tenure's one count and stop it one reading short of [`AGED_NS`]. The volume's writer looks at the log when a block write's end waits to be counted, or when the journal cell is empty and the clock has reached the log's due time and the writer's retry time. A stage that finds the journal cell empty and a sealed block waiting takes the block only with the checkpoint unit's authorization, a maintenance buffer and the recovery I/O share's room for it; a stage that lacks one of the three takes no block and sets the retry ahead of its sample, by the lower of this interval and the device kind's own retry time, which is one nanosecond for the kind `ebs`, and over the storage of the kind's start commit by this interval. Under the paced rig a later poll gives that nanosecond, the next one where the clock moves at each poll, and the check behind a run goes on by the same count, so a retry that the pass's last polls left comes due in the check's steps. On a clock that stands still no poll gives it: that sealed block and each block behind it then stay unwritten for the rest of the tenure, and the log refuses each append whose last block would pass [`QUEUE_BLOCKS`] unwritten blocks, the open block counted once. A stage whose one try of the capture mutex does not take it takes no block either and sets no retry, so a later poll stages the block at the same reading once the mutex is free. A stage that finds the journal cell holding a command sets no retry, and a block whose write failed is staged again with no wait, up to the volume's retries. A working value.
const FLUSH_NS: u64 = u32::MAX as u64;

/// The reading at which a block that opened at [`FIRST_NS`] would reach [`FLUSH_NS`] of age. The tenure's clock never gives it: the steps that move the clock leave it one reading short, so no block of a tenure seals by its age, however many polls the tenure takes.
pub(super) const AGED_NS: u64 = FIRST_NS + FLUSH_NS;

/// The polls that move the tenure's clock by one nanosecond: the polls that the tenure's clock counts, each step of the paced rig and of the check behind a run. At 1 the clock moves at each poll, and poll `FLUSH_NS - 1` of that count sets the last reading the clock gives and latches the clock's failure in that same poll: a run whose two spans, whose pass's end and whose check behind them take that many polls ends with the clock's failure, and a run of fewer does not. A run on a volume states its count of polls, and where that count nears the bound this one number rises: at 8 the clock moves once in eight polls, the bound stands eight times as far, and a stage of the volume's writer that took no block is tried again within eight polls. A working value.
pub(super) const POLLS_A_NS: u64 = 1;

/// The poll of the tenure's count that sets the last reading the clock gives, [`FLUSH_NS`] less one nanoseconds above the first, and latches the clock's failure: a run's two spans, its pass's end and the check behind them take fewer polls than this.
pub(super) const CLOCK_POLLS: u64 = (FLUSH_NS - 1) * POLLS_A_NS;

/// The most blocks of the tenure's log that stand unwritten at once: each sealed block until the volume's writer has counted its write's end as written, so a block whose write a device holds counts, and the open block, counted once. The log refuses an append whose last block would pass that count; a record that fits the room of the last allowed block passes this bound, and the log's other refusals still hold for it. A working value.
const QUEUE_BLOCKS: usize = 64;

/// The age of an unwritten block past which the log refuses an append, above the flush interval. A working value.
const STALL_NS: u64 = 1 << 40;

/// One above the extent words of the widest entry a fill of `shape` records: the rows the cell's layout counts for one key.
fn extents(shape: &Shape) -> Result<usize, String> {
    Ok(shape.largest()?.div_ceil(EXTENT_PAYLOAD as usize) + 1)
}

/// [`record`] sizes a fill as a REPLACE with a part header and [`extents`] extent words.
pub(super) fn record(shape: &Shape) -> Result<usize, String> {
    Ok(PART_HEADER + REMOVE_BYTES + INSERT_BYTES + 8 * extents(shape)?)
}

/// The journal blocks that hold `records` records of fills of `shape`, each counted as a REPLACE of [`extents`] extent words, in blocks of the narrower of the two block encodings that seal when they are full, and one block at the least.
///
/// # Errors
///
/// The cell's refusal of the shape's largest class, or `records: the journal's bytes` for a count whose bytes pass `u64`.
pub(crate) fn blocks(shape: &Shape, records: u64) -> Result<u64, String> {
    let record = record(shape)?;
    let room = room_under(BlockWrite::Atomic).min(room_under(BlockWrite::Sealed)) - BLOCK_SPARE;
    let bytes = records.checked_mul(record as u64);
    let bytes = bytes.ok_or("records: the journal's bytes")?;
    Ok(bytes.div_ceil(room as u64).max(1))
}

/// The roots of the sequence arena for a pool of `slots` slots over `payload` bytes whose largest object holds `largest` bytes: the cell's count ([`Shape::roots`]) with `payload` in the place of the payload of the cell's layout. A largest object of one extent takes no root; else each of the objects that the slots and the payload's extents both hold takes one block of its extent words.
///
/// # Errors
///
/// `classes: the sequence arena` for a count past the storage's root limit.
pub(super) fn arena(largest: usize, slots: usize, payload: usize) -> Result<usize, String> {
    let widest = (largest as u64).div_ceil(EXTENT_PAYLOAD);
    let objects = (slots as u64).min(payload as u64 / EXTENT_PAYLOAD);
    let large = if widest > 1 { objects } else { 0 };
    let roots = large.checked_mul(block_bytes(block_order(widest.max(2))));
    let roots = roots.and_then(|bytes| usize::try_from(bytes.div_ceil(ROOT_BYTES)).ok());
    let roots = roots.filter(|&roots| roots <= crate::storage::blocks::ROOT_LIMIT);
    roots.ok_or_else(|| "classes: the sequence arena".to_owned())
}

/// The plan of a journal tenure: the cell's shape, whose keys size the pool, the layout with its journal blocks, and the bounds the tenure's suffix opens under.
#[derive(Debug, Clone, PartialEq, Eq)]
pub(crate) struct Planned {
    pub(crate) shape: Shape,
    pub(crate) layout: Layout,
    pub(crate) bounds: SuffixBounds,
}

impl Planned {
    /// The plan of `shape` with `blocks` journal blocks: the cell's layout of the shape with its prefix set to its floor, `blocks` and the rounding to a root block, and the cold storage plan admitted over it. At the cell's own count of delta units the layout is the cell's.
    ///
    /// # Errors
    ///
    /// The cell's refusal of the shape's layout, `keys: the prefix floor` where the floor of the prefix is not counted, `blocks: the prefix` where the floor, `blocks` and the rounding pass `u64`, or the refusal of [`Planned::configs`].
    ///
    /// # Panics
    ///
    /// For a shape with no CPU pair, where the read of the calling thread's affinity fails: the plan's configuration takes the storage's test volume, which reads it, as [`Planned::configs`] states. A shape that states its pair makes no such read.
    pub(crate) fn new(shape: &Shape, blocks: u64) -> Result<Self, String> {
        let standing = shape.layout()?;
        let (slots, entries) = (u64::from(standing.slots), u64::from(standing.entries));
        let floor = prefix_floor(slots, entries).ok_or("keys: the prefix floor")?;
        let units = (floor.checked_add(blocks))
            .and_then(|units| units.checked_next_multiple_of(MAX_ROOT_UNIT / IO_UNIT as u64));
        let layout = Layout {
            units: units.ok_or("blocks: the prefix")?,
            ..standing
        };
        let journal = delta_blocks(&layout);
        let bounds = SuffixBounds {
            limits: super::tenure_form::limits(FLUSH_NS, QUEUE_BLOCKS, STALL_NS, journal),
            step: journal,
            margin: 0,
        };
        let plan = Self {
            shape: shape.clone(),
            layout,
            bounds,
        };
        plan.configs().map(|_| plan)
    }

    /// The layout's journal blocks: the most blocks the tenure's log writes.
    pub(crate) fn journal(&self) -> u64 {
        delta_blocks(&self.layout)
    }

    /// The payload units that the tenure's volume offers to objects, above its reserve, and the units an object of each class of the shape takes, in the shape's order: the cell's count of a workload's room, over this plan's payload.
    ///
    /// # Errors
    ///
    /// The refusal of [`Planned::configs`], or `classes: a record past the object limit` for a class whose record the storage's geometry does not hold.
    pub(crate) fn room(&self) -> Result<(u64, Vec<u64>), String> {
        let (config, _) = self.configs()?;
        let payload = config.geometry().payload_units();
        let offered = payload.saturating_sub(config.volume().reserve_units);
        let record = config.record();
        let charge = |class: &super::super::cell::ops::Class| {
            let geometry =
                crate::storage::layout::ObjectGeometry::new(class.staged() as u64, &record);
            geometry.map(|geometry| geometry.total_units())
        };
        let charges = (self.shape.classes.iter().map(charge)).collect::<Option<Vec<_>>>();
        Ok((
            offered,
            charges.ok_or("classes: a record past the object limit")?,
        ))
    }

    /// The storage and index configurations of the tenure's cold open: the cell's cold plan of the shape, with the volume's metadata units and its payload taken from this plan's layout, and its sequence arena counted over that payload by [`arena`]. The volume's fixture is chosen ahead of any read of the thread's affinity, as the cell's plan chooses it: a shape that states its CPU pair takes [`volume_on`] over the pair's recovery CPUs, and its plan reads the thread's affinity nowhere; a shape with no pair takes the storage's test volume, which reads the thread's affinity for its recovery CPUs and panics where that read fails.
    ///
    /// # Errors
    ///
    /// `configs` propagates errors from `shape.payload`, `shape.largest`, [`joined`] and [`arena`]. It returns `keys: past usize` when `shape.keys` exceeds `usize::MAX`. It labels storage and index configuration errors `storage config` and `index config`, and engine charge errors `storage`.
    pub(super) fn configs(&self) -> Result<(ValidatedConfig, ValidatedIndex), String> {
        let (shape, layout) = (&self.shape, self.layout);
        let payload = shape.payload(&layout)?;
        let largest = shape.largest()?;
        let slots = usize::try_from(shape.keys).map_err(|_| "keys: past usize")? + 1;
        let mut volume = match shape.cpus {
            Some(cpus) => volume_on(cpus.recovery(), payload, layout.units, slots),
            None => crate::storage::test_volume_with(payload, layout.units, slots),
        };
        volume.record.chunk_len = CHUNK_LEN;
        let record_units = (largest / IO_UNIT) as u64 + 2;
        volume.alloc_search_words =
            crate::storage::work_bound((payload / IO_UNIT) as u64, slots, record_units.min(64));
        let values = shape.values();
        volume.read_ops = values.read_ops;
        volume.read_commands = values.read_commands;
        volume.read_ahead = values.read_ahead;
        volume.metadata_commands = values.metadata_commands;
        joined(&mut volume, values)?;
        volume.block_roots = arena(largest, slots, payload)?;
        let jobs = (crate::storage::checkpoint::WINDOWS + 2) as u32;
        (volume.recovery.jobs, volume.recovery.adopt) = (jobs, jobs);
        let recovery = &mut volume.recovery;
        let window =
            (values.buffer_bytes as usize).min(crate::storage::checkpoint::READ_LEN as usize);
        let output = window.saturating_mul(recovery.output_bytes / recovery.input_bytes);
        recovery.input_bytes = recovery.input_bytes.max(window);
        recovery.output_bytes = recovery.output_bytes.max(output);
        let config = StorageConfig {
            page_size: 4096,
            engine_budget: ENGINE_BUDGET,
            body_cap: (shape.classes.iter())
                .map(|class| class.body)
                .max()
                .unwrap_or(0),
            metadata_cap: Some(
                (shape.classes.iter())
                    .map(|class| class.metadata)
                    .max()
                    .unwrap_or(0),
            ),
            lease_limit: 2 * shape.concurrency as usize + 16,
            object_rights: (shape.concurrency as usize + 1).max(8),
            reader_limit: 2,
            volume,
        };
        let validated = config
            .validate()
            .map_err(|error| format!("storage config: {error:?}"))?;
        let limits = [slots; SHARDS];
        let fills = [shape.concurrency.max(1) as usize; SHARDS];
        let index = IndexConfig {
            shards: ShardLimits::Explicit(&limits),
            load: Ratio {
                numerator: 1,
                denominator: 2,
            },
            overflow: Ratio {
                numerator: 1,
                denominator: 1,
            },
            depth: 1,
            batch_max: 4,
            fills: &fills,
        }
        .validate(&validated)
        .map_err(|error| format!("index config: {error:?}"))?;
        let charges = crate::storage::StorageCharges::of(&validated, Some(&index))
            .map_err(|error| format!("storage: {error:?}"))?;
        let total = charges.total().ok_or("storage: the engine charge")?;
        (validated.engine_budget().charge(total)).map_err(|error| {
            format!("storage: {:?}", crate::storage::InitError::Envelope(error))
        })?;
        Ok((validated, index))
    }

    /// The storage of one tenure, on a clock that stands still at [`FIRST_NS`]: it stands until a step of the paced rig of `pass` or of the check behind a run moves it, by one nanosecond for each [`POLLS_A_NS`] polls of the tenure's count and short of [`AGED_NS`], and no other road of the module moves it. The tenure's open builds it into the holder it is handed: neither the open nor the frame takes a storage that its caller built.
    ///
    /// # Errors
    ///
    /// The refusal of [`Planned::configs`], or `storage` with the error of the storage's initialization.
    ///
    /// # Panics
    ///
    /// As [`Planned::new`], at a read of this call's own: a plan of a shape with no CPU pair reads the calling thread's affinity again at each storage it builds, so a plan that was admitted can still panic here.
    pub(super) fn storage(&self) -> Result<Storage<TestPlatform>, String> {
        let (validated, index) = self.configs()?;
        let placement = PlacementConfig { control_home: 0 };
        let storage =
            Storage::initialize_indexed(&validated, index, &placement, TestPlatform::heap(4096))
                .map_err(|failure| format!("storage: {:?}", failure.error))?;
        storage.platform.ticks(&[Some(FIRST_NS)]);
        Ok(storage)
    }
}
