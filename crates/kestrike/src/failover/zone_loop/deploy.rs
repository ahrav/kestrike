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
//!   then delivers the same operation under a new sequence. A delivery the transport accepted is final. The gate's
//!   progress bound runs from the action's admission. `open_deploy` admits only bounds that hold one resend tick
//!   inside it for a first copy sent on the tick after the admission. A first copy that a hold delays, or that a
//!   successor sends for a rebuilt row, takes what is left of the bound: past it the gate halts `ProgressUnverified`
//!   with the action and its slot kept, `Resume` proceeds once the owner's report verifies the action, and `Abandon`
//!   ends an action whose copy reached no owner.
//! - LOGGED-FIRST: the admission tick returns the action in [`ZoneLoop::deployed`]; its first copy leaves on a
//!   later tick. The caller logs every admitted action before its next [`ZoneLoop::actuate`], so a successor that
//!   rebuilds from the log counts every request in transit as in flight.
//! - DELIVERABLE: every send, a first copy, a resend and a rebuilt row's first send alike, waits until
//!   [`Gate::deliverable`] holds for its action on the tick's view, so a request reaches its owner only under the
//!   standby, headroom, exclusion, halt and hold evidence a fresh admission needs. A copy already in transit stays
//!   outside the phase's reach.
//! - SEQUENCE: request `n` of a phase opened at `started_s` carries `Sequence::of(started_s, n)`. `open_deploy`
//!   refuses a `started_s` at or below the open phase's, so a reopened phase of one loop sends above every earlier
//!   sequence of that loop; a caller that starts a new loop passes a `started_s` above every earlier loop's.
//! - TRANSFER-HOLDS-RECORDS: `held` names each shard whose unreleased transfer's record still names the outgoing
//!   owner at the admitted tenure. `ZoneLoop::survey` hands those shards to the plan, which gives each no
//!   reservation, designation, release or attach start and charges its start to none of the tick's admission
//!   budgets (TRANSFER-HOLD in `zone_loop::plan`). `withhold` applies the gate's APART rule to the survey's
//!   designations. It reads a host in flight by each form [`Gate::flight`] counts: the host holds an unreleased
//!   action, reports an exit in progress or an active roll, or holds a slot of the installed wave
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
//!   QUORUM-PREMISE on a `Protected` shard, `StandbyUnknown`, `OwnerNotReady`, the device hold of another attached
//!   host (DEVICE-HOLD-GUARD), and an enrollment blocker. The gate reads a transfer by its target's
//!   report and a restart by a fresh report of its host, so the view's blocker is its one reading of a held restart
//!   of a transfer's outgoing owner. `ZoneLoop::gate_view` therefore gives a shard whose records show the owner's
//!   hold (`plan::owner_hold`: a HELD-RESTART-MATCH, or the owner entry's recorded-holder or device hold) that hold
//!   as its blocker, ahead of every label of the survey but the correlated hold of HOLD-DUE, and the gate halts
//!   [`Reason::RestartRefused`] for a watched action of that shard whatever the survey named it. A
//!   HELD-RESTART-MATCH needs an owner that reads live. The owner's entry comes from the last report the loop holds
//!   for the owner, whatever that host reads, so under `OwnerNotReady` and under QUORUM-PREMISE, where the owner
//!   reads other than live, the hold is the recorded-holder or device hold that host reported last.
//! - READ-ONLY: the phase reads the survey and the reports through shared borrows, and the request it hands to the
//!   sink is its one effect.

use std::collections::{BTreeMap, BTreeSet};
use std::num::NonZeroU32;

