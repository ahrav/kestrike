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

use super::super::cell::ops::{Class, SHARDS};
use super::super::cell::owner::{ENGINE_BUDGET, Shape};
use super::super::gated::owner::BOUNDS;
use crate::failover::records::{Layout, MAX_ROOT_UNIT, MIN_SLOTS, prefix_floor, slot_units};
use crate::index::{IndexConfig, Ratio, ShardLimits};
use crate::net::{BUFFERS_PER_READ, OwnerConfig};
use crate::storage::owner_fixture::TestPlatform;
use crate::storage::{
    CaptureConfig, CapturePolicy, EXTENT_PAYLOAD, EngineBudget, IO_UNIT, PlacementConfig, Storage,
    StorageConfig, VolumeWatermarks, work_bound,
};

/// The shape record of a tenure at a concurrency of 8, in working values. Its 16 read operations take 20 response
/// buffers, which back 10 request slots at two buffers a read: 8 PUTs and a reserve of 2 for GETs. The cell's values
/// for a shape with no record back 6 slots at that concurrency.
pub(super) const RECORD: &str = r#"{"read_ops":16,"read_commands":4,"read_ahead":0,"buffer_bytes":16384,"table_depth":16,"metadata_commands":1}"#;

/// The time from one pass's start to the next one's, where the pass ends sooner. A pass that takes longer is followed
/// by the next at once. The record view runs every 50 ms, so the report names each checkpoint of such short passes.
const TIME_CEILING_NS: u64 = 100_000_000;
/// The least time between two unit writes of a pass.
const PACED_UNIT_NS: u64 = 100_000;

#[derive(Debug, Clone)]
pub(super) struct Plan {
    shape: Shape,
    /// The volume record's layout. Its entries are the pool's slots.
    pub(super) layout: Layout,
}

impl Plan {
    /// Plans a tenure of `shape` that acknowledges at most `fills` fills and publishes at most `passes` checkpoints.
    /// Passes run from the first serving turn, so both counts take in the load ahead of a measured span, and an
    /// eviction or an expiry counts with the fills. The pool holds a slot for each key, one for each PUT in flight and
    /// one for the object that PUT replaces, and a spare. The journal holds one block for each fill, since the log may
    /// seal a block behind every record, and the margins of the suffix bounds.
    ///
    /// # Errors
    ///
    /// The text names the shape's member or the count that no layout holds.
    pub(super) fn new(shape: &Shape, fills: u64, passes: u32) -> Result<Self, String> {
        let largest = shape.largest()? as u64;
        if largest > EXTENT_PAYLOAD {
            return Err(format!(
                "classes: a class of {largest} bytes passes one extent's payload of {EXTENT_PAYLOAD}"
            ));
        }
        let entries = (shape.keys)
            .checked_add(2 * u64::from(shape.concurrency) + 1)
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
        Ok(Self {
            shape: shape.clone(),
            layout,
        })
    }

    /// The storage of one tenure. Its watermarks allow one largest object retired for each PUT in flight, and keep the
    /// free units that the owner's start asks for those PUTs beside that allowance.
    ///
    /// # Errors
    ///
    /// The text names the refusal of the shape's payload under the layout, of a configuration, or of the storage's
    /// initialization.
    pub(super) fn storage(&self) -> Result<Storage<TestPlatform>, String> {
        let (shape, slots) = (&self.shape, self.layout.entries as usize);
        let payload = shape.payload(&self.layout)?;
        let mut volume = crate::storage::test_volume_with(payload, self.layout.units, slots);
        let record_units = (shape.largest()? / IO_UNIT) as u64 + 2;
        volume.alloc_search_words =
            work_bound((payload / IO_UNIT) as u64, slots, record_units.min(64));
        let values = shape.values();
        volume.read_ops = values.read_ops;
        volume.read_commands = values.read_commands;
        volume.read_ahead = values.read_ahead;
        volume.metadata_commands = values.metadata_commands;
        if let Some(cpus) = shape.cpus {
            volume.recovery.cpus = cpus.recovery();
        }
        let concurrency = shape.concurrency as usize;
        let largest = |bytes: fn(&Class) -> usize| shape.classes.iter().map(bytes).max();
        let mut config = StorageConfig {
            page_size: 4096,
            engine_budget: ENGINE_BUDGET,
            body_cap: largest(|class| class.body).unwrap_or(0),
            metadata_cap: largest(|class| class.metadata),
            lease_limit: 2 * concurrency + 16,
            object_rights: (concurrency + 1).max(8),
            reader_limit: 2,
            volume,
        };
        let refused = |error| format!("storage config: {error:?}");
        let bare = config.validate().map_err(refused)?;
        let in_flight = u64::from(shape.concurrency) * bare.largest_geometry().total_units();
        config.volume.maintenance = Some(VolumeWatermarks {
            low_units: config.volume.reserve_units + 2 * in_flight,
            min_free_slots: 1,
            retired_units: in_flight,
        });
        let validated = config.validate().map_err(refused)?;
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

    /// The owner's endpoint for one client with as many flights as the shape's concurrency, each a GET or a PUT. Every
    /// request slot is backed by a read's record and buffers, which the start commit's owner asks of all its slots,
    /// and the slots beside the PUTs are the reserve for GETs.
    ///
    /// # Errors
    ///
    /// `read_ops` with the counts, where the shape's reads back no slot beside its PUTs.
    pub(super) fn endpoint(&self) -> Result<OwnerConfig, String> {
        let (values, puts) = (self.shape.values(), self.shape.concurrency);
        let buffers = values.read_buffers().ok_or("read_ops: the read buffers")?;
        let held = BUFFERS_PER_READ + u32::from(values.read_ahead);
        let slots = values.read_ops.min(buffers / held);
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
