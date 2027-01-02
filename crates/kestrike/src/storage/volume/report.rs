//! The recovery report: what one attach's recovery did, phase by phase, in the caller's tick time, with the readiness transitions it took.
//!
//! REPORT-BOUNDED: the report stores counts, byte totals, tick times and typed states in fixed-size fields in the volume.

use std::fmt;

use super::super::checkpoint::SPLIT_WINDOWS;
use super::super::device::Disk;
use super::super::os::Platform;
use super::super::portable::ClockReason;
use super::super::readiness::{State, Word};
use super::super::record::HeaderMismatch;
use super::super::recovery::LoadCause;
use super::super::recovery::checkpoint::{ReadEnd, UnitDamage};
use super::super::recovery::delta::BlockHole;
use super::attach::Volume;
use crate::failover::records::MAX_CHAIN;

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
#[non_exhaustive]
pub enum RecoveryPhase {
    /// From the attach's first tick until the readiness word leaves `Detached` and `Loading`.
    Initialization,
    /// The owner's adoption of helper terminals; operations are the terminals adopted.
    Adoption,
    /// From `begin_replay` until `Live`; operations are the replay calls that advanced readiness, rows the admitted bindings.
    Replay,
    /// The first read that ended `Complete` at `Live`.
    FirstSafeHit,
    /// `Live` over restored bindings, the earliest a restored hit can serve; rows are the restored bindings, unweighted by demand.
    RetainedReadiness,
    /// The first payload write submitted at `Live`, the earliest a fill can land.
    FillReadiness,
}

/// The number of [`RecoveryPhase`]s.
pub const RECOVERY_PHASES: usize = RecoveryPhase::FillReadiness as usize + 1;

pub const RECOVERY_TRANSITIONS: usize = State::ALL_STATES.len();

/// One phase's span and counts; `start` and `end` are the tick times `poll_storage` was given, and a replay step between ticks carries the last tick's time.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default)]
#[non_exhaustive]
pub struct PhaseReport {
    pub start: Option<u64>,
    pub end: Option<u64>,
    pub operations: u64,
    pub rows: u64,
}

/// One readiness transition a tick observed, at that tick's time.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
#[non_exhaustive]
pub struct Transition {
    pub from: State,
    pub to: State,
    pub at: u64,
}

/// `RecoveryReport` is one attach's recovery report.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default)]
#[non_exhaustive]
pub struct RecoveryReport {
    /// Indexed by [`RecoveryPhase`].
    pub phases: [PhaseReport; RECOVERY_PHASES],
    pub transitions: [Option<Transition>; RECOVERY_TRANSITIONS],
    /// Three independent maxima, which need not be of one instant, over the helper reservations that the report has
    /// taken in: the live jobs, the held input bytes and the largest output allowance reserved at once. Each step of
    /// a warm load takes in its pool's peaks, and the start of a pool those of the pool it replaces. A reservation
    /// made behind the last of these, as a serving tenure's capture job can be, is absent.
    pub peak_jobs: u32,
    pub peak_input_bytes: u64,
    pub peak_output_bytes: u64,
    /// The units the warm bootstrap's allocator holds restored.
    pub held_units: u64,
    /// The most recovery I/O bytes charged in one report window of the owner's share, at most its part plus its
    /// bucket's capacity, and the windows that refused at least one charge, one the bucket could not hold when it
    /// was offered. A report window opens at the first charge offered at least one interval after the window before
    /// it opened.
    pub io_peak_bytes: u64,
    pub io_saturated_windows: u64,
    /// `warm_reads_peak` records the maximum number of outstanding warm slot reads, or 0 if attach reads no slots.
    pub warm_reads_peak: u32,
    /// The warm bootstrap's loss record.
    pub warm: WarmReport,
}

