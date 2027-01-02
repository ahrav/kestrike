//! The warm bootstrap's install and readiness commit: a named slot's guarded load, decoded on the recovery helpers,
//! becomes the pool's restored slots, extent allocator and index entries, and one pool-gate hold then commits
//! allocation readiness. The attempt writes no device unit and no record, so the volume and its recovery evidence stay
//! as the predecessor left them until the commit.
//!
//! The stages run in order: the read of the named slot and its ancestry's suffix blocks through the metadata cells,
//! decoded on the helpers; where the source carries a handed digest and a coverage page is saturated, the tally of the
//! load's entries on those pages, on the helpers; conversion on the helpers, in pieces of each destination's chunks; then on the owner's
//! tick the collision check, which also groups each destination's publication pairs, and the held bitmap's marks, the
//! allocator's hold, the slot installs, which link the members by the readings of their pairs
//! ([`ByReading`](super::super::tables::ByReading)) or, on a single-place volume, by slot, the order by place, over the
//! whole list on a single-place volume and inside each part of one age on another, the index publication, and the commit. The collision check and the marks run
//! on at most one scoped worker per lane, which takes the destinations dealt to it and its band, the installs split
//! over one scoped worker for each lane that has an entry to install, and a publication tick runs one worker for each
//! destination it takes, at most one per lane; the order inside the parts sorts one share a lane and links on the owner; the hold, the order by place of a whole list and the commit run on the owner. A lane owns a slot range for the installs and a unit band
//! for the marks, and a publication worker owns one destination's pairs.
//!
//! Invariants owned by this module:
//!
//! - READ-ONLY-PREFIX: Under `Labeled::Shared`, the warm bootstrap probes slot A, then slot B. The slot reader confines reads to the records layout's slots or delta region. On a sealed area, a `Saved` or `Limit` warm-load refusal can trigger the cold root reads specified by ROOT-GATE in `metadata`, including reads of slot B candidates, and a confirming read of slot A's first block. These reads exhaust the bootstrap's medium commands, preserving the prefix and the predecessor's recovery evidence on every outcome.
//!   ROOT-GATE judges the two probes: a root pair of another encoding version ends the attempt `ForeignFormat` before any slot read, a whole root of another version beside a slot whose probe failed ends it `SlotUnreadable`, and every other pair goes on to the load. A source whose [`Planned`] envelope is 0 ends there, at `Phase::Rooted`, through [`Volume::refuse_unfit`] with no slot read.
//!   Past the gate the warm load admits a checkpoint unit by its shard,
//!   session, capture and unit index and a delta block by its shard, session and LSN, each under its crc, so a unit
//!   that lies at another layout's position fails as damage: on a volume whose root pair does not show its format, a
//!   named checkpoint with a data unit refuses `Unloadable(StaleWrite)`, and a one-unit checkpoint with no missing
//!   block below a certified end opens empty.
//! - SOURCE-LICENSES: a volume stages a warm bootstrap only from a [`WarmSource`], which names the checkpoint, cut and
//!   ancestry of a shard record, under the tenure's complete coverage fencing; the gate value then licenses the reads, as it licenses every medium command. The source's copy
//!   of that coverage equals the live coverage until `LoadComplete` under a caller precondition: the coverage of the
//!   [`Fencing`](super::super::page_coverage::Fencing) returned beside the capability stays unchanged until then, so it
//!   reaches the owner with no `hold`, `cover_begin` or `cover_page`, and once installed the owner refuses every
//!   coverage hold while the readiness reads `Detached` or `Loading`. A record naming suffixes and no checkpoint mints no source: restart and takeover refuse it `SuffixOnly` at step 1, before any device command.
//!   The write gives the tenure its session.
//! - ONE-CONTRACT: a checkpoint carries no clock contract; its portable expiry pairs convert under the shard's
//!   configured [`ClockContract`], which the writer and the recovering host share and whose scale the attach checks the
//!   clock against, so the conversion's contract comparison holds by construction and `Recovery` applies the local
//!   rate and uncertainty bounds. Deployment must configure the writer and recovering host with the same
//!   [`ClockContract`]. A RESET root carries its writer's clock contract, and the warm attach compares the clock
//!   with the scale in the recovering host's [`ClockContract`].
//! - BOUNDED (read): a destination job is staged only under the decode's guard bytes, and the reader's decode and
//!   replay estimate and [`warm_bytes`] are charged to the volume's budget, which equals the plan's warm envelope
//!   (empty for a cold attach), whose charges the one attempt a volume runs holds for the volume's life; attach
//!   refuses recovery limits that hold less than one window or one guard.
//! - HOST-LOSS-KEEPS-VOLUME: every end of the attempt withholds, closes or stops the readiness with the media
//!   unchanged, and keeps the shard record; the volume stays retained for the next attach.
//! - ALLOCATION-READY: every stage that writes the pool's tables reads the readiness word under the pool gate and
//!   writes only while it reads `Loading` ([`admits`]), in the same hold; an install's workers run and are joined
//!   inside that hold. A withdrawal moves the word to `Withheld` by compare-and-swap before it passes the gate, so a
//!   hold that read `Loading` completes before the withdrawal returns, and every later hold refuses.
//!   Publication writes only the index's shard tables, under their own gates; each publisher reads the word before
//!   each run and stops at any state but `Loading`, and every pair it publishes names a slot whose marker refuses
//!   grants below `Live`.
//! - HOLD-BEFORE-INSTALL: one hold rebuilds the allocator on a pristine pool, before any slot is installed. The extents
//!   of the restored and of the omitted entries are held, and every other unit is free. [`Volume::return_left`]
//!   returns the units that omitted entries alone name.
//! - RETAINED-OR-REFUSED: each admitted entry is retained, omitted as expired or live-only, or refused. An entry is
//!   omitted only on evidence that it left the retained set or never joined it: a portable pair that every later
//!   load judges expired too ([`Recovery::retained`]; a pair that this load's reading or sample alone judges expired
//!   restores as a member that reads expired, whose units stay held like any member's), the absent pair
//!   [`PortableExpiry::ABSENT`] of a binding published live-only, whose deadline no load can honor, a
//!   `(key, version)` the tenure's fenced coverage covers, or a record of version 0 whose key the coverage
//!   touches, since FILL admission admits version 0 only while no interval of its key is held and an INVALIDATE of
//!   any interval removes an object of version 0 of its key. The coverage's saturated pages omit no entry where the
//!   load adds up to the digest the tenure before handed over (SAME-SET in `storage::cache::handed`).
//!   The omission applies alike to a checkpoint entry and to a
//!   certified suffix's insert. The conversion identifies the absent pair from the stored pair alone.
//!   It does so before any clock verdict on the entry, so every load omits the entry at any reading.
//!   Every later loader omits each entry whose stored pair is [`PortableExpiry::ABSENT`], whatever lifetime it
//!   could assign: a checkpoint stays readable after a later fill reuses the units it names.
//!   Incarnation 0 in a kept checkpoint entry indicates corrupt saved data.
//!   [`convert`] omits a member of a shared tail page for which [`ReadPlaces::of`] gives no place below the job's
//!   `tail_bound`, and counts it in `uncounted`.
//!   Every other admitted entry restores, or the attempt refuses before any table write:
//!   a sequence entry, a record length or session the tenure does not admit, a malformed pair other than the absent
//!   one, a pair the clock withholds, or an entry the slot decode or the suffix withheld, whatever its expiry or
//!   coverage, since the load keeps neither, refuses `Unrestorable`, an extent, tail or slot past the
//!   storage's geometry, or a chunk or a place in its run that 32 bits cannot name, refuses `Bounds`, a restored set
//!   that routes more keys to an index shard than its visible limit
//!   refuses `Limits` at the marks, and a failed data unit that leaves no whole entry of the slot refuses `StaleWrite`,
//!   whatever the suffix holds, so no empty or suffix-only cache
//!   replaces the retained set. A refused attempt keeps the volume and its recovery evidence for a later load. A
//!   publication that still finds a shard's chains full past their depth bound ends the attempt `MetadataFailed` after
//!   the installs, under ENDED-HOLDS.
//! - EXACT-HELD: the mark workers each own one band of the held bitmap's words, and two restored extents that share a
//!   unit refuse the attempt `Overlap` before any table write, whether one worker or a band edge finds the shared
//!   unit; at the commit the slot ledger's resident count is the installed count less any slot an invalidation retired.
//! - DISJOINT-LANES: an install worker writes only the slots of its lane (the `tables` module's lanes), and the
//!   holder folds every lane's shared effect once before it releases the gate; a share that panics leaves the gate
//!   poisoned and the attempt `MetadataFailed`, so half-written tables admit no holder.
//! - READ-READY: each slot installs with the recovered-origin marker, so a grant on it refuses until the word reads
//!   `Live`, and publication into the index, under each shard's gate, follows every install: the stage moves to the
//!   publication only after the install tick whose lanes left no entry.
//! - COMMIT-AFTER-RECONSTRUCTION: `LoadComplete` is applied once, while the pool gate is held, after every restored
//!   slot, its extent and its index entry are in place; fills reserve only at `Live`, after `begin_replay`.
//! - ENDED-HOLDS: an attempt that ends before its commit retires nothing: each installed slot keeps its counted anchor
//!   and its extent stays held, so no extent with a counted reference is freed, and the attempt never reaches `Live`.
//!   The storage of an ended attempt keeps those slots until it drops: the hold stage records the attempt's hold in
//!   the storage before the first install and the commit clears it, so the close service leaves the pairs an ended
//!   attempt published mapped, the storage's finalization reports the slots blocked and its
//!   mappings stay until the storage drops with the process, and the next attach builds new tables over the same media.
//! - UNIQUE-ROUTE: the slot decode routes each entry to a destination by its fingerprint alone, so equal
//!   fingerprints reach one destination, and the marks refuse two restored keys of one destination that share one,
//!   over every piece of that destination, so the attempt ends `Collided` before any table write. The check groups
//!   the destination's pairs by index shard and bucket run ([`RUN_BITS`]), which is also the order the destination's
//!   publication writes them in; equal fingerprints route to one bucket, so it compares within a group.
//! - BOUNDED: the stage refuses a load whose [`warm_bytes`] the engine budget cannot hold; the conversion holds the
//!   load's own entries and hands the consumed chunks to helper jobs that free them after the commit or a refused
//!   conversion; each install
//!   tick takes at most [`INSTALL_RUN`] entries per lane and each publication tick as many pairs per destination; the
//!   marks walk the bitmap once, and the allocator's hold resets the allocator's tables and walks its runs twice, to
//!   check and count them and to build the free index. A withdrawal waits for the hold in progress: at most that
//!   reset and those walks, one install tick, or the commit's ledger read and readiness event. The decode keeps at most
//!   [`SPARES`](super::super::recovery::checkpoint::SPARES) emptied read buffers for the owner's copies, counted in
//!   its estimate.
//!   On a single-place volume, each tick of the order by place pauses before a region visit once it moved
//!   [`ORDER_RUN`] members; the tick reads the lists by place directly. On another, the tick of the last
//!   install takes the first step in a hold behind its own. A step takes the parts that hold [`ORDER_RUN`] members in
//!   the mean, and holds four bytes for each and, for each lane, the places of eight parts, 16 bytes a member: less
//!   than the 24 bytes an entry of the marks' band vectors, freed by then. A step reads no stop. The next tick does,
//!   as behind an install.

use std::sync::Arc;

use crate::failover::records::{Ancestry, Handed, Layout, NamedCheckpoint, ShardRecord};
use crate::index::{KeyHasher, ValidatedIndex};
use crate::net::linear_probe::{probe, table_len};
use crate::net::ownership::Shard;

use super::super::IO_UNIT;
use super::super::allocation::AllocationId;
use super::super::budget::WorkBudget;
use super::super::cache::coverage::Coverage;
use super::super::cache::handed::Saturated;
use super::super::capture::PoisonOnUnwind;
use super::super::checkpoint::{READ_DEPTH, READ_LEN, ReaderRefusal, SlotReader, Taken, WINDOWS};
use super::super::device::{DeviceRange, Disk, PoolKind, ReadDone};
use super::super::extent::{ExtentLocator, HeldPhase, LOCATOR_LEN_LIMIT};
use super::super::gate::GateError;
use super::super::layout::record_len;
#[cfg(test)]
use super::super::ledger::EngineBudget;
use super::super::os::Platform;
use super::super::owner::{Pool, Rekey};
#[cfg(test)]
use super::super::owner_fixture::UNPLACED;
use super::super::portable::recovery::{Recovery, Withheld, absent};
use super::super::portable::{ClockContract, ClockReason, Reading};
use super::super::prefetch::hint_read;
use super::super::publish::{Pair, PublishError, publish_restored};
use super::super::readiness::{Event, State};
use super::super::record::{ValidRecordConfig, admits as reads};
use super::super::recovery::checkpoint::{
    Chunk, Damage, Loaded, ReadEnd, SlotLoad, mark as mark_units,
};
use super::super::recovery::delta_replay::{SuffixReport, lsns};
use super::super::recovery::{LoadCause, LoadLimits, LoadRefusal, Session};
use super::super::reserve::{RestoreRefusal, Restored};
use super::super::tables::{
    ByReading, Folded, Lane, Links, Ordered, PARTS, PoolAccess, Walk, lane_len, release_extent,
};
use super::super::tail_page::{ReadPlaces, TailPlaces, TailUnits, adopt_tail_unit, tail_len};
use super::super::{CacheVersion, MetadataOutcome};
use super::attach::Volume;
use super::helpers::{Charge, Job, Output, Panicked};
use super::loaded_ends::LoadedEnds;
use super::metadata::{Command, Phase, Target};
use super::report::RecoveryPhase;

/// What a tenure's acknowledged shard record names for its warm bootstrap. Its expiry pairs convert under the shard's
/// configured clock contract. A RESET root carries its writer's clock contract. For a checkpoint, attach
/// checks the clock against the local configuration alone (ONE-CONTRACT). The source names the checkpoint, its cut and the ancestry's
/// suffixes, the records layout of the volume, the reader session, which admits the predecessor sessions of the
/// tenure's generation below its own, and a copy of the tenure's fenced coverage, which every restored entry is checked
/// against and which equals the live coverage until `LoadComplete` (SOURCE-LICENSES), with the digest that the tenure
/// before handed over, which the session holds.
/// A restart or takeover mints one from the record it completes on, under the session its own acknowledged write
/// activated, so the value licenses the bootstrap (SOURCE-LICENSES).
#[derive(Debug, Clone)]
pub struct WarmSource {
    shard: Shard,
    named: NamedCheckpoint,
    cut: u64,
    ancestry: Ancestry,
    layout: Layout,
    reader: u64,
    coverage: Arc<Coverage>,
    handed: Option<Handed>,
    /// `captures_until` is `Some` when the tenure runs capture passes and holds the deadline passed to `SlotReader::reading_units`.
    captures_until: Option<u64>,
}

impl WarmSource {
    /// The source `record` names under `layout` for the tenure of `session`, with a copy of `coverage`, or `None` for a
    /// record naming no checkpoint, whose tenure starts cold; a step-1 record of that kind holds no suffix, since
    /// restart and takeover refuse a suffix-only record at step 1, and a record that a later read returns is not
    /// judged for it again. Only a restart's or takeover's step 9 builds one in production.
    pub(crate) fn new(
        record: &ShardRecord,
        layout: Layout,
        session: &Session,
        coverage: &Arc<Coverage>,
    ) -> Option<Self> {
        Some(Self {
            shard: record.shard,
            named: record.checkpoint?,
            cut: record.cut,
            ancestry: record.ancestry,
            layout,
            reader: session.get(),
            coverage: Arc::clone(coverage),
            handed: session.handed(),
            captures_until: None,
        })
    }

    pub(crate) fn capturing(&mut self, until: Option<u64>) {
        self.captures_until = until;
    }

    /// The records layout the source reads.
    pub fn layout(&self) -> &Layout {
        &self.layout
    }

    /// The checkpoint the source names, the one a warm load from it reads.
    pub(crate) fn named(&self) -> NamedCheckpoint {
        self.named
    }

