//! The plan of a duties' tenure: its layout, and the storage, the capture policy and the endpoint over it.
//!
//! - ONE-EXTENT: every class of the shape fits one extent's payload, so the storage carries no sequence arena, which
//!   `Duties::capturing` refuses, and each pool slot takes one checkpoint row.
//! - SLOT-PER-PASS: the layout holds one checkpoint slot for each pass that the tenure is planned for, which is what a
//!   tenure that writes each slot once takes: the slot that a Publish leaves unnamed then stays quarantined to the
//!   tenure's end, and a start with no free slot is refused. Each tenure of the start commit's storage writes a slot once.
//!   One of this tree's storage takes a slot again once the store can name it no more, until a write of its metadata area
//!   ends otherwise than written. So the count bounds the passes of the first, and it is no bound on those of the second
//!   ahead of such an end.
//! - POLICY-COVERS-POOL: the policy admits a member and a side-list entry for every pool slot, so a full pool starts a
//!   pass, and the removals of a pass cannot end it at the side list's bound.
//! - MAINTAINED: the volume carries watermarks, since the owner's maintenance, which frees the fill record of each
//!   ended PUT, does nothing over a volume with none.
//! - RESIDENT: the payload holds the resident objects that the caller counts for each class beside the low watermark,
//!   where the free units left count as maintenance counts them: in whole charges of the largest object's first extent.
//!   The count takes the free units for one run. Free units in several runs hold fewer whole charges, and maintenance
//!   can then evict from a population that the plan admits.

use super::super::cell::ops::{Class, SHARDS};
use super::super::cell::owner::{CHUNK_LEN, ENGINE_BUDGET, Shape};
use super::super::cell::shape::{Dry, Planner, Record};
use super::super::gated::owner::BOUNDS;
use super::host_form;
use crate::failover::records::{Layout, MAX_ROOT_UNIT, MIN_SLOTS, prefix_floor, slot_units};
use crate::index::{IndexConfig, Ratio, ShardLimits};
use crate::net::{BUFFERS_PER_READ, MAX_REQUEST_SLOTS, OwnerConfig};
use crate::storage::layout::ObjectGeometry;
use crate::storage::owner_fixture::TestPlatform;
use crate::storage::portable::scripted::ScriptedClock;
use crate::storage::{
    BufferArena, CaptureConfig, CapturePolicy, CpuSet, EXTENT_PAYLOAD, EngineBudget, IO_UNIT,
    PlacementConfig, PoolKind, RecordConfig, ReservationLimits, ServingAuthority, Storage,
    StorageConfig, Volume,
};

/// The shape record of a tenure at a concurrency of 8, in working values. Its 16 read operations take 20 response
/// buffers, which back 10 request slots at two buffers a read: 8 PUTs and a reserve of 2 for GETs. The cell's values
/// for a shape with no record back 6 slots at that concurrency.
pub(super) const RECORD: &str = r#"{"read_ops":16,"read_commands":4,"read_ahead":0,"buffer_bytes":16384,"table_depth":16,"metadata_commands":1}"#;

/// The time behind one pass's start at which the next one comes due, which in this tree asks a change since the
/// tenure's last published pass as well. A start that is due waits for the running pass and for the lane, and a
/// publication that the journal owes makes one due sooner. The ceiling spaces the starts and not the Publishes: the
/// record view, which comes due every 50 ms, reads the newest named checkpoint, and two Publishes between two views
/// leave the first one unreported.
pub(super) const TIME_CEILING_NS: u64 = 100_000_000;
/// The pace of a plan's passes where its caller sets no other ([`Plan::paced_unit_ns`]).
const PACED_UNIT_NS: u64 = 100_000;
/// The clean reserve of the storage, in units.
const RESERVE_UNITS: u64 = 1;

/// The low watermark over a retired allowance of `retired_units`: the reserve, a largest object for each PUT in flight,
/// which comes to the allowance once more, and the allowance. It is the floor that the owner's start asks.
fn low_units(retired_units: u64) -> u64 {
    RESERVE_UNITS + 2 * retired_units
}