use crate::failover::planned::{Kind, PlannedRequest, Sequence, encode};
use crate::failover::reconcile::StandbyGate;
use crate::failover::report::HostReport;
use crate::failover::rollout::grade::target;
use crate::failover::rollout::{
    Action, ActionKind, Bounds, Command, Gate, HostFact, Inputs, Observation as View, Reason,
    RebuildError, ShardFact, State, TickOutcome,
};
use crate::failover::standbys::Need;
use crate::failover::zone_loop::ZoneLoop;
use crate::failover::zone_loop::actuate::records;
use crate::failover::zone_loop::directory::{DirectoryState, MAX_HOSTS};
use crate::failover::zone_loop::evidence::HostEvidence;
use crate::failover::zone_loop::observe::{Observation, ZoneView};
use crate::failover::zone_loop::plan::{Plan, Step, Survey, hold_due, need_of, owner_hold};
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
    sent: BTreeMap<[u8; 16], (u64, Delivery)>,
    last: Option<TickOutcome>,
}

/// Why [`ZoneLoop::open_deploy`] kept the open phase.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum OpenRefusal {
    /// `started_s` is at or below the open phase's.
    Stale,
    /// The resend interval leaves no resend tick inside the gate's progress bound for a first copy sent on the tick
    /// after its admission.
    RetryWindow,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum CommandRefusal {
    Closed,
    Full,
    /// A `Start` or `Rollback` whose release lists more colors than [`MAX_HOSTS`] or more format sets than one per
    /// zone host plus the target.
    Oversized,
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

    fn send(&mut self, action: &Action, view: &ZoneView, sink: &mut impl RequestSink, now_us: u64) {
        let (shard, generation, attempts) = action.shard;
        let Some(key) = view.directory.keys().request(action.host) else {
            return;
        };
        let Some(next) = self.counter.checked_add(1) else {
            return;
        };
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
            deadline_us: self.deadline_us,
        };
        let delivery = sink.deliver(action.host, &encode(&request, &key));
        #[cfg(test)]
        if delivery == Delivery::Unknown
            && super::tests::deploy::planted(super::tests::deploy::Plant::TimeoutFreesSlot)
        {
            self.commands.push(Command::Abandon { id: action.id });
        }
        self.sent.insert(action.id.bytes(), (now_us, delivery));
    }

    fn resend(&self, action: &Action, view: &ZoneView, now_us: u64) -> bool {
        let due = match self.sent.get(&action.id.bytes()) {
            None => true,
            Some(&(_, Delivery::Delivered)) => false,
            Some(&(at_us, Delivery::Unknown)) => now_us.saturating_sub(at_us) >= self.resend_us,
        };
        if !due {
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
        let report = (view.hosts.iter())
            .find(|host| host.entry.host == action.host)
            .and_then(|host| host.report.as_deref());
        let answered = report.is_some_and(|report| {
            (report.entries.iter()).any(|entry| {
                entry.shard == shard && entry.exit.is_some_and(|exit| exit.operation == action.id)
            })
        });
        !answered
    }
}

impl<S: Store, L: WatermarkLog> ZoneLoop<S, L> {
    /// Opens the deploy phase with a fresh gate; admission waits for [`ZoneLoop::rebuild_deploy`] to take the
    /// controller's action log.
    ///
    /// ```compile_fail,E0599
    /// # use kestrike::failover::reconcile::StandbyGate;
    /// let gate = StandbyGate::qualified();
    /// ```
    ///
    /// A reopened phase takes over the open phase's queued commands, so each command [`ZoneLoop::command`] accepted
    /// gets a decision.
    ///
    /// # Errors
    ///
    /// [`OpenRefusal::Stale`] when `started_s` is at or below the open phase's `started_s`, and
    /// [`OpenRefusal::RetryWindow`] when one tick plus the resend interval (the larger of `deadline_us` and one report
    /// period plus one tick), rounded up to the loop's tick, reaches the gate's progress bound, so a first copy sent on
    /// the tick after its admission and delivered `Unknown` would halt before its resend. An accepted open holds one
    /// resend tick inside the bound for that copy; each copy still waits for [`Gate::deliverable`], and the bound
    /// runs from the admission whenever the first copy leaves. A refused open keeps the open phase.
    pub fn open_deploy(
        &mut self,
        _gate: &StandbyGate,
        bounds: Bounds,
        deadline_us: NonZeroU32,
        started_s: u32,
    ) -> Result<(), OpenRefusal> {
        if (self.deploy.as_ref()).is_some_and(|deploy| started_s <= deploy.started_s) {
            return Err(OpenRefusal::Stale);
        }
        let config = self.bounds.config();
        let period_us = config.report_period_us.saturating_add(config.tick_us);
        let resend_us = u64::from(deadline_us.get()).max(period_us);
        let resent = resend_us
            .checked_next_multiple_of(config.tick_us.max(1))
            .and_then(|first_us| first_us.checked_add(config.tick_us));
        if resent.is_none_or(|resent_us| resent_us >= bounds.progress_us()) {
            return Err(OpenRefusal::RetryWindow);
        }
        let commands = (self.deploy.take()).map_or_else(Vec::new, |deploy| deploy.commands);
        self.deploy = Some(Deploy {
            gate: Gate::new(bounds),
            started_s,
            counter: 0,
            deadline_us,
            resend_us,
            commands,
            sent: BTreeMap::new(),
            last: None,
        });
        Ok(())
    }

