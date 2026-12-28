use std::collections::{BTreeMap, BTreeSet, VecDeque};
use std::num::NonZeroU32;

use crate::failover::arbiter::Partition;
use crate::failover::planned::{RequestKey, decode};
use crate::failover::reconcile::StandbyGate;
use crate::failover::records::{Host, NamedCheckpoint, ShardRecord};
use crate::failover::report::{
    ExitOperation, Metadata, Phase, Recovery, RecoveryKind, RecoveryOutcome, VolumeEntry,
};
use crate::failover::retire::Target;
use crate::failover::rollout::tests::{at, kept};
use crate::failover::rollout::{
    Authorization, Bounds, Command, Decision, FormatSet, Order, Reason, Release, State, Wave,
};
use crate::failover::serving::State as Serving;
use crate::failover::sim::host;
use crate::failover::zone_loop::config::ZoneConfig;
use crate::failover::zone_loop::directory::{Color, DirectoryState};
use crate::failover::zone_loop::evidence::{Instance, InstanceState, StatusCheck};
use crate::net::ownership::session_of;
use crate::storage::store::Key;

use super::actuate::{Cell, Snapshot, owner as owner_client, shard};
use super::config::config_of;
use super::directory::{host_key, instance};
use super::observe::{S, ZONE, entry};
use super::takeover_fence::{FRESH_US, marked, nominating};
use super::world::Event;

const TICK: u64 = 10 * S;
const SHARDS_A_HOST: u64 = 4;
const OLD: [u8; 32] = super::observe::BUILD;
const NEW: [u8; 32] = [0x1E; 32];
const PHASE_S: u32 = 100;

#[derive(Debug, Clone, Copy)]
struct Times {
    dark_us: u64,
    capture_us: u64,
    roll_every_us: u64,
    roll_flag_us: u64,
    waits_us: u64,
    lag_us: u64,
    cap: u32,
    window_us: u64,
    progress_us: u64,
    spacing_us: u64,
    life_us: u64,
    seed: u64,
}

const TIMES: Times = Times {
    dark_us: 5 * S,
    capture_us: 62_700_000,
    roll_every_us: u64::MAX,
    roll_flag_us: 0,
    waits_us: 0,
    lag_us: 0,
    cap: 1,
    window_us: 10 * S,
    progress_us: 600 * S,
    spacing_us: 0,
    life_us: u64::MAX,
    seed: 0,
};

#[derive(Debug, Clone, Copy)]
struct Process {
    opened_us: u64,
    dark_until: Option<u64>,
    rolling_until: Option<u64>,
    rolled: (u64, u64),
    published: bool,
    kind: RecoveryKind,
}

#[derive(Debug, Clone)]
struct Read {
    at_us: u64,
    state: State,
    reason: Option<Reason>,
    alarm: bool,
    admitted: usize,
    decisions: Vec<Decision>,
    waits_for: &'static str,
    unreleased: usize,
    alone: usize,
    dark: usize,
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

struct Day {
    cell: Cell,
    times: Times,
    processes: BTreeMap<u32, Process>,
    delivered: BTreeSet<[u8; 16]>,
    sent: usize,
    counter: u32,
    installed: Option<(Release, Color, bool)>,
    pending: Option<(Release, Color, bool)>,
    until_us: u64,
    waits_until: BTreeMap<u64, u64>,
    restarts: usize,
    renewals: usize,
    left: VecDeque<u16>,
    ran: BTreeMap<u32, [u8; 32]>,
    colors: BTreeMap<u64, Color>,
    ids: u64,
    needless: usize,
    checked: bool,
    survey_us: Vec<u64>,
    actuate_us: Vec<u64>,
    store_calls: Vec<usize>,
}

impl Day {
    fn new(hosts: u64, times: Times) -> Self {
        Self::over(standing(hosts), times)
    }

