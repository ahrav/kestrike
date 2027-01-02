//! SIEVE eviction in the volume's one domain: select one feasible victim
//! under the pool gate, commit it by exact identity under the shard gate,
//! and mark its slot in flight, as one budgeted internal step.
//!
//! Selection (Zhang et al., *SIEVE is Simpler than LRU*, NSDI 2024,
//! Algorithm 1, with retention). The hand examines members from the tail
//! toward the head, wrapping. One visit decides from one load of the
//! member's lifetime word, in this order:
//!
//! 1. a set abandonment flag is a retirement of the member's current
//!    incarnation parked without the gate, since a flag always describes the
//!    incarnation beside it: the observer rule detaches the member and the
//!    hand moves on;
//! 2. a count of zero is an unpublished resident, retained;
//! 3. a count above one is a leased object, retained;
//! 4. at zero places, a set visited bit is cleared with one `fetch_and`, which changes no
//!    other bit of the word, and the hand moves on;
//! 5. otherwise the member is unflagged and `refs == 1`, the
//!    index's anchor alone: the candidate. Its fingerprint word is copied
//!    from its record; `bind` wrote it before the slot became resident. A
//!    retirement may already have stamped its era over the fingerprint, and
//!    a removal routed from the era ends `Absent`. Its `AllocationId` is
//!    built from the slot and the word's incarnation, and the hand rests on
//!    its head-side neighbour.
//!
//! The oldest member first. A storage keeps the [horizon](super::horizon), the step below which a hit is rare, and
//! reads it where the hits suffice to keep it. Where
//! the domain's tail lies beyond it and is a candidate, or would be one with a clear bit, the selection takes it ahead
//! of the visits above, and the hand keeps its place unless it stood on that member. A tail that stays, for a right on
//! it or for a commit that refused it, leaves the selection to the hand, which then takes a read member beyond the
//! horizon where it would clear the bit, outside the members [`Newest::keeps`] names. A commit that ended `Contended`
//! or `History` is tried again at the next step. An ordered volume, which reads no visited bit, reads no horizon.
//!
//! Retained members keep their visited bit and their place. A word with a
//! reserved bit set panics under the gate and poisons it.
//! After the passes the call reports `blocked_by_readers_or_io`, as it does
//! when the domain has no member, the volume's free units sit at or below
//! the clean reserve `R` plus the escrow `U` of units promised to builders,
//! and some detached extent waits for readers.
//!
//! Commit. After the pool gate is released, exact removal of the copied
//! identity under the shard gate, routed from the copied fingerprint without
//! a hash pass, refusing a victim whose fingerprint has a current,
//! undeparted replacement attempt (`Replacing`, attempt intact, incumbent
//! visible). A stale identity is `Absent`; a busy shard gate is `Contended`
//! and a poisoned one `Poisoned`, the candidate staying linked. The hand
//! returns to a candidate that ended `Contended` or `History`, whose commit
//! can succeed at the next step, and rests past one that ended otherwise;
//! `Corrupt` poisons the shard gate. So an index of several shards has a
//! limit: while a thread holds a shard's gate, the eviction that the hand
//! leads can stand still for every shard, since each step chooses the same
//! candidate of that shard again. A hit on that candidate, the units that a
//! call may still retire or a member past its age can let another one be
//! chosen.
//! A found commit records the retirement through the ordinary path with
//! `record_evicted`. When that path takes the pool gate, the same hold
//! calls `mark_evicted_with`, which detaches the member;
//! when `record_evicted` returns `RetireOutcome::Parked`, the commit leaves
//! one pending mark `(slot, incarnation)` in the volume's record.
//! Under the selection hold, `prefetch_after_selection` issues write hints for the victim's catalog entries that `return_extent` clears.
//! Before the selection hold ends, the lines the commit and the retirement
//! touch after the shard gate, the victim's base bucket among them, and
//! those the next selection reads first at the hand, are requested from the
//! cache. Where a locked instruction waits for earlier hints, the shard
//! gate's exchange then waits once for all of them, instead of each later
//! locked instruction waiting for its own miss. After its last gate
//! exchange the step requests the record of the member past the hand, from
//! the `prev` link of the hand's record, hinted under the selection hold: a
//! selection that passes the hand's member reads that record next. From the
//! same record's fingerprint it also requests the chain summary and base
//! bucket of the hand's member, which the next step's commit walks first
//! when that member is its victim, so their misses overlap the work between
//! the two steps.
//!
//! Mark. The first pool-gate hold the next eviction takes applies a pending
//! mark before any selection, and the call ends with one try to apply it
//! itself; a busy gate leaves it pending. The mark applies only while the
//! slot still holds the victim's incarnation and is resident or retired
//! (the incarnation advances at claim, so a returned and reused slot never
//! matches): a still-linked slot detaches, and while the anchor is still
//! counted the slot is marked evicted and the domain's `in_flight` counts
//! it and `in_flight_units` its extents' length, which shrinks as service
//! returns them one per visit; once service released the
//! anchor with rights remaining and the slot's journal block is durable or
//! not needed, the extents are held by those rights, not in flight, and the
//! mark only detaches, while a slot whose anchor service released and whose
//! journal block is still unwritten, or which no right holds, is marked
//! evicted as an anchored one is. A mismatch writes nothing and counts a stale mark, so
//! `in_flight` and `in_flight_units` may under-count but never over-count.
//!
//! Budget. Policy selection spends only the portion of the call's allowance above
//! [`Storage::commit_bundle`], which prepays the commit (hash, gate tries, the
//! chain walk's bound, the fill-table scan) and the final mark try, so a
//! chosen commit has sufficient budget. A window step reads up to [`PASS`]
//! slot records under the pool gate, outside the allowance. Policy
//! selections collectively visit at most [`HAND_PASS`] members per
//! maintenance call. [`SELECT_MIN`] plus that
//! bundle is the least allowance that makes one decision; less does nothing
//! beyond the refusal.
//!
//! Gate topology: selection releases the pool gate before the commit takes
//! the shard gate, and the commit makes one nonblocking pool-gate try under
//! the shard gate only when an in-flight pass needs the member's entry, a
//! failed try refusing the commit; the selection's hold copies the identity
//! that a required suffix records. Every acquisition is one nonblocking try,
//! and nothing waits under the pool gate.

use std::sync::atomic::{AtomicU64, AtomicUsize, Ordering};

use super::allocation::{AllocationId, Departure, Owned, RetireOutcome, retire_held};
use super::budget::{BudgetExhausted, WorkBudget, WorkKind};
use super::extent::ExtentLocator;
use super::gate::GateError;
use super::held::Held;
use super::os::Platform;
use super::owner::{Pool, Storage};
use super::policy::{Domain, MARK_EXPIRED, MARK_NONE, POLICY_NONE, PendingMark, PolicySlot, Queue};
use super::prefetch::{hint, hint_read};
use super::probe::{self, Event, Primitive};
use super::recovery::delta::Identity;
use super::recovery::{epoch_of, reusable};
use super::remove::RemoveError;
use super::slot::Record;
use super::tables::{SlotIndex, SlotState, Tables};
use super::window::{PASS, Stepped};
use super::word::{self, ABANDONED, ANCHORED, EVICTED, RESERVED, STATE, VISITED, WRITE_MARKS};
use crate::index::HASH_CHARGE;

/// Shard-gate attempts one commit makes.
pub(crate) const COMMIT_TRIES: usize = 2;

/// The selection hold's controls: the pool-gate attempt, the pending mark's
/// application and the hand's write-back.
pub(crate) const SELECT_CONTROLS: usize = 3;

const VISIT_VISITS: usize = 1;
const VISIT_VALIDATIONS: usize = 3;
const VISIT_UPDATES: usize = 1;

/// One visit: the visit, three validations (flag, count, visited bit) and
/// one possible update (a detach or a visited clear).
pub(crate) const SELECT_PER_VISIT: usize = VISIT_VISITS + VISIT_VALIDATIONS + VISIT_UPDATES;

/// The empty value of the word that names the member a busy pool gate kept the hand from.
pub(super) const NO_HAND_BACK: u64 = u64::MAX;

/// `victim`'s slot in the high half and its incarnation in the low half, which is never [`NO_HAND_BACK`].
fn victim_word(victim: AllocationId) -> u64 {
    (victim.slot().0 as u64) << 32 | u64::from(victim.incarnation())
}

fn count_one(total: &AtomicU64) {
    let count = total.load(Ordering::Relaxed);
    total.store(count.saturating_add(1), Ordering::Relaxed);
}

/// The selection part of the least allowance that makes one decision.
pub(crate) const SELECT_MIN: usize = SELECT_CONTROLS + SELECT_PER_VISIT;

/// The final mark try: one gate attempt and one update.
const MARK_TRY: usize = 2;

/// Policy selections collectively visit at most `HAND_PASS` members per
/// maintenance call, matching the maximum number of slot records a window
/// step reads.
pub(crate) const HAND_PASS: usize = PASS;

/// The read residents in a row, with no victim between them, at whose last one a walk ends and takes it where
/// evictions owe a mark ([`Admit::Owed`]). The row runs on through a walk that its visits ended.
pub(crate) const READ_ROW: usize = 64;

/// Why an eviction step did nothing at all.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) enum EvictError {
    /// The storage is drained.
    TornDown,
    /// Fewer than [`SELECT_MIN`] plus the commit bundle remain; nothing was
    /// debited.
    BudgetExhausted,
    /// The pool gate was busy or poisoned; the attempt alone was debited
    /// and any pending mark stays pending.
    Gate(GateError),
}

