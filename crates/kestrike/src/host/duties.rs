//! The owner thread's per-turn duties for one serving tenure. [`Duties::turn`] adopts at most one store-lane
//! completion per turn, and the owner serves GETs while lane jobs are outstanding.
//!
//! The tenure open starts when the owner's readiness is `Live`. It runs a [`Job::View`], builds a [`PossiblyNamed`]
//! over the view's layout and named checkpoint, confirms the shard record by the tenure's own exact-version write
//! ([`Job::Confirm`]), and opens the tenure's suffix ([`Job::Open`]) over the predecessor ends the warm load
//! certified. A warm tenure publishes a FILL only after its log opens. The open stops before the set is built when
//! the view's volume record holds a layout the volume does not admit: another layout than the one its attach
//! bound, or one over another metadata prefix. It also stops there when the tenure's attach loaded no checkpoint and
//! the view's shard record names one (LOAD-BEFORE-CHAIN). A later view whose layout differs from the one the set was
//! built under also stops it. So does a later view of such a tenure that the duties would take for their read, to
//! return the open to its Confirm or while the open stands `Opened`, when its shard record names a checkpoint that
//! no Publish of the tenure wrote, and a view that would return that open to its Confirm when its shard record
//! holds a suffix of another session.
//!
//! After a Publish whose outcome is unknown, the duties adopt a view's shard record as the next base only when it
//! names the checkpoint that Publish's base named or the one it submitted; any other checkpoint stops the open, so
//! no Confirm, suffix open or pass runs over a pointer the tenure did not write.
//!
//! Each Publish with an unknown outcome adds its submitted checkpoint to the checkpoints a view may name, until an
//! acknowledged own write, such as the settling Confirm below, settles the set. While the opened tenure holds a read, a newer view stops the open if its checkpoint differs from both the read's
//! checkpoint and every submitted checkpoint.
//!
//! Under a capture policy ([`Duties::capturing`]) the tenure then runs capture passes: a pass walks the membership,
//! reserves its stage's slot, encodes its cut on the recovery helpers and publishes a checkpoint through a
//! [`Job::Publish`]. A first Publish over a record that named no checkpoint moves the open from `Opened` back to
//! `Opening`, so the suffix opens, and after a store error back to `Viewing`, so the open runs again from the next
//! view.
//! A pass submits its Publish only to an idle lane, so the Publish is the lane's one outstanding job.
//!
//! After an unanswered or refused View or write, the tenure retries from the next periodic View using the same
//! [`PossiblyNamed`]. If the record names a checkpoint and the log stays closed, the
//! tenure retries Open with the returned read; the wait ahead of that retry is judged on the turn's sample
//! (TURN-SAMPLE).
//! [`Open::Stopped`] ends job submission for the open. A completion that shows the lane's client
//! withdrawn ends the tenure with [`Rerun::Withdrawn`]: the client issues no further request, so the next
//! incarnation opens one from the durable watermark.
//!
//! An Open's completion carries the opening's decision that the record leaves no LSN for a suffix of the tenure
//! ([`Done::Open`]). The turn that adopts a completion under that decision sets the owner's mutation latch,
//! whatever the opening's certification write returned, and each later adoption sets it again. The opening certifies
//! the predecessor ends before it refuses `Spent`, which stops the open. A certification write the store refused or
//! left unanswered returns the open to its View with the latch set, and the next Open sends the certification
//! writes the viewed record still lacks and no other request before it refuses `Spent`.
//!
//! A view is submitted when it is due on the turn's sample (TURN-SAMPLE). Its submission takes a deadline sample
//! of the serving clock ([`Owner::serving_now`]), takes the stored Report for its snapshot at that sample and
//! stamps its reads with it (STEP-READING).
//! A completed [`Job::View`] feeds [`Owner::observe_shard_view`] and uses its send time on the serving clock to
//! refresh the freshness clock or mark a failed read. The view completion
//! runs [`Owner::owner_poll`] over the snapshot, the reads and that send time. A view whose volume read fails polls
//! with the standby binding of the last volume record, the peers the instance lookup bound and the instances that
//! record's attach and ended entries bound, when READ-ORDER admits it. A missing or undecodable view record ends the
//! tenure with [`Rerun::Withdrawn`]. A [`Job::Listing`] reads the attachment listing once per listing period, due
//! on the turn's sample (TURN-SAMPLE); its request stamp, and its age at its adoption and at a view's submission,
//! read the clock at their own step (STEP-READING).
//!
//! A view read that shows a later tenure, another active volume or a retired own volume withdraws the owner as
//! deposed, and a shard read below the tenure's `(g, E)` withdraws it as a regression; the serving loop ends the
//! tenure on either.
//!
//! The duties keep what the status reports beside the owner's state: the listing result of the last poll, read with
//! [`poll::owner_listing`] over the reads the poll judged, and the store client's monitors the lane handed back with
//! the last adopted completion. A view that polls with no standby binding READ-ORDER admits judges the listing
//! without the records a binding could admit; when it leaves a listed record out, its result reads unavailable
//! unless the check found a foreign or duplicate record. The store counts are the tenure's: the duties take the lane's tally as the baseline
//! when the tenure open starts and report each later copy's gain over it.
//!
//! The reclaim step follows each poll that read the volume record ([`Owner::owner_reclaim`]): on a `Continue`
//! verdict the serving authority past its fencing boundary submits at most one ended-key preempt and returns the
//! ended pairs to drop. The duties keep each pair of a host the same View's shard record names owner or standby, and
//! every pair when that shard read failed (`droppable`). While no drop job is outstanding, the duties submit one
//! [`Job::Drop`] of the pairs left, an exact-version replace of the viewed volume record, after the turn's other
//! submissions. After a failed version
//! condition, an unknown outcome or a refused submit, the next poll uses a fresh read to determine which pairs to
//! drop; a store error that withdraws the client ends the incarnation with [`Rerun::Withdrawn`].
//!
//! The coverage duty writes held INVALIDATEs' pages through [`Job::Page`], or through [`Job::PageStep`] on a turn
//! that submits a suffix step, and submits either job only to an idle lane, so that job is the lane's one
//! outstanding job: a due view or shard-record write waits until its completion is adopted. That
//! turn submits a due view and defers the next page job to a later turn.
//! The job holds at most one request when
//! `page_single` is true and at most `page_most` requests otherwise. Requests
//! the lane refuses wait for a later turn. Each page completion goes to [`Owner::cover_end`], which acknowledges
//! the write's entries only on its acknowledged commit. An unresolved write with no value of the page from the
//! store, an unknown outcome or an unavailable re-read, holds its own page for a thirty-second of the view period
//! where another reply of its job answered, and the page's next request reads it; where no
//! reply of the job answered, it holds every page job for one view period. A page job, and
//! the end of a waiting page's hold, are due on the turn's sample (TURN-SAMPLE). A coverage
//! withdrawal ends the incarnation with the exit the authority names, which is [`Exit::Deposed`] for a page fence
//! of a later activated session, or with [`Rerun::Withdrawn`] while the authority still serves; an authority
//! already withdrawn that names no exit keeps its post-withdrawal poll.
//!
//! Once the open reached `Opened` over a record that names a checkpoint, a [`Job::Step`] runs one suffix store step: it
//! certifies the durable prefix and extends the reserved end, and the log admits records only up to the ends the store
//! committed. A submitted step sets the next one due one step period later, and a step is due, by its period or
//! by need, on the turn's sample (TURN-SAMPLE). A due step waits for an idle lane, so it
//! is the lane's one outstanding job from its submit to its adoption, and while the duties hold no read; the periods
//! it waits through count toward that one due step. When a turn gathers page requests and submits a suffix step,
//! [`Job::PageStep`] carries both. On adoption, the owner handles the step result and each page reply
//! independently, using the rules for [`Job::Step`] and [`Job::Page`], respectively. A capture pass's encode leaves the set on the owner thread, so
//! steps go out while it runs. After a Publish over a record that already named a checkpoint ends with a store error, a [`Job::Confirm`] over
//! the next view's read settles the set before the next capture start. A due handoff, a capture start with no free
//! checkpoint slot, a stage refused for placement and, for duties with no capture policy, a due publication set
//! [`Duties::roll_due`]. At the bound, duties built through both [`Duties::capturing`] and [`Duties::rolling`] roll
//! the tenure. [`Duties::roll_starts`] requires the viewed shard record to name the tenure and the duties read to agree
//! with the viewed record on its checkpoint and cut. The roll's steps:
//! stop fills,
//! publish a capture unless a capture start with no free checkpoint slot or a stage refused for
//! placement set `roll_due`, stop mutations, seal and certify the suffix with a [`Job::Certify`], withdraw for
//! `Cause::Planned` and end with [`Rerun::Planned`]. Either placement condition suppresses the roll's Publish for the
//! rest of the tenure. Until a roll starts, the tenure keeps serving hits and its log refuses mutations at the bound.
//!
//! A bound roll starts only for duties built through both of those builders (ROLL-START in `duties_roll.rs`), and
//! `roll_due`, once set, stays set for the rest of the tenure. A requested restart or transfer drains only under a
//! capture policy and otherwise resumes `cut` before any drain stage (REQUEST-START), so duties with no capture
//! policy complete no planned exit: at a suffix bound they set `roll_due` and serve hits, and the log refuses each
//! mutation at the bound before its acknowledgment, until the tenure ends another way. A restart of such an owner
//! clears the flag and keeps the bound: no Publish moved the record's floor, and once the reserved end stands at the
//! capacity over that floor the next tenure's suffix reservation is refused. The refusal stops the open of duties
//! with no capture policy, and a stopped open runs no step, so that tenure reports the flag unavailable while its
//! log stays closed and refuses mutations. A Publish by a tenure with a capture policy moves the bound. While an
//! owner's report reads the flag set, the deploy gate refuses the restart of its standby's host (`Reason::Roll` in
//! `failover/rollout/gate.rs`). The builders accept any subset and check none of this, so the code that builds an
//! owner's duties carries the requirement: duties of an owner whose standby's host the deploy gate restarts are built
//! through both `capturing` and `rolling`. With either builder missing no bound roll starts, so `roll_due`, once set,
//! holds that host's restart for the rest of the tenure.
//!
//! Duties built through [`Duties::requesting`] take each authenticated planned request the inbox delivers into the
//! same machine: a transfer drains, publishes, certifies, withdraws and transfers the shard to the named standby
//! through a [`Job::Transfer`], and a requested restart ends with [`Rerun::Planned`] as the roll does.
//!
//! Steps and a roll's certifies stop when the owner closes to writes. If a step's or a certify's store error withdraws
//! the store client, the incarnation ends on the turn that adopts the error, as it does for a Confirm or an Open.
//!
//! A step applies each end the store committed to the log under one bounded wait for the capture mutex on the lane
//! thread, and a wait that ends with it held leaves the log's end below the store's. The duties keep such ends owed
//! (`owed_ends`): the certified and the reserved end that a committed read of the shard record holds for the tenure's
//! suffix, each a maximum over what is owed already. Three adoptions set them: a step that lost an apply and
//! returned its committed read; a roll's acknowledged certify, whose read holds the certified end; and, behind a
//! step that lost an apply and returned a refusal, the next view's read that the duties take for their read. While
//! an end is owed, each turn of the owner thread that goes on past its adoption, the adopting one included, tries
//! the capture mutex once ([`Duties::land`]) and raises the log's ends to the owed ones, with no lane job and no
//! store write; a turn that returns an exit at or ahead of its adoption tries nothing. The ends stay owed until one
//! try finds both standing in the log, or finds a log that opened and is not of the tenure's pair, or finds the
//! mutex poisoned; a submit, a lost try and a step's store error clear nothing. A try that finds the mutex held
//! raises the pool's count of lost tries by one, as the owner thread's other calls of the suffix entry do, and
//! nothing in the lane's counts. A step whose sample lost its try made none of the sample's writes, so the step
//! behind it goes out whatever [`Duties::needed`] reads, until a step's sample lands.
//!
//! Invariants:
//!
//! - STORE-OFF-POLL: every store request of the tenure runs as a lane job, the pair drop and the transfer included.
//! - EndOrder: a pair leaves the volume record only by a drop job over the record a poll read after a Report that
//!   omitted the pair's key. An earlier poll observed the end mark before that Report's submission.
//! - NAMED-PAIR-KEPT: a drop job carries no pair of a host that the shard record its View read names owner or
//!   standby, and a View whose shard read failed submits no drop. A takeover CAS that a standby prepared before the
//!   reconciler ended its attach can commit after the end; the successor's pair then stays recorded for the next
//!   takeover's Predecessor check. The guard and the takeover's shard-first step-1 read close the order in which the
//!   end, the drop and a designation of that host fall between the takeover's two step-1 reads only while the
//!   owner's View reads the volume record before the shard record.
//! - SERIAL-ISSUE, PossNamedCoversStore: one shard-record job (Confirm, Open, Step, PageStep, Publish or Certify) is
//!   outstanding
//!   at a time, and it takes the one [`PossiblyNamed`] the duties hold; the transfer, the one shard-record job of a
//!   withdrawn owner, follows the acknowledged certify and carries no set; a second such job while the set is away
//!   fails the single-holder check. A capture encode takes a slot reservation the owner thread made in the set and
//!   leaves the set with the duties.
//! - READ-ORDER: a poll judges a Report and a listing that the duties took before they submitted the view whose
//!   volume record and shard record it reads. A binding of standbys is as old as the view whose volume record
//!   produced it, so a view whose volume read fails judges the whole listing against the last binding only when the
//!   duties adopted that listing before they submitted the view that produced the binding. Against a later listing
//!   it judges only the listed records that no binding admits, the own instance, a record that is no instance ID
//!   and a record listed twice: a standby that enrolled and attached after the last volume record read is outside
//!   that binding, and the device reservation fences its writes while the volume reads fail. A sequence stamp on
//!   each adopted listing and each submitted view records the order.
//! - TURN-SAMPLE: each turn hands the duties one sample of the turn clock, the reading the serving loop took at
//!   the turn's start, and a decision of the kind "due at or behind a time" reads that sample and no other: the
//!   view (`view_at`), the open's and the settling write (`open_at`), the listing (`listing_at`), the coverage
//!   page and the hold of a waiting page (`page_at`, `page_until`), the suffix step by its period and by need
//!   (`step_at`, `need_at`), the capture's start and pacing, the bound roll's retry, its awaited admission and its
//!   least age, the time of the stopped-fill roll's request (`kept_roll_at`),
//!   and the status period. The sample is the contract of each: where the owner's thread pauses between
//!   the sample and the decision, the decision can come one turn late, and the next due time it stamps from the
//!   sample lands early by that pause, for one period. None of them judges a bound, and no deadline counts from
//!   their stamps. Three further stamps are the sample by the same contract. The open's start (`open_from`) is the
//!   sample of the turn that set the open under way, and the least age of a roll over a record with no standby
//!   counts from it, so that roll can start short of its least age behind that step by that one turn's pause.
//!   The time the report's checkpoint age counts from ([`Owner::observe_shard_view`],
//!   [`Owner::checkpoint_current`]) is the sample of the turn that adopted the view or found the checkpoint
//!   current, and the status subtracts it from the sample of the turn that builds it: the age reads longer than
//!   the checkpoint has been named by the pause between the sample and the adoption, once for each naming,
//!   shorter by the pause between the sample of the status's turn and its build, and a
//!   status built in the naming turn reads the age zero.
//!   The date of a command that the device holds with no answer (`Sighting::Since` in `duties_unanswered.rs`) is
//!   the sample of a status turn later than the one that knew the command sent, and the command's age is judged
//!   against `HELD_US` on the sample of a later turn whose pick proved the device's completion queue empty: the
//!   date stands behind the send and the judged sample ahead of the proof, so behind a pause of the owner's
//!   thread the command is counted late and never early (AGE-INSIDE in that file).
//! - STEP-READING: a decision of the kind "still inside a bound", and a stamp that a deadline counts from, reads
//!   the turn clock at its own step, through the clock [`Duties::turn_reading`] takes, so no pause between the
//!   turn's sample and the step passes the bound or dates the stamp early: the listing's age at the view's
//!   submission, against the listing period; the listing's age at its adoption, against the listing deadline, with
//!   the adoption stamp the first age counts from; the listing's request stamp, read ahead of the submit, which
//!   the second age counts from; a planned request's receipt; the deadline of an accepted request and of a
//!   running exit, and the bound roll's start (TURN-CLOCK in `duties_roll.rs`); and the end of the REQUEST-AGAIN
//!   window (`again_until` in `duties_roll.rs`), which counts from the reading that judged a restart's deadline
//!   passed, at each step that resumes one there, so the window lasts its whole span behind the resume, and a
//!   restart's receipt, a reading too, is judged against it. One election reads the clock by the same rule: the
//!   age of a tenure whose storage stopped its fills is judged against the hour that elects its roll once, at
//!   the step of the first turn that sees the stopped fills (`Duties::kept_place_roll` in `duties_roll.rs`),
//!   and the answer is kept for the tenure, so a tenure that reaches its hour between that turn's sample and
//!   the step asks for its roll, and one short of the hour at the step asks for none, also once it is an hour
//!   old. That age counts from the open's start, a sample (TURN-SAMPLE), and reads longer than the tenure by
//!   that one turn's pause. Every time the duties hand the owner stays the turn's sample, and the authority judges
//!   its window and its deadlines on its own clock. A
//!   view's submission reads that clock by the same rule: it takes the authority's deadline sample at its own
//!   step ([`Owner::serving_now`]), ahead of its snapshot, so the age of the stored Report is judged, and the
//!   view's reads are stamped, behind every hold of the thread that precedes that step; the sample is a lower
//!   bound of the reads' send. A listing's request reads that clock the same way: its hold is judged on the
//!   serving clock alone, at the adoption of the view that carries the listing, and counts from a sample of that
//!   clock taken at the request's own step, ahead of the submit ([`Owner::serving_sampled`]), so no pause ahead
//!   of the send ages the listing, and no reading of one clock is turned into the other's. The owner's poll is no
//!   such step: a turn whose poll ended behind a recovery of the
//!   owner's port took no sample, and the sample of the turn before lies ahead of that recovery's hold.
//!   A clock can give a step no reading: the turn clock of an incarnation answers a failed boot clock apart from
//!   a reading ([`super::turns::TurnTime`]) and raises the stop that ends the tenure, and the serving clock's
//!   pass can record a fault. A step that gets none takes no stamp, judges nothing and does nothing that its
//!   bound allows. A request is not received, a listing is neither sent nor adopted, and a view goes out
//!   without its listing. The roll's step does not run: an accepted request, a running exit that has not
//!   withdrawn and a due bound roll stand as they stood, with nothing withdrawn, started or resumed, and the
//!   status reads of each what it read ahead of that turn. The turn returns no exit for the missing reading, so
//!   the serving loop ends the tenure on the stop the failed clock raised, and a teardown goes on at that clock's
//!   steps.
//! - LOAD-BEFORE-CHAIN: a suffix enters a chain behind another tenure's suffix only by an opening of a tenure
//!   whose committed warm load read that suffix; the suffix's certified end then stands at the end that load read,
//!   or the opening first raises it to that end. The duties build their set for a tenure with no warm layout only
//!   over a record that names no checkpoint, and that View stops on a record that names none and holds a suffix.
//!   A later View of such a tenure becomes the duties' read, to return the open to its Confirm after a failed write
//!   or as the base of the next shard-record write while the open stands `Opened`, only over a record that names
//!   no checkpoint or one a Publish of the tenure wrote, by the whole name the duties kept at the completion of a
//!   Publish that was acknowledged or may have committed, and only while the set the duties hold still holds that
//!   name's slot: an own success that settled the set to another checkpoint disproved the Publish. A View that
//!   returns the open of such a tenure to its Confirm passes, in addition, only over a record whose suffixes are
//!   all of the tenure's own session, as its own reservation of unknown outcome leaves it, so the Open behind that
//!   Confirm reserves the tenure's suffix behind no other tenure's. An Open that follows an acknowledged Publish
//!   with no View between runs over the record that Publish returned. So a checkpoint its later shard-record
//!   writes run over is its own. A View adopted while the open stands `Opened` is held to the checkpoint's name
//!   and not to the ancestry.
//!   A tenure with a warm layout reached `Live` behind its committed load: an attach that began a warm read ends
//!   every other way with its readiness withheld, closed or stopped. The set's build takes that load's ends for the
//!   Open.
//! - A `Deposed` verdict ends the incarnation with [`Exit::Deposed`] when [`Owner::has_successor`] returns `true`.
//!   When it returns `false`, `Deposed` ends the incarnation with the exit from [`super::serve::ended`], or with
//!   [`Rerun::Withdrawn`] if `ended` returns `None`. A `Retire` verdict parks it with [`Exit::Retire`]. The `Deposed`
//!   and `Retire` paths perform zero writes (ROLE-BOUND). A `Withdraw` keeps the view running, and under a recorded
//!   holder of another host while the shard read names this tenure it ends the incarnation with
//!   [`Rerun::RecordedHolder`].

