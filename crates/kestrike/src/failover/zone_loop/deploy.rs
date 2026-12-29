//! [`ZoneLoop::actuate`] calls `ZoneLoop::deploy` once, after its planned steps, with the survey it carries out; the
//! phase evaluates the `failover::rollout` gate over that survey and hands each admitted action to its owner host as
//! one sealed [`PlannedRequest`] through the [`RequestSink`].
//!
//! - ONE-REQUEST: `Deploy::send` seals the request under the owner host's request key from the reconciler
//!   projection, binds it to the `(shard, g, E)` the gate admitted, and delivers it to that host alone, so the
//!   outgoing owner is a transfer request's sole recipient.
//! - UNKNOWN-DELIVERY: a delivery error or timeout leaves the action and its slot in the gate. `Deploy::resend`
//!   names the action again once the resend interval has passed since that delivery, with the record still at the
//!   admitted tenure and no entry of the owner's report for the action's shard naming the operation; `Deploy::send`
//!   then delivers the same operation under a new sequence. Transport acceptance still permits `Deploy::resend`
//!   to repeat that operation. When [`Gate::resumed`] returns `true` for `action.id`, `Deploy::resend`
//!   suppresses further copies of the operation. The gate's
//!   tick sets an unset `begun_us` of an unverified action admitted on an earlier tick to `observation.now_us`
//!   when the gate is rebuilt and both `halt` and `hold(observation)` are `None`.
//!   After its preliminary checks pass, [`Gate::deliverable`] sets an unset `begun_us` before it calls `delivers`.
//!   `open_deploy` requires a bound that allows a resend tick when the first copy leaves on the tick after admission.
//!   Past the bound the gate halts `ProgressUnverified` with the action and its slot kept.
//!   `Resume` proceeds once the owner's report verifies the action.
//!   `Abandon` ends an action whose copy reached no owner.
//! - CANCEL: `ZoneLoop::deploy` sends `cancel` of an action of [`Gate::abandoned`] to its host when `Deploy::resend` permits.
//!   `ZoneLoop::deploy` sends cancellation requests with a 1-microsecond deadline.
//! - LOGGED-FIRST: the admission tick returns the action in [`ZoneLoop::deployed`]; its first copy leaves on a
//!   later tick. The caller logs every admitted action before its next [`ZoneLoop::actuate`], so a successor that
//!   rebuilds from the log counts every request in transit as in flight.
//!   A logged row that repeats a row the gate holds changes nothing, so the log may keep a verified restart.
//! - DELIVERABLE: every send, a first copy, a resend and a rebuilt row's first send alike, waits until
//!   [`Gate::deliverable`] holds for its action on the tick's view, so a request reaches its owner only under the
//!   standby, headroom, exclusion, halt and hold evidence a fresh admission needs. A copy already in transit stays
//!   outside the phase's reach.
//! - SEQUENCE: request `n` of a phase opened at `started_s` carries `Sequence::of(started_s, n)`. `open_deploy`
//!   refuses a `started_s` at or below the open phase's, so a reopened phase of one loop sends above every earlier
//!   sequence of that loop; a caller that starts a new loop passes a `started_s` above every earlier loop's.
//!   `ZoneLoop::command` refuses a command whose order carries a `started_s` above the open phase's `started_s`.
//! - TRANSFER-HOLDS-RECORDS: `held` names each shard whose unreleased transfer's record still names the outgoing
//!   owner at the admitted tenure. `ZoneLoop::survey` hands those shards to the plan, which gives each no
//!   reservation, designation, release or attach start and charges its start to none of the tick's admission
//!   budgets (TRANSFER-HOLD in `zone_loop::plan`). `withhold` applies the gate's APART rule to the survey's
//!   designations. It reads a host in flight by each form [`Gate::flight`] counts: the host holds an unreleased
//!   action, reports an exit in progress or an active roll, appears in [`Gate::host_moves`], or holds a slot of the
//!   installed wave
//!   ([`Gate::slotted`]). It drops a designation for a shard whose owner host is in flight when the designated host
//!   is in flight too or is the target of another owner's unreleased transfer. A designation for an owner that reads
//!   lost goes ahead, so a fresh takeover's designation does. When a shard's owner is lost and its named standby is
//!   absent, lost, or holds a live attach of the active volume with no enrolled pair, `need_of` returns
//!   [`Need::Fresh`] and `held` leaves the shard out, so the fresh takeover's steps go ahead while the action
//!   stays in flight.
//! - HOLD-DUE: the plan latches a replacing shard's correlated hold as a `Replace` step of the tick whose survey
//!   read the shard `Replacing` with no blocker (`plan::hold_due`), and the phase runs after that step over the
//!   same survey. `ZoneLoop::gate_view` gives such a shard [`Blocker::CorrelatedHold`], so the gate halts
//!   [`Reason::ReplacementHeld`] on the tick the hold comes due, as it does on the tick a loss with no receipt reads
//!   held, and that tick's phase admits and sends nothing. The view reads the survey's evidence of the hold, not
//!   the latch's write.
//! - OWNER-HOLD: the survey names one blocker a shard, and `Zone::assess` answers these ahead of the owner's hold,
//!   in this order: a retirement request, a volume state, the `SelfSuspect` or `QuorumUnreachable` of
//!   QUORUM-PREMISE on a `Protected` shard, `StandbyUnknown`, `MoveBound`, `OwnerNotReady`, the device hold of
//!   another attached
//!   host (DEVICE-HOLD-GUARD), and an enrollment blocker. While the owner's attach is live, a survey that finds no
//!   slot for an owed mark reports `AttachClosed` with `closed` `EntryCap` on the `Protected` row. `AttachClosed`
//!   takes precedence over the owner's hold and the standby's `SelfSuspect`. The gate reads a transfer by its target's
//!   report and a restart by a fresh report of its host, so the view's blocker is its one reading of a held restart
//!   of a transfer's outgoing owner. The phase therefore gives a shard on which the gate can watch an action this
//!   tick ([`Gate::watchable`]) and whose records show the owner's hold (`plan::owner_hold`: a
//!   HELD-RESTART-MATCH, or the owner entry's recorded-holder or device hold) that hold as its blocker
//!   (`name_owner_holds`), ahead of every label of the survey but the correlated hold, and the gate halts
//!   [`Reason::RestartRefused`] for a watched action of that shard whatever other label the survey named it. A
//!   HELD-RESTART-MATCH needs an owner that reads live. The owner's entry comes from the last report the loop holds
//!   for the owner, whatever that host reads, so under `OwnerNotReady` and under QUORUM-PREMISE, where the owner
//!   reads other than live, the hold is the recorded-holder or device hold that host reported last.
//!   `plan::owner_hold` reads `ShardRecords::unsent`, the owner's restart held on an unsent bump, as `RestartHeld`.
//!   The loop takes `ShardRecords::unsent` from the last report it holds for the owner.
//!   For a watched transfer, the gate uses the view's blocker to detect the owner's unsent hold.
//! - WATCHED-SHARDS: the gate answers one way whether the view names the owner's hold on every shard or on the
//!   shards of [`Gate::watchable`] alone, every other shard carrying the survey's blocker. It reads the three
//!   labels of an owner's hold on the shard of a watched action alone (`Gate::halt_input`). The other label it
//!   reads from a blocker is the correlated hold, on every shard, and the survey names that one only beside the
//!   state `ReplacementHeld`, which the gate reads by itself. A `Handoff` that the tick admits is watched from its
//!   admission and needs no reading of its own: the gate admits it only for a shard the survey reads `Protected`
//!   whose owner the view lists with a fresh report. The view lists no retired host, and any other host with a
//!   fresh report does not read lost, so QUORUM-PREMISE does not hold for the shard, and its `Protected` row names
//!   the owner's hold itself, ahead of the standby's label (`Zone::protected_blocker`).
//!   The gate refuses a `Handoff` of a shard whose owner reports an unsent hold (`Reason::OwnerNotServing`).
//! - PASS-SHARE: `ZoneLoop::gate_view` builds the cheaper of WATCHED-SHARDS' two views. A shard the gate can watch
//!   costs two searches behind the view's pass, of the gate's facts and of the view, where the pass itself reads an
//!   owner's hold at one read a shard. While the gate holds at most a sixty-fourth of the view's shards in rows,
//!   rounded up, the pass reads no owner's hold, `name_owner_holds` searches for each shard of [`Gate::watchable`], and
//!   every other shard carries the survey's blocker. Above that share the pass reads the owner's hold of every
//!   shard and no step follows it, so the tick makes one pass of the view. The gate's rows bound the shards it can
//!   watch, and the view reads their number in place of a count of the set.
//! - SERVED: `open_deploy` opens the deploy phase only when `ZoneConfig::controller` is [`Controller::Serves`]. A loop
//!   under [`Controller::Serves`] reads every host as under a move (`Moves::Unknown`) from [`ZoneLoop::new`] until
//!   its open phase's gate has rebuilt from the controller's record (`ZoneLoop::moving`). A host the controller
//!   moves outside the gate therefore gains a new role or a replacement's flip only from a loop that has taken the
//!   controller's standing moves, and a successor in a new process waits for the controller's standing moves. A
//!   loop under [`Controller::Absent`] reads the known empty set of moves until an `open_deploy` reaches it. That
//!   open is refused `Unserved` and latches the loop: its phase stays closed, and it reads `Moves::Unknown` for the
//!   rest of its life, blocking new host roles and replacement flips.
//!   Roles granted by a loop under [`Controller::Absent`] before the refused open remain valid.
//!   A successor in a new process under that configuration reads the known empty set until `open_deploy` reaches it.
//!   A zone therefore leaves [`Controller::Serves`] only while the controller's record holds no standing move.
//! - PREDECESSOR: `Predecessor::Read` means the caller read the preceding gate after its last deploy phase, or
//!   the opened phase is the zone's first. With `Predecessor::Unread`, a first open halts the opened gate
//!   ([`Gate::presume`]). After rebuild, `ZoneLoop::moving` reports the hosts holding moves even while the gate
//!   is halted.
//!   `ZoneLoop::handover` returns `None` for a closed phase and for an open phase whose gate awaits its first
//!   successful rebuild. `ZoneLoop::rebuilt` returns `None` for the closed phase and `Some(false)` for the open phase.
//!   For the open phase, the caller opens the successor with `Predecessor::Unread`, which carries a halt latched by
//!   [`Gate::presume`], and passes the caller's last record to the successor's rebuild.
//!   A reopen takes its gate from [`Gate::succeeding`], which keeps the halt of the open phase's gate.
//! - DESIGNATING: `designating` counts every `Replace` step that can attach, name or flip
//!   its replacement on the step's host this tick, and the gate holds `Enrolling` on a tick with a designation.
//!   A hostless step counts as none: its attach request, naming and flip act on the plan's host alone
//!   (PLANNED-HOST in `zone_loop::replace`). A hosted step counts unless `plan::inert` holds on the survey's
//!   records of its shard: another spare supersedes the replacement, whose step raises `Spare`, or the
//!   replacement's record reads `Retired` or `Deleted`, whose step attaches, names and flips nothing, whether it
//!   raises `Foreign` or goes to the abandon of that volume (ABANDON-ENTRY and ABANDON-OWED in
//!   `zone_loop::replace`). A hosted step counts where
//!   the survey lacks its shard's records; a created volume whose record the survey lacks reads short of retired.
//!   A hosted step also counts as none where the survey's records stop it ahead of its attach, naming and flip:
//!   its receipt names a generation past the shard record's next (`plan::next_generation`),
//!   `plan::complete_loss` refuses the survey's judgement under the configured loss run, or `replace::admits`
//!   refuses the step's host on the survey's view. Every other hosted step counts, also one that the history of
//!   its replacement's record or the step's own reads stop.
//! - READ-ONLY: the phase reads the survey and the reports through shared borrows, and the request it hands to the
//!   sink is its one effect.

