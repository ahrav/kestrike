//! The layout reserves checkpoint slots for the entry cap, one delta block per INSERT or REMOVE record in one
//! tenure, and the suffix bounds' margins. The shard's one coverage page holds `INTERVALS` intervals of every key below
//! its cap. A capturing tenure requires each class to fit within one extent's payload.

use std::num::{NonZeroU16, NonZeroU32};

use super::super::cell::ops::SHARDS;
use super::super::cell::owner::{CHUNK_LEN, ENGINE_BUDGET, Shape};
use super::super::cell::shape::{Record, unbudgeted_arena};
use super::instants::Rate;
use crate::bind::{DeviceKind, identities, identity_reach};
use crate::failover::records::{Layout, MAX_ROOT_UNIT, MIN_SLOTS, Reach, prefix_floor, slot_units};
use crate::index::{IndexConfig, Ratio, ShardLimits};
use crate::storage::checkpoint::SuffixBounds;
use crate::storage::owner_fixture::TestPlatform;
use crate::storage::store::ITEM_LIMIT;
use crate::storage::{
    AttachShape, BufferArena, DriverGrant, EXTENT_PAYLOAD, HostGrant, IO_UNIT, PlacementConfig,
    PoolKind, ReportShare, ReservationLimits, Shaped, Storage, StorageConfig,
    ValidatedBufferConfig, ValidatedConfig, VolumeWatermarks,
};

const GUARD_LIMIT: usize = 1 << 26;
/// The layout reserves two checkpoint entries per key.
const EXTENTS: u64 = 2;
pub(crate) const CAPTURE_SLOTS: usize = 1 << 12;
pub(crate) const INTERVALS: usize = 4;

/// The volume record's layout and the shard record's page count and page cap.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) struct Sized {
    pub(crate) layout: Layout,
    pub(crate) pages: NonZeroU16,
    pub(crate) page_cap: NonZeroU32,
}

/// The fills and the invalidations of one tenure of the pattern.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) struct Pattern {
    pub(crate) fills: u64,
    pub(crate) invalidations: u64,
}

impl Pattern {
    /// `refilling` adds a stream's `refills` to the tenure's fills, so the layout and the storage hold them as
    /// they hold the pattern's own. `None` where the count passes `u64`.
    pub(crate) fn refilling(self, refills: u64) -> Option<Self> {
        let fills = self.fills.checked_add(refills)?;
        Some(Self { fills, ..self })
    }
}

/// A tenure's shape beside its workload's PUT width, the concurrency the workload's bytes state. The sizing, the storage and the endpoint take the PUT cap from `width` ([`put_cap`]). The shape's own `concurrency` stays the exercise's, which the arena's pools and the read operations follow.
///
/// Where the volume states a rate, `ruled` holds the result of the attach shape's rule: the shape's record states that result's attach shape, `width` is its PUTs, the storage's lease and right limits follow its GETs and PUTs, and the arena holds its buffer counts.
#[derive(Debug, Clone, Copy)]
pub(crate) struct Wide<'s> {
    pub(crate) shape: &'s Shape,
    pub(crate) width: u32,
    pub(crate) ruled: Option<Ruled>,
}

/// What the attach shape's rule gives a tenure whose volume states a rate, beside the refills of the tenure's load.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) struct Ruled {
    pub(crate) shaped: Shaped,
    /// The refills the tenure's load sends at the most. Each retires the object it replaces, so the slot pool holds one retired slot more for each.
    pub(crate) load: u64,
}

impl Ruled {
    /// The pending commands at which the tenure's command table reads full: every read command of the read share and every write the PUTs hold open at once. A GET holds read commands and a PUT writes one object's commands, so the table's other slots, which the metadata commands, the reservation commands and the rest of the write share hold, stay out of the count.
    pub(crate) fn full(&self) -> u32 {
        (self.shaped.shape.read_commands).saturating_add(self.shaped.open_writes)
    }
}

/// The bytes of read-response buffers and of receive-write buffers a host grants an owner, as the product's start plan hands them to the rule.
const READ_GRANT: u64 = 64 << 20;
const WRITE_GRANT: u64 = 24 << 20;

/// What the host grants the gated owner of a volume that states `rate`: the two byte grants, the rate, the owner's one client, and objects of one extent.
pub(crate) fn granted(rate: Rate) -> HostGrant {
    HostGrant {
        read_bytes: READ_GRANT,
        write_bytes: WRITE_GRANT,
        operations: Some(rate.operations),
        bytes: Some(rate.bytes),
        clients: 1,
        extents: 1,
        open_writes: None,
    }
}