use std::num::NonZeroU64;

use super::exit::{Exit, Rerun};
use super::gate::HostGate;
use super::inputs;
use super::lane::{Done, Job, Lane, Listing, Monitors, Plane};
use crate::failover::attachments::{InstanceId, Mismatch, Peer};
use crate::failover::bounds::Bounds;
use crate::failover::evidence::{Pair, ReservationType};
use crate::failover::flip::volume_state;
use crate::failover::poll::{self, Holder, Verdict};
use crate::failover::reconcile::{LISTING_HOLD_US, StandbyGate, foreign};
use crate::failover::records::{
    Host, Layout, NamedCheckpoint, ShardRecord, StandbyWord, VolumeRecord, VolumeState,
};
use crate::failover::report::{Enumeration, Gauge};
use crate::failover::retire::{Target, Trigger};
use crate::failover::serving::{Cause, Event, ReportTrigger, State};
use crate::failover::withhold::W_US;
use crate::net::{Datagrams, Owner};
use crate::storage::checkpoint::{
    LostTries, PossiblyNamed, SuffixBounds, SuffixDue, UnitTerms, WriteRefused, certain_end,
    inherited, required_history,
};
use crate::storage::page_coverage::{
    Cover, Entry as CoverageEntry, PageReply, PageRequest, Withdraw,
};
use crate::storage::store::{AT_ONCE, Read, Refusal, Store, StoreError, Version, WatermarkLog};
use crate::storage::{CaptureError, Disk, Platform, PolledRefusal, PolledReport, Readiness};

/// `Viewing`, `Confirming` and `Opening` each cover both an outstanding job and the wait before its retry.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Open {
    /// The open waits for the owner's readiness to reach `Live`.
    Due,
    /// The tenure uses the volume and shard reads from the first successful View to build its [`PossiblyNamed`].
    Viewing,
    /// The tenure writes the viewed shard record back at its exact version.
    Confirming,
    /// The tenure certifies the predecessor ends, reserves its own suffix and opens the log.
    Opening,
    /// When the record names a checkpoint, `Opened` means the log is open, except after the suffix reservation
    /// refused `Chain`. A record that names none, or that refusal, leaves the log closed until the tenure's next
    /// Publish moves the open back to `Opening`.
    Opened,
    /// The open ends here because the lane runs over another storage than the owner's, the suffix bounds or the
    /// view's layout admit no log, the first View's layout differs from the layout the owner's attach bound, which
    /// is the warm read's layout after a warm attach and the layout of the authority's volume record after a cold
    /// one, that attach bound no layout over the storage's metadata units, the first View of a tenure with no warm
    /// layout shows a record that names a checkpoint, a later View's layout
    /// differs from the set's layout or its checkpoint from the tenure's, a View that returns the open of a tenure
    /// with no warm layout to its Confirm holds a suffix of another session, the view shows another tenure or another
    /// active volume or a volume record that names another shard than the shard record's, a view record is missing
    /// or undecodable, the client withdrew, the chain admits no suffix of the tenure, the opening returned
    /// `WriteRefused::Layout`, `WriteRefused::Manifest` or `WriteRefused::Spent`, or the owner withdrew.
    /// A suffix step ends the open when it returns `WriteRefused::Tenure` or `WriteRefused::Layout`.
    Stopped,
}

/// The tenure's one [`PossiblyNamed`]: `Unbuilt` before the first View, `Here` while the duties hold it, `Away`
/// while a lane job carries it, with what a capture pass's unit commands read of it where that job is a suffix step.
enum Set {
    Unbuilt,
    Here(PossiblyNamed),
    Away(Option<UnitTerms>),
}

/// The shard record may name the prior checkpoint or a submitted checkpoint while a Publish's outcome is unknown.
struct Unsettled {
    /// The checkpoint the base of the first such Publish named.
    prior: Option<NamedCheckpoint>,
    /// The checkpoint each such Publish submitted.
    submitted: Vec<NamedCheckpoint>,
}

impl Unsettled {
    fn submitted(&self, named: Option<NamedCheckpoint>) -> bool {
        named.is_some_and(|named| self.submitted.contains(&named))
    }
}

/// `Judged` classifies the view's shard record for the opened tenure relative to the read the duties hold.
enum Judged {
    /// The record's version is at or below the held read's, or a Publish is outstanding and the record may reflect
    /// that Publish's commit.
    Stale,
    /// The record's version is above the held read's, and the record names the held read's checkpoint or one an
    /// unsettled Publish submitted.
    Base,
    /// The record's version is above the held read's, and the record names any other checkpoint.
    Foreign,
}

/// The longest view period, half the availability withhold's `W_US`.
pub const VIEW_US: u64 = W_US / 2;

/// At `row >= THROTTLE_STEPS + 1`, [`throttle_hold`] returns `view_us.max(1)`.
const THROTTLE_STEPS: u32 = 5;

/// `throttle_hold` returns `(view_us >> THROTTLE_STEPS).max(1)` for `row <= 1`. Each row from `2` through
/// `THROTTLE_STEPS + 1` reduces the shift by one bit; the shift stays zero thereafter.
fn throttle_hold(view_us: u64, row: u32) -> u64 {
    let halvings = THROTTLE_STEPS.saturating_sub(row.saturating_sub(1));
    (view_us >> halvings).max(1)
}

const AGAIN_FIRST_US: u64 = 10_000;

fn again_holds(view_us: u64) -> (u64, u64) {
    let first = throttle_hold(view_us, 1).min(AGAIN_FIRST_US);
    (first, throttle_hold(view_us, 3))
}

const VIEW_RETRY_US: u64 = 1_000;

/// The assumed attachment-listing period.
pub const LISTING_US: u64 = 60_000_000;

/// The longest host-side listing deadline.
pub const LISTING_DEADLINE_US: u64 = 1_000_000;

pub(super) const MISBOUND: &str = "duties: the holder names another volume than the bump committed";

// The zone loop admits a detach settle time only above its floor, and `Periods::new` keeps the span a poll holds a
// listing below `LISTING_HOLD_US`. A settle time covers every admitted span while the two constants are equal.

const _: () =
    assert!(crate::failover::zone_loop::config::DETACH_SETTLE_FLOOR_US == LISTING_HOLD_US);

/// The periods and deadlines of a tenure's record view and attachment listing that POLL-WITHIN-WINDOW admits.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct Periods {
    view_us: u64,
    listing_us: u64,
    store_deadline_us: u64,
    listing_deadline_us: u64,
    step_us: u64,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum PeriodRefusal {
    View,
    Listing,
    ListingDeadline,
    Deadlines,
    Window,
}

