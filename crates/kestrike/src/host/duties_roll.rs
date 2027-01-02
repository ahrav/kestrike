//! The [`Planned`] state machine coordinates a cooperative same-host restart of a serving tenure, the roll, through
//! the duties' lane and the owner's admission stages.
//!
//! Invariants:
//!
//! - ROLL-START: a roll starts only for a serving tenure with a capture policy and an idle capture pass, at `Opened`
//!   with a roll cap and `roll_due` set, once `now >= roll.start_at`, the retry time, on the turn's sample
//!   (TURN-SAMPLE in `duties.rs`). [`Duties::roll_starts`] tests these conditions
//!   and the following ones over the shard record of the latest view:
//!   - the view read the volume record, and the shard record names the tenure;
//!   - the record leaves room in `E` and `g` for the restart's bump, and in `E` for one attempt behind it;
//!   - the record shows the tenure's own suffix, or BOUND-CUT ROLL or CLOSED-LOG ROLL holds;
//!   - the duties' read names the record's checkpoint and cut, and `settling` is `None`;
//!   - when `record.standby` is `None`, `open_from` holds a start time, `now` has reached the deadline
//!     `open_from + least_us` capped at `u64::MAX`, and the duties hold a composition ([`Duties::composing`]).
//!
//!   Until the roll starts, the tenure keeps serving hits and its log refuses mutations at its bound.
//! - BOUND-CUT ROLL: a Publish whose cut reaches the end of the tenure's reserved suffix drops that suffix from the
//!   record, and at the tenure's bound the store step leaves the record as that Publish wrote it. With the handoff
//!   due, a view that names the read's checkpoint and cut and a duties' read that shows the dropped suffix satisfy
//!   ROLL-START's own-suffix condition. The certify job then confirms the record, and the machine withdraws when the record's cut
//!   equals the log's durable end.
//! - CLOSED-LOG ROLL: a tenure whose log stayed closed since its open, with the reopen still owed, rolls when the view
//!   shows a record that holds only predecessor suffixes, each certified to the end the warm load established. The
//!   duties feed [`Input::Unopened`] from the stop of mutations, and the certify job confirms the record. Each such
//!   roll follows one exhaustion of the tenure's checkpoint slots, a refused pass waiting one view period, and
//!   consumes one attempt.
//! - INPUT-ORDER: each turn feeds the machine its clock, a coverage reading, the latest view, a suffix snapshot, and
//!   then the turn's completions, each input read after the steps of the earlier inputs took effect. A record in the
//!   open block counts as pending, so a certify names an end at or above every record the tenure appended. The seal
//!   runs in the acquisition that takes the snapshot, and a busy capture mutex keeps it owed for a later turn. An
//!   acknowledged certify reaches the machine on a turn whose snapshot succeeded and whose latest view read the
//!   volume record; a refused or failed certify reaches it on the turn it lands.
//! - ATTEMPT-BOUND: the machine reads the Publish of the pass the roll started and the certify the current attempt
//!   submitted; a completion of an earlier pass or attempt only reconciles the duties' read and set.
//! - RESULT-BEFORE-WITHDRAWAL: every planned exit, the roll, a requested restart and a transfer alike, leaves its
//!   stage 1 only while no published fill's first PUT RESULT waits in the reply rings ([`Owner::put_results_queued`])
//!   and [`Owner::fills_unrecorded`] returns false.
//!   While one waits, the duties hold back a capture's Publish outcome that stops mutations, and for a roll with no
//!   capture they hold the clock reading that stops mutations; the duties can deliver a Publish outcome that resumes
//!   the tenure while the result waits. The stop of fills ends every unpublished upload, so
//!   the waiting results only leave, and the wait overlaps the Publish. The exit's deadline bounds the wait: a clock
//!   reading at or past it reaches the machine, which resumes the tenure in place, with no withdrawal and no attempt
//!   consumed. From `Sealed` on the duties read no reply ring, so the wait never lengthens the stage that refuses
//!   INVALIDATEs. A planned exit abandons no first-time result of a published fill that is still queued; it does not
//!   promise that the client receives it. A result dropped by a full reply ring, or lost after it was handed to the
//!   transport, holds no exit; the client's upload ends `Unknown` unless a replay of the retained terminal reaches
//!   the client before the withdrawal. The lost reply removes no object: the fill stays in the retained cut under
//!   the INVALIDATE and expiry rules of every other object. A replay of a retained terminal holds no exit.
//! - SET-HOLDER: the certify is one shard-record job; it waits for an idle lane, takes the possibly named set and
//!   holds capture unit commands as a suffix step does. From `Sealed` the suffix step and the capture Publish submit
//!   pause.
//!
//! Duties built through [`Duties::requesting`] also run the machine for an authenticated planned request, the
//! owner's one request intake:
//!
//! - ONE-LEDGER: the duties keep one [`Ledger`] for the tenure's session, which a later builder call keeps. Each
//!   request one inbox drain delivered decodes under the host's request key, in delivery order, and starts only when
//!   the ledger accepts it; a roll registers with the ledger when it starts and leaves it when it resumes, so a
//!   request that meets a running roll is refused `Busy` and starts nothing.
//! - REQUEST-START: the machine first checks an accepted request against the shard record of the first view the
//!   duties submit after acceptance: the record names this tenure and, for a transfer, the target as standby, which
//!   the same view's volume record of the active volume enrolls for its live attach. If the shard record fails the
//!   check, the request resumes before any drain stage and consumes no `E`; a request on duties whose capture cannot
//!   publish, with no capture policy, with every later capture start refused or with the open stopped, resumes
//!   `cut` the same way. A restart that passes the check starts
//!   its machine only with the open at `Opened`, over an idle capture pass and a duties' read that names the view's
//!   checkpoint and cut with no Confirm owed ([`Duties::reconciled`]), the pair the restart's certify names after a
//!   planned start that finds no free slot; until then the request stays accepted, fills stay open, no attempt is
//!   consumed, and later turns check it again over the latest view. An open on its way to `Opened` still owes its
//!   own Confirm or Open over the duties' read, and neither the planned capture start nor the certify runs before
//!   `Opened`. From its acceptance until its machine starts or it resumes, a restart holds the capture's elective
//!   starts, so it waits for no pass that started after its acceptance: a pass under way at the acceptance ends, a
//!   view names the tenure's checkpoint, and the restart starts. The checkpoint for which an exit dropped a pass
//!   stands for that exit, and for a request accepted while a due roll that dropped one waits, while the view and
//!   the duties' read name its cut and the log leaves the room that [`Duties::stands_apart`] asks. A transfer whose later view shows its target unenrolled
//!   resumes `standby` before its acknowledged certify can withdraw the tenure. The cap in force at acceptance
//!   bounds the deadline measured from receipt. If the deadline passes while the request waits for its first view
//!   after acceptance or, for a restart, for the open at `Opened`, an idle pass and a reconciled read, the request
//!   resumes `deadline` before any drain stage.
//! - TRANSFER-OFF-POLL: at the withdrawal the owner closes and, in the same turn, submits one [`Job::Transfer`] over
//!   the read the current attempt's acknowledged certify committed. After the acknowledged transfer the incarnation
//!   ends [`Exit::Stopped`]. After a refused or unknown outcome the duties submit a view and feed the machine only
//!   the shard record of a view submitted after that outcome: a record naming this tenure ends in one same-host
//!   restart ([`Rerun::Planned`]), and a later tenure ends [`Exit::Deposed`]. A client alarm on the transfer ends the
//!   incarnation [`Rerun::Withdrawn`].
//! - TURN-CLOCK: the turn clock is the owner's suspend-inclusive elapsed clock in microseconds, the timeline of the
//!   request receipt, of the roll's start and of [`Input::Clock`], so a deadline counts the time the host spent
//!   suspended. The serving loop samples that clock once a turn, at the turn's start, and the roll's step reads it
//!   again (STEP-READING in `duties.rs`). A request's receipt is the reading at its acceptance, and a bound roll's
//!   start the reading at the step that builds its machine. Where the roll's step finds a request accepted,
//!   it reads the clock once and judges the request's deadline on that reading; the machine it starts for the
//!   request is built on the receipt. Where it finds a machine that has not withdrawn, it reads the clock once:
//!   the deadline is judged on that reading, and the machine takes no other time in that turn. For a withdrawn
//!   transfer it reads no clock. So a withdrawal can follow the deadline by the rest of the roll's step behind
//!   that reading, any suspension inside it included, and by none of the turn's work ahead of the step. The end of
//!   the 60 seconds of REQUEST-AGAIN is stamped from the reading that judged a restart's deadline passed. An answer
//!   of the clock that is no reading ([`TurnTime::Stepped`]) ends a wait and starts no act: an accepted request and
//!   a machine that has not withdrawn resume `deadline` where its value has reached their deadline, and otherwise
//!   the request is not received and not committed to the ledger, no machine starts and a machine takes no input.
//!   The start
//!   conditions of ROLL-START, the retry of a refused start and an awaited admission read the turn's sample and can
//!   come one turn late (TURN-SAMPLE in `duties.rs`). The deadline bounds the decision to withdraw; a transfer
//!   that commits after the withdrawal is the outcome the driver reads next.

use super::super::exit::{Exit, Rerun};
use super::super::lane::Job;
use super::super::serve;
use super::super::turns::TurnTime;
use super::capture::{CaptureRefusal, Pass};
use super::{Duties, Open};
use crate::failover::planned::{
    AuthenticatedRequest, Binding, Certified, Deadline, ExitKind, Input, Ledger, Limits, Planned,
    Position, Published, RequestKey, State as PlannedState, Step, Then, Transferred, Writes,
};
use crate::failover::records::{ATTEMPTS_MAX, Host, MAX_CHAIN, Reach, ShardRecord, StatedLimits};
use crate::failover::report::Resume;
use crate::failover::restart;
use crate::failover::serving::{Cause, Event, State};
use crate::net::{Datagrams, DrainStage, Owner};
use crate::storage::checkpoint::{self, PossiblyNamed, WriteRefused};
use crate::storage::store::{Outgoing, Read, Store, StoreError, WatermarkLog};
use crate::storage::{CaptureError, Counted, Disk, MemberCount, NextStart, Platform, StartRefusal};

