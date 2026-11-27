//! The drawn fault rounds of `Scenario::Cycles` on the `large` layout: each root draws [`ROUNDS`] rounds of legal
//! fault kinds, [`SPAN_ROUNDS`] apart from [`FIRST_ROUND`], against a slot ledger that keeps every drawn episode
//! within the hosts' tenure slots. Before each round and after the last the fleet samples every serving tenure's
//! transient counts and storage tables (the boundary ledger), and the crash-window census reads which required
//! sites the runs reached. Replaying a run reproduces its sequence of fault rounds.

use std::collections::{BTreeMap, BTreeSet};

use crate::sim::cut::{Class, Site};
use crate::sim::ledger::UNDECIDED;

use super::super::cycles::Verdict;
use super::super::cycles::census::{Descriptor, Status};
use super::catalog::{Entry, Required};
use super::draws::{self, Draws, Refusal, Tag};
use super::faults::{Action, Episode, Reach, Trigger};
use super::hosts::{BRIEF_ROUNDS, PAUSE_ROUNDS, Scenario};
use super::topology::{Placing, Topology};
use super::{Config, Fleet, Live, Report, Stopped, replay, run};
use crate::net::observe::{Lenses, Tables, tables};

pub(crate) const ROUNDS: usize = 16;
pub(crate) const FIRST_ROUND: u64 = 100;
pub(crate) const SPAN_ROUNDS: u64 = 400;
pub(crate) const LOSS_ROUNDS: u64 = 120;
pub(crate) const SLOTS_PER_HOST: usize = 10;
pub(crate) const RERUN_SLOTS: usize = 2;

#[derive(Debug, Clone, Copy, PartialEq, Eq, PartialOrd, Ord)]
pub(crate) enum Kind {
    Restart,
    Loss,
    Pause,
    Isolation,
    Stall,
    ReconcilerOutage,
    ReconcilerLatency,
    DutyOutage,
    DutyLatency,
    PlaneOutage,
    ZoneLoss,
    /// A host's restart beside a store outage of the restarting host's owner processes.
    RestartOutage,
    /// `RestartUnknown` pairs a host restart with an unknown reply to the shard-record write of the first shard the
    /// host restarts.
    RestartUnknown,
    /// `LossUnknown` pairs a host loss with an unknown reply to the standby taking over the lost host's first shard.
    LossUnknown,
}

impl Kind {
    pub(crate) const ALL: [Self; 14] = [
        Self::Restart,
        Self::Loss,
        Self::Pause,
        Self::Isolation,
        Self::Stall,
        Self::ReconcilerOutage,
        Self::ReconcilerLatency,
        Self::DutyOutage,
        Self::DutyLatency,
        Self::PlaneOutage,
        Self::ZoneLoss,
        Self::RestartOutage,
        Self::RestartUnknown,
        Self::LossUnknown,
    ];

    pub(crate) fn name(self) -> &'static str {
        match self {
            Self::Restart => "host-restart",
            Self::Loss => "host-loss",
            Self::Pause => "host-pause",
            Self::Isolation => "host-isolation",
            Self::Stall => "device-stall",
            Self::ReconcilerOutage => "reconciler-store-outage",
            Self::ReconcilerLatency => "reconciler-store-latency",
            Self::DutyOutage => "duty-store-outage",
            Self::DutyLatency => "duty-store-latency",
            Self::PlaneOutage => "control-plane-outage",
            Self::ZoneLoss => "zone-loss",
            Self::RestartOutage => "host-restart-store-outage",
            Self::RestartUnknown => "host-restart-unknown-reply",
            Self::LossUnknown => "host-loss-unknown-takeover",
        }
    }

    /// The episodes a drawn round of the kind fires: two for a composed kind, the crash and its store fault.
    pub(crate) fn episodes(self) -> usize {
        match self {
            Self::RestartOutage | Self::RestartUnknown | Self::LossUnknown => 2,
            _ => 1,
        }
    }

    const fn code(self) -> u64 {
        match self {
            Self::Restart => 1,
            Self::Loss => 2,
            Self::Pause => 3,
            Self::Isolation => 4,
            Self::Stall => 5,
            Self::ReconcilerOutage => 6,
            Self::ReconcilerLatency => 7,
            Self::DutyOutage => 8,
            Self::DutyLatency => 9,
            Self::PlaneOutage => 10,
            Self::ZoneLoss => 11,
            Self::RestartOutage => 12,
            Self::RestartUnknown => 13,
            Self::LossUnknown => 14,
        }
    }
}

/// Drawn cycles select from a set of [`Kind::code`] values. [`Kinds::DRAWN`] contains the standalone kinds.
/// Tests select composed kinds with [`Kinds::with`].
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) struct Kinds(u16);

