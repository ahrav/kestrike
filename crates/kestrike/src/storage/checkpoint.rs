//! The store-named checkpoint of one tenure: the possibly-named set a capture must avoid, the staged checkpoint a
//! capture writes, the Publish and Confirm writes on the shard record, and the named-slot reader.
//!
//! Invariants owned by this module:
//!
//! - `PossNamedCoversStore`: [`PossiblyNamed`] holds every slot the store names or an own shard-record write whose
//!   outcome is unknown may name. Submitting a Publish adds its slot. The set shrinks only on the acknowledged success
//!   of an own exact-version write at a version at least the last one a success settled, with no own write submitted
//!   after it still unsucceeded, and then holds only the slot that write committed over. Every own write is an
//!   exact-version compare-and-swap, so no earlier write can commit after that success.
//! - `QuarantineUntilBarrier`: a slot this tenure wrote that leaves the set, and the slot of a staged checkpoint
//!   abandoned after a unit write, is quarantined for the rest of the tenure: an earlier attempt may still land on it,
//!   and no in-tenure barrier ends such attempts. Under the preservation model's END premise the next tenure's start
//!   is that barrier, so [`PossiblyNamed::new`] starts with an empty quarantine, and the slot named at the tenure's
//!   start, which no attempt of this tenure reached, leaves the set free.
//! - `ReservedBeforeWrite`: [`StagedCheckpoint::new`] reserves one slot outside the set and the quarantine for one
//!   stage, and a checkpoint-unit write is admitted only to the reserved slot of its own stage before
//!   that stage's Publish, so no unit of a slot the store may name is written (`SlotNotOverwrittenWhileNamed`).
//! - `UniqueCapture`: a reservation names a `(session, capture)` above every one the set reserved or found named, and
//!   a stage encodes its entries once, so each unit identity `(session, capture, unit)` has one encoding and every
//!   write attempt of a unit carries the bytes the stage retains. The caller reserves under its tenure's session,
//!   `g·2^32 + a`, which a later tenure never reissues, so the identities stay unique across tenures.
//! - Publication (`VerifiedBeforePublish`): [`publish`] compare-and-swaps the stage's checkpoint only after every unit
//!   read back equal to the staged bytes, only under its own pass's proof that every member of its cut still owned
//!   its units or left through a removal the tenure's suffix recorded at or above the cut, a proof naming the
//!   stage's shard, session and capture number and carrying the capture epoch its pass started under, which must
//!   equal the epoch its caller read from the storage, whose cut is at or above the tenure's first suffix LSN,
//!   and only on a value of the stage's
//!   shard showing the tenure's own `(generation, owner, E)` and the `ck` the tenure knows. A stage holds every row
//!   of its cut or is refused, so a published slot names the whole cut. It writes the proof's suffix cut and keeps
//!   every suffix ending above it (`PreserveUnconsolidated`).
//! - `RootNamedByStore`: [`SlotReader`] reads only the slot `ck` names and the delta blocks of the record's ancestry
//!   from its cut, issues reads that each lie inside one window of at most [`READ_LEN`] bytes, the suffix blocks first, keeps
//!   [`READ_DEPTH`] outstanding while that many remain and holds at most [`WINDOWS`] windows until the guard applied
//!   them or the replay took their blocks, and decodes each read as recovery-helper jobs. A unit that
//!   fails its identity or crc check, or that the device could not read, loses only the entries with a row on it (`LossIsFaultLocal`): the load holds
//!   the guard's verdict over the whole entries of the intact units and the suffix's replay over them, beside the
//!   failed and unread units. A caller installs
//!   a load only once no unit or suffix block is unread ([`SlotLoad::installable`]).
//! - The suffix opening ([`open_suffix`]) certifies, reserves and opens only under a layout the storage's attached
//!   volume admits and that passes its floor, over a checkpoint whose slot and unit count fit that layout, the rule
//!   [`SlotReader`] applies to the checkpoint it reads, and over an own recorded suffix no longer than the layout's
//!   delta region. A log that never opened opens only at a suffix that starts at or above the record's floor, so a
//!   replay reads every record the log takes.
//! - `PlacedBeforeReserved`: [`open_suffix`] requests a reservation only at the tenure's log placement, and
//!   `SuffixLog::place` places only a log that never opened. A log the tenure opened keeps its place: after the
//!   tenure's own Publish at its reserved end dropped its suffix from the record, a second opening on that storage
//!   returns `false` at the placement, ahead of the reservation request, preserving the log's state, where the
//!   record's [`suffix_start`] lies at or below `LSN_LIMIT`; past it the opening returns `Spent`, or the error of a
//!   certification write that failed, ahead of the placement. If the caller
//!   then runs [`suffix_step`], the step records the continuation from the cut while the cut lies below the log's
//!   bound. Each [`open_suffix`] reservation starts at the log's placement and ends at or below
//!   `min(floor, start) + J`, the capacity the log takes when it opens over that record's floor.
//! - `RereadFirst`: [`SlotReader`] issues decode-requested rereads ([`Reread`]) before its next new read. A slot reread preserves the held-window count; a suffix reread holds one additional window until completion. While a suffix reread waits for a free window, the reader keeps it queued and issues the slot rereads queued behind it. The reader issues a single-unit read of a split window ahead of every queued reread, reusing the window of its slot read.

use std::collections::VecDeque;

use crate::failover::records::{Ancestry, Layout, MAX_CHAIN, NamedCheckpoint, ShardRecord, Suffix};
use crate::failover::retire::Target;
use crate::index::KeyHasher;
use crate::net::ownership::{Shard, session_of};

use super::IO_UNIT;
use super::device::{BlockWrite, DeviceRange};
use super::ledger::EngineBudget;
use super::record::Crc32c;
use super::recovery::LoadLimits;
use super::recovery::checkpoint::{
    Alone, Counted, Members, encode_counted, placed_rows_decode, stated_version,
};
pub use super::recovery::checkpoint::{
    Checkpoint, Chunk, Cut, Damage, Done, EncodeRefusal, Loaded, ROW_LEN, ReadEnd, Reread,
    SlotDecode, SlotLoad, UNIT_LEN, UnitDamage, Units, Work, encode, key, rows, run, units,
};
use super::recovery::delta::blocks as delta_blocks;
pub use super::recovery::delta::removals_written_a_block;
use super::recovery::delta_replay::{region_end, replayed};
use super::recovery::held::Bound;
pub use super::recovery::suffix::SuffixLimits;
use super::recovery::suffix::widest_span;
use super::recovery::{CaptureEntry, CaptureError};
pub use super::recovery::{CaptureEpoch, CutIntact};
use super::store::{Client, Read, Store, StoreError, Version, WatermarkLog};
use super::tail_page::ReadPlaces;
pub use super::volume::PlacementRefusal;
use super::volume::place;

/// The most bytes of one slot or suffix read, and the alignment of the window each read lies in.
pub const READ_LEN: u64 = 256 * 1024;

/// Slot and suffix reads, counted together, that a reader keeps outstanding while that many remain.
pub const READ_DEPTH: usize = 16;

/// An own shard-record write the set tracks until a later success settles it.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct Submitted(u64);

#[derive(Debug, Clone, Copy)]
struct Pending {
    id: u64,
    slot: Option<u32>,
    succeeded: bool,
}

/// The slots the store may name as one tenure knows them: the named slot and the slot of every own write whose
/// outcome has not been settled by a later success, beside the recorded layout that maps a slot to its prefix units,
/// the quarantined slots, and the one slot reserved for a staged checkpoint. The tenure holds one set and passes it
/// by reference, so every unit admission reads the set every Publish updates.
#[derive(Debug)]
pub struct PossiblyNamed {
    tenure: (Shard, u64),
    layout: Layout,
    named: Option<u32>,
    pending: Vec<Pending>,
    next: u64,
    /// The version of the success that last settled the set.
    settled: Option<Version>,
    /// Each slot at most once, so at most `layout.slots` entries.
    quarantined: Vec<u32>,
    reserved: Option<(u32, Checkpoint)>,
    /// The highest `(session, capture)` the set reserved or found named.
    highest: Option<(u64, u32)>,
    /// The slot named at the tenure's start while it stays in the set.
    fenced: Option<u32>,
    drains: bool,
    strayed: bool,
}

/// What a stage's unit commands read of a set: the layout they write under and whether the stage may write. A suffix
/// step that takes the set leaves this copy behind, and the copy stands until the set returns: of what it holds the
/// step changes the stray mark alone, which the owner thread reads for itself ([`stray`](Self::stray)). The
/// reservation names its capture, and a set reserves no capture twice, so an equal reservation is the same one.
///
/// RESERVED-APART: a reserved slot lies outside the set. A step's write names the checkpoint of its read and moves
/// only slots that the set held, so it neither names nor quarantines the reserved slot.
#[derive(Debug, Clone, Copy)]
pub struct UnitTerms {
    layout: Layout,
    reserved: Option<(u32, Checkpoint)>,
    /// The reserved slot is quarantined, so only a set that reuses its quarantine admits it.
    quarantined: bool,
    reuses: bool,
}

impl UnitTerms {
    pub(crate) fn layout(&self) -> &Layout {
        &self.layout
    }

    pub(crate) fn stray(&mut self) {
        self.reuses = false;
    }

    /// Whether a checkpoint-unit write of `staged` is admitted: the reservation is of its slot and checkpoint.
    pub(crate) fn admits(&self, staged: &StagedCheckpoint) -> bool {
        self.reserved == Some((staged.slot, staged.checkpoint))
            && (self.reuses || !self.quarantined)
    }
}

impl From<&PossiblyNamed> for UnitTerms {
    fn from(set: &PossiblyNamed) -> Self {
        let quarantined = |(slot, _): (u32, Checkpoint)| set.quarantined.contains(&slot);
        Self {
            layout: set.layout,
            reserved: set.reserved,
            quarantined: set.reserved.is_some_and(quarantined),
            reuses: set.reuses(),
        }
    }
}

/// Why [`StagedCheckpoint::new`] reserved no slot. A refusal changes nothing.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum ReserveRefusal {
    /// The layout fails its floor, the cut's rows exceed the layout's `N_max` rows per slot, or every slot is
    /// possibly named or quarantined.
    Placement(PlacementRefusal),
    /// The checkpoint's `(session, capture)` is at or below one the set reserved or found named.
    Capture,
    /// Another staged checkpoint holds the reservation.
    Busy,
    /// The checkpoint names another shard or session than the set's tenure.
    Tenure,
}

impl PossiblyNamed {
    /// The set at a tenure's start under the volume's recorded `layout`, holding the slot `named` names, with no
    /// slot quarantined.
    /// The caller builds it from the value an own shard-record write committed at or after the fencing boundary:
    /// that success moved the record's version, so no write of an earlier tenure can commit a Publish after it.
    pub fn new(tenure: (Shard, u64), layout: Layout, named: Option<NamedCheckpoint>) -> Self {
        Self {
            tenure,
            layout,
            named: named.map(|ck| ck.slot),
            pending: Vec::new(),
            next: 0,
            settled: None,
            quarantined: Vec::new(),
            reserved: None,
            highest: named.map(|ck| (ck.session, ck.capture)),
            fenced: named.map(|ck| ck.slot),
            drains: false,
            strayed: false,
        }
    }

    pub fn drained(mut self, drains: bool) -> Self {
        self.drains = drains;
        self
    }

    pub fn stray(&mut self) {
        self.strayed = true;
    }

    pub fn reuses(&self) -> bool {
        self.drains && !self.strayed
    }

    fn holds(&self, record: &ShardRecord, own: Target) -> bool {
        self.of_tenure(record) && Target::of(record) == own
    }

    fn of_tenure(&self, record: &ShardRecord) -> bool {
        let session = session_of(
            record.generation.get() as u32,
            record.attempts.saturating_mul(2),
        );
        record.shard == self.tenure.0 && record.attempts > 0 && session == self.tenure.1
    }

    pub fn layout(&self) -> &Layout {
        &self.layout
    }

    pub fn contains(&self, slot: u32) -> bool {
        self.named == Some(slot) || self.pending.iter().any(|p| p.slot == Some(slot))
    }

    /// The slots of the set, the named slot first.
    pub fn slots(&self) -> Vec<u32> {
        let mut slots: Vec<u32> = self.named.into_iter().collect();
        for slot in self.pending.iter().filter_map(|p| p.slot) {
            if !slots.contains(&slot) {
                slots.push(slot);
            }
        }
        slots
    }

    pub fn quarantined(&self) -> &[u32] {
        &self.quarantined
    }

    /// The slots the set holds quarantined or names for an own write no success settled, and the layout's slots.
    pub fn unresolved(&self) -> (u64, u64) {
        let unsettled = self.pending.iter().filter_map(|p| p.slot);
        let mut slots: Vec<u32> = unsettled.filter(|&slot| self.named != Some(slot)).collect();
        if !self.reuses() {
            let left = |slot: &&u32| !self.contains(**slot);
            slots.extend(self.quarantined.iter().filter(left));
        }
        slots.sort_unstable();
        slots.dedup();
        (slots.len() as u64, u64::from(self.layout.slots))
    }

    /// The own writes the set holds pending, at most one unsucceeded write per slot and one naming no checkpoint.
    #[cfg(test)]
    pub(crate) fn pending_count(&self) -> usize {
        self.pending.len()
    }

    /// The slots no new reservation may take: the set and the quarantine.
    fn unavailable(&self) -> Vec<u32> {
        let mut slots = self.slots();
        if !self.reuses() {
            slots.extend(&self.quarantined);
        }
        slots
    }

    /// The slot a reservation would take now, or `None` while a stage holds the reservation, when the layout fails
    /// its floor, or when every slot is possibly named or quarantined. A capture start takes `free_slot().is_some()`
    /// as its `checkpoint_slot_free` and refuses `CaptureError::NoFreeCheckpointSlot` on `false`; a settling success
    /// before the pass's reservation may still quarantine that slot, so the start's check is a hint and
    /// [`StagedCheckpoint::new`] decides.
    pub fn free_slot(&self) -> Option<u32> {
        self.reserved
            .is_none()
            .then(|| place(&self.layout, &self.unavailable(), 0).ok())
            .flatten()
    }

    pub fn spare_slot(&self) -> bool {
        self.free_slot().is_some_and(|first| {
            let mut taken = self.unavailable();
            taken.push(first);
            place(&self.layout, &taken, 0).is_ok()
        })
    }

