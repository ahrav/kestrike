//! The fleet's reconciler actors. Each [`ReconcilerActor`] keeps a `ZoneLoop` in `zone_loop`; `Fleet::survey_turn`
//! calls its `tick` and `Fleet::actuate_turn` calls `ZoneLoop::actuate` with `StandbyGate::qualified()`, and [`Fleet::unnamed_waits`] runs
//! the production wait (`host::stand_by`) of each attached host the volume record does not enroll, whose unnamed or
//! standby arm calls `enroll_standby`. [`Fleet::collect`] logs each status row's changed blocker behind that row as its
//! refusal in [`ReconLog`], and `Fleet::logged` each outcome an actuation returned as one row there
//! ([`ReconLog::outcomes`]). [`Crashing`] and [`Effects`] apply a crash-table cell's arm to its effect and then set
//! `Effected::dead`.

use std::cell::RefCell;
use std::collections::BTreeMap;
use std::path::PathBuf;
use std::rc::Rc;

use crate::failover::attachments::{ControlPlane, InstanceId, Unlisted};
use crate::failover::bounds::Bounds;
use crate::failover::loss::{CreateError, Provider};
use crate::failover::planned::REQUEST_LEN;
use crate::failover::planned::RequestKey;
use crate::failover::reconcile::{Reconciler, StandbyGate};
use crate::failover::records::{
    Host, Layout, Namespace, Reach, Record, ShardRecord, VolumeId, VolumeRecord,
};
use crate::failover::report::ReportKey;
use crate::failover::standbys::{Census, Need, Refusal, Zone, need};
use crate::failover::takeover::tests::bound_record;
use crate::failover::zone_loop::ZoneLoop;
use crate::failover::zone_loop::actuate::{Discard, Outcome, Reason, Verdict};
use crate::failover::zone_loop::config::{Controller, OwnerBounds, ZoneBounds, ZoneConfig};
use crate::failover::zone_loop::directory::{
    Color, DerivedKey, Directory, DirectoryState, HostEntry, Listing, Placement as Placed,
    ReconcilerProjection, ShardEntry,
};
use crate::failover::zone_loop::evidence::{
    Instance, InstanceState, ListedVolumeState, StatusCheck, VolumeCondition, VolumeStatus,
};
use crate::failover::zone_loop::plan::{Step, Survey};
use crate::failover::zone_loop::sources::{
    AttachReply, Attacher, Delivery, DetachReply, Elapsed, RequestSink, Witness,
};
use crate::failover::zone_loop::status::{Blocker, EnrollPhase, ShardState, ZoneStatus};
use crate::failover::zone_loop::tests::world::World as ZoneDouble;
use crate::storage::store::sim::{Arm, Armed, AsReconciler, Faulted, MemLog, Sent, Shared};
use crate::storage::store::{
    Client, Item, Key, Outcome as Written, Refusal as StoreRefusal, Store, Unavailable, Write,
};

use super::super::ROUND_US;
use super::degraded::Logged;
use super::draws::{self, Draws, Tag};
use super::hosts::{REPORT_ROUNDS, Scenario, Up, host_key};
use super::owners::Decoding;
use super::{FIRST_HOST_ID, Fleet, Plant};

/// The rounds between two ticks of a reconciler's loop.
pub(crate) const TICK_ROUNDS: u64 = 2;
/// The rounds a crashed reconciler stays down before its next incarnation starts.
pub(crate) const RESTART_ROUNDS: u64 = 6;
/// Each run tests whether every shard settles within `REPAIR_SETTLE_ROUNDS` rounds of the settle phase's start.
pub(crate) const REPAIR_SETTLE_ROUNDS: u64 = 600;
/// The rounds a loop incarnation runs before the settle phase starts.
pub(crate) const AGE_ROUNDS: u64 = 2 * 3 * REPORT_ROUNDS;
/// The consecutive ticks of zone host hold that a retirement on that hold waits for (`Fleet::retire_lost`).
pub(crate) const RETIRE_TICKS: u32 = 20;
/// The report periods of the loops' silence window.
pub(crate) const SILENT_PERIODS: u32 = 3;
/// The rounds of twice the loops' silence window, which the standby-silence scenario's witness requires H5 to stay
/// silent past.
pub(crate) const SILENT_ROUNDS: u64 = 2 * SILENT_PERIODS as u64 * REPORT_ROUNDS;
/// The rounds behind a host's crash within which a zone loop that ran before the crash reads the host lost, the bound
/// of its loss detection: twice the loops' silence window. A loop reads a crashed host lost on the first tick that
/// finds the host's reports silent past the silence window beside an instance listed stopped for the stopped dwell,
/// which is shorter than the window. It counts the silence from its last stamped advance of the host's reports, and
/// a crashed host seals no report behind its crash. A loop incarnation that started behind the crash counts the
/// silence from its own baseline, which a stale first read postpones by up to one window, and the settle phase waits
/// [`AGE_ROUNDS`], the same two windows, for every incarnation.
pub(crate) const LOSS_ROUNDS: u64 = SILENT_ROUNDS;
/// A settled run may end when the fixpoint count reaches `FIXPOINT_TICKS`, ticks that span more than one report period,
/// so every running host seals a newer report inside the count.
pub(crate) const FIXPOINT_TICKS: u32 = 6;
const _: () = assert!(FIXPOINT_TICKS as u64 * TICK_ROUNDS > REPORT_ROUNDS);

/// The effect of a need repair that a crash-table cell cuts.
#[derive(Debug, Clone, Copy, PartialEq, Eq, PartialOrd, Ord)]
pub(crate) enum Call {
    /// The census write of the reservation.
    Reserve = 0,
    /// The volume-record write of the attach record.
    Record = 1,
    /// The attach request to the zone double.
    Attach = 2,
    /// The host's enrollment write of the volume record.
    Enroll = 3,
    /// The shard-record write of the designation.
    Designate = 4,
}

impl Call {
    pub(crate) const ALL: [Self; 5] = [
        Self::Reserve,
        Self::Record,
        Self::Attach,
        Self::Enroll,
        Self::Designate,
    ];
}

/// How a crash-table cell's effect ends before the incarnation dies.
#[derive(Debug, Clone, Copy, PartialEq, Eq, PartialOrd, Ord)]
pub(crate) enum Ending {
    /// The effect lands and its reply arrives.
    Acknowledged = 0,
    /// The effect lands and its reply is unknown.
    Committed = 1,
    /// The target keeps its earlier state and the reply is unknown.
    Lost = 2,
}

impl Ending {
    pub(crate) const ALL: [Self; 3] = [Self::Acknowledged, Self::Committed, Self::Lost];

    pub(crate) fn arm(self) -> Arm {
        match self {
            Self::Acknowledged => Arm::Pass,
            Self::Committed => Arm::Timeout { commit: true },
            Self::Lost => Arm::Timeout { commit: false },
        }
    }
}

/// With `fresh` set, the cell cuts enrollment of a fresh host after the shard loses both owner and standby.
/// Otherwise, it cuts standby enrollment after the shard loses its standby host.
#[derive(Debug, Clone, Copy, PartialEq, Eq, PartialOrd, Ord)]
pub(crate) struct CrashCell {
    pub(crate) fresh: bool,
    pub(crate) call: Call,
    pub(crate) ending: Ending,
}

impl CrashCell {
    pub(crate) fn all() -> Vec<Self> {
        let mut cells = Vec::new();
        for fresh in [false, true] {
            for call in Call::ALL {
                for ending in Ending::ALL {
                    cells.push(Self {
                        fresh,
                        call,
                        ending,
                    });
                }
            }
        }
        cells
    }

    pub(crate) fn code(self) -> u8 {
        u8::from(self.fresh) * 16 + self.call as u8 * 3 + self.ending as u8
    }

    pub(crate) fn name(self) -> String {
        let kind = if self.fresh { "fresh" } else { "enroll" };
        format!("{kind}-{:?}-{:?}", self.call, self.ending).to_lowercase()
    }
}

/// What a designation repaired: one need of the shard, or a standby the shard's record already named (`Cover`).
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) enum Repair {
    Cover,
    Need(Need),
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) enum Reclaim {
    End,
    Detach,
    Release,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) enum Status {
    Running,
    Down { until: u64 },
}

pub(crate) type ReconStore = Faulted<AsReconciler<Crashing>>;
pub(crate) type Loop = ZoneLoop<ReconStore, MemLog>;

/// The incarnation opens `zone_loop` at its first turn and drops it at a crash. `effects` holds the incarnation's
/// crash and effect state, shared with its store and call wrappers; `ran` is the round of its last turn, `planned`
/// the step count of its last actuated plan, `started` the round its incarnation started, and `held` the survey
/// reconciler 1 of the two-reconciler case keeps for a later round. `log` is the service's durable watermark, which
/// every incarnation's store client loads, as the service's `run` reloads its state directory's watermark.
pub(crate) struct ReconcilerActor {
    pub(crate) index: usize,
    pub(crate) zone: Zone,
    pub(crate) incarnation: u32,
    pub(crate) status: Status,
    pub(crate) cap: usize,
    pub(crate) zone_loop: Option<Loop>,
    pub(crate) effects: Rc<RefCell<Effected>>,
    pub(crate) ran: u64,
    pub(crate) planned: usize,
    /// `enrolled` counts shards in `EnrollPhase::Enrolled` in the actor's last actuated plan.
    pub(crate) enrolled: usize,
    pub(crate) started: u64,
    pub(crate) held: Option<Survey>,
    /// The round of the actor's last survey; an actor surveys at most once a round.
    pub(crate) surveyed: Option<u64>,
    /// The round before which a latency charge defers the actor's next tick.
    pub(crate) waits: u64,
    pub(crate) log: MemLog,
    pub(crate) deadlines: super::degraded::Deadlines,
    pub(crate) confirmed: super::degraded::Confirmed,
    /// What [`Confirmed::owed`](super::degraded::Confirmed::owed) returned for the last logged actuation, until the
    /// log of its tick takes it.
    pub(crate) owed: super::degraded::Owed,
}

impl ReconcilerActor {
    pub(crate) fn new(index: usize, zone: Zone, cap: usize) -> Self {
        Self {
            index,
            zone,
            incarnation: 0,
            status: Status::Running,
            cap,
            zone_loop: None,
            effects: Rc::new(RefCell::new(Effected::default())),
            ran: 0,
            surveyed: None,
            planned: 0,
            enrolled: 0,
            started: 0,
            held: None,
            waits: 0,
            log: MemLog::default(),
            deadlines: super::degraded::Deadlines::default(),
            confirmed: super::degraded::Confirmed::default(),
            owed: super::degraded::Owed::default(),
        }
    }

    /// The next incarnation over the same watermark. A stale read aimed at the loop's store is the store's fault and
    /// stays aimed across the restart, and the write-backs of the earlier incarnations' ends stay in the record.
    pub(super) fn restart(&mut self) {
        let cap = self.cap;
        let (stale, backs) = {
            let mut effects = self.effects.borrow_mut();
            (effects.stale, std::mem::take(&mut effects.backs))
        };
        *self = Self {
            incarnation: self.incarnation + 1,
            log: self.log.clone(),
            ..Self::new(self.index, self.zone, cap)
        };
        let mut effects = self.effects.borrow_mut();
        (effects.stale, effects.backs) = (stale, backs);
    }

    pub(crate) fn actor_id(&self, members: usize) -> u32 {
        (members + self.index) as u32
    }
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub(crate) enum Refused {
    Status(ShardState, Blocker),
    Step(Step, Verdict),
    Discarded(Step, Discard),
}

impl Refused {
    /// The status row of a blocked shard that names `blocker`.
    pub(crate) fn row(blocker: Blocker) -> Self {
        Self::Status(ShardState::NoCandidate, blocker)
    }
}

pub(crate) fn backs(blocker: Blocker, refused: &Refused) -> bool {
    match refused {
        Refused::Status(_, named) => *named == blocker,
        Refused::Step(Step::Reserve { .. }, Verdict::Wait(Reason::Population(refusal))) => {
            blocker_of(*refusal) == blocker
        }
        _ => false,
    }
}

fn blocker_of(refusal: Refusal) -> Blocker {
    match refusal {
        Refusal::Full => Blocker::CensusFull,
        Refusal::Closed => Blocker::AttachClosed,
        Refusal::Headroom => Blocker::Headroom,
        Refusal::Taken | Refusal::Ineligible => Blocker::NoEligibleHost,
    }
}

/// One designation step the loop advanced: the host it named, what it repaired, whether the host held a live attach
/// of the volume when the status first named it, and the round since the hosts started.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) struct Designation {
    pub(crate) shard: u32,
    pub(crate) host: u64,
    pub(crate) repair: Repair,
    pub(crate) attached: bool,
    pub(crate) after_loss: bool,
    pub(crate) round: u64,
}

/// One outcome an actuation returned: the round since the hosts started and the reconciler's actor id, which name
/// the tick whose survey made the plan as [`Tick`](super::degraded::Tick) does, with the outcome's step, one of
/// the plan's steps or an `End` the plan refused, and its verdict.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) struct Stepped {
    pub(crate) round: u64,
    pub(crate) actor: u32,
    pub(crate) step: Step,
    pub(crate) verdict: Verdict,
    pub(crate) sent: bool,
}

impl Stepped {
    /// The kind and the shard of the row's step, as a tick logs a step of its plan or an `End` its plan refused.
    pub(crate) fn planned(&self) -> (super::degraded::Kind, u32) {
        let kind = super::degraded::Kind::of(&self.step);
        (kind, self.step.shard().get())
    }

    /// Whether the step made or observed its effect.
    pub(crate) fn advanced(&self) -> bool {
        self.verdict == Verdict::Advance
    }
}

/// The settle phase's start, in rounds since the hosts started, and its rounds to the first settled sample.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) struct SettlePhase {
    pub(crate) started: u64,
    pub(crate) turns: Option<u64>,
}

