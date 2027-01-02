//! The fill write path: write sets, their progress, the in-flight write right, and the rule that only a successful terminal completes units.
//!
//! A fill's write set tiles each extent of its object once, in order, with commands of `min(remaining, buffer length, max_transfer)` bytes, and of at most the bytes of the fill's form ([`LargeForm`]) where a record of one extent leaves as lists ([`Volume::lists`]), each a unit multiple at the unit offset the fill names in the extent it writes now.
//! Every fill's writes share `depth - read_commands - metadata_commands - report_commands` table slots, the write share, and each metadata slot that no staged or outstanding metadata command claims. A command is charged before its driver call and uncharged by a definite refusal, its terminal, or the proven stop after a call that unwound.
//! WRITE-ROOM: A write may submit while `write_held` is below the write limit. The limit includes the write share and unclaimed metadata slots. Each metadata cell claims its slot from staging until its command ends. Beside other cells that claim every reserved slot, a checkpoint-unit command claims a slot of the write share (UNIT-BESIDE-JOURNAL, the `metadata` module). When `read_share` is `ReadShare::Lent`, as on the `ebs` kind, all reads are idle, and all metadata cells are unclaimed, the limit gains `read_free.saturating_sub(1)` slots, reserving one read slot for an arriving read. Admitting a read or staging metadata ends lending for later writes; submitted writes keep their slots until their terminals. A staged metadata command may submit when `write_held` plus the outstanding metadata count is below the combined write and metadata shares. [`Volume::share_full`] counts read slots held by writes against the read share.
//! OPEN-WRITES-BOUND: `write_held` counts every write command that stands open, in the write share, in an unclaimed metadata slot or in a lent read slot. The write limit is at most the volume's bound on that count, which an attach leaves unset and `Volume::bound_open_writes` sets, so the lending gives a volume at most as many open writes as its bound.
//! WARM-DEPTH in the `metadata` module governs a warm bootstrap's slot and suffix reads.
//! READ-ORDER: On an `hdd` device with `one_queue`, the first payload write that a GET's read command in the read share delays starts a round. After its room check, [`Volume::write_at`] returns `TableFull` for a held segment; a flush keeps a held run sealed and first in line. A read share that holds no GET's read command, or a missing clock sample, ends the round and permits the write. Once [`ORDER_READS`] read commands of GETs have ended in the round, the next accepted payload write ends it. At [`ORDER_WAIT_NS`] elapsed, READ-ORDER permits payload writes for the rest of the round. Metadata commands submit through `metadata_step` regardless of round state. A record with an empty payload submits its one segment through [`Volume::write_empty_record`], which asks the round nothing: its PUT sends READY behind that write.
//! FILL-WAITS: a driver whose attach facts hold shares (`Shares` in the device's `parts` module) keeps commands of a short queue free for the journal's write, for a checkpoint pass's run and for the reads that may come, and gives a fill's write a place only where more stands free. Behind a run's checks and ahead of its submit, a flush asks the driver whether a fill has a place now ([`Disk::fill_has_place`]) for each run that it would send under a lane; the driver answers from the one rule by which its submit refuses such a write. Where the fill has none, the run stays sealed and first in `open_runs` with its bytes, nothing is presented and no refusal is counted, and the pass ends as one that no refusal ended. The tick's later stages then submit within their budgets, as behind a flush that had no run to send: a journal's write and a checkpoint pass's command do not wait behind a fill that waits, the reads take the places that the shares count for them, and a due Report takes its one entry, as it does in every tick in which no fill waits. The wait is bounded by the reads that the shares count (FILL-ROUND). Once as many read commands of GETs have ended, since the flush that first found the run no place, as the shares count reads (`gets`), a read takes no slot of the read share, and waits as a read does that finds the share full, until a flush has sent a run; the journal's write and a checkpoint pass's command go on through that round, and the count begins anew at the next run that finds no place. The entries that the standing commands free are then the run's: it leaves at the first flush that finds a place, which stands ahead of that tick's pick, and a later scheduled flush takes its sealed runs in the order that it gives them, which on a volume that orders its runs by place is the order of their places. A submit that is presented and refused as `busy` on a live device, by the table on any volume or by the device queue, also behind an answer that the fill has a place, keeps the run sealed and first in line and ends the tick's submits.
//! `completed_units` advances at a `Written` terminal whose token remains admitted; authority refusal and failed, quiesced or abandoned commands fail the set, and a failed set never becomes ready.
//!
//! In-flight write right: while any command of a set is outstanding, the set holds one right in its slot's count.
//! The submit that finds nothing outstanding installs it first, with [`word::install`]'s compare-exchange from a zero count: the slot is `Filling` and unindexed, so nothing else raises its count.
//! The terminal that leaves nothing outstanding releases it with a `Release` `fetch_sub` before the progress it completes, so a set is never ready while its right is counted.
//! A refused submit that installed the right releases it before returning, so an observer can see the count rise and fall once.
//! A submit counts its command outstanding before the driver call and uncounts it on a refusal, so a call that unwinds leaves it counted: the table keeps that command under a token the volume never mapped, and the set keeps its right until the first tick or `release` after the proven stop fails the set and releases it.
//! Service returns an extent only after an acquire load of a zero count, so every write of the extent reaches its terminal before the extent returns, whether or not its fill still exists.
//!
//! A set outlives its fill: a fill that ends with a command outstanding leaves its set to the volume, which frees it at the last terminal, once the fill's attempt record shows the fill ended.
//! A fill dropped with nothing outstanding ends without the volume, so its set stays in the array until the array is full, when every set with nothing outstanding whose fill ended is reclaimed; live fills hold at most `sum(F[s])` sets and a set whose fill ended with a command outstanding holds a table slot, so the array of `sum(F[s]) + depth` records always has one to give; at a nonzero `write_join` one run's slot holds up to `write_join / IO_UNIT` such sets, and the array holds `sum(F[s]) + depth * (write_join / IO_UNIT)` records.
//!
//! With `write_join > 0`, payload segments join a [`Run`].

use std::sync::atomic::{AtomicU64, Ordering};

use super::super::allocation::AllocationId;
use super::super::device::{
    Buffer, DeviceRange, Disk, Failure, FewWrites, IO_UNIT, LIST_HOLDS, ListRun, Listing, NicHold,
    PoolExhausted, PoolKind, Pools, PutClass, ReadShare, Refusal, RefusalReason, Rejected,
    SMALL_EXTENT, SubmitRefusal, Terminal,
};
use super::super::extent::ExtentLocator;
use super::super::fill::{self, FillSerial};
use super::super::lease::{end_write, record_failed_write, release_right};
use super::super::os::Platform;
use super::super::owner::Storage;
use super::super::record::Crc32c;
use super::super::word;
use super::attach::{Owner, Volume, map_token};
use super::metadata::{Command, Target};
use crate::failover::planned::Writes;

/// JOIN-WAIT: With `hold_full` enabled and write room available, a run remains eligible for a hold for this many microseconds on the owner's clock, measured from its opening turn.
pub(super) const HOLD_WAIT_US: u64 = 25;

/// With `hold_full` enabled and [`Company::Waits`], a run remains eligible for a hold for this many microseconds on the owner's clock, measured from its opening turn.
pub(super) const HOLD_FULL_US: u64 = 1_000;

/// FULL-TIME: the balance of a volume's score of full time. A turn that begins with the volume full adds the time since the turn before it `FULL_PART - 1` times, each other turn takes that time away once, and one turn counts [`FULL_STEP_US`] at the most. So where neither 0 nor [`FULL_MOST_US`] cuts a turn short, the score rises while more than one part in `FULL_PART` of the counted time begins full, falls under that part and keeps its place at it.
pub(crate) const FULL_PART: u64 = 5;

/// The score from which a large fill leaves in one command (WHOLE-WHERE-FULL). A burst that fills the places for less leaves each body its parts.
pub(crate) const FULL_FROM_US: u64 = 16_000;

/// The most that the score holds, so a volume that was full long keeps its score at [`FULL_FROM_US`] or above over `FULL_MOST_US - FULL_FROM_US` more of counted time that begins otherwise.
pub(crate) const FULL_MOST_US: u64 = 64_000;

/// The most time that one turn counts. A turn behind a pause of the owner finds the ends of that pause unread and so the places taken, which says nothing of the pause.
pub(crate) const FULL_STEP_US: u64 = 1_000;

/// `Company` classifies the owner's upload state for the newest run's hold decision.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) enum Company {
    /// Each live upload has a write command in flight, or an upload ended with writes in flight.
    Absent,
    /// A live upload has no write command in flight.
    Comes,
    Waits,
}

const HOLD_PAGES: u32 = 4;

pub(crate) const ENDED_SETS: usize = 256;

#[cfg(test)]
thread_local! {
    pub(crate) static ENDED_AT: std::cell::Cell<usize> = const { std::cell::Cell::new(ENDED_SETS) };
}

const UNTAGGED: u16 = u16::MAX;

pub(super) struct EndedSets {
    tags: [u16; ENDED_SETS],
    len: u16,
    over: bool,
}

impl EndedSets {
    pub(super) const fn new() -> Self {
        Self {
            tags: [0; ENDED_SETS],
            len: 0,
            over: false,
        }
    }

    fn push(&mut self, tag: u16) {
        #[cfg(test)]
        if usize::from(self.len) >= ENDED_AT.get() {
            self.over = true;
            return;
        }
        match self.tags.get_mut(usize::from(self.len)) {
            Some(entry) => {
                *entry = tag;
                self.len += 1;
            }
            None => self.over = true,
        }
    }
}

#[derive(Debug, Default)]
pub(crate) struct ClientWrites {
    of: Box<[u16]>,
    held: Box<[u32]>,
    /// The uploads whose write set holds a write command.
    writing: u32,
}

impl ClientWrites {
    /// The most uploads a count can name: each tag stands below [`UNTAGGED`].
    pub(crate) const TAGS_MOST: u32 = UNTAGGED as u32;

    /// The entries over a table of `slots`: at most [`TAGS_MOST`](Self::TAGS_MOST), so `UNTAGGED` finds none and the commands of a set that no upload has named are charged to no client.
    const fn entries(slots: u32) -> usize {
        if slots < Self::TAGS_MOST {
            slots as usize
        } else {
            Self::TAGS_MOST as usize
        }
    }

    pub(crate) const fn bytes(clients: u16, slots: u32) -> usize {
        Self::entries(slots) * size_of::<u16>() + clients as usize * size_of::<u32>()
    }

    pub(crate) fn new(clients: u16, slots: u32) -> Self {
        Self {
            of: vec![0; Self::entries(slots)].into_boxed_slice(),
            held: vec![0; usize::from(clients)].into_boxed_slice(),
            writing: 0,
        }
    }

    fn held_by(&mut self, tag: u16) -> Option<&mut u32> {
        let client = *self.of.get(usize::from(tag))?;
        self.held.get_mut(usize::from(client))
    }
}

/// A live write set: a slot in the volume's write-set array and the generation that slot had when the set began.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
pub(crate) struct WriteSet {
    pub(crate) slot: u32,
    pub(crate) generation: u64,
}

pub(super) struct Lending<'a> {
    pairs: Box<[Pair<'a>]>,
    of: Box<[u16]>,
    live: u32,
    /// The storage's count of fills that ended without their volume, as the last walk read it: while it stands, no pair's fill has ended.
    seen: u64,
}

struct Pair<'a> {
    runs: [ListRun<'a>; 2],
    set: Option<WriteSet>,
}

const NO_PAIR: u16 = u16::MAX;

impl Lending<'_> {
    /// Each run reserves one `NicHold` per whole `chunk` in `write_max`, up to `LIST_HOLDS`, when `lists` is true, `chunk > 0`, and at least two chunks fit. Otherwise its capacity is zero.
    pub(super) fn pieces(write_max: u32, chunk: u32, lists: bool) -> usize {
        let pieces = write_max.checked_div(chunk).unwrap_or(0) as usize;
        match lists && pieces >= 2 {
            true => pieces.min(LIST_HOLDS),
            false => 0,
        }
    }

    fn pairs(fills: usize, pieces: usize) -> usize {
        match pieces {
            0 => 0,
            _ => fills.min(usize::from(NO_PAIR) - 1),
        }
    }

    fn slots(write_sets: u32, pairs: usize) -> usize {
        match pairs {
            0 => 0,
            _ => write_sets as usize,
        }
    }

    pub(super) fn bytes(write_sets: u32, fills: usize, pieces: usize) -> usize {
        let pairs = Self::pairs(fills, pieces);
        let run = ListRun::heap_bytes(pieces);
        let slots = Self::slots(write_sets, pairs);
        pairs
            .saturating_mul(size_of::<Pair<'_>>().saturating_add(run.saturating_mul(2)))
            .saturating_add(slots.saturating_mul(size_of::<u16>()))
    }

    pub(super) fn new(write_sets: u32, fills: usize, pieces: usize) -> Self {
        let pair = || Pair {
            runs: [
                ListRun::with_capacity(pieces),
                ListRun::with_capacity(pieces),
            ],
            set: None,
        };
        let pairs: Box<[Pair<'_>]> = (0..Self::pairs(fills, pieces)).map(|_| pair()).collect();
        let slots = Self::slots(write_sets, pairs.len());
        Lending {
            pairs,
            of: vec![NO_PAIR; slots].into_boxed_slice(),
            live: 0,
            seen: 0,
        }
    }
}

impl<'a> Lending<'a> {
    fn pair(&self, set: WriteSet) -> Option<usize> {
        let pair = usize::from(*self.of.get(set.slot as usize)?);
        (self.pairs.get(pair)?.set == Some(set)).then_some(pair)
    }

    fn release(&mut self, pair: usize) {
        let held = &mut self.pairs[pair];
        if let Some(set) = held.set.take() {
            held.runs.iter_mut().for_each(ListRun::clear);
            self.of[set.slot as usize] = NO_PAIR;
            self.live -= 1;
        }
    }

    fn take(&mut self, set: WriteSet) -> Option<usize> {
        let slot = set.slot as usize;
        let stale = usize::from(*self.of.get(slot)?);
        if stale < self.pairs.len() {
            self.release(stale);
        }
        let pair = self.pairs.iter().position(|pair| pair.set.is_none())?;
        self.pairs[pair].set = Some(set);
        self.of[slot] = pair as u16;
        self.live += 1;
        Some(pair)
    }
}

/// A write set's progress in units of every extent of the fill's object:
/// `len_units` counts the whole object, and the submitted and completed
/// counts advance through each extent in turn.
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq)]
pub struct WriteProgress {
    pub len_units: u32,
    pub submitted_units: u32,
    pub completed_units: u32,
    /// A device terminal failed or the set's authority no longer admits fills.
    pub failed: bool,
    pub outstanding_units: u32,
    /// Write commands submitted and awaiting their terminals.
    pub outstanding_commands: u32,
}

