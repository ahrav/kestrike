//! The expiry sweep: one budgeted step that advances a persistent
//! cursor over runs of slots and removes the first unretained resident whose
//! deadline seconds the call's sample has reached, by exact identity, through
//! the eviction step's frame.
//!
//! Sample rule. The monotonic clock is sampled once per call, before the
//! pool gate is taken and before any slot is examined; never per slot and
//! never inside a gate hold. A resident is expired when the sample's whole
//! seconds are at or past its record's deadline seconds, the rule lookup and
//! publication apply ([`expired`]), so the sweep never removes an object a
//! lookup could still serve. Rounding the deadline down lets removal precede
//! a deadline within `u32::MAX` seconds by less than one second on this
//! thread's timeline. A `None` sample
//! skips the stage: nothing is examined, the cursor stays and the report
//! says `clock_unavailable`. The sweep decides no validity: lookup refuses
//! an expired resident as `Expired` whether or not the sweep has reached it.
//! The deadline is the caller's absolute tick value, kept in whole seconds.
//! That the sweep removes only objects a lookup on another CPU also refuses
//! as `Expired` assumes the monotonic clock is one domain across CPUs within
//! one boot and time namespace; this is assumed, not proven.
//!
//! Visit. The cursor walks slot indices, not a list. A slot that is not
//! resident costs its visit and nothing more. A resident takes the eviction
//! visit's first three steps on one load of its lifetime word: a parked
//! retirement of its current incarnation is detached (the observer rule),
//! and an unpublished resident or a lease retains it and is counted, so an
//! expired object a reader holds stays indexed, its bytes readable through
//! the held lease, until the lease is released and the sweep revisits it.
//! Otherwise the resident is a candidate when the sample has reached its
//! deadline. The walk reads the state and the deadline from the slot's one
//! record, where `bind` stored the deadline in the hold that set `Resident`,
//! and copies a candidate's fingerprint from the same record.
//!
//! Removal. The candidate is removed by exact identity after the gate is
//! released, routed from its stored fingerprint, without the eviction
//! commit's association check: an expired
//! incumbent can never be served, so a current replacement attempt stays
//! intact and its later publication is a vacant insert. The removal records
//! the retirement, and its pending mark counts the extent in flight as
//! eviction's does. The cursor rests past the candidate, wraps at the end of
//! the table, and persists across calls, so a stopped sweep resumes where it
//! stopped and a funded loop revisits every slot.
//!
//! Bound. The volume keeps the least deadline, in whole seconds, among its
//! residents as a lower
//! bound: `bind` and the restored installs fold the deadline they make resident into the bound and
//! into the running least of the current pass, and the visit that wraps
//! the cursor publishes that running least as the bound and starts the next
//! pass at `u32::MAX`. Every resident at a wrap was visited in the pass that
//! ended, bound during it, or held by a zone the pass passed whole, whose
//! bound the pass folded in its place (Zones), so the published value is at
//! or below every resident's deadline; a removal never raises it before the
//! next wrap. The holder that changes the bound also publishes it in the
//! pool's atomic copy, which the step reads before its sample and its gate
//! attempt: a sample whose whole seconds lie below the bound visits nothing
//! and takes no gate, since no resident can be expired; the cursor and the
//! pending mark stay, and the call reports zero visits and the stage done. A
//! bind that lowers the bound after the copy was read delays that resident's
//! removal to the next call, which is the sweep's one error. Removal still
//! follows the whole-second rule.
//!
//! Zones. The slots stand in zones of [`ZONE`], and the pool keeps one bound
//! for each zone beside the volume's ([`DeadlineZones`]): no resident of the
//! zone has a deadline, in whole seconds, below the zone's bound. An attach
//! allocates the bounds, each zero, so the sweep walks every zone once
//! before it passes one; a storage that never attached holds none, and the
//! sweep reads each zone's bound as zero and walks every slot. `bind`
//! lowers the bound of the zone it makes a resident in, and the hold ahead
//! of a warm attempt's first install lowers every bound to zero, which
//! stands for whatever the attempt installs.
//! The cursor reads a zone's bound where it enters the zone at its first
//! slot: a sample below the bound passes the zone whole for one visit, with
//! the bound folded into the pass's running least, since no resident of the
//! zone can be expired; any other entry starts a walk of the zone. A walk
//! that began at the zone's first slot, went on each time from the slot it
//! had stopped at, and reaches the zone's last slot stores the least
//! deadline it visited, or that a bind made resident in the zone while it
//! ran, as the zone's bound, so a zone the cursor walked and found nothing
//! due in is passed until its bound is reached. A removal raises no bound
//! before the zone's next walk, as it raises the volume's at no time before
//! the next wrap. A bound is never above a resident's deadline; one that
//! lies below every resident's costs the zone's next walk and nothing else,
//! and lookup refuses an expired resident whether or not the sweep has
//! reached it.
//! So a pass over a table that holds nothing due costs one visit a zone, and
//! the visits to an expired resident do not grow with the slots between it
//! and the cursor.

