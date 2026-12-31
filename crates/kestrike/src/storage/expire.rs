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
//! eviction's does. The cursor wraps at the end of the table and persists
//! across calls, so a stopped sweep resumes where it stopped and a funded
//! loop revisits every slot.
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

use std::sync::atomic::{AtomicU32, AtomicU64, AtomicUsize, Ordering};

use super::budget::{WorkBudget, WorkKind};
use super::evict::{
    Commit, EvictError, Kept, Retained, SELECT_MIN, SELECT_PER_VISIT, Victim, funded_visits,
    pay_visits, prefetch_retirement_lines, retention, takes_at_once,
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
    /// Slots the cursor passed over and members [`scan`] read.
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
        let mut led = None;
        let step = (refuse_replacing, report.sampled);
        let framed = self.framed_step(live, step, budget, |tables, budget| {
            let mut most = usize::MAX;
            let mut lacks = u64::MAX;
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
                } else if !read.runs_short() {
                    lacks = read.lacks(0, 0);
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
            let (chosen, hand) = match by_place {
                Some((victim, hand)) => (Some(victim), hand),
                None => {
                    let hands = &self.maintain.expiry_hands;
                    let slots = match ordered && owed == 0 && visits - looked < live.records().len()
                    {
                        true => {
                            let steps = budget.remaining() - looked * SELECT_PER_VISIT;
                            let eviction = PREDICATE_READ + SELECT_MIN + reserve;
                            let restarts = &self.maintain.restart_at_tail;
                            let from = match restarts.load(Ordering::Relaxed) {
                                true => tables.queue().tail(),
                                false => tables.queue().start(),
                            };
                            let work = (steps, lacks, eviction);
                            hands.walk(tables, live, work, from, &mut report)
                        }
                        false => usize::MAX,
                    };
                    let before = report.visited;
                    let left = slots.min(visits - before);
                    let victim = sweep(tables, live, sample, left, &mut report, &mut next);
                    if ordered {
                        hands.walked(report.visited - before, victim.is_some());
                    }
                    (victim, None)
                }
            };
            if ordered && let Some(victim) = &chosen {
                led = Some(self.maintain.expiry_hands.led(live, victim, hand));
            }
            pay_visits(budget, report.visited);
            if owed != 0 {
                live.pay_sweep(owed, report.visited - looked);
            }
            chosen
        })?;
        // The next step's removal starts its walk at this bucket when the
        // slot at the cursor is its candidate, as it is in a wave of expiry.
        if let Some(fingerprint) = next {
            self.prefetch_bucket(fingerprint, true);
        }
        report.commit = framed.commit;
        if let Some((at, member, behind)) = led {
            let again = matches!(framed.commit, Some(Commit::History | Commit::Contended));
            let member = if again { member } else { behind };
            self.maintain.expiry_hands.rest(at, (member, 0));
        }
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
    let run = visits.min(count);
    let start = tables.state.cursor_expiry;
    let (mut cursor, mut left) = (start, run);
    let resident = tables.state.ledger.resident;
    let predictable = resident >= count - count / DENSE_SLACK || resident <= count / SPARSE_SLACK;
    let mut candidate = None;
    let mut pass_earliest = tables.state.pass_earliest;
    while left > 0 {
        let stretch = &records[cursor..count.min(cursor + left)];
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
        // the bound costs the walk.
        for record in &stretch[..passed] {
            if is_resident(record.ident.load(Ordering::Relaxed)) {
                pass_earliest = pass_earliest.min(record.expires_at_s());
            }
        }
        left -= passed;
        let slot = cursor + passed - 1;
        cursor = if slot + 1 == count {
            tables.state.earliest_deadline = std::mem::replace(&mut pass_earliest, u32::MAX);
            live.publish_deadline_bound(tables.state.earliest_deadline);
            0
        } else {
            slot + 1
        };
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
    let visited = run - left;
    if candidate.is_some()
        && let Some(after) = records.get(cursor)
        && stop_bit(after, sample) != 0
        && expired(sample, after.expires_at_s())
    {
        *next = Some(after.fingerprint());
    }
    tables.state.cursor_expiry = cursor;
    tables.state.pass_earliest = pass_earliest;
    report.visited += visited;
    // The run passed the table's last slot exactly when it visited one and
    // began within `visited` slots of the end.
    report.wrapped = visited > 0 && start + visited >= count;
    report.budget_exhausted = candidate.is_none() && visited < count;
    candidate
}

/// A scan from one hand visits at most `HAND_REACH` queue members.
const HAND_REACH: usize = 128;

/// Lifetimes the sweep follows at once.
const HANDS: usize = 8;

const WALK: usize = 16;

const BARREN: usize = 16_384;

const PEEK: usize = 8;

const FEW: usize = 4;

const LOOKS: usize = 256;

const NEAR: u64 = 1_000_000_000;

/// The hand that names no member.
const NO_HAND: u64 = u64::MAX;

pub(super) struct Hands {
    members: [AtomicU64; HANDS],
    due_s: [AtomicU32; HANDS],
    /// The slots the walk read since it last chose a victim.
    barren: AtomicUsize,
    /// The evictions that the volume lacked at the last call of `walk`.
    lacked: AtomicUsize,
    /// `most_lacked` takes each value of `lacked` that is no lower than the value before it.
    most_lacked: AtomicUsize,
}

impl Hands {
    pub(super) const fn none() -> Self {
        Self {
            members: [const { AtomicU64::new(NO_HAND) }; HANDS],
            due_s: [const { AtomicU32::new(u32::MAX) }; HANDS],
            barren: AtomicUsize::new(0),
            lacked: AtomicUsize::new(0),
            most_lacked: AtomicUsize::new(0),
        }
    }

    fn names(&self, member: u64) -> Option<usize> {
        (0..HANDS).find(|&at| self.members[at].load(Ordering::Relaxed) == member)
    }

    fn rest(&self, at: usize, (member, due_s): (u64, u32)) {
        let taken = self.names(member).is_some_and(|other| other != at);
        let (member, due_s) = match taken || member == NO_HAND {
            true => (NO_HAND, u32::MAX),
            false => (member, due_s),
        };
        self.members[at].store(member, Ordering::Relaxed);
        self.due_s[at].store(due_s, Ordering::Relaxed);
    }

    fn walk(
        &self,
        tables: &mut Tables<'_>,
        live: &Pool,
        (steps, lacks, eviction): (usize, u64, usize),
        from: u32,
        report: &mut ExpiryReport,
    ) -> usize {
        let lacking = usize::try_from(lacks).unwrap_or(usize::MAX);
        if lacking >= self.lacked.load(Ordering::Relaxed) {
            self.most_lacked.store(lacking, Ordering::Relaxed);
        }
        self.lacked.store(lacking, Ordering::Relaxed);
        let evictions = lacking.saturating_mul(eviction);
        let funded = steps.saturating_sub(evictions) / SELECT_PER_VISIT;
        let sharers = self.most_lacked.load(Ordering::Relaxed);
        let share = |visits: usize| visits.checked_div(sharers).unwrap_or(0);
        if sharers > FEW || share(funded) <= WALK || self.barren.load(Ordering::Relaxed) >= BARREN {
            return WALK;
        }
        let before = report.visited;
        let passed = passed_ahead(tables, live, (lacking, from), report).unwrap_or(LOOKS);
        let peeked = report.visited - before;
        share(funded.saturating_sub(peeked + passed)).max(WALK)
    }

    fn walked(&self, slots: usize, chose: bool) {
        let barren = match chose {
            true => 0,
            false => self.barren.load(Ordering::Relaxed).saturating_add(slots),
        };
        self.barren.store(barren, Ordering::Relaxed);
    }

    #[cfg(test)]
    pub(super) fn keep_one(&self) {
        (1..HANDS).for_each(|at| self.rest(at, (NO_HAND, u32::MAX)));
    }

    fn led(&self, live: &Pool, victim: &Victim, hand: Option<usize>) -> (usize, u64, u64) {
        let member = name(victim.id.slot().0, victim.id.incarnation());
        let due = |at: &usize| self.due_s[*at].load(Ordering::Relaxed);
        let last = || (0..HANDS).max_by_key(due).unwrap_or(0);
        let at = hand.or_else(|| self.names(member)).unwrap_or_else(last);
        (at, member, behind(live, victim))
    }
}

fn name(slot: usize, incarnation: u32) -> u64 {
    (slot as u64) << 32 | u64::from(incarnation)
}

impl<P: Platform> Storage<P> {
    /// `by_place` returns the candidate, if any, paired with an optional hand.
    fn by_place(
        &self,
        tables: &mut Tables<'_>,
        live: &Pool,
        sample: u64,
        visits: usize,
        report: &mut ExpiryReport,
    ) -> Option<(Victim, Option<usize>)> {
        let tail = tables.queue().tail();
        if let Ok(victim) = scan(tables, live, sample, (tail, visits, false), report) {
            return Some((victim, None));
        }
        let hands = &self.maintain.expiry_hands;
        for at in 0..HANDS {
            let due_s = hands.due_s[at].load(Ordering::Relaxed);
            let reach = (visits - report.visited).min(HAND_REACH);
            if !expired(sample, due_s) || reach == 0 {
                continue;
            }
            let member = hands.members[at].load(Ordering::Relaxed);
            let from = hand_member(tables, live, member).unwrap_or(POLICY_NONE);
            match scan(tables, live, sample, (from, reach, true), report) {
                Ok(victim) => return Some((victim, Some(at))),
                Err(soonest) => hands.rest(at, soonest),
            }
        }
        None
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

fn behind(live: &Pool, victim: &Victim) -> u64 {
    let records = live.records();
    match records[victim.id.slot().0].prev() {
        POLICY_NONE => NO_HAND,
        newer => {
            let current = records[newer as usize].ident.load(Ordering::Relaxed);
            name(newer as usize, word::incarnation(current))
        }
    }
}

/// `passed_ahead` examines up to `PEEK` members from `from`, the one that the next eviction looks at first, and counts a
/// member as passed if `takes_at_once` returns false.
fn passed_ahead(
    tables: &mut Tables<'_>,
    live: &Pool,
    (victims, from): (usize, u32),
    report: &mut ExpiryReport,
) -> Option<usize> {
    let ordered = tables.places() != 0;
    let mut member = from;
    let (mut met, mut passed) = (0, 0);
    for _ in 0..PEEK {
        let record = live.records().get(member as usize)?;
        report.visited += 1;
        let current = record.ident.load(Ordering::Relaxed);
        match takes_at_once(current, ordered) {
            true => met += 1,
            false => passed += 1,
        }
        if met == victims {
            return Some(passed);
        }
        member = record.prev();
    }
    None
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
) -> Result<Victim, (u64, u32)> {
    let records = live.records();
    let mut member = from;
    let mut left = visits;
    let mut soonest = (NO_HAND, u32::MAX);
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
                return Ok(Victim::read(live, slot, word::incarnation(current)));
            }
            None if past_living => {
                let due_s = record.expires_at_s();
                if due_s < soonest.1 {
                    soonest = (name(slot, word::incarnation(current)), due_s);
                }
                if expired(sample.saturating_add(NEAR), due_s) {
                    break;
                }
            }
            None => break,
        }
        member = newer;
    }
    Err(soonest)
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