/// `ruled` is the result of the attach shape's rule for the gated owner of a volume of shared reach that states `rate`: under the grant the kind's driver is expected to give, the Report deadline and the commands of `limits`, and the host's two byte grants.
///
/// # Errors
///
/// The rule's refusal, with the names of the rate's two variables.
pub(crate) fn ruled(rate: Rate, limits: ReservationLimits) -> Result<Shaped, String> {
    let kind = AttachShape::UNMAPPED;
    let driver = DriverGrant::expected(kind, Some(ReportShare::of(limits)));
    AttachShape::derive(Some(kind), &driver, CHUNK_LEN, &granted(rate)).map_err(|refusal| {
        use super::super::cell::inputs::Reader;
        use super::instants::{IOPS, THROUGHPUT};
        let (iops, throughput) = (Reader::name(IOPS), Reader::name(THROUGHPUT));
        format!("{iops}, {throughput}: the attach shape's rule refuses the rate: {refusal:?}")
    })
}

impl std::ops::Deref for Wide<'_> {
    type Target = Shape;

    fn deref(&self) -> &Shape {
        self.shape
    }
}

pub(crate) fn selected() -> Option<DeviceKind> {
    let mut rows = identities().map(|(kind, _, pci)| (kind, pci));
    let single = |&(kind, pci): &(DeviceKind, (u16, u16))| {
        identity_reach(kind, pci) != Reach::Shared && crate::storage::device::serves_kind(kind, pci)
    };
    rows.find(single).map(|(kind, _)| kind)
}

pub(crate) fn kinded(shape: Shape) -> Result<Shape, String> {
    let Some(kind) = selected() else {
        return Ok(shape);
    };
    recorded(shape, AttachShape::expected(kind, CHUNK_LEN))
}

/// `shape` with the record that states the attach shape `granted`.
fn recorded(shape: Shape, granted: AttachShape) -> Result<Shape, String> {
    let members = serde_json::json!({
        "read_ops": granted.read_ops,
        "read_commands": granted.read_commands,
        "read_ahead": granted.read_ahead,
        "buffer_bytes": granted.buffer_bytes,
        "table_depth": granted.table_depth,
        "metadata_commands": granted.metadata_commands,
        "write_join": granted.write_join,
    });
    let record = Record::parse(members.to_string().as_bytes())?;
    Ok(Shape {
        record: Some(record),
        ..shape
    })
}

/// `ruling` is what the attach shape's rule gives the tenure of `crash`: the result under the rate `crash` states with the refills of its load, and `None` where it states no rate.
///
/// # Errors
///
/// A rate beside a build that serves a kind one host reaches, the refusal of the gated owner's reservation limits, and [`ruled`]'s.
pub(crate) fn ruling(crash: &super::instants::Given) -> Result<Option<Ruled>, String> {
    let Some(rate) = crash.rate else {
        return Ok(None);
    };
    if let Some(kind) = selected() {
        use super::super::cell::inputs::Reader;
        let name = Reader::name(super::instants::IOPS);
        return Err(format!(
            "{name}: a volume's rate shapes the owner of a volume that several hosts reach, and this build \
             serves the kind {kind}"
        ));
    }
    let limits = super::owner::limits().map_err(|refused| refused.code)?;
    let shaped = ruled(rate, limits)?;
    let load = crash.load;
    Ok(Some(Ruled { shaped, load }))
}

/// `ruled_as` is the shape a tenure of `crash` runs under, beside the rule's result: `shape` with the record of that result's attach shape where `crash` states the volume's rate, and [`kinded`]'s shape where it states none.
///
/// # Errors
///
/// As [`ruling`], and the record's refusal of the members.
pub(crate) fn ruled_as(
    shape: Shape,
    crash: &super::instants::Given,
) -> Result<(Shape, Option<Ruled>), String> {
    match ruling(crash)? {
        Some(ruled) => Ok((recorded(shape, ruled.shaped.shape)?, Some(ruled))),
        None => Ok((kinded(shape)?, None)),
    }
}

