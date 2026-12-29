use std::collections::{BTreeMap, BTreeSet, VecDeque};
use std::num::NonZeroU32;

use crate::failover::arbiter::Partition;
use crate::failover::planned::{Kind, RequestKey, decode};
use crate::failover::reconcile::StandbyGate;
use crate::failover::records::{Host, NamedCheckpoint, ShardRecord};
use crate::failover::report::alarm_tests::{Deltas, Input, catalog, controls, evaluate};
use crate::failover::report::tests::bare;
use crate::failover::report::{
    Ended, Exit, ExitOperation, ExitStatus, Health, HostState, Metadata, Phase, RecordedRole,
    Recovery, RecoveryKind, RecoveryOutcome, Resume, VolumeEntry,
};
use crate::failover::retire::Target;
use crate::failover::rollout::tests::{at, kept};
use crate::failover::rollout::{
    Action, Authorization, Bounds, Command, Decision, FormatSet, Order, Reason, Release, State,
    Wave,
};
use crate::failover::serving::State as Serving;
use crate::failover::sim::host;
use crate::failover::zone_loop::config::ZoneConfig;
use crate::failover::zone_loop::directory::{Color, DirectoryState, Listing};
use crate::failover::zone_loop::evidence::{Instance, InstanceState, StatusCheck};
use crate::net::ownership::session_of;
use crate::storage::store::Key;

use super::actuate::{Cell, Snapshot, owner as owner_client, shard};
use super::config::config_of;
use super::directory::{host_key, instance};
use super::observe::{S, ZONE, entry};
use super::takeover_fence::{FRESH_US, marked, nominating};

const TICK: u64 = 10 * S;
const SHARDS_A_HOST: u64 = 4;
const OLD: [u8; 32] = super::observe::BUILD;
const NEW: [u8; 32] = [0x1E; 32];
const PHASE_S: u32 = 100;
const GRACE: u64 = crate::host::agent::RESTART_GRACE_US;
const BRAKE: usize = crate::host::agent::SELF_SUSPECT;

/// How an owner that runs the new build is bad.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum Fault {
    Good,
    AtStart,
    Parks,
    Ends,
    Cold,
    NoEntry,
    NoneServed,
    Unread,
    Flag,
    Mute,
}

const FAULTS: [(&str, Fault); 10] = [
    ("good", Fault::Good),
    ("at-start", Fault::AtStart),
    ("parks", Fault::Parks),
    ("ends", Fault::Ends),
    ("cold", Fault::Cold),
    ("no-entry", Fault::NoEntry),
    ("none-served", Fault::NoneServed),
    ("unread", Fault::Unread),
    ("flag", Fault::Flag),
    ("mute", Fault::Mute),
];

#[derive(Debug, Clone, Copy)]
struct Times {
    dark_us: u64,
    start_us: u64,
    ends_us: u64,
    rolls_us: u64,
    flag_us: u64,
    capture_us: u64,
    lag_us: u64,
    window_us: u64,
    progress_us: u64,
    life_us: u64,
    cap: u32,
    seed: u64,
}