    #[cfg(test)]
    pub(crate) fn shares(&self, coverage: &Arc<Coverage>) -> bool {
        Arc::ptr_eq(&self.coverage, coverage)
    }

    pub(super) fn sourced(&self) -> Sourced<'_> {
        Sourced {
            layout: &self.layout,
            named: self.named,
            cut: self.cut,
            ancestry: self.ancestry.as_slice(),
        }
    }

    pub(super) fn uncovered(mut self) -> Self {
        self.coverage = Arc::new(self.coverage.emptied());
        self
    }
}

/// `Sourced` supplies the warm-source inputs for read planning.
#[derive(Debug, Clone, Copy)]
pub(crate) struct Sourced<'v> {
    pub(crate) layout: &'v Layout,
    pub(crate) named: NamedCheckpoint,
    pub(crate) cut: u64,
    pub(crate) ancestry: &'v [crate::failover::records::Suffix],
}

/// The inputs of a warm read, which attach computes once from the storage and the driver: the limits the decode checks
/// the slot's entries against, the read window, the destination count, and the envelope. The envelope is the reader's
/// decode and replay estimate plus the [`warm_bytes`] for `min(entries, slot_count)` entries with, per
/// destination, one chunk for each read window the slot can touch, `ceil(slot bytes / window) + 1` for a slot that
/// starts inside a window, and one for the suffix's live entries, and one stitched chunk for each boundary between
/// those windows, which one entry's rows can cross; the attempt charges its actual estimates to a volume budget of
/// the envelope's size.
/// [`warm_bytes`] counts the sum of [`Chunk::len`] over the load's destinations after the replay, and a load that
/// reaches that count holds at most one entry per slot, each with a slot index below `slot_count`: the load guard's
/// `Slot` rule in `recovery::load_guard` refuses a slot named twice or at or above the count, [`convert`] refuses an
/// entry with `Bounds` if its slot index is at least `slot_count`, and installation returns `NotFree` if the slot is
/// occupied.
#[derive(Debug, Clone, Copy)]
pub(super) struct Planned {
    limits: LoadLimits,
    read_len: u64,
    windows: usize,
    destinations: usize,
    pub(super) envelope: usize,
    shared: usize,
}

impl Planned {
    /// `of` plans `source` over maintenance buffers of `buffer_len` bytes and a driver transfer of `max_transfer`
    /// bytes at the recovery helpers' lane count. It returns `None` when a term of the envelope overflows.
    pub(super) fn of(
        composed: &super::composed::Composed<'_>,
        (buffer_len, max_transfer): (u32, u32),
        source: Sourced<'_>,
    ) -> Option<Self> {
        let payload_units = composed.geometry.payload_units();
        let limits = composed.load_limits(source.layout.entries);
        let read_len = read_len(buffer_len, max_transfer);
        let held = composed.recovery.decodes(read_len as usize).min(WINDOWS);
        let destinations = composed.index.map_or(1, |index| index.enabled().len());
        let manifest = (source.named, source.cut, source.ancestry);
        let reader = SlotReader::estimate(
            source.layout,
            manifest,
            (&limits, destinations),
            (read_len, held),
        )
        .ok()?;
        let touched =
            (u64::from(source.named.units) * IO_UNIT as u64).div_ceil(read_len) as usize + 1;
        let units = (source.named.units, source.layout.slot_units);
        let windows =
            touched + super::super::recovery::checkpoint::split_reads(units.0, units.1, touched);
        let lanes = composed.recovery.helpers.max(1) as usize;
        let groups = composed.index.map_or(1, |index| groups_of(index).1);
        let load = (
            limits.n_max.min(limits.slot_count),
            (windows + 1)
                .checked_mul(destinations)?
                .checked_add(windows - 1)?,
            destinations,
        );
        let shared = composed
            .index
            .map_or(0, |index| index.inventory().geometry_bytes);
        let sizes = (lanes, groups, shared);
        let warm = warm_estimate(load, payload_units, sizes, composed.tail_slots)?;
        let window = Charge::decode(read_len as usize);
        let charged = held.checked_mul(window.input.checked_add(window.output)?)?;
        let counted = super::super::recovery::checkpoint::SlotDecode::window_bytes(
            source.named.units,
            &limits,
            destinations,
            (held, read_len as usize),
        )?;
        Some(Self {
            limits,
            read_len,
            windows: held,
            destinations,
            envelope: reader.checked_add(warm)?,
            shared: charged.min(counted),
        })
    }

    #[cfg(test)]
    pub(super) fn on<P: Platform>(
        storage: &super::super::owner::Storage<P>,
        lens: (u32, u32),
        source: &WarmSource,
    ) -> Option<Self> {
        Self::of(
            &super::composed::Composed::of(storage),
            lens,
            source.sourced(),
        )
    }

    pub(super) fn unfit(self) -> Self {
        Self {
            envelope: 0,
            ..self
        }
    }

    /// The read window's helper charge and one destination guard's bytes, which the recovery limits must hold.
    pub(super) fn charges(&self) -> (Charge, usize) {
        let guard =
            super::super::recovery::checkpoint::guard_bytes(&self.limits, self.destinations);
        (Charge::decode(self.read_len as usize), guard)
    }

    /// The bytes one slot or suffix read spans, the largest charge the warm read makes to the recovery I/O share.
    pub(super) fn read_len(&self) -> u64 {
        self.read_len
    }

    /// A warm read needs one live job per held window, up to [`WINDOWS`], and one job per destination.
    pub(super) fn jobs(&self) -> usize {
        WINDOWS + self.destinations
    }

    /// The held windows' bytes that the envelope and the recovery limits' window charges both count.
    pub(super) fn shared(&self) -> usize {
        self.shared
    }
}

/// The bytes one slot read spans on a volume whose maintenance buffers hold `buffer_len` bytes and whose device
/// carries `max_transfer` per command: the largest power of two of whole units at most [`READ_LEN`] that both admit.
pub(super) fn read_len(buffer_len: u32, max_transfer: u32) -> u64 {
    let room = u64::from(buffer_len.min(max_transfer)).clamp(IO_UNIT as u64, READ_LEN);
    1 << room.ilog2()
}

/// How a warm bootstrap's read of slot units or suffix blocks ended: with its bytes, or without them by the
/// `ReadEnd` that its terminal or its final submit refusal gave. `Unreadable` carries the end where it is the status
/// Unrecovered Read Error.
pub(super) enum SlotEnd<'a> {
    Read(ReadDone<'a>),
    Failed(ReadEnd),
    Unreadable(ReadEnd),
}

/// [`convert`] calls `payload_of` only when `units <= job.max_units`.
#[inline]
pub(super) fn fits_largest(units: u32, max_units: u64) -> bool {
    u64::from(units) <= max_units
}

pub(super) fn clock_verdict(
    contract: &ClockContract,
    (sample, reading): &(Option<u64>, Reading),
) -> Result<(), Withheld> {
    Recovery::new(&contract.encode(), contract, reading, *sample).verdict()
}

/// # Errors
///
/// `destinations` returns `MetadataFailed` when the storage has no index and `Unloadable(Limits)` when the index
/// has zero enabled shards.
pub(super) fn destinations(index: Option<&ValidatedIndex>) -> Result<(), MetadataOutcome> {
    match index.map(|index| index.enabled().len()) {
        None => Err(MetadataOutcome::MetadataFailed),
        Some(0) => Err(MetadataOutcome::Unloadable(LoadRefusal::Limits)),
        Some(_) => Ok(()),
    }
}

/// The warm bootstrap's read: the reader over the named slot and the suffix blocks, and the source, whose coverage
/// the stage takes.
pub(super) struct Read<'a> {
    reader: SlotReader,
    window: Charge,
    source: WarmSource,
    /// Completed reads retain their buffers until the decode takes them.
    pub(super) landed: Vec<(DeviceRange, SlotEnd<'a>)>,
}

/// The certified ends a warm load raises for the predecessor suffixes of `ancestry` from `cut`, as
/// `(session, certified)`: the blocks below each end were read whole and replayed, so the end is the lowest of the
/// suffix's first hole, its first unread LSN and its recorded end; a suffix certified to that end already is left out.
pub(super) fn certified(
    ancestry: &Ancestry,
    cut: u64,
    layout: &Layout,
    report: &SuffixReport,
) -> Vec<(u64, u64)> {
    (ancestry.as_slice().iter())
        .filter_map(|suffix| {
            let range = lsns(suffix, cut, layout);
            let hole = (report.damage.iter().chain(&report.tails))
                .map(|hole| hole.lsn)
                .chain(report.unread.iter().copied())
                .filter(|lsn| range.contains(lsn))
                .min();
            let end = hole.unwrap_or(range.end);
            (end > suffix.certified).then_some((suffix.session, end))
        })
        .collect()
}

/// The entries a lane installs, and the pairs a destination publishes, in one tick at most.
#[cfg(not(test))]
pub(super) const INSTALL_RUN: usize = 1 << 20;
#[cfg(test)]
pub(super) const INSTALL_RUN: usize = match option_env!("KESTRIKE_MEASURE_INSTALL_RUN") {
    // The cell recipe's measure executable is built with `shipped`; a constant `match` compares bytes, not a `str`.
    None => 16,
    Some(value) => match value.as_bytes() {
        b"shipped" => 1 << 20,
        _ => panic!("KESTRIKE_MEASURE_INSTALL_RUN takes one value, shipped"),
    },
};

/// A tick of the order by place pauses before a region visit once it moved this many members.
pub(super) const ORDER_RUN: usize = match INSTALL_RUN {
    16 => 32,
    _ => 1 << 18,
};

/// Whether a warm stage may write the pool's tables after reading `state` under the pool gate: only while the load
/// runs.
pub(super) fn admits(state: State) -> bool {
    state == State::Loading
}

/// How a conversion splits its output: the slot length of a lane, the unit-bitmap words of a band, the lane count,
/// the payload's units and the slot count.
#[derive(Debug, Clone, Copy)]
struct Split {
    lane: usize,
    band: usize,
    lanes: usize,
    payload_units: u64,
    slots: usize,
}

/// One piece of a destination's conversion: its chunks, the split of its output, and what a restored entry is checked
/// against.
#[derive(Debug)]
pub(super) struct Convert {
    destination: usize,
    chunks: Vec<Chunk>,
    split: Split,
    coverage: Arc<Coverage>,
    /// Whether the load adds up to the digest that the tenure before handed over.
    handed: bool,
    /// The shard's configured clock contract, encoded, standing in for the checkpoint writer's, which no record
    /// carries, and the storage's own, and the recovery sample.
    contracts: ([u8; 24], ClockContract),
    sample: (Option<u64>, Reading),
    record: ValidRecordConfig,
    max_units: u64,
    tail_bound: u64,
    places: Option<Arc<ReadPlaces>>,
    /// The tenure's session, which must admit every restored record.
    writer: u64,
}

/// One restored entry as its install and the collision check read it: its slot, its local deadline in deadline
/// seconds, its extent ending at the record's length, its key's routing fingerprint, which the collision check groups
/// the destination's pairs by, and its place among the piece's chunks, the chunk and the place in that chunk's run,
/// whose entry holds its other facts.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(super) struct Placed {
    slot: u32,
    expires_at_s: u32,
    locator: ExtentLocator,
    chunk: u32,
    at: u32,
    print: u64,
}

impl Placed {
    /// The entry this place names among `chunks`, its piece's.
    fn entry<'c>(&self, chunks: &'c [Chunk]) -> &'c Loaded {
        chunks[self.chunk as usize].at(self.at as usize)
    }

    /// The binding of `entry`, the entry this place names.
    fn restored(&self, entry: &Loaded) -> Restored {
        Restored {
            id: AllocationId::of_record_tag(entry.identity.allocation),
            session: entry.identity.session,
            version: entry.identity.version,
            key: entry.identity.key,
            fingerprint: entry.print,
            expiry: entry.expiry(),
            expires_at_s: self.expires_at_s,
            locator: self.locator,
            tail: entry.tail(),
            visited: entry.visited(),
        }
    }
}

/// A conversion piece's result: the destination it belongs to, its restored entries, its restored extents packed by
/// band, the entries it omitted, the units and payload bytes the restored extents hold, the refusal of the whole
/// attempt, if any, and the consumed chunks, which the installs, the collision check and the publication read and a
/// helper frees.
#[derive(Debug)]
pub(super) struct Converted {
    destination: usize,
    /// The restored entries that ascend by slot in the load's order: each entry whose slot is at or above the one
    /// before it here. A lane's entries are one range of them.
    placed: Vec<Placed>,
    /// The restored entries whose slot is below the ascending run's last when they arrive, a suffix's in a captured
    /// load: by lane, and within a lane in the load's order. A lane's entries are one range of them.
    late: Vec<Placed>,
    extents: Vec<Vec<u64>>,
    /// `left` holds the extents of each entry counted in `omitted` or `expired`.
    left: Vec<u64>,
    omitted: u64,
    /// Entries outside the fence's coverage whose deadline is `Err(Withheld::Expired)`.
    expired: u64,
    units: usize,
    payload: usize,
    refusal: Option<MetadataOutcome>,
    cause: Option<LoadCause>,
    /// For a `LoadCause::Clock` refusal, `reason` records any `ClockReason` that `ClockReason::of` derives from the
    /// deadline error and the clock reading.
    reason: Option<ClockReason>,
    uncounted: u32,
    chunks: Vec<Chunk>,
}

impl Converted {
    /// If `cause` is `Some(c)` and `c.droppable()` is true, `refuse` stores the refusal and cause only in an empty refusal slot and returns `false`. Otherwise, `refuse` stores both unconditionally and returns `true`.
    fn refuse(&mut self, refusal: LoadRefusal, cause: Option<LoadCause>) -> bool {
        let holds = !cause.is_some_and(LoadCause::droppable);
        if holds || self.refusal.is_none() {
            self.refusal = Some(MetadataOutcome::Unloadable(refusal));
            self.cause = cause;
        }
        holds
    }

    fn held(&self) -> bool {
        self.refusal.is_some() && !self.cause.is_some_and(LoadCause::droppable)
    }
}

fn bands(lanes: usize, tail_bound: u64) -> usize {
    if tail_bound == 0 { lanes } else { 2 * lanes }
}

#[cfg(test)]
thread_local! {
    /// Conversions this thread dispatches panic, for the containment tests.
    pub(super) static PANIC: std::cell::Cell<bool> = const { std::cell::Cell::new(false) };
    /// Each `spread` this thread calls returns `None` for its first share, the result of a worker the OS refused to
    /// start, for the containment tests and the cases of a bring-up held on that ending.
    pub(crate) static SPAWN_REFUSED: std::cell::Cell<bool> = const { std::cell::Cell::new(false) };
    /// Each `spread` this thread calls runs every share on this thread, for the cases of many tenures over a small table, whose
    /// loads would start a thread for each destination of each tick.
    pub(crate) static ONE_THREAD: std::cell::Cell<bool> = const { std::cell::Cell::new(false) };
    /// Each `Volume::mark` this thread calls folds its shares as collided, the result of two restored keys of one
    /// destination that share a fingerprint, for the cases of a bring-up held on that ending.
    pub(crate) static COLLIDED: std::cell::Cell<bool> = const { std::cell::Cell::new(false) };
    /// A planted defect for a negative control: each `spread` this thread calls drops a share's caught panic payload
    /// bare, outside any unwind boundary.
    pub(super) static BARE_PAYLOAD: std::cell::Cell<bool> = const { std::cell::Cell::new(false) };
    /// A planted defect for a negative control: the hold rebuilds the allocator over the pristine pool and skips
    /// restoring the restored extents, so the fills that open at `Live` may place over restored units.
    pub(crate) static HOLD_SKIPS_RESTORE: std::cell::Cell<bool> = const { std::cell::Cell::new(false) };
    /// A planted defect for a negative control: a conversion this thread runs refuses an entry whose pair is
    /// [`PortableExpiry::ABSENT`] as it refuses every other malformed pair.
    pub(crate) static REFUSE_ABSENT: std::cell::Cell<bool> = const { std::cell::Cell::new(false) };
    /// A planted defect for a negative control: a conversion this thread runs restores an entry whose pair is
    /// [`PortableExpiry::ABSENT`] as a member that never expires, though its units may hold a later fill's record.
    pub(crate) static RETAIN_ABSENT: std::cell::Cell<bool> = const { std::cell::Cell::new(false) };
    pub(crate) static KEPT_PAIRS_ALONE: std::cell::Cell<bool> = const { std::cell::Cell::new(false) };
    /// A planted defect for a negative control: a tally this thread ends takes the handed digest as met, whatever the
    /// load adds up to.
    pub(crate) static HANDED_UNCOMPARED: std::cell::Cell<bool> = const { std::cell::Cell::new(false) };
    /// This thread's negative control makes `Unrestorable` for a withheld entry take precedence over
    /// `OtherEncoding` in `stage_warm`.
    pub(crate) static WITHHELD_AHEAD_OF_ENCODING: std::cell::Cell<bool> = const { std::cell::Cell::new(false) };
    /// A whole withdrawal runs just before a stage's pool-gate try-lock.
    pub(super) static WITHDRAW_BEFORE_GATE: std::cell::Cell<bool> = const { std::cell::Cell::new(false) };
    /// A withdrawal's compare-and-swap lands inside the commit's hold, after its admission read.
    pub(super) static WITHDRAW_AT_COMMIT: std::cell::Cell<bool> = const { std::cell::Cell::new(false) };
}