impl Periods {
    /// `listing_deadline_us`
    /// bounds one [`ControlPlane::attachments`](crate::failover::attachments::ControlPlane::attachments) call. The
    /// refusals keep POLL-WITHIN-WINDOW, and the upper bound on the listing period keeps the span a poll holds a
    /// listing below [`LISTING_HOLD_US`]: a poll's volume read follows the request of the listing it judges by at
    /// most the listing deadline, the listing period, the one running job ahead of the submitted view and the view's
    /// volume read, while each call meets its deadline and the lane thread and the owner thread run.
    ///
    /// # Errors
    ///
    /// [`PeriodRefusal::View`] for a view period of zero or above [`VIEW_US`], [`PeriodRefusal::ListingDeadline`]
    /// for a listing deadline of zero or above [`LISTING_DEADLINE_US`], [`PeriodRefusal::Listing`] when
    /// `listing_us < view_us`, [`PeriodRefusal::Deadlines`] when `store_deadline_us == 0` or the two store calls of
    /// a view and the longer of the listing deadline and the store deadline sum to the view period or more,
    /// [`PeriodRefusal::Listing`] when the listing period, the listing deadline, the longer of the listing deadline
    /// and the store deadline, and one store call sum to [`LISTING_HOLD_US`] or more, and [`PeriodRefusal::Window`]
    /// when `bounds.report_deadline()`, the view period, the longer of the listing deadline and two store calls,
    /// and the two store calls of a view sum to `bounds.window()` or more.
    pub fn new(
        bounds: &Bounds,
        view_us: u64,
        listing_us: u64,
        (store_deadline_us, listing_deadline_us): (u64, u64),
    ) -> Result<Self, PeriodRefusal> {
        if view_us == 0 || view_us > VIEW_US {
            return Err(PeriodRefusal::View);
        }
        if listing_us < view_us {
            return Err(PeriodRefusal::Listing);
        }
        if listing_deadline_us == 0 || listing_deadline_us > LISTING_DEADLINE_US {
            return Err(PeriodRefusal::ListingDeadline);
        }
        let reads_us = store_deadline_us.saturating_mul(2);
        let behind_us = listing_deadline_us.max(store_deadline_us);
        if store_deadline_us == 0 || reads_us.saturating_add(behind_us) >= view_us {
            return Err(PeriodRefusal::Deadlines);
        }
        let held_us = listing_us
            .saturating_add(listing_deadline_us)
            .saturating_add(behind_us)
            .saturating_add(store_deadline_us);
        if held_us >= LISTING_HOLD_US {
            return Err(PeriodRefusal::Listing);
        }
        let periods = Self {
            view_us,
            listing_us,
            store_deadline_us,
            listing_deadline_us,
            step_us: view_us,
        };
        periods.within(bounds).map(|()| periods)
    }

    /// Whether these periods keep POLL-WITHIN-WINDOW under `bounds`, the last check of [`Periods::new`]. Periods
    /// are validated under one [`Bounds`] and may serve a tenure whose inputs hold another, so the code that
    /// pairs the two checks the periods against the bounds that serve.
    ///
    /// # Errors
    ///
    /// [`PeriodRefusal::Window`] when `bounds.report_deadline()`, the view period, the longer of the listing
    /// deadline and two store calls, and the two store calls of a view sum to `bounds.window()` or more.
    pub fn within(&self, bounds: &Bounds) -> Result<(), PeriodRefusal> {
        let reads_us = self.store_deadline_us.saturating_mul(2);
        let ahead_us = self.listing_deadline_us.max(reads_us);
        let poll_us = (bounds.report_deadline())
            .saturating_add(self.view_us)
            .saturating_add(ahead_us)
            .saturating_add(reads_us);
        if poll_us >= bounds.window() {
            return Err(PeriodRefusal::Window);
        }
        Ok(())
    }

    /// Submitting a suffix step makes the next step due `step_us` microseconds later. [`Periods::new`] sets the step
    /// period to the view period; `with_step` accepts any nonzero `step_us`.
    pub fn with_step(self, step_us: NonZeroU64) -> Self {
        Self {
            step_us: step_us.get(),
            ..self
        }
    }

    /// The deadline of one store call of the lane. The store class's request deadline and its watermark-log write
    /// stay within it.
    pub fn store_deadline_us(&self) -> u64 {
        self.store_deadline_us
    }

    /// The deadline the control-plane class enforces on one listing call.
    pub fn listing_deadline_us(&self) -> u64 {
        self.listing_deadline_us
    }
}

/// The identity a tenure's polls judge by. `holder` names the own volume and the own instance; each poll takes
/// the holder's host from the owner of the tenure's target, so the `host` given here is unread. `instance` returns
/// `Some` only for the verified instance of a standby host the caller expects on this volume, and `None` for every
/// other host, as [`inputs::peers`] requires: the poll admits the listed instance of each host it binds.
pub struct Records<'l> {
    pub holder: Holder,
    pub instance: &'l dyn Fn(Host) -> Option<InstanceId>,
}

/// A value and the duties' sequence stamp at the event that produced it.
type Stamped<T> = (T, u64);

/// The Report and the listing a view's poll judges, both taken when the duties submit the view, and the view's
/// stamp. The listing carries its adoption time and the stamp of its adoption.
type Snapshot = (
    Result<PolledReport, PolledRefusal>,
    Option<(Vec<String>, u64, u64)>,
    u64,
);

type Viewed<R> = Result<Read<R>, StoreError>;

pub struct Duties<'l, S, L, P: Platform> {
    /// The gate of the owner's reclaim step, [`Owner::owner_reclaim`], and of the planned transfer, which only test
    /// builds and a build under the lab cfg construct. A transfer job carries it while it runs.
    standby: Option<StandbyGate>,
    lane: Lane<'l, S, L, P>,
    records: Records<'l>,
    plane: Option<Plane>,
    bounds: SuffixBounds,
    periods: Periods,
    open: Open,
    possible: Set,
    read: Option<Read<ShardRecord>>,
    writing: bool,
    open_at: u64,
    /// `open_from` records the turn's `now` when `open` transitions from [`Open::Due`] to [`Open::Viewing`] or
    /// [`Open::Stopped`].
    open_from: Option<u64>,
    viewing: Option<Snapshot>,
    view_at: u64,
    view_retried: bool,
    /// The views the duties submitted this tenure; the completed view is number `views`, since one is outstanding at
    /// a time.
    pub(super) views: u64,
    /// The standby binding of the last volume record, stamped with the view that read the record: the peers the
    /// instance lookup bound, then each instance an attach or ended entry of another host bound, with its host. A
    /// view without the volume record judges its listing against this set, which is the set the record admitted.
    peers: Option<Stamped<Vec<Peer>>>,
    listing_at: u64,
    /// The last listing with its adoption time and stamp.
    listed: Option<(Vec<String>, u64, u64)>,
    listing_sent_on_serving_clock: u64,
    listed_sent_on_serving_clock: u64,
    /// The sequence stamp, advanced at each listing adoption and each view submission.
    stamp: u64,
    /// A listing call completed.
    listing_returned: bool,
    /// The outstanding view's snapshot holds no listing, and a listing call completed before it.
    unlisted: bool,
    /// The listing result of the last poll, unavailable when the poll left a listed record unjudged and found no
    /// foreign or duplicate record.
    enumeration: Enumeration,
    /// The lane's monitors when the tenure open started.
    baseline: Option<Monitors>,
    unobserved: u64,
    paging: bool,
    dropping: bool,
    /// The volume read and the ended pairs the reclaim step of the View this turn adopted returned.
    reclaimed: Option<(Read<VolumeRecord>, Vec<Pair>)>,
    page_next: Vec<PageRequest>,
    page_after: Option<u16>,
    /// A page job whose replies were all throttled or unresolved limits the next page job to one request.
    page_single: bool,
    page_at: u64,
    /// The pages whose last request ended throttled, or unresolved beside an answered reply of its job, in reply
    /// order.
    page_waiting: Vec<u16>,
    /// `page_until[i]` is the earliest start time of the next request of page `page_waiting[i]`.
    page_until: Vec<u64>,
    /// The pages of `page_waiting` whose last request ended unresolved. The next request of each reads the page:
    /// its write may have committed, so the read value is the basis of the page's next write.
    page_unsure: Vec<u16>,
    /// `page_quiet` records `owner.held_invalidations()` when a scan from the lowest page yields zero requests
    /// while a throttled page is waiting. [`Duties::cover`] scans again once a hold ends or the held count
    /// differs.
    page_quiet: Option<usize>,
    /// `page_misses` counts adopted page jobs with at least one throttled reply and only throttled or unresolved
    /// replies since the last `Next`, `Rebased`, or `Done` reply.
    page_misses: u32,
    /// `page_most` is the request limit of a page job while `page_single` is false, from 1 through [`AT_ONCE`]. An
    /// adopted job with zero throttled replies doubles it,
    /// up to [`AT_ONCE`].
    page_most: usize,
    /// When `page_due` is set, a certified-end ask counts only if it serves a claim.
    page_due: bool,
    page_retried: Vec<u16>,
    acknowledged: Vec<CoverageEntry>,
    capture: Option<capture::Capture>,
    /// The last view read a shard record that names this tenure.
    viewed_tenure: bool,
    /// The tenure's last adopted view returned both records.
    viewed_whole: bool,
    /// The layout the set was built under.
    layout: Option<Layout>,
    /// `unsettled` holds the checkpoints of Publishes with an unknown outcome until an acknowledged own write
    /// settles the set.
    unsettled: Option<Unsettled>,
    /// The checkpoint names this tenure's own Publishes wrote: the name of the last acknowledged Publish, and of each
    /// Publish since that ended in a store error and may have committed. A later own success that settles the set to
    /// another checkpoint disproves such a Publish and leaves its name here, so a name counts only while the set
    /// `possible` holds the name's slot. `names_own` guards a later View by these names (LOAD-BEFORE-CHAIN).
    wrote: Vec<(NamedCheckpoint, Option<u32>)>,
    quarantine: Gauge,
    step_at: u64,
    /// `need_at` sets the earliest turn time for a step ahead of `step_at`.
    need_at: u64,
    step_retried: bool,
    /// The certified and the reserved end that a committed read of the shard record holds for the tenure's suffix
    /// and that the log may lack, each a maximum over what is owed already. [`Duties::owe`] sets them and
    /// [`Duties::land`] alone clears them.
    owed_ends: Option<(u64, u64)>,
    /// A step lost an apply behind a commit and returned a refusal, so it handed back no committed read: the next
    /// view's read that the duties take for their read supplies the owed ends.
    owed_from_view: bool,
    /// The last step adopted lost its sample, so the next step goes out whatever [`Duties::needed`] reads.
    sample_lost: bool,
    suffix_seen: u64,
    step_from: Option<(Version, bool)>,
    #[cfg(test)]
    pub(crate) period_only: bool,
    #[cfg(test)]
    pub(crate) margin_only: bool,
    /// A suffix step holds the set on the lane.
    stepping: bool,
    /// The signals of the last suffix step that returned them. `due` is `None` until a step returns them, and after a
    /// step whose sample fails its one try of the capture mutex or finds the storage in finalization, whose storage
    /// or opened log belongs to a different pair than the set, or whose read the set does not hold under `own`. A
    /// Publish that commits after that step clears the publication bit ([`Duties::publication_settled`]).
    due: Option<SuffixDue>,
    /// The refusal of the last step adopted, `None` once a step committed.
    #[cfg(test)]
    step_refusal: Option<WriteRefused>,
    roll_due: bool,
    /// A suffix step sampled the signals.
    sampled: bool,
    /// `kept_roll_at` stays `None` until storage stops fills, then holds the scheduled time for the tenure's roll
    /// request.
    kept_roll_at: Option<u64>,
    linking: Option<status::Linking<'l>>,
    /// The `(g, owner, E)` of the last shard record the tenure read.
    target: Option<Target>,
    request: Option<super::link::Request>,
    /// The requests one inbox drain delivered, in delivery order, for duties built through [`Duties::requesting`];
    /// the inbox holds at most [`super::link::INBOX`] messages, the capacity reserved at construction.
    delivered: Vec<super::link::Request>,
    /// The slot of a Publish over a record that already named a checkpoint, ended with a store error: a Confirm
    /// settles the set before the next capture start.
    settling: Option<u32>,
    /// `roll_unpublished` stays set for the rest of the tenure once a capture start with no free checkpoint slot or
    /// a stage refused for placement sets `roll_due`; the roll then skips its Publish.
    roll_unpublished: bool,
    /// Boxed, so the turn of a running roll moves a pointer when it takes the roll out of the duties and returns it.
    rolling: Option<Box<roll::Roll>>,
    /// The last answer on a standby whose stated limits a view compared, kept through the views that compare none.
    standby_word: Option<StandbyWord>,
    /// The host of the last word that named a standby short, until a word says that the same host can hold the set.
    standby_short: Option<Host>,
    composing: Option<Box<dyn roll::Composes>>,
    start_refused: Option<crate::storage::StartRefusal>,
    /// The words of the last refusal of the next start's configuration file, beside `StartRefusal::File`.
    start_words: Option<String>,
    /// A judgment of the next start's configuration file admitted the start that is being asked for.
    filed: bool,
    /// The composition holds a read of the next start's configuration file whose judgment an admission awaits.
    asked: bool,
    /// The roll's turn asked for an admission of the next start, or waited for the time of its next ask.
    polled: bool,
    shaped: bool,
    /// The open settled with the log closed; the next committed Publish runs the open again.
    open_again: bool,
    /// `settle` sets it when the opening decided that the record leaves no LSN for a suffix of the tenure, beside
    /// [`WriteRefused::Spent`], which stops the open, and beside a failed certification, behind which the open runs
    /// again. Once set it stays set, and each turn that adopts a completion sets the owner's mutation latch under it.
    spent: bool,
}

impl<'l, S: Store, L: WatermarkLog, P: Platform> Duties<'l, S, L, P> {
    /// `lane` uses the owner process's client and storage. `plane` lists the own volume's attachments; with `None`
    /// every poll carries no listing.
    ///
    /// # Panics
    ///
    /// When `lane` holds an outstanding job: every completion the duties adopt is of a job they submitted.
    pub fn new(
        gates: (&HostGate, StandbyGate),
        lane: Lane<'l, S, L, P>,
        records: Records<'l>,
        plane: Option<Plane>,
        bounds: SuffixBounds,
        periods: Periods,
    ) -> Self {
        Self::over(gates, &mut Some(lane), records, plane, bounds, periods)
    }

