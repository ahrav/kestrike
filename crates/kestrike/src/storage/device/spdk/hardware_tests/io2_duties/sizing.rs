//! The plan of a duties' tenure: its layout, and the storage, the capture policy and the endpoint over it.
//!
//! - ONE-EXTENT: every class of the shape fits one extent's payload, so the storage carries no sequence arena, which
//!   `Duties::capturing` refuses, and each pool slot takes one checkpoint row.
//! - SLOT-PER-PASS: a tenure writes a checkpoint slot once. The slot that a Publish leaves unnamed stays quarantined
//!   to the tenure's end, and a start with no free slot is refused, so the layout holds one slot for each pass that
//!   the tenure is planned for.
//! - POLICY-COVERS-POOL: the policy admits a member and a side-list entry for every pool slot, so a full pool starts a
//!   pass, and the removals of a pass cannot end it at the side list's bound.
//! - MAINTAINED: the volume carries watermarks, since the owner's maintenance, which frees the fill record of each
//!   ended PUT, does nothing over a volume with none.
//! - RESIDENT: the payload holds the population beside the low watermark, counted at the classes' equal weights. A
//!   population that leans to the larger classes takes more than the plan counts.

use super::super::cell::ops::{Class, SHARDS};
use super::super::cell::owner::{CHUNK_LEN, ENGINE_BUDGET, Shape};
use super::super::cell::shape::{Planner, Record};
use super::super::gated::owner::BOUNDS;
use super::host_form;
use crate::failover::records::{Layout, MAX_ROOT_UNIT, MIN_SLOTS, prefix_floor, slot_units};
use crate::index::{IndexConfig, Ratio, ShardLimits};
use crate::net::{BUFFERS_PER_READ, MAX_REQUEST_SLOTS, OwnerConfig};
use crate::storage::layout::ObjectGeometry;
use crate::storage::owner_fixture::TestPlatform;
use crate::storage::{
    CaptureConfig, CapturePolicy, EXTENT_PAYLOAD, EngineBudget, IO_UNIT, PlacementConfig, PoolKind,
    RecordConfig, ReservationLimits, Storage, StorageConfig, ValidatedBufferConfig,
    VolumeWatermarks,
};

/// The shape record of a tenure at a concurrency of 8, in working values. Its 16 read operations take 20 response
/// buffers, which back 10 request slots at two buffers a read: 8 PUTs and a reserve of 2 for GETs. The cell's values
/// for a shape with no record back 6 slots at that concurrency.
pub(super) const RECORD: &str = r#"{"read_ops":16,"read_commands":4,"read_ahead":0,"buffer_bytes":16384,"table_depth":16,"metadata_commands":1}"#;

/// The time from one pass's start to the next one's, where the pass ends sooner. A pass that takes longer is followed
/// by the next at once. The ceiling spaces the starts and not the Publishes: the record view, which runs every 50 ms,
/// reads the newest named checkpoint, and two Publishes between two views leave the first one unreported.
const TIME_CEILING_NS: u64 = 100_000_000;
/// The least time between two unit writes of a pass.
const PACED_UNIT_NS: u64 = 100_000;
/// The clean reserve of the storage, in units.
const RESERVE_UNITS: u64 = 1;

/// The low watermark over a retired allowance of `retired_units`: the reserve, a largest object for each PUT in flight,
/// which comes to the allowance once more, and the allowance. It is the floor that the owner's start asks.
fn low_units(retired_units: u64) -> u64 {
    RESERVE_UNITS + 2 * retired_units
}

/// The largest metadata and the largest body of the shape's classes, which two classes can hold.
fn caps(shape: &Shape) -> (usize, usize) {
    let largest = |bytes: fn(&Class) -> usize| shape.classes.iter().map(bytes).max().unwrap_or(0);
    (largest(|class| class.metadata), largest(|class| class.body))
}

/// What the shape's objects charge, in units.
struct Charges {
    /// The smallest class's object.
    least: u64,
    /// One object of each class.
    sum: u64,
    /// An object of the storage's two caps, the largest one it admits. It can span two extents where no class does.
    capped: u64,
}

fn charges(shape: &Shape) -> Result<Charges, String> {
    let record = RecordConfig {
        chunk_len: CHUNK_LEN,
    }
    .validate()
    .map_err(|error| format!("record config: {error:?}"))?;
    let units = |bytes: usize| {
        ObjectGeometry::new(bytes as u64, &record).map(|object| object.total_units())
    };
    let classes = (shape.classes.iter()).map(|class| units(class.staged()));
    let classes = classes.collect::<Option<Vec<_>>>();
    let (metadata, body) = caps(shape);
    let capped = units(metadata.saturating_add(body));
    let (Some(classes), Some(capped)) = (classes, capped) else {
        return Err("classes: an object past the object limit".to_owned());
    };
    Ok(Charges {
        least: classes.iter().copied().min().ok_or("classes: none")?,
        sum: classes.iter().sum(),
        capped,
    })
}

#[derive(Debug, Clone)]
pub(super) struct Plan {
    shape: Shape,
    /// The volume record's layout. Its entries are the pool's slots.
    pub(super) layout: Layout,
    /// The units of retired objects at which the storage refuses a fill: one largest object for each PUT in flight.
    retired_units: u64,
}

