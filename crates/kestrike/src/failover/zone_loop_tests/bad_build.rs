use std::collections::{BTreeMap, BTreeSet, VecDeque};
use std::num::NonZeroU32;

use crate::failover::arbiter::Partition;
use crate::failover::planned::{Kind, PlannedRequest, RequestKey, decode};
use crate::failover::reconcile::StandbyGate;
use crate::failover::records::{Host, NamedCheckpoint, ShardRecord, VolumeRecord};
use crate::failover::report::tests::bare;
use crate::failover::report::{
    Exit, ExitOperation, ExitStatus, Health, Metadata, Phase, RecordedRole, Recovery, RecoveryKind,
    RecoveryOutcome, Resume, VolumeEntry,
};
use crate::failover::retire::Target;
use crate::failover::rollout::tests::{at, kept};
use crate::failover::rollout::{
    Authorization, Bounds, Command, Decision, FormatSet, Order, Reason, Release, State,
    TickOutcome, Wave,
};
use crate::failover::serving::State as Serving;
use crate::failover::sim::host;
use crate::failover::zone_loop::directory::Color;
use crate::net::ownership::session_of;
use crate::storage::store::Key;

use super::actuate::{Cell, Snapshot, owner as owner_client, shard};
use super::config::config_of;
use super::directory::{host_key, instance};
use super::observe::{S, ZONE, entry};
use super::takeover_fence::{FRESH_US, marked, nominating};

mod back;

