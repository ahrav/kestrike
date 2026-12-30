//! The layout reserves checkpoint slots for the entry cap, one delta block per INSERT or REMOVE record in one
//! tenure, and the suffix bounds' margins. The shard's one coverage page holds `INTERVALS` intervals of every key below
//! its cap. A capturing tenure requires each class to fit within one extent's payload.

use std::num::{NonZeroU16, NonZeroU32};

use super::super::cell::ops::SHARDS;
use super::super::cell::owner::{CHUNK_LEN, ENGINE_BUDGET, Shape};
use super::super::cell::shape::Record;
use crate::bind::{DeviceKind, identities, identity_reach};
use crate::failover::records::{Layout, MAX_ROOT_UNIT, MIN_SLOTS, Reach, prefix_floor, slot_units};
use crate::index::{IndexConfig, Ratio, ShardLimits};
use crate::storage::checkpoint::{SuffixBounds, SuffixLimits};
use crate::storage::owner_fixture::TestPlatform;
use crate::storage::store::ITEM_LIMIT;
use crate::storage::{
    AttachShape, EXTENT_PAYLOAD, HostGrant, IO_UNIT, Storage, StorageConfig, ValidatedConfig,
    VolumeWatermarks,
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
    /// `refilling` adds the tenure's `refills` to its fills, a stream's or one round of `reuse` behind `late`,
    /// so the layout and the storage hold them as they hold the pattern's own. `None` where the count passes
    /// `u64`.
    pub(crate) fn refilling(self, refills: u64) -> Option<Self> {
        let fills = self.fills.checked_add(refills)?;
        Some(Self { fills, ..self })
    }
}

/// A tenure's shape beside its workload's PUT width, the concurrency the workload's bytes state. The sizing, the storage and the endpoint take the PUT cap from `width` ([`put_cap`]). The shape's own `concurrency` stays the exercise's, which the arena's pools and the read operations follow.
#[derive(Debug, Clone, Copy)]
pub(crate) struct Wide<'s> {
    pub(crate) shape: &'s Shape,
    pub(crate) width: u32,
    /// Under a cut's record, the fills beyond the pattern's that the journal is sized for.
    pub(crate) cut: Option<u64>,
}

impl Wide<'_> {
    /// The tenure's suffix bounds: the gated owner's, and under a cut the plan's for a delta region of its
    /// size, which admit a PUT's journal room for each of the shape's open writes.
    pub(crate) fn bounds(&self) -> SuffixBounds {
        match self.cut {
            Some(_) => CUT_BOUNDS,
            None => super::owner::BOUNDS,
        }
    }
}

pub(crate) const CUT_BOUNDS: SuffixBounds = {
    let kind = DeviceKind::Ebs;
    let uncertified = AttachShape::suffix_uncertified(kind);
    SuffixBounds {
        limits: SuffixLimits {
            flush_ns: AttachShape::suffix_flush_ns(kind),
            queue_blocks: AttachShape::suffix_queue(kind),
            uncertified,
            rest_ns: AttachShape::suffix_rest_ns(kind),
            ..crate::host::plan::SUFFIX.limits
        },
        step: uncertified,
        margin: uncertified / 2,
    }
};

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

pub(crate) fn grant() -> HostGrant {
    selected().map_or(HostGrant::UNSTATED, HostGrant::planned)
}

pub(crate) fn kinded(shape: Shape) -> Result<Shape, String> {
    let Some(kind) = selected() else {
        return Ok(shape);
    };
    let record = Record::selected(&kind.to_string(), None)?;
    Ok(Shape { record, ..shape })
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
    let delta = log_bound(records.saturating_add(shape.cut.unwrap_or(0)), bounds)?;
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

fn retired_slots(shape: &Shape) -> Result<u64, String> {
    Ok(record_units(shape)?.saturating_mul(2).max(1))
}

fn retirements(shape: &Shape, pattern: Pattern) -> Result<u64, String> {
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

/// A selected kind with a bound PUT count supplies the host plan for [`planned_puts`]. Otherwise, [`planned_puts`] applies the standard test owner's minimum to `width`.
///
/// # Errors
///
/// A host plan below the standard test owner's PUT cap causes an error.
pub(crate) fn puts_in_flight(width: u32) -> Result<u32, String> {
    let planned = match selected() {
        Some(kind) => {
            let word = kind.to_string();
            super::super::cell::binding::puts(&word, None)?.map(|puts| (word, puts))
        }
        None => None,
    };
    let planned = planned.as_ref().map(|(kind, puts)| (kind.as_str(), *puts));
    planned_puts(width, planned)
}

/// When `planned` is `None`, `planned_puts` returns the greater of `width` and the standard test owner's PUT cap. When the planned PUT count meets or exceeds the cap, `planned_puts` clamps `width` between the cap and the planned count.
///
/// # Errors
///
/// The refusal names the kind and both counts when the planned PUTs are below the standard test owner's PUT cap.
pub(crate) fn planned_puts(width: u32, planned: Option<(&str, u32)>) -> Result<u32, String> {
    let least = crate::net::owner_tests::OWNER.put.puts;
    let asked = width.max(least);
    match planned {
        None => Ok(asked),
        Some((kind, puts)) if puts < least => Err(format!(
            "puts: the host's plan admits {puts} PUTs in flight on the kind {kind}, below the {least} that a gated owner's endpoint holds at the least"
        )),
        Some((_, puts)) => Ok(asked.min(puts)),
    }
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
    let mut volume = shape.fixture(payload, layout.units, slots)?;
    let record_units = record_units(shape)?;
    volume.alloc_search_words =
        crate::storage::work_bound((payload / IO_UNIT) as u64, slots, record_units.min(64));
    let values = shape.values();
    volume.read_ops = values.read_ops;
    volume.read_commands = values.read_commands;
    volume.read_ahead = values.read_ahead;
    volume.metadata_commands = values.metadata_commands;
    super::super::cell::binding::joined(&mut volume, values.write_join)?;
    volume.write_cut = values.read_buffer_bytes.unwrap_or(0);
    (volume.best_fit, volume.hold_full) = (values.best_fit, values.hold_full);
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
        lease_limit: 2 * put_cap(shape) as usize + 16,
        object_rights: (shape.concurrency as usize + 1).max(8),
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
    let placement = shape.placement();
    Storage::initialize_indexed(&validated, index, &placement, shape.platform())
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