    /// The slot a reservation of checkpoint `ck` for a cut of `rows` extent rows would take.
    ///
    /// # Errors
    ///
    /// `Busy`, then `Capture`, then `Placement`.
    fn placement(&self, ck: Checkpoint, rows: u64) -> Result<u32, ReserveRefusal> {
        if (ck.shard, ck.session) != self.tenure {
            return Err(ReserveRefusal::Tenure);
        }
        if self.reserved.is_some() {
            return Err(ReserveRefusal::Busy);
        }
        #[cfg(test)]
        if planted(Plant::CaptureReuse) {
            return place(&self.layout, &self.unavailable(), rows)
                .map_err(ReserveRefusal::Placement);
        }
        if self
            .highest
            .is_some_and(|highest| (ck.session, ck.capture) <= highest)
        {
            return Err(ReserveRefusal::Capture);
        }
        place(&self.layout, &self.unavailable(), rows).map_err(ReserveRefusal::Placement)
    }

    /// Reserves the lowest free slot for checkpoint `ck` of a cut of `rows` extent rows and raises the highest
    /// `(session, capture)` to `ck`'s.
    ///
    /// # Errors
    ///
    /// As [`placement`](Self::placement); each leaves the set unchanged.
    #[cfg(test)]
    fn reserve(&mut self, ck: Checkpoint, rows: u64) -> Result<u32, ReserveRefusal> {
        let slot = self.placement(ck, rows)?;
        self.commit(slot, ck);
        Ok(slot)
    }

    fn commit(&mut self, slot: u32, ck: Checkpoint) {
        self.reserved = Some((slot, ck));
        self.highest = Some((ck.session, ck.capture));
    }

    /// Reserves the lowest free slot for the stage of checkpoint `ck` over `cut` and raises the highest
    /// `(session, capture)` to `ck`'s. The thread that holds the set reserves; [`StagedCheckpoint::encode`] then
    /// builds the stage from the reservation and the same cut with no access to the set, so the encode may run on
    /// another thread while the set stays with its holder.
    ///
    /// # Errors
    ///
    /// As `placement`; each leaves the set unchanged.
    pub fn reserve_stage(
        &mut self,
        ck: Checkpoint,
        cut: &Cut,
    ) -> Result<Reservation, ReserveRefusal> {
        let rows = cut.counted().rows;
        let slot = self.placement(ck, rows)?;
        self.commit(slot, ck);
        Ok(Reservation {
            checkpoint: ck,
            slot,
            slot_units: self.layout.slot_units,
            rows,
        })
    }

    /// Ends `reservation`, whose stage was never built, when the set holds it: no unit write reached the slot, so
    /// it goes free.
    pub fn release(&mut self, reservation: Reservation) {
        if self.reserved == Some((reservation.slot, reservation.checkpoint)) {
            self.reserved = None;
        }
    }

    /// [`UnitTerms::admits`] of the set as it stands.
    pub fn admits(&self, staged: &StagedCheckpoint) -> bool {
        UnitTerms::from(self).admits(staged)
    }

    fn holds_stage(&self, staged: &StagedCheckpoint) -> bool {
        self.reserved == Some((staged.slot, staged.checkpoint))
    }

    fn quarantine(&mut self, slot: u32) {
        if !self.quarantined.contains(&slot) {
            self.quarantined.push(slot);
        }
    }

    /// Quarantines each slot of `before` that the set no longer holds, except the slot named at the tenure's start,
    /// which goes free.
    fn quarantine_left(&mut self, before: &[u32]) {
        for &slot in before {
            if self.contains(slot) {
                continue;
            }
            if self.fenced == Some(slot) {
                self.fenced = None;
            } else {
                self.quarantine(slot);
            }
        }
    }

    /// Ends `staged`'s reservation as its Publish is submitted; the Publish enters the slot into the set. A retry of a
    /// stage whose first Publish already ended its reservation leaves a later stage's reservation in place.
    fn consume(&mut self, staged: &StagedCheckpoint) {
        if self.holds_stage(staged) {
            self.reserved = None;
        }
    }

    /// Ends `staged`'s reservation when the set holds it, quarantining its slot when a unit write exposed it.
    fn release_stage(&mut self, staged: &StagedCheckpoint) {
        if self.holds_stage(staged) {
            self.reserved = None;
            if staged.exposed {
                self.quarantine(staged.slot);
            }
            self.strayed |= staged.out;
        }
    }

    /// Records an own shard-record write naming `slot`, or naming no checkpoint when `None`, before it is sent.
    pub(crate) fn submit(&mut self, slot: Option<u32>) -> Submitted {
        let id = self.next;
        self.next += 1;
        self.pending.push(Pending {
            id,
            slot,
            succeeded: false,
        });
        Submitted(id)
    }

    /// Removes `write`, which the client refused before sending any request, so it can never commit, and quarantines
    /// its slot when the set no longer holds it: the stage that wrote the slot may have left attempts on it.
    fn abandon(&mut self, write: Submitted) {
        let before = self.slots();
        self.pending.retain(|p| p.id != write.0);
        self.quarantine_left(&before);
    }

    /// Takes `write`, sent with its outcome unsettled, as superseding every earlier unsucceeded write of its slot: a
    /// success settles the set only when its version is at least the last settled one and no unsucceeded write
    /// follows it, and `write` follows each of them, so the set keeps one pending entry per slot.
    fn sent(&mut self, write: Submitted) {
        let Some(slot) = self
            .pending
            .iter()
            .find(|p| p.id == write.0)
            .map(|p| p.slot)
        else {
            return;
        };
        self.pending
            .retain(|p| p.id >= write.0 || p.succeeded || p.slot != slot);
    }

    /// Takes the acknowledged success of `write`, which committed a record naming `named` at `version`. When
    /// `version` is at least the last settled one and every own write that has not succeeded was submitted before
    /// `write`, the set becomes `named` alone and every slot it dropped is quarantined; otherwise `write` is marked
    /// succeeded and the set keeps its slots.
    fn succeeded(&mut self, write: Submitted, named: Option<NamedCheckpoint>, version: Version) {
        let Some(at) = self.pending.iter().position(|p| p.id == write.0) else {
            return;
        };
        let newest = self.settled.is_none_or(|settled| version >= settled);
        let settles = newest
            && self
                .pending
                .iter()
                .all(|p| p.id == write.0 || p.succeeded || p.id < write.0);
        if settles {
            let before = self.slots();
            self.named = named.map(|ck| ck.slot);
            self.pending.clear();
            self.settled = Some(version);
            self.quarantine_left(&before);
        } else {
            self.pending[at].succeeded = true;
        }
    }
}

/// The bytes the capture budget is charged for each unit buffer a stage or a tenure holds: the buffer, its pointer
/// in the unit list and the unit's verified flag.
pub const PER_UNIT: usize = UNIT_LEN + size_of::<Box<[u8; UNIT_LEN]>>() + size_of::<bool>();

/// One capture's checkpoint from encode to Publish: its units, encoded once and retained so every write attempt of a
/// unit carries the same bytes, the slot reserved for it, and which units read back equal since their last write.
/// [`abandon`](Self::abandon) ends an unpublished stage; a stage dropped unpublished keeps its reservation, and every
/// later reservation of the tenure refuses `Busy`.
#[must_use]
#[derive(Debug)]
pub struct StagedCheckpoint {
    checkpoint: Checkpoint,
    slot: u32,
    units: Vec<Box<[u8; UNIT_LEN]>>,
    write: BlockWrite,
    places: Option<u64>,
    verified: Vec<bool>,
    /// A unit write was staged, so an attempt may land on the slot.
    exposed: bool,
    /// A unit write was staged and the stage has not taken its command's result.
    out: bool,
    /// A Publish of the stage was submitted, which consumed the reservation.
    published: bool,
    version: Option<u32>,
}

/// The slot a possibly-named set reserved for one stage ([`PossiblyNamed::reserve_stage`]), from the reservation
/// until [`StagedCheckpoint::encode`] builds the stage or [`PossiblyNamed::release`] ends it. A reservation dropped
/// without either keeps the set's reservation, and every later reservation of the tenure refuses `Busy`.
#[must_use]
#[derive(Debug)]
pub struct Reservation {
    checkpoint: Checkpoint,
    slot: u32,
    slot_units: u32,
    /// The extent rows of the cut the slot was placed for.
    rows: u64,
}

fn version_of(units: &[Box<[u8; UNIT_LEN]>]) -> Option<u32> {
    units.first().and_then(|unit| stated_version(unit))
}

/// Why [`StagedCheckpoint::new`] staged nothing. A refusal reserves no slot.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum StageRefusal {
    Encode(EncodeRefusal),
    Reserve(ReserveRefusal),
    /// The engine budget cannot hold the encoded units, or the allocator refused them.
    Memory,
}

impl StagedCheckpoint {
    /// Reserves a slot in `possible`'s layout and encodes every row of `entries` into that slot as checkpoint
    /// `checkpoint`.
    ///
    /// # Errors
    ///
    /// `Reserve` when no slot can be reserved, `Memory` when `budget` or the allocator cannot hold the units, `Encode`
    /// when an entry cannot be encoded.
    pub fn new(
        seal: (Crc32c, BlockWrite),
        possible: &mut PossiblyNamed,
        (checkpoint, entries): (Checkpoint, &[CaptureEntry]),
        budget: &EngineBudget,
    ) -> Result<Self, StageRefusal> {
        let counted = Counted::of(entries);
        Self::stage(seal, possible, checkpoint, (entries, counted), budget)
    }

    /// Builds the stage `reservation` holds a slot for from `cut`, the cut the reservation was taken over: checks
    /// the units against `budget` and encodes every row into the buffers of `kept` first, so a tenure's pass reuses
    /// the unit buffers its last pass kept, and into fresh buffers after them. The call reads no possibly-named set.
    ///
    /// The units the stage needs and the kept buffers past them are checked together against `budget`. The kept
    /// buffers past the units the stage needs are freed first when they number more than twice those units, and when
    /// `budget` cannot hold them with the stage. On success `kept` holds the kept buffers the stage did not take;
    /// after a refusal it holds at most the buffers it held before the call.
    ///
    /// # Errors
    ///
    /// `Memory` when `budget` or the allocator cannot hold the units and `Encode` when a member cannot be encoded,
    /// each with the reservation, which the set's holder releases.
    ///
    /// # Panics
    ///
    /// When `cut` holds another row count than the reservation was placed for.
    pub fn encode(
        seal: (Crc32c, BlockWrite),
        reservation: Reservation,
        (cut, kept): (&Cut, &mut Units),
        budget: &EngineBudget,
    ) -> Result<Self, (StageRefusal, Reservation)> {
        let counted = cut.counted();
        assert_eq!(
            counted.rows, reservation.rows,
            "ReservedBeforeWrite: a stage encodes the cut its slot was placed for"
        );
        let Reservation {
            checkpoint,
            slot,
            slot_units,
            ..
        } = reservation;
        match Self::encoded(seal, checkpoint, (cut, counted), (slot_units, budget), kept) {
            Ok((units, verified)) => Ok(Self {
                checkpoint,
                slot,
                write: seal.1,
                version: version_of(&units),
                places: cut.places(),
                verified,
                units,
                exposed: false,
                out: false,
                published: false,
            }),
            Err(refusal) => Err((refusal, reservation)),
        }
    }

    /// The units of `members` as checkpoint `checkpoint` in a slot of `slot_units` units, in the buffers of `kept`
    /// first, checked with the kept buffers against `budget`, and their unverified flags.
    fn encoded<M: Members + ?Sized>(
        seal: (Crc32c, BlockWrite),
        checkpoint: Checkpoint,
        (members, counted): (&M, Counted),
        (slot_units, budget): (u32, &EngineBudget),
        kept: &mut Units,
    ) -> Result<(Units, Vec<bool>), StageRefusal> {
        let needed = usize::try_from(units(counted.rows)).map_err(|_| StageRefusal::Memory)?;
        if kept.len() > needed.saturating_mul(2) {
            kept.truncate(needed);
        }
        // The stage's units and the kept buffers it leaves are held together until the pass ends.
        let fits = |held: usize| {
            let mut scratch = *budget;
            (held.checked_mul(PER_UNIT)).is_some_and(|bytes| scratch.charge(bytes).is_ok())
        };
        if !fits(kept.len().max(needed)) {
            kept.truncate(needed);
            if !fits(needed) {
                return Err(StageRefusal::Memory);
            }
        }
        let units = encode_counted(seal, checkpoint, (members, counted), slot_units, kept)
            .map_err(|refusal| match refusal {
                EncodeRefusal::Memory => StageRefusal::Memory,
                refusal => StageRefusal::Encode(refusal),
            })?;
        let mut verified = Vec::new();
        verified
            .try_reserve_exact(units.len())
            .map_err(|_| StageRefusal::Memory)?;
        verified.resize(units.len(), false);
        Ok((units, verified))
    }

    fn stage<M: Members + ?Sized>(
        seal: (Crc32c, BlockWrite),
        possible: &mut PossiblyNamed,
        checkpoint: Checkpoint,
        (members, counted): (&M, Counted),
        budget: &EngineBudget,
    ) -> Result<Self, StageRefusal> {
        let slot_units = possible.layout.slot_units;
        let slot = possible
            .placement(checkpoint, counted.rows)
            .map_err(StageRefusal::Reserve)?;
        let (units, verified) = Self::encoded(
            seal,
            checkpoint,
            (members, counted),
            (slot_units, budget),
            &mut Vec::new(),
        )?;
        possible.commit(slot, checkpoint);
        Ok(Self {
            checkpoint,
            slot,
            write: seal.1,
            version: version_of(&units),
            places: members.places(),
            verified,
            units,
            exposed: false,
            out: false,
            published: false,
        })
    }

    /// A stage of `units` for `checkpoint` holding a reservation of `slot`, set directly so a test can stage any slot
    /// and capture.
    #[cfg(test)]
    pub(crate) fn reserved_at(
        possible: &mut PossiblyNamed,
        checkpoint: Checkpoint,
        slot: u32,
        units: Vec<Box<[u8; UNIT_LEN]>>,
    ) -> Self {
        let sealed = super::recovery::checkpoint::sectored_key(checkpoint.shard);
        let atomic = key(checkpoint.shard);
        let named = |unit: &[u8; UNIT_LEN]| match &unit[16..24] {
            prefix if prefix == &sealed[..8] => Some(BlockWrite::Sealed),
            prefix if prefix == &atomic[..8] => Some(BlockWrite::Atomic),
            _ => None,
        };
        let first = units.first().and_then(|unit| named(unit));
        for (at, unit) in units.iter().enumerate() {
            assert_eq!(
                named(unit),
                first,
                "unit {at} and unit 0 carry different key prefixes"
            );
        }
        possible.reserved = Some((slot, checkpoint));
        Self {
            checkpoint,
            slot,
            write: first.unwrap_or(BlockWrite::Atomic),
            version: version_of(&units),
            places: None,
            verified: vec![false; units.len()],
            units,
            exposed: false,
            out: false,
            published: false,
        }
    }