pub(super) fn convert<const BEHIND: bool>(job: Convert) -> Converted {
    let ((root, local), (before, reading)) = (job.contracts, job.sample);
    let recovery = Recovery::new(&root, &local, &reading, before);
    let split = job.split;
    let entries = job.chunks.iter().map(Chunk::len).sum();
    let mut out = Converted {
        destination: job.destination,
        placed: Vec::with_capacity(if BEHIND { 0 } else { entries }),
        late: Vec::new(),
        extents: vec![Vec::new(); bands(split.lanes, job.tail_bound)],
        left: Vec::new(),
        omitted: 0,
        expired: 0,
        units: 0,
        payload: 0,
        refusal: None,
        cause: None,
        reason: None,
        uncounted: 0,
        chunks: Vec::with_capacity(job.chunks.len()),
    };
    let mut chunks = job.chunks.into_iter();
    while let Some(chunk) = chunks.next() {
        let index = out.chunks.len();
        for (at, entry, extents) in chunk.placed() {
            let named = entry.identity;
            let geometry = |bits: &u64| {
                let locator = ExtentLocator::from_bits(*bits);
                locator.len_units() > 0
                    && locator.start_unit() + u64::from(locator.len_units()) <= split.payload_units
            };
            let member = tail_len(entry.tail()).is_some();
            if !extents.iter().all(geometry)
                || (usize::from(entry.tail()) >= IO_UNIT && !member)
                || slot_of(entry) >= split.slots
                || at.max(index) > u32::MAX as usize
            {
                out.refuse(LoadRefusal::Bounds, None);
                break;
            }
            // The stored absent pair identifies a live-only binding at every clock reading, so every load omits its
            // entry.
            let pair = (entry.deadline_ns, entry.lifetime_ms);
            if live_only(pair) {
                out.omitted += 1;
                out.left.extend_from_slice(extents);
                continue;
            }
            let deadline = recovery.retained(pair);
            #[cfg(test)]
            let deadline = match RETAIN_ABSENT.with(std::cell::Cell::get) && absent(pair) {
                true => Ok(u32::MAX - 1),
                false => deadline,
            };
            // A fence exclusion takes precedence over deadline expiry in the omission count.
            let version = CacheVersion(named.version);
            if job.coverage.omits(&named.key, version, job.handed) {
                out.omitted += 1;
                out.left.extend_from_slice(extents);
                continue;
            }
            if deadline == Err(Withheld::Expired) {
                out.expired += 1;
                out.left.extend_from_slice(extents);
                continue;
            }
            let (1, Some(&bits), Ok(expires_at_s)) = (extents.len(), extents.first(), deadline)
            else {
                let cause = match deadline {
                    Err(Withheld::Malformed) => LoadCause::Saved,
                    Err(_) => LoadCause::Clock,
                    Ok(_) => LoadCause::Limit,
                };
                if let (LoadCause::Clock, Err(withheld)) = (cause, deadline) {
                    out.reason = ClockReason::of(withheld, &reading);
                }
                if out.refuse(LoadRefusal::Unrestorable, Some(cause)) || !BEHIND {
                    break;
                }
                continue;
            };
            if AllocationId::of_record_tag(named.allocation).incarnation() == 0 {
                if out.refuse(LoadRefusal::Unrestorable, Some(LoadCause::Saved)) || !BEHIND {
                    break;
                }
                continue;
            }
            let locator = ExtentLocator::from_bits(bits);
            let (start, units) = (locator.start_unit(), locator.len_units());
            let len = record_len(units, entry.tail());
            let payload = fits_largest(units, job.max_units)
                .then(|| match member {
                    true => job.record.compact_payload_of(len),
                    false => job.record.payload_of(len),
                })
                .flatten();
            let admitted = reads(&named, &named, job.writer);
            let (Some(payload), true) = (payload, admitted) else {
                let cause = match admitted {
                    false => LoadCause::Saved,
                    true => LoadCause::Limit,
                };
                if out.refuse(LoadRefusal::Unrestorable, Some(cause)) || !BEHIND {
                    break;
                }
                continue;
            };
            let places = job.places.as_ref().filter(|_| member);
            let place = places.and_then(|places| places.of(&named));
            let place = place.filter(|place| place.unit() < job.tail_bound);
            if member && place.is_none() {
                out.omitted += 1;
                out.uncounted = out.uncounted.saturating_add(1);
                out.left.extend_from_slice(extents);
                continue;
            }
            if BEHIND {
                continue;
            }
            let band = ((start / 64) as usize / split.band).min(split.lanes - 1);
            out.extents[band].push(bits);
            if let (Some(place), Some(places)) = (place, places) {
                places.installs(named.allocation, place);
                let band = ((place.unit() / 64) as usize / split.band).min(split.lanes - 1);
                out.extents[split.lanes + band].push(place.locator().bits());
            }
            let payload = (payload as usize).min(units as usize * IO_UNIT);
            (out.units, out.payload) = (out.units + units as usize, out.payload + payload);
            let placed = Placed {
                // A record tag names its slot in 32 bits.
                slot: slot_of(entry) as u32,
                expires_at_s,
                locator: locator.ending_at(len),
                // The bounds rule above admitted a chunk and a place that 32 bits name.
                chunk: index as u32,
                at: at as u32,
                print: entry.print,
            };
            // A capture walks the slots in order, so a load's entries ascend by slot but for the ones its suffix
            // replayed. The entries still to come number at most the room the ascending run has left, so the late
            // entries take one reservation of that size.
            match out.placed.last() {
                Some(last) if placed.slot < last.slot => {
                    if out.late.capacity() == 0 {
                        out.late.reserve_exact(entries - out.placed.len());
                    }
                    out.late.push(placed);
                }
                _ => out.placed.push(placed),
            }
        }
        out.chunks.push(chunk);
        if out.refusal.is_some() {
            if out.held() {
                return out;
            }
            if !BEHIND {
                let consumed = std::mem::take(&mut out.chunks);
                drop(out);
                let chunks = consumed.into_iter().chain(chunks).collect();
                return convert::<true>(Convert { chunks, ..job });
            }
        }
    }
    by_lane(&mut out.late, &mut out.placed, split);
    out
}

fn by_lane(late: &mut [Placed], room: &mut Vec<Placed>, split: Split) {
    let lane = |placed: &Placed| placed.slot as usize / split.lane;
    let mut next = vec![0; split.lanes];
    for placed in &*late {
        next[lane(placed)] += 1;
    }
    let mut start = 0;
    for next in &mut next {
        start += std::mem::replace(next, start);
    }
    let kept = room.len();
    room.extend_from_slice(late);
    for placed in &room[kept..] {
        let next = &mut next[lane(placed)];
        late[*next] = *placed;
        *next += 1;
    }
    room.truncate(kept);
}

/// Whether `pair` is [`PortableExpiry::ABSENT`], the pair of a binding published with no portable deadline, which
/// stays live-only: no load can honor its deadline, so every load omits its entry.
fn live_only(pair: (u64, u32)) -> bool {
    #[cfg(test)]
    if REFUSE_ABSENT.with(std::cell::Cell::get) || RETAIN_ABSENT.with(std::cell::Cell::get) {
        return false;
    }
    absent(pair)
}

/// A destination's publication pairs, each restored entry's `(fingerprint, allocation)`, in publication order.
pub(super) type Pairs = Vec<Pair>;

/// `skip` counts restored entries across all matching pieces in `converted` order.
fn places<'c>(
    converted: &'c [Converted],
    destination: usize,
    (mut skip, mut run): (usize, usize),
    mut each: impl FnMut(&'c Placed, &'c [Chunk]),
) {
    let pieces = (converted.iter()).filter(|piece| piece.destination == destination);
    for piece in pieces {
        for places in [&piece.placed[..], &piece.late[..]] {
            let passed = skip.min(places.len());
            let taken = run.min(places.len() - passed);
            (skip, run) = (skip - passed, run - taken);
            for placed in &places[passed..passed + taken] {
                each(placed, &piece.chunks);
            }
        }
    }
}

/// `Pass` tracks the collision-check stage for a lane's current destination.
#[derive(Debug, Default, Clone, Copy, PartialEq, Eq)]
enum Pass {
    #[default]
    Count,
    Place,
    Check,
}

#[derive(Debug, Default)]
pub(super) struct Marks {
    grouped: usize,
    pass: Pass,
    at: usize,
    starts: Vec<usize>,
    next: Vec<usize>,
    seen: Seen,
    marked: usize,
}

impl Marks {
    fn group(
        &mut self,
        converted: &[Converted],
        (routing, groups): (&(KeyHasher, ValidatedIndex), &(Vec<usize>, usize)),
        (destination, pairs): (usize, &mut Pairs),
    ) -> bool {
        let pieces = (converted.iter()).filter(|piece| piece.destination == destination);
        let entries: usize = pieces
            .map(|piece| piece.placed.len() + piece.late.len())
            .sum();
        let group = |placed: &Placed| group_of(routing, &groups.0, placed.print);
        let run = |at: usize| (entries - at).min(INSTALL_RUN);
        let free = Pair {
            fingerprint: 0,
            tag: 0,
        };
        if self.pass == Pass::Count {
            if self.at == 0 {
                self.starts.clear();
                self.starts.resize(groups.1 + 1, 0);
                *pairs = Vec::with_capacity(entries);
            }
            let run = run(self.at);
            let starts = &mut self.starts[..];
            places(converted, destination, (self.at, run), |placed, _| {
                starts[group(placed) + 1] += 1;
            });
            // `Count` spreads initialization of `pairs` across ticks, touching each page before `Place` begins.
            self.at += run;
            pairs.resize(self.at, free);
            if self.at < entries {
                return false;
            }
            for group in 1..self.starts.len() {
                self.starts[group] += self.starts[group - 1];
            }
            self.next.clear();
            self.next.extend_from_slice(&self.starts[..groups.1]);
            (self.pass, self.at) = (Pass::Place, 0);
        }
        if self.pass == Pass::Place {
            let run = run(self.at);
            let (next, placed) = (&mut self.next[..], &mut pairs[..]);
            places(converted, destination, (self.at, run), |place, chunks| {
                let at = &mut next[group(place)];
                placed[*at] = Pair {
                    fingerprint: place.print,
                    tag: place.entry(chunks).identity.allocation,
                };
                *at += 1;
            });
            self.at += run;
            if self.at < entries {
                return false;
            }
            (self.pass, self.at) = (Pass::Check, 0);
        }
        let end = self.at + run(self.at);
        while self.at < end {
            let above = self.starts.partition_point(|&start| start <= self.at);
            let (first, bound) = (self.starts[above - 1], self.starts[above]);
            if self.at == first {
                self.seen.begin(bound - first);
            }
            let run = bound.min(end);
            let mut prints = pairs[self.at..run].iter().map(|pair| pair.fingerprint);
            if prints.any(|print| self.seen.repeats(print)) {
                return true;
            }
            self.at = run;
        }
        if self.at == entries {
            (self.grouped, self.pass, self.at) = (self.grouped + 1, Pass::Count, 0);
        }
        false
    }

    fn unmarked(
        converted: &[Converted],
        band: usize,
        mut skip: usize,
    ) -> impl Iterator<Item = &u64> {
        converted.iter().flat_map(move |piece| {
            let passed = skip.min(piece.extents[band].len());
            skip -= passed;
            &piece.extents[band][passed..]
        })
    }
}

#[derive(Debug, Default)]
pub(super) struct Seen {
    table: Vec<u64>,
    zero: bool,
}

impl Seen {
    pub(super) fn begin(&mut self, count: usize) {
        self.table.clear();
        self.table.resize(table_len(count).max(2), 0);
        self.zero = false;
    }

    pub(super) fn repeats(&mut self, word: u64) -> bool {
        const SPREAD: u64 = 0x9E37_79B9_7F4A_7C15;
        if word == 0 {
            return std::mem::replace(&mut self.zero, true);
        }
        let index = u64::BITS - self.table.len().trailing_zeros();
        let hash = (word.wrapping_mul(SPREAD) >> index) as usize;
        match probe(&self.table, hash, |held| held == 0, |held| held == word) {
            Ok(_) => true,
            Err(at) => {
                self.table[at] = word;
                false
            }
        }
    }
}

/// The conversion pieces of `shards`, each destination's chunks split into about `2 * lanes / destinations` runs, so
/// the conversions spread over the helpers whatever the destination count; a piece is `(destination, chunks)`.
fn pieces(shards: Vec<Vec<Chunk>>, lanes: usize) -> Vec<(usize, Vec<Chunk>)> {
    let per = (2 * lanes).div_ceil(shards.len().max(1)).max(1);
    let mut pieces = Vec::new();
    for (destination, mut chunks) in shards.into_iter().enumerate() {
        let len = chunks.len().div_ceil(per).max(1);
        // Each split takes the tail, so a piece's vector holds its own chunks and the head keeps the one buffer.
        while chunks.len() > len {
            let at = chunks.len() - len;
            pieces.push((destination, chunks.split_off(at)));
        }
        pieces.push((destination, chunks));
    }
    pieces
}

/// The base buckets of one publication group, as a power of two: 4,096 buckets of two cache lines each are 512 KiB,
/// which with their summaries fit a second-level cache of 1 MiB. Tests run four buckets a group, so a small index
/// holds several groups a shard.
#[cfg(not(test))]
const RUN_BITS: u32 = 12;
#[cfg(test)]
const RUN_BITS: u32 = 2;

/// The first publication group of each enabled shard of `index`, by position, and the group count, at least one: a
/// shard has one group for each run of `2^RUN_BITS` base buckets.
fn groups_of(index: &ValidatedIndex) -> (Vec<usize>, usize) {
    let mut groups = 0;
    let offsets = (index.enabled().iter())
        .map(|shard| {
            let first = groups;
            groups += (shard.bucket_mask >> RUN_BITS) + 1;
            first
        })
        .collect();
    (offsets, groups.max(1))
}

/// The publication group of fingerprint `print` under `routing`, whose enabled shards' first groups are `offsets`: its
/// shard's first group plus the run of its base bucket.
fn group_of((hasher, index): &(KeyHasher, ValidatedIndex), offsets: &[usize], print: u64) -> usize {
    let route = hasher.reroute_unpaid(print, index);
    route.map_or(0, |route| {
        offsets[route.position()] + (route.bucket() >> RUN_BITS)
    })
}

/// The slot index `entry`'s allocation names.
fn slot_of(entry: &Loaded) -> usize {
    AllocationId::of_record_tag(entry.identity.allocation).slot_index()
}

