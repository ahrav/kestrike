//! The mutation suffix of one tenure: the appender that packs membership mutations into delta blocks under the
//! capture mutex and refuses an append before its acknowledgment when the promise it would make cannot be kept.
//!
//! - SEQ-IS-LINEARIZATION: records take dense sequence numbers in append order under the capture mutex, which every
//!   membership change and capture start holds, so a cut sealed at `t0` lies between two records.
//! - UNIQUE-BLOCK: a log opens once, a sealed block takes the next LSN once and keeps its payload, which every
//!   attempt encodes to the same unit bytes. BLOCK-A-COMMAND: one write command carries one block, the first sealed
//!   block awaiting durability, and the log hands out no other until that block's write has ended durably. A failed
//!   block stays the queue's front, so it goes again ahead of every later one. A valid block therefore proves that
//!   every block below it was written, on every device kind (BLOCK-NAMES-COMMAND of `delta`).
//! - LSN-WITHIN-LIMIT: a log opens only at a start at or below `LSN_LIMIT` (`recovery::durable`), and an
//!   append is admitted only when its last block lies below the tenure's bound, at most `LSN_LIMIT + 1`. The last
//!   block is the head plus the record's block offset, computed with a saturating add: when the exact sum exceeds
//!   `u64::MAX`, the saturated value lies at or above the bound and the append returns `Exhausted`. The head of an
//!   open log therefore stays at or below `LSN_LIMIT + 1`, and every sealed block's LSN and every returned position
//!   at or below `LSN_LIMIT`. Each position lies below both sentinels, and each admitted block takes an LSN above
//!   every LSN the tenure issued before it, as UNIQUE-BLOCK requires.
//! - LATE-WRITE: on a device kind with a usual time for a journal write ([`Late`]) the queue holds `queue_blocks` while
//!   the write that is out is younger than twice that time. From then on each further usual time lends the queue one
//!   block more, up to the kind's most: a usual write would have made that room. Behind the late write each written block
//!   takes half a block of the loan back, and an empty queue ends it. So records that come at up to two thirds of the
//!   usual rate find room while the write is out and while the blocks that gathered behind it drain, and under a load
//!   above that rate the loan still ends.
//! - REFUSE-BEFORE-ACK: every refusal precedes any change. An append also refuses once its last block would lie
//!   `uncertified` blocks past the certified end, so the records a replay could count as unflushed tail stay bounded. A
//!   publication is refused when the bound on the set a replay could rebuild after it lies past the layout's entry cap
//!   `N_max` ([`past_entry_cap`](SuffixLog::past_entry_cap)). A replay keeps at most one entry for each slot of the
//!   pool, and the cap counts a checkpoint's extent rows at its placement and its entries, at most one per row, at a
//!   warm load. For a record that names a checkpoint and suffixes of this tenure alone the bound is the extent rows of
//!   the membership the publication leaves. Every entry a replay of that record keeps was a member when the last record
//!   the replay reads was appended, and the tenure's next checkpoint holds every member at its cut, a row for each of
//!   its extents. A publication is therefore refused while the membership it leaves holds rows past the cap, also when
//!   a replay of the stored record alone would stay within it. A tenure whose record names a checkpoint or a suffix of
//!   another tenure ([`inherits`](SuffixLog::inherits)) cannot count what a later load rebuilds from them: its warm load omits
//!   entries the record keeps and mistakes a suffix block for the unflushed tail. The tenure's bound is the slot count
//!   until a store step reads a record that
//!   names a checkpoint and suffixes of this tenure alone, and at least the membership's rows, so under an entry cap
//!   below the slot count it records no insert until then. So the set a replay rebuilds after every recorded
//!   publication stays within the entry cap of a checkpoint slot and of the warm load, and a layout whose entry cap
//!   covers the pool's slots refuses no publication of members of one extent under this rule.
//! - HOLD-UNTIL-DURABLE, the caller's obligation: an append returns the position of its record's last block, and the
//!   caller holds a retired slot until [`reusable`](super::reusable) admits that position against
//!   [`durable`](SuffixLog::durable). A refused removal removes nothing, so its entry stays live.

use std::collections::VecDeque;
use std::num::NonZeroU32;

use crate::net::ownership::Shard;

pub(crate) fn past_cap(inherited: bool, (rows, slots): (u64, usize), entry_cap: u64) -> bool {
    let replayed = if inherited {
        rows.max(slots as u64)
    } else {
        rows
    };
    replayed > entry_cap
}

use super::super::device::BlockWrite;
use super::super::record::Crc32c;
#[cfg(test)]
use super::delta::Record;
use super::delta::{
    Block, Cause, Change, Frame, Packer, UNIT_LEN, blocks, first_seq, replace_len, seal_under,
};
use super::durable::{LSN_LIMIT, advance, position};
use crate::failover::records::{Layout, Suffix};

/// The admission bounds of a tenure's suffix, in nanoseconds of the clock `record` and `flush_due` read. `queue_blocks`,
/// `uncertified` and the region's `J` are each at least the five blocks a REPLACE of `EXTENT_LIMIT` extents spans
/// from an empty block, or that record refuses `Body` on every attempt; admitting it also needs queue room for the
/// blocks already pending.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct SuffixLimits {
    /// With the sealed queue empty, `flush_due` seals the open block when its oldest record reaches or exceeds
    /// `flush_ns` nanoseconds of age.
    pub flush_ns: u32,
    /// Most blocks not yet durable, the open block included, where no write is late (LATE-WRITE).
    pub queue_blocks: usize,
    /// An append is refused while a block older than this is not durable; above `flush_ns`.
    pub oldest_ns: u64,
    /// Most blocks above the certified end: an append whose last block would lie at or past the certified end plus
    /// this is refused, so the acknowledged records a replay could count as an unflushed tail stay bounded.
    pub uncertified: u64,
    /// `rest_ns` caps the pacing deadline in nanoseconds from the open block's first record.
    pub rest_ns: u32,
}

impl SuffixLimits {
    pub fn bounded(&self) -> bool {
        self.queue_blocks > 0 && self.uncertified > 0 && self.oldest_ns > u64::from(self.flush_ns)
    }
}

/// The blocks past its first that the widest record spans under either block write, computed once for the process:
/// the search visits every fill of an open block.
pub fn widest_span() -> u64 {
    static SPAN: std::sync::LazyLock<u64> = std::sync::LazyLock::new(|| {
        Packer::widest(BlockWrite::Atomic).max(Packer::widest(BlockWrite::Sealed)) as u64
    });
    *SPAN
}

