//! Zone status uses the gate's post-tick reading.
//!
//! - READ-BEHIND: a caller takes [`Gate::reading`] after a tick and before the next change of the gate, with that
//!   tick's outcome and view, so every field of a [`GateReading`] belongs to one tick.
//! - UNREAD-IS-UNKNOWN: [`Installed::on_target`] is `None` when the tick formed no view. [`Abandoned::exiting`] is
//!   `None` when the tick holds no fresh report of the operation's host. An abandoned operation stays eligible for
//!   [`GateReading::abandoned`] until a view shows its shard's record at a later tenure.

use super::{Action, Gate, Observation, Progress, Reason, State};
use crate::failover::records::Host;
use crate::failover::report::ExitOperation;
use crate::failover::rollout::grade::{admitted_entries, in_progress, records, target};
use crate::failover::zone_loop::directory::Color;
use crate::net::ownership::{Shard, ShardGeneration};

/// The most operations [`GateReading::abandoned`] lists.
pub const ABANDONED_MAX: usize = 32;

/// An operation that an `Abandon` released and that can still run: `host` accepts a copy of its request while the
/// record of `shard` stands at `(generation, attempts)`.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct Abandoned {
    /// An `Abandon` of a replaced action releases its retry.
    pub id: ExitOperation,
    /// The request's recipient: a restart's host or a transfer's outgoing owner.
    pub host: Host,
    pub shard: Shard,
    pub generation: ShardGeneration,
    pub attempts: u32,
    /// Whether the fresh report of `host` shows this operation's exit in progress on its entry of `shard`. `None`
    /// when the tick holds no fresh report of `host`.
    pub exiting: Option<bool>,
}

/// The installed release and the authorization the gate holds for it.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Installed {
    pub release: u64,
    pub target: [u8; 32],
    /// The authorization's end on the gate's clock.
    pub until_us: u64,
    /// The count of hosts in the tick's view whose fresh report names `target` as its build. `None` when the tick
    /// formed no view.
    pub on_target: Option<usize>,
    /// True once the release's canary read its evidence or an `Abandon` ended it.
    pub canary_released: bool,
    pub color: Color,
    pub done: Vec<Color>,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct GateReading {
    pub state: State,
    pub reason: Option<Reason>,
    /// True when a hold has stood for the hold-alarm bound at this tick.
    pub hold_alarm: bool,
    pub unreleased: usize,
    pub transfers: usize,
    /// The count of standing moves outside the gate.
    pub moves: usize,
    pub rebuilt: bool,
    /// The latched halt reason. A gate ahead of its rebuild publishes `Held` with `Rebuilding` over it.
    pub halt: Option<Reason>,
    /// The last [`ABANDONED_MAX`] abandoned operations that can still run, in admission order.
    pub abandoned: Vec<Abandoned>,
    /// The count of abandoned operations that can still run and precede `abandoned`.
    pub abandoned_omitted: usize,
    pub release: Option<Installed>,
}

impl Gate {
    /// The reading of the tick that answered `state`, `reason` and `hold_alarm` over `view`. `view` is `None` for
    /// a pass that formed no view.
    pub fn reading(
        &self,
        (state, reason): (State, Option<Reason>),
        hold_alarm: bool,
        view: Option<&Observation<'_>>,
    ) -> GateReading {
        let runs = |action: &Action| {
            let (shard, generation, attempts) = action.shard;
            let record = view.and_then(|view| view.shard(shard)?.record);
            record
                .is_none_or(|record| (record.generation, record.attempts) <= (generation, attempts))
        };
        let exiting = |action: &Action| {
            let view = view?;
            let report = view.report(action.host)?;
            let shown = admitted_entries(report, action)
                .filter_map(|entry| in_progress(entry, action.host, records(view)))
                .any(|exit| exit.operation == action.id);
            Some(shown)
        };
        let eligible = || {
            (self.actions.iter().rev())
                .filter(|admitted| matches!(admitted.progress, Progress::Abandoned { .. }))
                .map(|admitted| &admitted.action)
                .filter(|action| runs(action))
        };
        let listed = eligible().take(ABANDONED_MAX).map(|action| Abandoned {
            id: action.id,
            host: action.host,
            shard: action.shard.0,
            generation: action.shard.1,
            attempts: action.shard.2,
            exiting: exiting(action),
        });
        let mut abandoned: Vec<Abandoned> = listed.collect();
        abandoned.reverse();
        let abandoned_omitted = eligible().skip(ABANDONED_MAX).count();
        let release = self.wave.as_ref().map(|started| {
            let (id, target) = (started.release.id, started.release.target);
            let built = |view: &Observation<'_>| {
                let fresh = view.hosts.iter().filter(|fact| fact.fresh);
                let digests = fresh.filter_map(|fact| fact.report?.host.build.digest);
                digests.filter(|digest| *digest == target).count()
            };
            let canary = self.canary(id, None);
            Installed {
                release: id,
                target,
                until_us: started.authorization.until_us,
                on_target: view.map(built),
                canary_released: canary.is_some_and(|row| row.progress != Progress::Unverified),
                color: started.authorization.wave.color,
                done: started.done.clone(),
            }
        });
        GateReading {
            state,
            reason,
            hold_alarm,
            unreleased: self.unreleased().count(),
            transfers: (self.unreleased())
                .filter(|action| target(action).is_some())
                .count(),
            moves: self.moves.len(),
            rebuilt: self.rebuilt,
            halt: self.halt,
            abandoned,
            abandoned_omitted,
            release,
        }
    }
}

/// Returns `true` if [`Gate::tick`] or [`Gate::unobserved`] can return `state` paired with `reason`.
pub fn published(state: State, reason: Option<Reason>) -> bool {
    use Reason as R;
    let Some(reason) = reason else {
        return matches!(state, State::Admitting | State::Verifying | State::Done);
    };
    let beside: &[State] = match reason {
        R::NoWave => &[State::Idle],
        R::Busy => &[State::Verifying, State::Held],
        R::Incompatible => &[State::Held, State::Halted],
        R::HostCap | R::HandoffCap | R::Spacing | R::Canary => &[State::Verifying],
        R::Rebuilding
        | R::Authorization
        | R::NoStandby
        | R::Enrolling
        | R::StandbyInFlight
        | R::Headroom
        | R::Placement
        | R::OwnerInFlight
        | R::OwnerNotServing
        | R::Roll
        | R::Stale
        | R::Store
        | R::ControlPlane
        | R::Hosts
        | R::Resumed
        | R::Moved
        | R::Inventory
        | R::Receipts
        | R::OperatorHold
        | R::OwnBuild => &[State::Held],
        R::Digest
        | R::RestartRefused
        | R::Takeover
        | R::Withdrawal
        | R::LoadDamage
        | R::StoreRegression
        | R::ReplacementHeld
        | R::ProgressUnverified
        | R::ResumedTwice
        | R::Halted => &[State::Halted],
        R::Order | R::Unknown | R::HostMove | R::Owns => &[],
    };
    beside.contains(&state)
}
