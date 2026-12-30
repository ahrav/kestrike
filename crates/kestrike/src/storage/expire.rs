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
//! Visit. The cursor walks slot indices, not a list, and examines each slot
//! of a zone it does not pass whole (Zones, below). A slot that is not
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
//! eviction's does. The cursor wraps at the end of the table and persists
//! across calls, so a stopped sweep resumes where it stopped and a funded
//! loop passes every slot again.
//!
//! Bound. The volume keeps the least deadline, in whole seconds, among its
//! residents as a lower
//! bound: `bind` and the restored installs fold the deadline they make resident into the bound and
//! into the running least of the current pass, and the visit that wraps
//! the cursor publishes that running least as the bound and starts the next
//! pass at `u32::MAX`. Every resident at a wrap was either visited in the
//! pass that ended, bound during it, or in a zone the pass passed whole,
//! whose word the pass folded in its place, so the published value is at or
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
//! Zones. The same bound stands once more for each run of [`ZONE_SLOTS`]
//! slots, as a small materialized aggregate stands over a bucket of a
//! relation's rows (Moerkotte, *Small Materialized Aggregates: A Light
//! Weight Index Structure for Data Warehousing*, VLDB 1998): a zone's word
//! is at or below the deadline of every resident of the zone.
//! `bind` and a restore lane fold the deadline they make resident into the
//! slot's zone, and a removal leaves the word as it is. At a zone's first
//! slot the walk reads the word: a sample below it passes the whole zone at
//! one visit, and folds the word into the pass's running least. Otherwise
//! the walk examines the zone's slots one by one and keeps their least
//! deadline, into which a bind into that zone also folds while the walk
//! rests inside it; passing the zone's last slot publishes that least as
//! the zone's word. A walk that did not enter a zone at its first slot
//! publishes nothing for it. So a pass costs one visit for each zone that
//! holds no expired resident and no word left low by a removal, and a
//! funded loop still examines every slot whose zone's word the sample has
//! reached. No slot of a zone passed whole is examined: the walk detaches
//! no parked retirement there, counts no lease and no unpublished resident
//! there, and meets no malformed word there, as it does nowhere while the
//! sample lies below the volume's bound.

use std::sync::atomic::Ordering;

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
use super::tables::{NO_ZONE, SlotState, Tables, ZONE_SLOTS};
use super::word::{self, ABANDONED, RESERVED, STATE, WRITE_MARKS};