/// INVALIDATE-ROOM keeps at most 32 blocks and at most one block per 128 region blocks.
pub(crate) const INVALIDATE_ROOM: (u64, u64) = (32, 128);

fn kept(j: u64) -> u64 {
    let (most, part) = INVALIDATE_ROOM;
    most.min(j / part)
}

/// `BOUND_VERSION` identifies the suffix bound.
pub const BOUND_VERSION: u32 = 2;

const SPARE: u64 = 4;

/// The usual time of a journal write on a device kind, and the most blocks that the queue holds behind a later one
/// (LATE-WRITE).
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) struct Late {
    pub usual_ns: NonZeroU32,
    pub most: u16,
}

/// A tenure's suffix blocks not yet durable, of the queue bound, and the age in nanoseconds of the oldest one's first
/// record on the clock the log's appends read: 0 when every block is durable, `None` when the clock sample failed or
/// read earlier than that record.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct SuffixBacklog {
    pub blocks: u64,
    pub limit: u64,
    pub age_ns: Option<u64>,
}

/// How a tenure's suffix log stands behind a record it does not take, as the journal's room reads a shortage at a
/// PUT's reservation and as a publication the log refuses reads it ([`SuffixLog::shortage`]).
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum SuffixShort {
    /// The fallback for every refusal that is not the unopened log's: an open log short of room for the record, an
    /// open log with room that refuses for a full queue, a stalled block or the record's body, and a log closed
    /// behind its open. It is no reading that the journal lacked space.
    Room,
    /// The tenure requires the log and it never opened; its open clears the state.
    Unopened,
}

impl SuffixShort {
    /// `of_stamp` expects a [`room_stamp`](SuffixLog::room_stamp) with bit 0 set. Bit 1 is then set only while the log
    /// awaits its first open.
    pub(crate) fn of_stamp(stamp: u64) -> Self {
        match stamp & 2 {
            0 => Self::Room,
            _ => Self::Unopened,
        }
    }
}

/// Why an append was refused. A refusal changes nothing.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum SuffixRefusal {
    Closed,
    /// The record never fits: no body, more blocks than the queue, the region or the uncertified bound holds, or
    /// parts past `u16::MAX`.
    Body,
    /// The record's last block would pass the tenure's bound, which a handoff to a new tenure clears, or
    /// `LSN_LIMIT`.
    Exhausted,
    /// The record's last block would reach or exceed `capacity`. Raising the settled floor can free capacity up to the
    /// tenure's bound.
    Capacity,
    /// The record's last block would reach the reserved end; an extension clears it.
    Reserved,
    /// The record's last block would lie `uncertified` or more blocks past the certified end; writing the waiting
    /// blocks and then certifying the durable prefix clears it.
    Uncertified,
    /// The queue holds its bound of blocks; a write clears it.
    Queue,
    /// A record has waited unflushed past the stall bound; sealing the open block and writing it clears it.
    Stalled,
}

/// Whether the planted defect that drops the queue check is set; false outside tests.
fn unbounded_queue() -> bool {
    #[cfg(test)]
    return NO_QUEUE.with(std::cell::Cell::get);
    #[cfg(not(test))]
    false
}

#[cfg(test)]
thread_local! {
    /// A planted defect: an append ignores the queue bound.
    pub(crate) static NO_QUEUE: std::cell::Cell<bool> = const { std::cell::Cell::new(false) };
    /// A planted defect: the capacity ignores the floor, so the tenure's blocks reuse units of history a replay of
    /// the settled record still reads, as a release of that history by elapsed time would allow.
    pub(crate) static FLOORLESS: std::cell::Cell<bool> = const { std::cell::Cell::new(false) };
    /// A planted defect: the log takes a block for ended while its write is out, and hands out the next one.
    pub(crate) static SENDS_AHEAD: std::cell::Cell<bool> = const { std::cell::Cell::new(false) };
    /// A planted defect: no late write lends the queue a block.
    pub(crate) static LENDS_NONE: std::cell::Cell<bool> = const { std::cell::Cell::new(false) };
    static SEALED_CUT: std::cell::Cell<u64> = const { std::cell::Cell::new(0) };
}

/// `sealed_cut` returns the cut that the last [`SuffixLog::seal_cut`] on this thread returned.
#[cfg(test)]
pub(crate) fn sealed_cut() -> u64 {
    SEALED_CUT.with(std::cell::Cell::get)
}

/// A sealed block awaiting durability, with the time its first record was appended. The delta writer's
/// [`take_within`](SuffixLog::take_within) encodes the unit from the payload into the buffer of each write attempt.
#[derive(Debug)]
struct Sealed {
    lsn: u64,
    since: u64,
    payload: Vec<u8>,
}