/// The pools of the arena a tenure of `shape` places: the shape's own pool plan, and under the rule's result the buffer counts of that result, each of the attach shape's buffer length.
///
/// # Errors
///
/// The pool plan's refusal.
pub(crate) fn pools(shape: &Wide<'_>) -> Result<ValidatedBufferConfig, String> {
    use crate::storage::device::{BufferConfig, PoolSpec};
    let Some(Ruled { shaped, .. }) = shape.ruled else {
        return shape.pools();
    };
    let len = shaped.shape.buffer_bytes;
    let pool = |kind, count, buffer_len| PoolSpec {
        kind,
        count,
        buffer_len,
    };
    let pools = [
        pool(PoolKind::ReadResponse, shaped.read_buffers, len),
        pool(PoolKind::ReceiveWrite, shaped.write_buffers, len),
        pool(PoolKind::Maintenance, shaped.maintenance_buffers(), len),
        pool(PoolKind::Reservation, 2, IO_UNIT as u32),
    ];
    let nodes = crate::storage::placement::NodeMask::from_nodes(&[0]).ok_or("arena: node 0")?;
    let config = BufferConfig {
        hugepage: crate::storage::os::HugepageSize::TwoMiB,
        nodes,
        pools: &pools,
    };
    (config.validate()).map_err(|error| format!("arena config: {error:?}"))
}

/// The arena a tenure of `shape` places on `platform`, of [`pools`].
///
/// # Errors
///
/// [`pools`]' refusal and the arena's.
pub(crate) fn arena(
    shape: &Wide<'_>,
    platform: TestPlatform,
) -> Result<BufferArena<TestPlatform>, String> {
    unbudgeted_arena(&pools(shape)?, platform)
}

/// # Errors
///
/// `sized` returns the first sizing error. Class sizing requires at least one class; each `metadata + body` sum must fit in `usize` and be at most `EXTENT_PAYLOAD`. The sum `pattern.fills + pattern.invalidations` must fit in `u64` and be at most `retired_slots(shape)`. The pool requires `max(shape.keys * EXTENTS, object_slots(shape)) <= CAPTURE_SLOTS`. Other errors include overflow in slot, entry-cap, or layout calculations, a `shape.bytes` off the unit, insufficient payload after the prefix, and a coverage page larger than `ITEM_LIMIT`.
pub(crate) fn sized(
    shape: &Wide<'_>,
    pattern: Pattern,
    bounds: &SuffixBounds,
) -> Result<Sized, String> {
    let largest = shape.largest()? as u64;
    if largest > EXTENT_PAYLOAD {
        return Err(format!(
            "classes: a class of {largest} bytes passes one extent's payload of {EXTENT_PAYLOAD}"
        ));
    }
    let slots = object_slots(shape)?;
    let records = retirements(shape, pattern)?;
    let cap = (shape.keys.checked_mul(EXTENTS))
        .ok_or("keys: the entry cap")?
        .max(slots);
    if cap > CAPTURE_SLOTS as u64 {
        return Err(format!(
            "{}: {} keys need a pool of {cap} slots, which passes the capture's slot bound of {CAPTURE_SLOTS}",
            super::super::cell::inputs::Reader::name("KEYS"),
            shape.keys
        ));
    }
    let entries = u32::try_from(cap).map_err(|_| "keys: the entry cap")?;
    let floor = prefix_floor(MIN_SLOTS, cap).ok_or("keys: the prefix floor")?;
    let slot = u32::try_from(slot_units(cap)).map_err(|_| "keys: slot units")?;
    let delta = log_bound(records, bounds)?;
    let units = (floor.checked_add(delta))
        .and_then(|units| units.checked_next_multiple_of(MAX_ROOT_UNIT / IO_UNIT as u64))
        .ok_or("pattern: the prefix")?;
    let layout = Layout {
        units,
        slots: MIN_SLOTS as u32,
        slot_units: slot,
        entries,
    };
    shape.payload(&layout)?;
    let entries = (usize::try_from(shape.keys).ok())
        .and_then(|keys| keys.checked_mul(INTERVALS))
        .ok_or("keys: the coverage page")?;
    let page = crate::storage::page_coverage::page_len(entries.max(1));
    let page_cap = (page <= ITEM_LIMIT)
        .then(|| u32::try_from(page).ok().and_then(NonZeroU32::new))
        .flatten()
        .ok_or(format!(
            "keys: a coverage page of {page} bytes passes the store's item limit of {ITEM_LIMIT}"
        ))?;
    Ok(Sized {
        layout,
        pages: NonZeroU16::MIN,
        page_cap,
    })
}

fn log_bound(records: u64, bounds: &SuffixBounds) -> Result<u64, String> {
    (bounds.step.checked_add(bounds.margin))
        .and_then(|margins| margins.checked_mul(2))
        .and_then(|margins| margins.checked_add(bounds.limits.uncertified))
        .and_then(|margins| margins.checked_add(records))
        .ok_or_else(|| "pattern: the delta blocks".to_owned())
}