    pub fn rebuild_deploy(
        &mut self,
        log: Vec<Action>,
        now_us: u64,
    ) -> Option<Result<(), RebuildError>> {
        let deploy = self.deploy.as_mut()?;
        Some(deploy.gate.rebuild(log, now_us))
    }

    /// # Errors
    ///
    /// `command` returns [`CommandRefusal::Closed`] while the phase is closed, [`CommandRefusal::Full`] when
    /// [`COMMANDS_MAX`] commands wait for the next phase, and [`CommandRefusal::Oversized`] for a release past its
    /// table bounds. A queued release keeps no spare capacity, so the queue holds at most [`COMMANDS_MAX`] releases
    /// of bounded size.
    pub fn command(&mut self, mut command: Command) -> Result<(), CommandRefusal> {
        let deploy = self.deploy.as_mut().ok_or(CommandRefusal::Closed)?;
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
        self.deploy.as_ref()?.last.as_ref()
    }

    /// The open deploy phase's gate. The fleet model reads the gate's unreleased actions through it to judge a
    /// release against what the hosts did; the phase's status publishes the gate's state and reason alone.
    #[cfg(test)]
    pub(crate) fn gate(&self) -> Option<&Gate> {
        self.deploy.as_ref().map(Deploy::gate)
    }

    pub(super) fn deploy(&mut self, survey: &Survey, now_us: u64, sink: &mut impl RequestSink) {
        let Ok(view) = &survey.observation.zone else {
            return;
        };
        if self.deploy.is_none() {
            return;
        }
        let designating = (survey.plan.steps.iter()).any(|step| {
            matches!(
                step,
                Step::Designate { .. } | Step::Replace { host: Some(_), .. }
            )
        });
        let observation = self.gate_view(survey, view, now_us, designating);
        let Some(deploy) = &mut self.deploy else {
            return;
        };
        let commands = std::mem::take(&mut deploy.commands);
        let outcome = deploy.gate.tick(&observation, commands);
        let deliverable =
            |action: &Action| deploy.gate.deliverable(action.id, &observation).is_ok();
        let waiting: Vec<Action> = (deploy.gate.unreleased())
            .filter(|action| !outcome.admitted.contains(action))
            .filter(|action| deploy.resend(action, view, now_us) && deliverable(action))
            .copied()
            .collect();
        for action in &waiting {
            deploy.send(action, view, sink, now_us);
        }
        let kept: BTreeSet<[u8; 16]> = (deploy.gate.unreleased())
            .map(|action| action.id.bytes())
            .collect();
        deploy.sent.retain(|id, _| kept.contains(id));
        deploy.last = Some(outcome);
    }