/// The appender; see the module documentation. `Default` is the unopened, unrequired log, which refuses every append
/// and seals a cut at LSN 0. A warm install and a proof `cut_intact` returns require the log, so every logical membership
/// change is recorded or refused from then on, and the tenure opens it once its record names a checkpoint, which
/// for a tenure with none is after its first Publish. A capture pass that starts after an unrecorded change released an
/// earlier pass [holds](Self::hold) the log required while it runs, so no unrecorded change can release it.
#[derive(Debug, Default)]
pub struct SuffixLog {
    /// The limits and the region's `J`, while admission is open.
    open: Option<(SuffixLimits, u64)>,
    /// Whether the tenure's membership changes need this log: set by [`require`](Self::require) or an open and kept
    /// by a close, so while it is set every logical membership change is recorded or refused.
    required: bool,
    /// Whether `required` stands only because the capture pass in flight holds the log required until it ends: set
    /// by [`hold`](Self::hold), and cleared by [`require`](Self::require) and an open, whose requirement outlasts
    /// the pass.
    held: bool,
    /// The region's `J`, its first prefix unit, `9 + K·S`, and the flush interval, kept after a close so sealed
    /// blocks keep draining at the same pace.
    region: (u64, u64, u64),
    /// The block identity's crc and shard, kept after a close so the sealed blocks still encode.
    identity: Option<(Crc32c, Shard)>,
    /// The layout the log opened over, whose delta region maps each block to its prefix unit; kept after a close,
    /// so the delta writer checks it against the layout its volume admits for every block it drains.
    layout: Option<Layout>,
    /// Whether the store's record names a checkpoint or a suffix of another tenure, whose replay this tenure cannot
    /// count: set by [`inherits`](Self::inherits).
    inherited: bool,
    session: u64,
    /// The tenure's first LSN, the open block's, the reserved end and the capacity.
    start: u64,
    head: u64,
    reserved: u64,
    capacity: u64,
    seq: u64,
    packer: Packer,
    /// The buffer an appended entry's overlap check sorts in, kept for its capacity.
    spans: Vec<u64>,
    /// When the open block's first record was appended.
    opened: Option<u64>,
    sealed: VecDeque<Sealed>,
    outstanding: Option<u64>,
    late: Option<Late>,
    /// When the outstanding write went out, on the clock that [`record`](Self::record) reads, and the usual times that it
    /// had been out at the last [`look`](Self::look).
    sent: u64,
    out: u16,
    /// The half blocks that ended late writes still lend the queue.
    lent: u16,
    /// The open block goes ahead of its flush interval while its LSN lies below this ([`hasten`](Self::hasten)).
    urged: u64,
    durable: u64,
    /// The end the store records as certified for this tenure's suffix.
    certified: u64,
    /// `asked` holds the most blocks past the head that an [`admits_puts`](Self::admits_puts) call found short
    /// since the last [`extend`](Self::extend), which clears it.
    asked: u32,
    ring: Ring,
    pace: (u64, u64),
    paid_to: u64,
    /// `invalidates` is true while the open block holds the REMOVE records of INVALIDATEs alone.
    invalidates: bool,
    short_form: bool,
}

#[derive(Debug, Default, Clone, Copy, PartialEq, Eq)]
enum Ring {
    #[default]
    Once,
    Turns,
    Ended,
}

impl SuffixLog {
    /// The log writes removals in short form when `short_form` is true.
    pub fn under(short_form: bool) -> Self {
        Self {
            short_form,
            ..Self::default()
        }
    }

    /// Opens an unopened log at `suffix`, the tenure's recorded suffix whose `end` is the reserved end and whose
    /// `certified` is the certified end, over the delta region of `layout` and required history from `floor`, and
    /// returns whether admission opened. Limits with no queue block or no uncertified block, a layout with no delta
    /// block, a stall bound at or below the flush interval, a suffix of session 0, one certified past its start,
    /// whose blocks this log never wrote, or one that starts below `floor`, whose first blocks no replay from that
    /// floor reads, place the log at `suffix.start` with admission closed and leave it unopened, still required when
    /// it was. If `suffix.start` exceeds `LSN_LIMIT`, the highest LSN a tenure's journal issues, the log sets its head to
    /// `suffix.start` and stays closed (LSN-WITHIN-LIMIT). A used log is unchanged.
    pub fn open(
        &mut self,
        (crc, shard): (Crc32c, Shard),
        (limits, layout): (SuffixLimits, &Layout),
        suffix: Suffix,
        floor: u64,
    ) -> bool {
        if !self.place(suffix.start) {
            return false;
        }
        let j = blocks(layout);
        let bounded = limits.bounded() && j > 0;
        let valid = bounded
            && suffix.session != 0
            && suffix.certified == suffix.start
            && suffix.start >= floor
            && suffix.start <= LSN_LIMIT;
        if valid {
            self.open = Some((limits, j));
            (self.required, self.held) = (true, false);
            self.session = suffix.session;
            self.region = (j, layout.units - j, u64::from(limits.flush_ns));
            self.identity = Some((crc, shard));
            self.layout = Some(*layout);
        }
        self.covered(floor);
        self.extend(suffix.end);
        valid
    }

    pub(crate) fn block_write(&self) -> BlockWrite {
        self.packer.write()
    }

    pub(crate) fn tenure(&self) -> Option<(Shard, u64)> {
        self.identity.map(|(_, shard)| (shard, self.session))
    }

    /// Returns `true` if the log's pair differs from `pair`, or if the log opened and is pairless. An unopened log
    /// returns `false` for every `pair`. A log takes a record only once it opened.
    pub(crate) fn of_another(&self, pair: (Shard, u64)) -> bool {
        match self.tenure() {
            Some(own) => own != pair,
            None => self.session != 0,
        }
    }

    /// The layout the log opened over; `None` for a log that never opened, which maps no block to a unit.
    pub(crate) fn layout(&self) -> Option<Layout> {
        self.layout
    }

    /// A planted state no production path builds: the log keeps its blocks and loses its pair, so
    /// [`tenure`](Self::tenure) reads `None` over a log that holds a record.
    #[cfg(test)]
    pub(crate) fn drop_pair(&mut self) {
        self.identity = None;
    }

    /// Sets the packer of an unused log to pack under `write`: a log that never opened, holds no sealed or outstanding
    /// block and whose packer holds no record. A used log keeps its packer and the encoding it packs under.
    pub fn seals(&mut self, write: BlockWrite) {
        let unused = self.session == 0
            && self.sealed.is_empty()
            && self.outstanding.is_none()
            && self.packer.empty();
        if unused && write != self.packer.write() {
            self.packer = Packer::under(write);
        }
    }

    /// Sets the first LSN, head, durable prefix and certified end of a log that never opened to `start` and returns
    /// `true`; returns `false` and changes nothing for a log that opened or holds a block.
    pub fn place(&mut self, start: u64) -> bool {
        let unopened = self.session == 0 && self.sealed.is_empty() && self.outstanding.is_none();
        if unopened {
            (self.start, self.head) = (start, start);
            (self.durable, self.certified) = (start, start);
        }
        unopened
    }

    /// Marks the tenure's history required before the log opens: from now on every logical membership change is
    /// recorded once the log opens, and refused `Closed` until then and after a close.
    pub fn require(&mut self) {
        (self.required, self.held) = (true, false);
    }

    /// Sets whether the capture pass in flight holds the log required. A hold on an unrequired log requires it, so
    /// every logical membership change is recorded once the log opens and refused `Closed` until then. Ending the
    /// hold withdraws that requirement and leaves one that [`require`](Self::require) or an open made.
    pub fn hold(&mut self, held: bool) {
        if held && !self.required {
            (self.required, self.held) = (true, true);
        } else if !held && self.held {
            (self.required, self.held) = (false, false);
        }
    }

    /// Whether every logical membership change must be recorded or refused: the log was required, opened or held.
    pub fn required(&self) -> bool {
        self.required
    }

