//! The capture pass of a serving tenure: the stage's slot reservation at the pass's start, the walk of the
//! membership at a cut, whose members the owner thread writes into the stage's units, one checkpoint-unit command at
//! a time to write and read back each run of units the walk has filled, then the Publish on the store lane. A turn
//! makes at most one transition of the pass and stages at most one unit command, and a turn that moves no unit
//! command walks.
//!
//! The pass that walks its whole cut into a copy, encodes the copy on the recovery helpers and writes the first
//! unit behind that encode runs in a test build alone, for each case that leaves `STREAMS` unset. The invariants
//! on the encode, on the walk's copy and on the kept buffers' charge against that copy are that pass's.
//!
//! Invariants:
//!
//! - PossNamedCoversStore: the owner thread reserves the stage's slot in the duties' one [`PossiblyNamed`] before it
//!   dispatches the encode, and the encode carries that reservation and the cut alone, so the set stays on the
//!   owner thread while the helpers encode and a suffix step may take it to the lane meanwhile. The Publish moves
//!   the set to the lane and holds the duties' one shard-record slot while it runs. A reservation, a refused
//!   stage's release and a unit command read the set on the owner thread: the pass waits in its dispatch, its
//!   encode's adoption and its unit commands while a suffix step holds the set, and a unit command fails the
//!   single-holder check while any other job holds it.
//! - STORE-OFF-POLL: the encode runs on a helper thread and the Publish on the lane thread. The walk, the unit
//!   commands and the proof run on the owner thread, and the lane thread runs the pass's one store request.
//! - `ReservedBeforeWrite`, `VerifiedBeforePublish`: every unit write goes to the stage's reserved slot under the
//!   pass's live counter, and the Publish is submitted once every unit read back equal, with the proof and the
//!   capture epoch the owner thread read directly before the submit.
//! - `QuarantineUntilBarrier`: a pass that ends unpublished after a unit write abandons its stage, which quarantines
//!   the slot; a Publish whose outcome is unknown leaves its slot possibly named until a later success settles it.
//! - `CeilingNeedsChange`: a current checkpoint defers a start that the policy's triggers alone make due. The
//!   checkpoint is current while the duties' read names a checkpoint of this tenure and the open suffix log holds
//!   its head at that read's cut with an empty open block ([`SuffixLog::empty_from`]). The deferred start restarts
//!   the policy's ceiling ([`CapturePolicy::unchanged`]) and the owner's age of that checkpoint
//!   ([`Owner::checkpoint_current`]), and leaves the pass idle. So between deferrals the age a report carries counts
//!   up to one ceiling over a tenure with nothing to publish. While the duty reaches no deferral, because it is not
//!   ready for a start (its last view did not read the tenure's record, as in a store outage), the age of an
//!   unchanged tenure counts on.
//! - `StartBehindView`: while the set holds a free slot, a start that the policy's triggers alone make due over a
//!   changed membership waits until a record view submitted after the start's first read of the log completes. A
//!   view that reads a later tenure ends this tenure before the start stages a unit. A start with a publication
//!   due, and a start that a roll requests, proceed on the views completed so far.
//! - Kept unit buffers: the tenure keeps the unit buffers of its last stage between passes, and the next encode
//!   writes its units into them before it allocates; that encode writes every byte of each unit it stages
//!   ([`StagedCheckpoint::encode`]). Each walk turn and each encode checks the kept buffers with the cut's copy and
//!   the units against the capture budget. The tenure gives them to the volume's helpers to free once it withdraws
//!   or its open stops, once the policy refuses every later start, and when a walk needs their bytes; the encode
//!   frees those past the units its stage needs when they number more than twice those units or the budget cannot
//!   hold them with its stage.
//!   A walk waits for the helpers to finish freeing released buffers before it reserves a chunk against the
//!   released bytes.
//! - `RunsBehindTheWalk`: a pass that writes while it walks holds no copy of its cut. It holds the buffers of unit
//!   0's run, of two more runs at the most whose read-back has not ended, and of the units one walk turn begins:
//!   a turn walks only while no whole run waits behind the oldest run the stage holds
//!   ([`StagedCheckpoint::fills`]). Unit 0 states the counts of the whole cut, so its run is written last. Every
//!   other run is written in the order of its units, once a unit behind it exists, which seals its last unit. The
//!   Publish alone names the slot, behind the read-back of every run (`VerifiedBeforePublish`), so no load reads a
//!   slot whose runs are part written. The walk's removals reach the side list until the cursor passes the last
//!   slot, which is as late as the write of the last run but unit 0's.
//! - `SideListCoversSnapshot`: [`Duties::capturing`] admits a policy whose side list holds at least
//!   `min(n_max, slot_bound)` entries, the most members of one pass's snapshot. An owner removes up to
//!   [`INVALIDATIONS`] residents a turn through its held INVALIDATE pairs and the walk visits the policy's
//!   `walk_slots` a turn, [`UNIT_ENTRIES`] or [`WALK_SLOTS_MOST`], so removals ahead of the cursor can reach every member
//!   of the snapshot.
//! - The epoch the owner thread reads before the submit is the one [`checkpoint::publish`] requires its caller to
//!   read at the call. A pass starts only once the open reached `Opened`, which follows `Live`; a storage attaches
//!   once, and its attach, every restored install and its load commit run before `Live`. So no replacement of the
//!   membership runs between that read and the settlement of the Publish's write, including a write whose outcome
//!   is unknown until a later own exact-version success.
//!
//! [`checkpoint::publish`]: crate::storage::checkpoint::publish
//! [`SuffixLog::empty_from`]: crate::storage::recovery::suffix::SuffixLog::empty_from

use super::super::exit::{Exit, Rerun};
use super::super::lane::{Job, Publish};
use super::{Duties, Open, Set, Unsettled, closed_to_writes};
use crate::failover::planned::Published;
use crate::failover::records::{NamedCheckpoint, ShardRecord, UNIT_ENTRIES};
use crate::failover::report::{Captures, Gauge, Pressure};
use crate::net::{Datagrams, INVALIDATIONS, Owner};
use crate::storage::checkpoint::{
    self, Checkpoint, Cut, Landed, PER_UNIT, PossiblyNamed, ReserveRefusal, StageRefusal,
    StagedCheckpoint, Units, WriteRefused,
};
use crate::storage::store::{Read, Store, WatermarkLog};
use crate::storage::{
    CaptureEntry, CaptureError, CapturePolicy, Disk, Encode, Encoded, EngineBudget, Leftovers,
    Panicked, Platform, Readiness, SideMark, UnitDone, UnitRefused, Unvisited, WALK_SLOTS_MOST,
};

/// The pass retries three consecutive failed commands or mismatches and abandons on the fourth. A read-back resets
/// the count when its first unit matches.
const UNIT_RETRIES: u32 = 3;

/// An owner's held INVALIDATE pairs number at least the slots the walk visits in a turn, the order
/// `SideListCoversSnapshot` rests on.
const _: () = assert!(INVALIDATIONS >= WALK_SLOTS_MOST as usize);