    pub fn slot(&self) -> u32 {
        self.slot
    }

    pub(crate) fn block_write(&self) -> BlockWrite {
        self.write
    }

    pub(crate) fn tenure(&self) -> (Shard, u64) {
        (self.checkpoint.shard, self.checkpoint.session)
    }

    /// The units, unit 0 first.
    pub fn units(&self) -> &[Box<[u8; UNIT_LEN]>] {
        &self.units
    }

    /// The checkpoint family version that the stage's encoded unit 0 states.
    pub fn version(&self) -> Option<u32> {
        self.version
    }

    /// The checkpoint a Publish of the stage names.
    pub fn named(&self) -> NamedCheckpoint {
        NamedCheckpoint {
            slot: self.slot,
            session: self.checkpoint.session,
            capture: self.checkpoint.capture,
            units: self.verified.len() as u32,
        }
    }

    /// Records that a write of unit `unit` was staged: the slot is exposed and the unit awaits its read-back.
    pub(crate) fn wrote(&mut self, unit: u32) {
        (self.exposed, self.out) = (true, true);
        self.verified[unit as usize] = false;
    }

    /// Records that the staged unit command returned its result.
    pub(crate) fn returned(&mut self) {
        self.out = false;
    }

    pub(crate) fn read_back(&mut self, (slot, unit): (u32, u32), read: &[u8; UNIT_LEN]) {
        if slot == self.slot
            && let Some(staged) = self.units.get(unit as usize)
        {
            let decodes = |payload| unit == 0 || placed_rows_decode(self.write, read, payload);
            self.verified[unit as usize] = **staged == *read && self.places.is_none_or(decodes);
        }
    }

    /// Whether every unit read back equal since its last write.
    pub fn verified(&self) -> bool {
        self.verified.iter().all(|&verified| verified)
    }

    /// Whether unit `unit` read back equal since its last write; `false` for a unit the stage does not hold.
    pub fn unit_verified(&self, unit: u32) -> bool {
        self.verified.get(unit as usize).copied().unwrap_or(false)
    }

    /// Takes the stage's units, which leaves it none to write, so the caller keeps their buffers for a later encode
    /// or frees them where it chooses.
    pub fn take_units(&mut self) -> Vec<Box<[u8; UNIT_LEN]>> {
        std::mem::take(&mut self.units)
    }

    /// Ends the stage. An unpublished stage releases its reservation: the slot is quarantined once a unit write was
    /// staged and free otherwise. A published stage's slot stays in the set: its own Publish's settling success
    /// leaves it named, and a later settling success or the client's refusal of the Publish before sending
    /// quarantines it.
    pub fn abandon(self, possible: &mut PossiblyNamed) {
        possible.release_stage(&self);
    }
}

/// Why a Publish or Confirm returned no adopted success.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum WriteRefused {
    /// A unit of the staged checkpoint has not read back equal since its last write; a read-back may verify it.
    Unverified,
    /// The stage holds neither the reservation nor, after its first submission, a slot in the set: a later success
    /// or a refusal before sending moved its slot out, and the stage can never publish.
    Superseded,
    /// The capture proof identifies a different shard, session, or pass counter than the stage encodes.
    OtherPass,
    /// The capture proof's epoch differs from the epoch the caller read from the storage: an attach, a restored
    /// install or a load commit replaced the membership between the pass's start and that read, so its cut may omit
    /// live members.
    Replaced,
    /// The read value is of another shard than the stage's checkpoint, or shows another `(generation, owner, E)`.
    Tenure,
    /// The read value names another `ck` than the tenure knows.
    Known,
    /// The proof's cut is below the record's or below the publishing tenure's first suffix LSN, the chain would pass
    /// `MAX_CHAIN` suffixes or a suffix would span more than the region's blocks, a reservation's record names no
    /// checkpoint, or no suffix is of the session a certification names.
    Chain,
    /// The set's layout is not the layout the storage's attached volume writes its checkpoint units and suffix
    /// blocks under (the layout its attach bound, equal in every field, over the storage's metadata units; a
    /// volume whose attach bound none admits none), or it fails its floor ([`Layout::check_floor`]): it holds too
    /// few slots, its slot width is not the width of its entry cap, or its prefix does not hold its slots.
    Layout,
    /// The read record bases no suffix of the tenure: its checkpoint's slot or unit count does not fit the set's
    /// layout, so no warm load reads it, its last suffix is the tenure's own and longer than the layout's delta
    /// region, which a warm load refuses, or a log that never opened would open at an own suffix that starts below
    /// the lowest LSN a replay of the record reads. The first two are refused before any store request. The third
    /// is refused behind the certifications the opening committed, which keep the record's checkpoint, its cut and
    /// each suffix's start and end. A retry of the opening therefore reads a record the same rule refuses, so its
    /// caller stops in place of retrying.
    Manifest,
    /// [`SuffixBounds::admitted_over`] refuses the bounds over the delta region of the set's layout.
    Bounds(BoundsRefusal),
    /// [`open_suffix`] returns `Spent` when [`suffix_start`] equals `LSN_LIMIT + 1`, the tenure's session has an
    /// empty suffix and each certification write of the call committed. A certification write that failed returns
    /// its own error, beside the same decision of the call.
    Spent,
    /// The client returned an error. The write may have committed when the error followed a request: a refusal
    /// before any request leaves the set, and every other error keeps the write's slot in it. A Confirm, a chain
    /// rewrite or a retry that found its stage named, on a read below the version the set last settled at, cannot
    /// commit and entered no slot.
    Store(StoreError),
    /// When `LossWord::is_lost` returns `true` on the lane thread, `Job::Publish` returns `Lost` with `possible` and `staged` unchanged. `Lost` describes only this attempt; an earlier attempt's uncertain outcome remains uncertain.
    Lost,
}

/// Publishes `staged` with an exact-version compare-and-swap on `read`, which must show `own` and the `known`
/// checkpoint. `cut` is the capture's proof that every member of the stage's cut still owned its units or left
/// through a removal the suffix recorded at or above the cut, which the replay from the cut excludes; it must name
/// the stage's shard, session and capture number, and carry `epoch`, the capture epoch of the storage that took it,
/// read by the caller at this call. The first
/// submission consumes the stage's reservation. A retry after an unknown outcome resubmits the same checkpoint while
/// its slot is still in the set; when `read` already names the stage, that outcome committed, and the retry
/// compare-and-swaps `read`'s own value, which settles the set as a Confirm does. The published record's cut is the
/// proof's, and its ancestry keeps every suffix ending above that cut.
///
/// The epoch comparison covers the replacements that ran before the caller read `epoch`, and the request's
/// condition is the record version alone. The caller keeps every attach, restored install and load commit of that
/// storage from running between that read and the settlement of this Publish's write: the store's acknowledged
/// outcome for it, or the acknowledged success of a later own exact-version write, after which it cannot commit. A
/// write whose outcome is unknown stays unsettled when this call returns. A replacement inside that interval lets
/// the write name a cut taken before the replacement, so the checkpoint may omit live members.
///
/// # Errors
///
/// `OtherPass`, `Replaced`, `Unverified`, `Superseded`, `Tenure`, `Known` or `Chain` before any request, or `Store`
/// with the client's error.
pub fn publish<S: Store, L: WatermarkLog>(
    client: &mut Client<S, L>,
    possible: &mut PossiblyNamed,
    read: &Read<ShardRecord>,
    (own, known): (Target, Option<NamedCheckpoint>),
    (cut, epoch): (&CutIntact, CaptureEpoch),
    staged: &mut StagedCheckpoint,
) -> Result<Read<ShardRecord>, WriteRefused> {
    let Checkpoint {
        shard,
        session,
        capture,
    } = staged.checkpoint;
    if (cut.tenure(), cut.counter()) != ((shard, session), capture) {
        return Err(WriteRefused::OtherPass);
    }
    if cut.epoch() != epoch {
        return Err(WriteRefused::Replaced);
    }
    if !staged.verified() {
        return Err(WriteRefused::Unverified);
    }
    if !(possible.admits(staged) || staged.published && possible.contains(staged.slot)) {
        return Err(WriteRefused::Superseded);
    }
    let record = read.value();
    if !possible.holds(record, own)
        || (staged.checkpoint.shard, staged.checkpoint.session) != possible.tenure
    {
        return Err(WriteRefused::Tenure);
    }
    if staged.published && record.checkpoint == Some(staged.named()) {
        return write(client, possible, read, *record);
    }
    if record.checkpoint != known {
        return Err(WriteRefused::Known);
    }
    // A pass whose cut lies below the tenure's first suffix LSN, its own suffix's start or the end of every recorded
    // suffix, sealed its cut before the tenure's log opened: its snapshot already reflects the records a replay from
    // that cut would apply again.
    let first = (record.ancestry.as_slice().iter())
        .find(|suffix| suffix.session == session)
        .map_or_else(|| suffix_start(record), |suffix| suffix.start);
    if cut.cut() < record.cut.max(first) {
        return Err(WriteRefused::Chain);
    }
    let raises = possible.reuses() && cut.cut() > record.cut;
    let mut kept: Vec<Suffix> = record
        .ancestry
        .as_slice()
        .iter()
        .copied()
        .skip_while(|suffix| suffix.end <= cut.cut())
        .collect();
    debug_assert!(
        kept.iter().all(|suffix| suffix.session == session),
        "a Publish keeps an earlier tenure's suffix: cut {} of {kept:?}",
        cut.cut()
    );
    if raises
        && let Some(last) = kept.last_mut()
        && last.session == session
        && last.start < cut.cut()
    {
        last.start = cut.cut();
        last.certified = last.certified.max(last.start);
    }
    let next = ShardRecord {
        checkpoint: Some(staged.named()),
        cut: cut.cut(),
        ancestry: Ancestry::new(&kept).expect("a kept chain is no longer than the record's"),
        ..*record
    };
    possible.consume(staged);
    staged.published = true;
    staged.units = Vec::new();
    write(client, possible, read, next)
}

/// Confirms the tenure with an exact-version compare-and-swap of `read`'s own value, which must show `own`.
///
/// # Errors
///
/// `Tenure` before any request, or `Store` with the client's error.
pub fn confirm<S: Store, L: WatermarkLog>(
    client: &mut Client<S, L>,
    possible: &mut PossiblyNamed,
    read: &Read<ShardRecord>,
    own: Target,
) -> Result<Read<ShardRecord>, WriteRefused> {
    if !possible.holds(read.value(), own) {
        return Err(WriteRefused::Tenure);
    }
    write(client, possible, read, *read.value())
}

/// The first LSN of a new tenure's suffix under `record`: one past every recorded suffix, or the cut with none.
pub fn suffix_start(record: &ShardRecord) -> u64 {
    record
        .ancestry
        .as_slice()
        .last()
        .map_or(record.cut, |last| last.end)
}

/// `suffix_spent` returns `true` when `record` leaves no LSN for a suffix of the tenure of `session`: its last suffix
/// is absent or of another session, and its [`suffix_start`] exceeds `LSN_LIMIT`.
pub fn suffix_spent(record: &ShardRecord, session: u64) -> bool {
    own_last(record, session).is_none() && suffix_start(record) > super::LSN_LIMIT
}

/// The delta blocks `record`'s replay still requires, from its floor to the end of its last suffix, and the `J`
/// blocks of `layout`'s delta region.
pub fn required_history(record: &ShardRecord, layout: &Layout) -> (u64, u64) {
    let required = suffix_start(record).saturating_sub(suffix_floor(record));
    (required, delta_blocks(layout))
}

/// `named_slot` returns the first prefix unit of the slot `named` names under `layout` when `named.slot` is below `layout.slots` and `named.units` lies in `1..=layout.slot_units`, and `None` otherwise.
/// [`SlotReader::with_read_len`] and [`open_suffix`] each refuse a checkpoint for which `named_slot` returns `None`.
/// [`reserve_suffix`] checks checkpoint presence and enforces the layout floor before issuing a request.
fn named_slot(layout: &Layout, named: &NamedCheckpoint) -> Option<u64> {
    let first = layout.prefix_unit(named.slot, 0)?;
    (1..=layout.slot_units)
        .contains(&named.units)
        .then_some(first)
}

/// The floor of `record`'s required history: the lowest LSN its replay reads, the cut or the first suffix's start
/// when higher.
fn suffix_floor(record: &ShardRecord) -> u64 {
    let first = record.ancestry.as_slice().first();
    first.map_or(record.cut, |first| first.start.max(record.cut))
}

/// Whether `record` names a checkpoint or a suffix of another tenure than the one of `session`. A later replay of
/// such a record can rebuild entries that the membership of the tenure of `session` does not count: those the
/// conversion of that tenure's warm load omitted, those of a checkpoint unit that failed its checks at that load,
/// and those of a suffix block that load took for the unflushed tail.
pub(crate) fn inherited(record: &ShardRecord, session: u64) -> bool {
    record
        .checkpoint
        .is_some_and(|named| named.session != session)
        || (record.ancestry.as_slice().iter()).any(|suffix| suffix.session != session)
}

pub(crate) fn certain_end(record: &ShardRecord, session: u64) -> u64 {
    let own = (record.ancestry.as_slice().iter()).find(|suffix| suffix.session == session);
    own.map_or(record.cut, |own| own.certified.max(record.cut))
}

fn own_last(record: &ShardRecord, session: u64) -> Option<Suffix> {
    let last = record.ancestry.as_slice().last().copied();
    last.filter(|last| last.session == session)
}

/// The floor the store names once `committed`, an own write's result, settled `possible` to its checkpoint alone:
/// no write that may still commit names a lower cut. `None` while another slot stays possibly named.
pub fn settled_floor(possible: &PossiblyNamed, committed: &ShardRecord) -> Option<u64> {
    (possible.of_tenure(committed)
        && possible.slots() == Vec::from_iter(committed.checkpoint.map(|ck| ck.slot)))
    .then(|| suffix_floor(committed))
}