const TIMES: Times = Times {
    dark_us: 5 * S,
    start_us: S,
    ends_us: 300 * S,
    rolls_us: u64::MAX,
    flag_us: 100_000,
    capture_us: 62_700_000,
    lag_us: 0,
    window_us: 10 * S,
    progress_us: 900 * S,
    life_us: 14_400 * S,
    cap: 1,
    seed: 0,
};

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum Stage {
    Loading { until_us: u64 },
    Down { until_us: u64 },
    Serving { opened_us: u64 },
    Parked,
    Away,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum View {
    Nothing,
    Starting,
    Serving {
        attempts: u32,
        cold: bool,
        kind: RecoveryKind,
        ended: Option<Ended>,
    },
}

/// The owner process of one shard, on the host that the shard's record names.
#[derive(Debug, Clone)]
struct Process {
    stage: Stage,
    build: [u8; 32],
    kind: RecoveryKind,
    ended: Option<Ended>,
    bumps: bool,
    published: bool,
    starts: u32,
    first_start_us: u64,
    turned: bool,
    taken_over: bool,
    unshown_since_us: Option<u64>,
    resumed: Option<ExitOperation>,
    rolled_us: (u64, u64),
    shown: VecDeque<(u64, View)>,
}

/// What one shard went through from the first start of a bad owner on.
#[derive(Debug, Clone, Default)]
struct Story {
    reached_us: Option<u64>,
    dark_since_us: Option<u64>,
    dark_us: u64,
    longest_us: u64,
    takeovers: u32,
    rolls: u32,
    ends: u32,
    good_again_us: Option<u64>,
}

#[derive(Debug, Clone)]
struct Read {
    at_us: u64,
    state: State,
    reason: Option<Reason>,
    alarm: bool,
    admitted: usize,
    decisions: Vec<Decision>,
}

struct Day {
    cell: Cell,
    times: Times,
    fault: Fault,
    from: usize,
    only: bool,
    processes: BTreeMap<u32, Process>,
    stories: BTreeMap<u32, Story>,
    faulty: BTreeSet<u32>,
    begun: usize,
    lost: BTreeSet<u64>,
    mute: BTreeSet<u64>,
    joined: BTreeMap<u64, Color>,
    delivered: BTreeSet<[u8; 16]>,
    sent: usize,
    counter: u32,
    ids: u64,
    installed: Option<(Release, Color, bool)>,
    pending: Option<(Release, Color, bool)>,
    until_us: u64,
    left: VecDeque<u16>,
    restarts: usize,
    bumps_dead: bool,
    braked_ticks: usize,
    alone: BTreeMap<u32, usize>,
    rises: BTreeMap<u32, Vec<(u64, u32)>>,
    heard: Option<Vec<(u64, controls::Step)>>,
    early: bool,
    death: Option<Ended>,
    staged: bool,
    by_hand: BTreeSet<u64>,
    all_old_us: Option<u64>,
    rows: bool,
}

fn configured(hosts: u64) -> ZoneConfig {
    config_of((hosts * SHARDS_A_HOST) as usize)
}

fn color_of(number: u64) -> Color {
    Color((number % 2) as u16)
}
fn lay_out(cell: &mut Cell) {
    let mut listing = cell.fixture.listing.clone().unwrap();
    for entry in &mut listing.hosts {
        let number = entry.host.get();
        entry.placement.partition = Partition(((number - 1) / 2) as u32);
        entry.placement.color = color_of(number);
    }
    cell.fixture.listing = Some(listing);
}

fn stands(cell: &Cell, held: &(ShardRecord, crate::failover::records::VolumeRecord)) -> bool {
    let (record, volume) = held;
    let live = |host: Host| !cell.silent.contains(&host.get());
    record
        .standby
        .is_some_and(|named| live(named) && volume.enrolled(named).is_some())
}

fn unstood(cell: &Cell) -> usize {
    let held = cell.snapshot().shards;
    held.iter().filter(|held| !stands(cell, held)).count()
}

fn standing(hosts: u64) -> Cell {
    let mut fast = configured(hosts);
    (fast.enroll_inflight_max, fast.calls_per_tick) = (64, 65);
    (fast.attach_starts_per_window, fast.writes_per_tick) = (4096, 1024);
    let shards = (hosts * SHARDS_A_HOST) as u32;
    let mut cell = Cell::with(hosts, shards, true, fast.validate().unwrap());
    lay_out(&mut cell);
    for _ in 0..400 {
        if unstood(&cell) == 0 {
            break;
        }
        cell.tick();
    }
    assert_eq!(unstood(&cell), 0, "the standing zone of {hosts} hosts");
    cell.bounds = configured(hosts).validate().unwrap();
    cell.restart();
    cell.fixture.waiting = false;
    cell.fixture.owners_serve = false;
    cell
}

fn release(id: u64, target: [u8; 32], colors: &[u16]) -> Release {
    let current = FormatSet::current();
    Release {
        id,
        target,
        configuration: [0x22; 32],
        policy: 1,
        colors: colors.iter().map(|&color| Color(color)).collect(),
        formats: vec![(OLD, current), (NEW, current)],
    }
}

fn scattered(seed: u64, number: u32) -> u64 {
    let mut mixed = seed
        .wrapping_mul(0x9E37_79B9_7F4A_7C15)
        .wrapping_add(u64::from(number))
        .wrapping_mul(0xBF58_476D_1CE4_E5B9);
    mixed ^= mixed >> 27;
    mixed = mixed.wrapping_mul(0x94D0_49BB_1331_11EB);
    mixed ^ (mixed >> 31)
}

impl Day {
    fn new(hosts: u64, times: Times, fault: Fault, from: usize) -> Self {
        let cell = standing(hosts);
        let opened_us = cell.now_us;
        let mut day = Self {
            sent: cell.fixture.world.requests.len(),
            cell,
            times,
            fault,
            from,
            only: false,
            processes: BTreeMap::new(),
            stories: BTreeMap::new(),
            faulty: BTreeSet::new(),
            begun: 0,
            lost: BTreeSet::new(),
            mute: BTreeSet::new(),
            joined: BTreeMap::new(),
            delivered: BTreeSet::new(),
            counter: 0,
            ids: 0,
            installed: None,
            pending: None,
            until_us: 0,
            left: VecDeque::new(),
            restarts: 0,
            bumps_dead: number_of("BAD_BUMPS", 1) == 1,
            braked_ticks: 0,
            alone: BTreeMap::new(),
            rises: BTreeMap::new(),
            heard: None,
            early: number_of("BAD_EARLY", 0) == 1,
            death: (number_of("BAD_DEATH_BY_FAULT", 0) == 1).then_some(Ended::Fault),
            staged: false,
            by_hand: BTreeSet::new(),
            all_old_us: None,
            rows: number_of("BAD_ROWS", 0) == 1,
        };
        for number in 1..=day.cell.fixture.shards {
            day.publish_checkpoint(number);
            let attempts = day.cell.shard(number).attempts;
            let view = View::Serving {
                attempts,
                cold: false,
                kind: RecoveryKind::Restart,
                ended: None,
            };
            let ago_us = match times.rolls_us {
                u64::MAX => 0,
                every_us => scattered(times.seed + 101, number) % every_us.min(opened_us),
            };
            let process = Process {
                stage: Stage::Serving {
                    opened_us: opened_us - ago_us,
                },
                build: OLD,
                kind: RecoveryKind::Restart,
                bumps: true,
                published: true,
                starts: 0,
                first_start_us: 0,
                turned: false,
                taken_over: false,
                unshown_since_us: None,
                resumed: None,
                rolled_us: (0, 0),
                ended: None,
                shown: VecDeque::from([(0, view)]),
            };
            day.processes.insert(number, process);
            day.stories.insert(number, Story::default());
        }
        day
    }

    /// The zone past the loop's warm-up, with its deploy phase open and rebuilt.
    fn opened(mut self) -> Self {
        for _ in 0..100 {
            self.tick();
        }
        let times = self.times;
        let bounds = Bounds::new(
            times.cap,
            1,
            times.window_us,
            times.progress_us,
            300 * S,
            30 * S,
            0,
            times.life_us,
        );
        let deadline = NonZeroU32::new(20_000_000).unwrap();
        let gate = StandbyGate::qualified();
        let opened = (self.cell.zone).open_served(&gate, bounds.unwrap(), deadline, PHASE_S);
        assert_eq!(opened, Ok(()));
        let now_us = self.cell.now_us;
        let rebuilt = (self.cell.zone).rebuild_deploy(Vec::new(), Vec::new(), None, now_us);
        assert_eq!(rebuilt, Some(Ok(())));
        for _ in 0..6 {
            self.tick();
        }
        self
    }

    fn publish_checkpoint(&mut self, number: u32) {
        let mut client = owner_client(self.cell.store());
        let read = client.read::<ShardRecord>(Key::Shard(shard(number)));
        let read = read.unwrap();
        let record = *read.value();
        let generation = u32::try_from(record.generation.get()).unwrap();
        let checkpoint = Some(NamedCheckpoint {
            session: session_of(generation, record.attempts * 2),
            ..Default::default()
        });
        let named = ShardRecord {
            checkpoint,
            ..record
        };
        client.replace(&read, named).unwrap();
    }

    fn bump(&mut self, number: u32) {
        let mut client = owner_client(self.cell.store());
        let read = client.read::<ShardRecord>(Key::Shard(shard(number)));
        client.bump(&read.unwrap()).unwrap();
    }

    fn bad(&self, number: u32) -> bool {
        self.processes[&number].build == NEW && self.faulty.contains(&number)
    }

    fn artifact(&self, at: Host) -> [u8; 32] {
        match self.staged || self.by_hand.contains(&at.get()) {
            true => OLD,
            false => self.cell.fixture.digests[&at.get()],
        }
    }

    fn show(&mut self, number: u32, at_us: u64, view: View) {
        let shown = &mut self.processes.get_mut(&number).unwrap().shown;
        shown.push_back((at_us, view));
        while shown.len() > 1 && shown[1].0 + 60 * S < self.cell.now_us {
            shown.pop_front();
        }
    }

    fn darken(&mut self, number: u32, at_us: u64) {
        let story = self.stories.get_mut(&number).unwrap();
        story.dark_since_us.get_or_insert(at_us);
    }

    /// The process begins a start at `at_us`, on the build that its host holds then.
    fn start(&mut self, number: u32, at_us: u64) {
        let build = self.artifact(self.cell.shard(number).owner);
        self.processes.get_mut(&number).unwrap().build = build;
        let short = self.bad(number) && self.fault == Fault::AtStart;
        let takes_us = if short {
            self.times.start_us
        } else {
            self.times.dark_us
        };
        let process = self.processes.get_mut(&number).unwrap();
        process.starts += 1;
        if process.starts == 1 {
            process.first_start_us = at_us;
        }
        process.turned |= process.starts > 2 && at_us - process.first_start_us > GRACE;
        process.stage = Stage::Loading {
            until_us: at_us + takes_us,
        };
        let view = if process.starts > 1 {
            View::Starting
        } else {
            View::Nothing
        };
        self.show(number, at_us, view);
    }

    fn loaded(&mut self, number: u32, at_us: u64) {
        let bad = self.bad(number);
        if bad && self.fault == Fault::Parks {
            self.processes.get_mut(&number).unwrap().stage = Stage::Parked;
            return self.show(number, at_us, View::Nothing);
        }
        let dies = bad && self.fault == Fault::AtStart;
        if self.processes[&number].bumps && (!dies || self.bumps_dead) {
            self.bump(number);
        }
        let attempts = self.cell.shard(number).attempts;
        self.rises
            .entry(number)
            .or_default()
            .push((at_us, attempts));
        let process = self.processes.get_mut(&number).unwrap();
        process.bumps = true;
        if dies {
            let backoff = S << (process.starts - 1).min(3);
            process.stage = Stage::Down {
                until_us: at_us + backoff,
            };
            return;
        }
        (process.starts, process.turned, process.taken_over) = (0, false, false);
        process.published = false;
        process.stage = Stage::Serving { opened_us: at_us };
        process.resumed = None;
        let view = View::Serving {
            attempts,
            cold: bad && self.fault == Fault::Cold,
            kind: process.kind,
            ended: process.ended,
        };
        let good = !bad && process.build == OLD;
        let hidden = bad && self.fault == Fault::NoEntry;
        self.show(number, at_us, if hidden { View::Nothing } else { view });
        let story = self.stories.get_mut(&number).unwrap();
        if let Some(since_us) = story.dark_since_us.take() {
            story.dark_us += at_us - since_us;
            story.longest_us = story.longest_us.max(at_us - since_us);
        }
        story.good_again_us = good.then_some(at_us);
    }

    /// The next thing the serving process does by itself: its first checkpoint, or its end.
    fn serve(&mut self, number: u32, opened_us: u64) -> bool {
        let now_us = self.cell.now_us;
        let ends = self.bad(number) && self.fault == Fault::Ends;
        let fails_us = if ends {
            opened_us + self.times.ends_us
        } else {
            u64::MAX
        };
        let due_us = match self.times.rolls_us {
            u64::MAX => u64::MAX,
            every_us => opened_us + every_us,
        };
        if due_us != u64::MAX {
            let process = self.processes.get_mut(&number).unwrap();
            process.rolled_us = (due_us, due_us + self.times.flag_us);
        }
        let rolls_us = due_us.saturating_add(self.times.flag_us);
        let end_us = fails_us.min(rolls_us);
        let named_us = match self.processes[&number].published {
            true => u64::MAX,
            false => opened_us + self.times.capture_us,
        };
        if named_us.min(end_us) > now_us {
            return false;
        }
        if named_us < end_us {
            self.publish_checkpoint(number);
            self.processes.get_mut(&number).unwrap().published = true;
            return true;
        }
        self.darken(number, end_us);
        if rolls_us <= fails_us {
            let process = self.processes.get_mut(&number).unwrap();
            (process.kind, process.ended) = (RecoveryKind::Restart, Some(Ended::Rerun));
            let on_new = u32::from(process.build == NEW);
            self.stories.get_mut(&number).unwrap().rolls += on_new;
            self.show(number, end_us, View::Nothing);
            self.start(number, end_us);
            return true;
        }
        self.stories.get_mut(&number).unwrap().ends += 1;
        let process = self.processes.get_mut(&number).unwrap();
        process.kind = RecoveryKind::Restart;
        process.ended = self.death;
        process.stage = Stage::Down {
            until_us: end_us + S,
        };
        self.show(number, end_us, View::Nothing);
        true
    }

    fn quiet(&self, at: Host) -> bool {
        self.lost.contains(&at.get()) || self.mute.contains(&at.get())
    }

    fn attached(&self, number: u32, at: Host) -> bool {
        let id = instance(at.get());
        let listed = self.cell.listed(number);
        listed.iter().any(|listed| listed == id.as_str())
    }

    fn advance(&mut self) {
        let now_us = self.cell.now_us;
        for number in 1..=self.cell.fixture.shards {
            let owner = self.cell.shard(number).owner;
            let doubted = self.faulty.contains(&number) || self.quiet(owner);
            let gone = self.lost.contains(&owner.get());
            if gone || (doubted && !self.attached(number, owner)) {
                if self.processes[&number].stage != Stage::Away {
                    let process = self.processes.get_mut(&number).unwrap();
                    process.stage = Stage::Away;
                    process.unshown_since_us.get_or_insert(now_us);
                    self.darken(number, now_us);
                    self.show(number, now_us, View::Nothing);
                }
                continue;
            }
            loop {
                let went = match self.processes[&number].stage {
                    Stage::Loading { until_us } if until_us <= now_us => {
                        self.loaded(number, until_us);
                        true
                    }
                    Stage::Down { until_us } if until_us <= now_us => {
                        self.start(number, until_us);
                        true
                    }
                    Stage::Serving { opened_us } => self.serve(number, opened_us),
                    _ => false,
                };
                if !went {
                    break;
                }
            }
        }
    }

    /// The host agent's health bit over the processes of the shards that `at` owns.
    fn unhealthy(&self, at: Host, records: &[ShardRecord]) -> bool {
        let now_us = self.cell.now_us;
        let owned = records.iter().filter(|record| record.owner == at);
        let named = owned.filter(|record| record.standby.is_some_and(|named| named != at));
        named.into_iter().any(|record| {
            let process = &self.processes[&record.shard.get()];
            let unshown = process
                .unshown_since_us
                .is_some_and(|since_us| now_us - since_us > GRACE);
            !process.taken_over && (process.turned || unshown)
        })
    }

    fn sealed_us(&self, at: Host) -> u64 {
        let lag = match self.times.lag_us {
            0 => 0,
            most => scattered(self.times.seed + 7_919, at.get() as u32) % most,
        };
        self.cell.now_us - lag
    }

    fn view_at(&self, number: u32, at_us: u64) -> View {
        let shown = &self.processes[&number].shown;
        let held = shown.iter().rev().find(|(since_us, _)| *since_us <= at_us);
        held.map_or(View::Nothing, |(_, view)| *view)
    }

    fn owner_entry(&self, record: &ShardRecord, sealed_us: u64) -> Option<VolumeEntry> {
        let number = record.shard.get();
        let name = record.active.as_str();
        let (attempts, cold, kind, ended) = match self.view_at(number, sealed_us) {
            View::Nothing => return None,
            View::Starting => {
                return Some(VolumeEntry {
                    shard: record.shard,
                    role: None,
                    phase: Some(Phase::Starting),
                    ..bare(name, RecordedRole::Owner)
                });
            }
            View::Serving {
                attempts,
                cold,
                kind,
                ended,
            } => (attempts, cold, kind, ended),
        };
        let bad = |fault: Fault| self.bad(number) && self.fault == fault;
        let rolled_us = self.processes[&number].rolled_us;
        let rolling = (rolled_us.0..rolled_us.1).contains(&sealed_us);
        Some(VolumeEntry {
            serving: Some(Serving::Serving),
            phase: Some(Phase::Serving),
            served: Some(match bad(Fault::NoneServed) {
                true => 0,
                false => 5 + sealed_us / S,
            }),
            read_defects: (!bad(Fault::Unread)).then_some(0),
            metadata: Some(Metadata::Open),
            retention: kept().filter(|_| !cold),
            roll_active: Some(bad(Fault::Flag) || rolling),
            ended,
            exit: self.processes[&number].resumed.map(|operation| Exit {
                operation,
                status: ExitStatus::Resumed(Resume::Deadline),
            }),
            recovery: Recovery {
                kind: Some(kind),
                outcome: Some(RecoveryOutcome::Completed),
                ..Recovery::UNAVAILABLE
            },
            ..entry(name, number, record.generation.get(), attempts)
        })
    }

    /// Whether the named standby's agent nominates the shard: its owner's host is silent, or declares itself
    /// unhealthy and lists no recent Report of the shard, while fewer than three hosts declare.
    fn nominated(&self, record: &ShardRecord, declared: &BTreeSet<u64>) -> bool {
        let Some(standby) = record.standby.filter(|&named| !self.quiet(named)) else {
            return false;
        };
        let process = &self.processes[&record.shard.get()];
        let listed =
            matches!(process.stage, Stage::Serving { .. }) && process.unshown_since_us.is_none();
        let declares = declared.contains(&record.owner.get()) && !listed;
        standby != record.owner
            && (self.quiet(record.owner) || (declares && declared.len() < BRAKE))
    }

    fn declared(&self, records: &[ShardRecord]) -> BTreeSet<u64> {
        let hosts = 1..=self.cell.fixture.hosts;
        let sick =
            |&number: &u64| !self.quiet(host(number)) && self.unhealthy(host(number), records);
        hosts.filter(sick).collect()
    }

    fn records(&self) -> Vec<ShardRecord> {
        let shards = 1..=self.cell.fixture.shards;
        shards.map(|number| self.cell.shard(number)).collect()
    }

    fn publish(&mut self) {
        let Snapshot { shards, .. } = self.cell.snapshot();
        let records: Vec<ShardRecord> = shards.iter().map(|(record, _)| *record).collect();
        let declared = self.declared(&records);
        let dark = |record: &&ShardRecord| {
            declared.contains(&record.owner.get()) && !self.nominated(record, &declared)
        };
        let stopped = records.iter().filter(dark).any(|record| {
            self.stories[&record.shard.get()].dark_since_us.is_some() && record.standby.is_some()
        });
        self.braked_ticks += usize::from(declared.len() >= BRAKE && stopped);
        if !self.faulty.is_empty() {
            for held in shards.iter().filter(|held| !stands(&self.cell, held)) {
                *self.alone.entry(held.0.shard.get()).or_insert(0) += 1;
            }
        }
        let mut entries: BTreeMap<u64, Vec<VolumeEntry>> = BTreeMap::new();
        for (record, volume) in &shards {
            let sealed_us = self.sealed_us(record.owner);
            if let Some(own) = self.owner_entry(record, sealed_us) {
                entries.entry(record.owner.get()).or_default().push(own);
            }
            let nominated = self.nominated(record, &declared);
            for waiting in volume.live_hosts().filter(|&at| at != record.owner) {
                if volume.enrolled(waiting).is_none() {
                    continue;
                }
                let waits = match nominated && record.standby == Some(waiting) {
                    true => nominating(&self.known(record, waiting), FRESH_US),
                    false => self.wait_entry(record, volume, waiting),
                };
                entries.entry(waiting.get()).or_default().push(waits);
            }
        }
        for number in 1..=self.cell.fixture.hosts {
            if self.quiet(host(number)) {
                continue;
            }
            let health = match declared.contains(&number) {
                true => Health::Unhealthy,
                false => Health::Healthy,
            };
            self.cell.fixture.health.insert(number, health);
            let sealed = entries.remove(&number).unwrap_or_default();
            if let Some(heard) = &mut self.heard {
                let state = Box::new(HostState {
                    health: Some(health),
                    ..controls::host_state()
                });
                let entries = sealed.clone();
                let step = controls::Step::Report {
                    host: number,
                    state,
                    entries,
                };
                heard.push((self.cell.now_us, step));
            }
            self.cell.fixture.publish(number, &sealed);
        }
    }

    /// The record as the standby's host read it when it sealed its last report: its attempt count then.
    fn known(&self, record: &ShardRecord, at: Host) -> ShardRecord {
        let sealed_us = self.sealed_us(at);
        let rises = self.rises.get(&record.shard.get());
        let rises = rises.map_or(&[][..], Vec::as_slice);
        let read = rises.iter().rev().find(|(at_us, _)| *at_us <= sealed_us);
        let attempts = match (read, rises.first()) {
            (Some(&(_, attempts)), _) => attempts,
            (None, Some(&(_, first))) => first - 1,
            (None, None) => record.attempts,
        };
        ShardRecord {
            attempts,
            ..*record
        }
    }

    fn wait_entry(
        &self,
        record: &ShardRecord,
        volume: &crate::failover::records::VolumeRecord,
        waiting: Host,
    ) -> VolumeEntry {
        let holder = crate::failover::poll::Holder {
            volume: record.active,
            host: waiting,
            instance: instance(waiting.get()),
        };
        let run = crate::host::link::tests::run(1);
        let held = (volume, record);
        let status =
            crate::host::recover::standing((&holder, record.shard, run), held, None, false);
        VolumeEntry {
            phase: Some(status.phase),
            ..status.entry.unwrap()
        }
    }

    /// Each restart request that the loop sent since the last call reaches its owner, which leaves its tenure at once
    /// where it serves at the tenure the request binds.
    fn deliver(&mut self) {
        let sent = self.cell.fixture.world.requests[self.sent..].to_vec();
        self.sent += sent.len();
        for (to, bytes) in sent {
            let key = RequestKey::derive(&host_key(to.get()));
            let request = *decode(&bytes, to, &key).unwrap().request();
            let number = request.shard.get();
            let record = self.cell.shard(number);
            let standing = record.owner == to && record.attempts == request.attempts;
            let serves = matches!(self.processes[&number].stage, Stage::Serving { .. });
            let taken = standing && serves && !self.quiet(to);
            if taken && request.kind != Kind::Restart {
                self.processes.get_mut(&number).unwrap().resumed = Some(request.operation);
                continue;
            }
            if taken && self.delivered.insert(request.operation.bytes()) {
                self.leave(number, to);
            }
        }
    }

    fn leave(&mut self, number: u32, to: Host) {
        let now_us = self.cell.now_us;
        let target = self.installed.as_ref().unwrap().0.target;
        self.restarts += 1;
        self.cell.fixture.digests.insert(to.get(), target);
        if target == NEW {
            self.begun += 1;
            let hit = match self.only {
                true => self.begun == self.from,
                false => self.begun >= self.from,
            };
            if hit && self.fault != Fault::Good {
                self.faulty.insert(number);
                let story = self.stories.get_mut(&number).unwrap();
                story.reached_us.get_or_insert(now_us);
                if self.fault == Fault::Mute && self.mute.insert(to.get()) {
                    self.reach_all(to);
                }
            }
        }
        self.darken(number, now_us);
        let process = self.processes.get_mut(&number).unwrap();
        process.kind = RecoveryKind::Restart;
        process.ended = Some(Ended::Rerun);
        (process.starts, process.turned, process.taken_over) = (0, false, false);
        process.bumps = true;
        self.show(number, now_us, View::Nothing);
        self.start(number, now_us);
        let hidden = self.bad(number) && self.fault == Fault::NoEntry;
        let process = self.processes.get_mut(&number).unwrap();
        process.unshown_since_us = hidden.then_some(now_us);
    }

    fn reach_all(&mut self, at: Host) {
        let now_us = self.cell.now_us;
        for record in self.records().iter().filter(|record| record.owner == at) {
            let story = self.stories.get_mut(&record.shard.get()).unwrap();
            story.reached_us.get_or_insert(now_us);
            story.good_again_us = None;
        }
    }

    fn take_over(&mut self) {
        let records = self.records();
        let declared = self.declared(&records);
        for record in records {
            let number = record.shard.get();
            let fenced = || marked(&self.cell.volume(number), record.owner);
            if !self.nominated(&record, &declared) || !fenced() {
                continue;
            }
            let successor = record.standby.unwrap();
            let mut client = owner_client(self.cell.store());
            let read = client.read::<ShardRecord>(Key::Shard(shard(number)));
            let read = read.unwrap();
            client
                .take_over(&read, Target::of(read.value()), successor)
                .unwrap();
            let now_us = self.cell.now_us;
            self.stories.get_mut(&number).unwrap().takeovers += 1;
            let attempts = self.cell.shard(number).attempts;
            let rises = self.rises.entry(number).or_default();
            rises.push((now_us, attempts));
            self.darken(number, now_us);
            let process = self.processes.get_mut(&number).unwrap();
            process.kind = RecoveryKind::Takeover;
            process.ended = None;
            (process.starts, process.turned) = (0, false);
            (process.taken_over, process.bumps) = (true, false);
            process.unshown_since_us = None;
            self.show(number, now_us, View::Nothing);
            self.start(number, now_us);
        }
    }

    fn tick(&mut self) -> Read {
        self.advance();
        self.publish();
        let now_us = self.cell.now_us;
        let directory = Ok(self.cell.fixture.directory());
        let world = &mut self.cell.fixture.world;
        let survey = match &mut self.heard {
            Some(heard) => {
                let told = self.cell.zone.tick(directory, world, now_us);
                heard.push((now_us, controls::Step::Status(vec![told.part])));
                told.survey
            }
            None => self.cell.zone.survey(directory, world, now_us),
        };
        let gate = StandbyGate::qualified();
        let world = &mut self.cell.fixture.world;
        let acted = self.cell.zone.actuate(&gate, &survey, now_us, world);
        acted.unwrap();
        let outcome = self.cell.zone.deployed().cloned();
        let decided = outcome
            .as_ref()
            .and_then(|outcome| outcome.decisions.last());
        match decided {
            Some(Decision::Accepted) if self.pending.is_some() => {
                self.installed = self.pending.take();
            }
            Some(_) => self.pending = None,
            None => {}
        }
        if let (true, Some(outcome)) = (self.early, &outcome) {
            for action in &outcome.admitted {
                let (release, ..) = self.installed.as_ref().unwrap();
                self.cell
                    .fixture
                    .digests
                    .insert(action.host.get(), release.target);
            }
        }
        if self.rows {
            for row in &survey.status().shards {
                if self.faulty.contains(&row.shard.get()) {
                    println!(
                        "  AT {} {row:?} {:?}",
                        now_us / S,
                        self.cell.shard(row.shard.get())
                    );
                }
            }
        }
        self.deliver();
        self.take_over();
        self.cell.fixture.world.log.borrow_mut().clear();
        self.cell.after_actuate();
        Read {
            at_us: now_us,
            state: outcome
                .as_ref()
                .map_or(State::Idle, |outcome| outcome.state),
            reason: outcome.as_ref().and_then(|outcome| outcome.reason),
            alarm: outcome.as_ref().is_some_and(|outcome| outcome.hold_alarm),
            admitted: (outcome.as_ref()).map_or(0, |outcome| outcome.admitted.len()),
            decisions: outcome.map_or_else(Vec::new, |outcome| outcome.decisions),
        }
    }

    fn order(&mut self) -> Order {
        self.counter += 1;
        Order::of(PHASE_S, self.counter)
    }

    fn command(&mut self, command: Command) {
        let command = match command.order() {
            Some(_) => at(self.order(), command),
            None => command,
        };
        self.cell.zone.command(command).unwrap();
    }

    fn install(&mut self, release: Release, color: u16, rollback: bool) {
        self.until_us = self.cell.now_us.saturating_add(self.times.life_us);
        let color = Color(color);
        self.pending = Some((release.clone(), color, rollback));
        let authorization = Authorization {
            wave: Wave { zone: ZONE, color },
            target: release.target,
            until_us: self.until_us,
        };
        let order = Order::of(PHASE_S, 0);
        self.command(match rollback {
            true => Command::Rollback {
                release,
                authorization,
                order,
            },
            false => Command::Start {
                release,
                authorization,
                order,
            },
        });
    }

    fn plan(&mut self, target: [u8; 32], colors: &[u16], rollback: bool) {
        self.ids += 1;
        self.left = colors.iter().copied().collect();
        let first = self.left.pop_front().unwrap();
        self.install(release(self.ids, target, colors), first, rollback);
    }

    fn next_color(&mut self) -> bool {
        let Some(next) = self.left.pop_front() else {
            return false;
        };
        let (release, _, rollback) = self.installed.clone().unwrap();
        self.install(release, next, rollback);
        true
    }

    fn renew(&mut self) {
        let (release, color, rollback) = self.installed.clone().unwrap();
        self.install(release, color.0, rollback);
    }

    fn listed_as(&mut self, change: impl FnOnce(&mut Listing)) {
        let mut listing = self.cell.fixture.listing.clone().unwrap();
        listing.version += 1;
        change(&mut listing);
        self.cell.fixture.listing = Some(listing);
    }

    fn reached(&self, color: Color) -> bool {
        let records = self.records();
        records.iter().any(|record| {
            let build = self.processes[&record.shard.get()].build;
            build == NEW && self.color(record.owner) == color
        })
    }

    /// A person puts the earlier build in the file that the owner's unit starts and starts the unit again.
    fn hand_back(&mut self, number: u32) {
        let now_us = self.cell.now_us;
        self.by_hand.insert(self.cell.shard(number).owner.get());
        self.darken(number, now_us);
        let process = self.processes.get_mut(&number).unwrap();
        (process.starts, process.turned, process.bumps) = (0, false, true);
        process.unshown_since_us = None;
        self.show(number, now_us, View::Nothing);
        self.start(number, now_us);
    }

    /// A person stops the owner's unit and keeps it stopped.
    fn stop_unit(&mut self, number: u32) {
        let now_us = self.cell.now_us;
        self.darken(number, now_us);
        self.show(number, now_us, View::Nothing);
        let process = self.processes.get_mut(&number).unwrap();
        process.stage = Stage::Away;
        process.unshown_since_us = Some(now_us);
    }

    fn hold(&mut self, set: bool) {
        self.listed_as(|listing| listing.zone_hold = set);
    }

    fn unreleased(&self) -> Vec<Action> {
        let gate = self.cell.zone.gate().unwrap();
        gate.unreleased().copied().collect()
    }

    fn color(&self, at: Host) -> Color {
        let own = self.joined.get(&at.get()).copied();
        own.unwrap_or_else(|| color_of(at.get()))
    }

    /// The host's instance ends, as where its hardware fails or a person stops it.
    fn lose(&mut self, at: Host) {
        self.cell.lose(at.get());
        self.mute.remove(&at.get());
        self.lost.insert(at.get());
        self.cell.fixture.health.remove(&at.get());
    }

    /// A fresh host joins in the place of `old`, with the artifact that the installed release names.
    fn join(&mut self, old: Host) {
        let fresh = self.cell.fixture.hosts + 1;
        self.listed_as(|listing| {
            let mut rows = listing.hosts.iter();
            let placement = rows.find(|row| row.host == old).unwrap().placement;
            let mut joined = super::directory::entry(fresh, 0);
            joined.placement = placement;
            listing.hosts.push(joined);
        });
        let check = StatusCheck::Ok;
        self.cell.fixture.world.instances.push(Instance {
            instance: instance(fresh),
            state: InstanceState::Running,
            system_check: check,
            instance_check: check,
        });
        self.cell.fixture.hosts = fresh;
        self.cell.fixture.digests.insert(fresh, OLD);
        self.cell.fixture.reboot(fresh);
        self.joined.insert(fresh, self.color(old));
    }
}

/// Where the bad build's wave ended, and what stood then.
#[derive(Debug, Clone, PartialEq, Eq)]
enum End {
    Halted(Reason),
    Stands(State, Option<Reason>),
    Done,
}

/// The wave of the new build from its `Start` to its halt, its last `Done`, or `stands` ticks on which it admits
/// nothing and changes nothing.
fn wave(day: &mut Day, stands: usize, lose: &str, trace: bool) -> (End, Vec<Read>) {
    day.plan(NEW, &[1, 0], false);
    let mut reads: Vec<Read> = Vec::new();
    let mut last = 0;
    let mut lost = matches!(lose, "" | "none");
    loop {
        let restarts = day.restarts;
        let read = day.tick();
        if trace {
            println!("{read:?}");
        }
        let lapsed = (read.state, read.reason) == (State::Held, Some(Reason::Authorization));
        if read.admitted > 0 || restarts != day.restarts || lapsed {
            last = reads.len();
        }
        reads.push(read.clone());
        if !lost && !day.faulty.is_empty() {
            lost = true;
            lose_one(day, lose);
        }
        match read.state {
            State::Halted => return (End::Halted(read.reason.unwrap()), reads),
            State::Done if !day.next_color() => return (End::Done, reads),
            State::Held if lapsed => day.renew(),
            _ => {}
        }
        if reads.len() - last > stands {
            return (End::Stands(read.state, read.reason), reads);
        }
    }
}

/// One good host is lost: the standby of the first shard whose owner is bad, or a host that shard does not name.
fn lose_one(day: &mut Day, which: &str) {
    let first = *day.faulty.first().unwrap();
    let record = day.cell.shard(first);
    let standby = record.standby.unwrap();
    let old = |at: &u64| day.artifact(host(*at)) == OLD;
    let named = [record.owner.get(), standby.get()];
    let mut others = (1..=day.cell.fixture.hosts).filter(|at| !named.contains(at));
    let lost = match which {
        "standby" => standby,
        _ => host(others.rfind(old).unwrap_or(standby.get())),
    };
    day.lose(lost);
}

/// How a person brings the zone back, one act a tick, in the order of RB-rollback step 2 and RB-emergency-stop.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum Step {
    Hold,
    Count,
    Stop,
    Account,
    Send,
    Follow,
}