/// `next_start` returns the composition the host's next start attaches under, as it stands at the call. Each
/// implementation supplies `NextStart::reading` for the host's next start.
///
/// `filed` returns the judgment of the configuration file that the host's next start loads. The duties call it
/// when `record.standby` is `None`. With `again` set, the composition starts a fresh read at or after the call
/// and returns [`Filed::Awaited`] while the judgment is pending. With `again` clear, it returns its last judgment.
///
/// `unasked` tells the composition that the duties dropped the read they asked for: the judgment of that read,
/// pending or returned, answers no later call of `filed`, and the next call with `again` set starts a fresh read.
pub trait Composes {
    fn next_start(&mut self) -> NextStart<'_>;
    fn owner_charged(&mut self, _bytes: Option<usize>) {}
    fn driver_granted(&mut self, _queue: u32) {}
    fn filed(&mut self, _again: bool) -> Filed {
        Filed::Admitted
    }
    fn unasked(&mut self) {}
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub enum Filed {
    Admitted,
    Awaited,
    Refused(String),
}

/// [`StrayedRoll`] describes how tenure age affects a due bound roll when storage reports a write failure.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum StrayedRoll {
    AtOnce,
    /// The roll starts once the tenure is `least_us` old.
    Aged {
        least_us: u64,
    },
}

impl StrayedRoll {
    pub const CAUSE: &'static str = "journal-write-failed";
}

impl std::fmt::Display for StrayedRoll {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        let cause = Self::CAUSE;
        write!(
            f,
            "a roll is due behind a failed write of the metadata area ({cause}): "
        )?;
        match *self {
            Self::AtOnce => write!(f, "it starts with no wait for the tenure's age"),
            Self::Aged { least_us } => write!(
                f,
                "it starts once the tenure is {} s old, since its starter read no such time between this \
                 start and the start before it",
                least_us / 1_000_000
            ),
        }
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct StoppedFills {
    pub kept_units: u64,
    /// Whether the tenure asks for its own roll.
    pub rolls: bool,
}

impl StoppedFills {
    pub const CAUSE: &'static str = "payload-write-failed";
}

impl std::fmt::Display for StoppedFills {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        let (cause, units) = (Self::CAUSE, self.kept_units);
        write!(
            f,
            "fills are stopped until the volume attaches again: the device ended payload writes with an error or \
             short of their length ({cause}), and {units} units stay out of use beside the hold set; "
        )?;
        match self.rolls {
            true => write!(
                f,
                "the tenure serves its hits and asks for its roll within {} s",
                ASSUMED_KEPT_SPREAD_US / 1_000_000
            ),
            false => write!(
                f,
                "the tenure serves its hits until a person or another roll ends it"
            ),
        }
    }
}

/// A tenure with a roll deadline qualifies for a stopped-fill roll if it is at least one hour old when it first
/// observes stopped fills.
const KEPT_LEAST_US: u64 = 3_600_000_000;

/// Owners whose storages stop fills together stagger their roll requests over ten minutes.
const ASSUMED_KEPT_SPREAD_US: u64 = 600_000_000;

pub(super) fn kept_wait_us(shard: u32, session: u64) -> u64 {
    let mixed = [session, u64::from(shard)]
        .iter()
        .fold(0_u64, |mixed, word| {
            (mixed.rotate_left(5) ^ word).wrapping_mul(0x9E37_79B9_7F4A_7C15)
        });
    ((u128::from(mixed) * u128::from(ASSUMED_KEPT_SPREAD_US)) >> 64) as u64
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum Admission {
    Admitted,
    Awaited,
    Counting,
    Refused,
}

const AWAIT_US: u64 = 100_000;
const _: () = assert!(
    AWAIT_US * 1_000 < crate::storage::portable::START_IDLE_NS,
    "an awaited check asks again inside the start reader's idle bound"
);

/// REQUEST-AGAIN applies to a restart request received less than `AGAIN_US` after a requested restart of the
/// tenure resumed `deadline`, counted from the reading of the turn clock that judged that deadline passed
/// (STEP-READING in `duties.rs`).
const AGAIN_US: u64 = 60_000_000;

/// The capture pass a roll asked for.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(super) enum Asked {
    /// The next capture start runs with the planned flags.
    Start,
    /// The pass of this counter started with the planned flags.
    Pass(u32),
}

pub(super) struct Roll {
    /// The cap of a roll at the tenure's bound, for duties built through [`Duties::rolling`]; `None` starts no
    /// bound roll.
    roll_deadline: Option<Deadline>,
    pub(super) least_us: u64,
    spaced: bool,
    planned: Option<Planned>,
    pub(super) start_at: u64,
    ask_at: u64,
    attempt: u64,
    pub(super) capture: Option<Asked>,
    pub(super) published: Option<Published>,
    /// A seal the machine asked for and the capture mutex has yet to admit.
    seal: bool,
    certify: Option<u64>,
    /// The attempt whose certify is on the lane.
    certifying: Option<u64>,
    certified: Option<Certified>,
    /// The read the current attempt's acknowledged certify committed: the version the transfer conditions on.
    certified_read: Option<Read<ShardRecord>>,
    /// The shard record the latest view read, when it names this tenure; a bound roll starts from it.
    pub(super) viewed: Option<ShardRecord>,
    /// The latest view read the volume record.
    pub(super) volume_read: bool,
    /// The latest view's volume record, of its shard record's active volume, enrolls a pair for the live attach of
    /// the standby that shard record names.
    pub(super) standby_enrolled: bool,
    /// `None` until a complete view reads limits in the pair of its shard record's standby; an incomplete view keeps
    /// the earlier value.
    pub(super) stated: Option<(Host, StatedLimits)>,
    /// The shard record the latest view read, whatever tenure it names, and that view's number in submission order
    /// ([`Duties::views`]).
    pub(super) seen: Option<(ShardRecord, u64)>,
    /// The key planned requests to this host are sealed under and the cap of each requested exit, for duties built
    /// through [`Duties::requesting`].
    requests: Option<(RequestKey, Deadline)>,
    /// The one ledger of the tenure's session, built at the first request or roll.
    ledger: Option<Ledger>,
    /// An accepted request whose machine has not started, waiting for a view submitted after its acceptance or, a
    /// restart, for the open at `Opened`, an idle capture pass and a reconciled read: the request, its receipt time,
    /// the number of views submitted before it and the request cap in force at its acceptance.
    accepted: Option<(AuthenticatedRequest, u64, u64, Deadline)>,
    /// The outcome of the transfer job, adopted and not yet fed to the machine.
    transferred: Option<Transferred>,
    /// The number of views submitted before a refused or unknown transfer's outcome: only a view submitted after it
    /// feeds the machine a record.
    reread_after: Option<u64>,
    count: Option<MemberCount>,
    /// `dropping` records the counter of the pass the bound roll asked to drop. While set, it limits further drop
    /// requests to that pass.
    dropping: Option<u32>,
    kept: Option<u64>,
    /// REQUEST-AGAIN applies to a restart request received before this turn clock reading.
    pub(super) again_until: Option<u64>,
    /// The turns the planted emitting owner kept serving after its transfer's outcome.
    #[cfg(test)]
    emitting: u32,
}

impl Roll {
    /// Whether the duties were built through [`Duties::requesting`].
    pub(super) fn takes_requests(&self) -> bool {
        self.requests.is_some()
    }

    fn new() -> Self {
        Self {
            roll_deadline: None,
            least_us: 0,
            spaced: false,
            planned: None,
            start_at: 0,
            ask_at: 0,
            attempt: 0,
            capture: None,
            published: None,
            seal: false,
            certify: None,
            certifying: None,
            certified: None,
            certified_read: None,
            viewed: None,
            volume_read: false,
            standby_enrolled: false,
            stated: None,
            seen: None,
            requests: None,
            ledger: None,
            accepted: None,
            transferred: None,
            reread_after: None,
            count: None,
            dropping: None,
            kept: None,
            again_until: None,
            #[cfg(test)]
            emitting: 0,
        }
    }
}