/// Marks the extents of `extents`, locator bits, in `words`, the bitmap words `[first, first + words.len())`, and
/// returns whether two of them share a unit, with the units past `words` as `[start, end)` spills.
fn mark<'e>(
    words: &mut [u64],
    first: usize,
    extents: impl Iterator<Item = &'e u64>,
) -> (bool, Vec<(u64, u64)>) {
    let (base, limit) = (first as u64 * 64, (first + words.len()) as u64 * 64);
    let (mut seen, mut spills) = (false, Vec::new());
    for &bits in extents {
        let locator = ExtentLocator::from_bits(bits);
        let start = locator.start_unit();
        let end = start + u64::from(locator.len_units());
        let inside = (start.max(base), end.min(limit));
        if inside.0 < inside.1 {
            seen |= mark_units(words, inside.0 - base, inside.1 - base);
        }
        if end > limit {
            spills.push((start.max(limit), end));
        }
    }
    (seen, spills)
}

/// Marks in `held` the units the extents spilled past their bands' words and returns whether two extents share a
/// unit. `bands` holds each band's [`mark`] result over its own words of `held`; a shared unit is one a band saw
/// inside its words, or one a spill finds already marked.
fn overlapped(held: &mut [u64], bands: impl IntoIterator<Item = (bool, Vec<(u64, u64)>)>) -> bool {
    let mut overlap = false;
    for (seen, spills) in bands {
        overlap |= seen;
        for (start, end) in spills {
            overlap |= mark_units(held, start, end);
        }
    }
    overlap
}

fn hold_tails(
    (held, tailed): (&mut [u64], &mut [u64]),
    left_out: impl Iterator<Item = u64>,
) -> (bool, usize, u32) {
    let (mut overlap, mut installed, mut left) = (false, 0, 0);
    for (held, tail) in held.iter_mut().zip(&*tailed) {
        overlap |= *held & tail != 0;
        installed += tail.count_ones() as usize;
        *held |= tail;
    }
    for unit in left_out {
        let (word, bit) = ((unit / 64) as usize, 1 << (unit % 64));
        if held[word] & bit == 0 {
            held[word] |= bit;
            tailed[word] |= bit;
            left += 1;
        }
    }
    (overlap, installed, left)
}

/// A piece of a left list holds at most this many runs: 64 KiB of run data in its own allocation.
const LEFT_PIECE: usize = 1 << 12;

fn hold_left<'e>(
    held: &mut [u64],
    extents: impl Iterator<Item = &'e u64>,
) -> (Vec<Vec<(u64, u64)>>, u64) {
    let (mut runs, mut units): (Vec<Vec<(u64, u64)>>, u64) = (Vec::new(), 0);
    for &bits in extents {
        let locator = ExtentLocator::from_bits(bits);
        let mut at = locator.start_unit();
        let end = at + u64::from(locator.len_units());
        while at < end {
            let (word, bit) = ((at / 64) as usize, at % 64);
            let span = (64 - bit).min(end - at);
            let mask = (u64::MAX >> (64 - span)) << bit;
            let mut clear = mask & !held[word];
            held[word] |= mask;
            units += u64::from(clear.count_ones());
            while clear != 0 {
                let low = u64::from(clear.trailing_zeros());
                let len = u64::from((clear >> low).trailing_ones());
                clear &= !((u64::MAX >> (64 - len)) << low);
                let start = word as u64 * 64 + low;
                let run = (start, start + len);
                match runs.last_mut().and_then(|piece| piece.last_mut()) {
                    Some(last) if last.1 == start => last.1 = start + len,
                    _ => match runs.last_mut() {
                        Some(piece) if piece.len() < LEFT_PIECE => piece.push(run),
                        _ => runs.push(vec![run]),
                    },
                }
            }
            at += span;
        }
    }
    (runs, units)
}

/// The bytes a warm bootstrap of `load` allocates beside the load's own entries, over `payload_units` payload units,
/// `lanes` lanes and the publication groups of `index`, as [`warm_estimate`] counts them. `None` when the total overflows
/// `usize`.
pub(super) fn warm_bytes(
    load: &SlotLoad,
    payload_units: u64,
    (lanes, index): (usize, &ValidatedIndex),
    tail_slots: usize,
) -> Option<usize> {
    let groups = groups_of(index).1;
    let chunks: usize = load.shards.iter().map(Vec::len).sum();
    let entries: usize = load.shards.iter().flatten().map(Chunk::len).sum();
    let shared = index.inventory().geometry_bytes;
    warm_estimate(
        (entries, chunks, load.shards.len()),
        payload_units,
        (lanes, groups, shared),
        tail_slots,
    )
}

/// [`warm_bytes`] of a load of `entries` entries in `chunks` chunks over `destinations` destinations. Per entry: its
/// place, once for the ascending run's room and once for the late entries' reservation; its packed extent, three
/// times for a band vector and the copy it grows from; its publication pair; the four words the collision
/// check's probe table reaches; and its share of the free words a tick's lanes list as emptied, each word emptied by
/// 64 installs and listed in a vector that holds a copy while it doubles. The held bitmap. Per destination: the two
/// copies of its group starts and its shards' first groups, its pairs as the collision check's worker returns them
/// and as the attempt keeps them, a publication cursor and a tick's slice, and a publication result. Per conversion
/// piece, at most `2 * lanes` past one per destination ([`pieces`]): its band vectors, its `Converted` record, and per
/// lane the two run cursors, both copies of the two run slices and the two run counts of an install tick; the
/// consumed-chunk lists and the pieces' split lists; and the attempt's fixed state, its `Warm` record and per lane a
/// merge, a tick's fold and the tick's three run lists, its run list, reservation, work, result, refusal and counts;
/// each piece's chunks slice and the copy the free jobs split off; and the routing `Arc` block,
/// including `shared_bytes`, the heap bytes of the routing copy's geometry
/// tables. Scoped workers' spawn state is allocated beside this estimate.
fn warm_estimate(
    (entries, chunks, destinations): (usize, usize, usize),
    payload_units: u64,
    (lanes, groups, shared_bytes): (usize, usize, usize),
    tail_slots: usize,
) -> Option<usize> {
    let (maps, tail) = match tail_slots {
        0 => (1, 0),
        _ => (2, size_of::<[u64; 3]>()),
    };
    let per_entry = 2 * size_of::<Placed>() + size_of::<Pair>() + size_of::<[u64; 7]>() + tail;
    // A lane's emptied list holds at least four words, and the pool's last free word holds fewer than 64 slots.
    let emptied = (entries / 64)
        .checked_add(4 * lanes + 1)?
        .checked_mul(3 * size_of::<usize>())?;
    // The `Arc` block holds two counts beside its value.
    let shared = (2 * size_of::<usize>() + size_of::<(KeyHasher, ValidatedIndex)>())
        .checked_add(shared_bytes)?;
    let tick = size_of::<Vec<&[Placed]>>()
        + size_of::<u64>()
        + size_of::<((Lane<'static>, Vec<&[Placed]>), usize)>()
        + size_of::<Option<(Folded, Option<RestoreRefusal>, (usize, Vec<&[Placed]>))>>()
        + size_of::<RestoreRefusal>()
        + size_of::<(usize, Vec<usize>)>();
    let fixed = size_of::<Warm>()
        + shared
        + lanes * PARTS * size_of::<Links>()
        + lanes * (size_of::<Merge>() + size_of::<(Folded, [Vec<usize>; 3])>() + tick);
    let per_destination = 3 * groups.checked_add(1)?.checked_mul(size_of::<u64>())?
        + size_of::<(Pairs, bool)>()
        + size_of::<Pairs>()
        + size_of::<(usize, usize, &[Pair])>()
        + size_of::<Option<Result<usize, Option<PublishError>>>>();
    let run = size_of::<usize>() + size_of::<&[Placed]>();
    let per_piece = bands(lanes, tail_slots as u64) * size_of::<Vec<u64>>()
        + lanes * 4 * run
        + size_of::<&[Chunk]>()
        + lanes * size_of::<usize>()
        + 2 * size_of::<Converted>();
    let vectors = destinations
        .checked_mul(per_destination)?
        .checked_add(
            destinations
                .checked_add(2 * lanes)?
                .checked_mul(per_piece)?,
        )?
        .checked_add(chunks.checked_mul(2 * size_of::<Chunk>())?)?;
    entries
        .checked_mul(per_entry)?
        .checked_add(
            usize::try_from(payload_units.div_ceil(64))
                .ok()?
                .checked_mul(maps * size_of::<u64>())?,
        )?
        .checked_add(vectors)?
        .checked_add(tail_slots.checked_mul(size_of::<u64>())?)?
        .checked_add(emptied)?
        .checked_add(fixed)
}

/// The maximal runs of set bits of `held` below `end`, as ascending half-open unit ranges.
fn runs(held: &[u64], end: u64) -> impl Iterator<Item = (u64, u64)> + Clone + '_ {
    let next = move |from: u64, set: bool| {
        let mut at = from;
        while at < end {
            let word = held[(at / 64) as usize];
            let word = if set { word } else { !word } >> (at % 64);
            if word != 0 {
                return (at + u64::from(word.trailing_zeros())).min(end);
            }
            at = (at / 64 + 1) * 64;
        }
        end
    };
    let mut at = 0;
    std::iter::from_fn(move || {
        let start = next(at, true);
        (start < end).then(|| {
            at = next(start, false);
            (start, at)
        })
    })
}

/// Starts `work` on a scoped worker of `scope` placed on `cpus`, `None` when the OS refused the start. Placement is
/// best effort: a worker the kernel refuses the set keeps the owner's affinity, which changes speed only.
#[expect(
    clippy::disallowed_methods,
    reason = "a warm load with a busy share attempts a scoped worker; whether thread scheduling affects a simulated result is unverified"
)]
fn spawn<'scope, T: Send + 'scope>(
    scope: &'scope std::thread::Scope<'scope, '_>,
    cpus: &'scope super::CpuSet,
    work: impl FnOnce() -> T + Send + 'scope,
) -> Option<std::thread::ScopedJoinHandle<'scope, T>> {
    #[cfg(all(test, loom))]
    let _ = cpus;
    #[cfg(not(all(test, loom)))]
    let adopted = crate::host::panic_note::owner();
    std::thread::Builder::new()
        .spawn_scoped(scope, move || {
            #[cfg(not(all(test, loom)))]
            crate::host::panic_note::adopt(adopted);
            #[cfg(not(all(test, loom)))]
            // SAFETY: `pthread_self` names the calling thread, which stays live for the call.
            let _ = unsafe { cpus.apply(libc::pthread_self()) };
            work()
        })
        .ok()
}

/// Runs `work(k, input)` for the `k`th of `inputs` and returns the results in input order. A share that holds work
/// (`busy(k)`) runs on its own scoped worker placed on `cpus`; every other share runs on the calling thread, under
/// that thread's affinity, when the call reaches it. A result is `None` for a share that panicked or whose worker the
/// OS refused to start. A share's panic payload is dropped under [`contain`](super::contain), on the calling thread
/// or from its worker's join, so a payload whose destructor panics ends inside `spread`.
#[expect(
    clippy::disallowed_methods,
    reason = "a warm load with a busy share attempts a scoped worker; whether thread scheduling affects a simulated result is unverified"
)]
pub(super) fn spread<I: Send, T: Send>(
    inputs: Vec<I>,
    busy: impl Fn(usize) -> bool,
    cpus: &super::CpuSet,
    work: impl Fn(usize, I) -> T + Sync,
) -> Vec<Option<T>> {
    #[cfg(test)]
    let busy = |k| busy(k) && !ONE_THREAD.with(std::cell::Cell::get);
    std::thread::scope(|scope| {
        let work = &work;
        let mut results: Vec<Option<T>> = Vec::with_capacity(inputs.len());
        let mut workers = Vec::with_capacity(inputs.len());
        for (k, input) in inputs.into_iter().enumerate() {
            results.push(None);
            #[cfg(test)]
            if k == 0 && SPAWN_REFUSED.with(std::cell::Cell::get) {
                continue;
            }
            if busy(k) {
                workers.push((k, spawn(scope, cpus, move || work(k, input))));
            } else {
                #[cfg(test)]
                if BARE_PAYLOAD.with(std::cell::Cell::get) {
                    let run = std::panic::AssertUnwindSafe(|| work(k, input));
                    results[k] = std::panic::catch_unwind(run).ok();
                    continue;
                }
                results[k] = super::contain(|| work(k, input)).ok();
            }
        }
        for (k, worker) in workers {
            results[k] = worker.and_then(|worker| match worker.join() {
                Ok(result) => Some(result),
                #[cfg(test)]
                Err(payload) if BARE_PAYLOAD.with(std::cell::Cell::get) => {
                    drop(payload);
                    None
                }
                Err(payload) => {
                    let _ = super::contain(|| drop(payload));
                    None
                }
            });
        }
        results
    })
}

/// A gate hold returns up to this many left-out runs from one piece between clock checks.
const RETURN_BATCH: usize = 64;
/// A gate hold of left-out runs ends at its first clock check this many nanoseconds or more after its first.
const RETURN_HOLD_NS: u64 = 20_000;
#[cfg(test)]
thread_local! {
    /// The most runs that a gate hold of this thread returns from one piece between clock checks.
    pub(super) static RETURNS: std::cell::Cell<usize> = const { std::cell::Cell::new(RETURN_BATCH) };
}

/// The pairs a publication worker publishes between two reads of the readiness word; tests run 4, so a worker's
/// tick of [`INSTALL_RUN`] pairs spans several runs.
#[cfg(not(test))]
const PUBLISH_RUN: usize = 1 << 12;
#[cfg(test)]
const PUBLISH_RUN: usize = 4;

/// The slots of one merge window: one word of the free set.
const WINDOW: usize = 64;

/// One lane's place in the merge of its runs: the entries it took of each run, two runs for each landed conversion
/// piece, and the slot bound of the window the merge is in, 0 before its first.
#[derive(Debug, Clone, PartialEq, Eq)]
pub(super) struct Merge {
    taken: Vec<usize>,
    bound: usize,
}

/// One marked slot of a merge window: the run that marked it, the run's places from the marked one on, and the entry
/// the marked place names.
#[derive(Clone, Copy)]
struct Marked<'w> {
    run: usize,
    places: &'w [Placed],
    entry: &'w Loaded,
}

