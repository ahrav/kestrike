//! The capture pass of a serving tenure: one walk of the membership at a cut, the stage's slot reservation, the
//! cut's whole encode on the recovery helpers, one checkpoint-unit command at a time to write and read back every
//! unit, or two where the pass's policy pairs them ([`CapturePolicy::pairs`]), then the Publish on the store lane. A
//! turn makes at most one transition of the pass beside the adoption of its write behind, and stages at most two unit
//! commands.
//!
//! Invariants:
//!
//! - PossNamedCoversStore: the owner thread reserves the stage's slot in the duties' one [`PossiblyNamed`] before it
//!   dispatches the encode, and the encode carries that reservation and the cut alone, so the set stays on the
//!   owner thread while the helpers encode and a suffix step may take it to the lane meanwhile. The Publish moves
//!   the set to the lane and holds the duties' one shard-record slot while it runs. A reservation, a refused
//!   stage's release and the end of a stage take the set on the owner thread: the pass waits in its dispatch, its
//!   encode's adoption and at [`Unit::Ended`] while a suffix step holds the set.
//! - RESERVED-APART: a suffix step leaves the duties a [`UnitTerms`], and the pass's unit commands go on over it while the
//!   step runs. The step changes neither the layout nor the reservation, and the owner thread reads the stray mark
//!   itself. The set that returns judges the stage again at its next write and at its Publish. A certify leaves no
//!   [`UnitTerms`], so the pass's commands wait for it, and a unit command fails the single-holder check while a Publish,
//!   a Confirm or an Open holds the set.
//! - STORE-OFF-POLL: the encode runs on a helper thread and the Publish on the lane thread. The walk, the unit
//!   commands and the proof run on the owner thread, and the lane thread runs the pass's one store request.
//! - `ReservedBeforeWrite`, `VerifiedBeforePublish`: every unit write goes to the stage's reserved slot under the
//!   pass's live counter, and the Publish is submitted once every unit read back equal, with the proof and the
//!   capture epoch the owner thread read directly before the submit.
//! - `OneReadBackOut`: a run's read-back waits for the result of the run's write and of the read-back ahead of it, and
//!   the Publish for the last read-back, so a paired pass has out one read-back and the write of the run behind it.
//! - `QuarantineUntilBarrier`: a pass that ends unpublished after a unit write abandons its stage, which quarantines
//!   the slot; a Publish whose outcome is unknown leaves its slot possibly named until a later success settles it.
//! - `CeilingNeedsChange`: a current checkpoint defers a start that the policy's triggers alone make due. The
//!   checkpoint is current while the duties' read names a checkpoint of this tenure and the open suffix log holds
//!   at most the policy's `defer_blocks` blocks from that read's cut ([`SuffixLog::blocks_from`]). The deferred
//!   start restarts the policy's ceiling ([`CapturePolicy::unchanged`]) and the owner's age of that checkpoint
//!   ([`Owner::checkpoint_current`]), both at the turn's sample (TURN-SAMPLE in `duties.rs`), and leaves the pass
//!   idle. So between deferrals the age a report carries counts
//!   up to one ceiling while the checkpoint remains current. A turn on which those triggers alone make a start
//!   due and the duty reaches no decision restarts the owner's age alone where the checkpoint is current: a turn
//!   whose last view did not read the tenure's record, as in a store outage, and a turn on which a planned exit
//!   holds every elective start, while a restart is accepted or a planned exit runs. Such a turn leaves the
//!   policy, its ceiling and every hold of a start as they stand, and reads the log at most once a view period,
//!   so through an outage or a requested exit the age of an unchanged tenure restarts about once a view period.
//!   A try of that reading that finds the capture mutex held counts among the pool's lost tries. No decision of
//!   the duties or the owner reads the age. The age of an unchanged tenure keeps counting where neither a
//!   deferral nor such a turn comes: between two ceilings, while the open has not reached `Opened`, while the
//!   duties hold no read of the record behind a Publish, a suffix step or a planned exit's certify whose store
//!   call failed, while a settling write waits, while the tenure owes a publication, which `publish_ahead` can
//!   make due from the log's pace while the checkpoint is current, while a roll is due at the tenure's bound and
//!   the log stands within the exit reach of the tenure's cut, where the start ends at its reading of the log
//!   ahead (`publish_ahead`), and once the tenure refuses every later start, as with its storage off `Live`. A
//!   turn on which a lane job holds the set makes no such reading, and the next turn makes it.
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
//! - `SideListCoversSnapshot`: [`Duties::capturing`] admits a policy whose side list holds at least
//!   `min(n_max, slot_bound)` entries, the most members of one pass's snapshot. An owner removes up to
//!   [`INVALIDATIONS`] residents a turn through its held INVALIDATE pairs and the walk visits the policy's
//!   `walk_slots` a turn, [`UNIT_ENTRIES`] or [`WALK_SLOTS_MOST`], so removals ahead of the cursor can reach every member
//!   of the snapshot.
//! - `WalkShare`: a walk takes a batch of at most [`WALK_BATCH`] slots between two samples of the storage clock and
//!   then rests 19 times the time between those samples. The 19:1 rest-to-work ratio targets 5% of the owner's
//!   thread time. A rest lasts at most [`WALK_REST_MOST_US`] microseconds.
//! - `WalkByRoom`: under a policy that rests its walk by the journal's room ([`CapturePolicy::by_room`]), the
//!   target ratio follows that room: from 19:1 down to 1:1, as [`WalkRoom::parts`] reckons that the walk ends while
//!   the log has blocks left for the units, the encode and the Publish behind it. The reckoning takes the last
//!   measured pass and the fastest pace read of the log. So a walk can rest where one by 19:1 would have stopped
//!   resting, and a device that slows or a log that quickens inside that pass can fill the log ahead of its end. Where
//!   a reading lacks, the walk rests 19:1 until the blocks left reach the margin and half of what the pass lets in, and
//!   not at all from there. A walk that was given no rest takes none to its end: each turn is one visit of the policy's
//!   slots with no sample of the clock.
//! - `WalkInAir`: inside its rest a walk by the journal's room takes one batch of at most [`WALK_BATCH`] slots on a
//!   turn that took nothing ([`Owner::took_nothing`]): no datagram received, none sent, no PUT published. The duties'
//!   turn runs behind the owner's poll of the same sample, so that turn is the one that just ended. An upload that
//!   comes meanwhile waits for that batch at the most, and the batch is booked against the walk's share
//!   ([`WalkShare::lends`]). So the walk does not rest in an idle thread, and a load that grows behind it finds it
//!   further along. A due turn, a turn that took something and a walk whose last reading of the room lacked go by the
//!   share alone. Turns that take hits or a peer's probes lend nothing.
//! - `StandingServesExit`: A transfer, a requested restart, or a roll that falls due during a pass can use the
//!   standing checkpoint.
//! - The epoch the owner thread reads before the submit is the one [`checkpoint::publish`] requires its caller to
//!   read at the call. A pass starts only once the open reached `Opened`, which follows `Live`; a storage attaches
//!   once, and its attach, every restored install and its load commit run before `Live`. So no replacement of the
//!   membership runs between that read and the settlement of the Publish's write, including a write whose outcome
//!   is unknown until a later own exact-version success.
//!
//! [`checkpoint::publish`]: crate::storage::checkpoint::publish
//! [`SuffixLog::blocks_from`]: crate::storage::recovery::suffix::SuffixLog::blocks_from

use super::super::exit::{Exit, Rerun};
use super::super::lane::{Job, Publish};
#[cfg(test)]
use super::super::lane::{PASS_HOOK, Point};
use super::super::plan::SUFFIX_REGION;
use super::{Duties, Open, Set, Unsettled, closed_to_writes};
use crate::failover::planned::Published;
use crate::failover::records::{NamedCheckpoint, ShardRecord, UNIT_ENTRIES};
use crate::failover::report::{Captures, Gauge, Pressure};
use crate::net::{Datagrams, INVALIDATIONS, Owner};
use crate::storage::checkpoint::{
    self, Checkpoint, Cut, PER_UNIT, PossiblyNamed, ReserveRefusal, StageRefusal, StagedCheckpoint,
    UnitTerms, Units, WriteRefused,
};
use crate::storage::store::{Read, Store, WatermarkLog};
use crate::storage::{
    CaptureError, CapturePolicy, Disk, Encode, Encoded, EngineBudget, Panicked, Platform,
    Readiness, SideMark, UnitDone, UnitRefused, Unvisited, WALK_SLOTS_MOST,
};

/// The pass retries three consecutive failed commands or mismatches and abandons on the fourth. A read-back resets
/// the count when its first unit matches.
const UNIT_RETRIES: u32 = 3;