use std::sync::OnceLock;
use std::sync::atomic::{AtomicU32, AtomicUsize, Ordering};

use super::budget::{WorkBudget, WorkKind};
use super::evict::{
    Commit, EvictError, Kept, Retained, SELECT_MIN, Victim, funded_visits, pay_visits,
    prefetch_retirement_lines, retention,
};
use super::maintain::PREDICATE_READ;
use super::os::Platform;
use super::owner::{Pool, Storage};
use super::policy::{POLICY_NONE, PolicySlot};
use super::prefetch::hint;
use super::probe::{self, Event};
use super::slot::{Record, expired};
use super::tables::{SlotState, Tables};
use super::word::{self, ABANDONED, RESERVED, STATE, WRITE_MARKS};

/// One expiry step's exact counts, for this call only.
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq)]
pub(crate) struct ExpiryReport {
    /// Visits the run made: one for each slot the cursor examined and one
    /// for each zone it passed whole.
    pub visited: usize,
    /// Slots the cursor moved over, those of the zones it passed whole
    /// among them.
    pub covered: usize,
    /// Residents retained because a lease holds them.
    pub held: usize,
    /// Residents retained because they are not published.
    pub unpublished: usize,
    /// Residents detached on sighting their current retirement.
    pub detached_seen: usize,
    /// The expired candidate's removal, `None` when the run found none.
    pub commit: Option<Commit>,
    /// Pending marks found stale when applied.
    pub stale_marks: usize,
    /// The mark is still pending at call end, on every `Ok` return, a
    /// missing clock included.
    pub mark_pending: bool,
    /// The cursor passed the end of the slot table and restarted.
    pub wrapped: bool,
    /// The run stopped because its allowance ended.
    pub budget_exhausted: bool,
    /// The clock gave no sample; the stage was skipped.
    pub clock_unavailable: bool,
    pub at_bound: bool,
}