/// One install worker's tick: `lane` installs at most [`INSTALL_RUN`] entries of `runs` for writer session `writer`,
/// merged by slot window. Run `2p` is conversion piece `p`'s ascending entries and run `2p + 1` its late entries, and
/// both read their entries from `chunks[p]`. In each window the worker marks the slot of every ascending run's leading
/// entries below `bound`, requesting each entry's lines for reading and advancing the run past them, then installs the
/// marked slots in slot order from the places the marks recorded, so the lane's tables fill in ascending address order
/// whatever the run's length; a slot two entries name waits for the window's next round, where its install refuses. A
/// late run installs its leading entries below the bound in its own order. The bound then moves to the end of the
/// window that holds the least slot leading a run. The worker stops at the first refusal and returns the lane's pending
/// effects, that refusal and the bound to resume from; each of `runs` keeps the entries it did not install, a marked
/// entry included.
fn install_merged<'w>(
    (mut lane, tails, places): (
        Lane<'_>,
        (TailUnits<'_>, TailPlaces<'_>),
        Option<&ReadPlaces>,
    ),
    (runs, chunks): (&mut [&'w [Placed]], &[&'w [Chunk]]),
    mut bound: usize,
    writer: u64,
) -> (Folded, Option<RestoreRefusal>, usize) {
    let mut left = INSTALL_RUN;
    let entry = |run: usize, placed: &Placed| placed.entry(chunks[run / 2]);
    let mut install = |placed: &Placed, entry: &Loaded| {
        lane.install(&placed.restored(entry), writer)?;
        if tail_len(entry.tail()).is_none() {
            return Ok(());
        }
        let allocation = entry.identity.allocation;
        let place = places.and_then(|places| places.installed(allocation));
        let place = place.ok_or(RestoreRefusal::TailRows)?;
        adopt_tail_unit(tails, AllocationId::of_record_tag(allocation), place)
    };
    // A round reads only the cells of slots it marked, and marking a slot writes its cell, so a window leaves the
    // cells of the one before in place.
    let mut cells: [Option<Marked<'w>>; WINDOW] = [None; WINDOW];
    loop {
        let base = bound.saturating_sub(WINDOW);
        // The marked slots of the window, and whether two entries name one of them.
        let (mut marked, mut repeated) = (0u64, false);
        let mut least = usize::MAX;
        let refused = 'installs: {
            for (owner, run) in runs.iter_mut().enumerate() {
                let (all, mut taken) = (*run, 0);
                for placed in all {
                    if placed.slot as usize >= bound {
                        least = least.min(placed.slot as usize);
                        break;
                    }
                    if owner % 2 == 1 {
                        if left == 0 {
                            break;
                        }
                        if let Err(refusal) = install(placed, entry(owner, placed)) {
                            *run = &all[taken..];
                            break 'installs Some(refusal);
                        }
                        (taken, left) = (taken + 1, left - 1);
                        continue;
                    }
                    // An ascending run's entries below the window installed in an earlier one.
                    let cell = (placed.slot as usize).saturating_sub(base);
                    if marked >> cell & 1 == 1 {
                        repeated = true;
                        break;
                    }
                    let mark = Marked {
                        run: owner,
                        places: &all[taken..],
                        entry: entry(owner, placed),
                    };
                    (marked, cells[cell], taken) = (marked | 1 << cell, Some(mark), taken + 1);
                    let lines = std::ptr::from_ref(mark.entry).cast::<u8>();
                    hint_read(lines);
                    hint_read(lines.wrapping_add(size_of::<Loaded>() - 1));
                }
                *run = &all[taken..];
            }
            while marked != 0 && left > 0 {
                let cell = marked.trailing_zeros() as usize;
                let Some((mark, Some(placed))) =
                    cells[cell].map(|mark| (mark, mark.places.first()))
                else {
                    unreachable!("a marked slot holds its place: window {base}, slot {cell}")
                };
                if let Err(refusal) = install(placed, mark.entry) {
                    break 'installs Some(refusal);
                }
                (marked, left) = (marked & (marked - 1), left - 1);
            }
            None
        };
        // The scan advanced each run past its marked entries. A run's marked slots ascend and install in that order,
        // so the run resumes at its lowest slot still marked: the walk goes from the highest marked slot down, and a
        // run's last write is that slot's.
        while marked != 0 {
            let cell = 63 - marked.leading_zeros() as usize;
            marked &= !(1 << cell);
            if let Some(mark) = cells[cell] {
                runs[mark.run] = mark.places;
            }
        }
        if refused.is_some() || left == 0 || (least == usize::MAX && !repeated) {
            return (lane.done(), refused, bound);
        }
        if !repeated {
            bound = (least / WINDOW + 1) * WINDOW;
        }
    }
}

/// The slots lane `lane` of `split` holds, `[start, end)`; the last lane holds every slot from its start on.
fn lane_slots(split: Split, lane: usize) -> (usize, usize) {
    let start = lane * split.lane;
    match lane + 1 == split.lanes {
        true => (start, usize::MAX),
        false => (start, start + split.lane),
    }
}

/// The runs lane `lane` has yet to install under its merge `merge`: for each landed piece of `converted`, the rest of
/// its ascending entries whose slots the lane holds, then the rest of its late entries whose slots the lane holds.
fn lane_runs<'w>(
    converted: &'w [Converted],
    merge: &Merge,
    split: Split,
    lane: usize,
) -> Vec<&'w [Placed]> {
    let (slots, taken) = (lane_slots(split, lane), &merge.taken);
    let runs = (converted.iter().enumerate()).flat_map(|(p, converted)| {
        [
            &within(&converted.placed, slots)[taken[2 * p]..],
            &within(&converted.late, slots)[taken[2 * p + 1]..],
        ]
    });
    runs.collect()
}

/// The warm bootstrap's stage.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum Stage {
    Tally,
    Convert,
    Mark,
    Hold,
    Install,
    Order,
    Publish,
    Commit,
    Done,
}

/// The comparison of a load with the digest its source carries, ahead of the conversions: the sum of the pieces that
/// landed and the count of those not dispatched. The pieces not dispatched end the queue, and a landed piece goes back
/// to its front.
#[derive(Debug)]
struct Tally {
    handed: Handed,
    pages: Arc<Saturated>,
    sum: u128,
    left: usize,
}

/// What the entries of `chunks` on `pages` add to the sum of their load.
pub(super) fn tally(chunks: &[Chunk], pages: &Saturated) -> u128 {
    let entries = chunks.iter().flat_map(Chunk::placed);
    entries.fold(0, |sum, (_, entry, _)| {
        sum.wrapping_add(pages.term(&entry.identity))
    })
}

/// A warm bootstrap's state: the conversion pieces to dispatch and those landed, the held bitmap, each lane's install
/// merge over the landed pieces, and each destination's publication pairs and cursor.
#[derive(Debug)]
pub(super) struct Warm {
    stage: Stage,
    /// The conversion pieces to dispatch, each a destination and a run of its chunks.
    queued: Vec<(usize, Vec<Chunk>)>,
    converted: Vec<Converted>,
    destinations: usize,
    split: Split,
    held: Vec<u64>,
    marks: Vec<Marks>,
    overlap: bool,
    coverage: Option<Arc<Coverage>>,
    tally: Option<Tally>,
    /// Whether the tally met the handed digest.
    handed: bool,
    /// The storage's hasher and index geometry, which the collision check and the publication route by.
    routing: (KeyHasher, ValidatedIndex),
    contracts: [u8; 24],
    sample: (Option<u64>, Reading),
    /// Tallies or conversions dispatched and not yet landed.
    converting: u32,
    /// `deferred` retains the first `Unloadable` piece refusal with a droppable cause, along with that cause.
    deferred: Option<(LoadRefusal, Option<LoadCause>)>,
    units: usize,
    payload: usize,
    omitted: u64,
    expired: u64,
    left: Vec<Vec<(u64, u64)>>,
    left_units: u64,
    left_tails: u32,
    /// Each lane's install merge, each destination's pairs grouped for its publication at the marks and the pairs it
    /// published, the first publication group of each enabled shard with the group count, and the publication ticks
    /// taken.
    merges: Vec<Merge>,
    pairs: Vec<Pairs>,
    published: Vec<usize>,
    groups: (Vec<usize>, usize),
    turns: usize,
    installed: u64,
    /// The load certified these predecessor suffix ends.
    certified: Vec<(u64, u64)>,
    replacing: bool,
    walk: Walk,
    readings: ByReading,
}

impl Warm {
    /// The restored bindings, which replay accounts for.
    pub(super) fn rows(&self) -> u64 {
        self.installed
    }

    /// Whether an owner step has work: a tally or a conversion to dispatch, or a stage after the conversions landed.
    pub(super) fn pending(&self) -> bool {
        match self.stage {
            Stage::Tally => self.tally.as_ref().is_some_and(|tally| tally.left != 0),
            Stage::Convert => !self.queued.is_empty(),
            Stage::Mark
            | Stage::Hold
            | Stage::Install
            | Stage::Order
            | Stage::Publish
            | Stage::Commit => true,
            Stage::Done => false,
        }
    }

    fn lapsing(&self, local: &ClockContract) -> u64 {
        let (before, reading) = self.sample;
        let recovery = Recovery::new(&self.contracts, local, &reading, before);
        let units = |piece: &Converted| {
            let lapsing = |placed: &&Placed| {
                let entry = placed.entry(&piece.chunks);
                recovery.deadline((entry.deadline_ns, entry.lifetime_ms)) == Err(Withheld::Expired)
            };
            let restored = piece.placed.iter().chain(&piece.late).filter(lapsing);
            restored
                .map(|placed| u64::from(placed.locator.len_units()))
                .sum::<u64>()
        };
        self.converted.iter().map(units).sum()
    }
}

/// The entries of `run` whose slots lie in `[start, end)`, a lane's slots: one range of a run that ascends by slot or
/// by lane.
fn within(run: &[Placed], (start, end): (usize, usize)) -> &[Placed] {
    let below = |bound: usize| run.partition_point(|placed| (placed.slot as usize) < bound);
    &run[below(start)..below(end)]
}

pub(super) fn resume_windows(
    reader: &mut SlotReader,
    helpers: &mut super::helpers::Helpers,
    window: Charge,
) {
    while reader.waits() && helpers.reserve(window) {
        match reader.resume() {
            Some(work) => _ = helpers.dispatch(window, Job::Slot(work)),
            None => helpers.unreserve(window),
        }
    }
}

impl<'s, 'a, P: Platform, D: Disk> Volume<'s, 'a, P, D> {
    fn refuse(
        &mut self,
        refusal: LoadRefusal,
        cause: Option<LoadCause>,
        reason: Option<ClockReason>,
    ) {
        debug_assert!((refusal, cause) != (LoadRefusal::Memory, Some(LoadCause::Limit)));
        self.recovery.warm_caused(cause, reason);
        self.refused(refusal);
    }

    /// The pair (`LoadRefusal::Memory`, `LoadCause::Limit`) uniquely identifies a refusal from `refuse_unfit`.
    pub(super) fn refuse_unfit(&mut self) {
        self.recovery.warm_unfit();
        self.refused(LoadRefusal::Memory);
    }

    fn refused(&mut self, refusal: LoadRefusal) {
        if self.cold_root_owed() {
            return self.await_cold_root(refusal);
        }
        if self.recovery.warm_droppable() && !self.storage.readiness.withhold_loading() {
            self.recovery.warm_rooted(false);
            return self.stop();
        }
        self.end(MetadataOutcome::Unloadable(refusal));
    }

    /// Stages the warm bootstrap of `load`, a named slot's guarded load whose fingerprints are this storage's hasher's,
    /// under the tenure's fenced `coverage` and the digest `handed` to the tenure, with `certified` as the predecessor
    /// suffixes' certified ends. The read step stages it once the slot reader finishes; the test-only assumed load stages once its
    /// root pair passed the root gate. Expiry pairs convert under the shard's configured clock contract (ONE-CONTRACT).
    ///
    /// The attempt ends `Unloadable` with the guard's refusal when `verdict` refuses, `Unreadable` when a unit or a
    /// suffix block went unread, including when `load.refused_by_final_set()` and `suffix.missed > 0`, `OtherEncoding` when a suffix block at or above its suffix's certified end verifies
    /// under the other block-write encoding, `StaleWrite` when the suffix history is damaged or the slot's damage left no entry,
    /// `Unrestorable` when the slot decode or the suffix withheld an entry or the recovery clock's verdict refuses a load that may hold a present pair, and `Memory` when the
    /// volume's engine budget cannot hold [`warm_bytes`] beside the reader's charge; `MetadataFailed` when the storage
    /// has no index or pool, or the stage starts a helper pool and the start fails. A load whose failed units lose
    /// entries installs the rest and keeps its damage as the loss record, which the recovery report carries.
    pub(super) fn stage_warm(
        &mut self,
        load: SlotLoad,
        (coverage, handed): (impl Into<Arc<Coverage>>, Option<Handed>),
        certified: Vec<(u64, u64)>,
    ) {
        let coverage = coverage.into();
        let contracts = self.storage.clock.encode();
        debug_assert!(
            self.metadata.fenced.is_some(),
            "the warm path stages after the gate"
        );
        let (Some(index), Some(_)) = (self.storage.index(), self.storage.live_pool()) else {
            return self.end(MetadataOutcome::MetadataFailed);
        };
        let payload_units = self.descriptor.geometry.payload_units();
        self.recovery.warm_load(&load);
        let unread = (load.damage.as_ref()).is_some_and(|damage| !damage.unread.is_empty());
        // A failed data unit that left no whole entry of the slot would commit the suffix alone over the retained set;
        // unit 0 holds only counts, so its damage loses no entry.
        let failed = |damage: &Damage| damage.failed.iter().any(|&unit| unit > 0);
        let lost = load.damage.as_ref().is_some_and(failed) && load.slot_found == 0;
        let replacing = !load.lost.is_empty();
        let holed = load.damage.as_ref().is_some_and(failed) || replacing;
        self.storage.readiness.hold_past_open(holed);
        let loss = load.damage.as_ref().map(Damage::cause);
        let suffix = &load.suffix;
        let overlong = (suffix.overlong > 0).then_some(LoadCause::Saved);
        // Entries in unread suffix blocks can change the final set's counts, so a final-set refusal reads `Unreadable`
        // when `suffix.missed > 0`.
        let refused = match load.verdict {
            Err(LoadRefusal::Entries) if load.refused_by_final_set() && suffix.missed > 0 => {
                Some((LoadRefusal::Unreadable, overlong))
            }
            Err(refusal) => Some((refusal, load.cause)),
            Ok(()) if unread || !suffix.unread.is_empty() => {
                Some((LoadRefusal::Unreadable, overlong))
            }
            Ok(()) if !suffix.other.is_empty() => {
                Some((LoadRefusal::OtherEncoding, Some(LoadCause::Limit)))
            }
            Ok(()) if suffix.crowded.is_some() && suffix.damage.is_empty() => {
                Some((LoadRefusal::Entries, Some(LoadCause::Limit)))
            }
            Ok(()) if !load.installable() => Some((LoadRefusal::StaleWrite, suffix.damage_cause())),
            Ok(()) if lost => Some((LoadRefusal::StaleWrite, loss)),
            Ok(()) if load.slot_withheld > 0 || suffix.withheld > 0 => {
                Some((LoadRefusal::Unrestorable, Some(LoadCause::Saved)))
            }
            Ok(()) => None,
        };
        #[cfg(test)]
        let refused = match refused {
            Some((LoadRefusal::OtherEncoding, _))
                if WITHHELD_AHEAD_OF_ENCODING.with(std::cell::Cell::get)
                    && (load.slot_withheld > 0 || suffix.withheld > 0) =>
            {
                Some((LoadRefusal::Unrestorable, Some(LoadCause::Saved)))
            }
            refused => refused,
        };
        let slots = self.descriptor.slot_count;
        let lanes = (self.storage.recovery.helpers as usize).max(1);
        let groups = groups_of(&index.geometry);
        let tail_slots = super::composed::Composed::of(self.storage).tail_slots;
        let fits = warm_bytes(&load, payload_units, (lanes, &index.geometry), tail_slots)
            .is_some_and(|bytes| self.budget.charge(bytes).is_ok());
        let refused = refused.or((!fits).then_some((LoadRefusal::Memory, None)));
        let sample = self.recovery_sample();
        let clock = clock_verdict(&self.storage.clock, &sample);
        let clocked = (LoadRefusal::Unrestorable, Some(LoadCause::Clock));
        // `convert` omits an absent pair at every clock reading, so the clock's refusal applies only to a load that
        // may hold a present pair: in an entry the replay kept or dropped, or on a failed or lost data unit.
        let judges = || {
            let paired = || load.shards.iter().flatten().any(Chunk::paired);
            #[cfg(test)]
            if KEPT_PAIRS_ALONE.with(std::cell::Cell::get) {
                let pairs = (load.shards.iter().flatten()).flat_map(Chunk::placed);
                let pairs = pairs.map(|(_, entry, _)| (entry.deadline_ns, entry.lifetime_ms));
                return clock.is_err() && !pairs.into_iter().all(absent);
            }
            clock.is_err() && (holed || suffix.paired > 0 || paired())
        };
        let refused = refused.or_else(|| judges().then_some(clocked));
        if let Some((refusal, cause)) = refused {
            let reason = match (cause, clock) {
                (Some(LoadCause::Clock), Err(withheld)) => ClockReason::of(withheld, &sample.1),
                _ => None,
            };
            return self.refuse(refusal, cause, reason);
        }
        if load
            .pair
            .is_some_and(|pair| index.hasher.key_pair() != pair)
        {
            return self.end(MetadataOutcome::MetadataFailed);
        }
        let routing = (index.hasher.clone(), index.geometry.clone());
        // An idle pool runs the conversions under its tag. The read's pool is idle here: the reader yields its load
        // only once every slot job's terminal landed. A stage that finds no idle pool starts one.
        if !(self.metadata.helpers.as_ref()).is_some_and(super::helpers::Helpers::idle)
            && self.start_helpers(self.storage.recovery).is_err()
        {
            self.end(MetadataOutcome::MetadataFailed);
            return;
        }
        let split = Split {
            slots,
            lane: lane_len(slots, lanes),
            band: (payload_units.div_ceil(64) as usize).div_ceil(lanes).max(1),
            lanes,
            payload_units,
        };
        let destinations = load.shards.len();
        let queued = pieces(load.shards, lanes);
        let runs = 2 * queued.len();
        let tally = (handed.zip(coverage.saturated())).map(|(handed, pages)| Tally {
            handed,
            pages: Arc::new(pages),
            sum: 0,
            left: queued.len(),
        });
        // A load of no destination lands no conversion, so it starts at the marks.
        let stage = match (&tally, queued.is_empty()) {
            (_, true) => Stage::Mark,
            (Some(_), false) => Stage::Tally,
            (None, false) => Stage::Convert,
        };
        self.metadata.warm = Some(Box::new(Warm {
            stage,
            converted: Vec::with_capacity(queued.len()),
            destinations,
            held: Vec::new(),
            marks: Vec::new(),
            overlap: false,
            coverage: (!queued.is_empty()).then_some(coverage),
            tally,
            handed: false,
            queued,
            split,
            routing,
            contracts,
            sample,
            converting: 0,
            deferred: None,
            units: 0,
            payload: 0,
            omitted: 0,
            expired: 0,
            left: Vec::new(),
            left_units: 0,
            left_tails: 0,
            merges: vec![
                Merge {
                    taken: vec![0; runs],
                    bound: 0,
                };
                lanes
            ],
            pairs: Vec::new(),
            published: vec![0; destinations],
            groups,
            turns: 0,
            installed: 0,
            certified,
            replacing,
            walk: Walk::default(),
            readings: ByReading::none(),
        }));
        self.metadata.phase = Phase::Warm;
    }