/// Loss accounting for a warm bootstrap's slot and its suffix.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default)]
#[non_exhaustive]
pub struct WarmReport {
    /// Slot units that failed their identity, crc or content check; the entries with a row on them are lost.
    pub failed_units: u32,
    /// Slot units the device could not read.
    /// `unread_units` also counts a slot unit whose second read differs from its first (`Window::held`).
    pub unread_units: u32,
    pub failed_reads: FailedReads,
    pub first_damage: Option<UnitDamage>,
    /// Suffixes whose first hole is damage, and suffixes whose first hole ends their unflushed tail.
    pub suffix_damage: u32,
    pub suffix_tails: u32,
    pub suffix_ends: SuffixEnds,
    /// `suffix_closed` counts suffixes whose first hole is classified as closed.
    pub suffix_closed: u32,
    pub suffix_behind: u64,
    /// Whole suffix inserts behind their suffix's first hole, and the replay's unread markers: the LSNs whose read
    /// failed, the region end of each suffix recorded longer than its region, and the first LSN a replay that refused
    /// its limits leaves unread.
    /// `suffix_unread` also counts an LSN whose second read differs from its first (`SuffixReport::withhold`).
    pub suffix_dropped: u64,
    pub suffix_unread: u64,
    /// `suffix_wide` counts otherwise live suffix INSERTs whose extent count exceeds `LoadLimits::extents`.
    pub suffix_wide: u64,
    /// `suffix_missed` counts suffix blocks whose decode returned `BlockHole::Unread`.
    pub suffix_missed: u64,
    pub disputed_blocks: u64,
    pub disputed_units: u32,
    pub second_reads: u32,
    pub first_unread_unit: Option<u32>,
    pub first_unread_lsn: Option<u64>,
    /// What left `first_unread_unit` and `first_unread_lsn` unread, as the load carries them
    /// ([`SlotLoad::first_unit_read`](super::super::recovery::checkpoint::SlotLoad::first_unit_read)).
    pub first_unit_read: Option<ReadEnd>,
    pub first_lsn_read: Option<ReadEnd>,
    /// `suffix_overlong` counts the suffixes recorded longer than their region.
    pub suffix_overlong: u64,
    /// The slot's entries a suffix entry superseded, and those withheld for a session the reader does not admit.
    pub slot_superseded: u64,
    pub slot_withheld: u64,
    /// `slot_version` identifies the loaded slot's checkpoint family version.
    pub slot_version: Option<u32>,
    /// Entries the conversion omitted with an absent pair, with a covered `(key, version)`, or at version 0 with a
    /// key the coverage touches. It also counts each member of a shared tail page that reaches the check of its
    /// place and for which the load has no usable tail unit.
    pub omitted: u64,
    pub omitted_places: u64,
    pub tails_short: Option<u64>,
    /// The conversion counts each entry it skips for permanent expiry.
    pub expired: u64,
    /// Entries installed at the commit. An entry whose pair the load's reading or sample alone judges expired counts
    /// here: it installs as a member that reads expired and holds its units.
    pub installed: u64,
    /// The class of the refusal that ended the load. `None` when the load has no refusal or the refusing check has
    /// no class.
    pub cause: Option<LoadCause>,
    /// `reason` can hold a `ClockReason` only when `cause` is `Some(LoadCause::Clock)`.
    pub reason: Option<ClockReason>,
    /// `cold_root` records the cold attach decision and can be `false` even when the warm root gate passes.
    pub cold_root: bool,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Default)]
pub struct FailedReads {
    pub any: bool,
    /// `first_units` names each distinct failed range by its first unit.
    pub first_units: [Option<u32>; SPLIT_WINDOWS],
}

impl FailedReads {
    pub fn count(&self) -> u32 {
        self.first_units.iter().flatten().count() as u32
    }

    pub(super) fn named(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self.count() {
            0 => Ok(()),
            count => write!(f, " failed_reads={count} failed_read_units={self}"),
        }
    }
}

impl fmt::Display for FailedReads {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        let mut named = self.first_units.iter().flatten();
        match named.next() {
            Some(first) => write!(f, "{first}")?,
            None => return f.write_str("-"),
        }
        named.try_for_each(|unit| write!(f, ",{unit}"))
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Default)]
pub enum SuffixEnd {
    #[default]
    None,
    /// The block's record magic read zero.
    Blank,
    Header,
    Chunk,
    Content,
    Unread,
}