impl<P: Platform> Storage<P> {
    /// One expiry step over the volume's slots from its expiry cursor. See
    /// the module documentation.
    ///
    /// Precondition: at most one eviction or expiry step runs at a time,
    /// ordered by happens-before, because both write the volume's two-word
    /// pending mark.
    ///
    /// # Errors
    ///
    /// `TornDown`; `BudgetExhausted` below the eviction step's minimum,
    /// before the sample, with nothing debited; `Gate` when the pool gate was
    /// busy or poisoned, with the attempt alone debited and the cursor
    /// unmoved.
    pub(crate) fn expire_step(&self, budget: &mut WorkBudget) -> Result<ExpiryReport, EvictError> {
        let live = self.live_pool().ok_or(EvictError::TornDown)?;
        let reserve = self.commit_bundle();
        let marks = live.watermarks();
        let room_read = if marks.is_some() { PREDICATE_READ } else { 0 };
        budget.preflight(SELECT_MIN + room_read + reserve)?;
        let mut report = ExpiryReport::default();
        // The published bound, in whole seconds, read without the gate: a
        // sample whose seconds lie below it can reach no resident's deadline,
        // so the call leaves the cursor, the mark and the gate untouched. A
        // bound of `u32::MAX` is both the value for no resident and a
        // clamped deadline's seconds, so the sample decides there too, and a
        // sweep at that second removes the clamped objects lookup refuses. A
        // bound lowered by a bind this read did not see delays that
        // resident's removal to the next call, the sweep's one error.
        let bound = live.deadline_bound.load(Ordering::Relaxed);
        // Every early return reports the mark as it stands; a funded run
        // reports the mark at its end instead.
        report.mark_pending = live.pending_mark().is_pending();
        let Some(sample) = self.platform.now_ticks() else {
            report.clock_unavailable = true;
            return Ok(report);
        };
        let owed = live.sweep_owed.load(Ordering::Relaxed);
        if !expired(sample, bound) {
            if owed != 0 {
                live.pay_sweep(owed, owed);
            }
            return Ok(report);
        }
        // An expired incumbent can never be served: no replacement check.
        let refuse_replacing = false;
        let mut next = None;
        let framed = self.framed_step(live, refuse_replacing, budget, |tables, budget| {
            let mut most = usize::MAX;
            if let Some(marks) = marks {
                budget
                    .debit(WorkKind::Comparison)
                    .expect("the preflight covered the room read");
                if !self.read_domain(tables, marks).short() {
                    if owed == 0 {
                        return None;
                    }
                    most = owed;
                }
            }
            if !tables.apart_fits(live.image.largest_units, live.image.apart_limit) {
                report.at_bound = true;
                return None;
            }
            let visits = funded_visits(budget, reserve).min(most);
            let chosen = sweep(tables, live, sample, visits, &mut report, &mut next);
            pay_visits(budget, report.visited);
            if owed != 0 {
                live.pay_sweep(owed, report.covered);
            }
            chosen
        })?;
        // The next step's removal starts its walk at this bucket when the
        // slot at the cursor is its candidate, as it is in a wave of expiry.
        if let Some(fingerprint) = next {
            self.prefetch_bucket(fingerprint, true);
        }
        report.commit = framed.commit;
        // A committed removal returned an index entry and ends the owed
        // pass. The fill's next `IndexFull` refusal asks for a new one.
        if owed != 0 && matches!(framed.commit, Some(Commit::Evicted { .. })) {
            live.pay_sweep(owed, owed);
        }
        report.stale_marks = framed.stale_marks;
        report.mark_pending = framed.mark_pending;
        Ok(report)
    }

    pub fn expired_in_place(&self) -> Option<usize> {
        let live = self.live_pool()?;
        let sample = self.platform.now_ticks()?;
        let access = live.lock()?.poison_on_unwind();
        let standing = |record: &&Record| {
            is_resident(record.ident.load(Ordering::Relaxed))
                && expired(sample, record.expires_at_s())
        };
        let count = live.records().iter().filter(standing).count();
        access.release();
        Some(count)
    }
}