impl Kinds {
    pub(crate) const DRAWN: Self = Self(0b0000_0111_1111_1111);

    /// The set with `kind` added.
    pub(crate) const fn with(self, kind: Kind) -> Self {
        Self(self.0 | 1 << (kind.code() - 1))
    }

    pub(crate) const fn contains(self, kind: Kind) -> bool {
        self.0 & 1 << (kind.code() - 1) != 0
    }

    pub(crate) const fn bits(self) -> u16 {
        self.0
    }
}

/// A drawn round's kind and the member, cell or zone it targets.
pub(crate) type Drawn = (Kind, u64);

/// The fewest objects a shard of a cycles shape holds: object 1 for the boot tenure's INVALIDATE, one object for
/// each return the slot ledger admits one shard of the `large` layout, and one object outside them for the next
/// recovery's sweep or a GET. A restart debits a host one slot for each shard it holds, so a shard returns on its
/// boot owner once for each whole batch of the owner's boot shards that the owner's free slots hold. A shard
/// changes hosts once, together with every shard its owner hands the same standby, and returns there once for each
/// whole batch of the standby's boot shards and the taken ones that the slots left after the takeover hold.
pub(crate) fn objects() -> u8 {
    let layout = Placing::LARGE;
    let free = SLOTS_PER_HOST - RERUN_SLOTS;
    let owned = |host: usize| layout.iter().filter(|placed| placed.0 == host).count();
    let returns = layout.iter().map(|&(owner, standby)| {
        let handed = (layout.iter())
            .filter(|&&placed| placed == (owner, standby))
            .count();
        let held = owned(standby) + handed;
        (free - owned(owner)) / owned(owner) + free.saturating_sub(held) / held
    });
    let most = returns.max().expect("a placed shard");
    u8::try_from(1 + most + 1).expect("an object count of the fixture")
}

/// The draw's model of each host's free tenure slots after boot, with [`RERUN_SLOTS`] per host held out of the draw
/// for reruns: a restart or a zone's return charges each shard the host holds, a loss, pause or isolation charges
/// each taking standby, and a brief stall charges the shard's modeled owner. `lose`, `restart` and the stall debit
/// take a target that `targets` admitted. The ledger and the draw order are part of what `IDENTITY_TAG` stands for.
struct Ledger {
    owner: Vec<usize>,
    standby: Vec<Option<usize>>,
    slots: Vec<usize>,
    /// Whether the script holds a zone loss: a run draws at most one.
    zone_lost: bool,
    /// The zones whose control-plane outage the script holds: a run draws at most one a zone, the count
    /// `Faults::admit_planes` admits.
    planes: BTreeSet<u64>,
}

impl Ledger {
    fn new(topology: &Topology) -> Self {
        let owner: Vec<usize> = topology.placements.iter().map(|p| p.owner).collect();
        let standby = topology
            .placements
            .iter()
            .map(|p| Some(p.standby))
            .collect();
        let mut slots = vec![SLOTS_PER_HOST - RERUN_SLOTS; topology.members.len()];
        for &member in &owner {
            slots[member] -= 1;
        }
        Self {
            owner,
            standby,
            slots,
            zone_lost: false,
            planes: BTreeSet::new(),
        }
    }

    fn held(&self, member: usize) -> usize {
        self.owner.iter().filter(|&&of| of == member).count()
    }

    fn restartable(&self, member: usize) -> bool {
        self.slots[member] >= self.held(member)
    }

    /// Whether each shard `member` owns has a standby on another host, with a free slot for every shard it takes.
    fn hands_over(&self, member: usize) -> bool {
        let mut takers: BTreeMap<usize, usize> = BTreeMap::new();
        for (at, &owner) in self.owner.iter().enumerate() {
            if owner != member {
                continue;
            }
            match self.standby[at] {
                Some(standby) if standby != member => *takers.entry(standby).or_insert(0) += 1,
                _ => return false,
            }
        }
        (takers.iter()).all(|(&taker, &count)| self.slots[taker] >= count)
    }

    fn lose(&mut self, member: usize) {
        for at in 0..self.owner.len() {
            if self.standby[at] == Some(member) {
                self.standby[at] = None;
            }
            if self.owner[at] == member {
                let taker = self.standby[at].take().expect("a known standby");
                self.owner[at] = taker;
                self.slots[taker] -= 1;
            }
        }
    }

    fn restart(&mut self, member: usize) {
        self.slots[member] -= self.held(member);
    }

    /// The standby that takes `member`'s first owned shard over, the host a [`Kind::LossUnknown`] arms.
    fn taker(&self, member: usize) -> Option<usize> {
        let at = self.owner.iter().position(|&of| of == member)?;
        self.standby[at]
    }
}