/// The largest metadata and the largest body of `classes`, which two of them can hold.
pub(super) fn caps(classes: &[Class]) -> (usize, usize) {
    let largest = |bytes: fn(&Class) -> usize| classes.iter().map(bytes).max().unwrap_or(0);
    (largest(|class| class.metadata), largest(|class| class.body))
}

/// What the shape's objects charge, in units.
struct Charges {
    /// One object of each class, in the shape's order.
    classes: Vec<u64>,
    /// The smallest class's object.
    least: u64,
    /// An object of the storage's two caps, the largest one it admits. It can span two extents where no class does.
    capped: u64,
    /// The first extent of that object, the charge that maintenance counts free units in.
    first: u64,
}

fn charges(shape: &Shape) -> Result<Charges, String> {
    let record = RecordConfig {
        chunk_len: CHUNK_LEN,
    }
    .validate()
    .map_err(|error| format!("record config: {error:?}"))?;
    let object = |bytes: usize| ObjectGeometry::new(bytes as u64, &record);
    let classes = (shape.classes.iter()).map(|class| Some(object(class.staged())?.total_units()));
    let classes = classes.collect::<Option<Vec<_>>>();
    let (metadata, body) = caps(&shape.classes);
    let capped = object(metadata.saturating_add(body));
    let (Some(classes), Some(capped)) = (classes, capped) else {
        return Err("classes: an object past the object limit".to_owned());
    };
    Ok(Charges {
        least: classes.iter().copied().min().ok_or("classes: none")?,
        classes,
        capped: capped.total_units(),
        first: capped.units(0),
    })
}

#[derive(Debug, Clone)]
pub(super) struct Plan {
    shape: Shape,
    /// The volume record's layout. Its entries are the pool's slots.
    pub(super) layout: Layout,
    /// The units of retired objects at which the storage refuses a fill: one largest object for each PUT in flight.
    retired_units: u64,
    /// The least time between two unit writes of a pass. A caller that asks passes of another length sets another
    /// pace: over a simulated device a pass of a small pool ends in about a millisecond at the plan's own.
    pub(super) paced_unit_ns: u64,
    /// Whether the tenure times a span. Its helpers' pools are then polled as a shipped build polls them, where a test
    /// build's poll waits for a running job, so that a case can count its turns.
    pub(super) timed: bool,
    /// The small puts that the endpoint admits at once, as [`host_form::classes`] sets them. At 0 the owner counts each
    /// put as a large one, which keeps the start commit's admission.
    pub(super) small_puts: u32,
}

