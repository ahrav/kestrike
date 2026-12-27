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
//! 4. a set visited bit is cleared with one `fetch_and`, which changes no
//!    other bit of the word, and the hand moves on;
//! 5. otherwise the member is unflagged and `refs == 1`, the
//!    index's anchor alone: the candidate. Its fingerprint word is copied
//!    from its record; `bind` wrote it before the slot became resident. A
//!    retirement may already have stamped its era over the fingerprint, and
//!    a removal routed from the era ends `Absent`. Its `AllocationId` is
//!    built from the slot and the word's incarnation, and the hand rests on
//!    its head-side neighbour.
//!
//! Retained members keep their visited bit and their place. A word with a
//! reserved bit set panics under the gate and poisons it. A pass is the
//! domain's member count once the pending mark is applied, in visits. A
//! second pass runs only if the first cleared a visited bit, since
//! a pass that cleared nothing cannot yield a candidate from the same state;
//! after the passes the call reports `blocked_by_readers_or_io`, as it does
//! when the domain has no member, the volume's free units sit at or below
//! the clean reserve `R` plus the escrow `U` of units promised to builders,
//! and some detached extent waits for readers.
//!
//! Commit. After the pool gate is released, exact removal of the copied
//! identity under the shard gate, routed from the copied fingerprint without
//! a hash pass, refusing a victim whose fingerprint has a current,
//! undeparted replacement attempt (`Replacing`, attempt intact, incumbent
//! visible). A stale identity is `Absent`; a busy shard gate is `Contended`
//! and a poisoned one `Poisoned`, the candidate staying linked with the
//! hand past it;
//! `Corrupt` poisons the shard gate.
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
//! Budget. Selection spends only what the call's allowance leaves above
//! [`Storage::commit_bundle`], which prepays the commit (hash, gate tries,
//! the chain walk's bound, the fill-table scan) and the final mark try, so a
//! chosen commit is never refused for budget. [`SELECT_MIN`] plus that
//! bundle is the least allowance that makes one decision; less does nothing
//! beyond the refusal.
//!
//! Run prototypes. A thread may ask the eviction steps it runs for one of two prototypes through
//! [`RUN_MODE`]; the steps of every other thread select as above. Both act only in a step whose hold
//! reads KEPT-RUN short, `longest_run + in_flight_units < kept_run`, and each waits for the return
//! of the victim it took before it takes another, while no other headroom measure reads short.
//! Mode 1, the run selection: the first SIEVE candidate from the hand, within [`RUN_WINDOW`] members
//! a step and the funded visits, whose return leaves a free run of the kept run's units, its own
//! and the free units beside its extent. A pass over the members that finds none takes the first
//! member read since the hand passed whose return does, and a pass that finds neither leaves the
//! steps to SIEVE beside the next pass. Mode 2, the neighbour selection: the resident beside the
//! lowest of the longest free runs, an unread one ahead of a read one and the shorter extent
//! between two alike. It finds the neighbours by a pass over every slot's record, unbounded work
//! under the pool gate that stands in for a table from a unit to the slot that holds it, so it
//! measures a policy and is no mechanism to run. Neither prototype clears a visited bit, detaches
//! a member or moves the hand, and each victim's charge fits the retired allowance.
//!
//! Gate topology: selection releases the pool gate before the commit takes
//! the shard gate, and the commit makes one nonblocking pool-gate try under
//! the shard gate only when an in-flight pass needs the member's entry or a
//! required suffix its identity, a failed try refusing the commit; every
//! acquisition is one nonblocking try, and nothing waits under the pool gate.

use std::sync::atomic::{AtomicU64, AtomicUsize, Ordering};

use super::allocation::{AllocationId, Departure, Owned, RetireOutcome, retire_held};
use super::budget::{BudgetExhausted, WorkBudget, WorkKind};
use super::gate::GateError;
use super::os::Platform;
use super::owner::{Pool, Storage};
use super::policy::{MARK_EXPIRED, MARK_NONE, POLICY_NONE, PendingMark, PolicySlot, Queue};
use super::prefetch::{hint, hint_read};
use super::probe::{self, Event, Primitive};
use super::recovery::{epoch_of, reusable};
use super::remove::RemoveError;
use super::slot::Record;
use super::tables::{SlotIndex, SlotState, Tables};
use super::word::{self, ABANDONED, ANCHORED, RESERVED, STATE, VISITED, WRITE_MARKS};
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