/// The run from the expiry cursor: at most `visits` visits, the number the
/// allowance funds, and one pass over the table, stopping at the first
/// expired candidate, whose fingerprint is copied and whose
/// identity is built from its slot and current incarnation; the caller debits the
/// visits made as one total when the run ends, as a bounded run may. The
/// cursor is written back past the last slot visited. A sample below the
/// volume's deadline bound visits nothing; otherwise every resident passed or
/// stopped at folds its deadline into the pass's running least, which the
/// wrap publishes as the bound.
///
/// A zone the cursor enters at its first slot under a sample below the
/// zone's bound costs one visit and is passed whole, its bound folded into
/// the pass's running least. Every other zone is walked slot by slot, and a
/// walk that covers a zone from its first slot to its last stores the least
/// deadline it met as the zone's bound (the module's Zones rule).
///
/// Passes non-resident slots and only unflagged, anchored-only, unexpired
/// residents. `retention` decides every stopped
/// resident, as for eviction, so the scan filters never choose a removal.
///
/// A run that chose a candidate also tests the slot the cursor rests on:
/// when it holds an expired resident the scan would stop at, its
/// fingerprint goes to `next`, so the caller can hint the bucket the next
/// step's removal walks first. The test decides nothing: the next step
/// visits that slot again under its own hold.
///
/// Inlined into its one caller; no out-of-line call holds the report.
#[inline(always)]
pub(super) fn sweep(
    tables: &mut Tables<'_>,
    live: &Pool,
    sample: u64,
    visits: usize,
    report: &mut ExpiryReport,
    next: &mut Option<u64>,
) -> Option<Victim> {
    if !expired(sample, tables.state.earliest_deadline) {
        return None;
    }
    let records = live.records();
    let count = records.len();
    let zones = &live.deadline_zones;
    let mut cursor = tables.state.cursor_expiry;
    // `left` is the visits the allowance still funds, and `ahead` the slots
    // of the run's one pass that the cursor has not covered.
    let (mut left, mut ahead) = (visits, count);
    let resident = tables.state.ledger.resident;
    let predictable = resident >= count - count / DENSE_SLACK || resident <= count / SPARSE_SLACK;
    let mut candidate = None;
    let mut pass_earliest = tables.state.pass_earliest;
    let mut wrapped = false;
    while left > 0 && ahead > 0 {
        let zone = cursor / ZONE;
        let end = count.min((zone + 1) * ZONE);
        let entering = cursor.is_multiple_of(ZONE);
        // The zone's bound is read at its first slot alone, so a walk under
        // way loads no word of the bounds.
        let passed_whole =
            (entering.then(|| zones.bound(zone))).filter(|&bound| !expired(sample, bound));
        let stopped = if let Some(bound) = passed_whole {
            // No resident of the zone can be expired: its bound stands for
            // them in the pass's least, and the one visit read it.
            pass_earliest = pass_earliest.min(bound);
            left -= 1;
            ahead = ahead.saturating_sub(end - cursor);
            cursor = end;
            None
        } else {
            if entering {
                zones.enter(cursor);
            }
            let from = cursor;
            let stretch = &records[cursor..end.min(cursor + left.min(ahead))];
            let len = stretch.len();
            // The stretch's first slot is tested here: a wave of expiry stops
            // every call there, and needs no out-of-line scan.
            let first = stop_bit(&stretch[0], sample) != 0;
            let stop = if first {
                Some(0)
            } else {
                first_stop(&stretch[1..len], predictable, sample).map(|at| at + 1)
            };
            let passed = stop.map_or(len, |at| at + 1);
            // The records just scanned are in cache; the fold over them is what
            // the bounds cost the walk.
            let mut least = u32::MAX;
            for record in &stretch[..passed] {
                if is_resident(record.ident.load(Ordering::Relaxed)) {
                    least = least.min(record.expires_at_s());
                }
            }
            pass_earliest = pass_earliest.min(least);
            left -= passed;
            ahead -= passed;
            cursor += passed;
            zones.walked(from..cursor, end, least);
            stop.map(|_| cursor - 1)
        };
        if cursor == count {
            tables.state.earliest_deadline = std::mem::replace(&mut pass_earliest, u32::MAX);
            live.publish_deadline_bound(tables.state.earliest_deadline);
            cursor = 0;
            wrapped = true;
        }
        let Some(slot) = stopped else {
            continue;
        };
        // Relaxed, as eviction's visit: the decision changes only gate-owned
        // state. The scan stops only at a resident or at a malformed word,
        // and only this gate's holder moves the state, so the word read here
        // is resident or panics.
        let current = records[slot].ident.load(Ordering::Relaxed);
        if word::state(current) != SlotState::Resident {
            unreachable!("the expiry scan stopped at a slot that is not resident");
        }
        match retention(current) {
            Some(Kept::Detach) => report.detached_seen += usize::from(detach(tables, slot)),
            Some(Kept::Retain(Retained::Held)) => report.held += 1,
            Some(Kept::Retain(Retained::Unpublished)) => report.unpublished += 1,
            None if !expired(sample, records[slot].expires_at_s()) => {}
            None => {
                candidate = Some(Victim::read(live, slot, word::incarnation(current)));
                prefetch_after_choice(tables, live, slot);
                break;
            }
        }
    }
    if candidate.is_some()
        && let Some(after) = records.get(cursor)
        && stop_bit(after, sample) != 0
        && expired(sample, after.expires_at_s())
    {
        *next = Some(after.fingerprint());
    }
    tables.state.cursor_expiry = cursor;
    tables.state.pass_earliest = pass_earliest;
    report.visited = visits - left;
    report.covered = count - ahead;
    report.wrapped = wrapped;
    // The run ended short of one pass exactly when it chose no candidate
    // and left slots of the pass uncovered.
    report.budget_exhausted = candidate.is_none() && ahead > 0;
    candidate
}