impl WriteProgress {
    /// Every unit reached a successful terminal and none failed: the precondition for publishing the record.
    pub fn is_ready(&self) -> bool {
        !self.failed && self.completed_units == self.len_units
    }
}

pub(super) struct WriteRecord<'s> {
    /// Serving token captured when this write set began.
    pub(super) authority: Option<crate::failover::serving::Token>,
    /// The first unit of the extent the set writes now.
    pub(super) start_unit: u64,
    /// Units of the extent the set writes now; `progress.len_units` counts every extent of the object.
    pub(super) extent_units: u16,
    pub(super) apart: bool,
    pub(super) form: LargeForm,
    pub(super) progress: WriteProgress,
    /// A failed device write or a submit unwind sets `device_failed` for the rest of the set's lifetime. A successful device write preserves the flag even if the serving token refuses the fill.
    pub(super) device_failed: bool,
    /// The set retains its first flush refusal, as a one-byte code in the padding behind `device_failed`, so a later `write_at` call can return that refusal.
    pub(super) flush_refusal: SavedRefusal,
    /// The slot whose count holds the set's right while a command is outstanding.
    pub(super) id: AllocationId,
    /// The fill's attempt record and serial: once the record departed or carries another serial, the fill has ended.
    pub(super) attempt: &'s AtomicU64,
    pub(super) serial: FillSerial,
    pub(super) tag: u16,
}

impl WriteRecord<'_> {
    fn writes_one_extent_object(&self) -> bool {
        u32::from(self.extent_units) + u32::from(self.apart) == self.progress.len_units
    }

    pub(super) fn raise(&mut self, clients: &mut ClientWrites) {
        self.progress.outstanding_commands += 1;
        if let Some(held) = clients.held_by(self.tag) {
            *held += 1;
            clients.writing += u32::from(self.progress.outstanding_commands == 1);
        }
    }

    pub(super) fn lower(&mut self, clients: &mut ClientWrites, commands: u32) {
        self.progress.outstanding_commands -= commands;
        if let Some(held) = clients.held_by(self.tag) {
            *held -= commands;
            clients.writing -= u32::from(commands > 0 && self.progress.outstanding_commands == 0);
        }
    }
}

// The saved refusal's code lies in room the record already has, so the record keeps the size it has without it and the write-set array charges the same bytes an entry at every `write_join`.
const _: () = assert!(size_of::<WriteRecord<'static>>() == 120);

/// The refusal a flush saved on a set when it ended a run of the set unwritten, as one byte.
/// [`of`](Self::of) gives a refusal's code and [`refusal`](Self::refusal) the refusal a later segment of the set takes.
/// The flush saves a full table or device queue only behind a loss it read, so `of` saves both as `DeviceLost`. A driver's refusal keeps its reason. The driver's own code and a full table's abandoned count stay with the refused submit, which `writes_refused` counts: the later segment's caller classifies its refusal by the reason alone.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
#[repr(u8)]
pub(super) enum SavedRefusal {
    None,
    Closed,
    DeviceLost,
    Stopped,
    ForeignArena,
    OutOfCapacity,
    TooLong,
    SpanTooLong,
    Unaligned,
    ReservationBuffer,
    NotBefore,
    TickQuota,
    InvalidRange,
    DeviceGone,
    NotVerified,
    Unsupported,
}

impl SavedRefusal {
    pub(super) fn of(refusal: Refusal) -> Self {
        match refusal {
            Refusal::Closed => Self::Closed,
            Refusal::DeviceLost | Refusal::TableFull { .. } => Self::DeviceLost,
            Refusal::Stopped => Self::Stopped,
            Refusal::ForeignArena => Self::ForeignArena,
            Refusal::OutOfCapacity => Self::OutOfCapacity,
            Refusal::TooLong => Self::TooLong,
            Refusal::SpanTooLong => Self::SpanTooLong,
            Refusal::Unaligned => Self::Unaligned,
            Refusal::ReservationBuffer => Self::ReservationBuffer,
            Refusal::NotBefore => Self::NotBefore,
            Refusal::TickQuota => Self::TickQuota,
            Refusal::Device(SubmitRefusal { reason, .. }) => match reason {
                RefusalReason::QueueFull => Self::DeviceLost,
                RefusalReason::InvalidRange => Self::InvalidRange,
                RefusalReason::DeviceGone => Self::DeviceGone,
                RefusalReason::NotVerified => Self::NotVerified,
                RefusalReason::Unsupported => Self::Unsupported,
            },
        }
    }

    pub(super) fn refusal(self) -> Option<Refusal> {
        let device = |reason| Refusal::Device(SubmitRefusal { reason, code: None });
        Some(match self {
            Self::None => return None,
            Self::Closed => Refusal::Closed,
            Self::DeviceLost => Refusal::DeviceLost,
            Self::Stopped => Refusal::Stopped,
            Self::ForeignArena => Refusal::ForeignArena,
            Self::OutOfCapacity => Refusal::OutOfCapacity,
            Self::TooLong => Refusal::TooLong,
            Self::SpanTooLong => Refusal::SpanTooLong,
            Self::Unaligned => Refusal::Unaligned,
            Self::ReservationBuffer => Refusal::ReservationBuffer,
            Self::NotBefore => Refusal::NotBefore,
            Self::TickQuota => Refusal::TickQuota,
            Self::InvalidRange => device(RefusalReason::InvalidRange),
            Self::DeviceGone => device(RefusalReason::DeviceGone),
            Self::NotVerified => device(RefusalReason::NotVerified),
            Self::Unsupported => device(RefusalReason::Unsupported),
        })
    }
}

/// The most fills whose place in the count of owed parts stands at once: those that a count adds each owe one or more, and all of them owe at most `FewWrites::others` as one more enters. A fill that a count passes over (OWED-WAIT, [`OWED_WAIT_US`]) keeps its place until it ends, submits its last part, or a fill that finds no place free takes it.
pub(crate) const OWING_MOST: usize = 32;

/// OWED-WAIT: the parts that a fill of the `few` form has still to submit count as open while the fill submits. A count passes over a fill that has submitted nothing since a count at least this many microseconds of the owner turn's time before it: the fill's own count, at which it was given its form, or the first count that read the units that it has submitted since. The count that finds it to have submitted more counts it again. The form of a fill stands as it was read, so the parts that a passed-over fill submits later each wait for a free write command, as the parts of any fill do. The time is the one that [`Volume::begin_write_turn`] hands the volume: a pause of the owner counts as its time does, and a fill that was given its form ahead of the volume's first owner turn has no time and is passed over by no count until one finds it to have submitted. On a volume that no owner turn drives every owed part counts.
pub(crate) const OWED_WAIT_US: u64 = 1_000;

/// The commands that a fill of the large form leaves in ([`LargeWrites`]).
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(super) enum LargeForm {
    /// Of `write_part` bytes, the length that [`ReadSpan::meeting`](super::read::ReadSpan::meeting) returns.
    Parts,
    /// Of `few` bytes.
    Few,
    /// Of `write_max` bytes, which hold the whole record.
    Whole,
}

/// FEW-OPEN: a fill whose commands do not join leaves in commands of `few` bytes where at most `others` other write commands stand open or are owed (OWED-WAIT, [`OWED_WAIT_US`]) and the room holds each of its commands. WHOLE-WHERE-FULL: it leaves in one command where at most one in `whole_of` of the write commands is free and the score of FULL-TIME ([`FULL_PART`]) stands at [`FULL_FROM_US`] or above. It leaves in commands of `write_part` bytes at every other count, and always where `others` is `None`. The form is read once for a fill, ahead of its first command.
#[derive(Debug)]
pub(super) struct LargeWrites {
    others: Option<u32>,
    whole_of: Option<u32>,
    /// The score of FULL-TIME ([`FULL_PART`]), from zero to [`FULL_MOST_US`].
    full_us: u64,
    few: u32,
    owing: [Option<Owing>; OWING_MOST],
}

/// A fill of the `few` form with a part still to submit, and what the counts last read of it (OWED-WAIT, [`OWED_WAIT_US`]).
#[derive(Debug, Clone, Copy)]
struct Owing {
    set: WriteSet,
    /// The units that the fill had submitted at the last count.
    submitted_units: u32,
    /// The owner turn's time of the first count that read `submitted_units`, the fill's own count while it has submitted nothing: `None` ahead of the volume's first owner turn.
    since_us: Option<u64>,
}

impl Owing {
    /// Whether the fill has submitted nothing since a count at least [`OWED_WAIT_US`] before `now_us`, the owner turn's time.
    fn stopped(&self, now_us: Option<u64>) -> bool {
        let waited = |(now, since): (u64, u64)| now.saturating_sub(since) >= OWED_WAIT_US;
        now_us.zip(self.since_us).is_some_and(waited)
    }
}

impl LargeWrites {
    pub(super) fn of(rule: Option<FewWrites>, buffer: u32) -> Self {
        Self {
            others: rule.map(|rule| rule.others),
            whole_of: rule.and_then(|rule| rule.whole_of),
            full_us: 0,
            few: rule.map_or(buffer, |rule| buffer / rule.parts),
            owing: [None; OWING_MOST],
        }
    }

    fn admits(&self, open: u32) -> bool {
        self.others.is_some_and(|others| open <= others)
    }

    /// Whether `free` write commands beside `open` ones leave the volume full.
    fn is_full(&self, free: u32, open: u32) -> bool {
        self.whole_of.is_some_and(|of| free * of <= free + open)
    }

    /// `since_us` is the time since the turn before.
    fn begin_turn(&mut self, free: u32, open: u32, since_us: u64) {
        let step = since_us.min(FULL_STEP_US);
        self.full_us = match self.is_full(free, open) {
            true => (self.full_us + (FULL_PART - 1) * step).min(FULL_MOST_US),
            false => self.full_us.saturating_sub(step),
        };
    }
}

/// The bytes one write command of a record carries, by the record's length.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) struct WriteCut {
    join: u32,
    pages_out: Option<u32>,
    lends_large: bool,
    part: u32,
    few: u32,
    max: u32,
}

impl WriteCut {
    fn lists(self, units: u32) -> bool {
        !joins(self.join, self.pages_out, units)
            || self.lends_large && u64::from(units) * IO_UNIT as u64 > u64::from(self.join / 2)
    }

    /// `whole` states whether the extent of `units` units is its object's only one.
    pub(crate) fn command_len(self, units: u32, whole: bool) -> u32 {
        match whole && self.lists(units) {
            true => self.part,
            false => self.max,
        }
    }

    fn segment(self, record: &WriteRecord<'_>, offset_units: u32) -> u32 {
        let units = u32::from(record.extent_units);
        let whole = record.writes_one_extent_object();
        let max = match record.form {
            LargeForm::Few => self.few,
            LargeForm::Whole => self.max,
            LargeForm::Parts => self.command_len(units, whole),
        } as usize;
        let at = offset_units as usize * IO_UNIT;
        let remaining = units as usize * IO_UNIT - at;
        remaining.min(max - at % max) as u32
    }
}

/// One member of a joined write command: the set its segment belongs to, the allocation incarnation that set writes,
/// the number of units in its segment and the segment's first device byte.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(super) struct Member {
    pub(super) set: WriteSet,
    pub(super) incarnation: u32,
    pub(super) units: u32,
    pub(super) start: u64,
}

/// Only `Open` runs accept new members.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(super) enum RunState {
    /// The record is available for a new run.
    Idle,
    Open,
    Sealed,
    Submitting,
    Mapped,
}

/// A run: payload segments at adjacent device ranges under one serving token, which one write command carries.
pub(super) struct Run<'a> {
    pub(super) state: RunState,
    /// The members' bytes in device order from `start`, held while the run is open.
    pub(super) buffer: Option<Buffer<'a>>,
    /// The serving token every member's set holds.
    pub(super) token: Option<crate::failover::serving::Token>,
    /// The run's first device byte and its length: the union of its members' ranges.
    pub(super) start: u64,
    pub(super) len: u32,
    pub(super) small: bool,
    pub(super) members: Vec<Member>,
    pub(super) page: Option<super::tail::Page>,
}