fn targets(kind: Kind, topology: &Topology, (ledger, drawn): (&Ledger, Kinds)) -> Vec<u64> {
    if !drawn.contains(kind) {
        return Vec::new();
    }
    let members = 0..topology.members.len();
    let zones = 1..=topology
        .members
        .iter()
        .map(|of| of.zone.0)
        .max()
        .unwrap_or(1);
    match kind {
        Kind::Restart => members
            .filter(|&m| ledger.restartable(m))
            .map(|m| m as u64)
            .collect(),
        Kind::RestartOutage | Kind::RestartUnknown => members
            .filter(|&m| ledger.held(m) > 0 && ledger.restartable(m))
            .map(|m| m as u64)
            .collect(),
        // An unknown takeover reply may leave the lost host the owner, so its return restarts its shards.
        Kind::LossUnknown => (members)
            .filter(|&m| ledger.held(m) > 0 && ledger.hands_over(m) && ledger.restartable(m))
            .map(|m| m as u64)
            .collect(),
        Kind::Loss | Kind::Pause | Kind::Isolation => (members)
            .filter(|&m| ledger.held(m) > 0 && ledger.hands_over(m))
            .map(|m| m as u64)
            .collect(),
        Kind::Stall => (0..ledger.owner.len())
            .filter(|&at| ledger.slots[ledger.owner[at]] >= 1)
            .map(|at| at as u64)
            .collect(),
        Kind::ZoneLoss if ledger.zone_lost => Vec::new(),
        Kind::ZoneLoss => zones
            .filter(|&zone| {
                let mut of_zone = members
                    .clone()
                    .filter(|&m| topology.members[m].zone.0 == zone);
                of_zone.all(|m| ledger.restartable(m))
            })
            .map(u64::from)
            .collect(),
        Kind::PlaneOutage => (zones.map(u64::from))
            .filter(|zone| !ledger.planes.contains(zone))
            .collect(),
        Kind::ReconcilerOutage | Kind::ReconcilerLatency | Kind::DutyOutage | Kind::DutyLatency => {
            zones.map(u64::from).collect()
        }
    }
}

fn episodes(
    kind: Kind,
    target: u64,
    at: u64,
    (commit, taker): (bool, usize),
    topology: &Topology,
) -> Vec<Episode> {
    let crash = |heal| Episode {
        trigger: Trigger::AtTime(at),
        scope: vec![target as usize],
        action: Action::Crash,
        heal: Some(heal),
    };
    let arm = |member: usize| Episode {
        trigger: Trigger::AtTime(at),
        scope: vec![member],
        action: Action::RestartArm(crate::storage::store::sim::Arm::Timeout { commit }),
        heal: None,
    };
    match kind {
        Kind::RestartOutage => vec![
            crash(super::restarting::DOWN_ROUNDS),
            Episode {
                trigger: Trigger::AtTime(at),
                ..super::degraded::window(
                    vec![super::restarting::owner_actor(target as usize) as usize],
                    Action::Outage,
                )
            },
        ],
        Kind::RestartUnknown => vec![crash(super::restarting::DOWN_ROUNDS), arm(target as usize)],
        Kind::LossUnknown => vec![crash(LOSS_ROUNDS), arm(taker)],
        _ => vec![episode(kind, target, at, topology)],
    }
}

fn episode(kind: Kind, target: u64, at: u64, topology: &Topology) -> Episode {
    let trigger = Trigger::AtTime(at);
    let members = topology.members.len();
    let one = |action, heal| Episode {
        trigger,
        scope: vec![target as usize],
        action,
        heal: Some(heal),
    };
    let zone_cells = |zone: u64| {
        (topology.placements.iter().enumerate())
            .filter(move |(_, p)| u64::from(p.zone.0) == zone)
            .map(|(at, _)| super::duty_actor(at) as usize)
            .collect::<Vec<usize>>()
    };
    let window = |scope, action| Episode {
        trigger,
        scope,
        action,
        heal: Some(super::degraded::FAULT_ROUNDS),
    };
    let reconciler = members + target as usize - 1;
    let latency = Action::Latency(super::degraded::LATENCY_ROUNDS);
    match kind {
        Kind::Restart => one(Action::Crash, super::restarting::DOWN_ROUNDS),
        Kind::Loss => one(Action::Crash, LOSS_ROUNDS),
        Kind::Pause => one(Action::Pause, PAUSE_ROUNDS),
        Kind::Isolation => one(Action::Partition, PAUSE_ROUNDS),
        Kind::Stall => Episode {
            trigger,
            scope: Vec::new(),
            action: Action::Stall(target as usize),
            heal: Some(BRIEF_ROUNDS),
        },
        Kind::ReconcilerOutage => window(vec![reconciler], Action::Outage),
        Kind::ReconcilerLatency => window(vec![reconciler], latency),
        Kind::DutyOutage => window(zone_cells(target), Action::Outage),
        Kind::DutyLatency => window(zone_cells(target), latency),
        Kind::PlaneOutage => window(Vec::new(), Action::PlaneOutage(target as u16)),
        Kind::RestartOutage | Kind::RestartUnknown | Kind::LossUnknown => {
            unreachable!("a composed kind's episodes come from `episodes`")
        }
        Kind::ZoneLoss => Episode {
            trigger,
            scope: (0..members)
                .filter(|&m| u64::from(topology.members[m].zone.0) == target)
                .collect(),
            action: Action::Crash,
            heal: Some(super::zones::ZONE_DOWN_ROUNDS),
        },
    }
}