const HOSTS: u64 = 8;
const SHARDS_A_HOST: u64 = 4;
const OLD: [u8; 32] = super::observe::BUILD;
const NEW: [u8; 32] = [0x1E; 32];
const PHASE_S: u32 = 100;
const GRACE: u64 = crate::host::agent::RESTART_GRACE_US;
const BRAKE: usize = crate::host::agent::SELF_SUSPECT;
const DARK_US: u64 = 5 * S;
const START_US: u64 = S;
const CAPTURE_US: u64 = 62_700_000;
const WINDOW_US: u64 = 10 * S;
const PROGRESS_US: u64 = 900 * S;
const LIFE_US: u64 = 14_400 * S;

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum Stage {
    Loading { until_us: u64 },
    Down { until_us: u64 },
    Serving { opened_us: u64 },
    Away,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum View {
    Nothing,
    Starting,
    Serving { attempts: u32, kind: RecoveryKind },
}

#[derive(Debug, Clone)]
struct Process {
    stage: Stage,
    build: [u8; 32],
    kind: RecoveryKind,
    bumps: bool,
    published: bool,
    starts: u32,
    first_start_us: u64,
    turned: bool,
    taken_over: bool,
    unshown_since_us: Option<u64>,
    resumed: Option<ExitOperation>,
    shown: VecDeque<(u64, View)>,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum Fault {
    Own,
    Pairs,
    Either,
    Sound,
}

struct Day {
    cell: Cell,
    fault: Fault,
    ahead: bool,
    struck: BTreeSet<u32>,
    taken: usize,
    late: (u64, usize),
    looked: usize,
    since: BTreeMap<u64, u64>,
    processes: BTreeMap<u32, Process>,
    dark: BTreeSet<u32>,
    faulty: BTreeSet<u32>,
    lost: BTreeSet<u64>,
    delivered: BTreeSet<[u8; 16]>,
    sent: usize,
    counter: u32,
    installed: Option<(Release, Color)>,
    pending: Option<(Release, Color)>,
    left: VecDeque<u16>,
    restarts: usize,
    bumps_dead: bool,
    rises: BTreeMap<u32, Vec<(u64, u32)>>,
}

fn every(_: u64) -> bool {
    true
}

thread_local! {
    static ANY: std::cell::Cell<bool> = const { std::cell::Cell::new(false) };
    static FROM: std::cell::Cell<fn(u64) -> bool> = const { std::cell::Cell::new(every) };
    static BY_PROCESS: std::cell::Cell<bool> = const { std::cell::Cell::new(false) };
    static FAILS: std::cell::Cell<(usize, u64)> = const { std::cell::Cell::new((0, 0)) };
    static BACKS: std::cell::Cell<usize> = const { std::cell::Cell::new(0) };
    static GONE: std::cell::RefCell<BTreeSet<u32>> =
        const { std::cell::RefCell::new(BTreeSet::new()) };
    static NTH: std::cell::Cell<usize> = const { std::cell::Cell::new(0) };
    static FILES: std::cell::RefCell<BTreeSet<u64>> =
        const { std::cell::RefCell::new(BTreeSet::new()) };
    static SPARED: std::cell::RefCell<BTreeSet<u32>> =
        const { std::cell::RefCell::new(BTreeSet::new()) };
    static ENDS_FAULT: std::cell::Cell<bool> = const { std::cell::Cell::new(false) };
    static HANGS: std::cell::Cell<bool> = const { std::cell::Cell::new(false) };
    static BY_GATE: std::cell::RefCell<BTreeSet<u32>> =
        const { std::cell::RefCell::new(BTreeSet::new()) };
    static TRANSIT: std::cell::RefCell<BTreeSet<[u8; 16]>> =
        const { std::cell::RefCell::new(BTreeSet::new()) };
    static HELD_COPIES: std::cell::RefCell<Vec<(Host, PlannedRequest)>> =
        const { std::cell::RefCell::new(Vec::new()) };
    static STALLS: std::cell::Cell<bool> = const { std::cell::Cell::new(false) };
    static DARK: std::cell::Cell<u64> = const { std::cell::Cell::new(0) };
    static EXIT_HANGS: std::cell::Cell<u8> = const { std::cell::Cell::new(0) };
    static EXITING: std::cell::RefCell<BTreeMap<u32, (ExitOperation, bool)>> =
        const { std::cell::RefCell::new(BTreeMap::new()) };
    static LANDS: std::cell::RefCell<Vec<(u32, bool)>> =
        const { std::cell::RefCell::new(Vec::new()) };
    static LANDED: std::cell::RefCell<Vec<String>> =
        const { std::cell::RefCell::new(Vec::new()) };
    static SENDS: std::cell::RefCell<Vec<String>> =
        const { std::cell::RefCell::new(Vec::new()) };
    static KEPT_OUT: std::cell::RefCell<BTreeSet<u32>> =
        const { std::cell::RefCell::new(BTreeSet::new()) };
    static NOT_BEFORE_US: std::cell::Cell<u64> = const { std::cell::Cell::new(0) };
    static ROWS: std::cell::RefCell<BTreeMap<u32, crate::failover::zone_loop::status::ShardState>> =
        const { std::cell::RefCell::new(BTreeMap::new()) };
    static MUTE: std::cell::RefCell<BTreeSet<u64>> =
        const { std::cell::RefCell::new(BTreeSet::new()) };
    static SPOIL: std::cell::RefCell<BTreeMap<u32, Spoil>> =
        const { std::cell::RefCell::new(BTreeMap::new()) };
    static STATED: std::cell::RefCell<BTreeMap<u64, Health>> =
        const { std::cell::RefCell::new(BTreeMap::new()) };
    static NOMINATES: std::cell::RefCell<BTreeMap<u32, (u64, u64, bool, u64)>> =
        const { std::cell::RefCell::new(BTreeMap::new()) };
    static NO_TAKE: std::cell::RefCell<BTreeMap<u32, u64>> =
        const { std::cell::RefCell::new(BTreeMap::new()) };
    static LINGERS: std::cell::Cell<bool> = const { std::cell::Cell::new(false) };
    static SAYS_SERVING: std::cell::Cell<bool> = const { std::cell::Cell::new(false) };
}

fn forced(number: u32, now_us: u64, owner: u64) -> Option<Option<u64>> {
    let held = NOMINATES.with(|held| held.borrow().get(&number).copied());
    let (from_us, until_us, ages, named) = held?;
    if now_us < from_us || now_us >= until_us || named != owner {
        return None;
    }
    Some(match ages {
        true => Some(now_us - from_us + S),
        false => FRESH_US,
    })
}

fn fence_named(number: u32) -> bool {
    NOMINATES.with(|held| held.borrow().contains_key(&number))
}

#[path = "bad_build_fence.rs"]
mod fence;

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum Spoil {
    Parked,
    Blind,
    Absent,
    Unnamed,
}

fn spoiled(number: u32, mut waits: VolumeEntry) -> Option<VolumeEntry> {
    match SPOIL.with(|spoil| spoil.borrow().get(&number).copied()) {
        None => {}
        Some(Spoil::Parked) => waits.phase = Some(Phase::Parked),
        Some(Spoil::Blind) => waits.readiness = Some(crate::storage::Readiness::Detached),
        Some(Spoil::Absent) => return None,
        Some(Spoil::Unnamed) => waits.named = Some(false),
    }
    Some(waits)
}

#[path = "bad_build_person.rs"]
mod person;

fn lay_out(cell: &mut Cell, colors: u64) {
    let mut listing = cell.fixture.listing.clone().unwrap();
    for entry in &mut listing.hosts {
        let number = entry.host.get();
        entry.placement.partition = Partition(((number - 1) / 2) as u32);
        entry.placement.color = Color((number % colors) as u16);
    }
    cell.fixture.listing = Some(listing);
}

fn stands(cell: &Cell, held: &(ShardRecord, VolumeRecord)) -> bool {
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

fn standing() -> Cell {
    standing_of(HOSTS, 2)
}

fn standing_of(hosts: u64, colors: u64) -> Cell {
    let shards = (hosts * SHARDS_A_HOST) as u32;
    let mut fast = config_of(shards as usize);
    (fast.enroll_inflight_max, fast.calls_per_tick) = (64, 65);
    (fast.attach_starts_per_window, fast.writes_per_tick) = (4096, 1024);
    let mut cell = Cell::with(hosts, shards, true, fast.validate().unwrap());
    lay_out(&mut cell, colors);
    for _ in 0..2_000 {
        if unstood(&cell) == 0 {
            break;
        }
        cell.tick();
    }
    assert_eq!(unstood(&cell), 0, "the standing zone of {hosts} hosts");
    cell.bounds = config_of(shards as usize).validate().unwrap();
    cell.restart();
    cell.fixture.waiting = false;
    cell.fixture.owners_serve = false;
    cell
}

fn release(colors: &[u16]) -> Release {
    let current = FormatSet::current();
    Release {
        id: 1,
        target: NEW,
        configuration: [0x22; 32],
        policy: 1,
        colors: colors.iter().map(|&color| Color(color)).collect(),
        formats: vec![(OLD, current), (NEW, current)],
    }
}

impl Day {
    fn new(bumps_dead: bool) -> Self {
        Self::over(standing(), bumps_dead, Fault::Own)
    }

    fn over(cell: Cell, bumps_dead: bool, fault: Fault) -> Self {
        let opened_us = cell.now_us;
        let mut day = Self {
            sent: cell.fixture.world.requests.len(),
            cell,
            fault,
            ahead: false,
            struck: BTreeSet::new(),
            taken: 0,
            late: (0, 0),
            looked: 0,
            since: BTreeMap::new(),
            processes: BTreeMap::new(),
            dark: BTreeSet::new(),
            faulty: BTreeSet::new(),
            lost: BTreeSet::new(),
            delivered: BTreeSet::new(),
            counter: 0,
            installed: None,
            pending: None,
            left: VecDeque::new(),
            restarts: 0,
            bumps_dead,
            rises: BTreeMap::new(),
        };
        for number in 1..=day.cell.fixture.shards {
            day.publish_checkpoint(number);
            let attempts = day.cell.shard(number).attempts;
            let kind = RecoveryKind::Restart;
            let process = Process {
                stage: Stage::Serving { opened_us },
                build: OLD,
                kind,
                bumps: true,
                published: true,
                starts: 0,
                first_start_us: 0,
                turned: false,
                taken_over: false,
                unshown_since_us: None,
                resumed: None,
                shown: VecDeque::from([(0, View::Serving { attempts, kind })]),
            };
            day.processes.insert(number, process);
        }
        day
    }

    fn opened(self) -> Self {
        self.opened_under(1)
    }

    fn opened_under(mut self, cap: u32) -> Self {
        for _ in 0..100 {
            self.tick();
        }
        let bounds = Bounds::new(cap, 1, WINDOW_US, PROGRESS_US, 300 * S, 30 * S, 0, LIFE_US);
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
            units: 1,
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
        let ends = match self.fault {
            Fault::Own => self.processes[&number].build == NEW,
            Fault::Pairs | Fault::Either => true,
            Fault::Sound => false,
        };
        (ends && self.faulty.contains(&number)) || GONE.with(|gone| gone.borrow().contains(&number))
    }

    fn strike(&mut self) {
        let now_us = self.cell.now_us;
        let records = self.records();
        let digests = &self.cell.fixture.digests;
        let (delay_us, since) = (self.late.0, &self.since);
        let by_process = BY_PROCESS.get() || self.ahead;
        let runs = |record: &ShardRecord| self.processes[&record.shard.get()].build == NEW;
        let on = |at: Host| match by_process {
            true => (records.iter()).any(|record| record.owner == at && runs(record)),
            false => digests[&at.get()] == NEW,
        };
        let due = |at: Host| {
            let first_us = since.get(&at.get());
            first_us.is_some_and(|&first_us| {
                now_us >= first_us + delay_us && now_us >= NOT_BEFORE_US.get()
            })
        };
        let (any, from) = (ANY.get(), FROM.get());
        let ends = |record: &&ShardRecord| {
            let named = record.standby.filter(|&named| named != record.owner);
            named.is_some_and(|named| on(named) && due(named) && from(named.get()))
                && (any || self.fault == Fault::Either || !on(record.owner))
        };
        let faulty: BTreeSet<u32> = (records.iter().filter(ends))
            .map(|record| record.shard.get())
            .filter(|number| !SPARED.with(|spared| spared.borrow().contains(number)))
            .collect();
        let fresh: Vec<u32> = faulty.difference(&self.faulty).copied().collect();
        self.faulty = faulty;
        for number in fresh {
            self.struck.insert(number);
            KEPT_OUT.with(|kept| kept.borrow_mut().insert(number));
            if matches!(self.processes[&number].stage, Stage::Serving { .. }) {
                let process = self.processes.get_mut(&number).unwrap();
                (process.starts, process.turned) = (0, false);
                self.dark.insert(number);
                self.show(number, now_us, View::Nothing);
                self.start(number, now_us);
            }
        }
    }

    fn show(&mut self, number: u32, at_us: u64, view: View) {
        let shown = &mut self.processes.get_mut(&number).unwrap().shown;
        shown.push_back((at_us, view));
        while shown.len() > 1 && shown[1].0 + 60 * S < self.cell.now_us {
            shown.pop_front();
        }
    }

    fn start(&mut self, number: u32, at_us: u64) {
        let home = self.cell.shard(number).owner.get();
        let build = match FILES.with(|files| files.borrow().contains(&home)) {
            true => OLD,
            false => self.cell.fixture.digests[&home],
        };
        self.processes.get_mut(&number).unwrap().build = build;
        let hangs = HANGS.get() && build == NEW && FROM.get()(home);
        let takes_us = match (hangs, self.bad(number)) {
            (true, _) => u64::MAX / 4,
            (false, true) => START_US,
            (false, false) if DARK.get() > 0 => DARK.get(),
            (false, false) => DARK_US,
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
        let dies = self.bad(number);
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
        BY_GATE.with(|out| out.borrow_mut().remove(&number));
        process.resumed = None;
        let kind = process.kind;
        self.show(number, at_us, View::Serving { attempts, kind });
        self.dark.remove(&number);
    }

    fn serve(&mut self, number: u32, opened_us: u64) -> bool {
        let named_us = opened_us + CAPTURE_US;
        if self.processes[&number].published || named_us > self.cell.now_us {
            return false;
        }
        self.publish_checkpoint(number);
        self.processes.get_mut(&number).unwrap().published = true;
        true
    }

    fn quiet(&self, at: Host) -> bool {
        self.lost.contains(&at.get())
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
            let doubted = self.faulty.contains(&number) || self.quiet(owner) || fence_named(number);
            let stage = self.processes[&number].stage;
            let starting = matches!(stage, Stage::Loading { .. } | Stage::Down { .. });
            let parks = !SAYS_SERVING.get() || starting;
            let ended = fence_named(number) && parks && self.cell.volume(number).ended(owner);
            if self.quiet(owner) || (doubted && !self.attached(number, owner)) || ended {
                if self.processes[&number].stage != Stage::Away {
                    let process = self.processes.get_mut(&number).unwrap();
                    process.stage = Stage::Away;
                    process.unshown_since_us.get_or_insert(now_us);
                    self.dark.insert(number);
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

    fn view_at(&self, number: u32, at_us: u64) -> View {
        let shown = &self.processes[&number].shown;
        let held = shown.iter().rev().find(|(since_us, _)| *since_us <= at_us);
        held.map_or(View::Nothing, |(_, view)| *view)
    }

    fn owner_entry(&self, record: &ShardRecord) -> Option<VolumeEntry> {
        let number = record.shard.get();
        let name = record.active.as_str();
        let now_us = self.cell.now_us;
        let exiting = EXITING.with(|exiting| exiting.borrow().get(&number).copied());
        let (attempts, kind) = match self.view_at(number, now_us) {
            View::Nothing => return None,
            View::Starting => {
                return Some(VolumeEntry {
                    shard: record.shard,
                    role: None,
                    phase: Some(Phase::Starting),
                    ..bare(name, RecordedRole::Owner)
                });
            }
            View::Serving { attempts, kind } => (attempts, kind),
        };
        Some(VolumeEntry {
            serving: Some(match exiting {
                Some((_, true)) => Serving::Withdrawn,
                _ => Serving::Serving,
            }),
            phase: Some(Phase::Serving),
            served: Some(5 + now_us / S),
            read_defects: Some(0),
            metadata: Some(Metadata::Open),
            retention: kept(),
            roll_active: Some(false),
            ended: (ENDS_FAULT.get() && KEPT_OUT.with(|kept| kept.borrow().contains(&number)))
                .then_some(crate::failover::report::Ended::Fault),
            exit: (exiting.map(|(operation, withdrawn)| Exit {
                operation,
                status: match withdrawn {
                    true => ExitStatus::Withdrawn,
                    false => ExitStatus::Draining,
                },
            }))
            .or(self.processes[&number].resumed.map(|operation| Exit {
                operation,
                status: ExitStatus::Resumed(Resume::Deadline),
            })),
            recovery: Recovery {
                kind: Some(kind),
                outcome: Some(RecoveryOutcome::Completed),
                ..Recovery::UNAVAILABLE
            },
            ..entry(name, number, record.generation.get(), attempts)
        })
    }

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
        let mut entries: BTreeMap<u64, Vec<VolumeEntry>> = BTreeMap::new();
        for (record, volume) in &shards {
            if let Some(own) = self.owner_entry(record) {
                entries.entry(record.owner.get()).or_default().push(own);
            }
            let nominated = self.nominated(record, &declared);
            let forced = forced(record.shard.get(), self.cell.now_us, record.owner.get());
            for waiting in volume.live_hosts().filter(|&at| at != record.owner) {
                if volume.enrolled(waiting).is_none() {
                    continue;
                }
                let named = record.standby == Some(waiting);
                let waits = match (forced.filter(|_| named), nominated && named) {
                    (Some(age_us), _) => nominating(&self.known(record), age_us),
                    (None, true) => nominating(&self.known(record), FRESH_US),
                    (None, false) => self.wait_entry(record, volume, waiting),
                };
                let waits = match named {
                    true => spoiled(record.shard.get(), waits),
                    false => Some(waits),
                };
                entries.entry(waiting.get()).or_default().extend(waits);
            }
        }
        for number in 1..=self.cell.fixture.hosts {
            if self.quiet(host(number)) || MUTE.with(|mute| mute.borrow().contains(&number)) {
                continue;
            }
            let stated = STATED.with(|stated| stated.borrow().get(&number).copied());
            let health = stated.unwrap_or(match declared.contains(&number) {
                true => Health::Unhealthy,
                false => Health::Healthy,
            });
            self.cell.fixture.health.insert(number, health);
            let sealed = entries.remove(&number).unwrap_or_default();
            self.cell.fixture.publish(number, &sealed);
        }
    }

    fn known(&self, record: &ShardRecord) -> ShardRecord {
        let now_us = self.cell.now_us;
        let rises = self.rises.get(&record.shard.get());
        let rises = rises.map_or(&[][..], Vec::as_slice);
        let read = rises.iter().rev().find(|(at_us, _)| *at_us <= now_us);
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
        volume: &VolumeRecord,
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

    fn deliver(&mut self) {
        let lands: Vec<(u32, bool)> = LANDS.with(|lands| std::mem::take(&mut *lands.borrow_mut()));
        for (number, _) in lands.iter().filter(|(_, ahead)| *ahead) {
            let said = self.land(*number);
            LANDED.with(|landed| landed.borrow_mut().push(format!("{number}:ahead:{said}")));
        }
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
            let restart = request.kind == Kind::Restart;
            let operation = request.operation.bytes();
            let forward =
                (self.installed.as_ref()).is_some_and(|(release, _)| release.target == NEW);
            if STALLS.get() && restart && forward && taken && FROM.get()(to.get()) {
                TRANSIT.with(|transit| transit.borrow_mut().insert(operation));
                self.stall(number);
            }
            let exits = EXIT_HANGS.get();
            if exits != 0 && restart && forward && taken && FROM.get()(to.get()) {
                let withdrawn = exits == 2;
                EXITING.with(|exiting| {
                    exiting
                        .borrow_mut()
                        .insert(number, (request.operation, withdrawn))
                });
                self.delivered.insert(operation);
                if withdrawn {
                    self.dark.insert(number);
                    self.processes.get_mut(&number).unwrap().stage = Stage::Loading {
                        until_us: u64::MAX / 4,
                    };
                }
                SENDS.with(|sends| {
                    sends.borrow_mut().push(format!(
                        "{}/{number}:restart:taken-and-hangs-in-its-exit",
                        to.get()
                    ))
                });
                continue;
            }
            let held = restart && TRANSIT.with(|transit| transit.borrow().contains(&operation));
            let how = match (held, taken) {
                (true, _) => "held",
                (false, true) => "taken",
                (false, false) => "dropped",
            };
            let kind = if restart { "restart" } else { "cancel" };
            SENDS.with(|sends| {
                sends
                    .borrow_mut()
                    .push(format!("{}/{number}:{kind}:{how}", to.get()))
            });
            if held {
                HELD_COPIES.with(|copies| copies.borrow_mut().push((to, request)));
                continue;
            }
            if taken && request.kind != Kind::Restart {
                self.processes.get_mut(&number).unwrap().resumed = Some(request.operation);
                continue;
            }
            if taken && self.delivered.insert(request.operation.bytes()) {
                self.leave(number, to);
            }
        }
        for (number, _) in lands.iter().filter(|(_, ahead)| !*ahead) {
            let said = self.land(*number);
            LANDED.with(|landed| landed.borrow_mut().push(format!("{number}:behind:{said}")));
        }
    }

    fn stall(&mut self, number: u32) {
        let now_us = self.cell.now_us;
        self.dark.insert(number);
        self.show(number, now_us, View::Nothing);
        let process = self.processes.get_mut(&number).unwrap();
        process.stage = Stage::Loading {
            until_us: u64::MAX / 4,
        };
    }

    fn unstall(&mut self, number: u32, later: bool) {
        let now_us = self.cell.now_us;
        let process = self.processes.get_mut(&number).unwrap();
        process.bumps = later;
        process.stage = Stage::Loading { until_us: now_us };
    }

    fn land(&mut self, number: u32) -> &'static str {
        let copy = HELD_COPIES.with(|copies| {
            let mut copies = copies.borrow_mut();
            let first = (copies.iter()).position(|(_, request)| request.shard.get() == number);
            let copy = first.map(|at| copies[at]);
            copies.retain(|(_, request)| request.shard.get() != number);
            copy
        });
        let Some((to, request)) = copy else {
            return "no-copy-held";
        };
        TRANSIT.with(|transit| transit.borrow_mut().remove(&request.operation.bytes()));
        let record = self.cell.shard(number);
        let tenure = (record.generation, record.attempts);
        if record.owner != to || tenure != (request.generation, request.attempts) {
            return "refused-another-tenure";
        }
        if self.processes[&number].resumed.is_some() {
            return "refused-low-sequence";
        }
        let serves = matches!(self.processes[&number].stage, Stage::Serving { .. });
        if !serves || self.quiet(to) {
            return "refused-not-serving";
        }
        self.delivered.insert(request.operation.bytes());
        self.leave(number, to);
        "accepted"
    }

    fn leave(&mut self, number: u32, to: Host) {
        BY_GATE.with(|out| out.borrow_mut().insert(number));
        KEPT_OUT.with(|kept| kept.borrow_mut().remove(&number));
        let now_us = self.cell.now_us;
        self.restarts += 1;
        let installed = self.installed.as_ref();
        let target = installed.map_or(NEW, |(release, _)| release.target);
        self.cell.fixture.digests.insert(to.get(), target);
        if target == NEW {
            self.since.entry(to.get()).or_insert(now_us);
        } else {
            let others = self.records();
            let stays = (BY_PROCESS.get() || self.ahead)
                && others.iter().any(|record| {
                    let other = record.shard.get();
                    record.owner == to && other != number && self.processes[&other].build == NEW
                });
            if !stays {
                self.since.remove(&to.get());
            }
            let backs = BACKS.get() + 1;
            BACKS.set(backs);
            let (each, whole) = FAILS.get();
            if (each > 0 && backs.is_multiple_of(each)) || to.get() == whole || backs == NTH.get() {
                GONE.with(|gone| gone.borrow_mut().insert(number));
            }
        }
        if self.fault == Fault::Own && FROM.get()(to.get()) {
            self.faulty.insert(number);
        }
        self.dark.insert(number);
        let process = self.processes.get_mut(&number).unwrap();
        process.kind = RecoveryKind::Restart;
        (process.starts, process.turned, process.taken_over) = (0, false, false);
        process.bumps = true;
        self.show(number, now_us, View::Nothing);
        self.start(number, now_us);
        self.processes.get_mut(&number).unwrap().unshown_since_us = None;
    }

    fn take_over(&mut self) {
        for record in self.records() {
            let number = record.shard.get();
            let volume = self.cell.volume(number);
            let waits = |&named: &Host| {
                named != record.owner && !self.quiet(named) && volume.enrolled(named).is_some()
            };
            let Some(successor) = record.standby.filter(waits) else {
                continue;
            };
            if !marked(&volume, record.owner) {
                continue;
            }
            let held_us = NO_TAKE.with(|held| held.borrow().get(&number).copied());
            if held_us.is_some_and(|until_us| self.cell.now_us < until_us) {
                continue;
            }
            let mut client = owner_client(self.cell.store());
            let read = client.read::<ShardRecord>(Key::Shard(shard(number)));
            let read = read.unwrap();
            client
                .take_over(&read, Target::of(read.value()), successor)
                .unwrap();
            self.taken += 1;
            BY_GATE.with(|out| out.borrow_mut().remove(&number));
            KEPT_OUT.with(|kept| kept.borrow_mut().remove(&number));
            let now_us = self.cell.now_us;
            let attempts = self.cell.shard(number).attempts;
            let rises = self.rises.entry(number).or_default();
            rises.push((now_us, attempts));
            self.dark.insert(number);
            let process = self.processes.get_mut(&number).unwrap();
            process.kind = RecoveryKind::Takeover;
            (process.starts, process.turned) = (0, false);
            (process.taken_over, process.bumps) = (true, false);
            process.unshown_since_us = None;
            self.show(number, now_us, View::Nothing);
            self.start(number, now_us);
        }
    }

    fn tick(&mut self) -> Read {
        let watched = self.restarts == 1 && self.looked < self.late.1;
        self.looked += usize::from(watched);
        self.cell.fixture.listing.as_mut().unwrap().zone_hold = watched;
        if matches!(self.fault, Fault::Pairs | Fault::Either) {
            self.strike();
        }
        self.advance();
        self.publish();
        if LINGERS.get() {
            let faults = &mut self.cell.fixture.world.faults.detach;
            while faults.len() < 16 {
                faults.push_back(super::world::DetachFault::Lingers);
            }
        }
        let now_us = self.cell.now_us;
        let directory = Ok(self.cell.fixture.directory());
        let world = &mut self.cell.fixture.world;
        let survey = self.cell.zone.survey(directory, world, now_us);
        ROWS.with(|rows| {
            let read = survey.plan().shards.iter();
            *rows.borrow_mut() = read.map(|row| (row.shard.get(), row.state)).collect();
        });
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
        self.deliver();
        self.go_ahead(&outcome);
        self.take_over();
        self.cell.fixture.world.log.borrow_mut().clear();
        self.cell.after_actuate();
        Read {
            state: outcome
                .as_ref()
                .map_or(State::Idle, |outcome| outcome.state),
            reason: outcome.as_ref().and_then(|outcome| outcome.reason),
            admitted: outcome.map_or(0, |outcome| outcome.admitted.len()),
        }
    }

    fn go_ahead(&mut self, outcome: &Option<TickOutcome>) {
        let target = self.installed.as_ref().map(|(release, _)| release.target);
        if !self.ahead || target != Some(OLD) {
            return;
        }
        for action in outcome.iter().flat_map(|outcome| &outcome.admitted) {
            self.cell.fixture.digests.insert(action.host.get(), OLD);
        }
    }

    fn order(&mut self) -> Order {
        self.counter += 1;
        Order::of(PHASE_S, self.counter)
    }

    fn install(&mut self, release: Release, color: u16) {
        let until_us = self.cell.now_us.saturating_add(LIFE_US);
        let color = Color(color);
        self.pending = Some((release.clone(), color));
        let authorization = Authorization {
            wave: Wave { zone: ZONE, color },
            target: release.target,
            until_us,
        };
        let order = Order::of(PHASE_S, 0);
        let command = match release.target {
            OLD => Command::Rollback {
                release,
                authorization,
                order,
            },
            _ => Command::Start {
                release,
                authorization,
                order,
            },
        };
        let command = at(self.order(), command);
        self.cell.zone.command(command).unwrap();
    }

    fn plan(&mut self, release: Release) {
        self.left = release.colors.iter().map(|color| color.0).collect();
        let first = self.left.pop_front().unwrap();
        self.install(release, first);
    }

    fn next_color(&mut self) -> bool {
        let Some(next) = self.left.pop_front() else {
            return false;
        };
        let (release, _) = self.installed.clone().unwrap();
        self.install(release, next);
        true
    }

    fn renew(&mut self) {
        let (release, color) = self.installed.clone().unwrap();
        self.install(release, color.0);
    }

    fn lose_volume(&mut self, number: u32) {
        let active = self.cell.shard(number).active;
        let world = &mut self.cell.fixture.world;
        world.volume(active, super::observe::error());
    }

    fn lose(&mut self, at: Host) {
        self.cell.lose(at.get());
        self.lost.insert(at.get());
        self.cell.fixture.health.remove(&at.get());
    }
}

struct Read {
    state: State,
    reason: Option<Reason>,
    admitted: usize,
}

#[derive(Debug, Clone, PartialEq, Eq)]
enum End {
    Halted(Reason),
    Stands(State, Option<Reason>),
    Done,
}

fn wave(day: &mut Day, colors: &[u16], stands: usize) -> End {
    day.plan(release(colors));
    follow(day, stands)
}

fn follow(day: &mut Day, stands: usize) -> End {
    let (mut ticks, mut last) = (0, 0);
    loop {
        let restarts = day.restarts;
        let read = day.tick();
        let lapsed = (read.state, read.reason) == (State::Held, Some(Reason::Authorization));
        if read.admitted > 0 || restarts != day.restarts || lapsed {
            last = ticks;
        }
        ticks += 1;
        if day.lost.is_empty() && day.fault == Fault::Own && !day.faulty.is_empty() {
            let first = *day.faulty.first().unwrap();
            day.lose(day.cell.shard(first).standby.unwrap());
        }
        match read.state {
            State::Halted => return End::Halted(read.reason.unwrap()),
            State::Done if !day.next_color() => return End::Done,
            State::Held if lapsed => day.renew(),
            _ => {}
        }
        if ticks - last > stands {
            return End::Stands(read.state, read.reason);
        }
    }
}

fn left_dark(ends_ahead: bool) -> usize {
    let mut day = Day::new(!ends_ahead).opened();
    let end = wave(&mut day, &[1, 0], 360);
    for _ in 0..100 {
        day.tick();
    }
    assert!(matches!(end, End::Halted(_)), "{end:?}");
    day.faulty.intersection(&day.dark).count()
}

fn beside(hosts: u64, colors: u16, fault: Fault) -> (End, usize, usize, usize) {
    let (end, day) = ran(hosts, colors, fault, (0, 0));
    (end, day.struck.len(), day.taken, unserved(&day))
}

fn ran(hosts: u64, colors: u16, fault: Fault, late: (u64, usize)) -> (End, Day) {
    let order: Vec<u16> = (1..colors).chain([0]).collect();
    let cell = standing_of(hosts, u64::from(colors));
    let mut day = Day::over(cell, false, fault).opened();
    day.late = late;
    let end = wave(&mut day, &order, 360);
    for _ in 0..300 {
        day.tick();
    }
    (end, day)
}

fn unserved(day: &Day) -> usize {
    let serves = |process: &&Process| matches!(process.stage, Stage::Serving { .. });
    day.processes.len() - day.processes.values().filter(serves).count()
}

fn shown_late(watch: usize) -> (End, usize, usize, usize) {
    let (end, day) = ran(HOSTS, 2, Fault::Pairs, (300 * S, watch));
    let digests = day.cell.fixture.digests.values();
    let on_the_build = digests.filter(|&&digest| digest == NEW).count();
    (end, on_the_build, day.taken, unserved(&day))
}

#[test]
fn a_zone_hold_of_40_ticks_behind_the_first_restart_keeps_a_fault_that_shows_at_300_s_to_one_host()
{
    let halted = End::Halted(Reason::ProgressUnverified);
    assert_eq!(shown_late(40), (halted, 1, 4, 0));
}

#[test]
fn control_with_no_zone_hold_a_fault_that_shows_at_300_s_takes_out_the_owners_beside_four_hosts() {
    let halted = End::Halted(Reason::Takeover);
    assert_eq!(shown_late(0), (halted, 4, 16, 0));
}

#[test]
fn the_owners_that_one_restart_ends_beside_it_are_taken_over_in_24_hosts_of_three_colors() {
    let (end, struck, taken, unserved) = beside(24, 3, Fault::Pairs);
    let taken_over = (End::Halted(Reason::Takeover), struck, 0);
    assert_eq!(
        (end, taken, unserved),
        taken_over,
        "one restart at a host cap of 1 ended {struck} owners on other hosts; {taken} were taken over and \
         {unserved} shards had no serving owner 300 ticks behind the wave's end"
    );
}

#[test]
fn control_the_owners_that_one_restart_ends_beside_it_on_one_host_are_taken_over() {
    let read = beside(HOSTS, 2, Fault::Pairs);
    assert_eq!(read, (End::Halted(Reason::Takeover), 4, 4, 0));
}

#[test]
fn control_a_wave_of_a_build_that_ends_no_owner_reads_done_in_24_hosts_of_three_colors() {
    let read = beside(24, 3, Fault::Sound);
    assert_eq!(read, (End::Done, 0, 0, 0));
}

#[test]
fn a_shard_whose_owner_ends_at_each_start_gets_a_standby_for_the_one_it_lost() {
    let dark = left_dark(false);
    assert_eq!(dark, 0, "shards with no serving owner");
}

#[test]
fn a_shard_whose_owner_ends_ahead_of_each_bump_gets_a_standby_for_the_one_it_lost() {
    let dark = left_dark(true);
    assert_eq!(dark, 0, "shards with no serving owner");
}
