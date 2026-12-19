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
//! thread's timeline, never
//! follow it by more than the delay of how often a funded caller runs the
//! sweep. A `None` sample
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
//! stopped and a funded loop reaches every slot whose zone can hold an
//! expired resident.
//!
//! Bound. The volume keeps the least deadline, in whole seconds, among its
//! residents as a lower
//! bound: `bind` and the restored installs fold the deadline they make resident into the bound and
//! into the running least of the current pass, and the visit that wraps
//! the cursor publishes that running least as the bound and starts the next
//! pass at `u32::MAX`. Every resident at a wrap was visited in the pass that
//! ended, lies in a zone the pass passed on a bound it folded, or was bound
//! during the pass, so the published value is at or
//! below every resident's deadline; a removal never raises it before the
//! next wrap. The holder that changes the bound also publishes it in the
//! pool's atomic copy, which the step reads before its sample and its gate
//! attempt: a sample whose whole seconds lie below the bound visits nothing
//! and takes no gate, since no resident can be expired; the cursor and the
//! pending mark stay, and the call reports zero visits and the stage done. A
//! bind that lowers the bound after the copy was read delays that resident's
//! removal to the next call, which is the sweep's one error. Removal still
//! follows the whole-second rule, and a funded loop still reaches every
//! expired resident: once a sample reaches any resident's deadline it is at
//! or past the bound, and the sweep runs.
//!
//! Zones. The slots divide into zones of [`DEADLINE_ZONE`] consecutive slots,
//! and the volume keeps for each zone a bound in whole seconds that is at or
//! below the deadline of every resident of the zone, the per-block minimum by
//! which a scan of a large table skips the blocks that cannot hold a
//! qualifying row (Moerkotte, *Small Materialized Aggregates*, VLDB 1998).
//! `bind` and a restored install lower their slot's bound to the deadline
//! they make resident, in the hold that makes it resident. At a zone's first
//! slot the sweep reads the bound: a sample whose whole seconds lie below it
//! passes the zone's slots unexamined for one visit, since no resident there
//! can be expired, and the pass's running least takes the bound in the
//! residents' place, so the volume's bound stays at or below every resident's
//! deadline. A table of one zone is never passed on its bound, which the
//! volume's bound already decides, and neither is the zone a call's one pass
//! began inside, when the run comes round to its first slot: the run examines
//! the slots up to the one it began at. Only the sweep raises a bound. It
//! tracks a zone it enters at the first slot and examines: the volume keeps
//! the least deadline among the residents the sweep passed there, a candidate
//! it chose among them, and `bind` folds into that least each deadline it
//! makes resident in the tracked zone, so the least stays at or below every
//! resident behind the cursor however many calls the zone takes; the run that
//! passes the zone's last slot stores the least as the zone's bound. A run
//! resumes the tracking only from the cursor the tracking run left, so a run
//! from a cursor placed elsewhere ends it and the zone keeps its bound, as
//! does the tracked zone when a fold of restore lanes installs residents. A
//! removal never raises a bound, so a zone whose earliest resident is gone is
//! examined once more, by the pass that then raises its bound. A passed
//! zone's leased, unpublished and parked residents go uncounted and
//! undetached by that run, as every resident does in a call whose sample lies
//! below the volume's bound; an expired one holds its zone's bound at or
//! below the sample and is met on every pass.
//!
//! Regions. One level up, the zones divide into regions of 64 zones,
//! [`DEADLINE_REGION`] slots, each with a bound at or below the deadline of
//! every resident of the region, kept as a zone's is: `bind` lowers its
//! region's bound, a fold of restore lanes lowers every region's to the
//! earliest deadline the lanes installed, and at a region's first slot the
//! sweep passes the region for one visit where the sample lies below its
//! bound, in a table of more than one region and while the call's pass still
//! holds the whole region. The sweep tracks a region it enters at the first
//! slot: it keeps the least of the zones' bounds as each stood when the sweep
//! passed that zone's last slot, with each deadline `bind` makes resident in
//! the tracked region, and stores that least as the region's bound at the
//! region's last slot.

use std::sync::atomic::Ordering;