pub(super) fn draw(
    topology: &Topology,
    draws: &mut Draws,
    drawn: Kinds,
) -> Result<(Vec<Episode>, Vec<Drawn>), Refusal> {
    let mut ledger = Ledger::new(topology);
    let (mut episodes, mut kinds) = (Vec::new(), Vec::new());
    for round in 0..ROUNDS {
        let open: Vec<(Kind, Vec<u64>)> = (Kind::ALL.into_iter())
            .map(|kind| (kind, targets(kind, topology, (&ledger, drawn))))
            .filter(|(_, targets)| !targets.is_empty())
            .collect();
        let codes: Vec<u64> = open.iter().map(|(kind, _)| kind.code()).collect();
        let (kind, targets) = &open[draws.pick(draws::EPISODE, Tag::Kind, &codes)?];
        let target = draws.value(draws::EPISODE, Tag::Actor, targets)?;
        let commit = match kind {
            Kind::RestartUnknown | Kind::LossUnknown => {
                draws.value(draws::EPISODE, Tag::Actor, &[0, 1])? == 1
            }
            _ => false,
        };
        let taker = ledger.taker(target as usize).unwrap_or_default();
        match kind {
            Kind::Restart | Kind::RestartOutage | Kind::RestartUnknown => {
                ledger.restart(target as usize)
            }
            Kind::Stall => ledger.slots[ledger.owner[target as usize]] -= 1,
            Kind::PlaneOutage => {
                ledger.planes.insert(target);
            }
            Kind::Loss | Kind::Pause | Kind::Isolation => ledger.lose(target as usize),
            Kind::LossUnknown => {
                ledger.restart(target as usize);
                ledger.lose(target as usize)
            }
            Kind::ZoneLoss => {
                ledger.zone_lost = true;
                let members = 0..topology.members.len();
                let of_zone = members.filter(|&m| u64::from(topology.members[m].zone.0) == target);
                for member in of_zone.collect::<Vec<_>>() {
                    ledger.restart(member);
                }
            }
            Kind::ReconcilerOutage
            | Kind::ReconcilerLatency
            | Kind::DutyOutage
            | Kind::DutyLatency => {}
        }
        let at = FIRST_ROUND + round as u64 * SPAN_ROUNDS;
        episodes.extend(self::episodes(*kind, target, at, (commit, taker), topology));
        kinds.push((*kind, target));
    }
    Ok((episodes, kinds))
}

pub(super) fn horizon(scenario: Scenario, base: u64) -> u64 {
    match scenario {
        Scenario::Cycles => base + FIRST_ROUND + ROUNDS as u64 * SPAN_ROUNDS,
        _ => base,
    }
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub(crate) struct Boundary {
    pub(crate) round: u32,
    pub(crate) shard: u32,
    /// Filling slots, reserved bytes, pending ledger marks, escrowed units, held INVALIDATEs and quarantined slots;
    /// `None` when the tenure's pool or its ledger reads nothing.
    pub(crate) transients: Option<[u64; 6]>,
    pub(crate) tables: Tables,
}

#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub(crate) struct CycleLog {
    pub(crate) kinds: Vec<Drawn>,
    /// Each drawn round's episode as the dependency-fault judgments read a script: its action, its store reach and
    /// its heal, in the order of `kinds`.
    pub(crate) script: Vec<(Action, Reach, Option<u64>)>,
    pub(crate) samples: Vec<Boundary>,
    pub(crate) sampled: u32,
    pub(crate) reached: BTreeSet<(Class, Site)>,
    pub(crate) crashes: u32,
    /// Each boundary's shards with no serving tenure, by boundary and shard: unjudged at that boundary.
    pub(crate) unserved: Vec<(u32, u32)>,
    /// The count of episodes fired when each boundary was sampled, by boundary.
    pub(crate) fired_at: Vec<usize>,
}