    /// Whether the attach restores retained entries: it carries a warm source, reads its slot or runs its warm
    /// bootstrap.
    pub(crate) fn warms(&self) -> bool {
        let metadata = &self.metadata;
        #[cfg(test)]
        if metadata.assumed.is_some() {
            return true;
        }
        metadata.warm_source.is_some() || metadata.reading.is_some() || metadata.warm.is_some()
    }

    /// Assumes a warm bootstrap of a finished `load` under the tenure's fenced `coverage`: the gate
    /// passes, the bootstrap probes both root slots as a warm one does, and once the root pair passes the root gate it
    /// stages the load with no slot read.
    ///
    /// # Errors
    ///
    /// Once the attach passed its gate and submitted a probe.
    #[cfg(test)]
    pub(crate) fn assume_warm(
        &mut self,
        load: SlotLoad,
        coverage: Arc<Coverage>,
    ) -> Result<(), ()> {
        let gate = super::fence::Fenced::assumed();
        match &self.metadata.phase {
            Phase::Gate { .. } => self.authority.pending_fence = Some(gate),
            Phase::ProbeA
                if self.metadata.commands.iter().all(Option::is_none)
                    && self.metadata.wider.is_none() =>
            {
                self.metadata.fenced = Some(gate);
            }
            _ => return Err(()),
        }
        self.budget = EngineBudget::unlimited();
        self.metadata.assumed = Some(Box::new(super::metadata::Assumed {
            load,
            coverage: Arc::unwrap_or_clone(coverage),
            handed: None,
        }));
        Ok(())
    }

    /// Hands `handed` to the load of [`assume_warm`](Self::assume_warm) ahead of its stage.
    #[cfg(test)]
    pub(crate) fn assume_handed(&mut self, handed: Option<Handed>) {
        let assumed = self.metadata.assumed.as_mut();
        assumed.expect("a load waits for its stage").handed = handed;
    }

    /// Begins the warm bootstrap `source` names, under the attach's plan of it, once its root pair passed the root gate: builds the
    /// slot reader under the storage's hasher and enabled shards, charges its decode and replay estimate to the volume's
    /// share of the engine budget, the plan's envelope, starts the helpers and enters `Phase::Warm` reading. The reader
    /// checks its estimate against that budget, so the charge after it holds. The attempt ends `Unloadable(Memory)` when
    /// the reader refuses the estimate, `Unloadable(Limits)` when the reader refuses the slot, and
    /// `MetadataFailed` when the storage has no index or the helpers cannot start.
    pub(super) fn begin_warm(&mut self, (source, planned): (WarmSource, Planned)) {
        let index = self.storage.index();
        let index = match (index, destinations(index.map(|index| &index.geometry))) {
            (Some(index), Ok(())) => index,
            (_, Err(MetadataOutcome::Unloadable(refusal))) => {
                return self.refuse(refusal, None, None);
            }
            _ => return self.end(MetadataOutcome::MetadataFailed),
        };
        let reader = SlotReader::with_read_len(
            (self.crc, self.metadata.area.block_write()),
            &source.layout,
            source.shard,
            (source.named, source.cut, source.ancestry.as_slice()),
            source.reader,
            (planned.limits, &self.budget),
            (index.hasher.clone(), planned.destinations),
            (planned.read_len, planned.windows),
        );
        let reader = match reader {
            Ok(reader) => reader,
            Err(ReaderRefusal::Memory) => return self.refuse(LoadRefusal::Memory, None, None),
            Err(ReaderRefusal::Slot) => return self.refuse(LoadRefusal::Limits, None, None),
        };
        let buffers = self.arena.config().pool(PoolKind::Maintenance).count;
        let reader = reader.reading_ahead(buffers as usize);
        let mut reader = match source.captures_until {
            Some(until) => reader.reading_units(self.metadata.retries, until),
            None => reader,
        };
        let slots = self.descriptor.slot_count;
        let shares = self.storage.pool().image.tables.shares_tails();
        self.metadata.places = shares.then(|| Arc::new(ReadPlaces::new(slots)));
        if let Some(places) = &self.metadata.places {
            reader.reading_places(Arc::clone(places));
        }
        // The reader refused `Memory` unless this budget holds its estimate.
        (self.budget.charge(reader.bytes()))
            .expect("the reader checked its estimate against this budget");
        if self.start_helpers(self.storage.recovery).is_err() {
            return self.end(MetadataOutcome::MetadataFailed);
        }
        self.metadata.warm_layout = Some(source.layout);
        self.metadata.reading = Some(Box::new(Read {
            reader,
            window: planned.charges().0,
            source,
            landed: Vec::with_capacity(READ_DEPTH),
        }));
        self.metadata.phase = Phase::Warm;
    }

    /// The read's step: dispatches the destination jobs the pool reserves under the decode's guard bytes, stages the
    /// reader's next reads into free metadata cells, each under a maintenance buffer, and once the reader is done
    /// finishes the load: a load stages the install, and a helper or allocator failure ends the attempt
    /// `MetadataFailed` with the record kept.
    fn read_step(&mut self) {
        let Some(reading) = self.metadata.reading.as_mut() else {
            return;
        };
        let Some(helpers) = self.metadata.helpers.as_mut() else {
            return;
        };
        let guard = Charge {
            input: reading.reader.decode().guard_bytes(),
            output: 0,
        };
        if reading.reader.decode().lists_due()
            && helpers.reserve(Charge::default())
            && let Some(work) = reading.reader.decode().lists()
        {
            helpers.dispatch(Charge::default(), Job::Slot(work));
        }
        while helpers.reserve(guard) {
            let Some(work) = reading.reader.decode().work() else {
                helpers.unreserve(guard);
                break;
            };
            #[cfg(test)]
            if super::helpers::PANIC.with(std::cell::Cell::get) {
                helpers.dispatch(guard, Job::Panic);
                continue;
            }
            helpers.dispatch(guard, Job::Slot(work));
        }
        let window = reading.window;
        reading.reader.expire(self.recovery.now());
        resume_windows(&mut reading.reader, helpers, window);
        self.take_landed();
        let Some(reading) = self.metadata.reading.as_mut() else {
            return;
        };
        let Some(helpers) = self.metadata.helpers.as_mut() else {
            return;
        };
        for cell in 0..self.metadata.commands.len() {
            if self.metadata.commands[cell].is_some() {
                continue;
            }
            let again = reading.reader.reads_again();
            if again && !helpers.reserve(window) {
                break;
            }
            let buffer = self.arena.acquire(PoolKind::Maintenance).ok();
            let read = buffer.and_then(|buffer| Some((buffer, reading.reader.next_read()?)));
            let Some((buffer, range)) = read else {
                if again {
                    helpers.unreserve(window);
                }
                break;
            };
            let unit = range.start() / IO_UNIT as u64;
            let command = Command::unit(Target::Slot, unit, range, buffer);
            self.metadata.commands.put(cell, command);
            self.metadata.staged += 1;
        }
        if !reading.reader.done() {
            return;
        }
        let Some(reading) = self.metadata.reading.take() else {
            return;
        };
        let Read { reader, source, .. } = *reading;
        let Some(load) = reader.finish() else {
            return self.end(MetadataOutcome::MetadataFailed);
        };
        let certified = certified(&source.ancestry, source.cut, &source.layout, &load.suffix);
        self.stage_warm(load, (source.coverage, source.handed), certified);
    }

    pub(super) fn slot_read(&mut self, range: DeviceRange, end: SlotEnd<'a>) {
        let accepting =
            (self.metadata.helpers.as_ref()).is_some_and(super::helpers::Helpers::accepting);
        match self.metadata.reading.as_mut().filter(|_| accepting) {
            Some(reading) if reading.reader.ahead(range) => {
                reading.landed.push((range, end));
                self.take_landed();
            }
            _ => self.take_read(range, end),
        }
    }