use super::budget::WorkBudget;
use super::evict::{
    Commit, EvictError, Kept, Retained, SELECT_MIN, Victim, funded_visits, pay_visits,
    prefetch_retirement_lines, retention,
};
use super::os::Platform;
use super::owner::{Pool, Storage};
use super::policy::{POLICY_NONE, PolicySlot};
use super::prefetch::hint;
use super::probe::{self, Event};
use super::slot::{Record, expired};
use super::tables::{DEADLINE_REGION, DEADLINE_ZONE, SlotState, Tables};
use super::word::{self, ABANDONED, RESERVED, STATE};

/// One expiry step's exact counts, for this call only.
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq)]
pub(crate) struct ExpiryReport {
    /// Visits the run made: one for each slot it examined and one for each
    /// zone or region it passed on its bound.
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
        budget.preflight(SELECT_MIN + reserve)?;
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
        if !expired(sample, bound) {
            return Ok(report);
        }
        // An expired incumbent can never be served: no replacement check.
        let refuse_replacing = false;
        let mut next = None;
        let framed = self.framed_step(live, refuse_replacing, budget, |tables, budget| {
            let visits = funded_visits(budget, reserve);
            let chosen = sweep(tables, live, sample, visits, &mut report, &mut next);
            pay_visits(budget, report.visited);
            chosen
        })?;
        // The next step's removal starts its walk at this bucket when the
        // slot at the cursor is its candidate, as it is in a wave of expiry.
        if let Some(fingerprint) = next {
            self.prefetch_bucket(fingerprint, true);
        }
        report.commit = framed.commit;
        report.stale_marks = framed.stale_marks;
        report.mark_pending = framed.mark_pending;
        Ok(report)
    }
}