/// Tuple fields, by position:
/// `reclaims` (shard, phase, host of the step); `refusals` (sequence, shard, outcome); `blockers` (sequence, shard, blocker, the
/// sequence of the refusal it names); `crash_writes` (count before, count at the crash) of the cut effect, in commits
/// of the written key for a store write and in attachment-listing length for an attach request; `fulls` (shard,
/// need, whether the zone double lists the owner running, census length) at the first `CensusFull` row of each need;
/// `after_settle` (store writes, mutating calls) since the fixpoint count started; `breach` (store writes, mutating
/// calls) of the first fixpoint count that held any when an unsettled sample ended it; `slot_moved` (shard, planned
/// host, moved host); `effects` (store writes, mutating calls) of every loop over the run; `crash_aim` (shard, need)
/// of the repair a crash-table cell aims at.
/// `calls` counts reconciler turns, one tick each; `covered` and `booted` hold the zones whose census covered every
/// live named standby and whose loop left its warm-up.
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub(crate) struct ReconLog {
    pub(crate) calls: u32,
    /// The reads of a loop that returned a record its incarnation's aim named ([`Effected::stale`]).
    pub(crate) stale_reads: u32,
    /// The loop incarnations that ended after a tick whose status read their store client withdrawn.
    pub(crate) withdrawn_loops: u32,
    /// The store alarm the status of each such tick named, in the order the incarnations ended.
    pub(crate) withdrawn_alarms: Vec<crate::failover::report::status::StoreAlarm>,
    /// The actor and the incarnation of each such loop, in the same order.
    pub(crate) withdrawn_by: Vec<(usize, u32)>,
    /// The actor and the incarnation of each loop whose tick completed. A pair of a withdrawn loop's actor at a later
    /// incarnation is the operator's restart.
    pub(crate) ticked: std::collections::BTreeSet<(usize, u32)>,
    pub(crate) incarnations: Vec<u32>,
    pub(crate) covered: std::collections::BTreeSet<u16>,
    pub(crate) reservations: u32,
    pub(crate) at_cap: u32,
    pub(crate) refused_full: u32,
    pub(crate) condition: u32,
    pub(crate) releases: u32,
    pub(crate) reclaims: Vec<(u32, Reclaim, u64)>,
    pub(crate) designations: Vec<Designation>,
    /// One row for each outcome an actuation returned, in the order the fleet logged the actuations and, within one,
    /// in the order `ZoneLoop::actuate` returned them, the plan's steps in plan order and behind them the `End`s the
    /// plan refused: the race's actuation and a tick's own both log theirs, and a held survey's later actuation, which
    /// TICK-ORDER discards before any effect, returns no outcome and logs none. `reservations` and `releases` count
    /// the `Reserve` and `Release` rows whose step advanced, `reservations` with one more for a crash cell's
    /// committed write whose reply was unknown ([`Fleet::crashed`]). `oracles::unplanned` reads the steps of the
    /// logged ticks of one round and actor, each tick's followed by its refused `End`s, in log order, against the
    /// rows of that round and actor.
    pub(crate) outcomes: Vec<Stepped>,
    pub(crate) refusals: Vec<(u64, u32, Refused)>,
    pub(crate) blockers: Vec<(u64, u32, Blocker, Option<u64>)>,
    /// Each continuous run of the status rows that named one blocker for a shard: the shard, the blocker, the round
    /// of its first row and the round of the first row that named another or none, `None` when the run lasted to
    /// the end; rounds since the hosts started, as a designation's round is. A shard has one stream of rows: every
    /// reconciler of its zone adds the rows of each survey it actuates, in the order the fleet logs the actuations
    /// ([`Fleet::collect`]). Where two reconcilers share a zone, two rows of one round that differ end a run in that
    /// round, and the next row that names a blocker starts another, so a reader that needs one actor's runs runs one
    /// reconciler a zone. The rows of a survey in warm-up are left out: they start no run and end none.
    pub(crate) runs: Vec<(u32, Blocker, u64, Option<u64>)>,
    pub(crate) crashed: Vec<String>,
    pub(crate) crash_writes: Vec<(usize, usize)>,
    pub(crate) crash_aim: Option<(u32, Need)>,
    /// The shard and need of the cut the loop's armed effect stands for, until the arm fires on that effect.
    pub(crate) crash_aimed: Option<(u32, Need)>,
    pub(crate) restarts: u32,
    pub(crate) raced: bool,
    pub(crate) uncovered: Option<(u32, u64)>,
    pub(crate) settle: Option<SettlePhase>,
    pub(crate) settled: bool,
    pub(crate) planted: bool,
    pub(crate) premise_failed: bool,
    pub(crate) booted: std::collections::BTreeSet<u16>,
    pub(crate) contended: u32,
    pub(crate) race_shard: Option<usize>,
    pub(crate) fulls: Vec<(u32, Repair, bool, usize)>,
    pub(crate) first_nomination: Option<u64>,
    pub(crate) orders: u32,
    pub(crate) unordered: u32,
    /// Each zone double's order breaks, in its words: an attach before its entry, a detach before its pair's drop
    /// and a create before its receipt's issue write.
    pub(crate) breaks: Vec<String>,
    /// The committed census versions that hold the value of the version before them, counted from each zone's census
    /// as the first reconciler round found it, a delayed write that applies at a later request included.
    pub(crate) rewrites: u32,
    /// Each zone's committed census versions that `rewrites` has judged, by zone number.
    pub(crate) census_judged: BTreeMap<u16, usize>,
    pub(crate) after_settle: Option<(u64, u64)>,
    pub(crate) breach: Option<(u64, u64)>,
    pub(crate) fixpoint_ticks: u32,
    /// The ticks a loop ran while the standby-silence scenario's paused host sent no report and the zone double listed
    /// its instance running with healthy checks.
    pub(crate) paused_ticks: u32,
    /// Whether a warmed survey of the standby-silence scenario read H5 live on a report it held.
    pub(crate) silent_live: bool,
    /// Each reconciler's consecutive ticks, ending at its latest, whose status reported the zone host hold, by actor.
    pub(crate) zone_held: BTreeMap<usize, u32>,
    /// The rounds since the hosts started, the clock of [`Designation::round`], of the ticks whose status reported the
    /// zone host hold, over the whole run.
    pub(crate) zone_held_rounds: Vec<u64>,
    pub(crate) slot_moved: Option<(u32, u64, u64)>,
    /// The operator's flip across loop 0's attach record of the faulted cell's standby ([`Fleet::flip_across`]).
    pub(crate) across: Option<Across>,
    pub(crate) retired: Vec<u64>,
    pub(crate) effects: (u64, u64),
    /// The cap warning, (cap, shards), of each reconciler whose latest tick status reported one, by actor.
    pub(crate) cap_below: BTreeMap<usize, (usize, usize)>,
    /// The ticks whose status part lists the exception row of cell 5's shard, the standby-target scenario's s5,
    /// with its standby past the zone's standby target ([`Fleet::count_past_target`]).
    pub(crate) past_target: u32,
    settled_effects: Option<(u64, u64)>,
    /// The last settle-phase turn on which a reclaim was due ([`Fleet::unwinding`](super::Fleet::unwinding)).
    pub(crate) unwound_at: u64,
    seq: u64,
}

impl ReconLog {
    pub(super) fn refuse(&mut self, shard: u32, refused: Refused) -> u64 {
        self.seq += 1;
        self.refusals.push((self.seq, shard, refused));
        self.seq
    }

    pub(super) fn block(&mut self, shard: u32, blocker: Blocker, refusal: Option<u64>) {
        self.seq += 1;
        self.blockers.push((self.seq, shard, blocker, refusal));
    }

    pub(crate) fn enter(&mut self, shard: u32, refused: Refused, blocker: Blocker) {
        let refusal = self.refuse(shard, refused);
        self.block(shard, blocker, Some(refusal));
    }

    /// Records the cap warning of reconciler `r`'s tick status as `r`'s latest.
    pub(super) fn cap_below_by(&mut self, r: usize, status: &ZoneStatus) {
        match status.cap_below {
            Some(below) => self.cap_below.insert(r, (below.cap, below.shards)),
            None => self.cap_below.remove(&r),
        };
    }

    /// Records whether reconciler `r`'s tick status reports the zone host hold, at `round` since the hosts started.
    pub(super) fn held_by(&mut self, r: usize, status: &ZoneStatus, round: u64) {
        let held = status.holds.zone_host;
        let ticks = self.zone_held.entry(r).or_default();
        *ticks = if held { *ticks + 1 } else { 0 };
        if held {
            self.zone_held_rounds.push(round);
        }
    }

    /// The cap warning, (cap, shards), of reconciler `r`'s latest tick status.
    pub(crate) fn cap_below_of(&self, r: usize) -> Option<(usize, usize)> {
        self.cap_below.get(&r).copied()
    }

    /// The consecutive ticks of reconciler `r`, ending at its latest, whose status reports the zone host hold.
    pub(crate) fn held_ticks_of(&self, r: usize) -> u32 {
        self.zone_held.get(&r).copied().unwrap_or(0)
    }

    /// The longest [`ReconLog::held_ticks_of`] of any reconciler.
    pub(crate) fn held_ticks(&self) -> u32 {
        self.zone_held.values().copied().max().unwrap_or(0)
    }

    /// The fixpoint count starts at the first settle sample whose `settled` and `quiet` are both true, and a sample
    /// with an unsettled shard ends it. A planned step while
    /// every shard stays settled keeps the count, so its writes and calls count against LOOP-FIXPOINT. A count that
    /// held a write or a call at its last settled sample stays in `breach` when it ends, so a later quiet count
    /// leaves the rule failed; the writes and calls of the round whose sample is unsettled answer that shard and
    /// stay outside both.
    pub(crate) fn sample(&mut self, settled: bool, quiet: bool) {
        match (settled, quiet, self.settled_effects) {
            (true, true, None) => self.settled_effects = Some(self.effects),
            (false, ..) => {
                let counted = self
                    .after_settle
                    .filter(|(writes, calls)| writes + calls > 0);
                self.breach = self.breach.or(counted);
                self.settled_effects = None;
                self.fixpoint_ticks = 0;
            }
            _ => {}
        }
        self.after_settle = (self.settled_effects)
            .map(|(writes, calls)| (self.effects.0 - writes, self.effects.1 - calls));
    }

    pub(crate) fn tick_after_settle(&mut self) {
        self.fixpoint_ticks += u32::from(self.settled_effects.is_some());
    }

    /// The held designation surveys a later tick's actuation discarded as `Overrun`.
    pub(crate) fn expired(&self) -> usize {
        let refused = self.refusals.iter();
        let overrun = |refused: &&(u64, u32, Refused)| {
            matches!(
                refused.2,
                Refused::Discarded(Step::Designate { .. }, Discard::Overrun)
            )
        };
        refused.filter(overrun).count()
    }

    pub(crate) fn stale(&self) -> usize {
        let refused = self.refusals.iter();
        refused
            .filter(|(_, _, refused)| {
                matches!(
                    refused,
                    Refused::Step(Step::Designate { .. }, Verdict::Wait(Reason::Moved))
                        | Refused::Discarded(Step::Designate { .. }, _)
                )
            })
            .count()
    }
}

/// The committed versions of `key` past its first `from` whose value equals the version before it.
pub(crate) fn unchanged_versions(store: &Shared, key: &Key, from: usize) -> u32 {
    let store = store.0.borrow();
    let versions = store.versions(key);
    let pairs = versions.windows(2).skip(from.saturating_sub(1));
    pairs.filter(|pair| pair[0].value == pair[1].value).count() as u32
}

/// Counts each request it forwards in `counts`, by key.
pub(crate) struct Counted<S> {
    pub(crate) inner: S,
    pub(crate) counts: Rc<RefCell<BTreeMap<Key, u64>>>,
}

impl<S: Store> Store for Counted<S> {
    fn read(&mut self, key: &Key) -> Result<Option<Item>, Unavailable> {
        *self.counts.borrow_mut().entry(*key).or_default() += 1;
        self.inner.read(key)
    }

    fn write(&mut self, key: &Key, write: &Write) -> Written {
        *self.counts.borrow_mut().entry(*key).or_default() += 1;
        self.inner.write(key, write)
    }

    fn namespace(&self) -> Namespace {
        self.inner.namespace()
    }

    fn request_us(&self) -> Option<u64> {
        self.inner.request_us()
    }
}

impl<S: Armed> Armed for Counted<S> {
    fn arm_next(&mut self, arm: Arm) -> usize {
        self.inner.arm_next(arm)
    }

    fn disarm(&mut self, before: usize) {
        self.inner.disarm(before);
    }
}

/// The effect a crash-table cell's arm waits for. `Write` takes the write to the key after skipping the count of
/// earlier writes to it; `Spare` takes a write to a volume record the run did not seed, after skipping the count;
/// `Reserve` takes the census write that names a new host in the shard's slot; `Attach` takes the attach request of
/// the volume.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) enum Aim {
    Write(Key, u32),
    Spare(u32),
    Reserve(Zone, crate::net::ownership::Shard),
    /// An attach request on the volume for an instance an attach record of that volume by the incarnation named.
    Attach(VolumeId),
    /// A write of the volume's record that adds an attach entry.
    AttachRecord(VolumeId),
    /// A write of the shard's record that names a standby the current record does not name.
    Designation(crate::net::ownership::Shard),
    /// A write of the shard's record that raises its generation over the current record's.
    Flip(crate::net::ownership::Shard),
}

/// The value a write commits.
fn written(write: &Write) -> &[u8] {
    match write {
        Write::Create(value) | Write::Exact { value, .. } => value,
    }
}

/// The instance of the attach entry `write` adds to `volume`'s record, which `before` holds, both values decoding as
/// records of `volume`: `None` for a write that adds none, and for a prior value that decodes as no record of
/// `volume`, which is no record the write adds an entry to.
fn recorded_attach(before: Option<&Item>, write: &Write, volume: VolumeId) -> Option<InstanceId> {
    use crate::failover::records::EventKind;
    let record = |bytes: &[u8]| {
        VolumeRecord::decode(bytes)
            .ok()
            .filter(|record| record.volume == volume)
    };
    let after = record(written(write))?;
    let earlier = match before {
        None => None,
        Some(item) => Some(record(&item.value)?),
    };
    let seen = |seq: u32| {
        (earlier.iter()).any(|record| record.events.iter().any(|event| event.seq == seq))
    };
    let added =
        (after.events.iter()).find(|event| event.kind == EventKind::Attach && !seen(event.seq))?;
    added.instance
}

/// Whether `write` raises the generation of `shard`'s record over `before`, the current record, both values decoding
/// as records of `shard`. A write-back of the record unchanged is no flip.
fn flips(before: Option<&Item>, write: &Write, shard: crate::net::ownership::Shard) -> bool {
    let record = |bytes: &[u8]| {
        ShardRecord::decode(bytes)
            .ok()
            .filter(|record| record.shard == shard)
    };
    let prior = before.and_then(|item| record(&item.value));
    let after = record(written(write));
    prior
        .zip(after)
        .is_some_and(|(prior, after)| after.generation > prior.generation)
}

/// Whether `write` names a standby on `shard`'s record that `before`, the current record, does not name, both values
/// decoding as records of `shard`; a prior value that decodes as no record of `shard` makes no designation.
fn designates(before: Option<&Item>, write: &Write, shard: crate::net::ownership::Shard) -> bool {
    let record = |bytes: &[u8]| {
        ShardRecord::decode(bytes)
            .ok()
            .filter(|record| record.shard == shard)
    };
    let Some(after) = record(written(write)) else {
        return false;
    };
    let earlier = match before {
        None => None,
        Some(item) => match record(&item.value) {
            Some(prior) => prior.standby,
            None => return false,
        },
    };
    after.standby.is_some() && after.standby != earlier
}

/// The entries the volume record `after` holds at `kind` and `before` held at another kind, each with its volume, its
/// number and its host.
fn moved_to(
    before: Option<&Item>,
    after: &[u8],
    kind: crate::failover::records::EventKind,
) -> Vec<(VolumeId, u32, Host)> {
    let (Some(before), Ok(after)) = (before, VolumeRecord::decode(after)) else {
        return Vec::new();
    };
    let Ok(earlier) = VolumeRecord::decode(&before.value) else {
        return Vec::new();
    };
    let was = |seq: u32| (earlier.events.iter()).find(|event| event.seq == seq);
    (after.events.iter())
        .filter(|event| event.kind == kind && was(event.seq).is_some_and(|e| e.kind != kind))
        .map(|event| (after.volume, event.seq, event.host))
        .collect()
}

/// The store's commits over every key, and the count of held writes that later requests applied.
fn tally(shared: &Shared) -> (usize, usize) {
    let store = shared.0.borrow();
    let commits = store.keys().map(|key| store.commit_count(key)).sum();
    (commits, store.drained.len())
}

/// A case's change of a survey, or its look at one.
pub(crate) type Edit = Box<dyn FnOnce(&mut Survey)>;

/// One request of a loop incarnation: an answered listing of a volume's attachments, a read of a store record, or a
/// write of one.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) enum Asked {
    Listing(VolumeId),
    Read(Key),
    Write,
}

/// The attach entry an end ends: its shard, the shard's active volume, its number in the volume's record and its host.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) struct Ended {
    pub(crate) shard: crate::net::ownership::Shard,
    pub(crate) volume: VolumeId,
    pub(crate) seq: u32,
    pub(crate) host: Host,
}

/// The ends `survey`'s plan asks for, each with the entry its survey read.
fn planned_ends(survey: &Survey) -> Vec<Ended> {
    let view = survey.observation().zone.as_ref().ok();
    let ended = |step: &Step| {
        let Step::End { shard, host, .. } = *step else {
            return None;
        };
        let held = view?.shards.iter().find(|held| held.shard == shard)?;
        let active = &held.records.as_ref().ok()?.as_ref()?.active;
        let (seq, _) = active.latest_entry(host)?;
        let volume = active.volume;
        Some(Ended {
            shard,
            volume,
            seq,
            host,
        })
    };
    survey.plan().steps.iter().filter_map(ended).collect()
}

/// The releases `survey`'s plan asks for of an entry of the surveyed record's standby, by shard and active volume.
fn planned_releases(survey: &Survey) -> Vec<(crate::net::ownership::Shard, VolumeId)> {
    let view = survey.observation().zone.as_ref().ok();
    let named = |step: &Step| {
        let Step::ReleaseAttach { shard, host } = *step else {
            return None;
        };
        let held = view?.shards.iter().find(|held| held.shard == shard)?;
        let record = &held.records.as_ref().ok()?.as_ref()?.record;
        (record.standby == Some(host)).then_some((shard, record.active))
    };
    survey.plan().steps.iter().filter_map(named).collect()
}