impl From<BudgetExhausted> for EvictError {
    fn from(_: BudgetExhausted) -> Self {
        Self::BudgetExhausted
    }
}

/// What a chosen candidate's commit did.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) enum Commit {
    /// The pair was cleared and the retirement recorded.
    Evicted {
        victim: AllocationId,
        fingerprint: u64,
        retirement: RetireOutcome,
    },
    /// A current, undeparted attempt is associated with a key of the
    /// victim's fingerprint; nothing changed.
    Replacing,
    /// No pair names the identity: invalidated, replaced or reused before
    /// the commit, or never published into an index.
    Absent,
    /// Every shard-gate attempt found it busy; the candidate stays linked.
    Contended,
    /// The shard's gate is poisoned; the candidate stays linked and no later
    /// commit in that shard can succeed.
    Poisoned,
    /// The shard's tables are malformed; its gate is poisoned.
    Corrupt,
    /// The tenure's suffix refused the removal's record, its log full, stalled, past its bound, not yet open or
    /// closed; the candidate stays linked and a later call retries it.
    History,
}

/// What the shared step frame reports.
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq)]
pub(super) struct Framed {
    pub commit: Option<Commit>,
    pub stale_marks: usize,
    pub mark_pending: bool,
}

/// One nonblocking pool-gate attempt, noted for the observer.
fn try_pool(live: &Pool) -> Result<super::tables::PoolAccess<'_>, GateError> {
    let attempt = live.try_lock();
    probe::note(match &attempt {
        Ok(_) => Primitive::GateTaken,
        Err(GateError::Contended) => Primitive::GateBusy,
        Err(GateError::Poisoned) => Primitive::GatePoisoned,
    });
    attempt
}

/// One eviction step's exact counts, for this call only.
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq)]
pub(crate) struct EvictReport {
    pub visited: usize,
    /// Visited bits cleared.
    pub cleared: usize,
    /// Members retained because their count is above one, the anchor plus
    /// at least one right.
    pub held: usize,
    pub unpublished: usize,
    /// Members detached on sighting their current retirement.
    pub detached_seen: usize,
    /// The chosen candidate's commit, `None` when selection chose none.
    pub commit: Option<Commit>,
    /// Pending marks found stale when applied.
    pub stale_marks: usize,
    /// Whether a mark is still pending when the call returns.
    pub mark_pending: bool,
    pub blocked_by_readers_or_io: bool,
    /// Selection stopped because its allowance ended or it made the `most`
    /// visits its caller allowed.
    pub budget_exhausted: bool,
    /// Selection chose no victim because of the retired allowance `T`.
    /// Either the round over the domain's members, which can span steps,
    /// ended with no victim: outside the members [`Newest::keeps`] names, no
    /// candidate's charge fits the room `T` leaves. Or the first candidate's
    /// charge exceeds that room and the step visits no further member: the
    /// room is zero, units in flight will return enough, or the last round
    /// ended so under a room no smaller and no member joined since. `commit`
    /// is `None`.
    pub beyond_allowance: bool,
    /// The chosen candidate is the domain's oldest member, taken for its age while the hand kept its place.
    pub oldest: bool,
    /// Candidates whose charge exceeded the room the retired allowance
    /// leaves in this step. Each keeps its place in the queue and its clear
    /// visited bit, and costs the step one visit.
    pub passed_over: usize,
    /// Members the step priced against the retired allowance behind its
    /// first refused candidate. Each costs one comparison.
    pub priced: usize,
    pub hand_gate: Option<GateError>,
    /// Units the chosen candidate's extents hold, read under the selection
    /// hold; zero when selection chose none.
    pub units: usize,
    pub scanned: usize,
    pub window: Option<Stepped>,
    /// `room` is true when `late_units() > 1`, `self.maintain.fits()` holds,
    /// and `makes_room` finds a run of at least `late_units()` units through
    /// the chosen direct extent.
    pub room: bool,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) enum Admit {
    Rest,
    Policy,
    /// Policy selection whose walk ends at the [`READ_ROW`]th read resident in a row and takes it.
    Owed,
    Place(u32),
}

/// What one visit decided.
enum Visit {
    Kept(Kept),
    Clear,
    /// The candidate, at the incarnation its word carries.
    Candidate(u32),
}

/// A visit decided before the policy's own test: the member detaches or is
/// retained.
pub(super) enum Kept {
    Detach,
    Retain(Retained),
}

pub(super) enum Retained {
    Held,
    Unpublished,
}

impl<P: Platform> Storage<P> {
    /// Steps a commit prepays: one hash pass, [`COMMIT_TRIES`] gate
    /// attempts, the chain walk's bound (every bucket it may visit, one
    /// comparison per pair it may examine and one more per identity
    /// comparison), a scan of the largest fill table (one
    /// visit and one comparison per record), and the final mark try.
    pub(crate) fn commit_bundle(&self) -> usize {
        // The geometry is owned outside every mapping, so the bundle is the
        // same in every phase.
        let walk = self.index.as_ref().map_or(0, |index| {
            let geometry = &index.geometry;
            1 + geometry.depth() + 2 * geometry.chain_pairs() + 2 * geometry.fill_max()
        });
        HASH_CHARGE + COMMIT_TRIES + walk + MARK_TRY
    }