struct Person {
    step: Step,
    since: usize,
    asked_us: u64,
    abandoned: Vec<Action>,
    acts: Vec<(usize, String)>,
    ends_hosts: bool,
    stops_units: bool,
    ends_some: bool,
    hands_back: u64,
    served_counts: bool,
    replaced: BTreeSet<u64>,
    retired: BTreeSet<u64>,
    still: usize,
    standing: Option<(State, Option<Reason>)>,
}

impl Person {
    fn new(day: &Day, ends_hosts: bool) -> Self {
        Self {
            step: Step::Hold,
            since: 0,
            asked_us: day.cell.now_us,
            abandoned: Vec::new(),
            acts: Vec::new(),
            ends_hosts,
            stops_units: number_of("BAD_STOP_UNITS", 0) == 1,
            ends_some: number_of("BAD_END_SOME", 0) == 1,
            hands_back: number_of("BAD_BY_HAND", 0),
            served_counts: number_of("BAD_SERVED_COUNTS", 0) == 1,
            replaced: BTreeSet::new(),
            retired: BTreeSet::new(),
            still: 0,
            standing: None,
        }
    }

    fn note(&mut self, day: &Day, act: impl Into<String>) {
        let tick = ((day.cell.now_us - self.asked_us) / TICK) as usize;
        self.acts.push((tick, act.into()));
    }