impl CycleLog {
    pub(super) fn line(&self) -> String {
        let kinds: Vec<String> = (self.kinds.iter())
            .map(|(kind, target)| format!("{}:{target}", kind.name()))
            .collect();
        let reached: Vec<String> = (self.reached.iter())
            .map(|(class, site)| format!("{class:?}/{}", site.name()))
            .collect();
        format!(
            "cycles rounds {kinds:?} boundaries {} samples {} crashes {} reached {reached:?}",
            self.sampled,
            self.samples.len(),
            self.crashes,
        )
    }
}

pub(crate) const REQUIRED: Descriptor = [
    (Class::ProcessDeath, &[]),
    (Class::HostOrDevice, &[Site::Response, Site::Persistence]),
    (Class::ControllerReset, &[]),
    (Class::ReplacementAttach, &[]),
];

impl Fleet<'_> {
    pub(super) fn crash_window(&mut self, member: usize) {
        if self.config.scenario != Scenario::Cycles {
            return;
        }
        self.cycles.crashes += 1;
        let held = |at: usize| self.cells[at].holder == member;
        let unsettled =
            (0..self.cells.len()).any(|at| held(at) && !self.cells[at].unsettled.is_empty());
        if unsettled {
            (self.cycles.reached).insert((Class::HostOrDevice, Site::Persistence));
        }
    }

    pub(super) fn boundary(&mut self, live: &mut Live<'_>) -> Result<(), Stopped> {
        if self.config.scenario != Scenario::Cycles {
            return Ok(());
        }
        let next = self.cycles.sampled as usize;
        if next >= ROUNDS {
            return Ok(());
        }
        let since = self.round - self.host_start;
        if since + 1 < FIRST_ROUND + next as u64 * SPAN_ROUNDS {
            return Ok(());
        }
        // A boundary samples the fleet at rest. Until then the host loop heals the fired episodes and runs the queued
        // owner processes on its turns, and the round's episode waits for the sample (`Fleet::bounded`).
        if !self.rested() {
            return Ok(());
        }
        self.drain(live)?;
        if !self.rested() {
            return Ok(());
        }
        self.sample_boundary(live);
        Ok(())
    }

    /// Whether the fleet is at rest: every fired episode has healed, every bring-up has risen, and the host loop holds
    /// no restart of a named owner or of a returned host and no next incarnation of an owner process. Such a process
    /// reads its shard's records when it runs, so an episode that fired ahead of it would sample that shard as
    /// untouched and then see the read.
    fn rested(&self) -> bool {
        self.faults.healed()
            && self.rises.is_empty()
            && self.restarts.is_empty()
            && self.returns.is_empty()
            && self.reruns.is_empty()
            && self.refused.is_empty()
    }

    /// Whether an episode set for round `at` may fire: in a drawn-cycles run, once the boundary before its round is
    /// sampled.
    pub(super) fn bounded(&self, at: u64) -> bool {
        self.config.scenario != Scenario::Cycles
            || at < FIRST_ROUND
            || u64::from(self.cycles.sampled) > (at - FIRST_ROUND) / SPAN_ROUNDS
    }

    pub(super) fn last_boundary(&mut self, live: &Live<'_>) {
        if self.config.scenario == Scenario::Cycles {
            self.sample_boundary(live);
        }
    }

    fn sample_boundary(&mut self, live: &Live<'_>) {
        let round = self.cycles.sampled;
        let fired = self
            .faults
            .fired
            .iter()
            .filter(|fired| fired.is_some())
            .count();
        self.cycles.fired_at.push(fired);
        for at in 0..self.cells.len() {
            let Some(serving) = live.get(at).and_then(Option::as_ref) else {
                let shard = self.cells[at].placement.shard.get();
                self.cycles.unserved.push((round, shard));
                continue;
            };
            let pool = serving.storage.pool_report();
            let ledger = pool.as_ref().and_then(|pool| pool.ledger);
            let transients = pool.as_ref().zip(ledger).map(|(pool, ledger)| {
                [
                    ledger.slots.filling as u64,
                    ledger.raw.reserved as u64,
                    pool.pending_marks as u64,
                    pool.escrow_units,
                    serving.owner.held_invalidations() as u64,
                    ledger.slots.quarantined as u64,
                ]
            });
            let tables = tables(serving.storage, &mut Lenses::default());
            self.cycles.samples.push(Boundary {
                round,
                shard: self.cells[at].placement.shard.get(),
                transients,
                tables,
            });
        }
        self.cycles.sampled += 1;
    }
}

use super::hosts::{CYCLE_BOUNDARIES, CYCLE_ROUNDS, CYCLE_UNREAD, CYCLE_UNTOUCHED};
use super::oracles::CYCLE_TRANSIENT;