    /// [`Duties::new`] over the lane `started` holds, for a caller that keeps the lane where this builder unwinds.
    /// The lane leaves `started` as the builder's last step, behind every step that can unwind, so an unwind
    /// leaves it there, with its thread running and its client held.
    ///
    /// # Panics
    ///
    /// When `started` holds no lane, or a lane with an outstanding job, which stays in `started`.
    pub fn over(
        (gate, standby): (&HostGate, StandbyGate),
        started: &mut Option<Lane<'l, S, L, P>>,
        records: Records<'l>,
        plane: Option<Plane>,
        bounds: SuffixBounds,
        periods: Periods,
    ) -> Self {
        let delivered = Vec::with_capacity(super::link::INBOX);
        #[cfg(test)]
        tests::building(tests::Builder::New);
        let lane = started
            .take_if(|lane| lane.is_idle())
            .expect("the duties start over an idle lane");
        Self {
            standby: Some(standby),
            lane,
            records,
            plane,
            bounds,
            periods,
            open: Open::Due,
            possible: Set::Unbuilt,
            read: None,
            writing: false,
            open_at: 0,
            open_from: None,
            viewing: None,
            view_at: 0,
            view_retried: false,
            views: 0,
            peers: None,
            listing_at: 0,
            listed: None,
            listing_sent_on_serving_clock: 0,
            listed_sent_on_serving_clock: 0,
            stamp: 0,
            listing_returned: false,
            unlisted: false,
            enumeration: Enumeration::Unavailable,
            baseline: None,
            unobserved: 0,
            paging: false,
            dropping: false,
            reclaimed: None,
            page_next: Vec::new(),
            page_after: None,
            page_single: false,
            page_at: 0,
            page_waiting: Vec::new(),
            page_until: Vec::new(),
            page_unsure: Vec::new(),
            page_quiet: None,
            page_misses: 0,
            page_most: AT_ONCE,
            page_due: false,
            page_retried: Vec::new(),
            acknowledged: Vec::new(),
            capture: None,
            viewed_tenure: false,
            viewed_whole: false,
            layout: None,
            unsettled: None,
            wrote: Vec::new(),
            quarantine: Gauge::Unavailable,
            step_at: 0,
            need_at: 0,
            step_retried: false,
            owed_ends: None,
            owed_from_view: false,
            sample_lost: false,
            suffix_seen: 0,
            step_from: None,
            #[cfg(test)]
            period_only: false,
            #[cfg(test)]
            margin_only: false,
            stepping: false,
            due: None,
            #[cfg(test)]
            step_refusal: None,
            roll_due: false,
            sampled: false,
            kept_roll_at: None,
            settling: None,
            linking: None,
            target: None,
            request: None,
            delivered,
            roll_unpublished: false,
            rolling: None,
            standby_word: None,
            standby_short: None,
            composing: None,
            start_refused: None,
            start_words: None,
            filed: false,
            asked: false,
            polled: false,
            shaped: gate.shaped(),
            open_again: false,
            spent: false,
        }
    }

    /// The turn returns [`Exit::Rerun`] with [`Rerun::Unwound`] if the adopted completion is [`Done::Panicked`]; for
    /// an adopted View, the exit of its poll, and otherwise [`Rerun::Withdrawn`] if its reads show the client withdrawn
    /// or a record missing or undecodable; [`Rerun::Withdrawn`] if another adopted completion shows the client
    /// withdrawn, in any state of the open; the exit of a coverage step that failed, the exit of a capture pass that
    /// ends the tenure, the exit of a planned exit ([`Rerun::Planned`], [`Exit::Stopped`] after an acknowledged
    /// transfer, [`Exit::Deposed`] when the view after a refused or unknown transfer shows a later tenure, or the exit
    /// [`super::serve::ended`] names when an earlier cause withdrew the tenure), and `None` otherwise. A panicked job
    /// loses the set or the listing's plane it carried.
    ///
    /// While the duties owe the log an end the store committed, a turn that goes on past its adoption tries once,
    /// ahead of its submits, to raise the log to it ([`Duties::land`]).
    ///
    /// Each step runs behind a test of conditions it needs, so a turn with no completion to adopt, an open that
    /// ended with no settling Confirm pending, no view, listing or suffix step due, no coverage work and no capture
    /// policy calls none of them.
    ///
    /// `now` is the turn's sample, the reading of the turn clock the serving loop took at the turn's start, and
    /// `clock` reads that clock again: nondecreasing and on the timeline of `now`, as [`super::serve::serve`]
    /// requires of its `now`, or `None` where the clock gives no reading. A decision that is due at or behind a
    /// time reads `now` (TURN-SAMPLE). A bound, and a
    /// stamp a deadline counts from, reads `clock` at its own step (STEP-READING), so a turn with no such step
    /// reads `clock` not at all; a step that gets no reading takes no stamp and does not run, as STEP-READING
    /// states for each. The further stamps that TURN-SAMPLE lists stand outside that rule and read no
    /// clock. One is the date that a status's sighting gives a command held with no answer: the sighting takes
    /// the date and judges the command's age on the turn's sample, so that the count comes late and never early
    /// (AGE-INSIDE in `duties_unanswered.rs`).
    ///
    /// # Panics
    ///
    /// When a shard-record job would take the set while another carries it (PossNamedCoversStore), or the lane
    /// refuses a submit while no job is outstanding.
    pub fn turn_reading<'a, D: Disk, T: Datagrams<'a>>(
        &mut self,
        owner: &mut Owner<'_, 'a, '_, P, D, T>,
        now: u64,
        clock: &mut dyn FnMut() -> Option<u64>,
    ) -> Option<Exit> {
        if let Some(exit) = self.misbound(owner) {
            self.open = Open::Stopped;
            self.publish(owner, now, true);
            return Some(exit);
        }
        self.inbound(owner, now);
        if !self.delivered.is_empty() {
            self.intake(owner, now, clock);
        }
        self.acknowledged.clear();
        if self.reclaimed.is_some() {
            self.reclaimed = None;
        }
        if let Some(listed) = self.lane.listed()
            && let Some(exit) = self.adopt(owner, listed, now, clock)
        {
            self.publish(owner, now, true);
            return Some(exit);
        }
        let mut paged = false;
        let mut stepped = false;
        if let Some(done) = self.lane.poll() {
            paged = matches!(done, Done::Page { .. } | Done::PageStep { .. });
            stepped = matches!(done, Done::Step { .. } | Done::PageStep { .. });
            let exit = self.adopt(owner, done, now, clock);
            owner.cover_answers(&mut self.acknowledged);
            if let Some(monitors) = self.lane.monitors() {
                owner.note_store_calls(monitors.silent, monitors.calls);
            }
            let latch = self.spent;
            #[cfg(test)]
            let latch = latch
                && crate::storage::checkpoint::PLANT.with(std::cell::Cell::get)
                    != Some(crate::storage::checkpoint::Plant::Unlatched);
            if latch {
                owner.refuse_mutations();
            }
            if let Some(exit) = exit {
                self.publish(owner, now, true);
                return Some(exit);
            }
        } else {
            owner.cover_answers(&mut self.acknowledged);
        }
        if let Set::Here(set) = &mut self.possible
            && owner.storage().strayed()
        {
            set.stray();
        }
        if !matches!(self.open, Open::Opened | Open::Stopped) {
            self.advance(owner, now);
        }
        if let Some(owed) = self.owed_ends {
            self.land(owner, owed);
        }
        // A queued View runs ahead of every other job, so no elective read is submitted while the withdrawn owner's
        // transfer waits on the lane; the reread a refused or unknown outcome asks for is submitted as usual.
        let transferring = self.transfer_waits(owner);
        if now >= self.view_at && self.viewing.is_none() && !transferring {
            self.view(owner, now, clock);
        }
        if matches!(self.open, Open::Confirming | Open::Opening) || self.settling.is_some() {
            self.write(owner, now);
        }
        if now >= self.listing_at && self.plane.is_some() && !transferring {
            self.list(owner, now, clock);
        }
        if let Some((read, pairs)) = self.reclaimed.take() {
            self.drop_pairs(owner, read, pairs);
        }
        // With no follow-up request saved, no page to move on from and nothing waiting at the owner, the coverage
        // step would start no write and change nothing.
        let covers = !self.page_next.is_empty() || self.page_after.is_some() || owner.cover_waits();
        if !covers {
            self.page_quiet = None;
        }
        let midway = self.page_after.is_some();
        let mut pages = Vec::new();
        if !paged
            && covers
            && !self.paging
            && now >= self.page_at
            && let Some(exit) = self.cover(owner, now, &mut pages)
        {
            self.publish(owner, now, true);
            return Some(exit);
        }
        let wrapped = midway && self.page_after.is_none();
        self.page_due = covers && pages.is_empty() && (paged || wrapped);
        // A submitted step shares one lane job with the turn's page requests.
        let steps = !stepped && self.open == Open::Opened && !self.roll_sealed();
        let beside = steps && !pages.is_empty() && now >= self.step_at;
        if beside || (steps && (self.asked(now) || self.suffix_moved(now) || self.overdue(now))) {
            self.step(owner, now, &mut pages);
        }
        if !pages.is_empty() {
            self.page(pages);
        }
        // On a turn that both ask for it the pass takes the set before a step of the period that the log does not
        // need, so a step period at or below a lane round trip still leaves the pass its turns. A pass that ends the tenure ends the turn.
        if let Some(exit) = self.capture(owner, now) {
            self.publish(owner, now, true);
            return Some(exit);
        }
        if self.open == Open::Opened && now >= self.step_at && !self.roll_sealed() {
            self.step(owner, now, &mut Vec::new());
        }
        if owner.storage().kept_units() != 0 {
            self.kept_place_roll(owner, now, clock);
        }
        let exit = self.roll(owner, now, clock);
        self.publish(owner, now, exit.is_some());
        exit
    }

    /// [`Duties::turn_reading`] for a caller whose clock does not move inside a turn: every reading of the turn is
    /// `now`, the turn's sample.
    pub fn turn<'a, D: Disk, T: Datagrams<'a>>(
        &mut self,
        owner: &mut Owner<'_, 'a, '_, P, D, T>,
        now: u64,
    ) -> Option<Exit> {
        self.turn_reading(owner, now, &mut || Some(now))
    }

    fn misbound<'a, D: Disk, T: Datagrams<'a>>(
        &self,
        owner: &Owner<'_, 'a, '_, P, D, T>,
    ) -> Option<Exit> {
        let active = owner.tenure().active();
        (owner.window_basis() == Some(crate::storage::Basis::Record)
            && self.records.holder.volume != active)
            .then(|| Exit::Fault(MISBOUND.to_owned()))
    }

    /// Starts the open once the owner is `Live`, and stops an open under way once the owner closed to writes.
    #[inline(never)]
    fn advance<'a, D: Disk, T: Datagrams<'a>>(
        &mut self,
        owner: &Owner<'_, 'a, '_, P, D, T>,
        now: u64,
    ) {
        if self.open == Open::Due && owner.readiness() == Readiness::Live {
            let own = std::ptr::eq(self.lane.storage(), owner.storage());
            self.open = match own && self.bounds.admitted().is_ok() {
                true => Open::Viewing,
                false => Open::Stopped,
            };
            self.baseline = Some(self.lane.standing());
            self.open_from = Some(now);
        }
        if matches!(self.open, Open::Viewing | Open::Confirming | Open::Opening)
            && closed_to_writes(owner)
        {
            self.open = Open::Stopped;
        }
    }

    #[inline(never)]
    fn cover<'a, D: Disk, T: Datagrams<'a>>(
        &mut self,
        owner: &mut Owner<'_, 'a, '_, P, D, T>,
        now: u64,
        pages: &mut Vec<PageRequest>,
    ) -> Option<Exit> {
        if self.lane.outstanding() > 0 || now < self.page_at {
            return None;
        }
        let mut requests = std::mem::take(&mut self.page_next);
        requests.retain(|request| owner.cover_continues(request));
        self.page_retried
            .retain(|page| requests.iter().any(|request| request.page() == *page));
        let ended = self.page_until.first().is_some_and(|&until| until <= now);
        let held = Some(owner.held_invalidations());
        if !ended && requests.is_empty() && self.page_quiet == held {
            return None;
        }
        self.page_quiet = None;
        let lowest = self.page_after.is_none();
        let follows = !requests.is_empty();
        let most = if self.page_single { 1 } else { self.page_most };
        let stays = self.page_waiting.len() >= AT_ONCE;
        let ahead = match stays {
            true => most,
            false => requests.len() + most.saturating_sub(requests.len()) / 2,
        };
        if self.cover_due(owner, &mut requests, ahead, now).is_err() {
            return withdrawn(owner);
        }
        let (mut found, mut lapped) = (false, false);
        while !stays && requests.len() < most {
            match owner.cover_begin_past(self.page_after, &self.page_waiting, now) {
                Ok(Some(request)) => {
                    self.page_after = Some(request.page());
                    requests.push(request);
                    found = true;
                }
                Ok(None) if follows || found || lapped => break,
                Ok(None) => {
                    self.page_after = None;
                    lapped = true;
                    let due = self.page_until.first().is_some_and(|&until| until <= now);
                    if requests.is_empty() && !due {
                        break;
                    }
                }
                Err(_) => return withdrawn(owner),
            }
        }
        if self.cover_due(owner, &mut requests, most, now).is_err() {
            return withdrawn(owner);
        }
        if requests.is_empty() {
            if lowest && !self.page_waiting.is_empty() {
                self.page_quiet = Some(owner.held_invalidations());
            }
            return None;
        }
        if !owner.cover_open() {
            return None;
        }
        *pages = requests;
        None
    }

    fn page(&mut self, requests: Vec<PageRequest>) {
        match self.lane.submit(Job::Page { requests }) {
            Ok(()) => self.paging = true,
            Err(job) => {
                if let Job::Page { requests } = *job {
                    self.page_next = requests;
                }
            }
        }
    }

    fn cover_due<'a, D: Disk, T: Datagrams<'a>>(
        &mut self,
        owner: &mut Owner<'_, 'a, '_, P, D, T>,
        requests: &mut Vec<PageRequest>,
        most: usize,
        now: u64,
    ) -> Result<(), Withdraw> {
        let ended = self.page_until.partition_point(|&until| until <= now);
        let mut taken = 0;
        while taken < ended && requests.len() < most {
            let page = self.page_waiting[taken];
            taken += 1;
            let waiting = &self.page_waiting[taken..];
            let unsure = self.page_unsure.iter().position(|&held| held == page);
            let begun = match unsure {
                Some(at) => {
                    self.page_unsure.swap_remove(at);
                    owner.cover_reread(page, now)?
                }
                None => owner.cover_begin_past(page.checked_sub(1), waiting, now)?,
            };
            if let Some(request) = begun {
                if request.page() == page {
                    self.page_retried.push(page);
                }
                requests.push(request);
            }
        }
        self.page_until.drain(..taken);
        self.page_waiting.drain(..taken);
        Ok(())
    }