impl Plan {
    /// Plans a tenure of `shape` whose layout is sized for `fills` fills and `passes` checkpoints. Both are the
    /// caller's estimates, and the layout they size bounds the tenure: it ends as a fault at a pass's start that finds
    /// none of the layout's slots free, `passes` of them and at least [`MIN_SLOTS`], and where the journal comes within
    /// its handoff margin. A tenure that uses its slots and its journal's blocks a second time, as SLOT-PER-PASS has it of
    /// the slots, can run past both counts. The fills take in the load ahead of a measured span, and an eviction or an
    /// expiry counts with them. The passes of a timed plan start at its watch's word, behind that load. Those of any other
    /// plan can start once the tenure serves and its open has settled, so there the load counts in both.
    ///
    /// `residents` counts the resident keys of each class at their most, in the order of the shape's classes, and sums
    /// to the shape's keys. A tape that draws each key's class at equal weights gives no equal counts, so its caller
    /// counts the tape.
    ///
    /// The pool holds a slot for each key, one for each PUT in flight, one for each smallest object that the retired
    /// allowance admits, since a replaced object keeps its slot until its removal is durable, and a spare. The journal
    /// holds one block for each fill, since the log may seal a block behind every record, and the margins of the
    /// suffix bounds.
    ///
    /// # Errors
    ///
    /// The text names the shape's member or the count that no layout holds, resident counts that are not the shape's, a
    /// record that asks joined writes, which the plan's storage makes none of, or the payload that the residents fill
    /// past the low watermark.
    pub(super) fn new(
        shape: &Shape,
        residents: &[u64],
        fills: u64,
        passes: u32,
    ) -> Result<Self, String> {
        // The record's JSON holds the member only where it asks a join, and the start commit's `Values` has no such field.
        let joins = |record: &Record| record.json().get("write_join").is_some();
        if shape.record.as_ref().is_some_and(joins) {
            return Err("write_join: the plan's storage joins no writes".to_owned());
        }
        let largest = shape.largest()? as u64;
        if largest > EXTENT_PAYLOAD {
            return Err(format!(
                "classes: a class of {largest} bytes passes one extent's payload of {EXTENT_PAYLOAD}"
            ));
        }
        let charges = charges(shape)?;
        let counted = residents.iter().map(|&keys| u128::from(keys)).sum::<u128>();
        if residents.len() != shape.classes.len() || counted != u128::from(shape.keys) {
            return Err(format!(
                "residents: {residents:?} for {} keys of {} classes",
                shape.keys,
                shape.classes.len()
            ));
        }
        let puts = u64::from(shape.concurrency);
        let retired_units = puts * charges.capped;
        let entries = (shape.keys)
            .checked_add(puts + retired_units / charges.least + 1)
            .and_then(|slots| u32::try_from(slots).ok())
            .ok_or("keys: the pool's slots")?;
        let slots = passes.max(MIN_SLOTS as u32);
        let margins = 2 * (BOUNDS.step + BOUNDS.margin) + BOUNDS.limits.uncertified;
        let units = prefix_floor(u64::from(slots), u64::from(entries))
            .and_then(|floor| floor.checked_add(fills)?.checked_add(margins))
            .and_then(|units| units.checked_next_multiple_of(MAX_ROOT_UNIT / IO_UNIT as u64))
            .ok_or("fills, passes: the prefix")?;
        let layout = Layout {
            units,
            slots,
            slot_units: u32::try_from(slot_units(u64::from(entries)))
                .map_err(|_| "keys: the slot units")?,
            entries,
        };
        let payload = (shape.payload(&layout)? / IO_UNIT) as u64;
        let resident = (residents.iter().zip(&charges.classes))
            .map(|(&keys, &units)| u128::from(keys) * u128::from(units))
            .sum::<u128>();
        let low = low_units(retired_units);
        let free = u128::from(payload).saturating_sub(resident);
        let placeable = free - free % u128::from(charges.first);
        if placeable < u128::from(low) {
            return Err(format!(
                "keys: beside the population's {resident} units the payload's {payload} leave {placeable} placeable, under the watermark's {low}"
            ));
        }
        Ok(Self {
            shape: shape.clone(),
            layout,
            retired_units,
            paced_unit_ns: PACED_UNIT_NS,
            timed: false,
            small_puts: 0,
        })
    }

    /// Holds a rig to what the plan and a driver of `limits` ask of it: `cap`, the bytes the owner may write, its
    /// `planner`, and its `arena`, whose response buffers are all free at this reading, as the owner's start asks, and
    /// which has a receive buffer free, as the fencer asks. The volume's attach, that start and the fencer refuse a rig
    /// short of these as well, but behind the store's first records and the driver. The rig runs at the depth and the
    /// buffer lengths that the shape's record states, so a run's record names what it ran at.
    ///
    /// # Errors
    ///
    /// The text names the part of the rig that falls short or differs, with both figures.
    pub(super) fn carried(
        &self,
        (cap, planner): (u64, &Planner),
        arena: &BufferArena<TestPlatform>,
        limits: ReservationLimits,
    ) -> Result<(), String> {
        let bytes = self.shape.bytes;
        if bytes > cap {
            return Err(format!(
                "bytes: the plan's {bytes} pass the rig's cap of {cap}"
            ));
        }
        let (values, reserving) = (self.shape.values(), limits.commands());
        let depth = u64::from(planner.table_depth);
        let burst = u64::from(planner.tick.submit_burst.max(planner.tick.terminal_burst));
        // A write needs a slot beside every read, metadata and reservation command.
        let shares = [values.read_commands, values.metadata_commands, reserving];
        let shares: u64 = shares.into_iter().map(u64::from).sum();
        if shares >= depth || burst > depth {
            return Err(format!(
                "table depth: {depth} for {shares} commands beside a write and a burst of {burst}"
            ));
        }
        if planner.table_depth != values.table_depth {
            return Err(format!(
                "table depth: {depth} where the shape's record states {}",
                values.table_depth
            ));
        }
        let (asked, pools) = (self.shape.pools()?, arena.config());
        for kind in PoolKind::STORAGE {
            let (asked, held) = (asked.pool(kind), pools.pool(kind));
            if held.count < asked.count || held.buffer_len != asked.buffer_len {
                return Err(format!(
                    "arena: the plan asks {asked:?}, and the rig holds {held:?}"
                ));
            }
        }
        let (report, held) = (limits.report_bytes(), pools.pool(PoolKind::Reservation));
        if held.count < reserving || held.buffer_len < report {
            return Err(format!(
                "arena: {reserving} commands and a Report of {report} bytes, and the rig holds {held:?}"
            ));
        }
        let (responses, receive) = (
            arena.report(PoolKind::ReadResponse),
            arena.report(PoolKind::ReceiveWrite),
        );
        if responses.free != responses.count {
            let (free, count) = (responses.free, responses.count);
            return Err(format!(
                "arena: {free} of {count} response buffers are free"
            ));
        }
        // The fencer writes its activation block from one.
        if receive.free == 0 {
            return Err("arena: no receive buffer is free".to_owned());
        }
        Ok(())
    }