/// Slots one deadline zone holds.
pub(super) const ZONE: usize = 64;

/// The expiry sweep's zone bounds: one word for each run of [`ZONE`] slots,
/// at or below the deadline, in whole seconds, of every resident the run
/// holds. [`allocate`](Self::allocate) makes the words, each zero, which
/// holds over any table; until then every zone's bound reads zero and no
/// call here stores one, so the sweep walks every slot.
///
/// Every word is the pool gate holder's: `bind` lowers the bound of the
/// zone it makes a resident in ([`note`](Self::note)), the hold ahead of a
/// warm attempt's first install lowers every bound to zero
/// ([`clear`](Self::clear)), and the sweep stores a walked zone's bound.
/// The words are atomics because the pool, which threads share, holds
/// them; the gate orders every access, so each is `Relaxed`.
///
/// `resume` holds the slot at which the walk that began at a zone's first
/// slot goes on, or `usize::MAX` for none, and `running` the least deadline
/// that walk visited or that a bind made resident in its zone while it ran.
/// Only a stretch that starts at `resume` folds into `running`, and only
/// such a stretch that reaches the zone's last slot stores a bound, so a
/// cursor that stands anywhere else, inside a zone it did not enter at the
/// first slot or away from where the walk stopped, leaves the zone's bound
/// as it is.
#[derive(Debug)]
pub(super) struct DeadlineZones {
    bounds: OnceLock<Box<[AtomicU32]>>,
    zones: usize,
    resume: AtomicUsize,
    running: AtomicU32,
}

impl DeadlineZones {
    /// The zones of a volume of `slots` slots, their bounds not allocated.
    pub(super) const fn new(slots: usize) -> Self {
        Self {
            bounds: OnceLock::new(),
            zones: slots.div_ceil(ZONE),
            resume: AtomicUsize::new(usize::MAX),
            running: AtomicU32::new(u32::MAX),
        }
    }

    /// The bytes of the handle the pool holds. The engine's charge of the
    /// volume handle leaves them out, as it leaves out the place lists'.
    pub(super) const HANDLE: usize = size_of::<Self>();

    /// Allocates the bounds, each zero, unless they stand, and returns
    /// whether they stand; a refused allocation leaves the zones without
    /// bounds.
    pub(super) fn allocate(&self) -> bool {
        if self.bounds.get().is_none() {
            let Some(bounds) = super::place::zeroed(self.zones) else {
                return false;
            };
            self.bounds.get_or_init(|| bounds);
        }
        true
    }