/// One expiry step's exact counts, for this call only.
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq)]
pub(crate) struct ExpiryReport {
    /// Slots the walk examined, zones it passed at one visit each and
    /// members [`scan`] read.
    pub visited: usize,
    /// Slots the walk's cursor passed: those it examined and those of the
    /// zones it passed whole.
    pub passed: usize,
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
    /// The sample the step judged the residents' deadlines on.
    pub sampled: Option<u64>,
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
        report.sampled = Some(sample);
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
        let step = (refuse_replacing, report.sampled);
        let framed = self.framed_step(live, step, budget, |tables, budget| {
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
            let visits = funded_visits(budget, reserve).min(most);
            let ordered = self.write_join > 0;
            let by_place = match ordered {
                false => None,
                true => self.by_place(tables, live, sample, visits, &mut report),
            };
            let looked = report.visited;
            let chosen = by_place.or_else(|| {
                sweep(
                    tables,
                    live,
                    sample,
                    visits - looked,
                    &mut report,
                    &mut next,
                )
            });
            if ordered && let Some(victim) = &chosen {
                let behind = hand_behind(live, victim);
                self.maintain.expiry_hand.store(behind, Ordering::Relaxed);
            }
            pay_visits(budget, report.visited);
            if owed != 0 {
                live.pay_sweep(owed, report.passed);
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
/// allowance funds, a zone whose word lies ahead of the sample passed at
/// one visit, until the run has passed as many slots as the table holds,
/// where a zone passed whole may take the count past that by fewer than
/// [`ZONE_SLOTS`] slots, stopping at the first
/// expired candidate, whose fingerprint is copied and whose
/// identity is built from its slot and current incarnation; the caller debits the
/// visits made as one total when the run ends, as a bounded run may. The
/// cursor is written back past the last slot passed. A sample below the
/// volume's deadline bound visits nothing; otherwise every resident passed or
/// stopped at folds its deadline into the pass's running least, as a zone
/// passed whole folds its word, and the wrap publishes that least as the
/// bound.
///
/// In a zone it examines, passes non-resident slots and only unflagged,
/// anchored-only, unexpired residents. `retention` decides every stopped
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
    let start = tables.state.cursor_expiry;
    let (mut cursor, mut left) = (start, visits);
    // Slots the run has passed, examined or inside a zone passed whole: one
    // pass over the table ends the run.
    let mut passed = 0;
    let resident = tables.state.ledger.resident;
    let predictable = resident >= count - count / DENSE_SLACK || resident <= count / SPARSE_SLACK;
    let mut candidate = None;
    let mut pass_earliest = tables.state.pass_earliest;
    // The walk publishes a zone's word only from a scan that entered the zone
    // at its first slot and passed every slot of it since: a run that
    // resumes inside a zone continues such a scan only at the slot the last
    // run left it.
    let mut scanning = tables.state.zone_resume == start && !start.is_multiple_of(ZONE_SLOTS);
    let mut zone_earliest = match scanning {
        true => tables.state.zone_earliest,
        false => u32::MAX,
    };
    while left > 0 && passed < count {
        let zone = cursor / ZONE_SLOTS;
        let zone_end = count.min((zone + 1) * ZONE_SLOTS);
        let enters = cursor.is_multiple_of(ZONE_SLOTS);
        let ahead = enters
            .then(|| tables.expiry_zones[zone])
            .filter(|&bound| !expired(sample, bound));
        let stop = if let Some(bound) = ahead {
            // No resident of the zone can be expired: the word stands for
            // their deadlines in the pass's least, and the zone costs this
            // one visit.
            pass_earliest = pass_earliest.min(bound);
            left -= 1;
            passed += zone_end - cursor;
            cursor = zone_end;
            None
        } else {
            if enters {
                scanning = true;
                zone_earliest = u32::MAX;
            }
            let room = left.min(count - passed);
            let stretch = &records[cursor..zone_end.min(cursor + room)];
            let len = stretch.len();
            // The stretch's first slot is tested here: a wave of expiry stops
            // every call there, and needs no out-of-line scan.
            let first = stop_bit(&stretch[0], sample) != 0;
            let stop = if first {
                Some(0)
            } else {
                first_stop(&stretch[1..len], predictable, sample).map(|at| at + 1)
            };
            let examined = stop.map_or(len, |at| at + 1);
            // The records just scanned are in cache; the fold over them is
            // what the bounds cost the walk.
            for record in &stretch[..examined] {
                if is_resident(record.ident.load(Ordering::Relaxed)) {
                    let deadline = record.expires_at_s();
                    pass_earliest = pass_earliest.min(deadline);
                    zone_earliest = zone_earliest.min(deadline);
                }
            }
            left -= examined;
            passed += examined;
            cursor += examined;
            if cursor == zone_end {
                if scanning {
                    tables.expiry_zones[zone] = zone_earliest;
                }
                scanning = false;
            }
            stop.map(|_| cursor - 1)
        };
        if cursor == count {
            tables.state.earliest_deadline = std::mem::replace(&mut pass_earliest, u32::MAX);
            live.publish_deadline_bound(tables.state.earliest_deadline);
            cursor = 0;
        }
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
    tables.state.zone_resume = if scanning { cursor } else { NO_ZONE };
    tables.state.zone_earliest = zone_earliest;
    report.visited += visited;
    report.passed += passed;
    // The run passed the table's last slot exactly when it passed a slot and
    // began within `passed` slots of the end.
    report.wrapped = passed > 0 && start + passed >= count;
    report.budget_exhausted = candidate.is_none() && passed < count;
    candidate
}

/// Members the scan from the hand reads in one step.
const HAND_REACH: usize = 8;

/// The hand that names no member.
pub(super) const NO_HAND: u64 = u64::MAX;

impl<P: Platform> Storage<P> {
    /// The step's candidate in queue order: the first scan starts at the
    /// queue's oldest member and ends at the first member `retention` does
    /// not keep; the second starts at the hand, reads at most
    /// [`HAND_REACH`] members and passes living members.
    fn by_place(
        &self,
        tables: &mut Tables<'_>,
        live: &Pool,
        sample: u64,
        visits: usize,
        report: &mut ExpiryReport,
    ) -> Option<Victim> {
        let tail = tables.queue().tail();
        if let Some(victim) = scan(tables, live, sample, (tail, visits, false), report) {
            return Some(victim);
        }
        let hand = self.maintain.expiry_hand.load(Ordering::Relaxed);
        let from = hand_member(tables, live, hand)?;
        let reach = (visits - report.visited).min(HAND_REACH);
        scan(tables, live, sample, (from, reach, true), report)
    }
}

/// The member `hand` names, while its slot is resident at the incarnation
/// the hand holds and the queue links it.
fn hand_member(tables: &mut Tables<'_>, live: &Pool, hand: u64) -> Option<u32> {
    let (slot, incarnation) = ((hand >> 32) as usize, hand as u32);
    let current = live.records().get(slot)?.ident.load(Ordering::Relaxed);
    let stands = is_resident(current)
        && word::incarnation(current) == incarnation
        && tables.queue().is_member(slot);
    stands.then_some(slot as u32)
}

/// The hand behind `victim`: its head-side neighbour's slot and incarnation,
/// or [`NO_HAND`] when `victim` is the queue's newest member.
fn hand_behind(live: &Pool, victim: &Victim) -> u64 {
    let records = live.records();
    match records[victim.id.slot().0].prev() {
        POLICY_NONE => NO_HAND,
        newer => {
            let current = records[newer as usize].ident.load(Ordering::Relaxed);
            u64::from(newer) << 32 | u64::from(word::incarnation(current))
        }
    }
}

/// `scan` reads at most `visits` members from `from` toward the queue's
/// head and passes each member `retention` keeps. The first member past
/// them is the candidate when `sample` has reached its deadline. When its
/// deadline lies ahead of `sample`, the scan passes it where `past_living`
/// holds and otherwise names none.
///
/// The queue must link only `Resident` slots. `scan` panics under the gate
/// if a link violates that invariant.
fn scan(
    tables: &mut Tables<'_>,
    live: &Pool,
    sample: u64,
    (from, visits, past_living): (u32, usize, bool),
    report: &mut ExpiryReport,
) -> Option<Victim> {
    let records = live.records();
    let mut member = from;
    let mut left = visits;
    while member != POLICY_NONE && left > 0 {
        left -= 1;
        report.visited += 1;
        let slot = member as usize;
        let record = &records[slot];
        let current = record.ident.load(Ordering::Relaxed);
        if word::state(current) != SlotState::Resident {
            unreachable!("the queue links a slot that is not resident");
        }
        let newer = record.prev();
        match retention(current) {
            Some(Kept::Detach) => report.detached_seen += usize::from(detach(tables, slot)),
            Some(Kept::Retain(Retained::Held)) => report.held += 1,
            Some(Kept::Retain(Retained::Unpublished)) => report.unpublished += 1,
            None if expired(sample, record.expires_at_s()) => {
                prefetch_after_choice(tables, live, slot);
                return Some(Victim::read(live, slot, word::incarnation(current)));
            }
            None if past_living => {}
            None => return None,
        }
        member = newer;
    }
    None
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