    fn over(cell: Cell, times: Times) -> Self {
        let mut processes = BTreeMap::new();
        for number in 1..=cell.fixture.shards {
            let ago = match times.roll_every_us {
                u64::MAX => 0,
                every => scattered(times.seed, number) % every.min(cell.now_us),
            };
            let process = Process {
                opened_us: cell.now_us - ago,
                dark_until: None,
                rolling_until: None,
                rolled: (0, 0),
                published: true,
                kind: RecoveryKind::Restart,
            };
            processes.insert(number, process);
        }
        let mut day = Self {
            sent: cell.fixture.world.requests.len(),
            cell,
            times,
            processes,
            delivered: BTreeSet::new(),
            counter: 0,
            installed: None,
            pending: None,
            until_us: 0,
            waits_until: BTreeMap::new(),
            restarts: 0,
            renewals: 0,
            left: VecDeque::new(),
            ran: BTreeMap::new(),
            colors: BTreeMap::new(),
            ids: 0,
            needless: 0,
            checked: false,
            survey_us: Vec::new(),
            actuate_us: Vec::new(),
            store_calls: Vec::new(),
        };
        for number in 1..=day.cell.fixture.shards {
            day.publish_checkpoint(number);
            day.ran.insert(number, OLD);
        }
        day
    }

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
            times.spacing_us,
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
        let session = session_of(generation, record.attempts * 2);
        let checkpoint = Some(NamedCheckpoint {
            session,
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

    fn advance(&mut self) {
        let now_us = self.cell.now_us;
        for number in 1..=self.cell.fixture.shards {
            if self
                .cell
                .silent
                .contains(&self.cell.shard(number).owner.get())
            {
                continue;
            }
            loop {
                let mut process = self.processes[&number];
                if let Some(until) = process.rolling_until {
                    if until > now_us {
                        break;
                    }
                    process.rolling_until = None;
                    process.dark_until = Some(until + self.times.dark_us);
                } else if let Some(until) = process.dark_until {
                    if until > now_us {
                        break;
                    }
                    self.bump(number);
                    let at = self.cell.shard(number).owner.get();
                    self.ran.insert(number, self.cell.fixture.digests[&at]);
                    process.dark_until = None;
                    process.opened_us = until;
                    process.published = false;
                    process.kind = RecoveryKind::Restart;
                } else if !process.published && process.opened_us + self.times.capture_us <= now_us
                {
                    self.publish_checkpoint(number);
                    process.published = true;
                } else {
                    let due = process.opened_us.saturating_add(self.times.roll_every_us);
                    if due > now_us {
                        break;
                    }
                    process.rolling_until = Some(due + self.times.roll_flag_us);
                    process.rolled = (due, due + self.times.roll_flag_us);
                }
                self.processes.insert(number, process);
            }
        }
    }

    fn owner_entry(&self, record: &ShardRecord, sealed_us: u64) -> Option<VolumeEntry> {
        let number = record.shard.get();
        let process = self.processes[&number];
        let dark = |until: u64| sealed_us + self.times.dark_us >= until;
        if process.dark_until.is_some_and(dark) || process.opened_us > sealed_us {
            return None;
        }
        Some(VolumeEntry {
            serving: Some(Serving::Serving),
            phase: Some(Phase::Serving),
            served: Some(5),
            read_defects: Some(0),
            metadata: Some(Metadata::Open),
            retention: kept(),
            roll_active: Some((process.rolled.0..process.rolled.1).contains(&sealed_us)),
            recovery: Recovery {
                kind: Some(process.kind),
                outcome: Some(RecoveryOutcome::Completed),
                ..Recovery::UNAVAILABLE
            },
            ..entry(
                record.active.as_str(),
                number,
                record.generation.get(),
                record.attempts,
            )
        })
    }

    fn sealed_us(&self, at: Host) -> u64 {
        let lag = match self.times.lag_us {
            0 => 0,
            most => scattered(self.times.seed + 7_919, at.get() as u32) % most,
        };
        self.cell.now_us - lag
    }

    fn publish(&mut self) {
        let Snapshot { shards, .. } = self.cell.snapshot();
        let mut entries: BTreeMap<u64, Vec<VolumeEntry>> = BTreeMap::new();
        for (record, volume) in &shards {
            let lost = self.cell.silent.contains(&record.owner.get());
            let sealed_us = self.sealed_us(record.owner);
            if let Some(own) = self.owner_entry(record, sealed_us).filter(|_| !lost) {
                entries.entry(record.owner.get()).or_default().push(own);
            }
            for waiting in volume.live_hosts().filter(|&at| at != record.owner) {
                let quiet = self.waits_until.get(&waiting.get());
                if volume.enrolled(waiting).is_none()
                    || quiet.is_some_and(|&until| until > self.cell.now_us)
                {
                    continue;
                }
                let waits = match lost && record.standby == Some(waiting) {
                    true => nominating(record, FRESH_US),
                    false => {
                        let holder = crate::failover::poll::Holder {
                            volume: record.active,
                            host: waiting,
                            instance: instance(waiting.get()),
                        };
                        let run = crate::host::link::tests::run(1);
                        let held = (volume, record);
                        let status = crate::host::recover::standing(
                            (&holder, record.shard, run),
                            held,
                            None,
                            false,
                        );
                        VolumeEntry {
                            phase: Some(status.phase),
                            ..status.entry.unwrap()
                        }
                    }
                };
                entries.entry(waiting.get()).or_default().push(waits);
            }
        }
        for number in 1..=self.cell.fixture.hosts {
            if !self.cell.silent.contains(&number) {
                let sealed = entries.remove(&number).unwrap_or_default();
                self.cell.fixture.publish(number, &sealed);
            }
        }
    }

    fn deliver(&mut self) {
        let sent = self.cell.fixture.world.requests[self.sent..].to_vec();
        self.sent += sent.len();
        for (to, bytes) in sent {
            let key = RequestKey::derive(&host_key(to.get()));
            let request = *decode(&bytes, to, &key).unwrap().request();
            let number = request.shard.get();
            let record = self.cell.shard(number);
            let standing = record.owner == to && record.attempts == request.attempts;
            let dead = self.cell.silent.contains(&to.get());
            let own = self.processes[&number];
            let away = own.dark_until.is_some() || own.rolling_until.is_some();
            if !standing || dead || away || !self.delivered.insert(request.operation.bytes()) {
                continue;
            }
            let now_us = self.cell.now_us;
            let process = self.processes.get_mut(&number).unwrap();
            process.rolling_until = None;
            process.dark_until = Some(now_us + self.times.dark_us);
            self.restarts += 1;
            let target = self.installed.as_ref().unwrap().0.target;
            let before = self.cell.fixture.digests.insert(to.get(), target);
            let ran = self.ran.insert(number, target);
            self.needless += usize::from(ran == Some(target));
            if before != Some(target) && self.times.waits_us > 0 {
                self.waits_until
                    .insert(to.get(), now_us + self.times.waits_us);
            }
        }
    }

    fn take_over(&mut self) {
        for number in 1..=self.cell.fixture.shards {
            let record = self.cell.shard(number);
            let lost = self.cell.silent.contains(&record.owner.get());
            let named = record.standby;
            let successor = named.filter(|named| !self.cell.silent.contains(&named.get()));
            let (true, Some(successor)) = (lost, successor) else {
                continue;
            };
            if !marked(&self.cell.volume(number), record.owner) {
                continue;
            }
            let mut client = owner_client(self.cell.store());
            let read = client.read::<ShardRecord>(Key::Shard(shard(number)));
            let read = read.unwrap();
            client
                .take_over(&read, Target::of(read.value()), successor)
                .unwrap();
            let process = Process {
                opened_us: self.cell.now_us,
                dark_until: None,
                rolling_until: None,
                rolled: (0, 0),
                published: false,
                kind: RecoveryKind::Takeover,
            };
            self.processes.insert(number, process);
        }
    }

    fn waits_for(&self, admitted: bool, reason: Option<Reason>, state: State) -> &'static str {
        if admitted {
            return "admits";
        }
        let gate = self.cell.zone.gate().map(|gate| gate.unreleased().next());
        let Some(Some(action)) = gate else {
            return match (state, reason) {
                (State::Done, _) => "done",
                (State::Verifying, None) => "last checkpoint",
                (State::Verifying, Some(Reason::Canary)) => "canary's checkpoint",
                (State::Verifying, Some(Reason::Spacing)) => "spacing",
                (State::Verifying, Some(Reason::HostCap)) => "host-cap",
                (State::Verifying, _) => "another wait",
                (State::Halted, _) => "halted",
                _ => "a hold",
            };
        };
        let process = self.processes[&action.shard.0.get()];
        match (self.delivered.contains(&action.id.bytes()), process) {
            _ if state == State::Halted => "halted",
            _ if state == State::Held => "a hold",
            (false, _) => "send",
            (
                true,
                Process {
                    dark_until: Some(_),
                    ..
                },
            ) => "load",
            (true, _) => "report",
        }
    }

    fn tick(&mut self) -> Read {
        self.advance();
        self.publish();
        let now_us = self.cell.now_us;
        let from = self.cell.fixture.world.log.borrow().len();
        let unread = scattered(self.times.seed + 31, (now_us / TICK) as u32) % 1_000;
        self.cell.fixture.world.faults.volumes = unread < number_of("WAVE_UNREAD", 0);
        let directory = Ok(self.cell.fixture.directory());
        let world = &mut self.cell.fixture.world;
        let started = std::time::Instant::now();
        let survey = self.cell.zone.survey(directory, world, now_us);
        self.survey_us.push(started.elapsed().as_micros() as u64);
        let gate = StandbyGate::qualified();
        let started = std::time::Instant::now();
        match self.checked {
            true => drop(self.cell.actuate(&survey)),
            false => {
                let world = &mut self.cell.fixture.world;
                let acted = self.cell.zone.actuate(&gate, &survey, now_us, world);
                acted.unwrap();
            }
        }
        self.actuate_us.push(started.elapsed().as_micros() as u64);
        let called = |event: &&Event| matches!(event, Event::Read(_) | Event::Write(_));
        let calls = self.cell.fixture.world.log.borrow()[from..]
            .iter()
            .filter(called)
            .count();
        self.store_calls.push(calls);
        if let Some(outcome) = self.cell.zone.deployed() {
            let decided = outcome.decisions.last().copied();
            let admitted: Vec<Host> = outcome.admitted.iter().map(|action| action.host).collect();
            match decided {
                Some(Decision::Accepted) if self.pending.is_some() => {
                    self.installed = self.pending.take()
                }
                Some(_) => self.pending = None,
                None => {}
            }
            if number_of("WAVE_AGENT_FIRST", 0) == 1 {
                for at in admitted {
                    let target = self.installed.as_ref().unwrap().0.target;
                    self.cell.fixture.digests.insert(at.get(), target);
                }
            }
        }
        self.deliver();
        let outcome = self.cell.zone.deployed().cloned();
        let read = match outcome {
            None => Read {
                at_us: now_us,
                state: State::Idle,
                reason: None,
                alarm: false,
                admitted: 0,
                decisions: Vec::new(),
                waits_for: "closed",
                unreleased: 0,
                alone: 0,
                dark: 0,
            },
            Some(outcome) => {
                let admitted = outcome.admitted.len();
                let dark = |process: &&Process| process.dark_until.is_some();
                Read {
                    at_us: now_us,
                    state: outcome.state,
                    reason: outcome.reason,
                    alarm: outcome.hold_alarm,
                    admitted,
                    decisions: outcome.decisions,
                    waits_for: self.waits_for(admitted > 0, outcome.reason, outcome.state),
                    unreleased: self.cell.zone.gate().unwrap().unreleased().count(),
                    alone: self.alone(),
                    dark: self.processes.values().filter(dark).count(),
                }
            }
        };
        self.take_over();
        self.cell.fixture.world.log.borrow_mut().clear();
        self.cell.after_actuate();
        read
    }

    fn alone(&self) -> usize {
        let held = self.cell.snapshot().shards;
        let now_us = self.cell.now_us;
        let quiet =
            |at: Host| (self.waits_until.get(&at.get())).is_some_and(|&until| until > now_us);
        held.iter()
            .filter(|held| !stands(&self.cell, held) || held.0.standby.is_some_and(quiet))
            .count()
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

    fn renew(&mut self) {
        let (release, color, rollback) = self.installed.clone().unwrap();
        self.renewals += 1;
        self.install(release, color.0, rollback);
    }
}

impl Day {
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

    fn listed_as(
        &mut self,
        change: impl FnOnce(&mut crate::failover::zone_loop::directory::Listing),
    ) {
        let mut listing = self.cell.fixture.listing.clone().unwrap();
        listing.version += 1;
        change(&mut listing);
        self.cell.fixture.listing = Some(listing);
    }

    fn join(&mut self, old: u64) {
        let fresh = self.cell.fixture.hosts + 1;
        self.listed_as(|listing| {
            let mut rows = listing.hosts.iter();
            let placement = rows.find(|row| row.host == host(old)).unwrap().placement;
            let mut joined = super::directory::entry(fresh, 0);
            joined.placement = placement;
            listing.hosts.push(joined);
        });
        let (state, check) = (InstanceState::Running, StatusCheck::Ok);
        self.cell.fixture.world.instances.push(Instance {
            instance: instance(fresh),
            state,
            system_check: check,
            instance_check: check,
        });
        self.cell.fixture.hosts = fresh;
        self.cell.fixture.digests.insert(fresh, NEW);
        self.cell.fixture.reboot(fresh);
        self.colors.insert(fresh, color_of(old));
    }

    fn color(&self, at: Host) -> Color {
        let own = self.colors.get(&at.get()).copied();
        own.unwrap_or_else(|| color_of(at.get()))
    }

    fn replaces(&mut self, lost: Host, tick: usize, retired: &mut bool) -> Option<&'static str> {
        if number_of("WAVE_FRESH", 1) == 1
            && tick >= 7
            && !self.colors.contains_key(&(self.cell.fixture.hosts))
        {
            self.join(lost.get());
            return Some("join");
        }
        let named = |number| self.cell.shard(number).standby == Some(lost);
        let named = (1..=self.cell.fixture.shards).any(named);
        let never = number_of("WAVE_RETIRE", 1) == 0;
        if never || *retired || named || !self.unserved().is_empty() {
            return None;
        }
        self.cell.list(lost, DirectoryState::Retired);
        *retired = true;
        Some("retire")
    }

    fn unserved(&self) -> Vec<u32> {
        let silent = |owner: Host| self.cell.silent.contains(&owner.get());
        (1..=self.cell.fixture.shards)
            .filter(|&number| silent(self.cell.shard(number).owner))
            .collect()
    }
}

type Each<'a> = &'a mut dyn FnMut(&mut Day, &[Read]) -> bool;

fn follow(day: &mut Day, ticks_max: usize, each: Each<'_>) -> (bool, Vec<Read>) {
    let mut reads: Vec<Read> = Vec::new();
    loop {
        let read = day.tick();
        let done = read.state == State::Done;
        let lapsed = (read.state, read.reason) == (State::Held, Some(Reason::Authorization));
        reads.push(read);
        if done && !day.next_color() {
            return (true, reads);
        }
        if !each(day, &reads) || reads.len() >= ticks_max {
            return (false, reads);
        }
        if lapsed && !done {
            day.renew();
        }
    }
}

fn number_of(name: &str, absent: u64) -> u64 {
    match std::env::var(name) {
        Ok(value) => value.parse().unwrap(),
        Err(_) => absent,
    }
}

fn numbers_of(name: &str, absent: &str) -> Vec<u64> {
    let list = std::env::var(name).unwrap_or_else(|_| absent.to_owned());
    list.split(',').map(|one| one.parse().unwrap()).collect()
}

fn times_of_env() -> Times {
    let us = |name: &str, absent: u64| match std::env::var(name) {
        Ok(value) => (value.parse::<f64>().unwrap() * 1e6) as u64,
        Err(_) => absent,
    };
    Times {
        dark_us: us("WAVE_DARK", TIMES.dark_us),
        capture_us: us("WAVE_CAPTURE", TIMES.capture_us),
        roll_every_us: us("WAVE_ROLL_EVERY", TIMES.roll_every_us),
        roll_flag_us: us("WAVE_ROLL_FLAG", TIMES.roll_flag_us),
        waits_us: us("WAVE_WAITS", TIMES.waits_us),
        lag_us: us("WAVE_LAG", TIMES.lag_us),
        cap: number_of("WAVE_CAP", 1) as u32,
        window_us: us("WAVE_WINDOW", TIMES.window_us),
        progress_us: us("WAVE_PROGRESS", TIMES.progress_us),
        spacing_us: us("WAVE_SPACING", TIMES.spacing_us),
        life_us: us("WAVE_LIFE", TIMES.life_us),
        seed: number_of("WAVE_SEED", 0),
    }
}

fn counted<K: Ord>(keys: impl Iterator<Item = K>) -> BTreeMap<K, usize> {
    let mut counts = BTreeMap::new();
    for key in keys {
        *counts.entry(key).or_insert(0) += 1;
    }
    counts
}

fn spread(times: &[u64]) -> (u64, u64, u64) {
    let mut sorted = times.to_vec();
    sorted.sort_unstable();
    (
        sorted[0],
        sorted[sorted.len() / 2],
        sorted[sorted.len() - 1],
    )
}

fn rows_held(day: &Day) -> usize {
    format!("{:?}", day.cell.zone.gate().unwrap())
        .matches("Admitted {")
        .count()
}

fn told(day: &Day, name: &str, done: bool, reads: &[Read]) {
    let waits = counted(reads.iter().map(|read| read.waits_for));
    let pair = |read: &Read| format!("{:?}/{:?}", read.state, read.reason);
    let pairs = counted(reads.iter().map(pair));
    let alone: usize = reads.iter().map(|read| read.alone).sum();
    let dark: usize = reads.iter().map(|read| read.dark).sum();
    let from = day.survey_us.len() - reads.len();
    let taken: Vec<u64> = (day.survey_us[from..].iter())
        .zip(&day.actuate_us[from..])
        .map(|(survey, actuate)| survey + actuate)
        .collect();
    let quiet: Vec<u64> = (day.survey_us[50..100].iter())
        .zip(&day.actuate_us[50..100])
        .map(|(survey, actuate)| survey + actuate)
        .collect();
    println!(
        "ROW {name} hosts {} shards {} cap {} seed {} done {done} ticks {} restarts {} needless {} \
         renewals {} rows {} alone {alone} alone_most {} dark {dark} alarms {} tick_us {:?} \
         closed_us {:?} calls {:?}",
        day.cell.fixture.hosts,
        day.cell.fixture.shards,
        day.times.cap,
        day.times.seed,
        reads.len(),
        day.restarts,
        day.needless,
        day.renewals,
        rows_held(day),
        reads.iter().map(|read| read.alone).max().unwrap(),
        reads.iter().filter(|read| read.alarm).count(),
        spread(&taken),
        spread(&quiet),
        day.store_calls.last().unwrap(),
    );
    println!("  WAITS {waits:?}");
    println!("  PAIRS {pairs:?}");
}

fn standing_with(hosts: u64, times: Times) -> Day {
    let mut day = Day::new(hosts, times).opened();
    day.checked = number_of("WAVE_CHECKED", 0) == 1;
    day
}

fn most_ticks() -> usize {
    number_of("WAVE_TICKS", 20_000) as usize
}

struct Rows {
    trace: usize,
    halts: usize,
    stuck: usize,
    moved: usize,
}

impl Rows {
    fn read(&mut self, day: &mut Day, reads: &[Read]) -> bool {
        let read = reads.last().unwrap();
        if reads.len() <= self.trace {
            println!("{read:?}");
        }
        let held = (read.state, read.reason) == (State::Held, Some(Reason::Moved));
        self.moved = if held { self.moved + 1 } else { 0 };
        if self.moved == 3 {
            println!("  ANOTHER RELEASE at tick {}", reads.len());
            day.plan(NEW, &[1, 0], false);
        }
        if read.state != State::Halted {
            return true;
        }
        self.halts += 1;
        let rows: Vec<_> = {
            let gate = day.cell.zone.gate().unwrap();
            gate.unreleased().copied().collect()
        };
        for action in rows {
            let (shard, _, attempts) = action.shard;
            let record = day.cell.shard(shard.get());
            let sent = day.delivered.contains(&action.id.bytes());
            let passed = record.attempts != attempts;
            println!(
                "  HALT at tick {} {:?} shard {} host {} admitted {} s ago at attempt {attempts}, record at {}, taken {sent}",
                reads.len(),
                read.reason,
                shard.get(),
                action.host.get(),
                (read.at_us - action.admitted_us) / S,
                record.attempts,
            );
            if passed && !sent {
                self.stuck += 1;
                day.command(Command::Abandon { id: action.id });
            }
        }
        if number_of("WAVE_RESUMES", 0) == 0 {
            return false;
        }
        let order = Order::of(PHASE_S, 0);
        day.command(Command::Resume { order });
        true
    }
}

#[test]
fn outside_wave_rows() {
    for hosts in numbers_of("WAVE_HOSTS", "8") {
        for seed in 0..number_of("WAVE_SEEDS", 1) {
            let mut times = times_of_env();
            times.seed += seed;
            let mut day = standing_with(hosts, times);
            let mut rows = Rows {
                trace: number_of("WAVE_TRACE", 0) as usize,
                halts: 0,
                stuck: 0,
                moved: 0,
            };
            day.plan(NEW, &[1, 0], false);
            let (done, reads) = follow(&mut day, most_ticks(), &mut |day, reads| {
                rows.read(day, reads)
            });
            told(&day, "wave", done, &reads);
            println!(
                "  HALTED ticks {} stuck {} releases {}",
                rows.halts, rows.stuck, day.ids
            );
            day.cell.clean();
        }
    }
}

#[derive(Debug)]
struct Back {
    held: usize,
    waited: usize,
    refused: usize,
    abandoned: usize,
    accepted: bool,
}

fn unreleased(day: &Day) -> Vec<ExitOperation> {
    let gate = day.cell.zone.gate().unwrap();
    gate.unreleased().map(|action| action.id).collect()
}

fn order_back(day: &mut Day, colors: &[u16], mode: &str) -> Back {
    let mut back = Back {
        held: 0,
        waited: 0,
        refused: 0,
        abandoned: 0,
        accepted: false,
    };
    if mode == "no hold" {
        while back.refused < 400 && !back.accepted {
            day.plan(OLD, colors, true);
            back.accepted = day.tick().decisions == [Decision::Accepted];
            back.refused += usize::from(!back.accepted);
        }
        return back;
    }
    day.listed_as(|listing| listing.zone_hold = true);
    if mode == "a tick clear" {
        while back.refused < 40 && (back.held == 0 || !unreleased(day).is_empty()) {
            for _ in 0..3 {
                day.tick();
                back.held += 1;
                if unreleased(day).is_empty() {
                    break;
                }
            }
            if !unreleased(day).is_empty() {
                day.listed_as(|listing| listing.zone_hold = false);
                day.tick();
                day.listed_as(|listing| listing.zone_hold = true);
                back.refused += 1;
            }
        }
    }
    let progress = (day.times.progress_us / TICK) as usize;
    while back.held == 0 || (!unreleased(day).is_empty() && back.held < progress) {
        day.tick();
        back.held += 1;
    }
    while mode == "guide" && !unreleased(day).is_empty() && day.cell.now_us < day.until_us {
        day.tick();
        back.waited += 1;
    }
    for id in unreleased(day) {
        day.command(Command::Abandon { id });
        back.abandoned += 1;
    }
    if back.abandoned > 0 {
        day.tick();
    }
    day.plan(OLD, colors, true);
    let read = day.tick();
    back.accepted = read.decisions == [Decision::Accepted];
    day.listed_as(|listing| listing.zone_hold = false);
    back
}

fn forward(day: &mut Day, at: usize, wanted: &str) -> (bool, Vec<Read>) {
    day.plan(NEW, &[1, 0], false);
    let mut stop = |_: &mut Day, reads: &[Read]| {
        let waits_for = reads.last().unwrap().waits_for;
        !(reads.len() > at && (wanted == "any" || waits_for == wanted))
    };
    follow(day, most_ticks(), &mut stop)
}

fn whole_of(hosts: u64, times: Times) -> usize {
    let mut day = standing_with(hosts, times);
    day.plan(NEW, &[1, 0], false);
    let (done, whole) = follow(&mut day, most_ticks(), &mut |_, _| true);
    assert!(done);
    whole.len()
}

#[test]
fn outside_wave_rollback() {
    let times = times_of_env();
    let places = std::env::var("WAVE_PLACES").unwrap_or_else(|_| "admits,load,report".to_owned());
    let modes = std::env::var("WAVE_MODES").unwrap_or_else(|_| "guide,at once,no hold".to_owned());
    for hosts in numbers_of("WAVE_HOSTS", "8") {
        let whole = whole_of(hosts, times);
        for tenth in numbers_of("WAVE_TENTHS", "5") {
            for (place, mode) in places
                .split(',')
                .flat_map(|place| modes.split(',').map(move |mode| (place, mode)))
            {
                let mut day = standing_with(hosts, times);
                let (ended, reads) = forward(&mut day, (whole as u64 * tenth / 10) as usize, place);
                if ended {
                    println!("BACK hosts {hosts} tenth {tenth} {place}: no such tick");
                    continue;
                }
                let (_, color, _) = day.installed.clone().unwrap();
                let colors: &[u16] = if color == Color(1) { &[1] } else { &[1, 0] };
                let moved = day.ran.values().filter(|&&build| build == NEW).count();
                let before = (day.restarts, day.needless);
                let started = day.cell.now_us;
                let told = order_back(&mut day, colors, mode);
                let (done, back) = match told.accepted {
                    true => follow(&mut day, most_ticks(), &mut |_, _| true),
                    false => (false, Vec::new()),
                };
                println!(
                    "BACK hosts {hosts} tenth {tenth} {place} mode {mode} | whole {whole} at {} moved {moved} \
                     | held {} waited {} refused {} abandoned {} accepted {} | done {done} back {} restarts {} \
                     needless {} from the order to the end {}",
                    reads.len(),
                    told.held,
                    told.waited,
                    told.refused,
                    told.abandoned,
                    told.accepted,
                    back.len(),
                    day.restarts - before.0,
                    day.needless - before.1,
                    (day.cell.now_us - started) / TICK,
                );
            }
        }
    }
}

#[derive(Debug)]
struct Person {
    acts_at_all: bool,
    whole_again: bool,
    lost: Host,
    retired: bool,
    moved: usize,
    acts: Vec<(usize, &'static str)>,
}

impl Person {
    fn act(&mut self, day: &mut Day, reads: &[Read], since: usize) {
        if !self.acts_at_all {
            return;
        }
        let read = reads.last().unwrap();
        let at = reads.len() - since;
        if let Some(act) = day.replaces(self.lost, at, &mut self.retired) {
            self.acts.push((at, act));
        }
        if !day.unserved().is_empty() {
            return;
        }
        let unreleased: Vec<_> = {
            let gate = day.cell.zone.gate().unwrap();
            gate.unreleased().copied().collect()
        };
        let stuck = (unreleased.iter()).filter(|action| action.host == self.lost);
        let stuck: Vec<ExitOperation> = stuck.map(|action| action.id).collect();
        for &id in &stuck {
            day.command(Command::Abandon { id });
            self.acts.push((at, "abandon"));
        }
        if read.state == State::Halted {
            let order = Order::of(PHASE_S, 0);
            day.command(Command::Resume { order });
            self.acts.push((at, "resume"));
            return;
        }
        let moved = (read.state, read.reason) == (State::Held, Some(Reason::Moved));
        self.moved = if moved { self.moved + 1 } else { 0 };
        if self.moved < 3 || !unreleased.is_empty() {
            return;
        }
        let (_, color, _) = day.installed.clone().unwrap();
        let of = |record: &ShardRecord| day.color(record.owner) == color;
        let covered = (1..=day.cell.fixture.shards)
            .map(|number| day.cell.shard(number))
            .filter(of)
            .all(|record| day.ran[&record.shard.get()] == NEW);
        let colors: &[u16] = match (self.whole_again, covered, color) {
            (false, true, Color(1)) => &[0],
            (false, _, Color(0)) => &[0],
            _ => &[1, 0],
        };
        day.plan(NEW, colors, false);
        self.moved = 0;
        self.acts.push((at, "another release"));
    }
}

fn runs_of(reads: &[Read]) -> String {
    let mut runs: Vec<(String, usize)> = Vec::new();
    for read in reads {
        let name = match (read.state, read.reason) {
            (State::Admitting | State::Verifying, _) => "goes on".to_owned(),
            (state, Some(reason)) => format!("{state:?}/{reason:?}"),
            (state, None) => format!("{state:?}"),
        };
        match runs.last_mut() {
            Some((last, count)) if *last == name => *count += 1,
            _ => runs.push((name, 1)),
        }
    }
    let told: Vec<String> = runs
        .iter()
        .map(|(name, count)| format!("{name} x{count}"))
        .collect();
    match told.len() {
        0..=24 => told.join(", "),
        count => format!("{}, .. {} runs", told[..24].join(", "), count),
    }
}

#[derive(Debug, Default)]
struct Repair {
    served: BTreeMap<u32, usize>,
    stood: BTreeMap<u32, usize>,
}

impl Repair {
    fn read(&mut self, day: &Day, hit: &[u32], tick: usize) {
        let held = day.cell.snapshot().shards;
        let unserved = day.unserved();
        for &number in hit {
            if !unserved.contains(&number) {
                self.served.entry(number).or_insert(tick);
                if stands(&day.cell, &held[number as usize - 1]) {
                    self.stood.entry(number).or_insert(tick);
                }
            }
        }
    }