    /// Lowers every allocated bound to zero and ends the walk in progress,
    /// so no bound stands above a deadline that a later install makes
    /// resident without a call of [`note`](Self::note). The caller holds the
    /// pool gate.
    pub(super) fn clear(&self) {
        for bound in self.bounds.get().into_iter().flatten() {
            bound.store(0, Ordering::Relaxed);
        }
        self.resume.store(usize::MAX, Ordering::Relaxed);
    }

    /// Folds the deadline, in whole seconds, that `bind` is making resident
    /// in `slot` into its zone's bound, and into the running least of a walk
    /// of that zone. The caller holds the pool gate.
    #[inline(always)]
    pub(super) fn note(&self, slot: usize, deadline: u32) {
        let Some(bounds) = self.bounds.get() else {
            return;
        };
        let zone = slot / ZONE;
        lower(&bounds[zone], deadline);
        let resume = self.resume.load(Ordering::Relaxed);
        if resume != usize::MAX && resume / ZONE == zone {
            lower(&self.running, deadline);
        }
    }

    /// `zone`'s bound, or zero while no bounds are allocated.
    #[inline(always)]
    pub(super) fn bound(&self, zone: usize) -> u32 {
        (self.bounds.get()).map_or(0, |bounds| bounds[zone].load(Ordering::Relaxed))
    }

    /// The running least of the walk in progress.
    #[cfg(test)]
    pub(super) fn running(&self) -> u32 {
        self.running.load(Ordering::Relaxed)
    }

    /// Test seam: replaces the running least of the walk in progress, which
    /// undoes a fold into it.
    #[cfg(test)]
    pub(super) fn set_running(&self, least: u32) {
        self.running.store(least, Ordering::Relaxed);
    }

    /// Begins the walk of a zone at `first`, its first slot.
    #[inline(always)]
    fn enter(&self, first: usize) {
        self.resume.store(first, Ordering::Relaxed);
        self.running.store(u32::MAX, Ordering::Relaxed);
    }

    /// Takes one stretch of a walk: the cursor passed the slots `stretch` of
    /// the zone that ends at `end`, and `least` is the least deadline of the
    /// residents among them. A stretch that starts where the walk stopped
    /// folds `least` into the running least and, at the zone's last slot,
    /// stores that as the zone's bound and ends the walk; any other stretch
    /// changes nothing.
    #[inline(always)]
    fn walked(&self, stretch: std::ops::Range<usize>, end: usize, least: u32) {
        if self.resume.load(Ordering::Relaxed) != stretch.start {
            return;
        }
        lower(&self.running, least);
        if stretch.end == end {
            if let Some(bounds) = self.bounds.get() {
                let least = self.running.load(Ordering::Relaxed);
                bounds[stretch.start / ZONE].store(least, Ordering::Relaxed);
            }
            self.resume.store(usize::MAX, Ordering::Relaxed);
        } else {
            self.resume.store(stretch.end, Ordering::Relaxed);
        }
    }
}

/// Lowers `word` to `deadline` when `deadline` lies below it. The caller is
/// the word's one writer.
#[inline(always)]
fn lower(word: &AtomicU32, deadline: u32) {
    if deadline < word.load(Ordering::Relaxed) {
        word.store(deadline, Ordering::Relaxed);
    }
}