pub(crate) fn tenure_log(pattern: Pattern, bounds: &SuffixBounds) -> Result<u64, String> {
    let records = pattern.fills.checked_add(pattern.invalidations);
    log_bound(records.ok_or("pattern: the retired records")?, bounds)
}

/// `carried` accepts a recorded layout when its slot count, slot size, and entry cap match `needed` and its prefix
/// is at least as large.
pub(crate) fn carried(recorded: &Layout, needed: &Layout) -> Result<(), String> {
    let fits = recorded.slots == needed.slots
        && recorded.slot_units == needed.slot_units
        && recorded.entries == needed.entries
        && recorded.units >= needed.units;
    fits.then_some(()).ok_or(format!(
        "pattern: the volume record's layout {recorded:?} carries no tenure that needs {needed:?}"
    ))
}

/// `record_units` bounds the unit charge for one object in the shape's largest class.
fn record_units(shape: &Shape) -> Result<u64, String> {
    Ok((shape.largest()? / IO_UNIT) as u64 + 2)
}

/// The slots the pool keeps for retired objects: twice the units of the largest class, and one more for each refill of the tenure's load.
fn retired_slots(shape: &Wide<'_>) -> Result<u64, String> {
    let load = shape.ruled.map_or(0, |ruled| ruled.load);
    Ok((record_units(shape)?.saturating_mul(2).max(1)).saturating_add(load))
}

fn retirements(shape: &Wide<'_>, pattern: Pattern) -> Result<u64, String> {
    let retirements = (pattern.fills.checked_add(pattern.invalidations))
        .ok_or("pattern: the retirement backlog")?;
    let slots = retired_slots(shape)?;
    if retirements > slots {
        return Err(format!(
            "pattern: {retirements} fills and invalidations pass the slot pool's {slots} slots for retired objects"
        ));
    }
    Ok(retirements)
}

/// The retired watermark holds every retirement of the pattern at `charge` units, with a floor of two charges.
fn backlog_units(retirements: u64, charge: u64) -> Result<u64, String> {
    let backlog = (retirements.checked_mul(charge)).ok_or("pattern: the retirement backlog")?;
    Ok(backlog.max(charge.saturating_mul(2)))
}

/// The PUTs the gated owner's endpoint admits at once for its one principal: the workload's PUT width, and the standard test owner's PUT cap at the least. The storage keeps a fill record, two lease credits, an object slot and a promise of its watermark floor for each.
pub(crate) fn put_cap(shape: &Wide<'_>) -> u32 {
    (shape.width).max(crate::net::owner_tests::OWNER.put.puts)
}

pub(crate) fn object_slots(shape: &Wide<'_>) -> Result<u64, String> {
    let (puts, retired) = (u64::from(put_cap(shape)), retired_slots(shape)?);
    (shape.keys.checked_add(puts))
        .and_then(|slots| slots.checked_add(retired))
        .and_then(|slots| slots.checked_add(1))
        .ok_or_else(|| "keys: past u64".to_owned())
}