impl<'a> Run<'a> {
    /// Moves the run's bytes into `wide`; its own buffer goes back to its pool.
    pub(super) fn moves_into(&mut self, mut wide: Buffer<'a>) {
        let Some(held) = self.buffer.as_mut() else {
            unreachable!("an open run holds its members' bytes")
        };
        let len = self.len as usize;
        wide.bytes_mut()[..len].copy_from_slice(&held.bytes()[..len]);
        *held = wide;
    }

    /// Gives the run a buffer of at least `len` bytes, which [`reach`](Self::reach) found within its reach.
    fn holds(&mut self, pools: &'a Pools, len: usize) {
        let held = self.buffer.as_ref().map_or(0, |held| held.capacity());
        if held < len {
            let Ok(wide) = pools.acquire_unclaimed(PoolKind::ReceiveWrite) else {
                unreachable!("the reach of a run counts a buffer that stands free")
            };
            self.moves_into(wide);
        }
    }

    /// Whether the segment of `range` joins this run at either end, under a set with `token`: the run holds fewer
    /// than `members` members and at most `bound` bytes with it, and the buffer that takes both has the room, the
    /// run's own or the one of `wider` bytes ([`reach`](Self::reach)) at its end and the segment's, of `capacity`
    /// bytes, ahead of its start. With `alone` a run that carries a shared tail page takes no segment.
    fn accepts(
        &self,
        range: &DeviceRange,
        token: Option<crate::failover::serving::Token>,
        (members, bound, alone): (usize, u32, bool),
        (wider, capacity): (usize, usize),
    ) -> bool {
        let len = range.byte_len();
        let total = (self.len + len) as usize;
        let held = self.reach(wider);
        self.state == RunState::Open
            && !(alone && self.page.is_some())
            && self.token == token
            && self.members.len() < members
            && self.len + len <= bound
            && ((self.start + u64::from(self.len) == range.start() && held >= total)
                || (range.end() == self.start && capacity >= total))
    }

    /// The bytes that the run can hold behind its start, where a receive-write buffer of `wider` bytes stands free.
    /// A run keeps the small buffer of the record that opened it until a segment behind it needs more room. A small
    /// buffer that no segment moved out of goes back at the end of the run's command, as a receive-write one does.
    pub(super) fn reach(&self, wider: usize) -> usize {
        self.buffer.as_ref().map_or(0, |held| match held.kind() {
            PoolKind::ReceiveSmall => held.capacity().max(wider),
            _ => held.capacity(),
        })
    }

    pub(super) fn idle(members: usize) -> Self {
        Self {
            state: RunState::Idle,
            buffer: None,
            token: None,
            start: 0,
            len: 0,
            small: false,
            members: Vec::with_capacity(members),
            page: None,
        }
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(super) enum Ending {
    Written,
    Failed,
    Refused,
    Device,
}

impl Ending {
    pub(super) fn of(terminal: &Terminal<'_>) -> Self {
        match terminal {
            Terminal::Written { .. } => Self::Written,
            Terminal::Failed {
                failure: Failure::Device | Failure::Short { .. },
                ..
            } => Self::Device,
            _ => Self::Failed,
        }
    }
}

/// Counts the segment of `range` as the one member of `set` that a run takes and returns it. The first command or
/// member of an interval with nothing outstanding installs the set's right first.
#[inline(always)]
fn seat<P: Platform>(
    storage: &Storage<P>,
    clients: &mut ClientWrites,
    record: &mut WriteRecord<'_>,
    set: WriteSet,
    range: DeviceRange,
) -> Member {
    #[cfg(test)]
    super::write_guard::check(storage, record.id, range);
    // SAFETY: `begin_fill` asserted the set's slot is below this storage's `O`.
    let slot_word = unsafe { storage.pool().slot_word(record.id.slot().0) };
    if record.progress.outstanding_commands == 0
        && !word::install(slot_word, record.id.incarnation(), 1)
    {
        panic!("a filling slot's count is nonzero or its word names another object");
    }
    let units = range.byte_len() / IO_UNIT as u32;
    record.raise(clients);
    record.progress.outstanding_units += units;
    record.progress.submitted_units += units;
    Member {
        set,
        incarnation: record.id.incarnation(),
        units,
        start: range.start(),
    }
}

const fn joins(write_join: u32, pages_out: Option<u32>, units: u32) -> bool {
    write_join > 0 && (pages_out.is_none() || units == 1)
}

fn units_of(extent: ExtentLocator) -> u16 {
    u16::try_from(extent.len_units()).expect("a held extent spans at most 64 units")
}

/// A write command lies inside one held extent, whose locator the same limits admitted.
fn span_of(first_unit: u64, units: u32) -> ExtentLocator {
    ExtentLocator::new(first_unit, units).expect("a command inside a held extent fits a locator")
}

/// READ-ORDER: once this many read commands have ended in a round, the next accepted payload write ends the round.
pub(super) const ORDER_READS: u64 = 8;

/// READ-ORDER: A round holds back payload writes for at most one second as measured by [`Platform::now_ticks`].
pub(super) const ORDER_WAIT_NS: u64 = 1_000_000_000;

/// READ-ORDER's state on one volume.
#[derive(Debug)]
pub(super) struct ReadOrder {
    one_queue: bool,
    /// The platform's sample and the count of ended read commands at the round's first held write.
    round: Option<(u64, u64)>,
}

impl ReadOrder {
    pub(super) fn of(facts: &super::super::device::AttachFacts) -> Self {
        Self {
            one_queue: super::super::device::one_queue(facts),
            round: None,
        }
    }

    /// Both successful and failed GET reads count toward [`ORDER_READS`].
    fn read_ends(report: &super::attach::VolumeReport) -> u64 {
        report.reads_done + report.reads_failed
    }

    fn stands((read_commands, read_free): (u32, u32)) -> bool {
        read_commands > read_free
    }

    /// Whether the round holds back the payload write about to submit. `standing` tells whether a GET's read command holds a slot of the read share. A held write counts in `writes_kept_back`.
    fn keeps<P: Platform>(
        &mut self,
        standing: bool,
        report: &mut super::attach::VolumeReport,
        platform: &P,
    ) -> bool {
        if !self.one_queue {
            return false;
        }
        let now = if standing { platform.now_ticks() } else { None };
        let Some(now) = now else {
            self.round = None;
            return false;
        };
        let ends = Self::read_ends(report);
        let (since, base) = *self.round.get_or_insert((now, ends));
        let kept =
            ends.saturating_sub(base) < ORDER_READS && now.saturating_sub(since) < ORDER_WAIT_NS;
        report.writes_kept_back += u64::from(kept);
        kept
    }

    /// An accepted payload write ends a round in which [`ORDER_READS`] read commands ended.
    fn sent(&mut self, report: &super::attach::VolumeReport) {
        let spent =
            |(_, base): (u64, u64)| Self::read_ends(report).saturating_sub(base) >= ORDER_READS;
        if self.round.is_some_and(spent) {
            self.round = None;
        }
    }
}

impl<'s, 'a, P: Platform, D: Disk> Volume<'s, 'a, P, D> {
    /// Every accepted command's token and its owner, in acceptance order: a write set with its fill's serial, or a read's slot and generation, which the volume mints before its first fallible submit; and whether an acceptance arrived past the record's reserved room.
    #[cfg(test)]
    pub(crate) fn bound_tokens(
        &self,
    ) -> (
        &[(crate::storage::CommandToken, super::attach::Bound)],
        bool,
    ) {
        (&self.bound, self.bound_overflow)
    }

    /// Empties the token record and clears its overflow flag.
    #[cfg(test)]
    pub(crate) fn clear_bound(&mut self) {
        self.bound.clear();
        self.bound_overflow = false;
    }

    /// The volume records read identities in minting order before each read's first fallible submit, retains them if submit unwinds, and releases them on immediate device refusal.
    ///
    /// # Panics
    ///
    /// When the identities overflowed the room reserved at attach, which leaves the census incomplete.
    #[cfg(test)]
    pub(crate) fn minted_reads(&self) -> &[(u32, u64)] {
        assert!(
            !self.minted_overflow,
            "the volume's read identities overflowed their room; the census is incomplete"
        );
        &self.minted
    }

    /// Whether [`close`](Self::close) ran.
    pub(crate) fn is_closed(&self) -> bool {
        self.closed
    }

    pub(crate) fn crc(&self) -> Crc32c {
        self.crc
    }

    /// The tenure's session once both bootstrap roots carrying it persisted or the warm bootstrap committed
    /// allocation readiness, which every record this volume writes carries; zero until then.
    pub(crate) fn session(&self) -> u64 {
        self.session
    }

    /// Whether both RESET roots are persisted, or the warm bootstrap opened, so payload writes are admitted.
    pub(crate) fn admits_payload_writes(&self) -> bool {
        self.metadata.is_open()
    }

    /// Whether `storage` is the storage this volume was attached to: the one whose slot table a fill's identity indexes.
    pub(crate) fn serves(&self, storage: &Storage<P>) -> bool {
        std::ptr::eq(self.storage, storage)
    }

    /// Table slots the fills' writes may hold whatever the metadata commands claim: the depth less the read, metadata and reservation shares.
    pub(crate) fn write_share(&self) -> u32 {
        self.write_commands
    }

    /// The write limit includes the write share and unclaimed metadata slots. When `read_share` is `ReadShare::Lent`, no read is live and no metadata cell is claimed, the limit gains `read_free.saturating_sub(1)` slots. The limit is at most the volume's bound on open writes (OPEN-WRITES-BOUND). `write_room` returns the limit less `write_held`, zero when `write_held` meets or exceeds it.
    /// A metadata cell claims its slot from staging through its command's end. Staging metadata or admitting a read ends the read-slot lending for later writes; submitted writes keep their slots until their terminals, so the room reads zero while the writes already held exceed the lowered limit. [`write_at`](Self::write_at) runs its own authority check at any room, and at zero room refuses a segment sent as its own command `TableFull` ahead of its range check.
    pub(crate) fn write_room(&self) -> u32 {
        let claimed = self.metadata.commands.claimed();
        let reserved = self.storage.metadata_commands;
        let unclaimed = reserved.saturating_sub(claimed);
        // UNIT-BESIDE-JOURNAL: beside cells that claim every reserved slot, each unit command claims one write-share slot.
        let unit = (self.metadata.unit_claim()).min(claimed.saturating_sub(reserved));
        let lent = if self.read_share == ReadShare::Lent && claimed == 0 && self.reads.live() == 0 {
            self.read_free.saturating_sub(1)
        } else {
            0
        };
        (self.write_commands.saturating_sub(unit) + unclaimed + lent)
            .min(self.open_writes)
            .saturating_sub(self.write_held)
    }

    /// Read slots the writes hold: the writes above the write and metadata shares.
    /// For commands subject to the metadata limits, `submit` requires `outstanding < share` and `write_held + outstanding < write_commands + share`. `share` equals `metadata_commands + read_free` for a cold bootstrap's survey reads and zero writes when `write_held == 0` and `metadata_commands` otherwise.
    pub(super) fn borrowed_read_slots(&self) -> u32 {
        let shares = self.write_and_metadata_shares();
        let borrowed = self.write_held.saturating_sub(shares);
        debug_assert!(
            borrowed <= self.read_free,
            "{borrowed} borrowed read slots above {} free ones: {} writes held over shares of {shares}",
            self.read_free,
            self.write_held
        );
        debug_assert!(
            borrowed < self.read_commands,
            "{borrowed} borrowed read slots of {} read commands: {} writes held over shares of {shares}",
            self.read_commands,
            self.write_held
        );
        debug_assert!(
            borrowed == 0 || !(self.metadata.commands.iter().flatten()).any(|c| c.outstanding()),
            "{borrowed} borrowed read slots beside an outstanding metadata command: {} writes held over shares of {shares}",
            self.write_held
        );
        borrowed
    }

    /// The metadata gate requires `write_held + outstanding` to stay below `write_commands + metadata_commands`. For a cold bootstrap's survey reads and zero writes with `write_held == 0`, the gate raises that bound by `read_free`.
    pub(super) fn write_and_metadata_shares(&self) -> u32 {
        self.write_commands + self.storage.metadata_commands
    }

    /// Whether the volume joins payload segments into runs: `write_join` is nonzero.
    pub(crate) fn joins_writes(&self) -> bool {
        self.write_join > 0
    }

    /// `joins` counts joined segments since attach.
    pub(crate) fn joined_segments(&self) -> u64 {
        self.joins
    }

    pub(super) fn class_join(&self, small: bool) -> u32 {
        match (small, self.small_join) {
            (true, Some(small)) => small.min(self.write_join),
            _ => self.write_join,
        }
    }

    /// Two records of more than `write_join / 2` bytes each exceed one joined command, so on a volume with `lends_large` set a record of that length leaves as a list of device references.
    pub(crate) fn lists(&self, units: u32) -> bool {
        self.cut().lists(units)
    }

    pub(crate) fn takes_pieces(&self, units: u32) -> bool {
        !self.lends_large || self.lists(units)
    }

    /// The runs that wait for a flush, whichever call or turn added their members. A flush gives each run at most one submit attempt: the run goes out as one write command, waits behind a full table or device queue on a live device, or ends unwritten on a closed volume, a lost device or another refusal.
    pub(crate) fn waiting_runs(&self) -> u32 {
        self.open_runs.len() as u32
    }

    /// Write commands that ended since attach, by an applied terminal or by the proven stop failing a submit whose driver call unwound. [`write_outstanding`](Self::write_outstanding) of a set falls only when this rises, so a caller that read every set it follows at one value of this count, and reads a set again after each submit it makes on it, holds exact counts for as long as the value stands.
    pub(crate) fn write_ends(&self) -> u64 {
        self.write_ends
    }

    pub(crate) fn tenure_writes(&self) -> Writes {
        let writes = |command: &Command<'_>| match command.target {
            Target::Root | Target::Clear | Target::UnitWrite { .. } => true,
            Target::Delta(_)
            | Target::Probe { .. }
            | Target::Survey
            | Target::Slot
            | Target::UnitRead { .. } => false,
        };
        if self.write_strayed || self.journal_words.strayed() {
            Writes::Strayed
        } else if self.write_held > 0 || self.metadata.commands.iter().flatten().any(writes) {
            Writes::Open
        } else {
            Writes::Ended
        }
    }

    /// Bytes one write command carries at most: `min(receive-write buffer length, max_transfer)`.
    pub(crate) fn segment_len(&self) -> usize {
        self.write_max as usize
    }

    pub(crate) fn cut(&self) -> WriteCut {
        WriteCut {
            join: self.write_join,
            pages_out: self.pages_out,
            lends_large: self.lends_large,
            part: self.write_part,
            few: self.large.few,
            max: self.write_max,
        }
    }

    /// A receive-write buffer for a fill to copy into.
    pub(crate) fn acquire_write_buffer(&self) -> Result<Buffer<'a>, PoolExhausted> {
        self.table.pools().acquire_unclaimed(PoolKind::ReceiveWrite)
    }