impl SuffixEnd {
    const fn word(self) -> &'static str {
        match self {
            Self::None => "-",
            Self::Blank => "blank",
            Self::Header => "header",
            Self::Chunk => "chunk",
            Self::Content => "content",
            Self::Unread => "unread",
        }
    }
}

/// `ends` records up to `MAX_CHAIN` tail-hole classifications in `tails` order.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default)]
pub struct SuffixEnds {
    pub ends: [SuffixEnd; MAX_CHAIN],
}

impl fmt::Display for SuffixEnds {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        let mut ends = self.ends.iter().filter(|end| **end != SuffixEnd::None);
        match ends.next() {
            Some(end) => f.write_str(end.word())?,
            None => return f.write_str(SuffixEnd::None.word()),
        }
        ends.try_for_each(|end| write!(f, ",{}", end.word()))
    }
}

impl RecoveryReport {
    /// `phase` is `phase`'s span and counts.
    pub fn phase(&self, phase: RecoveryPhase) -> PhaseReport {
        self.phases[phase as usize]
    }

    /// `time_in` is the tick time the volume spent in `state` through `now`, summed over its stays; a stay ends at `now` when `now` falls inside it, and a stay entered after `now` adds nothing.
    pub fn time_in(&self, state: State, now: u64) -> u64 {
        let seen = || self.transitions.iter().flatten();
        let leaves = seen().skip(1).map(|transition| transition.at).chain([now]);
        seen()
            .zip(leaves)
            .filter(|(entered, _)| entered.to == state)
            .map(|(entered, left)| left.min(now).saturating_sub(entered.at))
            .sum()
    }
}

/// `Milestone` tracks the first safe hit or the first fill at `Live` until an observation records it.
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq)]
enum Milestone {
    /// `Idle` applies before `Live`, after `Live` ends, or after an observation records the event.
    #[default]
    Idle,
    /// An observation recorded `Live`, and the event is still to come.
    Awaited,
    /// The event happened while the readiness word held `Live`; the next observation records it.
    Due,
}

impl Milestone {
    #[cold]
    #[inline(never)]
    fn arrive(&mut self, word: &Word) {
        *self = if word.holds(State::Live) {
            Self::Due
        } else {
            Self::Idle
        };
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum HeldCause {
    Tail,
    Unit,
    LeftOut,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct FillHold {
    pub cause: HeldCause,
    pub units: u64,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Default)]
struct Record {
    phases: [PhaseReport; RECOVERY_PHASES],
    transitions: [Option<Transition>; RECOVERY_TRANSITIONS],
    peak_jobs: u32,
    peak_input_bytes: u64,
    peak_output_bytes: u64,
    held_units: u64,
    warm_reads_peak: u32,
    suffix_missed: u64,
    suffix_overlong: u64,
    cause: Option<LoadCause>,
    reason: Option<ClockReason>,
    cold_root: bool,
    suffix_ends: SuffixEnds,
    warm: WarmRecord,
}

/// Each field of `Record` and `WarmRecord` carries the meaning [`RecoveryReport`] or [`WarmReport`] documents for
/// the field of the same name.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default)]
struct WarmRecord {
    failed_units: u32,
    unread_units: u32,
    failed_reads: FailedReads,
    first_damage: Option<UnitDamage>,
    suffix_damage: u32,
    suffix_tails: u32,
    suffix_closed: u32,
    suffix_behind: u64,
    suffix_dropped: u64,
    suffix_unread: u64,
    suffix_wide: u64,
    disputed_blocks: u64,
    disputed_units: u32,
    second_reads: u32,
    first_unread_unit: Option<u32>,
    first_unread_lsn: Option<u64>,
    first_unit_read: Option<ReadEnd>,
    first_lsn_read: Option<ReadEnd>,
    slot_superseded: u64,
    slot_withheld: u64,
    slot_version: Option<u32>,
    omitted: u64,
    omitted_places: u64,
    tails_short: Option<u64>,
    expired: u64,
    installed: u64,
}

/// `Recorder` is the volume's report as it grows, with the hooks' state.
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq)]
pub(super) struct Recorder {
    report: Record,
    /// The time of the tick running now.
    now: u64,
    /// Whether a tick ran.
    ticked: bool,
    /// Whether the initialization start was stamped at a tick's time, which gives the recovery times their origin.
    timed: bool,
    /// The readiness the last observation recorded.
    state: Option<State>,
    first_safe_hit: Milestone,
    fill_readiness: Milestone,
    /// Whether a warm bootstrap recorded its load's account.
    warm_loaded: bool,
    /// Whether that load reached its deciding result, its commit or an ending `Unloadable`, `Collided` or
    /// `MetadataFailed`, after which its account stays fixed for the attach.
    warm_decided: bool,
}