    fn take_landed(&mut self) {
        while let (Some(reading), Some(helpers)) =
            (&mut self.metadata.reading, &mut self.metadata.helpers)
        {
            let turn = |landed: &(DeviceRange, SlotEnd<'_>)| reading.reader.turn_of(landed.0);
            let Some(at) = reading.landed.iter().position(turn) else {
                return;
            };
            if !helpers.reserve(reading.window) {
                return;
            }
            let (range, end) = reading.landed.swap_remove(at);
            self.take_read(range, end);
        }
    }

    /// Takes the bytes of a completed slot read of `range`, or counts it unread for a failed one, and dispatches the
    /// window job under the read's charge; a suffix read releases the charge. A terminal after the attempt ended
    /// changes nothing, its charge released by the cancel.
    fn take_read(&mut self, range: DeviceRange, end: SlotEnd<'a>) {
        // The cancel released the read's charge, so a terminal after it copies and replays nothing.
        let helpers = (self.metadata.helpers.as_mut()).filter(|helpers| helpers.accepting());
        let (Some(reading), Some(helpers)) = (self.metadata.reading.as_mut(), helpers) else {
            return;
        };
        reading.reader.expire(self.recovery.now());
        let len = range.byte_len() as usize;
        let bytes = match &end {
            SlotEnd::Read(done) => Some(&done.bytes()[..len]),
            SlotEnd::Unreadable(_) | SlotEnd::Failed(_) => None,
        };
        let failed = bytes.is_none();
        let stated = bytes.and_then(|bytes| reading.reader.stated_in(range, bytes));
        match stated.map(|pair| self.storage.rekey_index(pair)) {
            None | Some(Rekey::Installed) => {}
            Some(Rekey::NotLoading) => {
                helpers.unreserve(reading.window);
                return self.stop();
            }
            Some(Rekey::Occupied) => {
                helpers.unreserve(reading.window);
                return self.end(MetadataOutcome::MetadataFailed);
            }
        }
        let work = match end {
            SlotEnd::Read(done) => reading.reader.completed_copy(range, &done.bytes()[..len]),
            SlotEnd::Unreadable(end) => reading.reader.unreadable(range, end),
            SlotEnd::Failed(end) => reading.reader.failed(range, end),
        };
        let failed = failed && !matches!(work, Taken::Replay);
        match work {
            Taken::Job(work) => _ = helpers.dispatch(reading.window, Job::Slot(work)),
            Taken::Parked | Taken::Split | Taken::Replay => {
                helpers.unreserve(reading.window);
            }
        }
        resume_windows(&mut reading.reader, helpers, reading.window);
        let alone = reading.reader.read_alone();
        self.recovery.warm_failed_reads(failed, alone);
    }

    /// `poll_helpers` adopts this attempt's terminals, at most the adoption bound a tick: a slot job's terminal lands in
    /// the warm read and its panic fails the slot decode, a conversion lands in the warm bootstrap, and any other panic
    /// closes the attempt with no write.
    fn poll_helpers(&mut self) {
        let mut adopted = 0;
        while let Some(output) =
            (self.metadata.helpers.as_mut()).and_then(|helpers| helpers.poll(&mut adopted))
        {
            self.recovery.count(RecoveryPhase::Adoption, (1, 0));
            match output {
                Ok(Output::Slot(done)) => self.slot_done(Ok(done)),
                Ok(Output::Tallied(piece, sum)) => self.tallied(piece, sum),
                Ok(Output::Restored(converted)) => {
                    self.converted(converted);
                    // An ended attempt's helpers stopped accepting; its stale outputs drop with the pool.
                    if (self.metadata.helpers.as_ref()).is_none_or(|helpers| !helpers.accepting()) {
                        return;
                    }
                }
                Ok(Output::Freed) => {}
                Ok(Output::Encoded(_)) => {
                    unreachable!("an encode dispatches only once the metadata is open")
                }
                // A failed slot job fails the decode; the reader's finish then keeps the record.
                Err(Panicked) if self.metadata.reading.is_some() => self.slot_done(Err(())),
                Err(Panicked) => {
                    // CONTAINED: the attempt ends Closed with outcome `MetadataFailed`; nothing is written, so a later
                    // attach decides the volume.
                    let closed = self.storage.readiness.apply(Event::Close);
                    debug_assert_eq!(closed, Ok(super::super::readiness::State::Closed));
                    self.end(MetadataOutcome::MetadataFailed);
                    return;
                }
            }
        }
    }

    /// Adopts a slot decode job's terminal, or records a helper's panic as the decode's failure.
    fn slot_done(&mut self, done: Result<super::super::recovery::checkpoint::Done, ()>) {
        let Some(reading) = self.metadata.reading.as_mut() else {
            return;
        };
        match done {
            Ok(done) => reading.reader.decode().landed(done),
            Err(()) => reading.reader.decode().fail(),
        }
    }

    /// The predecessor suffix ends this attach certified, `Some` exactly while the volume is open. The value holds
    /// zero ends after a cold attach and after a warm load that raised none, and says which of the two made it.
    pub fn certified(&self) -> Option<LoadedEnds> {
        let warm = self.metadata.warm.as_ref();
        let raised = || warm.map(|warm| warm.certified.clone());
        (self.metadata.is_open()).then(|| LoadedEnds::of(self.authority.session(), raised()))
    }

    /// Returns `Some(layout)` if the attach began a warm read and `None` otherwise. A committed warm load restored
    /// the named slot and the predecessor suffix blocks from the units in `layout`.
    pub fn warm_layout(&self) -> Option<Layout> {
        self.metadata.warm_layout
    }

    pub(super) fn warm_step(&mut self) {
        self.warm_stage_step();
        self.record_helper_peaks();
    }

    /// Installs a pool under `limits` and the next attempt tag, after the report took the peaks of the pool it
    /// replaces, which drops; a failed start keeps the current pool.
    pub(super) fn start_helpers(
        &mut self,
        limits: super::helpers::RecoveryLimits,
    ) -> std::io::Result<()> {
        self.record_helper_peaks();
        self.metadata.attempts += 1;
        let helpers = super::helpers::Helpers::start(limits, self.metadata.attempts)?;
        self.metadata.helpers = Some(helpers);
        Ok(())
    }

    /// Folds the current pool's high-water into the report's helper peaks, so a reservation of any stage counts.
    pub(super) fn record_helper_peaks(&mut self) {
        if let Some((jobs, held)) =
            (self.metadata.helpers.as_ref()).map(super::helpers::Helpers::peak)
        {
            self.recovery.record_peaks((jobs, held.input, held.output));
        }
    }

    fn warm_stage_step(&mut self) {
        if self.metadata.reading.is_some() {
            self.poll_helpers();
            return self.read_step();
        }
        let Some(stage) = self.metadata.warm.as_ref().map(|warm| warm.stage) else {
            return;
        };
        match stage {
            Stage::Tally => {
                self.dispatch_tallies();
                self.poll_helpers();
            }
            Stage::Convert => {
                self.dispatch_conversions();
                self.poll_helpers();
            }
            Stage::Mark => self.mark(),
            Stage::Hold => self.hold(),
            Stage::Install => self.install(),
            Stage::Order => self.order(),
            Stage::Publish => self.publish(),
            Stage::Commit => self.commit(),
            Stage::Done => {}
        }
    }

    fn tail_bound(&self) -> u64 {
        let payload_units = self.descriptor.geometry.payload_units();
        payload_units.min(self.storage.pool().tail_units().bound())
    }

    fn dispatch_tallies(&mut self) {
        let (Some(warm), Some(helpers)) =
            (self.metadata.warm.as_mut(), self.metadata.helpers.as_mut())
        else {
            return;
        };
        let Some(tally) = warm.tally.as_mut() else {
            return;
        };
        while tally.left != 0 && helpers.reserve(Charge::default()) {
            tally.left -= 1;
            let piece = (warm.queued.pop()).expect("the queue ends with the pieces not dispatched");
            let job = Job::Tally(piece, Arc::clone(&tally.pages));
            warm.converting += u32::from(helpers.dispatch(Charge::default(), job));
        }
    }

    /// Adopts one piece's tally; once every piece landed, the conversions follow under the comparison's answer.
    fn tallied(&mut self, piece: (usize, Vec<Chunk>), sum: u128) {
        let Some(warm) = self.metadata.warm.as_mut() else {
            return;
        };
        let Some(tally) = warm.tally.as_mut() else {
            return;
        };
        warm.converting -= 1;
        warm.queued.insert(0, piece);
        tally.sum = tally.sum.wrapping_add(sum);
        if tally.left != 0 || warm.converting != 0 {
            return;
        }
        warm.handed = tally.pages.handed(tally.sum) == tally.handed;
        #[cfg(test)]
        if HANDED_UNCOMPARED.with(std::cell::Cell::get) {
            warm.handed = true;
        }
        (warm.tally, warm.stage) = (None, Stage::Convert);
    }

    fn dispatch_conversions(&mut self) {
        let (record, max_units, local) = (self.storage.record, self.max_units, self.storage.clock);
        let writer = self.authority.session().get();
        let tail_bound = self.tail_bound();
        let places = self.metadata.places.clone();
        let (Some(warm), Some(helpers)) =
            (self.metadata.warm.as_mut(), self.metadata.helpers.as_mut())
        else {
            return;
        };
        while let Some((destination, chunks)) = (!warm.queued.is_empty()
            && helpers.reserve(Charge::default()))
        .then(|| warm.queued.pop())
        .flatten()
        {
            #[cfg(test)]
            if PANIC.with(std::cell::Cell::get) {
                warm.converting += u32::from(helpers.dispatch(Charge::default(), Job::Panic));
                continue;
            }
            let coverage = match warm.queued.is_empty() {
                true => warm.coverage.take(),
                false => warm.coverage.clone(),
            }
            .expect("the attempt holds the coverage until its last queued piece is dispatched");
            let job = Convert {
                destination,
                chunks,
                split: warm.split,
                coverage,
                handed: warm.handed,
                contracts: (warm.contracts, local),
                sample: warm.sample,
                record,
                max_units: u64::from(max_units),
                tail_bound,
                places: places.clone(),
                writer,
            };
            warm.converting +=
                u32::from(helpers.dispatch(Charge::default(), Job::Restore(Box::new(job))));
        }
    }

    /// Adopts one conversion piece; once every piece landed, the marks follow.
    fn converted(&mut self, mut converted: Converted) {
        let short = match converted.uncounted {
            0 => None,
            _ => self.storage.tails_short,
        };
        if let Some(short) = short
            && converted.refusal.is_none()
        {
            self.recovery.warm_short_of_tails(short);
            converted.refuse(LoadRefusal::Memory, None);
        }
        if let Some(refusal) = converted.refusal {
            let (cause, reason) = (converted.cause, converted.reason);
            // The adoption released this job's slot, so the refused output frees on a helper before the pool cancels.
            if let Some(helpers) = self.metadata.helpers.as_mut()
                && helpers.reserve(Charge::default())
            {
                helpers.dispatch(Charge::default(), Job::Free(vec![converted], Vec::new()));
            }
            let MetadataOutcome::Unloadable(refusal) = refusal else {
                return self.end(refusal);
            };
            if !cause.is_some_and(LoadCause::droppable) {
                return self.refuse(refusal, cause, reason);
            }
            let Some(warm) = self.metadata.warm.as_mut() else {
                return;
            };
            warm.converting -= 1;
            warm.deferred.get_or_insert((refusal, cause));
        } else {
            let Some(warm) = self.metadata.warm.as_mut() else {
                return;
            };
            warm.converting -= 1;
            (warm.units, warm.payload) = (
                warm.units + converted.units,
                warm.payload + converted.payload,
            );
            warm.omitted += converted.omitted;
            if converted.uncounted != 0 {
                self.recovery.warm_omits_places(converted.uncounted);
                self.storage.readiness.hold_past_open(true);
            }
            warm.expired += converted.expired;
            warm.converted.push(converted);
        }
        let Some(warm) = self.metadata.warm.as_mut() else {
            return;
        };
        if !warm.queued.is_empty() || warm.converting != 0 {
            return;
        }
        if let Some((refusal, cause)) = warm.deferred.take() {
            return self.refuse(refusal, cause, None);
        }
        warm.stage = Stage::Mark;
        self.recovery.warm_converted(warm.omitted, warm.expired);
    }

    /// `mark` checks for collisions and marks up to `INSTALL_RUN` extents per lane per tick. After all lanes finish
    /// successfully, `warm.overlap` selects between refusal with `LoadRefusal::Overlap` and advancement to
    /// `Stage::Hold`.
    fn mark(&mut self) {
        let (cpus, local) = (self.storage.recovery.cpus, self.storage.clock);
        let reserve = (self.storage.live_pool()).map_or(0, |pool| pool.image.reserve_units);
        let tail_bound = self.tail_bound();
        let shares = tail_bound != 0;
        let places = self.metadata.places.clone();
        let Some(warm) = self.metadata.warm.as_mut() else {
            return;
        };
        let (destinations, lanes, band) = (warm.destinations, warm.split.lanes, warm.split.band);
        let words = warm.split.payload_units.div_ceil(64) as usize;
        let capacity = warm.split.payload_units.saturating_sub(reserve);
        let past = |warm: &Warm| {
            let lasting = (warm.units as u64).saturating_sub(warm.lapsing(&local)) > capacity;
            lasting.then_some(LoadCause::Limit)
        };
        if warm.marks.is_empty() {
            if warm.units as u64 > capacity {
                let cause = past(warm);
                return self.refuse(LoadRefusal::Units, cause, None);
            }
            let mut routed = vec![0; destinations];
            for piece in &warm.converted {
                routed[piece.destination] += piece.placed.len() + piece.late.len();
            }
            // Destination `d` is the `d`th enabled shard, as the attach's plan sets the reader's destinations.
            let index = &warm.routing.1;
            let visible = (index.enabled().iter()).map(|on| index.shards()[on.shard.0].visible);
            if visible.zip(routed).any(|(visible, count)| count > visible) {
                return self.refuse(LoadRefusal::Limits, None, None);
            }
            warm.held = vec![0; if shares { 2 * words } else { words }];
            warm.pairs = vec![Vec::new(); destinations];
            warm.marks.resize_with(lanes, Marks::default);
        }
        let (converted, checked) = (&warm.converted, (&warm.routing, &warm.groups));
        let members = |band: usize| {
            let bands = converted.iter().map(|piece| piece.extents[band].len());
            bands.sum::<usize>()
        };
        let extents = |lane: usize| {
            let tails = if shares { members(lanes + lane) } else { 0 };
            members(lane) + tails
        };
        let pending = |(lane, marks): (usize, &Marks)| {
            lane + marks.grouped * lanes < destinations || marks.marked < extents(lane)
        };
        let busy: Vec<bool> = warm.marks.iter().enumerate().map(pending).collect();
        let mut dealt: Vec<Option<(usize, &mut Pairs)>> = (0..lanes).map(|_| None).collect();
        for (destination, pairs) in warm.pairs.iter_mut().enumerate() {
            let lane = destination % lanes;
            if destination / lanes == warm.marks[lane].grouped {
                dealt[lane] = Some((destination, pairs));
            }
        }
        let (held, tailed) = warm.held.split_at_mut(words);
        let mut bands: Vec<&mut [u64]> = held.chunks_mut(band).collect();
        bands.resize_with(lanes, || &mut []);
        let mut tail_bands: Vec<&mut [u64]> = tailed.chunks_mut(band).collect();
        tail_bands.resize_with(lanes, || &mut []);
        let bands = bands.into_iter().zip(tail_bands);
        let work = warm.marks.iter_mut().zip(bands).zip(dealt);
        let results = spread(
            work.collect(),
            |lane| busy[lane],
            &cpus,
            |lane, ((marks, (words, tailed)), dealt)| {
                let collided = dealt.is_some_and(|dealt| marks.group(converted, checked, dealt));
                let (at, own) = (marks.marked, members(lane));
                let run = (extents(lane) - marks.marked).min(INSTALL_RUN);
                let first = own.saturating_sub(at).min(run);
                let extents = Marks::unmarked(converted, lane, at).take(first);
                let marked = mark(words, lane * band, extents);
                if run > first {
                    let from = (at + first) - own;
                    let tails = Marks::unmarked(converted, lanes + lane, from).take(run - first);
                    mark(tailed, lane * band, tails);
                }
                marks.marked += run;
                (collided, marked)
            },
        );
        let Some(results) = results.into_iter().collect::<Option<Vec<_>>>() else {
            return self.end(MetadataOutcome::MetadataFailed);
        };
        let (collided, marked): (Vec<bool>, Vec<_>) = results.into_iter().unzip();
        let collided = collided.contains(&true);
        #[cfg(test)]
        let collided = collided || COLLIDED.with(std::cell::Cell::get);
        if collided {
            return self.end(MetadataOutcome::Collided);
        }
        warm.overlap |= overlapped(&mut warm.held[..words], marked);
        if warm.marks.iter().enumerate().any(pending) {
            return;
        }
        if shares {
            let slots = warm.split.lane;
            let read =
                |lane: usize, places: &ReadPlaces| places.rest(lane * slots..(lane + 1) * slots);
            let shares = places.iter().flat_map(|places| vec![&**places; lanes]);
            let rest = spread(shares.collect(), |_| true, &cpus, read);
            let Some(rest) = rest.into_iter().collect::<Option<Vec<_>>>() else {
                return self.end(MetadataOutcome::MetadataFailed);
            };
            let places = places.as_deref();
            if let Some(places) = places {
                places.leave(rest.into_iter().flatten());
            }
            let left = places.map_or(&[][..], ReadPlaces::left);
            if left.iter().any(|&unit| unit >= tail_bound) {
                self.storage.readiness.hold_past_open(true);
            }
            let counted = left.iter().copied().filter(|&unit| unit < tail_bound);
            let (overlap, units, left) = hold_tails(warm.held.split_at_mut(words), counted);
            warm.overlap |= overlap;
            warm.units += units;
            warm.left_tails = left;
            if warm.units as u64 > capacity && !warm.overlap {
                let cause = past(warm);
                return self.refuse(LoadRefusal::Units, cause, None);
            }
        }
        if warm.overlap {
            return self.refuse(LoadRefusal::Overlap, Some(LoadCause::Saved), None);
        }
        let left = warm.converted.iter().flat_map(|piece| &piece.left);
        (warm.left, warm.left_units) = hold_left(&mut warm.held[..words], left);
        warm.marks = Vec::new();
        warm.stage = Stage::Hold;
    }

    /// One try-locked pool-gate hold whose readiness read under the hold admits a warm stage's writes, with the pool:
    /// `None` while another holder has the gate, and once the attempt ended, a poisoned gate or a missing pool ending it
    /// `MetadataFailed` and a read other than `Loading` stopping it. Each stage ends its completed or refused hold by
    /// `release` or `poison`, so the access is dropped only by a panic under the hold, and that drop poisons the gate
    /// even in a tick made while its thread already unwinds.
    fn admitted(&mut self) -> Option<(&'s Pool, PoolAccess<'s>)> {
        let storage = self.storage;
        let Some(pool) = storage.live_pool() else {
            self.end(MetadataOutcome::MetadataFailed);
            return None;
        };
        #[cfg(test)]
        if WITHDRAW_BEFORE_GATE.with(std::cell::Cell::get) {
            let _ = storage.withdraw();
        }
        match pool.try_lock_quiet() {
            Err(GateError::Contended) => None,
            Err(GateError::Poisoned) => {
                self.end(MetadataOutcome::MetadataFailed);
                None
            }
            Ok(access) if admits(storage.readiness.state()) => {
                Some((pool, access.poison_on_unwind()))
            }
            Ok(access) => {
                access.release();
                self.stop();
                None
            }
        }
    }

    /// The hold that rebuilds the allocator over a pristine pool with the extents of the restored and of the omitted
    /// entries held.
    fn hold(&mut self) {
        let places = self.metadata.places.clone();
        let Some((pool, mut access)) = self.admitted() else {
            return;
        };
        let Some(warm) = self.metadata.warm.as_mut() else {
            return access.release();
        };
        #[cfg(test)]
        let skipped = HOLD_SKIPS_RESTORE.with(std::cell::Cell::get);
        #[cfg(not(test))]
        let skipped = false;
        let mut tables = access.tables();
        let units = warm.units + warm.left_units as usize + warm.left_tails as usize;
        let restored = tables.pristine()
            && (skipped
                || tables.restore_runs(
                    runs(&warm.held, warm.split.payload_units),
                    (units, warm.payload),
                ));
        if skipped {
            (warm.left, warm.left_units) = (Vec::new(), 0);
        } else if let (true, Some(places)) = (restored, &places) {
            let tailed = &warm.held[warm.split.payload_units.div_ceil(64) as usize..];
            let marked = |unit: u64| {
                let word = tailed.get((unit / 64) as usize);
                word.is_some_and(|word| word >> (unit % 64) & 1 == 1)
            };
            for &unit in places.left().iter().filter(|&&unit| marked(unit)) {
                pool.tail_units().omit(unit);
            }
        }
        if restored {
            // ENDED-HOLDS: from here to the commit the storage keeps every slot this attempt installs, so its close
            // service leaves their pairs mapped.
            pool.hold_warm();
            let mut left =
                (self.storage.left.lock()).unwrap_or_else(std::sync::PoisonError::into_inner);
            (left.runs, left.units) = (std::mem::take(&mut warm.left), warm.left_units);
            let pieces = || {
                (warm.converted.iter())
                    .flat_map(|piece| [(piece, &piece.placed), (piece, &piece.late)])
            };
            let readings = pieces().flat_map(|(piece, placed)| {
                (placed.iter()).map(|placed| placed.entry(&piece.chunks).expiry().reading())
            });
            let members = pieces().map(|(_, placed)| placed.len()).sum();
            let clock = pool.insert_step.load(std::sync::atomic::Ordering::Relaxed);
            warm.readings.sample(readings, members, clock);
        }
        access.release();
        if !restored {
            return self.end(MetadataOutcome::MetadataFailed);
        }
        self.recovery.record_held_units(warm.units as u64);
        warm.held = Vec::new();
        warm.stage = Stage::Install;
    }

    /// One hold of the pool gate returns runs that the load left out, up to [`RETURN_BATCH`] from one piece
    /// between clock checks. The hold ends once the list is empty, at its first clock check [`RETURN_HOLD_NS`]
    /// nanoseconds or more after the initial check, or after any batch for which either clock reading is `None`.
    /// A list within one batch returns whole. `return_left` keeps the last piece emptied during the hold and takes
    /// the outer list when all runs have returned.
    pub(crate) fn return_left(&mut self) {
        let storage = self.storage;
        self.returning = false;
        let Some((pool, access)) = storage
            .live_pool()
            .and_then(|pool| Some((pool, pool.lock()?)))
        else {
            return;
        };
        let mut access = access.poison_on_unwind();
        pool.tail_units().confirm();
        let mut left = (storage.left.lock()).unwrap_or_else(std::sync::PoisonError::into_inner);
        let mut tables = access.tables();
        let mut extents = tables.extents();
        #[cfg(not(test))]
        let batch = RETURN_BATCH;
        #[cfg(test)]
        let batch = RETURNS.get();
        let long =
            left.runs.len() > 1 || left.runs.first().is_some_and(|piece| piece.len() > batch);
        let began = long.then(|| storage.platform.now_ticks()).flatten();
        let (mut returned, mut emptied) = (0, None);
        while let Some(piece) = left.runs.last_mut() {
            let first = piece.len().saturating_sub(batch);
            for (start, end) in piece.drain(first..) {
                let mut low = start;
                while low < end {
                    let len = (end - low).min(u64::from(LOCATOR_LEN_LIMIT - 1));
                    let locator = ExtentLocator::new(low, len as u32)
                        .expect("a run of a load's extents lies inside the payload");
                    release_extent(&mut extents, locator, HeldPhase::Reserved, 0);
                    low += len;
                }
                returned += end - start;
            }
            if piece.is_empty() {
                emptied = left.runs.pop();
            }
            let spent = || {
                let began = began?;
                Some(storage.platform.now_ticks()?.saturating_sub(began))
            };
            if left.runs.is_empty() || spent().is_none_or(|spent| spent >= RETURN_HOLD_NS) {
                break;
            }
        }
        left.units -= returned;
        self.returning = !left.runs.is_empty();
        let list = match self.returning {
            true => Vec::new(),
            false => std::mem::take(&mut left.runs),
        };
        drop(left);
        tables.bound_runs();
        if returned > 0 {
            pool.note_room();
        }
        access.release();
        drop((emptied, list));
    }

    pub(super) fn left_units(&self) -> u64 {
        let left = (self.storage.left.lock()).unwrap_or_else(std::sync::PoisonError::into_inner);
        left.units
    }

    /// Tests use `lay_left` to model `count` one-unit runs awaiting return after a warm load.
    #[cfg(test)]
    pub(crate) fn lay_left(&mut self, count: u32, piece: usize) {
        let pool = self.storage.live_pool().unwrap();
        let mut access = pool.lock().unwrap();
        let mut tables = access.tables();
        let mut extents = tables.extents();
        let mut budget = super::super::budget::WorkBudget::new(1 << 24);
        let mut left = self.storage.left.lock().unwrap();
        for _ in 0..count {
            let locator = (extents.reserve(1, 0, pool.image.extent_bound, &mut budget)).unwrap();
            let run = (locator.start_unit(), locator.start_unit() + 1);
            match left.runs.last_mut() {
                Some(last) if last.len() < piece => last.push(run),
                _ => {
                    let mut last = Vec::with_capacity(piece);
                    last.push(run);
                    left.runs.push(last);
                }
            }
        }
        left.units += u64::from(count);
        drop(left);
        access.release();
        self.returning = true;
    }

    /// One hold that installs at most [`INSTALL_RUN`] restored entries per lane, each lane that has an entry to
    /// install on its own worker over its slot range, merging its pieces' runs by slot ([`install_merged`]), with the
    /// capture lock held, then folds the lanes' shared effects and publishes the deadline bound before it releases the
    /// gate. When a share panics or the OS refuses to start a worker, the holder poisons the gate and the attempt ends
    /// `MetadataFailed`; each capture visit takes the pool gate, so the poisoned gate keeps every one from reading the
    /// unfolded membership words. A fold that panics poisons capture serialization before the panic leaves, also in a
    /// tick made while its thread already unwinds.
    fn install(&mut self) {
        let places = self.metadata.places.clone();
        let (cpus, writer) = (self.storage.recovery.cpus, self.authority.session().get());
        let Some((pool, mut access)) = self.admitted() else {
            return;
        };
        let Some(warm) = self.metadata.warm.as_mut() else {
            return access.release();
        };
        let mut capture = match pool.capture_lock_counted() {
            Ok(capture) => capture,
            Err(GateError::Contended) => return access.release(),
            Err(GateError::Poisoned) => {
                access.release();
                return self.end(MetadataOutcome::MetadataFailed);
            }
        };
        // A pass started before the attach took a `t0` below every restored slot's step, so its cut names none of them.
        capture.abandon();
        pool.replaced();
        // The restored membership is recoverable from the named checkpoint and the suffixes over it, so every change
        // to it is recorded in the tenure's suffix or refused.
        capture.suffix.require();
        pool.suffix_wake(&capture.suffix);
        let split = warm.split;
        let runs: Vec<Vec<&[Placed]>> = (0..split.lanes)
            .map(|lane| lane_runs(&warm.converted, &warm.merges[lane], split, lane))
            .collect();
        let chunks: Vec<&[Chunk]> = (warm.converted.iter())
            .map(|converted| &converted.chunks[..])
            .collect();
        let pending = |runs: &[&[Placed]]| runs.iter().map(|run| run.len()).sum::<usize>();
        let reserve: Vec<u64> = (runs.iter())
            .map(|runs| pending(runs).min(INSTALL_RUN) as u64)
            .collect();
        let clock = pool.insert_step.load(std::sync::atomic::Ordering::Relaxed);
        if clock.checked_add(reserve.iter().sum()).is_none() {
            drop(capture);
            access.release();
            return self.refuse(LoadRefusal::Slot, None, None);
        }
        let mut tables = access.tables();
        let by_place = tables.places() != 0;
        let ranks = (!by_place).then_some(&warm.readings);
        let lanes = tables.lanes(pool, &capture, split.lane, &reserve, ranks);
        let bounds = warm.merges.iter().map(|merge| merge.bound);
        let work = lanes.zip(runs.iter().cloned()).zip(bounds);
        let busy = |lane: usize| reserve[lane] > 0;
        let tails = (pool.tail_units(), pool.tail_places());
        let places = places.as_deref();
        let installed = spread(
            work.collect(),
            busy,
            &cpus,
            |_, ((lane, mut runs), bound)| {
                let (fold, refusal, bound) =
                    install_merged((lane, tails, places), (&mut runs, &chunks), bound, writer);
                (fold, refusal, (bound, runs))
            },
        );
        let Some(installed) = installed.into_iter().collect::<Option<Vec<_>>>() else {
            // A share panicked or its worker never started; the lanes that ran left tables no fold completed.
            drop(capture);
            access.poison();
            return self.end(MetadataOutcome::MetadataFailed);
        };
        let mut folds = Vec::with_capacity(installed.len());
        let (mut refusals, mut places) = (Vec::new(), Vec::with_capacity(installed.len()));
        let mut spent = true;
        for ((fold, refusal, (bound, left)), runs) in installed.into_iter().zip(&runs) {
            folds.push(fold);
            refusals.extend(refusal);
            spent &= left.iter().all(|run| run.is_empty());
            let taken = runs
                .iter()
                .zip(left)
                .map(|(run, left)| run.len() - left.len());
            places.push((bound, taken.collect::<Vec<_>>()));
        }
        let installed: usize = folds.iter().map(|fold| fold.installed).sum();
        // A panic in the fold found the tables malformed, and the fold's unwind poisons the capture, also in a tick
        // made while its thread already unwinds.
        let walk = PoisonOnUnwind(&mut capture);
        let ranks = (!by_place).then_some(&mut warm.readings);
        let folded = tables.fold_lanes(pool, walk.0, folds, ranks);
        walk.returned();
        if folded {
            pool.publish_deadline_bound(tables.state.earliest_deadline);
        }
        drop(capture);
        access.release();
        warm.installed += installed as u64;
        for (merge, (bound, taken)) in warm.merges.iter_mut().zip(places) {
            merge.bound = bound;
            for (at, taken) in merge.taken.iter_mut().zip(taken) {
                *at += taken;
            }
        }
        if let Some(refusal) = refusals.into_iter().next() {
            return match refusal {
                RestoreRefusal::NotFree => self.refuse(LoadRefusal::Slot, None, None),
                RestoreRefusal::TailRows => {
                    self.refuse(LoadRefusal::Overlap, Some(LoadCause::Saved), None);
                }
                RestoreRefusal::Session => self.end(MetadataOutcome::MetadataFailed),
            };
        }
        if spent {
            warm.stage = Stage::Order;
            if !by_place {
                self.order();
            }
        }
    }

    /// One step of the order by place: over the whole list on a single-place volume, and inside the next parts of one
    /// age on another, whose lanes each sort a share of them.
    fn order(&mut self) {
        let cpus = self.storage.recovery.cpus;
        let Some((pool, mut access)) = self.admitted() else {
            return;
        };
        let Some(warm) = self.metadata.warm.as_mut() else {
            return access.release();
        };
        let mut tables = access.tables();
        let ordered = match tables.places() {
            #[cfg(test)]
            0 if UNPLACED.get() => Ordered::Whole,
            0 => {
                let step = (ORDER_RUN, warm.split.lanes);
                tables.order_parts(&mut warm.readings, step, |lists, dealt| {
                    // The owner's thread takes the last share beside the workers, and any share whose worker did not
                    // start: a share writes nothing.
                    let last = dealt.len() - 1;
                    let sorted = spread(
                        dealt.clone(),
                        |share| share < last,
                        &cpus,
                        |_, parts| lists.by_place(parts),
                    );
                    (sorted.into_iter().zip(dealt))
                        .map(|(sorted, parts)| sorted.unwrap_or_else(|| lists.by_place(parts)))
                        .collect()
                })
            }
            _ => tables.order_by_place(pool, &mut warm.walk, ORDER_RUN),
        };
        access.release();
        match ordered {
            Ordered::Paused => {}
            Ordered::Whole => warm.stage = Stage::Publish,
            Ordered::Refused => self.refuse(LoadRefusal::Memory, None, None),
        }
    }

    /// Publishes at most [`INSTALL_RUN`] pairs of each destination into the index, one worker a destination for at
    /// most as many destinations as lanes a tick, each pair under the shard gate its fingerprint routes to; a gate
    /// another holder keeps is tried again within the tick, then left to a later one. Each tick starts one destination
    /// later than the tick before, so a destination waiting on a gate keeps no other from a worker. A worker reads
    /// the readiness word before every [`PUBLISH_RUN`] pairs.
    fn publish(&mut self) {
        let (storage, cpus) = (self.storage, self.storage.recovery.cpus);
        let Some(warm) = self.metadata.warm.as_mut() else {
            return;
        };
        let (count, first) = (warm.pairs.len(), warm.turns);
        warm.turns += 1;
        let pending = (0..count)
            .map(|k| (first + k) % count)
            .filter(|&destination| warm.published[destination] < warm.pairs[destination].len())
            .take(warm.split.lanes);
        let (destinations, work): (Vec<usize>, Vec<_>) = pending
            .map(|destination| {
                let (pairs, at) = (&warm.pairs[destination], warm.published[destination]);
                (destination, &pairs[at..pairs.len().min(at + INSTALL_RUN)])
            })
            .unzip();
        // Every destination a tick takes has pairs left, so each share holds work.
        let published = spread(
            work,
            |_| true,
            &cpus,
            |_, pairs| {
                let (mut at, mut tries) = (0, 0);
                while at < pairs.len() {
                    if !admits(storage.readiness.state()) {
                        return Err(None);
                    }
                    let end = pairs.len().min(at + PUBLISH_RUN);
                    let budget = &mut WorkBudget::new(usize::MAX);
                    match publish_restored(storage, &pairs[at..end], budget) {
                        Ok(()) => at = end,
                        Err((published, PublishError::Contended)) if tries < 64 => {
                            (at, tries) = (at + published, tries + 1);
                            std::thread::yield_now();
                        }
                        Err((published, PublishError::Contended)) => return Ok(at + published),
                        Err((_, error)) => return Err(Some(error)),
                    }
                }
                Ok(at)
            },
        );
        // A failure in any worker ends the attempt, whichever worker saw a withdrawal.
        if (published.iter()).any(|result| matches!(result, None | Some(Err(Some(_))))) {
            return self.end(MetadataOutcome::MetadataFailed);
        }
        for (destination, result) in destinations.into_iter().zip(published) {
            match result {
                Some(Ok(published)) => warm.published[destination] += published,
                _ => return self.stop(),
            }
        }
        let spent = (warm.pairs.iter().zip(&warm.published)).all(|(pairs, at)| *at == pairs.len());
        if spent {
            warm.stage = Stage::Commit;
        }
    }

    /// The readiness commit: `LoadComplete` applied while the pool gate is held, after which the volume opens under
    /// the tenure's session and the helpers free each piece's consumed chunks and places and each destination's pairs.
    fn commit(&mut self) {
        let (storage, session) = (self.storage, self.authority.session().get());
        let Some((pool, mut access)) = self.admitted() else {
            return;
        };
        let Some(warm) = self.metadata.warm.as_mut() else {
            return access.release();
        };
        // An invalidation can retire a published restored slot before the commit, and fills reserve nothing below
        // `Live`, so the resident count is at most the installed count.
        let resident = access.tables().state.ledger.resident;
        debug_assert!(
            resident <= warm.installed as usize,
            "{resident} resident of {} installed",
            warm.installed
        );
        // A withdrawal's compare-and-swap can land after the read under this hold, and the table then keeps `Withheld`.
        #[cfg(test)]
        if WITHDRAW_AT_COMMIT.with(std::cell::Cell::get) {
            let _ = storage.try_withdraw();
        }
        pool.replaced();
        storage.readiness.replace(warm.replacing);
        storage.readiness.hold_fills(true);
        storage.readiness.leave_out(warm.left_units > 0);
        let committed = storage.readiness.apply(Event::LoadComplete) == Ok(State::Loaded);
        if committed {
            if self.recovery.report().warm.slot_version
                == Some(super::super::recovery::checkpoint::PLACED_VERSION)
            {
                pool.tail_units().formed();
            }
            pool.commit_warm();
            pool.list_places();
            let clock = pool.insert_step.load(std::sync::atomic::Ordering::Relaxed);
            storage.sweep_behind_load(clock, warm.installed);
        }
        access.release();
        if !committed {
            return self.stop();
        }
        warm.stage = Stage::Done;
        self.metadata.places = None;
        self.recovery.warm_installed(warm.installed);
        if let Some(touches) = self.touches.as_mut().filter(|_| warm.installed > 0) {
            touches.loaded();
        }
        // No job is live at the commit and the attach keeps the helpers at or below the job limit, so each of the
        // helpers' free jobs reserves; the pieces and pairs a refused reservation leaves are freed here on the owner.
        if let Some(helpers) = self.metadata.helpers.as_mut() {
            let (mut converted, mut pairs) = (
                std::mem::take(&mut warm.converted),
                std::mem::take(&mut warm.pairs),
            );
            let lanes = warm.split.lanes;
            let group = |len: usize| len.div_ceil(lanes).max(1);
            let (pieces, destinations) = (group(converted.len()), group(pairs.len()));
            while !converted.is_empty() || !pairs.is_empty() {
                let rest = (
                    converted.split_off(pieces.min(converted.len())),
                    pairs.split_off(destinations.min(pairs.len())),
                );
                if helpers.reserve(Charge::default()) {
                    helpers.dispatch(Charge::default(), Job::Free(converted, pairs));
                }
                (converted, pairs) = rest;
            }
            helpers.cancel();
        }
        self.open(session);
    }
}

#[cfg(test)]
#[path = "apart_sim_tests.rs"]
mod apart_sim_tests;
#[cfg(any(test, feature = "measure"))]
#[path = "warm_cycle_tests.rs"]
pub(crate) mod cycle_tests;
#[cfg(test)]
#[path = "warm_placed_tests.rs"]
mod placed_tests;
#[cfg(test)]
#[path = "warm_read_tests.rs"]
pub(crate) mod read_tests;
#[cfg(test)]
#[path = "warm_sim_tests.rs"]
pub(crate) mod sim_tests;
#[cfg(test)]
#[path = "suffix_sim_tests.rs"]
mod suffix_sim_tests;
#[cfg(test)]
#[path = "warm_tail_tests.rs"]
mod tail_tests;
#[cfg(test)]
#[path = "warm_tests.rs"]
mod tests;
#[cfg(test)]
#[path = "two_ranges_sim_tests.rs"]
mod two_ranges_sim_tests;