/// A tenure's capture policy and pass, the budget the walk's copy of a cut and each encode's input and units are
/// checked against, and the counts [`Duties::captures`] reports.
pub(super) struct Capture {
    pub(super) policy: CapturePolicy,
    pub(super) budget: EngineBudget,
    pub(super) pass: Pass,
    /// The earliest turn time of the next start: one view period after a refused start or after a pass that ended
    /// unpublished while it served a due publication, unless `ceiling_ends_hold` ends that hold sooner or
    /// `waits_ceiling` stands in its place, and
    /// `u64::MAX` once a poisoned capture mutex, a closed or drained storage or a halted tenure refuses every later
    /// start. An admitted start clears it, since that start consumed the hold; no start is admitted while it reads
    /// `u64::MAX`.
    pub(super) start_at: u64,
    /// `start_at` is the hold behind a pass that served the publication a cold open made due and ended with it
    /// still due, so the policy's time ceiling ends the hold where it comes due first.
    pub(super) ceiling_ends_hold: bool,
    /// The last pass served the publication a cold open made due and ended with it still due behind a unit write
    /// of its stage, which spent the stage's slot. The retry waits for the policy's time ceiling: the due
    /// publication brings no start forward until a pass starts.
    pub(super) waits_ceiling: bool,
    /// The running pass staged a unit write, so its stage's slot is spent: quarantined where the pass ends
    /// unpublished, and held in the set behind a Publish that was sent.
    pub(super) spent: bool,
    pub(super) refused: u64,
    pub(super) abandoned: u64,
    pub(super) side_list: bool,
    /// The turns on which the journal cell refused a pass's unit command `Busy`, at its write or at its read-back,
    /// over every pass of the tenure, from zero when the tenure's duties take their capture policy. At either site
    /// the pass holds no command of its own in the cell, so the cell refuses it for the suffix: a block write staged
    /// or outstanding, its result not yet taken, or a sealed block that waits. The count is of refused attempts and
    /// measures no time: a turn that attempts no stage, because a suffix step holds the set, the policy paces the
    /// write or the capture mutex is busy, counts none. [`Duties::captures`] does not report it.
    pub(super) busy: u64,
    #[cfg(test)]
    pub(super) published: u64,
    /// The last Publish's refusal.
    #[cfg(test)]
    pub(super) refusal: Option<WriteRefused>,
    /// This turn's adoption of a Publish completion moved the pass.
    landed: bool,
    /// The tenure owes a publication that no Publish has settled since: a suffix step reported one due, the tenure's
    /// suffix reservation was refused, which leaves the log closed until a Publish commits, or the tenure opened
    /// cold, over a record that names no checkpoint, and owes its first publication from that open. The tenure's
    /// entry reports it as `publication_due`.
    pub(super) publish_due: bool,
    /// The running pass started while a publication was due, so it serves that publication.
    pub(super) serving_due: bool,
    /// `looked` records how many views had been submitted when a start held by `StartBehindView` first read the
    /// log. `viewed_behind_look` clears `looked` when it observes that a view submitted after that read has
    /// completed. Each pass start also clears `looked`.
    looked: Option<u64>,
    /// `looks` counts time-ceiling starts that read the slot list and the log.
    #[cfg(test)]
    pub(super) looks: u64,
    /// The last walk's copy, emptied: the next walk fills the chunks it reserved under the budget.
    pub(super) spare: Cut,
    /// The unit buffers of the last stage and the kept buffers it did not take, which the next encode writes before
    /// it allocates. They count against the budget, [`PER_UNIT`] bytes each, in every check while the tenure holds
    /// them; the tenure frees them once it withdraws or its open stops, once the policy refuses every later start,
    /// when its walk needs their bytes, and when a walk turn ends the pass abandoned.
    pub(super) kept: Units,
    /// The walk of a pass that writes its stage while it walks.
    pub(super) walk: Walk,
    /// The volume's capture pool is discarding kept unit buffers. They remain allocated until
    /// [`Owner::discarded`] reads `true`, so the walk waits for that before reserving a chunk against those bytes.
    yielding: bool,
    began: u64,
    units_from: Option<u64>,
    proved: Option<(u64, u64)>,
    pub(super) measured: Option<(u64, u64)>,
    pub(super) paced: Option<(u64, u64)>,
    pub(super) rates: [(u64, u64, u64); 2],
    came: u64,
    turns: u64,
    turn_us: u64,
    paid_from: Option<u64>,
    ended: u64,
    /// The thread that ran the last encode.
    #[cfg(test)]
    pub(super) encoded_on: Option<String>,
}

/// One capture pass, from its start to the end [`finish_capture`](crate::storage::Storage::finish_capture) records.
#[derive(Debug)]
pub(super) enum Pass {
    Idle,
    /// The walk visits the policy's `walk_slots` slots a turn into `cut`.
    Walking {
        counter: u32,
        cut: Cut,
    },
    /// `cut` holds the walk and the side list until the encode's dispatch; `input` is the bytes the cut holds
    /// outside the side list's charge.
    Walked {
        counter: u32,
        cut: Cut,
        input: usize,
    },
    /// The encode runs on the recovery helpers over the slot the set reserved for it.
    Encoding {
        counter: u32,
    },
    Writing {
        counter: u32,
        staged: StagedCheckpoint,
        unit: Unit,
        retries: u32,
    },
    /// Every unit read back equal; the proof and the Publish's submit wait for an idle lane, the set on the owner
    /// thread, and a last view that read this tenure's shard record.
    Proving {
        counter: u32,
        staged: StagedCheckpoint,
    },
    /// The Publish holds the set and the stage on the lane.
    Publishing {
        counter: u32,
    },
    /// The pass ended; `finish_capture` waits for the capture mutex.
    Finishing {
        counter: u32,
    },
}

/// Where the walk of a streamed pass stands.
#[derive(Debug, Default)]
pub(super) enum Walk {
    /// The cursor has slots left.
    Slots,
    /// The cursor passed the last slot; these members of the side list wait for their rows.
    Saved(std::vec::IntoIter<CaptureEntry>),
    /// The storage or the stage refused the walk, so the pass ends once no unit command is outstanding.
    Refused,
    #[default]
    Ended,
}

/// `Unit` is the pass's next unit command (`Write`, `Rewrite`, `Read`) or the staged command whose result is pending
/// (`Written`, `Rewritten`, `Reading`). `Write(at)` writes a run starting at `at`. The volume's `pass_run()`
/// limits the run length. `Rewrite(at, end)` writes unit `at` alone after it read back unequal. `Read(at, end)`
/// reads back `at..end`, where `end` is the end of the last written run.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(super) enum Unit {
    Write(u32),
    Written(u32),
    Rewrite(u32, u32),
    Rewritten(u32, u32),
    Read(u32, u32),
    Reading(u32, u32),
    /// No command: the next run waits for the walk.
    Fill,
}

fn again(retries: &mut u32, retry: Unit) -> Option<Unit> {
    (*retries < UNIT_RETRIES).then(|| {
        *retries += 1;
        retry
    })
}

#[cfg(test)]
thread_local! {
    /// The Publish carries the owner thread's epoch minus one, standing for an epoch read before a load commit.
    pub(super) static STALE_EPOCH: std::cell::Cell<bool> = const { std::cell::Cell::new(false) };
    /// Whether a case's passes write their stage while they walk, as the product's do. A case that sets nothing
    /// runs the pass that copies its cut, encodes it whole on a helper and then writes it.
    pub(in crate::host) static STREAMS: std::cell::Cell<bool> = const { std::cell::Cell::new(false) };
    /// Setting `ADMIT_ARENA` to `true` bypasses the `SequenceArena` refusal in tests.
    pub(super) static ADMIT_ARENA: std::cell::Cell<bool> = const { std::cell::Cell::new(false) };
    /// Setting `ADMIT_SIDE_LIST` to `true` bypasses the `SideList` refusal in tests.
    pub(super) static ADMIT_SIDE_LIST: std::cell::Cell<bool> = const { std::cell::Cell::new(false) };
}

/// Why [`Duties::capturing`] refuses a capture policy.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum CaptureRefusal {
    /// The lane's storage carries a sequence arena, so a fill may place an object of two or more extents. The
    /// single-extent warm loader rejects a checkpoint containing a multi-extent entry or a suffix recording its INSERT.
    /// Omitting a multi-extent entry's INSERT from the suffix can cause recovery to restore the key's superseded
    /// version from an earlier checkpoint. A load that omits a live multi-extent entry because this installer restores
    /// one extent makes recovery depend on installer capabilities, so a later installer that restores multi-extent
    /// entries, run over an older checkpoint, could restore an entry whose units a later fill reused.
    /// [`Duties::capturing`] returns `SequenceArena` at the start of the tenure, before the tenure serves.
    SequenceArena,
    /// The policy's side list holds fewer than `min(n_max, slot_bound)` entries (`SideListCoversSnapshot`).
    /// INVALIDATEs ahead of the cursor can overflow an undersized side list. On overflow, the walk abandons the
    /// pass before publishing a checkpoint.
    SideList,
    /// The capture budget falls below [`Cut::turn_reserve`] for an empty copy. That reserve covers the first chunk
    /// and chunk list needed to copy one member. Below it, every walk that visits a member abandons its pass.
    Budget,
    /// Capture requires indexed lane storage.
    NoIndex,
}

impl CaptureRefusal {
    pub(in crate::host) fn of_arena(arena: bool) -> Option<Self> {
        #[cfg(test)]
        let admit_arena = ADMIT_ARENA.with(std::cell::Cell::get);
        #[cfg(not(test))]
        let admit_arena = false;
        if arena && !admit_arena {
            return Some(Self::SequenceArena);
        }
        None
    }

    pub(in crate::host) fn of(
        policy: &CapturePolicy,
        mut budget: EngineBudget,
        (arena, indexed): (bool, bool),
    ) -> Option<Self> {
        #[cfg(test)]
        let admit_side_list = ADMIT_SIDE_LIST.with(std::cell::Cell::get);
        #[cfg(not(test))]
        let admit_side_list = false;
        if let Some(refused) = Self::of_arena(arena) {
            return Some(refused);
        }
        if !indexed {
            return Some(Self::NoIndex);
        }
        if !policy.covers_snapshot() && !admit_side_list {
            return Some(Self::SideList);
        }
        let reserve = Cut::new().turn_reserve();
        budget.charge(reserve).is_err().then_some(Self::Budget)
    }
}

/// Duties whose capture policy [`Duties::capturing`] refused, returned with no policy, and the cause.
pub struct Uncaptured<'l, S, L, P: Platform> {
    pub duties: Duties<'l, S, L, P>,
    pub cause: CaptureRefusal,
}

impl<S, L, P: Platform> std::fmt::Debug for Uncaptured<'_, S, L, P> {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.debug_struct("Uncaptured")
            .field("cause", &self.cause)
            .finish_non_exhaustive()
    }
}