    fn turn(&mut self, step: Step) {
        (self.step, self.since) = (step, 0);
    }

    /// Whether the record read shows proof 3 of RB-wave step 7: another owner, or another generation.
    fn moved(day: &Day, action: &Action) -> bool {
        let (shard, generation, _) = action.shard;
        let record = day.cell.shard(shard.get());
        record.owner != action.host || record.generation != generation
    }

    /// Whether the record stands past the restart's tenure and its owner serves at the record's tenure.
    fn served_past(day: &Day, action: &Action) -> bool {
        let (shard, generation, attempts) = action.shard;
        let record = day.cell.shard(shard.get());
        let later = (record.generation, record.attempts) > (generation, attempts);
        let process = &day.processes[&shard.get()];
        let serves = matches!(process.stage, Stage::Serving { .. });
        later && serves && process.unshown_since_us.is_none()
    }

    /// Whether proof 2 or 3 of RB-emergency-stop step 4 stands for the abandoned restart.
    fn accounted(day: &Day, action: &Action) -> bool {
        let gate = day.cell.zone.gate().unwrap();
        let listed = gate.abandoned().any(|held| held.id == action.id);
        Self::served_past(day, action) || day.lost.contains(&action.host.get()) || !listed
    }

    fn abandon(&mut self, day: &mut Day, actions: Vec<Action>, proof: &str) {
        for action in actions {
            let (shard, ..) = action.shard;
            self.note(day, format!("abandon shard {} ({proof})", shard.get()));
            day.command(Command::Abandon { id: action.id });
            self.abandoned.push(action);
        }
    }