impl Recorder {
    pub(super) fn tick_at(&mut self, now: u64) {
        self.now = now;
        self.ticked = true;
    }

    /// The time of the tick running now.
    pub(super) fn now(&self) -> u64 {
        self.now
    }

    /// `count` opens `phase` at the current tick if it is not open, extends its end there, and adds the counts.
    pub(super) fn count(&mut self, phase: RecoveryPhase, (operations, rows): (u64, u64)) {
        let now = self.now;
        let entry = &mut self.report.phases[phase as usize];
        entry.start.get_or_insert(now);
        entry.end = Some(now);
        entry.operations += operations;
        entry.rows += rows;
    }

    pub(super) fn record_peaks(&mut self, (jobs, input, output): (u32, usize, usize)) {
        let report = &mut self.report;
        report.peak_jobs = report.peak_jobs.max(jobs);
        report.peak_input_bytes = report.peak_input_bytes.max(input as u64);
        report.peak_output_bytes = report.peak_output_bytes.max(output as u64);
    }

    pub(super) fn record_held_units(&mut self, units: u64) {
        self.report.held_units = units;
    }

    pub(super) fn record_warm_reads(&mut self, outstanding: u32) {
        self.report.warm_reads_peak = self.report.warm_reads_peak.max(outstanding);
    }

    /// Records `load`'s damage and suffix report as the warm bootstrap's loss record.
    pub(super) fn warm_load(&mut self, load: &super::super::recovery::checkpoint::SlotLoad) {
        self.warm_loaded = true;
        let warm = &mut self.report.warm;
        if let Some(damage) = &load.damage {
            warm.failed_units = damage.failed.len() as u32;
            let unread = || damage.unread.iter().chain(&load.lost).copied();
            warm.unread_units = unread().count() as u32;
            warm.first_unread_unit = load.first_unread_unit();
            warm.first_unit_read = load.first_unit_read;
            let lost = load.lost.iter().min();
            warm.first_damage =
                Some(lost.map_or(damage.first, |&unit| UnitDamage::Unread { unit }));
        }
        warm.suffix_damage = load.suffix.damage.len() as u32;
        let tails = load.suffix.tails.iter();
        let closed = tails.filter(|hole| hole.cause == BlockHole::Closed);
        warm.suffix_closed = closed.count() as u32;
        warm.suffix_tails = load.suffix.tails.len() as u32 - warm.suffix_closed;
        let ended = |hole: &super::super::recovery::delta_replay::Hole| match hole.cause {
            BlockHole::Closed => None,
            BlockHole::Header(HeaderMismatch::Magic { found: 0 }) => Some(SuffixEnd::Blank),
            BlockHole::Header(_) => Some(SuffixEnd::Header),
            BlockHole::Chunk => Some(SuffixEnd::Chunk),
            BlockHole::Content => Some(SuffixEnd::Content),
            BlockHole::Unread => Some(SuffixEnd::Unread),
        };
        let ends = load.suffix.tails.iter().filter_map(ended);
        let mut named = SuffixEnds::default();
        for (place, end) in named.ends.iter_mut().zip(ends) {
            *place = end;
        }
        let behind = load.suffix.behind.iter();
        warm.suffix_behind = behind.fold(0, |sum, (_, count)| sum.saturating_add(*count));
        warm.suffix_dropped = load.suffix.dropped;
        warm.suffix_unread = load.suffix.unread.len() as u64;
        warm.suffix_wide = load.suffix.wide;
        warm.first_unread_lsn = load.suffix.first_missed;
        warm.first_lsn_read = load.first_lsn_read;
        warm.disputed_blocks = load.suffix.disputed.len() as u64;
        warm.disputed_units = load.disputed_units;
        warm.second_reads = load.second_reads;
        warm.slot_superseded = load.slot_superseded;
        warm.slot_withheld = load.slot_withheld;
        warm.slot_version = load.version;
        self.report.suffix_missed = load.suffix.missed;
        self.report.suffix_overlong = load.suffix.overlong;
        self.report.suffix_ends = named;
    }

