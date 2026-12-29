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
//! pass at `u32::MAX`. Every resident at a wrap was either visited in the
//! pass that ended or bound during it, so the published value is at or
//! below every resident's deadline; a removal never raises it before the
//! next wrap. The holder that changes the bound also publishes it in the
//! pool's atomic copy, which the step reads before its sample and its gate
//! attempt: a sample whose whole seconds lie below the bound visits nothing
//! and takes no gate, since no resident can be expired; the cursor and the
//! pending mark stay, and the call reports zero visits and the stage done. A
//! bind that lowers the bound after the copy was read delays that resident's
//! removal to the next call, which is the sweep's one error. Removal still
//! follows the whole-second rule.
//!
//! Ranges. Beside that one bound the pool keeps a bound for each range of
//! slots and for each run of ranges, level over level (the `deadline_bounds`
//! module). With its cursor on a range's first slot the walk reads the bound
//! of the highest level that starts there, and passes all of that bound's
//! slots where the sample has not reached it; where it has, the walk reads
//! the bound below, and at the lowest level the range's records. A walk pays
//! one visit for each sixteen bounds it reads on the way, rounded up, and
//! none for the bounds over a range whose records it then reads. So a pass
//! over residents that are not due costs the visits of its bounds, and the
//! records the walk reads are those of the ranges that hold a deadline the
//! sample has reached, or held one at the bound's last fold. The bounds
//! pass no resident that is due: each is at or below the deadline of every
//! resident it covers when the walk reads it. The candidate the walk stops
//! at stays out of the bounds over it, so its removal leaves them at the
//! residents that stay, and a commit that leaves it in place notes its
//! deadline again. The bounds stand once a caller has asked for them
//! (`Storage::bound_deadlines`) and read zero until a walk has read their
//! slots, so the first pass reads every record, and a storage with no bounds
//! walks every record in each pass.

use std::sync::atomic::Ordering;

use super::budget::{WorkBudget, WorkKind};
use super::deadline_bounds::{BOUNDS_PER_VISIT, Bounds, RANGE, span};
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
    /// Visits the run paid: one for each record it read, and one for each sixteen bounds it read
    /// where it passed slots by their bound.
    pub visited: usize,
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
    pub pressed: bool,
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
        let mut stopped = None;
        let framed = self.framed_step(live, refuse_replacing, budget, |tables, budget| {
            let mut most = usize::MAX;
            if let Some(marks) = marks {
                budget
                    .debit(WorkKind::Comparison)
                    .expect("the preflight covered the room read");
                let read = self.read_domain(tables, marks);
                report.pressed = read.pressed();
                if !read.short() {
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
            let visits = funded_visits(budget, reserve);
            let (chosen, covered) =
                sweep(tables, live, sample, (visits, most), &mut report, &mut next);
            pay_visits(budget, report.visited);
            if owed != 0 {
                live.pay_sweep(owed, covered);
            }
            stopped = chosen.as_ref().map(|victim| victim.id.slot_index());
            chosen
        })?;
        // The sweep left its candidate's deadline out of the bounds over it. A commit that left
        // the resident in place notes the deadline its record holds, so a later pass reads the
        // range again; a slot that has gone or was bound anew takes a bound that lies too low at
        // the worst.
        if let (Some(slot), Some(bounds)) = (stopped, live.range_bounds.get())
            && !matches!(framed.commit, Some(Commit::Evicted { .. }))
        {
            bounds.note(slot, live.records()[slot].expires_at_s());
        }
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

    /// Allocates the expiry sweep's deadline bounds on the heap, four bytes for each eight slots
    /// and a sixty-fourth of that for each level above, and returns whether they stand. A
    /// storage holds none until its caller asks here: no start, attach or maintenance call
    /// allocates, so the caller that funds the bytes asks ahead of its first maintenance call.
    /// The bounds read zero at first, which holds whatever residents stand, so the call is sound
    /// at any time and the sweep's first pass behind it reads every record. Without bounds the
    /// sweep reads every record in each pass. `false` for a storage that is not live or whose
    /// allocation was refused; a later call tries again.
    pub fn bound_deadlines(&self) -> bool {
        self.live_pool()
            .is_some_and(|live| live.range_bounds.allocated().is_some())
    }
}

/// The run from the expiry cursor: at most `visits` visits, the number the
/// allowance funds, `most` slots and one pass over the table, stopping at the
/// first expired candidate, whose fingerprint is copied and whose
/// identity is built from its slot and current incarnation; the caller debits the
/// visits made as one total when the run ends, as a bounded run may. The
/// cursor is written back past the last slot passed. A sample below the
/// volume's deadline bound visits nothing; otherwise every resident passed or
/// stopped at folds its deadline into the pass's running least, as does every
/// bound that the walk passes unread, and the wrap publishes that least as
/// the bound. Returns the candidate and the slots the run passed, read or
/// unread.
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
    (visits, most): (usize, usize),
    report: &mut ExpiryReport,
    next: &mut Option<u64>,
) -> (Option<Victim>, usize) {
    if !expired(sample, tables.state.earliest_deadline) {
        return (None, 0);
    }
    let records = live.records();
    let count = records.len();
    let bounds = live.range_bounds.get();
    let reach = most.min(count);
    let start = tables.state.cursor_expiry;
    let (mut cursor, mut left, mut covered) = (start, visits, 0);
    let resident = tables.state.ledger.resident;
    let predictable = resident >= count - count / DENSE_SLACK || resident <= count / SPARSE_SLACK;
    let mut candidate = None;
    let mut pass_earliest = tables.state.pass_earliest;
    let mut wrapped = false;
    while left > 0 && covered < reach {
        if let Some(bounds) = bounds.filter(|_| cursor.is_multiple_of(RANGE)) {
            let room = (left, reach - covered);
            let (slots, paid) =
                pass_unreached(bounds, cursor, count, sample, room, &mut pass_earliest);
            if slots > 0 {
                left -= paid.min(left);
                covered += slots;
                cursor += slots;
                if cursor == count {
                    end_pass(tables, live, &mut pass_earliest);
                    (cursor, wrapped) = (0, true);
                }
                continue;
            }
        }
        // With bounds a stretch ends with its range, so each range's bound takes the least of
        // its own residents; without them it runs to the table's end, as far as the visits go.
        let stretch_end = match bounds {
            Some(_) => count.min((cursor / RANGE + 1) * RANGE),
            None => count,
        };
        let stretch = &records[cursor..stretch_end.min(cursor + left.min(reach - covered))];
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
        // the bounds cost the walk. The slot the scan stopped at folds below, once the walk
        // has decided it.
        let mut least = u32::MAX;
        for record in &stretch[..stop.unwrap_or(len)] {
            if is_resident(record.ident.load(Ordering::Relaxed)) {
                least = least.min(record.expires_at_s());
            }
        }
        if let Some(bounds) = bounds {
            bounds.fold(0, cursor, least);
        }
        if let Some(record) = stop.map(|at| &stretch[at])
            && is_resident(record.ident.load(Ordering::Relaxed))
        {
            least = least.min(record.expires_at_s());
        }
        pass_earliest = pass_earliest.min(least);
        left -= passed;
        covered += passed;
        let slot = cursor + passed - 1;
        cursor = slot + 1;
        if cursor == count {
            end_pass(tables, live, &mut pass_earliest);
            (cursor, wrapped) = (0, true);
        }
        if stop.is_none() {
            continue;
        }
        // Relaxed, as eviction's visit: the decision changes only gate-owned
        // state. The scan stops only at a resident or at a malformed word,
        // and only this gate's holder moves the state, so the word read here
        // is resident or panics.
        let current = records[slot].ident.load(Ordering::Relaxed);
        if word::state(current) != SlotState::Resident {
            unreachable!("the expiry scan stopped at a slot that is not resident");
        }
        let deadline = records[slot].expires_at_s();
        match retention(current) {
            Some(Kept::Detach) => report.detached_seen += usize::from(detach(tables, slot)),
            Some(Kept::Retain(Retained::Held)) => report.held += 1,
            Some(Kept::Retain(Retained::Unpublished)) => report.unpublished += 1,
            None if !expired(sample, deadline) => {}
            None => {
                // The candidate's deadline stays out of the bounds over it: its removal
                // leaves them at the least of the residents that stay.
                candidate = Some(Victim::read(live, slot, word::incarnation(current)));
                prefetch_after_choice(tables, live, slot);
                break;
            }
        }
        if let Some(bounds) = bounds {
            bounds.note(slot, deadline);
        }
    }
    let visited = visits - left;
    if candidate.is_some()
        && let Some(after) = records.get(cursor)
        && stop_bit(after, sample) != 0
        && expired(sample, after.expires_at_s())
    {
        *next = Some(after.fingerprint());
    }
    tables.state.cursor_expiry = cursor;
    tables.state.pass_earliest = pass_earliest;
    report.visited = visited;
    report.wrapped = wrapped;
    report.budget_exhausted = candidate.is_none() && covered < count;
    (candidate, covered)
}