    #[inline(never)]
    fn view<'a, D: Disk, T: Datagrams<'a>>(
        &mut self,
        owner: &mut Owner<'_, 'a, '_, P, D, T>,
        now: u64,
        clock: &mut dyn FnMut() -> Option<u64>,
    ) {
        if self.viewing.is_some() || self.writing || self.paging || now < self.view_at {
            return;
        }
        // STEP-READING: the listing's age is judged here, at the view's submission. A clock that gives no
        // reading shows no listing inside its period, and the view goes out without one.
        let listed = (self.listed.as_ref())
            .filter(|(_, at, _)| {
                clock().is_some_and(|read| read.saturating_sub(*at) <= self.periods.listing_us)
            })
            .map(|(listed, _, stamp)| (listed.clone(), self.listed_sent_on_serving_clock, *stamp));
        let unlisted = listed.is_none() && self.listing_returned;
        let stamp = self.stamp + 1;
        // STEP-READING: the stored Report's age is judged, and the reads are stamped, at a deadline sample of the
        // serving clock taken here, at the view's submission, behind every hold of the thread that precedes it. A
        // turn whose poll ended behind a recovery of the owner's port took none, and the sample of the turn before
        // dates the send early by the recovery's hold.
        let sent_at = owner.serving_now(now);
        let snapshot = (owner.poll_report(), listed, stamp);
        let job = Job::View {
            volume: self.records.holder.volume,
            shard: owner.tenure().shard(),
            sent_at,
            paired: self.viewed_whole,
        };
        if self.lane.submit(job).is_ok() {
            self.stamp = stamp;
            (self.viewing, self.unlisted) = (Some(snapshot), unlisted);
            self.view_at = now.saturating_add(self.periods.view_us);
            self.views += 1;
        }
    }

    #[inline(never)]
    fn list<'a, D: Disk, T: Datagrams<'a>>(
        &mut self,
        owner: &mut Owner<'_, 'a, '_, P, D, T>,
        now: u64,
        clock: &mut dyn FnMut() -> Option<u64>,
    ) {
        if self.dropping || self.plane.is_none() {
            return;
        }
        // STEP-READING: the listing deadline counts from this reading of the turn clock, and the listing's hold
        // from this sample of the serving clock, each taken ahead of the submit and neither turned into the
        // other. A clock that gives none stamps no request, and the listing waits for a later turn.
        let Some(sent_at) = clock() else {
            return;
        };
        let Some(sent_on_serving_clock) = owner.serving_sampled(now) else {
            return;
        };
        let Some(plane) = self.plane.take() else {
            return;
        };
        let listing = Listing {
            plane,
            volume: self.records.holder.volume,
            sent_at,
        };
        match self.lane.list(listing) {
            Ok(()) => {
                self.listing_at = now.saturating_add(self.periods.listing_us);
                self.listing_sent_on_serving_clock = sent_on_serving_clock;
            }
            Err(unsent) => self.plane = Some(unsent.plane),
        }
    }

    #[inline(never)]
    fn adopt<'a, D: Disk, T: Datagrams<'a>>(
        &mut self,
        owner: &mut Owner<'_, 'a, '_, P, D, T>,
        done: Done,
        now: u64,
        clock: &mut dyn FnMut() -> Option<u64>,
    ) -> Option<Exit> {
        match done {
            Done::View {
                sent_at,
                volume,
                shard,
            } => {
                let exit = self.viewed(owner, (sent_at, volume, shard), now);
                self.release_halted(owner);
                return exit;
            }
            Done::Confirm {
                possible,
                confirmed,
            } => {
                let ended = write_withdrew(owner, &confirmed, now);
                let adopted = confirmed.as_ref().ok().map(|read| *read.value());
                if self.open == Open::Opened {
                    if self.resettled(possible, confirmed) {
                        owner.replaced();
                    }
                    lends(owner, adopted);
                } else {
                    let settles = matches!(self.open, Open::Confirming | Open::Opening);
                    self.returned(possible);
                    let confirmed = confirmed.map(|read| (read, false));
                    if self.settle((confirmed, false), Open::Opening, now) {
                        owner.replaced();
                    }
                    lends(owner, adopted.filter(|_| settles));
                }
                if ended {
                    return Some(Exit::Rerun(Rerun::Withdrawn));
                }
            }
            Done::Open {
                possible,
                opened,
                spent,
                lost,
            } => {
                owner.lane_lost(lost);
                self.returned(possible);
                let ended = write_withdrew(owner, &opened, now);
                let settles = matches!(self.open, Open::Confirming | Open::Opening);
                let adopted = opened.as_ref().ok().map(|(read, _)| *read.value());
                let hold = match lost.placement > 0 || lost.open > 0 {
                    true => 1,
                    false => self.periods.view_us,
                };
                self.settle((opened, spent), Open::Opened, now.saturating_add(hold));
                lends(owner, adopted.filter(|_| settles));
                if ended {
                    return Some(Exit::Rerun(Rerun::Withdrawn));
                }
            }
            Done::Step {
                possible,
                stepped,
                due,
                lost,
            } => {
                if self.step_done(owner, (possible, stepped, due, lost), now) {
                    return Some(Exit::Rerun(Rerun::Withdrawn));
                }
            }
            Done::PageStep {
                replies,
                possible,
                stepped,
                due,
                lost,
            } => {
                let ended = self.step_done(owner, (possible, stepped, due, lost), now);
                let exit = self.page_done(owner, replies, now);
                if ended {
                    return Some(Exit::Rerun(Rerun::Withdrawn));
                }
                return exit;
            }
            Done::Publish {
                possible,
                staged,
                published,
            } => {
                let ended = matches!(&published, Err(WriteRefused::Store(error))
                    if client_withdrawn(owner, [error], now));
                let committed = published.is_ok();
                let adopted = published.as_ref().ok().map(|read| *read.value());
                self.published(possible, staged, published);
                if committed {
                    owner.replaced();
                }
                lends(owner, adopted);
                if ended {
                    self.open = Open::Stopped;
                    return Some(Exit::Rerun(Rerun::Withdrawn));
                }
            }
            Done::Certify {
                possible,
                certified,
            } => {
                let ended = write_withdrew(owner, &certified, now);
                let adopted = certified.as_ref().ok().map(|read| *read.value());
                if let Ok(read) = &certified {
                    self.owe(owner, read.value());
                }
                self.roll_certified(possible, certified);
                lends(owner, adopted);
                if ended {
                    return Some(Exit::Rerun(Rerun::Withdrawn));
                }
            }
            Done::Listing {
                plane,
                listed,
                sent_at,
            } => {
                self.plane = Some(plane);
                self.listing_returned = true;
                self.listed_sent_on_serving_clock = self.listing_sent_on_serving_clock;
                self.stamp += 1;
                // STEP-READING: the listing's age is judged here, at its adoption, and its age at a later view's
                // submission counts from this reading. A clock that gives none dates no adoption, and the listing
                // is not adopted.
                let at = clock();
                self.listed = listed
                    .ok()
                    .zip(at)
                    .filter(|(_, at)| {
                        at.saturating_sub(sent_at) <= self.periods.listing_deadline_us
                    })
                    .map(|(listed, at)| (listed, at, self.stamp));
            }
            Done::Transfer { gate, transferred } => {
                self.standby = Some(gate);
                return self.transfer_done(owner, transferred, now);
            }
            Done::Drop { dropped } => {
                self.dropping = false;
                let error = dropped.as_ref().and_then(|dropped| dropped.as_ref().err());
                if client_withdrawn(owner, error, now) {
                    self.open = Open::Stopped;
                    return Some(Exit::Rerun(Rerun::Withdrawn));
                }
            }
            Done::Page { replies } => return self.page_done(owner, replies, now),
            #[cfg(test)]
            Done::Held => {}
            #[cfg(test)]
            Done::Marked => {}
            Done::Panicked => {
                self.open = Open::Stopped;
                return Some(Exit::Rerun(Rerun::Unwound));
            }
        }
        None
    }

    /// `step_done` returns whether the step's store error withdrew the store client.
    fn step_done<'a, D: Disk, T: Datagrams<'a>>(
        &mut self,
        owner: &mut Owner<'_, 'a, '_, P, D, T>,
        (possible, stepped, due, lost): (
            PossiblyNamed,
            Result<Read<ShardRecord>, WriteRefused>,
            Option<SuffixDue>,
            LostTries,
        ),
        now: u64,
    ) -> bool {
        owner.lane_lost(lost);
        let ended = write_withdrew(owner, &stepped, now);
        let adopted = stepped.as_ref().ok().map(|read| *read.value());
        // An apply that lost its try behind the commit left the log below the store: the committed read
        // holds the ends, and a step that returned a refusal leaves them to the next view's read.
        if lost.continuation > 0 || lost.certification > 0 || lost.extension > 0 {
            match &stepped {
                Ok(read) => self.owe(owner, read.value()),
                Err(_) => self.owed_from_view = true,
            }
        }
        self.stepped(possible, stepped, due);
        lends(owner, adopted);
        self.sample_lost = lost.sample > 0;
        if self.sample_lost {
            // A missed sample invalidates `suffix_seen`.
            self.need_at = 0;
            self.suffix_seen = !self.lane.storage().suffix_stamp();
        }
        ended
    }

    fn page_done<'a, D: Disk, T: Datagrams<'a>>(
        &mut self,
        owner: &mut Owner<'_, 'a, '_, P, D, T>,
        replies: Vec<PageReply>,
        now: u64,
    ) -> Option<Exit> {
        self.paging = false;
        self.page_single = false;
        let view_us = self.periods.view_us;
        let retried = std::mem::take(&mut self.page_retried);
        // A request that waits in `page_next` keeps its retry mark.
        let waits = |page: &u16| (self.page_next.iter()).any(|request| request.page() == *page);
        self.page_retried = retried.iter().copied().filter(waits).collect();
        let (mut throttled, mut answered) = (0_usize, 0_usize);
        let (mut scanned, mut missed) = (0_usize, 0_usize);
        let unsure = self.page_unsure.len();
        let mut replies = replies.into_iter();
        while let Some(reply) = replies.next() {
            let page = reply.page();
            let fresh = usize::from(!retried.contains(&page));
            scanned += fresh;
            match owner.cover_commit(reply, now) {
                Ok(Cover::Next(request)) => {
                    answered += 1;
                    self.page_next.push(request);
                }
                Ok(Cover::Unresolved) => self.page_unsure.push(page),
                Ok(Cover::Throttled) => {
                    throttled += 1;
                    missed += fresh;
                    self.page_waiting.push(page);
                    self.page_until
                        .push(now.saturating_add(throttle_hold(view_us, 1)));
                }
                Ok(Cover::Rebased | Cover::Done) => answered += 1,
                Err(_) => {
                    // The job ends at this reply. Where an unresolved reply and no answered one stand ahead of
                    // it, the job counts as one in which no reply answered.
                    self.page_single |= answered == 0 && self.page_unsure.len() > unsure;
                    self.page_unsure.truncate(unsure);
                    for left in replies.as_slice() {
                        owner.cover_evidence(left, now);
                    }
                    return withdrawn(owner);
                }
            }
        }
        if throttled == 0 || (scanned > 0 && missed == 0) {
            self.page_most = (self.page_most * 2).min(AT_ONCE);
        } else if scanned > 0 && missed * 2 >= scanned {
            self.page_most = answered.max(1);
        }
        if answered > 0 {
            self.page_misses = 0;
            // An answered reply shows that the store answers: each unresolved page of the job waits alone.
            for at in unsure..self.page_unsure.len() {
                self.page_waiting.push(self.page_unsure[at]);
                self.page_until
                    .push(now.saturating_add(throttle_hold(view_us, 1)));
            }
            return None;
        }
        if throttled > 0 {
            self.page_misses = self.page_misses.saturating_add(1);
            let hold = throttle_hold(view_us, self.page_misses);
            self.page_at = self.page_at.max(now.saturating_add(hold));
            self.page_single = true;
        }
        if self.page_unsure.len() > unsure {
            // No reply of the job answered: the next write of each unresolved page keeps its basis.
            self.page_unsure.truncate(unsure);
            self.page_at = now.saturating_add(view_us);
            self.page_single = true;
        }
        None
    }