/// The run from the expiry cursor: at most `visits` visits, the number the
/// allowance funds, and one pass over the table, stopping at the first
/// expired candidate, whose fingerprint is copied and whose
/// identity is built from its slot and current incarnation; the caller debits the
/// visits made as one total when the run ends, as a bounded run may. The
/// cursor is written back past the last slot visited or the last zone
/// passed. A sample below the
/// volume's deadline bound visits nothing; otherwise every resident passed or
/// stopped at folds its deadline into the pass's running least, which the
/// wrap publishes as the bound.
///
/// At the first slot of a zone the run reads the zone's bound, in a table
/// of more than one zone and while the call's pass still holds the whole
/// zone. A sample below it passes the whole zone for one visit and folds
/// the bound into the pass's running least in the residents' place.
/// Otherwise the run examines the zone's slots and tracks the zone, in this
/// call and the ones that resume it, and the run that passes a tracked
/// zone's last slot stores the least the sweep kept for the zone as the
/// zone's bound. A table of one zone is examined slot by slot whenever the
/// sample has reached the volume's bound. At the first slot of a region
/// the run reads the region's bound in the same way, ahead of the zone's:
/// a sample below it passes the whole region for one visit, and otherwise
/// the run tracks the region, folds each zone's bound as it passes the
/// zone's last slot, and stores the least at the region's last slot.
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
    let mut cursor = tables.state.cursor_expiry;
    // The visits the allowance still funds, and the slots of the call's one
    // pass that still lie ahead of the cursor.
    let (mut left, mut ahead) = (visits, count);
    let resident = tables.state.ledger.resident;
    let predictable = resident >= count - count / DENSE_SLACK || resident <= count / SPARSE_SLACK;
    let mut candidate = None;
    let mut pass_earliest = tables.state.pass_earliest;
    let mut wrapped = false;
    // The least deadline the sweep keeps for the zone under the cursor, and
    // whether it has examined every slot of that zone behind the cursor: a
    // run resumes the tracking only where the tracking run left the cursor.
    let mut zone_earliest = tables.state.zone_earliest;
    let mut zone_tracked = tables.state.zone_resume == cursor;
    // The same pair for the region under the cursor.
    let mut region_earliest = tables.state.region_earliest;
    let mut region_tracked = tables.state.region_resume == cursor;
    while left > 0 && ahead > 0 {
        let zone = cursor / DEADLINE_ZONE;
        let zone_end = count.min((zone + 1) * DEADLINE_ZONE);
        let entered = cursor.is_multiple_of(DEADLINE_ZONE);
        let region = cursor / DEADLINE_REGION;
        let region_end = count.min((region + 1) * DEADLINE_REGION);
        let region_entered = cursor.is_multiple_of(DEADLINE_REGION);
        // A region, as a zone, is passed on its bound only whole and only in
        // a table of more than one region.
        let region_passable =
            region_entered && count > DEADLINE_REGION && ahead >= region_end - cursor;
        // A zone is passed on its bound only whole, from its first slot with
        // every slot still ahead in the call's pass, and only in a table of
        // more than one zone: the volume's bound decides a table of one.
        let passable = entered && count > DEADLINE_ZONE && ahead >= zone_end - cursor;
        // The slot the scan stopped at, if it stopped, and the slot past the
        // last one the run passed.
        let (stop, end) = if region_passable && !expired(sample, tables.deadline_regions[region]) {
            // No resident of the region has a deadline the sample has
            // reached: its 64 zones cost one visit.
            pass_earliest = pass_earliest.min(tables.deadline_regions[region]);
            left -= 1;
            ahead -= region_end - cursor;
            (zone_tracked, region_tracked) = (false, false);
            (None, region_end)
        } else {
            if region_entered {
                (region_earliest, region_tracked) = (u32::MAX, true);
            }
            if passable && !expired(sample, tables.deadline_zones[zone]) {
                // No resident of the zone has a deadline the sample has
                // reached, so none of its slots is a candidate: the zone
                // costs one visit.
                let bound = tables.deadline_zones[zone];
                pass_earliest = pass_earliest.min(bound);
                region_earliest = region_earliest.min(bound);
                left -= 1;
                ahead -= zone_end - cursor;
                zone_tracked = false;
                (None, zone_end)
            } else {
                if entered {
                    (zone_earliest, zone_tracked) = (u32::MAX, true);
                }
                let stretch = &records[cursor..zone_end.min(cursor + left.min(ahead))];
                let len = stretch.len();
                // The stretch's first slot is tested here: a wave of expiry
                // stops every call there, and needs no out-of-line scan.
                let first = stop_bit(&stretch[0], sample) != 0;
                let stop = if first {
                    Some(0)
                } else {
                    first_stop(&stretch[1..len], predictable, sample).map(|at| at + 1)
                };
                let passed = stop.map_or(len, |at| at + 1);
                // The records just scanned are in cache; the fold over them
                // is what the bounds cost the walk.
                let mut least = u32::MAX;
                for record in &stretch[..passed] {
                    if is_resident(record.ident.load(Ordering::Relaxed)) {
                        least = least.min(record.expires_at_s());
                    }
                }
                pass_earliest = pass_earliest.min(least);
                zone_earliest = zone_earliest.min(least);
                left -= passed;
                ahead -= passed;
                let end = cursor + passed;
                // A zone the sweep examined from its first slot to its last
                // takes the least deadline of the residents it passed and
                // of those bound there meanwhile, a chosen candidate's
                // among them: the removal commits after the hold, and a
                // commit that fails leaves the resident for the next pass
                // to find. The region takes the zone's bound as it now
                // stands, stored or not.
                if end == zone_end {
                    if zone_tracked {
                        tables.deadline_zones[zone] = zone_earliest;
                    }
                    zone_tracked = false;
                    region_earliest = region_earliest.min(tables.deadline_zones[zone]);
                }
                (stop.map(|at| cursor + at), end)
            }
        };
        // A region the sweep passed from its first slot to its last takes
        // the least of its zones' bounds and of the deadlines bound there
        // meanwhile.
        if end == region_end {
            if region_tracked {
                tables.deadline_regions[region] = region_earliest;
            }
            region_tracked = false;
        }
        cursor = if end == count {
            tables.state.earliest_deadline = std::mem::replace(&mut pass_earliest, u32::MAX);
            live.publish_deadline_bound(tables.state.earliest_deadline);
            wrapped = true;
            0
        } else {
            end
        };
        let Some(slot) = stop else {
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
    tables.state.zone_earliest = zone_earliest;
    tables.state.zone_resume = if zone_tracked { cursor } else { usize::MAX };
    tables.state.region_earliest = region_earliest;
    tables.state.region_resume = if region_tracked { cursor } else { usize::MAX };
    report.visited = visits - left;
    report.wrapped = wrapped;
    // A run that chose no candidate and left slots of its pass ahead ran out
    // of funded visits.
    report.budget_exhausted = candidate.is_none() && ahead > 0;
    candidate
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
    let other = (current & (ABANDONED | RESERVED) != 0)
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