/// Ends a pass at the table's last slot: the pass's running least becomes the volume's bound,
/// which the caller's hold publishes, and the next pass starts at `u32::MAX`.
#[inline(always)]
fn end_pass(tables: &mut Tables<'_>, live: &Pool, pass_earliest: &mut u32) {
    tables.state.earliest_deadline = std::mem::replace(pass_earliest, u32::MAX);
    live.publish_deadline_bound(tables.state.earliest_deadline);
}

/// From `cursor`, the first slot of a range, passes the slots whose bounds `sample` has not
/// reached, at each place by the bound of the highest level that starts there and ends within
/// `room` slots of `cursor`, up to the table's end or the bounds that `left` visits fund, and
/// returns the slots passed and the visits they cost: one for each
/// [`BOUNDS_PER_VISIT`] bounds read, rounded up, and none where the walk passes no slot and the
/// caller reads the first range's records. Each bound passed folds into the pass's running
/// least and into the bounds above it.
#[inline(always)]
fn pass_unreached(
    bounds: Bounds<'_>,
    cursor: usize,
    count: usize,
    sample: u64,
    (left, room): (usize, usize),
    pass_earliest: &mut u32,
) -> (usize, usize) {
    let top = bounds.levels() - 1;
    let (mut at, mut reads) = (cursor, 0);
    'walk: while at < count && at - cursor < room && reads < left.saturating_mul(BOUNDS_PER_VISIT) {
        // The highest level with a bound whose first slot is `at`: the walk has passed nothing
        // of that bound's slots, nor of the bounds below it there.
        let mut level = top;
        while !at.is_multiple_of(span(level)) {
            level -= 1;
        }
        loop {
            reads += 1;
            let bound = bounds.bound(level, at);
            let end = count.min(at + span(level));
            // A bound whose slots reach past `room` is not passed: the walk reads the bound
            // below, and at the lowest level the caller reads the records that are left.
            if !expired(sample, bound) && end - cursor <= room {
                *pass_earliest = (*pass_earliest).min(bound);
                bounds.fold(level + 1, at, bound);
                at = end;
                continue 'walk;
            }
            if level == 0 {
                break 'walk;
            }
            level -= 1;
        }
    }
    let passed = at - cursor;
    let paid = if passed == 0 {
        0
    } else {
        reads.div_ceil(BOUNDS_PER_VISIT)
    };
    (passed, paid)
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