    /// The hosts lost so far leave the directory once no shard names them, and a fresh host stands in their place.
    fn replace(&mut self, day: &mut Day) {
        let records = day.records();
        for at in day.lost.clone() {
            if self.replaced.insert(at) {
                day.join(host(at));
                self.note(day, format!("join a host for {at}"));
            }
            let named =
                |record: &ShardRecord| record.owner == host(at) || record.standby == Some(host(at));
            if !records.iter().any(named) && self.retired.insert(at) {
                day.cell.list(host(at), DirectoryState::Retired);
                self.note(day, format!("retire {at}"));
            }
        }
    }

    fn act(&mut self, day: &mut Day, read: &Read) -> Result<(), String> {
        self.since += 1;
        self.replace(day);
        let unreleased = day.unreleased();
        match self.step {
            Step::Hold => {
                day.hold(true);
                self.note(day, "set the zone hold");
                if self.hands_back > 0 {
                    for record in day.records() {
                        let number = record.shard.get();
                        let dark = day.stories[&number].dark_since_us.is_some();
                        let named = dark || self.hands_back == 2;
                        if day.bad(number) && named && !day.quiet(record.owner) {
                            day.hand_back(number);
                            self.note(
                                day,
                                format!("start shard {number} on the old build by hand"),
                            );
                        }
                    }
                }
                if self.ends_some {
                    let records = day.records();
                    let declared = day.declared(&records);
                    for &at in declared.iter().skip(BRAKE - 1) {
                        day.lose(host(at));
                        self.note(day, format!("END host {at}: more than two hosts declare"));
                    }
                }
                if self.stops_units {
                    for record in day.records() {
                        let number = record.shard.get();
                        if day.bad(number) && !day.quiet(record.owner) {
                            day.stop_unit(number);
                            self.note(day, format!("stop the unit of shard {number}"));
                        }
                    }
                }
                self.turn(Step::Count);
            }
            Step::Count if self.since < 2 => {}
            Step::Count | Step::Stop if unreleased.is_empty() => self.turn(Step::Account),
            Step::Count | Step::Stop => {
                let counts = self.served_counts;
                let moved = |action: &Action| {
                    Self::moved(day, action) || (counts && Self::served_past(day, action))
                };
                let proved: Vec<Action> = unreleased.iter().copied().filter(moved).collect();
                let all = day.cell.now_us >= day.until_us;
                if !proved.is_empty() {
                    self.abandon(day, proved, "RB-wave 7, proof 3");
                } else if self.step == Step::Stop && all {
                    self.abandon(day, unreleased, "RB-emergency-stop 2");
                } else if self.step == Step::Count
                    && (read.state == State::Halted
                        || self.since as u64 * TICK > day.times.progress_us)
                {
                    self.note(day, "stop the dispatch, wait for the authorization's end");
                    self.turn(Step::Stop);
                }
            }
            Step::Account => self.account(day)?,
            Step::Send => self.send(day, read),
            Step::Follow => self.follow(day, read)?,
        }
        Ok(())
    }

    fn account(&mut self, day: &mut Day) -> Result<(), String> {
        let held = day.cell.fixture.listing.as_ref().unwrap().zone_hold;
        let stopped = self.acts.iter().any(|(_, act)| act.starts_with("stop"));
        if held && stopped {
            day.hold(false);
            self.note(day, "clear the zone hold");
        }
        let open: Vec<Action> = (self.abandoned.iter().copied())
            .filter(|action| !Self::accounted(day, action) && !Self::moved(day, action))
            .collect();
        if open.is_empty() {
            self.turn(Step::Send);
            return Ok(());
        }
        if self.since as u64 * TICK <= day.times.progress_us {
            return Ok(());
        }
        let hosts: BTreeSet<u64> = open.iter().map(|action| action.host.get()).collect();
        self.end_hosts(day, &hosts, "no proof for an abandoned restart")
    }