/// Records the tenure's suffix `suffix`: raises the reserved end of the last suffix when it is of `suffix.session`,
/// and appends `suffix` otherwise. The store admits an append of the tenure's session that starts at or after every
/// recorded suffix and ends above the cut, and an extension of the current session's last suffix alone. Refuses
/// `Tenure`, or `Chain` for a record naming no checkpoint, which restart and takeover refuse beside a suffix, a
/// suffix of another session than the set's tenure, a chain at its cap or a suffix ending past
/// `min(floor, start) + J`, the appender's capacity over the read record's floor and the region's `J` blocks, before
/// any request.
/// With `certified = Some(end)`, the reservation requires an existing suffix for `suffix.session` and certifies its first such suffix through at least `end` in the same write.
/// Before issuing a request, `reserve_suffix` returns `Layout` if the tenure and checkpoint checks pass but
/// `possible.layout().check_floor()` fails.
///
/// The bound `min(floor, start) + J` takes `J` from `possible.layout()`, and no argument names the storage, so the
/// reservation is private to [`open_suffix`] and [`suffix_step`], which reach it only behind
/// `Storage::admits_layout(possible.layout())`: every reservation a tenure records lies within the delta region of
/// the layout its attach bound, the layout a later replay reads the suffix under.
fn reserve_suffix<S: Store, L: WatermarkLog>(
    client: &mut Client<S, L>,
    possible: &mut PossiblyNamed,
    (read, own): (&Read<ShardRecord>, Target),
    suffix: Suffix,
    certified: Option<u64>,
) -> Result<Read<ShardRecord>, WriteRefused> {
    if !possible.holds(read.value(), own) {
        return Err(WriteRefused::Tenure);
    }
    if read.value().checkpoint.is_none() {
        return Err(WriteRefused::Chain);
    }
    // `reserve_suffix` enforces `SlotReader`'s layout floor before reserving a suffix.
    if possible.layout().check_floor().is_err() {
        return Err(WriteRefused::Layout);
    }
    let region = super::recovery::delta::blocks(possible.layout());
    let (session, floor) = (possible.tenure.1, suffix_floor(read.value()));
    #[cfg(test)]
    let floor = if planted(Plant::Floorless) {
        u64::MAX
    } else {
        floor
    };
    rewrite_chain(client, possible, (read, own), |chain| {
        (suffix.session == session).then_some(())?;
        if let Some(certified) = certified {
            certified_in(chain, (suffix.session, certified))?;
        }
        match chain
            .last_mut()
            .filter(|last| last.session == suffix.session)
        {
            Some(last) => last.end = last.end.max(suffix.end),
            None => chain.push(Suffix {
                certified: suffix.start,
                ..suffix
            }),
        }
        let last = chain.last()?;
        (last.end <= floor.min(last.start).saturating_add(region)).then_some(())
    })
}

/// The reservation with no storage behind it, for a case that records a suffix under the layout of its own set:
/// a fixture's history, or a manifest no checked opening or step records.
#[cfg(test)]
pub(crate) fn reserve_unbound<S: Store, L: WatermarkLog>(
    client: &mut Client<S, L>,
    possible: &mut PossiblyNamed,
    tenure: (&Read<ShardRecord>, Target),
    suffix: Suffix,
) -> Result<Read<ShardRecord>, WriteRefused> {
    reserve_suffix(client, possible, tenure, suffix, None)
}

/// Raises the certified end of the suffix of the set's own session to `certified`, the `durable` of the tenure's own
/// log, so a later hole below that end counts as damage. A predecessor's end rises in [`open_suffix`] alone, to an end
/// that the attachment's own load established. Refuses `Tenure`, or `Chain` when the record holds no suffix of that
/// session, before any request.
pub fn certify<S: Store, L: WatermarkLog>(
    client: &mut Client<S, L>,
    possible: &mut PossiblyNamed,
    (read, own): (&Read<ShardRecord>, Target),
    certified: u64,
) -> Result<Read<ShardRecord>, WriteRefused> {
    let session = possible.tenure.1;
    raise_certified(client, possible, (read, own), (session, certified))
}

/// Raises the certified end of the suffix of `session` to `certified`. For a predecessor that end is the blocks a
/// recovery read whole.
fn raise_certified<S: Store, L: WatermarkLog>(
    client: &mut Client<S, L>,
    possible: &mut PossiblyNamed,
    (read, own): (&Read<ShardRecord>, Target),
    (session, certified): (u64, u64),
) -> Result<Read<ShardRecord>, WriteRefused> {
    rewrite_chain(client, possible, (read, own), |chain| {
        certified_in(chain, (session, certified))
    })
}

fn certified_in(chain: &mut [Suffix], (session, certified): (u64, u64)) -> Option<()> {
    let suffix = chain.iter_mut().find(|suffix| suffix.session == session)?;
    suffix.certified = suffix.certified.max(certified);
    Some(())
}

/// Certifies each `(session, certified)` of `ends`, the ends a warm load established for the predecessor suffixes
/// (`Volume::certified`), in order, each write over the record the previous one committed; a suffix the chain no
/// longer holds is skipped. Returns the last committed read.
///
/// # Errors
///
/// The first [`WriteRefused`] other than `Chain`, with the earlier writes committed.
fn certify_suffixes<S: Store, L: WatermarkLog>(
    client: &mut Client<S, L>,
    possible: &mut PossiblyNamed,
    (mut read, own): (Read<ShardRecord>, Target),
    ends: &[(u64, u64)],
) -> Result<Read<ShardRecord>, WriteRefused> {
    for &end in ends {
        match raise_certified(client, possible, (&read, own), end) {
            Ok(committed) => read = committed,
            Err(WriteRefused::Chain) => {}
            Err(refused) => return Err(refused),
        }
    }
    Ok(read)
}

/// The bounds a tenure's mutation suffix runs under: the appender's limits, the blocks each reservation or extension
/// records past the head, and the blocks from the reserved end at which the tenure extends.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct SuffixBounds {
    pub limits: SuffixLimits,
    pub step: u64,
    pub margin: u64,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum BoundsRefusal {
    Limits,
    Margin { margin: u64, span: u64 },
    Step { step: u64, span: u64 },
    Region { step: u64, margin: u64, region: u64 },
}

fn region_over(span: u64) -> u64 {
    span + 1
}

impl SuffixBounds {
    /// [`SuffixBounds::admitted`] requires `step` to exceed `widest_span()` by at least one delta block.
    pub fn least_region() -> u64 {
        region_over(widest_span())
    }

    /// # Errors
    ///
    /// If several checks fail, `admitted` returns the first error in this order: [`BoundsRefusal::Limits`],
    /// [`BoundsRefusal::Margin`], [`BoundsRefusal::Step`].
    pub fn admitted(&self) -> Result<(), BoundsRefusal> {
        let (margin, step, span) = (self.margin, self.step, widest_span());
        if !self.limits.bounded() {
            return Err(BoundsRefusal::Limits);
        }
        if margin < span {
            return Err(BoundsRefusal::Margin { margin, span });
        }
        if step < region_over(span) {
            return Err(BoundsRefusal::Step { step, span });
        }
        Ok(())
    }

    /// # Errors
    ///
    /// `admitted_over` propagates errors from [`SuffixBounds::admitted`]. If that check succeeds, `admitted_over`
    /// returns [`BoundsRefusal::Region`] when `step > region` or `margin >= region`.
    pub fn admitted_over(&self, region: u64) -> Result<(), BoundsRefusal> {
        self.admitted()?;
        let (step, margin) = (self.step, self.margin);
        if step > region || margin >= region {
            return Err(BoundsRefusal::Region {
                step,
                margin,
                region,
            });
        }
        Ok(())
    }
}

/// `open_suffix` opens the log after the store committed the tenure's suffix and [`settled_floor`] returns a floor, so the store records each range before the log admits a change into that range.
/// `open_suffix` reuses the last suffix's reservation when its session matches `possible.tenure`'s session.
/// When the last suffix is absent or belongs to another session, `open_suffix` requests a reservation at [`suffix_start`] only if `SuffixLog::place` places a previously unopened log there (`PlacedBeforeReserved`).
/// If `storage.with_suffix(|log| log.place(start))` returns `Ok(false)`, or fails because the capture mutex is held or poisoned or the storage is finalizing, `open_suffix` returns `Ok((read, false))` before issuing the reservation request. `read` is the last committed read.
/// The placement and the write of the log behind the committed reservation are each one try of the capture mutex. A try that finds the mutex held is counted in `lost`, under `placement` or `open`, and the open goes on as it does for a log not placed or not opened: it takes no second try and leaves the log as it was, and a repeat makes each try again.
/// The reservation spans up to `bounds.step` blocks through `LSN_LIMIT` inclusive.
/// `open_suffix` returns its result beside its decision that the record leaves no LSN for a suffix of the tenure.
/// On success, the result holds the last committed read and a flag that is `true` exactly when this call opened the log.
/// The decision is `true` when the call passed the tenure, layout and manifest checks below, the record `read` holds lacks a suffix of the tenure's session and its [`suffix_start`] exceeds `LSN_LIMIT`; every return ahead of those checks' end carries `false`.
/// The call takes the decision ahead of its certification writes. Those writes raise certified ends alone and keep every suffix's session and reserved end, so the decision holds for the record behind them, whatever a write returned. Under the decision the call sends the certification writes and no other request: the result is `WriteRefused::Spent` once they committed, and the first failed write's error otherwise.
/// While `read.value().checkpoint` or `storage.block_write()` is `None`, `open_suffix` returns `read` with `false` ahead of every store request.
///
/// # Errors
///
/// `open_suffix` returns, in its result, the first [`WriteRefused`] from [`certify_suffixes`] or [`reserve_suffix`].
/// Earlier committed writes remain committed.
/// When `read.value().checkpoint` and `storage.block_write()` are both `Some`, `open_suffix` returns `WriteRefused::Tenure` before any store request if `storage.attached_pair() != Some(possible.tenure)` or `possible.holds(read.value(), own)` is `false`.
/// `open_suffix` returns `WriteRefused::Tenure` before any store request if `ends` comes from an attach under a tenure other than `possible.tenure` or for a volume other than the active volume in `read`.
/// It returns `WriteRefused::Tenure` at the same point if `ends` comes from a cold attach and `read` names a checkpoint or a suffix of another session: that attach established no certified end. A warm load that raised none passes.
/// It then returns `WriteRefused::Layout` before any store request and any change of the log if `storage.admits_layout(possible.layout())` is `false` or `possible.layout().check_floor()` fails, so the log maps its blocks only by a layout the attached volume admits and that passes its floor.
/// After the attachment and layout checks pass, `open_suffix` returns `WriteRefused::Bounds` before issuing a store request or changing the log if `bounds` fails [`SuffixBounds::admitted_over`] for the delta region of `possible.layout()`.
/// It then returns `WriteRefused::Manifest` before any store request and any change of the log if the checkpoint `read` names has a slot or a unit count that does not fit `possible.layout()`, so this call reserves and opens a suffix only over a checkpoint whose coordinates fit the layout.
/// It returns `WriteRefused::Manifest` at the same point if the record's last suffix is of the tenure's session and ends past its start plus the `J` blocks of the layout's delta region: a replay counts such a suffix overlong and a warm load refuses it, so this call reuses a recorded suffix only within the region. A suffix that ends at its start plus `J` is reused.
/// `open_suffix` runs [`certify_suffixes`] over `ends` and checks the start before placing the log or requesting a reservation. When the record lacks a suffix for the tenure's session, `open_suffix` returns `WriteRefused::Spent` if [`suffix_start`] exceeds `LSN_LIMIT` and each of those certification writes committed. A start equal to `LSN_LIMIT` passes this check.
/// Over a settled set and a log that never opened, it returns `WriteRefused::Manifest` with the log unplaced, after any certification committed, if the tenure's own last suffix in the record starts below that record's floor, the lowest LSN its replay reads: the log opens at its suffix's start, and a replay reads no record the log takes below the floor. A suffix this call reserves starts at [`suffix_start`], at or above the floor. Over a settled set, a record whose last suffix is of the tenure's session and a log the tenure already opened, this call sets the log's inheritance flag from the record (`SuffixLog::inherits`) as its one change of that log and returns `false`, also where the tenure's own Publish raised the floor past its suffix's start. Over a record that holds no suffix of the tenure's session, whose [`suffix_start`] lies at or below `LSN_LIMIT`, and a log the tenure already opened, this call returns `false` at the placement and preserves that log's state, its inheritance flag included; a later [`suffix_step`] sets the flag when its set holds its read, it acquires the capture mutex, and the storage's attached pair and the log's pair equal the set's tenure.
pub fn open_suffix<S: Store, L: WatermarkLog, P: super::Platform>(
    client: &mut Client<S, L>,
    possible: &mut PossiblyNamed,
    tenure: (Read<ShardRecord>, Target),
    storing: (&super::Storage<P>, &super::LoadedEnds),
    bounds: SuffixBounds,
    lost: &mut LostTries,
) -> (Result<(Read<ShardRecord>, bool), WriteRefused>, bool) {
    let bounded = bounds.admitted_over(delta_blocks(possible.layout()));
    open_bounded(client, possible, tenure, storing, (bounds, bounded), lost)
}

#[cfg(test)]
pub(crate) fn open_suffix_under_refused_bounds<S: Store, L: WatermarkLog, P: super::Platform>(
    client: &mut Client<S, L>,
    possible: &mut PossiblyNamed,
    tenure: (Read<ShardRecord>, Target),
    storing: (&super::Storage<P>, &super::LoadedEnds),
    bounds: SuffixBounds,
    lost: &mut LostTries,
) -> (Result<(Read<ShardRecord>, bool), WriteRefused>, bool) {
    open_bounded(client, possible, tenure, storing, (bounds, Ok(())), lost)
}