/// Asks the cache for the lines the removal of `slot` touches after the
/// pool gate is released: the candidate's record, which takes the
/// retirement's stamp, its bitmap word, its policy `next` link, and the
/// lines of its two list neighbours that the retirement's unlink writes:
/// the head-side neighbour's `next` link and the tail-side neighbour's
/// record, which holds its `prev`. The neighbours' indices are read from
/// the candidate's links under the gate; every other line is only
/// addressed. The next slots' records are read in slot order, which the
/// hardware prefetches, and the step hints the next removal's bucket from
/// the fingerprint the sweep names.
///
/// The hints are issued before the selection hold ends, so they sit between
/// the pool gate's exchange and the shard gate's exchange. On a core whose
/// locked instructions wait for older software prefetches, such as AMD Zen
/// 4, the shard gate's exchange waits for them, and each of
/// these lines would otherwise miss behind a later locked instruction, in
/// the retirement's hold, one wait apiece; requested here, the one wait
/// covers them together with the bucket the commit's walk reads first.
#[inline(always)]
fn prefetch_after_choice(tables: &Tables<'_>, live: &Pool, slot: usize) {
    prefetch_retirement_lines(tables, live, slot);
    let (prev, next) = (live.records()[slot].prev(), tables.policy_next[slot]);
    hint(std::ptr::from_ref(&tables.policy_next[slot]).cast());
    if prev != POLICY_NONE {
        hint(std::ptr::from_ref(&tables.policy_next[prev as usize]).cast());
    }
    if next != POLICY_NONE {
        hint(std::ptr::from_ref(&live.records()[next as usize]).cast());
    }
}

/// Whether `current`'s state is `Resident`.
#[inline(always)]
fn is_resident(current: u64) -> bool {
    current & STATE == SlotState::Resident.bits()
}

/// 1 when the scan stops at `record`, else 0: a resident whose word is
/// flagged, malformed or not anchored only, or whose deadline `sample` has
/// reached; or a word whose state encoding is past `Quarantined`, which the
/// stop then fails closed on. Every term is evaluated, so the decision has
/// no branch.
#[inline(always)]
fn stop_bit(record: &Record, sample: u64) -> u32 {
    let current = record.ident.load(Ordering::Relaxed);
    let other = (current & (ABANDONED | RESERVED | WRITE_MARKS) != 0)
        | (word::refs(current) != 1)
        | expired(sample, record.expires_at_s());
    let malformed = current & STATE > SlotState::Quarantined.bits();
    u32::from((is_resident(current) & other) | malformed)
}

/// Slots one scan block decides together.
const BLOCK: usize = 8;

/// The walk tests slots one at a time while at most `1 / DENSE_SLACK` of
/// them are not resident.
const DENSE_SLACK: usize = 32;

/// The walk also tests slots one at a time while at most `1 / SPARSE_SLACK`
/// of them are resident.
const SPARSE_SLACK: usize = 16;

#[inline(never)]
fn first_stop(records: &[Record], predictable: bool, sample: u64) -> Option<usize> {
    if predictable {
        records
            .iter()
            .position(|record| stop_bit(record, sample) != 0)
    } else {
        blocks_stop(records, sample)
    }
}

/// The first of the stretch's slots the scan cannot pass: a resident that is flagged, not anchored only or expired. Each
/// block of [`BLOCK`] slots is decided into one mask with every term
/// evaluated, so the scan branches once per block however states
/// interleave. A malformed word stops the scan too, so the step's decode of
/// that slot panics.
#[inline(always)]
fn blocks_stop(records: &[Record], sample: u64) -> Option<usize> {
    let stops = |record: &Record| stop_bit(record, sample);
    let (blocks, tail) = records.as_chunks::<BLOCK>();
    for (at, block) in blocks.iter().enumerate() {
        let mut mask = 0u32;
        for (j, record) in block.iter().enumerate() {
            mask |= stops(record) << j;
        }
        if mask != 0 {
            return Some(at * BLOCK + mask.trailing_zeros() as usize);
        }
    }
    let mask = tail
        .iter()
        .enumerate()
        .fold(0u32, |mask, (j, record)| mask | stops(record) << j);
    (mask != 0).then(|| blocks.len() * BLOCK + mask.trailing_zeros() as usize)
}

/// Detaches the parked retirement `retention` sighted on `slot`, and
/// returns whether this sighting detached it: the walk meets it again on
/// every pass, and only the first sighting detaches.
#[cold]
#[inline(never)]
fn detach(tables: &mut Tables<'_>, slot: usize) -> bool {
    let detached = tables.queue().detach(slot);
    if detached {
        probe::event(Event::Detached { slot });
    }
    detached
}