impl<S: Store, L: WatermarkLog, P: Platform> Duties<'_, S, L, P> {
    /// Rolls the tenure at its bound once ROLL-START holds over a record read: stops fills, publishes a capture when the
    /// bound permits stage placement, stops mutations, seals and certifies the suffix with a [`Job::Certify`],
    /// withdraws for `Cause::Planned` and ends with [`Rerun::Planned`]. A roll still draining `deadline` after its
    /// start, and one whose step fails before the withdrawal, reopens admission in the same tenure and starts again
    /// one view period later. A roll starts only for duties built through [`Duties::capturing`]. A later call sets the
    /// cap of the next roll and keeps the tenure's ledger, its request intake and any running exit.
    ///
    /// When `record.standby` is `None`, a roll requires `open_from` to contain a start time and `now` to reach the
    /// microsecond deadline `open_from + least_us`, capped at `u64::MAX`. Both are turn samples (TURN-SAMPLE in
    /// `duties.rs`): the age counts from the sample of the turn that set the open under way, so the roll can start
    /// short of `least_us` behind that step by that one turn's pause, and one turn late.
    ///
    /// The duties hold a mutation-stopping Publish outcome while a published fill's first PUT RESULT waits in the
    /// reply rings, and a clock reading at or past the exit's deadline resumes the tenure in place
    /// (RESULT-BEFORE-WITHDRAWAL). A refused Publish, one lost to the store and a transfer's Publish with no free slot
    /// resume the exit while the result waits. The withdrawal ends every session and sends
    /// nothing after it. A result a full reply ring dropped, or one lost after the transport took it, leaves that
    /// client's upload `Unknown` unless a replay of the retained terminal reaches the client before the withdrawal;
    /// the object stays in the retained cut under the INVALIDATE and expiry rules of every other object.
    pub fn rolling(mut self, deadline: Deadline, least_us: u64) -> Self {
        self.set_rolling(deadline, least_us);
        self
    }

    /// [`Duties::rolling`] on duties that stay where their caller keeps them, so an unwind of this builder leaves
    /// the duties, and the lane they hold, with that caller.
    pub(in crate::host) fn set_rolling(&mut self, deadline: Deadline, least_us: u64) {
        #[cfg(test)]
        super::tests::building(super::tests::Builder::Rolling);
        let roll = self.rolling.get_or_insert_with(|| Box::new(Roll::new()));
        (roll.roll_deadline, roll.least_us) = (Some(deadline), least_us);
    }

    /// The starter attests that this is the first start or that it follows the previous start by at least
    /// `least_us`.
    pub(in crate::host) fn set_spaced(&mut self) {
        let roll = self.rolling.get_or_insert_with(|| Box::new(Roll::new()));
        roll.spaced = true;
    }

    pub fn strayed_roll<'a, D: Disk, T: Datagrams<'a>>(
        &self,
        owner: &Owner<'_, 'a, '_, P, D, T>,
    ) -> Option<StrayedRoll> {
        let roll = self.rolling.as_deref()?;
        if !self.rolls_at_the_bound() || !owner.storage().write_failed() {
            return None;
        }
        let standby = (roll.seen.as_ref()).is_some_and(|(record, _)| record.standby.is_some());
        Some(match standby || roll.spaced {
            true => StrayedRoll::AtOnce,
            false => StrayedRoll::Aged {
                least_us: roll.least_us,
            },
        })
    }

    /// Holds the limits that a complete view read of the standby to the owner's own, and leaves the owner a word for
    /// its record where the answer changed: the standby cannot hold the owner's set, by another limit or another value
    /// than the last one named, or the host last named short can, whichever host a view compared in between. One such
    /// host is kept: a second host named short takes the first one's place, and a view in which the first can hold the
    /// set again then leaves no word. A view that read no stated limits, not both records, the record of another tenure
    /// or a volume record stamped for another shard does not call this, which keeps the last answer. The word decides
    /// nothing.
    pub(super) fn judge_standby<'a, D: Disk, T: Datagrams<'a>>(
        &mut self,
        owner: &mut Owner<'_, 'a, '_, P, D, T>,
        (host, stated): (Host, StatedLimits),
    ) {
        let Some(own) = own_limits(owner) else {
            return;
        };
        let word = (host, stated.lacks(&own));
        let last = self.standby_word.replace(word);
        let says = if word.1.is_some() {
            self.standby_short = Some(host);
            last != Some(word)
        } else {
            self.standby_short.take_if(|short| *short == host).is_some()
        };
        if says {
            owner.note_standby_word(word);
        }
    }

    pub(super) fn kept_place_roll<'a, D: Disk, T: Datagrams<'a>>(
        &mut self,
        owner: &Owner<'_, 'a, '_, P, D, T>,
        now: u64,
    ) {
        let aged = (self.open_from).is_some_and(|from| now >= from.saturating_add(KEPT_LEAST_US));
        let capped = (self.rolling.as_ref()).is_some_and(|roll| roll.roll_deadline.is_some());
        let tenure = owner.tenure();
        let at = *self
            .kept_roll_at
            .get_or_insert_with(|| match aged && capped {
                true => now.saturating_add(kept_wait_us(tenure.shard().get(), tenure.get())),
                false => u64::MAX,
            });
        self.roll_due |= now >= at;
    }

    pub fn stopped_fills<'a, D: Disk, T: Datagrams<'a>>(
        &self,
        owner: &Owner<'_, 'a, '_, P, D, T>,
    ) -> Option<StoppedFills> {
        self.kept_roll_at.map(|at| StoppedFills {
            kept_units: owner.storage().kept_units(),
            rolls: at != u64::MAX,
        })
    }

    /// Takes planned requests sealed for this host under `key` as the owner's one request intake, each requested exit
    /// capped at `deadline`: an accepted transfer drains, publishes, certifies, withdraws and transfers the shard to
    /// the named standby, and an accepted restart drains to the roll's restart exit. A request drains only under a
    /// capture policy ([`Duties::capturing`]); without one it resumes `cut` before any drain stage. Duties built
    /// through both builders also roll at the tenure's bound under the cap [`Duties::rolling`] sets, and the two exits
    /// share the tenure's one ledger. A later call keeps that ledger and any running exit, and its cap applies to the
    /// requests accepted after it.
    pub fn requesting(mut self, key: RequestKey, deadline: Deadline) -> Self {
        self.set_requesting(key, deadline);
        self
    }

    /// [`Duties::requesting`] on duties that stay where their caller keeps them, so an unwind of this builder
    /// leaves the duties, and the lane they hold, with that caller.
    pub(in crate::host) fn set_requesting(&mut self, key: RequestKey, deadline: Deadline) {
        #[cfg(test)]
        super::tests::building(super::tests::Builder::Requesting);
        self.rolling
            .get_or_insert_with(|| Box::new(Roll::new()))
            .requests = Some((key, deadline));
    }

    /// Each planned same-host restart requires admission under the composition returned by `next.next_start()`.
    pub fn composing(mut self, next: Box<dyn Composes>) -> Self {
        self.set_composing(next);
        self
    }

    pub(in crate::host) fn set_composing(&mut self, next: Box<dyn Composes>) {
        self.composing = Some(next);
    }

    pub fn start_refused(&self) -> Option<StartRefusal> {
        self.start_refused
    }

    pub fn start_words(&self) -> Option<&str> {
        let worded = matches!(
            self.start_refused,
            Some(StartRefusal::File | StartRefusal::Replay)
        );
        self.start_words.as_deref().filter(|_| worded)
    }

    /// `start_changed` returns `true` when the refused start admission's stage or [`Duties::start_words`] differ
    /// from `told`, and then stores that stage and those words in `told`, or `None` with no refusal.
    pub fn start_changed(&self, told: &mut Option<(&'static str, Option<String>)>) -> bool {
        let stage = self.start_refused.map(|refusal| refusal.stage());
        let words = self.start_words();
        let same = match (told.as_ref(), stage) {
            (None, None) => true,
            (Some((held, with)), Some(stage)) => *held == stage && with.as_deref() == words,
            _ => false,
        };
        if !same {
            *told = stage.map(|stage| (stage, words.map(str::to_owned)));
        }
        !same
    }

    #[cfg(test)]
    pub(crate) fn shaped(&self) -> bool {
        self.shaped
    }

    #[cfg(test)]
    pub(crate) fn composes(&self) -> bool {
        self.composing.is_some()
    }

    #[cfg(test)]
    pub(crate) fn roll_least_us(&self) -> Option<u64> {
        let roll = self.rolling.as_deref()?;
        roll.roll_deadline.map(|_| roll.least_us)
    }

    #[cfg(test)]
    pub(crate) fn roll_spaced(&self) -> bool {
        (self.rolling.as_deref()).is_some_and(|roll| roll.spaced)
    }

    /// When `self.composing` is `None`, `admits` admits a planned same-host restart exactly when `record` names a
    /// standby.
    fn admits<'a, D: Disk, T: Datagrams<'a>>(
        &mut self,
        owner: &Owner<'_, 'a, '_, P, D, T>,
        record: Option<&ShardRecord>,
        count: &mut Option<MemberCount>,
        withdrawing: bool,
    ) -> Admission {
        let shaped = self.shaped;
        let Some(next) = self.composing.as_deref_mut() else {
            return match record.is_some_and(|record| record.standby.is_some()) {
                true => Admission::Admitted,
                false => Admission::Refused,
            };
        };
        let mut begun = false;
        self.polled = true;
        if record.is_some_and(|record| record.standby.is_none()) {
            let again = !withdrawing && !self.filed;
            let judged = crate::storage::contain(|| next.filed(again));
            self.asked = matches!(judged, Ok(Filed::Awaited));
            let refused = match judged {
                Ok(Filed::Admitted) => None,
                Ok(Filed::Awaited) => return Admission::Awaited,
                Ok(Filed::Refused(words)) => Some((StartRefusal::File, Some(words))),
                Err(_) => Some((StartRefusal::Unwound, None)),
            };
            self.filed = refused.is_none();
            if let Some((refusal, words)) = refused {
                (self.start_refused, self.start_words) = (Some(refusal), words);
                *count = None;
                return Admission::Refused;
            }
            self.start_words = None;
        }
        loop {
            let counted = match count
                .as_mut()
                .map(|count| (owner.count_members(count), *count))
            {
                Some((Counted::Whole { current }, count)) if current || !withdrawing => Some(count),
                Some((Counted::More, _)) if !withdrawing => return Admission::Counting,
                _ => None,
            };
            let admitted = match record {
                // `next_start` is the composition's code: an unwind inside it refuses the restart.
                Some(record) => crate::storage::contain(|| {
                    next.owner_charged(owner.start_bytes());
                    next.driver_granted(owner.granted_queue());
                    let start = NextStart {
                        shaped,
                        counted,
                        ..next.next_start()
                    };
                    let arena = start.storage.volume.block_roots != 0;
                    if CaptureRefusal::of_arena(arena).is_some() {
                        return Err(StartRefusal::SequenceArena);
                    }
                    if record.reach == Reach::Shared {
                        owner.admit_reserving(&start)?;
                    } else {
                        crate::failover::single_reach::admits(
                            record,
                            &start.bounds,
                            start.reservation,
                        )?;
                    }
                    owner.admit_restart(&start, record)
                })
                .unwrap_or(Err(StartRefusal::Unwound)),
                None => Err(StartRefusal::Unsized),
            };
            self.start_refused = admitted.err();
            return match admitted {
                Ok(()) => {
                    self.filed = false;
                    Admission::Admitted
                }
                Err(StartRefusal::Clock { waits: true, .. }) => Admission::Awaited,
                Err(StartRefusal::Uncounted { next_units }) if !withdrawing && !begun => {
                    (*count, begun) = (Some(MemberCount::over(next_units)), true);
                    continue;
                }
                Err(_) => {
                    (*count, self.filed) = (None, false);
                    Admission::Refused
                }
            };
        }
    }

    /// Which builders these duties were built through, in the order capture policy, roll cap, request intake and
    /// status link.
    #[cfg(test)]
    pub(crate) fn builders(&self) -> [bool; 4] {
        let roll = self.rolling.as_deref();
        [
            self.capture.is_some(),
            roll.is_some_and(|roll| roll.roll_deadline.is_some()),
            roll.is_some_and(|roll| roll.requests.is_some()),
            self.linking.is_some(),
        ]
    }

    /// Decodes and admits, in delivery order, each request the inbox delivered this turn, for duties built through
    /// [`Duties::requesting`]. An accepted request records its receipt on the owner's exit tracker and waits for a
    /// view submitted after now. A request that fails its tag or fields changes nothing, and neither does one the
    /// ledger would accept whose receipt gets no reading of `clock`; every other binding changes
    /// only the ledger's sequence high-water mark, as [`Ledger::admit`] states.
    pub(super) fn intake<'a, D: Disk, T: Datagrams<'a>>(
        &mut self,
        owner: &mut Owner<'_, 'a, '_, P, D, T>,
        now: u64,
        clock: &mut dyn FnMut() -> TurnTime,
    ) {
        let mut delivered = std::mem::take(&mut self.delivered);
        for bytes in delivered.drain(..) {
            self.admit_request(owner, &bytes, now, clock);
        }
        self.delivered = delivered;
    }

    /// Delivers `bytes` as the inbox delivers a request to duties built through [`Duties::requesting`].
    #[cfg(test)]
    pub(super) fn deliver(&mut self, bytes: &[u8]) {
        if let Some(request) = crate::host::link::Request::new(bytes) {
            self.delivered.push(request);
        }
    }

    fn admit_request<'a, D: Disk, T: Datagrams<'a>>(
        &mut self,
        owner: &mut Owner<'_, 'a, '_, P, D, T>,
        bytes: &crate::host::link::Request,
        now: u64,
        clock: &mut dyn FnMut() -> TurnTime,
    ) {
        let Some((key, _)) = self.rolling.as_ref().and_then(|roll| roll.requests) else {
            return;
        };
        let addressed = owner.tenure().target().owner;
        let Ok(request) = crate::failover::planned::decode(bytes.as_bytes(), addressed, &key)
        else {
            return;
        };
        let state = owner.authority_report().state;
        let Some(roll) = self.rolling.as_mut() else {
            return;
        };
        let ledger = roll
            .ledger
            .get_or_insert_with(|| Ledger::new(owner.tenure()));
        // STEP-READING: the request's deadline counts from this reading, its receipt, which comes ahead of the
        // ledger's commit. An answer of the clock that is no reading dates no receipt: the ledger and the tracker
        // stand as they stood, and the request is not received. A request that the ledger refuses reads no clock.
        let received_us = match ledger.class(&request, state) {
            Binding::Accept => {
                let Some(received_us) = clock().reading() else {
                    return;
                };
                Some(received_us)
            }
            _ => None,
        };
        let binding = ledger.admit(&request, state);
        #[cfg(test)]
        super::transfer_tests::bound(binding);
        let Some((_, cap)) = roll.requests.filter(|_| binding == Binding::Accept) else {
            return;
        };
        // The class ahead of the commit is the binding, so an acceptance holds its receipt.
        let Some(received_us) = received_us else {
            return;
        };
        owner.exit_received(request.request().operation);
        roll.accepted = Some((request, received_us, self.views, cap));
        self.view_at = self.view_at.min(now);
    }

    /// Adopts the transfer job's completion: an acknowledged transfer's committed record reaches the owner's views, a
    /// refused or unknown outcome sets a reread due, and a client alarm ends the incarnation.
    pub(super) fn transfer_done<'a, D: Disk, T: Datagrams<'a>>(
        &mut self,
        owner: &mut Owner<'_, 'a, '_, P, D, T>,
        transferred: Result<crate::storage::store::Transferred, StoreError>,
        now: u64,
    ) -> Option<Exit> {
        let outcome = match transferred {
            #[cfg(test)]
            Ok(_)
                if super::transfer_tests::planted(
                    super::transfer_tests::Plant::EmitAfterTransfer,
                ) =>
            {
                Transferred::Acknowledged
            }
            // A receipt that settles no outstanding transfer of this tenure proves no commit the owner can adopt: the
            // reread after it decides between the exit and the one restart, as for an unknown outcome.
            Ok(transferred) => {
                match owner.transfer_committed(&transferred, self.records.holder.volume, now) {
                    true => Transferred::Acknowledged,
                    false => Transferred::Unknown,
                }
            }
            Err(StoreError::Unknown | StoreError::Throttled) => Transferred::Unknown,
            Err(
                StoreError::Refused(_)
                | StoreError::Stale(_)
                | StoreError::AttemptsExhausted
                | StoreError::Successor(_)
                | StoreError::Codec(_)
                | StoreError::Flip(_)
                | StoreError::Absent
                | StoreError::Unavailable,
            ) => Transferred::Refused,
            Err(
                StoreError::Log
                | StoreError::Regression(_)
                | StoreError::Namespace
                | StoreError::Withdrawn,
            ) => return Some(Exit::Rerun(Rerun::Withdrawn)),
        };
        owner.transfer_answered(outcome == Transferred::Refused);
        if let Some(roll) = self.rolling.as_mut() {
            roll.transferred = Some(outcome);
            if outcome != Transferred::Acknowledged {
                roll.reread_after = Some(self.views);
                self.view_at = self.view_at.min(now);
            }
        }
        None
    }

    /// Whether the withdrawn owner's transfer is submitted and its outcome has asked for no reread.
    pub(super) fn transfer_waits<'a, D: Disk, T: Datagrams<'a>>(
        &self,
        owner: &Owner<'_, 'a, '_, P, D, T>,
    ) -> bool {
        matches!(
            owner.transfer(),
            Some(crate::net::Handoff::Outstanding { .. })
        ) && (self.rolling.as_ref()).is_some_and(|roll| roll.reread_after.is_none())
    }

    /// The state of the running planned exit's machine.
    #[cfg(test)]
    pub(super) fn planned_state(&self) -> Option<PlannedState> {
        (self.rolling.as_ref())
            .and_then(|roll| roll.planned.as_ref())
            .map(Planned::state)
    }

    /// Whether a planned exit runs, a roll, a requested restart or a transfer, from the request's start or the roll's
    /// start. A roll or a requested restart runs to its withdrawal or its resume. A transfer runs to its resume before
    /// the withdrawal, or past the withdrawal through the wait for its outcome to [`Exit::Stopped`],
    /// [`Exit::Deposed`] or its one same-host restart; a withdrawn transfer grants no service. An accepted request
    /// whose machine has not started reads clear: one waiting for its first view, or a restart waiting for the open
    /// at `Opened`, an idle capture pass and a reconciled read.
    pub fn roll_active(&self) -> bool {
        self.rolling
            .as_ref()
            .is_some_and(|roll| roll.planned.is_some())
    }

    /// Whether an accepted restart has neither started its machine nor resumed. The capture starts no elective pass
    /// meanwhile (REQUEST-START).
    pub(super) fn restart_accepted(&self) -> bool {
        (self.rolling.as_ref())
            .and_then(|roll| roll.accepted.as_ref())
            .is_some_and(|(request, ..)| {
                ExitKind::from(request.request().kind) == ExitKind::Restart
            })
    }

    /// Whether a same-host restart runs, a roll or a requested restart: the planned exit the published status reads
    /// as `roll_active`. A transfer hands the shard to another host and reads clear.
    pub(super) fn restart_active(&self) -> bool {
        let kind = (self.rolling.as_ref())
            .and_then(|roll| roll.planned.as_ref())
            .map(Planned::kind);
        matches!(kind, Some(ExitKind::Restart | ExitKind::Roll { .. }))
    }

    pub(super) fn roll_sealed(&self) -> bool {
        let state = (self.rolling.as_ref())
            .and_then(|roll| roll.planned.as_ref())
            .map(Planned::state);
        matches!(state, Some(PlannedState::Sealed | PlannedState::Withdrawn))
    }

    pub(super) fn roll_starting<'a, D: Disk, T: Datagrams<'a>>(
        &self,
        owner: &Owner<'_, 'a, '_, P, D, T>,
        now: u64,
    ) -> bool {
        (self.rolling.as_deref()).is_some_and(|roll| {
            let waits = || {
                roll.kept.is_some()
                    && self.roll_starts(roll, owner, now.max(roll.start_at))
                    && (roll.viewed.as_ref()).is_some_and(|record| {
                        matches!(
                            self.stands_apart(owner, record, (false, roll.kept)),
                            Ok(true) | Err(CaptureError::Unavailable)
                        )
                    })
            };
            roll.planned.is_none()
                && roll.accepted.is_none()
                && (self.roll_starts(roll, owner, now) || waits())
        })
    }

    /// Whether the machine asked for a seal that the capture mutex has yet to admit.
    #[cfg(test)]
    pub(super) fn roll_seal_asked(&self) -> bool {
        (self.rolling.as_ref()).is_some_and(|roll| roll.seal)
    }

    /// Whether the due roll dropped a pass over `cut` and has neither started nor given way to a request.
    #[cfg(test)]
    pub(super) fn roll_waits_over(&self, cut: u64) -> bool {
        (self.rolling.as_ref()).is_some_and(|roll| {
            roll.kept == Some(cut) && roll.planned.is_none() && roll.accepted.is_none()
        })
    }

    /// Whether the roll holds an acknowledged certify that the machine has yet to take.
    #[cfg(test)]
    pub(super) fn roll_certify_held(&self) -> bool {
        (self.rolling.as_ref())
            .is_some_and(|roll| matches!(roll.certified, Some(Certified::Acknowledged { .. })))
    }

    #[cfg(test)]
    pub(super) fn roll_certifying(&self) -> bool {
        (self.rolling.as_ref()).is_some_and(|roll| roll.certifying.is_some())
    }

    /// Whether the roll asked for a capture start that has yet to run.
    pub(super) fn rolls_at_the_bound(&self) -> bool {
        self.roll_due && (self.rolling.as_ref()).is_some_and(|roll| roll.roll_deadline.is_some())
    }

    pub(super) fn roll_asks_start(&self) -> bool {
        (self.rolling.as_ref()).is_some_and(|roll| roll.capture == Some(Asked::Start))
    }

    pub(super) fn exit_presses(&self) -> bool {
        (self.rolling.as_ref()).is_some_and(|roll| {
            let bound = self.roll_due && roll.roll_deadline.is_some();
            roll.planned.is_some() || roll.accepted.is_some() || roll.capture.is_some() || bound
        })
    }

    /// Records that the planned start began the pass of `counter`.
    pub(super) fn roll_pass(&mut self, counter: u32) {
        if let Some(roll) =
            (self.rolling.as_mut()).filter(|roll| roll.capture == Some(Asked::Start))
        {
            roll.capture = Some(Asked::Pass(counter));
        }
    }

    /// Hands `result` to the roll when it ends the pass the roll asked for: the planned start's refusal for `None`,
    /// the end of the pass of `counter` otherwise.
    pub(super) fn planned_pass(&mut self, counter: Option<u32>, result: Published) {
        let asked = counter.map_or(Asked::Start, Asked::Pass);
        if let Some(roll) = (self.rolling.as_mut()).filter(|roll| roll.capture == Some(asked)) {
            roll.capture = None;
            roll.published = Some(result);
        }
    }

    /// Adopts a certify's completion: the set returns, a committed read replaces the duties' read, and the outcome
    /// reaches the machine when the current attempt submitted the certify. The caller owes the log the certified
    /// end that read holds ([`Duties::owe`]), whatever attempt submitted the certify.
    pub(super) fn roll_certified(
        &mut self,
        possible: PossiblyNamed,
        certified: Result<Read<ShardRecord>, WriteRefused>,
    ) {
        (self.writing, self.stepping) = (false, false);
        let mut committed = None;
        let input = match certified {
            Ok(read) => {
                let floor = checkpoint::settled_floor(&possible, read.value());
                let record = *read.value();
                committed = Some(read.clone());
                self.read = Some(read);
                Certified::Acknowledged { record, floor }
            }
            Err(WriteRefused::Store(_)) => {
                self.read = None;
                Certified::Store
            }
            Err(_) => Certified::Refused,
        };
        self.returned(possible);
        if let Some(roll) = self.rolling.as_mut() {
            let current = roll.planned.is_some().then_some(roll.attempt);
            if roll.certifying.take().is_some_and(|at| Some(at) == current) {
                roll.certified = Some(input);
                roll.certified_read = committed;
            }
        }
    }

    pub(super) fn roll<'a, D: Disk, T: Datagrams<'a>>(
        &mut self,
        owner: &mut Owner<'_, 'a, '_, P, D, T>,
        now: u64,
        clock: &mut dyn FnMut() -> TurnTime,
    ) -> Option<Exit> {
        let roll = self.rolling.as_ref()?;
        let starting = roll.planned.is_none();
        // Most turns end here: with no machine and no accepted request, the turn reads the roll in place and moves it
        // only to start a bound roll.
        if starting && roll.accepted.is_none() && !self.roll_starts(roll, owner, now) {
            // The judgment asked for stands while its roll waits for its retry time alone.
            let waits = (self.asked || self.filed)
                && now < roll.start_at
                && self.roll_starts(roll, owner, roll.start_at);
            let publishes = !(self.roll_unpublished || self.open_again);
            let running = self.running_pass();
            let drops = publishes
                && roll.dropping.is_none_or(|counter| Some(counter) == running)
                && self.rolls_at_the_bound()
                && self.unpublished_pass()
                && (roll.viewed.as_ref()).is_some_and(|record| {
                    self.roll_ready(roll, record, owner, now)
                        && self.stands_apart(owner, record, (false, roll.kept)) == Ok(true)
                });
            if !waits {
                self.unfile();
            }
            if drops {
                self.capture
                    .as_mut()
                    .expect("a pass runs under a capture policy")
                    .dropped = true;
                if let Some(roll) = self.rolling.as_mut() {
                    roll.dropping = running;
                    roll.kept = roll.viewed.as_ref().map(|record| record.cut);
                }
            }
            return None;
        }
        let mut roll = self.rolling.take()?;
        self.polled = false;
        let exit = match starting {
            true => self.roll_start(&mut roll, owner, now, clock),
            false => self.roll_turn(&mut roll, owner, now, clock),
        };
        self.rolling = Some(roll);
        if !self.polled {
            self.unfile();
        }
        exit
    }

    /// Drops the judgment of the next start's configuration file that an admission awaits or holds, on a turn
    /// of the roll that neither asked for an admission nor waited for its retry time alone. The roll's next
    /// admission then asks for a fresh read, so a judgment from before a gap in the asking admits no start.
    fn unfile(&mut self) {
        if !(self.asked || self.filed) {
            return;
        }
        (self.asked, self.filed) = (false, false);
        if let Some(next) = self.composing.as_deref_mut() {
            // `unasked` is the composition's code: an unwind inside it leaves the duties' own state dropped.
            let _ = crate::storage::contain(|| next.unasked());
        }
    }

    /// Whether a roll starts this turn (ROLL-START). The tests run in this order and the first that fails ends the
    /// check: a roll cap ([`Duties::rolling`]), `roll_due` and a viewed shard record that names the tenure, the
    /// open's age (`aged`), the composition of the next start (`composed`), the volume record read,
    /// the duties' read reconciled with the view ([`Duties::reconciled`]), the retry time `now >= roll.start_at`,
    /// the room in `E` and `g`, the attempt left behind the roll (`spared`), the open at `Opened`,
    /// the authority's serving state, the record's suffixes, and the idle pass. A record that names a standby passes `aged` and
    /// `composed`.
    pub(super) fn roll_starts<'a, D: Disk, T: Datagrams<'a>>(
        &self,
        roll: &Roll,
        owner: &Owner<'_, 'a, '_, P, D, T>,
        now: u64,
    ) -> bool {
        let bound = roll.roll_deadline.is_some();
        let Some(record) = roll.viewed.as_ref().filter(|_| bound && self.roll_due) else {
            return false;
        };
        self.roll_ready(roll, record, owner, now)
            && (self.capture.as_ref()).is_some_and(|capture| matches!(capture.pass, Pass::Idle))
    }

    fn roll_ready<'a, D: Disk, T: Datagrams<'a>>(
        &self,
        roll: &Roll,
        record: &ShardRecord,
        owner: &Owner<'_, 'a, '_, P, D, T>,
        now: u64,
    ) -> bool {
        let standby = record.standby.is_some();
        let aged = standby
            || (self.open_from).is_some_and(|from| now >= from.saturating_add(roll.least_us))
            || (roll.spaced && owner.storage().write_failed());
        let composed = standby || self.composing.is_some();
        let spared = record.attempts.saturating_add(2) <= ATTEMPTS_MAX;
        let suffixes = || {
            let session = owner.tenure().get();
            (holds(record, session) || self.cut_at_handoff(record, session)) != self.unopened(owner)
        };
        aged && composed
            && roll.volume_read
            && self.reconciled(record)
            && now >= roll.start_at
            && restart::exhausted(record).is_ok()
            && spared
            && self.open == Open::Opened
            && owner.authority_state() == State::Serving
            && suffixes()
    }

    /// Whether the duties' read names the checkpoint and cut of `record`, the view a bound roll starts from, with no
    /// Confirm owed to settle the set. The machine saves the view's cut and its certify writes over the duties' read,
    /// so a roll started this way certifies the cut it saved. The versions may differ: a suffix step advances the
    /// read's version and ancestry and keeps its checkpoint and cut.
    fn reconciled(&self, record: &ShardRecord) -> bool {
        let named = (self.read.as_ref()).is_some_and(|read| {
            let read = read.value();
            (read.checkpoint, read.cut) == (record.checkpoint, record.cut)
        });
        named && self.settling.is_none()
    }

    /// Whether an accepted restart may stop fills over `record`, the latest view (REQUEST-START): the open stands at
    /// `Opened`, the capture pass is idle, and the duties' read is reconciled with `record`
    /// ([`Duties::reconciled`]). `reconciled` reads the settling Confirm of an opened tenure alone; before `Opened`
    /// the open's own Confirm or Open is owed over the read it holds.
    fn drains_from(&self, record: &ShardRecord) -> bool {
        self.open == Open::Opened
            && (self.capture.as_ref()).is_some_and(|capture| matches!(capture.pass, Pass::Idle))
            && self.reconciled(record)
    }

    fn running_pass(&self) -> Option<u32> {
        match self.capture.as_ref()?.pass {
            Pass::Walking { counter, .. }
            | Pass::Walked { counter, .. }
            | Pass::Encoding { counter }
            | Pass::Writing { counter, .. }
            | Pass::Proving { counter, .. }
            | Pass::Publishing { counter } => Some(counter),
            Pass::Idle | Pass::Finishing { .. } => None,
        }
    }

    /// Whether the tenure's capture can still publish and certify: a capture policy whose starts stay open
    /// (`start_at` below `u64::MAX`) over an open that has not stopped.
    fn capture_runs(&self) -> bool {
        (self.capture.as_ref()).is_some_and(|capture| capture.start_at != u64::MAX)
            && self.open != Open::Stopped
    }

    /// Whether the tenure's log has stayed closed since its open, with each predecessor suffix the duties' read
    /// holds certified to the end the warm load established: the open settled closed on a refused reservation, which
    /// follows the predecessor certifies, and no Publish has run the open again.
    fn unopened<'a, D: Disk, T: Datagrams<'a>>(&self, owner: &Owner<'_, 'a, '_, P, D, T>) -> bool {
        let held = || self.read.as_ref().zip(owner.certified());
        self.open_again && held().is_some_and(|(read, ends)| ends.owed(read.value()).is_empty())
    }

    fn cut_at_handoff(&self, record: &ShardRecord, session: u64) -> bool {
        self.due.is_some_and(|due| due.handoff)
            && !self.open_again
            && record.checkpoint.is_some()
            && (self.read.as_ref()).is_some_and(|read| !holds(read.value(), session))
    }

    /// Whether a pass runs whose Publish is unsubmitted.
    fn unpublished_pass(&self) -> bool {
        (self.capture.as_ref()).is_some_and(|capture| {
            matches!(
                capture.pass,
                Pass::Walking { .. }
                    | Pass::Walked { .. }
                    | Pass::Encoding { .. }
                    | Pass::Writing { .. }
                    | Pass::Proving { .. }
            )
        })
    }

    /// When `self.open` is `Open::Opened` and `unpublished_pass()` holds, `drop_for_exit` requests a drop if
    /// [`stands_apart`](Self::stands_apart) accepts `record`. It returns `Ok(true)` exactly when it requests the
    /// drop.
    ///
    /// # Errors
    ///
    /// As [`stands_apart`](Self::stands_apart).
    fn drop_for_exit<'a, D: Disk, T: Datagrams<'a>>(
        &mut self,
        owner: &Owner<'_, 'a, '_, P, D, T>,
        record: &ShardRecord,
        (again, kept): (bool, Option<u64>),
    ) -> Result<bool, CaptureError> {
        if self.open != Open::Opened || !self.unpublished_pass() {
            return Ok(false);
        }
        let stands = self.stands_apart(owner, record, (again, kept))?;
        if stands {
            self.capture
                .as_mut()
                .expect("a pass runs under a capture policy")
                .dropped = true;
        }
        Ok(stands)
    }

    /// Whether `record` names a checkpoint of this tenure, the duties' read is reconciled with `record`, and the
    /// log's head stands within the exit's reach of the record's cut. The reach is half the delta region. With
    /// `again` set and a projected capture pass, the reach is the larger of that half and twice the half less the
    /// capture's `lets` (REQUEST-AGAIN). For the cut in `kept`, the reach is twice the half less the smaller of a
    /// quarter of the region and the capture's `lets`.
    ///
    /// An exit that encounters a slow, unpublished pass also uses the wider reach.
    ///
    /// A checkpoint from another tenure qualifies when `kept == Some(record.cut)`,
    /// `record.ancestry.as_slice().len() < MAX_CHAIN`, and `self.reconciled(record)` holds.
    ///
    /// # Errors
    ///
    /// `stands_apart` propagates errors from `with_suffix_counted`.
    pub(super) fn stands_apart<'a, D: Disk, T: Datagrams<'a>>(
        &self,
        owner: &Owner<'_, 'a, '_, P, D, T>,
        record: &ShardRecord,
        from: (bool, Option<u64>),
    ) -> Result<bool, CaptureError> {
        let read = self.reach_of(owner, record, from)?;
        Ok(read.is_some_and(|(blocks, most)| blocks <= most))
    }

    fn reach_of<'a, D: Disk, T: Datagrams<'a>>(
        &self,
        owner: &Owner<'_, 'a, '_, P, D, T>,
        record: &ShardRecord,
        (again, kept): (bool, Option<u64>),
    ) -> Result<Option<(u64, u64)>, CaptureError> {
        let (session, cut) = (owner.tenure().get(), record.cut);
        let kept = kept == Some(cut);
        let loaded = kept && record.ancestry.as_slice().len() < MAX_CHAIN;
        let stands = (record.checkpoint).is_some_and(|named| named.session == session || loaded);
        if !stands || !self.reconciled(record) {
            return Ok(None);
        }
        // A newly initialized capture has `lets == 0` and uses the same reach as an absent capture.
        let capture = self.capture.as_ref();
        let met = capture
            .is_some_and(|capture| capture.slow && (capture.apart || self.unpublished_pass()));
        (owner.storage()).with_suffix_counted(|log| {
            let head = log.head();
            let half = log.exit_reach();
            let most = match kept {
                true => half / 2,
                false => half,
            };
            let lets = capture.map_or(0, |capture| capture.lets(head));
            let room = match (again || kept || met) && lets > 0 {
                true => lets.min(most),
                false => most,
            };
            let reach = half.saturating_mul(2).saturating_sub(room);
            Some((head.saturating_sub(cut), reach))
        })
    }

    fn publication_stands<'a, D: Disk, T: Datagrams<'a>>(
        &self,
        owner: &Owner<'_, 'a, '_, P, D, T>,
        record: &ShardRecord,
        (again, kept): (bool, Option<u64>),
    ) -> Result<bool, CaptureError> {
        if self.running_pass().is_some() {
            return Ok(false);
        }
        self.stands_apart(owner, record, (again, kept))
    }

    fn outlasts<'a, D: Disk, T: Datagrams<'a>>(
        &mut self,
        owner: &Owner<'_, 'a, '_, P, D, T>,
        record: &ShardRecord,
        from: (bool, Option<u64>),
        left_us: u64,
    ) -> Result<bool, CaptureError> {
        let took_us = (self.capture.as_ref()).map_or(0, |capture| capture.took_us);
        if took_us < left_us {
            return Ok(false);
        }
        let Some((blocks, reach)) = self.reach_of(owner, record, from)? else {
            return Ok(false);
        };
        self.start_refused = Some(StartRefusal::Replay);
        self.start_words = Some(format!(
            "the journal stands {blocks} blocks above the checkpoint and a restart leaves its next start at most {reach}; \
             the checkpoint pass that starts now takes about {} s: send the restart again behind it",
            took_us.div_ceil(1_000_000)
        ));
        Ok(true)
    }

    /// Starts the machine of an accepted request from a view submitted after its acceptance: a restart's on the
    /// first turn that also finds the open at `Opened`, the capture pass idle and
    /// the duties' read reconciled with the latest view. With no accepted request, starts the roll over the record
    /// of the latest view; [`Duties::roll_starts`] held this turn.
    #[inline(never)]
    fn roll_start<'a, D: Disk, T: Datagrams<'a>>(
        &mut self,
        roll: &mut Roll,
        owner: &mut Owner<'_, 'a, '_, P, D, T>,
        now: u64,
        clock: &mut dyn FnMut() -> TurnTime,
    ) -> Option<Exit> {
        if let Some((request, received_us, views, cap)) = roll.accepted {
            // The capped deadline runs from the receipt under the cap in force at the acceptance, so a request whose
            // first view comes late, or a restart that waits past it, resumes before any drain stage, whatever cap a
            // later builder call sets. STEP-READING: the deadline is judged on the clock at this step, on a
            // reading and on the value of an answer that is none alike, since a passed deadline ends a wait.
            let deadline_us = cap.of(Some(request.request().deadline_us));
            let restarts = ExitKind::from(request.request().kind) == ExitKind::Restart;
            let time = clock();
            let read = time.value();
            let waited_us = read.saturating_sub(received_us);
            if waited_us >= deadline_us {
                (roll.accepted, roll.kept) = (None, None);
                if restarts {
                    // STEP-READING: REQUEST-AGAIN counts from the reading that judged the deadline passed.
                    roll.again_until = Some(read.saturating_add(AGAIN_US));
                }
                return self.perform(roll, Step::Resume(Resume::Deadline), owner, now);
            }
            // An answer of the clock that is no reading starts no act: the request stands accepted as it stood.
            time.reading()?;
            let again = restarts && roll.again_until.is_some_and(|until| received_us < until);
            let seen = (roll.seen).filter(|(_, view)| roll.volume_read && *view > views);
            let (record, _) = seen?;
            // The request leaves `roll.accepted` and consumes an attempt when its machine starts or it resumes.
            let started = |roll: &mut Roll| {
                (roll.accepted, roll.viewed, roll.kept) = (None, None, None);
                #[cfg(test)]
                super::roll_tests::started(ExitKind::from(request.request().kind));
                roll.attempt += 1;
            };
            let session = owner.tenure();
            // The ledger admitted the request for this tenure, so the machine's own tenure check passes; a refusal
            // resumes before any drain stage.
            let Ok(mut planned) = Planned::requested(&request, session, received_us, cap) else {
                started(roll);
                return self.perform(roll, Step::Resume(Resume::Store), owner, now);
            };
            let step = match planned.step(Input::Limits(limits_read(roll, owner))) {
                Step::Wait => planned.step(Input::Record(record)),
                step => step,
            };
            // For an unenrolled transfer target, `Resume::Target` uses the `StopFills` checks:
            let step = match step {
                Step::Resume(Resume::Target) if transfers(&planned) && !roll.standby_enrolled => {
                    Step::StopFills
                }
                step => step,
            };
            let step = match step {
                // A request drains only under a capture that can still publish: with no policy, a capture that
                // refuses every later start, or an open that stopped, its Publish or its certify never runs.
                Step::StopFills if !self.capture_runs() => Step::Resume(Resume::Cut),
                // A transfer drains only toward a target the same view shows enrolled on the active volume.
                Step::StopFills if transfers(&planned) && !roll.standby_enrolled => {
                    Step::Resume(Resume::Standby)
                }
                Step::StopFills => {
                    let writes = owner.tenure_writes();
                    self.roll_due |= writes == Writes::Strayed && transfers(&planned);
                    match planned.step(Input::Writes(writes)) {
                        Step::Wait => Step::StopFills,
                        strayed => strayed,
                    }
                }
                step => step,
            };
            // A restart can stop fills when the open stands at `Opened`, the capture pass is idle and the duties'
            // read reconciles with `record`; until then the request stays accepted with its attempt count unchanged.
            if step == Step::StopFills && !transfers(&planned) && !self.drains_from(&record) {
                let late = waited_us >= Deadline::waits(deadline_us);
                let kept = late.then_some(record.cut).or(roll.kept);
                if self.drop_for_exit(owner, &record, (again, kept)) == Ok(true) {
                    roll.kept = Some(record.cut);
                }
                return None;
            }
            let mut step = match step {
                Step::StopFills if !transfers(&planned) => {
                    if now < roll.ask_at {
                        self.polled = true;
                        return None;
                    }
                    match self.admits(owner, Some(&record), &mut roll.count, false) {
                        Admission::Admitted => step,
                        // The request stays accepted and keeps its attempt count while it awaits another
                        // admission check.
                        Admission::Awaited => {
                            roll.ask_at = now.saturating_add(AWAIT_US);
                            return None;
                        }
                        Admission::Counting => return None,
                        Admission::Refused => Step::Resume(Resume::Store),
                    }
                }
                step => step,
            };
            if transfers(&planned) {
                roll.count = None;
            }
            if step == Step::StopFills {
                if transfers(&planned) {
                    match self.drop_for_exit(owner, &record, (false, roll.kept)) {
                        Ok(true) => {
                            roll.kept = Some(record.cut);
                            return None;
                        }
                        Err(CaptureError::Unavailable) => return None,
                        Ok(false) | Err(_) => {}
                    }
                }
                let own = match transfers(&planned) {
                    true => None,
                    false => self.own_cut(owner).map(|(_, cut)| cut),
                };
                let kept = roll.kept.or(own);
                match self.publication_stands(owner, &record, (again, kept)) {
                    Ok(true) => planned = planned.standing(),
                    Ok(false) if kept.is_some() && !transfers(&planned) => {
                        let left_us = deadline_us - waited_us;
                        match self.outlasts(owner, &record, (again, kept), left_us) {
                            Ok(true) => {
                                // STEP-READING: the reading that judged the time left stamps REQUEST-AGAIN.
                                roll.again_until = Some(read.saturating_add(AGAIN_US));
                                step = Step::Resume(Resume::Deadline);
                            }
                            Err(CaptureError::Unavailable) => return None,
                            Ok(false) | Err(_) => {}
                        }
                    }
                    Err(CaptureError::Unavailable) => return None,
                    Ok(false) | Err(_) => {}
                }
            }
            started(roll);
            roll.planned = Some(planned);
            return self.perform(roll, step, owner, now);
        }
        // A bound roll registers with the tenure's one ledger when it starts.
        let deadline = roll.roll_deadline?;
        let publish = !self.roll_unpublished && !self.open_again;
        let stands = match (publish, roll.viewed.as_ref()) {
            (true, Some(record)) => self.publication_stands(owner, record, (false, roll.kept)),
            _ => Ok(false),
        };
        let publish = match stands {
            Err(CaptureError::Unavailable) => return None,
            stands => publish && !stands.unwrap_or(false),
        };
        let retry_us = match self.admits(owner, roll.viewed.as_ref(), &mut roll.count, false) {
            Admission::Admitted => None,
            Admission::Awaited => Some(AWAIT_US),
            Admission::Counting => Some(0),
            Admission::Refused => {
                roll.kept = None;
                Some(self.periods.view_us)
            }
        };
        if let Some(retry_us) = retry_us {
            roll.start_at = now.saturating_add(retry_us);
            return None;
        }
        // STEP-READING: the roll's cap counts from this reading, its start, which comes ahead of the ledger. An
        // answer of the clock that is no reading starts no roll: the ledger, the attempt count and the viewed
        // record stand as they stood.
        let start = clock().reading()?;
        let ledger = roll
            .ledger
            .get_or_insert_with(|| Ledger::new(owner.tenure()));
        if !ledger.start_roll() {
            return None;
        }
        let record = roll.viewed.take()?;
        #[cfg(test)]
        super::roll_tests::started(crate::failover::planned::ExitKind::Roll { publish });
        roll.attempt += 1;
        (roll.dropping, roll.kept) = (None, None);
        let mut planned = Planned::roll(publish, owner.tenure(), start, deadline);
        let step = planned.step(Input::Record(record));
        roll.planned = Some(planned);
        self.perform(roll, step, owner, now)
    }

    #[inline(never)]
    fn roll_turn<'a, D: Disk, T: Datagrams<'a>>(
        &mut self,
        roll: &mut Roll,
        owner: &mut Owner<'_, 'a, '_, P, D, T>,
        now: u64,
        clock: &mut dyn FnMut() -> TurnTime,
    ) -> Option<Exit> {
        if let Some(exit) = self.withdrawn_turn(roll, owner, now) {
            return exit;
        }
        // Each input is read after the steps the earlier inputs returned took effect, so the coverage and the suffix
        // position follow a stop of mutations or a seal of this turn.
        let mut observed = false;
        let mut writes = Writes::Open;
        let counted = match roll.count.as_mut().map(|count| owner.count_members(count)) {
            None | Some(Counted::Whole { current: true }) => true,
            Some(Counted::Whole { current: false }) => {
                roll.count = roll.count.map(|count| MemberCount::over(count.units()));
                false
            }
            Some(Counted::More) => false,
            Some(Counted::Ended) => {
                roll.count = None;
                true
            }
        };
        // STEP-READING: the machine's time for this turn, on which it judges the exit's deadline. An answer of the
        // clock that is no reading ends a wait and starts no act: where its value has reached the deadline it is
        // the machine's one input of this turn, which resumes `deadline`, and short of it the machine takes none.
        let time = clock();
        let read = time.value();
        let passed = (roll.planned.as_ref()).is_some_and(|planned| read >= planned.deadline_at());
        let inputs = match time.reading() {
            Some(_) => 9,
            None if passed => 1,
            None => return None,
        };
        let restarts =
            (roll.planned.as_ref()).is_some_and(|planned| planned.kind() == ExitKind::Restart);
        for at in 0..inputs {
            let sealed = (roll.planned.as_ref())
                .is_some_and(|planned| planned.state() == PlannedState::Sealed);
            let input = match at {
                // While `planned.skips_capture()` holds, the next clock reading takes the exit out of stage 1.
                0 if (roll.planned.as_ref()).is_some_and(|planned| {
                    planned.skips_capture() && read < planned.deadline_at()
                }) && results_owed(owner) =>
                {
                    None
                }
                0 => Some(Input::Clock(read)),
                1 => Some(Input::Coverage {
                    acknowledgeable: owner.held_invalidations() > 0
                        && owner.draining() != Some(DrainStage::Mutations),
                }),
                2 if roll.planned.as_ref().is_some_and(transfers) => {
                    Some(Input::Limits(limits_read(roll, owner)))
                }
                2 => None,
                3 => roll.viewed.take().map(Input::Record),
                4 if sealed => {
                    let seal = roll.seal;
                    let position = owner.storage().with_suffix_counted(|log| {
                        if seal {
                            log.seal();
                        }
                        Position {
                            pending: !log.idle(),
                            durable: log.durable(),
                            head: log.head(),
                        }
                    });
                    observed = position.is_ok();
                    roll.seal &= !observed;
                    #[cfg(test)]
                    if super::roll_tests::planted(super::roll_tests::Plant::SealDroppedWhenBusy) {
                        roll.seal = false;
                    }
                    position.ok().map(Input::Suffix)
                }
                4 => None,
                5 if sealed && self.unopened(owner) => {
                    observed = true;
                    Some(Input::Unopened)
                }
                5 => None,
                6 if publish_waits(roll) && results_owed(owner) => None,
                6 => roll.published.take().map(Input::Published),
                7 => {
                    writes = owner.tenure_writes();
                    self.roll_due |=
                        writes == Writes::Strayed && roll.planned.as_ref().is_some_and(transfers);
                    Some(Input::Writes(writes))
                }
                // A transfer whose latest view shows its target unenrolled resumes before the acknowledged certify can
                // withdraw the tenure; the lane's enrollment read stays the guard for an end no view showed.
                _ if matches!(roll.certified, Some(Certified::Acknowledged { .. }))
                    && roll.volume_read
                    && !roll.standby_enrolled
                    && roll.planned.as_ref().is_some_and(transfers) =>
                {
                    roll.certified = None;
                    let step = Step::Resume(Resume::Standby);
                    if let Some(exit) = self.perform(roll, step, owner, now) {
                        return Some(exit);
                    }
                    None
                }
                _ => {
                    let waits =
                        writes == Writes::Open && roll.planned.as_ref().is_some_and(transfers);
                    let ready = roll.volume_read && observed && counted && !waits;
                    #[cfg(test)]
                    let ready = ready
                        && !(super::roll_tests::planted(super::roll_tests::Plant::SealedGate)
                            && owner.put_results_queued());
                    let held = matches!(roll.certified, Some(Certified::Acknowledged { .. }));
                    (ready || !held)
                        .then(|| roll.certified.take())
                        .flatten()
                        .map(Input::Certified)
                }
            };
            let (Some(input), Some(planned)) = (input, roll.planned.as_mut()) else {
                continue;
            };
            let step = match planned.step(input) {
                // When the latest view lacks an enrolled pair for the standby's live attach, the roll redirects
                // `Resume::Target` to `Resume::Standby`.
                Step::Resume(Resume::Target) if !roll.standby_enrolled => {
                    Step::Resume(Resume::Standby)
                }
                step => step,
            };
            if restarts && step == Step::Resume(Resume::Deadline) {
                // STEP-READING: REQUEST-AGAIN counts from the reading that judged the deadline passed.
                roll.again_until = Some(read.saturating_add(AGAIN_US));
            }
            if let Some(exit) = self.perform(roll, step, owner, now) {
                return Some(exit);
            }
            // `planned.step(Input::Published)` can return `Step::StopMutations` after the turn's `Input::Unopened`
            // slot. If `self.unopened()` holds, the machine takes `Input::Unopened` in this turn, before the next
            // `Input::Clock`.
            #[cfg(test)]
            let step = match super::roll_tests::planted(super::roll_tests::Plant::UnopenedAtItsSlot)
            {
                true => Step::Wait,
                false => step,
            };
            if step == Step::StopMutations
                && self.unopened(owner)
                && let Some(planned) = roll.planned.as_mut()
            {
                observed = true;
                let step = planned.step(Input::Unopened);
                if let Some(exit) = self.perform(roll, step, owner, now) {
                    return Some(exit);
                }
            }
        }
        self.submit_certify(roll, owner);
        None
    }

    fn perform<'a, D: Disk, T: Datagrams<'a>>(
        &mut self,
        roll: &mut Roll,
        step: Step,
        owner: &mut Owner<'_, 'a, '_, P, D, T>,
        now: u64,
    ) -> Option<Exit> {
        match step {
            Step::Wait => {}
            Step::Exit => {
                let transferred = (roll.planned.as_ref())
                    .is_some_and(|planned| planned.state() == PlannedState::Transferred);
                if !transferred {
                    owner.transfer_settled();
                }
                roll.planned = None;
                return Some(if transferred {
                    Exit::Stopped
                } else {
                    Exit::Deposed
                });
            }
            Step::Withdraw(Then::Transfer { target }) => {
                #[cfg(test)]
                if super::transfer_tests::planted(super::transfer_tests::Plant::MutationsAfterSeal)
                {
                    owner.resume(crate::failover::report::Resume::Cut);
                    return None;
                }
                return self.withdraw_for_transfer(roll, owner, target, now);
            }
            Step::StopFills => owner.drain(DrainStage::Fills, now),
            Step::Capture => {
                roll.capture = Some(self.running_pass().map_or(Asked::Start, Asked::Pass));
            }
            Step::StopMutations => {
                owner.drain(DrainStage::Mutations, now);
                self.page_next.clear();
            }
            Step::Seal => roll.seal = true,
            Step::Certify { end } => roll.certify = Some(end),
            // The certify job confirms a record that holds no suffix of the tenure's session.
            Step::Confirm => roll.certify = Some(0),
            Step::Withdraw(Then::Restart) | Step::Restart(_) => {
                if step == Step::Withdraw(Then::Restart) {
                    let read = roll.certified_read.as_ref().or(self.read.as_ref());
                    let record = read.map(|read| *read.value());
                    if self.admits(owner, record.as_ref(), &mut roll.count, true)
                        != Admission::Admitted
                    {
                        return self.perform(roll, Step::Resume(Resume::Store), owner, now);
                    }
                }
                let reason = match step {
                    Step::Restart(reason) => reason,
                    _ => crate::failover::report::Restart::Planned,
                };
                #[cfg(test)]
                super::transfer_tests::boundary();
                #[cfg(test)]
                if let Some(cause) = super::transfer_tests::withdrawn_first() {
                    owner.authority_event(Event::Withdraw(cause), now);
                }
                let withdrawn = withdraw_planned(owner, now);
                // An earlier cause's withdrawal keeps the exit the tracker observed for it.
                if withdrawn.is_ok() {
                    owner.exit_restarting(reason);
                }
                owner.transfer_settled();
                roll.planned = None;
                return match withdrawn {
                    Ok(()) => Some(Exit::Rerun(Rerun::Planned)),
                    Err(exit) => exit,
                };
            }
            Step::Resume(reason) => {
                #[cfg(test)]
                {
                    use super::roll_tests::{Plant, planted};
                    if reason == Resume::Deadline && planted(Plant::DeadlineWithdraws) {
                        let withdraw = Step::Withdraw(Then::Restart);
                        return self.perform(roll, withdraw, owner, now);
                    }
                }
                #[cfg(test)]
                super::roll_tests::resumed(reason);
                owner.resume(reason);
                (self.page_quiet, self.filed) = (None, false);
                #[cfg(test)]
                if super::roll_tests::planted(super::roll_tests::Plant::ResumeEndsSessions) {
                    owner.end_sessions();
                }
                let mut ledger = roll.ledger.take();
                if let Some(ledger) = ledger.as_mut() {
                    match ledger.running() {
                        Some(operation) => ledger.resumed(operation),
                        None => ledger.roll_resumed(),
                    }
                }
                // The step whose reading judged a restart's deadline passed has stamped REQUEST-AGAIN from it
                // (STEP-READING): the window stands as the roll holds it, and `start_at` is due on the sample.
                *roll = Roll {
                    roll_deadline: roll.roll_deadline,
                    least_us: roll.least_us,
                    spaced: roll.spaced,
                    start_at: now.saturating_add(self.periods.view_us),
                    attempt: roll.attempt,
                    certifying: roll.certifying,
                    volume_read: roll.volume_read,
                    standby_enrolled: roll.standby_enrolled,
                    stated: roll.stated,
                    seen: roll.seen,
                    requests: roll.requests,
                    ledger,
                    again_until: roll.again_until,
                    ..Roll::new()
                };
            }
        }
        None
    }

    /// The transfer's withdrawal: the authority withdraws for `Cause::Planned`, the owner closes, and the same turn
    /// submits the transfer job over the read the current attempt's acknowledged certify committed, whatever later
    /// views read. A tenure that an earlier cause withdrew takes the exit that cause names. With no certified read,
    /// no gate or a refused submit no write was issued, and the tenure ends in its one same-host restart.
    fn withdraw_for_transfer<'a, D: Disk, T: Datagrams<'a>>(
        &mut self,
        roll: &mut Roll,
        owner: &mut Owner<'_, 'a, '_, P, D, T>,
        target: crate::failover::records::Host,
        now: u64,
    ) -> Option<Exit> {
        let own = own_limits(owner);
        #[cfg(test)]
        super::transfer_tests::boundary();
        let serving = false;
        #[cfg(test)]
        let serving = serving
            || super::transfer_tests::planted(super::transfer_tests::Plant::EmitAfterTransfer);
        #[cfg(test)]
        if let Some(cause) = super::transfer_tests::withdrawn_first() {
            owner.authority_event(Event::Withdraw(cause), now);
        }
        if !serving {
            if let Err(exit) = withdraw_planned(owner, now) {
                roll.planned = None;
                return exit;
            }
            owner.close(now);
        }
        // No write was issued: the withdrawn tenure ends in its one same-host restart.
        let unissued = |roll: &mut Roll, owner: &mut Owner<'_, 'a, '_, P, D, T>| {
            roll.planned = None;
            owner.exit_restarting(crate::failover::report::Restart::TransferRefused);
            Some(Exit::Rerun(Rerun::Planned))
        };
        let job = match (roll.certified_read.take(), self.standby.take()) {
            (Some(read), Some(gate)) => Job::Transfer {
                gate,
                read,
                outgoing: Outgoing::of(owner.tenure()),
                target,
                own,
            },
            (_, gate) => {
                self.standby = gate;
                return unissued(roll, owner);
            }
        };
        #[cfg(test)]
        if super::transfer_tests::holds_transfer() {
            self.lane.inline_mut().hold();
        }
        let submitted = self.lane.submit(job);
        if let Err(job) = submitted {
            if let Job::Transfer { gate, .. } = *job {
                self.standby = Some(gate);
            }
            return unissued(roll, owner);
        }
        let recorded = owner.transfer_submitted(target);
        debug_assert!(
            recorded || serving,
            "the withdrawn tenure records its one submitted transfer"
        );
        None
    }

    /// A withdrawn transfer's turn: the adopted outcome, then the shard record of a view sent after a refused or
    /// unknown outcome, reach the machine; `None` while the machine is not withdrawn.
    fn withdrawn_turn<'a, D: Disk, T: Datagrams<'a>>(
        &mut self,
        roll: &mut Roll,
        owner: &mut Owner<'_, 'a, '_, P, D, T>,
        now: u64,
    ) -> Option<Option<Exit>> {
        let withdrawn = (roll.planned.as_ref()).is_some_and(|planned| {
            planned.state() == PlannedState::Withdrawn
                && matches!(planned.kind(), ExitKind::Transfer { .. })
        });
        if !withdrawn {
            return None;
        }
        #[cfg(test)]
        if super::transfer_tests::planted(super::transfer_tests::Plant::EmitAfterTransfer)
            && roll.transferred.is_some()
            && roll.emitting < 40
        {
            roll.emitting += 1;
            return Some(None);
        }
        #[cfg(test)]
        if super::transfer_tests::planted(super::transfer_tests::Plant::MutationsAfterSeal)
            && owner.transfer().is_none()
        {
            roll.emitting += 1;
            let target = match roll.planned.as_ref().map(Planned::kind) {
                Some(ExitKind::Transfer { target }) if roll.emitting > 40 => target,
                _ => return Some(None),
            };
            return Some(self.withdraw_for_transfer(roll, owner, target, now));
        }
        let reread = roll.reread_after.and_then(|views| {
            (roll.seen)
                .filter(|(_, view)| *view > views)
                .map(|(record, _)| record)
        });
        let inputs = [
            roll.transferred.take().map(Input::Transfer),
            reread.map(Input::Record),
        ];
        for input in inputs.into_iter().flatten() {
            let Some(planned) = roll.planned.as_mut() else {
                break;
            };
            let step = planned.step(input);
            if let Some(exit) = self.perform(roll, step, owner, now) {
                return Some(Some(exit));
            }
        }
        Some(None)
    }

    fn submit_certify<'a, D: Disk, T: Datagrams<'a>>(
        &mut self,
        roll: &mut Roll,
        owner: &Owner<'_, 'a, '_, P, D, T>,
    ) {
        let Some(end) = roll.certify else {
            return;
        };
        let free = self.lane.outstanding() == 0 && self.set_here();
        let read = match &self.read {
            Some(read) if self.open == Open::Opened && free && !super::closed_to_writes(owner) => {
                read.clone()
            }
            _ => return,
        };
        let tenure = owner.tenure();
        let job = Job::Certify {
            possible: self.take_set(),
            read,
            own: tenure.target(),
            session: tenure.get(),
            end,
            holds: super::again_holds(self.periods.view_us),
        };
        (roll.certify, roll.certifying) = (None, Some(roll.attempt));
        (self.writing, self.stepping) = (true, true);
        self.lane
            .submit(job)
            .expect("the duties hold one shard-record job outstanding");
    }
}