pub(crate) fn broken(report: &Report) -> Option<Verdict> {
    let log = &report.cycles;
    for boundary in &log.samples {
        let at = format!("boundary {} shard {}", boundary.round, boundary.shard);
        if let Some(transients) = boundary.transients
            && transients.iter().any(|&count| count != 0)
        {
            return Some(Verdict::Fail(
                CYCLE_TRANSIENT,
                format!("{at}: {transients:?}"),
            ));
        }
        if let Tables::Violated(rule) = boundary.tables {
            return Some(Verdict::Fail(rule, at));
        }
    }
    None
}

pub(crate) fn witnesses(report: &Report) -> Vec<(bool, &'static str)> {
    let log = &report.cycles;
    let fired = report
        .hosts
        .fired
        .iter()
        .filter(|fired| fired.is_some())
        .count();
    // A composed round fires two episodes: every drawn episode fires.
    let episodes = report.hosts.fired.len();
    let read = (log.samples.iter())
        .all(|b| b.transients.is_some() && !matches!(b.tables, Tables::Unreadable(_)));
    let untouched = match report.verdicts.untouched {
        Verdict::Pass => true,
        Verdict::Unrun(why) => why == super::oracles::NO_OVERLAP,
        _ => false,
    };
    vec![
        (fired == episodes && log.kinds.len() == ROUNDS, CYCLE_ROUNDS),
        (boundaries_complete(report), CYCLE_BOUNDARIES),
        (read && !log.samples.is_empty(), CYCLE_UNREAD),
        (untouched, CYCLE_UNTOUCHED),
    ]
}

/// Whether the run sampled a boundary before each drawn round and after the last, and each boundary names every
/// shard of the run's shape once, as a sample of its serving tenure or as unserved: boundary `k` was sampled with
/// exactly the episodes of the `k` rounds before it fired, and the last with all of them. Episodes fire in script
/// order. Each drawn round's episodes fire together, in a later round than the preceding group's, so the episodes
/// fired by boundary `k` are those of the script's first `k` rounds.
pub(crate) fn boundaries_complete(report: &Report) -> bool {
    let log = &report.cycles;
    let boundaries = ROUNDS + 1;
    // `Topology::draw` numbers the shape's shards from 1.
    let shards = 1..=report.config.shape.shards;
    let mut named: BTreeMap<(u32, u32), usize> = BTreeMap::new();
    let sampled = log
        .samples
        .iter()
        .map(|sample| (sample.round, sample.shard));
    for key in sampled.chain(log.unserved.iter().copied()) {
        *named.entry(key).or_default() += 1;
    }
    let every = (0..boundaries as u32).all(|round| {
        shards
            .clone()
            .all(|shard| named.get(&(round, shard)) == Some(&1))
    });
    let mut fired = vec![0];
    for (kind, _) in &log.kinds {
        fired.push(fired[fired.len() - 1] + kind.episodes());
    }
    // The episodes of one drawn round fire in one round, and each drawn round's in a later round than the last's.
    let rounds = &report.hosts.fired;
    let in_order = rounds.len() == fired[fired.len() - 1]
        && rounds.iter().all(Option::is_some)
        && (1..rounds.len()).all(|episode| match fired.contains(&episode) {
            true => rounds[episode - 1] < rounds[episode],
            false => rounds[episode - 1] == rounds[episode],
        });
    log.sampled as usize == boundaries
        && named.len() == boundaries * shards.count()
        && every
        && log.fired_at == fired
        && in_order
}

/// What a passing run of [`discovery`] keeps for its closing lines.
pub(crate) struct Ran {
    reached: BTreeSet<(Class, Site)>,
    kinds: Vec<Drawn>,
    samples: usize,
    crashes: u32,
    takeovers: u32,
    untouched: bool,
}

pub(crate) fn census(reports: &[Ran]) -> Vec<(Class, Site, Status)> {
    let reached = |class: Class, site: Site| {
        (reports.iter()).any(|report| report.reached.contains(&(class, site)))
    };
    let mut rows = Vec::new();
    for (class, sites) in REQUIRED {
        for site in Site::ALL {
            let status = if UNDECIDED.contains(&site) {
                Status::Undecided
            } else if !sites.contains(&site) {
                Status::NotRequired
            } else if reached(class, site) {
                Status::Covered
            } else {
                Status::Gap
            };
            rows.push((class, site, status));
        }
    }
    rows
}

/// Runs the drawn cycles of `Config::large` on each of `roots`, as [`discover`] does.
///
/// # Errors
///
/// As [`discover`].
pub(crate) fn discovery(roots: std::ops::RangeInclusive<u64>) -> Result<Vec<String>, String> {
    discover(roots.map(Config::large))
}