use std::collections::{BTreeMap, BTreeSet};
use std::num::NonZeroU32;

use crate::failover::planned::{Kind, PlannedRequest, Sequence, encode};
use crate::failover::reconcile::StandbyGate;
use crate::failover::records::{Host, Reach, VolumeId};
use crate::failover::report::{HostReport, VolumeEntry};
use crate::failover::rollout::grade::{
    admitted_entries, ended_exit, ended_in_progress, in_progress, target, transfer_entries,
};
use crate::failover::rollout::{
    Action, ActionKind, Bounds, Command, Gate, GateReading, Handover, HostFact, Inputs, MoveId,
    Observation as View, Order, Reason, RebuildError, ShardFact, State, TickOutcome,
    cancel_identity,
};
use crate::failover::standbys::Need;
use crate::failover::zone_loop::ZoneLoop;
use crate::failover::zone_loop::actuate::{Budget, records};
use crate::failover::zone_loop::config::{Controller, ZoneBounds};
use crate::failover::zone_loop::directory::{DirectoryState, MAX_HOSTS};
use crate::failover::zone_loop::evidence::{HostEvidence, loss_run};
use crate::failover::zone_loop::observe::{Exit, Observation, ZoneView, debtor};
use crate::failover::zone_loop::plan::{
    Moves, Plan, Step, Survey, admitted, created, displaced, evidenced, inert, need_of,
    next_generation, owner_hold, pending,
};
use crate::failover::zone_loop::replace::admits;
use crate::failover::zone_loop::sources::{Delivery, RequestSink};
use crate::failover::zone_loop::status::{Blocker, ShardState};
use crate::net::ownership::Shard;
use crate::storage::store::{Alarm, Store, WatermarkLog};

pub const COMMANDS_MAX: usize = 64;

#[derive(Debug)]
pub struct Deploy {
    gate: Gate,
    started_s: u32,
    counter: u32,
    deadline_us: NonZeroU32,
    resend_us: u64,
    commands: Vec<Command>,
    sent: BTreeMap<[u8; 16], u64>,
    last: Option<(TickOutcome, GateReading)>,
    first_s: u32,
}