fn open_bounded<S: Store, L: WatermarkLog, P: super::Platform>(
    client: &mut Client<S, L>,
    possible: &mut PossiblyNamed,
    (read, own): (Read<ShardRecord>, Target),
    (storage, ends): (&super::Storage<P>, &super::LoadedEnds),
    (bounds, bounded): (SuffixBounds, Result<(), BoundsRefusal>),
    lost: &mut LostTries,
) -> (Result<(Read<ShardRecord>, bool), WriteRefused>, bool) {
    let Some(named) = read.value().checkpoint else {
        return (Ok((read, false)), false);
    };
    if storage.block_write().is_none() {
        return (Ok((read, false)), false);
    }
    let own_attach = storage.attached_pair() == Some(possible.tenure)
        && ends.loaded_by(possible.tenure, read.value());
    if !own_attach || !possible.holds(read.value(), own) {
        return (Err(WriteRefused::Tenure), false);
    }
    // A cold attach read no suffix, so it established no end for a predecessor. An opening behind it would close
    // each inherited suffix at an end that no load of this tenure judged.
    if !ends.of_warm_load() && inherited(read.value(), possible.tenure.1) {
        return (Err(WriteRefused::Tenure), false);
    }
    // The log maps each block to a prefix unit by the set's layout, so it opens only over a layout the attached
    // volume admits for its writes and that passes its floor, as a warm load requires of the layout it reads.
    if !storage.admits_layout(possible.layout()) || possible.layout().check_floor().is_err() {
        return (Err(WriteRefused::Layout), false);
    }
    if let Err(refused) = bounded {
        return (Err(WriteRefused::Bounds(refused)), false);
    }
    // A warm load reads the named checkpoint at its slot under the layout, so the opening reserves and opens a
    // suffix only over a checkpoint whose slot and unit count fit the layout.
    if named_slot(possible.layout(), &named).is_none() {
        return (Err(WriteRefused::Manifest), false);
    }
    let session = possible.tenure.1;
    // A replay reads a suffix through the `J` blocks of the delta region from its start and counts a longer one
    // overlong, which a warm load refuses, so the tenure's recorded suffix is reused only where its reserved end
    // lies within those blocks.
    let recorded = own_last(read.value(), session);
    if recorded.is_some_and(|suffix| suffix.end > region_end(&suffix, possible.layout())) {
        return (Err(WriteRefused::Manifest), false);
    }
    // A new suffix starts at `suffix_start`, and the journal's LSNs end at `LSN_LIMIT`, so past it the open refuses
    // before placement and reservation. The decision reads the record ahead of the certification write. That write
    // raises certified ends alone and leaves every suffix's session and reserved end, so the decision stands behind
    // it, whatever the write returns.
    let spent = suffix_spent(read.value(), session);
    #[cfg(test)]
    let spent = spent && !planted(Plant::Unspent);
    let owed = ends.owed(read.value());
    let opened = open_checked(
        client,
        possible,
        (read, own),
        (storage, &owed),
        (bounds, spent),
        lost,
    );
    (opened, spent)
}

/// The opening behind [`open_suffix`]'s ownership, layout and manifest checks, under its decision `spent`: certifies
/// `ends`, then refuses `Spent` under that decision, and otherwise places the log, reserves the tenure's suffix and
/// opens the log. The placement and the write of the log are its two tries of the capture mutex, and it counts each
/// that finds the mutex held in `lost`.
fn open_checked<S: Store, L: WatermarkLog, P: super::Platform>(
    client: &mut Client<S, L>,
    possible: &mut PossiblyNamed,
    (read, own): (Read<ShardRecord>, Target),
    (storage, ends): (&super::Storage<P>, &[(u64, u64)]),
    (bounds, spent): (SuffixBounds, bool),
    lost: &mut LostTries,
) -> Result<(Read<ShardRecord>, bool), WriteRefused> {
    let (shard, session) = possible.tenure;
    // Certify predecessor ends before returning `WriteRefused::Spent` because replay treats a hole below a certified
    // end as damage.
    let mut read = certify_suffixes(client, possible, (read, own), ends)?;
    if spent {
        return Err(WriteRefused::Spent);
    }
    if own_last(read.value(), session).is_none() {
        let start = suffix_start(read.value());
        // `PlacedBeforeReserved`: the reservation starts where this call placed the log.
        let placed = storage.with_suffix(|log| log.place(start));
        count_lost(&mut lost.placement, &placed);
        if placed != Ok(true) {
            return Ok((read, false));
        }
        // The reservation asks a step and ends at the capacity `min(floor, start) + J` where the step would pass
        // it and the capacity leaves the least region above `start`, so the store admits it and the log opens.
        let region = super::recovery::delta::blocks(possible.layout());
        let capacity = (suffix_floor(read.value()).min(start)).saturating_add(region);
        let step = start.saturating_add(bounds.step);
        let end = match capacity.checked_sub(start) {
            Some(left) if left >= SuffixBounds::least_region() => step.min(capacity),
            _ => step,
        };
        let suffix = Suffix {
            session,
            start,
            certified: start,
            end: end.min(super::LSN_LIMIT + 1),
        };
        read = reserve_suffix(client, possible, (&read, own), suffix, None)?;
    }
    let last = own_last(read.value(), session);
    let opened = match (settled_floor(possible, read.value()), last) {
        (Some(floor), Some(suffix)) => {
            if storage.strayed() {
                possible.stray();
            }
            let reuses = possible.reuses();
            let open = (bounds.limits, possible.layout());
            let inherited = inherited(read.value(), session);
            let tenure = possible.tenure;
            let opened = storage.with_suffix(|log| {
                // A log opened under a different tenure pair retains its inheritance flag.
                if log.of_another(tenure) {
                    return Ok(false);
                }
                // A log that never opened is placed at its suffix's start, and a replay reads from the floor, so a
                // start below the floor would have the log take records no replay reads. A log the tenure opened
                // keeps its place: its own Publish raises the floor past its suffix's start.
                if log.tenure().is_none() && suffix.start < floor {
                    return Err(WriteRefused::Manifest);
                }
                log.inherits(inherited);
                let opened = log.open((Crc32c::detect(), shard), open, suffix, floor);
                if reuses {
                    log.turns();
                }
                Ok(opened)
            });
            count_lost(&mut lost.open, &opened);
            opened.unwrap_or(Ok(false))?
        }
        _ => false,
    };
    Ok((read, opened))
}

/// What an open suffix asks of its tenure once a store step ran: a planned handoff,
/// which only a new tenure clears; and a
/// checkpoint publication, due when the reserved end reached the capacity the settled floor allows below that bound
/// and the head lies within the margin of it, which only a settled publish raising the floor clears.
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq)]
pub struct SuffixDue {
    pub handoff: bool,
    pub publication: bool,
}

/// The tries of the capture mutex that a store job of the lane lost, each kind counted apart. A try counts where it
/// found the mutex held by another taker, and in a step held through a bounded wait; a call that found the mutex poisoned or the storage in finalization
/// counts in no member. The first four members are a step's tries, of which one step makes the sample and then
/// either the continuation or, each where it is due, the certification and the extension, and the last two an
/// open's; a job makes each of its tries at most once. [`suffix_step`] and [`open_suffix`] raise the member of each
/// try they lose by one.
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq)]
#[cfg_attr(test, derive(serde::Serialize, serde::Deserialize))]
#[cfg_attr(test, serde(deny_unknown_fields))]
pub struct LostTries {
    /// The step's sample of the log, ahead of every store request of the step.
    pub sample: u64,
    /// The step's apply of a continuation's two ends, behind the store's commit of the continuation.
    pub continuation: u64,
    /// The step's apply of a certified end, behind the store's commit of it.
    pub certification: u64,
    /// The step's apply of a reserved end, behind the store's commit of it.
    pub extension: u64,
    /// The open's placement of the log, ahead of the reservation's request.
    pub placement: u64,
    /// The open's write of the log, behind the store's commit of the reservation.
    pub open: u64,
}

impl LostTries {
    /// Adds each count of `more` to this value's, saturating.
    pub fn add(&mut self, more: Self) {
        self.sample = self.sample.saturating_add(more.sample);
        self.continuation = self.continuation.saturating_add(more.continuation);
        self.certification = self.certification.saturating_add(more.certification);
        self.extension = self.extension.saturating_add(more.extension);
        self.placement = self.placement.saturating_add(more.placement);
        self.open = self.open.saturating_add(more.open);
    }
}

/// Raises `count` by one where `tried`, the result of one call of the storage's suffix entry, shows that the call's
/// try of the capture mutex, or its bounded wait for it, found it held. Every other result leaves `count` as it is.
fn count_lost<T>(count: &mut u64, tried: &Result<T, CaptureError>) {
    if matches!(tried, Err(CaptureError::Unavailable)) {
        *count = count.saturating_add(1);
    }
}

struct Sampled {
    suffix: Suffix,
    extension: Option<u64>,
    durable: u64,
    due: SuffixDue,
    bound: u64,
}

/// One store step of an open suffix, run off the publication path: tells the log whether `read` still names a
/// checkpoint or a suffix of another tenure (`SuffixLog::inherits`), raises the log's capacity to the floor `read`
/// settles, records a continuation of the tenure's suffix from the cut when a Publish whose cut reached the reserved
/// end dropped it and the cut lies below the tenure's bound (`SuffixLog::bound`), certifies the durable prefix once it passed the certified end and, in the same record write, raises the reserved end to
/// `bounds.step` blocks past the head where `MAX_CHAIN` steps and as many margins lie between the head and the capacity. Any
/// step raises it so, at most to the capacity, once the head lies within `bounds.margin` of it, once a certification is
/// due within that margin (`SuffixLog::certification_due`), or for a PUT that asks for room past it. Each write reaches the
/// log only after the store committed it, so the log never admits past what the store records.
/// When a dropped suffix's cut reaches the tenure's bound, the step returns `read` unchanged.
/// The step returns the last committed read or the first [`WriteRefused`]. On refusal, earlier writes remain committed, and the log refuses appends at its reserved and certified ends.
/// The step returns the signals the log raised before the writes alongside either result.
/// The step returns the signals only when `possible` holds `read` under `own`, and `None` for them otherwise.
/// If sampling finds the storage in finalization, or the sample's one bounded wait for the capture mutex ends with the mutex held or finds it poisoned, the step returns `read` unchanged with `None` for the signals.
/// If the storage is attached under the set's tenure and the log has never opened, the step samples the log and returns `read` unchanged with the log's signals.
/// If the storage is attached under a different tenure from the set's or the log opened under a different tenure from the set's, the step returns `read` unchanged with `None` for the signals. It preserves every log field, including the packer's verdict.
/// The step sets an unused log's packer to the storage's verdict only if the storage is attached under the set's tenure and the log is unopened or opened under that tenure.
///
/// When certification and reservation share one write and it returns `WriteRefused::Store`, the step returns that error and leaves the log's certified and reserved ends unchanged.
///
/// The sample and each apply behind a commit take the capture mutex by one bounded wait apiece
/// ([`Storage::await_suffix`](super::Storage::await_suffix)), which outlasts the owner thread's copy of one unit command's
/// bytes under it. A wait that ends with the mutex held is a lost try and is counted in `lost` under its kind: a lost sample returns `read`
/// with `None` for the signals, and behind a lost apply the step goes on and returns as it does behind a landed
/// one. A committed end whose apply lost its try misses the log until a later apply lands: a later step's, or one
/// that the step's caller makes from the read this step returns. A step that returns a refusal behind a lost apply
/// returns no read: its caller makes that apply from the next read of the shard record that it fetches and takes
/// for its own. The log's ends then stand at or below the store's, so no path admits past what the store records:
/// a stale end costs a fill or a logical removal refused that the store's record would take and a publication's
/// signal at least one step late. A later step takes the ends that its own read holds for the tenure's suffix into
/// the log at its sample, behind the sample's tests of the pair, the layout and the bounds and ahead of the
/// question which end is due, where `possible` holds that read under `own` and the log opened under the set's
/// tenure. So it asks the store only for an end that its read does not hold: one above the stale end or, over a
/// read older than that end's commit, the same end again in a write that fails the read's version condition.
/// That apply raises the log's certified end no further than the log's
/// durable prefix and its reserved end no further than the log's capacity, so behind a lost continuation the
/// certified end stays below the cut the store holds until the cut's blocks are written. The step makes no second wait
/// for its sample or for an apply, and its caller's apply is one try of the mutex a turn of the owner thread, with
/// no wait, so no time bounds a run of lost tries.
///
/// A continuation's apply that lands raises the log's certified end no further than the log's durable prefix as
/// well, and its reserved end no further than the log's capacity. Where the cut lies above that prefix, or the
/// reserved end that the continuation recorded above that capacity, the landed apply leaves that end of the log
/// below the one the store holds, and the step marks that return and counts nothing in `lost`. This form drops the
/// mark, for a caller that reads none. [`suffix_step_marked`] hands it to a caller that makes that end stand from
/// the read the step returns, as behind a lost apply, once the cut's blocks are written or the capacity has risen.
///
/// Behind the test of the pair and ahead of every change of the log and every store request, the step returns
/// `WriteRefused::Layout` with `None` for the signals where `storage.admits_layout(possible.layout())` is `false`,
/// where `possible.layout().check_floor()` fails, or where the log opened over another layout than
/// `possible.layout()`. The store's record is replayed under the layout the attach bound, and the log bounds the end
/// the step asks the store to record by the delta region of the layout it opened over, so a step samples the log,
/// certifies and reserves only where the attach, the set and an opened log name one layout. A log that never opened
/// holds no layout and passes under a set the attached volume admits.
/// After the attachment and layout checks pass, the step returns `WriteRefused::Bounds` with `None` for the signals
/// before issuing a store request or changing the log if `bounds` fails [`SuffixBounds::admitted_over`] for the
/// delta region of `possible.layout()`.
/// An attach publishes its tenure pair and layout together. The step holds the capture mutex across the tenure match and layout admission check so both use the same attachment.
pub fn suffix_step<S: Store, L: WatermarkLog, P: super::Platform>(
    client: &mut Client<S, L>,
    possible: &mut PossiblyNamed,
    tenure: (Read<ShardRecord>, Target),
    storage: &super::Storage<P>,
    bounds: SuffixBounds,
    lost: &mut LostTries,
) -> (Result<Read<ShardRecord>, WriteRefused>, Option<SuffixDue>) {
    suffix_step_marked(client, possible, tenure, storage, bounds, lost, &mut false)
}

/// [`suffix_step`] for a caller that reads the step's mark of a continuation that landed short, as the duties do:
/// the step sets `short` where the continuation's apply landed and left the log's certified end below the cut, or
/// its reserved end below the reserved end, that the store holds, and every other return leaves `short` as the
/// step found it. In everything else the two forms are one step.
pub(crate) fn suffix_step_marked<S: Store, L: WatermarkLog, P: super::Platform>(
    client: &mut Client<S, L>,
    possible: &mut PossiblyNamed,
    tenure: (Read<ShardRecord>, Target),
    storage: &super::Storage<P>,
    bounds: SuffixBounds,
    lost: &mut LostTries,
    short: &mut bool,
) -> (Result<Read<ShardRecord>, WriteRefused>, Option<SuffixDue>) {
    let bounded = bounds.admitted_over(delta_blocks(possible.layout()));
    step_bounded(
        client,
        possible,
        tenure,
        storage,
        (bounds, bounded),
        (lost, short),
    )
}