impl<'l, S: Store, L: WatermarkLog, P: Platform> Duties<'l, S, L, P> {
    /// Runs the tenure's capture passes under `policy`; the walk's copy of a cut and each encode's input and units
    /// are checked against `budget`. The first call sets the policy and the budget for the tenure; a later call
    /// returns the duties unchanged, so a pass in flight, its stage and the counts stay as they are.
    ///
    /// The caller passes a policy from [`CapturePolicy::new`] with no pass started and no changed bytes fed, built
    /// at a turn time of the owner's turn clock: the duties give the policy each turn's `now`, in microseconds,
    /// times 1,000. `budget` is the capture's own headroom, held apart from the policy's side-list charge, which
    /// [`CapturePolicy::new`] took from the engine budget; the checks charge copies of it, so each pass reuses it.
    /// The tenure keeps the chunks of its last walk's copy and the unit buffers of its last stage between passes,
    /// inside that headroom, so the next walk and the next encode write into memory they already hold; the first
    /// pass of a tenure reserves them.
    ///
    /// Under such a policy a pass becomes due on the time ceiling or on a due publication, and `CeilingNeedsChange`
    /// can still defer the start that the ceiling alone brings. The duties feed the byte
    /// trigger no bytes a FILL changed; a start that serves a due publication feeds it the most a count holds, so
    /// that start is due whatever the ceiling. A pass that served a due publication and ended with it still due
    /// holds the next start one view period (`Duties::finish`). Behind a pass that served the publication a cold
    /// open made due, the time ceiling ends that hold where it comes due first, so that retry starts at the earlier
    /// of one view period and the ceiling; where that pass staged a unit write, which spends its slot whether or
    /// not it publishes, the retry waits for the ceiling alone. A publication is due once a suffix step sampled one, once the tenure's
    /// suffix reservation was refused, and from the open of a cold tenure, whose opened record names no checkpoint,
    /// until a Publish settles it. The settle of a cold open marks its publication due where a policy stands by then
    /// (`Duties::settle`), so the caller sets the policy ahead of the duties' first turn. The duties pass
    /// `planned_restart` and `fill_stopped` as `true` for the pass a planned exit asks for and as `false` for every
    /// other. The paced interval spaces the pass's unit writes; the side list holds the whole snapshot
    /// (`SideListCoversSnapshot`), so the fast interval does not apply.
    ///
    /// # Errors
    ///
    /// [`CaptureRefusal::SequenceArena`] when the lane's storage carries a sequence arena, checked at the first
    /// call: the duties come back with no policy, and the caller ends the tenure before it serves. So a tenure that
    /// publishes checkpoints caches no object past one extent's payload: its FILLs of such an object refuse
    /// `Layout(MultipleExtents)`. `capturing` returns [`CaptureRefusal::SideList`] when the policy's side list holds
    /// fewer than `min(n_max, slot_bound)` entries, and [`CaptureRefusal::Budget`] if the initial reservation for
    /// the walk's copy exceeds `budget`.
    pub fn capturing(
        mut self,
        policy: CapturePolicy,
        budget: EngineBudget,
    ) -> Result<Self, Box<Uncaptured<'l, S, L, P>>> {
        match self.set_capturing(policy, budget) {
            Ok(()) => Ok(self),
            Err(cause) => Err(Box::new(Uncaptured {
                duties: self,
                cause,
            })),
        }
    }

    /// [`Duties::capturing`] on duties that stay where their caller keeps them, so an unwind of this builder
    /// leaves the duties, and the lane they hold, with that caller.
    ///
    /// # Errors
    ///
    /// The refusal [`Duties::capturing`] returns, with the duties as they were.
    pub(in crate::host) fn set_capturing(
        &mut self,
        policy: CapturePolicy,
        budget: EngineBudget,
    ) -> Result<(), CaptureRefusal> {
        #[cfg(test)]
        super::tests::building(super::tests::Builder::Capturing);
        let refusal = match self.capture {
            Some(_) => None,
            None => {
                let storage = self.lane.storage();
                let indexed = storage.index_geometry().is_some();
                CaptureRefusal::of(&policy, budget, (storage.has_sequence_arena(), indexed))
            }
        };
        if let Some(cause) = refusal {
            return Err(cause);
        }
        self.capture.get_or_insert(Capture {
            policy,
            budget,
            pass: Pass::Idle,
            start_at: 0,
            refused: 0,
            abandoned: 0,
            side_list: false,
            busy: 0,
            #[cfg(test)]
            published: 0,
            #[cfg(test)]
            refusal: None,
            landed: false,
            publish_due: false,
            serving_due: false,
            ceiling_ends_hold: false,
            waits_ceiling: false,
            spent: false,
            looked: None,
            #[cfg(test)]
            looks: 0,
            spare: Cut::new(),
            kept: Vec::new(),
            walk: Walk::Ended,
            yielding: false,
            began: 0,
            units_from: None,
            proved: None,
            measured: None,
            paced: None,
            rates: [(0, 0, 0); 2],
            came: 0,
            turns: 0,
            turn_us: 0,
            paid_from: None,
            ended: 0,
            #[cfg(test)]
            encoded_on: None,
        });
        Ok(())
    }

    /// The tenure's capture counts, each `Some` under a capture policy. `refused` counts refused starts, at most
    /// one a view period while a refusal lasts, and refused encode dispatches and stages. `abandoned` counts passes
    /// that ended unpublished after their start: a walk or a unit command that failed, a refused proof, and a
    /// refused Publish, including one whose store error leaves its outcome unknown and which may have committed.
    pub fn captures(&self) -> Captures {
        let counts = self.capture.as_ref();
        Captures {
            refused: counts.map(|capture| capture.refused),
            abandoned: counts.map(|capture| capture.abandoned),
            side_list: counts.is_some_and(|capture| capture.side_list),
        }
    }

    /// [`Pressure::unresolved`] over the possibly-named set as it last returned to the owner thread.
    pub fn quarantine(&self) -> Gauge {
        self.quarantine
    }

    /// At turn-clock time `now` (microseconds), `capture_due` returns `Some(true)` when capture is idle and either
    /// the byte trigger or the time ceiling is due. For configured capture, it returns `Some(false)` otherwise.
    #[cfg(test)]
    pub(crate) fn capture_due(&self, now: u64) -> Option<bool> {
        let capture = self.capture.as_ref()?;
        Some(capture.policy.due(nanos(now), false, false))
    }

    #[cfg(test)]
    pub(crate) fn owe_publication(&mut self) {
        if let Some(capture) = self.capture.as_mut() {
            capture.publish_due = true;
        }
    }

    #[inline(never)]
    pub(super) fn capture<'a, D: Disk, T: Datagrams<'a>>(
        &mut self,
        owner: &mut Owner<'_, 'a, '_, P, D, T>,
        now: u64,
    ) -> Option<Exit> {
        let capture = self.capture.as_mut()?;
        if std::mem::take(&mut capture.landed) {
            return None;
        }
        if matches!(capture.pass, Pass::Idle) {
            // The idle pass stays in place: a turn with no start due moves no pass state.
            match self.start(owner, now) {
                Ok(Pass::Idle) => {}
                Ok(started) => self.counts().pass = started,
                Err(exit) => {
                    self.open = Open::Stopped;
                    return Some(exit);
                }
            }
            return None;
        }
        let pass = std::mem::replace(&mut capture.pass, Pass::Idle);
        let next = match pass {
            Pass::Idle => unreachable!("the idle pass returned above"),
            Pass::Walking { counter, cut } => self.walk(owner, counter, cut),
            Pass::Walked {
                counter,
                cut,
                input,
            } => self.dispatch(owner, counter, (cut, input)),
            // A refused stage's reservation ends over the set, so the terminal waits while a step holds the set.
            Pass::Encoding { counter } if !self.set_here() => Pass::Encoding { counter },
            Pass::Encoding { counter } => match owner.take_encoded() {
                None => Pass::Encoding { counter },
                Some(Err(Panicked)) => {
                    // The reservation dropped with the job; the caller drops the duties at this exit.
                    self.counts().pass = Pass::Finishing { counter };
                    return Some(Exit::Rerun(Rerun::Unwound));
                }
                Some(Ok(encoded)) => self.encoded(counter, encoded),
            },
            Pass::Writing {
                counter,
                staged,
                unit,
                retries,
            } => {
                let pass = self.unit(owner, (counter, staged), (unit, retries), now);
                self.fill(owner, pass, unit)
            }
            Pass::Proving { counter, staged } => self.prove(owner, counter, staged),
            Pass::Publishing { counter } => Pass::Publishing { counter },
            Pass::Finishing { counter } => self.finish(owner, counter, now),
        };
        self.counts().pass = next;
        None
    }

    fn counts(&mut self) -> &mut Capture {
        self.capture
            .as_mut()
            .expect("a pass runs under a capture policy")
    }

    /// Starts a pass when the policy is due, the tenure open reached `Opened`, the last view read this tenure's
    /// shard record, and the set is on the owner thread. A start that `CeilingNeedsChange` defers restarts the
    /// policy's ceiling and the owner's age of the current checkpoint, and leaves the pass idle; a busy capture mutex
    /// at the read of the log keeps the start owed.
    /// A refused start waits one view period. `StartBehindView` holds a start that the time ceiling alone makes due
    /// over a changed membership, while `publish_due` is clear and the set holds a free slot, until a view submitted
    /// after the start's first read of the log completes. Each turn between that read and the completion returns
    /// before the slot list and the capture mutex. A halted tenure
    /// refuses every later start from the first turn on which one is due. The log reopen's placement, owed after an
    /// open that settled with the log closed, takes the capture mutex before the start and shares its outcomes: a
    /// busy mutex keeps the start owed, and a poisoned mutex or a closed storage refuses every later start.
    fn start<'a, D: Disk, T: Datagrams<'a>>(
        &mut self,
        owner: &mut Owner<'_, 'a, '_, P, D, T>,
        now: u64,
    ) -> Result<Pass, Exit> {
        let planned = self.roll_asks_start();
        if owner.replacing() {
            self.counts().publish_due = true;
        }
        // Most turns end here: no start is due until the policy's triggers, a due publication or the roll say so.
        if !planned {
            if self.publish_ahead(owner, now).unwrap_or(true) {
                return Ok(Pass::Idle);
            }
            let capture = self.counts();
            let policy_due = (capture.policy).due(nanos(now), false, false);
            let held = now < capture.start_at && !(capture.ceiling_ends_hold && policy_due);
            let owed = capture.publish_due && !capture.waits_ceiling;
            if held || !(owed || policy_due) {
                return Ok(Pass::Idle);
            }
        }
        if self.halted(owner) {
            self.counts().start_at = u64::MAX;
            self.release(owner);
        }
        if self.counts().start_at == u64::MAX {
            self.planned_pass(None, Published::Refused);
            let exiting = self.roll_active() || self.restart_accepted();
            return self.unreplaced(owner, planned || exiting);
        }
        if !planned
            && (self.roll_active() || self.restart_accepted() || self.roll_starting(owner, now))
        {
            return Ok(Pass::Idle);
        }
        let (planned_restart, fill_stopped) = (planned, planned);
        let ready = self.open == Open::Opened
            && self.viewed_tenure
            && self.read.is_some()
            && self.settling.is_none()
            && owner.readiness() == Readiness::Live
            && self.set_here();
        let capture = self.counts();
        let serving_due = capture.publish_due;
        // The duties feed the byte trigger nothing between passes, so behind a held start the policy is due by
        // its time ceiling alone. This reads it ahead of the feed below.
        let unheld = capture.ceiling_ends_hold && (capture.policy).due(nanos(now), false, false);
        let brought = serving_due && !capture.waits_ceiling;
        if ready && brought && (unheld || now >= capture.start_at) {
            // A due publication counts as the byte trigger for this start, which clears it.
            capture.policy.changed_bytes(u64::MAX);
        }
        let due = now >= capture.start_at || unheld;
        let due = due && (capture.policy).due(nanos(now), planned_restart, fill_stopped);
        if ready && due && !planned && !serving_due {
            if self.awaits_view() {
                return Ok(Pass::Idle);
            }
            #[cfg(test)]
            {
                self.counts().looks += 1;
            }
            let free = matches!(&self.possible, Set::Here(set) if set.free_slot().is_some());
            match self.checkpoint_current(owner) {
                Ok(Some(named)) => {
                    self.counts().policy.unchanged(nanos(now));
                    owner.checkpoint_current(named, now);
                    return Ok(Pass::Idle);
                }
                Err(CaptureError::Unavailable) => return Ok(Pass::Idle),
                Ok(None) if free && !self.viewed_behind_look() => return Ok(Pass::Idle),
                // The start path handles `Poisoned` and `Closed`.
                Ok(None) | Err(_) => {}
            }
        }
        let Set::Here(possible) = &self.possible else {
            return Ok(Pass::Idle);
        };
        if !ready || !due {
            return Ok(Pass::Idle);
        }
        let free = possible.free_slot().is_some();
        let view_us = self.periods.view_us;
        // `with_suffix_counted` fails `Unavailable`, `Poisoned` or `Closed`, each an error the start's own arms read,
        // and counts an `Unavailable` as one lost try of the owner thread. `place`
        // positions a log that never opened and leaves an opened one as it is.
        let placed = match (self.open_again, &self.read) {
            (true, Some(read)) => {
                let start = checkpoint::suffix_start(read.value());
                owner.storage().with_suffix_counted(|log| log.place(start))
            }
            _ => Ok(false),
        };
        let capture = self.counts();
        let started = placed.and_then(|_| {
            (owner.storage()).try_start_capture(
                &mut capture.policy,
                nanos(now),
                planned_restart,
                fill_stopped,
                free,
            )
        });
        match started {
            Ok(Some(started)) => {
                capture.serving_due = serving_due;
                (capture.ceiling_ends_hold, capture.waits_ceiling) = (false, false);
                capture.start_at = 0;
                capture.looked = None;
                (capture.began, capture.units_from, capture.proved) = (now, None, None);
                (capture.paced, capture.paid_from) = (None, None);
                (capture.came, capture.turns) = (0, 0);
                if streams() {
                    self.roll_pass(started.counter);
                    return Ok(self.stream(owner, started));
                }
                let cut = std::mem::take(&mut capture.spare);
                self.roll_pass(started.counter);
                Ok(Pass::Walking {
                    counter: started.counter,
                    cut,
                })
            }
            Ok(None) | Err(CaptureError::Unavailable) => Ok(Pass::Idle),
            // A poisoned capture mutex, a closed storage and a drained one, at the placement or at the start, refuse
            // every later start.
            Err(CaptureError::Poisoned | CaptureError::Closed | CaptureError::Drained) => {
                capture.start_at = u64::MAX;
                self.release(owner);
                self.planned_pass(None, Published::Refused);
                self.unreplaced(owner, planned)
            }
            Err(refusal) => {
                capture.refused += 1;
                capture.start_at = now.saturating_add(view_us);
                capture.ceiling_ends_hold = false;
                let slot = refusal == CaptureError::NoFreeCheckpointSlot;
                self.bound_refused(None, slot);
                match slot {
                    true => self.unreplaced(owner, planned),
                    false => Ok(Pass::Idle),
                }
            }
        }
    }

    fn publish_ahead<'a, D: Disk, T: Datagrams<'a>>(
        &mut self,
        owner: &Owner<'_, 'a, '_, P, D, T>,
        now: u64,
    ) -> Result<bool, CaptureError> {
        #[cfg(test)]
        if self.period_only || self.margin_only {
            return Ok(false);
        }
        let view_us = self.periods.view_us.max(1);
        let trips_us = self.periods.store_deadline_us.saturating_mul(2);
        let rolls = self.rolls_at_the_bound();
        if self.counts().publish_due && !rolls {
            return Ok(false);
        }
        let storage = owner.storage();
        let read = storage.with_suffix_counted(|log| {
            let at = (log.head(), log.paid());
            let bytes = (log.payload_ahead(), log.payload_left(), log.cut());
            let under = |floor: u64| log.recorded().start.saturating_sub(floor);
            let turning = log.turning().map(|floor| (floor, under(floor)));
            let room = (log.headroom(), turning);
            (at, room, bytes, log.exit_reach())
        });
        let ((head, paid), (room, turning), (ahead, unpaid, kept), reach) = match read {
            Ok(read) => read,
            Err(CaptureError::Unavailable) => return Err(CaptureError::Unavailable),
            Err(_) => return Ok(false),
        };
        let Some((left, short)) = room else {
            return Ok(false);
        };
        let cut = self.own_cut(owner);
        if rolls {
            return Ok(cut.is_some_and(|cut| head.saturating_sub(cut) <= reach));
        }
        let to_bound = left.saturating_add(short);
        let behind = cut.map(|cut| head.saturating_add(to_bound).saturating_sub(cut));
        let unpublished = self.read.is_some() && behind.is_none();
        let bytes = match cut.is_some_and(|cut| cut >= kept) {
            true => ahead,
            false => unpaid,
        };
        let spare = matches!(&self.possible, Set::Here(set) if set.spare_slot());
        let margin = self.bounds.margin;
        let capture = self.counts();
        let (mut from_us, from_head) = *capture.paced.get_or_insert((now, head));
        let seen = capture.paid_from.replace(paid).unwrap_or(paid);
        if paid < seen {
            let waited = now.saturating_sub(capture.ended);
            capture.measured = (capture.measured)
                .map(|(run_us, beside_us)| (run_us, beside_us.saturating_add(waited)));
        }
        capture.came = (capture.came).saturating_add(paid.saturating_sub(seen));
        capture.turns += 1;
        if head <= from_head && capture.came == 0 {
            // Resetting the sample origin excludes leading idle time from the running rate estimate.
            (capture.paced, capture.turns, from_us) = (Some((now, head)), 0, now);
        }
        let spent_us = now.saturating_sub(from_us);
        let running_window = (
            head.saturating_sub(from_head),
            capture.came,
            spent_us.max(view_us.div_ceil(4)),
        );
        let turn_us = match capture.turn_us {
            0 => spent_us / capture.turns.max(1),
            turn_us => turn_us,
        };
        if spent_us >= view_us {
            capture.rates = [running_window, capture.rates[0]];
            capture.turn_us = spent_us / capture.turns.max(1);
            (capture.came, capture.turns) = (0, 0);
            capture.paced = Some((now, head));
        }
        let units = (storage.members() as u64)
            .div_ceil(UNIT_ENTRIES)
            .saturating_add(1);
        let run = u64::from(capture.policy.run_units().min(owner.pass_run()).max(1));
        let runs = units.div_ceil(run);
        let seen = [running_window, capture.rates[0], capture.rates[1]];
        let fastest = seen
            .iter()
            .fold((0, 0, 1), |fastest: (u64, u64, u64), window| {
                let faster = u128::from(window.0) * u128::from(fastest.2)
                    > u128::from(fastest.0) * u128::from(window.2);
                if faster { *window } else { fastest }
            });
        // The policy holds each run but the last for its units' intervals. The recovery I/O share budgets two
        // unit transfers per checkpoint unit at the fastest sampled journal block rate.
        let unit_us = capture.policy.paced_unit_ns().div_ceil(1_000);
        let paced_us = (runs - 1).saturating_mul(run).saturating_mul(unit_us);
        let shared_us = owner.unit_share_span(units.saturating_mul(2), (fastest.0, fastest.2));
        let asked_us = u128::from(paced_us.max(shared_us));
        let pass_us = match capture.measured {
            Some((run_us, beside_us)) => {
                let measured_us = u128::from(runs).saturating_mul(u128::from(run_us));
                u128::from(beside_us).saturating_add(measured_us.max(asked_us))
            }
            None => {
                let walk_slots = u64::from(capture.policy.walk_slots());
                let walks = (capture.policy.n_max() as u64).div_ceil(walk_slots);
                let walked_us = walks.saturating_mul(turn_us);
                u128::from(trips_us)
                    .saturating_add(u128::from(walked_us))
                    .saturating_add(asked_us)
            }
        };
        let let_in = |(blocks, bytes, span_us): (u64, u64, u64)| {
            let came = |since: u64| {
                let came = pass_us.saturating_mul(u128::from(since));
                u64::try_from(came.div_ceil(u128::from(span_us.max(1)))).unwrap_or(u64::MAX)
            };
            (came(blocks), came(bytes))
        };
        let [last, earlier] = capture.rates.map(let_in);
        let running = let_in(running_window);
        let blocks_in = running.0.max(last.0).max(earlier.0);
        let bytes_in = running.1.max(last.1).max(earlier.1);
        let lets = blocks_in.saturating_add(margin);
        let outside = unpublished || behind.is_some_and(|behind| behind > reach);
        let for_capacity = match turning {
            // A log that turns has no bound: each pass leads the capacity by the blocks it lets in and the margin,
            // once the capacity counts the recorded cut. An unpublished tenure starts a pass regardless of `left`
            // when the turning floor lies more than the margin under the log's start.
            Some((floor, under)) => {
                let counted = cut.is_some_and(|cut| cut <= floor);
                (unpublished && under > margin) || ((unpublished || counted) && left <= lets)
            }
            None => unpublished && short > margin,
        };
        let edge = reach.min(blocks_in.saturating_mul(2).saturating_add(margin));
        let for_bound = outside && lets <= reach.saturating_mul(2) && to_bound <= edge;
        let (seen_blocks, seen_bytes) = seen.iter().fold((0_u128, 0_u128), |sum, window| {
            (sum.0 + u128::from(window.0), sum.1 + u128::from(window.1))
        });
        let bytes_first = u128::from(bytes) * seen_blocks < u128::from(to_bound) * seen_bytes;
        let rooms = crate::storage::SuffixLog::left((u64::MAX, bytes.saturating_sub(bytes_in)));
        let for_bytes = bytes_first && rooms <= margin;
        if spare && (for_capacity || for_bound || for_bytes) {
            capture.publish_due = true;
        }
        Ok(false)
    }

    pub(super) fn own_cut<'a, D: Disk, T: Datagrams<'a>>(
        &self,
        owner: &Owner<'_, 'a, '_, P, D, T>,
    ) -> Option<u64> {
        let session = owner.tenure().get();
        (self.read.as_ref().map(Read::value))
            .filter(|record| (record.checkpoint).is_some_and(|named| named.session == session))
            .map(|record| record.cut)
    }

    fn unreplaced<'a, D: Disk, T: Datagrams<'a>>(
        &self,
        owner: &Owner<'_, 'a, '_, P, D, T>,
        planned: bool,
    ) -> Result<Pass, Exit> {
        match owner.replacing() && !planned && !closed_to_writes(owner) {
            true => Err(Exit::Rerun(Rerun::Withdrawn)),
            false => Ok(Pass::Idle),
        }
    }

    /// `checkpoint_current` returns the checkpoint the duties' read names when it is a checkpoint of the owner's
    /// tenure and the open suffix log satisfies [`SuffixLog::empty_from`] at the read's cut (`CeilingNeedsChange`),
    /// and `Ok(None)` otherwise.
    ///
    /// # Errors
    ///
    /// A busy capture mutex returns `Unavailable` and increments the owner thread's `capture_lost` count by one.
    /// The suffix read can also return `Poisoned` or `Closed`.
    ///
    /// [`SuffixLog::empty_from`]: crate::storage::recovery::suffix::SuffixLog::empty_from
    fn checkpoint_current<'a, D: Disk, T: Datagrams<'a>>(
        &self,
        owner: &Owner<'_, 'a, '_, P, D, T>,
    ) -> Result<Option<NamedCheckpoint>, CaptureError> {
        let session = owner.tenure().get();
        let own = (self.read.as_ref().map(Read::value)).and_then(|record| {
            let named = (record.checkpoint).filter(|named| named.session == session)?;
            Some((named, record.cut))
        });
        match own {
            Some((named, cut)) => {
                let empty = (owner.storage()).with_suffix_counted(|log| log.empty_from(cut))?;
                Ok(empty.then_some(named))
            }
            None => Ok(None),
        }
    }

    /// `StartBehindView` keeps the start idle until a view submitted after the first log read completes.
    fn awaits_view(&self) -> bool {
        let completed = self.views - u64::from(self.viewing.is_some());
        (self.capture.as_ref())
            .and_then(|capture| capture.looked)
            .is_some_and(|looked| completed <= looked)
    }

    /// `viewed_behind_look` stores the count of submitted views in an empty `looked`, returns `true` once a view
    /// submitted after that count has completed, and clears `looked` before returning `true` (`StartBehindView`).
    fn viewed_behind_look(&mut self) -> bool {
        let (submitted, outstanding) = (self.views, u64::from(self.viewing.is_some()));
        let capture = self.counts();
        let behind = submitted - outstanding > *capture.looked.get_or_insert(submitted);
        if behind {
            capture.looked = None;
        }
        behind
    }

    /// Reports a refused start or stage to the roll. `bound`, a start with no free checkpoint slot or a stage refused
    /// for placement, sets [`Duties::roll_due`] and leaves the roll unpublished.
    fn bound_refused(&mut self, counter: Option<u32>, bound: bool) {
        self.roll_due |= bound;
        self.roll_unpublished |= bound;
        self.planned_pass(
            counter,
            match bound {
                true => Published::NoSlot,
                false => Published::Refused,
            },
        );
    }

    /// Reserves the stage's slot for the snapshot `started` counts and begins the stage that the pass writes while it
    /// walks. The set stands on the owner thread, since a start asks for it there. A refused reservation or buffer
    /// refuses the stage, as at a whole pass's dispatch.
    fn stream<'a, D: Disk, T: Datagrams<'a>>(
        &mut self,
        owner: &mut Owner<'_, 'a, '_, P, D, T>,
        started: crate::storage::CaptureStarted,
    ) -> Pass {
        let counter = started.counter;
        let checkpoint = Checkpoint {
            shard: owner.tenure().shard(),
            session: owner.tenure().get(),
            capture: counter,
        };
        // Each member of the snapshot owns one extent: `CaptureRefusal::SequenceArena` refuses every other storage.
        let reserved = (self.here_mut()).reserve_rows(checkpoint, started.entries as u64);
        let reservation = match reserved {
            Ok(reservation) => reservation,
            Err(refusal) => return self.stage_refused(counter, StageRefusal::Reserve(refusal)),
        };
        let capture = self.counts();
        let run = capture.policy.run_units().min(owner.pass_run());
        let (kept, budget) = (std::mem::take(&mut capture.kept), capture.budget);
        match StagedCheckpoint::stream(owner.unit_seal(), reservation, run, kept, &budget) {
            Ok(staged) => {
                self.counts().walk = Walk::Slots;
                Pass::Writing {
                    counter,
                    staged,
                    unit: Unit::Fill,
                    retries: 0,
                }
            }
            Err((refusal, reservation)) => {
                self.here_mut().release(reservation);
                self.stage_refused(counter, refusal)
            }
        }
    }

    /// Ends the walk of a streamed pass that ends unpublished; the volume's helpers free what its side list held.
    fn end_walk<'a, D: Disk, T: Datagrams<'a>>(&mut self, owner: &mut Owner<'_, 'a, '_, P, D, T>) {
        if let Walk::Saved(saved) = std::mem::take(&mut self.counts().walk) {
            owner.discard(Leftovers {
                saved: saved.collect(),
                units: Vec::new(),
            });
        }
    }

    /// Runs one walk turn of a streamed pass on a turn whose unit command did not move from `was`, while the stage
    /// takes members: the policy's `walk_slots` slots, or as many members of the side list behind the last slot. The
    /// members go into the stage's units, so the pass holds no copy of its cut. A turn that moved a command walks
    /// nothing, so a turn makes at most one transition of the pass.
    fn fill<'a, D: Disk, T: Datagrams<'a>>(
        &mut self,
        owner: &Owner<'_, 'a, '_, P, D, T>,
        pass: Pass,
        was: Unit,
    ) -> Pass {
        let Pass::Writing {
            counter,
            mut staged,
            unit,
            retries,
        } = pass
        else {
            return pass;
        };
        if unit == was && staged.fills() {
            let storage = owner.storage();
            let capture = self.counts();
            let slots = capture.policy.walk_slots() as usize;
            capture.walk = match std::mem::take(&mut capture.walk) {
                Walk::Slots => {
                    let mut placed = true;
                    let visited = storage.capture_visit_marked(counter, slots, |entry| {
                        placed = placed && staged.push(entry).is_ok();
                    });
                    match visited {
                        _ if !placed => Walk::Refused,
                        Ok(0) => match storage.capture_saved(counter) {
                            Ok(saved) => Walk::Saved(saved.into_iter()),
                            Err(CaptureError::Unavailable) => Walk::Slots,
                            Err(_) => Walk::Refused,
                        },
                        Ok(_)
                        | Err(Unvisited {
                            error: CaptureError::Unavailable,
                            ..
                        }) => Walk::Slots,
                        Err(Unvisited { side_list, .. }) => {
                            capture.side_list |= side_list != SideMark::Clear;
                            Walk::Refused
                        }
                    }
                }
                Walk::Saved(mut saved) => {
                    let placed =
                        (saved.by_ref().take(slots)).all(|entry| staged.push(&entry).is_ok());
                    match placed {
                        true => Walk::Saved(saved),
                        false => Walk::Refused,
                    }
                }
                walk @ (Walk::Refused | Walk::Ended) => walk,
            };
            if matches!(&capture.walk, Walk::Saved(saved) if saved.as_slice().is_empty()) {
                staged.close(storage.capture_key_pair());
                capture.walk = Walk::Ended;
            }
        }
        Pass::Writing {
            counter,
            staged,
            unit,
            retries,
        }
    }

    /// Runs one [`walk_turn`] under the budget with the kept unit buffers charged and moves the pass by its outcome;
    /// a copy the budget or the allocator refuses, and a pass the storage ended, end the pass abandoned, and the
    /// tenure keeps the copy's chunks. The tenure frees the kept buffers before a turn whose reservations the budget
    /// holds with the copy only without them ([`turn_budget`]), and once a walk turn ends the pass abandoned.
    ///
    /// While the volume's capture pool is discarding buffers the tenure released, the walk waits in place. The copy
    /// reserves a chunk against the released bytes only after the discard completes.
    fn walk<'a, D: Disk, T: Datagrams<'a>>(
        &mut self,
        owner: &mut Owner<'_, 'a, '_, P, D, T>,
        counter: u32,
        cut: Cut,
    ) -> Pass {
        let capture = self.counts();
        if capture.yielding {
            if !owner.discarded() {
                return Pass::Walking { counter, cut };
            }
            capture.yielding = false;
        }
        let budget = capture.budget;
        let held = match turn_budget(budget, capture.kept.len() * PER_UNIT, &cut) {
            Some(held) => held,
            None => {
                self.release(owner);
                if self.counts().yielding {
                    return Pass::Walking { counter, cut };
                }
                budget
            }
        };
        let slots = self.counts().policy.walk_slots() as usize;
        match walk_turn(owner.storage(), held, (counter, slots), cut) {
            Walked::More(cut) => Pass::Walking { counter, cut },
            Walked::Done(cut, input) => Pass::Walked {
                counter,
                cut,
                input,
            },
            Walked::Abandoned { cut, side_list } => {
                self.counts().side_list |= side_list;
                self.release(owner);
                self.retire(owner, cut);
                self.abandon(counter)
            }
        }
    }

    /// Reserves the stage's slot in the set, on the owner thread, and moves the reservation and the cut to the
    /// recovery helpers for the encode; the set stays here. The dispatch waits while a shard-record job holds the
    /// set. A set that refuses the reservation and a volume that refuses the encode refuse the stage, and the
    /// policy's next trigger starts the next pass.
    fn dispatch<'a, D: Disk, T: Datagrams<'a>>(
        &mut self,
        owner: &mut Owner<'_, 'a, '_, P, D, T>,
        counter: u32,
        (cut, input): (Cut, usize),
    ) -> Pass {
        let checkpoint = Checkpoint {
            shard: owner.tenure().shard(),
            session: owner.tenure().get(),
            capture: counter,
        };
        let Set::Here(possible) = &mut self.possible else {
            return Pass::Walked {
                counter,
                cut,
                input,
            };
        };
        let reservation = match possible.reserve_stage(checkpoint, &cut) {
            Ok(reservation) => reservation,
            Err(refusal) => {
                self.retire(owner, cut);
                return self.stage_refused(counter, StageRefusal::Reserve(refusal));
            }
        };
        let capture = self.counts();
        let encode = Encode {
            reservation,
            cut,
            input,
            budget: capture.budget,
            kept: std::mem::take(&mut capture.kept),
        };
        match owner.encode(encode) {
            Ok(()) => Pass::Encoding { counter },
            Err(encode) => {
                let Encode {
                    reservation,
                    cut,
                    kept,
                    ..
                } = *encode;
                self.counts().kept = kept;
                self.here_mut().release(reservation);
                self.retire(owner, cut);
                self.counts().refused += 1;
                self.planned_pass(Some(counter), Published::Refused);
                Pass::Finishing { counter }
            }
        }
    }

    /// Adopts the encode's terminal, with the set on the owner thread: the stage starts its unit commands, or the
    /// set releases the refused stage's reservation and the pass ends. The tenure keeps the emptied cut's chunks and
    /// the kept unit buffers the stage did not take.
    pub(super) fn encoded(&mut self, counter: u32, encoded: Encoded) -> Pass {
        #[cfg(test)]
        {
            self.counts().encoded_on = encoded.thread;
        }
        let capture = self.counts();
        (capture.spare, capture.kept) = (encoded.cut, encoded.kept);
        match encoded.staged {
            Ok(staged) => Pass::Writing {
                counter,
                staged,
                unit: Unit::Write(0),
                retries: 0,
            },
            Err((refusal, reservation)) => {
                self.here_mut().release(reservation);
                self.stage_refused(counter, refusal)
            }
        }
    }

    /// Ends a pass whose stage was refused: a refused stage counts and reaches the roll, and one refused for
    /// placement sets [`Duties::roll_due`] and leaves the roll unpublished.
    pub(super) fn stage_refused(&mut self, counter: u32, refusal: StageRefusal) -> Pass {
        let placement = matches!(refusal, StageRefusal::Reserve(ReserveRefusal::Placement(_)));
        self.counts().refused += 1;
        self.bound_refused(Some(counter), placement);
        Pass::Finishing { counter }
    }

    /// Stages or adopts one unit command: a write the policy paces, then its read-back. A busy journal cell, an
    /// unavailable buffer, a command the volume does not admit now and a busy capture mutex keep the command for a
    /// later turn, and a turn on which the cell refused it `Busy` counts in the tenure's `busy`.
    pub(super) fn unit<'a, D: Disk, T: Datagrams<'a>>(
        &mut self,
        owner: &mut Owner<'_, 'a, '_, P, D, T>,
        (counter, mut staged): (u32, StagedCheckpoint),
        (unit, mut retries): (Unit, u32),
        now: u64,
    ) -> Pass {
        if self.stepping {
            // A suffix step or a certify holds the set on the lane. Staging a unit command and ending the stage over
            // the set wait for its return; the volume keeps a unit command's result until the pass takes it.
            return Pass::Writing {
                counter,
                staged,
                unit,
                retries,
            };
        }
        let storage = owner.storage();
        let mut busy = false;
        let mut kept = |refused: UnitRefused| match refused {
            UnitRefused::Busy => {
                busy = true;
                Some(unit)
            }
            UnitRefused::Buffer | UnitRefused::Unadmitted => Some(unit),
            UnitRefused::Unreserved
            | UnitRefused::Range
            | UnitRefused::Encoding
            | UnitRefused::Tenure
            | UnitRefused::Layout => None,
        };
        // A halted pass ends at a unit with no command outstanding, so the volume keeps the custody of one it issued.
        let unstaged = !matches!(
            unit,
            Unit::Written(_) | Unit::Rewritten(..) | Unit::Reading(..)
        );
        let refused = matches!(self.counts().walk, Walk::Refused);
        if unstaged && (refused || self.halted(owner)) {
            self.end_walk(owner);
            owner.release_unit_turn();
            self.end_stage(staged);
            self.release(owner);
            return self.abandon(counter);
        }
        let unit = match unit {
            Unit::Fill => match staged.waits() {
                Landed::Write(at) => Unit::Write(at),
                Landed::Fill | Landed::Done => Unit::Fill,
            },
            unit => unit,
        };
        let next = match unit {
            Unit::Fill => Some(unit),
            Unit::Write(at) | Unit::Rewrite(at, _) => {
                let (count, written) = match unit {
                    Unit::Rewrite(_, end) => (1, Unit::Rewritten(at, end)),
                    _ => {
                        let run = self.counts().policy.run_units();
                        let run = run.min(owner.pass_run());
                        (staged.run_from(at, run), Unit::Written(at))
                    }
                };
                // The side list holds the whole snapshot, so the pass feeds the policy's boost no pressure.
                let due = self.counts().policy.unit_due(nanos(now), 0);
                if due && owner.unit_share_holds(count) {
                    let possible = self.here();
                    let staging = storage.submit_capture_unit(counter, || {
                        owner.stage_unit_run(possible, &mut staged, (at, count))
                    });
                    match staging {
                        Ok(Ok(())) => {
                            let capture = self.counts();
                            capture.spent = true;
                            capture.units_from.get_or_insert(now);
                            let _ = capture.policy.submitted_run(nanos(now), count);
                            Some(written)
                        }
                        Ok(Err(refused)) => kept(refused),
                        Err(CaptureError::Unavailable) => Some(unit),
                        Err(_) => None,
                    }
                } else {
                    Some(unit)
                }
            }
            Unit::Read(at, end) => {
                let (run, count) = ((staged.slot(), at), end.saturating_sub(at));
                if owner.unit_share_holds(count) {
                    match owner.stage_unit_read_run(self.here(), run, count) {
                        Ok(()) => Some(Unit::Reading(at, end)),
                        Err(refused) => kept(refused),
                    }
                } else {
                    Some(unit)
                }
            }
            Unit::Written(at) | Unit::Rewritten(at, _) => match owner.take_unit_for(&mut staged) {
                None => Some(unit),
                Some(UnitDone::Failed { .. }) => again(
                    &mut retries,
                    match unit {
                        Unit::Rewritten(_, end) => Unit::Rewrite(at, end),
                        _ => Unit::Write(at),
                    },
                ),
                Some(UnitDone::Written { count, .. }) => Some(match unit {
                    Unit::Rewritten(_, end) => Unit::Read(at, end),
                    _ => Unit::Read(at, at.saturating_add(count)),
                }),
                Some(UnitDone::Read { .. }) => {
                    unreachable!("the journal cell holds one unit command: the staged write")
                }
            },
            Unit::Reading(at, end) => match owner.take_unit_for(&mut staged) {
                None => Some(unit),
                Some(UnitDone::Failed { .. }) => again(&mut retries, Unit::Read(at, end)),
                Some(UnitDone::Written { .. }) => {
                    unreachable!("the journal cell holds one unit command: the staged read-back")
                }
                Some(UnitDone::Read { .. }) => {
                    let unequal = (at..end).find(|&unit| !staged.unit_verified(unit));
                    if unequal != Some(at) {
                        retries = 0;
                    }
                    match unequal {
                        Some(unit) => again(&mut retries, Unit::Rewrite(unit, end)),
                        None => match staged.landed(end) {
                            Landed::Done => {
                                let run = self.counts().policy.run_units().min(owner.pass_run());
                                let runs = u64::from(staged.named().units.div_ceil(run.max(1)));
                                self.counts().proved = Some((now, runs));
                                return Pass::Proving { counter, staged };
                            }
                            Landed::Write(next) => Some(Unit::Write(next)),
                            Landed::Fill => Some(Unit::Fill),
                        },
                    }
                }
            },
        };
        if busy {
            self.counts().busy += 1;
        }
        match next {
            Some(unit) => Pass::Writing {
                counter,
                staged,
                unit,
                retries,
            },
            None => {
                self.end_walk(owner);
                owner.release_unit_turn();
                self.end_stage(staged);
                self.abandon(counter)
            }
        }
    }

    /// Mints the pass's proof, reads the capture epoch after it, and submits the Publish over the duties' read. A
    /// pass whose last view failed to read this tenure's shard record, or whose lane holds a job, waits here with
    /// its stage: the Publish goes to an idle lane, as the open's writes and the page jobs do, so a view that falls
    /// due waits behind at most one lane job (POLL-WITHIN-WINDOW).
    fn prove<'a, D: Disk, T: Datagrams<'a>>(
        &mut self,
        owner: &mut Owner<'_, 'a, '_, P, D, T>,
        counter: u32,
        mut staged: StagedCheckpoint,
    ) -> Pass {
        if !self.writing && matches!(self.possible, Set::Here(_)) && self.halted(owner) {
            self.end_stage(staged);
            self.release(owner);
            return self.abandon(counter);
        }
        let here = self.lane.outstanding() == 0
            && self.viewed_tenure
            && matches!(self.possible, Set::Here(_));
        let read = match &self.read {
            Some(read) if here && !self.roll_sealed() => read.clone(),
            _ => return Pass::Proving { counter, staged },
        };
        let storage = owner.storage();
        let tenure = (owner.tenure().shard(), owner.tenure().get());
        let cut = match storage.cut_intact(tenure, counter) {
            Ok(cut) => cut,
            Err(CaptureError::Unavailable) => return Pass::Proving { counter, staged },
            Err(_) => {
                self.end_stage(staged);
                return self.abandon(counter);
            }
        };
        // The module header states why this read satisfies the caller duty of `checkpoint::publish`.
        let epoch = storage.capture_epoch();
        #[cfg(test)]
        let epoch = match STALE_EPOCH.with(std::cell::Cell::get) {
            true => crate::storage::checkpoint::CaptureEpoch(epoch.0.wrapping_sub(1)),
            false => epoch,
        };
        // Every unit read back equal, so the Publish needs no unit bytes, and the tenure keeps the buffers.
        self.keep(staged.take_units());
        let publish = Publish {
            possible: self.take_set(),
            read,
            own: owner.tenure().target(),
            cut,
            epoch,
            staged,
            loss: owner.loss_word(),
        };
        match self.lane.submit(Job::Publish(Box::new(publish))) {
            Ok(()) => {
                self.writing = true;
                Pass::Publishing { counter }
            }
            Err(job) => {
                let Job::Publish(publish) = *job else {
                    unreachable!("the lane returns the job it refused")
                };
                self.returned(publish.possible);
                Pass::Proving {
                    counter,
                    staged: publish.staged,
                }
            }
        }
    }

    /// Adopts a Publish's completion as the turn's one transition, to `Finishing`. A store error may follow a request that
    /// committed, so the next view's read of this tenure replaces the duties' read, and after a first Publish over a
    /// record that named no checkpoint the open runs again from the view: a Confirm settles the set and the suffix
    /// opens when the Publish committed. A first Publish refused before any request leaves the suffix required and
    /// closed, so the tenure's FILLs and removals refuse until the next pass publishes. A tenure whose open settled
    /// with the log closed runs its open again after this Publish: from `Opening` when the Publish returns
    /// `Ok(read)`, and from the view after a store error, as after a first Publish; a Publish refused before any
    /// request keeps the log closed until a later Publish.
    pub(super) fn published(
        &mut self,
        mut possible: PossiblyNamed,
        staged: StagedCheckpoint,
        published: Result<Read<ShardRecord>, WriteRefused>,
    ) {
        self.writing = false;
        let submitted = staged.named();
        let slot = staged.slot();
        staged.abandon(&mut possible);
        self.returned(possible);
        let prior = (self.read.as_ref()).map(|read| read.value().checkpoint);
        let first = prior.is_some_and(|prior| prior.is_none());
        let capture = self.counts();
        let Pass::Publishing { counter } = capture.pass else {
            unreachable!(
                "PossNamedCoversStore: a Publish completes only the pass that submitted it"
            )
        };
        (capture.pass, capture.landed) = (Pass::Finishing { counter }, true);
        #[cfg(test)]
        {
            capture.refusal = published.as_ref().err().copied();
            capture.published += u64::from(published.is_ok());
        }
        let result = match &published {
            Ok(read) => Published::Acknowledged(*read.value()),
            Err(WriteRefused::Store(_)) => Published::Store,
            Err(_) => Published::Refused,
        };
        let open_again = std::mem::take(&mut self.open_again);
        match published {
            Ok(read) => {
                self.publication_settled();
                self.step_behind_publish();
                self.read = Some(read);
                self.unsettled = None;
                self.wrote = vec![submitted];
                if first || open_again {
                    self.reopen(Open::Opening);
                }
            }
            Err(refusal) => {
                self.counts().abandoned += 1;
                if let WriteRefused::Store(error) = refusal {
                    self.read = None;
                    // The record may name this checkpoint only where the request may have committed.
                    if error.may_commit() {
                        self.wrote.push(submitted);
                    }
                    if let Some(prior) = prior {
                        let unsettled = self.unsettled.get_or_insert(Unsettled {
                            prior,
                            submitted: Vec::new(),
                        });
                        unsettled.submitted.push(submitted);
                    }
                    if first || open_again {
                        self.reopen(Open::Viewing);
                    } else {
                        self.settling = Some(slot);
                    }
                    if error.may_commit() {
                        self.view_at = 0;
                    }
                } else {
                    self.open_again = open_again;
                }
            }
        }
        self.planned_pass(Some(counter), result);
    }

    fn halted<'a, D: Disk, T: Datagrams<'a>>(&self, owner: &Owner<'_, 'a, '_, P, D, T>) -> bool {
        self.open == Open::Stopped || closed_to_writes(owner)
    }

    /// Ends the pass, retrying while the capture mutex is busy. A pass the storage already ended ends in the policy.
    /// A pass that started while a publication was due and ended with it still due, its Publish refused or never
    /// submitted, holds the next start one view period, as a refused start does; a publication that came due while
    /// another pass ran starts the next pass on the next turn. Where the duties' read names no checkpoint, so that
    /// the publication is the one a cold open made due, the policy's time ceiling ends that hold where it comes due
    /// first: the retry starts at the earlier of one view period and the ceiling, and under a ceiling shorter than
    /// one view period no later than the ceiling alone would place it. Behind a Publish that ended in a store error
    /// the duties hold no read until the next view, and the base of the unsettled Publish names what the read
    /// named. A pass that writes a unit of its stage spends its slot, whether or not it publishes: where the pass
    /// that served a cold open's publication staged a unit write, no view period is held and the retry waits for
    /// the time ceiling, so the due publication spends the tenure's slots no faster than the ceiling does. A start
    /// that a planned exit asks for is not held by that wait.
    fn finish<'a, D: Disk, T: Datagrams<'a>>(
        &mut self,
        owner: &Owner<'_, 'a, '_, P, D, T>,
        counter: u32,
        now: u64,
    ) -> Pass {
        let view_us = self.periods.view_us;
        let cold = match &self.read {
            Some(read) => read.value().checkpoint.is_none(),
            None => (self.unsettled.as_ref()).is_some_and(|unsettled| unsettled.prior.is_none()),
        };
        let capture = self.counts();
        match owner.storage().finish_capture(&mut capture.policy, counter) {
            Ok(()) => {}
            Err(CaptureError::Unavailable) => return Pass::Finishing { counter },
            Err(_) => capture.policy.finished(),
        }
        let spent = std::mem::take(&mut capture.spent);
        if let (Some(from), Some((proved, runs))) = (capture.units_from, capture.proved.take()) {
            let written = proved.saturating_sub(from);
            let beside = now.saturating_sub(capture.began).saturating_sub(written);
            capture.measured = Some((written.div_ceil(runs.max(1)), beside));
            capture.ended = now;
        }
        if std::mem::take(&mut capture.serving_due) && capture.publish_due {
            if cold && spent {
                capture.waits_ceiling = true;
            } else {
                capture.start_at = capture.start_at.max(now.saturating_add(view_us));
                capture.ceiling_ends_hold = cold;
            }
        }
        Pass::Idle
    }

    fn abandon(&mut self, counter: u32) -> Pass {
        self.planned_pass(Some(counter), Published::Refused);
        self.counts().abandoned += 1;
        Pass::Finishing { counter }
    }

    /// Takes the set back from a job and refreshes the quarantine gauge.
    pub(super) fn returned(&mut self, possible: PossiblyNamed) {
        self.quarantine = Pressure::unresolved(&possible);
        self.possible = Set::Here(possible);
    }

    fn here_mut(&mut self) -> &mut PossiblyNamed {
        match &mut self.possible {
            Set::Here(possible) => possible,
            Set::Unbuilt | Set::Away => {
                panic!("PossNamedCoversStore: a reservation ends over the set on the owner thread")
            }
        }
    }

    pub(super) fn here(&self) -> &PossiblyNamed {
        match &self.possible {
            Set::Here(possible) => possible,
            Set::Unbuilt | Set::Away => {
                panic!("PossNamedCoversStore: a unit command reads the set on the owner thread")
            }
        }
    }

    /// Ends `staged` over the set, which quarantines its slot once a unit write exposed it, refreshes the gauge, and
    /// keeps the stage's unit buffers for the next encode.
    fn end_stage(&mut self, mut staged: StagedCheckpoint) {
        let units = staged.take_units();
        let mut possible = self.take_set();
        staged.abandon(&mut possible);
        self.returned(possible);
        self.keep(units);
    }

    /// Keeps `units`, an ended stage's buffers, with the kept buffers the stage did not take.
    fn keep(&mut self, mut units: Units) {
        let capture = self.counts();
        units.append(&mut capture.kept);
        capture.kept = units;
    }

    /// Gives the kept unit buffers to the volume's helpers to free; the budget no longer counts them.
    fn release<'a, D: Disk, T: Datagrams<'a>>(&mut self, owner: &mut Owner<'_, 'a, '_, P, D, T>) {
        let units = std::mem::take(&mut self.counts().kept);
        let accepted = owner.discard(Leftovers {
            saved: Vec::new(),
            units,
        });
        self.counts().yielding |= accepted;
    }

    /// Frees the kept unit buffers of a tenure whose open stopped or whose owner's authority withdrew or closed. The
    /// duties call it on each turn that adopts a view's completion, so a halted tenure with no pass running frees
    /// them at its next view.
    pub(super) fn release_halted<'a, D: Disk, T: Datagrams<'a>>(
        &mut self,
        owner: &mut Owner<'_, 'a, '_, P, D, T>,
    ) {
        let kept = (self.capture.as_ref()).is_some_and(|capture| !capture.kept.is_empty());
        if kept && self.halted(owner) {
            self.release(owner);
        }
    }

    /// Empties the copy of a pass that ends before its encode and keeps its chunks for the next walk; the volume's
    /// helpers free its side list.
    fn retire<'a, D: Disk, T: Datagrams<'a>>(
        &mut self,
        owner: &mut Owner<'_, 'a, '_, P, D, T>,
        mut cut: Cut,
    ) {
        let saved = cut.recycle();
        self.counts().spare = cut;
        owner.discard(Leftovers {
            saved,
            units: Vec::new(),
        });
    }
}