/// Runs and replays each of `configs` and returns one line a run, the crash-window census, the drawn kinds' counts
/// and the totals. The first passing run's report also goes through the boundary ledger's planted forms
/// ([`controls`]).
///
/// # Errors
///
/// When a run stops, ends without credit pass or replays to another report: the count of such runs, each with its
/// root and its reason, the run lines so far and the report lines of the first that ran. A planted form that reads
/// another verdict than its own returns that verdict.
pub(crate) fn discover(configs: impl Iterator<Item = Config>) -> Result<Vec<String>, String> {
    let (mut lines, mut reports, mut failed, mut first) =
        (Vec::new(), Vec::new(), Vec::new(), None);
    for config in configs {
        let root = config.root;
        let report = match run(&config) {
            Ok(report) => report,
            Err(stopped) => {
                failed.push(format!("root {root}: {stopped:?}"));
                continue;
            }
        };
        let replayed = replay(&config, &report.recording());
        lines.push(super::catalog::verdict_line(
            "fleet: cycles",
            &report,
            |_| true,
        ));
        // A run is credited by credit pass beside an equal replay, under every profile.
        let entry = Entry {
            required: Required::Pass,
            ..Entry::new("cycles", config)
        };
        let credited = entry.credited(&report, &replayed);
        if let Err(why) = credited {
            failed.push(format!("root {root}: {why}"));
            first.get_or_insert_with(|| report.lines().join("\n"));
            continue;
        }
        if reports.is_empty() {
            controls(&report)?;
        }
        reports.push(Ran {
            reached: report.cycles.reached,
            kinds: report.cycles.kinds,
            samples: report.cycles.samples.len(),
            crashes: report.cycles.crashes,
            takeovers: report.takeovers,
            untouched: report.verdicts.untouched == Verdict::Pass,
        });
    }
    if !failed.is_empty() {
        let first = first.unwrap_or_default();
        return Err(format!(
            "{} runs failed: {}\n{}\n{first}",
            failed.len(),
            failed.join("; "),
            lines.join("\n")
        ));
    }
    let rows = census(&reports);
    let count = |status: Status| rows.iter().filter(|(.., of)| *of == status).count();
    let gaps: Vec<String> = (rows.iter())
        .filter(|(.., status)| *status == Status::Gap)
        .map(|(class, site, _)| format!("{class:?}/{}", site.name()))
        .collect();
    lines.push(format!(
        "fleet: cycles census: covered {} gap {} undecided {} not-required {}; gaps {gaps:?}",
        count(Status::Covered),
        count(Status::Gap),
        count(Status::Undecided),
        count(Status::NotRequired)
    ));
    // The composed line counts each kind the case draws.
    let drawn = Kind::ALL
        .into_iter()
        .filter(|&kind| Kinds::DRAWN.contains(kind));
    let mut kinds: BTreeMap<Kind, u32> = drawn.map(|kind| (kind, 0)).collect();
    for report in &reports {
        for (kind, _) in &report.kinds {
            *kinds.entry(*kind).or_default() += 1;
        }
    }
    let counts: Vec<String> = (kinds.iter())
        .map(|(kind, count)| format!("{} {count}", kind.name()))
        .collect();
    lines.push(format!("fleet: cycles composed: {}", counts.join(", ")));
    let samples: usize = reports.iter().map(|r| r.samples).sum();
    let crashes: u32 = reports.iter().map(|r| r.crashes).sum();
    let takeovers: u32 = reports.iter().map(|r| r.takeovers).sum();
    let untouched = reports.iter().filter(|r| r.untouched).count();
    lines.push(format!(
        "fleet: cycles: {} runs of {ROUNDS} rounds passed and replayed; boundary samples {samples} conserved; crashes {crashes}; owner changes {takeovers}; untouched shards passed in {untouched} runs; boundary controls failed by name",
        reports.len()
    ));
    Ok(lines)
}