/// `storage` rejects a warm-load guard larger than 64 MiB and sets `recovery.input_bytes` to at least the guard
/// size.
pub(crate) fn storage(
    shape: &Wide<'_>,
    pattern: Pattern,
    layout: &Layout,
) -> Result<Storage<TestPlatform>, String> {
    let payload = shape.payload(layout)?;
    let needed = object_slots(shape)?;
    if u64::from(layout.entries) < needed {
        return Err(format!(
            "keys: a pool of {needed} slots passes the layout's entry cap of {}",
            layout.entries
        ));
    }
    let slots = usize::try_from(layout.entries).map_err(|_| "keys: past usize")?;
    let mut volume = shape.fixture(payload, layout.units, slots);
    let record_units = record_units(shape)?;
    volume.alloc_search_words =
        crate::storage::work_bound((payload / IO_UNIT) as u64, slots, record_units.min(64));
    let values = shape.values();
    volume.read_ops = values.read_ops;
    volume.read_commands = values.read_commands;
    volume.read_ahead = values.read_ahead;
    volume.metadata_commands = values.metadata_commands;
    volume.block_roots = 0;
    let jobs = (crate::storage::checkpoint::WINDOWS + 2) as u32;
    (volume.recovery.jobs, volume.recovery.adopt) = (jobs, jobs);
    let recovery = &mut volume.recovery;
    let window = (values.buffer_bytes as usize).min(crate::storage::checkpoint::READ_LEN as usize);
    let output = window.saturating_mul(recovery.output_bytes / recovery.input_bytes);
    recovery.input_bytes = recovery.input_bytes.max(window);
    recovery.output_bytes = recovery.output_bytes.max(output);
    let words = (slots as u64).div_ceil(64) + (payload / IO_UNIT).div_ceil(64) as u64;
    let guard = (usize::try_from(words).ok())
        .and_then(|words| words.checked_mul(8))
        .filter(|&guard| guard <= GUARD_LIMIT)
        .ok_or("bytes: the warm load's guard")?;
    recovery.input_bytes = recovery.input_bytes.max(guard);
    // Under the rule's result each GET and each PUT holds lease credits and a right, as the product's start plan counts them; the exercise's own shape counts its PUT cap and its one operation in flight.
    let (requests, rights) = match shape.ruled {
        Some(Ruled { shaped, .. }) => {
            let slots = shaped.gets.saturating_add(shaped.puts) as usize;
            (slots, slots)
        }
        None => (put_cap(shape) as usize, shape.concurrency as usize),
    };
    let mut config = StorageConfig {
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
        lease_limit: 2 * requests + 16,
        object_rights: (rights + 1).max(8),
        reader_limit: 2,
        volume,
    };
    let retirements = retirements(shape, pattern)?;
    let (validated, backlog) =
        watermarked(&mut config, (retirements, record_units), put_cap(shape))?;
    resident(shape, &validated, (slots as u64, backlog))?;
    let limits = [slots; SHARDS];
    let fills = [put_cap(shape) as usize; SHARDS];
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
    (validated.engine_budget().charge(total))
        .map_err(|error| format!("storage: {:?}", crate::storage::InitError::Envelope(error)))?;
    let placement = PlacementConfig { control_home: 0 };
    Storage::initialize_indexed(&validated, index, &placement, TestPlatform::heap(4096))
        .map_err(|failure| format!("storage: {:?}", failure.error))
}

/// `resident` requires the placeable ceiling to hold the watermark's `low_units`, one largest charge for every key
/// and every PUT the endpoint admits, the retired allowance, and `Cmax - 1` units of fragmentation per object slot.
fn resident(
    shape: &Wide<'_>,
    validated: &ValidatedConfig,
    (slots, retired): (u64, u64),
) -> Result<(), String> {
    let refused = |error| format!("storage config: {error:?}");
    let puts = put_cap(shape);
    let low = validated.structural_floor(puts).map_err(refused)?;
    let charge = (validated.structural_floor(1).map_err(refused)?)
        .saturating_sub(validated.structural_floor(0).map_err(refused)?);
    let charged = (shape.keys.checked_add(u64::from(puts)))
        .and_then(|objects| objects.checked_mul(charge))
        .and_then(|units| units.checked_add(retired));
    let lost = slots.checked_mul(charge.saturating_sub(1));
    let needed = (charged.zip(lost))
        .and_then(|(charged, lost)| charged.checked_add(lost))
        .and_then(|units| units.checked_add(low))
        .ok_or("bytes: the resident pattern's units")?;
    let ceiling = validated.placeable_ceiling();
    match needed <= ceiling {
        true => Ok(()),
        false => Err(format!(
            "bytes: the resident pattern and the headroom watermark need {needed} units of the payload's {ceiling}"
        )),
    }
}

fn watermarked(
    config: &mut StorageConfig,
    (retirements, class_units): (u64, u64),
    puts: u32,
) -> Result<(ValidatedConfig, u64), String> {
    let refused = |error| format!("storage config: {error:?}");
    config.volume.maintenance = None;
    let bare = config.validate().map_err(refused)?;
    let charge = bare.largest_geometry().units(0).max(class_units);
    let retired_units = backlog_units(retirements, charge)?;
    let marks = |low_units| {
        Some(VolumeWatermarks {
            low_units,
            min_free_slots: 1,
            retired_units,
            apart_units: u64::MAX,
            read_units: 0,
            spare_rights: 0,
        })
    };
    config.volume.maintenance = marks(bare.placeable_ceiling());
    let floor = (config.validate().map_err(refused)?)
        .structural_floor(puts)
        .map_err(refused)?;
    config.volume.maintenance = marks(floor);
    Ok((config.validate().map_err(refused)?, retired_units))
}