    /// Runs the volume's attach dry over `storage`, the rig's `arena` and `planner` and a stand-in driver of `limits`,
    /// and holds its charge to the planner's budget. It holds every rule of the attach that rests on these alone: the
    /// read commands and the read-ahead, the tick's fields, the buffers' lengths against the record's chunk, the free
    /// maintenance and reservation buffers against their commands, and the receive buffers that are not retired against
    /// the fills. What rests on the driver's own reports, and the charge of the owner's start, stay with the attach and
    /// that start.
    ///
    /// # Errors
    ///
    /// The text names the attach's refusal, or the charge past the budget.
    pub(super) fn attachable(
        &self,
        storage: &Storage<TestPlatform>,
        arena: &BufferArena<TestPlatform>,
        (planner, limits): (&Planner, ReservationLimits),
    ) -> Result<(), String> {
        let disk = Dry::new(self.shape.bytes, &self.shape.values(), limits)
            .map_err(|error| format!("attach: {error}"))?;
        let charge = Volume::attach_charge(
            storage,
            arena,
            &disk,
            &*ScriptedClock::trusted(),
            &ServingAuthority::fixture_limits(limits),
            planner.table_depth,
            planner.tick,
        );
        let charge = charge.map_err(|error| format!("attach: {error:?}"))?;
        (EngineBudget::new(planner.budget).charge(charge))
            .map_err(|error| format!("attach: {error:?}"))
    }

    /// The storage of one tenure. Its watermarks keep the free units that the owner's start asks for the PUTs in flight
    /// beside the retired allowance. Its recovery helpers take the CPUs of the shape's pair, or those of the calling
    /// thread where the shape states none.
    ///
    /// # Errors
    ///
    /// The text names the read of the thread's affinity, or the refusal of the shape's payload under the layout, of a
    /// configuration, or of the storage's initialization.
    pub(super) fn storage(&self) -> Result<Storage<TestPlatform>, String> {
        let (shape, slots) = (&self.shape, self.layout.entries as usize);
        let payload = shape.payload(&self.layout)?;
        let cpus = match shape.cpus {
            Some(cpus) => cpus.recovery(),
            None => CpuSet::current().map_err(|error| format!("cpus: the affinity: {error}"))?,
        };
        let mut volume = host_form::volume_on(cpus, payload, self.layout.units, slots);
        volume.record.chunk_len = CHUNK_LEN;
        volume.reserve_units = RESERVE_UNITS;
        let retired = self.retired_units;
        volume.maintenance = Some(host_form::watermarks(low_units(retired), retired));
        let values = shape.values();
        volume.read_ops = values.read_ops;
        volume.read_commands = values.read_commands;
        volume.read_ahead = values.read_ahead;
        volume.metadata_commands = values.metadata_commands;
        let concurrency = shape.concurrency as usize;
        let (metadata_cap, body_cap) = caps(&shape.classes);
        let config = StorageConfig {
            page_size: 4096,
            engine_budget: ENGINE_BUDGET,
            body_cap,
            metadata_cap: Some(metadata_cap),
            lease_limit: 2 * concurrency + 16,
            object_rights: (concurrency + 1).max(8),
            reader_limit: 2,
            volume,
        };
        let validated = config
            .validate()
            .map_err(|error| format!("storage config: {error:?}"))?;
        let limits = [slots; SHARDS];
        let fills = [concurrency; SHARDS];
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
        let placement = PlacementConfig { control_home: 0 };
        let platform = TestPlatform::heap(validated.page_size());
        Storage::initialize_indexed(&validated, index, &placement, platform)
            .map_err(|failure| format!("storage: {:?}", failure.error))
    }