/// The effect state of one loop incarnation. `writes` and `calls` count its store writes and its attach, detach and
/// create calls since the last actuation; `taken` holds the (before, after) counts of the effect the arm cut, in
/// commits of the written key for a store write and in attachment-listing length for an attach request; `dead` is set
/// once the arm fired, after which every request of the incarnation fails; `condition` counts census writes refused
/// on their version condition. `hook` runs once
/// at the first read of its key, after a read of `after` when that is set; `read` is the key the incarnation last
/// read. `before` runs once at the first write of its key, ahead of the store's receipt of that write.
#[derive(Default)]
pub(crate) struct Effected {
    pub(crate) writes: u64,
    pub(crate) calls: u64,
    pub(crate) aim: Option<(Aim, Arm)>,
    pub(crate) known: Vec<VolumeId>,
    pub(crate) taken: Option<(usize, usize)>,
    pub(crate) dead: bool,
    pub(crate) condition: u32,
    /// The volume and instance of each attach entry a write of this incarnation added while an `Attach` aim stood. A
    /// write the store refused lists none; a write with an unknown reply lists its entry, since it can commit inside
    /// its request or apply inside a later one.
    pub(crate) recorded: Vec<(VolumeId, InstanceId)>,
    /// The attach entries this incarnation's writes moved to `Ended` by a commit inside their own request, a commit
    /// with an unknown reply included, each read against the version the commit replaced. A write the store holds
    /// and applies inside a later request lists nothing, whichever client sent it.
    pub(crate) ended: Vec<(VolumeId, Host)>,
    /// The incarnation's last four requests, the newest last. An attach, detach or create call clears them.
    pub(crate) asked: [Option<Asked>; 4],
    /// The ends the actuated plan asks for and whose write-back `backs` does not hold yet.
    pub(crate) ends: Vec<Ended>,
    /// The shard and the active volume of each release the actuated plan asks for of an entry of the record's own
    /// standby. Such a release can open with a write-back.
    pub(crate) releases: Vec<(crate::net::ownership::Shard, VolumeId)>,
    /// The entry the incarnation's last request ended by a write the store acknowledged. An end that got another
    /// reply to that write returns there and writes no shard record.
    pub(crate) ending: Option<(VolumeId, u32, Host)>,
    /// The shard write-backs the actor's own ends sent, each with its entry and its serial in the store
    /// (`SimStore::writer`), whatever the reply: a write-back the store parks or holds commits behind other
    /// requests, or after a restart, under the same serial. An end sends its write-back directly behind the write
    /// that ended its entry or, over an entry it finds ended, directly behind its reads of the volume record and the
    /// shard record. A confirmation ahead of a detach lists the volume's attachments between those two reads.
    pub(crate) backs: Vec<(Ended, u64)>,
    /// The confirmations the incarnation wrote since the last logged actuation: the shard and the volume of each, and
    /// whether the store acknowledged it. Each is a write of a shard record directly behind a read of it. Ahead of a
    /// detach, a listing of the active volume precedes that read. Behind a refused end, the end's reread of the shard
    /// record and a read of the volume record do. At the opening of a release of `releases`, any request does.
    pub(crate) confirmations: Vec<(crate::net::ownership::Shard, VolumeId, bool)>,
    /// The attach entries this incarnation's committed writes moved to `Gone`, under the rule of `ended`.
    pub(crate) gone: Vec<(VolumeId, Host)>,
    pub(crate) hook: Option<(Key, Box<dyn FnOnce()>)>,
    pub(crate) before: Option<(Key, Box<dyn FnOnce()>)>,
    pub(crate) after: Option<Key>,
    pub(crate) read: Option<Key>,
    /// The next read of this shard's record that returns a value returns the record as [`super::Stale`] names it:
    /// the version before its last, or its current version under [`super::OTHER_NAMESPACE`]; that read clears the aim.
    pub(crate) stale: Option<(crate::net::ownership::Shard, super::Stale)>,
    /// Whether a read served the aim.
    pub(crate) stale_served: bool,
    /// `listings` holds a snapshot of the zone double's attachment listings.
    pub(crate) listings: Option<Listings>,
    pub(crate) stall: Option<Option<VolumeId>>,
    /// The clock of the incarnation's next actuation reads a tick later behind its entry, so the actuation overruns
    /// at its first call.
    pub(crate) overruns: bool,
    /// Runs once on the survey of the incarnation's next turn, ahead of its actuation.
    pub(crate) edit: Option<Edit>,
    pub(crate) stalled: Option<(VolumeId, InstanceId)>,
}

/// `Listings` captures the double's next attachment listing result for each listed or scripted volume.
#[derive(Debug, Clone, Default)]
pub(crate) struct Listings(BTreeMap<VolumeId, Result<Vec<String>, Unlisted>>);

impl Effected {
    fn ask(&mut self, asked: Asked) {
        self.asked.rotate_left(1);
        self.asked[3] = Some(asked);
    }

    /// Logs the write the incarnation sent on `shard`'s record, its serial in the store, its value and whether the
    /// store acknowledged it, by the requests ahead of it: as an end's write-back in `backs`, as a confirmation in
    /// `confirmations`, as both where the end writes the record back a second time, or not at all. `ended` tells whether the stored volume record shows an entry
    /// ended.
    fn shard_written(
        &mut self,
        (shard, serial): (crate::net::ownership::Shard, u64),
        (value, acknowledged): (&[u8], bool),
        ended: impl Fn(&Ended) -> bool,
    ) {
        let Ok(record) = ShardRecord::decode(value) else {
            return;
        };
        let (key, volume) = (Key::Shard(shard), record.active);
        let of = |end: &Ended| (end.shard, end.volume) == (shard, volume);
        let [first, second, ahead, Some(last)] = self.asked else {
            return;
        };
        // An end whose own write was refused rereads the shard record, and then the volume record.
        let reread = (first, second) == (Some(Asked::Write), Some(Asked::Read(key)));
        let end = match (ahead, last) {
            (_, Asked::Write) => {
                (self.ending)
                    .filter(|(of, ..)| *of == volume)
                    .map(|(volume, seq, host)| Ended {
                        shard,
                        volume,
                        seq,
                        host,
                    })
            }
            (Some(Asked::Read(read)), Asked::Read(at))
                if reread && (read, at) == (Key::Volume(volume), key) =>
            {
                self.confirmations.push((shard, volume, acknowledged));
                let sent = self.backs.last().map(|(end, _)| *end);
                sent.filter(|end| of(end) && ended(end))
            }
            (Some(Asked::Read(read)), Asked::Read(at))
                if (read, at) == (Key::Volume(volume), key) =>
            {
                self.ends.iter().find(|end| of(end) && ended(end)).copied()
            }
            (Some(Asked::Listing(listed)), Asked::Read(at)) if (listed, at) == (volume, key) => {
                self.confirmations.push((shard, volume, acknowledged));
                None
            }
            (_, Asked::Read(at)) if at == key && self.releases.contains(&(shard, volume)) => {
                self.confirmations.push((shard, volume, acknowledged));
                None
            }
            _ => None,
        };
        if let Some(end) = end {
            self.ends.retain(|planned| *planned != end);
            self.backs.push((end, serial));
        }
    }
}

impl Listings {
    pub(crate) fn of(double: &ZoneDouble) -> Self {
        let listed = double.volumes.iter().map(|listed| listed.volume);
        let volumes = listed.chain(double.faults.listings.keys().copied());
        Self(
            volumes
                .map(|volume| (volume, double.next_listing(volume)))
                .collect(),
        )
    }

    /// `of_volume` matches the double's `Err(Unlisted)` fallback for a missing volume.
    fn of_volume(&self, volume: &VolumeId) -> Result<Vec<String>, Unlisted> {
        self.0.get(volume).cloned().unwrap_or(Err(Unlisted))
    }
}

/// A loop incarnation's crash boundary over the counted shared store: once the incarnation's arm fired, every read
/// is unavailable and every write unknown, and neither reaches the tally or the store.
pub(crate) struct Crashing {
    pub(crate) store: Counted<Shared>,
    pub(crate) effects: Rc<RefCell<Effected>>,
}

/// Whether `write` names a new host in `shard`'s slot of the census `current` holds, both values decoding as censuses
/// of `zone`; a prior value that decodes as no census of `zone` makes no reservation.
fn reserves(
    current: Option<&Item>,
    write: &Write,
    (zone, shard): (Zone, crate::net::ownership::Shard),
) -> bool {
    let census = |bytes: &[u8]| {
        Census::decode(bytes)
            .ok()
            .filter(|census| census.zone() == zone)
    };
    let Some(proposed) = census(written(write)) else {
        return false;
    };
    let prior = match current {
        None => None,
        Some(item) => match census(&item.value) {
            Some(prior) => prior.slot(shard).map(|entry| entry.host),
            None => return false,
        },
    };
    let host = proposed.slot(shard).map(|entry| entry.host);
    host.is_some() && host != prior
}

impl Store for Crashing {
    fn read(&mut self, key: &Key) -> Result<Option<Item>, Unavailable> {
        if self.effects.borrow().dead {
            return Err(Unavailable);
        }
        let mut read = self.store.read(key);
        let aimed = self.effects.borrow().stale;
        // An unavailable reply stands, and the aim waits for a read that returns a value.
        if let (Some((shard, stale)), Key::Shard(of), true) = (aimed, key, read.is_ok())
            && *of == shard
        {
            let store = self.store.inner.0.borrow();
            let versions = store.versions(key);
            let served = match stale {
                super::Stale::Namespace => versions.last().cloned().map(|mut item| {
                    let record = ShardRecord::decode(&item.value).expect("a stored shard record");
                    let other = ShardRecord {
                        namespace: super::OTHER_NAMESPACE,
                        ..record
                    };
                    item.value = other.encode();
                    item
                }),
                super::Stale::Record if versions.len() >= 2 => {
                    Some(versions[versions.len() - 2].clone())
                }
                _ => None,
            };
            if let Some(item) = served {
                drop(store);
                let mut effects = self.effects.borrow_mut();
                (effects.stale, effects.stale_served) = (None, true);
                read = Ok(Some(item));
            }
        }
        let due = {
            let effects = self.effects.borrow();
            let follows = effects
                .after
                .is_none_or(|after| effects.read == Some(after));
            follows && matches!(&effects.hook, Some((at, _)) if at == key)
        };
        {
            let mut effects = self.effects.borrow_mut();
            effects.read = Some(*key);
            effects.ask(Asked::Read(*key));
        }
        let hook = match due {
            true => self.effects.borrow_mut().hook.take(),
            false => None,
        };
        if let Some((_, then)) = hook {
            then();
        }
        read
    }

    fn write(&mut self, key: &Key, write: &Write) -> Written {
        if self.effects.borrow().dead {
            return Written::Unknown;
        }
        let due = matches!(&self.effects.borrow().before, Some((at, _)) if at == key);
        let before = match due {
            true => self.effects.borrow_mut().before.take(),
            false => None,
        };
        if let Some((_, then)) = before {
            then();
        }
        let shared = &self.store.inner;
        let current = |store: &Shared, key: &Key| store.0.borrow().current(key).cloned();
        let before = current(shared, key);
        let added = match (self.effects.borrow().aim, key) {
            (Some((Aim::Attach(_), _)), Key::Volume(volume)) => {
                recorded_attach(before.as_ref(), write, *volume).map(|instance| (*volume, instance))
            }
            _ => None,
        };
        let arm = {
            let mut effects = self.effects.borrow_mut();
            effects.writes += 1;
            let spare = matches!(key, Key::Volume(volume) if !effects.known.contains(volume));
            let aimed = match &mut effects.aim {
                Some((Aim::Write(at, skip), arm)) if at == key => Some((Some(skip), *arm)),
                Some((Aim::Spare(skip), arm)) if spare => Some((Some(skip), *arm)),
                Some((Aim::Reserve(zone, shard), arm))
                    if *key == Key::Standbys(*zone)
                        && reserves(before.as_ref(), write, (*zone, *shard)) =>
                {
                    Some((None, *arm))
                }
                Some((Aim::AttachRecord(volume), arm))
                    if *key == Key::Volume(*volume)
                        && recorded_attach(before.as_ref(), write, *volume).is_some() =>
                {
                    Some((None, *arm))
                }
                Some((Aim::Designation(shard), arm))
                    if *key == Key::Shard(*shard) && designates(before.as_ref(), write, *shard) =>
                {
                    Some((None, *arm))
                }
                Some((Aim::Flip(shard), arm))
                    if *key == Key::Shard(*shard) && flips(before.as_ref(), write, *shard) =>
                {
                    Some((None, *arm))
                }

                _ => None,
            };
            match aimed {
                Some((Some(skip), _)) if *skip > 0 => {
                    *skip -= 1;
                    None
                }
                Some((_, arm)) => {
                    effects.aim = None;
                    effects.dead = true;
                    Some(arm)
                }
                None => None,
            }
        };
        let commits = shared.0.borrow().commit_count(key);
        let (stored, drained) = tally(shared);
        let outcome = match arm {
            Some(arm) => {
                let held = self.store.arm_next(arm);
                let outcome = self.store.write(key, write);
                self.store.disarm(held);
                let after = self.store.inner.0.borrow().commit_count(key);
                self.effects.borrow_mut().taken = Some((commits, after));
                outcome
            }
            None => self.store.write(key, write),
        };
        let mut effects = self.effects.borrow_mut();
        if !matches!(outcome, Written::NotCommitted(_)) {
            effects.recorded.extend(added);
        }
        let condition = Written::NotCommitted(StoreRefusal::Condition);
        let census = matches!(key, Key::Standbys(_));
        effects.condition += u32::from(census && outcome == condition);
        let shared = &self.store.inner;
        // The request's commits are those of the held writes it applied and its own, so the difference is this
        // write's commit.
        let held = {
            let store = shared.0.borrow();
            let applied = store.drained[drained..].iter();
            applied
                .filter(|outcome| matches!(outcome, Written::Committed(_)))
                .count()
        };
        let committed = tally(shared).0 - stored > held;
        let acknowledged = matches!(outcome, Written::Committed(_));
        if let Key::Shard(shard) = key {
            let serial = shared.0.borrow().received();
            let ended = |end: &Ended| {
                use crate::failover::records::EventKind;
                let volume = current(shared, &Key::Volume(end.volume));
                let volume = volume.and_then(|item| VolumeRecord::decode(&item.value).ok());
                let event = volume.and_then(|volume| volume.event(end.seq).cloned());
                event.is_some_and(|event| event.kind != EventKind::Attach)
            };
            effects.shard_written((*shard, serial), (written(write), acknowledged), ended);
        }
        effects.ending = None;
        effects.ask(Asked::Write);
        if committed && matches!(key, Key::Volume(_)) {
            use crate::failover::records::EventKind;
            // The write's commit is the key's last, after the held writes of its request, and it replaced the
            // version before it.
            let store = shared.0.borrow();
            let replaced = store.versions(key).iter().rev().nth(1);
            let moved = |kind| moved_to(replaced, written(write), kind);
            let named = |(volume, _, host)| (volume, host);
            let ended = moved(EventKind::Ended);
            if acknowledged && let Some(&(volume, seq, host)) = ended.first() {
                effects.ending = Some((volume, seq, host));
            }
            effects.ended.extend(ended.into_iter().map(named));
            let gone = moved(EventKind::Gone);
            effects.gone.extend(gone.into_iter().map(named));
        }
        outcome
    }

    fn namespace(&self) -> Namespace {
        self.store.namespace()
    }

    fn request_us(&self) -> Option<u64> {
        self.store.request_us()
    }
}

impl Armed for Crashing {
    fn arm_next(&mut self, arm: Arm) -> usize {
        self.store.arm_next(arm)
    }

    fn disarm(&mut self, before: usize) {
        self.store.disarm(before);
    }
}

/// A loop incarnation's calls on its zone double, through the incarnation's effect state: after the arm fired every
/// call fails unknown and reaches no double.
pub(crate) struct Effects<'a> {
    pub(crate) zone: &'a mut ZoneDouble,
    pub(crate) effects: Rc<RefCell<Effected>>,
    /// The deploy phase's transport, in a scenario whose duties take planned requests.
    pub(crate) requests: Option<super::waves::Sink>,
    /// Whether the zone's control plane is down.
    pub(crate) down: bool,
    /// The calls the outage failed.
    pub(crate) refused: u32,
    /// The create, attach and detach requests the loop sent through these effects, whatever their reply: a dead
    /// incarnation's and those the control plane's outage refused included.
    pub(crate) sent: [u32; 3],
}

impl Effects<'_> {
    /// Counts an attach, detach or create call of a live incarnation and returns the arm aimed at it, or `None` for
    /// a call that fails unknown: every call of a dead incarnation, and every call while the control plane is down,
    /// which counts as refused and leaves the arm aimed.
    fn call(&mut self, attaching: Option<(VolumeId, &InstanceId)>) -> Option<Option<Arm>> {
        let mut effects = self.effects.borrow_mut();
        if effects.dead {
            return None;
        }
        effects.calls += 1;
        effects.asked = [None; 4];
        if self.down {
            self.refused += 1;
            return None;
        }
        let recorded = |volume: VolumeId, instance: &InstanceId| {
            (effects.recorded.iter()).any(|(of, by)| *of == volume && by == instance)
        };
        match (effects.aim, attaching) {
            (Some((Aim::Attach(at), arm)), Some((volume, instance)))
                if at == volume && recorded(volume, instance) =>
            {
                effects.aim = None;
                effects.dead = true;
                Some(Some(arm))
            }
            _ => Some(None),
        }
    }

    /// `relist` refreshes the zone double's attachment snapshot when `Effected::listings` is `Some`.
    pub(crate) fn relist(&mut self) {
        let mut effects = self.effects.borrow_mut();
        if effects.listings.is_some() {
            effects.listings = Some(Listings::of(self.zone));
        }
    }
}