pub(super) const WALK_BATCH: usize = 64;
pub(super) const WALK_SHARE: u64 = 20;
pub(super) const WALK_REST_MOST_US: u64 = 1_000;
/// The part of half the log's region that a walk by the journal's room keeps back beside the margin.
pub(super) const WALK_SPARE: u64 = 16;
/// The part of the time behind the walk that [`WalkRoom::parts`] adds to it.
const BEHIND_SPARE: u64 = 4;
/// The least nanoseconds that the reckoning of a walk by the journal's room gives a unit: the interval of a pressed pass
/// ahead of the faster one that such a pass goes at. A command that ends late inside that interval held no pass up then,
/// and a walk that counts it leaves the room that the units behind it need.
const WALK_UNIT_NS: u64 = 15_360;
/// The windows of the log's head that a walk by the journal's room reads in a view period.
const LIVE_A_VIEW: u64 = 16;
/// The part of its slots that a walk has timed before their time tells of the slots ahead.
const TIMED_TELLS: u64 = 256;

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
    /// The turns on which the unit cells refused the pass's unit command `Busy`.
    #[cfg(test)]
    pub(super) busy: u64,
    #[cfg(test)]
    pub(super) published: u64,
    /// The last Publish's refusal.
    #[cfg(test)]
    pub(super) refusal: Option<WriteRefused>,
    /// This turn's adoption of a Publish completion moved the pass.
    landed: bool,
    /// The tenure owes a publication that no Publish has settled since: a suffix step reported one due, the tenure's
    /// suffix reservation was refused, which leaves the log closed until a Publish commits, the tenure opened cold,
    /// over a record that names no checkpoint, and owes its first publication from that open, a start found the
    /// volume replacing a lost unit, holding its fills for a Publish, or taking fills while the units its load
    /// left out stay held until one settles ([`Duties::start`]), or the start's reading
    /// of the log ahead found one due while the set held a spare slot ([`Duties::publish_ahead`]). The tenure's
    /// entry reports it as `publication_due`.
    pub(super) publish_due: bool,
    /// The running pass started while a publication was due, so it serves that publication.
    pub(super) serving_due: bool,
    /// `looked` records how many views had been submitted when a start held by `StartBehindView` first read the
    /// log. `viewed_behind_look` clears `looked` when it observes that a view submitted after that read has
    /// completed. Each pass start also clears `looked`.
    pub(super) looked: Option<u64>,
    /// The earliest turn time at which a due turn that reaches no decision next reads whether the checkpoint is
    /// current (`CeilingNeedsChange`): one view period behind its last reading. The stamp is set ahead of the try
    /// of the capture mutex, so it stands whether or not the try read the log. That arm of `start` alone reads and
    /// writes it.
    rereads_at: u64,
    /// `looks` counts time-ceiling starts that read the slot list and the log, and the readings of the log that a
    /// due turn that reaches no decision makes for the owner's age.
    #[cfg(test)]
    pub(super) looks: u64,
    /// The last walk's copy, emptied: the next walk fills the chunks it reserved under the budget.
    pub(super) spare: Cut,
    /// The unit buffers of the last stage and the kept buffers it did not take, which the next encode writes before
    /// it allocates. They count against the budget, [`PER_UNIT`] bytes each, in every check while the tenure holds
    /// them; the tenure frees them once it withdraws or its open stops, once the policy refuses every later start,
    /// when its walk needs their bytes, and when a walk turn ends the pass abandoned.
    pub(super) kept: Units,
    /// The volume's capture pool is discarding kept unit buffers. They remain allocated until
    /// [`Owner::discarded`] reads `true`, so the walk waits for that before reserving a chunk against those bytes.
    yielding: bool,
    /// `dropped` requests abandonment of the running pass (`StandingServesExit`).
    pub(super) dropped: bool,
    began: u64,
    units_from: Option<u64>,
    proved: Option<(u64, u64, u64)>,
    pub(super) measured: Option<(u64, u64)>,
    measured_units: u64,
    /// The turn time from which the running pass has had a unit command out, `None` while it has none out.
    out_from: Option<u64>,
    /// `runs_us` accumulates the microseconds in which the running pass has one unit command out or two. The waits
    /// between a pass's runs, with no command out, count nothing.
    runs_us: u64,
    /// The storage's eviction total at the running pass's start.
    began_evicted: u64,
    /// `calm` holds the storage's eviction total at the start of the last measured pass if the total stayed constant
    /// throughout that pass, or if the preceding measured pass was calm and both passes began with the same eviction
    /// total. A tenure's first measured pass is also calm if it began with an eviction total of zero.
    calm: Option<u64>,
    pub(super) share: WalkShare,
    /// What the running pass and the last measured one tell a walk by the journal's room.
    room: RoomPass,
    told: Told,
    /// `walking_ns` accumulates the running walk's batch time in nanoseconds and becomes `None` at the first
    /// unsampled turn.
    walking_ns: Option<u64>,
    walked_ns: u64,
    /// The running pass started on a turn whose projection read the log's head as moving.
    began_moving: bool,
    /// `timed` stays true after the tenure measures its first pass that began with a moving head.
    timed: bool,
    /// `earlier` stores the two passes preceding `measured`, newest first, each with its `measured_units`.
    /// Unfilled slots contain `(0, 0, 0)`.
    pub(super) earlier: [(u64, u64, u64); 2],
    pub(super) pace: Pace,
    pub(super) lets: u64,
    /// `asked` records the inputs of the projection's last run. `due_ahead` records whether that run found a
    /// publication due ahead of the log, and `lets` holds the same run's count.
    asked: Option<Asked>,
    due_ahead: bool,
    /// The time from which [`Duties::publish_ahead`] reads the log again.
    pub(super) ahead_at: u64,
    pub(super) slow: bool,
    pub(super) paced_lets: u64,
    pub(super) apart: bool,
    takes_ns: u64,
    pass_ns: u64,
    pub(super) took_us: u64,
    turns: u64,
    pub(super) turn_us: u64,
    capacity_from: Option<Option<u64>>,
    ended: u64,
    /// The suffix LSN that the running pass sealed at its start, the members that its walk has copied, and how it ends
    /// as it stands.
    cut: u64,
    members: u64,
    outcome: Result<(), Unpublished>,
    /// The last two passes that ended, the older one first. A due publication starts a pass on the turn behind an end,
    /// so a caller that looks at times can find two.
    ends: [Option<PassEnd>; 2],
    #[cfg(any(test, feature = "measure"))]
    passes: Passes,
    /// The thread that ran the last encode.
    #[cfg(test)]
    pub(super) encoded_on: Option<String>,
}

impl Capture {
    pub(super) fn lets(&self, head: u64) -> u64 {
        let lets = match self.slow {
            true => self.paced_lets,
            false => self.lets,
        };
        match lets {
            0 => 0,
            lets => lets.max(self.pace.let_in(head)),
        }
    }
}

/// A checkpoint that a shard record names, with the checkpoint family version of its slot.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct NamedVersion {
    pub named: NamedCheckpoint,
    /// `None` where the version is unread.
    pub version: Option<u32>,
    /// Whether the running tenure published the checkpoint.
    pub published: bool,
}

impl NamedVersion {
    pub fn covers(&self, later: &Self) -> bool {
        (self.named.session, self.version) == (later.named.session, later.version)
    }
}

impl std::fmt::Display for NamedVersion {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        let NamedCheckpoint {
            slot,
            session,
            capture,
            units,
        } = self.named;
        write!(
            f,
            "checkpoint: slot {slot} session {session} capture {capture} units {units} version "
        )?;
        match self.version {
            Some(version) => write!(f, "{version}")?,
            None => f.write_str("unread")?,
        }
        f.write_str(match self.published {
            true => " published",
            false => " opened, none published yet",
        })
    }
}

/// Why a pass ended with no checkpoint published, as [`PassEnd`] names it in one word.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Unpublished {
    /// The tenure ended while the pass ran. A Publish on its way can still commit.
    Stopped,
    /// The walk could not go on: a full side list, no memory under the budget, or a membership replaced under it.
    Walk,
    /// The stage got no slot, no memory or no place for its encode, or its encode panicked.
    Stage,
    /// A unit command failed or read back unequal past its retries, or could not be staged.
    Unit,
    /// The cut did not stay intact, so the pass has no proof.
    Proof,
    /// The Publish was refused, by its own checks or by the store.
    Refused,
    /// The Publish has no known outcome, so it may have committed.
    Unknown,
    /// A planned exit uses the standing checkpoint (`StandingServesExit`).
    Dropped,
    /// The owner stopped serving or the storage closed to writes.
    Halted,
}

/// A capture pass at its end. The owner's program writes each as one line.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct PassEnd {
    pub capture: u32,
    pub published: Result<(), Unpublished>,
    /// The turn clock's time from the pass's start to its end.
    pub began_us_ago: u64,
    /// The suffix LSN that the pass sealed at its start.
    pub cut: u64,
    /// The suffix log's head at the pass's end, and the most blocks that a checkpoint's cut may lie behind it for a
    /// planned exit to use that checkpoint. `None` where the storage closed ahead of the end.
    pub log: Option<(u64, u64)>,
    /// The members that the walk copied: the whole snapshot, or a part where the pass ended in its walk.
    pub objects: u64,
}

impl std::fmt::Display for PassEnd {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        let published = match self.published {
            Ok(()) => "yes",
            Err(Unpublished::Stopped) => "no:stopped",
            Err(Unpublished::Walk) => "no:walk",
            Err(Unpublished::Stage) => "no:stage",
            Err(Unpublished::Unit) => "no:unit",
            Err(Unpublished::Proof) => "no:proof",
            Err(Unpublished::Refused) => "no:refused",
            Err(Unpublished::Unknown) => "no:unknown",
            Err(Unpublished::Dropped) => "no:dropped",
            Err(Unpublished::Halted) => "no:halted",
        };
        let said = |block: Option<u64>| block.map_or("none".to_owned(), |block| block.to_string());
        write!(
            f,
            "pass: capture={} published={published} began_us_ago={} cut={} head={} objects={} reach={}",
            self.capture,
            self.began_us_ago,
            self.cut,
            said(self.log.map(|(head, _)| head)),
            self.objects,
            said(self.log.map(|(_, reach)| reach))
        )
    }
}

/// The tenure's passes. `last_us` is the turn-clock time from the start to the end of the pass that ended last, a pass
/// that ended unpublished among them.
#[cfg(any(test, feature = "measure"))]
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq)]
pub(crate) struct Passes {
    pub(crate) begun: u64,
    pub(crate) ended: u64,
    pub(crate) last_us: u64,
}

/// One capture pass, from its start to the end [`finish_capture`](crate::storage::Storage::finish_capture) records.
#[derive(Debug)]
pub(super) enum Pass {
    Idle,
    /// The policy's `walk_slots` caps the number of slots the walk visits per turn.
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
        behind: Behind,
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

impl Pass {
    fn counter(&self) -> Option<u32> {
        match self {
            Self::Idle => None,
            Self::Walking { counter, .. }
            | Self::Walked { counter, .. }
            | Self::Encoding { counter }
            | Self::Writing { counter, .. }
            | Self::Proving { counter, .. }
            | Self::Publishing { counter }
            | Self::Finishing { counter } => Some(*counter),
        }
    }
}

impl Capture {
    fn end_of(&self, counter: u32, log: Option<(u64, u64)>, now: u64) -> PassEnd {
        PassEnd {
            capture: counter,
            published: self.outcome,
            began_us_ago: now.saturating_sub(self.began),
            cut: self.cut,
            log,
            objects: self.members,
        }
    }

    /// Counts the time with a unit command out, from the turn that leaves one out to the turn that leaves none.
    fn commands_out(&mut self, out: bool, now: u64) {
        match (out, self.out_from.take()) {
            (true, from) => self.out_from = from.or(Some(now)),
            (false, from) => self.runs_us += from.map_or(0, |from| now.saturating_sub(from)),
        }
    }

    /// Records why the running pass publishes nothing. The first reason stands.
    fn unpublished(&mut self, why: Unpublished) {
        if self.outcome == Err(Unpublished::Stopped) {
            self.outcome = Err(why);
        }
    }
}

#[cfg(any(test, feature = "measure"))]
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq)]
pub(crate) struct PassAt {
    pass: Option<(u8, u32, Option<Unit>, u32)>,
    stepping: bool,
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
    /// The pass has given up and waits for the result of its write behind.
    Ended,
}

/// The write of the run behind [`Unit`]'s run, which a pass that pairs its commands stages while that run's
/// read-back is out. `Written(at)` awaits the result of the write that starts at `at`, `Landed(at, end)` holds
/// `at..end` for its read-back, and `Failed(at)` leaves the run's next write to the turn that reaches it.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(super) enum Behind {
    None,
    Written(u32),
    Landed(u32, u32),
    Failed(u32),
}

#[cfg(test)]
impl Pass {
    /// The point the pass stands at, `None` while it moves between two of them. A unit whose write failed was
    /// submitted, so its retry stands at none.
    fn point(&self) -> Option<Point> {
        match self {
            Self::Idle => Some(Point::Idle),
            Self::Walked { .. } => Some(Point::WalkDone),
            Self::Writing {
                unit: Unit::Write(at),
                retries: 0,
                ..
            } => (*at > 0).then_some(Point::UnitWritten(*at)),
            Self::Proving { .. } => Some(Point::UnitsVerified),
            _ => None,
        }
    }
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
    /// Setting `ADMIT_ARENA` to `true` bypasses the `SequenceArena` refusal in tests.
    pub(super) static ADMIT_ARENA: std::cell::Cell<bool> = const { std::cell::Cell::new(false) };
    /// Setting `ADMIT_SIDE_LIST` to `true` bypasses the `SideList` refusal in tests.
    pub(super) static ADMIT_SIDE_LIST: std::cell::Cell<bool> = const { std::cell::Cell::new(false) };
    /// `UNSEEN` makes [`Asked::moved_from`] treat selected inputs as unchanged. Bit 0 selects `log.head`; subsequent
    /// bits follow field order.
    pub(super) static UNSEEN: std::cell::Cell<Option<u16>> = const { std::cell::Cell::new(None) };
    /// `AHEAD_TURNS` counts the thread's turns that read the kept projection, the turns that ran it, and the
    /// turns whose kept answer differed from a run on the turn's inputs.
    pub(super) static AHEAD_TURNS: std::cell::Cell<(u64, u64, u64)> =
        const { std::cell::Cell::new((0, 0, 0)) };
    /// `AHEAD_READS` counts the thread's turns that reach the read of the log for a publication ahead.
    pub(super) static AHEAD_READS: std::cell::Cell<u64> = const { std::cell::Cell::new(0) };
    pub(crate) static KEYED_ALONE: std::cell::Cell<bool> = const { std::cell::Cell::new(false) };
    pub(super) static TELLS_THE_BUILD_S: std::cell::Cell<bool> = const { std::cell::Cell::new(false) };
}