    pub(super) fn warm_failed_reads(&mut self, failed: bool, alone: &[u32]) {
        let failed_reads = &mut self.report.warm.failed_reads;
        failed_reads.any |= failed;
        for (name, unit) in failed_reads.first_units.iter_mut().zip(alone) {
            *name = Some(*unit);
        }
    }

    pub(super) fn warm_rooted(&mut self, cold: bool) {
        self.report.cold_root = cold;
    }

    pub(super) fn warm_droppable(&self) -> bool {
        let report = &self.report;
        let caused = report.cause.is_some_and(LoadCause::droppable);
        let warm = &report.warm;
        let read = warm.unread_units == 0 && !warm.failed_reads.any;
        caused && read && report.suffix_missed == 0
    }

    pub(super) fn warm_converted(&mut self, omitted: u64, expired: u64) {
        (self.report.warm.omitted, self.report.warm.expired) = (omitted, expired);
    }

    pub(super) fn warm_omits_places(&mut self, members: u32) {
        let count = &mut self.report.warm.omitted_places;
        *count = count.saturating_add(u64::from(members));
    }

    /// A commit decides the warm load even when it installs zero entries.
    pub(super) fn warm_installed(&mut self, installed: u64) {
        self.report.warm.installed = installed;
        self.warm_decided = true;
    }

    pub(super) fn warm_short_of_tails(&mut self, bytes: u64) {
        self.report.warm.tails_short = Some(bytes);
    }

    pub(super) fn warm_unfit(&mut self) {
        self.report.cause = Some(LoadCause::Limit);
    }

    pub(super) fn warm_caused(&mut self, cause: Option<LoadCause>, reason: Option<ClockReason>) {
        if self.warm_loaded {
            self.report.cause = cause;
            self.report.reason = reason.filter(|_| cause == Some(LoadCause::Clock));
        }
    }

    /// Records an ending `Unloadable`, `Collided` or `MetadataFailed` outcome as the deciding result of a load that
    /// recorded its account.
    pub(super) fn warm_refused(&mut self) {
        self.warm_decided |= self.warm_loaded;
    }

    pub(super) fn report(&self) -> RecoveryReport {
        let Record {
            phases,
            transitions,
            peak_jobs,
            peak_input_bytes,
            peak_output_bytes,
            held_units,
            warm_reads_peak,
            suffix_missed,
            suffix_overlong,
            cause,
            reason,
            cold_root,
            suffix_ends,
            warm,
        } = self.report;
        RecoveryReport {
            phases,
            transitions,
            peak_jobs,
            peak_input_bytes,
            peak_output_bytes,
            held_units,
            io_peak_bytes: 0,
            io_saturated_windows: 0,
            warm_reads_peak,
            warm: WarmReport {
                failed_units: warm.failed_units,
                unread_units: warm.unread_units,
                failed_reads: warm.failed_reads,
                first_damage: warm.first_damage,
                suffix_damage: warm.suffix_damage,
                suffix_tails: warm.suffix_tails,
                suffix_ends,
                suffix_closed: warm.suffix_closed,
                suffix_behind: warm.suffix_behind,
                suffix_dropped: warm.suffix_dropped,
                suffix_unread: warm.suffix_unread,
                suffix_wide: warm.suffix_wide,
                suffix_missed,
                disputed_blocks: warm.disputed_blocks,
                disputed_units: warm.disputed_units,
                second_reads: warm.second_reads,
                first_unread_unit: warm.first_unread_unit,
                first_unread_lsn: warm.first_unread_lsn,
                first_unit_read: warm.first_unit_read,
                first_lsn_read: warm.first_lsn_read,
                suffix_overlong,
                slot_superseded: warm.slot_superseded,
                slot_withheld: warm.slot_withheld,
                slot_version: warm.slot_version,
                omitted: warm.omitted,
                omitted_places: warm.omitted_places,
                tails_short: warm.tails_short,
                expired: warm.expired,
                installed: warm.installed,
                cause,
                reason,
                cold_root,
            },
        }
    }