    /// The policy under which one pass follows another while the tenure serves, for as long as the layout has a slot free
    /// for the next one. Its time ceiling counts from `now_us`, a reading of the tenure's turn clock.
    ///
    /// # Errors
    ///
    /// The text names the policy's refusal.
    pub(super) fn policy(&self, now_us: u64) -> Result<CapturePolicy, String> {
        let slots = self.layout.entries as usize;
        let config = CaptureConfig {
            n_max: slots,
            slot_bound: slots,
            byte_trigger: u64::MAX,
            time_ceiling_ns: TIME_CEILING_NS,
            paced_unit_ns: self.paced_unit_ns,
            fast_unit_ns: self.paced_unit_ns,
            decision_ns: 1,
            max_removals_per_second: 1,
            q_cap: slots,
            extent_words: slots,
        };
        let now_ns = now_us.saturating_mul(1_000);
        CapturePolicy::new(config, now_ns, &mut EngineBudget::unlimited())
            .map_err(|error| format!("capture policy: {error:?}"))
    }

    /// The owner's endpoint for one client with as many flights as the shape's concurrency, each a GET or a PUT, over an
    /// arena of `buffers` response buffers. Every request slot is backed by a read's record and buffers, which the start
    /// commit's owner asks of all its slots, and the slots beside the PUTs are the reserve for GETs. The slots stay
    /// within the request table's bound, which is the wire's as well. The reply ring holds at least one entry for each
    /// slot, which suffices since the floor of the owner's start counts no more than the PUTs, the parked GETs and the GETs
    /// waiting on reads of one peer, each of which holds one of that peer's request slots.
    ///
    /// # Errors
    ///
    /// `read_ops` with the counts, where the lesser of the reads that the shape and the arena back and of the request
    /// table's bound leaves no slot beside the PUTs, or `buffer_bytes`, where one write of the record's buffers passes
    /// the bytes that the endpoint submits in a turn, which the owner's start refuses.
    pub(super) fn endpoint(&self, buffers: u32) -> Result<OwnerConfig, String> {
        let (values, puts) = (self.shape.values(), self.shape.concurrency);
        let held = BUFFERS_PER_READ + u32::from(values.read_ahead);
        let backed = values.read_ops.min(buffers / held);
        let slots = backed.min(MAX_REQUEST_SLOTS);
        if slots <= puts {
            return Err(format!(
                "read_ops: {backed} read-backed request slots under a table of {MAX_REQUEST_SLOTS} leave none for a GET beside {puts} PUTs"
            ));
        }
        let mut config = crate::net::owner_tests::OWNER;
        let turn = config.put.command_bytes;
        if values.buffer_bytes as usize > turn {
            return Err(format!(
                "buffer_bytes: a write of {} bytes passes the endpoint's {turn} a turn",
                values.buffer_bytes
            ));
        }
        (config.request_slots, config.peer_requests) = (slots, slots);
        (config.get_reserve, config.peer_get_reserve) = (slots - puts, slots - puts);
        (config.caps.slots, config.serve.slots) = (slots, slots);
        config.serve.replies = config.serve.replies.max(slots);
        (config.put.puts, config.put.peer_puts) = (puts, puts);
        config.put.run_waiters = puts;
        host_form::classes(&mut config.put, self.small_puts);
        Ok(config)
    }
}