/// Why [`ZoneLoop::open_deploy`] left the deploy phase as it stood: an open phase stays open under its gate, and a
/// closed phase stays closed.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum OpenRefusal {
    /// The loop's validated configuration reads [`Controller::Absent`], so the loop holds no phase and the refusal
    /// leaves it closed. The refusal latches the loop: from it on the loop reads every host as under a move (SERVED).
    Unserved,
    /// `started_s` is at or below the open phase's.
    Stale,
    /// The resend interval, rounded up to the loop's tick, plus two ticks less one microsecond exceeds the gate's
    /// progress bound.
    RetryWindow,
    /// The loop requires `bounds.authorization_us()` to exceed `config.tick_us`.
    Life,
    /// The open phase's gate holds a latched halt, and [`Gate::fits`] rejects the new bounds for the state retained
    /// across a reopen.
    Unfit(Reason),
    /// A queued `Handoff`, `Start` or `Rollback` blocks reopening while the open phase's gate is unhalted.
    Queued,
}

/// The caller's reading of the preceding gate (PREDECESSOR).
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Predecessor {
    /// The caller read the preceding gate after its last deploy phase, or the opened phase is the zone's first.
    /// `Read` requires the caller of a successor to pass the [`ZoneLoop::handover`] record of that reading to
    /// [`ZoneLoop::rebuild_deploy`].
    /// The pair (`None` from [`ZoneLoop::handover`], `Some(false)` from [`ZoneLoop::rebuilt`]) identifies a gate that
    /// awaits its first successful rebuild. The caller passes `Unread` for the successor of that gate.
    Read,
    /// With `Unread`, a first open latches `Reason::Halted` on the opened gate.
    Unread,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum CommandRefusal {
    Closed,
    Full,
    /// A `Start` or `Rollback` whose release lists more colors than [`MAX_HOSTS`] or more format sets than one per
    /// zone host plus the target.
    Oversized,
    /// `ZoneLoop::command` returns `Ahead` when a command's order carries a `started_s` above the open phase's.
    Ahead {
        order_started_s: u32,
        phase_started_s: u32,
    },
}

impl Deploy {
    pub fn gate(&self) -> &Gate {
        &self.gate
    }

    /// The count of actions the phase holds a delivery result for, one per unreleased action it sent.
    #[cfg(test)]
    pub(crate) fn tracked(&self) -> usize {
        self.sent.len()
    }

    #[cfg(test)]
    pub(crate) fn started_s(&self) -> u32 {
        self.started_s
    }

    fn send(
        &mut self,
        action: &Action,
        deadline_us: NonZeroU32,
        view: &ZoneView,
        sink: &mut impl RequestSink,
    ) -> Option<Delivery> {
        let (shard, generation, attempts) = action.shard;
        let key = view.directory.keys().request(action.host)?;
        let next = self.counter.checked_add(1)?;
        self.counter = next;
        let request = PlannedRequest {
            kind: match action.kind {
                ActionKind::Restart { .. } => Kind::Restart,
                ActionKind::Transfer { target } => Kind::Transfer { target },
            },
            operation: action.id,
            sequence: Sequence::of(self.started_s, next),
            shard,
            generation,
            attempts,
            owner: action.host,
            deadline_us,
        };
        // An attempt counts as sent from ahead of the sink's call, so one whose answer an unwind takes is no
        // first copy that a later `Resume` renews.
        self.gate.sent(action.id);
        let delivery = sink.deliver(action.host, &encode(&request, &key));
        #[cfg(test)]
        if delivery == Delivery::Unknown
            && super::tests::deploy::planted(super::tests::deploy::Plant::TimeoutFreesSlot)
        {
            self.commands.push(Command::Abandon { id: action.id });
        }
        Some(delivery)
    }

    fn resend(&self, action: &Action, view: &ZoneView, now_us: u64) -> bool {
        let sent = self.sent.get(&action.id.bytes());
        let due = sent.is_none_or(|&at_us| now_us.saturating_sub(at_us) >= self.resend_us);
        if !due || self.gate.resumed(action.id) {
            return false;
        }
        let (shard, generation, attempts) = action.shard;
        let standing = records(view, shard).is_some_and(|records| {
            let record = &records.record;
            record.generation == generation
                && record.attempts == attempts
                && record.owner == action.host
        });
        if !standing {
            return false;
        }
        !answered(view, action)
    }
}

fn answered(view: &ZoneView, action: &Action) -> bool {
    let report = (view.hosts.iter())
        .find(|host| host.entry.host == action.host)
        .and_then(|host| host.report.as_deref());
    report.is_some_and(|report| {
        let own = admitted_entries(report, action).filter_map(|entry| entry.exit);
        let ended = (report.entries.iter())
            .filter(|entry| entry.shard == action.shard.0)
            .filter_map(|entry| ended_exit(entry, action).map(|ended| ended.exit));
        let mut exits = own.chain(ended);
        exits.any(|exit| exit.operation == action.id)
    })
}

/// Whether the owner's report shows the transfer's request not taken: the owner's host reads live, `HostView::read`
/// is true for it on this tick, and the report holds an entry of the shard on `active` at the admitted tenure with
/// no exit of the action in progress. The final entry of an incarnation that ended held ([`VolumeEntry::held_shape`])
/// is left out, whichever session its tenure names: its incarnation is held and serves nothing, so it shows
/// nothing of an exit of the action. A report that holds no other entry of the shard there reads as a report that
/// holds none.
fn idle(view: &ZoneView, action: &Action, active: VolumeId) -> bool {
    let owner = (view.hosts.iter()).find(|host| host.entry.host == action.host);
    let read = owner.filter(|host| host.verdict == HostEvidence::Live && host.read);
    let Some(report) = read.and_then(|host| host.report.as_deref()) else {
        return false;
    };
    let record = |shard| records(view, shard).map(|records| &records.record);
    let exits = |entry: &VolumeEntry| {
        let present = in_progress(entry, action.host, record);
        let exits = [present, ended_in_progress(entry, action)];
        exits
            .iter()
            .flatten()
            .any(|exit| exit.operation == action.id)
    };
    let own = |entry: &&VolumeEntry| entry.held_shape().is_none();
    let mut entries = transfer_entries(report, action, Some(active))
        .filter(own)
        .peekable();
    entries.peek().is_some() && !entries.any(exits)
}

impl<S: Store, L: WatermarkLog> ZoneLoop<S, L> {
    /// The gate admits only after [`ZoneLoop::rebuild_deploy`] takes the controller's action log and standing moves.
    /// When a phase reopens over an unhalted gate, the controller's record supplies all its moves
    /// ([`Gate::rebuild`]).
    /// A phase that reopens over a latched halt keeps the earlier gate in its rebuild wait, with its halt, its
    /// wave, its rows, its recorded owners and its members ([`Gate::succeeding`]): the rebuild of that phase
    /// takes the log and the moves.
    /// [`Gate::rebuild`] uses the earlier gate supplied by `Handover` only when `self.seeded` is `None`.
    ///
    /// A deploy controller in another crate can name each call of a zone's first phase and of a tick, and its
    /// caller hands it the [`StandbyGate`]. The tick's admissions and the record are one reading, which the
    /// controller stores ahead of the loop's next [`ZoneLoop::actuate`] (LOGGED-FIRST), and
    /// [`ZoneLoop::unreleased`] gives the actions that the gate still holds unverified:
    ///
    /// ```
    /// # use std::num::NonZeroU32;
    /// # use kestrike::failover::attachments::ControlPlane;
    /// # use kestrike::failover::loss::Provider;
    /// # use kestrike::failover::reconcile::StandbyGate;
    /// # use kestrike::failover::rollout::{Action, Authorization, Bounds, Command, Handover, Order, Release};
    /// # use kestrike::failover::zone_loop::ZoneLoop;
    /// # use kestrike::failover::zone_loop::deploy::{OpenRefusal, Predecessor};
    /// # use kestrike::failover::zone_loop::directory::{Directory, ReconcilerProjection};
    /// # use kestrike::failover::zone_loop::sources::{
    /// #     Attacher, Elapsed, InstanceSource, ReportSource, RequestSink, Unreachable, VolumeSource,
    /// # };
    /// # use kestrike::storage::store::{Store, WatermarkLog};
    /// fn open<S: Store, L: WatermarkLog>(
    ///     zone: &mut ZoneLoop<S, L>,
    ///     gate: &StandbyGate,
    ///     (bounds, deadline_us, started_s): (Bounds, NonZeroU32, u32),
    ///     (release, authorization): (Release, Authorization),
    ///     now_us: u64,
    /// ) -> Result<(), OpenRefusal> {
    ///     zone.open_deploy(gate, bounds, deadline_us, started_s, Predecessor::Read)?;
    ///     // A zone's first gate takes no log, no standing move and no record.
    ///     let _rebuilt = zone.rebuild_deploy(Vec::new(), Vec::new(), Handover::default(), now_us);
    ///     let order = Order::of(started_s, 1);
    ///     let _queued = zone.command(Command::Start { release, authorization, order });
    ///     Ok(())
    /// }
    ///
    /// fn tick<S: Store, L: WatermarkLog>(
    ///     zone: &mut ZoneLoop<S, L>,
    ///     gate: &StandbyGate,
    ///     directory: Result<Directory<ReconcilerProjection>, Unreachable>,
    ///     sources: &mut (impl ReportSource + InstanceSource + VolumeSource),
    ///     effects: &mut (impl Attacher + ControlPlane + Provider + RequestSink),
    ///     clock: impl Elapsed,
    ///     now_us: u64,
    /// ) -> (Vec<Action>, Vec<Action>, Option<Handover>) {
    ///     let tick = zone.tick(directory, sources, now_us);
    ///     let _outcomes = zone.actuate(gate, &tick.survey, clock, effects);
    ///     let admitted = zone.deployed().map_or(Vec::new(), |outcome| outcome.admitted.clone());
    ///     (admitted, zone.unreleased().unwrap_or_default(), zone.handover())
    /// }
    /// ```
    ///
    /// No default build makes that gate (STANDBY-GATE in `failover::reconcile`):
    ///
    /// ```compile_fail,E0599
    /// # use kestrike::failover::reconcile::StandbyGate;
    /// let gate = StandbyGate::qualified();
    /// ```
    ///
    /// A reopened phase takes over the open phase's queued commands, so each command [`ZoneLoop::command`] accepted
    /// gets a decision. An accepted reopen withdraws the identity of the loop's latest survey (TICK-ORDER in
    /// `zone_loop::actuate`): that survey's plan read the earlier gate, so [`ZoneLoop::actuate`] refuses it
    /// `Superseded` and the new gate's phase runs on no survey taken ahead of the reopen. A first open replaces no
    /// gate and withdraws nothing, and neither does an open the loop refuses.
    ///
    /// # Errors
    ///
    /// [`OpenRefusal::Unserved`] when `ZoneConfig::controller` of the loop's validated configuration is
    /// [`Controller::Absent`], ahead of every other refusal: such a loop holds no phase, and it reads every host as
    /// under a move from that refusal on (SERVED).
    /// [`OpenRefusal::Stale`] when `started_s` is at or below the open phase's `started_s`, and
    /// [`OpenRefusal::RetryWindow`] when the resend interval (the larger of `deadline_us` and one report
    /// period plus one tick), rounded up to the loop's tick, plus two ticks less one microsecond exceeds the gate's
    /// progress bound.
    /// Each copy waits for [`Gate::deliverable`].
    /// [`OpenRefusal::Life`] when `bounds.authorization_us()` is at most the loop's tick.
    /// [`OpenRefusal::Unfit`] when the open phase's gate
    /// holds a latched halt and the state that the reopen keeps ([`Gate::succeeding`]) does not fit `bounds`
    /// ([`Gate::fits`]). [`OpenRefusal::Queued`] when the open phase's gate is unhalted and a `Handoff`, a `Start`
    /// or a `Rollback` waits in the queue. A refused open leaves the phase as it stood: a
    /// refused reopen keeps the open phase and its gate, and a refused first open leaves the phase closed.
    pub fn open_deploy(
        &mut self,
        _gate: &StandbyGate,
        bounds: Bounds,
        deadline_us: NonZeroU32,
        started_s: u32,
        predecessor: Predecessor,
    ) -> Result<(), OpenRefusal> {
        if self.bounds.config().controller == Controller::Absent {
            self.unserved = true;
            return Err(OpenRefusal::Unserved);
        }
        if (self.deploy.as_ref()).is_some_and(|deploy| started_s <= deploy.started_s) {
            return Err(OpenRefusal::Stale);
        }
        let config = self.bounds.config();
        let period_us = config.report_period_us.saturating_add(config.tick_us);
        let resend_us = u64::from(deadline_us.get()).max(period_us);
        let two_ticks_us = config.tick_us.saturating_mul(2);
        let entry_us = resend_us
            .checked_next_multiple_of(config.tick_us.max(1))
            .and_then(|interval_us| interval_us.checked_add(two_ticks_us))
            .map(|past_us| past_us.saturating_sub(1));
        if entry_us.is_none_or(|entry_us| entry_us > bounds.progress_us()) {
            return Err(OpenRefusal::RetryWindow);
        }
        if bounds.authorization_us() <= config.tick_us {
            return Err(OpenRefusal::Life);
        }
        if let Some(Err(reason)) = (self.deploy.as_ref()).map(|deploy| deploy.gate.fits(&bounds)) {
            return Err(OpenRefusal::Unfit(reason));
        }
        let decides = |command: &Command| {
            matches!(
                command,
                Command::Handoff { .. } | Command::Start { .. } | Command::Rollback { .. }
            )
        };
        let queued = (self.deploy.as_ref()).is_some_and(|deploy| {
            deploy.gate.halt().is_none() && deploy.commands.iter().any(decides)
        });
        if queued {
            return Err(OpenRefusal::Queued);
        }
        let first = self.deploy.is_none();
        let first_s = (self.deploy.as_ref()).map_or(started_s, |deploy| deploy.first_s);
        let (mut gate, commands) = match self.deploy.take() {
            Some(reopened) => {
                self.survey.revoke();
                (Gate::succeeding(bounds, &reopened.gate), reopened.commands)
            }
            None => (Gate::new(bounds), Vec::new()),
        };
        if first && predecessor == Predecessor::Unread {
            gate.presume(Order::of(started_s, 0));
        }
        self.deploy = Some(Deploy {
            gate,
            started_s,
            counter: 0,
            deadline_us,
            resend_us,
            commands,
            sent: BTreeMap::new(),
            last: None,
            first_s,
        });
        Ok(())
    }

    /// [`Gate::rebuild`] on the open phase's gate, over the controller's action log, its standing moves outside
    /// the gate, and the whole record of its last [`ZoneLoop::handover`] read.
    /// A controller that holds no such record passes `Handover::default()`; an `Option` of a record, as
    /// [`ZoneLoop::handover`] returns one, converts into a record in the crate's test builds alone.
    /// `None`
    /// while the phase is closed. A rebuild that succeeds withdraws the identity of the loop's latest survey
    /// (TICK-ORDER in `zone_loop::actuate`), whose plan read the gate's rows and moves as they stood
    /// before it, so [`ZoneLoop::actuate`] refuses that survey `Superseded` whether or not the rebuild changed the
    /// loop's reading of the moves. A rebuild that fails changes no row or move of the gate and withdraws no
    /// identity. On a gate that had rebuilt it turns the loop's reading of the moves to unknown
    /// ([`ZoneLoop::moving`]), so `actuate` refuses `Superseded` a survey taken under the known reading; on a gate
    /// that had not, the reading stands and the failure supersedes nothing.
    /// If the gate starts unseeded and `handed` is empty, a successful rebuild sets the gate's floor to `Order::of(first_s, 0)`.
    /// Across reopens, `first_s` retains the `started_s` value from the loop's first `open_deploy`.
    pub fn rebuild_deploy(
        &mut self,
        log: Vec<Action>,
        moves: Vec<(Host, MoveId)>,
        handed: impl Into<Handover>,
        now_us: u64,
    ) -> Option<Result<(), RebuildError>> {
        let deploy = self.deploy.as_mut()?;
        let handed = handed.into();
        let bare = !deploy.gate.seeded() && handed.is_empty();
        let rebuilt = deploy.gate.rebuild(log, moves, handed, now_us);
        if rebuilt.is_ok() {
            if bare {
                deploy.gate.floor(Order::of(deploy.first_s, 0));
            }
            self.survey.revoke();
        }
        Some(rebuilt)
    }

    /// The controller hands the phase gate's complete [`Gate::handover`] record to its successor. The controller
    /// keeps its last record on `None`, and `Some` replaces that record.
    /// `handover` returns `None` for a closed phase and for an open phase whose gate awaits its first successful
    /// rebuild. [`ZoneLoop::rebuilt`] returns `None` for the closed phase and `Some(false)` for the open phase. For
    /// the open phase, the controller opens the successor with [`Predecessor::Unread`], which carries a halt latched
    /// by [`Gate::presume`], and passes the controller's last record to the successor's rebuild.
    pub fn handover(&self) -> Option<Handover> {
        let seeded = (self.deploy.as_ref()).filter(|deploy| deploy.gate.seeded());
        seeded.map(|deploy| deploy.gate.handover())
    }

    /// `Some(false)` means the open phase's gate is waiting for its rebuild ([`Gate::rebuilt`]), `Some(true)` that
    /// it stands rebuilt, and `None` that the phase is closed.
    pub fn rebuilt(&self) -> Option<bool> {
        (self.deploy.as_ref()).map(|deploy| deploy.gate.rebuilt())
    }

    /// # Errors
    ///
    /// `command` returns [`CommandRefusal::Closed`] while the phase is closed, [`CommandRefusal::Full`] when
    /// [`COMMANDS_MAX`] commands wait for the next phase, and [`CommandRefusal::Oversized`] for a release past its
    /// table bounds. A queued release keeps no spare capacity, so the queue holds at most [`COMMANDS_MAX`] releases
    /// of bounded size.
    /// `command` returns [`CommandRefusal::Ahead`] when `command.order()` carries a `started_s` above the open phase's.
    pub fn command(&mut self, mut command: Command) -> Result<(), CommandRefusal> {
        let deploy = self.deploy.as_mut().ok_or(CommandRefusal::Closed)?;
        let phase_started_s = deploy.started_s;
        let sent = command.order().map(Order::started_s);
        if let Some(order_started_s) = sent.filter(|&sent| sent > phase_started_s) {
            return Err(CommandRefusal::Ahead {
                order_started_s,
                phase_started_s,
            });
        }
        if deploy.commands.len() >= COMMANDS_MAX {
            return Err(CommandRefusal::Full);
        }
        if let Command::Start { release, .. } | Command::Rollback { release, .. } = &mut command {
            if release.colors.len() > MAX_HOSTS || release.formats.len() > MAX_HOSTS + 1 {
                return Err(CommandRefusal::Oversized);
            }
            release.colors.shrink_to_fit();
            release.formats.shrink_to_fit();
        }
        deploy.commands.push(command);
        Ok(())
    }

    /// `deployed` returns the gate's outcome from the loop's last deploy phase, or, after a survey whose zone view
    /// failed, [`Gate::unobserved`]'s outcome with no decision while the queued commands still wait. A survey whose
    /// zone view read beside a failed census or store read publishes [`Gate::unobserved`]'s state in its status, and
    /// the deploy phase of that tick then ticks the gate under its store hold: it grades the actions, latches a halt,
    /// and decides each queued command, a `Handoff` as `Refused(Store)`.
    ///
    /// The caller reads the outcome after each [`ZoneLoop::actuate`], before the loop's next survey replaces it, and
    /// logs each action in the outcome's `admitted` field before the next [`ZoneLoop::actuate`], which sends the
    /// action's first copy once it is deliverable.
    pub fn deployed(&self) -> Option<&TickOutcome> {
        let (outcome, _) = self.deploy.as_ref()?.last.as_ref()?;
        Some(outcome)
    }

    /// `unreleased` returns the unreleased actions of the open phase's gate, oldest first, each under its logged
    /// admission time ([`Gate::logged`]).
    /// `unreleased` returns `None` while the phase is closed.
    /// A caller reads the set after a survey replaces a phase's outcome and before the next [`ZoneLoop::actuate`].
    /// A later deploy phase can verify an action, and a verified action leaves the set.
    /// The set holds each action that the replaced outcome admitted and that the gate holds unverified.
    pub fn unreleased(&self) -> Option<Vec<Action>> {
        let deploy = self.deploy.as_ref()?;
        Some(deploy.gate.logged())
    }

    /// The open deploy phase's gate. The fleet model reads the gate's unreleased actions through it to judge a
    /// release against what the hosts did.
    #[cfg(test)]
    pub(crate) fn gate(&self) -> Option<&Gate> {
        self.deploy.as_ref().map(Deploy::gate)
    }

    /// The hosts under a move outside the gate, as the plan, the flip and the actuation read them (SERVED). A
    /// rebuilt gate gives its standing moves ([`Gate::host_moves`]). `moving` reports [`Moves::Unknown`] for an open
    /// phase whose gate has not rebuilt, for a closed phase under [`Controller::Serves`], and for a loop under
    /// [`Controller::Absent`] from the `open_deploy` it refused `Unserved`. A loop under [`Controller::Absent`] that
    /// no `open_deploy` has reached reads the known empty set.
    pub(super) fn moving(&self) -> Moves {
        match (&self.deploy, self.bounds.config().controller) {
            (Some(deploy), _) if deploy.gate.rebuilt() => {
                Moves::Known(deploy.gate.host_moves().map(|held| held.host).collect())
            }
            (Some(_), _) | (None, Controller::Serves) => Moves::Unknown,
            (None, Controller::Absent) if self.unserved => Moves::Unknown,
            (None, Controller::Absent) => Moves::NONE,
        }
    }

    /// DESIGNATING for `survey`, under the loss run `ZoneLoop::replace` reads.
    pub(crate) fn designates(&self, survey: &Survey) -> bool {
        designating(survey, &self.bounds)
    }

    pub(super) fn deploy(
        &mut self,
        survey: &Survey,
        now_us: u64,
        budget: &mut Budget<'_>,
        sink: &mut impl RequestSink,
    ) {
        let Ok(view) = &survey.observation().zone else {
            return;
        };
        if self.deploy.is_none() {
            return;
        }
        let observation = self.gate_view(survey, view, now_us, self.designates(survey));
        let tick_us = self.bounds.config().tick_us;
        let Some(deploy) = &mut self.deploy else {
            return;
        };
        let commands = std::mem::take(&mut deploy.commands);
        let outcome = deploy.gate.tick(&observation, commands);
        let mut waiting: Vec<Action> = (deploy.gate.unreleased())
            .filter(|action| !outcome.admitted.contains(action))
            .filter(|action| deploy.resend(action, view, now_us))
            .copied()
            .collect();
        waiting.retain(|action| deploy.gate.deliverable(action.id, &observation).is_ok());
        let next_us = budget.next_entry_us(tick_us);
        let resent = |action: &Action| deploy.sent.contains_key(&action.id.bytes());
        let last = |action: &Action| deploy.gate.overdue_at(action.id, next_us);
        waiting.sort_by_key(|action| resent(action) && !last(action));
        for action in &waiting {
            let Ok(ahead_us) = budget.in_tick() else {
                break;
            };
            if (deploy.send(action, deploy.deadline_us, view, sink)).is_some() {
                let sent = budget.behind(ahead_us);
                deploy.sent.insert(action.id.bytes(), sent.at_us);
            }
        }
        let mut heads: BTreeMap<(Host, Shard, u64, u32), Action> = BTreeMap::new();
        for request in (deploy.gate.abandoned()).map(cancel) {
            let (shard, generation, attempts) = request.shard;
            let tenure = (request.host, shard, generation.get(), attempts);
            let sent = |request: &Action| deploy.sent.contains_key(&request.id.bytes());
            let head = heads.entry(tenure).or_insert(request);
            if sent(&request) && !sent(head) {
                *head = request;
            }
        }
        let cancels: Vec<Action> = (heads.into_values())
            .filter(|request| deploy.resend(request, view, now_us))
            .collect();
        for request in &cancels {
            let Ok(ahead_us) = budget.in_tick() else {
                break;
            };
            if deploy.send(request, NonZeroU32::MIN, view, sink).is_some() {
                let sent = budget.behind(ahead_us);
                deploy.sent.insert(request.id.bytes(), sent.at_us);
            }
        }
        let cancelling = (deploy.gate.abandoned()).map(|action| cancel_identity(action.id));
        let kept: BTreeSet<[u8; 16]> = (deploy.gate.unreleased().map(|action| action.id))
            .chain(cancelling)
            .map(|id| id.bytes())
            .collect();
        deploy.sent.retain(|id, _| kept.contains(id));
        let pair = (outcome.state, outcome.reason);
        let reading = (deploy.gate).reading(pair, outcome.hold_alarm, Some(&observation));
        deploy.last = Some((outcome, reading));
    }

    /// The gate's view of the tick: [`ZoneLoop::view_of`] with OWNER-HOLD named by PASS-SHARE. Where the gate's
    /// rows, the upper size bound of [`Gate::watchable`], pass a sixty-fourth of the view's shards, rounded up, the pass
    /// reads the owner's hold of every shard. Otherwise the pass reads none and [`name_owner_holds`] names it on the
    /// shards of [`Gate::watchable`], a call the view makes only for a gate that holds a watchable action. With no
    /// deploy phase open the view names no owner's hold.
    fn gate_view<'a>(
        &self,
        survey: &'a Survey,
        view: &'a ZoneView,
        now_us: u64,
        designating: bool,
    ) -> View<'a> {
        let gate = self.deploy.as_ref().map(|deploy| &deploy.gate);
        let every = gate.is_some_and(|gate| {
            let most = gate.watchable().size_hint().1.unwrap_or(usize::MAX);
            most > view.shards.len().div_ceil(PASS_SHARE)
        });
        let mut observation = self.view_of(survey, view, now_us, designating, every);
        if !every
            && let Some(gate) = gate
            && gate.watchable().next().is_some()
        {
            name_owner_holds(view, &mut observation.shards, gate.watchable());
        }
        observation
    }

    /// The gate's view of the tick in one pass of the zone view: the hosts the directory has not retired, each shard
    /// with the survey's state and a blocker, and the zone inputs. A shard the survey read `Replacing` whose records
    /// meet `plan::hold_due` carries the correlated hold this tick's plan latches (HOLD-DUE). With `every`, any other
    /// shard whose records show the owner's hold carries that hold (OWNER-HOLD) unless the survey names the correlated
    /// hold, and the rest carry the survey's blocker; without it every other shard carries the survey's blocker.
    fn view_of<'a>(
        &self,
        survey: &'a Survey,
        view: &'a ZoneView,
        now_us: u64,
        designating: bool,
        every: bool,
    ) -> View<'a> {
        let fresh_us = self.bounds.fresh_us();
        let hosts: Vec<HostFact<'a>> = (view.hosts.iter())
            .filter(|host| {
                // The planted reading: the view keeps a retired host.
                #[cfg(test)]
                if super::tests::deploy::planted(super::tests::deploy::Plant::RetiredKept) {
                    return true;
                }
                host.entry.state != DirectoryState::Retired
            })
            .map(|host| {
                let silence = self.reports.silence(host.entry.host, now_us);
                HostFact {
                    host: host.entry.host,
                    instance: host.entry.instance,
                    placement: host.entry.placement,
                    report: host.report.as_deref(),
                    fresh: silence.advanced
                        && silence.silent_us <= fresh_us
                        && host.verdict != HostEvidence::Conflict,
                }
            })
            .collect();
        // The view carries a retired host's report whenever present, regardless of `HostView::down`: that report
        // can be the only one that names an omitted shard's volume (NAMED in `rollout::gate`).
        let retired = (view.hosts.iter())
            .filter(|host| host.entry.state == DirectoryState::Retired)
            .filter_map(|host| host.report.as_deref())
            .collect();
        let retirees = (view.hosts.iter())
            .filter(|host| host.entry.state == DirectoryState::Retired)
            .map(|host| host.entry.host)
            .collect();
        let terminated = (view.hosts.iter())
            .filter(|host| host.entry.state != DirectoryState::Retired)
            .filter(|host| host.verdict == HostEvidence::Lost)
            .filter(|host| view.terminated.contains(&host.entry.instance))
            .filter(|host| {
                host.last_stated
                    .is_none_or(|stated| stated == host.entry.instance)
            })
            .map(|host| host.entry.host)
            .collect();
        let rows = &survey.status().shards;
        let shards = (view.shards.iter())
            .filter_map(|seen| {
                let at = rows
                    .binary_search_by_key(&seen.shard, |row| row.shard)
                    .ok()?;
                let row = &rows[at];
                let records = seen.records.as_ref().ok().and_then(Option::as_ref);
                let enrolled = records.is_some_and(|records| {
                    let standby = records.record.standby;
                    standby.is_some_and(|standby| records.active.enrolled(standby).is_some())
                });
                let latching = matches!(row.state, ShardState::Replacing { .. })
                    && records.is_some_and(|records| self.hold_due(view, records));
                let hold = match every {
                    true => records.and_then(owner_hold),
                    false => None,
                };
                Some(ShardFact {
                    shard: seen.shard,
                    record: records.map(|records| &records.record),
                    state: row.state,
                    blocker: match (latching, hold) {
                        (true, _) => Some(Blocker::CorrelatedHold),
                        (false, Some(hold)) if row.blocker != Some(Blocker::CorrelatedHold) => {
                            Some(hold)
                        }
                        _ => row.blocker,
                    },
                    enrolled,
                    capped: row.state == ShardState::Protected && row.closed.is_some(),
                })
            })
            .collect();
        let complete = survey.observation().complete;
        let unread = (view.shards.iter()).any(|seen| match &view.census {
            Ok(census) => seen.unread(census),
            Err(_) => seen.records.is_err(),
        });
        let suspect = |report: &HostReport| {
            (report.host.detector.self_suspect_us).is_some_and(|dwell| dwell > 0)
        };
        let suspecting = (hosts.iter()).any(|fact| fact.fresh && fact.report.is_some_and(suspect));
        let unreported = (hosts.iter()).any(|fact| fact.report.is_none());
        // The planted reading: a host with no accepted report sets no warm-up input.
        #[cfg(test)]
        let unreported = unreported
            && !super::tests::deploy::planted(super::tests::deploy::Plant::UnreportedUnread);
        View {
            now_us,
            zone: self.bounds.config().zone,
            directory: view.directory.version(),
            hosts,
            shards,
            volumes: view.volumes.as_deref().ok(),
            retired,
            retirees,
            terminated,
            inputs: Inputs {
                store: complete.store && !unread,
                control_plane: complete.instances && complete.volumes,
                hosts: survey.status().holds.zone_host || suspecting,
                operator: view.directory.zone_hold(),
                store_alarm: self.reconciler.store_state().0 != Alarm::Clear,
                warming: survey.status().holds.warm_up || unreported,
                designating,
                // The survey reads the records of the directory's shards alone, so the gate refuses each `HostMove`
                // with `Inventory`.
                inventory: false,
            },
        }
    }

    /// The blocker of each shard in the gate's view of `survey`'s tick, as the deploy phase builds the view.
    /// `None` while the zone view failed.
    #[cfg(test)]
    pub(crate) fn gate_blockers(
        &self,
        survey: &Survey,
        now_us: u64,
    ) -> Option<Vec<(Shard, Option<Blocker>)>> {
        let view = survey.observation().zone.as_ref().ok()?;
        let observation = self.gate_view(survey, view, now_us, self.designates(survey));
        let blockers = (observation.shards.iter()).map(|fact| (fact.shard, fact.blocker));
        Some(blockers.collect())
    }

    /// What the gate answers on `survey` under two views: one whose pass reads the owner's hold of every shard, then
    /// one that names it for the shards of [`Gate::watchable`] alone. Each answer is a copy of the gate ticked over the
    /// queued commands: the tick's outcome, the verdict of [`Gate::deliverable`] for each action it leaves
    /// unreleased, and the copy's end state. `None` while the phase is closed or the zone view failed.
    #[cfg(test)]
    pub(crate) fn gate_answers(&self, survey: &Survey, now_us: u64) -> Option<[GateAnswer; 2]> {
        let view = survey.observation().zone.as_ref().ok()?;
        let deploy = self.deploy.as_ref()?;
        let designating = self.designates(survey);
        let answer = |every: bool| {
            let mut observation = self.view_of(survey, view, now_us, designating, every);
            if !every {
                name_owner_holds(view, &mut observation.shards, deploy.gate.watchable());
            }
            let mut gate = deploy.gate.clone();
            let outcome = gate.tick(&observation, deploy.commands.clone());
            let unreleased: Vec<Action> = gate.unreleased().copied().collect();
            let deliverable = (unreleased.iter())
                .map(|action| gate.deliverable(action.id, &observation))
                .collect();
            (outcome, deliverable, format!("{gate:?}"))
        };
        Some([answer(true), answer(false)])
    }
}