/// [`suffix_step`] with the bounds taken as admitted, for a case that reads no mark of a continuation that landed
/// short: this call drops the mark.
#[cfg(test)]
pub(crate) fn suffix_step_under_refused_bounds<S: Store, L: WatermarkLog, P: super::Platform>(
    client: &mut Client<S, L>,
    possible: &mut PossiblyNamed,
    tenure: (Read<ShardRecord>, Target),
    storage: &super::Storage<P>,
    bounds: SuffixBounds,
    lost: &mut LostTries,
) -> (Result<Read<ShardRecord>, WriteRefused>, Option<SuffixDue>) {
    step_bounded(
        client,
        possible,
        tenure,
        storage,
        (bounds, Ok(())),
        (lost, &mut false),
    )
}

fn step_bounded<S: Store, L: WatermarkLog, P: super::Platform>(
    client: &mut Client<S, L>,
    possible: &mut PossiblyNamed,
    (read, own): (Read<ShardRecord>, Target),
    storage: &super::Storage<P>,
    (bounds, bounded): (SuffixBounds, Result<(), BoundsRefusal>),
    (lost, short): (&mut LostTries, &mut bool),
) -> (Result<Read<ShardRecord>, WriteRefused>, Option<SuffixDue>) {
    let held = possible.holds(read.value(), own);
    let tenure = possible.tenure;
    if storage.strayed() {
        possible.stray();
    }
    let strayed = possible.strayed;
    let reuses = held && possible.reuses();
    // `suffix_step` updates the log's inheritance flag and capacity only when `possible` holds the read under `own`.
    let update = held.then(|| {
        let floor = settled_floor(possible, read.value());
        (inherited(read.value(), tenure.1), floor)
    });
    // `read` is a committed read of the record, so the ends it holds for the tenure's suffix are the store's.
    let committed = own_last(read.value(), tenure.1).filter(|_| held);
    // The store records what a later recovery replays under the layout the attach bound, and the log bounds what
    // the step asks of the store by the delta region of the layout it opened over.
    let state = storage.await_suffix_attached(|log, attachment| {
        // The storage's attached pair and an opened log's pair must each equal `possible.tenure`; on a mismatch the
        // step returns `read` with `None` for the signals and leaves the log as it found it.
        let (write, attached) = attachment?;
        if log.of_another(tenure) || attached != Some(tenure) {
            return None;
        }
        // The capture mutex keeps the matched pair and this admission check tied to the same attachment.
        let admitted =
            storage.admits_layout(possible.layout()) && possible.layout().check_floor().is_ok();
        // Behind the pair test and ahead of every change of the log, the step refuses a set whose layout the
        // attached volume does not admit, and an opened log that maps its blocks by another layout than the set's.
        if !admitted
            || log
                .layout()
                .is_some_and(|opened| opened != *possible.layout())
        {
            return Some(Err(WriteRefused::Layout));
        }
        if let Err(refused) = bounded {
            return Some(Err(WriteRefused::Bounds(refused)));
        }
        // Behind both tests, an unused log packs under the verdict of the storage its tenure is attached to.
        log.seals(write);
        match strayed {
            true => log.strayed(),
            false if reuses => log.turns(),
            false => {}
        }
        if let Some((inherited, floor)) = update {
            log.inherits(inherited);
            if let Some(floor) = floor {
                log.covered(floor);
            }
        }
        // Ahead of the sample, a log that opened under the set's tenure takes the ends the read holds for its suffix,
        // so the step asks the store for no end that the record holds already. `extend` clears the log's `asked`,
        // so an end that stands is not extended again.
        if let Some(own) = committed.filter(|_| log.tenure() == Some(tenure)) {
            if log.recorded().end < own.end {
                log.extend(own.end);
            }
            log.certified(own.certified);
        }
        let (head, durable) = (log.head(), log.durable());
        #[cfg(test)]
        let (head, durable) = SUBMITTED
            .with(std::cell::Cell::take)
            .unwrap_or((head, durable));
        let suffix = log.recorded();
        // BOTH-ENDS: a step that certifies writes the shard record in any case, so it raises the reserved end wherever
        // `bounds.step` blocks past the head lie above it. The log then has that many blocks, and not `bounds.margin`,
        // to last through the store calls that the lane runs ahead of the next step. The next tenure's log starts at that
        // end, and a record holds MAX_CHAIN suffixes ahead of a new checkpoint. So the certification alone raises the end only
        // where MAX_CHAIN steps and as many margins lie between the head of the sample and the capacity. Three tenures that
        // each move the head by at most a margin ahead of a checkpoint, by sealed blocks still out as well, then leave the
        // fourth a step and a margin.
        let chain = (bounds.step.saturating_add(bounds.margin)).saturating_mul(MAX_CHAIN as u64);
        let early = durable > suffix.certified && head.saturating_add(chain) <= log.capacity();
        let margin = if early { bounds.step } else { bounds.margin };
        Some(Ok(Sampled {
            suffix,
            extension: log.extension_at((head, durable), bounds.step, margin),
            durable,
            due: SuffixDue {
                handoff: log.handoff_due(bounds.margin),
                publication: log.publication_due(bounds.margin),
            },
            bound: log.bound(),
        }))
    });
    count_lost(&mut lost.sample, &state);
    let Sampled {
        suffix,
        extension,
        durable,
        due,
        bound,
    } = match state {
        Ok(Some(Ok(sampled))) => sampled,
        Ok(Some(Err(refused))) => return (Err(refused), None),
        _ => return (Ok(read), None),
    };
    let signals = held.then_some(due);
    if suffix.session == 0 {
        return (Ok(read), signals);
    }
    let step = |client: &mut Client<S, L>| -> Result<Read<ShardRecord>, WriteRefused> {
        let mut read = read;
        let ancestry = read.value().ancestry;
        if !(ancestry.as_slice().iter()).any(|kept| kept.session == suffix.session) {
            let cut = read.value().cut;
            // A continuation starts at the cut, below the tenure's bound.
            if cut >= bound {
                return Ok(read);
            }
            let end = extension.unwrap_or(suffix.end).max(cut + 1);
            let continued = Suffix {
                start: cut,
                certified: cut,
                end,
                ..suffix
            };
            let read = reserve_suffix(client, possible, (&read, own), continued, None)?;
            let applied = storage.await_suffix(|log| {
                log.extend(end);
                log.certified(cut);
                let stands = log.recorded();
                stands.certified < cut || stands.end < end
            });
            count_lost(&mut lost.continuation, &applied);
            // The log's certified end stops at its durable prefix and its reserved end at its capacity: an end that
            // stops below the one the store holds is not lost and does not stand.
            *short |= applied == Ok(true);
            return Ok(read);
        }
        let certifies = durable > suffix.certified;
        if certifies && let Some(end) = extension {
            let raised = Suffix { end, ..suffix };
            match reserve_suffix(client, possible, (&read, own), raised, Some(durable)) {
                Ok(read) => {
                    let applied = storage.await_suffix(|log| log.certified(durable));
                    count_lost(&mut lost.certification, &applied);
                    let applied = storage.await_suffix(|log| log.extend(end));
                    count_lost(&mut lost.extension, &applied);
                    return Ok(read);
                }
                // `WriteRefused::Store` can follow a request that committed, so the step returns with both log ends
                // unchanged.
                Err(refused @ WriteRefused::Store(_)) => return Err(refused),
                // Every other refusal precedes the request, and the certification below goes out alone.
                Err(_) => {}
            }
        }
        if certifies {
            read = certify(client, possible, (&read, own), durable)?;
            let applied = storage.await_suffix(|log| log.certified(durable));
            count_lost(&mut lost.certification, &applied);
        }
        if let Some(end) = extension {
            let extended = Suffix { end, ..suffix };
            read = reserve_suffix(client, possible, (&read, own), extended, None)?;
            let applied = storage.await_suffix(|log| log.extend(end));
            count_lost(&mut lost.extension, &applied);
        }
        Ok(read)
    };
    (client.asking(step), signals)
}

/// Writes `read`'s value, which must be of `possible`'s tenure and show `own`, with the ancestry `edit` produces, settling
/// `possible` as a Confirm does; refuses `Chain` when `edit` refuses or the chain exceeds its cap, and returns `Store`
/// with the client's error.
fn rewrite_chain<S: Store, L: WatermarkLog>(
    client: &mut Client<S, L>,
    possible: &mut PossiblyNamed,
    (read, own): (&Read<ShardRecord>, Target),
    edit: impl FnOnce(&mut Vec<Suffix>) -> Option<()>,
) -> Result<Read<ShardRecord>, WriteRefused> {
    let record = read.value();
    if !possible.holds(record, own) {
        return Err(WriteRefused::Tenure);
    }
    let mut chain = record.ancestry.as_slice().to_vec();
    edit(&mut chain).ok_or(WriteRefused::Chain)?;
    #[cfg(test)]
    if planted(Plant::ChainDropsOldest) && chain.len() > crate::failover::records::MAX_CHAIN {
        chain.remove(0);
    }
    let next = ShardRecord {
        ancestry: Ancestry::new(&chain).ok_or(WriteRefused::Chain)?,
        ..*record
    };
    write(client, possible, read, next)
}

/// Writes `next` over `read` with an exact-version compare-and-swap, entering the slot `next` names into `possible`
/// before the request and settling `possible` on the adopted success. A write that keeps `read`'s checkpoint on a
/// read below the version the set last settled at enters nothing: the record's version passed `read`'s, so the write
/// cannot commit, and a settling success since `read` may have dropped the slot it names. A Publish on such a read
/// names its stage's own slot and enters it, so the next settling success quarantines the slot.
fn write<S: Store, L: WatermarkLog>(
    client: &mut Client<S, L>,
    possible: &mut PossiblyNamed,
    read: &Read<ShardRecord>,
    next: ShardRecord,
) -> Result<Read<ShardRecord>, WriteRefused> {
    let slot = next.checkpoint.map(|ck| ck.slot);
    let passed = next.checkpoint == read.value().checkpoint
        && (possible.settled).is_some_and(|settled| read.version() < settled);
    let write = (!passed).then(|| possible.submit(slot));
    match client.replace(read, next) {
        Ok(committed) => {
            let write = write.unwrap_or_else(|| possible.submit(slot));
            possible.succeeded(write, next.checkpoint, committed.version());
            Ok(committed)
        }
        Err(error) => Err(write.map_or(WriteRefused::Store(error), |write| {
            refused(possible, write, error)
        })),
    }
}

/// The refusal of `write` for `error`: a write the client refused before sending, by withdrawal, the successor
/// rule, the namespace check or the codec (the errors [`Client::replace`] returns before any request), leaves the set; every other error
/// may follow a sent request and keeps its slot.
fn refused(possible: &mut PossiblyNamed, write: Submitted, error: StoreError) -> WriteRefused {
    if matches!(
        error,
        StoreError::Withdrawn
            | StoreError::Successor(_)
            | StoreError::Namespace
            | StoreError::Codec(_)
    ) || planted_unknown()
    {
        possible.abandon(write);
    } else {
        possible.sent(write);
    }
    WriteRefused::Store(error)
}

/// Why a reader for a named checkpoint could not be built.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum ReaderRefusal {
    /// The layout fails its floor, the named slot is past the layout's slots, its unit count is zero or past the
    /// slot's units, the layout's or the suffix's extent overflows `u64`, the reader has zero destinations, or its
    /// window count falls outside `1..=WINDOWS`.
    Slot,
    /// The engine budget cannot hold the decode of the named units and the replay of the suffix, or the allocator
    /// refused the decode's destination table.
    Memory,
}

/// A planted defect for a negative control of the reader.
#[cfg(test)]
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) enum Plant {
    /// The reader loads nothing from a damaged slot and evicts every whole entry of its intact units.
    AllOrNothing,
    /// The load opens with one retained entry missing.
    OneShort,
    Unconfirmed,
    /// A write whose outcome is unknown leaves the set as a refusal before sending does.
    AbandonUnknown,
    /// A chain rewrite past the cap drops its oldest suffix.
    ChainDropsOldest,
    /// A reservation admits a `(session, capture)` the set already reserved or found named.
    CaptureReuse,
    /// A suffix reservation's bound ignores the read record's floor, as a release of that history by elapsed time
    /// would allow.
    Floorless,
    /// With `Unspent` planted, the opening takes its decision as `false` and continues past the `Spent` guard when
    /// `read` holds no suffix of the tenure's session and `suffix_start(read.value())` exceeds `LSN_LIMIT`.
    Unspent,
    /// With `Unlatched` planted, `Duties::turn` leaves the owner's mutation latch unset behind an opening's decision
    /// that the record is spent.
    Unlatched,
}

#[cfg(test)]
thread_local! {
    pub(crate) static PLANT: std::cell::Cell<Option<Plant>> = const { std::cell::Cell::new(None) };
    /// The reads [`SlotReader::completed_copy`] copied on this thread, for the tests that a late terminal copies none.
    pub(crate) static COPIES: std::cell::Cell<usize> = const { std::cell::Cell::new(0) };
    pub(crate) static FAILED_READS: std::cell::Cell<usize> = const { std::cell::Cell::new(0) };
    /// The next step sample on this thread consumes the stored `(head, durable)` pair.
    pub(crate) static SUBMITTED: std::cell::Cell<Option<(u64, u64)>> = const { std::cell::Cell::new(None) };
}

#[cfg(test)]
fn planted(plant: Plant) -> bool {
    PLANT.with(std::cell::Cell::get) == Some(plant)
}

#[cfg(test)]
pub(super) fn unconfirmed() -> bool {
    planted(Plant::Unconfirmed)
}

/// Whether the `AbandonUnknown` plant is set; false outside tests.
fn planted_unknown() -> bool {
    #[cfg(test)]
    return planted(Plant::AbandonUnknown);
    #[cfg(not(test))]
    false
}

/// The upper bound of [`SlotReader`]'s `windows`.
pub const WINDOWS: usize = 2 * READ_DEPTH;

const LOST_UNITS: usize = 4;
pub(in crate::storage) const SPLIT_WINDOWS: usize = LOST_UNITS;

#[derive(Debug)]
#[must_use]
pub enum Taken {
    Job(Work),
    Parked,
    Split,
    Replay,
}

impl Taken {
    fn window(job: Option<Work>) -> Self {
        job.map_or(Self::Parked, Self::Job)
    }

    pub fn job(self) -> Option<Work> {
        match self {
            Self::Job(job) => Some(job),
            Self::Parked | Self::Split | Self::Replay => None,
        }
    }
}