    /// `current` holds when `word` still holds the last state observed.
    #[inline]
    pub(super) fn current(&self, word: &Word) -> bool {
        self.state.is_some_and(|state| word.holds(state))
    }

    /// `settled` holds exactly when an observation would leave the recorder as it is, so the tick skips it.
    #[inline]
    pub(super) fn settled(&self, word: &Word) -> bool {
        self.first_safe_hit != Milestone::Due
            && self.fill_readiness != Milestone::Due
            && self.current(word)
    }

    /// Call `completed_read` after a read ends `Complete`. The first completion while `word` holds `Live` after `observe` recorded `Live` marks the first safe hit.
    #[inline]
    pub(super) fn completed_read(&mut self, word: &Word) {
        if self.first_safe_hit == Milestone::Awaited {
            self.first_safe_hit.arrive(word);
        }
    }

    /// Call `submitted_write` after a payload write is submitted. The first submission while `word` holds `Live` after `observe` recorded `Live` marks the first fill.
    #[inline]
    pub(super) fn submitted_write(&mut self, word: &Word) {
        if self.fill_readiness == Milestone::Awaited {
            self.fill_readiness.arrive(word);
        }
    }

    /// `observe` records due milestones before readiness transitions, preserving event order when a withdrawal occurs between observations.
    pub(super) fn observe(&mut self, state: State, restored: u64) {
        let at = self.now;
        let phases = &mut self.report.phases;
        let start = &mut phases[RecoveryPhase::Initialization as usize].start;
        if start.is_none() {
            self.timed = self.ticked;
        }
        start.get_or_insert(at);
        if !state.initializing() {
            phases[RecoveryPhase::Initialization as usize]
                .end
                .get_or_insert(at);
        }
        if self.first_safe_hit == Milestone::Due {
            self.first_safe_hit = Milestone::Idle;
            self.count(RecoveryPhase::FirstSafeHit, (1, 0));
        }
        if self.fill_readiness == Milestone::Due {
            self.fill_readiness = Milestone::Idle;
            self.count(RecoveryPhase::FillReadiness, (1, 0));
        }
        if self.state == Some(state) {
            return;
        }
        if self.state == Some(State::Replaying) {
            self.count(RecoveryPhase::Replay, (0, 0));
        }
        let transition = Transition {
            from: self.state.unwrap_or(state),
            to: state,
            at,
        };
        let slot = self
            .report
            .transitions
            .iter_mut()
            .find(|slot| slot.is_none());
        debug_assert!(
            slot.is_some(),
            "the readiness table enters each state at most once"
        );
        if let Some(slot) = slot {
            *slot = Some(transition);
        }
        let milestone = if state == State::Live {
            if restored > 0 {
                self.count(RecoveryPhase::RetainedReadiness, (1, restored));
            }
            Milestone::Awaited
        } else {
            Milestone::Idle
        };
        (self.first_safe_hit, self.fill_readiness) = (milestone, milestone);
        self.state = Some(state);
    }
}

impl<'s, 'a, P: Platform, D: Disk> Volume<'s, 'a, P, D> {
    /// A warm load ending in `Unloadable` reports its refusal code with any recorded cause. Other outcomes report
    /// their own codes.
    pub fn open_reason(&self) -> super::OpenReason {
        match self.metadata_outcome() {
            super::super::MetadataOutcome::Unloadable(refusal) => {
                let report = self.recovery.report().warm;
                let unread = super::open::Unread::of(&report);
                if refusal == super::super::LoadRefusal::Memory
                    && let Some(lacks_bytes) = report.tails_short
                {
                    return super::OpenReason::SharedPages { lacks_bytes };
                }
                super::OpenReason::refused(refusal, report.cause, report.reason, unread)
            }
            outcome => {
                let failed_reads = self.recovery.report().warm.failed_reads;
                match outcome == super::super::MetadataOutcome::Bootstrapping
                    && failed_reads.count() > 0
                {
                    true => super::OpenReason::Stopped(outcome, failed_reads),
                    false => super::OpenReason::Metadata(outcome),
                }
            }
        }
    }