    /// How the log is short for a record it does not take: `Unopened` while it is required and never opened, when it
    /// holds no layout, and `Room` otherwise, a log closed behind its open among them. The one reading of that state:
    /// the journal's room at a PUT's reservation and a publication the log refuses both take it here, so the two
    /// name one cause for one log.
    pub fn shortage(&self) -> SuffixShort {
        if self.unopened() {
            SuffixShort::Unopened
        } else {
            SuffixShort::Room
        }
    }

    /// `unopened` returns true while the tenure requires the log and awaits its first successful [`open`](Self::open).
    pub(crate) fn unopened(&self) -> bool {
        self.required && self.layout.is_none()
    }

    /// Records whether the store's record names a checkpoint or a suffix of another tenure, `inherited`. The
    /// membership of a tenure that loaded such a record warm is what one load restored, and a later load of the
    /// record can rebuild other entries: those the conversion omitted, those of a checkpoint unit that failed its
    /// checks, and those of a suffix block the load took for the unflushed tail. While `inherited`,
    /// [`past_entry_cap`](Self::past_entry_cap) bounds the replayed set by the pool's slot count. For a record
    /// that names a checkpoint and suffixes of this tenure alone the bound is the membership: a replay of it keeps
    /// only entries that were members, and the tenure's next checkpoint holds every member at its cut.
    pub fn inherits(&mut self, inherited: bool) {
        self.inherited = inherited;
    }

    /// Whether the bound on the set a replay could rebuild, after a publication that leaves a membership of `rows`
    /// extent rows in a pool of `slots` slots, lies past the entry cap of the layout the open log records over. The
    /// cap counts rows at a checkpoint's placement and entries, at most one per row, at a warm load; no checkpoint
    /// slot holds a set past it and no warm load admits one, so the publication is refused before any change. The
    /// bound is `rows` for a record of this tenure alone, which covers a replay of the stored record and the
    /// tenure's next checkpoint of its membership. While the record names a checkpoint or a suffix of another
    /// tenure it is also at least `slots`, the entries a replay keeps, which share no slot. False while admission
    /// is not open, when `record` refuses every change.
    pub fn past_entry_cap(&self, rows: u64, slots: usize) -> bool {
        let entry_cap = self.layout.map_or(0, |layout| u64::from(layout.entries));
        self.open.is_some() && past_cap(self.inherited, (rows, slots), entry_cap)
    }

    /// Closes admission and drops the open block with every record in it; the sealed blocks keep draining through
    /// [`take_within`](Self::take_within) and [`written`](Self::written). The log stays required.
    pub fn close(&mut self) {
        let packer = Packer::under(self.packer.write());
        (self.open, self.opened, self.packer) = (None, None, packer);
    }

    pub fn covered(&mut self, floor: u64) {
        #[cfg(test)]
        let floorless = FLOORLESS.with(std::cell::Cell::get);
        #[cfg(not(test))]
        let floorless = false;
        if let Some((_, j)) = self.open {
            let base = match self.ring {
                Ring::Turns if floorless => u64::MAX,
                Ring::Turns => floor.min(self.durable),
                Ring::Once | Ring::Ended if floorless => self.start,
                Ring::Once | Ring::Ended => floor.min(self.start),
            };
            let capacity = base.saturating_add(j);
            self.capacity = self.capacity.max(capacity.min(LSN_LIMIT + 1));
        }
    }

    /// Raises the reserved end to `end`, bounded by the capacity, after the store recorded it.
    pub fn extend(&mut self, end: u64) {
        self.reserved = self.reserved.max(end.min(self.capacity));
        self.asked = 0;
    }

    /// The LSN of the open block: the next block sealed takes it.
    pub fn head(&self) -> u64 {
        self.head
    }

    /// The suffix the log admits against: its session, start, certified end and reserved end.
    pub fn recorded(&self) -> Suffix {
        Suffix {
            session: self.session,
            start: self.start,
            certified: self.certified,
            end: self.reserved,
        }
    }

    #[cfg(test)]
    pub fn reserved(&self) -> u64 {
        self.reserved
    }

    /// Every block of the tenure below this LSN is durable.
    pub fn durable(&self) -> u64 {
        self.durable
    }

    /// With admission open, the pending blocks (including the open block), the queue's bound at the last
    /// [`look`](Self::look), or the pending blocks where a later record found it longer (LATE-WRITE), and the oldest
    /// pending block's age at the time `now` samples, a raw difference on the nanosecond clock that `append` and
    /// `flush_due` read, which differs from `take_within`'s poll tick. `now` runs only when a block is pending; with
    /// every block durable the age reads 0, and a failed sample or one earlier than the oldest block's first record
    /// reads the age `None`.
    pub fn backlog(&self, now: impl FnOnce() -> Option<u64>) -> Option<SuffixBacklog> {
        let (limits, _) = self.open?;
        let blocks = self.sealed.len() as u64 + u64::from(self.opened.is_some());
        Some(SuffixBacklog {
            blocks,
            limit: blocks.max(self.queue(self.out, limits) as u64),
            age_ns: match self.oldest_pending() {
                Some(since) => now().and_then(|now| now.checked_sub(since)),
                None => Some(0),
            },
        })
    }

    /// When the oldest block not yet durable took its first record: the front sealed block, else the open block.
    fn oldest_pending(&self) -> Option<u64> {
        (self.sealed.front().map(|block| block.since)).or(self.opened)
    }

    /// A record counts as pending while any part of it lies in a pending block. The count runs from the record
    /// whose part begins the oldest pending block through the last record appended, and reads 0 while every block
    /// is durable.
    pub fn pending_records(&self) -> u64 {
        let sealed = self.sealed.front().map(|block| &block.payload);
        let oldest = sealed.unwrap_or(&self.packer.open);
        first_seq(oldest).map_or(0, |first| self.seq.saturating_sub(first))
    }

    /// Whether admission is open: an append is recorded or refused, never left unrecorded.
    #[cfg(any(test, feature = "measure"))]
    pub fn is_open(&self) -> bool {
        self.open.is_some()
    }

    /// The sequence number the next appended record takes.
    #[cfg(test)]
    pub fn next_seq(&self) -> u64 {
        self.seq
    }

    /// Raises the certified end to `end`, at most the durable prefix, after the store recorded it.
    pub fn certified(&mut self, end: u64) {
        self.certified = self.certified.max(end.min(self.durable));
    }