/// The selection part of the least allowance that makes one decision.
pub(crate) const SELECT_MIN: usize = SELECT_CONTROLS + SELECT_PER_VISIT;

/// The final mark try: one gate attempt and one update.
const MARK_TRY: usize = 2;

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
    /// Selection stopped because its allowance ended.
    pub budget_exhausted: bool,
    /// The step found candidates during one pass over the domain's members,
    /// and each candidate's charge exceeded the room the retired allowance
    /// `T` leaves. `commit` is `None` and the hand rests on the first such
    /// candidate.
    pub beyond_allowance: bool,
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
    pub(crate) fn evict_step(
        &self,
        budget: &mut WorkBudget,
        admit: impl FnOnce(&mut Tables<'_>, &mut WorkBudget) -> bool,
    ) -> Result<EvictReport, EvictError> {
        let live = self.live_pool().ok_or(EvictError::TornDown)?;
        let reserve = self.commit_bundle();
        budget.preflight(SELECT_MIN + reserve)?;
        let mut report = EvictReport::default();
        let mut ahead = POLICY_NONE;
        let mut behind_refused = None;
        let mut awaiting = None;
        let (mut was_short, mut was_alone) = (false, false);
        let refuse_replacing = true;
        let framed = self.framed_step(live, refuse_replacing, budget, |tables, budget| {
            if !admit(tables, budget) {
                return None;
            }
            let Some(steps) = budget.remaining().checked_sub(reserve) else {
                report.budget_exhausted = true;
                return None;
            };
            let (visits, spare) = (steps / SELECT_PER_VISIT, steps % SELECT_PER_VISIT);
            let round = &self.maintain.allowance;
            // The run prototypes: see the module documentation. While SIEVE's own selection is due beside
            // the run selection's scan, the scan takes half the funded visits, and a step funded for one
            // visit gives it to the two in turn, so neither starves the other.
            let plan = &self.maintain.run;
            let target = live.telemetry().kept_run();
            let mode = RUN_MODE.with(std::cell::Cell::get);
            was_short = tables.longest_free_run() + tables.domain.in_flight_units < target;
            was_alone = was_short && !others_short(tables, live);
            let run_short = mode != 0 && was_short;
            let mut scanned = 0;
            if run_short && mode == 2 {
                let alone = !others_short(tables, live);
                if plan.awaited(tables) > 0 {
                    if alone {
                        return None;
                    }
                } else if let Some((victim, units, run)) = select_beside_run(tables, live) {
                    report.visited += 1;
                    report.units = units;
                    pay_visits(budget, report.visited);
                    awaiting = Some((victim.id, run));
                    return Some(victim);
                }
            } else if run_short {
                let alone = !others_short(tables, live);
                if plan.awaited(tables) >= target {
                    if alone {
                        return None;
                    }
                } else {
                    let scan = if alone && !plan.is_spent() {
                        visits
                    } else if visits >= 2 || plan.turn() {
                        visits.div_ceil(2)
                    } else {
                        0
                    };
                    let choice = if scan == 0 {
                        RunChoice::Spent(0)
                    } else {
                        select_for_run(tables, live, scan, target, plan, &mut report)
                    };
                    match choice {
                        RunChoice::Makes(victim, run) => {
                            pay_visits(budget, report.visited);
                            awaiting = Some((victim.id, run));
                            return Some(victim);
                        }
                        RunChoice::Scanning(members) if alone => {
                            report.visited += members;
                            pay_visits(budget, report.visited);
                            return None;
                        }
                        RunChoice::Scanning(members) | RunChoice::Spent(members) => {
                            scanned = members;
                        }
                    }
                }
            }
            let chosen = select_within_allowance(
                tables,
                live,
                (visits - scanned, spare),
                round,
                &mut report,
                &mut ahead,
            );
            report.visited += scanned;
            pay_visits(budget, report.visited);
            let priced = budget.debit_n(WorkKind::Comparison, PRICE * report.priced);
            debug_assert!(priced.is_ok(), "the pass's visits left a comparison each");
            if report.passed_over > 0 {
                behind_refused = chosen.map(|victim| victim.id);
            }
            chosen
        })?;
        if matches!(framed.commit, Some(Commit::Evicted { .. })) {
            let at = if was_alone {
                0
            } else if was_short {
                2
            } else {
                4
            };
            RUN_COUNTS.with(|counts| {
                let mut all = counts.get();
                all[at] += 1;
                all[at + 1] += report.units as u64;
                counts.set(all);
            });
        }
        if let Some((victim, run)) = awaiting
            && matches!(framed.commit, Some(Commit::Evicted { .. }))
        {
            self.maintain.run.await_return(victim, run);
        }
        if framed
            .commit
            .is_some_and(|commit| !matches!(commit, Commit::Evicted { .. }))
        {
            self.maintain.allowance.end();
        }
        if let Some(victim) = behind_refused
            && !matches!(framed.commit, Some(Commit::Evicted { .. }))
        {
            match self.hand_past(live, victim, budget) {
                Ok(Some(past)) => ahead = past,
                Ok(None) => {}
                Err(error) => report.hand_gate = Some(error),
            }
        }
        self.prefetch_past_hand(live, ahead);
        report.commit = framed.commit;
        report.stale_marks = framed.stale_marks;
        report.mark_pending = framed.mark_pending;
        Ok(report)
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
        refuse_replacing: bool,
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
        if let Some(victim) = &candidate {
            // The commit's walk reads the victim's base bucket first, after
            // the shard gate's exchange; hinted here, from the fingerprint
            // the selection copied, the bucket's lines are in flight across
            // the gate release, the route derivation and the shard gate
            // tries.
            self.prefetch_bucket(victim.fingerprint, true);
        }
        access.release();
        if let Some(victim) = candidate {
            #[cfg(test)]
            if let Some(observe) = OBSERVE_COMMIT.with(std::cell::Cell::get) {
                observe(victim.id, None);
            }
            #[cfg(test)]
            if let Some(interpose) = INTERPOSE_BEFORE_COMMIT.with(std::cell::Cell::take) {
                interpose();
            }
            let commit = self.commit(live, &victim, refuse_replacing, budget);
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
        refuse_replacing: bool,
        budget: &mut WorkBudget,
    ) -> Commit {
        let Victim {
            id: victim,
            fingerprint,
        } = *victim;
        match self.remove_exact(fingerprint, victim, refuse_replacing, COMMIT_TRIES, budget) {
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
            Err(RemoveError::History) => Commit::History,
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
#[inline(always)]
fn select(
    tables: &mut Tables<'_>,
    live: &Pool,
    visits: usize,
    report: &mut EvictReport,
    ahead: &mut u32,
) -> Option<Victim> {
    let at = tables.queue().start();
    if at != POLICY_NONE && visits != 0 {
        let records = live.records();
        let slot = at as usize;
        let record = &records[slot];
        let current = record.ident.load(Ordering::Relaxed);
        let newer = record.prev();
        if candidate(current) {
            let victim = Victim::read(live, slot, word::incarnation(current));
            *ahead = newer;
            tables.queue().set_hand(newer);
            prefetch_after_selection(tables, live, slot, newer);
            report.visited += 1;
            return Some(victim);
        }
        if candidate(current & !VISITED) && visits >= 2 && tables.queue().members_len() >= 2 {
            let next = match newer {
                POLICY_NONE => tables.domain.tail,
                newer => newer,
            } as usize;
            let following = &records[next];
            let after = following.ident.load(Ordering::Relaxed);
            if candidate(after) {
                record.ident.fetch_and(!VISITED, Ordering::Relaxed);
                let rest = following.prev();
                let victim = Victim::read(live, next, word::incarnation(after));
                *ahead = rest;
                tables.queue().set_hand(rest);
                prefetch_after_selection(tables, live, next, rest);
                report.visited += 2;
                report.cleared += 1;
                return Some(victim);
            }
        }
    }
    let walked = walk(tables.queue(), live.records(), visits);
    let kept = walked.held + walked.unpublished + walked.detached_seen;
    report.visited += walked.visited;
    report.cleared += walked.visited - kept - usize::from(walked.found.is_some());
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
/// charge exceeds that room keeps its place and its clear visited bit, and
/// selection continues behind it within `visits`, visiting each other member
/// at most once. The first candidate that fits is the victim, and the hand
/// then rests on the first refused candidate. When the pass ends with every
/// candidate refused, the hand rests there as well and the step reports
/// `beyond_allowance`.
#[inline(always)]
fn select_within_allowance(
    tables: &mut Tables<'_>,
    live: &Pool,
    (visits, spare): (usize, usize),
    round: &AllowanceRound,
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
        let chosen = select(tables, live, visits, report, ahead)?;
        let units = tables.held_units(chosen.id.slot().0);
        if fits(units) {
            report.units = units as usize;
            return Some(chosen);
        }
        let first = chosen.id.slot().0 as u32;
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
                let others = tables.queue().members_len() - 1;
                (Some(first), others, priced(steps), (room, room))
            }
        }
    };
    let pass = pass_behind(tables, live, (rest, funded), (room, held), report);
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

/// Members one run selection examines at most in one step.
pub(crate) const RUN_WINDOW: usize = 64;

thread_local! {
    /// The prototype's switch for the calling thread, which runs its storage's eviction steps: 0 leaves
    /// SIEVE's selection alone, 1 runs the run selection, 2 evicts an address neighbour of the longest
    /// free run. It is 0 on every thread that sets no other value, so a storage keeps SIEVE's selection
    /// unless its thread asks for a prototype.
    pub(crate) static RUN_MODE: std::cell::Cell<u8> = const { std::cell::Cell::new(0) };

    /// Measurement only, for the calling thread: victims and their units, of steps whose hold read
    /// KEPT-RUN short alone, short beside another measure, and met.
    pub(crate) static RUN_COUNTS: std::cell::Cell<[u64; 6]> = const { std::cell::Cell::new([0; 6]) };
}

/// Measurement only: the resident beside the volume's longest free run whose return lengthens it,
/// an unread one ahead of a read one and the shorter extent between two alike, with its units and
/// the run its return leaves. The neighbours are found by a pass over every slot's record, which
/// stands in for a table from a unit to the slot that holds it.
fn select_beside_run(tables: &mut Tables<'_>, live: &Pool) -> Option<(Victim, usize, u64)> {
    let room = room_beside(live.image.retired_limit, tables.domain.retired_units);
    let (low, high) = tables.extents().longest_run_at()?;
    let records = live.records();
    let mut best: Option<(bool, u32, usize, u64)> = None;
    for (slot, record) in records.iter().enumerate() {
        let current = record.ident.load(Ordering::Relaxed);
        let unread = candidate(current);
        if !unread && !clearable(current) {
            continue;
        }
        let super::held::Held::Direct(locator) = tables.held(slot) else {
            continue;
        };
        let (start, units) = (locator.start_unit(), locator.len_units());
        let beside = start + u64::from(units) == low || start == high;
        if !beside || room.is_none_or(|room| u64::from(units) > room) {
            continue;
        }
        let rank = (!unread, units);
        if best.is_none_or(|(read, least, ..)| rank < (read, least)) {
            best = Some((!unread, units, slot, current));
        }
    }
    let (_, units, slot, current) = best?;
    let super::held::Held::Direct(locator) = tables.held(slot) else {
        return None;
    };
    let run = tables.extents().joined_by_release(locator);
    prefetch_after_selection(tables, live, slot, POLICY_NONE);
    let victim = Victim::read(live, slot, word::incarnation(current));
    Some((victim, units as usize, run))
}

/// The run selection's state between steps, outside every mapping and advisory: it decides which
/// member a step examines and whether a step waits, and never what a commit may remove. Written
/// under the pool gate by the one eviction step that runs at a time, and by that step's end.
#[derive(Debug)]
pub(super) struct RunPlan {
    /// The victim whose return the kept run waits for, as `slot << 32 | incarnation`, or
    /// [`NO_ROUND`].
    awaited: AtomicU64,
    /// The free run that victim's return leaves, as the selection read it.
    run: AtomicU64,
    /// The member the next scan examines first, or [`POLICY_NONE`] to start at the hand.
    cursor: AtomicU64,
    /// Members the scans examined since the pass began at the hand.
    scanned: AtomicUsize,
    /// Whether a whole pass found no member whose return makes the run since the last one that
    /// did: SIEVE's own victim then goes beside each scan.
    spent: std::sync::atomic::AtomicBool,
    /// The first member of the pass that was read since the hand last passed and whose return
    /// makes the run, packed as `awaited` is, or [`NO_ROUND`]: the victim of a pass that finds
    /// no unread one.
    read: AtomicU64,
    /// Which of the scan and SIEVE's selection a step funded for one visit runs next.
    turn: std::sync::atomic::AtomicBool,
}

impl RunPlan {
    pub(super) const fn none() -> Self {
        Self {
            awaited: AtomicU64::new(NO_ROUND),
            run: AtomicU64::new(0),
            cursor: AtomicU64::new(POLICY_NONE as u64),
            scanned: AtomicUsize::new(0),
            spent: std::sync::atomic::AtomicBool::new(false),
            read: AtomicU64::new(NO_ROUND),
            turn: std::sync::atomic::AtomicBool::new(false),
        }
    }

    fn is_spent(&self) -> bool {
        self.spent.load(Ordering::Relaxed)
    }

    /// Whether the scan takes this step's one visit; the next such step's goes to SIEVE.
    fn turn(&self) -> bool {
        !self.turn.fetch_xor(true, Ordering::Relaxed)
    }

    /// The free run the awaited victim's return leaves, while its slot still holds the evicted
    /// incarnation resident or retired; zero once the extent returned, which ends the wait.
    fn awaited(&self, tables: &Tables<'_>) -> u64 {
        let packed = self.awaited.load(Ordering::Relaxed);
        if packed == NO_ROUND {
            return 0;
        }
        let (slot, incarnation) = ((packed >> 32) as usize, packed as u32);
        let current = tables.word(slot);
        let pending = word::incarnation(word::checked(current)) == incarnation
            && matches!(
                word::state(current),
                SlotState::Resident | SlotState::Retired
            );
        if pending {
            return self.run.load(Ordering::Relaxed);
        }
        self.awaited.store(NO_ROUND, Ordering::Relaxed);
        0
    }

    /// Records the committed `victim`, whose return leaves a free run of `run` units.
    fn await_return(&self, victim: AllocationId, run: u64) {
        let packed = (victim.slot().0 as u64) << 32 | u64::from(victim.incarnation());
        self.run.store(run, Ordering::Relaxed);
        self.awaited.store(packed, Ordering::Relaxed);
    }
}

/// What one run selection found.
enum RunChoice {
    /// A candidate whose return leaves a free run of the second field's units, the target or more.
    Makes(Victim, u64),
    /// No such candidate among the members examined, the first field; the pass goes on.
    Scanning(usize),
    /// As `Scanning`, with a whole pass over the members behind the last find.
    Spent(usize),
}

/// Whether LOW-UNITS or FREE-SLOTS reads short under the caller's hold, as the headroom predicate
/// reads them; true for a storage without watermarks, whose caller asked for a victim outright.
fn others_short(tables: &mut Tables<'_>, live: &Pool) -> bool {
    let Some(marks) = live.watermarks() else {
        return true;
    };
    let free = tables
        .free_units()
        .saturating_sub(live.telemetry().escrow());
    let domain = *tables.domain;
    free + domain.in_flight_units < marks.low_units
        || tables.state.ledger.free + tables.state.ledger.filling + (domain.in_flight as usize)
            < marks.min_free_slots
}

/// The run selection, for a step whose hold reads KEPT-RUN short: the first SIEVE candidate, from
/// the plan's cursor toward the head, whose extent's return leaves a free run of `target` units,
/// its own units and the free units beside them. It examines at most [`RUN_WINDOW`] members
/// within `visits` and leaves the cursor behind the last one. A candidate is what SIEVE's own
/// visit calls one: unflagged, anchored alone and unread since the hand last passed. The
/// selection clears no visited bit, detaches no member and leaves the hand where it stood, so
/// SIEVE's order over the members it passes is unchanged. The victim's whole charge fits the
/// retired allowance, as [`select_within_allowance`] holds its own.
fn select_for_run(
    tables: &mut Tables<'_>,
    live: &Pool,
    visits: usize,
    target: u64,
    plan: &RunPlan,
    report: &mut EvictReport,
) -> RunChoice {
    let room = room_beside(live.image.retired_limit, tables.domain.retired_units);
    let members = tables.queue().members_len();
    let window = visits.min(RUN_WINDOW).min(members);
    let records = live.records();
    let cursor = plan.cursor.load(Ordering::Relaxed) as u32;
    let resumed = cursor != POLICY_NONE && tables.queue().is_member(cursor as usize);
    let mut at = if resumed {
        cursor
    } else {
        plan.scanned.store(0, Ordering::Relaxed);
        plan.read.store(NO_ROUND, Ordering::Relaxed);
        tables.queue().start()
    };
    let makes = |tables: &mut Tables<'_>, slot: usize| {
        let super::held::Held::Direct(locator) = tables.held(slot) else {
            return None;
        };
        let units = locator.len_units();
        if room.is_none_or(|room| u64::from(units) > room) {
            return None;
        }
        let run = tables.extents().joined_by_release(locator);
        (run >= target).then_some((units, run))
    };
    let found = |tables: &mut Tables<'_>, slot: usize, current: u64, (units, run): (u32, u64)| {
        plan.cursor.store(POLICY_NONE as u64, Ordering::Relaxed);
        plan.spent.store(false, Ordering::Relaxed);
        prefetch_after_selection(tables, live, slot, POLICY_NONE);
        let victim = Victim::read(live, slot, word::incarnation(current));
        (victim, units as usize, run)
    };
    let mut scanned = 0;
    while scanned < window && at != POLICY_NONE {
        scanned += 1;
        let slot = at as usize;
        let record = &records[slot];
        let current = record.ident.load(Ordering::Relaxed);
        at = match record.prev() {
            POLICY_NONE => tables.queue().tail(),
            newer => newer,
        };
        let unread = candidate(current);
        let noted = plan.read.load(Ordering::Relaxed) != NO_ROUND;
        if !unread && (noted || !clearable(current)) {
            continue;
        }
        let Some(made) = makes(tables, slot) else {
            continue;
        };
        if unread {
            let (victim, units, run) = found(tables, slot, current, made);
            report.visited += scanned;
            report.units = units;
            return RunChoice::Makes(victim, run);
        }
        let packed = (slot as u64) << 32 | u64::from(word::incarnation(current));
        plan.read.store(packed, Ordering::Relaxed);
    }
    let pass = plan.scanned.load(Ordering::Relaxed) + scanned;
    if pass >= members {
        // The pass found no unread member whose return makes the run: the first read one it noted
        // goes, while its slot still holds that incarnation with no lease and its return still
        // makes the run.
        let packed = plan.read.swap(NO_ROUND, Ordering::Relaxed);
        let (slot, incarnation) = ((packed >> 32) as usize, packed as u32);
        if packed != NO_ROUND {
            let current = records[slot].ident.load(Ordering::Relaxed);
            let stands = (candidate(current) || clearable(current))
                && word::incarnation(current) == incarnation;
            if let Some(made) = stands.then(|| makes(tables, slot)).flatten() {
                let (victim, units, run) = found(tables, slot, current, made);
                report.visited += scanned;
                report.units = units;
                return RunChoice::Makes(victim, run);
            }
        }
        plan.cursor.store(POLICY_NONE as u64, Ordering::Relaxed);
        plan.spent.store(true, Ordering::Relaxed);
        return RunChoice::Spent(scanned);
    }
    plan.cursor.store(u64::from(at), Ordering::Relaxed);
    plan.scanned.store(pass, Ordering::Relaxed);
    if plan.spent.load(Ordering::Relaxed) {
        RunChoice::Spent(scanned)
    } else {
        RunChoice::Scanning(scanned)
    }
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
    (rest, visits): (usize, usize),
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
        let current = record.ident.load(Ordering::Relaxed);
        let newer = record.prev();
        let turns = at == tables.domain.covered || newer == POLICY_NONE;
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
    report.visited += visited;
    pass.victim = pass.victim.or(marked);
    pass
}

fn room_beside(limit: u64, retired: u64) -> Option<u64> {
    let spare = u64::from(retired > 0);
    limit
        .checked_sub(retired)
        .and_then(|room| room.checked_sub(spare))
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
    visited: usize,
    held: usize,
    unpublished: usize,
    detached_seen: usize,
    budget_exhausted: bool,
    passes_spent: bool,
}

/// The SIEVE walk over the domain for at most `visits` visits, the
/// number the allowance funds; the caller debits the visits made as one
/// total when the walk ends.
#[inline(never)]
fn walk(mut queue: Queue<'_>, records: &[Record], visits: usize) -> Walked {
    let pass = queue.members_len();
    let mut at = queue.start();
    let mut walked = Walked::default();
    // Each visit retains or detaches its member, a `Kept` outcome counted by
    // `kept`, clears its visited bit, or chooses it and ends the walk. So a
    // full pass cleared a bit exactly when fewer than `pass` of its visits
    // were `Kept`, and the walk's clears are its visits less its `Kept`
    // visits and its candidate.
    let kept = |walked: &Walked| walked.held + walked.unpublished + walked.detached_seen;
    let (mut pass_end, mut pass_kept, mut second) = (pass, 0, false);
    let mut visited = 0;
    while at != POLICY_NONE {
        if visited == visits {
            walked.budget_exhausted = true;
            break;
        }
        visited += 1;
        let slot = at as usize;
        let record = &records[slot];
        let current = record.ident.load(Ordering::Relaxed);
        let newer = record.prev();
        let next = match newer {
            POLICY_NONE => queue.tail(),
            newer => newer,
        };
        match visit(current) {
            Visit::Kept(Kept::Detach) => {
                queue.detach(slot);
                probe::event(Event::Detached { slot });
                walked.detached_seen += 1;
                at = if queue.members_len() == 0 {
                    POLICY_NONE
                } else {
                    next
                };
            }
            Visit::Kept(Kept::Retain(Retained::Unpublished)) => {
                walked.unpublished += 1;
                at = next;
            }
            Visit::Kept(Kept::Retain(Retained::Held)) => {
                at = next;
                let stop = visits.min(pass_end);
                let mut held = 1;
                while visited < stop {
                    let record = &records[at as usize];
                    let current = record.ident.load(Ordering::Relaxed);
                    if current & (ABANDONED | RESERVED | WRITE_MARKS | STATE)
                        != SlotState::Resident.bits()
                        || word::refs(current) < 2
                    {
                        break;
                    }
                    let newer = record.prev();
                    visited += 1;
                    held += 1;
                    at = match newer {
                        POLICY_NONE => queue.tail(),
                        newer => newer,
                    };
                }
                walked.held += held;
            }
            Visit::Clear => {
                record.ident.fetch_and(!VISITED, Ordering::Relaxed);
                at = next;
                let stop = visits.min(pass_end);
                while visited < stop {
                    let record = &records[at as usize];
                    let current = record.ident.load(Ordering::Relaxed);
                    if !clearable(current) {
                        break;
                    }
                    let newer = record.prev();
                    visited += 1;
                    record.ident.fetch_and(!VISITED, Ordering::Relaxed);
                    at = match newer {
                        POLICY_NONE => queue.tail(),
                        newer => newer,
                    };
                }
            }
            Visit::Candidate(incarnation) => {
                queue.set_hand(newer);
                walked.found = Some((slot, incarnation, newer));
                walked.visited = visited;
                return walked;
            }
        }
        if visited == pass_end {
            let kept_now = kept(&walked);
            if second || kept_now - pass_kept == pass {
                walked.passes_spent = true;
                break;
            }
            (pass_end, pass_kept, second) = (pass_end + pass, kept_now, true);
        }
    }
    queue.set_hand(at);
    walked.visited = visited;
    walked
}

/// The prefetches prepare cache lines for work after the selection hold: `victim`'s record for its retirement stamp, its retired-bitmap word, metadata hinted by [`Pool::prefetch_retirement`], and, when `victim` has a tail-side neighbour, that neighbour's record for the unlink's `prev` update. When `next != POLICY_NONE`, they also prepare `next`'s record for the next selection and its policy `next` link, which the unlink updates when `next` is `victim`'s head-side neighbour. Reading `tables.policy_next[victim]` under the selection hold identifies the tail-side neighbour; the remaining prefetches only form addresses.
///
/// The hints sit between two gate exchanges. On a core whose locked instructions wait for older software prefetches, such as AMD Zen 4, the shard gate's exchange waits for them. Each line would otherwise miss after that exchange, behind a later locked instruction of the commit, the retirement, the slot's return or the next selection; requested here, the one wait covers them together with the bucket the commit's walk reads first.
#[inline(always)]
fn prefetch_after_selection(tables: &Tables<'_>, live: &Pool, victim: usize, next: u32) {
    prefetch_retirement_lines(tables, live, victim);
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
    /// Asks the cache for the record of the member after `ahead`, the member
    /// the hand names, which the next selection reads when it passes `ahead`,
    /// as it does when `ahead` keeps a hit; and for the base bucket of
    /// `ahead` itself, which the next commit walks first when `ahead` is the
    /// next victim.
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
    let detached = if in_flight {
        queue.mark_evicted(slot, units)
    } else {
        queue.detach(slot)
    };
    if detached {
        probe::event(Event::Detached { slot });
    }
    false
}