impl Plan {
    /// Plans a tenure of `shape` whose layout is sized for `fills` fills and `passes` checkpoints. Both are the
    /// caller's estimates. No bound of the tenure enforces them, and a plan of zero passes still runs captures over the
    /// least count of slots, [`MIN_SLOTS`]. Passes run from the first serving turn, so both counts take in the load
    /// ahead of a measured span, and an eviction or an expiry counts with the fills.
    ///
    /// The pool holds a slot for each key, one for each PUT in flight, one for each smallest object that the retired
    /// allowance admits, since a replaced object keeps its slot until its removal is durable, and a spare. The journal
    /// holds one block for each fill, since the log may seal a block behind every record, and the margins of the
    /// suffix bounds.
    ///
    /// # Errors
    ///
    /// The text names the shape's member or the count that no layout holds, a record that asks joined writes, which the
    /// plan's storage makes none of, or the payload that the population at the classes' equal weights fills past the low
    /// watermark.
    pub(super) fn new(shape: &Shape, fills: u64, passes: u32) -> Result<Self, String> {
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
        let resident = u128::from(shape.keys) * u128::from(charges.sum);
        let resident = resident.div_ceil(shape.classes.len() as u128);
        let low = u128::from(low_units(retired_units));
        if resident + low > u128::from(payload) {
            return Err(format!(
                "keys: the population's {resident} units and the watermark's {low} pass the payload's {payload}"
            ));
        }
        Ok(Self {
            shape: shape.clone(),
            layout,
            retired_units,
        })
    }

    /// Holds a rig to what the plan and a driver of `limits` ask of it: `cap`, the bytes the owner may write, its
    /// `planner`, and the `pools` of its arena. The volume's attach and the owner's start refuse a rig short of these as
    /// well, but behind the store's first records and the driver.
    ///
    /// # Errors
    ///
    /// The text names the part of the rig that falls short, with both figures.
    pub(super) fn carried(
        &self,
        (cap, planner): (u64, &Planner),
        pools: &ValidatedBufferConfig,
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
        let asked = self.shape.pools()?;
        for kind in PoolKind::STORAGE {
            let (asked, held) = (asked.pool(kind), pools.pool(kind));
            if held.count < asked.count || held.buffer_len < asked.buffer_len {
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
        Ok(())
    }

    /// The storage of one tenure. Its watermarks keep the free units that the owner's start asks for the PUTs in flight
    /// beside the retired allowance.
    ///
    /// # Errors
    ///
    /// The text names the refusal of the shape's payload under the layout, of a configuration, or of the storage's
    /// initialization.
    ///
    /// # Panics
    ///
    /// Where the shape states no CPU pair and the calling thread's affinity does not read.
    pub(super) fn storage(&self) -> Result<Storage<TestPlatform>, String> {
        let (shape, slots) = (&self.shape, self.layout.entries as usize);
        let payload = shape.payload(&self.layout)?;
        // The test volume reads the thread's affinity, which a shape that states its CPUs does not need.
        let mut volume = match shape.cpus {
            Some(cpus) => host_form::volume_on(cpus.recovery(), payload, self.layout.units, slots),
            None => crate::storage::test_volume_with(payload, self.layout.units, slots),
        };
        volume.record.chunk_len = CHUNK_LEN;
        volume.reserve_units = RESERVE_UNITS;
        volume.maintenance = Some(VolumeWatermarks {
            low_units: low_units(self.retired_units),
            min_free_slots: 1,
            retired_units: self.retired_units,
        });
        let values = shape.values();
        volume.read_ops = values.read_ops;
        volume.read_commands = values.read_commands;
        volume.read_ahead = values.read_ahead;
        volume.metadata_commands = values.metadata_commands;
        let concurrency = shape.concurrency as usize;
        let (metadata_cap, body_cap) = caps(shape);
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
        Storage::initialize_indexed(&validated, index, &placement, TestPlatform::heap(4096))
            .map_err(|failure| format!("storage: {:?}", failure.error))
    }

    /// The policy under which one pass follows another while the tenure serves, for the passes the layout holds a
    /// slot for. Its time ceiling counts from `now_us`, a reading of the tenure's turn clock.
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
            paced_unit_ns: PACED_UNIT_NS,
            fast_unit_ns: PACED_UNIT_NS,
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
    /// within the request table's bound, which is the wire's as well.
    ///
    /// # Errors
    ///
    /// `read_ops` with the counts, where the reads that the shape and the arena back leave no slot beside its PUTs.
    pub(super) fn endpoint(&self, buffers: u32) -> Result<OwnerConfig, String> {
        let (values, puts) = (self.shape.values(), self.shape.concurrency);
        let held = BUFFERS_PER_READ + u32::from(values.read_ahead);
        let slots = (values.read_ops.min(buffers / held)).min(MAX_REQUEST_SLOTS);
        if slots <= puts {
            return Err(format!(
                "read_ops: {slots} read-backed request slots leave none for a GET beside {puts} PUTs"
            ));
        }
        let mut config = crate::net::owner_tests::OWNER;
        (config.request_slots, config.peer_requests) = (slots, slots);
        (config.get_reserve, config.peer_get_reserve) = (slots - puts, slots - puts);
        (config.caps.slots, config.serve.slots) = (slots, slots);
        (config.put.puts, config.put.peer_puts) = (puts, puts);
        config.put.run_waiters = puts;
        Ok(config)
    }
}