    /// Whether the open log holds a durable block above its certified end.
    pub fn certifiable(&self) -> bool {
        self.open.is_some() && self.durable > self.certified
    }

    /// Whether the log holds no record: no open block and no block awaiting durability.
    pub fn idle(&self) -> bool {
        self.opened.is_none() && self.sealed.is_empty()
    }

    /// A start replays `head - cut` sealed blocks plus the open block if it holds a record. `blocks_from` returns
    /// `None` if the log is closed or `head < cut`.
    pub fn blocks_from(&self, cut: u64) -> Option<u64> {
        let sealed = self.head.checked_sub(cut)?;
        (self.open.is_some()).then(|| sealed.saturating_add(u64::from(self.opened.is_some())))
    }

    /// Returns `true` when a sealed block awaits its write and the outstanding write count is zero.
    pub fn pending(&self) -> bool {
        self.outstanding.is_none() && !self.sealed.is_empty()
    }

    /// The prefix unit that holds LSN `lsn`: `9 + K·S + lsn mod J`; `None` for a log that never opened.
    pub fn unit(&self, lsn: u64) -> Option<u64> {
        let (j, first, _) = self.region;
        (j > 0).then(|| first + lsn % j)
    }

    /// When the delta writer must next look at the log: now for a sealed block waiting for its write, and the open
    /// block's flush time once it holds records. `None` while the log holds no record or only the outstanding write, whose
    /// terminal wakes the writer. On a kind whose late writes lend the queue blocks, a log with a write out answers the
    /// time of the next loan that a queue with no room for the widest record waits for, and `None` where none comes.
    pub fn due(&self) -> Option<u64> {
        if self.pending() {
            return Some(0);
        }
        if self.outstanding.is_some() && self.late.is_some() {
            return self.lends_at();
        }
        self.opened.map(|opened| {
            let aged = match self.urged > self.head {
                true => opened,
                false => opened.saturating_add(self.flush_ns()),
            };
            aged.max(self.paced(opened))
        })
    }

    /// Counts the time of the outstanding write at `now`, a time of the clock that [`record`](Self::record) reads, under
    /// the kind's `late`.
    pub(crate) fn look(&mut self, now: u64, late: Option<Late>) {
        self.late = late;
        #[cfg(test)]
        if LENDS_NONE.get() {
            self.late = None;
        }
        self.out = self.out_for(now);
    }

    /// The usual times that the outstanding write has been out at `now`.
    fn out_for(&self, now: u64) -> u16 {
        let times = self.late.zip(self.outstanding).map_or(0, |(late, _)| {
            now.saturating_sub(self.sent) / u64::from(late.usual_ns.get())
        });
        u16::try_from(times).unwrap_or(u16::MAX)
    }

    /// The queue's bound with a write that has been out for `out` usual times (LATE-WRITE).
    fn queue(&self, out: u16, limits: SuffixLimits) -> usize {
        let base = limits.queue_blocks;
        let lent = usize::from(self.lent / 2) + usize::from(out.saturating_sub(1));
        let most = self.late.map_or(0, |late| u64::from(late.most));
        base.max((base + lent).min(most.min(limits.uncertified) as usize))
    }

    /// When the outstanding write next lends a block to a queue that lacks the widest record's room.
    fn lends_at(&self) -> Option<u64> {
        let ((limits, _), late) = self.open.zip(self.late)?;
        let full = self.outstanding.is_some() && !self.queue_holds_widest(limits);
        (full && self.queue(self.out, limits) < usize::from(late.most)).then(|| {
            let next = u64::from(self.out.max(1)) + 1;
            self.sent
                .saturating_add(u64::from(late.usual_ns.get()) * next)
        })
    }

    /// Ends the outstanding write at the last look and keeps what it lent.
    fn ended(&mut self) {
        let most = self.late.map_or(0, |late| late.most);
        let lent = self.out.saturating_sub(1).min(most) * 2;
        self.lent = (self.lent + lent).min(2 * most);
        (self.outstanding, self.out) = (None, 0);
    }

    /// [Hastens](Self::hasten) the open block of a log whose flush interval is longer than the cap of its pace, as a
    /// rotating disk's is. Work that waits for a record in that block asks for it. Any other log's block goes at its
    /// own short interval.
    pub fn ask(&mut self) {
        let gathers = (self.open).is_some_and(|(limits, _)| limits.flush_ns > limits.rest_ns);
        if gathers {
            self.hasten(self.head);
        }
    }

    /// Makes `block` go ahead of the flush interval: the open block is sealed at the next [`flush_due`](Self::flush_due)
    /// that finds no sealed block ahead of it and its pace passed. A sealed block waits for nothing but the blocks
    /// ahead of it, so the call changes nothing there, nor for a durable block or an open block with no record. The
    /// call moves no end of the log.
    pub fn hasten(&mut self, block: u64) {
        if block == self.head && self.opened.is_some() {
            self.urged = block + 1;
        }
    }

    pub fn paces(&mut self, pass_ns: u64, margin: u64) {
        let blocks = u128::from(self.region.0.saturating_sub(margin)) * u128::from(SPARE - 1);
        let charged = u128::from(pass_ns) * u128::from(2 * SPARE);
        self.pace = match charged.checked_div(blocks) {
            Some(cost) => (u64::try_from(cost).unwrap_or(u64::MAX), pass_ns / SPARE),
            None => (0, 0),
        };
    }

    fn paced(&self, opened: u64) -> u64 {
        if self.rests() {
            return u64::MAX;
        }
        let (cost, lead) = self.pace;
        match self.ring == Ring::Turns && cost > 0 {
            true => {
                let rest = self.open.map_or(0, |(limits, _)| u64::from(limits.rest_ns));
                let rested = opened.saturating_add(cost.min(rest));
                (self.paid_to.saturating_sub(lead)).min(rested)
            }
            false => 0,
        }
    }

    /// Whether the open block waits for room past its flush interval (INVALIDATE-ROOM).
    fn rests(&self) -> bool {
        let shut = |(_, j)| {
            let kept = kept(j);
            kept > 0 && self.under_capacity() <= widest_span() + kept
        };
        self.invalidates && self.urged <= self.head && self.open.is_some_and(shut)
    }