/// `More` carries the copy with unvisited slots. `Done` carries the whole cut and its byte count outside the side
/// list's charge. `Abandoned` carries the copy to empty; its `side_list` is `true` when the turn's visit read the
/// pass's side-list mark set or left it unread.
pub(super) enum Walked {
    More(Cut),
    Done(Cut, usize),
    Abandoned { cut: Cut, side_list: bool },
}

/// The budget a walk turn of `cut` runs under while the tenure keeps `kept` bytes of unit buffers: the capture
/// `budget` with those bytes charged, or `None` when `budget` holds the copy and the turn's reservations
/// ([`Cut::turn_reserve`]) only without them, so the kept buffers yield their bytes.
pub(super) fn turn_budget(budget: EngineBudget, kept: usize, cut: &Cut) -> Option<EngineBudget> {
    let mut held = budget;
    let room = (cut.bytes().saturating_add(cut.turn_reserve())).saturating_add(kept);
    let mut scratch = budget;
    (kept == 0 || scratch.charge(room).is_ok()).then(|| {
        held.charge(kept)
            .expect("the budget holds the kept bytes with the turn's room");
        held
    })
}

/// Visits one batch of `slots` slots, then, once the cursor passed the last slot, takes the side list. The copy packs each
/// member into word chunks of a fixed size, so a turn's copy moves no member of an earlier turn, and it reserves a
/// chunk only when the budget holds the copy with it: a copy the budget or the allocator cannot hold ends the pass
/// abandoned. The side list's entries move into the cut under the policy's own charge. The encode later checks the
/// copy and its units together and refuses the stage when they do not fit.
pub(super) fn walk_turn<P: Platform>(
    storage: &crate::storage::Storage<P>,
    budget: EngineBudget,
    (counter, slots): (u32, usize),
    mut cut: Cut,
) -> Walked {
    let mut copied = true;
    let visited = storage.capture_visit_marked(counter, slots, |entry| {
        copied = copied && cut.push(entry, &budget).is_ok();
    });
    match visited {
        // `copied` turns false only inside the sink, which `capture_visit_marked` runs for an unabandoned pass.
        _ if !copied => Walked::Abandoned {
            cut,
            side_list: false,
        },
        Ok(0) => match storage.capture_saved(counter) {
            Ok(saved) => {
                cut.save(saved);
                if let Some(pair) = storage.capture_key_pair() {
                    cut.key(pair);
                }
                let input = cut.bytes();
                Walked::Done(cut, input)
            }
            Err(CaptureError::Unavailable) => Walked::More(cut),
            Err(_) => Walked::Abandoned {
                cut,
                side_list: false,
            },
        },
        Ok(_) => Walked::More(cut),
        Err(Unvisited {
            error: CaptureError::Unavailable,
            ..
        }) => Walked::More(cut),
        Err(Unvisited { side_list, .. }) => Walked::Abandoned {
            cut,
            side_list: side_list != SideMark::Clear,
        },
    }
}

/// Whether a pass writes its stage while it walks its cut.
fn streams() -> bool {
    #[cfg(test)]
    return STREAMS.with(std::cell::Cell::get);
    #[cfg(not(test))]
    true
}

/// The capture policy's nanoseconds for the duties' turn time `now` in microseconds.
pub(super) fn nanos(now: u64) -> u64 {
    now.saturating_mul(1_000)
}