/// Whether `planned` transfers the shard to another host.
fn transfers(planned: &Planned) -> bool {
    matches!(planned.kind(), ExitKind::Transfer { .. })
}

/// `None` where the latest complete view read no stated pair of the standby, or the owner's storage is not live or
/// holds no block-write encoding.
fn limits_read<'a, P: Platform, D: Disk, T: Datagrams<'a>>(
    roll: &Roll,
    owner: &Owner<'_, 'a, '_, P, D, T>,
) -> Option<Limits> {
    let (host, stated) = roll.stated?;
    let own = own_limits(owner)?;
    Some(Limits { own, host, stated })
}

fn own_limits<'a, P: Platform, D: Disk, T: Datagrams<'a>>(
    owner: &Owner<'_, 'a, '_, P, D, T>,
) -> Option<crate::failover::records::StatedLimits> {
    let storage = owner.storage();
    storage.stated_limits(storage.block_write()?)
}

/// Withdraws the authority for `Cause::Planned`. `Err` carries the exit [`serve::ended`] names when an earlier cause
/// withdrew the tenure or a flip request stands.
fn withdraw_planned<'a, P: Platform, D: Disk, T: Datagrams<'a>>(
    owner: &mut Owner<'_, 'a, '_, P, D, T>,
    now: u64,
) -> Result<(), Option<Exit>> {
    owner.authority_event(Event::Withdraw(Cause::Planned), now);
    let report = owner.authority_report();
    let planned = report.state == State::Withdrawn
        && report.withdrawal == Some(Cause::Planned)
        && report.flip.is_none();
    match planned {
        true => Ok(()),
        false => Err(serve::ended(owner)),
    }
}

/// Whether the roll holds a capture's Publish outcome that would stop mutations, which RESULT-BEFORE-WITHDRAWAL holds
/// back from the machine while a first PUT RESULT waits.
fn publish_waits(roll: &Roll) -> bool {
    #[cfg(test)]
    if super::roll_tests::planted(super::roll_tests::Plant::PublishOutcomesHeld) {
        return roll.published.is_some();
    }
    (roll.planned.as_ref().zip(roll.published.as_ref()))
        .is_some_and(|(planned, published)| planned.publish_stops_mutations(published))
}

/// RESULT-BEFORE-WITHDRAWAL's reading: whether a published fill's first PUT RESULT waits in the reply rings.
fn results_owed<'a, P: Platform, D: Disk, T: Datagrams<'a>>(
    owner: &Owner<'_, 'a, '_, P, D, T>,
) -> bool {
    #[cfg(test)]
    {
        use super::roll_tests::{Plant, planted};
        if planted(Plant::ResultsUnwaited) || planted(Plant::SealedGate) {
            return false;
        }
    }
    owner.put_results_queued() || owner.fills_unrecorded()
}

fn holds(record: &ShardRecord, session: u64) -> bool {
    (record.ancestry.as_slice().iter()).any(|suffix| suffix.session == session)
}