/// Why [`Duties::capturing`] refuses a capture policy.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum CaptureRefusal {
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
    /// times 1,000. A pass's start, its pacing and its retry are each due on that sample, the reading of the turn's
    /// start, and so can come one turn late (TURN-SAMPLE in `duties.rs`). The windows of the journal's block rate
    /// and the times measured of a pass, on which a publication ahead and a pass's press are decided, each span
    /// two such samples, and so does the flag `moving` of `Pace::sample`, whether the log's head rose within the
    /// last view period, which with the blocks a pass lets in picks how many blocks ahead of a turning log's
    /// capacity a pass starts: a pause in either turn moves an estimate by that pause and can keep the flag set
    /// for a head that last rose up to that pause longer ago than the view period, and none of them judges a
    /// lease, a deadline or a stamp.
    /// `budget` is the capture's own headroom,
    /// held apart from the policy's side-list charge, which
    /// [`CapturePolicy::new`] took from the engine budget; the checks charge copies of it, so each pass reuses it.
    /// The tenure keeps the chunks of its last walk's copy and the unit buffers of its last stage between passes,
    /// inside that headroom, so the next walk and the next encode write into memory they already hold.
    ///
    /// Under such a policy a pass becomes due on the time ceiling or on a due publication, and `CeilingNeedsChange`
    /// can still defer the start that the ceiling alone brings. The duties feed the byte
    /// trigger no bytes a FILL changed; a start that serves a due publication feeds it the most a count holds, so
    /// that start is due whatever the ceiling. A pass that served a due publication and ended with it still due
    /// holds the next start one view period (`Duties::finish`). Behind a pass that served the publication a cold
    /// open made due, the time ceiling ends that hold where it comes due first, so that retry starts at the earlier
    /// of one view period and the ceiling; where that pass staged a unit write, which spends its slot whether or
    /// not it publishes, the retry waits for the ceiling alone. A publication is due once a suffix step sampled one, once the tenure's
    /// suffix reservation was refused, from the open of a cold tenure, whose opened record names no checkpoint, once
    /// a start found the volume replacing a lost unit, holding its fills for a Publish, or taking fills while the
    /// units its load left out stay held until one settles, and once the start's
    /// reading of the log ahead found one due while the set held a spare slot (`Duties::publish_ahead`),
    /// until a Publish settles it. The settle of a cold open marks its publication due where a policy stands by then
    /// (`Duties::settle`), so the caller sets the policy ahead of the duties' first turn. The duties pass
    /// `planned_restart` and `fill_stopped` as `true` for the pass a planned exit asks for and as `false` for every
    /// other. The paced interval spaces the pass's unit writes; the walk takes the side list before the first
    /// write, so the fast interval does not apply.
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
        let members = self.lane.storage().most_members(policy.n_max());
        let spare = Cut::provided(members, &budget);
        match self.set_capturing(policy, budget, spare) {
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
        spare: Cut,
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
        let slow = policy.paced_unit_ns() > policy.hurried_unit_ns();
        self.capture.get_or_insert(Capture {
            policy,
            budget,
            pass: Pass::Idle,
            start_at: 0,
            refused: 0,
            abandoned: 0,
            side_list: false,
            #[cfg(test)]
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
            rereads_at: 0,
            #[cfg(test)]
            looks: 0,
            spare,
            kept: Vec::new(),
            yielding: false,
            dropped: false,
            began: 0,
            units_from: None,
            proved: None,
            measured: None,
            measured_units: 0,
            out_from: None,
            runs_us: 0,
            began_evicted: 0,
            calm: None,
            share: WalkShare::default(),
            room: RoomPass::default(),
            told: Told::default(),
            walking_ns: None,
            walked_ns: 0,
            began_moving: false,
            timed: false,
            earlier: [(0, 0, 0); 2],
            pace: Pace::default(),
            lets: 0,
            asked: None,
            due_ahead: false,
            ahead_at: 0,
            slow,
            paced_lets: 0,
            apart: false,
            takes_ns: 0,
            pass_ns: 0,
            took_us: 0,
            turns: 0,
            turn_us: 0,
            capacity_from: None,
            ended: 0,
            cut: 0,
            members: 0,
            outcome: Err(Unpublished::Stopped),
            ends: [None; 2],
            #[cfg(any(test, feature = "measure"))]
            passes: Passes::default(),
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
    pub(crate) fn passing(&self) -> bool {
        (self.capture.as_ref()).is_some_and(|capture| !matches!(capture.pass, Pass::Idle))
    }

    /// The checkpoint that the restart's read of the shard record named, which an owner's warm load is given. A
    /// caller asks for it behind a warm open alone.
    #[cfg(test)]
    pub(crate) fn loaded_from<'a, D: Disk, T: Datagrams<'a>>(
        &self,
        owner: &mut Owner<'_, 'a, '_, P, D, T>,
    ) -> Option<NamedCheckpoint> {
        super::super::serve::named_read(owner)?.value().checkpoint
    }

    /// `pass_stepped` returns `true` if the pass or the suffix step differs from `stood`, and updates `stood`.
    #[cfg(any(test, feature = "measure"))]
    pub(crate) fn pass_stepped(&self, stood: &mut PassAt) -> bool {
        let capture = self.capture.as_ref();
        let walks = capture.is_some_and(|capture| {
            matches!(capture.pass, Pass::Walking { .. }) && !capture.yielding
        });
        let pass = capture.map(|capture| match &capture.pass {
            Pass::Idle => (0, 0, None, 0),
            Pass::Walking { counter, .. } => (1, *counter, None, 0),
            Pass::Walked { counter, .. } => (2, *counter, None, 0),
            Pass::Encoding { counter } => (3, *counter, None, 0),
            Pass::Writing {
                counter,
                unit,
                retries,
                ..
            } => (4, *counter, Some(*unit), *retries),
            Pass::Proving { counter, .. } => (5, *counter, None, 0),
            Pass::Publishing { counter } => (6, *counter, None, 0),
            Pass::Finishing { counter } => (7, *counter, None, 0),
        });
        let stands = PassAt {
            pass,
            stepping: self.stepping,
        };
        std::mem::replace(stood, stands) != stands || walks
    }

    /// The last two passes of the tenure that ended, the older one first. A later pass has a higher `capture`.
    pub fn pass_ends(&self) -> impl Iterator<Item = PassEnd> {
        let ends = self
            .capture
            .as_ref()
            .map_or([None; 2], |capture| capture.ends);
        ends.into_iter().flatten()
    }

    /// [`pass_ends`](Self::pass_ends) on the turn at `now` that ends the tenure, and behind them the pass that this
    /// end cuts off, where one runs.
    pub(in crate::host) fn last_passes<'a, D: Disk, T: Datagrams<'a>>(
        &self,
        owner: &Owner<'_, 'a, '_, P, D, T>,
        now: u64,
    ) -> Vec<PassEnd> {
        let running = self.capture.as_ref().and_then(|capture| {
            let counter = capture.pass.counter()?;
            let log = (owner.storage()).with_suffix(|log| (log.head(), log.exit_reach()));
            Some(capture.end_of(counter, log.ok(), now))
        });
        self.pass_ends().chain(running).collect()
    }

    #[cfg(any(test, feature = "measure"))]
    pub(crate) fn passes(&self) -> Passes {
        (self.capture.as_ref()).map_or_else(Passes::default, |capture| capture.passes)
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
        let Some(capture) = self.capture.as_mut() else {
            let held = owner.replacing() || owner.holds_every_fill();
            let planned = self.roll_active() || self.restart_accepted();
            let ends = held && !planned && !closed_to_writes(owner);
            return ends.then_some(Exit::Rerun(Rerun::Withdrawn));
        };
        let dropped = std::mem::take(&mut capture.dropped);
        capture.apart |= dropped;
        if std::mem::take(&mut capture.landed) {
            return None;
        }
        // A held turn makes no transition and starts no pass, and leaves a requested drop for the first turn behind
        // the hold.
        #[cfg(test)]
        if let Some(hook) = PASS_HOOK.get() {
            let named = (self.read.as_ref()).and_then(|read| read.value().checkpoint);
            let own = named.filter(|named| named.session == owner.tenure().get());
            if hook(capture.pass.point(), own) {
                capture.dropped = dropped;
                return None;
            }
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
            Pass::Walking { counter, cut } | Pass::Walked { counter, cut, .. } if dropped => {
                self.retire(cut);
                self.abandon(counter, Unpublished::Dropped)
            }
            Pass::Writing {
                counter,
                staged,
                unit: Unit::Write(_) | Unit::Rewrite(..) | Unit::Read(..),
                behind,
                ..
            } if dropped => self.give_up((counter, staged), behind, Unpublished::Dropped),
            Pass::Proving { counter, staged } if dropped && !self.writing && self.set_here() => {
                self.end_stage(staged);
                self.abandon(counter, Unpublished::Dropped)
            }
            Pass::Walking { counter, cut } => self.walk(owner, (counter, cut), now),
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
                    self.counts().unpublished(Unpublished::Stage);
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
                behind,
            } => self.unit(
                owner,
                (counter, staged),
                (unit, retries, behind),
                (now, dropped),
            ),
            Pass::Proving { counter, staged } => self.prove(owner, counter, staged),
            Pass::Publishing { counter } => Pass::Publishing { counter },
            Pass::Finishing { counter } => {
                let next = self.finish(owner, counter, now);
                self.price_units(owner);
                next
            }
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
    /// at the read of the log keeps the start owed. A turn on which the policy's triggers alone make a start due
    /// and the duty reaches no decision, because its last view did not read the tenure's record or a planned exit
    /// holds every elective start, restarts the owner's age alone where the checkpoint is current, reads the log
    /// for it at most once a view period, and stays idle. Under a roll that is due at the tenure's bound the turn
    /// ends ahead of that, at the reading of the log ahead, while the log stands within the exit reach of the cut.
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
        if owner.replacing() || owner.awaits_publish() {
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
        // A planned exit holds every elective start: a roll is active, a restart is accepted or a roll starts.
        let exiting = !planned
            && (self.roll_active() || self.restart_accepted() || self.roll_starting(owner, now));
        let (planned_restart, fill_stopped) = (planned, planned);
        let settled = self.open == Open::Opened
            && self.read.is_some()
            && self.settling.is_none()
            && owner.readiness() == Readiness::Live
            && self.set_here();
        let ready = settled && self.viewed_tenure && !exiting;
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
        // The policy's triggers alone make a start due, and the turn reaches neither a start nor a deferral: its
        // last view did not read the tenure's record, or a planned exit holds every elective start. A current
        // checkpoint restarts the owner's age alone (`CeilingNeedsChange`).
        if settled && !ready && due && !planned && !serving_due {
            let view_us = self.periods.view_us;
            let capture = self.counts();
            if now >= capture.rereads_at {
                capture.rereads_at = now.saturating_add(view_us);
                #[cfg(test)]
                {
                    capture.looks += 1;
                }
                if let Ok(Some(named)) = self.checkpoint_current(owner) {
                    owner.checkpoint_current(named, now);
                }
            }
            return Ok(Pass::Idle);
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
        let kept = placed.and_then(|_| owner.storage().keep_side_list(capture.spare.side_list()));
        let started = kept.and_then(|()| {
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
                (capture.cut, capture.members) = (started.cut, 0);
                capture.outcome = Err(Unpublished::Stopped);
                (capture.out_from, capture.runs_us) = (None, 0);
                capture.apart = false;
                #[cfg(any(test, feature = "measure"))]
                {
                    capture.passes.begun += 1;
                }
                capture.began_moving = capture.asked.is_some_and(|asked| asked.moving);
                (capture.share, capture.walking_ns) = (WalkShare::at(now), Some(0));
                capture.room = RoomPass::at((now, started.cut), started.members as u64);
                capture.began_evicted = owner.storage().maintain_totals().evicted;
                capture.pace.pass_starts();
                capture.capacity_from = None;
                capture.turns = 0;
                let mut cut = std::mem::take(&mut capture.spare);
                let marked = crate::storage::CHECKPOINT_MARKED_VERSION;
                let stated = crate::storage::CHECKPOINT_WRITTEN_VERSION >= marked;
                #[cfg(test)]
                let stated = stated && !KEYED_ALONE.get();
                if stated {
                    cut.state_marks();
                }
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
        let capture = self.counts();
        if !rolls && now < capture.ahead_at {
            capture.turns += 1;
            return Ok(false);
        }
        let storage = owner.storage();
        #[cfg(test)]
        AHEAD_READS.with(|reads| reads.set(reads.get() + 1));
        let read = storage.with_suffix_counted(|log| Ahead::read(log));
        let log = match read {
            Ok(read) => read,
            Err(CaptureError::Unavailable) => return Err(CaptureError::Unavailable),
            Err(_) => return Ok(false),
        };
        if log.room.is_none() {
            return Ok(false);
        }
        let (head, reach) = (log.head, log.reach);
        let cut = self.own_cut(owner).map(|(_, cut)| cut);
        if rolls {
            return Ok(cut.is_some_and(|cut| head.saturating_sub(cut) <= reach));
        }
        let record = (self.read.is_some(), cut);
        let margin = self.bounds.margin;
        let capture = self.counts();
        capture.ahead_at = now.saturating_add(AHEAD_REST_US);
        let capacity = log.room.map(|(left, _)| head.saturating_add(left));
        let seen = capture.capacity_from.replace(capacity).unwrap_or(capacity);
        if capacity > seen {
            let waited = now.saturating_sub(capture.ended);
            capture.measured = (capture.measured)
                .map(|(run_us, beside_us)| (run_us, beside_us.saturating_add(waited)));
            capture.told.tail_us = capture.told.tail_us.saturating_add(waited);
        }
        capture.turns += 1;
        let sampled = capture.pace.sample(view_us, now, head);
        let spent_us = sampled.spent_us;
        if sampled.idle {
            capture.turns = 0;
        }
        let turn_us = match capture.turn_us {
            0 => spent_us / capture.turns.max(1),
            turn_us => turn_us,
        };
        if sampled.rolled {
            capture.turn_us = spent_us / capture.turns.max(1);
            capture.turns = 0;
        }
        let halves = capture.policy.presses() && log.reach >= SUFFIX_REGION / 2;
        let asked = Asked {
            log,
            record,
            margin,
            seen: sampled.seen,
            moving: sampled.moving,
            members: storage.members() as u64,
            run: u64::from(capture.policy.run_units().min(owner.pass_run()).max(1)),
            unit_ns: (
                capture.policy.hurried_unit_ns(),
                capture.policy.paced_unit_ns(),
            ),
            graded: capture.policy.graded() && !capture.policy.by_room(),
            timed: capture.timed && !halves,
            pass: match capture.measured {
                Some((run_us, beside_us)) => PassTime::Measured {
                    passes: [
                        (run_us, beside_us, capture.measured_units),
                        capture.earlier[0],
                        capture.earlier[1],
                    ],
                    evicting: (capture.calm)
                        .is_some_and(|calm| storage.maintain_totals().evicted > calm),
                },
                None => PassTime::Walked {
                    trips_us,
                    n_max: capture.policy.n_max() as u64,
                    walk_slots: u64::from(capture.policy.walk_slots()),
                    turn_us,
                    walked_ns: capture.walked_ns,
                },
            },
        };
        let share = |units, journal| owner.unit_share_span(units, journal);
        #[cfg(test)]
        let asked = Asked {
            members: super::capture_tests::projected_members().unwrap_or(asked.members),
            ..asked
        };
        #[cfg(test)]
        let kept = capture.asked.is_some_and(|last| !asked.moved_from(&last));
        if capture.asked.is_none_or(|last| asked.moved_from(&last)) {
            (
                capture.lets,
                capture.due_ahead,
                capture.takes_ns,
                capture.slow,
                capture.paced_lets,
            ) = asked.projected(share);
            capture.asked = Some(asked);
        }
        #[cfg(test)]
        {
            let ran = asked.projected(share);
            let stood = (
                capture.lets,
                capture.due_ahead,
                capture.takes_ns,
                capture.slow,
                capture.paced_lets,
            );
            let differs = kept && stood != ran;
            assert!(
                !differs || UNSEEN.with(std::cell::Cell::get).is_some(),
                "the kept projection differs from a run on the turn's inputs: {asked:?}"
            );
            let (kepts, runs, differed) = AHEAD_TURNS.with(std::cell::Cell::get);
            let turns = (
                kepts + u64::from(kept),
                runs + u64::from(!kept),
                differed + u64::from(differs),
            );
            AHEAD_TURNS.with(|counts| counts.set(turns));
        }
        let takes_ns = capture.takes_ns;
        if capture.pass_ns != takes_ns {
            let given = storage.with_suffix_counted(|log| log.paces(takes_ns, margin));
            capture.pass_ns = given.map_or(capture.pass_ns, |()| takes_ns);
        }
        let due = capture.due_ahead;
        if due && matches!(&self.possible, Set::Here(set) if set.spare_slot()) {
            self.counts().publish_due = true;
        }
        Ok(false)
    }

    /// The checkpoint of the owner's tenure that the duties' read names, with that read's cut.
    pub(super) fn own_cut<'a, D: Disk, T: Datagrams<'a>>(
        &self,
        owner: &Owner<'_, 'a, '_, P, D, T>,
    ) -> Option<(NamedCheckpoint, u64)> {
        let session = owner.tenure().get();
        let record = self.read.as_ref().map(Read::value)?;
        let named = (record.checkpoint).filter(|named| named.session == session)?;
        Some((named, record.cut))
    }

    /// The views of the shard and volume records that these duties submitted, the outstanding one included.
    pub const fn views(&self) -> u64 {
        self.views
    }

    /// The checkpoint that the duties' last read of the shard record names, with its slot's version.
    pub fn named_version<'a, D: Disk, T: Datagrams<'a>>(
        &self,
        owner: &Owner<'_, 'a, '_, P, D, T>,
    ) -> Option<NamedVersion> {
        let named = self.read.as_ref()?.value().checkpoint?;
        let published = named.session == owner.tenure().get();
        let version = match published {
            true => (self.wrote.iter())
                .find(|(own, _)| *own == named)
                .and_then(|(_, version)| *version),
            false => owner.recovery_report().warm.slot_version,
        };
        #[cfg(test)]
        let version = match TELLS_THE_BUILD_S.get() {
            true => Some(crate::storage::CHECKPOINT_WRITTEN_VERSION),
            false => version,
        };
        Some(NamedVersion {
            named,
            version,
            published,
        })
    }

    fn press_by_journal(&mut self, storage: &crate::storage::Storage<P>, now_ns: u64) {
        let margin = self.bounds.margin;
        let capture = self.counts();
        if capture.policy.pressed() {
            return;
        }
        let lets = capture.lets.max(margin);
        let graded = capture.policy.graded();
        let read = storage.with_suffix_counted(|log| (log.headroom(), log.exit_reach()));
        let Ok((Some((left, _)), half)) = read else {
            return;
        };
        let capture = self.counts();
        if left <= lets || (graded && left < half / 2) {
            capture.policy.press(now_ns);
        } else if graded && left < half {
            capture.policy.press_half(now_ns);
        }
    }

    fn hurried(&mut self, storage: &crate::storage::Storage<P>) -> bool {
        if self.exit_presses() {
            return true;
        }
        let margin = self.bounds.margin;
        let lets = self.counts().lets.saturating_sub(margin);
        let near = margin.saturating_add(lets / 2);
        let left = storage.with_suffix_counted(|log| log.headroom());
        matches!(left, Ok(Some((left, _))) if left <= near)
    }

    /// What [`WalkShare::lent_ns`] lends a walk by the journal's room. An exit's walk waits for no rest.
    fn lent_by_room(&mut self, now: u64) -> Option<u64> {
        let exits = self.exit_presses();
        (self.counts().share.lent_ns(now)).or(exits.then_some(0))
    }

    /// Sets the running walk's share by the journal's room (`WalkByRoom`) and returns whether it rests behind this
    /// turn's visit. A busy capture mutex and a log with no capacity leave the share as it stands.
    fn rests_by_room(&mut self, storage: &crate::storage::Storage<P>, now: u64) -> bool {
        if self.exit_presses() {
            return false;
        }
        let margin = self.bounds.margin;
        let window_us = (self.periods.view_us / LIVE_A_VIEW).max(1);
        let capture = self.counts();
        let Some(last) = capture.share.parts else {
            return false;
        };
        let read = storage.walk_beside(|log| (log.head(), log.headroom(), log.exit_reach()));
        let Ok(((walked, slots), (head, Some((left, _)), reach))) = read else {
            return true;
        };
        let ahead = (slots.saturating_sub(walked) as u64, slots as u64);
        capture.room.samples(now, head, window_us);
        let members = storage.members() as u64;
        let parts = capture.parts_by_room((left, margin, reach), members, ahead, last);
        capture.share.parts = parts;
        parts.is_some()
    }

    fn unreplaced<'a, D: Disk, T: Datagrams<'a>>(
        &self,
        owner: &Owner<'_, 'a, '_, P, D, T>,
        planned: bool,
    ) -> Result<Pass, Exit> {
        let ends = owner.replacing() || owner.holds_every_fill() || self.first_unplaced();
        match ends && !planned && !closed_to_writes(owner) {
            true => Err(Exit::Rerun(Rerun::Withdrawn)),
            false => Ok(Pass::Idle),
        }
    }

    fn first_unplaced(&self) -> bool {
        let unnamed = (self.read.as_ref()).is_some_and(|read| read.value().checkpoint.is_none());
        let spent = matches!(&self.possible, Set::Here(set) if set.free_slot().is_none());
        unnamed && self.unsettled.is_none() && spent
    }

    /// `checkpoint_current` returns the checkpoint the duties' read names when it is a checkpoint of the owner's
    /// tenure and [`SuffixLog::blocks_from`] counts at most the policy's `defer_blocks` from the read's cut,
    /// and `Ok(None)` otherwise.
    ///
    /// # Errors
    ///
    /// A busy capture mutex returns `Unavailable` and increments the owner thread's `capture_lost` count by one.
    /// The suffix read can also return `Poisoned` or `Closed`.
    ///
    /// [`SuffixLog::blocks_from`]: crate::storage::recovery::suffix::SuffixLog::blocks_from
    fn checkpoint_current<'a, D: Disk, T: Datagrams<'a>>(
        &self,
        owner: &Owner<'_, 'a, '_, P, D, T>,
    ) -> Result<Option<NamedCheckpoint>, CaptureError> {
        match self.own_cut(owner) {
            Some((named, cut)) => {
                let most =
                    (self.capture.as_ref()).map_or(0, |capture| capture.policy.defer_blocks());
                let blocks = (owner.storage()).with_suffix_counted(|log| log.blocks_from(cut))?;
                Ok(blocks.is_some_and(|blocks| blocks <= most).then_some(named))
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
        (counter, cut): (u32, Cut),
        now: u64,
    ) -> Pass {
        let by_room = self.counts().policy.by_room();
        let lent_ns = match by_room {
            true => self.lent_by_room(now),
            false => self.counts().share.lent_ns(now),
        };
        let air = lent_ns.is_none();
        if air && !(by_room && self.counts().room.reckons && owner.took_nothing()) {
            return Pass::Walking { counter, cut };
        }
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
        let storage = owner.storage();
        let rests = match by_room {
            true => self.rests_by_room(storage, now),
            false => !self.hurried(storage),
        };
        let air = air && rests;
        if air && !self.counts().room.reckons {
            return Pass::Walking { counter, cut };
        }
        let slots = if air { slots.min(WALK_BATCH) } else { slots };
        let lent_ns = rests.then_some(lent_ns.unwrap_or(0));
        let asked = (counter, slots, WALK_BATCH);
        let ahead = cut.visited();
        let (walked, own_ns) = walk_shared(storage, held, asked, cut, lent_ns);
        let (copied, visited) = match &walked {
            Walked::More(cut) | Walked::Done(cut, _) | Walked::Abandoned { cut, .. } => {
                (cut.len(), cut.visited())
            }
        };
        let capture = self.counts();
        let passed = (visited - ahead) as u64;
        if let (true, Some(own_ns)) = (by_room, own_ns) {
            capture.room.visited(passed, own_ns);
        }
        capture.members = copied as u64;
        let walking_ns = (capture.walking_ns.zip(own_ns)).map(|(sum, own)| sum.saturating_add(own));
        capture.walking_ns = walking_ns;
        // By the journal's room a visit that no slot advanced, as beside a busy lock, books no rest.
        let owed_ns = own_ns.filter(|_| !by_room || passed > 0).unwrap_or(0);
        capture.share = match air {
            true => capture.share.lends(now, owed_ns),
            false => (capture.share).rests(now, owed_ns, lent_ns.unwrap_or(0)),
        };
        match walked {
            Walked::More(cut) => Pass::Walking { counter, cut },
            Walked::Done(cut, input) => {
                capture.walked_ns = walking_ns.unwrap_or(capture.walked_ns);
                capture.room.walk_us = now.saturating_sub(capture.began);
                capture.told.walked(capture.room.own, visited as u64);
                Pass::Walked {
                    counter,
                    cut,
                    input,
                }
            }
            Walked::Abandoned { cut, side_list } => {
                self.counts().side_list |= side_list;
                self.release(owner);
                self.retire(cut);
                self.abandon(counter, Unpublished::Walk)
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
                self.retire(cut);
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
                self.retire(cut);
                self.counts().refused += 1;
                self.counts().unpublished(Unpublished::Stage);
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
                behind: Behind::None,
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
        self.counts().unpublished(Unpublished::Stage);
        self.bound_refused(Some(counter), placement);
        Pass::Finishing { counter }
    }

    /// Stages or adopts the pass's unit commands: a write the policy paces, then its read-back. While the policy
    /// pairs commands ([`CapturePolicy::pairs`]) and a run's read-back is out, the turn also stages the write of the
    /// run behind it; that run's read-back waits for this one's. An
    /// unavailable buffer, a command the volume does not admit now and a busy capture mutex keep the command for a
    /// later turn, as does a command the unit cells refuse `Busy`; a build for tests counts the turns of that
    /// refusal in the tenure's `busy`.
    pub(super) fn unit<'a, D: Disk, T: Datagrams<'a>>(
        &mut self,
        owner: &mut Owner<'_, 'a, '_, P, D, T>,
        (counter, mut staged): (u32, StagedCheckpoint),
        (unit, mut retries, mut behind): (Unit, u32, Behind),
        (now, dropped): (u64, bool),
    ) -> Pass {
        if self.stepping && !matches!(self.possible, Set::Away(Some(_))) {
            // A certify holds the set on the lane. Staging a unit command and ending the stage over the set wait for
            // its return; the volume keeps a unit command's result until the pass takes it.
            return Pass::Writing {
                counter,
                staged,
                unit,
                retries,
                behind,
            };
        }
        if let Behind::Written(at) = behind {
            behind = match owner.take_unit_at(&mut staged, at) {
                None => behind,
                Some(UnitDone::Written { count, .. }) => {
                    Behind::Landed(at, at.saturating_add(count))
                }
                Some(UnitDone::Failed { .. }) => Behind::Failed(at),
                Some(UnitDone::Read { .. }) => {
                    unreachable!("a run's read-back waits for the result of its write")
                }
            };
        }
        let units = staged.units().len() as u32;
        // A halted pass ends at a unit with no command outstanding, so the volume keeps the custody of one it issued.
        let unstaged = !matches!(
            unit,
            Unit::Written(_) | Unit::Rewritten(..) | Unit::Reading(..)
        );
        if unstaged && self.halted(owner) {
            let pass = self.give_up((counter, staged), behind, Unpublished::Halted);
            if matches!(pass, Pass::Finishing { .. }) {
                self.release(owner);
            }
            return pass;
        }
        let run = self.counts().policy.run_units().min(owner.pass_run());
        let next = match unit {
            Unit::Ended => None,
            Unit::Write(at) | Unit::Rewrite(at, _) => {
                let (count, written) = match unit {
                    Unit::Rewrite(_, end) => (1, Unit::Rewritten(at, end)),
                    _ => (run.min(units.saturating_sub(at)), Unit::Written(at)),
                };
                let write = (counter, &mut staged);
                (self.stage_write(owner, write, (at, count), now)).map(|out| match out {
                    true => written,
                    false => unit,
                })
            }
            Unit::Read(at, end) => {
                let count = end.saturating_sub(at);
                self.price_units(owner);
                let next = run.min(units.saturating_sub(end));
                let joins = owner.joins_runs() && next > 0 && !dropped;
                if joins && matches!(behind, Behind::None) && owner.unit_share_holds(count + next) {
                    let write = (counter, &mut staged);
                    behind = self.stage_behind(owner, write, (end, next), now);
                }
                let waits = joins
                    && match behind {
                        Behind::None => true,
                        Behind::Written(_) => owner.unit_write_fills(),
                        Behind::Landed(..) | Behind::Failed(_) => false,
                    };
                if !waits && owner.unit_share_holds(count) {
                    let run = (staged.slot(), at);
                    match owner.stage_unit_read_run(self.held(owner), run, count) {
                        Ok(()) => Some(Unit::Reading(at, end)),
                        Err(refused) => self.later(refused).then_some(unit),
                    }
                } else {
                    Some(unit)
                }
            }
            Unit::Written(at) | Unit::Rewritten(at, _) => match owner.take_unit_at(&mut staged, at)
            {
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
                    unreachable!("a run's read-back waits for the result of its write")
                }
            },
            Unit::Reading(at, end) => match owner.take_unit_at(&mut staged, at) {
                None => Some(unit),
                Some(UnitDone::Failed { .. }) => again(&mut retries, Unit::Read(at, end)),
                Some(UnitDone::Written { .. }) => {
                    unreachable!("a run is written again behind the result of its read-back")
                }
                Some(UnitDone::Read { .. }) => {
                    let unequal = (at..end).find(|&unit| !staged.unit_verified(unit));
                    if unequal != Some(at) {
                        retries = 0;
                    }
                    match unequal {
                        Some(unit) => again(&mut retries, Unit::Rewrite(unit, end)),
                        None if end >= units => {
                            let runs = u64::from(units.div_ceil(run.max(1)));
                            let capture = self.counts();
                            capture.commands_out(false, now);
                            capture.proved = Some((now, runs, u64::from(units)));
                            return Pass::Proving { counter, staged };
                        }
                        None => match std::mem::replace(&mut behind, Behind::None) {
                            Behind::None => Some(Unit::Write(end)),
                            Behind::Written(at) => Some(Unit::Written(at)),
                            Behind::Landed(at, end) => Some(Unit::Read(at, end)),
                            Behind::Failed(at) => again(&mut retries, Unit::Write(at)),
                        },
                    }
                }
            },
        };
        let Some(unit) = next else {
            return self.give_up((counter, staged), behind, Unpublished::Unit);
        };
        if let (Unit::Reading(_, end), Behind::None) = (unit, behind)
            && end < units
            && !dropped
            && self.counts().policy.pairs()
        {
            let write = (counter, &mut staged);
            behind = self.stage_behind(owner, write, (end, run.min(units - end)), now);
        }
        let out = matches!(
            unit,
            Unit::Written(_) | Unit::Rewritten(..) | Unit::Reading(..)
        ) || matches!(behind, Behind::Written(_));
        self.counts().commands_out(out, now);
        Pass::Writing {
            counter,
            staged,
            unit,
            retries,
            behind,
        }
    }

    fn stage_behind<'a, D: Disk, T: Datagrams<'a>>(
        &mut self,
        owner: &mut Owner<'_, 'a, '_, P, D, T>,
        write: (u32, &mut StagedCheckpoint),
        (at, count): (u32, u32),
        now: u64,
    ) -> Behind {
        match self.stage_write(owner, write, (at, count), now) {
            Some(true) => Behind::Written(at),
            Some(false) => Behind::None,
            None => Behind::Failed(at),
        }
    }

    /// Stages the write of `count` units from unit `at` where the policy's pace and the recovery I/O share admit it
    /// now, and returns whether it staged it. `None` is a refusal that a later turn meets again.
    fn stage_write<'a, D: Disk, T: Datagrams<'a>>(
        &mut self,
        owner: &mut Owner<'_, 'a, '_, P, D, T>,
        (counter, staged): (u32, &mut StagedCheckpoint),
        (at, count): (u32, u32),
        now: u64,
    ) -> Option<bool> {
        let storage = owner.storage();
        if self.pass_awaited(owner) || !self.counts().slow {
            self.counts().policy.hurry(nanos(now));
        }
        // The walk took the side list, and no removal saves into it after that.
        let due = self.counts().policy.unit_due(nanos(now), 0);
        if due {
            self.press_by_journal(storage, nanos(now));
        }
        self.price_units(owner);
        if !due || !owner.unit_share_holds(count) {
            return Some(false);
        }
        let held = self.held(owner);
        let staging = storage.hold_capture(counter).and_then(|()| {
            storage.submit_capture_unit(counter, || owner.stage_unit_run(held, staged, (at, count)))
        });
        match staging {
            Ok(Ok(())) => {
                let capture = self.counts();
                capture.spent = true;
                capture.units_from.get_or_insert(now);
                if capture.policy.pressed() {
                    capture.room.pressed_from.get_or_insert((now, at));
                }
                let _ = capture.policy.submitted_run(nanos(now), count);
                Some(true)
            }
            Ok(Err(refused)) => self.later(refused).then_some(false),
            Err(CaptureError::Unavailable) => Some(false),
            Err(_) => None,
        }
    }

    /// Whether a stop, a roll or the tenure's first publication waits for the running pass.
    fn pass_awaited<'a, D: Disk, T: Datagrams<'a>>(
        &self,
        owner: &Owner<'_, 'a, '_, P, D, T>,
    ) -> bool {
        self.exit_presses() || self.own_cut(owner).is_none()
    }

    fn price_units<'a, D: Disk, T: Datagrams<'a>>(
        &mut self,
        owner: &mut Owner<'_, 'a, '_, P, D, T>,
    ) {
        let policy = &self.counts().policy;
        owner.price_units(policy.unit_price(), policy.pairs());
    }

    /// Whether a later turn can stage the unit command that `refused` names. A build for tests counts a `Busy`
    /// refusal in `busy`.
    fn later(&mut self, refused: UnitRefused) -> bool {
        #[cfg(test)]
        if matches!(refused, UnitRefused::Busy) {
            self.counts().busy += 1;
        }
        match refused {
            UnitRefused::Busy | UnitRefused::Buffer | UnitRefused::Unadmitted => true,
            UnitRefused::Unreserved
            | UnitRefused::Range
            | UnitRefused::Encoding
            | UnitRefused::Tenure
            | UnitRefused::Layout => false,
        }
    }

    /// Ends the pass abandoned once the set is here and no write behind is out, and holds it at [`Unit::Ended`] until
    /// then, so a stage ends over the set and with no command of its own on the device.
    fn give_up(
        &mut self,
        (counter, staged): (u32, StagedCheckpoint),
        behind: Behind,
        why: Unpublished,
    ) -> Pass {
        self.counts().unpublished(why);
        if matches!(behind, Behind::Written(_)) || !self.set_here() {
            return Pass::Writing {
                counter,
                staged,
                unit: Unit::Ended,
                retries: 0,
                behind,
            };
        }
        self.end_stage(staged);
        self.abandon(counter, why)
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
            return self.abandon(counter, Unpublished::Halted);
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
                return self.abandon(counter, Unpublished::Proof);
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
            holds: super::again_holds(self.periods.view_us),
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
        let (submitted, version) = (staged.named(), staged.version());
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
                self.counts().outcome = Ok(());
                self.publication_settled();
                self.step_behind_publish();
                self.read = Some(read);
                self.unsettled = None;
                self.wrote = vec![(submitted, version)];
                if first || open_again {
                    self.reopen(Open::Opening);
                }
            }
            Err(refusal) => {
                self.counts().abandoned += 1;
                let unknown = matches!(refusal, WriteRefused::Store(error) if error.may_commit());
                self.counts().unpublished(match unknown {
                    true => Unpublished::Unknown,
                    false => Unpublished::Refused,
                });
                if let WriteRefused::Store(error) = refusal {
                    self.read = None;
                    // The record may name this checkpoint only where the request may have committed.
                    if error.may_commit() {
                        self.wrote.push((submitted, version));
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
        let log = match owner.storage().end_capture(&mut capture.policy, counter) {
            Ok(log) => Some(log),
            Err(CaptureError::Unavailable) => return Pass::Finishing { counter },
            Err(_) => {
                capture.policy.finished();
                None
            }
        };
        capture.ends = [capture.ends[1], Some(capture.end_of(counter, log, now))];
        #[cfg(any(test, feature = "measure"))]
        {
            capture.passes.ended += 1;
            capture.passes.last_us = now.saturating_sub(capture.began);
        }
        let spent = std::mem::take(&mut capture.spent);
        if let (Some(from), Some((proved, runs, units))) =
            (capture.units_from, capture.proved.take())
        {
            let written = proved.saturating_sub(from);
            let beside = now.saturating_sub(capture.began).saturating_sub(written);
            if let Some(last) = capture.measured {
                capture.earlier = [(last.0, last.1, capture.measured_units), capture.earlier[0]];
            }
            let run_us = match capture.policy.stretched() {
                true => capture.runs_us,
                false => written,
            };
            capture.measured = Some((run_us.div_ceil(runs.max(1)), beside));
            capture.took_us = beside.saturating_add(run_us);
            capture.told.tail_us = beside.saturating_sub(capture.room.walk_us);
            let pressed = (capture.room.pressed_from).map(|(from, at)| {
                let units = units.saturating_sub(u64::from(at));
                (proved.saturating_sub(from), units)
            });
            capture.told.unit_ns = unit_took_ns(pressed, (capture.runs_us, units));
            capture.measured_units = units;
            let evicted = owner.storage().maintain_totals().evicted;
            let began_calm = capture.began_evicted == capture.calm.unwrap_or(0);
            capture.calm =
                (began_calm || evicted == capture.began_evicted).then_some(capture.began_evicted);
            capture.timed |= capture.began_moving;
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

    fn abandon(&mut self, counter: u32, why: Unpublished) -> Pass {
        self.counts().unpublished(why);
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
            Set::Unbuilt | Set::Away(_) => {
                panic!("PossNamedCoversStore: a reservation ends over the set on the owner thread")
            }
        }
    }

    #[cfg(test)]
    pub(super) fn here(&self) -> &PossiblyNamed {
        match &self.possible {
            Set::Here(possible) => possible,
            Set::Unbuilt | Set::Away(_) => panic!("the set is on the owner thread"),
        }
    }

    /// What the pass's unit commands read of the set: from the set while it is here, and from what a suffix step left
    /// of it, under the storage's stray mark as it stands now, while the step holds it.
    pub(super) fn held<'a, D: Disk, T: Datagrams<'a>>(
        &self,
        owner: &Owner<'_, 'a, '_, P, D, T>,
    ) -> UnitTerms {
        let mut held = match &self.possible {
            Set::Here(possible) => return UnitTerms::from(possible),
            Set::Away(Some(held)) => *held,
            Set::Unbuilt | Set::Away(None) => {
                panic!(
                    "PossNamedCoversStore: a unit command reads the set or a suffix step's copy of it"
                )
            }
        };
        if owner.storage().strayed() {
            held.stray();
        }
        held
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
        let accepted = owner.discard(units);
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

    /// Empties the copy of a pass that ends before its encode and keeps its chunks for the next walk.
    fn retire(&mut self, mut cut: Cut) {
        cut.recycle();
        self.counts().spare = cut;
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
    match storage.capture_pack(counter, slots, &mut cut, &budget) {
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
        Ok(visited) => {
            cut.visit(visited);
            Walked::More(cut)
        }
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

/// Runs [`walk_turn`] in batches of at most [`WALK_BATCH`] slots until the batches' time reaches `lent_ns` or the
/// turn has asked for `slots` slots. Returns the last batch's outcome and the batches' time in nanoseconds.
/// If `lent_ns` is `None` or the first sample fails, `walk_shared` runs one [`walk_turn`] for `slots` slots and
/// returns its outcome without a timing measurement.
pub(super) fn walk_shared<P: Platform>(
    storage: &crate::storage::Storage<P>,
    budget: EngineBudget,
    (counter, slots, most): (u32, usize, usize),
    mut cut: Cut,
    lent_ns: Option<u64>,
) -> (Walked, Option<u64>) {
    let from = lent_ns.and_then(|_| storage.clock_ticks());
    let (Some(lent_ns), Some(from)) = (lent_ns, from) else {
        return (walk_turn(storage, budget, (counter, slots), cut), None);
    };
    let mut left = slots;
    loop {
        let batch = left.min(most);
        left -= batch;
        let walked = walk_turn(storage, budget, (counter, batch), cut);
        let own_ns = (storage.clock_ticks()).map(|at| at.saturating_sub(from));
        match walked {
            Walked::More(more) if left > 0 && own_ns.is_some_and(|own| own < lent_ns) => cut = more,
            walked => return (walked, own_ns),
        }
    }
}

/// The turn time in microseconds at which a walk's rest ends, and the walk's share of the thread
/// at which it aims: one part of walking in `parts` of the time, at least 2, or `None` for a walk that rests no more.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) struct WalkShare {
    rests_us: u64,
    pub(crate) parts: Option<u64>,
}

impl Default for WalkShare {
    fn default() -> Self {
        Self::at(0)
    }
}

impl WalkShare {
    pub(crate) fn at(now: u64) -> Self {
        Self {
            rests_us: now,
            parts: Some(WALK_SHARE),
        }
    }

    /// If `now` precedes the rest's end, `lent_ns` returns `None`. Otherwise it grants 1 ns of walking for each
    /// `parts - 1` ns of elapsed turn time, 19 at [`WALK_SHARE`].
    pub(crate) fn lent_ns(&self, now: u64) -> Option<u64> {
        let over_us = now.checked_sub(self.rests_us)?;
        let rest = self.parts.map_or(1, |parts| parts - 1);
        Some(over_us.saturating_mul(1_000) / rest)
    }

    /// The rest starts at `now` and lasts `own_ns` plus `parts - 1` times
    /// the part of `own_ns` above `lent_ns`, rounded up to a microsecond and capped at [`WALK_REST_MOST_US`].
    pub(crate) fn rests(self, now: u64, own_ns: u64, lent_ns: u64) -> Self {
        let owed_ns = own_ns.saturating_sub(lent_ns);
        let rest = self.parts.map_or(0, |parts| parts - 1);
        let rest_ns = (owed_ns.saturating_mul(rest)).saturating_add(own_ns);
        let rest_us = rest_ns.div_ceil(1_000).min(WALK_REST_MOST_US);
        Self {
            rests_us: now.saturating_add(rest_us),
            ..self
        }
    }

    /// Books a batch of `own_ns` inside the rest (`WalkInAir`): the rest's end moves by `parts` times that time, at most
    /// to [`WALK_REST_MOST_US`] past `now`. It moves from where it stood: from `now` on it could come sooner than
    /// without the batch.
    pub(crate) fn lends(self, now: u64, own_ns: u64) -> Self {
        let booked_ns = own_ns.saturating_mul(self.parts.unwrap_or(1));
        let ends_us = (self.rests_us).saturating_add(booked_ns.div_ceil(1_000));
        Self {
            rests_us: ends_us.min(now.saturating_add(WALK_REST_MOST_US)),
            ..self
        }
    }

    /// [`rests`](Self::rests) at [`WALK_SHARE`].
    #[cfg(test)]
    pub(crate) fn behind(now: u64, own_ns: u64, lent_ns: u64) -> Self {
        Self::at(now).rests(now, own_ns, lent_ns)
    }
}

/// What the running pass keeps for a walk by the journal's room (`WalkByRoom`).
#[derive(Debug, Clone, Copy, Default)]
struct RoomPass {
    /// The members that the pass's start counted with its cut.
    members: u64,
    /// The pass's start and the start of the running window, each as a time and the log's head.
    begun: (u64, u64),
    from: (u64, u64),
    /// The blocks and the microseconds of the last window that closed, and of the pass up to the last reading behind
    /// that; `(0, 0)` ahead of the first.
    live: (u64, u64),
    whole: (u64, u64),
    /// The nanoseconds that the walk's timed visits took of the thread, and the slots that they visited.
    own: (u64, u64),
    /// The time from the pass's start to its walk's end.
    walk_us: u64,
    /// The turn time and the unit of the first write under the pressed interval.
    pressed_from: Option<(u64, u32)>,
    /// The room gave the share at the walk's last reading of it, and no mark did.
    reckons: bool,
}

impl RoomPass {
    fn at(begun: (u64, u64), members: u64) -> Self {
        Self {
            members,
            begun,
            from: begun,
            ..Self::default()
        }
    }

    /// Reads the log's `head` at `now`. A window closes once it lasted `window_us`.
    fn samples(&mut self, now: u64, head: u64, window_us: u64) {
        let since = |(at, from): (u64, u64)| (head.saturating_sub(from), now.saturating_sub(at));
        if since(self.from).1 >= window_us {
            (self.live, self.from) = (since(self.from), (now, head));
        }
        if self.live.1 > 0 {
            self.whole = since(self.begun);
        }
    }

    /// Counts a timed visit of `visited` slots. One of no slot, as beside a busy lock, tells nothing of a slot's time.
    fn visited(&mut self, visited: u64, own_ns: u64) {
        if visited > 0 {
            let (sum_ns, slots) = self.own;
            self.own = (sum_ns.saturating_add(own_ns), slots + visited);
        }
    }
}

/// What the last measured pass tells a walk by the journal's room.
#[derive(Debug, Clone, Copy, Default)]
struct Told {
    /// The nanoseconds that the last timed walk took of the thread, and its slots; `(0, 0)` ahead of the first.
    slot: (u64, u64),
    /// The time beside the pass's walk and its units: the encode, the proof, the Publish, the turns between them, and
    /// the time from the pass's end until the log's capacity rose.
    tail_us: u64,
    /// The nanoseconds of a unit, its waits counted from the pass's first write under the pressed interval on.
    unit_ns: u64,
}

impl Told {
    /// Takes the time of a walk of `slots` slots that `own` timed. Where it timed fewer than half of them, the dearer of
    /// its slots and the last walk's stands.
    fn walked(&mut self, own: (u64, u64), slots: u64) {
        self.slot = match own.1 > 0 && own.1 >= slots / 2 {
            true => own,
            false => fastest([self.slot, own]),
        };
    }
}

impl Capture {
    /// The divisor of the share of a walk by the journal's room that went at `last`, or `None` for no rest: with `left`
    /// blocks left of a log whose half region is `reach`, `members` in the table and `rest` of the walk's `slots` ahead.
    /// The image counts the members at the pass's start where those were more. Where a reading lacks, the mark of a walk
    /// by 19:1 decides.
    fn parts_by_room(
        &mut self,
        (left, margin, reach): (u64, u64, u64),
        members: u64,
        (rest, slots): (u64, u64),
        last: u64,
    ) -> Option<u64> {
        let near = margin.saturating_add(self.lets.saturating_sub(margin) / 2);
        let blocks = left.saturating_sub(margin);
        let members = members.max(self.room.members);
        let room = self.walk_room(blocks, members, (rest, slots));
        self.room.reckons = room.is_some();
        match room {
            Some((room, own_ns)) => room.held(own_ns, reach / WALK_SPARE, (rest, slots), last),
            None => (left > near).then_some(WALK_SHARE),
        }
    }

    /// What a walk by the journal's room reads with `blocks` left above the margin, `members` in the image and `rest` of
    /// its `slots` ahead, and the nanoseconds of the thread that those take. `None` where a reading lacks: no window
    /// holds a block, no pass was measured, no walk was timed, or the image takes more than twice the units of the
    /// measured pass.
    fn walk_room(
        &self,
        blocks: u64,
        members: u64,
        (rest, slots): (u64, u64),
    ) -> Option<(WalkRoom, u64)> {
        self.measured?;
        let units = members.div_ceil(UNIT_ENTRIES).saturating_add(1);
        let (tail_us, outgrown) = beside_over(self.told.tail_us, units, self.measured_units);
        let asked = self.asked.map_or([(0, 0); 3], |asked| asked.seen);
        let pace = fastest(asked.into_iter().chain([self.room.live, self.room.whole]));
        let own = Some(self.room.own).filter(|(_, timed)| *timed >= slots / TIMED_TELLS);
        let (slot_ns, timed) = fastest(own.into_iter().chain([self.told.slot]));
        let own_ns = narrowed(u128::from(slot_ns) * u128::from(rest) / u128::from(timed));
        let pressed_ns = self.policy.pressed_unit_ns().max(WALK_UNIT_NS);
        let unit_ns = pressed_ns.max(self.told.unit_ns);
        let units_us = (u128::from(units) * u128::from(unit_ns)).div_ceil(1_000);
        let behind_us = narrowed(units_us.saturating_add(tail_us));
        let room = WalkRoom {
            blocks,
            pace,
            behind_us,
        };
        (!outgrown && pace.0 > 0 && slot_ns > 0).then_some((room, own_ns))
    }
}

/// The readings of [`Capture::walk_room`].
#[derive(Debug, Clone, Copy)]
pub(crate) struct WalkRoom {
    /// The blocks left to the log's capacity above those kept back, and the window of the log's pace, which holds a
    /// block or more.
    pub(crate) blocks: u64,
    pub(crate) pace: (u64, u64),
    /// The time of the pass behind its walk: its units, its encode, its proof and its Publish.
    pub(crate) behind_us: u64,
}

impl WalkRoom {
    /// The divisor of the share at which `own_ns` of walking end while the blocks last, with the time behind the walk
    /// and a quarter of it to spare: [`WALK_SHARE`] at the most, and `None` where it is under 2.
    pub(crate) fn parts(&self, own_ns: u64) -> Option<u64> {
        let behind_us =
            u128::from(self.behind_us) + u128::from(self.behind_us.div_ceil(BEHIND_SPARE));
        let (came, over_us) = self.pace;
        let last_us = u128::from(self.blocks) * u128::from(over_us) / u128::from(came.max(1));
        let room_ns = last_us.saturating_sub(behind_us).saturating_mul(1_000);
        let parts = narrowed(room_ns / u128::from(own_ns.max(1))).min(WALK_SHARE);
        (parts >= 2).then_some(parts)
    }

    /// The divisor of a walk that went at `last` and has `rest` of its `slots` ahead. It stays at `last` where that
    /// ends the walk while the blocks last without `spare` times `rest` over `slots` of them, so what the walk comes
    /// short by on its way is not left for its end. It rests more where the blocks last without the whole `spare`.
    pub(crate) fn held(
        &self,
        own_ns: u64,
        spare: u64,
        (rest, slots): (u64, u64),
        last: u64,
    ) -> Option<u64> {
        let parts = |kept| {
            let blocks = self.blocks.saturating_sub(kept);
            Self { blocks, ..*self }.parts(own_ns)
        };
        let kept = u128::from(spare) * u128::from(rest) / u128::from(slots.max(1));
        let most = parts(narrowed(kept))?;
        Some(last.clamp(parts(spare).unwrap_or(2).min(most), most))
    }
}

/// The nanoseconds that a unit took in a pass: of the microseconds and the units from its first write under the pressed
/// interval on, or for a pass with none of `runs`, the time in which it had a unit command out and its units.
fn unit_took_ns(pressed: Option<(u64, u64)>, runs: (u64, u64)) -> u64 {
    let (us, units) = pressed.unwrap_or(runs);
    narrowed((u128::from(us) * 1_000).div_ceil(u128::from(units.max(1))))
}

/// The pair of `seen` with the most of its first a unit of its second; `(0, 1)` where none holds any.
fn fastest(seen: impl IntoIterator<Item = (u64, u64)>) -> (u64, u64) {
    (seen.into_iter()).fold((0, 1), |fastest: (u64, u64), window| {
        let faster = u128::from(window.0) * u128::from(fastest.1)
            > u128::from(fastest.0) * u128::from(window.1);
        if faster { window } else { fastest }
    })
}

fn narrowed(wide: u128) -> u64 {
    u64::try_from(wide).unwrap_or(u64::MAX)
}

/// The capture policy's nanoseconds for the duties' turn time `now` in microseconds.
pub(super) fn nanos(now: u64) -> u64 {
    now.saturating_mul(1_000)
}

/// One turn's readings of an open suffix log, which [`publish_ahead_due`] decides on.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) struct Ahead {
    pub(crate) head: u64,
    pub(crate) room: Option<(u64, u64)>,
    pub(crate) turning: Option<(u64, u64)>,
    pub(crate) reach: u64,
}

impl Ahead {
    pub(crate) fn read(log: &crate::storage::SuffixLog) -> Self {
        let under = |floor: u64| log.recorded().start.saturating_sub(floor);
        Self {
            head: log.head(),
            room: log.headroom(),
            turning: log.turning().map(|floor| (floor, under(floor))),
            reach: log.exit_reach(),
        }
    }
}

/// The least time between two readings of the log by [`Duties::publish_ahead`]. The projection that a reading feeds leads the log by the blocks of one whole pass and the margin, and a log takes a few blocks in this time.
const AHEAD_REST_US: u64 = 20;

/// The windows over which a tenure samples the growth of its log's head. Each window holds blocks and a span in
/// microseconds; `paced` and `spanned` hold a window's start as a time and a head.
#[derive(Debug, Clone, Copy, Default)]
pub(crate) struct Pace {
    /// The start of the running window.
    paced: Option<(u64, u64)>,
    /// The start of the window that the last pass's start closed, until the first sample behind that pass.
    spanned: Option<(u64, u64)>,
    /// The two kept windows, the later one first.
    pub(super) rates: [(u64, u64); 2],
    /// The head at the last sample.
    head: Option<u64>,
    /// `risen` records the most recent sample time when `head` exceeded its previous sampled value.
    risen: Option<u64>,
}

/// One sample of [`Pace`]: the three windows a projection reads, whether the head rose at a sample within the last
/// view period, the age of the running window in microseconds, whether `head` is at or below the window's
/// starting head, and whether the sample closed the running window.
pub(crate) struct Sampled {
    pub(crate) seen: [(u64, u64); 3],
    pub(crate) moving: bool,
    spent_us: u64,
    idle: bool,
    rolled: bool,
}

impl Pace {
    /// Closes the running window at a pass's start. The first sample behind the pass measures from that window's
    /// start.
    pub(crate) fn pass_starts(&mut self) {
        self.spanned = self.paced.take();
    }

    fn let_in(&self, head: u64) -> u64 {
        self.spanned
            .map_or(0, |(_, from)| head.saturating_sub(from))
    }

    /// `seen[0]` holds the running window's blocks over its age once that age reaches `view_us.div_ceil(4)`, and
    /// `(0, view_us.div_ceil(4))` before that threshold.
    pub(crate) fn sample(&mut self, view_us: u64, now: u64, head: u64) -> Sampled {
        if self.head.replace(head).is_some_and(|last| head > last) {
            self.risen = Some(now);
        }
        let moving = (self.risen).is_some_and(|risen| now.saturating_sub(risen) <= view_us);
        if let Some((since_us, since_head)) = self.spanned.take() {
            let span_us = now.saturating_sub(since_us).max(view_us);
            self.rates = [(head.saturating_sub(since_head), span_us); 2];
        }
        let (mut from_us, from_head) = *self.paced.get_or_insert((now, head));
        let idle = head <= from_head;
        if idle {
            // Resetting the sample origin excludes leading idle time from the running rate estimate.
            (self.paced, from_us) = (Some((now, head)), now);
        }
        let spent_us = now.saturating_sub(from_us);
        let quarter_us = view_us.div_ceil(4);
        let rolled = spent_us >= view_us;
        let running = match spent_us >= quarter_us {
            true => (head.saturating_sub(from_head), spent_us),
            false => (0, quarter_us),
        };
        if rolled {
            (self.rates, self.paced) = ([running, self.rates[0]], Some((now, head)));
        }
        Sampled {
            seen: [running, self.rates[0], self.rates[1]],
            moving,
            spent_us,
            idle,
            rolled,
        }
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum PassTime {
    /// `passes` stores the tenure's last three measured passes, newest first. Each entry holds the microseconds
    /// of one run of units, the microseconds beside the units and the units the pass was timed at; unfilled
    /// entries contain `(0, 0, 0)`. The projection takes the maximum of the three projected durations.
    Measured {
        passes: [(u64, u64, u64); 3],
        evicting: bool,
    },
    Walked {
        trips_us: u64,
        n_max: u64,
        walk_slots: u64,
        turn_us: u64,
        walked_ns: u64,
    },
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
struct Asked {
    log: Ahead,
    record: (bool, Option<u64>),
    margin: u64,
    seen: [(u64, u64); 3],
    moving: bool,
    members: u64,
    run: u64,
    unit_ns: (u64, u64),
    graded: bool,
    pass: PassTime,
    timed: bool,
}

impl Asked {
    fn moved_from(&self, last: &Self) -> bool {
        #[cfg(test)]
        let last = &self.unseen_in(*last);
        self != last
    }

    #[cfg(test)]
    fn unseen_in(&self, mut last: Self) -> Self {
        let Self {
            log,
            record,
            margin,
            seen,
            moving,
            members,
            run,
            unit_ns,
            graded,
            pass,
            timed,
        } = *self;
        let Ahead {
            head,
            room,
            turning,
            reach,
        } = log;
        let unseen = UNSEEN.with(std::cell::Cell::get).unwrap_or(0);
        let mut bit = 0;
        let mut named = || {
            bit += 1;
            unseen & (1 << (bit - 1)) != 0
        };
        if named() {
            last.log.head = head;
        }
        if named() {
            last.log.room = room;
        }
        if named() {
            last.log.turning = turning;
        }
        if named() {
            last.log.reach = reach;
        }
        if named() {
            last.record = record;
        }
        if named() {
            last.margin = margin;
        }
        if named() {
            last.seen = seen;
        }
        if named() {
            last.moving = moving;
        }
        if named() {
            last.members = members;
        }
        if named() {
            last.run = run;
        }
        if named() {
            last.unit_ns = unit_ns;
        }
        if named() {
            last.graded = graded;
        }
        if named() {
            last.pass = pass;
        }
        if named() {
            last.timed = timed;
        }
        last
    }

    fn projected(&self, share: impl Fn(u64, (u64, u64)) -> u64) -> (u64, bool, u64, bool, u64) {
        let (hurried_ns, longest_ns) = self.unit_ns;
        let (paced_lets, due, pass_ns) = self.reckoned(hurried_ns, &share);
        if longest_ns > hurried_ns {
            let (lets, due, pass_ns) = self.reckoned(longest_ns, &share);
            if lets.saturating_sub(self.margin) < self.log.reach {
                return (lets, due, pass_ns, true, paced_lets);
            }
        }
        (paced_lets, due, pass_ns, false, paced_lets)
    }

    fn reckoned(&self, unit_ns: u64, share: &impl Fn(u64, (u64, u64)) -> u64) -> (u64, bool, u64) {
        let units = self.members.div_ceil(UNIT_ENTRIES).saturating_add(1);
        let runs = units.div_ceil(self.run);
        let fastest = fastest(self.seen);
        let unit_us = unit_ns.div_ceil(1_000);
        let paced_us = (runs - 1).saturating_mul(self.run).saturating_mul(unit_us);
        let shared_us = share(units.saturating_mul(2), fastest);
        let asked_us = u128::from(paced_us.max(shared_us));
        let (pass_us, outgrown) = match self.pass {
            PassTime::Measured { passes, evicting } => {
                let taken = |(run_us, beside_us, timed): (u64, u64, u64)| {
                    let measured_us = u128::from(runs).saturating_mul(u128::from(run_us));
                    let (beside_us, outgrown) = beside_over(beside_us, units, timed);
                    let (measured_us, beside_us) = match evicting {
                        true => (evicted_over(measured_us), evicted_over(beside_us)),
                        false => (measured_us, beside_us),
                    };
                    (
                        beside_us.saturating_add(measured_us.max(asked_us)),
                        outgrown,
                    )
                };
                let [newest, earlier, earliest] = passes.map(taken);
                (newest.0.max(earlier.0).max(earliest.0), newest.1)
            }
            PassTime::Walked {
                trips_us,
                n_max,
                walk_slots,
                turn_us,
                walked_ns,
            } => {
                let walked_us = walked_over(n_max.div_ceil(walk_slots), turn_us, walked_ns);
                let pass_us = u128::from(trips_us)
                    .saturating_add(u128::from(walked_us))
                    .saturating_add(asked_us);
                (pass_us, false)
            }
        };
        let (seen, moving) = (self.seen, self.moving);
        let blocks_in = blocks_let_in(pass_us, seen);
        let lets = blocks_in.saturating_add(self.margin);
        let half = moving && (!self.timed || outgrown);
        let due = publish_ahead_due(
            &self.log,
            self.record,
            self.margin,
            pass_us,
            seen,
            (moving, half, self.graded),
        );
        let pass_ns = u64::try_from(pass_us.saturating_mul(1_000)).unwrap_or(u64::MAX);
        (lets, due, pass_ns)
    }
}

pub(crate) fn blocks_let_in(pass_us: u128, seen: [(u64, u64); 3]) -> u64 {
    let let_in = |(blocks, span_us): (u64, u64)| {
        let came = pass_us.saturating_mul(u128::from(blocks));
        u64::try_from(came.div_ceil(u128::from(span_us.max(1)))).unwrap_or(u64::MAX)
    };
    seen.map(let_in).into_iter().max().unwrap_or(0)
}

pub(crate) fn beside_over(beside_us: u64, units: u64, timed: u64) -> (u128, bool) {
    if timed == 0 {
        return (u128::from(beside_us), false);
    }
    let twice = timed.saturating_mul(2);
    let counted = u128::from(units.clamp(timed, twice));
    let grown = (u128::from(beside_us) * counted).div_ceil(u128::from(timed));
    (grown, units > twice)
}

/// Returns one and a half times `calm_us`, rounded up.
pub(crate) fn evicted_over(calm_us: u128) -> u128 {
    calm_us.saturating_add(calm_us.div_ceil(2))
}

/// Returns the longer of `turns` turns of `turn_us` and 20 times `walked_ns`, in microseconds.
pub(crate) fn walked_over(turns: u64, turn_us: u64, walked_ns: u64) -> u64 {
    let shared_us = walked_ns.saturating_mul(WALK_SHARE).div_ceil(1_000);
    turns.saturating_mul(turn_us).max(shared_us)
}

/// `publish_ahead_due` returns whether a checkpoint publication is due ahead of the log's capacity or its bound.
/// `record` holds whether the caller holds a read of the shard record and the cut of the checkpoint that the tenure
/// published. `pass_us` is the time of one pass in microseconds. Each entry of `seen` holds the blocks that entered
/// the log over a span in microseconds. `moving` is whether the log's head rose within the last view period. With
/// `half`, a log that turns leads its capacity by at least `reach`, half its region.
pub(crate) fn publish_ahead_due(
    log: &Ahead,
    (read, cut): (bool, Option<u64>),
    margin: u64,
    pass_us: u128,
    seen: [(u64, u64); 3],
    (moving, half, graded): (bool, bool, bool),
) -> bool {
    let Some((left, short)) = log.room else {
        return false;
    };
    let (head, reach, turning) = (log.head, log.reach, log.turning);
    let to_bound = left.saturating_add(short);
    let behind = cut.map(|cut| head.saturating_add(to_bound).saturating_sub(cut));
    let unpublished = read && behind.is_none();
    let blocks_in = blocks_let_in(pass_us, seen);
    let lets = blocks_in.saturating_add(margin);
    let outside = unpublished || behind.is_some_and(|behind| behind > reach);
    let for_capacity = match turning {
        // A log that turns has no bound: each pass leads the capacity by the blocks it lets in and the margin,
        // once the capacity counts the recorded cut. When `moving` and `blocks_in >= reach.saturating_mul(2)`, the
        // `margin` lead for a counted cut lets the pass start with at most `margin` blocks left and free the region
        // less the margin; otherwise the lead is `lets`. An unpublished tenure starts a pass regardless of `left`
        // when the turning floor lies more than the margin under the log's start.
        Some((floor, under)) => {
            let counted = cut.is_some_and(|cut| cut <= floor);
            let lead = if graded {
                lets.min(reach)
            } else if moving && blocks_in >= reach.saturating_mul(2) {
                margin
            } else {
                lets
            };
            let first = match half {
                true => reach,
                false => 0,
            };
            let led =
                (unpublished && left <= lets.max(first)) || (counted && left <= lead.max(first));
            (unpublished && under > margin) || led
        }
        None => unpublished && short > margin,
    };
    let edge = blocks_in.saturating_mul(2).saturating_add(margin);
    let end = match unpublished && turning.is_none() {
        true => left,
        false => to_bound,
    };
    let near = to_bound <= reach && end <= edge;
    let for_bound = outside && lets <= reach.saturating_mul(2) && near;
    for_capacity || for_bound
}

#[cfg(test)]
#[path = "duties_capture_room_tests.rs"]
mod room_tests;

#[cfg(test)]
mod held_tests {
    use std::cell::Cell;
    use std::sync::atomic::Ordering;

    use super::super::capture_tests::{capture_duties_under, policy_every};
    use super::{NamedCheckpoint, PASS_HOOK, Pass, Point, Unit};
    use crate::host::Exit;
    use crate::host::lane::LANE_HOOK;
    use crate::host::serve::loop_tests::staged_over;
    use crate::host::serve::tests::warm_volume_certified;

    thread_local! {
        static HOLDS: Cell<bool> = const { Cell::new(true) };
        /// Whether the hook of the pass was last handed a checkpoint.
        static NAMED: Cell<bool> = const { Cell::new(false) };
    }

    /// The set stands on the owner's thread at each hold, and the lane is inline: the Publish of the pass that
    /// follows runs no hook of the lane.
    #[test]
    fn a_drop_that_arrives_while_a_pass_is_held_abandons_it_on_the_first_turn_behind_the_hold() {
        const HELD_TURNS: u32 = 3;
        for at in [Point::WalkDone, Point::UnitWritten(1), Point::UnitsVerified] {
            HOLDS.set(true);
            PASS_HOOK.set(Some(Box::leak(Box::new(
                move |point, named: Option<NamedCheckpoint>| {
                    NAMED.set(named.is_some());
                    point == Some(at) && HOLDS.get()
                },
            ))));
            let turns = staged_over(warm_volume_certified(0), |mut stage| {
                let mut duties = capture_duties_under(&stage, policy_every(1_000_000));
                LANE_HOOK.set(Some(&|point| {
                    panic!("an inline lane told its hook {point:?}")
                }));
                let (held, ended, published) = (Cell::new(0), Cell::new(None), Cell::new(false));
                let (served, _) = stage.serve_until(
                    |_, _, stop| {
                        if published.get() {
                            stop.store(true, Ordering::Release);
                        }
                    },
                    |owner, now| {
                        let exit = duties.turn(owner, now);
                        let read = (duties.read.as_ref()).and_then(|it| it.value().checkpoint);
                        let capture = duties.capture.as_mut().unwrap();
                        published.set(capture.published > 0);
                        if HOLDS.get() && capture.pass.point() == Some(at) {
                            let stands = match (&capture.pass, at) {
                                (Pass::Walked { .. }, Point::WalkDone)
                                | (Pass::Proving { .. }, Point::UnitsVerified) => true,
                                (Pass::Writing { unit, .. }, Point::UnitWritten(1)) => {
                                    *unit == Unit::Write(1)
                                }
                                _ => false,
                            };
                            assert!(stands, "the pass at {at:?}");
                            // The warm record names the checkpoint of another session.
                            assert!(read.is_some() && !NAMED.get(), "{read:?}");
                            // The drop arrives once, ahead of further held turns.
                            capture.dropped |= held.get() == 0;
                            held.set(held.get() + 1);
                            HOLDS.set(held.get() <= HELD_TURNS);
                        } else if !HOLDS.get() && ended.get().is_none() {
                            let finishing = matches!(capture.pass, Pass::Finishing { .. });
                            ended.set(Some((finishing, capture.abandoned)));
                        }
                        exit
                    },
                );
                assert_eq!(served.exit, Exit::Stopped);
                (held.get(), ended.get())
            });
            assert_eq!(turns, (HELD_TURNS + 1, Some((true, 1))), "{at:?}");
        }
        PASS_HOOK.set(None);
        LANE_HOOK.set(None);
    }
}