impl ControlPlane for Effects<'_> {
    fn attachments(&mut self, volume: &VolumeId) -> Result<Vec<String>, Unlisted> {
        if self.effects.borrow().dead {
            return Err(Unlisted);
        }
        let listed = ControlPlane::attachments(self.zone, volume);
        self.relist();
        if listed.is_ok() {
            self.effects.borrow_mut().ask(Asked::Listing(*volume));
        }
        listed
    }
}

impl Provider for Effects<'_> {
    fn create(&mut self, token: &str, layout: Layout) -> Result<VolumeId, CreateError> {
        self.sent[0] += 1;
        match self.call(None) {
            None => Err(CreateError::Unknown),
            Some(_) => {
                let created = Provider::create(self.zone, token, layout);
                self.relist();
                created
            }
        }
    }

    fn admits(&self, layout: &Layout) -> Result<(), crate::failover::records::LayoutRefusal> {
        Provider::admits(&*self.zone, layout)
    }

    fn read_volume(
        &mut self,
        volume: VolumeId,
    ) -> Result<crate::failover::loss::ListedLayout, Unlisted> {
        Provider::read_volume(self.zone, volume)
    }
}

impl Attacher for Effects<'_> {
    /// An aimed request reaches the zone double once, under the double's own fault for the cell's ending, so the
    /// double logs it and checks its order whether or not it lands.
    fn attach(&mut self, volume: VolumeId, instance: InstanceId) -> AttachReply {
        let reply = self.attach_aimed(volume, instance);
        self.relist();
        reply
    }

    fn detach(&mut self, witness: Witness<'_>) -> DetachReply {
        self.sent[2] += 1;
        match self.call(None) {
            None => DetachReply::Unknown,
            Some(_) => {
                let reply = Attacher::detach(self.zone, witness);
                self.relist();
                reply
            }
        }
    }
}

impl Effects<'_> {
    fn attach_aimed(&mut self, volume: VolumeId, instance: InstanceId) -> AttachReply {
        use crate::failover::zone_loop::tests::world::AttachFault;
        self.sent[1] += 1;
        let stalls = {
            let effects = self.effects.borrow();
            let armed = effects
                .stall
                .is_some_and(|only| only.is_none_or(|of| of == volume));
            armed && !effects.dead && !self.down
        };
        if stalls {
            {
                let mut effects = self.effects.borrow_mut();
                effects.calls += 1;
                effects.stall = None;
                effects.dead = true;
                effects.stalled = Some((volume, instance));
            }
            let unlanded = AttachFault::Unknown { attached: false };
            self.zone.faults.attach.push_front(unlanded);
            return Attacher::attach(self.zone, volume, instance);
        }
        if !self.effects.borrow().dead
            && !self.down
            && super::held_attach::refuses(volume, instance)
        {
            self.zone.faults.attach.push_front(AttachFault::Refuse);
        }
        let listed = |zone: &mut ZoneDouble| {
            ControlPlane::attachments(zone, &volume)
                .ok()
                .map(|l| l.len())
        };
        let arm = match self.call(Some((volume, &instance))) {
            None => return AttachReply::Unknown,
            Some(None) => return Attacher::attach(self.zone, volume, instance),
            Some(Some(arm)) => arm,
        };
        let before = listed(self.zone);
        let fault = match arm {
            Arm::Pass => None,
            Arm::Timeout { commit } => Some(AttachFault::Unknown { attached: commit }),
            other => panic!("an attach cell's arm {other:?}"),
        };
        if let Some(fault) = fault {
            self.zone.faults.attach.push_front(fault);
        }
        let reply = Attacher::attach(self.zone, volume, instance);
        // The cut's effect is the change of a listing both reads returned.
        self.effects.borrow_mut().taken = before.zip(listed(self.zone));
        reply
    }
}

/// Any effect call during the held survey's actuation panics through `Unreached` and fails the run.
struct Unreached;

impl ControlPlane for Unreached {
    fn attachments(&mut self, _: &VolumeId) -> Result<Vec<String>, Unlisted> {
        panic!("an unreached control plane's attachment listing was called")
    }
}

impl Provider for Unreached {
    fn create(&mut self, _: &str, _: Layout) -> Result<VolumeId, CreateError> {
        panic!("an unreached provider's create was called")
    }
}

impl RequestSink for Unreached {
    fn deliver(&mut self, _: Host, _: &[u8; REQUEST_LEN]) -> Delivery {
        panic!("an unreached request sink's delivery was called")
    }
}

impl RequestSink for Effects<'_> {
    fn deliver(&mut self, host: Host, request: &[u8; REQUEST_LEN]) -> Delivery {
        match &mut self.requests {
            Some(sink) => sink.deliver(host, request),
            None => Delivery::Unknown,
        }
    }
}

impl Attacher for Unreached {
    fn attach(&mut self, _: VolumeId, _: InstanceId) -> AttachReply {
        panic!("an unreached attacher's attach was called")
    }

    fn detach(&mut self, _: Witness<'_>) -> DetachReply {
        panic!("an unreached attacher's detach was called")
    }
}

/// `RaceCalls` serves reconciler 1's actuation during the race. `attachments` returns `Err(Unlisted)` when reconciler
/// 1's incarnation is dead; otherwise it reads reconciler 0's `Effected::listings` snapshot. Every create, delivery,
/// attach and detach panics through [`Unreached`].
pub(crate) struct RaceCalls {
    /// Reconciler 0's effect state, which holds the snapshot.
    pub(crate) zone: Rc<RefCell<Effected>>,
    /// Reconciler 1's effect state.
    pub(crate) own: Rc<RefCell<Effected>>,
}

impl ControlPlane for RaceCalls {
    fn attachments(&mut self, volume: &VolumeId) -> Result<Vec<String>, Unlisted> {
        if self.own.borrow().dead {
            return Err(Unlisted);
        }
        let zone = self.zone.borrow();
        let listings = zone.listings.as_ref();
        let listings = listings.expect("the zone double's listings, held while the race is armed");
        let listed = listings.of_volume(volume);
        if listed.is_ok() {
            self.own.borrow_mut().ask(Asked::Listing(*volume));
        }
        listed
    }
}

impl Provider for RaceCalls {
    fn create(&mut self, token: &str, layout: Layout) -> Result<VolumeId, CreateError> {
        Provider::create(&mut Unreached, token, layout)
    }
}

impl RequestSink for RaceCalls {
    fn deliver(&mut self, host: Host, request: &[u8; REQUEST_LEN]) -> Delivery {
        RequestSink::deliver(&mut Unreached, host, request)
    }
}

impl Attacher for RaceCalls {
    fn attach(&mut self, volume: VolumeId, instance: InstanceId) -> AttachReply {
        Attacher::attach(&mut Unreached, volume, instance)
    }

    fn detach(&mut self, witness: Witness<'_>) -> DetachReply {
        Attacher::detach(&mut Unreached, witness)
    }
}

pub(crate) type Raced = Rc<RefCell<Option<(Loop, Survey, Vec<Outcome>)>>>;

/// The outcomes of the parked writes that the write hook of [`Fleet::flip_across`] released, once it ran.
pub(crate) type Released = Rc<RefCell<Option<Vec<Written>>>>;

/// A store that parks each write of `key`: the shared store keeps the write unapplied until its release, and the
/// writer's reply is unknown (`Arm::Hold`). Every other request passes to `inner`.
pub(crate) struct Parking<S> {
    pub(crate) inner: S,
    pub(crate) key: Key,
}

impl<S: Store + Armed> Store for Parking<S> {
    fn read(&mut self, key: &Key) -> Result<Option<Item>, Unavailable> {
        self.inner.read(key)
    }

    fn write(&mut self, key: &Key, write: &Write) -> Written {
        if *key != self.key {
            return self.inner.write(key, write);
        }
        let held = self.inner.arm_next(Arm::Hold);
        let outcome = self.inner.write(key, write);
        self.inner.disarm(held);
        outcome
    }

    fn namespace(&self) -> Namespace {
        self.inner.namespace()
    }

    fn request_us(&self) -> Option<u64> {
        self.inner.request_us()
    }
}

/// The flip the operator made across loop 0's `RecordAttach` step in [`Scenario::StandbyAcrossFlip`]: the shard, the
/// volume the flip displaced, the host the step records and the round, since the hosts started, of the tick whose
/// actuation released the flip's parked shard write, or of the operator's act while the write stays parked.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) struct Across {
    pub(crate) shard: u32,
    pub(crate) volume: VolumeId,
    pub(crate) host: Host,
    pub(crate) round: u64,
    /// Whether the flip's parked write committed at its release, ahead of the step's volume write, and the displaced
    /// volume's record then gained the host's live attach entry: the step's write committed behind the flip.
    pub(crate) crossed: bool,
    /// The verdict of the step's row in the tick whose actuation released the flip.
    pub(crate) verdict: Option<Verdict>,
    /// The attach requests the zone double logged for the displaced volume from the operator's act on.
    pub(crate) requests: u32,
}

pub(crate) fn bounds() -> Bounds {
    crate::storage::gate_fixture::bounds_of(crate::storage::gate_fixture::limits())
}

pub(crate) fn loop_now(round: u64) -> u64 {
    round * ROUND_US
}

struct Stopped {
    entry: Option<u64>,
    later: u64,
}

impl Elapsed for Stopped {
    fn elapsed_us(&mut self) -> Option<u64> {
        Some(self.entry.take().unwrap_or(self.later))
    }
}

/// The floor the fleet's loops validate their detach settle time against, the harness's scaled
/// `failover::zone_loop::config::DETACH_SETTLE_FLOOR_US`: as that floor equals the longest listing hold of an owner's
/// poll (`failover::reconcile::LISTING_HOLD_US`), this one exceeds the longest listing hold of the fleet's duties
/// ([`super::duty_listing_hold_us`]), so a settle time above it covers every listing a poll judges (RELEASE-SETTLED)
/// on a tenure that steps every round.
pub(crate) const SETTLE_FLOOR_US: u64 = 20 * ROUND_US;

pub(crate) fn zone_config(zone: Zone, shards: usize, cap: usize) -> ZoneConfig {
    let held = bounds();
    let window = held.report_period().max(held.report_deadline()) + held.report_deadline() + 1;
    let owner = OwnerBounds {
        registrant_max: held.registrant_max(),
        retry_max: held.retry_max(),
        window,
        report_deadline: held.report_deadline(),
        report_period: held.report_period(),
        clock_error: 0,
    };
    let letter = char::from(b'a' + (zone.0 as u8).saturating_sub(1) % 26);
    let mut config = ZoneConfig::defaults(
        zone,
        format!("us-east-1{letter}"),
        shards,
        owner,
        PathBuf::from(format!("/etc/kestrike/zone-{}.directory", zone.0)),
        REPORT_ROUNDS * ROUND_US,
        // `Fleet::open_loop` names the controller of a wave's and a planned handoff's loop.
        Controller::Absent,
    );
    let rounds = |n: u64| n * ROUND_US;
    config.tick_us = rounds(TICK_ROUNDS);
    config.fresh_periods = 2;
    config.silent_periods = SILENT_PERIODS;
    config.stopped_dwell_us = rounds(20);
    config.impaired_dwell_us = rounds(20);
    config.attach_settle_us = rounds(5);
    config.attach_stuck_us = rounds(120);
    let hold = super::duty_listing_hold_us();
    assert!(
        hold < SETTLE_FLOOR_US,
        "the duties hold a listing {hold} us, at or above the settle floor"
    );
    config.detach_settle_us = SETTLE_FLOOR_US + ROUND_US;
    config.enroll_stuck_us = rounds(120);
    config.create_settle_us = rounds(10);
    config.standby_target_us = rounds(400);
    config.create_backoff_us = rounds(10);
    config.create_backoff_max_us = rounds(80);
    config.attach_window_us = rounds(100);
    config.population_cap = cap;
    config
}

pub(super) fn zone_double(fleet: &Fleet<'_>, zone: Zone) -> ZoneDouble {
    let mut double = ZoneDouble::new(zone);
    double.store = Some(fleet.store.clone());
    let members = fleet.topology.members.iter();
    for member in members.filter(|member| member.zone == zone) {
        double.instances.push(Instance {
            instance: member.instance,
            state: InstanceState::Running,
            system_check: StatusCheck::Ok,
            instance_check: StatusCheck::Ok,
        });
    }
    for cell in fleet
        .cells
        .iter()
        .filter(|cell| cell.placement.zone == zone && cell.reach != Reach::Instance)
    {
        let condition = VolumeCondition {
            state: ListedVolumeState::InUse,
            status: VolumeStatus::Ok,
        };
        double.volume(cell.placement.volume, condition);
        for member in cell.attached() {
            let instance = fleet.topology.members[member].instance;
            double.attach(cell.placement.volume, instance);
        }
    }
    let disks = fleet
        .disks
        .iter()
        .map(|disk| (disk, &fleet.topology.members[disk.member]));
    for (disk, of) in disks.filter(|(_, of)| of.zone == zone) {
        super::lost::list_volume(&mut double, disk, of.instance);
    }
    double
}