/// The reader of the one slot the store names and of its ancestry's suffix blocks, whose [`decode`](Self::decode) runs
/// on the recovery helpers.
pub struct SlotReader {
    decode: SlotDecode,
    /// The slot's first byte and one past its last named unit.
    start: u64,
    end: u64,
    /// The next read's first byte.
    next: u64,
    flight: Vec<DeviceRange>,
    ahead: VecDeque<DeviceRange>,
    depth: usize,
    issued: usize,
    /// `windows` limits how many windows the reader can hold and ranges from 1 to [`WINDOWS`].
    windows: usize,
    /// The delta region's first byte and its blocks, the suffix LSN runs still to read, last run first, and the
    /// suffix reads outstanding with their first LSN.
    delta: (u64, u64),
    /// The bytes one read spans at most; every read lies inside one window of this length.
    read_len: u64,
    /// The decode and replay estimate the construction checked against the budget.
    bytes: usize,
    runs: Vec<(u64, u64)>,
    blocks: Vec<(DeviceRange, u64)>,
    budget: Option<u32>,
    until: u64,
    splits: Vec<Split>,
    failing: usize,
    split_windows: usize,
    read_alone: Vec<u32>,
    /// The lowest unit and the lowest LSN that the reader left unread, each with the end that
    /// [`finish`](Self::finish) names on the load.
    first_unit: Left<u32>,
    first_lsn: Left<u64>,
}

struct Split {
    first: u32,
    bytes: Vec<u8>,
    units: Vec<UnitRead>,
    confirms: bool,
}

impl Split {
    fn closed(&self) -> bool {
        let open = |unit: &UnitRead| matches!(unit, UnitRead::Due(..) | UnitRead::Outstanding(..));
        !self.units.iter().any(open)
    }
}

/// `Due` and `Outstanding` hold the unit's failed reads alone and the end that the load names for the unit where no
/// further read of it counts: that of its newest failed read alone; with none, that of the failed read of its window,
/// [`ReadEnd::Unconfirmed`] in a confirming split, or [`ReadEnd::Late`] past the deadline.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum UnitRead {
    Due(u32, ReadEnd),
    Outstanding(u32, ReadEnd),
    Read,
    Lost,
    Unread,
}

enum Ended {
    Read(Vec<u8>),
    Failed(ReadEnd),
    Unreadable(ReadEnd),
}

/// The lowest unit or LSN that the reader left unread and the end it names for that place. It holds one entry whatever
/// the number of failed reads (BOUNDED).
struct Left<T>(Option<(T, ReadEnd)>);

impl<T: Copy + Ord> Left<T> {
    fn leave(&mut self, at: T, end: ReadEnd) {
        if self.0.is_none_or(|(lowest, _)| at < lowest) {
            self.0 = Some((at, end));
        }
    }

    /// The end held for `lowest`, the load's lowest unread place. `None` where the reader did not leave that place
    /// unread: its two completed reads returned other bytes.
    fn end_of(&self, lowest: Option<T>) -> Option<ReadEnd> {
        let held = self.0.filter(|&(at, _)| Some(at) == lowest);
        held.map(|(_, end)| end)
    }
}

impl SlotReader {
    /// # Errors
    ///
    /// `Slot` when the suffix LSN count overflows `u64`, and `Memory` when the estimate overflows `usize`.
    pub fn estimate(
        layout: &Layout,
        (named, cut, ancestry): (NamedCheckpoint, u64, &[Suffix]),
        (limits, destinations): (&LoadLimits, usize),
        (read_len, windows): (u64, usize),
    ) -> Result<usize, ReaderRefusal> {
        let mut runs = replayed(ancestry, cut, layout);
        runs.try_fold(0u64, |sum, run| {
            sum.checked_add(run.end.saturating_sub(run.start))
        })
        .ok_or(ReaderRefusal::Slot)?;
        let suffixes =
            Bound::of(ancestry, cut, layout, limits).and_then(|bound| bound.bytes(read_len));
        let windows = (windows, read_len as usize);
        SlotDecode::bytes(
            (named.units, layout.slot_units),
            limits,
            destinations,
            windows,
        )
        .zip(suffixes)
        .and_then(|(slot, suffix)| slot.checked_add(suffix))
        .ok_or(ReaderRefusal::Memory)
    }

    /// A reader of `named`'s slot under `layout` and of the suffixes of `ancestry` from `cut`, the record's
    /// `(ck, cut, ancestry)`, for the shard's reader session `reader`. The decode checks every entry against `limits`;
    /// `hasher` routes keys over `destinations` destinations, and `budget` must admit the peak decode and replay bytes.
    /// `hasher` is the installing index's hasher and `destinations` its enabled-shard count, so destination `d` of
    /// [`SlotLoad::shards`] is the index's `d`th enabled shard.
    /// The reader checks the decode and replay estimate, [`SlotDecode::bytes`] plus the replay's bytes, against
    /// `budget` and charges nothing; the caller holds a charge of that estimate until the load
    /// [`finish`](Self::finish) returns is installed or dropped and the threads that ran the reader's jobs ended,
    /// since a helper frees the buffers a seal is done with after it sent the seal's terminal; when a warm bootstrap
    /// stages the load, until the volume and its helper pool drop, since the warm state and its free jobs keep the
    /// load's chunks. Reads span [`READ_LEN`]-aligned windows.
    ///
    /// # Errors
    ///
    /// `Slot` when `layout.check_floor()` fails, `named` does not fit `layout`, the layout's bytes or the suffix
    /// LSN count overflow `u64`, or `destinations` is zero. `Memory` when the decode and the replay exceed `budget`
    /// or the allocator refuses the decode's destination table.
    #[cfg(test)]
    pub fn new(
        crc: Crc32c,
        layout: &Layout,
        shard: Shard,
        named: (NamedCheckpoint, u64, &[Suffix]),
        reader: u64,
        limits: (LoadLimits, &EngineBudget),
        routing: (KeyHasher, usize),
    ) -> Result<Self, ReaderRefusal> {
        Self::with_read_len(
            (crc, BlockWrite::Atomic),
            layout,
            shard,
            named,
            reader,
            limits,
            routing,
            (READ_LEN, WINDOWS),
        )
    }