    fn viewed<'a, D: Disk, T: Datagrams<'a>>(
        &mut self,
        owner: &mut Owner<'_, 'a, '_, P, D, T>,
        (sent_at, volume, shard): (u64, Viewed<VolumeRecord>, Viewed<ShardRecord>),
        now: u64,
    ) -> Option<Exit> {
        let snapshot = self.viewing.take();
        #[cfg(test)]
        let snapshot = snapshot.map(|(polled, listed, stamp)| match tests::planted() {
            true => (owner.poll_report(), listed, stamp),
            false => (polled, listed, stamp),
        });
        let errors = [volume.as_ref().err(), shard.as_ref().err()];
        self.viewed_whole = errors == [None, None];
        let refused = (errors.into_iter().flatten())
            .any(|e| matches!(e, StoreError::Codec(_) | StoreError::Absent));
        let ended = client_withdrawn(owner, errors.into_iter().flatten(), now) || refused;
        self.view_at = self.view_at.max(now.saturating_add(1));
        let failed =
            shard.is_err() && !ended && owner.window_basis() == Some(crate::storage::Basis::Record);
        if failed && !self.view_retried {
            self.view_at = self.view_at.min(now.saturating_add(VIEW_RETRY_US));
        }
        self.view_retried = failed;
        let (volume, shard) = (volume.ok(), shard.ok());
        if let Some(read) = &shard {
            self.target = Some(Target::of(read.value()));
        }
        let target = owner.tenure().target();
        let holder = Holder {
            host: target.owner,
            ..self.records.holder
        };
        owner.observe_shard_view(holder.volume, shard.as_ref(), volume.as_ref(), None, now);
        let names = shard
            .as_ref()
            .is_some_and(|read| Target::of(read.value()) == target);
        self.viewed_tenure = names;
        // The enrollment and the stated limits of the standby a complete view names; `None` for an incomplete view.
        let standby = volume.as_ref().zip(shard.as_ref()).map(|(volume, shard)| {
            let (volume, shard) = (volume.value(), shard.value());
            let named = shard.standby.filter(|_| volume.volume == shard.active);
            let enrolled = named.is_some_and(|standby| volume.enrolled(standby).is_some());
            let stated = named.and_then(|standby| Some((standby, volume.stated(standby)?)));
            (enrolled, stated)
        });
        if let Some(roll) = self.rolling.as_mut() {
            roll.viewed = shard.as_ref().filter(|_| names).map(|read| *read.value());
            roll.volume_read = volume.is_some();
            // An incomplete view preserves the previous value of `roll.standby_enrolled`.
            if let Some(standby) = standby {
                (roll.standby_enrolled, roll.stated) = standby;
            }
            roll.seen = shard.as_ref().map(|read| (*read.value(), self.views));
        }
        // A record of another tenure names that tenure's standby, and a volume record stamped for another shard states
        // that shard's limits.
        let own =
            (volume.as_ref()).is_some_and(|read| !foreign(read.value(), owner.tenure().shard()));
        let stated = standby.and_then(|(_, stated)| stated);
        if let Some(stated) = stated.filter(|_| names && own) {
            self.judge_standby(owner, stated);
        }
        match &shard {
            // A view that ends the turn preserves the record window even when its shard leg names the tenure.
            Some(read) if names => match read.naming(owner.tenure()).filter(|_| !ended) {
                Some(naming) => {
                    owner.authority_renewal(naming, now);
                }
                None => {
                    owner.authority_event(Event::Refresh { at: sent_at }, now);
                }
            },
            Some(_) => {}
            None if !ended => {
                owner.authority_event(Event::ReadFailed { sent_at }, now);
            }
            None => {}
        }
        let mut pairs = Vec::new();
        if let Some((polled, listed, stamp)) = snapshot {
            // A deadline sample records a clock fault. The snapshot's Report is evidence for the poll, the reclaim
            // step and the withdrawal cause when it was submitted after the last fault recorded before this filter;
            // `act` applies the verdict and the cause judged here, also through an event whose own sample records a
            // later fault.
            let polled = owner.polled_since_fault(polled);
            let behind_the_volume_read = owner.serving_now(now);
            let within_hold = |sent: u64| {
                let age = behind_the_volume_read.checked_sub(sent);
                age.is_some_and(|age| age < LISTING_HOLD_US)
            };
            let carried = listed.is_some();
            let listed = listed
                .filter(|(_, sent, _)| within_hold(*sent))
                .map(|(listed, _, stamp)| (listed, stamp));
            let aged = carried && listed.is_none();
            // A view that read its volume record judges with the peers its lookup binds, since the record's entries
            // admit the instances they bind. The binding it leaves for a view without the record holds both.
            let lookup = volume.as_ref().and_then(|read| {
                let record = read.value();
                let peers = inputs::peers(&holder, record, self.records.instance)?;
                let entries = (record.bound_beside(holder.host))
                    .map(|(host, &instance)| Peer { host, instance });
                self.peers = Some((peers.iter().copied().chain(entries).collect(), stamp));
                Some(peers)
            });
            // READ-ORDER: the binding admits a listing the duties adopted before they submitted the view that
            // produced the binding. A view that read its volume record produced its binding itself, and its
            // snapshot's listing is older than its submission.
            let bound = (self.peers.as_ref()).filter(|(_, bound)| {
                listed.as_ref().is_none_or(|(_, adopted)| adopted < bound) || unbounded()
            });
            let total = listed.as_ref().map_or(0, |(listed, _)| listed.len());
            let listed = listed.map(|(listed, _)| match bound {
                Some(_) => listed,
                None => unbindable(&holder, listed),
            });
            // Without a binding READ-ORDER admits, the check runs without the records a binding could admit.
            let unjudged = listed.as_ref().is_some_and(|kept| kept.len() < total);
            let peers = match (&lookup, bound) {
                (_, None) => &[][..],
                (Some(lookup), Some(_)) => lookup,
                (None, Some((binding, _))) => binding,
            };
            let reads = inputs::reads(
                shard.as_ref().map(Read::value),
                volume.as_ref().map(Read::value),
                listed.as_deref(),
                peers,
            );
            let report = polled.as_ref().map(PolledReport::report);
            let report = report.as_ref().map_err(|refusal| **refusal);
            let verdict = owner.owner_poll(&holder, report, &reads, sent_at, now);
            if let (Some(read), Some(gate)) = (&volume, &self.standby) {
                let reclaimed = owner.owner_reclaim(gate, &holder, &verdict, report, read.value());
                pairs = droppable(shard.as_ref().map(Read::value), read.value(), reclaimed);
            }
            self.enumeration = match poll::owner_listing(&holder, &reads) {
                // A foreign or duplicate record retires whatever the unjudged records hold; a clean result and a
                // missing own record each also claim that no record lies outside the admitted set.
                Some(checked) if unjudged && !checked.as_ref().is_err_and(Mismatch::retires) => {
                    Enumeration::Unavailable
                }
                Some(checked) => Enumeration::from(&checked),
                None if self.unlisted || aged => Enumeration::Unlisted,
                None => Enumeration::Unavailable,
            };
            if let Some(exit) = self.act(owner, verdict, (names, &polled), now) {
                self.open = Open::Stopped;
                return Some(exit);
            }
        }
        if ended {
            self.open = Open::Stopped;
            return Some(Exit::Rerun(Rerun::Withdrawn));
        }
        let relaid = (volume.as_ref())
            .zip(self.layout)
            .is_some_and(|(volume, layout)| volume.value().layout != layout);
        // A relaid volume stops the open; its arms below then skip, and the reclaim step's drop still goes out.
        if relaid {
            self.open = Open::Stopped;
        }
        match (&volume, shard) {
            (Some(volume), Some(shard)) if self.open == Open::Viewing => {
                self.begin(owner, (volume.value(), shard));
            }
            // After a store error the next view of the tenure that reconciles becomes the base. A newer read naming
            // the base's checkpoint, such as one after a spare designation, or the checkpoint of an unsettled
            // Publish, becomes the base of the next Publish. Neither settles anything in the set.
            (_, Some(shard)) if self.open == Open::Opened && names => {
                let judged = (self.read.as_ref()).map(|held| self.judge(held, &shard));
                match judged {
                    Some(Judged::Stale) => {}
                    None if !self.reconciles(&shard) => self.open = Open::Stopped,
                    Some(Judged::Foreign) => self.open = Open::Stopped,
                    // LOAD-BEFORE-CHAIN: the record becomes the duties' read, the base of their next shard-record
                    // write, only where it names a checkpoint the tenure may run over.
                    None | Some(Judged::Base) => match self.names_own(owner, shard.value()) {
                        true => {
                            if std::mem::take(&mut self.owed_from_view) {
                                self.owe(owner, shard.value());
                            }
                            self.read = Some(shard);
                        }
                        false => self.open = Open::Stopped,
                    },
                }
            }
            _ => {}
        }
        if let Some(read) = volume.filter(|_| !pairs.is_empty()) {
            self.reclaimed = Some((read, pairs));
        }
        None
    }

    /// Any read reconciles when all Publishes are settled. Otherwise, `shard` must name the first unsettled
    /// Publish's base checkpoint or a checkpoint submitted by an unsettled Publish.
    fn reconciles(&self, shard: &Read<ShardRecord>) -> bool {
        let named = shard.value().checkpoint;
        (self.unsettled.as_ref())
            .is_none_or(|unsettled| named == unsettled.prior || unsettled.submitted(named))
    }

    fn judge(&self, held: &Read<ShardRecord>, shard: &Read<ShardRecord>) -> Judged {
        let publishing = (self.capture.as_ref())
            .is_some_and(|capture| matches!(capture.pass, capture::Pass::Publishing { .. }));
        if publishing || shard.version() <= held.version() {
            return Judged::Stale;
        }
        let named = shard.value().checkpoint;
        let submitted =
            (self.unsettled.as_ref()).is_some_and(|unsettled| unsettled.submitted(named));
        match named == held.value().checkpoint || submitted {
            true => Judged::Base,
            false => Judged::Foreign,
        }
    }

    /// Moves the open to `next` unless it stopped.
    fn reopen(&mut self, next: Open) {
        if self.open != Open::Stopped {
            self.open = next;
        }
    }

    /// LOAD-BEFORE-CHAIN for a View behind the set's build: whether `record` names a checkpoint the tenure may run
    /// over. A tenure with a warm layout passes every record here. A tenure whose attach loaded no checkpoint passes
    /// a record that names none, or one a Publish of the tenure wrote, by the whole name the duties kept in `wrote`,
    /// whose slot the set the duties hold still holds, as its named slot or as the slot of an own write no success
    /// settled; the session and the capture the record states decide nothing. A name kept at a Publish of unknown
    /// outcome passes no longer once an own success settled the set to another checkpoint: that success took the
    /// version the Publish needed, and the set quarantines its slot.
    fn names_own<'a, D: Disk, T: Datagrams<'a>>(
        &self,
        owner: &Owner<'_, 'a, '_, P, D, T>,
        record: &ShardRecord,
    ) -> bool {
        owner.warm_layout().is_some()
            || (record.checkpoint).is_none_or(|named| {
                self.wrote.iter().any(|(own, _)| *own == named)
                    && matches!(&self.possible, Set::Here(set) if set.contains(named.slot))
            })
    }

    /// The duties build the set once, from the first View that returns both reads. The Confirm writes back the
    /// viewed value, so the committed record names the slot the set holds, as [`PossiblyNamed::new`] requires, and
    /// the first reservation follows that Confirm. A View after a failed write keeps the set, so an own write of
    /// unknown outcome stays possibly named until an own success settles it.
    ///
    /// The suffix log maps each LSN to a prefix unit by the set's layout. The first View must show the layout the
    /// owner's attach bound (`Owner::admits_layout`): the warm read's layout after a warm attach, and the layout of
    /// the volume record the authority carried after a cold attach. An owner whose attach bound no layout over the
    /// storage's metadata units admits none, so its first View ends the open. Each later View must show the set's
    /// layout. A layout mismatch can direct a suffix write to a unit holding the loaded checkpoint, a checkpoint the
    /// cold tenure wrote or a predecessor suffix block.
    ///
    /// LOAD-BEFORE-CHAIN: the first View of a tenure with no warm layout must show a record that names no
    /// checkpoint. That tenure's attach loaded none and offers no certified end, so an Open over a record that names
    /// one could reserve the tenure's suffix behind another tenure's suffix whose certified end no load of this
    /// tenure wrote. A later View of that tenure, after a failed write returned the open to its View, must show a
    /// record that names no checkpoint or one a Publish of the tenure wrote, which the duties keep in `wrote`, and
    /// that holds no suffix of another session: the set is built by then, and the ends its build took are empty.
    fn begin<'a, D: Disk, T: Datagrams<'a>>(
        &mut self,
        owner: &mut Owner<'_, 'a, '_, P, D, T>,
        (volume, shard): (&VolumeRecord, Read<ShardRecord>),
    ) {
        let record = shard.value();
        let layout = volume.layout;
        let own = self.records.holder.volume;
        let names = volume.volume == own
            && record.shard == owner.tenure().shard()
            && record.active == own
            && volume_state(record, volume) == Ok(VolumeState::Active);
        let (_, region) = required_history(record, &layout);
        let admits = layout.check_floor().is_ok() && self.bounds.admitted_over(region).is_ok();
        let manifest = record.checkpoint.is_some() || record.ancestry.as_slice().is_empty();
        let bound = match &self.possible {
            Set::Here(possible) => {
                // LOAD-BEFORE-CHAIN: the set of a tenure whose attach loaded no checkpoint took no certified end, so
                // its open returns to its Confirm only over a record whose suffixes are all of its own session.
                let session = owner.tenure().get();
                let chain = record.ancestry.as_slice();
                let reserved = owner.warm_layout().is_some()
                    || chain.iter().all(|suffix| suffix.session == session);
                *possible.layout() == layout && self.names_own(owner, record) && reserved
            }
            Set::Unbuilt => match owner.warm_layout() {
                Some(loaded) => loaded == layout,
                // LOAD-BEFORE-CHAIN: an attach that loaded no checkpoint certified no predecessor end.
                None => record.checkpoint.is_none(),
            },
            Set::Away(_) => true,
        };
        let unbuilt = matches!(self.possible, Set::Unbuilt);
        let attached = !unbuilt || owner.admits_layout(&layout);
        let reconciled = unbuilt || self.reconciles(&shard);
        if !(names && admits && manifest && bound && attached && reconciled) {
            self.open = Open::Stopped;
            return;
        }
        if unbuilt {
            self.layout = Some(layout);
            let session = owner.tenure().get();
            let named = record.checkpoint;
            let tenure = (owner.tenure().shard(), session);
            let set = PossiblyNamed::new(tenure, layout, named).drained(true);
            self.possible = Set::Here(set);
        }
        self.read = Some(shard);
        self.open = Open::Confirming;
    }

    /// EndOrder, STORE-OFF-POLL: submits the drop of `pairs` from `read`, the volume record the poll judged, as one
    /// [`Job::Drop`] that carries the tenure's session, while no drop job is outstanding. The turn calls it after the open's
    /// next job and the listing, so the lane runs a Confirm or Open submitted in the same turn ahead of the drop. A
    /// later poll uses a fresh read to determine which pairs still qualify for a drop.
    fn drop_pairs<'a, D: Disk, T: Datagrams<'a>>(
        &mut self,
        owner: &Owner<'_, 'a, '_, P, D, T>,
        read: Read<VolumeRecord>,
        pairs: Vec<Pair>,
    ) {
        if pairs.is_empty() || self.dropping {
            return;
        }
        let job = Job::Drop {
            read,
            pairs,
            session: owner.tenure().get(),
        };
        self.dropping = self.lane.submit(job).is_ok();
    }

    fn act<'a, D: Disk, T: Datagrams<'a>>(
        &mut self,
        owner: &mut Owner<'_, 'a, '_, P, D, T>,
        verdict: Verdict,
        (names, polled): (bool, &Result<PolledReport, PolledRefusal>),
        now: u64,
    ) -> Option<Exit> {
        match verdict {
            Verdict::Continue => {}
            Verdict::Unobserved => self.unobserved += 1,
            Verdict::Deposed => {
                if !matches!(owner.authority_state(), State::Withdrawn | State::Closed) {
                    owner.authority_event(Event::Withdraw(Cause::Flipped), now);
                }
                if owner.has_successor() {
                    return Some(Exit::Deposed);
                }
                return Some(super::serve::ended(owner).unwrap_or(Exit::Rerun(Rerun::Withdrawn)));
            }
            Verdict::Retire(retirement) => {
                owner.authority_event(Event::Withdraw(cause(retirement.trigger())), now);
                return Some(Exit::Retire(retirement.target));
            }
            Verdict::Withdraw => {
                if owner.authority_state() != State::Withdrawn {
                    let held = (polled.as_ref()).is_ok_and(|polled| {
                        let report = polled.report();
                        report.rtype != ReservationType::None
                            && report.entries.iter().any(|entry| entry.holder)
                    });
                    let cause = if held {
                        Cause::RecordedHolder
                    } else {
                        Cause::Unheld
                    };
                    owner.authority_event(Event::Withdraw(cause), now);
                }
                // `Verdict::Withdraw` ends a record-basis incarnation on the turn that produces the verdict.
                if owner.window_basis() == Some(crate::storage::Basis::Record) {
                    let exit = super::serve::ended(owner);
                    return Some(exit.unwrap_or(Exit::Rerun(Rerun::Withdrawn)));
                }
            }
        }
        let holder = matches!(owner.authority_state(), State::Withdrawn | State::Closed)
            && owner.authority_report().withdrawal == Some(Cause::RecordedHolder);
        (holder && names).then_some(Exit::Rerun(Rerun::RecordedHolder))
    }