    /// One eviction step in the volume's domain: selection under the
    /// pool gate, the commit of a candidate after the gate is released, and
    /// the pending mark's application. See the module documentation.
    /// `admit` runs under the selection hold before any visit and may debit
    /// its own steps, which the visits are counted after. `framed_step`
    /// applies the pending mark before `admit` runs, so a `false` leaves the
    /// domain with that mark applied and nothing selected. `admit` reads the
    /// tables under the selection hold and pays only after the gate opened.
    ///
    /// Precondition: at most one eviction or expiry step runs at a time, and
    /// successive steps are ordered by happens-before: the volume's pending
    /// mark is two words with one writer. The caller serializes these steps;
    /// `maintain` does so under its root gate, and
    /// [`PendingMark::take`]'s relaxed store relies on that order.
    ///
    /// # Errors
    ///
    /// [`EvictError`]; only the pool-gate attempt is debited on `Gate`.
    #[cfg(test)]
    pub(crate) fn evict_step(
        &self,
        budget: &mut WorkBudget,
        admit: impl FnOnce(&mut Tables<'_>, &mut WorkBudget) -> bool,
    ) -> Result<EvictReport, EvictError> {
        self.removal_step(budget, (HAND_PASS, None), |tables, budget| {
            match admit(tables, budget) {
                true => Admit::Policy,
                false => Admit::Rest,
            }
        })
    }

    /// `admit` can return `Admit::Rest` to skip selection, `Admit::Policy` or `Admit::Owed` to request policy
    /// selection, or `Admit::Place(units)` to request one window step with `units`. A policy selection visits at
    /// most `most` members.
    ///
    /// # Errors
    ///
    /// As for [`evict_step`](Self::evict_step).
    pub(crate) fn removal_step(
        &self,
        budget: &mut WorkBudget,
        (most, at): (usize, Option<u64>),
        admit: impl FnOnce(&mut Tables<'_>, &mut WorkBudget) -> Admit,
    ) -> Result<EvictReport, EvictError> {
        let live = self.live_pool().ok_or(EvictError::TornDown)?;
        let reserve = self.commit_bundle();
        budget.preflight(SELECT_MIN + reserve)?;
        let mut report = EvictReport::default();
        let mut ahead = POLICY_NONE;
        let mut behind_refused = None;
        let mut plain = None;
        let mut oldest = None;
        let mut ordered = false;
        let mut counted = false;
        let mut row = usize::MAX;
        let refuse_replacing = true;
        let framed = self.framed_step(live, (refuse_replacing, at), budget, |tables, budget| {
            let place = match admit(tables, budget) {
                Admit::Rest => return None,
                Admit::Policy => None,
                Admit::Owed => {
                    row = READ_ROW;
                    None
                }
                Admit::Place(units) => Some(units),
            };
            let Some(steps) = budget.remaining().checked_sub(reserve) else {
                report.budget_exhausted = true;
                return None;
            };
            if let Some(units) = place {
                let barred = |fingerprint: u64| self.shard_poisoned(fingerprint);
                let young = u64::from(tables.domain.members) / 2;
                let loaded = self.maintain.sweep.loaded.load(Ordering::Relaxed);
                let old = live
                    .insert_step
                    .load(Ordering::Relaxed)
                    .saturating_sub(young)
                    .max(loaded);
                let mut window = self.maintain.window();
                let (stepped, scanned, named) =
                    window.step(tables, live, units, PASS, (old, &barred));
                (report.scanned, report.window) = (scanned, Some(stepped));
                let (victim, units) = named?;
                report.units = units as usize;
                prefetch_retirement_lines(tables, live, victim.id.slot().0);
                return Some(victim);
            }
            ordered = tables.places() != 0;
            if ordered && self.maintain.restart_at_tail.swap(false, Ordering::Relaxed) {
                tables.queue().set_hand(POLICY_NONE);
            }
            let back = self
                .maintain
                .hand_back
                .swap(NO_HAND_BACK, Ordering::Relaxed);
            if back != NO_HAND_BACK {
                let slot = (back >> 32) as usize;
                let victim = AllocationId::new(SlotIndex(slot), back as u32);
                if tables.owner(slot) == victim && tables.queue().is_member(slot) {
                    tables.queue().set_hand(slot as u32);
                    count_one(&self.maintain.hand_backs);
                }
            }
            let (funded, spare) = (steps / SELECT_PER_VISIT, steps % SELECT_PER_VISIT);
            let (visits, bounded) = (funded.min(most), funded > most);
            let round = &self.maintain.allowance;
            let limit = self.maintain.kept_limit.load(Ordering::Relaxed);
            let kept = tables.domain.bound_since.clamp(1, limit.max(1));
            let clock = live.insert_step.load(Ordering::Relaxed);
            let aged = match ordered {
                true => 0,
                false => self.maintain.horizon.names(clock, tables.domain.members),
            };
            let refused = self.maintain.oldest_refused.load(Ordering::Relaxed);
            let newest =
                Newest::of(live, tables.domain, kept, &self.maintain.sweep).within(aged, refused);
            let chosen = select_within_allowance(
                tables,
                live,
                (visits, spare, bounded, row),
                (round, newest),
                &mut report,
                &mut ahead,
            );
            counted = chosen.is_some_and(|victim| newest.counts(tables.domain, victim.id));
            if let Some(victim) = &chosen
                && let Held::Direct(extent) = tables.held(victim.id.slot().0)
            {
                let late = tables.late_units();
                if late > 1 && self.maintain.fits() {
                    let last = std::array::from_fn(|at| {
                        let bits = self.maintain.victims[at].load(Ordering::Relaxed);
                        ExtentLocator::from_bits(bits)
                    });
                    report.room = makes_room(tables, extent, late, &last);
                }
                let at = self.maintain.victim_at.load(Ordering::Relaxed);
                self.maintain.victims[at % BESIDE].store(extent.bits(), Ordering::Relaxed);
                self.maintain
                    .victim_at
                    .store(at.wrapping_add(1), Ordering::Relaxed);
            }
            pay_visits(budget, report.visited);
            let priced = budget.debit_n(WorkKind::Comparison, PRICE * report.priced);
            debug_assert!(priced.is_ok(), "the pass's visits left a comparison each");
            if report.oldest {
                oldest = chosen.map(|victim| victim.id);
            } else if report.passed_over > 0 {
                behind_refused = chosen.map(|victim| victim.id);
            } else {
                plain = chosen.map(|victim| victim.id);
            }
            chosen
        })?;
        if ordered && matches!(framed.commit, Some(Commit::Evicted { .. })) {
            self.maintain.restart_at_tail.store(true, Ordering::Relaxed);
        }
        if counted && matches!(framed.commit, Some(Commit::Evicted { .. })) {
            self.maintain.sweep.count();
        }
        if report.window.is_none()
            && framed
                .commit
                .is_some_and(|commit| !matches!(commit, Commit::Evicted { .. }))
        {
            self.maintain.allowance.end();
        }
        let tried_again = matches!(framed.commit, Some(Commit::History | Commit::Contended));
        if let Some(victim) = oldest
            && !tried_again
            && !matches!(framed.commit, Some(Commit::Evicted { .. }))
        {
            let refused = victim_word(victim);
            self.maintain
                .oldest_refused
                .store(refused, Ordering::Relaxed);
        }
        if let Some(victim) = behind_refused
            && !tried_again
            && !matches!(framed.commit, Some(Commit::Evicted { .. }))
        {
            match self.hand_past(live, victim, budget) {
                Ok(Some(past)) => ahead = past,
                Ok(None) => {}
                Err(error) => report.hand_gate = Some(error),
            }
        }
        if let Some(victim) = plain.or(behind_refused)
            && tried_again
        {
            match self.hand_back(live, victim, budget) {
                Ok(true) => {
                    ahead = victim.slot().0 as u32;
                    count_one(&self.maintain.hand_backs);
                }
                Ok(false) => {}
                Err(error) => {
                    report.hand_gate = Some(error);
                    self.maintain
                        .hand_back
                        .store(victim_word(victim), Ordering::Relaxed);
                }
            }
        }
        self.prefetch_past_hand(live, ahead);
        report.commit = framed.commit;
        report.stale_marks = framed.stale_marks;
        report.mark_pending = framed.mark_pending;
        Ok(report)
    }

    pub(super) fn leave_step(
        &self,
        (slot, low): (usize, u32),
        budget: &mut WorkBudget,
    ) -> Result<Option<Commit>, EvictError> {
        let live = self.live_pool().ok_or(EvictError::TornDown)?;
        budget.preflight(SELECT_MIN + self.commit_bundle())?;
        let refuse_replacing = true;
        let framed = self.framed_step(live, (refuse_replacing, None), budget, |tables, _| {
            if slot >= live.records().len() {
                return None;
            }
            let current = word::checked(tables.word(slot));
            let incarnation = word::incarnation(current);
            let stands = incarnation & super::failed_writes::INCARNATION == low
                && current & (ABANDONED | STATE) == SlotState::Resident.bits()
                && word::refs(current) != 0;
            stands.then(|| {
                prefetch_retirement_lines(tables, live, slot);
                Victim::read(live, slot, incarnation)
            })
        })?;
        Ok(framed.commit)
    }

    /// The frame one removal step shares: the pool-gate try and the
    /// selection controls, the pending mark applied first, `choose` run under
    /// the hold with the visits the allowance funds above the commit bundle,
    /// the gate released, the chosen candidate committed (refusing replacing
    /// keys when `refuse_replacing`), and the call-end mark try. The caller
    /// preflighted [`SELECT_MIN`] plus the commit bundle.
    ///
    /// # Errors
    ///
    /// `Gate` when the pool gate was busy or poisoned; the attempt alone is
    /// debited.
    pub(super) fn framed_step(
        &self,
        live: &Pool,
        (refuse_replacing, at): (bool, Option<u64>),
        budget: &mut WorkBudget,
        choose: impl FnOnce(&mut Tables<'_>, &mut WorkBudget) -> Option<Victim>,
    ) -> Result<Framed, EvictError> {
        let mut framed = Framed::default();
        budget.debit(WorkKind::CoordinationAttempt)?;
        let access = try_pool(live).map_err(EvictError::Gate)?;
        budget
            .debit_n(WorkKind::Update, SELECT_CONTROLS - 1)
            .expect("the preflight covered the selection controls");
        // The selection's return ends the hold through `release`, so its drop
        // is a panic of the mark or the selection, and that drop poisons the
        // gate also in a step made by a thread that was already unwinding.
        let mut access = access.poison_on_unwind();
        let mut tables = access.tables();
        framed.stale_marks += usize::from(apply_mark(&mut tables, live));
        let candidate = choose(&mut tables, budget);
        let granted = tables.state.ledger.filling as u64;
        let candidate = candidate.map(|victim| {
            // The commit's walk reads the victim's base bucket first, after
            // the shard gate's exchange; hinted here, from the fingerprint
            // the selection copied, the bucket's lines are in flight across
            // the gate release, the route derivation and the shard gate
            // tries.
            self.prefetch_bucket(victim.fingerprint, true);
            (victim, live.capture_identity(&tables, victim.id))
        });
        access.release();
        if let Some((victim, identity)) = candidate {
            #[cfg(test)]
            if let Some(observe) = OBSERVE_COMMIT.with(std::cell::Cell::get) {
                observe(victim.id, None);
            }
            #[cfg(test)]
            if let Some(interpose) = INTERPOSE_BEFORE_COMMIT.with(std::cell::Cell::take) {
                interpose();
            }
            let step = (refuse_replacing, at, Some(&identity), granted);
            let commit = self.commit(live, &victim, step, budget);
            #[cfg(test)]
            if let Some(observe) = OBSERVE_COMMIT.with(std::cell::Cell::get) {
                observe(victim.id, Some(commit));
            }
            framed.commit = Some(commit);
        }
        if live.pending_mark().is_pending() {
            budget
                .debit(WorkKind::CoordinationAttempt)
                .expect("the commit bundle covered the mark try");
            if let Ok(access) = try_pool(live) {
                budget
                    .debit(WorkKind::Update)
                    .expect("the commit bundle covered the mark try");
                // The mark's panic poisons the gate, as the selection hold
                // above does.
                let mut access = access.poison_on_unwind();
                framed.stale_marks += usize::from(apply_mark(&mut access.tables(), live));
                access.release();
            }
        }
        framed.mark_pending = live.pending_mark().is_pending();
        Ok(framed)
    }

    fn shard_poisoned(&self, fingerprint: u64) -> bool {
        let Some(index) = self.index() else {
            return false;
        };
        let route = index.hasher.reroute_unpaid(fingerprint, &index.geometry);
        let Some(shard) = route.and_then(|route| index.image.shard(route.shard())) else {
            return false;
        };
        // SAFETY: the index mapping is owned and initialized while the
        // storage is live, which `&self` guarantees.
        unsafe { shard.gate(&index.mapping) }.is_poisoned()
    }

    fn hand_back(
        &self,
        live: &Pool,
        victim: AllocationId,
        budget: &mut WorkBudget,
    ) -> Result<bool, GateError> {
        budget
            .debit(WorkKind::CoordinationAttempt)
            .expect("the commit bundle covered the mark try");
        let access = try_pool(live)?;
        budget
            .debit(WorkKind::Update)
            .expect("the commit bundle covered the mark try");
        let mut access = access.poison_on_unwind();
        let mut tables = access.tables();
        let slot = victim.slot().0;
        let back = tables.owner(slot) == victim && tables.queue().is_member(slot);
        if back {
            tables.queue().set_hand(slot as u32);
        }
        access.release();
        Ok(back)
    }

    fn hand_past(
        &self,
        live: &Pool,
        victim: AllocationId,
        budget: &mut WorkBudget,
    ) -> Result<Option<u32>, GateError> {
        budget
            .debit(WorkKind::CoordinationAttempt)
            .expect("the commit bundle covered the mark try");
        let access = try_pool(live)?;
        budget
            .debit(WorkKind::Update)
            .expect("the commit bundle covered the mark try");
        let mut access = access.poison_on_unwind();
        let mut tables = access.tables();
        let slot = victim.slot().0;
        let current = tables.owner(slot) == victim;
        let mut queue = tables.queue();
        let past = (current && queue.is_member(slot)).then(|| {
            let past = live.records()[slot].prev();
            queue.set_hand(past);
            past
        });
        access.release();
        Ok(past)
    }

    /// Hints the chain summary and both lines of the base bucket
    /// `fingerprint` routes to, for a caller that will store to the bucket
    /// (`for_write`) or only read it, as [`IndexOwner::prefetch`] does. Only
    /// addresses are formed.
    ///
    /// [`IndexOwner::prefetch`]: super::owner::IndexOwner::prefetch
    #[inline(always)]
    pub(super) fn prefetch_bucket(&self, fingerprint: u64, for_write: bool) {
        if let Some(index) = self.index() {
            index
                .hasher
                .hint_route(fingerprint, &index.geometry, index.prefetch(for_write));
        }
    }

    /// Commits `victim` under the shard gate its fingerprint routes to,
    /// refusing a replacing attempt when `refuse_replacing`, and leaves its
    /// mark pending on a found commit.
    ///
    /// Always inlined into its one caller, so the outcome stays in
    /// registers: returned through memory, the caller's wide loads of it
    /// straddle this function's narrower stores and stall on store
    /// forwarding.
    #[inline(always)]
    fn commit(
        &self,
        live: &Pool,
        victim: &Victim,
        step: (bool, Option<u64>, Option<&Identity>, u64),
        budget: &mut WorkBudget,
    ) -> Commit {
        let Victim {
            id: victim,
            fingerprint,
        } = *victim;
        let (refuse_replacing, ..) = step;
        match self.remove_exact(fingerprint, victim, step, COMMIT_TRIES, budget) {
            Ok(retirement) => {
                // `expire_step` passes `false` for `refuse_replacing`, and its commit records `Departure::Expired`.
                let retirement = if refuse_replacing {
                    retirement.record_evicted()
                } else {
                    retirement.record_expired()
                };
                if retirement == RetireOutcome::Parked {
                    live.pending_mark()
                        .set(victim.slot().0, victim.incarnation());
                    if !refuse_replacing {
                        live.pending_mark().name_expiry();
                    }
                }
                Commit::Evicted {
                    victim,
                    fingerprint,
                    retirement,
                }
            }
            Err(RemoveError::Absent | RemoveError::NoIndex) => {
                probe::event(Event::Absent {
                    slot: victim.slot().0,
                });
                Commit::Absent
            }
            Err(RemoveError::Replacing) => Commit::Replacing,
            Err(RemoveError::Contended) => Commit::Contended,
            Err(RemoveError::Poisoned) => Commit::Poisoned,
            Err(RemoveError::Corrupt) => Commit::Corrupt,
            Err(RemoveError::History) => {
                count_one(&self.maintain.refused);
                Commit::History
            }
            Err(RemoveError::BudgetExhausted) => {
                unreachable!("the commit bundle covers every step a commit takes")
            }
        }
    }
}

#[cfg(test)]
thread_local! {
    /// Runs once between the selection hold's release and the commit, so a
    /// test can move the candidate or hold a gate where only the commit or
    /// the mark can meet it.
    pub(super) static INTERPOSE_BEFORE_COMMIT: std::cell::Cell<Option<fn()>> =
        const { std::cell::Cell::new(None) };

    /// Sees every removal step's selected victim twice while installed:
    /// with `None` once the selection hold is released, before the commit
    /// and any interposed hook, and with the commit's immediate result
    /// after it.
    pub(super) static OBSERVE_COMMIT: std::cell::Cell<Option<CommitObserver>> =
        const { std::cell::Cell::new(None) };
}

/// A test observer of one removal step's victim and, after the commit, its
/// immediate result.
#[cfg(test)]
pub(super) type CommitObserver = fn(AllocationId, Option<Commit>);

impl PendingMark {
    /// Records the committed victim `(slot, incarnation)`. The call's first
    /// hold took any earlier mark, so none is pending here.
    #[inline]
    pub(crate) fn set(&self, slot: usize, incarnation: u32) {
        debug_assert!(!self.is_pending(), "a second victim before the mark");
        self.incarnation.store(incarnation, Ordering::Relaxed);
        self.slot.store(slot as u64, Ordering::Release);
    }

    /// The caller serializes eviction and expiry steps, so the words have one
    /// writer and `take` clears the mark with a relaxed store; concurrent
    /// steps could take the same mark.
    #[inline]
    pub(crate) fn take(&self) -> Option<(usize, u32)> {
        let slot = self.slot.load(Ordering::Acquire);
        if slot == MARK_NONE {
            return None;
        }
        self.slot.store(MARK_NONE, Ordering::Relaxed);
        let slot = slot & !MARK_EXPIRED;
        Some((slot as usize, self.incarnation.load(Ordering::Relaxed)))
    }

    #[inline]
    pub(crate) fn name_expiry(&self) {
        debug_assert!(self.is_pending(), "an expiry named on no mark");
        self.slot.fetch_or(MARK_EXPIRED, Ordering::Release);
    }

    #[inline]
    pub(crate) fn names_expiry(&self) -> bool {
        let mark = self.slot.load(Ordering::Acquire);
        mark != MARK_NONE && mark & MARK_EXPIRED != 0
    }

    #[inline]
    pub(crate) fn is_pending(&self) -> bool {
        self.slot.load(Ordering::Relaxed) != MARK_NONE
    }
}

/// A removal candidate chosen under the pool gate: its identity and the
/// fingerprint word copied under the pool gate in the same hold. The commit
/// routes from the fingerprint word and checks a replacing attempt against
/// it.
#[derive(Debug, Clone, Copy)]
pub(super) struct Victim {
    pub(super) id: AllocationId,
    pub(super) fingerprint: u64,
}

impl Victim {
    /// Copies resident `slot`'s fingerprint for its current `incarnation`,
    /// under the pool gate the caller holds.
    #[inline(always)]
    pub(super) fn read(live: &Pool, slot: usize, incarnation: u32) -> Self {
        Self {
            id: AllocationId::new(SlotIndex(slot), incarnation),
            fingerprint: live.records()[slot].fingerprint(),
        }
    }
}

/// If the hand's candidate tests fail, [`walk`] starts with the queue hand
/// present on entry to `select`, and its counts add to the report values
/// present then. A choice sets `ahead` to the member the hand then names.
/// `bounded` is true when the allowance funds more visits than `visits`. The walk ends at the `row`th read
/// resident in a row.
#[inline(always)]
fn select(
    tables: &mut Tables<'_>,
    live: &Pool,
    (visits, bounded, row, newest): (usize, bool, usize, Newest<'_>),
    report: &mut EvictReport,
    ahead: &mut u32,
) -> Option<Victim> {
    if tables.domain.hand == POLICY_NONE {
        newest.restart(&mut tables.queue());
    }
    let oldest = tables.domain.tail;
    let aged = oldest != POLICY_NONE && newest.beyond(oldest);
    if aged && visits != 0 {
        let slot = oldest as usize;
        let current = live.records()[slot].ident.load(Ordering::Relaxed);
        let victim = AllocationId::new(SlotIndex(slot), word::incarnation(current));
        if (candidate(current) || clearable(current)) && victim_word(victim) != newest.refused {
            let newer = live.records()[slot].prev();
            if tables.domain.hand == oldest {
                tables.queue().set_hand(newer);
            }
            *ahead = newer;
            prefetch_after_selection(tables, live, slot, newer);
            report.visited += 1;
            report.oldest = true;
            return Some(Victim::read(live, slot, victim.incarnation()));
        }
    }
    let at = tables.queue().start();
    let (carried, read) = newest.sweep.resume(at);
    let ordered = tables.places() != 0;
    if at != POLICY_NONE && visits != 0 {
        let records = live.records();
        let slot = at as usize;
        let record = &records[slot];
        let current = record.ident.load(Ordering::Relaxed) & read_bits(ordered);
        let newer = record.prev();
        // The last read resident of a row goes itself, so the step passes it to no other member.
        let others = tables.queue().members_len() >= 2 && read + 1 < row && !aged;
        if candidate(current) && !newest.turns(tables.domain, at) {
            let victim = Victim::read(live, slot, word::incarnation(current));
            *ahead = newer;
            tables.queue().set_hand(newer);
            prefetch_after_selection(tables, live, slot, newer);
            report.visited += 1;
            return Some(victim);
        }
        if current & VISITED != 0 && candidate(current & !VISITED) && visits >= 2 && others {
            let next = match newer {
                POLICY_NONE => tables.domain.tail,
                newer => newer,
            };
            let following = &records[next as usize];
            let after = following.ident.load(Ordering::Relaxed);
            let rest = following.prev();
            if candidate(after) && !newest.turns(tables.domain, next) {
                record.ident.fetch_and(!VISITED, Ordering::Relaxed);
                if newer == POLICY_NONE {
                    newest.restart(&mut tables.queue());
                }
                let victim = Victim::read(live, next as usize, word::incarnation(after));
                *ahead = rest;
                tables.queue().set_hand(rest);
                prefetch_after_selection(tables, live, next as usize, rest);
                report.visited += 2;
                report.cleared += 1;
                return Some(victim);
            }
        }
    }
    let walked = walk(
        tables.queue(),
        live.records(),
        (visits, ordered, bounded),
        (newest, carried),
        (read, row, aged),
    );
    let kept = walked.held + walked.unpublished + walked.detached_seen + walked.newest;
    report.visited += walked.visited;
    let unread = walked.found.is_some() && !walked.read;
    report.cleared += walked.visited - kept - usize::from(unread);
    report.held += walked.held;
    report.unpublished += walked.unpublished;
    report.detached_seen += walked.detached_seen;
    report.budget_exhausted |= walked.budget_exhausted;
    report.blocked_by_readers_or_io |= walked.passes_spent;
    if let Some((slot, incarnation, newer)) = walked.found {
        let victim = Victim::read(live, slot, incarnation);
        *ahead = newer;
        prefetch_after_selection(tables, live, slot, newer);
        return Some(victim);
    }
    // No member, or every member detached on sighting: nothing to select.
    if tables.queue().members_len() == 0 {
        let claimable = super::reserve::claimable_units(tables, live);
        report.blocked_by_readers_or_io |= claimable == 0 && tables.domain.detached > 0;
    }
    None
}

/// [`select`] for a discretionary victim, whose whole charge fits the
/// retired allowance beside the units already retired. A candidate whose
/// charge exceeds that room keeps its place and its clear visited bit.
/// Unless [`EvictReport::beyond_allowance`] ends the step at that candidate,
/// [`pass_behind`] prices, within the steps `visits` and `spare` leave, the
/// members the round has left and then those that joined since it began;
/// behind a round that ended under a room no smaller, it prices those that
/// joined alone. The victim is the first candidate that fits, else the first
/// fitting member with a set visited bit. The pass keeps the members that
/// [`Newest::keeps`] names.
#[inline(always)]
fn select_within_allowance(
    tables: &mut Tables<'_>,
    live: &Pool,
    (visits, spare, bounded, row): (usize, usize, bool, usize),
    (round, newest): (&AllowanceRound, Newest<'_>),
    report: &mut EvictReport,
    ahead: &mut u32,
) -> Option<Victim> {
    let (limit, retired) = (live.image.retired_limit, tables.domain.retired_units);
    let room = room_beside(limit, retired);
    let fits = |units: u32| room.is_some_and(|room| u64::from(units) <= room);
    let priced = |steps: usize| steps / (SELECT_PER_VISIT + PRICE);
    let standing = room
        .zip(round.refused(room))
        .filter(|_| tables.domain.covered != POLICY_NONE);
    let left = round.rest.load(Ordering::Relaxed);
    let funded = priced(visits * SELECT_PER_VISIT + spare);
    let hand = tables.queue().start();
    let resumed = standing.filter(|_| {
        left > 0 && funded > 0 && round.at.load(Ordering::Relaxed) == tag(tables, hand)
    });
    let (first, rest, funded, (room, held)) = if let Some(rooms) = resumed {
        let members = tables.queue().members_len();
        (None, left.min(members), funded, rooms)
    } else {
        let chosen = select(tables, live, (visits, bounded, row, newest), report, ahead)?;
        let units = tables.held_units(chosen.id.slot().0);
        if fits(units) {
            report.units = units as usize;
            return Some(chosen);
        }
        // The hand returns to a candidate it chose. One taken for its age it never left its place for.
        let by_age = std::mem::take(&mut report.oldest);
        let first = match by_age {
            true => hand,
            false => chosen.id.slot().0 as u32,
        };
        report.passed_over = 1;
        let in_flight = tables.domain.in_flight_units;
        let returned = room_beside(limit, retired.saturating_sub(in_flight));
        let waits = returned.is_some_and(|room| u64::from(units) <= room);
        let whole = standing.filter(|_| left == 0);
        let rests = whole.is_some() && tables.domain.covered == tables.domain.head;
        let Some(room) = room.filter(|&room| room > 0 && !waits && !rests) else {
            report.beyond_allowance = true;
            tables.queue().set_hand(first);
            *ahead = first;
            return None;
        };
        let steps = (visits - report.visited) * SELECT_PER_VISIT + spare;
        match whole {
            Some(rooms) => (Some(first), 0, priced(steps), rooms),
            None => {
                tables.domain.covered = tables.domain.head;
                let others = tables.queue().members_len() - usize::from(!by_age);
                (Some(first), others, priced(steps), (room, room))
            }
        }
    };
    let pass = pass_behind(tables, live, (rest, funded, newest), (room, held), report);
    let hand = first.unwrap_or(pass.at);
    let refused = if pass.lowered { room } else { held };
    if let Some((victim, units)) = pass.victim {
        report.units = units as usize;
        prefetch_after_selection(tables, live, victim.id.slot().0, hand);
        tables.queue().set_hand(hand);
        *ahead = hand;
        if pass.new {
            round.store(refused, NO_ROUND, 0);
        } else {
            round.end();
        }
        return Some(victim);
    }
    let whole = pass.rest == 0 || pass.at == POLICY_NONE;
    let stuck = pass.new && !pass.all && !pass.advanced;
    let hand = match (stuck, whole) {
        (true, _) => pass.since,
        (false, true) => hand,
        (false, false) => pass.at,
    };
    if whole && (pass.all || !pass.new) {
        report.beyond_allowance = true;
        report.blocked_by_readers_or_io = pass.retained_fit;
    } else {
        report.budget_exhausted = true;
        if (stuck || !whole)
            && let Some(record) = live.records().get(hand as usize)
        {
            hint_read(std::ptr::from_ref(record).cast());
        }
    }
    if pass.new && !stuck {
        round.store(refused, NO_ROUND, 0);
    } else if whole || pass.retained_fit {
        round.end();
    } else {
        round.store(refused, tag(tables, hand), pass.rest);
    }
    tables.queue().set_hand(hand);
    *ahead = hand;
    None
}

/// Pricing one member against the retired allowance costs one comparison.
const PRICE: usize = 1;

struct Pass {
    victim: Option<(Victim, u32)>,
    /// The member the pass visits next, or [`POLICY_NONE`] once it detached
    /// the domain's last member.
    at: u32,
    /// Members the pass has yet to visit.
    rest: usize,
    /// The pass sets `new` when `rest` reaches zero and it starts visiting
    /// members linked on the head side of `Domain::covered`.
    new: bool,
    /// The pass sets `all` when it visits the domain's head while traversing
    /// members on the head side of `Domain::covered`.
    all: bool,
    /// The pass sets `advanced` when it visits a member the round began with
    /// or moves `Domain::covered`.
    advanced: bool,
    /// The member on the head side of `Domain::covered` that the pass visits
    /// next, or [`POLICY_NONE`].
    since: u32,
    retained_fit: bool,
    lowered: bool,
}

#[inline(never)]
fn pass_behind(
    tables: &mut Tables<'_>,
    live: &Pool,
    (rest, visits, newest): (usize, usize, Newest<'_>),
    (room, held): (u64, u64),
    report: &mut EvictReport,
) -> Pass {
    let records = live.records();
    let mut pass = Pass {
        victim: None,
        at: tables.queue().start(),
        rest,
        new: false,
        all: false,
        advanced: false,
        since: POLICY_NONE,
        retained_fit: false,
        lowered: false,
    };
    let mut marked = None;
    let seen = read_bits(tables.places() != 0);
    let mut kept_fits = false;
    let mut visited = 0;
    loop {
        if !pass.new && (pass.rest == 0 || pass.at == POLICY_NONE) {
            if marked.is_some() || pass.retained_fit {
                break;
            }
            pass.new = true;
            pass.since = match tables.domain.covered {
                POLICY_NONE => tables.domain.tail,
                covered => records[covered as usize].prev(),
            };
        }
        let at = if pass.new { pass.since } else { pass.at };
        if at == POLICY_NONE {
            pass.all = true;
            break;
        }
        if visited == visits {
            break;
        }
        visited += 1;
        let slot = at as usize;
        let record = &records[slot];
        let current = record.ident.load(Ordering::Relaxed) & seen;
        let newer = record.prev();
        let turns = at == tables.domain.covered || newer == POLICY_NONE;
        let here = newest.keeps(tables.domain, at);
        let kind = visit(current);
        let detached = matches!(kind, Visit::Kept(Kept::Detach));
        if detached {
            tables.queue().detach(slot);
            probe::event(Event::Detached { slot });
            report.detached_seen += 1;
        }
        if pass.new {
            pass.since = newer;
        } else {
            pass.rest -= 1;
            pass.advanced = true;
            pass.at = if turns { tables.queue().tail() } else { newer };
        }
        if detached || (matches!(kind, Visit::Clear) && marked.is_some()) {
            continue;
        }
        report.priced += 1;
        let units = tables.held_units(slot);
        let fits = u64::from(units) <= room;
        pass.lowered |= !fits && u64::from(units) <= held;
        match kind {
            Visit::Kept(Kept::Detach) => {}
            Visit::Kept(Kept::Retain(retained)) => {
                match retained {
                    Retained::Held => report.held += 1,
                    Retained::Unpublished => report.unpublished += 1,
                }
                pass.retained_fit |= fits;
            }
            _ if fits && here => {
                kept_fits = true;
                if pass.new {
                    pass.all = true;
                    break;
                }
            }
            Visit::Clear => {
                if fits {
                    let incarnation = word::incarnation(current);
                    marked = Some((Victim::read(live, slot, incarnation), units));
                }
            }
            Visit::Candidate(incarnation) => {
                if fits {
                    pass.victim = Some((Victim::read(live, slot, incarnation), units));
                    break;
                }
                report.passed_over += 1;
            }
        }
        if pass.new && !fits && marked.is_none() && !pass.retained_fit {
            tables.domain.covered = at;
            pass.advanced = true;
        }
    }
    let covered = tables.domain.covered;
    if kept_fits && covered != POLICY_NONE && newest.keeps(tables.domain, covered) {
        let mut first = covered;
        loop {
            let older = tables.policy_next[first as usize];
            if older == POLICY_NONE || !newest.keeps(tables.domain, older) {
                break;
            }
            first = older;
        }
        tables.domain.covered = tables.policy_next[first as usize];
    }
    report.visited += visited;
    pass.victim = pass.victim.or(marked);
    pass
}

pub(super) fn room_beside(limit: u64, retired: u64) -> Option<u64> {
    let spare = u64::from(retired > 0);
    limit
        .checked_sub(retired)
        .and_then(|room| room.checked_sub(spare))
}

/// The hand returns to the tail at an unread candidate whose insertion step lies among the newest one in
/// `NEWEST_SHARE` of the domain's members.
const NEWEST_SHARE: u32 = 10;

/// A sweep that took `VICTIMS_A_MEMBER` victims for each member, from members inserted since it began, returns
/// to the tail at the next such candidate.
const VICTIMS_A_MEMBER: u64 = 4;

const PREVIEW_LINKS: usize = 64;

/// The room test treats up to `BESIDE` additional extents as free.
pub(super) const BESIDE: usize = 16;

pub(super) struct Preview {
    pub(super) fit: u8,
    /// The first candidate examined when the scan began at the member
    /// `from` names, else [`POLICY_NONE`].
    pub(super) first: u32,
    /// The member the scan stopped at in the high half and its incarnation
    /// in the low half, or [`NO_ROUND`].
    pub(super) next: u64,
}

/// Returns the member in the high half of `cursor` while it is linked at
/// the incarnation in the low half.
fn standing(records: &[Record], cursor: u64) -> Option<u32> {
    let record = records.get((cursor >> 32) as usize)?;
    let current = word::checked(record.ident.load(Ordering::Relaxed));
    let stands = current & word::LINKED != 0 && word::incarnation(current) == cursor as u32;
    stands.then_some((cursor >> 32) as u32)
}

/// Returns true when `extent`, the free units and the units of `beside`
/// form a run of `units` units around `extent` inside its part. When
/// `extent` is shorter than `units`, `makes_room` returns false if the
/// part-clipped search window exceeds 128 units.
fn makes_room(
    tables: &mut Tables<'_>,
    extent: ExtentLocator,
    units: u64,
    beside: &[ExtentLocator; BESIDE],
) -> bool {
    let (start, len) = (extent.start_unit(), u64::from(extent.len_units()));
    if len >= units {
        return true;
    }
    let extents = tables.extents();
    let (part_low, part_high) = extents.part_of(start);
    let reach = units - len;
    let low = start.saturating_sub(reach).max(part_low);
    let high = (start + len + reach).min(part_high);
    if high - low < units || high - low > 128 {
        return false;
    }
    let mut free = extents.free_in(low, (high - low) as u32);
    for held in beside.iter().chain([&extent]) {
        let from = held.start_unit().max(low);
        let to = (held.start_unit() + u64::from(held.len_units())).min(high);
        for unit in from..to {
            free |= 1 << (unit - low);
        }
    }
    let (mut left, mut right) = (start - low, start - low);
    while left > 0 && free >> (left - 1) & 1 == 1 {
        left -= 1;
    }
    while right < high - low && free >> right & 1 == 1 {
        right += 1;
    }
    right - left >= units
}

#[derive(Clone, Copy)]
struct Newest<'a> {
    steps: &'a [AtomicU64],
    sweep: &'a SweepWords,
    kept: u64,
    spared: u64,
    clock: u64,
    /// The members beyond the horizon were inserted at the publications ahead of this one; none at zero.
    aged: u64,
    /// The oldest member that a commit refused, or [`NO_HAND_BACK`].
    refused: u64,
}

impl<'a> Newest<'a> {
    fn of(live: &'a Pool, domain: &Domain, kept: u32, sweep: &'a SweepWords) -> Self {
        let clock = live.insert_step.load(Ordering::Relaxed);
        let spared = kept.max(domain.members / NEWEST_SHARE);
        let loaded = sweep.loaded.load(Ordering::Relaxed);
        Self {
            steps: live.steps(),
            sweep,
            kept: clock.saturating_sub(u64::from(kept)),
            spared: clock.saturating_sub(u64::from(spared)).max(loaded),
            clock,
            aged: 0,
            refused: NO_HAND_BACK,
        }
    }

    /// `self` with the members of a step below `aged` beyond the horizon and the oldest member that a commit
    /// `refused`.
    fn within(self, aged: u64, refused: u64) -> Self {
        Self {
            aged,
            refused,
            ..self
        }
    }

    /// Whether `member` lies beyond the horizon. A member outside the membership has a step of zero and does not.
    #[inline(always)]
    fn beyond(self, member: u32) -> bool {
        (1..self.aged).contains(&self.step(member))
    }

    #[inline(always)]
    fn step(self, member: u32) -> u64 {
        self.steps[member as usize].load(Ordering::Relaxed)
    }

    #[inline(always)]
    fn above(self, domain: &Domain, member: u32, floor: u64) -> bool {
        member != domain.tail
            && (member == domain.head || self.step(member).wrapping_sub(1) >= floor)
    }

    #[inline(always)]
    fn keeps(self, domain: &Domain, member: u32) -> bool {
        self.above(domain, member, self.kept)
    }

    #[inline(always)]
    fn spares(self, domain: &Domain, member: u32) -> bool {
        self.above(domain, member, self.spared)
    }

    #[inline(always)]
    fn turns(self, domain: &Domain, member: u32) -> bool {
        let sweep = self.sweep.read();
        let spent = u64::from(sweep.victims) >= VICTIMS_A_MEMBER * u64::from(domain.members);
        self.spares(domain, member)
            || (spent && member != domain.tail && self.step(member) > sweep.start)
    }

    #[inline(always)]
    fn counts(self, domain: &Domain, victim: AllocationId) -> bool {
        let member = victim.slot().0 as u32;
        member != domain.tail && self.step(member) > self.sweep.read().start
    }

    fn restart(self, queue: &mut Queue<'_>) -> u32 {
        let begun = Sweep {
            start: self.clock,
            victims: 0,
        };
        self.sweep.write(begun);
        queue.return_to_tail()
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) struct Sweep {
    pub(crate) start: u64,
    pub(crate) victims: u32,
}

#[derive(Debug)]
pub(super) struct SweepWords {
    start: AtomicU64,
    victims: std::sync::atomic::AtomicU32,
    loaded: AtomicU64,
    /// The state of a walk that its visits ended: the read residents it
    /// passed in a row, at most [`READ_ROW`], in bits 40 through 47 and the
    /// member it stopped at in bits 8 through 39. A walk that stopped at its
    /// caller's bound on members sets bit 4 and leaves its count of whole
    /// passes in bits 2 and 3, `moved` in bit 1 and `whole` in bit 0. Or
    /// [`NO_ROUND`].
    carried: AtomicU64,
}

impl SweepWords {
    pub(super) const fn none() -> Self {
        Self {
            start: AtomicU64::new(0),
            victims: std::sync::atomic::AtomicU32::new(0),
            loaded: AtomicU64::new(0),
            carried: AtomicU64::new(NO_ROUND),
        }
    }

    fn carry(&self, at: u32, pass: Option<(bool, usize, bool)>, read: usize) {
        let state = pass.map_or(0, |(whole, wholes, moved)| {
            1 << 4 | (wholes as u64) << 2 | u64::from(moved) << 1 | u64::from(whole)
        });
        let read = read.min(READ_ROW) as u64;
        self.carried
            .store(read << 40 | u64::from(at) << 8 | state, Ordering::Relaxed);
    }

    /// `at` identifies the member the hand names when the walk resumes. The
    /// answer is the pass's state, where the walk left it, and the read
    /// residents of the row.
    fn resume(&self, at: u32) -> (Option<(bool, usize, bool)>, usize) {
        let carried = self.carried.load(Ordering::Relaxed);
        if carried == NO_ROUND {
            return (None, 0);
        }
        self.carried.store(NO_ROUND, Ordering::Relaxed);
        let state = (
            carried & 1 != 0,
            (carried >> 2 & 3) as usize,
            carried & 2 != 0,
        );
        match carried >> 8 & u64::from(u32::MAX) == u64::from(at) {
            true => (
                (carried & 1 << 4 != 0).then_some(state),
                (carried >> 40) as usize,
            ),
            false => (None, 0),
        }
    }

    fn read(&self) -> Sweep {
        Sweep {
            start: self.start.load(Ordering::Relaxed),
            victims: self.victims.load(Ordering::Relaxed),
        }
    }

    fn write(&self, sweep: Sweep) {
        self.start.store(sweep.start, Ordering::Relaxed);
        self.victims.store(sweep.victims, Ordering::Relaxed);
    }

    fn count(&self) {
        let victims = self.victims.load(Ordering::Relaxed).saturating_add(1);
        self.victims.store(victims, Ordering::Relaxed);
    }
}

impl<P: Platform> Storage<P> {
    /// Leaves the selection to the hand, as a start does, until enough hits come again.
    #[cfg(test)]
    pub(crate) fn forget_hits(&self) {
        self.maintain.horizon.forget();
    }

    pub(crate) fn sweep(&self) -> Sweep {
        self.maintain.sweep.read()
    }

    pub(crate) fn resume_sweep(&self, sweep: Sweep) {
        self.maintain.sweep.write(sweep);
    }

    /// The hand and the horizon begin behind a warm load that ended with the insertion clock at `clock` and restored
    /// `members`.
    pub(crate) fn sweep_behind_load(&self, clock: u64, members: u64) {
        self.maintain.horizon.load(clock - members, clock);
        self.maintain.sweep.loaded.store(clock, Ordering::Relaxed);
        self.resume_sweep(Sweep {
            start: clock,
            victims: 0,
        });
    }
}

fn tag(tables: &Tables<'_>, member: u32) -> u64 {
    match member {
        POLICY_NONE => NO_ROUND,
        member => tables.owner(member as usize).record_tag(),
    }
}

const NO_ROUND: u64 = u64::MAX;

#[derive(Debug)]
pub(super) struct AllowanceRound {
    room: AtomicU64,
    at: AtomicU64,
    rest: AtomicUsize,
}

impl AllowanceRound {
    pub(super) const fn none() -> Self {
        Self {
            room: AtomicU64::new(NO_ROUND),
            at: AtomicU64::new(NO_ROUND),
            rest: AtomicUsize::new(0),
        }
    }

    fn refused(&self, room: Option<u64>) -> Option<u64> {
        let held = self.room.load(Ordering::Relaxed);
        room.filter(|&room| held != NO_ROUND && 0 < room && room <= held)
            .map(|_| held)
    }

    fn store(&self, room: u64, at: u64, rest: usize) {
        self.room.store(room, Ordering::Relaxed);
        self.at.store(at, Ordering::Relaxed);
        self.rest.store(rest, Ordering::Relaxed);
    }

    pub(super) fn end(&self) {
        self.room.store(NO_ROUND, Ordering::Relaxed);
        self.rest.store(0, Ordering::Relaxed);
    }

    #[cfg(test)]
    pub(super) fn whole(&self) -> Option<u64> {
        let room = self.room.load(Ordering::Relaxed);
        (room != NO_ROUND && self.rest.load(Ordering::Relaxed) == 0).then_some(room)
    }
}

/// What one walk did: the candidate's slot, incarnation and the hand's new
/// position, if it found one, and its counts and flags, which [`select`]
/// merges into the step's report.
#[derive(Default)]
struct Walked {
    found: Option<(usize, u32, u32)>,
    /// `found` is the last read resident of a whole row, whose mark the walk cleared.
    read: bool,
    visited: usize,
    held: usize,
    unpublished: usize,
    detached_seen: usize,
    newest: usize,
    budget_exhausted: bool,
    passes_spent: bool,
}

/// The SIEVE walk over the domain for at most `visits` visits, the
/// number the allowance funds; the caller debits the visits made as one
/// total when the walk ends.
///
/// A walk saves its row when `visited == visits` and `at != POLICY_NONE`, and
/// a bounded one its pass beside it; `carried` and `read` hold what was saved
/// at the hand's member.
///
/// The walk clears the mark of each read resident it passes and counts them
/// in `read`. It takes the `row`th, or behind it the first one that
/// [`Newest::keeps`] does not name. `row` is `usize::MAX` for a walk that passes
/// every read resident.
#[inline(never)]
fn walk(
    mut queue: Queue<'_>,
    records: &[Record],
    (visits, ordered, bounded): (usize, bool, bool),
    (newest, carried): (Newest<'_>, Option<(bool, usize, bool)>),
    (mut read, row, aged): (usize, usize, bool),
) -> Walked {
    let mut at = queue.start();
    let mut walked = Walked::default();
    let fresh = (at == queue.tail(), 0, false);
    let (mut whole, mut wholes, mut moved) = carried.unwrap_or(fresh);
    let mut visited = 0;
    while at != POLICY_NONE {
        if visited == visits {
            walked.budget_exhausted = true;
            let pass = bounded.then_some((whole, wholes, moved));
            newest.sweep.carry(at, pass, read);
            break;
        }
        visited += 1;
        let slot = at as usize;
        let record = &records[slot];
        let current = record.ident.load(Ordering::Relaxed) & read_bits(ordered);
        let newer = record.prev();
        let mut turned = false;
        match visit(current) {
            Visit::Kept(Kept::Detach) => {
                queue.detach(slot);
                probe::event(Event::Detached { slot });
                walked.detached_seen += 1;
                if queue.members_len() == 0 {
                    at = POLICY_NONE;
                    break;
                }
                at = newer;
            }
            Visit::Kept(Kept::Retain(Retained::Unpublished)) => {
                walked.unpublished += 1;
                at = newer;
            }
            Visit::Kept(Kept::Retain(Retained::Held)) => {
                walked.held += 1;
                at = newer;
                while at != POLICY_NONE && visited < visits {
                    let record = &records[at as usize];
                    let current = record.ident.load(Ordering::Relaxed);
                    if current & (ABANDONED | RESERVED | WRITE_MARKS | STATE)
                        != SlotState::Resident.bits()
                        || word::refs(current) < 2
                    {
                        break;
                    }
                    visited += 1;
                    walked.held += 1;
                    at = record.prev();
                }
            }
            Visit::Clear => {
                record.ident.fetch_and(!VISITED, Ordering::Relaxed);
                read += 1;
                let old = aged && newest.beyond(at);
                if (old || read >= row) && !newest.keeps(queue.domain(), at) {
                    queue.set_hand(newer);
                    walked.found = Some((slot, word::incarnation(current), newer));
                    walked.read = true;
                    walked.visited = visited;
                    return walked;
                }
                moved = true;
                at = newer;
                while !aged && at != POLICY_NONE && visited < visits && read + 1 < row {
                    let record = &records[at as usize];
                    let current = record.ident.load(Ordering::Relaxed);
                    if !clearable(current) {
                        break;
                    }
                    visited += 1;
                    read += 1;
                    record.ident.fetch_and(!VISITED, Ordering::Relaxed);
                    at = record.prev();
                }
            }
            Visit::Candidate(_) if newest.turns(queue.domain(), at) => {
                walked.newest += 1;
                moved |= !newest.spares(queue.domain(), at);
                turned = true;
            }
            Visit::Candidate(incarnation) => {
                queue.set_hand(newer);
                walked.found = Some((slot, incarnation, newer));
                walked.visited = visited;
                return walked;
            }
        }
        if turned || at == POLICY_NONE {
            wholes += usize::from(whole);
            at = newest.restart(&mut queue);
            if whole && (!moved || wholes == 2) {
                walked.passes_spent = true;
                break;
            }
            (whole, moved) = (true, false);
        }
    }
    queue.set_hand(at);
    walked.visited = visited;
    walked
}

/// The prefetches prepare cache lines for work after the selection hold: `victim`'s record for its retirement stamp, its words of the retired and waiting sets, metadata hinted by [`Pool::prefetch_retirement`], and, when `victim` has a tail-side neighbour, that neighbour's record for the unlink's `prev` update. When `next != POLICY_NONE`, they also prepare `next`'s record for the next selection and its policy `next` link, which the unlink updates when `next` is `victim`'s head-side neighbour. Reading `tables.policy_next[victim]` under the selection hold identifies the tail-side neighbour; the remaining prefetches only form addresses.
///
/// The hints sit between two gate exchanges. On a core whose locked instructions wait for older software prefetches, such as AMD Zen 4, the shard gate's exchange waits for them. Each line would otherwise miss after that exchange, behind a later locked instruction of the commit, the retirement, the slot's return or the next selection; requested here, the one wait covers them together with the bucket the commit's walk reads first.
#[inline(always)]
fn prefetch_after_selection(tables: &Tables<'_>, live: &Pool, victim: usize, next: u32) {
    prefetch_retirement_lines(tables, live, victim);
    hint(std::ptr::from_ref(&tables.waiting[victim / 64]).cast());
    live.prefetch_retirement(victim);
    let older = tables.policy_next[victim];
    if older != POLICY_NONE {
        hint(std::ptr::from_ref(&live.records()[older as usize]).cast());
    }
    if next == POLICY_NONE {
        return;
    }
    let next = next as usize;
    hint(std::ptr::from_ref(&tables.policy_next[next]).cast());
    hint_read(std::ptr::from_ref(&live.records()[next]).cast());
}

impl<P: Platform> Storage<P> {
    /// `candidates_fit` follows at most `PREVIEW_LINKS` links and examines up to `most` candidates for which `Newest::turns` is false. At `POLICY_NONE` or a candidate for which `Newest::turns` is true, the scan restarts at the tail on the first encounter and stops on the second.
    pub(super) fn candidates_fit(
        &self,
        tables: &mut Tables<'_>,
        units: u64,
        most: u8,
        from: u64,
    ) -> Preview {
        let mut preview = Preview {
            fit: 0,
            first: POLICY_NONE,
            next: NO_ROUND,
        };
        let Some(live) = self.live_pool() else {
            return preview;
        };
        let limit = self.maintain.kept_limit.load(Ordering::Relaxed);
        let kept = tables.domain.bound_since.clamp(1, limit.max(1));
        let newest = Newest::of(live, tables.domain, kept, &self.maintain.sweep);
        let records = live.records();
        let domain = *tables.domain;
        let resumed = standing(records, from);
        let mut at = match (resumed, domain.hand) {
            (Some(member), _) => member,
            (None, POLICY_NONE) => domain.tail,
            (None, hand) => hand,
        };
        let mut examined = [ExtentLocator::from_bits(0); BESIDE];
        let (mut seen, mut turned) = (0, false);
        for _ in 0..PREVIEW_LINKS {
            if seen == usize::from(most).min(BESIDE) || (at == POLICY_NONE && turned) {
                break;
            }
            if at == POLICY_NONE {
                (turned, at) = (true, domain.tail);
                continue;
            }
            let record = &records[at as usize];
            if matches!(
                visit(record.ident.load(Ordering::Relaxed)),
                Visit::Candidate(_)
            ) {
                if newest.turns(&domain, at) {
                    if turned {
                        break;
                    }
                    (turned, at) = (true, domain.tail);
                    continue;
                }
                if resumed.is_some() && preview.first == POLICY_NONE {
                    preview.first = at;
                }
                match tables.held(at as usize) {
                    Held::Direct(extent) => examined[seen] = extent,
                    Held::Sequence { .. } => {
                        let held = u64::from(tables.held_units(at as usize));
                        preview.fit += u8::from(held >= units);
                    }
                }
                seen += 1;
            }
            at = record.prev();
        }
        for extent in examined {
            let room = extent.len_units() > 0 && makes_room(tables, extent, units, &examined);
            preview.fit += u8::from(room);
        }
        if let Some(record) = records.get(at as usize) {
            let incarnation = word::incarnation(record.ident.load(Ordering::Relaxed));
            preview.next = u64::from(at) << 32 | u64::from(incarnation);
        }
        preview
    }

    /// Asks the cache for the record of the member after `ahead`, the member
    /// the hand names, which the next selection reads when it passes `ahead`,
    /// as it does when `ahead` keeps a hit; and for the base bucket of
    /// `ahead` itself, which the next commit walks first when `ahead` is the
    /// next victim, beside the lines its retirement touches: the hold that
    /// chooses it copies its key, session and version from three of them.
    ///
    /// `ahead`'s record was hinted under the selection hold, so by the end of
    /// the step its line is usually cached. Its `prev` link and its
    /// fingerprint are read here, without the gate, only to form addresses:
    /// a link a concurrent hold has since moved names another line to hint,
    /// and a fingerprint a retirement has since stamped routes to another
    /// bucket, never a decision. The hints are issued after the step's last
    /// gate exchange.
    #[inline(always)]
    pub(super) fn prefetch_past_hand(&self, live: &Pool, ahead: u32) {
        let records = live.records();
        if let Some(record) = records.get(ahead as usize) {
            let after = record.prev();
            if after != POLICY_NONE {
                hint_read(records.as_ptr().wrapping_add(after as usize).cast());
            }
            self.prefetch_bucket(record.fingerprint_hint(), false);
            live.prefetch_retirement(ahead as usize);
        }
    }
}

/// Asks the cache for the lines `victim`'s retirement touches after the
/// shard gate: its record, whose fingerprint takes the stamp and whose word
/// and locator the retirement reads, and its retired-bitmap word. Only
/// addresses are formed; nothing is read. Shared by eviction's selection and
/// the expiry sweep, each hinting its own further lines.
#[inline(always)]
pub(super) fn prefetch_retirement_lines(tables: &Tables<'_>, live: &Pool, victim: usize) {
    hint(std::ptr::from_ref(&live.records()[victim]).cast());
    hint(std::ptr::from_ref(&tables.retired[victim / 64]).cast());
}

/// The visits `budget` funds while keeping `reserve` for the commit. The
/// caller ensures `reserve <= budget.remaining()` and calls this after its
/// own debits, since a debit after the call would spend into `reserve`.
pub(super) fn funded_visits(budget: &WorkBudget, reserve: usize) -> usize {
    (budget.remaining() - reserve) / SELECT_PER_VISIT
}

/// Debits `visits` visit bundles; the caller bounded its visits by the
/// allowance, so every debit succeeds. Each visit is observed as one load.
pub(super) fn pay_visits(budget: &mut WorkBudget, visits: usize) {
    let paid = budget
        .debit_n(WorkKind::Visit, VISIT_VISITS * visits)
        .and_then(|()| budget.debit_n(WorkKind::Comparison, VISIT_VALIDATIONS * visits))
        .and_then(|()| budget.debit_n(WorkKind::Update, VISIT_UPDATES * visits));
    debug_assert!(paid.is_ok(), "visits were bounded by the allowance");
    probe::note_n(Primitive::Load, visits);
}

/// `read_bits` masks a member's word for a visit. On an ordered volume the mask clears the visited bit, so the
/// visit treats a read member as a candidate and victims leave in queue order.
#[inline(always)]
fn read_bits(ordered: bool) -> u64 {
    if ordered { !VISITED } else { u64::MAX }
}

#[inline(always)]
fn visit(current: u64) -> Visit {
    if current & (ABANDONED | RESERVED | WRITE_MARKS | STATE) == SlotState::Resident.bits() {
        return match word::refs(current) {
            0 => Visit::Kept(Kept::Retain(Retained::Unpublished)),
            1 if current & VISITED != 0 => Visit::Clear,
            1 => Visit::Candidate(word::incarnation(current)),
            _ => Visit::Kept(Kept::Retain(Retained::Held)),
        };
    }
    // Decoded in every build, so a malformed word or an unknown state
    // panics under the gate the caller holds and poisons it.
    let state = word::state(current);
    debug_assert_eq!(state, SlotState::Resident, "a linked slot not resident");
    if let Some(kept) = retention(current) {
        return Visit::Kept(kept);
    }
    if current & VISITED != 0 {
        Visit::Clear
    } else {
        Visit::Candidate(word::incarnation(current))
    }
}

#[inline(always)]
fn clearable(current: u64) -> bool {
    let set = SlotState::Resident.bits() | VISITED;
    current & (ABANDONED | VISITED | RESERVED | WRITE_MARKS | STATE) == set
        && word::refs(current) == 1
}

#[inline(always)]
fn candidate(current: u64) -> bool {
    current & (ABANDONED | VISITED | RESERVED | WRITE_MARKS | STATE) == SlotState::Resident.bits()
        && word::refs(current) == 1
}

/// The first three steps of a visit to a resident whose word is `current`,
/// shared with the expiry sweep: a parked retirement of the current
/// incarnation detaches, and a zero count or a lease retains; `None` leaves
/// the decision to the caller's own test.
#[inline(always)]
pub(super) fn retention(current: u64) -> Option<Kept> {
    if current & ABANDONED != 0 {
        return Some(Kept::Detach);
    }
    match word::refs(current) {
        0 => Some(Kept::Retain(Retained::Unpublished)),
        1 => None,
        _ => Some(Kept::Retain(Retained::Held)),
    }
}

fn settle_expired(tables: &mut Tables<'_>, live: &Pool, slot: usize, slot_word: u64) -> bool {
    if word::state(slot_word) == SlotState::Resident {
        let id = AllocationId::new(SlotIndex(slot), word::incarnation(slot_word));
        let counted = (slot_word & ANCHORED != 0)
            .then(|| epoch_of(tables.journal().position(slot)))
            .flatten();
        return retire_held(
            live,
            tables,
            id,
            Owned::Resident,
            0,
            Departure::Expired,
            counted,
        );
    }
    let units = tables.held_units(slot);
    if !tables.is_apart(slot) && tables.apart_fits(u64::from(units), live.image.apart_limit) {
        tables.uncharge(slot, units, false);
        tables.charge_apart(slot, units);
    }
    false
}

/// Applies the volume's pending mark, if any, under the gate the caller holds,
/// and returns whether it was stale.
#[inline(always)]
fn apply_mark(tables: &mut Tables<'_>, live: &Pool) -> bool {
    let expired = live.pending_mark().names_expiry();
    let Some((slot, incarnation)) = live.pending_mark().take() else {
        return false;
    };
    let slot_word = live.records()[slot].ident.load(Ordering::Relaxed);
    let current = word::incarnation(word::checked(slot_word)) == incarnation
        && matches!(
            word::state(slot_word),
            SlotState::Resident | SlotState::Retired
        );
    if !current {
        probe::event(Event::StaleMark { slot });
        return true;
    }
    if expired && settle_expired(tables, live, slot, slot_word) {
        return false;
    }
    // The victim's own retirement set the anchored bit before the mark was
    // recorded, and only a holder of this gate clears it. Once service
    // released the anchor while rights remain and the journal block does
    // not hold the slot, the extent is held by those rights, not in flight:
    // the mark only detaches. Released with no right left, the slot is held
    // only for its journal block, and its eviction is in flight as the
    // gate-recorded one is; a zero count is final, since no retain lands on
    // zero. Released with its block still unwritten, the slot is in flight
    // too, as service leaves a gate-recorded one, so it is still counted
    // when its last right goes. A closed storage's next service call
    // returns or uncounts it.
    let in_flight = slot_word & ANCHORED != 0
        || word::refs(slot_word) == 0
        || !reusable(
            0,
            tables.journal().position(slot),
            live.journal_words().prefix.load(Ordering::Acquire),
            false,
        );
    let units = tables.held_units(slot);
    let mut queue = tables.queue();
    let detached = if in_flight && slot_word & EVICTED == 0 {
        queue.mark_evicted(slot, units)
    } else {
        queue.detach(slot)
    };
    if detached {
        probe::event(Event::Detached { slot });
    }
    false
}