/// The boundary ledger's planted controls over a passing report: a transient at one sample fails by
/// `CYCLE_TRANSIENT`, storage tables the conservation judge refuses fail by the judge's rule, and an unread pool or
/// unreadable tables read `Unrun(CYCLE_UNREAD)`. The witnesses' controls: a round that did not fire and a drawn round
/// the log lacks read `Unrun(CYCLE_ROUNDS)`, and an untouched-shards check that is unrun for a reason other than
/// `NO_OVERLAP` reads `Unrun(CYCLE_UNTOUCHED)`. Five controls read `Unrun(CYCLE_BOUNDARIES)`: a boundary short of the
/// count, a boundary missing one shard's sample, a boundary sampled after its round's episode fired, a report short
/// of one shard of the shape with that shard's boundary entries, and a report whose first two episodes fired out of
/// script order.
///
/// A duplicate `(round, shard)` sample yields `Verdict::Unrun(CYCLE_BOUNDARIES)`.
/// If the boundaries name every shard as unserved, the run yields `Verdict::Unrun(CYCLE_UNREAD)`.
///
/// # Errors
///
/// A report with no boundary sample, and the verdict of the first altered copy that reads another verdict than its
/// planted form's.
fn controls(report: &Report) -> Result<(), String> {
    if report.cycles.samples.is_empty() {
        return Err("the boundary controls need a report with a boundary sample".to_owned());
    }
    let altered = |edit: &dyn Fn(&mut Boundary)| {
        let mut report = report.clone();
        edit(&mut report.cycles.samples[0]);
        super::hosts::expected(&report)
    };
    let rule = "the planted conservation rule";
    let checks = [
        (
            altered(&|sample| sample.transients = Some([0, 1, 0, 0, 0, 0])),
            CYCLE_TRANSIENT,
        ),
        (
            altered(&|sample| sample.tables = Tables::Violated(rule)),
            rule,
        ),
    ];
    for (verdict, expected) in checks {
        if verdict.rule() != Some(expected) {
            return Err(format!(
                "a boundary control read {verdict:?}, not {expected}"
            ));
        }
    }
    // A round that did not fire, a drawn round the log lacks, a boundary short of the count and an untouched-shards
    // check that read unrun for another reason each read unrun by their own witness.
    let whole = |edit: &dyn Fn(&mut Report)| {
        let mut report = report.clone();
        edit(&mut report);
        super::hosts::expected(&report)
    };
    let unreached = [
        (whole(&|report| report.hosts.fired[0] = None), CYCLE_ROUNDS),
        (
            whole(&|report| {
                report.cycles.kinds.pop();
            }),
            CYCLE_ROUNDS,
        ),
        (
            whole(&|report| report.cycles.sampled -= 1),
            CYCLE_BOUNDARIES,
        ),
        (
            whole(&|report| report.verdicts.untouched = Verdict::Unrun("a planted reason")),
            CYCLE_UNTOUCHED,
        ),
    ];
    // A duplicate `(round, shard)` sample yields `Verdict::Unrun(CYCLE_BOUNDARIES)`.
    let twice = whole(&|report| {
        let again = report.cycles.samples[0].clone();
        report.cycles.samples.push(again);
    });
    // If the boundaries name every shard as unserved, the run yields `Verdict::Unrun(CYCLE_UNREAD)`.
    let unserved = whole(&|report| {
        let log = &mut report.cycles;
        let named = log
            .samples
            .drain(..)
            .map(|sample| (sample.round, sample.shard));
        log.unserved.extend(named);
    });
    let unreached = unreached
        .into_iter()
        .chain([(twice, CYCLE_BOUNDARIES), (unserved, CYCLE_UNREAD)]);
    for (verdict, witness) in unreached {
        if verdict != Verdict::Unrun(witness) {
            return Err(format!("a report short of [{witness}] read {verdict:?}"));
        }
    }
    let unread = [
        altered(&|sample| sample.transients = None),
        altered(&|sample| sample.tables = Tables::Unreadable("the planted read")),
    ];
    for verdict in unread {
        if verdict != Verdict::Unrun(CYCLE_UNREAD) {
            return Err(format!("an unread boundary read {verdict:?}"));
        }
    }
    let incomplete = |edit: &dyn Fn(&mut CycleLog)| {
        let mut report = report.clone();
        edit(&mut report.cycles);
        super::hosts::expected(&report)
    };
    // A boundary missing one shard's sample, and a boundary sampled after its round's episode fired, each read
    // unrun by the boundary witness.
    let skipped = [
        incomplete(&|log| {
            log.samples.remove(0);
        }),
        incomplete(&|log| log.fired_at[1] += 1),
    ];
    for verdict in skipped {
        if verdict != Verdict::Unrun(CYCLE_BOUNDARIES) {
            return Err(format!("an incomplete boundary read {verdict:?}"));
        }
    }
    // A report that lacks one shard of the run's shape, with every boundary entry of that shard, misses the boundary
    // witness. The control reads the witnesses alone: the outcome's other judges index the report's shard list by
    // shard number.
    let mut short = report.clone();
    let dropped = short.shards.pop().map(|shard| shard.placement.shard.get());
    let kept = |shard: u32| Some(shard) != dropped;
    short.cycles.samples.retain(|sample| kept(sample.shard));
    short.cycles.unserved.retain(|&(_, shard)| kept(shard));
    if !witnesses(&short).contains(&(false, CYCLE_BOUNDARIES)) {
        return Err("a report short of one shard reached the boundary witness".to_owned());
    }
    // Reversing the first episodes of rounds one and two preserves each boundary's episode count.
    let mut swapped = report.clone();
    swapped
        .hosts
        .fired
        .swap(0, report.cycles.kinds[0].0.episodes());
    let verdict = super::hosts::expected(&swapped);
    if verdict != Verdict::Unrun(CYCLE_BOUNDARIES) {
        return Err(format!(
            "a report with two episodes out of order read {verdict:?}"
        ));
    }
    Ok(())
}