    /// The way past the pages: a person ends the instances of `hosts`.
    fn end_hosts(&mut self, day: &mut Day, hosts: &BTreeSet<u64>, why: &str) -> Result<(), String> {
        if !self.ends_hosts || hosts.is_empty() {
            return Err(why.to_owned());
        }
        for &at in hosts {
            day.lose(host(at));
            self.note(day, format!("END host {at}: {why}"));
        }
        self.since = 0;
        Ok(())
    }

    fn send(&mut self, day: &mut Day, read: &Read) {
        match read.decisions.last() {
            Some(Decision::Accepted) if self.since > 1 => {
                let held = day.cell.fixture.listing.as_ref().unwrap().zone_hold;
                if held {
                    day.hold(false);
                    self.note(day, "clear the zone hold");
                }
                self.turn(Step::Follow);
            }
            _ => {
                let begun: &[u16] = if day.reached(Color(0)) { &[1, 0] } else { &[1] };
                if self.since > 1 {
                    self.note(day, format!("the rollback read {:?}", read.decisions));
                } else {
                    self.note(day, format!("send the rollback of {} colors", begun.len()));
                }
                day.plan(OLD, begun, true);
            }
        }
    }

    fn follow(&mut self, day: &mut Day, read: &Read) -> Result<(), String> {
        let now = (read.state, read.reason);
        self.still = match read.admitted > 0 || self.standing != Some(now) {
            true => 0,
            false => self.still + 1,
        };
        self.standing = Some(now);
        let unreleased = day.unreleased();
        let moved = |action: &Action| Self::moved(day, action);
        let proved: Vec<Action> = unreleased.iter().copied().filter(moved).collect();
        if read.state == State::Halted {
            let clears = proved.len() == unreleased.len() || read.reason == Some(Reason::Takeover);
            self.abandon(day, proved.clone(), "RB-wave 7, proof 3");
            if clears {
                let order = Order::of(PHASE_S, 0);
                day.command(Command::Resume { order });
                self.note(day, format!("resume behind {:?}", read.reason.unwrap()));
                return Ok(());
            }
            self.note(day, format!("stop behind {:?}", read.reason.unwrap()));
            day.hold(true);
            self.turn(Step::Stop);
            return Ok(());
        }
        if now == (State::Held, Some(Reason::Authorization)) {
            day.renew();
        }
        if now == (State::Held, Some(Reason::Moved)) && self.still == 2 {
            self.abandon(day, proved, "RB-wave 7, proof 3");
            self.note(day, "another release of the old build");
            day.plan(OLD, &[1, 0], true);
        }
        if self.still < 120 || read.state == State::Done {
            return Ok(());
        }
        self.still = 0;
        let dark: BTreeSet<u64> = (day.records().iter())
            .filter(|record| !day.quiet(record.owner))
            .filter(|record| day.bad(record.shard.get()))
            .map(|record| record.owner.get())
            .chain(day.mute.iter().copied())
            .collect();
        let why = format!("the way back stands {:?} {:?}", read.state, read.reason);
        self.end_hosts(day, &dark, &why)
    }
}

fn serves_old(day: &Day, record: &ShardRecord) -> bool {
    let process = &day.processes[&record.shard.get()];
    let serves = matches!(process.stage, Stage::Serving { .. });
    process.build == OLD && serves && !day.quiet(record.owner)
}

/// From the person's first act to the tick on which every shard serves on the old build and the gate reads `Done`.
fn go_back(day: &mut Day, person: &mut Person, most: usize, trace: bool) -> Result<usize, String> {
    for tick in 1..=most {
        let read = day.tick();
        if day.all_old_us.is_none() && day.records().iter().all(|record| serves_old(day, record)) {
            day.all_old_us = Some(day.cell.now_us);
        }
        if trace {
            println!("BACK {tick} {:?} {read:?}", person.step);
        }
        if person.step == Step::Follow && read.state == State::Done && !day.next_color() {
            let records = day.records();
            if records.iter().all(|record| serves_old(day, record)) {
                return Ok(tick);
            }
        }
        person.act(day, &read)?;
    }
    Err(format!("{most} ticks were not enough"))
}

fn number_of(name: &str, absent: u64) -> u64 {
    match std::env::var(name) {
        Ok(value) => value.parse().unwrap(),
        Err(_) => absent,
    }
}

fn listed_of(name: &str, absent: &str) -> Vec<String> {
    let list = std::env::var(name).unwrap_or_else(|_| absent.to_owned());
    list.split(',').map(str::to_owned).collect()
}

fn numbers_of(name: &str, absent: &str) -> Vec<u64> {
    let list = listed_of(name, absent);
    list.iter().map(|one| one.parse().unwrap()).collect()
}

fn times_of_env() -> Times {
    let us = |name: &str, absent: u64| match std::env::var(name) {
        Ok(value) => (value.parse::<f64>().unwrap() * 1e6) as u64,
        Err(_) => absent,
    };
    Times {
        dark_us: us("BAD_DARK", TIMES.dark_us),
        start_us: us("BAD_START", TIMES.start_us),
        ends_us: us("BAD_ENDS", TIMES.ends_us),
        rolls_us: us("BAD_ROLLS", TIMES.rolls_us),
        flag_us: us("BAD_FLAG_S", TIMES.flag_us),
        capture_us: us("BAD_CAPTURE", TIMES.capture_us),
        lag_us: us("BAD_LAG", TIMES.lag_us),
        window_us: us("BAD_WINDOW", TIMES.window_us),
        progress_us: us("BAD_PROGRESS", TIMES.progress_us),
        life_us: us("BAD_LIFE", TIMES.life_us),
        cap: number_of("BAD_CAP", 1) as u32,
        seed: number_of("BAD_SEED", 0),
    }
}

fn runs_of(reads: &[Read]) -> String {
    let mut runs: Vec<(String, usize)> = Vec::new();
    for read in reads {
        let name = match (read.state, read.reason) {
            (State::Admitting, _) | (State::Verifying, None) => "goes on".to_owned(),
            (state, Some(reason)) => format!("{state:?}/{reason:?}"),
            (state, None) => format!("{state:?}"),
        };
        match runs.last_mut() {
            Some((last, count)) if *last == name => *count += 1,
            _ => runs.push((name, 1)),
        }
    }
    let from = runs.len().saturating_sub(6);
    let told = runs[from..]
        .iter()
        .map(|(name, count)| format!("{name} x{count}"));
    told.collect::<Vec<_>>().join(", ")
}

/// The dark time of the shards that a bad owner reached: how many were dark at all, the longest time without a
/// serving owner in one piece, and the sum over the zone, in seconds.
fn dark_of(day: &Day) -> (usize, u64, u64) {
    let now_us = day.cell.now_us;
    let hit = day
        .stories
        .values()
        .filter(|story| story.reached_us.is_some());
    let times = hit.map(|story| {
        let open_us = story.dark_since_us.map_or(0, |since_us| now_us - since_us);
        (story.dark_us + open_us, story.longest_us.max(open_us))
    });
    times.fold((0, 0, 0), |(count, longest, sum), (dark_us, piece_us)| {
        let dark = usize::from(dark_us > 0);
        (count + dark, longest.max(piece_us / S), sum + dark_us / S)
    })
}

fn still_dark(day: &Day) -> usize {
    let hit = day
        .stories
        .values()
        .filter(|story| story.reached_us.is_some());
    hit.filter(|story| story.dark_since_us.is_some()).count()
}

struct Case {
    hosts: u64,
    from: usize,
    lose: String,
    only: bool,
    times: Times,
    fault: Fault,
    served_counts: bool,
    ends_ahead: bool,
}

struct Told {
    end: End,
    ticks: usize,
    behind: usize,
    reached: usize,
    hosts: usize,
    renewed: usize,
    dark_at_end: usize,
    takeovers: u32,
    braked: usize,
    alone: (usize, usize),
    back: Option<Result<usize, String>>,
    whole_s: u64,
    old_s: Option<u64>,
    dark: (usize, u64, u64),
    acts: Vec<(usize, String)>,
    runs: String,
}