    /// A reader of `named`'s slot under `layout` and of the suffixes of `ancestry` from `cut` for the reader session
    /// `reader`, whose reads span windows of `read_len` bytes, a power of two of whole units at most [`READ_LEN`]: a
    /// device or buffer that carries less than a window per command reads the slot in shorter windows. The reader
    /// holds at most `windows` windows. The decode
    /// checks every entry against `limits`; `hasher` is the installing index's hasher and `destinations` its
    /// enabled-shard count, so destination `d` of [`SlotLoad::shards`] is the index's `d`th enabled shard. The reader
    /// checks its decode and replay estimate against `budget` and charges nothing; the caller holds a charge of that
    /// estimate until the load is installed or dropped and the threads that ran the reader's jobs ended; when a warm
    /// bootstrap stages the load, until the volume and its helper pool drop, since the warm state and its free jobs
    /// keep the load's chunks.
    /// The caller must supply `ancestry` with disjoint suffix LSN ranges in ascending order.
    ///
    /// # Errors
    ///
    /// `Slot` when `layout.check_floor()` fails, `read_len` is not a power of two, `read_len` falls outside
    /// `IO_UNIT..=READ_LEN`, `windows` falls outside `1..=WINDOWS`, `named` does not fit `layout`, the layout's bytes
    /// or suffix LSN count overflow `u64`, or `destinations` is zero. `Memory` when the decode and the replay exceed
    /// `budget` or the allocator refuses the decode's destination table.
    #[expect(
        clippy::too_many_arguments,
        reason = "the reader takes the record's manifest, the tenure's limits and the index routing it serves"
    )]
    pub fn with_read_len(
        (crc, write): (Crc32c, BlockWrite),
        layout: &Layout,
        shard: Shard,
        (named, cut, ancestry): (NamedCheckpoint, u64, &[Suffix]),
        reader: u64,
        (limits, budget): (LoadLimits, &EngineBudget),
        (hasher, destinations): (KeyHasher, usize),
        (read_len, windows): (u64, usize),
    ) -> Result<Self, ReaderRefusal> {
        layout.check_floor().map_err(|_| ReaderRefusal::Slot)?;
        if !read_len.is_power_of_two() || read_len < IO_UNIT as u64 || read_len > READ_LEN {
            return Err(ReaderRefusal::Slot);
        }
        if !(1..=WINDOWS).contains(&windows) {
            return Err(ReaderRefusal::Slot);
        }
        let first = named_slot(layout, &named).ok_or(ReaderRefusal::Slot)?;
        if destinations == 0 {
            return Err(ReaderRefusal::Slot);
        }
        let unit = IO_UNIT as u64;
        let start = first.checked_mul(unit).ok_or(ReaderRefusal::Slot)?;
        // The floor holds every slot inside the layout's units, so the named units end inside the metadata area.
        let end = first
            .checked_add(u64::from(named.units))
            .and_then(|end| end.checked_mul(unit))
            .filter(|end| end.checked_add(READ_LEN).is_some())
            .ok_or(ReaderRefusal::Slot)?;
        let runs: Vec<(u64, u64)> = replayed(ancestry, cut, layout)
            .filter(|lsns| lsns.start < lsns.end)
            .map(|lsns| (lsns.start, lsns.end))
            .rev()
            .collect();
        // Every suffix read ends at or before the layout's last unit, whose end leaves one read window inside `u64`.
        let region = delta_blocks(layout);
        let units_end = (layout.units.checked_mul(unit))
            .filter(|end| end.checked_add(READ_LEN).is_some())
            .ok_or(ReaderRefusal::Slot)?;
        let manifest = (named, cut, ancestry);
        let bytes = Self::estimate(
            layout,
            manifest,
            (&limits, destinations),
            (read_len, windows),
        )?;
        let mut scratch = *budget;
        if scratch.charge(bytes).is_err() {
            return Err(ReaderRefusal::Memory);
        }
        let checkpoint = Checkpoint {
            shard,
            session: named.session,
            capture: named.capture,
        };
        let decode = SlotDecode::new(
            (crc, write),
            checkpoint,
            named.units,
            reader,
            limits,
            (hasher, destinations),
            (*layout, cut, ancestry),
        )
        .ok_or(ReaderRefusal::Memory)?;
        Ok(Self {
            decode,
            start,
            end,
            next: start,
            flight: Vec::with_capacity(READ_DEPTH),
            ahead: VecDeque::with_capacity(READ_DEPTH),
            depth: 0,
            issued: 0,
            windows,
            delta: (units_end - region * unit, region),
            read_len,
            bytes,
            runs,
            blocks: Vec::new(),
            budget: None,
            until: 0,
            splits: Vec::new(),
            failing: 0,
            split_windows: 0,
            read_alone: Vec::new(),
            first_unit: Left(None),
            first_lsn: Left(None),
        })
    }

    pub(in crate::storage) fn reading_units(mut self, retries: u32, until: u64) -> Self {
        let data_units = (self.end - self.start) / IO_UNIT as u64 - 1;
        self.budget = (data_units > 1).then(|| retries.saturating_add(1));
        self.until = until;
        self
    }

    pub(in crate::storage) fn reading_ahead(mut self, buffers: usize) -> Self {
        self.depth = buffers.min(READ_DEPTH);
        self
    }

    pub(in crate::storage) fn ahead(&self, range: DeviceRange) -> bool {
        self.ahead.contains(&range)
    }

    pub(in crate::storage) fn turn_of(&self, range: DeviceRange) -> bool {
        let (held, first) = (self.held(), self.ahead.front() == Some(&range));
        self.decode.done()
            || held < self.windows && (first || held + self.ahead.len() <= self.windows)
    }

    pub(in crate::storage) fn reads_again(&self) -> bool {
        let due = |unit: &UnitRead| matches!(unit, UnitRead::Due(..));
        let units = || self.splits.iter().flat_map(|split| &split.units);
        self.decode.pending_reread().is_some() || units().any(due)
    }

    fn held(&self) -> usize {
        let (issued, released) = (self.issued, self.decode.released());
        (issued.checked_sub(released))
            .unwrap_or_else(|| panic!("{released} windows released of {issued} reads taken"))
    }

    pub(in crate::storage) fn reading_places(&mut self, places: std::sync::Arc<ReadPlaces>) {
        self.decode.reading_places(places);
    }

    pub(in crate::storage) fn expire(&mut self, now: u64) {
        if now <= self.until || self.budget.is_none() {
            return;
        }
        for unit in self.splits.iter_mut().flat_map(|split| &mut split.units) {
            match unit {
                UnitRead::Due(0, end) => *end = ReadEnd::Late,
                UnitRead::Outstanding(failures @ 0, end) => (*failures, *end) = (1, ReadEnd::Late),
                _ => {}
            }
        }
        self.hold();
    }

    pub(in crate::storage) fn read_alone(&self) -> &[u32] {
        &self.read_alone
    }

    /// The decode and replay estimate the construction checked against the budget, which the caller holds charged
    /// until the load is installed or dropped.
    pub fn bytes(&self) -> usize {
        self.bytes
    }

    /// The next read to submit, while fewer than [`READ_DEPTH`] are outstanding: the suffix blocks first, each read
    /// ending at the next window boundary, the region's wrap or its run's end, then the slot's bytes from the previous
    /// read's end to the next window boundary or the slot's end. A terminal names its read by its range, so a suffix
    /// read whose range a pending suffix read holds waits for that read's terminal. The reader returns a due
    /// single-unit read of a split window first, while fewer than [`READ_DEPTH`] reads are outstanding. Otherwise,
    /// while the decode holds a queued reread ([`Reread`]), the method returns an eligible queued reread or `None`
    /// (`RereadFirst`): a slot reread when fewer than [`READ_DEPTH`] reads are outstanding, and a suffix reread when
    /// fewer than `windows` windows are held as well. A suffix reread whose range a pending suffix read holds stays
    /// queued until that read's terminal.
    #[must_use]
    pub fn next_read(&mut self) -> Option<DeviceRange> {
        let held = self.held();
        let full = self.flight.len() + self.blocks.len() >= READ_DEPTH
            || held + self.ahead.len() >= self.windows.max(self.depth);
        let exhausted = self.next >= self.end && self.runs.is_empty();
        if self.decode.done() {
            return None;
        }
        if let Some(range) = self.unit_read() {
            return Some(range);
        }
        if self.decode.pending_reread().is_some() {
            return self.reread(held);
        }
        if full || exhausted {
            return None;
        }
        if let Some((lsn, end)) = self.runs.last_mut() {
            let ((first, region), unit) = (self.delta, IO_UNIT as u64);
            let byte = first + *lsn % region * unit;
            let room = (byte / self.read_len + 1) * self.read_len - byte;
            let count = (*end - *lsn).min(region - *lsn % region).min(room / unit);
            let range =
                DeviceRange::new(byte, (count * unit) as u32).expect("a block read is in range");
            if self.blocks.iter().any(|(pending, _)| *pending == range) {
                return None;
            }
            self.ahead.push_back(range);
            self.blocks.push((range, *lsn));
            *lsn += count;
            if lsn == end {
                self.runs.pop();
            }
            return Some(range);
        }
        let range = self.read_at(self.next);
        self.ahead.push_back(range);
        self.next = range.end();
        self.flight.push(range);
        Some(range)
    }

    fn read_at(&self, at: u64) -> DeviceRange {
        let window_end = (at / self.read_len + 1) * self.read_len;
        let len = window_end.min(self.end) - at;
        DeviceRange::new(at, len as u32).expect("a slot read is in range")
    }

    fn unit_read(&mut self) -> Option<DeviceRange> {
        if self.flight.len() + self.blocks.len() >= READ_DEPTH {
            return None;
        }
        let due = |unit: &UnitRead| matches!(unit, UnitRead::Due(..));
        let split = (self.splits.iter_mut()).find(|split| split.units.iter().any(due))?;
        let at = split.units.iter().position(due)?;
        let UnitRead::Due(failures, end) = split.units[at] else {
            return None;
        };
        split.units[at] = UnitRead::Outstanding(failures, end);
        let unit = IO_UNIT as u64;
        let byte = self.start + (u64::from(split.first) + at as u64) * unit;
        let range = DeviceRange::new(byte, unit as u32).expect("a slot read is in range");
        self.flight.push(range);
        Some(range)
    }

    fn admits_split(&mut self, first: u32, count: u32) -> bool {
        if self.budget.is_none() || self.decode.rereads(first, count) {
            return false;
        }
        self.split_windows += usize::from(count > 1);
        self.split_windows <= SPLIT_WINDOWS
    }

    fn split(&mut self, first: u32, count: u32, end: ReadEnd) -> Taken {
        let len = count as usize * UNIT_LEN;
        let mut bytes = self.decode.spare();
        bytes.reserve_exact(len);
        bytes.resize(len, 0);
        let due = match count {
            1 => self.failed_alone(first, 0, end),
            _ => UnitRead::Due(0, end),
        };
        self.splits.push(Split {
            first,
            bytes,
            units: vec![due; count as usize],
            confirms: false,
        });
        self.settled(self.splits.len() - 1)
    }

    fn failed_alone(&mut self, unit: u32, failures: u32, end: ReadEnd) -> UnitRead {
        self.failing += usize::from(failures == 0);
        let cap = LOST_UNITS.min(self.read_len as usize / IO_UNIT);
        let read = match self.budget {
            Some(budget) if self.failing <= cap => match failures + 1 >= budget {
                true => UnitRead::Lost,
                false => return UnitRead::Due(failures + 1, end),
            },
            _ => UnitRead::Unread,
        };
        self.first_unit.leave(unit, end);
        read
    }

    fn hold(&mut self) {
        self.budget = None;
        for split in &mut self.splits {
            for (unit, read) in (split.first..).zip(&mut split.units) {
                if let UnitRead::Due(_, end) = *read {
                    self.first_unit.leave(unit, end);
                    *read = UnitRead::Unread;
                }
            }
        }
    }

    fn unit_ended(&mut self, at: usize, place: usize, ended: Ended) -> Taken {
        let split = &mut self.splits[at];
        let UnitRead::Outstanding(failures, earlier) = split.units[place] else {
            unreachable!("a terminal names a unit read that is outstanding")
        };
        let unit = split.first + place as u32;
        let mut unread = |end| {
            self.first_unit.leave(unit, end);
            UnitRead::Unread
        };
        let read = match ended {
            Ended::Read(bytes) if failures == 0 && bytes.len() >= UNIT_LEN => {
                split.bytes[place * UNIT_LEN..][..UNIT_LEN].copy_from_slice(&bytes[..UNIT_LEN]);
                UnitRead::Read
            }
            Ended::Unreadable(end) if !split.confirms => self.failed_alone(unit, failures, end),
            Ended::Read(_) => unread(earlier),
            Ended::Failed(end) | Ended::Unreadable(end) => unread(end),
        };
        self.splits[at].units[place] = read;
        self.settled(at)
    }

    fn settled(&mut self, at: usize) -> Taken {
        let split = &self.splits[at];
        let holds = split.units.contains(&UnitRead::Unread)
            || (split.first == 0 && split.units[0] == UnitRead::Lost);
        if holds {
            self.hold();
        }
        match self.splits[at].closed() {
            true => Taken::window(self.close(at)),
            false => Taken::Split,
        }
    }

    fn close(&mut self, at: usize) -> Option<Work> {
        let Split {
            first,
            bytes,
            units,
            confirms,
        } = self.splits.swap_remove(at);
        let of = |class: UnitRead| {
            let places = (first..)
                .zip(&units)
                .filter(move |(_, unit)| **unit == class);
            places.map(|(unit, _)| unit).collect::<Vec<u32>>()
        };
        let range = (first, units.len() as u32);
        let classes = (of(UnitRead::Lost), of(UnitRead::Unread));
        if !confirms && classes.0.is_empty() && classes.1.is_empty() {
            self.read_alone.push(first);
        }
        self.decode.window_of(range, bytes, classes)
    }

    fn confirm_alone(&mut self, first: u32, count: u32, alone: Alone) -> Option<DeviceRange> {
        let class = |unit: u32| match unit {
            unit if alone.failed.contains(&unit) => UnitRead::Due(0, ReadEnd::Unconfirmed),
            unit if alone.lost.contains(&unit) => UnitRead::Lost,
            unit if alone.unread.contains(&unit) => UnitRead::Unread,
            _ => UnitRead::Read,
        };
        let units = (first..first + count).map(class).collect();
        self.splits.push(Split {
            first,
            bytes: alone.bytes,
            units,
            confirms: true,
        });
        if self.budget.is_none() {
            self.hold();
        }
        self.unit_read()
    }

    fn reread(&mut self, held: usize) -> Option<DeviceRange> {
        let unit = IO_UNIT as u64;
        if self.flight.len() + self.blocks.len() >= READ_DEPTH {
            return None;
        }
        let (first, region) = self.delta;
        let range = |lsn: u64, count: u64| {
            DeviceRange::new(first + lsn % region * unit, (count * unit) as u32)
                .expect("a block read is in range")
        };
        let (pending, windows) = (&self.blocks, self.windows);
        let free = |lsn: u64, count: u64| {
            held < windows && pending.iter().all(|(read, _)| *read != range(lsn, count))
        };
        match self.decode.take_reread(free)? {
            Reread::Units { first, count } => {
                if let Some(alone) = self.decode.take_alone(first) {
                    return self.confirm_alone(first, count, alone);
                }
                let at = self.start + u64::from(first) * unit;
                let range =
                    DeviceRange::new(at, count * unit as u32).expect("a slot read is in range");
                self.flight.push(range);
                Some(range)
            }
            Reread::Blocks { lsn, count } => {
                let range = range(lsn, count);
                self.issued += 1;
                self.blocks.push((range, lsn));
                Some(range)
            }
        }
    }

    /// Takes the buffer `bytes` of a completed read of `range`, which [`next_read`](Self::next_read) issued: a suffix
    /// read's bytes go to the decode's replay, and a slot read's into its window's decode job. A unit the buffer does
    /// not hold whole counts as unread. The buffer holds at most one window, as the reader's estimate counts it; a
    /// caller copies the read into `SlotDecode::spare`'s buffer.
    pub fn completed(&mut self, range: DeviceRange, bytes: Vec<u8>) -> Taken {
        debug_assert!(
            bytes.capacity() <= self.read_len as usize,
            "a read's buffer exceeds its charge"
        );
        self.ended(range, Ended::Read(bytes))
    }

    fn ended(&mut self, range: DeviceRange, ended: Ended) -> Taken {
        let count = range.byte_len() / IO_UNIT as u32;
        if let Some(at) = self.ahead.iter().position(|&read| read == range) {
            self.ahead.remove(at);
            self.issued += 1;
        }
        if let Some(at) = self.blocks.iter().position(|(issued, _)| *issued == range) {
            let (_, lsn) = self.blocks.swap_remove(at);
            let bytes = match ended {
                Ended::Read(bytes) => bytes,
                Ended::Failed(end) | Ended::Unreadable(end) => {
                    self.first_lsn.leave(lsn, end);
                    Vec::new()
                }
            };
            self.decode.blocks(lsn, u64::from(count), bytes);
            return Taken::Replay;
        }
        let at = range.start();
        let Some(flight) = self.flight.iter().position(|&read| read == range) else {
            let outstanding: Vec<_> = self.flight.iter().map(DeviceRange::start).collect();
            panic!("{range:?} is none of the outstanding reads starting at {outstanding:?}");
        };
        self.flight.swap_remove(flight);
        let first = ((at - self.start) / IO_UNIT as u64) as u32;
        let place = |split: &Split| {
            let place = first.checked_sub(split.first)? as usize;
            let outstanding = matches!(split.units.get(place)?, UnitRead::Outstanding(..));
            (count == 1 && outstanding).then_some(place)
        };
        let unit =
            (self.splits.iter().enumerate()).find_map(|(at, split)| Some((at, place(split)?)));
        if let Some((at, place)) = unit {
            return self.unit_ended(at, place, ended);
        }
        let bytes = match ended {
            Ended::Read(bytes) => {
                if bytes.len() < count as usize * UNIT_LEN {
                    self.hold();
                }
                bytes
            }
            Ended::Unreadable(end) if self.admits_split(first, count) => {
                return self.split(first, count, end);
            }
            Ended::Failed(end) | Ended::Unreadable(end) => {
                self.first_unit.leave(first, end);
                self.hold();
                Vec::new()
            }
        };
        Taken::window(self.decode.window(first, count, bytes))
    }

    pub fn waits(&self) -> bool {
        self.decode.waits() || self.splits.iter().any(Split::closed)
    }

    pub(crate) fn stated_in(
        &self,
        range: DeviceRange,
        bytes: &[u8],
    ) -> Option<crate::index::KeyPair> {
        let unsettled = range.start() == self.start && !self.decode.settled();
        let counts = |split: &Split| matches!(split.units[0], UnitRead::Outstanding(0, _));
        let unsettled =
            unsettled && (self.splits.iter().filter(|split| split.first == 0)).all(counts);
        let unit = bytes.get(..IO_UNIT).filter(|_| unsettled)?;
        self.decode.stated(unit)
    }

    #[must_use]
    pub fn resume(&mut self) -> Option<Work> {
        while let Some(at) = self.splits.iter().position(Split::closed) {
            let window = self.close(at);
            if window.is_some() {
                return window;
            }
        }
        self.decode.resume()
    }

    /// [`completed`](Self::completed) of a read of `range` whose device buffer holds `bytes`. The bytes are copied into
    /// `SlotDecode::spare`'s buffer, an emptied buffer of a landed window or a new one, which `reserve_exact` grows
    /// to the read's length when it is shorter. Every read lies inside one read window, so each buffer's capacity stays
    /// at most one window (BOUNDED).
    pub fn completed_copy(&mut self, range: DeviceRange, bytes: &[u8]) -> Taken {
        #[cfg(test)]
        COPIES.with(|copies| copies.set(copies.get() + 1));
        let mut copy = self.decode.spare();
        copy.reserve_exact(bytes.len());
        copy.extend_from_slice(bytes);
        self.completed(range, copy)
    }

    /// [`completed`](Self::completed) of a read of `range` that ended `end` without its bytes: each of its units or
    /// blocks counts as unread, the reader keeps `end` where it leaves the lowest of them unread, and the return and
    /// the reservation follow `completed`.
    pub fn failed(&mut self, range: DeviceRange, end: ReadEnd) -> Taken {
        #[cfg(test)]
        FAILED_READS.with(|failed| failed.set(failed.get() + 1));
        self.ended(range, Ended::Failed(end))
    }

    /// [`failed`](Self::failed) for a read whose `end` is the status Unrecovered Read Error, which the reader follows
    /// by reads of single units where [`admits_split`](Self::admits_split) or [`failed_alone`](Self::failed_alone)
    /// admits one.
    pub(in crate::storage) fn unreadable(&mut self, range: DeviceRange, end: ReadEnd) -> Taken {
        #[cfg(test)]
        FAILED_READS.with(|failed| failed.set(failed.get() + 1));
        self.ended(range, Ended::Unreadable(end))
    }

    /// The decode, whose jobs the caller runs on the recovery helpers.
    pub fn decode(&mut self) -> &mut SlotDecode {
        &mut self.decode
    }

    /// Whether every issued read completed and the decode is done.
    pub fn done(&self) -> bool {
        self.flight.is_empty() && self.blocks.is_empty() && self.decode.done()
    }

    /// The load of the slot and its suffix once [`done`](Self::done), as [`SlotDecode::finish`] states it: a unit that
    /// failed its check or its read loses only the entries with a row on it, and the load keeps the whole entries of
    /// the intact units the suffix left in place and the suffix's live entries under the guard's verdict.
    /// `None` when a helper failed a job or the allocator refused a guard, a window's chunks, a destination's room or a
    /// seal's scratch, so the caller keeps the record.
    /// The load names what left its lowest unread unit unread, and how the read that left its suffix's lowest missed
    /// LSN unread ended ([`SlotLoad::first_unit_read`]).
    #[must_use]
    pub fn finish(self) -> Option<SlotLoad> {
        debug_assert!(self.done(), "the reader finishes after its last read");
        let mut slot = self.decode.finish()?;
        slot.first_unit_read = self.first_unit.end_of(slot.first_unread_unit());
        slot.first_lsn_read = self.first_lsn.end_of(slot.suffix.first_missed);
        #[cfg(test)]
        if planted(Plant::AllOrNothing)
            && let Some(damage) = &slot.damage
        {
            let alarm = damage.alarm();
            slot.replace_verdict(alarm, None);
        }
        #[cfg(test)]
        if planted(Plant::OneShort)
            && let Some(chunk) = slot.shards.iter_mut().flatten().next()
        {
            *chunk = chunk.clone().without(&[0]);
        }
        Some(slot)
    }
}

#[cfg(test)]
#[path = "checkpoint_key_pair_tests.rs"]
mod key_pair_tests;
#[cfg(test)]
#[path = "checkpoint_pair_series_tests.rs"]
mod pair_series_tests;
#[cfg(test)]
#[path = "checkpoint_tests.rs"]
pub(crate) mod tests;