    /// Acquires a buffer for the first fill segment. `units` counts the entire extent.
    pub(crate) fn acquire_fill_buffer(&self, units: u32) -> Result<Buffer<'a>, PoolExhausted> {
        self.table
            .pools()
            .acquire_unclaimed(self.fill_buffer_kind(units))
    }

    /// The free buffers that [`acquire_fill_buffer`](Self::acquire_fill_buffer) draws from for `units`.
    pub(crate) fn free_fill_buffers(&self, units: u32) -> u32 {
        self.table
            .pools()
            .left_unclaimed(self.fill_buffer_kind(units))
    }

    fn fill_buffer_kind(&self, units: u32) -> PoolKind {
        match PutClass::of(u64::from(units) * IO_UNIT as u64) {
            PutClass::Small if self.stages_small() => PoolKind::ReceiveSmall,
            PutClass::Small | PutClass::Large => PoolKind::ReceiveWrite,
        }
    }

    fn stages_small(&self) -> bool {
        let (_, small) = self.table.pools().pool(PoolKind::ReceiveSmall).span();
        small.buffer_len >= SMALL_EXTENT
    }

    pub(crate) fn fill_records(&self) -> usize {
        self.storage.fill_records
    }

    pub(crate) fn fill_buffers(&self) -> (u32, Option<u32>) {
        let pools = self.table.pools();
        let live = |kind| {
            let pool = pools.report(kind);
            (pool.count - pool.retired, pool.buffer_len)
        };
        let ((write, _), (small, small_len)) =
            (live(PoolKind::ReceiveWrite), live(PoolKind::ReceiveSmall));
        (write, (small_len >= SMALL_EXTENT).then_some(small))
    }

    /// Begins the write set of the fill that owns `id`'s object of `units` units, whose first extent is `locator` and whose attempt record is `attempt` under `serial`.
    /// A full array first reclaims every set with nothing outstanding whose fill ended.
    ///
    /// # Panics
    ///
    /// If `id`'s slot is outside this volume's storage: the caller checked [`serves`](Self::serves) for the fill's storage, so every set's slot indexes this storage's slot table, the bound `write_at` and `apply_write` rely on.
    pub(crate) fn begin_fill(
        &mut self,
        id: AllocationId,
        locator: ExtentLocator,
        units: u32,
        attempt: &'s AtomicU64,
        serial: FillSerial,
    ) -> Option<WriteSet> {
        assert!(
            id.slot().0 < self.storage.pool().records().len(),
            "a fill's slot outside the volume's storage"
        );
        if let Some(touches) = self.touches.as_mut() {
            touches.laid(id.slot().0);
        }
        let record = WriteRecord {
            authority: self.serving_token(),
            start_unit: locator.start_unit(),
            extent_units: units_of(locator),
            apart: false,
            form: LargeForm::Parts,
            progress: WriteProgress {
                len_units: units,
                ..WriteProgress::default()
            },
            device_failed: false,
            flush_refusal: SavedRefusal::None,
            id,
            attempt,
            serial,
            tag: UNTAGGED,
        };
        let record = match self.writes.insert(record) {
            Ok((slot, generation)) => return Some(WriteSet { slot, generation }),
            Err(record) => record,
        };
        for slot in 0..self.writes.len() {
            if let Some((_, set)) = self.writes.slot_mut(slot)
                && set.progress.outstanding_commands == 0
                && fill::ended(set.attempt.load(Ordering::Relaxed), set.serial)
            {
                self.writes.remove(slot);
            }
        }
        let (slot, generation) = self.writes.insert(record).ok()?;
        Some(WriteSet { slot, generation })
    }

    /// Takes back a set that [`begin_fill`](Self::begin_fill) returned and that no segment used.
    pub(crate) fn unbegin_fill(&mut self, set: WriteSet) {
        self.writes.take(set.slot, set.generation);
    }

    /// Moves the set to the object's next extent, `locator`; commands of earlier extents stay counted until their terminals.
    pub(crate) fn next_extent(&mut self, set: WriteSet, locator: ExtentLocator) {
        if let Some(record) = self.writes.get_mut(set.slot, set.generation) {
            record.start_unit = locator.start_unit();
            record.extent_units = units_of(locator);
        }
    }

    /// With `write_join == 0`, the set's command writes the bytes [`WriteCut::segment`] gives the set's form from `offset_units`, from the start of `buffer` at `offset_units`. With `write_join > 0`, [`joins`] decides by the record's units whether a segment of at most `write_join` bytes joins a run through [`join_at`](Self::join_at); every other segment is its own command, and so is that of a set in [`LargeForm::Whole`].
    /// Precondition: `offset_units` is below the extent's units, so the command writes at least one unit.
    /// A command submitted with no [`write_room`](Self::write_room) refuses `TableFull` before its right is installed, and each command is charged before its driver call and uncharged by a definite refusal, its terminal or the proven stop after an unwound call.
    /// The first command of an interval with nothing outstanding installs the set's right first.
    ///
    /// # Errors
    ///
    /// On table refusal, `Closed`, or an invalid command range (`OutOfCapacity`), the call returns the buffer and preserves the set, token map, and slot count.
    /// A segment of a set whose run a flush ended unwritten returns the buffer with the refusal that flush saved on the set, ahead of a join, a flush or a submit.
    #[cfg(test)]
    pub(crate) fn write_at(
        &mut self,
        set: WriteSet,
        buffer: Buffer<'a>,
        offset_units: u32,
    ) -> Result<(), (Buffer<'a>, Refusal)> {
        self.write_placed(set, buffer, offset_units, 1)
    }

    pub(crate) fn write_placed(
        &mut self,
        set: WriteSet,
        buffer: Buffer<'a>,
        offset_units: u32,
        places: u32,
    ) -> Result<(), (Buffer<'a>, Refusal)> {
        self.write_segment(set, buffer, offset_units, (true, places), None)
    }

    /// Joins the one-unit segment of `set` to the open run that it follows, with the bytes that `lay` writes to the page
    /// behind that run, and returns whether it joined. The page is part of the run from the join on, so behind `Ok(false)`
    /// the volume and the set stand as they stood, and so do the set and the run's bytes behind an `Err` of `lay`. That
    /// run can then hold a receive-write buffer in the place of its small one. `Ok(false)` where the segment follows no
    /// open run and where [`write_at`](Self::write_at) would refuse it: the caller sends the segment from a buffer of its
    /// own, and that call names the refusal.
    ///
    /// The set is of an object of that one unit: a volume that joins pages alone sends the last page of a larger one by
    /// itself.
    #[inline(always)]
    pub(crate) fn lay_behind_run<E>(
        &mut self,
        set: WriteSet,
        lay: impl FnOnce(&mut [u8]) -> Result<(), E>,
    ) -> Result<bool, E> {
        if !joins(self.write_join, self.pages_out, 1) || self.open_runs.is_empty() {
            return Ok(false);
        }
        let (small_join, cut) = (self.class_join(true), self.cut());
        let Some(record) = self.writes.get(set.slot, set.generation) else {
            return Ok(false);
        };
        let (token, unit) = (record.authority, IO_UNIT as u32);
        let range = (cut.segment(record, 0) == unit && record.flush_refusal.refusal().is_none())
            .then(|| self.descriptor.device_range(record.start_unit, 0, unit))
            .flatten();
        let Some(range) = range else {
            return Ok(false);
        };
        let fill = crate::failover::serving::Operation::Fill;
        let admitted = Self::with_arm(&mut *self, |volume| {
            volume.authority.admit_at_sample(fill, token).is_ok()
        });
        if self.closed || !admitted || !self.metadata.is_open() {
            return Ok(false);
        }
        self.observe_unwound();
        if self.lost || self.table.recorded_loss() {
            return Ok(false);
        }
        let (members, join) = (self.write_join as usize / IO_UNIT, self.write_join);
        let alone = self.page_wait_us > 0;
        let pools = self.table.pools();
        let wider = pools.unclaimed_len(PoolKind::ReceiveWrite);
        let behind = self.open_runs.iter().copied().find(|&index| {
            let run = &self.runs[index as usize];
            let bound = if run.small { small_join } else { join };
            run.start + u64::from(run.len) == range.start()
                && run.accepts(&range, token, (members, bound, alone), (wider, 0))
        });
        let Some(index) = behind else {
            return Ok(false);
        };
        let Some(record) = self.writes.get_mut(set.slot, set.generation) else {
            unreachable!("looked up above")
        };
        // The right is installed ahead of the bytes, whose stores its exchange would wait for.
        let member = seat(self.storage, &mut self.client_writes, record, set, range);
        let run = &mut self.runs[index as usize];
        run.holds(pools, run.len as usize + IO_UNIT);
        let Some(held) = run.buffer.as_mut() else {
            unreachable!("an open run holds its members' bytes")
        };
        if let Err(given_up) = lay(&mut held.bytes_mut()[run.len as usize..][..IO_UNIT]) {
            record.lower(&mut self.client_writes, 1);
            record.progress.outstanding_units -= member.units;
            record.progress.submitted_units -= member.units;
            if record.progress.outstanding_commands == 0 {
                release_right(self.storage, record.id);
            }
            return Err(given_up);
        }
        self.joins += 1;
        self.adjoining = true;
        self.segment_end = range.end();
        run.len += unit;
        run.members.push(member);
        Ok(true)
    }

    pub(crate) fn pairs_writes(&self) -> bool {
        self.pair_paid && self.write_commands.min(self.open_writes) >= 2
    }

    pub(crate) fn turns_pay_a_pair(&mut self, pays: bool) {
        self.pair_paid = pays;
    }

    pub(super) fn holding(&self) -> Option<WriteSet> {
        self.pair_waits.filter(|set| {
            (self.writes.get(set.slot, set.generation)).is_some_and(|record| {
                !fill::ended(record.attempt.load(Ordering::Relaxed), record.serial)
            })
        })
    }

    pub(crate) fn hold_places(&mut self, set: WriteSet) {
        if self.pairs_writes() && self.holding().is_none() {
            self.pair_waits = Some(set);
        }
    }

    pub(crate) fn holds_places(&self, set: WriteSet) -> bool {
        self.holding() == Some(set)
    }

    pub(crate) fn rest_places(&mut self, rests: bool) {
        self.pair_rests = rests;
    }

    pub(super) fn room_of(&self, set: WriteSet) -> u32 {
        match self.holding() {
            Some(holder) if holder != set && !self.pair_rests => {
                self.write_room().saturating_sub(2)
            }
            _ => self.write_room(),
        }
    }

    /// A full run returns `Err(piece)` with `piece` unchanged, even when `pad` is true. When the run has room and `pad` is true, `lend` returns `Err(piece)` if [`NicHold::pad_back`] fails.
    pub(crate) fn lend(
        &mut self,
        set: WriteSet,
        run: usize,
        piece: NicHold<'a>,
        pad: bool,
    ) -> Result<(), NicHold<'a>> {
        if self.writes.get(set.slot, set.generation).is_none() {
            return Err(piece);
        }
        let pair = match self.lending.pair(set) {
            Some(pair) => pair,
            None => {
                if self.lending.live as usize == self.lending.pairs.len() {
                    self.return_ended_lent();
                }
                match self.lending.take(set) {
                    Some(pair) => pair,
                    None => return Err(piece),
                }
            }
        };
        let run = &mut self.lending.pairs[pair].runs[run];
        let listed = match pad {
            true => self.table.list_padded(run, piece),
            false => self.table.list(run, piece),
        };
        listed.map_err(|(piece, _)| piece)
    }

    /// `lent_run` returns `None` if the slot and generation identify no live write set or if `set` has no lending pair.
    pub(crate) fn lent_run(&mut self, set: WriteSet, run: usize) -> Option<Listing<'_, 'a>> {
        self.writes.get(set.slot, set.generation)?;
        let pair = self.lending.pair(set)?;
        Some(self.table.listing(&mut self.lending.pairs[pair].runs[run]))
    }

    /// `front` returns `true` when the first piece of `set`'s first run accepts `header` into its front pad and extends to cover it. A missing pair or empty first run yields `false`.
    pub(crate) fn front(&mut self, set: WriteSet, header: &[u8]) -> bool {
        let Some(pair) = self.lending.pair(set) else {
            return false;
        };
        (self.table).front(&mut self.lending.pairs[pair].runs[0], header)
    }

    pub(crate) fn unlend(&mut self, set: WriteSet, run: usize, buffer: &mut Buffer<'a>, at: usize) {
        let Some(pair) = self.lending.pair(set) else {
            unreachable!("a segment with a lent run belongs to a write set that holds a pair")
        };
        let mut at = at;
        let run = &mut self.lending.pairs[pair].runs[run];
        self.report.write_lists_copied += u64::from(!run.is_empty());
        for hold in run.drain() {
            let bytes = hold.bytes();
            buffer.bytes_mut()[at..at + bytes.len()].copy_from_slice(bytes);
            at += bytes.len();
        }
    }

    #[inline]
    pub(super) fn return_ended_lent(&mut self) {
        let ended = self.storage.unlent.load(Ordering::Acquire);
        if ended == self.lending.seen {
            debug_assert!(
                (0..self.lending.pairs.len()).all(|pair| self.lent_live(pair)),
                "a fill with a lent pair ended uncounted"
            );
            return;
        }
        self.return_lent(ended);
    }

    #[inline(never)]
    fn return_lent(&mut self, ended: u64) {
        self.lending.seen = ended;
        let mut held = self.lending.live;
        for pair in 0..self.lending.pairs.len() {
            if held == 0 {
                break;
            }
            if self.lending.pairs[pair].set.is_none() {
                continue;
            }
            held -= 1;
            if !self.lent_live(pair) {
                self.lending.release(pair);
            }
        }
    }

    /// Whether `pair` is free or its set's fill has not ended.
    fn lent_live(&self, pair: usize) -> bool {
        self.lending.pairs[pair].set.is_none_or(|set| {
            let record = self.writes.get(set.slot, set.generation);
            record.is_some_and(|record| {
                !fill::ended(record.attempt.load(Ordering::Relaxed), record.serial)
            })
        })
    }

    pub(crate) fn write_list(
        &mut self,
        set: WriteSet,
        buffer: Buffer<'a>,
        offset_units: u32,
        (run, head, tail): (usize, u32, std::ops::Range<u32>),
        places: u32,
    ) -> Result<(), (Buffer<'a>, Refusal)> {
        let Some(pair) = self.lending.pair(set) else {
            return Err((buffer, Refusal::Unaligned));
        };
        let listed = (pair, run, head, tail);
        self.write_segment(set, buffer, offset_units, (true, places), Some(listed))
    }

    pub(crate) fn write_empty_record(
        &mut self,
        set: WriteSet,
        buffer: Buffer<'a>,
    ) -> Result<(), (Buffer<'a>, Refusal)> {
        self.write_segment(set, buffer, 0, (false, 1), None)
    }

    fn write_segment(
        &mut self,
        set: WriteSet,
        buffer: Buffer<'a>,
        offset_units: u32,
        (ordered, places): (bool, u32),
        listed: Option<(usize, usize, u32, std::ops::Range<u32>)>,
    ) -> Result<(), (Buffer<'a>, Refusal)> {
        let places = if self.pairs_writes() { places } else { 1 };
        let (write_join, pages_out) = (self.write_join, self.pages_out);
        let mut room = if write_join == 0 || pages_out.is_some() {
            self.room_of(set)
        } else {
            0
        };
        let cut = self.cut();
        // At `write_join` 0 this is the write's one lookup of its set: the record serves its checks, its range and its counts through the submit. A set that is gone holds no serving token, and a fill without one is refused `Closed`.
        let Some(mut record) = self.writes.get_mut(set.slot, set.generation) else {
            return Err((buffer, Refusal::Closed));
        };
        let token = record.authority;
        let armed = self.armed.replace(true);
        let withdrawal = super::tick::WithdrawOnUnwind(&self.storage.readiness);
        // Each submitted write command takes one fresh serving-clock reading: `admit` takes it for a segment that `joins` sends on its own, and `ending_before_submit` takes it ahead of the command of a run or of a longer segment. A segment that joins issues no command, so the latest deadline sample admits it.
        let fill = crate::failover::serving::Operation::Fill;
        let units = match record.writes_one_extent_object() {
            true => u32::from(record.extent_units),
            false => record.progress.len_units,
        };
        let joined = joins(write_join, pages_out, units);
        let admitted = match joined {
            false => self.authority.admit(fill, token),
            true => self.authority.admit_at_sample(fill, token),
        };
        let refused = self.closed || admitted.is_err();
        withdrawal.returned();
        self.armed.set(armed);
        if refused {
            return Err((buffer, Refusal::Closed));
        }
        // RESET-BEFORE-OVERWRITE: `receive` refuses `Bootstrapping` before any payload write, so a payload write before the volume opened, by its bootstrap roots or the warm commit, is a caller defect.
        assert!(
            self.metadata.is_open(),
            "a payload write submitted before both RESET roots persisted or the warm commit"
        );
        // A set whose run a flush ended unwritten sends no later segment: the segment takes the saved refusal ahead of a join or a flush, whatever its length.
        if let Some(refusal) = record.flush_refusal.refusal() {
            return Err((buffer, refusal));
        }
        if joined {
            let (len, form) = (cut.segment(record, offset_units), record.form);
            // Between ticks, `observe_unwound` counts a volume loss if a tick, `close`, `flush_writes` or `write_at` unwound while armed.
            self.observe_unwound();
            // A copied record in one command joins no run: a run ahead of it would take a part and leave the rest a second command, where its client was granted one place.
            let joins = ordered && listed.is_none() && form != LargeForm::Whole;
            if joins && len <= self.write_join {
                return self.join_at(set, buffer, offset_units);
            }
            if ordered && !self.open_runs.is_empty() {
                self.armed.set(true);
                let withdrawal = super::tick::WithdrawOnUnwind(&self.storage.readiness);
                self.flush_open_runs(false);
                withdrawal.returned();
                self.armed.set(false);
                // A refusal this flush saved on the set comes ahead of the `TableFull` of a run that stays open: the set sends no later segment, so its segment has no retry to wait for.
                if let Some(refusal) = (self.writes.get(set.slot, set.generation))
                    .and_then(|record| record.flush_refusal.refusal())
                {
                    return Err((buffer, refusal));
                }
                if !self.open_runs.is_empty() {
                    return Err((
                        buffer,
                        Refusal::TableFull {
                            abandoned: self.table.report().abandoned,
                        },
                    ));
                }
            }
            // A segment sent as its own command passes the checks the flush gives a run, whether or not a run waited at this call: the volume's loss, the storage's cutoff and readiness, the metadata, and the set's token on a reading taken behind any flush.
            let armed = self.armed.replace(true);
            let withdrawal = super::tick::WithdrawOnUnwind(&self.storage.readiness);
            let ending = self.ending_before_submit(token);
            withdrawal.returned();
            self.armed.set(armed);
            if let Some((_, refusal)) = ending {
                return Err((buffer, refusal));
            }
            // The flush and the checks end runs and change counts, so the room is read and the set looked up again behind them.
            room = self.room_of(set);
            record = match self.writes.get_mut(set.slot, set.generation) {
                Some(record) => record,
                None => return Err((buffer, Refusal::Closed)),
            };
        }
        if room < places {
            self.fill_waits = true;
            return Err((
                buffer,
                Refusal::TableFull {
                    abandoned: self.table.report().abandoned,
                },
            ));
        }
        // READ-ORDER: When READ-ORDER holds a segment, `Volume::write_at` returns `Refusal::TableFull` before checking the device range.
        let share = (self.read_commands, self.read_free);
        let standing = ReadOrder::stands(share);
        if ordered && (self.order).keeps(standing, &mut self.report, &self.storage.platform) {
            return Err((
                buffer,
                Refusal::TableFull {
                    abandoned: self.table.report().abandoned,
                },
            ));
        }
        let len = cut.segment(record, offset_units);
        let Some(range) = self.descriptor.device_range(
            record.start_unit,
            u64::from(offset_units) * IO_UNIT as u64,
            len,
        ) else {
            return Err((buffer, Refusal::OutOfCapacity));
        };
        #[cfg(test)]
        super::write_guard::check(self.storage, record.id, range);
        // SAFETY: `begin_fill` asserted the set's slot is below this storage's `O`.
        let slot_word = unsafe { self.storage.pool().slot_word(record.id.slot().0) };
        let installs = record.progress.outstanding_commands == 0;
        if installs && !word::install(slot_word, record.id.incarnation(), 1) {
            panic!("a filling slot's count is nonzero or its word names another object");
        }
        debug_assert!(self.scratch.is_empty(), "terminals apply before submits");
        let units = len / IO_UNIT as u32;
        let span = span_of(record.start_unit + u64::from(offset_units), units);
        record.raise(&mut self.client_writes);
        record.progress.outstanding_units += units;
        self.unwound_writes += 1;
        self.write_held += 1;
        let withdrawal = super::tick::WithdrawOnUnwind(&self.storage.readiness);
        self.table.write_lane(Some((set.slot, set.generation)));
        let (result, listed) = match listed {
            None => (self.table.submit_write(buffer, range), false),
            Some((pair, run, head, tail)) => {
                let holds = &mut self.lending.pairs[pair].runs[run];
                let result = (self.table).submit_write_list(buffer, head, holds, tail, range);
                (result, true)
            }
        };
        self.table.write_lane(None);
        withdrawal.returned();
        self.unwound_writes -= 1;
        match result {
            Ok(token) => {
                record.progress.submitted_units += units;
                let slot = set.slot;
                map_token(&mut self.tokens, token, Owner::Write { slot, span });
                #[cfg(test)]
                {
                    let serial = record.serial.get();
                    self.record_bound(token, super::attach::Bound::Write { set, serial });
                }
                self.report.writes_submitted += 1;
                self.report.write_members += 1;
                self.report.write_lists += u64::from(listed);
                self.fill_waits = false;
                if self.pair_waits == Some(set) {
                    self.pair_waits = None;
                }
                self.order.sent(&self.report);
                self.recovery.submitted_write(&self.storage.readiness);
                self.count_turn_write(len);
                if !ordered {
                    let sealed = match self.by_place() {
                        true => 1,
                        false => self.open_runs.len(),
                    };
                    for &index in self.open_runs.iter().take(sealed) {
                        self.runs[index as usize].state = RunState::Sealed;
                    }
                }
                self.observe_recorded_loss();
                Ok(())
            }
            Err(Rejected { buffer, refusal }) => {
                self.write_held -= 1;
                record.lower(&mut self.client_writes, 1);
                record.progress.outstanding_units -= units;
                self.report.writes_refused += 1;
                if installs {
                    release_right(self.storage, record.id);
                }
                Err((buffer, refusal))
            }
        }
    }

    /// The segment spans the bytes of `buffer` that [`WriteCut::segment`] gives the set's form. An open run accepts it at either end when `run.token == record.authority` and the combined run fits within its bound in bytes and `write_join / IO_UNIT` members.
    /// JOIN-CLASS: The bound is `small_join`, capped at `write_join`, while `run.small` is set and the segment's record is `PutClass::Small`; otherwise it is `write_join`. `run.small` is set while every member's record is `PutClass::Small`.
    /// Opening a run requires write room and an idle record; joining an eligible open run succeeds when either is exhausted.
    /// Attach enforces `write_join <= write_max <= buffer_len`, so the receive buffer can hold the whole run after a front join.
    ///
    /// # Errors
    ///
    /// `DeviceLost`, `Closed`, `OutOfCapacity` and `TableFull` return the buffer before the set's counts or right change.
    fn join_at(
        &mut self,
        set: WriteSet,
        mut buffer: Buffer<'a>,
        offset_units: u32,
    ) -> Result<(), (Buffer<'a>, Refusal)> {
        if self.lost || self.table.recorded_loss() {
            return Err((buffer, Refusal::DeviceLost));
        }
        let room = self.room_of(set);
        let (small_join, cut) = (self.class_join(true), self.cut());
        let Some(record) = self.writes.get_mut(set.slot, set.generation) else {
            return Err((buffer, Refusal::Closed));
        };
        let len = cut.segment(record, offset_units);
        let Some(range) = self.descriptor.device_range(
            record.start_unit,
            u64::from(offset_units) * IO_UNIT as u64,
            len,
        ) else {
            return Err((buffer, Refusal::OutOfCapacity));
        };
        let refusal = if buffer.kind() == PoolKind::Reservation {
            Some(Refusal::ReservationBuffer)
        } else if !buffer.belongs_to(self.table.pools()) {
            Some(Refusal::ForeignArena)
        } else {
            None
        };
        if let Some(refusal) = refusal {
            return Err((buffer, refusal));
        }
        let (join, members) = (self.write_join, self.write_join as usize / IO_UNIT);
        let small =
            PutClass::of(u64::from(record.progress.len_units) * IO_UNIT as u64) == PutClass::Small;
        let bound = |run: &Run<'_>| match run.small && small {
            true => small_join,
            false => join,
        };
        let (runs, pools) = (&self.runs, self.table.pools());
        let wider = pools.unclaimed_len(PoolKind::ReceiveWrite);
        let capacity = buffer.capacity();
        let alone = self.page_wait_us > 0;
        let joined = self.open_runs.iter().copied().find(|&index| {
            let run = &runs[index as usize];
            run.accepts(
                &range,
                record.authority,
                (members, bound(run), alone),
                (wider, capacity),
            )
        });
        if joined.is_none() && (room == 0 || self.idle_runs.is_empty()) {
            return Err((
                buffer,
                Refusal::TableFull {
                    abandoned: self.table.report().abandoned,
                },
            ));
        }
        assert!(
            !buffer.device_held(),
            "a buffer a device reads takes no device write"
        );
        if len as usize > buffer.capacity() {
            return Err((buffer, Refusal::SpanTooLong));
        }
        let mut member = seat(self.storage, &mut self.client_writes, record, set, range);
        self.joins += u64::from(joined.is_some());
        self.adjoining = joined.is_some() || self.segment_end == range.start();
        self.segment_end = range.end();
        if let Some(index) = joined {
            let run = &mut self.runs[index as usize];
            let (at, len) = (run.len as usize, len as usize);
            let behind = run.start + run.len as u64 == range.start();
            if behind {
                run.holds(pools, at + len);
            }
            let Some(held) = run.buffer.as_mut() else {
                unreachable!("an open run holds its members' bytes")
            };
            if behind {
                held.bytes_mut()[at..at + len].copy_from_slice(&buffer.bytes()[..len]);
            } else {
                buffer.bytes_mut()[len..len + at].copy_from_slice(&held.bytes()[..at]);
                run.buffer = Some(buffer);
                run.start = range.start();
            }
            run.len += len as u32;
            run.small &= small;
            run.members.push(member);
            return Ok(());
        }
        if let Some(&index) = self.open_runs.back() {
            let run = &mut self.runs[index as usize];
            let bound = bound(run);
            let head = bound.saturating_sub(run.len);
            if run.state == RunState::Open
                && !(alone && run.page.is_some())
                && run.token == record.authority
                && run.start + u64::from(run.len) == range.start()
                && (1..len).contains(&head)
                && run.reach(wider) >= bound as usize
            {
                run.holds(pools, bound as usize);
                let Some(held) = run.buffer.as_mut() else {
                    unreachable!("an open run holds its members' bytes")
                };
                let (at, cut) = (run.len as usize, head as usize);
                held.bytes_mut()[at..at + cut].copy_from_slice(&buffer.bytes()[..cut]);
                buffer.bytes_mut().copy_within(cut..len as usize, 0);
                let units = head / IO_UNIT as u32;
                run.len = bound;
                run.small &= small;
                run.members.push(Member { units, ..member });
                record.raise(&mut self.client_writes);
                member.units -= units;
                member.start += u64::from(head);
            }
        }
        let Some(index) = self.idle_runs.pop() else {
            unreachable!("the check above found a free run record")
        };
        self.run_opened_us = self.turn_us;
        let run = &mut self.runs[index as usize];
        debug_assert_eq!(run.state, RunState::Idle);
        *run = Run {
            state: RunState::Open,
            buffer: Some(buffer),
            token: record.authority,
            start: member.start,
            len: member.units * IO_UNIT as u32,
            small,
            members: std::mem::take(&mut run.members),
            page: None,
        };
        run.members.push(member);
        self.open_runs.push_back(index);
        self.write_held += 1;
        Ok(())
    }

    /// `ending_before_submit` gives recorded volume loss precedence over refusal. A poll, an accepted submit, or a quiesce can record the loss.
    /// It returns the ending with the refusal that the ended run saves on its sets and that a segment sent as its own command returns: a loss pairs `Ending::Failed` with `Refusal::DeviceLost`, and every other cause pairs `Ending::Refused` with `Refusal::Closed`.
    pub(super) fn ending_before_submit(
        &mut self,
        token: Option<crate::failover::serving::Token>,
    ) -> Option<(Ending, Refusal)> {
        let fill = crate::failover::serving::Operation::Fill;
        self.ending_unless(|volume| volume.admit_authority(fill, token).is_ok())
    }

    fn ending_at_sample(
        &mut self,
        token: Option<crate::failover::serving::Token>,
    ) -> Option<(Ending, Refusal)> {
        let fill = crate::failover::serving::Operation::Fill;
        self.ending_unless(|volume| volume.admit_authority_at_sample(fill, token).is_ok())
    }

    #[inline(always)]
    fn ending_unless(&mut self, admitted: impl FnOnce(&Self) -> bool) -> Option<(Ending, Refusal)> {
        const LOST: (Ending, Refusal) = (Ending::Failed, Refusal::DeviceLost);
        if self.observe_recorded_loss() {
            Some(LOST)
        } else if self.closed
            || self.storage.closed().load(Ordering::Relaxed)
            || matches!(
                self.storage.readiness.state(),
                super::super::readiness::State::Withheld | super::super::readiness::State::Closed
            )
            || !self.metadata.is_open()
            || !admitted(self)
        {
            Some(if self.flush_reads_loss() {
                LOST
            } else {
                (Ending::Refused, Refusal::Closed)
            })
        } else {
            None
        }
    }

    /// `flush_runs` fails a run on volume loss. Otherwise, it refuses the run if the volume or storage is closed, readiness is `Withheld` or `Closed`, metadata is not open, or the token fails the `Fill` authority check.
    /// Behind each refused submission `flush_runs` asks the driver for a loss. A `busy` refusal on a device the driver reads live ends the pass with the run first in line for retry; a `busy` refusal with a loss read, and every other submission refusal, fails the run.
    /// `flush_runs` treats a pre-submission refusal as `Ending::Failed` when `flush_reads_loss` reports loss and as `Ending::Refused` otherwise.
    /// Ahead of each submit `flush_runs` cuts from the run's ends the members whose set holds a saved refusal ([`cut_refused`](Self::cut_refused)); a run of such members alone ends `Ending::Refused` with no submit attempt.
    /// `flush_runs` returns the submitted command count and whether a `busy` refusal on a live device ended the pass.
    #[inline(always)]
    pub(super) fn flush_runs(&mut self) -> (u32, bool) {
        if self.open_runs.is_empty() {
            return (0, false);
        }
        self.flush_open_runs(true)
    }

    /// The bytes of the first command of a fill of `units` units, and whether that length stands: `false` leaves it to [`settle_cut`](Self::settle_cut) at the fill's second command.
    pub(crate) fn opening_cut(&self, units: u32, whole: bool) -> (u32, bool) {
        match whole && self.large.others.is_some() && self.lists(units) {
            true => (self.large.few, false),
            false => (self.cut().command_len(units, whole), true),
        }
    }

    /// Reads FEW-OPEN and WHOLE-WHERE-FULL for the fill of `set` ahead of its first submit and returns the bytes of each of its commands. A fill that is given the `few` form takes a free place among the owing, and the place of a fill that OWED-WAIT ([`OWED_WAIT_US`]) passes over where none is free, so fills that stopped cannot hold every place.
    pub(crate) fn settle_cut(&mut self, set: WriteSet) -> u32 {
        let owed = self.owed_parts();
        let open = self.write_held + owed;
        if self.large.full_us >= FULL_FROM_US
            && (self.large).is_full(self.write_room().saturating_sub(owed), open)
            && let Some(record) = self.writes.get_mut(set.slot, set.generation)
        {
            record.form = LargeForm::Whole;
            return self.write_max;
        }
        let few = self.large.few;
        let left =
            |record: &WriteRecord<'_>| (record.progress.len_units * IO_UNIT as u32).div_ceil(few);
        let Some(parts) = self.writes.get(set.slot, set.generation).map(left) else {
            return self.write_part;
        };
        let few_open = self.large.admits(open) && owed + parts <= self.room_of(set);
        let (now_us, owing) = (self.turn_us, &self.large.owing);
        let passed = |place: &Option<Owing>| place.is_some_and(|owing| owing.stopped(now_us));
        let place =
            (owing.iter().position(Option::is_none)).or_else(|| owing.iter().position(passed));
        let (Some(place), Some(record)) = (
            place.filter(|_| few_open),
            self.writes.get_mut(set.slot, set.generation),
        ) else {
            return self.write_part;
        };
        self.large.owing[place] = Some(Owing {
            set,
            submitted_units: record.progress.submitted_units,
            since_us: now_us,
        });
        record.form = LargeForm::Few;
        few
    }

    /// The commands that fills of the `few` form have still to submit, less those of the fills that OWED-WAIT ([`OWED_WAIT_US`]) passes over. Each count notes beside a fill the units that it has submitted, with the owner turn's time where they changed.
    fn owed_parts(&mut self) -> u32 {
        let (writes, few, now_us) = (&self.writes, self.large.few, self.turn_us);
        let mut owed = 0;
        for place in &mut self.large.owing {
            let progress = place
                .and_then(|owing| writes.get(owing.set.slot, owing.set.generation))
                .filter(|record| {
                    !fill::ended(record.attempt.load(Ordering::Relaxed), record.serial)
                })
                .map(|record| record.progress)
                .filter(|progress| progress.submitted_units < progress.len_units);
            let (Some(owing), Some(progress)) = (place.as_mut(), progress) else {
                *place = None;
                continue;
            };
            if owing.submitted_units != progress.submitted_units {
                (owing.submitted_units, owing.since_us) = (progress.submitted_units, now_us);
            }
            if !owing.stopped(now_us) {
                let units = progress.len_units - progress.submitted_units;
                owed += (units * IO_UNIT as u32).div_ceil(few);
            }
        }
        owed
    }

    /// FILL-ROUND: whether the reads yield to a run that waits for a place of the driver's shares. They do from the tick in which as many read commands of GETs have ended, since the flush that first found the run no place, as the shares count reads (`gets`), and until a flush sends a run.
    pub(super) fn reads_yield(&self) -> bool {
        let over = |until| ReadOrder::read_ends(&self.report) >= until;
        !self.open_runs.is_empty() && self.fill_round.is_some_and(over)
    }

    fn at_device(&self) -> u32 {
        self.write_held.saturating_sub(self.waiting_runs())
    }

    fn owed_runs(&self) -> u32 {
        let waiting = self.waiting_runs();
        if !self.by_place() {
            return waiting - u32::from(self.held_page().is_some());
        }
        let sealed = (self.open_runs.iter())
            .filter(|&&index| self.runs[index as usize].state == RunState::Sealed)
            .count() as u32;
        sealed
            .max(self.pace.hold().saturating_sub(self.at_device()))
            .min(waiting)
    }

    /// Whether a flush sends its runs in the order of their places. A volume of any other row sends them as they opened and keeps the newest one open under [`held_run`](Self::held_run)'s rule.
    fn by_place(&self) -> bool {
        !self.storage.hold_full && self.pages_out.is_none()
    }

    /// The newest run stays open if its state is `RunState::Open`, it holds fewer bytes than its JOIN-CLASS bound, and the row's threshold holds. With `hold_full`, the device must have at least one outstanding write and `company` decides. [`Company::Absent`] keeps no run. [`Company::Comes`] keeps the run while `adjoining` is true and either [`write_room`](Self::write_room) returns zero or the owner turn's time is less than [`HOLD_WAIT_US`] past `run_opened_us`, the owner turn's time when the newest run opened (JOIN-WAIT). [`Company::Waits`] keeps the run in those cases and while the owner turn's time is less than [`HOLD_FULL_US`] past `run_opened_us`. With `pages_out` set, more than `pages_out` run records must be in use, or more than `pages_part` while the run holds fewer than [`HOLD_PAGES`] pages and the owner turn's time is less than [`HOLD_WAIT_US`] past `run_opened_us`.
    fn held_run(&self, page: Option<u32>) -> Option<u32> {
        let mut newest = self.open_runs.iter().copied().rev();
        let apart = |index: u32| self.page_wait_us > 0 && self.runs[index as usize].page.is_some();
        let index = newest.find(|&index| page != Some(index) && !apart(index))?;
        let run = &self.runs[index as usize];
        let within = |bound| {
            matches!(
                (self.turn_us, self.run_opened_us),
                (Some(now), Some(opened)) if now.saturating_sub(opened) < bound
            )
        };
        let waits = within(HOLD_WAIT_US);
        let used = (self.runs.len() - self.idle_runs.len()) as u32;
        let stands = match self.pages_out {
            Some(most) => {
                let used = used - u32::from(page.is_some());
                let gathers = waits && run.len < HOLD_PAGES * IO_UNIT as u32;
                used > most || used > self.pages_part && gathers
            }
            None => {
                let adjoins = self.adjoining && (waits || self.write_room() == 0);
                self.at_device() >= 1
                    && match self.company {
                        Company::Absent => false,
                        Company::Comes => adjoins,
                        Company::Waits => adjoins || within(HOLD_FULL_US),
                    }
            }
        };
        let join = self.class_join(run.small);
        (run.state == RunState::Open && run.len < join && stands).then_some(index)
    }

    fn sort_by_place(&mut self) {
        let payload = self.descriptor.geometry.payload_units() * IO_UNIT as u64;
        let below = payload + payload / 2;
        let (runs, sent_end) = (&self.runs, self.sent_end);
        self.open_runs
            .make_contiguous()
            .sort_unstable_by_key(|&index| {
                let run = &runs[index as usize];
                let ahead = (run.start + below).saturating_sub(sent_end) % payload;
                (run.state != RunState::Sealed, ahead)
            });
    }

    fn first_stays(&mut self) -> bool {
        self.fill_first();
        let Some(&index) = self.open_runs.front() else {
            return false;
        };
        let run = &self.runs[index as usize];
        run.state == RunState::Open
            && run.len < self.class_join(run.small)
            && self.at_device() >= self.pace.hold()
    }

    fn fill_first(&mut self) {
        while let (Some(&first), Some(&next)) = (self.open_runs.front(), self.open_runs.get(1)) {
            let run = &self.runs[first as usize];
            let pools = self.table.pools();
            let held = run.reach(pools.unclaimed_len(PoolKind::ReceiveWrite));
            let whole = (self.write_join as usize).min(held / IO_UNIT * IO_UNIT) as u32;
            let mixes = !run.small || self.large_from(next) < run.start + u64::from(whole);
            let room = whole.min(self.class_join(!mixes)).saturating_sub(run.len);
            let (token, end) = (run.token, run.start + u64::from(run.len));
            let continues = |after: &Run<'_>| {
                after.state == RunState::Open
                    && after.page.is_none()
                    && after.token == token
                    && after.start == end
            };
            if room == 0
                || run.state != RunState::Open
                || run.page.is_some()
                || !continues(&self.runs[next as usize])
                || !self.cut_refused(next)
                || !continues(&self.runs[next as usize])
            {
                return;
            }
            let taken = room.min(self.runs[next as usize].len);
            let run = &mut self.runs[first as usize];
            run.holds(pools, (run.len + taken) as usize);
            self.move_head(next, first, taken);
            if self.runs[next as usize].len > 0 {
                return;
            }
            self.open_runs.remove(1);
            self.write_held -= 1;
            self.idle(next);
        }
    }

    fn large_from(&self, index: u32) -> u64 {
        let run = &self.runs[index as usize];
        let large = |member: &&Member| {
            (self.writes.get(member.set.slot, member.set.generation)).is_some_and(|record| {
                let bytes = u64::from(record.progress.len_units) * IO_UNIT as u64;
                PutClass::of(bytes) != PutClass::Small
            })
        };
        (run.members.iter())
            .filter(|_| !run.small)
            .filter(large)
            .map(|member| member.start)
            .min()
            .unwrap_or(u64::MAX)
    }

    fn move_head(&mut self, next: u32, first: u32, taken: u32) {
        let large = self.large_from(next);
        let Ok([from, into]) = (self.runs).get_disjoint_mut([next as usize, first as usize]) else {
            unreachable!("two waiting runs hold two records")
        };
        let (Some(source), Some(held)) = (from.buffer.as_mut(), into.buffer.as_mut()) else {
            unreachable!("an open run holds its members' bytes")
        };
        let (at, len) = (into.len as usize, taken as usize);
        held.bytes_mut()[at..at + len].copy_from_slice(&source.bytes()[..len]);
        (source.bytes_mut()).copy_within(len..from.len as usize, 0);
        let cut = from.start + u64::from(taken);
        let mut at = 0;
        while let Some(member) = from.members.get_mut(at) {
            if member.start >= cut {
                at += 1;
                continue;
            }
            let units = ((cut - member.start) / IO_UNIT as u64) as u32;
            if member.units <= units {
                into.members.push(from.members.swap_remove(at));
                continue;
            }
            into.members.push(Member { units, ..*member });
            (member.start, member.units) = (cut, member.units - units);
            if let Some(record) = self.writes.get_mut(member.set.slot, member.set.generation)
                && record.id.incarnation() == member.incarnation
            {
                record.raise(&mut self.client_writes);
                self.write_ends += 1;
            }
            at += 1;
        }
        into.len += taken;
        into.small &= large >= cut;
        (from.start, from.len) = (cut, from.len - taken);
        self.runs[next as usize].small = self.large_from(next) == u64::MAX;
    }

    /// [`flush_runs`](Self::flush_runs) calls `flush_open_runs` only when `open_runs` holds at least one run.
    /// `flush_open_runs` stays out of line, so a poll with no open run builds no stack frame for the pass.
    #[inline(never)]
    fn flush_open_runs(&mut self, hold: bool) -> (u32, bool) {
        let mut submitted = 0;
        // FILL-ROUND: the round stands only while a pass ends at a run that waits for a place.
        let mut round = self.fill_round.take();
        let by_place = hold && self.by_place();
        let page = if hold { self.page_stands_last() } else { None };
        let held = if hold && !by_place {
            self.held_run(page)
        } else {
            None
        };
        if let Some(index) = held {
            self.stand_last(index);
            page.into_iter().for_each(|page| self.stand_last(page));
        }
        if by_place {
            self.sort_by_place();
        } else {
            for &index in &self.open_runs {
                if held != Some(index) && page != Some(index) {
                    self.runs[index as usize].state = RunState::Sealed;
                }
            }
        }
        if !self.scratch.is_empty() && !self.observe_recorded_loss() {
            return (submitted, false);
        }
        let mut at = 0;
        while let Some(&index) = self.open_runs.get(at) {
            let token = self.runs[index as usize].token;
            if let Some((ending, refusal)) = self.ending_at_sample(token) {
                self.open_runs.remove(at);
                self.refuse_members(index, refusal);
                self.end_run(index, ending);
                continue;
            }
            if !self.cut_refused(index) {
                self.open_runs.remove(at);
                self.end_run(index, Ending::Refused);
                continue;
            }
            if by_place && (at > 0 || self.first_stays()) {
                at += 1;
                continue;
            }
            if page == Some(index) {
                return (submitted, false);
            }
            // The owner turn's allowance is spent: this run waits, sealed, for the next turn.
            if self.turn_writes == Some(0) {
                self.runs[index as usize].state = RunState::Sealed;
                return (submitted, false);
            }
            // READ-ORDER: a held run waits, sealed, for a later flush.
            let share = (self.read_commands, self.read_free);
            let standing = ReadOrder::stands(share);
            if (self.order).keeps(standing, &mut self.report, &self.storage.platform) {
                self.runs[index as usize].state = RunState::Sealed;
                return (submitted, false);
            }
            // JOIN-HOLD: the kept run is last in `open_runs`, so the pass ends here and the run stays open for later segments.
            if held == Some(index) {
                return (submitted, false);
            }
            if let Some((ending, refusal)) = self.ending_before_submit(token) {
                self.open_runs.pop_front();
                self.refuse_members(index, refusal);
                self.end_run(index, ending);
                continue;
            }
            // FILL-WAITS: a run that the driver's shares give no place waits, sealed and unpresented, for a later flush.
            let lane = self.by_place().then_some((index, 0));
            if lane.is_some() && !self.table.fill_has_place() {
                self.runs[index as usize].state = RunState::Sealed;
                // FILL-ROUND: the reads yield once as many of them have ended as the shares count.
                let shares = (self.table.attach_facts()).and_then(|facts| facts.identify.shares());
                let over = |gets| ReadOrder::read_ends(&self.report) + u64::from(gets);
                self.fill_round = round.or(shares.map(|shares| over(shares.gets)));
                return (submitted, false);
            }
            let run = &mut self.runs[index as usize];
            let Some(mut buffer) = run.buffer.take() else {
                unreachable!("an open run holds its members' bytes")
            };
            let Ok(range) = super::super::device::DeviceRange::new(run.start, run.len) else {
                unreachable!("a run is the union of adjacent member ranges")
            };
            run.state = RunState::Submitting;
            self.seal_page(index, &mut buffer);
            let sent_end = range.end();
            self.open_runs.pop_front();
            self.unwound_writes += 1;
            let withdrawal = super::tick::WithdrawOnUnwind(&self.storage.readiness);
            self.table.write_lane(lane);
            let result = self.table.submit_write(buffer, range);
            self.table.write_lane(None);
            withdrawal.returned();
            self.unwound_writes -= 1;
            match result {
                Ok(token) => {
                    let run = &mut self.runs[index as usize];
                    run.state = RunState::Mapped;
                    self.sent_end = sent_end;
                    round = None;
                    submitted += 1;
                    map_token(&mut self.tokens, token, Owner::Run(index));
                    self.report.writes_submitted += 1;
                    self.report.write_members += run.members.len() as u64;
                    self.order.sent(&self.report);
                    #[cfg(test)]
                    for at in 0..self.runs[index as usize].members.len() {
                        let set = self.runs[index as usize].members[at].set;
                        if let Some(record) = self.writes.get(set.slot, set.generation) {
                            let serial = record.serial.get();
                            self.record_bound(token, super::attach::Bound::Write { set, serial });
                        }
                    }
                    self.recovery.submitted_write(&self.storage.readiness);
                    self.count_turn_write(range.byte_len());
                    self.observe_recorded_loss();
                }
                Err(Rejected { buffer, refusal }) => {
                    self.report.writes_refused += 1;
                    // The run stands first in `open_runs` again, sealed and with its bytes, before the loss query: a query that unwinds leaves it there for the next flush or `close` to end.
                    let run = &mut self.runs[index as usize];
                    run.state = RunState::Sealed;
                    run.buffer = Some(buffer);
                    self.open_runs.push_front(index);
                    let lost = self.flush_reads_loss();
                    if super::tick::busy(refusal) && !lost {
                        return (submitted, true);
                    }
                    self.open_runs.pop_front();
                    self.refuse_members(index, refusal);
                    self.end_run(index, Ending::Failed);
                }
            }
        }
        (submitted, false)
    }

    /// Cuts from the ends of run `index` each member whose set holds a saved refusal, so the run's command starts and ends at a member of a live set.
    /// A cut member ends unwritten under its set's saved refusal, and the run keeps the bytes and the range of the members between its first and last live member.
    /// A member of such a set between two live members stays in the run: one command writes one unbroken range, so that member rides in it, counted until the terminal, and its set stays failed.
    /// Returns `false`, with the run unchanged, when every member's set holds a saved refusal.
    fn cut_refused(&mut self, index: u32) -> bool {
        let writes = &self.writes;
        let refused = |member: &Member| {
            (writes.get(member.set.slot, member.set.generation)).is_some_and(|record| {
                record.id.incarnation() == member.incarnation
                    && record.flush_refusal != SavedRefusal::None
            })
        };
        let run = &self.runs[index as usize];
        if !run.members.iter().any(refused) || self.carries_answered(index) {
            return true;
        }
        // The first byte of the first live member and the byte past the last.
        let (mut first, mut end) = (u64::MAX, 0);
        for member in run.members.iter().filter(|member| !refused(member)) {
            first = first.min(member.start);
            end = end.max(member.start + u64::from(member.units) * IO_UNIT as u64);
        }
        if first >= end {
            return false;
        }
        let mut at = 0;
        while let Some(&member) = self.runs[index as usize].members.get(at) {
            if (first..end).contains(&member.start) {
                at += 1;
                continue;
            }
            self.runs[index as usize].members.swap_remove(at);
            let identity = (member.set.generation, member.incarnation);
            let segment = (self.descriptor.payload_unit(member.start), member.units);
            let ended = self.end_member(member.set.slot, Some(identity), Ending::Refused, segment);
            debug_assert!(ended.is_some(), "a cut member's set is live");
        }
        let run = &mut self.runs[index as usize];
        let (skip, len) = ((first - run.start) as usize, (end - first) as u32);
        if skip > 0 {
            let Some(buffer) = run.buffer.as_mut() else {
                unreachable!("an open run holds its members' bytes")
            };
            buffer.bytes_mut().copy_within(skip..skip + len as usize, 0);
        }
        (run.start, run.len) = (first, len);
        self.cut_page(index);
        true
    }

    /// Starts an owner turn that may submit `commands` payload commands, and reads whether the volume stands full of writes where its row states a count for that ([`LargeWrites`]). Each payload command the volume submits before the next call counts against that allowance, and a flush submits a run only while the allowance has a command left; a run that the flush tries behind the last command stays sealed, first in line for the next turn's flush.
    pub(crate) fn begin_write_turn(&mut self, commands: u32, now_us: u64) {
        self.turn_writes = Some(commands);
        let last_us = self.turn_us.replace(now_us);
        if self.large.whole_of.is_some() {
            let since_us = last_us.map_or(0, |last| now_us.saturating_sub(last));
            (self.large).begin_turn(self.write_room(), self.write_held, since_us);
        }
        self.pace.begin_turn(now_us);
    }

    pub(crate) fn expect_company(&mut self, company: Company) {
        self.company = company;
    }

    /// Whether no write of an upload has an end to tell and no run waits for company.
    #[cfg(test)]
    pub(crate) fn rests_of_uploads(&self) -> bool {
        self.ended.len == 0 && !self.ended.over && self.company == Company::Absent
    }

    /// On a volume that no owner turn drives, `turn_write_room` returns `u32::MAX`.
    pub(crate) fn turn_write_room(&self) -> u32 {
        self.turn_writes
            .map_or(u32::MAX, |left| left.saturating_sub(self.owed_runs()))
    }

    /// The owner flushes waiting runs after PUT progress, so runs opened during that pass can submit in the same turn while payload allowance remains. With runs pending, `flush_writes` calls `observe_unwound` before flushing to handle a tick, `close`, `write_at` or `flush_writes` that unwound while armed.
    pub(crate) fn flush_writes(&mut self) {
        if self.open_runs.is_empty() {
            return;
        }
        self.observe_unwound();
        self.armed.set(true);
        let withdrawal = super::tick::WithdrawOnUnwind(&self.storage.readiness);
        self.flush_open_runs(true);
        withdrawal.returned();
        self.armed.set(false);
    }

    /// Counts one submitted payload command against the owner turn's allowance.
    #[inline]
    pub(super) fn count_turn_write(&mut self, len: u32) {
        self.pace.sent(len);
        if let Some(left) = &mut self.turn_writes {
            *left = left.saturating_sub(1);
        }
    }

    fn refuse_members(&mut self, index: u32, refusal: Refusal) {
        for member in &self.runs[index as usize].members {
            if let Some(record) = self.writes.get_mut(member.set.slot, member.set.generation)
                && record.id.incarnation() == member.incarnation
                && record.flush_refusal == SavedRefusal::None
            {
                record.flush_refusal = SavedRefusal::of(refusal);
                self.refusal_saved = true;
            }
        }
    }

    /// Returns `true` if a flush saved a refusal for a write set since the last call. Each call clears `refusal_saved`.
    pub(crate) fn take_refusal_saved(&mut self) -> bool {
        std::mem::take(&mut self.refusal_saved)
    }

    /// Returns `true` if a flush saved a refusal for a write set since the last [`take_refusal_saved`](Self::take_refusal_saved). The mark stays set.
    pub(crate) fn refusal_saved(&self) -> bool {
        self.refusal_saved
    }

    /// Asks the driver for a loss latched since the table's last record, with the volume armed for the query's length.
    /// A query that unwinds leaves `self.armed` set and readiness withdrawn, so `is_lost`, the next tick and `close` read the volume as lost.
    fn flush_reads_loss(&mut self) -> bool {
        Self::with_arm(&mut *self, |volume| volume.observe_driver_loss())
    }

    pub(super) fn fail_open_runs(&mut self) {
        while let Some(index) = self.open_runs.pop_front() {
            self.end_run(index, Ending::Failed);
        }
    }

    pub(crate) fn refuse_open_runs(&mut self) {
        for _ in 0..self.open_runs.len() {
            let Some(index) = self.open_runs.pop_front() else {
                return;
            };
            if self.carries_answered(index) {
                self.open_runs.push_back(index);
                continue;
            }
            self.refuse_members(index, Refusal::Closed);
            self.end_run(index, Ending::Refused);
        }
    }

    /// Applies a joined command's terminal to every member of run `index`, and counts the command done when every member completed its units and failed otherwise.
    /// A `Written` terminal completes units only on a device the driver reads live behind the deadline sample: on a lost device every member ends as a device failure, whatever its token reads.
    /// The run stands charged as a submit whose driver call unwound while the driver answers, so a loss query that unwinds leaves the run for the proven stop to end.
    pub(super) fn apply_run(&mut self, index: u32, ending: Ending) {
        let lost = ending == Ending::Written && {
            self.runs[index as usize].state = RunState::Submitting;
            self.unwound_writes += 1;
            let lost = self.observe_driver_loss();
            self.unwound_writes -= 1;
            lost
        };
        let ending = if lost { Ending::Failed } else { ending };
        self.write_strayed |= ending != Ending::Written;
        if self.end_run(index, ending) {
            self.report.writes_done += 1;
        } else {
            self.report.writes_failed += 1;
        }
    }

    /// `end_run` releases the write share and returns `index` to `idle_runs` even for a stale member. It returns `true` exactly when `ending` is `Written` and every `end_member` call returns `Some(true)`.
    fn end_run(&mut self, index: u32, ending: Ending) -> bool {
        let mut all = ending == Ending::Written;
        let page = self.runs[index as usize].page.take();
        for at in 0..self.runs[index as usize].members.len() {
            let member = self.runs[index as usize].members[at];
            let identity = (member.set.generation, member.incarnation);
            let segment = (self.descriptor.payload_unit(member.start), member.units);
            match self.end_member(member.set.slot, Some(identity), ending, segment) {
                Some(written) => all &= written,
                None => {
                    self.report.stale += 1;
                    all = false;
                }
            }
        }
        self.write_held -= 1;
        self.idle(index);
        if let Some(page) = page {
            self.end_page(page, ending);
        }
        all
    }

    fn idle(&mut self, index: u32) {
        let run = &mut self.runs[index as usize];
        run.state = RunState::Idle;
        run.buffer = None;
        run.token = None;
        run.members.clear();
        self.idle_runs.push(index);
    }

    /// Ends one outstanding command of the set in `slot`. A `Written` ending completes `units` when `admit_at_sample` admits the set's token for a fill; every other outcome fails the set, and `Failed` also records a device failure. A `Device` ending also sets the failed-write mark on the slot word, and the set's last command returns its write right; both go through `end_write`, which writes the mark ahead of the release.
    fn end_member(
        &mut self,
        slot: u32,
        identity: Option<(u64, u32)>,
        ending: Ending,
        (first_unit, units): (u64, u32),
    ) -> Option<bool> {
        let (generation, record) = self.writes.slot_mut(slot)?;
        if identity.is_some_and(|(at, incarnation)| {
            at != generation || record.id.incarnation() != incarnation
        }) {
            return None;
        }
        let mut failed = 0;
        let written = match ending {
            Ending::Written => self
                .authority
                .admit_at_sample(crate::failover::serving::Operation::Fill, record.authority)
                .is_ok(),
            Ending::Failed => {
                record.device_failed = true;
                false
            }
            Ending::Device => {
                record.device_failed = true;
                failed = if record.writes_one_extent_object() {
                    word::WRITE_FAILED
                } else {
                    record_failed_write(self.storage, span_of(first_unit, units))
                };
                false
            }
            Ending::Refused => false,
        };
        record.lower(&mut self.client_writes, 1);
        record.progress.outstanding_units -= units;
        self.write_ends += 1;
        if record.tag != UNTAGGED {
            self.ended.push(record.tag);
        }
        let last = record.progress.outstanding_commands == 0;
        if failed != 0 || last {
            end_write(self.storage, record.id, failed, last);
        }
        if written {
            record.progress.completed_units += units;
        } else {
            record.progress.failed = true;
        }
        let apart = record.apart;
        if record.progress.outstanding_commands == 0
            && fill::ended(record.attempt.load(Ordering::Relaxed), record.serial)
        {
            self.writes.remove(slot);
        }
        if apart && written {
            self.answer_row(WriteSet { slot, generation });
        }
        Some(written)
    }

    /// The progress of a live set, failed as well once the set's serving token admits no fill at the owner's latest deadline sample.
    pub(crate) fn write_progress(&self, set: WriteSet) -> Option<WriteProgress> {
        self.writes.get(set.slot, set.generation).map(|record| {
            let mut progress = record.progress;
            progress.failed |= !self.fills_admitted(record);
            progress
        })
    }

    pub(crate) fn write_ready(&self, set: WriteSet) -> bool {
        (self.writes.get(set.slot, set.generation))
            .is_some_and(|record| record.progress.is_ready() && self.fills_admitted(record))
    }

    pub(crate) fn write_unsent(&self, set: WriteSet) -> Option<bool> {
        let record = self.writes.get(set.slot, set.generation)?;
        let progress = &record.progress;
        let unsent = progress.submitted_units < progress.len_units && !progress.failed;
        Some(unsent && self.fills_admitted(record))
    }

    #[inline]
    fn fills_admitted(&self, record: &WriteRecord<'_>) -> bool {
        let fills = crate::failover::serving::Operation::Fill;
        (self.admit_authority_at_sample(fills, record.authority)).is_ok()
    }

    /// A live set reports whether a device terminal of the set failed or a submit of it unwound. `write_progress` also
    /// counts authority refusal at a terminal.
    pub(crate) fn write_terminal_failed(&self, set: WriteSet) -> Option<bool> {
        self.writes
            .get(set.slot, set.generation)
            .map(|record| record.device_failed)
    }

    /// The refusal a flush saved on a live set when it ended a run of the set unwritten: the first such refusal, which every later segment of the set takes.
    pub(crate) fn write_refusal(&self, set: WriteSet) -> Option<Refusal> {
        self.writes
            .get(set.slot, set.generation)
            .and_then(|record| record.flush_refusal.refusal())
    }

    /// Write commands of a live set that await terminal outcomes.
    pub(crate) fn write_outstanding(&self, set: WriteSet) -> Option<u32> {
        self.writes
            .get(set.slot, set.generation)
            .map(|record| record.progress.outstanding_commands)
    }

    /// Frees a set with nothing outstanding; a set with a command outstanding stays until its last terminal.
    pub(crate) fn end_fill(&mut self, set: WriteSet) {
        if let Some(pair) = self.lending.pair(set) {
            self.lending.release(pair);
        }
        if self
            .writes
            .get(set.slot, set.generation)
            .is_some_and(|record| record.progress.outstanding_commands == 0)
        {
            self.writes.remove(set.slot);
        }
    }

    /// Applies one write terminal to the set in `slot`: the right is released at the last outstanding terminal, before the units it completes, and the set is freed there when its fill ended.
    #[inline(never)]
    /// Applies one write terminal. `written` counts only while the set's serving
    /// token admits fills at the owner's latest deadline sample; a write that
    /// completes after its incarnation ended fails the set.
    pub(super) fn apply_write(&mut self, slot: u32, ending: Ending, span: ExtentLocator) {
        let segment = (span.start_unit(), span.len_units());
        self.write_strayed |= ending != Ending::Written;
        let Some(written) = self.end_member(slot, None, ending, segment) else {
            return;
        };
        self.write_held -= 1;
        if written {
            self.report.writes_done += 1;
        } else {
            self.report.writes_failed += 1;
        }
    }

    /// After a proven stop with every taken terminal applied, a set still counting a command holds only submits whose driver call unwound: each such set fails, and its right is released.
    #[inline(never)]
    pub(super) fn fail_unwound_writes(&mut self) {
        if self.unwound_writes == 0 {
            return;
        }
        self.unwound_writes = 0;
        self.write_strayed = true;
        for index in 0..self.runs.len() as u32 {
            if self.runs[index as usize].state == RunState::Submitting {
                self.end_run(index, Ending::Failed);
            }
        }
        debug_assert!(
            self.open_runs.is_empty(),
            "close failed every open run before the proven stop"
        );
        for slot in 0..self.writes.len() {
            let Some((_, record)) = self.writes.slot_mut(slot) else {
                continue;
            };
            let held = record.progress.outstanding_commands;
            if held > 0 {
                self.write_held -= held;
                self.write_ends += u64::from(held);
                self.ended.over = true;
                record.lower(&mut self.client_writes, held);
                record.progress.outstanding_units = 0;
                record.progress.failed = true;
                record.device_failed = true;
                release_right(self.storage, record.id);
                if fill::ended(record.attempt.load(Ordering::Relaxed), record.serial) {
                    self.writes.remove(slot);
                }
            }
        }
    }

    pub(crate) fn count_clients(&mut self, clients: ClientWrites) {
        self.client_writes = clients;
    }

    pub(crate) fn tag_client(&mut self, tag: u16, client: u16) {
        self.client_writes.of[usize::from(tag)] = client;
    }

    pub(crate) fn writes_of(&self, client: u16) -> u32 {
        self.client_writes.held[usize::from(client)]
    }

    /// The uploads that have a write out: each owns a write set that holds a write command.
    pub(crate) fn uploads_writing(&self) -> u32 {
        self.client_writes.writing
    }

    #[cfg(test)]
    pub(crate) fn assert_writes_counted(&self) {
        let counts = &self.client_writes;
        let (mut writing, mut held) = (0, vec![0; counts.held.len()]);
        for record in (0..self.writes.high_water()).filter_map(|slot| self.writes.slot(slot)) {
            let commands = record.progress.outstanding_commands;
            if let Some(&client) = counts.of.get(usize::from(record.tag)) {
                writing += u32::from(commands > 0);
                held[usize::from(client)] += commands;
            }
        }
        assert_eq!(
            (counts.writing, &counts.held[..]),
            (writing, &held[..]),
            "the uploads with a write out, and each client's write commands"
        );
    }

    pub(crate) fn stands_apart(&mut self, set: WriteSet) {
        if let Some(record) = self.writes.get_mut(set.slot, set.generation) {
            record.apart = true;
        }
    }

    pub(crate) fn tag_write(&mut self, set: WriteSet, tag: u16) -> bool {
        let record = self.writes.get_mut(set.slot, set.generation);
        let Some(record) = record.filter(|_| tag != UNTAGGED) else {
            return false;
        };
        if record.tag == UNTAGGED {
            record.tag = tag;
            if let Some(held) = self.client_writes.held_by(tag) {
                *held += record.progress.outstanding_commands;
                self.client_writes.writing += u32::from(record.progress.outstanding_commands > 0);
            }
        }
        debug_assert_eq!(record.tag, tag, "one upload owns a write set");
        true
    }

    /// Whether the next [`take_ended`](Self::take_ended) names `tag` or tells that it lost some.
    #[cfg(test)]
    pub(crate) fn tells_end(&self, tag: u16) -> bool {
        let ended = &self.ended;
        ended.over || ended.tags[..usize::from(ended.len)].contains(&tag)
    }

    pub(crate) fn take_ended(&mut self, mut each: impl FnMut(u16)) -> bool {
        let ended = &mut self.ended;
        for tag in &ended.tags[..usize::from(ended.len)] {
            each(*tag);
        }
        ended.len = 0;
        std::mem::take(&mut ended.over)
    }

    /// Write sets the array holds.
    #[cfg(test)]
    pub(crate) fn write_sets(&self) -> u32 {
        self.writes.live()
    }

    /// Payload write submits whose driver call unwound, counted until `fail_unwound_writes` clears the count.
    #[cfg(test)]
    pub(crate) fn unwound_writes(&self) -> u32 {
        self.unwound_writes
    }
}