fn play(case: &Case, idle: usize, comes_back: bool, ends_hosts: bool, trace: bool) -> (Day, Told) {
    let mut day = Day::new(case.hosts, case.times, case.fault, case.from).opened();
    day.only = case.only;
    day.bumps_dead &= !case.ends_ahead;
    let stands = number_of("BAD_STANDS", 360) as usize;
    if number_of("BAD_ALARMS", 0) == 1 {
        day.heard = Some(Vec::new());
    }
    let (end, reads) = wave(&mut day, stands, &case.lose, trace);
    let first_us = (day.stories.values())
        .filter_map(|story| story.reached_us)
        .min();
    let first_us = first_us.unwrap_or(day.cell.now_us);
    let hit = |story: &&Story| story.reached_us.is_some();
    let reached = day.stories.values().filter(hit).count();
    let owners = day.records();
    let bad_hosts: BTreeSet<Host> = (owners.iter())
        .filter(|record| day.stories[&record.shard.get()].reached_us.is_some())
        .map(|record| record.owner)
        .collect();
    let on_new = |process: &&Process| process.build == NEW;
    let mut told = Told {
        end,
        ticks: reads.len(),
        behind: ((day.cell.now_us - first_us) / TICK) as usize,
        reached,
        hosts: bad_hosts.len(),
        renewed: day.processes.values().filter(on_new).count(),
        dark_at_end: still_dark(&day),
        takeovers: 0,
        braked: 0,
        alone: (0, 0),
        back: None,
        whole_s: 0,
        old_s: None,
        dark: (0, 0, 0),
        acts: Vec::new(),
        runs: runs_of(&reads),
    };
    for _ in 0..idle {
        day.tick();
    }
    if comes_back {
        let mut person = Person::new(&day, ends_hosts);
        person.served_counts |= case.served_counts;
        day.staged = number_of("BAD_STAGED", 0) == 1;
        let most = number_of("BAD_MOST", 12_000) as usize;
        told.back = Some(go_back(&mut day, &mut person, most, trace));
        told.acts = person.acts;
    }
    if day.heard.is_some() {
        println!("  ALARMS {}", alarms_of(&day, first_us).join(", "));
    }
    told.takeovers = day.stories.values().map(|story| story.takeovers).sum();
    told.braked = day.braked_ticks;
    let longest = day.alone.values().copied().max();
    told.alone = (day.alone.len(), longest.unwrap_or(0));
    told.whole_s = (day.cell.now_us - first_us) / S;
    told.old_s = day.all_old_us.map(|at_us| (at_us - first_us) / S);
    told.dark = dark_of(&day);
    (day, told)
}

fn print_row(case: &Case, told: &Told) {
    let name = FAULTS
        .iter()
        .find(|(_, fault)| *fault == case.fault)
        .unwrap()
        .0;
    let (dark, longest, sum) = told.dark;
    println!(
        "ROW {name} hosts {} cap {} from {}{} lose {} dark_s {} | {:?} at tick {} behind {} | reached {} on {} \
         hosts, {} of {} on the new build, {} dark then | takeovers {} braked {} alone {:?} | dark {dark} longest {longest} s \
         sum {sum} s | back {:?} whole {} s old {:?}",
        case.hosts,
        case.times.cap,
        case.from,
        if case.only { " only" } else { "" },
        case.lose,
        case.times.dark_us / S,
        told.end,
        told.ticks,
        told.behind,
        told.reached,
        told.hosts,
        told.renewed,
        case.hosts * SHARDS_A_HOST,
        told.dark_at_end,
        told.takeovers,
        told.braked,
        told.alone,
        told.back,
        told.whole_s,
        told.old_s,
    );
    println!("  RUNS {}", told.runs);
    if !told.acts.is_empty() {
        let acts: Vec<String> = (told.acts.iter())
            .map(|(tick, act)| format!("{tick}: {act}"))
            .collect();
        println!("  ACTS {}", acts.join("; "));
    }
}

#[test]
fn outside_bad_build_rows() {
    let times = times_of_env();
    let faults = listed_of("BAD_FAULTS", "at-start");
    let trace = number_of("BAD_TRACE", 0) == 1;
    for hosts in numbers_of("BAD_HOSTS", "8") {
        for name in &faults {
            let fault = FAULTS.iter().find(|(named, _)| named == name).unwrap().1;
            for from in numbers_of("BAD_FROM", "1") {
                for lose in listed_of("BAD_LOSE", "none") {
                    let case = Case {
                        hosts,
                        from: from as usize,
                        lose,
                        only: number_of("BAD_ONLY", 0) == 1,
                        times,
                        fault,
                        served_counts: false,
                        ends_ahead: false,
                    };
                    let idle = number_of("BAD_IDLE", 0) as usize;
                    let comes_back = number_of("BAD_BACK", 1) == 1;
                    let ends_hosts = number_of("BAD_END_HOSTS", 0) == 1;
                    let (day, told) = play(&case, idle, comes_back, ends_hosts, trace);
                    print_row(&case, &told);
                    let breaks = day.cell.breaks.len() + day.cell.fixture.world.breaks.len();
                    if breaks > 0 {
                        println!("  BREAKS {breaks}");
                    }
                }
            }
        }
    }
}

/// Each alarm row of the catalog that fires over what the hosts and the loop sealed since `from_us`, with its
/// severity, its first tick behind `from_us` and its count of firings.
fn alarms_of(day: &Day, from_us: u64) -> Vec<String> {
    let heard = day.heard.as_ref().unwrap();
    let steps: Vec<controls::Step> = heard.iter().map(|(_, step)| step.clone()).collect();
    let (mut inputs, refused) = controls::sealed(&steps);
    assert_eq!(refused, []);
    for (input, (heard_us, _)) in inputs.iter_mut().zip(heard) {
        match input {
            Input::Record { at_us, .. } | Input::Tick { at_us } => *at_us = *heard_us,
        }
    }
    let catalog = catalog();
    let rows = catalog["rows"].as_array().unwrap();
    let told = rows.iter().filter_map(|row| {
        let fired = evaluate(row, &inputs, Deltas::ResetAware);
        let fired: Vec<_> = fired
            .iter()
            .filter(|fired| fired.at_us >= from_us)
            .collect();
        let first = fired.first()?;
        Some(format!(
            "{} ({}) at tick {} x{}",
            row["id"].as_str().unwrap(),
            first.severity,
            (first.at_us - from_us) / TICK,
            fired.len(),
        ))
    });
    told.collect()
}

const EIGHT: Case = Case {
    hosts: 8,
    from: 1,
    lose: String::new(),
    only: false,
    times: TIMES,
    fault: Fault::Good,
    served_counts: false,
    ends_ahead: false,
};

const HOUR_S: u64 = 3_600;

/// The time from the first start of the bad owner until every shard serves on the old build and the rollback reads
/// `Done`, with each act of the pages made on the tick that allows it.
fn back_s(case: &Case, halt: Reason) -> u64 {
    let (_, told) = play(case, 0, true, false, false);
    assert_eq!((told.end, told.reached), (End::Halted(halt), 1));
    assert!(matches!(told.back, Some(Ok(_))), "{:?}", told.back);
    println!("whole {} s, acts {:?}", told.whole_s, told.acts);
    told.whole_s
}

#[test]
fn outside_a_zone_leaves_a_build_whose_canary_opens_cold_within_the_hour() {
    let case = Case {
        fault: Fault::Cold,
        ..EIGHT
    };
    let whole_s = back_s(&case, Reason::LoadDamage);
    assert!(whole_s <= HOUR_S, "back behind {whole_s} s");
}

#[test]
fn outside_a_zone_leaves_a_build_whose_canary_never_serves_within_the_hour() {
    let case = Case {
        fault: Fault::AtStart,
        ..EIGHT
    };
    let whole_s = back_s(&case, Reason::Takeover);
    assert!(whole_s <= HOUR_S, "back behind {whole_s} s");
}

/// The first case, where the record past the restart's tenure beside its owner's served entry at the record's
/// tenure, proof 2 of RB-emergency-stop step 4, licenses the `Abandon` at once.
#[test]
fn outside_the_cold_canary_s_zone_is_back_within_the_hour_where_its_served_tenure_is_a_proof() {
    let case = Case {
        fault: Fault::Cold,
        served_counts: true,
        ..EIGHT
    };
    let whole_s = back_s(&case, Reason::LoadDamage);
    assert!(whole_s <= HOUR_S, "back behind {whole_s} s");
}

/// The shards that a bad owner left with no serving owner 1,000 s behind the gate's halt, with nobody acting.
fn left_dark(case: &Case) -> usize {
    let (day, told) = play(case, 100, false, false, false);
    println!(
        "{:?} at tick {}, reached {}, takeovers {}, braked {} ticks, longest {} s",
        told.end, told.ticks, told.reached, told.takeovers, told.braked, told.dark.1
    );
    assert!(matches!(told.end, End::Halted(_)), "{:?}", told.end);
    still_dark(&day)
}

fn darkens_behind_its_canary(cap: u32) -> Case {
    Case {
        hosts: 24,
        from: 2,
        times: Times { cap, ..TIMES },
        fault: Fault::AtStart,
        ..EIGHT
    }
}

#[test]
fn outside_each_shard_that_a_bad_build_darkens_at_a_cap_of_three_is_taken_over() {
    let dark = left_dark(&darkens_behind_its_canary(3));
    assert_eq!(dark, 0, "shards with no serving owner");
}

#[test]
fn outside_each_shard_that_a_bad_build_darkens_at_a_cap_of_two_is_taken_over() {
    let dark = left_dark(&darkens_behind_its_canary(2));
    assert_eq!(dark, 0, "shards with no serving owner");
}

fn loses_its_standby(ends_ahead: bool) -> Case {
    Case {
        lose: "standby".to_owned(),
        fault: Fault::AtStart,
        ends_ahead,
        ..EIGHT
    }
}

#[test]
fn outside_a_shard_whose_owner_ends_at_each_start_gets_a_standby_for_the_one_it_lost() {
    let dark = left_dark(&loses_its_standby(false));
    assert_eq!(dark, 0, "shards with no serving owner");
}

#[test]
fn outside_a_shard_whose_owner_ends_ahead_of_each_bump_gets_a_standby_for_the_one_it_lost() {
    let dark = left_dark(&loses_its_standby(true));
    assert_eq!(dark, 0, "shards with no serving owner");
}