    /// In `Open::Confirming` or `Open::Opening`, an acknowledged write replaces `self.read` and clears `self.unsettled`.
    /// An open that settles to `Open::Opened` over a record that names no checkpoint sets the capture's first
    /// publication due.
    ///
    /// `spent` is the decision of the job's opening that the record leaves no LSN for a suffix of the tenure
    /// ([`Done::Open`]), and `false` for a Confirm. It sets `self.spent` in every state of the open and whatever
    /// `written` holds, so the turn that adopts the completion sets the owner's mutation latch. `WriteRefused::Spent`
    /// then stops the open. A store error beside the decision is a certification the store refused or left
    /// unanswered: the open runs again from the next view as after every such error, and its next Open sends the
    /// certification writes the record still lacks and nothing else, since an opening under the decision places no
    /// log and requests no reservation.
    ///
    /// `settle` returns whether `written` names the checkpoint of a Publish whose reply was lost.
    fn settle(
        &mut self,
        (written, spent): (Result<(Read<ShardRecord>, bool), WriteRefused>, bool),
        next: Open,
        again_at: u64,
    ) -> bool {
        self.writing = false;
        self.spent |= spent;
        if !matches!(self.open, Open::Confirming | Open::Opening) {
            return false;
        }
        let submitted = match (&written, &self.unsettled) {
            (Ok((read, _)), Some(unsettled)) => unsettled.submitted(read.value().checkpoint),
            _ => false,
        };
        match written {
            Ok((read, opened)) => {
                self.target = Some(Target::of(read.value()));
                let named = read.value().checkpoint.is_some();
                if submitted {
                    self.fulfilled();
                }
                self.read = Some(read);
                self.unsettled = None;
                if next == Open::Opened && !opened && named {
                    self.open_at = again_at;
                } else {
                    self.reopen(next);
                }
                // A cold tenure owes its first publication from its open: its record names no checkpoint, so its log
                // stays closed until a Publish commits, and a pass that starts now captures what little the tenure
                // stored. Where a FILL releases that pass, `Duties::finish` places its retry. A record that names
                // one, a warm tenure's or one behind a committed Publish, owes nothing.
                if next == Open::Opened
                    && !named
                    && let Some(capture) = self.capture.as_mut()
                {
                    capture.publish_due = true;
                }
            }
            Err(WriteRefused::Chain) if next == Open::Opened && self.reopens() => {
                // The reservation refused `Chain`: the record's required history fills the delta region, or its chain
                // is at its cap. The open settles with the log closed, a due Publish raises the floor, and the open
                // runs again after that Publish.
                (self.open, self.read, self.open_again) = (Open::Opened, None, true);
                if let Some(capture) = self.capture.as_mut() {
                    capture.publish_due = true;
                }
            }
            // A stopped open halts capture under every capture policy.
            Err(WriteRefused::Spent) => (self.open, self.spent) = (Open::Stopped, true),
            Err(
                WriteRefused::Tenure
                | WriteRefused::Chain
                | WriteRefused::Layout
                | WriteRefused::Bounds(_)
                | WriteRefused::Manifest
                | WriteRefused::Store(
                    StoreError::Successor(_)
                    | StoreError::Codec(_)
                    | StoreError::Regression(_)
                    | StoreError::Namespace
                    | StoreError::Log
                    | StoreError::Withdrawn,
                ),
            ) => self.open = Open::Stopped,
            Err(_) => self.reopen(Open::Viewing),
        }
        submitted
    }

    /// Whether a refused suffix reservation settles the open with the log closed: duties with a capture policy, whose
    /// Publish can raise the floor.
    fn reopens(&self) -> bool {
        #[cfg(test)]
        if roll_tests::stopped_open() {
            return false;
        }
        self.capture.is_some()
    }

    /// Owes the log the ends that `record`, a committed read of the shard record, holds for the tenure's suffix:
    /// each replaces a lower owed end, so a higher end supersedes the one owed before it. A record whose last
    /// suffix is of another session owes nothing.
    fn owe<'a, D: Disk, T: Datagrams<'a>>(
        &mut self,
        owner: &Owner<'_, 'a, '_, P, D, T>,
        record: &ShardRecord,
    ) {
        let session = owner.tenure().get();
        let last = record.ancestry.as_slice().last();
        if let Some(own) = last.filter(|last| last.session == session) {
            let (certified, reserved) = self.owed_ends.unwrap_or_default();
            self.owed_ends = Some((certified.max(own.certified), reserved.max(own.end)));
        }
    }

    /// Raises the log's certified and reserved ends to the owed ones, `certified` and `reserved`, under one try of
    /// the capture mutex on the owner thread, each only where the log's end lies below the owed one, and ends the
    /// debt once both stand in the log. The ends are of the owner's tenure, which these duties serve from their
    /// making to their drop, and only that tenure's opened log on the storage attached under it takes them. A log
    /// that opened and is not of that pair ends the debt with nothing raised. A log that never opened, and a
    /// storage attached under another pair, raise nothing and keep it. The closure reads the storage's attached pair
    /// only for a log that opened under the tenure's pair, which keeps its packer, so it runs under the counted
    /// entry (`Storage::with_suffix_counted`), whose packing of an unused log changes none that this test refuses.
    /// The log raises its certified end no further than its durable prefix (`SuffixLog::certified`), so a
    /// continuation's cut stays owed until its blocks are written. It raises its reserved end no further than its
    /// capacity (`SuffixLog::extend`), so a reserved end above the capacity stays owed until a step's sample raises
    /// the capacity to it. A try that finds the mutex held leaves the debt for the next turn and counts in the
    /// pool's count of lost tries; a storage in finalization is not tried and keeps it; a poisoned mutex, which
    /// stays poisoned, ends it.
    #[inline(never)]
    fn land<'a, D: Disk, T: Datagrams<'a>>(
        &mut self,
        owner: &Owner<'_, 'a, '_, P, D, T>,
        (certified, reserved): (u64, u64),
    ) {
        let tenure = (owner.tenure().shard(), owner.tenure().get());
        let storage = owner.storage();
        let stands = storage.with_suffix_counted(|log| {
            if log.of_another(tenure) {
                return true;
            }
            if log.tenure() != Some(tenure) || storage.attached_pair() != Some(tenure) {
                return false;
            }
            let held = log.recorded();
            // `extend` clears the log's `asked`, so an end that stands is not extended again.
            if held.end < reserved {
                log.extend(reserved);
            }
            log.certified(certified);
            let held = log.recorded();
            held.certified >= certified && held.end >= reserved
        });
        if matches!(stands, Ok(true) | Err(CaptureError::Poisoned)) {
            self.owed_ends = None;
        }
    }

    #[inline(never)]
    fn write<'a, D: Disk, T: Datagrams<'a>>(
        &mut self,
        owner: &Owner<'_, 'a, '_, P, D, T>,
        now: u64,
    ) {
        let settling = self.open == Open::Opened && self.settling.is_some() && self.read.is_some();
        if !(matches!(self.open, Open::Confirming | Open::Opening) || settling)
            || !matches!(self.possible, Set::Here(_))
            || self.lane.outstanding() > 0
            || now < self.open_at
            || owner.lost()
            || owner.poisoned()
            || owner.authority_report().state == State::Withdrawn
        {
            return;
        }
        let own = owner.tenure().target();
        let job = match self.open {
            Open::Confirming => {
                let read = self
                    .read
                    .take()
                    .expect("a confirm follows the view it read");
                Job::Confirm {
                    possible: self.take_set(),
                    read,
                    own,
                    holds: again_holds(self.periods.view_us),
                }
            }
            Open::Opening => {
                let read = self
                    .read
                    .take()
                    .expect("an open follows its confirmed read");
                let ends = (owner.certified())
                    .expect("an open starts on a Live owner, whose volume stays open");
                Job::Open {
                    possible: self.take_set(),
                    read,
                    own,
                    ends,
                    bounds: self.bounds,
                    holds: again_holds(self.periods.view_us),
                }
            }
            Open::Opened if settling => Job::Confirm {
                possible: self.take_set(),
                read: self
                    .read
                    .take()
                    .expect("the settling Confirm follows the view it read"),
                own,
                holds: again_holds(self.periods.view_us),
            },
            Open::Due | Open::Viewing | Open::Opened | Open::Stopped => return,
        };
        self.writing = true;
        self.lane
            .submit(job)
            .expect("the duties hold one shard-record job outstanding");
    }

    /// Submits the step period's suffix step once the open finished, when the duties' read names a checkpoint and the
    /// lane is idle, so the step is the lane's one outstanding job and the set is on the owner thread. A capture
    /// pass's encode leaves the set here, so a step goes out while the helpers encode.
    /// A step is due at `step_at`, or earlier when both [`Duties::suffix_moved`] and [`Duties::needed`] return `true`,
    /// or when [`Duties::suffix_moved`] does and the last step adopted lost its sample.
    /// Steps end once the owner is closed to writes ([`closed_to_writes`]); a withdrawn owner keeps polling its views.
    #[inline(never)]
    fn step<'a, D: Disk, T: Datagrams<'a>>(
        &mut self,
        owner: &Owner<'_, 'a, '_, P, D, T>,
        now: u64,
        pages: &mut Vec<PageRequest>,
    ) {
        if self.open != Open::Opened || self.lane.outstanding() > 0 {
            return;
        }
        let named = self
            .read
            .as_ref()
            .filter(|read| read.value().checkpoint.is_some());
        let Some(read) = named.filter(|_| !closed_to_writes(owner)).cloned() else {
            return;
        };
        let early = now < self.step_at;
        if early && !self.sample_lost && !self.needed() {
            return;
        }
        // A step sent for a lost sample went out for no need of the log, so one that finds no work is no idle early
        // step: `stepped` then leaves the steps by need standing.
        self.step_from = Some((read.version(), early && !self.sample_lost));
        let mut requests = std::mem::take(pages);
        // The step write occupies one of the store call's `AT_ONCE` slots.
        if requests.len() >= AT_ONCE {
            self.page_next = requests.split_off(AT_ONCE - 1);
        }
        let (possible, own, bounds) = (self.lend_set(), owner.tenure().target(), self.bounds);
        let holds = again_holds(self.periods.view_us);
        self.paging = !requests.is_empty();
        let job = match self.paging {
            true => Job::PageStep {
                requests,
                possible,
                read,
                own,
                bounds,
                holds,
            },
            false => Job::Step {
                possible,
                read,
                own,
                bounds,
                holds,
            },
        };
        (self.writing, self.stepping) = (true, true);
        self.step_at = now.saturating_add(self.periods.step_us);
        self.lane
            .submit(job)
            .expect("the duties hold one shard-record job outstanding");
    }

    /// Whether the storage asks for a certified end at a time a step by need may go.
    fn asked(&self, now: u64) -> bool {
        #[cfg(test)]
        if self.period_only {
            return false;
        }
        now >= self.need_at && self.ask_counts()
    }

    /// While `page_due` is set, only an ask with `presses_certified()` counts. Deferring other asks lets their step
    /// share a lane job with page requests.
    fn ask_counts(&self) -> bool {
        let storage = self.lane.storage();
        storage.asks_certified() && (!self.page_due || storage.presses_certified())
    }

    /// `suffix_moved` gates early calls to [`Duties::needed`].
    fn suffix_moved(&self, now: u64) -> bool {
        #[cfg(test)]
        if self.period_only {
            return false;
        }
        now >= self.need_at
            && now < self.step_at
            && self.lane.outstanding() == 0
            && self.lane.storage().suffix_stamp() != self.suffix_seen
    }

    /// Adopting an acknowledged Publish makes a suffix step due on the same turn unless a planned exit is active.
    pub(super) fn step_behind_publish(&mut self) {
        #[cfg(test)]
        if self.period_only {
            return;
        }
        if !self.roll_active() {
            self.step_at = 0;
            #[cfg(test)]
            if self.margin_only {
                return;
            }
            if self.rolling.is_some() {
                self.view_at = 0;
            }
        }
    }

    /// Whether a step whose period has passed has work that the log needs. It goes ahead of the pass, whose Publish
    /// would hold the lane for its store call.
    fn overdue(&mut self, now: u64) -> bool {
        #[cfg(test)]
        if self.period_only {
            return false;
        }
        now >= self.step_at && self.lane.outstanding() == 0 && self.needed()
    }

    /// Returns `true` when a suffix step can give the appender room by extending the reserved end or certifying the
    /// durable prefix. When the sample finds no work, `needed` stores the suffix stamp it read before sampling. If
    /// the capture mutex is busy, `needed` returns `false` and preserves `suffix_seen`, so the same stamp remains
    /// eligible for a retry.
    fn needed(&mut self) -> bool {
        let storage = self.lane.storage();
        let stamp = storage.suffix_stamp();
        let SuffixBounds { step, margin, .. } = self.bounds;
        let held = self.due.unwrap_or_default();
        let waits = self.ask_counts();
        let needed = storage.with_suffix_counted(|log| {
            log.extension(step, margin).is_some()
                || log.certification_due(margin)
                || (waits && log.certifiable())
                || (!held.handoff && log.handoff_due(margin))
                || (!held.publication && log.publication_due(margin))
        });
        if !matches!(needed, Ok(true) | Err(CaptureError::Unavailable)) {
            self.suffix_seen = stamp;
        }
        needed == Ok(true)
    }