    /// A checkpoint is due when advancing the floor could raise the capacity: the reserved end has reached the
    /// capacity allowed by a settled floor, that capacity is below the tenure's bound, and the head is within
    /// `margin` blocks of capacity.
    pub fn publication_due(&self, margin: u64) -> bool {
        self.open.is_some_and(|(_, j)| {
            self.reserved >= self.capacity
                && self.capacity < self.exhausted(j)
                && self.head.saturating_add(margin) >= self.capacity
        })
    }

    /// The flush interval, `0` for a log that never opened; a close keeps it.
    pub fn flush_ns(&self) -> u64 {
        self.region.2
    }

    pub fn capacity(&self) -> u64 {
        self.capacity
    }

    pub fn handoff_due(&self, margin: u64) -> bool {
        self.open.is_some_and(|(_, j)| {
            let bound = self.exhausted(j);
            self.head.saturating_add(margin) >= bound
                || (self.capacity.saturating_add(margin) >= bound && self.publication_due(margin))
        })
    }

    /// `widest_left()` counts widest records whose last block lies strictly below both the reserved end and the
    /// certified end plus `uncertified`. A record moves the head by at most [`widest_span`] blocks, so `k` records
    /// fit when `k * widest_span()` is strictly less than the distance from `head` to the smaller end.
    pub fn widest_left(&self) -> u64 {
        self.left().saturating_sub(1) / widest_span()
    }

    fn left(&self) -> u64 {
        let uncertified = self.open.map_or(0, |(limits, _)| limits.uncertified);
        let end = (self.reserved).min(self.certified.saturating_add(uncertified));
        end.saturating_sub(self.head)
    }

    fn under_capacity(&self) -> u64 {
        self.capacity.saturating_sub(self.head)
    }

    /// `holds` checks whether the suffix can accommodate `beside` additional blocks while preserving INVALIDATE-ROOM
    /// and room for one widest record per PUT.
    fn holds(&mut self, (limits, j): (SuffixLimits, u64), puts: u64, beside: u64) -> bool {
        let blocks = (puts.saturating_mul(widest_span())).saturating_add(beside);
        if self.left() > blocks {
            return self.under_capacity() > blocks.saturating_add(kept(j));
        }
        if self.reserved < self.capacity && blocks < limits.uncertified {
            let blocks = u32::try_from(blocks + 1).unwrap_or(u32::MAX);
            self.asked = self.asked.max(blocks);
        }
        false
    }

    /// INVALIDATE-ROOM budgets one additional block for the removal record.
    pub fn admits_removal(&mut self, puts: u64) -> bool {
        let owed = |(_, j): (SuffixLimits, u64)| puts > 0 || kept(j) > 0;
        let open = self.open.filter(|open| owed(*open));
        open.is_none_or(|open| self.holds(open, puts, 1))
    }

    pub fn admits_puts(&mut self, puts: u64) -> bool {
        if self.open.is_none() && self.required {
            return false;
        }
        let Some(open) = self.open else {
            return true;
        };
        puts == 0 || (self.holds(open, puts, 0) && self.queue_holds_widest(open.0))
    }

    fn queue_holds_widest(&self, limits: SuffixLimits) -> bool {
        let bound = self.queue(self.out, limits) as u64;
        let span = widest_span().min(bound.saturating_sub(1));
        (self.sealed.len() as u64)
            .saturating_add(1)
            .saturating_add(span)
            <= bound
    }

    /// `awaits_room` reports a recoverable admission shortage for one widest-body record. A `true` result signals
    /// the publisher to wait for [`room_stamp`](Self::room_stamp) to change before retrying.
    pub fn awaits_room(&mut self) -> bool {
        let short = self.short();
        if short == Some(SuffixShort::Room) {
            self.admits_puts(1);
        }
        short.is_some()
    }

    fn holds_widest(&self, limits: SuffixLimits) -> bool {
        self.widest_left() >= 1 && self.queue_holds_widest(limits)
    }

    fn short(&self) -> Option<SuffixShort> {
        self.short_and_spent().0
    }

    fn short_and_spent(&self) -> (Option<SuffixShort>, bool) {
        let Some((limits, j)) = self.open else {
            let short = self.unopened().then_some(SuffixShort::Unopened);
            return (short, self.session != 0);
        };
        let spent =
            self.reserved >= self.exhausted(j) && self.under_capacity() <= widest_span() + kept(j);
        if self.holds_widest(limits) {
            return (None, spent);
        }
        let below = self.reserved.saturating_sub(self.head).saturating_sub(1);
        let returns = self.reserved < self.exhausted(j) || below >= widest_span();
        (returns.then_some(SuffixShort::Room), spent)
    }

    /// `room_stamp` changes when a completed write frees queue blocks and raises the durable end, when the
    /// certified or the reserved end rises, and when admission closes. The low bit is set while
    /// [`awaits_room`](Self::awaits_room) returns true, and the next bit while admission is closed.
    pub fn room_stamp(&self) -> u16 {
        let ends = (self.durable)
            .wrapping_add(self.certified)
            .wrapping_add(self.reserved);
        let (short, spent) = self.short_and_spent();
        let word = ends.wrapping_mul(16)
            | u64::from(self.required) << 3
            | u64::from(spent) << 2
            | u64::from(self.open.is_none()) << 1
            | u64::from(short.is_some());
        word as u16
    }

    fn exhausted(&self, j: u64) -> u64 {
        let once = self.start.saturating_add(j);
        match self.ring {
            Ring::Turns => LSN_LIMIT + 1,
            Ring::Once => once.min(LSN_LIMIT + 1),
            Ring::Ended => once.max(self.capacity).min(LSN_LIMIT + 1),
        }
    }

    pub fn bound(&self) -> u64 {
        self.exhausted(self.region.0)
    }

    /// For a log that turns, the floor its capacity counts: the capacity less the region's `J` blocks.
    pub fn turning(&self) -> Option<u64> {
        let (_, j) = self.open?;
        (self.ring == Ring::Turns).then(|| self.capacity.saturating_sub(j))
    }

    pub fn exit_reach(&self) -> u64 {
        self.region.0 / 2
    }

    pub fn headroom(&self) -> Option<(u64, u64)> {
        let (_, j) = self.open?;
        let bound = self.exhausted(j);
        let short = bound.saturating_sub(self.capacity);
        Some((self.capacity.min(bound).saturating_sub(self.head), short))
    }