fn wave_of(fault: Fault, ends_us: u64) -> (End, bool) {
    let case = Case {
        times: Times { ends_us, ..TIMES },
        fault,
        ..EIGHT
    };
    let mut day = Day::new(case.hosts, case.times, case.fault, case.from).opened();
    let (end, reads) = wave(&mut day, 360, "", false);
    let ends: u32 = day.stories.values().map(|story| story.ends).sum();
    let reached = day
        .stories
        .values()
        .filter(|story| story.reached_us.is_some());
    println!(
        "{end:?} at tick {}, {} shards on a bad owner, {ends} ends",
        reads.len(),
        reached.count()
    );
    (end, reads.iter().any(|read| read.alarm))
}

#[test]
fn outside_a_build_whose_owners_end_every_five_minutes_reads_no_done() {
    let (end, _) = wave_of(Fault::Ends, 300 * S);
    assert_ne!(end, End::Done);
}

#[test]
fn outside_a_build_whose_owners_open_cold_reads_no_done() {
    let (end, _) = wave_of(Fault::Cold, 0);
    assert_ne!(end, End::Done);
}

#[test]
fn outside_a_canary_that_ends_ahead_of_each_checkpoint_halts_the_wave_or_raises_its_alarm() {
    let (end, alarm) = wave_of(Fault::Ends, 30 * S);
    assert!(matches!(end, End::Halted(_)) || alarm, "{end:?}");
}

#[test]
fn outside_a_canary_that_parks_halts_the_wave_or_raises_its_alarm() {
    let (end, alarm) = wave_of(Fault::Parks, 0);
    assert!(matches!(end, End::Halted(_)) || alarm, "{end:?}");
}

fn meets_a_second_bad_owner() -> Case {
    Case {
        from: 17,
        only: true,
        fault: Fault::AtStart,
        ..EIGHT
    }
}

/// The first restart of the release's second color: the shard's standby runs the new build by then.
#[test]
fn outside_a_shard_that_no_owner_on_the_new_build_can_serve_comes_back_by_the_pages() {
    let (_, told) = play(&meets_a_second_bad_owner(), 0, true, false, false);
    println!("{:?} acts {:?}", told.end, told.acts);
    assert_eq!(told.end, End::Halted(Reason::Takeover));
    assert!(matches!(told.back, Some(Ok(_))), "{:?}", told.back);
}

#[test]
fn outside_a_shard_that_one_owner_on_the_new_build_cannot_serve_comes_back_by_the_pages() {
    let case = Case {
        from: 16,
        ..meets_a_second_bad_owner()
    };
    let (_, told) = play(&case, 0, true, false, false);
    println!("{:?} acts {:?}", told.end, told.acts);
    assert_eq!(told.end, End::Halted(Reason::Takeover));
    assert!(matches!(told.back, Some(Ok(_))), "{:?}", told.back);
}

/// The lengths of a tenure that a planned roll ends, in seconds: 2,709.7 s is the sizing guide's at 6 blocks a second.
const TENURES_S: [f64; 11] = [
    300.3, 400.0, 500.0, 600.0, 900.0, 1_200.0, 1_800.0, 2_709.7, 3_600.0, 5_400.0, 7_200.0,
];

/// The ages past their first checkpoint at which the owners of a bad build end, in seconds.
const AGES_S: [f64; 11] = [
    65.0, 70.0, 80.0, 100.0, 120.0, 180.0, 300.0, 600.0, 1_200.0, 1_800.0, 3_600.0,
];

/// How one wave ends, the rises of `E` on the new build that no action of the gate caused, and its ticks.
type Ended66 = (End, u32, usize);

fn wave_beside(times: Times, hosts: u64, fault: Fault) -> Ended66 {
    let mut day = Day::new(hosts, times, fault, 1);
    day.early = true;
    let mut day = day.opened();
    let (end, reads) = wave(&mut day, 360, "", false);
    let rises = day.stories.values().map(|story| story.rolls + story.ends);
    (end, rises.sum(), reads.len())
}

/// Plays a wave for each of 11 `lengths`, three zones and two caps on the threads of the host, prints each, and
/// returns those that `wrong` picks. `BAD_HOSTS` names other zones.
fn each_of_66(
    lengths: [f64; 11],
    play: impl Fn(u64, Times, f64) -> Ended66 + Sync,
    wrong: impl Fn(&End) -> bool + Sync,
) -> Vec<String> {
    let zones = numbers_of("BAD_HOSTS", "8,24,96");
    let waves = zones.iter().rev().flat_map(|&hosts| {
        let of = move |cap: u32| {
            lengths
                .into_iter()
                .map(move |length_s| (hosts, cap, length_s))
        };
        [1, 4].into_iter().flat_map(of)
    });
    let waves: Vec<(u64, u32, f64)> = waves.collect();
    let next = std::sync::atomic::AtomicUsize::new(0);
    let found = std::sync::Mutex::new(Vec::new());
    let threads = std::thread::available_parallelism().map_or(1, usize::from);
    std::thread::scope(|scope| {
        for _ in 0..threads.min(waves.len()) {
            scope.spawn(|| {
                loop {
                    let at = next.fetch_add(1, std::sync::atomic::Ordering::Relaxed);
                    let Some(&(hosts, cap, length_s)) = waves.get(at) else {
                        break;
                    };
                    let times = Times {
                        lag_us: 10 * S,
                        cap,
                        seed: at as u64,
                        ..TIMES
                    };
                    let (end, rises, ticks) = play(hosts, times, length_s);
                    let told = format!(
                        "hosts {hosts} cap {cap} length {length_s} s: {end:?} at tick {ticks}, {rises} rises of E"
                    );
                    println!("WAVE {told}");
                    if wrong(&end) {
                        found.lock().unwrap().push(told);
                    }
                }
            });
        }
    });
    found.into_inner().unwrap()
}

/// The control for a gate that reads a rise of `E` behind full evidence: none of 66 waves of a good build may end
/// otherwise than `Done` beside its owners' own planned rolls, each of which raises `E` at the same owner and leaves
/// the exit label `rerun`.
#[test]
fn outside_a_good_build_whose_owners_roll_by_themselves_reads_done_in_each_of_66_waves() {
    let play = |hosts: u64, times: Times, tenure_s: f64| {
        let rolls_us = (tenure_s * 1e6) as u64;
        wave_beside(Times { rolls_us, ..times }, hosts, Fault::Good)
    };
    let found = each_of_66(TENURES_S, play, |end| *end != End::Done);
    assert!(found.is_empty(), "{found:#?}");
}

/// None of 66 waves of a build whose owners each end at one age behind their first checkpoint may read `Done`. Each
/// end leaves no exit label, as a death by signal does, and the label `fault` under `BAD_DEATH_BY_FAULT=1`.
#[test]
fn outside_a_build_whose_owners_end_reads_done_in_none_of_66_waves() {
    let play = |hosts: u64, times: Times, age_s: f64| {
        let ends_us = (age_s * 1e6) as u64;
        wave_beside(Times { ends_us, ..times }, hosts, Fault::Ends)
    };
    let found = each_of_66(AGES_S, play, |end| *end == End::Done);
    assert!(found.is_empty(), "{} waves read Done", found.len());
}

#[test]
fn outside_an_owner_whose_report_shows_a_roll_for_good_halts_the_wave_or_raises_its_alarm() {
    let (end, alarm) = wave_of(Fault::Flag, 0);
    assert!(matches!(end, End::Halted(_)) || alarm, "{end:?}");
}

fn comes_back(fault: Fault) {
    let case = Case { fault, ..EIGHT };
    let (_, told) = play(&case, 0, true, false, false);
    println!("{:?} acts {:?}", told.end, told.acts);
    assert!(matches!(told.back, Some(Ok(_))), "{:?}", told.back);
}

#[test]
fn outside_a_rollback_brings_back_an_owner_whose_report_shows_a_roll_for_good() {
    comes_back(Fault::Flag);
}

#[test]
fn outside_a_rollback_brings_back_an_owner_whose_report_counts_no_read() {
    comes_back(Fault::NoneServed);
}

fn reached_behind_the_canary(fault: Fault, ends_us: u64) -> usize {
    let case = Case {
        times: Times { ends_us, ..TIMES },
        fault,
        from: 2,
        ..EIGHT
    };
    let (_, told) = play(&case, 0, false, false, false);
    println!(
        "{:?} at tick {}, reached {}",
        told.end, told.ticks, told.reached
    );
    told.reached
}

/// A canary that reads full evidence frees the wave, and each later restart frees its place on basic evidence. A
/// build whose owners each end 30 s behind their open, from the second restart on, may still reach no more shards
/// than the host cap.
#[test]
fn outside_owners_that_end_ahead_of_their_checkpoint_stop_the_wave_at_its_cap() {
    let reached = reached_behind_the_canary(Fault::Ends, 30 * S);
    assert!(reached <= TIMES.cap as usize, "{reached} shards");
}

#[test]
fn outside_owners_that_never_serve_stop_the_wave_at_its_cap() {
    let reached = reached_behind_the_canary(Fault::AtStart, 0);
    assert!(reached <= TIMES.cap as usize, "{reached} shards");
}