fn cancel(abandoned: &Action) -> Action {
    Action {
        id: cancel_identity(abandoned.id),
        kind: ActionKind::Transfer {
            target: abandoned.host,
        },
        ..*abandoned
    }
}

/// The share of PASS-SHARE: the view names the owner's hold by search while the gate's rows are at most one in this
/// many of the view's shards, rounded up, and in its own pass above that. Over a view of 4096 shards the search
/// for one watchable shard costs what the pass's reads of 35 to 50 shards' holds cost.
const PASS_SHARE: usize = 64;

/// OWNER-HOLD behind a pass that read no owner's hold: each shard of `named` that carries no correlated hold and
/// whose records show the owner's hold (`plan::owner_hold`) takes that hold as its blocker, and every other shard
/// keeps the blocker it carries. `shards` ascends by shard, as the view's do, and the step finds a named shard in
/// each by a binary search, so its cost follows the named shards and not the zone's. The function stays out of
/// line, and the view calls it only for a gate that holds a watchable action and stands at or under PASS-SHARE,
/// so a view whose gate holds no action runs two tests for this rule.
#[inline(never)]
fn name_owner_holds(
    view: &ZoneView,
    shards: &mut [ShardFact<'_>],
    named: impl Iterator<Item = Shard>,
) {
    #[cfg(test)]
    super::tests::deploy::stepped();
    for shard in named {
        let Ok(at) = shards.binary_search_by_key(&shard, |fact| fact.shard) else {
            continue;
        };
        let seen = (view.shards.binary_search_by_key(&shard, |seen| seen.shard)).ok();
        let records = seen.and_then(|seen| view.shards[seen].records.as_ref().ok()?.as_ref());
        let hold = records.and_then(owner_hold);
        if hold.is_some() && shards[at].blocker != Some(Blocker::CorrelatedHold) {
            shards[at].blocker = hold;
        }
    }
}

/// One gate's answer to a tick: its outcome, [`Gate::deliverable`] for each unreleased action, and its end state.
#[cfg(test)]
pub(crate) type GateAnswer = (TickOutcome, Vec<Result<(), Reason>>, String);

/// Whether `survey`'s plan designates a standby this tick, by a `Designate` step or a `Replace` that names a host.
/// `designating` returns true when the survey's plan contains a `Designate` step or a `Replace` step that names a
/// host and passes the DESIGNATING checks on the survey's records for that shard.
fn designating(survey: &Survey, bounds: &ZoneBounds) -> bool {
    let needed = loss_run(bounds.config().loss_ticks);
    let view = survey.observation().zone.as_ref().ok();
    let stopped = |shard: Shard, host: Host| {
        let Some(view) = view else {
            return false;
        };
        let Some(records) = records(view, shard) else {
            return false;
        };
        let kept = survey.plan().kept.contains(&shard) && records.judgement.complete;
        let exit = records.exit();
        let shared = records.record.reach == Reach::Shared;
        let evident = match shared {
            true => evidenced(bounds, view, records),
            false => admitted(records, needed),
        };
        let waits = pending(records).is_some_and(|receipt| {
            !next_generation(&records.record, receipt)
                || !(evident || kept)
                || (shared && admits(view, &records.record, host).is_some())
        });
        let made = pending(records).and_then(|receipt| receipt.phase.volume());
        let fenced = made.is_some_and(|made| {
            let attacher = created(records, made).and_then(debtor);
            let named = records.record.spare == Some((made, host)) && attacher == Some(host);
            let displaced = view.listing(records.record.active);
            let unsealed = !matches!(exit, Exit::Outside | Exit::Sealed);
            named && (unsealed || displaced.is_none_or(|ids| !ids.is_empty()))
        });
        inert(records, host) || waits || fenced
    };
    (survey.plan().steps.iter()).any(|step| match *step {
        Step::Designate { .. } => true,
        Step::Replace {
            shard,
            host: Some(host),
            ..
        } => !stopped(shard, host),
        _ => false,
    })
}

/// The gate state a survey publishes: the last deploy phase's, or, when the survey's zone view, its census or a
/// store read it needs failed, [`Gate::unobserved`]'s at `now_us`, which runs the hold-alarm timer and becomes the
/// phase's last outcome until the deploy phase of a tick whose zone view read replaces it. An open phase that has run
/// no deploy phase yet publishes `Held` with [`Reason::Rebuilding`], the state of a gate that has admitted nothing, and
/// leaves the hold-alarm timer as it is.
pub(super) fn status(
    deploy: Option<&mut Deploy>,
    observation: &Observation,
    now_us: u64,
) -> Option<GateReading> {
    let deploy = deploy?;
    let whole = observation.complete.store
        && observation
            .zone
            .as_ref()
            .is_ok_and(|view| match &view.census {
                Ok(census) => view.shards.iter().all(|seen| !seen.unread(census)),
                Err(_) => false,
            });
    if !whole {
        let outcome = deploy.gate.unobserved(now_us);
        let pair = (outcome.state, outcome.reason);
        let reading = deploy.gate.reading(pair, outcome.hold_alarm, None);
        deploy.last = Some((outcome, reading));
    }
    Some(match &deploy.last {
        Some((_, reading)) => reading.clone(),
        None => (deploy.gate).reading((State::Held, Some(Reason::Rebuilding)), false, None),
    })
}

/// The shards of the gate's unreleased transfers whose record still names the outgoing owner at the admitted tenure,
/// less each whose owner reads lost with its named standby absent, lost, or holding a live attach of the active
/// volume with no enrolled pair ([`Need::Fresh`]). `idle` takes out of the owner's report each final entry of an
/// incarnation that ended held ([`VolumeEntry::held_shape`]), so a report that holds no other entry of the shard at
/// the admitted tenure keeps the shard held.
pub(super) fn held(
    deploy: Option<&Deploy>,
    observation: &Observation,
    silent: &BTreeSet<Shard>,
) -> BTreeMap<Shard, Host> {
    let (Some(deploy), Ok(view)) = (deploy, observation.zone.as_ref()) else {
        return BTreeMap::new();
    };
    let reads = |host, verdict| {
        (view.hosts.iter()).any(|view| view.entry.host == host && view.verdict == verdict)
    };
    let lost = |host| reads(host, HostEvidence::Lost);
    (deploy.gate.unreleased())
        .filter_map(|action| {
            let to = target(action)?;
            let (shard, generation, attempts) = action.shard;
            let records = records(view, shard)?;
            let record = &records.record;
            let standing = record.owner == action.host
                && record.generation == generation
                && record.attempts == attempts;
            if !standing {
                return None;
            }
            let need = need_of(records, lost);
            let slot = (view.census.as_ref().ok()).and_then(|census| census.slot(shard));
            let unserved = need == Some(Need::Standby)
                || record.standby != Some(to)
                || displaced(view, records, slot, silent.contains(&shard)).is_some();
            let undelivered = unserved && idle(view, action, record.active);
            (need != Some(Need::Fresh) && !undelivered).then_some((shard, to))
        })
        .collect()
}

/// Drops each designation that would pair an owner host in flight with a standby host that is in flight or is the
/// target of another owner's unreleased transfer, unless the owner reads lost. A host is in flight while it holds an
/// unreleased action, its report shows an exit in progress or an active roll, it holds a slot of the installed
/// wave ([`Gate::slotted`]), or the gate lists it in [`Gate::host_moves`].
/// `withhold` also reads the host of each action in [`Gate::abandoned`] as in flight.
pub(super) fn withhold(deploy: Option<&Deploy>, observation: &Observation, plan: &mut Plan) {
    let (Some(deploy), Ok(view)) = (deploy, observation.zone.as_ref()) else {
        return;
    };
    let lost = |host| {
        (view.hosts.iter())
            .any(|view| view.entry.host == host && view.verdict == HostEvidence::Lost)
    };
    let read = |shard| records(view, shard).map(|records| &records.record);
    let exiting = (view.hosts.iter())
        .filter(|host| {
            host.report.as_deref().is_some_and(|report| {
                crate::failover::rollout::grade::exiting(report, host.entry.host, read)
            })
        })
        .map(|host| host.entry.host);
    let owned = |host| {
        (view.shards.iter())
            .filter_map(|seen| seen.records.as_ref().ok()?.as_ref())
            .map(|records| &records.record)
            .filter(move |record| record.owner == host)
    };
    let slotted = (view.hosts.iter())
        .map(|host| &host.entry)
        .filter(|entry| (deploy.gate).slotted(entry.host, entry.placement.color, owned(entry.host)))
        .map(|entry| entry.host);
    let standing = || deploy.gate.unreleased().chain(deploy.gate.abandoned());
    let flying: BTreeSet<_> = (standing().map(|action| action.host))
        .chain(exiting)
        .chain(slotted)
        .chain(deploy.gate.host_moves().map(|held| held.host))
        .collect();
    // The target of an unreleased transfer runs that shard's warm takeover, so the gate refuses it as the standby of
    // another owner in flight. A shard of the transfer's own host takes the designation: the gate admits that pair,
    // and the transfer's request waits for a standby of every shard its host owns.
    let taking =
        |host, owner| standing().any(|action| action.host != owner && target(action) == Some(host));
    let paired = |step: &Step| match *step {
        Step::Designate { shard, host, .. } => {
            let owner = records(view, shard).map(|records| records.record.owner);
            owner.is_some_and(|owner| {
                (flying.contains(&host) || taking(host, owner))
                    && flying.contains(&owner)
                    && !lost(owner)
            })
        }
        _ => false,
    };
    plan.steps.retain(|step| !paired(step));
}