    /// Whether the tenure should record a higher reserved end: the head is within `margin` blocks of it and the
    /// capacity admits more.
    #[cfg(test)]
    pub fn needs_extension(&self, margin: u64) -> bool {
        self.open.is_some()
            && self.reserved < self.capacity
            && self.head.saturating_add(margin) >= self.reserved
    }

    pub fn extension(&self, step: u64, margin: u64) -> Option<u64> {
        self.extension_at((self.head, self.durable), step, margin)
    }

    pub fn extension_at(&self, (head, durable): (u64, u64), step: u64, margin: u64) -> Option<u64> {
        let end = head.saturating_add(step).min(self.capacity);
        let asked = head.saturating_add(u64::from(self.asked));
        let asked = self.reserved < asked && asked <= end;
        let near = self.open.is_some()
            && self.reserved < self.capacity
            && (asked || head.saturating_add(margin) >= self.reserved);
        let due = near || self.certification_due_at((head, durable), margin);
        (due && end > self.reserved).then_some(end)
    }

    pub fn certification_due(&self, margin: u64) -> bool {
        self.certification_due_at((self.head, self.durable), margin)
    }

    fn certification_due_at(&self, (head, durable): (u64, u64), margin: u64) -> bool {
        self.open.is_some_and(|(limits, _)| {
            durable > self.certified
                && head.saturating_add(margin) >= self.certified.saturating_add(limits.uncertified)
        })
    }

    /// The capture path calls `suffix_wake` when [`record`](Self::record) changes the tuple returned by `published_state`.
    pub(crate) fn published_state(&self) -> (u64, Option<u64>, bool) {
        (self.head, self.opened, self.invalidates)
    }

    pub fn ends_stamp(&self) -> u64 {
        let ends = [
            self.durable,
            self.certified,
            self.reserved,
            self.capacity,
            u64::from(self.asked) << 32,
        ];
        ends.iter()
            .fold(self.head, |sum, end| sum.wrapping_add(*end))
    }

    #[cfg(test)]
    pub fn append(&mut self, now: u64, record: &Record) -> Result<u64, SuffixRefusal> {
        let frame = self.frame(record.change())?;
        self.record(now, record.change(), frame)
    }

    pub fn frame(&mut self, change: Change<'_>) -> Result<Frame, SuffixRefusal> {
        self.open.ok_or(SuffixRefusal::Closed)?;
        (change.frame(self.short_in(), &mut self.spans)).ok_or(SuffixRefusal::Body)
    }

    pub(super) fn short_in(&self) -> Option<u64> {
        self.short_form.then_some(self.session)
    }

    /// Appends the record of `change`, whose [`frame`](Self::frame) is `frame`, at time `now`, no earlier than any
    /// earlier call's, and returns the position of its last block.
    ///
    /// # Errors
    ///
    /// `Closed`, `Body`, `Exhausted`, `Capacity`, `Reserved`, `Uncertified`, `Queue`, then `Stalled`; each leaves the
    /// log unchanged.
    pub fn record(
        &mut self,
        now: u64,
        change: Change<'_>,
        frame: Frame,
    ) -> Result<u64, SuffixRefusal> {
        let (limits, j) = self.open.ok_or(SuffixRefusal::Closed)?;
        let short = self.short_in();
        debug_assert_eq!(change.frame(short, &mut self.spans), Some(frame));
        let (kind, len) = frame.parts();
        let (last, offset) = self.planned((limits, j), len)?;
        if self.sealed.len() + 1 + offset > self.queue(self.out_for(now), limits)
            && !unbounded_queue()
        {
            return Err(SuffixRefusal::Queue);
        }
        if self
            .oldest_pending()
            .is_some_and(|since| now.saturating_sub(since) > limits.oldest_ns)
        {
            return Err(SuffixRefusal::Stalled);
        }
        let (head, first) = (self.head, self.opened.is_none());
        self.opened.get_or_insert(now);
        self.packer
            .push(self.seq, (kind, len), |out| change.write(short, out));
        self.seq += 1;
        self.collect(now);
        let alone = first || self.invalidates || self.head > head;
        let invalidates = matches!(change.removed, Some((_, Cause::Invalidate)));
        self.invalidates = alone && invalidates && change.inserted.is_none();
        Ok(position(last, 0))
    }

    /// Where a record of `len` body bytes would land if appended now, under the open log's `limits` and region
    /// `j`: its last block and that block's offset from the head. Reads the head, the open block, the tenure's
    /// bound and the log's three ends, and changes nothing.
    ///
    /// # Errors
    ///
    /// `Body`, `Exhausted`, `Capacity`, `Reserved`, then `Uncertified`: the refusals of [`record`](Self::record)
    /// ahead of its queue and stall checks, in its order.
    fn planned(
        &self,
        (limits, j): (SuffixLimits, u64),
        len: usize,
    ) -> Result<(u64, usize), SuffixRefusal> {
        let write = self.packer.write();
        let (span, _) = Packer::plan(write, 0, len).ok_or(SuffixRefusal::Body)?;
        if span >= limits.queue_blocks || span as u64 >= j.min(limits.uncertified) {
            return Err(SuffixRefusal::Body);
        }
        let (offset, _) =
            Packer::plan(write, self.packer.open.len(), len).ok_or(SuffixRefusal::Body)?;
        // When the head plus the offset exceeds `u64::MAX`, the saturated value reaches or exceeds the tenure's
        // bound, so the append returns `Exhausted` (LSN-WITHIN-LIMIT).
        let last = self.head.saturating_add(offset as u64);
        if last >= self.exhausted(j) {
            return Err(SuffixRefusal::Exhausted);
        }
        if last >= self.capacity {
            return Err(SuffixRefusal::Capacity);
        }
        if last >= self.reserved {
            return Err(SuffixRefusal::Reserved);
        }
        if last >= self.certified.saturating_add(limits.uncertified) {
            return Err(SuffixRefusal::Uncertified);
        }
        Ok((last, offset))
    }