    fn told(&self, hit: &[u32], owned: &[u32]) -> String {
        let last = |of: &BTreeMap<u32, usize>, among: &[u32]| {
            let times: Vec<_> = among.iter().map(|number| of.get(number)).collect();
            match times.iter().any(Option::is_none) {
                true => "never".to_owned(),
                false => format!("{:?}", times.iter().flatten().max()),
            }
        };
        format!(
            "served {} stood {}",
            last(&self.served, owned),
            last(&self.stood, hit)
        )
    }
}

fn role_of(day: &Day, name: &str) -> Option<u64> {
    let gate = day.cell.zone.gate().unwrap();
    let action = gate.unreleased().next().copied();
    let (_, color, _) = day.installed.clone().unwrap();
    let hosts = 1..=day.cell.fixture.hosts;
    let records: Vec<ShardRecord> = (1..=day.cell.fixture.shards)
        .map(|number| day.cell.shard(number))
        .collect();
    let moved = |at: u64| {
        let owned = records.iter().filter(|record| record.owner == host(at));
        owned
            .filter(|record| day.ran[&record.shard.get()] == NEW)
            .count()
    };
    let flight = action.map(|action| action.host.get());
    let standby = action.and_then(|action| {
        let record = day.cell.shard(action.shard.0.get());
        record.standby.map(|standby| standby.get())
    });
    let own = |at: &u64| color_of(*at) == color && Some(*at) != flight;
    match name {
        "flight" => flight,
        "standby" => standby,
        "finished" => hosts.rev().find(|at| own(at) && moved(*at) == 4),
        "first" => hosts.clone().find(|at| own(at) && moved(*at) == 4),
        "waiting" => hosts.rev().find(|at| own(at) && moved(*at) == 0),
        "other" => hosts
            .rev()
            .find(|at| color_of(*at) != color && Some(*at) != standby),
        number => number.parse().ok(),
    }
}

fn hit_by(day: &Day, lost: u64) -> (Vec<u32>, Vec<u32>) {
    let shards = 1..=day.cell.fixture.shards;
    let owned = |number: &u32| day.cell.shard(*number).owner == host(lost);
    let owned: Vec<u32> = shards.clone().filter(owned).collect();
    let named = |number: &u32| day.cell.shard(*number).standby == Some(host(lost));
    let hit = shards.filter(|number| owned.contains(number) || named(number));
    (hit.collect(), owned)
}

fn lose(times: Times, hosts: u64, whole: usize, tenth: u64, place: &str, role: &str) {
    let mut day = standing_with(hosts, times);
    let at = (whole as u64 * tenth / 10) as usize;
    day.plan(NEW, &[1, 0], false);
    let wanted = match place {
        "admitted" => "admits",
        _ => "load",
    };
    let mut stop = |_: &mut Day, reads: &[Read]| {
        !(reads.len() > at && reads.last().unwrap().waits_for == wanted)
    };
    let (ended, mut reads) = follow(&mut day, most_ticks(), &mut stop);
    let Some(lost) = role_of(&day, role).filter(|_| !ended) else {
        println!("LOSS hosts {hosts} tenth {tenth} {place} role {role}: no such host");
        return;
    };
    let since = reads.len();
    let mut control = standing_with(hosts, times);
    let (hit, owned) = hit_by(&day, lost);
    let mut quiet = Repair::default();
    let mut left = false;
    let (same, _) = hit_by(&control, lost);
    control.cell.lose(lost);
    for tick in 1..=400 {
        control.tick();
        quiet.read(&control, &same, tick);
        control.replaces(host(lost), tick, &mut left);
        if quiet.stood.len() == same.len() {
            break;
        }
    }
    day.cell.lose(lost);
    let mut person = Person {
        acts_at_all: number_of("WAVE_PERSON", 1) == 1,
        whole_again: number_of("WAVE_WHOLE_AGAIN", 1) == 1,
        lost: host(lost),
        retired: false,
        moved: 0,
        acts: Vec::new(),
    };
    let mut repair = Repair::default();
    let tail = match person.acts_at_all {
        true => 3 * whole + 1_000,
        false => number_of("WAVE_TAIL", 300) as usize,
    };
    let from = reads.len();
    let mut after: Vec<Read> = Vec::new();
    let mut done = false;
    let mut each = |day: &mut Day, seen: &[Read]| {
        repair.read(day, &hit, seen.len());
        person.act(day, seen, 0);
        true
    };
    if day.cell.zone.gate().is_some() {
        (done, after) = follow(&mut day, tail, &mut each);
    }
    let mut tick = after.len();
    while repair.stood.len() < hit.len() && tick < 400 {
        day.tick();
        tick += 1;
        repair.read(&day, &hit, tick);
        day.replaces(host(lost), tick, &mut person.retired);
    }
    reads.extend(after.iter().cloned());
    let control_told = quiet.told(&same, &hit_by_owner(&control, &same, lost, &owned));
    println!(
        "LOSS hosts {hosts} tenth {tenth} {place} role {role} host {lost} owned {} hit {} | wave {} | \
         quiet {} | done {done} whole {whole} at {since} total {} restarts {} needless {} releases {} \
         acts {:?}",
        owned.len(),
        hit.len(),
        repair.told(&hit, &owned),
        control_told,
        reads.len(),
        day.restarts,
        day.needless,
        day.ids,
        person.acts,
    );
    println!("  RUNS {}", runs_of(&reads[from..]));
    let breaks = day.cell.breaks.len() + day.cell.fixture.world.breaks.len();
    println!(
        "  BREAKS {breaks} alone {}",
        after.iter().map(|read| read.alone).sum::<usize>()
    );
}

fn hit_by_owner(_: &Day, same: &[u32], _: u64, owned: &[u32]) -> Vec<u32> {
    same.iter()
        .copied()
        .filter(|number| owned.contains(number))
        .collect()
}

#[test]
fn outside_wave_loss() {
    let times = times_of_env();
    let roles = std::env::var("WAVE_ROLES").unwrap_or_else(|_| "flight".to_owned());
    let places = std::env::var("WAVE_PLACES").unwrap_or_else(|_| "admitted".to_owned());
    for hosts in numbers_of("WAVE_HOSTS", "8") {
        let mut day = standing_with(hosts, times);
        day.plan(NEW, &[1, 0], false);
        let (done, whole) = follow(&mut day, most_ticks(), &mut |_, _| true);
        assert!(done);
        let every: String = (1..=hosts)
            .map(|at| at.to_string())
            .collect::<Vec<_>>()
            .join(",");
        let roles = if roles == "each" { &every } else { &roles };
        for tenth in numbers_of("WAVE_TENTHS", "0,1,2,3,4,5,6,7,8,9") {
            for place in places.split(',') {
                for role in roles.split(',') {
                    lose(times, hosts, whole.len(), tenth, place, role);
                }
            }
        }
    }
}

fn left_under_a_hold(day: &mut Day) -> Option<usize> {
    day.listed_as(|listing| listing.zone_hold = true);
    let most = (day.times.progress_us / TICK) as usize + 1;
    (1..=most).find(|_| {
        day.tick();
        unreleased(day).is_empty()
    })
}

#[test]
fn outside_wave_rollback_sweep() {
    let times = times_of_env();
    for hosts in numbers_of("WAVE_HOSTS", "8") {
        let whole = whole_of(hosts, times);
        let mut stands = 0;
        let mut waits: Vec<usize> = Vec::new();
        for at in 0..whole - 1 {
            let mut day = standing_with(hosts, times);
            forward(&mut day, at, "any");
            match left_under_a_hold(&mut day) {
                Some(ticks) => waits.push(ticks),
                None => stands += 1,
            }
        }
        println!(
            "SWEEP hosts {hosts} cap {} ticks {} the hold leaves a restart unreleased at {stands}, drains at {} in at most {:?}",
            times.cap,
            whole - 1,
            waits.len(),
            waits.iter().max(),
        );
    }
}

const ONE_LIFE: Times = Times {
    life_us: 14_400 * S,
    progress_us: 900 * S,
    ..TIMES
};

fn drains(place: &str) {
    let mut day = standing_with(8, ONE_LIFE);
    let (ended, _) = forward(&mut day, 40, place);
    assert!(!ended);
    let ticks = left_under_a_hold(&mut day);
    assert!(
        ticks.is_some(),
        "a restart stands unreleased behind {} ticks of the hold, and its authorization has {} s left",
        ONE_LIFE.progress_us / TICK + 1,
        (day.until_us - day.cell.now_us) / S,
    );
}

#[test]
fn outside_a_wave_drains_under_a_hold_set_behind_an_admission() {
    drains("admits");
}

#[test]
fn outside_a_wave_drains_under_a_hold_set_behind_a_copy() {
    drains("load");
}

fn restarts_twice(role: &str) -> usize {
    let mut day = standing_with(16, ONE_LIFE);
    let (ended, _) = forward(&mut day, 100, "load");
    assert!(!ended);
    let lost = role_of(&day, role).unwrap();
    day.cell.lose(lost);
    let mut person = Person {
        acts_at_all: true,
        whole_again: true,
        lost: host(lost),
        retired: false,
        moved: 0,
        acts: Vec::new(),
    };
    let mut each = |day: &mut Day, seen: &[Read]| {
        person.act(day, seen, 0);
        true
    };
    let (done, _) = follow(&mut day, 2_000, &mut each);
    assert!(done);
    day.needless
}

#[test]
fn outside_a_host_lost_ahead_of_its_restarts_costs_the_wave_its_own_shards_alone() {
    let twice = restarts_twice("waiting");
    assert!(
        twice <= 8,
        "{twice} of 64 shards restart onto the build that they run"
    );
}

#[test]
fn outside_a_host_lost_behind_its_restarts_costs_the_wave_its_own_shards_alone() {
    let twice = restarts_twice("other");
    assert!(
        twice <= 8,
        "{twice} of 64 shards restart onto the build that they run"
    );
}

fn restarts_behind_a_takeover(retires: bool) -> usize {
    let mut day = standing_with(16, ONE_LIFE);
    let (ended, _) = forward(&mut day, 30, "load");
    assert!(!ended);
    let lost = role_of(&day, "other").unwrap();
    day.cell.lose(lost);
    let mut person = Person {
        acts_at_all: true,
        whole_again: true,
        lost: host(lost),
        retired: !retires,
        moved: 0,
        acts: Vec::new(),
    };
    let mut before = None;
    let mut each = |day: &mut Day, seen: &[Read]| {
        person.act(day, seen, 0);
        if before.is_none() && day.unserved().is_empty() {
            before = Some(day.restarts);
        }
        true
    };
    follow(&mut day, 400, &mut each);
    day.restarts - before.unwrap()
}

#[test]
fn outside_a_wave_goes_on_behind_the_takeover_of_a_lost_host_s_shards() {
    let restarts = restarts_behind_a_takeover(false);
    assert!(
        restarts > 0,
        "no restart in 336 ticks behind the last takeover"
    );
}

#[test]
fn outside_a_wave_goes_on_once_the_directory_reads_the_lost_host_retired() {
    let restarts = restarts_behind_a_takeover(true);
    assert!(restarts > 0, "no restart behind the last takeover");
}

#[test]
fn outside_wave_bare_rollback_sweep() {
    let times = times_of_env();
    for hosts in numbers_of("WAVE_HOSTS", "8") {
        let whole = whole_of(hosts, times);
        let mut refusals: Vec<usize> = Vec::new();
        for at in 0..whole - 1 {
            let mut day = standing_with(hosts, times);
            forward(&mut day, at, "any");
            let back = order_back(&mut day, &[1, 0], "no hold");
            assert!(back.accepted, "tick {at}");
            refusals.push(back.refused);
        }
        let busy = refusals.iter().filter(|&&refused| refused > 0).count();
        println!(
            "BARE hosts {hosts} cap {} ticks {} the first rollback reads busy at {busy}, refusals {:?}",
            times.cap,
            whole - 1,
            counted(refusals.iter().copied()),
        );
    }
}