    /// Adopts a step's completion. A store error may follow a request that committed, so the next view's read of
    /// this tenure replaces the duties' read; a tenure mismatch stops the duties' shard-record writes, as it stops the
    /// open. A due publication holds a capture start due until a Publish commits; duties with no capture policy
    /// cannot publish, so for them, as for a due handoff, it sets [`Duties::roll_due`]. The flag marks the bound for
    /// duties of every build; the roll then starts only for duties with a capture policy and a roll cap (ROLL-START).
    /// `WriteRefused::Layout` and `WriteRefused::Tenure` both end job submission for the open.
    fn stepped(
        &mut self,
        possible: PossiblyNamed,
        stepped: Result<Read<ShardRecord>, WriteRefused>,
        due: Option<SuffixDue>,
    ) {
        (self.writing, self.stepping) = (false, false);
        self.returned(possible);
        let (from, early) = self.step_from.take().unzip();
        let wrote = matches!(&stepped, Ok(read) if Some(read.version()) != from);
        let outpaced = matches!(
            &stepped,
            Err(WriteRefused::Store(StoreError::Refused(Refusal::Condition)))
        );
        let before = self.due.unwrap_or_default();
        let signalled = due.is_some_and(|due| {
            (due.handoff && !before.handoff) || (due.publication && !before.publication)
        });
        let idle = early == Some(true) && !wrote && !signalled;
        let failed = !outpaced && matches!(&stepped, Err(WriteRefused::Store(_)));
        let again = failed && !self.step_retried;
        self.step_retried = failed || (self.step_retried && !wrote);
        let held = !outpaced && !again && (stepped.is_err() || idle);
        self.need_at = match held {
            true => self.step_at,
            false => 0,
        };
        if again {
            self.view_at = 0;
        }
        #[cfg(test)]
        {
            self.step_refusal = stepped.as_ref().err().copied();
        }
        match stepped {
            Ok(read) => {
                self.target = Some(Target::of(read.value()));
                self.read = Some(read);
            }
            Err(WriteRefused::Store(_)) => self.read = None,
            // Later steps reuse the tenure's `PossiblyNamed::layout`, so a `Layout` refusal persists.
            Err(WriteRefused::Tenure | WriteRefused::Layout | WriteRefused::Bounds(_)) => {
                self.open = Open::Stopped;
            }
            Err(_) => {}
        }
        #[cfg(test)]
        let due = due.or_else(|| step_tests::default_signal().then(SuffixDue::default));
        self.due = due;
        let Some(due) = due else {
            return;
        };
        self.sampled = true;
        self.roll_due |= due.handoff || (due.publication && self.capture.is_none());
        if let Some(capture) = self.capture.as_mut() {
            capture.publish_due |= due.publication;
        }
    }

    /// Adopts the settling Confirm of an opened tenure. A committed Confirm settles the set to the read's checkpoint.
    /// When that checkpoint is in the lost Publish's slot, the Publish committed and fulfilled the publication it
    /// served; the monotonic `abandoned` count of [`Duties::captures`] still includes the pass. Otherwise the
    /// publication stays due, and the next step samples the settled floor again. A store error drops the read, and
    /// the next view confirms its read of this tenure again; a tenure mismatch stops the duties' shard-record
    /// writes. `resettled` returns whether the read names a checkpoint in the lost Publish's slot.
    fn resettled(
        &mut self,
        possible: PossiblyNamed,
        confirmed: Result<Read<ShardRecord>, WriteRefused>,
    ) -> bool {
        self.writing = false;
        self.returned(possible);
        match confirmed {
            Ok(read) => {
                let slot = read.value().checkpoint.map(|named| named.slot);
                let committed = slot.is_some() && slot == self.settling;
                if committed {
                    self.fulfilled();
                    self.step_behind_publish();
                }
                (self.read, self.settling, self.unsettled) = (Some(read), None, None);
                committed
            }
            Err(WriteRefused::Tenure) => {
                self.open = Open::Stopped;
                false
            }
            Err(_) => {
                self.read = None;
                false
            }
        }
    }

    fn fulfilled(&mut self) {
        self.publication_settled();
        #[cfg(test)]
        if let Some(capture) = self.capture.as_mut() {
            capture.published += 1;
            capture.refusal = None;
        }
    }

    /// A committed Publish settles the publication the tenure owed. It clears the capture's flag, with the wait for
    /// the time ceiling that a retry of that publication held, and the publication bit of the last suffix step's
    /// signal: that step sampled the log before the Publish, and the next one samples the floor the Publish
    /// raised. The handoff bit stays as sampled.
    fn publication_settled(&mut self) {
        if let Some(capture) = self.capture.as_mut() {
            (capture.publish_due, capture.waits_ceiling) = (false, false);
        }
        if let Some(due) = self.due.as_mut() {
            due.publication = false;
        }
    }

    /// Whether the set is on the owner thread: no shard-record job or encode holds it.
    pub(super) fn set_here(&self) -> bool {
        matches!(self.possible, Set::Here(_))
    }

    fn take_set(&mut self) -> PossiblyNamed {
        match std::mem::replace(&mut self.possible, Set::Away(None)) {
            Set::Here(possible) => possible,
            Set::Unbuilt | Set::Away(_) => {
                panic!("PossNamedCoversStore: one shard-record job holds the possibly-named set")
            }
        }
    }

    /// [`take_set`](Self::take_set) for a suffix step: a pass's unit commands go on over the [`UnitTerms`] it leaves.
    fn lend_set(&mut self) -> PossiblyNamed {
        let possible = self.take_set();
        self.possible = Set::Away(Some(UnitTerms::from(&possible)));
        possible
    }

    /// Whether the tenure stands at a bound that asks for a planned same-host restart. The tenure keeps serving hits; the log refuses a mutation only at its own
    /// bound. The flag stays set for the rest of the tenure. Duties built through [`Duties::capturing`] and
    /// [`Duties::rolling`] start the roll that ends the tenure; duties of any other build serve at the bound until
    /// the tenure ends another way.
    pub fn roll_due(&self) -> bool {
        self.roll_due
    }

    /// The signals of the last suffix step, `None` until a step sampled them and for a step that sampled none. A
    /// Publish that commits after that step clears the publication bit (`Duties::publication_settled`); the handoff
    /// bit stays as sampled.
    pub fn suffix_due(&self) -> Option<SuffixDue> {
        self.due
    }

    pub fn open(&self) -> Open {
        self.open
    }

    pub fn unobserved(&self) -> u64 {
        self.unobserved
    }

    pub fn acknowledged(&self) -> &[CoverageEntry] {
        &self.acknowledged
    }

    /// Ends the lane as [`Lane::end`] does and returns the client: the job the lane thread runs completes, the
    /// queued jobs drop unrun, and an unadopted completion drops. A store write of the running job can commit after
    /// the owner's teardown when the caller ends the duties after `serve` returns.
    ///
    /// # Panics
    ///
    /// When the lane thread panicked outside its job containment.
    pub fn end(self) -> crate::storage::store::Client<S, L> {
        self.lane.end()
    }

    #[cfg(test)]
    pub(crate) fn inline_lane(&mut self) -> &mut super::lane::Inline<'l, S, L, P> {
        self.lane.inline_mut()
    }

    #[cfg(test)]
    pub(crate) fn lane(&self) -> &Lane<'l, S, L, P> {
        &self.lane
    }
}

/// The exit of a tenure whose coverage step failed: the exit the owner's authority names ([`super::serve::ended`]).
/// A newer page fence has withdrawn the authority by then, which names [`Exit::Deposed`] when the fence is an
/// activated session and [`Rerun::Withdrawn`] otherwise. With none named, an authority already withdrawn keeps its
/// post-withdrawal poll and no exit follows, since [`Owner::cover_open`] refuses every later page write. A serving
/// authority ends the incarnation with [`Rerun::Withdrawn`]: a latched cause closes coverage writes and FILL for
/// the incarnation, and an unpaired reply, which the duty's one outstanding page job never produces, leaves the
/// owner's write in flight with no reply to end it, so the next incarnation judges the records again.
fn withdrawn<'a, P: Platform, D: Disk, T: Datagrams<'a>>(
    owner: &Owner<'_, 'a, '_, P, D, T>,
) -> Option<Exit> {
    super::serve::ended(owner).or_else(|| {
        (owner.authority_report().state != State::Withdrawn)
            .then_some(Exit::Rerun(Rerun::Withdrawn))
    })
}

fn closed_to_writes<'a, P: Platform, D: Disk, T: Datagrams<'a>>(
    owner: &Owner<'_, 'a, '_, P, D, T>,
) -> bool {
    matches!(owner.authority_state(), State::Withdrawn | State::Closed)
        || owner.readiness() != Readiness::Live
        || owner.lost()
        || owner.poisoned()
}

fn lends<'a, P: Platform, D: Disk, T: Datagrams<'a>>(
    owner: &mut Owner<'_, 'a, '_, P, D, T>,
    adopted: Option<ShardRecord>,
) {
    if let Some(record) = adopted {
        let session = owner.tenure().get();
        owner.lend_ahead(!inherited(&record, session));
        owner.certify_to(certain_end(&record, session));
    }
}

/// Whether the store error that refused a shard-record job's write withdrew the store client, as
/// [`client_withdrawn`] judges it.
fn write_withdrew<'a, R, P: Platform, D: Disk, T: Datagrams<'a>>(
    owner: &mut Owner<'_, 'a, '_, P, D, T>,
    written: &Result<R, WriteRefused>,
    now: u64,
) -> bool {
    matches!(written, Err(WriteRefused::Store(error)) if client_withdrawn(owner, [error], now))
}

/// Whether `errors` show the lane's client withdrawn: a regression, a record of another namespace, a failed
/// watermark record, or a call on a client one of those withdrew. A regression also withdraws the tenure with
/// `Cause::Regression`.
fn client_withdrawn<'a, 'e, P: Platform, D: Disk, T: Datagrams<'a>>(
    owner: &mut Owner<'_, 'a, '_, P, D, T>,
    errors: impl IntoIterator<Item = &'e StoreError>,
    now: u64,
) -> bool {
    let mut withdrawn = false;
    for error in errors {
        if matches!(error, StoreError::Regression(_)) {
            owner.authority_event(Event::Withdraw(Cause::Regression), now);
        }
        withdrawn |= matches!(
            error,
            StoreError::Regression(_)
                | StoreError::Namespace
                | StoreError::Log
                | StoreError::Withdrawn
        );
    }
    withdrawn
}

/// Whether a test planted the control that admits the last binding for every listing; false outside tests.
#[cfg(not(test))]
fn unbounded() -> bool {
    false
}

#[cfg(test)]
use tests::unbounded;

/// The records of `listed` that no standby binding admits: the own instance, a record that is no instance ID, and
/// every record listed more than once, since a binding admits each standby once.
fn unbindable(holder: &Holder, listed: Vec<String>) -> Vec<String> {
    let kept = |record: &String| {
        record == holder.instance.as_str()
            || InstanceId::new(record).is_none()
            || listed.iter().filter(|other| *other == record).count() > 1
    };
    listed
        .iter()
        .filter(|record| kept(record))
        .cloned()
        .collect()
}

/// NAMED-PAIR-KEPT: the pairs of `pairs` the owner drops from `volume`, given `shard`, the shard record read by
/// the same View, or `None` when that read failed. A failed read keeps every pair, and a read keeps each pair that
/// `volume` records for the host it names owner or standby. Such a host may hold a takeover CAS prepared before
/// its end, and that CAS's successor passes the next takeover's Predecessor check only while its pair stays
/// recorded. A later View drops the pair once the shard record names neither role for its host.
pub(crate) fn droppable(
    shard: Option<&ShardRecord>,
    volume: &VolumeRecord,
    mut pairs: Vec<Pair>,
) -> Vec<Pair> {
    #[cfg(test)]
    if reclaim_tests::unguarded() {
        return pairs;
    }
    let Some(shard) = shard else {
        return Vec::new();
    };
    let named = |host: Host| host == shard.owner || shard.standby == Some(host);
    pairs.retain(|pair| {
        !(volume.pairs.iter()).any(|recorded| recorded.pair == *pair && named(recorded.host))
    });
    pairs
}

fn cause(trigger: &Trigger) -> Cause {
    match trigger {
        Trigger::Attachment(_) | Trigger::Events => Cause::Attachment,
        Trigger::Report(refusal) => {
            ReportTrigger::new(*refusal).map_or(Cause::RestartCheck, Cause::Report)
        }
        Trigger::Modification => Cause::Modification,
        Trigger::VolumeState | Trigger::Layout(_) | Trigger::Format { .. } => Cause::RestartCheck,
        Trigger::Activation => Cause::ActivationRecord,
    }
}

#[path = "duties_capture.rs"]
mod capture;
#[cfg(any(test, feature = "measure"))]
pub(crate) use capture::{Ahead, PassAt, Passes, blocks_let_in, publish_ahead_due};
pub use capture::{CaptureRefusal, NamedVersion, PassEnd, Uncaptured, Unpublished};
#[path = "duties_status.rs"]
mod status;
pub use status::{Linked, STATUS_US, StorePace};
#[cfg(test)]
#[path = "duties_capture_tests.rs"]
pub(crate) mod capture_tests;
#[cfg(test)]
#[path = "duties_cover_tests.rs"]
pub(super) mod cover_tests;
#[cfg(test)]
#[path = "duties_earlier_volume_tests.rs"]
mod earlier_volume_tests;
#[cfg(test)]
#[path = "duties_lapse_tests.rs"]
mod lapse_tests;
#[cfg(test)]
#[path = "duties_loss_grant_tests.rs"]
mod loss_grant_tests;
#[cfg(test)]
#[path = "duties_margin_tests.rs"]
mod margin_tests;
#[cfg(test)]
#[path = "duties_observed_tests.rs"]
mod observed_tests;
#[cfg(test)]
#[path = "duties_read_fault_tests.rs"]
pub(super) mod read_fault_tests;
#[cfg(test)]
#[path = "duties_reclaim_tests.rs"]
mod reclaim_tests;
#[path = "duties_roll.rs"]
mod roll;
pub use roll::{Composes, Filed, StoppedFills, StrayedRoll};
#[cfg(test)]
#[path = "duties_roll_tests.rs"]
pub(crate) mod roll_tests;
#[cfg(test)]
#[path = "duties_spent_tests.rs"]
pub(crate) mod spent_tests;
#[cfg(test)]
#[path = "duties_status_tests.rs"]
mod status_tests;
#[cfg(test)]
#[path = "duties_step_tests.rs"]
pub(crate) mod step_tests;
#[cfg(test)]
#[path = "duties_tests.rs"]
pub(crate) mod tests;
#[cfg(test)]
#[path = "duties_transfer_tests.rs"]
pub(crate) mod transfer_tests;
#[path = "duties_unanswered.rs"]
mod unanswered;
#[cfg(test)]
#[path = "duties_unanswered_tests.rs"]
mod unanswered_tests;
#[cfg(test)]
#[path = "duties_view_tests.rs"]
pub(super) mod view_tests;
#[cfg(test)]
#[path = "duties_write_fault_tests.rs"]
mod write_fault_tests;