    /// The gate's view of the tick: the hosts the directory has not retired, each shard with the survey's state and
    /// a blocker, and the zone inputs. A shard the survey read `Replacing` whose records meet `plan::hold_due` carries
    /// the correlated hold this tick's plan latches (HOLD-DUE). Any other shard whose records show the owner's hold
    /// carries that hold (OWNER-HOLD), and the rest carry the survey's blocker.
    fn gate_view<'a>(
        &self,
        survey: &'a Survey,
        view: &'a ZoneView,
        now_us: u64,
        designating: bool,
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
                    placement: host.entry.placement,
                    report: host.report.as_deref(),
                    fresh: silence.advanced
                        && silence.silent_us <= fresh_us
                        && host.verdict != HostEvidence::Conflict,
                }
            })
            .collect();
        let rows = &survey.status.shards;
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
                    && records.is_some_and(hold_due);
                Some(ShardFact {
                    shard: seen.shard,
                    record: records.map(|records| &records.record),
                    state: row.state,
                    blocker: match (latching, records.and_then(owner_hold)) {
                        (true, _) => Some(Blocker::CorrelatedHold),
                        (false, Some(hold)) => Some(hold),
                        (false, None) => row.blocker,
                    },
                    enrolled,
                })
            })
            .collect();
        let complete = survey.observation.complete;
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
            hosts,
            shards,
            inputs: Inputs {
                store: complete.store && !unread,
                control_plane: complete.instances && complete.volumes,
                hosts: survey.status.holds.zone_host || suspecting,
                store_alarm: self.reconciler.store_state().0 != Alarm::Clear,
                warming: survey.status.holds.warm_up || unreported,
                designating,
            },
        }
    }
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
) -> Option<(State, Option<Reason>)> {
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
        deploy.last = Some(deploy.gate.unobserved(now_us));
    }
    Some(match &deploy.last {
        Some(outcome) => (outcome.state, outcome.reason),
        None => (State::Held, Some(Reason::Rebuilding)),
    })
}

/// The shards of the gate's unreleased transfers whose record still names the outgoing owner at the admitted tenure,
/// less each whose owner reads lost with its named standby absent, lost, or holding a live attach of the active
/// volume with no enrolled pair ([`Need::Fresh`]).
pub(super) fn held(deploy: Option<&Deploy>, observation: &Observation) -> BTreeSet<Shard> {
    let (Some(deploy), Ok(view)) = (deploy, observation.zone.as_ref()) else {
        return BTreeSet::new();
    };
    let lost = |host| {
        (view.hosts.iter())
            .any(|view| view.entry.host == host && view.verdict == HostEvidence::Lost)
    };
    (deploy.gate.unreleased())
        .filter(|action| matches!(action.kind, ActionKind::Transfer { .. }))
        .filter_map(|action| {
            let (shard, generation, attempts) = action.shard;
            let records = records(view, shard)?;
            let record = &records.record;
            let standing = record.owner == action.host
                && record.generation == generation
                && record.attempts == attempts;
            let fresh = need_of(records, lost) == Some(Need::Fresh);
            (standing && !fresh).then_some(shard)
        })
        .collect()
}

/// Drops each designation that would pair an owner host in flight with a standby host that is in flight or is the
/// target of another owner's unreleased transfer, unless the owner reads lost. A host is in flight while it holds an
/// unreleased action, its report shows an exit in progress or an active roll, or it holds a slot of the installed
/// wave ([`Gate::slotted`]).
pub(super) fn withhold(deploy: Option<&Deploy>, observation: &Observation, plan: &mut Plan) {
    let (Some(deploy), Ok(view)) = (deploy, observation.zone.as_ref()) else {
        return;
    };
    let lost = |host| {
        (view.hosts.iter())
            .any(|view| view.entry.host == host && view.verdict == HostEvidence::Lost)
    };
    let exiting = (view.hosts.iter())
        .filter(|host| {
            host.report
                .as_deref()
                .is_some_and(crate::failover::rollout::grade::exiting)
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
    let flying: BTreeSet<_> = (deploy.gate.unreleased().map(|action| action.host))
        .chain(exiting)
        .chain(slotted)
        .collect();
    // The target of an unreleased transfer runs that shard's warm takeover, so the gate refuses it as the standby of
    // another owner in flight. A shard of the transfer's own host takes the designation: the gate admits that pair,
    // and the transfer's request waits for a standby of every shard its host owns.
    let taking = |host, owner| {
        (deploy.gate.unreleased())
            .any(|action| action.host != owner && target(action) == Some(host))
    };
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