    /// `recovery_report` is this attach's recovery report so far.
    pub fn recovery_report(&self) -> RecoveryReport {
        RecoveryReport {
            io_peak_bytes: self.recovery_io.peak(),
            io_saturated_windows: self.recovery_io.saturated(),
            ..self.recovery.report()
        }
    }

    /// Whether the recovery I/O share's report window open at `now`, a tick of the poll clock, refused a charge. The
    /// reading lasts until that window is one interval old, whether or not the share's bucket drained since.
    pub(crate) fn recovery_io_full(&self, now: u64) -> bool {
        self.recovery_io.full(now)
    }

    /// The most bytes one window of the recovery I/O share can charge, its part plus its bucket capacity.
    pub(crate) fn recovery_io_limit(&self) -> u64 {
        self.recovery_io.limit()
    }

    /// The most recovery I/O bytes one window charged so far and the windows that refused a charge, the values
    /// [`Self::recovery_report`] writes into `io_peak_bytes` and `io_saturated_windows`. The peak is the share's own
    /// window count: a refunded recovery read or checkpoint-unit charge leaves it, and a suffix block's charge stays
    /// in it for each time the log handed the block out.
    pub(crate) fn recovery_io_peak(&self) -> (u64, u64) {
        (self.recovery_io.peak(), self.recovery_io.saturated())
    }

    pub(crate) fn recovery_record(&self) -> RecoveryReport {
        self.recovery.report()
    }

    /// Whether the attach's recovery times have an origin: its initialization start was stamped at a tick's time.
    /// Before the first tick the recorder's clock reads 0 by default, so a close before any tick stamps the start at
    /// a time no tick gave, and the attach's times stay without an origin after later polls.
    pub(crate) fn recovery_timed(&self) -> bool {
        self.recovery.timed
    }

    /// Whether the attach's warm load reached its deciding result with its account recorded: the commit, or an ending
    /// `Unloadable`, `Collided` or `MetadataFailed` after the stage recorded the decoded load's account. A load refused
    /// before the stage (the slot reader's `Limits` or `Memory` refusal) records no account, and a load awaiting its
    /// commit, or stopped there by a withdrawal, reads false.
    pub(crate) fn warm_decided(&self) -> bool {
        self.recovery.warm_decided
    }

    /// Offers the share a charge its bucket never holds at `now`, so the window open at `now` refuses, for the tests
    /// that read a saturated share through the owner's report entry.
    #[cfg(test)]
    pub(crate) fn refuse_recovery_io(&mut self, now: u64) {
        let fits = self
            .recovery_io
            .admit(now, u64::MAX, super::super::recovery::IoClass::Bulk);
        assert!(!fits, "no bucket holds u64::MAX bytes");
    }

    /// The volume's recovery I/O share and the current tick, for the tests that drive the suffix log's writes, which
    /// charge it before they issue.
    #[cfg(test)]
    pub(crate) fn recovery_io(&mut self) -> (&mut super::super::recovery::IoShare, u64) {
        (&mut self.recovery_io, self.recovery.now())
    }

    /// `observe_recovery` records due milestones even when readiness is unchanged, and a readiness transition since the previous observation.
    #[inline]
    pub(super) fn observe_recovery(&mut self) {
        let word = &self.storage.readiness;
        if !self.recovery.settled(word) {
            self.observe_change();
        }
    }

    /// `observe_transition` runs at each tick's start and checks for a readiness transition only, so a transition between ticks is recorded before the tick's reads complete.
    #[inline]
    pub(super) fn observe_transition(&mut self) {
        let word = &self.storage.readiness;
        if !self.recovery.current(word) {
            self.observe_change();
        }
    }

    #[cold]
    #[inline(never)]
    fn observe_change(&mut self) {
        self.recovery
            .observe(self.readiness(), self.restored_rows());
    }
}