impl Fleet<'_> {
    pub(super) fn repairs(&self) -> bool {
        !self.reconcilers.is_empty()
    }

    pub(super) fn quiet(&self) -> bool {
        let running = self
            .reconcilers
            .iter()
            .filter(|actor| actor.status == Status::Running);
        running.into_iter().all(|actor| {
            let idle = actor.planned == 0 && actor.enrolled == 0;
            actor.zone_loop.is_some() && idle && self.round >= actor.waits
        })
    }

    pub(super) fn booted_all(&self) -> bool {
        self.recon.booted.len() == usize::from(self.config.shape.zones)
    }

    pub(super) fn double(&mut self, zone: Zone) -> Option<&mut ZoneDouble> {
        self.zones.iter_mut().find(|double| double.zone == zone)
    }

    pub(super) fn zone_of(&self, at: usize) -> Zone {
        self.cells[at].placement.zone
    }

    pub(super) fn zone_cells(&self, zone: Zone) -> Vec<usize> {
        (0..self.cells.len())
            .filter(|&at| self.zone_of(at) == zone)
            .collect()
    }

    pub(super) fn cell_of(&self, shard: crate::net::ownership::Shard) -> Option<usize> {
        (self.cells.iter()).position(|cell| cell.placement.shard == shard)
    }

    pub(crate) fn lost(&self, host: Host) -> bool {
        if self.zones.is_empty() {
            return false;
        }
        let member = (self.topology.members.iter()).find(|of| of.host == host);
        member.is_none_or(|of| {
            let double = self.zones.iter().find(|double| double.zone == of.zone);
            let double = double.expect("a repairing fleet's zone double for the member's zone");
            let instance = (double.instances.iter()).find(|i| i.instance == of.instance);
            instance.is_none_or(|i| i.state != InstanceState::Running)
        })
    }

    /// Notes in [`ReconLog::silent_live`] a warmed survey that reads the standby-silence scenario's H5 live on a report
    /// it holds.
    fn observe_silent(&mut self, survey: &Survey) {
        if self.config.scenario != Scenario::StandbySilent || survey.status().holds.warm_up {
            return;
        }
        let Some(of) = self.topology.members.get(super::hosts::SILENT_MEMBER) else {
            return;
        };
        let Ok(zone) = &survey.observation().zone else {
            return;
        };
        let live = (zone.hosts.iter()).any(|view| {
            use crate::failover::zone_loop::evidence::HostEvidence;
            view.entry.host == of.host
                && view.verdict == HostEvidence::Live
                && view.report.is_some()
        });
        self.recon.silent_live |= live;
    }

    /// The detach requests zone double `double` logged from log position `from` on, each with its volume and
    /// instance.
    fn detaches_since(&self, double: usize, from: usize) -> Vec<(VolumeId, InstanceId)> {
        use crate::failover::zone_loop::tests::world::Event;
        let log = self.zones[double].log.borrow();
        let sent = log.iter().skip(from).filter_map(|event| match event {
            Event::Detach(volume, instance) => Some((*volume, *instance)),
            _ => None,
        });
        sent.collect()
    }

    /// Whether `sent`, the detach requests a zone double logged during one actuation, hold a detach of `host`'s
    /// instance from cell `at`'s volume or its record's active volume.
    fn detach_sent(&self, sent: &[(VolumeId, InstanceId)], at: usize, host: Host) -> bool {
        let Some(member) = self.member_of(host) else {
            return false;
        };
        let instance = self.topology.members[member].instance;
        let volumes = [self.cells[at].placement.volume, self.record_now(at).active];
        (sent.iter()).any(|(volume, of)| volumes.contains(volume) && *of == instance)
    }

    /// Whether the zone double lists `member`'s instance running with healthy checks. The read stops on a missing
    /// double of the member's zone.
    pub(super) fn listed_healthy(&self, member: usize) -> bool {
        use crate::failover::zone_loop::evidence::StatusCheck;
        let Some(of) = self.topology.members.get(member) else {
            return false;
        };
        let double = &self.zones[self.double_at(of.zone)];
        (double.instances.iter()).any(|listed| {
            listed.instance == of.instance
                && listed.state == InstanceState::Running
                && listed.checks() == StatusCheck::Ok
        })
    }

    pub(super) fn list_instance(&mut self, member: usize, state: InstanceState) {
        let of = self.topology.members[member];
        if let Some(double) = self.double(of.zone)
            && let Some(listed) = double
                .instances
                .iter_mut()
                .find(|i| i.instance == of.instance)
        {
            listed.state = state;
        }
    }

    pub(super) fn member_of(&self, host: Host) -> Option<usize> {
        self.topology.members.iter().position(|of| of.host == host)
    }

    pub(super) fn seed_census(&mut self) {
        use crate::failover::report::Gauge;
        use crate::failover::standbys::{Attach, Population};
        let population = Population {
            cap: usize::from(self.config.shape.cap),
        };
        for zone in (1..=self.config.shape.zones).map(Zone) {
            let mut census = Census::empty(zone);
            for at in self.zone_cells(zone) {
                let record = self.record_now(at);
                let Some(standby) = record.standby else {
                    continue;
                };
                let report = crate::failover::standbys::tests::report_of(
                    standby,
                    Gauge::known(0, 64),
                    Gauge::known(0, 2),
                );
                let admitted =
                    population.admit(&census, &record, &report, Attach::Live, |_| None, |_| false);
                if let Ok(Some(admitted)) = admitted {
                    census = admitted;
                }
            }
            let write = Write::Create(census.encode());
            let outcome = Store::write(&mut self.store.clone(), &Key::Standbys(zone), &write);
            assert!(matches!(outcome, Written::Committed(_)), "{outcome:?}");
        }
    }

    pub(super) fn recon_store(&self, r: usize) -> ReconStore {
        let actor = &self.reconcilers[r];
        Faulted {
            inner: AsReconciler(Crashing {
                store: Counted {
                    inner: self.store.clone(),
                    counts: self.tallied.clone(),
                },
                effects: actor.effects.clone(),
            }),
            actor: actor.actor_id(self.topology.members.len()),
            faults: self.faults.store.clone(),
        }
    }

    pub(super) fn recon_client(&self, r: usize) -> Reconciler<ReconStore, MemLog> {
        let client = Client::open(self.recon_store(r), MemLog::default());
        Reconciler::new(client.expect("a reconciler's store client"))
    }

    /// `member`'s enrollment client, whose reads list in `failed` each key [`Decoding`] lists.
    pub(super) fn enroll_client(
        &self,
        member: usize,
        failed: &Rc<RefCell<Vec<Key>>>,
    ) -> Client<Decoding<Faulted<Counted<Shared>>>, MemLog> {
        let store = Faulted {
            inner: Counted {
                inner: self.store.clone(),
                counts: self.tallied.clone(),
            },
            actor: member as u32,
            faults: self.faults.store.clone(),
        };
        let store = Decoding {
            inner: store,
            failed: failed.clone(),
        };
        Client::open(store, self.hosts[member].log.clone()).expect("a host's store client")
    }

    /// The fleet's directory of `zone`: each member host with its placement and its state, `Retired` for a host the
    /// run retired, `Draining` for a host a case names ([`Fleet::draining`]) and `Active` for every other. The
    /// listing's version rises once, with the run's retirement, and no change of the named draining hosts raises it.
    pub(super) fn directory(&self, zone: Zone) -> Directory<ReconcilerProjection> {
        let state = |host: u64| {
            if self.recon.retired.contains(&host) {
                DirectoryState::Retired
            } else if self.draining.contains(&host) {
                DirectoryState::Draining
            } else {
                DirectoryState::Active
            }
        };
        let hosts: Vec<HostEntry> = (self.topology.members.iter())
            .filter(|of| of.zone == zone)
            .map(|of| HostEntry {
                host: of.host,
                instance: of.instance,
                placement: Placed {
                    zone,
                    partition: of.partition,
                    color: Color(of.partition.0 as u16),
                },
                state: state(of.host.get()),
            })
            .collect();
        let shards = (self.zone_cells(zone).into_iter())
            .map(|at| ShardEntry {
                shard: self.cells[at].placement.shard,
                zone,
                layout: crate::storage::warm_sim::layout(),
            })
            .collect();
        let keys = (hosts.iter())
            .flat_map(|entry| {
                let key = host_key(entry.host);
                [
                    (entry.host, DerivedKey::Report(ReportKey::derive(&key))),
                    (entry.host, DerivedKey::Request(RequestKey::value(&key))),
                ]
            })
            .collect();
        let round = self.round.saturating_sub(self.host_start);
        let (mut edges, mut zone_hold) = (0, false);
        if let Some((from, until)) = self.zone_hold {
            let (began, ended) = (from <= round, until.is_some_and(|until| until <= round));
            edges = u64::from(began) + u64::from(ended);
            zone_hold = began && !ended;
        }
        let listing = Listing {
            version: 1 + u64::from(!self.recon.retired.is_empty()) + edges + self.disk_edits(),
            zone,
            zone_hold,
            host_roles_max: self.config.shape.roles_max,
            hosts,
            shards,
            disks: self.listed_disks(zone),
        };
        Directory::new(listing, keys).expect("the fleet's directory")
    }

    fn open_loop(&self, r: usize) -> Loop {
        let actor = &self.reconcilers[r];
        let shards = self.zone_cells(actor.zone).len();
        let mut config = zone_config(actor.zone, shards, actor.cap);
        if self.config.scenario == Scenario::EnrollOutage {
            config.enroll_stuck_us = super::degraded::STUCK_ENROLL_ROUNDS * ROUND_US;
        }
        // A wave's and a planned handoff's controller serves the loop (`Fleet::control_open`).
        let scenario = self.config.scenario;
        if scenario.hands_off().is_some() || scenario.wave().is_some() {
            config.controller = Controller::Serves;
        }
        let bounds = config.validate_under_settle_floor(SETTLE_FLOOR_US);
        let bounds: ZoneBounds = bounds.expect("the fleet's zone configuration");
        let client = Client::open(self.recon_store(r), actor.log.clone());
        ZoneLoop::new(
            Reconciler::new(client.expect("a reconciler's store client")),
            bounds,
        )
    }

    fn drop_entry(&mut self) {
        let super::Profile::Hostile(Plant::UncoveredEntry, at) = self.config.profile else {
            return;
        };
        let Some(cell) = self.cells.get(at as usize) else {
            return;
        };
        let zone = cell.placement.zone;
        if self.recon.planted || !self.recon.covered.contains(&zone.0) {
            return;
        }
        let Some(census) = self.census_now(zone) else {
            return;
        };
        let shard = self.cells[at as usize].placement.shard;
        let Some(entry) = census.slot(shard) else {
            return;
        };
        let moved = ShardRecord {
            standby: None,
            owner: entry.host,
            attempts: entry.target.attempts + 1,
            ..self.record_now(at as usize)
        };
        let Some(dropped) = census.released(&moved, |_| false) else {
            return;
        };
        let key = Key::Standbys(zone);
        let item = (self.store.0.borrow().current(&key).cloned()).expect("a stored census");
        let write = Write::Exact {
            expect: item.version,
            value: dropped.encode(),
        };
        let outcome = Store::write(&mut self.store.clone(), &key, &write);
        self.recon.planted = matches!(outcome, Written::Committed(_));
        self.planted |= self.recon.planted;
    }

    pub(super) fn census_now(&self, zone: Zone) -> Option<Census> {
        let store = self.store.0.borrow();
        let item = store.current(&Key::Standbys(zone))?;
        Some(Census::decode(&item.value).expect("a stored census"))
    }

    pub(super) fn census_versions(&self) -> Vec<usize> {
        let store = self.store.0.borrow();
        let versions = (1..=self.config.shape.zones)
            .flat_map(|zone| store.versions(&Key::Standbys(Zone(zone))).iter());
        versions
            .map(|item| Census::decode(&item.value).expect("a stored census").len())
            .collect()
    }

    pub(super) fn record_now(&self, at: usize) -> ShardRecord {
        let store = self.store.0.borrow();
        let item = store.current(&Key::Shard(self.cells[at].placement.shard));
        ShardRecord::decode(&item.expect("a stored shard record").value).expect("a shard record")
    }

    /// Cell `at`'s volume record as the store holds it now, read without a store request. The read joins the
    /// fleet's log of volume-record reads with the store version it returned, once for each distinct read. Under the
    /// `UncommittedPairs` plant the first read of the planted cell's record that holds a pair returns, and logs, the
    /// record without its last pair.
    pub(super) fn volume_now(&self, at: usize) -> VolumeRecord {
        let (version, mut record) = self.volume_read(at);
        if self.config.planted_at(Plant::UncommittedPairs, at)
            && !self.uncommitted.get()
            && record.pairs.pop().is_some()
        {
            self.uncommitted.set(true);
        }
        self.log_read(at, version, record)
    }

    /// Logs one read of cell `at`'s volume record and returns the record its caller receives: the cell's shard, the
    /// volume whose key the cell reads, the store version the read returned and that record, once for each distinct
    /// read.
    pub(super) fn log_read(&self, at: usize, version: u64, record: VolumeRecord) -> VolumeRecord {
        let read = super::oracles::PairRead {
            shard: self.cells[at].placement.shard.get(),
            volume: self.cells[at].placement.volume,
            version,
            record,
        };
        let mut reads = self.volume_reads.borrow_mut();
        if !reads.contains(&read) {
            reads.push(read.clone());
        }
        read.record
    }

    /// Cell `at`'s volume record and its store version as the store holds them now, read without a store request and
    /// outside the fleet's log of volume-record reads: `hosts::expected` binds the read to no committed version and
    /// the `UncommittedPairs` plant does not alter it. [`Fleet::volume_now`] is the reader that logs, and it reads
    /// through this one. A test calls this one where it needs the stored record with no read logged.
    pub(super) fn volume_read(&self, at: usize) -> (u64, VolumeRecord) {
        let store = self.store.0.borrow();
        let item = store.current(&Key::Volume(self.cells[at].placement.volume));
        let item = item.expect("a stored volume record");
        let record = VolumeRecord::decode(&item.value).expect("a volume record");
        (item.version.get(), record)
    }

    pub(super) fn check_census(&mut self, r: usize) {
        self.drop_entry();
        let acting = self.reconcilers[r].zone;
        let mut censuses = vec![(acting, self.census_now(acting))];
        let len = censuses[0].1.as_ref().map_or(0, Census::len);
        self.recon.at_cap += u32::from(len >= usize::from(self.config.shape.cap));
        if self.recon.uncovered.is_some() {
            return;
        }
        for at in 0..self.cells.len() {
            let zone = self.zone_of(at);
            if !self.recon.covered.contains(&zone.0) {
                continue;
            }
            let record = self.record_now(at);
            if censuses.iter().all(|(of, _)| *of != zone) {
                censuses.push((zone, self.census_now(zone)));
            }
            let census = censuses.iter().find(|(of, _)| *of == zone);
            let census = census.and_then(|(_, census)| census.as_ref());
            let listed = census.and_then(|c| c.slot(record.shard));
            if record.standby.is_some() && listed.is_none() {
                let round = self.round - self.host_start;
                self.recon.uncovered = Some((record.shard.get(), round));
                return;
            }
        }
    }

    fn covers(&self, zone: Zone) -> bool {
        let census = self.census_now(zone);
        (self.zone_cells(zone).into_iter()).all(|at| {
            let record = self.record_now(at);
            let named = record.standby.is_some_and(|standby| !self.lost(standby));
            !named
                || census
                    .as_ref()
                    .is_some_and(|c| c.slot(record.shard).is_some())
        })
    }

    pub(crate) fn served_with_standby(&self, live: &super::Live<'_>, at: usize) -> bool {
        let record = self.record_now(at);
        let up = |host: Host| {
            (self.member_of(host))
                .is_some_and(|member| self.hosts[member].up == Up::Running && !self.lost(host))
        };
        let serving = up(record.owner)
            && (live[at].as_ref())
                .is_some_and(|serving| super::serves(&self.cells[at], serving, &record));
        let volume = self.volume_now(at);
        let listed = (self.census_now(self.zone_of(at))).and_then(|c| c.slot(record.shard));
        let standby = record.standby.is_some_and(|standby| {
            up(standby)
                && volume.enrolled(standby).is_some()
                && listed.is_some_and(|entry| entry.host == standby)
        });
        serving && (standby || self.cells[at].reach != Reach::Shared)
    }

    pub(crate) fn settled_at(&self, live: &super::Live<'_>, at: usize) -> super::oracles::Settled {
        super::oracles::Settled {
            shard: self.cells[at].placement.shard,
            served: self.served_with_standby(live, at),
            blocker: self.cells[at].blocker,
        }
    }

    pub(super) fn reconcile_round(&mut self) {
        if self.draws.is_none() || self.draw_refusal.is_some() {
            return;
        }
        let round = self.round;
        if !round.is_multiple_of(TICK_ROUNDS) {
            return;
        }
        self.lose_loop();
        for actor in &mut self.reconcilers {
            let served = std::mem::take(&mut actor.effects.borrow_mut().stale_served);
            self.recon.stale_reads += u32::from(served);
            if let Status::Down { until } = actor.status
                && until <= round
            {
                actor.restart();
                actor.started = round;
                self.recon.restarts += 1;
            }
        }
        self.plant_loops_down();
        self.fold_rewrites();
        let mut ready: Vec<usize> = (0..self.reconcilers.len())
            .filter(|&r| self.reconcilers[r].status == Status::Running)
            .collect();
        ready.retain(|&r| !self.deferred(r));
        let waited = ready.is_empty();
        let mut order = Vec::new();
        while ready.len() > 1 {
            let values: Vec<u64> = ready.iter().map(|&r| r as u64).collect();
            let settling = self.recon.settle.is_some();
            let oldest = (0..ready.len())
                .min_by_key(|&i| (self.reconcilers[ready[i]].ran, ready[i]))
                .expect("a ready reconciler");
            let picked = self.with_draws(|draws| match settling {
                true => draws.forced(draws::RECONCILER, Tag::Actor, &values, oldest),
                false => draws.pick(draws::RECONCILER, Tag::Actor, &values),
            });
            match picked {
                Ok(at) => {
                    self.recon.orders += 1;
                    order.push(ready.remove(at));
                }
                Err(refusal) => {
                    self.draw_refusal = Some(refusal);
                    return;
                }
            }
        }
        order.extend(ready);
        self.plant_loss();
        self.plant_move();
        self.plant_settled_write();
        self.plant_settled_call();
        let mut surveyed = Vec::new();
        for r in order {
            self.reconcilers[r].ran = round;
            self.recon.calls += 1;
            let before = self.tick_start(r);
            self.actuate_held(r);
            surveyed.push((r, self.survey_turn(r), before));
        }
        // The race runs reconciler 1's actuation of its survey of the round inside reconciler 0's census read, so on a
        // round it can fall due reconciler 0 actuates first, with reconciler 1's survey queued for the race; a round
        // whose race does not fire actuates that survey after reconciler 0's.
        let racing = self.config.scenario == Scenario::Racing && !self.recon.raced;
        if racing && let Some(at) = surveyed.iter().position(|(r, ..)| *r == 0) {
            let first = surveyed.remove(at);
            surveyed.insert(0, first);
        }
        let mut queued = None;
        if racing && let Some(at) = surveyed.iter().position(|(r, ..)| *r == 1) {
            let (_, survey, before) = surveyed.remove(at);
            self.race_queue = Some(survey);
            queued = Some(before);
        }
        for (r, survey, before) in surveyed {
            self.turn_of(r, survey, before);
        }
        if let Some(before) = queued {
            match self.race_queue.take() {
                Some(survey) => self.turn_of(1, survey, before),
                None => self.raced_tick(before),
            }
        }
        self.unnamed_waits();
        self.charge_latency();
        self.provided();
        let breaks = self
            .zones
            .iter()
            .flat_map(|double| double.breaks.iter().cloned());
        self.recon.breaks = breaks.collect();
        self.recon.unordered = self.recon.breaks.len() as u32;
        // A tick of the fixpoint count is a round on which at least one loop ran.
        if !waited {
            self.recon.tick_after_settle();
        }
        self.fold_rewrites();
        // A silent tick: a loop ran this round while the standby-silence scenario's paused host sent no report and the
        // zone double listed its instance running with healthy checks.
        let member = super::hosts::SILENT_MEMBER;
        let paused = (self.hosts.get(member)).is_some_and(|host| host.up == Up::Paused);
        let silent = !waited && paused && self.listed_healthy(member);
        self.recon.paused_ticks += u32::from(silent);
    }

    /// Logs the tick of reconciler 1 whose actuation ran inside reconciler 0's ([`Fleet::race`]).
    pub(super) fn raced_tick(&mut self, before: Option<Vec<(Key, Sent)>>) {
        let mut logged = self.race_logged.take();
        if let Some(logged) = &mut logged {
            logged.owed = std::mem::take(&mut self.reconcilers[1].owed);
        }
        self.ticked(1, before, logged.as_ref());
    }

    /// Reconciler `r`'s actuation of its tick's `survey`, or its hold of that survey.
    pub(super) fn turn_of(
        &mut self,
        r: usize,
        mut survey: Survey,
        before: Option<Vec<(Key, Sent)>>,
    ) {
        let edit = self.reconcilers[r].effects.borrow_mut().edit.take();
        if let Some(edit) = edit {
            edit(&mut survey);
        }
        if self.reconcilers[r].status != Status::Running {
            self.ticked(r, before, None);
            return;
        }
        if self.hold(r, &survey) {
            self.reconcilers[r].held = Some(survey);
            self.ticked(r, before, None);
            return;
        }
        let mut logged = Logged::of(&survey);
        self.plant_storm(r);
        let rows = self.recon.outcomes.len();
        self.actuate_turn(r, survey.clone());
        let zone = self.reconcilers[r].zone;
        let config = zone_config(zone, self.zone_cells(zone).len(), self.reconcilers[r].cap);
        let bounds = config.validate_under_settle_floor(SETTLE_FLOOR_US);
        let bounds = bounds.expect("the bounds the fleet opened the loop under");
        let periods = (
            bounds.config().tick_us,
            bounds.fence_us(),
            bounds.silent_us(),
        );
        let actor = self.reconcilers[r].actor_id(self.topology.members.len());
        let own = (self.recon.outcomes[rows..].iter()).filter(|row| row.actor == actor);
        let rows: Vec<Stepped> = own.take(logged.planned()).copied().collect();
        let deadlines = &mut self.reconcilers[r].deadlines;
        logged.overdue = deadlines.overdue(&survey, &rows, loop_now(self.round), periods);
        logged.owed = std::mem::take(&mut self.reconcilers[r].owed);
        self.check_census(r);
        self.ticked(r, before, Some(&logged));
    }

    fn with_draws<T>(&mut self, f: impl FnOnce(&mut Draws) -> T) -> T {
        let mut draws = self.draws.take().expect("the run's decisions");
        let out = f(&mut draws);
        self.draws = Some(draws);
        out
    }

    /// In the two-reconciler scenario, after the race, reconciler 1 keeps the first survey that plans a designation
    /// and actuates it a round later.
    fn hold(&self, r: usize, survey: &Survey) -> bool {
        let racing = self.config.scenario == Scenario::Racing && r == 1 && self.recon.raced;
        let designates =
            (survey.plan().steps.iter()).any(|step| matches!(step, Step::Designate { .. }));
        let first = !self
            .recon
            .refusals
            .iter()
            .any(|(_, _, refused)| matches!(refused, Refused::Discarded(..)));
        racing && designates && first && self.reconcilers[r].held.is_none()
    }

    /// Actuates the survey reconciler `r` kept from an earlier round. TICK-ORDER refuses it before any effect, and
    /// each designation it planned is logged with the refusal.
    fn actuate_held(&mut self, r: usize) {
        let Some(survey) = self.reconcilers[r].held.take() else {
            return;
        };
        let now = loop_now(self.round);
        let gate = StandbyGate::qualified();
        let zone_loop = self.reconcilers[r]
            .zone_loop
            .as_mut()
            .expect("an open loop");
        let Err(discard) = zone_loop.actuate(&gate, &survey, now, &mut Unreached) else {
            panic!("an actuation over an earlier tick's survey applies");
        };
        for step in &survey.plan().steps {
            if let Step::Designate { shard, .. } = step {
                self.recon
                    .refuse(shard.get(), Refused::Discarded(*step, discard));
            }
        }
    }

    /// The index of `zone`'s double among the fleet's zone doubles.
    pub(super) fn double_at(&self, zone: Zone) -> usize {
        let at = (self.zones.iter()).position(|double| double.zone == zone);
        at.expect("a repairing fleet's zone double")
    }

    /// Counts one tick in [`ReconLog::past_target`] when its status `part` lists the exception row of cell 5's
    /// shard, the standby-target scenario's s5, with its standby past the zone's standby target. The zone-wide
    /// `Standby::Past` count sums every such shard and names none.
    pub(super) fn count_past_target(&mut self, part: &crate::failover::report::status::ZonePart) {
        use crate::failover::report::status::Standby;
        let s5 = self.cells.get(5).map(|cell| cell.placement.shard);
        let mut rows = part.rows.iter();
        let past = rows.any(|row| Some(row.shard) == s5 && row.standby == Standby::Past);
        self.recon.past_target += u32::from(past);
    }

    pub(super) fn survey_turn(&mut self, r: usize) -> Survey {
        let round = self.round;
        let again = self.reconcilers[r].surveyed.replace(round) == Some(round);
        assert!(!again, "reconciler {r} surveyed twice in round {round}");
        if self.reconcilers[r].zone_loop.is_none() {
            let opened = self.open_loop(r);
            self.reconcilers[r].zone_loop = Some(opened);
            self.control_open(r);
            self.sealers.open(r, TICK_ROUNDS * ROUND_US);
        }
        let now = loop_now(self.round);
        let zone = self.reconcilers[r].zone;
        let directory = self.directory(zone);
        let at = self.double_at(zone);
        let tick = {
            let (actors, zones) = (&mut self.reconcilers, &mut self.zones);
            let zone_loop = actors[r].zone_loop.as_mut().expect("an open loop");
            zone_loop.tick(Ok(directory), &mut zones[at], now)
        };
        let incarnation = self.reconcilers[r].incarnation;
        self.recon.ticked.insert((r, incarnation));
        // The actor seals the tick's status part as the service shell does, before the plant and the actuation.
        let served = std::mem::take(&mut self.reconcilers[r].effects.borrow_mut().stale_served);
        self.recon.stale_reads += u32::from(served);
        (self.sealers).seal(r, &tick.part, now, &mut self.alarms);
        self.note_halt(zone, &tick.part);
        self.count_past_target(&tick.part);
        // A tick after which the store client reads withdrawn ends the service's run with exit 3 (WATERMARK in the
        // reconciler service's `run`), which the unit leaves to an operator. The harness stands for the operator's
        // restart once the store reads sound: the loop drops before its actuation, its plants included, and the
        // actor's next incarnation opens a new client over the same watermark.
        if tick.part.store.alarm != crate::failover::report::status::StoreAlarm::Clear {
            self.recon.withdrawn_loops += 1;
            self.recon.withdrawn_alarms.push(tick.part.store.alarm);
            self.recon.withdrawn_by.push((r, incarnation));
            self.drop_loop(r);
            return tick.survey;
        }
        let mut survey = tick.survey;
        self.observe_silent(&survey);
        self.plant_listings(zone);
        self.plant_survey(&mut survey);
        survey
    }

    pub(super) fn actuate_turn(&mut self, r: usize, survey: Survey) {
        let now = loop_now(self.round);
        let zone = self.reconcilers[r].zone;
        let at = self.double_at(zone);
        self.aim(r);
        self.plant_aimed_rewrite(r);
        self.plant_detach_unlisted(zone, &survey);
        self.plant_ended_elsewhere(r, &survey);
        self.race(r, &survey, now);
        self.move_slot(r, &survey);
        self.flip_across(r, &survey);
        let gate = StandbyGate::qualified();
        let effects = self.reconcilers[r].effects.clone();
        let stalls = self.stall_armed(r);
        {
            let mut effects = effects.borrow_mut();
            (effects.stall, effects.ends) = (stalls, planned_ends(&survey));
            effects.releases = planned_releases(&survey);
        }
        let stopped = stalls.is_some_and(|only| self.stall_planned(&survey, only))
            | std::mem::take(&mut effects.borrow_mut().overruns);
        let later = now + u64::from(stopped) * TICK_ROUNDS * ROUND_US;
        let clock = || Stopped {
            entry: Some(now),
            later,
        };
        let commits = |fleet: &Self| -> Vec<usize> {
            let store = fleet.store.0.borrow();
            let keys = fleet
                .cells
                .iter()
                .map(|cell| Key::Shard(cell.placement.shard));
            keys.map(|key| store.commit_count(&key)).collect()
        };
        let before = commits(self);
        let replacing = matches!(self.config.scenario, Scenario::Replace(_));
        let total = |fleet: &Self| -> usize {
            if !replacing {
                return 0;
            }
            let shard = fleet.cells[0].placement.shard;
            let seeded: Vec<VolumeId> = fleet
                .cells
                .iter()
                .map(|cell| cell.placement.volume)
                .collect();
            let store = fleet.store.0.borrow();
            let replaced = |key: &Key| match key {
                Key::Replacement(of) | Key::Shard(of) => *of == shard,
                Key::Volume(volume) => !seeded.contains(volume),
                _ => false,
            };
            let keys: Vec<Key> = store.keys().filter(|key| replaced(key)).copied().collect();
            keys.iter().map(|key| store.commit_count(key)).sum()
        };
        let committed = total(self);
        self.control_wave(r);
        let requests = self.sink();
        let down = self.plane_down(zone);
        let planted = self.outage_call(zone);
        let detach = self.plant_down_detach(zone);
        let log_from = self.zones[at].log.borrow().len();
        let (outcomes, refused, sent, changed) = {
            let (actors, zones) = (&mut self.reconcilers, &mut self.zones);
            let zone_loop = actors[r].zone_loop.as_mut().expect("an open loop");
            let mut early = [0; 3];
            if let Some(witness) = &detach {
                // The planted detach is refused at the boundary, as a request of a dead incarnation or of a zone
                // whose plane is down is, and never reaches the double.
                let mut refusing = Effects {
                    zone: &mut zones[at],
                    effects: effects.clone(),
                    requests: None,
                    down: true,
                    refused: 0,
                    sent: [0; 3],
                };
                let _ = refusing.detach(Witness::Ended(witness));
                early = refusing.sent;
            }
            let mut calls = Effects {
                zone: &mut zones[at],
                effects: effects.clone(),
                requests,
                down,
                refused: 0,
                sent: early,
            };
            calls.relist();
            if let Some((volume, instance)) = planted {
                let _ = calls.attach(volume, instance);
            }
            let plant = match self.config.profile {
                super::Profile::Hostile(Plant::BothInFlight, _) => {
                    Some(crate::failover::rollout::tests::Plant::BothInFlight)
                }
                super::Profile::Hostile(Plant::UnrestartedHealthy, _) => {
                    Some(crate::failover::rollout::tests::Plant::UnrestartedIsHealthy)
                }
                super::Profile::Hostile(Plant::StandbyUnchecked, _) => {
                    Some(crate::failover::rollout::tests::Plant::StandbyUnchecked)
                }
                super::Profile::Hostile(Plant::RefusalUnread, _) => {
                    Some(crate::failover::rollout::tests::Plant::RefusalUnread)
                }
                super::Profile::Hostile(Plant::ColorOnBasic, _) => {
                    Some(crate::failover::rollout::tests::Plant::ColorOnBasic)
                }
                super::Profile::Hostile(Plant::CanaryOnBasic, _) => {
                    Some(crate::failover::rollout::tests::Plant::CanaryOnBasic)
                }
                super::Profile::Hostile(Plant::LaterColorDone, _) => {
                    Some(crate::failover::rollout::tests::Plant::LaterColorDone)
                }
                super::Profile::Hostile(Plant::HealthyAtBump, _) => {
                    Some(crate::failover::rollout::tests::Plant::HealthyAtBump)
                }
                _ => None,
            };
            // A gate plant counts as planted from the first actuation in which its branch returned another verdict
            // than the gate rule it replaces.
            let (outcomes, gated) = match plant {
                Some(plant) => {
                    use crate::failover::rollout::tests::{changed, with_plant};
                    let outcomes = with_plant(plant, || {
                        zone_loop.actuate(&gate, &survey, clock(), &mut calls)
                    });
                    (outcomes, changed())
                }
                None => (
                    zone_loop.actuate(&gate, &survey, clock(), &mut calls),
                    false,
                ),
            };
            // Under `RequestDropped` and `UnrestartedHealthy` the sink withholds requests, and the run counts as
            // planted from the first one it withheld.
            let withheld = (calls.requests.as_ref()).is_some_and(|sink| sink.withheld);
            (outcomes, calls.refused, calls.sent, gated || withheld)
        };
        self.planted |= changed;
        self.planted |= detach.is_some();
        for (kind, count) in sent.into_iter().enumerate() {
            self.zone_requests[at][kind] += count;
        }
        self.planted |= planted.is_some();
        let complete = survey.status().complete;
        self.plane_tick(zone, refused, (complete.instances, complete.volumes));
        let outcomes = match outcomes {
            Ok(outcomes) => outcomes,
            Err(discard) => panic!("reconciler {r}'s actuation of its tick's survey: {discard:?}"),
        };
        self.raced_back();
        self.log_wave(r, &survey);
        self.control_record(r);
        let detaches = self.detaches_since(at, log_from);
        self.logged(r, &survey, &outcomes, &detaches);
        self.crossed_back(r, &outcomes, (at, log_from));
        self.step_commits = total(self) - committed;
        let after = commits(self);
        for at in (0..self.cells.len()).filter(|&at| after[at] != before[at]) {
            self.reread_hosts(at);
        }
        let plan = survey.plan();
        let picked = |step: &&Step| !plan.picks.get(&step.shard()).is_some_and(Result::is_err);
        self.reconcilers[r].planned = plan.steps.iter().filter(picked).count();
        let enrolled = |state: &ShardState| {
            let phase = EnrollPhase::Enrolled;
            matches!(state, ShardState::Enrolling { phase: at, .. } if *at == phase)
        };
        let rows = survey.plan().shards.iter();
        self.reconcilers[r].enrolled = rows.filter(|row| enrolled(&row.state)).count();
        let status = survey.status();
        let (dead, taken, condition) = {
            let mut held = effects.borrow_mut();
            let condition = std::mem::take(&mut held.condition);
            self.recon.effects.0 += std::mem::take(&mut held.writes);
            self.recon.effects.1 += std::mem::take(&mut held.calls);
            (held.dead, held.taken.take(), condition)
        };
        self.recon.condition += condition;
        if dead && let Some(taken) = taken {
            self.crashed(r, taken);
        }
        let stalled = effects.borrow_mut().stalled.take();
        let refused = stalls.and_then(|only| self.stall_refused(&outcomes, only));
        match (stalled, refused) {
            (Some(pair), _) => self.stall_held(r, pair, true),
            (None, Some(pair)) => self.stall_held(r, pair, false),
            (None, None) => {}
        }
        self.retire_lost();
        let warm = !status.holds.warm_up;
        let booted = if self.covers(zone) {
            self.recon.covered.insert(zone.0);
            self.recon.booted.insert(zone.0)
        } else {
            warm && self.recon.booted.insert(zone.0)
        };
        if booted {
            let round = self.round - self.host_start;
            self.degraded.booted.push((zone.0, round));
        }
    }

    /// A drawn crash of reconciler `r`: its loop drops as at a crash-table cell, and the crash counts in the log.
    pub(super) fn crash_reconciler(&mut self, r: usize) {
        if self.reconcilers[r].status == Status::Running {
            self.drop_loop(r);
            self.cycles.reconciler_crashes += 1;
        }
    }

    pub(super) fn drop_loop(&mut self, r: usize) {
        let down = match self.config.scenario {
            Scenario::Replace(cell) => cell.down_rounds(),
            _ => RESTART_ROUNDS,
        };
        let until = self.round + down;
        let actor = &mut self.reconcilers[r];
        actor.zone_loop = None;
        actor.status = Status::Down { until };
    }

    fn aim(&mut self, r: usize) {
        if r != 0 || self.reconcilers[r].effects.borrow().aim.is_some() {
            return;
        }
        let aim = match self.config.scenario {
            Scenario::Crash(cell) => self.enroll_aim(cell).map(|aim| (aim, cell.ending)),
            Scenario::Replace(cell) => self.replace_aim(cell).map(|aim| (aim, cell.ending)),
            Scenario::SingleLoss(super::lost::Case::Stops(written, ending)) => {
                self.stop_aim(written).map(|aim| (aim, ending))
            }
            _ => None,
        };
        let Some((aim, ending)) = aim else {
            return;
        };
        let known = self
            .cells
            .iter()
            .map(|cell| cell.placement.volume)
            .collect();
        let mut effects = self.reconcilers[r].effects.borrow_mut();
        (effects.aim, effects.known) = (Some((aim, ending.arm())), known);
    }

    /// The cell of loop 0's zone whose record shows the first need after the loss, and that need: the repair a
    /// crash-table cell cuts.
    pub(super) fn repaired(&self) -> Option<(usize, Need)> {
        let zone = self.reconcilers.first()?.zone;
        (self.zone_cells(zone).into_iter())
            .find_map(|at| Some((at, need(&self.record_now(at), |host| self.lost(host))?)))
    }

    fn enroll_aim(&mut self, cell: CrashCell) -> Option<Aim> {
        let first = self.recon.crashed.is_empty() && self.log.host_losses > 0;
        if !first || cell.call == Call::Enroll {
            return None;
        }
        let (at, need) = self.repaired()?;
        let placement = self.cells[at].placement;
        self.recon.crash_aimed = Some((placement.shard.get(), need));
        Some(match cell.call {
            Call::Reserve => Aim::Reserve(placement.zone, placement.shard),
            Call::Record => Aim::AttachRecord(placement.volume),
            Call::Attach => Aim::Attach(placement.volume),
            Call::Enroll | Call::Designate => Aim::Designation(placement.shard),
        })
    }

    fn crashed(&mut self, r: usize, taken: (usize, usize)) {
        // An acknowledged reservation advanced its step, which `logged` counted; a committed one with an unknown
        // reply waits, so its count comes from the store.
        let reserved = matches!(self.config.scenario,
            Scenario::Crash(cell) if cell.call == Call::Reserve && cell.ending == Ending::Committed);
        self.recon.reservations += u32::from(reserved && taken.1 > taken.0);
        let name = match self.config.scenario {
            Scenario::Crash(cell) => cell.name(),
            Scenario::Replace(cell) => {
                self.replace_crashed(cell);
                cell.name()
            }
            _ => String::new(),
        };
        if let Some(aimed) = self.recon.crash_aimed.take() {
            self.recon.crash_aim = Some(aimed);
        }
        self.recon.crashed.push(name);
        self.recon.crash_writes.push(taken);
        self.drop_loop(r);
    }

    /// The operator retires lost hosts once: the host of `retires_down` in a zone outage or to end the zone host hold,
    /// and in the exhausted-attach case every crashed host to end that hold.
    fn retire_lost(&mut self) {
        if !self.recon.retired.is_empty() {
            return;
        }
        let held = self.recon.held_ticks() >= RETIRE_TICKS;
        if let Some(host) = self.retires_down.filter(|_| held || self.outage.is_some()) {
            self.recon.retired = vec![host];
            return;
        }
        if !held || self.config.scenario != Scenario::AttachClosed {
            return;
        }
        let crashed = (self.hosts.iter()).filter(|host| host.up == super::hosts::Up::Down);
        self.recon.retired = crashed.map(|host| host.host.get()).collect();
    }

    /// Counts in `rewrites` each census version committed since the last fold that holds the value of the version
    /// before it; the first fold of a zone sets its baseline.
    fn fold_rewrites(&mut self) {
        for zone in (1..=self.config.shape.zones).map(Zone) {
            let key = Key::Standbys(zone);
            let len = self.store.0.borrow().commit_count(&key);
            let judged = *self.recon.census_judged.entry(zone.0).or_insert(len);
            self.recon.rewrites += unchanged_versions(&self.store, &key, judged);
            self.recon.census_judged.insert(zone.0, len);
        }
    }

    /// The loops-down plant: once the fixpoint count has started, every reconciler actor drops its loop and stays down.
    fn plant_loops_down(&mut self) {
        if !self.config.planted(Plant::LoopsDown) || self.recon.after_settle.is_none() {
            return;
        }
        for actor in &mut self.reconcilers {
            actor.zone_loop = None;
            actor.status = Status::Down { until: u64::MAX };
        }
        self.planted = true;
    }

    /// The settled-write plant: on the first reconciler round inside the fixpoint count, loop 0's store rewrites zone
    /// 1's census at its version with the value it holds, a store write the loop's effect counters count when its
    /// actuation of the round folds them.
    fn plant_settled_write(&mut self) {
        let planted = self.config.planted(Plant::SettledWrite);
        if !planted || self.planted || self.recon.fixpoint_ticks == 0 {
            return;
        }
        let key = Key::Standbys(Zone(1));
        let Some(item) = self.store.0.borrow().current(&key).cloned() else {
            return;
        };
        let write = Write::Exact {
            expect: item.version,
            value: item.value,
        };
        let outcome = Store::write(&mut self.recon_store(0), &key, &write);
        self.planted = matches!(outcome, Written::Committed(_));
    }

    /// The aimed-rewrite plant: while a crash cell's designation aim stands, loop 0's store rewrites the aimed shard's
    /// record at its version with the value it holds, a write of the aimed key that names no new standby.
    fn plant_aimed_rewrite(&mut self, r: usize) {
        if r != 0 || self.planted || !self.config.planted(Plant::AimedRewrite) {
            return;
        }
        let aimed = self.reconcilers[r].effects.borrow().aim;
        let Some((Aim::Designation(shard), _)) = aimed else {
            return;
        };
        let key = Key::Shard(shard);
        let Some(item) = self.store.0.borrow().current(&key).cloned() else {
            return;
        };
        let write = Write::Exact {
            expect: item.version,
            value: item.value,
        };
        let outcome = Store::write(&mut self.recon_store(r), &key, &write);
        self.planted = matches!(outcome, Written::Committed(_));
    }

    /// The detach-unlisted plant: before the actuation that holds the exhausted-attach case's planned `Detach` of H1
    /// from s2, the zone double takes a detach request of H1's instance from s2's volume, logs it and drops the
    /// instance from the volume's listing. The step then advances with no detach request of its own, and the double's
    /// log holds the earlier one.
    fn plant_detach_unlisted(&mut self, zone: Zone, survey: &Survey) {
        if self.planted || !self.config.planted(Plant::DetachUnlisted) {
            return;
        }
        let shard = super::hosts::ATTACH_CELL as u32 + 1;
        let h1 = self.topology.members.get(1).map(|of| of.host);
        let detached = (survey.plan().steps.iter()).any(|step| {
            matches!(step, Step::Detach { shard: of, host } if of.get() == shard && Some(*host) == h1)
        });
        if !detached {
            return;
        }
        let member = 1;
        let volume = self.cells[super::hosts::ATTACH_CELL].placement.volume;
        let instance = self.topology.members[member].instance;
        let at = self.double_at(zone);
        let stored = self.store.0.borrow().current(&Key::Volume(volume)).cloned();
        let held = stored.and_then(|item| VolumeRecord::decode(&item.value).ok());
        let pinned = h1.zip(held).is_some_and(|(h1, held)| {
            let entry = held.latest_entry(h1);
            entry.is_some_and(|(seq, _)| held.pinned(h1, seq).is_some())
        });
        let reply = match pinned {
            true => self.zones[at].detached_fenced(volume, instance),
            false => self.zones[at].detached(volume, instance),
        };
        assert_eq!(reply, DetachReply::Accepted, "the plant's own detach");
        self.planted = true;
    }

    /// A simulated second writer ends one live entry in place once a survey plans its `End`, before that survey's
    /// actuation (`Plant::EndedElsewhere`): H1's entry on s2's volume in the exhausted-attach case, planned by
    /// reconciler 0, and in [`Scenario::ZonePaused`] the first leftover entry that a survey of the open outage's zone
    /// plans to end.
    fn plant_ended_elsewhere(&mut self, r: usize, survey: &Survey) {
        use crate::failover::records::EventKind;
        if self.planted || !self.config.planted(Plant::EndedElsewhere) {
            return;
        }
        let mut ends = (survey.plan().steps.iter()).filter_map(|step| match *step {
            Step::End { shard, host, .. } => Some((shard, host)),
            _ => None,
        });
        let aimed = if self.config.scenario == Scenario::ZonePaused {
            let leftover = ends.find(|&(shard, host)| {
                (self.zone_log.leftover).contains(&(shard.get(), host.get()))
            });
            leftover.and_then(|(shard, host)| Some((self.cell_of(shard)?, host)))
        } else {
            let at = super::hosts::ATTACH_CELL;
            let h1 = self.topology.members.get(1).map(|of| of.host);
            let shard = at as u32 + 1;
            let planned = ends.any(|(of, host)| of.get() == shard && Some(host) == h1);
            h1.filter(|_| r == 0 && planned).map(|h1| (at, h1))
        };
        let Some((at, host)) = aimed else {
            return;
        };
        let key = Key::Volume(self.cells[at].placement.volume);
        let item = self.store.0.borrow().current(&key).cloned();
        let item = item.expect("a stored volume record");
        let mut record = VolumeRecord::decode(&item.value).expect("a stored volume record");
        let entry = (record.events.iter_mut()).rfind(|event| event.host == host);
        let Some(entry) = entry.filter(|entry| entry.kind == EventKind::Attach) else {
            return;
        };
        entry.kind = EventKind::Ended;
        let write = Write::Exact {
            expect: item.version,
            value: record.encode(),
        };
        let outcome = Store::write(&mut self.store.clone(), &key, &write);
        assert!(matches!(outcome, Written::Committed(_)), "{outcome:?}");
        self.planted = true;
    }

    /// The settled-call plant: on the first reconciler round inside the fixpoint count, loop 0's effects send one
    /// create request while zone 1's control plane reads down, a mutating call the loop's effect counters count.
    fn plant_settled_call(&mut self) {
        let planted = self.config.planted(Plant::SettledCall);
        if !planted || self.planted || self.recon.fixpoint_ticks == 0 {
            return;
        }
        let at = self.double_at(Zone(1));
        let mut calls = Effects {
            zone: &mut self.zones[at],
            effects: self.reconcilers[0].effects.clone(),
            requests: None,
            down: true,
            refused: 0,
            sent: [0; 3],
        };
        let layout = crate::storage::warm_sim::layout();
        let created = Provider::create(&mut calls, "a settled zone's create", layout);
        self.planted = calls.refused == 1 && matches!(created, Err(CreateError::Unknown));
    }

    /// The loss-evidence plant: once the planted shard's host is lost and its takeover's load has swept, the zone
    /// double lists the shard's volume in state `error`, with the injector's lost volumes unchanged.
    fn plant_loss(&mut self) {
        let super::Profile::Hostile(Plant::LossEvidence, at) = self.config.profile else {
            return;
        };
        let at = at as usize;
        let swept = |cell: &super::Cell| cell.recoveries.len() >= 2;
        let taken = self.cells.get(at).is_some_and(swept) && self.takeover_loads().next().is_none();
        if self.planted || !taken || !self.host_lost.iter().any(|(of, _)| *of == at) {
            return;
        }
        self.planted = true;
        let volume = self.cells[at].placement.volume;
        let lost = VolumeCondition {
            state: ListedVolumeState::Error,
            status: VolumeStatus::Impaired,
        };
        if let Some(double) = self.double(self.zone_of(at)) {
            double.volume(volume, lost);
        }
    }

    /// Under [`Plant::BlockerKept`], once the planted cell carries `VolumeImpaired` or `CorrelatedHold`: a survey
    /// whose row of the cell's shard names another blocker or none takes the carried blocker and its state on that
    /// row and loses the shard's steps, so the fleet collects a row that never clears the blocker and the actuation
    /// repairs nothing of the shard.
    fn plant_kept_blocker(&mut self, survey: &mut Survey) {
        let super::Profile::Hostile(Plant::BlockerKept, at) = self.config.profile else {
            return;
        };
        let Some(cell) = self.cells.get(at as usize) else {
            return;
        };
        let state = match cell.blocker {
            Some(Blocker::VolumeImpaired) => ShardState::VolumeImpaired,
            Some(Blocker::CorrelatedHold) => ShardState::ReplacementHeld,
            _ => return,
        };
        let (shard, kept) = (cell.placement.shard, cell.blocker);
        let mut rows = survey.edit().status.shards.iter_mut();
        let Some(row) = rows.find(|row| row.shard == shard && row.blocker != kept) else {
            return;
        };
        (row.state, row.blocker) = (state, kept);
        survey
            .edit()
            .plan
            .steps
            .retain(|step| step.shard() != shard);
        self.planted = true;
    }

    fn plant_survey(&mut self, survey: &mut Survey) {
        self.plant_kept_blocker(survey);
        if self.config.planted(Plant::DetachWithheld) && self.zone_log.returned {
            let detaching = |step: &Step| matches!(step, Step::Detach { .. });
            let before = survey.plan().steps.len();
            survey.edit().plan.steps.retain(|step| !detaching(step));
            self.planted |= survey.plan().steps.len() < before;
        }
        let super::Profile::Hostile(Plant::DropNeed, at) = self.config.profile else {
            return;
        };
        let Some(cell) = self.cells.get(at as usize) else {
            return;
        };
        let shard = cell.placement.shard;
        let enrolls = |step: &Step| {
            matches!(
                step,
                Step::Reserve { .. }
                    | Step::RecordAttach { .. }
                    | Step::Attach { .. }
                    | Step::Designate { .. }
            )
        };
        let before = survey.plan().steps.len();
        (survey.edit().plan.steps).retain(|step| step.shard() != shard || !enrolls(step));
        if survey.plan().steps.len() < before {
            self.planted = true;
        }
    }

    pub(super) fn race(&mut self, r: usize, survey: &Survey, now: u64) {
        let racing = self.config.scenario == Scenario::Racing;
        if !racing || r != 0 || self.reconcilers.len() < 2 || self.recon.raced {
            return;
        }
        if self.log.host_losses == 0 || self.census_now(self.reconcilers[0].zone).is_none() {
            return;
        }
        let reserves = (survey.plan().steps.iter()).find_map(|step| match step {
            Step::Reserve { shard, .. } => Some(*shard),
            _ => None,
        });
        let Some(shard) = reserves else {
            return;
        };
        // A second loop that surveyed nothing this round, or that a withdrawal dropped at its survey, races nothing.
        if self.race_queue.is_none() || self.reconcilers[1].zone_loop.is_none() {
            return;
        }
        let surveyed = self
            .race_queue
            .take()
            .expect("reconciler 1's survey of the round");
        self.race_logged = Some(Logged::of(&surveyed));
        let mut other = self.reconcilers[1]
            .zone_loop
            .take()
            .expect("reconciler 1's loop");
        let raced = self.raced.clone();
        let zone = self.reconcilers[0].zone;
        assert_eq!(
            self.reconcilers[1].zone, zone,
            "the race's reconcilers share a zone"
        );
        let listings = Listings::of(&self.zones[self.double_at(zone)]);
        self.reconcilers[0].effects.borrow_mut().listings = Some(listings);
        let mut calls = RaceCalls {
            zone: self.reconcilers[0].effects.clone(),
            own: self.reconcilers[1].effects.clone(),
        };
        let then = move || {
            let gate = StandbyGate::qualified();
            let outcomes = other.actuate(&gate, &surveyed, now, &mut calls);
            let outcomes = outcomes.unwrap_or_else(|discard| {
                panic!("the race's actuation of its own tick's survey: {discard:?}")
            });
            *raced.borrow_mut() = Some((other, surveyed, outcomes));
        };
        let key = Key::Standbys(self.reconcilers[0].zone);
        self.reconcilers[0].effects.borrow_mut().hook = Some((key, Box::new(then)));
        self.recon.race_shard = self.cell_of(shard);
    }

    /// The slot-moved case: inside the census read of loop 0's first designation after the loss, a simulated second
    /// writer moves that shard's census slot to another running host of the zone, at the read version and with the
    /// slot's target unchanged. The witness is set once that write committed, and the run's report reads planted from
    /// it ([`super::Report::planted`]).
    pub(super) fn move_slot(&mut self, r: usize, survey: &Survey) {
        let due = self.config.scenario == Scenario::SlotMoved && r == 0;
        if !due || self.log.host_losses == 0 || self.recon.slot_moved.is_some() {
            return;
        }
        let designated = (survey.plan().steps.iter()).find_map(|step| match step {
            Step::Designate { shard, host, .. } => Some((*shard, *host)),
            _ => None,
        });
        let Some((shard, host)) = designated else {
            return;
        };
        let zone = self.reconcilers[r].zone;
        let owner = self.cell_of(shard).map(|at| self.record_now(at).owner);
        let members = self.topology.members.iter();
        let other = members.into_iter().find(|of| {
            of.zone == zone
                && of.host != host
                && Some(of.host) != owner
                && !self.lost(of.host)
                && self
                    .member_of(of.host)
                    .is_some_and(|m| self.hosts[m].up == Up::Running)
        });
        let Some(other) = other.map(|of| of.host) else {
            return;
        };
        let (store, moved) = (self.store.clone(), self.moved.clone());
        let then = move || {
            let key = Key::Standbys(zone);
            let item = (store.0.borrow().current(&key).cloned()).expect("a stored census");
            let census = Census::decode(&item.value).expect("a stored census");
            let slot = census.slot(shard).expect("the designation's census slot");
            assert_eq!(slot.host, host, "the slot names the designation's host");
            let rehosted = crate::failover::standbys::tests::rehosted(&census, shard, other);
            let rehosted = rehosted.expect("the designation's census slot");
            assert_eq!(
                (census.zone(), rehosted.zone()),
                (zone, zone),
                "the moved census belongs under its key's zone"
            );
            let write = Write::Exact {
                expect: item.version,
                value: rehosted.encode(),
            };
            let outcome = Store::write(&mut store.clone(), &key, &write);
            assert!(matches!(outcome, Written::Committed(_)), "{outcome:?}");
            let after = (store.0.borrow().current(&key).cloned()).expect("a stored census");
            let after = Census::decode(&after.value).expect("a stored census");
            let slot = after.slot(shard).expect("the moved slot");
            assert_eq!((slot.host, after.len()), (other, census.len()));
            *moved.borrow_mut() = Some((shard.get(), host.get(), other.get()));
        };
        let mut effects = self.reconcilers[r].effects.borrow_mut();
        effects.hook = Some((Key::Standbys(zone), Box::new(then)));
        effects.after = Some(Key::Replacement(shard));
    }

    /// The standby-across-flip case, ahead of loop 0's actuation of a survey that plans the `RecordAttach` step of
    /// the faulted cell's shard. The first time, the operator serves the parked owner's retirement request through
    /// exit B with the spare on the host that step records, and the flip's shard write is parked in the store
    /// ([`Fleet::flip_to_spare`]), so the shard record still names the refused volume active. A write hook then
    /// releases the parked write ahead of loop 0's next write of that volume's record, which is the step's one write:
    /// the flip applies behind the step's shard read and page-0 read and ahead of its volume write. A later survey
    /// that plans the step again, the write still parked, arms the hook again.
    pub(super) fn flip_across(&mut self, r: usize, survey: &Survey) {
        if self.config.scenario != Scenario::StandbyAcrossFlip || r != 0 {
            return;
        }
        let at = super::hosts::FAULTED;
        let shard = self.cells[at].placement.shard;
        let recorded = (survey.plan().steps.iter()).find_map(|step| match step {
            Step::RecordAttach {
                shard: of, host, ..
            } if *of == shard => Some(*host),
            _ => None,
        });
        let Some(host) = recorded else {
            return;
        };
        if self.recon.across.is_none() {
            let Some(volume) = self.flip_to_spare(at, host, true) else {
                return;
            };
            self.recon.across = Some(Across {
                shard: shard.get(),
                volume,
                host,
                round: self.round - self.host_start,
                crossed: false,
                verdict: None,
                requests: 0,
            });
        }
        let parked = !self.store.0.borrow().parked().is_empty();
        let Some(across) = (self.recon.across).filter(|across| parked && across.host == host)
        else {
            return;
        };
        let (store, released) = (self.store.clone(), self.crossing.clone());
        let then = move || {
            *released.borrow_mut() = Some(store.release());
        };
        let displaced = Key::Volume(across.volume);
        self.reconcilers[0].effects.borrow_mut().before = Some((displaced, Box::new(then)));
    }

    /// Clears loop 0's write hook after its actuation and settles the standby-across-flip case. When the hook
    /// released the flip in this actuation, the case keeps whether the flip committed and the displaced volume's
    /// record gained the recorded host's live attach entry behind it, with the verdict `outcomes` holds for the step
    /// and the actuation's round, and the operator, whose flip has landed, retires the refused volume
    /// ([`Fleet::retire_refused`]). Every actuation of loop 0 from the operator's act on adds the attach requests zone
    /// double `double` logged for the displaced volume from log position `from`.
    fn crossed_back(&mut self, r: usize, outcomes: &[Outcome], (double, from): (usize, usize)) {
        if self.config.scenario != Scenario::StandbyAcrossFlip || r != 0 {
            return;
        }
        self.reconcilers[0].effects.borrow_mut().before = None;
        let Some(mut across) = self.recon.across else {
            return;
        };
        let at = super::hosts::FAULTED;
        let displaced = across.volume;
        let released = self.crossing.borrow_mut().take();
        if let Some(released) = released {
            let flipped = matches!(released[..], [Written::Committed(_)])
                && self.record_now(at).active != displaced;
            let recorded = (self.volume_record(displaced))
                .is_some_and(|held| held.live(across.host).is_some());
            across.crossed = flipped && recorded;
            across.round = self.round - self.host_start;
            let step = outcomes.iter().find(|outcome| {
                matches!(outcome.step, Step::RecordAttach { shard, host, .. }
                    if shard.get() == across.shard && host == across.host)
            });
            across.verdict = step.map(|outcome| outcome.verdict);
            if flipped {
                self.retire_refused(at, displaced);
            }
        }
        use crate::failover::zone_loop::tests::world::Event;
        let log = self.zones[double].log.borrow();
        let attached =
            |event: &&Event| matches!(event, Event::Attach(volume, _) if *volume == displaced);
        across.requests += log.iter().skip(from).filter(attached).count() as u32;
        drop(log);
        self.recon.across = Some(across);
    }

    /// Clears loop 0's read hook after its actuation, takes the slot-moved witness if that hook's write committed, and
    /// returns reconciler 1's loop from the race, which actuated its survey of the round. The witness enters the log
    /// alone, where the report reads the move, and the fleet's `planted` flag stays with the profile's one-shot
    /// plants: it gates them, and one may fall due after the move.
    pub(super) fn raced_back(&mut self) {
        if self.reconcilers.is_empty() {
            return;
        }
        let mut effects = self.reconcilers[0].effects.borrow_mut();
        let unfired = effects.hook.take().is_some();
        effects.after = None;
        effects.listings = None;
        drop(effects);
        if let Some(moved) = self.moved.borrow_mut().take() {
            self.recon.slot_moved = Some(moved);
        }
        let Some((other, survey, outcomes)) = self.raced.borrow_mut().take() else {
            let lost = unfired && self.config.scenario == Scenario::Racing;
            assert!(!lost, "reconciler 0 read no census, so the race never ran");
            return;
        };
        self.reconcilers[1].zone_loop = Some(other);
        self.recon.raced = true;
        self.logged(1, &survey, &outcomes, &[]);
    }

    /// Logs reconciler `r`'s actuation of `survey`: `outcomes` are its steps' results and `detaches` the detach
    /// requests its zone double logged during that actuation. The survey's status enters the log under `r`: its cap
    /// warning as `r`'s latest and its zone host hold in `r`'s count, at the round of the actuation. Each outcome
    /// enters [`ReconLog::outcomes`] as one row under the round and the reconciler's actor. A `Detach` step enters the
    /// reclaim log only with its request among `detaches`, and an `End` or `ReleaseAttach` step only with a committed
    /// write of the actor's incarnation that moved the host's entry to `Ended` or `Gone` on the volume `survey` read
    /// active for the shard, which is the volume those steps write, whatever the step's verdict and whatever volume the
    /// shard record names after the actuation.
    fn logged(
        &mut self,
        r: usize,
        survey: &Survey,
        outcomes: &[Outcome],
        detaches: &[(VolumeId, InstanceId)],
    ) {
        let after_loss = self.log.host_losses > 0;
        let round = self.round - self.host_start;
        let status = survey.status();
        let need_of = |shard| {
            let row = status.shards.iter().find(|row| row.shard == shard);
            row.and_then(|row| match row.state {
                ShardState::Enrolling { need, .. } => Some(need),
                _ => None,
            })
        };
        for row in &status.shards {
            let Some(at) = self.cell_of(row.shard) else {
                continue;
            };
            if let ShardState::Enrolling { host, .. } = row.state
                && !self.cells[at].planned.iter().any(|(of, _)| *of == host)
            {
                let live = self.volume_now(at).live(host).is_some();
                self.cells[at].planned.push((host, live));
            }
        }
        self.recon.cap_below_by(r, status);
        self.recon.held_by(r, status, round);
        super::topology::log_tick(round, r, status);
        let (ended, gone, confirmations) = {
            let mut effects = self.reconcilers[r].effects.borrow_mut();
            (
                std::mem::take(&mut effects.ended),
                std::mem::take(&mut effects.gone),
                std::mem::take(&mut effects.confirmations),
            )
        };
        let own = &mut self.reconcilers[r];
        own.owed = (own.confirmed).owed(survey, outcomes, confirmations);
        let surveyed = |shard| {
            let view = survey.observation().zone.as_ref().ok()?;
            let held = view.shards.iter().find(|held| held.shard == shard)?;
            Some(held.records.as_ref().ok()?.as_ref()?.record.active)
        };
        let actor = self.reconcilers[r].actor_id(self.topology.members.len());
        for outcome in outcomes {
            let shard = outcome.step.shard();
            self.recon.outcomes.push(Stepped {
                round,
                actor,
                step: outcome.step,
                verdict: outcome.verdict,
                sent: super::degraded::sent(outcome),
            });
            let Some(at) = self.cell_of(shard) else {
                continue;
            };
            if matches!(outcome.step, Step::Replace { .. }) {
                self.replace_logged(at, outcome);
            }
            let written = |moved: &[(VolumeId, Host)], host| {
                surveyed(shard).is_some_and(|volume| moved.contains(&(volume, host)))
            };
            let reclaimed = match outcome.step {
                Step::End { host, .. } if written(&ended, host) => Some((Reclaim::End, host)),
                Step::ReleaseAttach { host, .. } if written(&gone, host) => {
                    Some((Reclaim::Release, host))
                }
                _ => None,
            };
            if let Some((phase, host)) = reclaimed {
                (self.recon.reclaims).push((shard.get(), phase, host.get()));
                if phase == Reclaim::End {
                    let zone = self.reconcilers[r].zone;
                    self.leftover_ended(zone, (shard.get(), host.get()));
                }
            }
            match (outcome.step, outcome.verdict) {
                (Step::Reserve { .. }, Verdict::Advance) => {
                    self.recon.reservations += 1;
                    self.recon.contended += u32::from(r == 1 && after_loss);
                }
                (Step::Designate { host, .. }, Verdict::Advance) => {
                    let repair = need_of(shard).map_or(Repair::Cover, Repair::Need);
                    if repair == Repair::Need(Need::Fresh)
                        && let Some(member) = self.member_of(host)
                    {
                        let owner = self.cells[at].owner;
                        self.recon.premise_failed |= !self.prober_premise(member, owner);
                    }
                    let planned = self.cells[at].planned.iter();
                    let attached = planned.rev().find(|(of, _)| *of == host);
                    self.recon.designations.push(Designation {
                        shard: shard.get(),
                        host: host.get(),
                        repair,
                        attached: attached.is_some_and(|(_, live)| *live),
                        after_loss,
                        round,
                    });
                }
                (Step::Release { .. }, Verdict::Advance) => self.recon.releases += 1,
                (Step::Detach { host, .. }, Verdict::Advance)
                    if self.detach_sent(detaches, at, host) =>
                {
                    (self.recon.reclaims).push((shard.get(), Reclaim::Detach, host.get()));
                }
                (step, verdict @ (Verdict::Wait(_) | Verdict::Alarm(_)))
                    if !matches!(verdict, Verdict::Wait(Reason::Budget | Reason::Settling)) =>
                {
                    self.recon.refuse(shard.get(), Refused::Step(step, verdict));
                }
                _ => {}
            }
        }
        if survey.status().holds.warm_up {
            return;
        }
        for row in &survey.status().shards {
            if let Some(at) = self.cell_of(row.shard) {
                self.full(at, row.blocker);
                self.collect(at, row.state, row.blocker);
            }
        }
    }

    /// Counts the first `CensusFull` row of each of cell `at`'s needs, with the need, whether the zone double lists the
    /// owner running, and the census entry count.
    fn full(&mut self, at: usize, blocker: Option<Blocker>) {
        if blocker != Some(Blocker::CensusFull) {
            return;
        }
        let record = self.record_now(at);
        let Some(need) = need(&record, |host| self.lost(host)) else {
            return;
        };
        let shard = record.shard.get();
        let repair = Repair::Need(need);
        if (self.recon.fulls.iter()).any(|&(of, held, ..)| of == shard && held == repair) {
            return;
        }
        let census = self.census_now(self.zone_of(at)).map_or(0, |c| c.len());
        let running = !self.lost(record.owner);
        self.recon.fulls.push((shard, repair, running, census));
        self.recon.refused_full += 1;
    }

    /// Collects one status row of cell `at`, of a survey out of warm-up: the row joins the shard's stream of blocker
    /// runs ([`ReconLog::runs`]), and the cell takes the row's blocker, which the blocker log enters when the cell did
    /// not carry it and no plant (`UnbackedBlocker`, `SilentBlocker`) alters the entry. The open run is found by the
    /// shard alone, so the stream holds the rows of every reconciler of the shard's zone in the order
    /// [`Fleet::logged`] collects them: a row whose blocker differs from the open run's ends that run at this round,
    /// and when it names a blocker it starts the next run there, whichever reconciler's survey either row came from.
    fn collect(&mut self, at: usize, state: ShardState, blocker: Option<Blocker>) {
        let shard = self.cells[at].placement.shard.get();
        let round = self.round - self.host_start;
        let runs = &mut self.recon.runs;
        let open = (runs.iter()).rposition(|(of, .., to)| *of == shard && to.is_none());
        if open.map(|run| runs[run].1) != blocker {
            if let Some(run) = open {
                runs[run].3 = Some(round);
            }
            runs.extend(blocker.map(|blocker| (shard, blocker, round, None)));
        }
        if !self.recon.planted
            && blocker.is_none()
            && self.config.planted_at(Plant::UnbackedBlocker, at)
        {
            self.recon.planted = true;
            self.planted = true;
            self.recon.block(shard, Blocker::CensusFull, None);
            self.cells[at].blocker = Some(Blocker::CensusFull);
            return;
        }
        if self.cells[at].blocker == blocker {
            return;
        }
        let Some(blocker) = blocker else {
            self.cells[at].blocker = None;
            return;
        };
        if self.config.planted_at(Plant::SilentBlocker, at) {
            self.planted = true;
            return;
        }
        self.recon
            .enter(shard, Refused::Status(state, blocker), blocker);
        self.cells[at].blocker = Some(blocker);
        self.volumes.retained += u32::from(blocker == Blocker::VolumeImpaired);
    }

    /// Each running host of cell `at`'s zone reads the shard's record again, a record view
    /// ([`Fleet::read_record`]), and resyncs its agent.
    pub(super) fn reread_hosts(&mut self, at: usize) {
        let zone = self.cells[at].placement.zone;
        for host in 0..self.hosts.len() {
            if self.hosts[host].up == Up::Running && self.topology.members[host].zone == zone {
                self.read_record(host, at);
                self.sync(host);
            }
        }
    }

    fn prober_premise(&self, observer: usize, owner: Host) -> bool {
        let members = &self.topology.members;
        let Some(owner) = self.member_of(owner) else {
            return false;
        };
        let zone = members[observer].zone;
        let partitions: std::collections::BTreeSet<u32> = (0..members.len())
            .filter(|&p| p != observer && members[p].zone == zone)
            .filter(|&p| self.hosts[p].up == Up::Running)
            .map(|p| members[p].partition.0)
            .filter(|&p| p != members[owner].partition.0)
            .collect();
        partitions.len() >= 2
    }

    /// The local record `member` persists for its attach of cell `at`'s volume under `key` (KEY-PER-ATTACH). An
    /// enrollment period passes the key `enroll_standby` hands its persist, so a retried enrollment of the same
    /// attach persists the same pair. [`Fleet::activate_fresh`] passes the key of the owner's live attach in the
    /// replacement's volume record, or the member's seeded key when that record gives none, for the local record of
    /// the replacement's owner.
    pub(super) fn local_record(
        &self,
        at: usize,
        member: usize,
        key: crate::failover::identity::Key,
    ) -> crate::failover::record::LocalRecord {
        let placement = self.cells[at].placement;
        let instance = self.topology.members[member].instance;
        bound_record(
            instance,
            placement.volume,
            key.encode(),
            member as u8 + FIRST_HOST_ID,
        )
    }
}