    /// What the log would answer the record of a FILL of `extents` extent rows, read with no change, for a
    /// reservation that asks ahead of the FILL's payload writes. The record planned is the widest such a FILL
    /// appends, a REPLACE, from the head and the open block as they stand.
    ///
    /// A log that is not required records no FILL and refuses none. A log that closed after it opened answers `Ok`
    /// here: the FILL's publication refuses it, `Closed`, where it asks the log for the record's
    /// [`frame`](Self::frame) ahead of [`record`](Self::record), and `record` alone refuses a full queue and a
    /// stalled block.
    ///
    /// # Errors
    ///
    /// `Closed` for a required log that never opened. For an open log, `Body`, `Exhausted`, `Capacity`, `Reserved`
    /// or `Uncertified`, as `record` reads the planned body and compares its last block with the tenure's bound,
    /// with the capacity, with the reserved end and with the certified end plus the uncertified allowance, in
    /// that order.
    pub fn admits_fill(&self, extents: usize) -> Result<(), SuffixRefusal> {
        if !self.required {
            return Ok(());
        }
        let Some(open) = self.open else {
            // An open sets the session, and a close keeps it.
            return match self.session {
                0 => Err(SuffixRefusal::Closed),
                _ => Ok(()),
            };
        };
        self.planned(open, replace_len(extents)).map(drop)
    }

    /// Moves the packer's sealed payloads into the queue as blocks, each taking the head LSN.
    fn collect(&mut self, now: u64) {
        while let Some(payload) = self.packer.sealed.pop_front() {
            let since = self.opened.replace(now).unwrap_or(now);
            let lsn = self.head;
            self.sealed.push_back(Sealed {
                lsn,
                since,
                payload,
            });
            self.head += 1;
            let (cost, lead) = self.pace;
            let most = since
                .saturating_add(lead)
                .saturating_add(cost.saturating_mul(2));
            self.paid_to = (self.paid_to.max(since).saturating_add(cost)).min(most);
        }
        self.opened = self.opened.filter(|_| !self.packer.open.is_empty());
    }

    /// Seals the open block and returns the cut: the head, which every later record lies at or above.
    pub fn seal_cut(&mut self) -> u64 {
        self.seal();
        #[cfg(test)]
        SEALED_CUT.with(|cut| cut.set(self.head));
        self.head
    }

    pub(crate) fn seal(&mut self) {
        self.packer.seal();
        self.collect(self.opened.unwrap_or_default());
    }

    /// Seals the open block when its oldest record has waited the flush interval and the pace, and no sealed block
    /// awaits durability. A block taken behind this call counts as sent at `now`.
    pub fn flush_due(&mut self, now: u64) {
        if self.outstanding.is_none() {
            self.sent = now;
        }
        if let (Some((limits, _)), Some(opened)) = (self.open, self.opened)
            && self.sealed.is_empty()
        {
            let rested = now.saturating_sub(opened) >= u64::from(limits.flush_ns);
            if (rested || self.urged > self.head) && now >= self.paced(opened) {
                self.seal();
            }
        }
    }

    /// The blocks awaiting durability, the open block counted once it holds a record, and the open block's bytes.
    #[cfg(test)]
    pub(crate) fn queued(&self) -> (usize, usize) {
        let open = self.packer.open.len();
        (self.sealed.len() + usize::from(open > 0), open)
    }

    /// `last_block` identifies the block containing the latest record's final bytes.
    #[cfg(test)]
    pub(crate) fn last_block(&self) -> u64 {
        self.head
            .saturating_sub(u64::from(self.packer.open.is_empty()))
    }

    #[cfg(test)]
    pub fn take(&mut self, unit: &mut [u8; UNIT_LEN]) -> Option<u64> {
        let unlimited = super::HostShare {
            bytes: u64::MAX,
            interval: 1,
            owners: 1,
        };
        let mut share = super::IoShare::of(unlimited, 0)?;
        self.take_within(&mut share, 0, unit)
    }

    /// The next block to write, while no write is outstanding (BLOCK-A-COMMAND): charges the oldest sealed block to
    /// `share` at `now` as a suffix block, encodes it into `unit`, the buffer of this write attempt, and returns its
    /// LSN. The block keeps its payload, so every attempt encodes the same bytes. `now` is the volume's poll tick, the
    /// clock the share's other charges read, and differs from the nanosecond clock of [`record`](Self::record) and
    /// [`flush_due`](Self::flush_due). The caller holds the block's device write buffer before it calls, releases it on
    /// `None`, and calls [`failed`](Self::failed) for a taken block it does not submit. A block the share refuses stays
    /// queued with its payload. The charge leaves the share by the share's drain alone: a block ended through
    /// [`failed`](Self::failed), submitted or not, keeps its charge, and the share refuses the block's next take while
    /// it cannot hold a second block.
    pub(crate) fn take_within(
        &mut self,
        share: &mut super::IoShare,
        now: u64,
        unit: &mut [u8; UNIT_LEN],
    ) -> Option<u64> {
        #[cfg(test)]
        if let Some(out) = self.outstanding.filter(|_| SENDS_AHEAD.get()) {
            self.written(out);
        }
        if self.outstanding.is_some() {
            return None;
        }
        let (crc, shard) = self.identity?;
        let front = self.sealed.front()?;
        let bytes = share.journal_charge(UNIT_LEN as u64);
        if !share.admit(now, bytes, super::IoClass::Suffix) {
            return None;
        }
        let block = Block {
            shard,
            session: self.session,
            lsn: front.lsn,
        };
        seal_under(crc, self.packer.write(), block, &front.payload, unit);
        self.outstanding = Some(front.lsn);
        Some(front.lsn)
    }

    /// Takes the persisted write of block `lsn`: the block leaves the queue, its payload's allocation returns to
    /// the packer, and the durable prefix advances over it.
    pub fn written(&mut self, lsn: u64) {
        if self.outstanding == Some(lsn) {
            self.ended();
            self.lent = self.lent.saturating_sub(1);
            if let Some(written) = self.sealed.pop_front() {
                self.packer.recycle(written.payload);
            }
            if self.sealed.is_empty() {
                self.lent = 0;
            }
            self.durable = advance(self.durable, lsn);
        }
    }

    /// Takes the failed write of block `lsn`: the block stays queued with its payload for the next `take_within`.
    pub fn failed(&mut self, lsn: u64) {
        if self.outstanding == Some(lsn) {
            self.ended();
        }
        if self.ring == Ring::Turns {
            self.ring = Ring::Ended;
        }
    }

    pub fn turns(&mut self) {
        let fits = self
            .open
            .is_some_and(|(limits, j)| limits.queue_blocks as u64 <= j);
        if self.ring == Ring::Once && fits {
            self.ring = Ring::Turns;
        }
    }

    pub fn strayed(&mut self) {
        self.ring = Ring::Ended;
    }
}
