//! The comparison baseline reads every host on every tick.

use crate::failover::planned::{RequestKey, decode};
use crate::failover::reconcile::StandbyGate;
use crate::failover::records::{Host, Reach, VolumeId, VolumeState};
use crate::failover::report::{ExitOperation, VolumeEntry};
use crate::failover::rollout::{Command, Decision, Reason, State};
use crate::failover::sim::{host, instance, layout};
use crate::failover::zone_loop::directory::DirectoryState;
use crate::failover::zone_loop::evidence::{
    Instance, InstanceState, ListedVolumeState, StatusCheck, VolumeStatus,
};
use crate::failover::zone_loop::observe::{HostView, READS_EVERY_HOST};
use crate::storage::seeded::SplitMix64;
use crate::storage::store::{AT_ONCE, Key};

use super::actuate::{Cell, plant_stored, relist, shard};
use super::deploy::{deadline, gate_bounds};
use super::directory::{entry, host_key};
use super::observe::{condition, entry as volume_entry, error, id, reconciler, volume};
use super::world::{Event, UNITS};
use super::zone_size::{TICKS, Told, lose_host_1_of, standing, tick_once};

const RETIRED: u64 = 10_001;
const HOSTS: u64 = 48;

fn retire_rows(cell: &mut Cell, count: u64) {
    let mut listing = cell.fixture.listing.clone().unwrap();
    listing.version += 1;
    for number in RETIRED..RETIRED + count {
        let mut row = entry(number, (number % 4) as u32);
        row.state = DirectoryState::Retired;
        listing.hosts.push(row);
    }
    cell.fixture.listing = Some(listing);
}

fn displaced(at: usize) -> VolumeId {
    VolumeId::new(&format!("vol-7{at:05x}")).unwrap()
}

fn displace(cell: &mut Cell, count: usize, erring: bool) {
    let mut writer = reconciler(cell.store());
    let shards = cell.fixture.shards as usize;
    let kept = match erring {
        true => error(),
        false => condition(ListedVolumeState::Available, VolumeStatus::Ok),
    };
    for at in 0..count {
        let named = id((at % shards) as u32 + 1);
        let made = writer.provision(named, displaced(at), layout(), Reach::Shared);
        made.unwrap();
        plant_stored(cell.store(), displaced(at), |held| {
            held.state = VolumeState::Retired;
        });
        cell.fixture.world.volume(displaced(at), kept);
        cell.fixture
            .world
            .shape(displaced(at), UNITS, Some(layout()));
    }
}

fn retired_reads(surveys: &[Vec<Event>]) -> Vec<usize> {
    let retired = |event: &&Event| matches!(event, Event::Report(host) if host.get() >= RETIRED);
    let count = |survey: &Vec<Event>| survey.iter().filter(retired).count();
    surveys.iter().map(count).collect()
}

fn displaced_reads(surveys: &[Vec<Event>]) -> Vec<usize> {
    let displaced = |event: &&Event| matches!(event, Event::Read(Key::Volume(volume)) if volume.as_str().starts_with("vol-7"));
    let count = |survey: &Vec<Event>| survey.iter().filter(displaced).count();
    surveys.iter().map(count).collect()
}

fn lost_beside(retired: u64, cost_us: u64, started: bool) -> Told {
    let mut cell = standing(HOSTS);
    retire_rows(&mut cell, retired);
    match started {
        true => cell.restart(),
        false => (0..20).for_each(|_| drop(cell.tick())),
    }
    cell.fixture.world.report_us = cost_us;
    lose_host_1_of(cell, cost_us)
}

#[test]
fn a_lost_host_beside_retired_hosts_at_7_ms_is_taken_over_on_the_tick_of_a_zone_with_none() {
    let groups = |hosts: u64| hosts.div_ceil(AT_ONCE as u64);
    for (retired, started) in [(823, false), (4_048, false), (4_048, true)] {
        let beside = lost_beside(retired, 7_000, started);
        let alone = lost_beside(0, 7_000, started);
        let row = format!("{retired} retired, started at the loss: {started}");
        assert_eq!(alone.taken_over.len(), alone.lost_owners, "{row}");
        assert_eq!(beside.taken_over, alone.taken_over, "{row}");
        assert_eq!(beside.discards, 0, "{row}");
        let reads = retired_reads(&beside.surveys);
        let longer = |tick: usize| beside.lengths[tick] - alone.lengths[tick];
        let first = match started {
            true => (
                retired as usize,
                (groups(HOSTS + retired) - groups(HOSTS)) * 7_000,
            ),
            false => (0, 0),
        };
        assert_eq!((reads[0], longer(0)), first, "{row}: {reads:?}");
        let asked = reads.iter().take_while(|&&read| read == retired as usize);
        assert_eq!(asked.count(), if started { 3 } else { 0 }, "{row}");
        let last = reads.len() - 1;
        assert_eq!((reads[last], longer(last)), (0, 0), "{row}: {reads:?}");
    }
}

fn replaced_beside(volumes: usize, cost_us: u64) -> (Option<usize>, Vec<usize>) {
    let mut cell = standing(HOSTS);
    displace(&mut cell, volumes, true);
    (0..20).for_each(|_| drop(cell.tick()));
    let before = cell.shard(2);
    cell.fixture.world.volume(before.active, error());
    let mut told = Told::default();
    cell.fixture.world.cost_us.set(cost_us);
    let at = (1..=TICKS).find(|&tick| {
        tick_once(&mut cell, &mut told, tick, cost_us);
        cell.shard(2).generation > before.generation
    });
    cell.fixture.world.cost_us.set(0);
    (at, displaced_reads(&told.surveys))
}

#[test]
fn a_lost_volume_beside_1_500_retired_volumes_in_error_is_replaced_as_beside_none() {
    let (beside, reads) = replaced_beside(1_500, 5_000);
    let (alone, _) = replaced_beside(0, 5_000);
    assert!(alone.is_some());
    assert_eq!(beside, alone);
    assert_eq!(reads.iter().sum::<usize>(), 0, "{reads:?}");
}

#[test]
fn a_run_s_restart_read_reads_each_of_5_000_retired_volumes_once() {
    let mut cell = standing(HOSTS);
    displace(&mut cell, 5_000, false);
    cell.restart();
    cell.fixture.world.report_us = 5_000;
    let (beside, alone) = (lose_host_1_of(cell, 5_000), lost_beside(0, 5_000, true));
    assert_eq!(alone.taken_over.len(), alone.lost_owners);
    assert_eq!(beside.taken_over, alone.taken_over);
    let reads = displaced_reads(&beside.surveys);
    assert_eq!(reads.first(), Some(&5_000), "{reads:?}");
    assert_eq!(reads.iter().sum::<usize>(), 5_000, "{reads:?}");
}

#[test]
fn a_retired_volume_that_the_listing_left_out_on_the_tick_of_its_first_read_is_read_again_at_its_return()
 {
    let mut cell = Cell::new(4, 1);
    drop(cell.run_until(80, Cell::designated));
    displace(&mut cell, 1, false);
    cell.restart();
    let record = Key::Volume(displaced(0));
    cell.faults.borrow_mut().unread = Some(record);
    cell.tick();
    cell.faults.borrow_mut().unread = None;
    let listed = cell.fixture.world.volumes.clone();
    let rows = &mut cell.fixture.world.volumes;
    rows.retain(|row| row.volume != displaced(0));
    let ahead = cell.fixture.world.events().len();
    let (left_out, _) = cell.tick();
    let from = cell.fixture.world.events().len();
    cell.fixture.world.volumes = listed;
    let (returned, _) = cell.tick();
    let reads = |events: &[Event]| {
        let read = |event: &&Event| **event == Event::Read(record);
        events.iter().filter(read).count()
    };
    let events = cell.fixture.world.events();
    assert_eq!(
        (reads(&events[ahead..from]), reads(&events[from..])),
        (1, 1)
    );
    let answered =
        |survey: &crate::failover::zone_loop::plan::Survey| survey.observation().answered;
    assert!(answered(&left_out) && answered(&returned));
    cell.clean();
}

fn row(number: u64, state: InstanceState) -> Instance {
    Instance {
        instance: instance(number),
        state,
        system_check: StatusCheck::Ok,
        instance_check: StatusCheck::Ok,
    }
}

fn settled() -> (Cell, u64) {
    let mut cell = Cell::new(4, 1);
    drop(cell.run_until(80, Cell::designated));
    let record = cell.shard(1);
    let roles = [Some(record.owner), record.standby];
    let free = |number: &u64| !roles.contains(&Some(host(*number)));
    let spare = (1..=4).find(free).unwrap();
    cell.list(host(spare), DirectoryState::Retired);
    let listed = &mut cell.fixture.world.instances;
    listed.retain(|row| row.instance != instance(spare));
    cell.silent.push(spare);
    let absent = cell.bounds.config().absent_ticks as usize;
    (0..=absent).for_each(|_| drop(cell.tick()));
    (cell, spare)
}

fn read_over(cell: &mut Cell, spare: u64, ticks: usize) -> (usize, Option<usize>) {
    let from = cell.fixture.world.events().len();
    let mut entries = None;
    for _ in 0..ticks {
        let (survey, _) = cell.tick();
        let views = &survey.observation().zone.as_ref().unwrap().hosts;
        let view = views.iter().find(|view| view.entry.host == host(spare));
        let view = view.unwrap();
        assert!(view.answered);
        entries = view.report.as_ref().map(|report| report.entries.len());
    }
    let events = cell.fixture.world.events();
    let read = |event: &&Event| **event == Event::Report(host(spare));
    (events[from..].iter().filter(read).count(), entries)
}

fn shown_again(state: InstanceState, every: bool) -> [(usize, Option<usize>); 4] {
    READS_EVERY_HOST.set(every);
    let (mut cell, spare) = settled();
    let quiet = read_over(&mut cell, spare, 5);
    cell.fixture
        .publish(spare, &[volume_entry(volume(2).as_str(), 2, 1, 1)]);
    let unshown = read_over(&mut cell, spare, 3);
    cell.fixture.world.instances.push(row(spare, state));
    let shown = read_over(&mut cell, spare, 2);
    let after = read_over(&mut cell, spare, 5);
    READS_EVERY_HOST.set(false);
    cell.clean();
    [quiet, unshown, shown, after]
}

#[test]
fn a_settled_host_is_read_again_behind_the_listing_that_shows_its_instance_and_a_report_ahead_of_that_listing_waits_for_it()
 {
    let (held, named) = (Some(0), Some(1));
    let (running, ended) = (InstanceState::Running, InstanceState::Terminated);
    assert_eq!(
        shown_again(running, false),
        [(0, held), (0, held), (1, named), (5, named)]
    );
    assert_eq!(
        shown_again(ended, false),
        [(0, held), (0, held), (1, named), (0, named)]
    );
    assert_eq!(
        shown_again(running, true),
        [(5, held), (3, named), (2, named), (5, named)],
        "a loop that reads every host on each tick"
    );
}

#[test]
fn a_settled_host_s_new_report_key_starts_its_reads_again_until_a_read_under_that_key_answers() {
    let (mut cell, spare) = settled();
    assert_eq!(read_over(&mut cell, spare, 3), (0, Some(0)));
    cell.fixture.rotate(spare, &[0x5a; 32]);
    relist(&mut cell, |_| {});
    assert_eq!(read_over(&mut cell, spare, 3), (3, None));
    cell.fixture.publish(spare, &[]);
    assert_eq!(read_over(&mut cell, spare, 4), (1, Some(0)));
    cell.clean();
}

fn open(cell: &mut Cell, started_s: u32) {
    let gate = StandbyGate::qualified();
    let opened = (cell.zone).open_served(&gate, gate_bounds(), deadline(), started_s);
    assert_eq!(opened, Ok(()));
    let rebuilt = (cell.zone).rebuild_deploy(Vec::new(), Vec::new(), None, cell.now_us);
    assert_eq!(rebuilt, Some(Ok(())));
}

const WAITING: (State, Option<Reason>) = (State::Held, Some(Reason::Rebuilding));

fn lost_beside_a_source_that_never_answers(retired: u64, every: bool) -> Told {
    READS_EVERY_HOST.set(every);
    let mut cell = standing(HOSTS);
    retire_rows(&mut cell, retired);
    let unanswered = (RETIRED..RETIRED + retired).map(host);
    cell.fixture.world.faults.reports.extend(unanswered);
    cell.restart();
    open(&mut cell, 100);
    let told = lose_host_1_of(cell, 7_000);
    READS_EVERY_HOST.set(false);
    told
}

#[test]
fn beside_an_ended_retired_host_whose_source_never_answers_a_lost_host_is_taken_over_and_the_gate_stays_held()
 {
    let beside = lost_beside_a_source_that_never_answers(1, false);
    let alone = lost_beside_a_source_that_never_answers(0, false);
    assert_eq!(alone.taken_over.len(), alone.lost_owners);
    assert_eq!(beside.taken_over, alone.taken_over);
    let held = |told: &Told| {
        let waiting = told.gates.iter().filter(|gate| **gate == Some(WAITING));
        waiting.count()
    };
    assert_eq!(held(&beside), beside.gates.len());
    assert_ne!(alone.gates.last(), Some(&Some(WAITING)));
    let every = lost_beside_a_source_that_never_answers(1, true);
    assert_eq!(
        (every.taken_over.len(), held(&every)),
        (0, every.gates.len()),
        "a loop that reads every host on each tick"
    );
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum Life {
    Active,
    Runs,
    Stopped,
    Ended,
    Absent,
}

struct Seen {
    compared: [(&'static str, String); 9],
    reads: Vec<u64>,
    accepted: usize,
    sent: usize,
}

fn apart(new: &str, every: &str) -> String {
    let same = new.bytes().zip(every.bytes()).take_while(|(a, b)| a == b);
    let from = same.count().saturating_sub(80);
    let cut = |text: &str| text.chars().skip(from).take(240).collect::<String>();
    format!("at {from}: {} | {}", cut(new), cut(every))
}

fn unbooted(text: &str) -> String {
    const BOOT: &str = "seen: Some(([";
    let (mut kept, mut rest) = (String::new(), text);
    while let Some(at) = rest.find(BOOT) {
        let (ahead, boot) = rest.split_at(at + BOOT.len());
        kept.push_str(ahead);
        rest = &boot[boot.find(']').unwrap_or(0)..];
    }
    kept + rest
}

fn seen_on(cell: &mut Cell, named: Option<(u64, VolumeEntry)>) -> Seen {
    let from = cell.fixture.world.events().len();
    let survey = cell.survey_of(|number| match named {
        Some((host, entry)) if host == number => vec![entry],
        _ => Vec::new(),
    });
    let events = cell.fixture.world.events();
    let read = |event: &Event| match event {
        Event::Report(host) => Some(host.get()),
        _ => None,
    };
    let reads = events[from..].iter().filter_map(read).collect();
    let before = cell.fixture.world.requests.len();
    let outcomes = cell.try_actuate(&survey);
    let outcome = cell.zone.deployed().cloned().unwrap();
    let gate = unbooted(&format!("{:?}", cell.zone.gate().unwrap()));
    cell.after_actuate();
    let observation = survey.observation();
    let hosts: &[HostView] = &observation.zone.as_ref().unwrap().hosts;
    let view = |view: &HostView| {
        let report = view.report.as_ref();
        let report = report.map(|held| (held.sequence, &held.entries, held.host.instance));
        let read = (view.entry, view.verdict, view.answered, view.read, report);
        let times = (view.advanced_us, view.preceded_us, view.held_us);
        let gaps = (view.gap_us, view.over_us, view.unhealthy, view.down);
        format!("{:?}", (read, times, gaps, view.stated, view.last_stated))
    };
    let records = cell.snapshot();
    let accepts = |decision: &&Decision| matches!(decision, Decision::Accepted);
    let key = |to: &Host| RequestKey::derive(&host_key(to.get()));
    let mut sent = Vec::new();
    for (to, bytes) in &cell.fixture.world.requests[before..] {
        let request = decode(bytes, *to, &key(to)).unwrap();
        sent.push(format!("{:?}", request.request()));
    }
    let (refused, absent) = (&observation.refused, &observation.absent);
    Seen {
        compared: [
            ("complete", format!("{:?}", observation.complete)),
            ("refused", format!("{refused:?} {absent:?}")),
            (
                "views",
                format!("{:?}", hosts.iter().map(view).collect::<Vec<_>>()),
            ),
            ("status", format!("{:?}", survey.status())),
            ("acts", format!("{:?} {outcomes:?}", survey.plan().steps)),
            ("gate", unbooted(&format!("{outcome:?}"))),
            ("gate state", gate),
            (
                "records",
                format!("{:?} {:?}", records.shards, records.census),
            ),
            ("requests", format!("{sent:?}")),
        ],
        reads,
        accepted: outcome.decisions.iter().filter(accepts).count(),
        sent: sent.len(),
    }
}

const ZONE_HOSTS: u64 = 24;
const ZONE_SHARDS: u32 = 6;
const DRAWS: [&str; 12] = [
    "restart",
    "listing failed",
    "listing late",
    "source failed",
    "report key",
    "return",
    "terminated return",
    "handoff",
    "shard omitted",
    "removal",
    "transient name",
    "settled read spared",
];

fn turn(cell: &mut Cell, number: u64, from: Life, to: Life) {
    let silence = |cell: &mut Cell| {
        if !cell.silent.contains(&number) {
            cell.silent.push(number);
        }
    };
    let own = |row: &Instance| row.instance == instance(number);
    let listed = &mut cell.fixture.world.instances;
    match to {
        Life::Active => {}
        Life::Runs if from == Life::Active => cell.list(host(number), DirectoryState::Retired),
        Life::Runs => {
            listed.retain(|row| !own(row));
            listed.push(row(number, InstanceState::Running));
            cell.silent.retain(|&silent| silent != number);
        }
        Life::Stopped | Life::Ended => {
            let state = match to {
                Life::Stopped => InstanceState::Stopped,
                _ => InstanceState::Terminated,
            };
            listed.retain(|row| !own(row));
            listed.push(row(number, state));
            silence(cell);
        }
        Life::Absent => {
            listed.retain(|row| !own(row));
            silence(cell);
        }
    }
}

struct History {
    draws: SplitMix64,
    cells: [Cell; 2],
    started_s: u32,
    lives: Vec<Life>,
    rows: u64,
    drawn: [usize; DRAWS.len()],
    unreachable: Option<(u64, usize)>,
    omitted: Vec<u32>,
    handoffs: u8,
    unshown: Vec<u64>,
    accepted: usize,
    sent: usize,
}

impl History {
    fn new(seed: u64) -> Self {
        let mut draws = SplitMix64::new(seed);
        let cells = [
            Cell::new(ZONE_HOSTS, ZONE_SHARDS),
            Cell::new(ZONE_HOSTS, ZONE_SHARDS),
        ];
        let rows = [0, 20, 40][draws.below(3) as usize];
        let mut history = Self {
            draws,
            cells,
            started_s: 100,
            lives: vec![Life::Active; ZONE_HOSTS as usize],
            rows,
            drawn: [0; DRAWS.len()],
            unreachable: None,
            omitted: Vec::new(),
            handoffs: 0,
            unshown: Vec::new(),
            accepted: 0,
            sent: 0,
        };
        history.each(|cell| drop(cell.run_until(120, Cell::designated)));
        history.open();
        history.each(|cell| {
            retire_rows(cell, rows);
            for number in RETIRED..RETIRED + rows {
                cell.fixture.rekey(number, &host_key(number));
                cell.fixture.publish(number, &[]);
            }
        });
        history
    }

    fn each(&mut self, mut act: impl FnMut(&mut Cell)) {
        for (every, cell) in [false, true].into_iter().zip(&mut self.cells) {
            READS_EVERY_HOST.set(every);
            act(cell);
        }
        READS_EVERY_HOST.set(false);
    }

    fn open(&mut self) {
        self.started_s += 1;
        let started_s = self.started_s;
        self.each(|cell| open(cell, started_s));
    }

    fn count(&mut self, draw: &str) {
        let at = DRAWS.iter().position(|name| *name == draw).unwrap();
        self.drawn[at] += 1;
    }

    fn pick(&mut self, from: &[Life]) -> Option<u64> {
        let found: Vec<usize> = (0..self.lives.len())
            .filter(|&at| from.contains(&self.lives[at]))
            .collect();
        let at = *found.get(self.draws.below(found.len().max(1) as u64) as usize)?;
        Some(at as u64 + 1)
    }

    fn live(&mut self, from: &[Life], to: Life) -> Option<Life> {
        let number = self.pick(from)?;
        let was = self.lives[number as usize - 1];
        self.each(|cell| turn(cell, number, was, to));
        self.lives[number as usize - 1] = to;
        match (was, to) {
            (Life::Absent, Life::Runs) => self.unshown.push(number),
            (_, Life::Absent) => self.unshown.retain(|&unshown| unshown != number),
            _ => {}
        }
        if self.unshown.contains(&number) {
            self.each(|cell| cell.silent.retain(|&silent| silent != number));
            self.each(|cell| cell.silent.push(number));
        }
        let answers = !matches!(to, Life::Ended | Life::Absent);
        self.unreachable = (self.unreachable).filter(|&(failing, _)| answers || failing != number);
        Some(was)
    }

    fn listed_shard(&mut self) -> u32 {
        let listed: Vec<u32> = (1..=ZONE_SHARDS)
            .filter(|number| !self.omitted.contains(number))
            .collect();
        listed[self.draws.below(listed.len() as u64) as usize]
    }

    fn command(&mut self, command: Command) {
        self.each(|cell| _ = cell.zone.phased(command.clone()));
    }

    fn rekey(&mut self) {
        let number = match self.rows > 0 && self.draws.below(2) == 0 {
            true => RETIRED + self.draws.below(self.rows),
            false => 1 + self.draws.below(ZONE_HOSTS),
        };
        self.count("report key");
        let key = [0x40 + (self.drawn[4] % 0x80) as u8; 32];
        self.each(|cell| {
            cell.fixture.rotate(number, &key);
            relist(cell, |_| {});
            if number >= RETIRED {
                cell.fixture.publish(number, &[]);
            }
        });
    }
}

impl History {
    fn remove(&mut self) {
        if let Some(&number) = self.omitted.first() {
            let directory = self.cells[0].fixture.listing.as_ref().unwrap().version;
            let shard = shard(number);
            self.command(Command::Removed { shard, directory });
            self.count("removal");
        }
    }

    fn change(&mut self, tick: usize) -> (bool, bool, Option<(u64, VolumeEntry)>) {
        let event = self.draws.below(20);
        let (mut failed, mut late, mut named) = (false, false, None);
        let active = (self.lives.iter()).filter(|life| **life == Life::Active);
        let active = active.count();
        match event {
            0 | 1 if active > 8 => drop(self.live(&[Life::Active], Life::Runs)),
            2 => drop(self.live(&[Life::Runs, Life::Stopped], Life::Ended)),
            3 => drop(self.live(&[Life::Runs], Life::Stopped)),
            4 => drop(self.live(&[Life::Runs, Life::Stopped, Life::Ended], Life::Absent)),
            5 => {
                if self.live(&[Life::Stopped, Life::Absent], Life::Runs) == Some(Life::Absent) {
                    self.count("return");
                }
            }
            6 => {
                self.each(Cell::restart);
                self.open();
                self.count("restart");
            }
            7 => {
                failed = true;
                self.count("listing failed");
            }
            8 => {
                late = true;
                self.count("listing late");
            }
            9 if self.unreachable.is_none() => {
                if let Some(number) = self.pick(&[Life::Active, Life::Runs, Life::Stopped]) {
                    let until = tick + self.draws.below(4) as usize;
                    self.unreachable = Some((number, until));
                    self.count("source failed");
                }
            }
            10 => self.rekey(),
            11 => {
                if self.live(&[Life::Absent], Life::Ended).is_some() {
                    self.count("terminated return");
                }
            }
            12 if self.handoffs < 250 => {
                let listed = self.listed_shard();
                let record = self.cells[0].shard(listed);
                self.handoffs += 1;
                self.command(Command::Handoff {
                    id: ExitOperation::new([self.handoffs; 16]).unwrap(),
                    shard: record.shard,
                    generation: record.generation,
                    attempts: record.attempts,
                });
                self.count("handoff");
            }
            13 if self.omitted.len() < 2 => {
                let number = self.listed_shard();
                let omit = |cell: &mut Cell| {
                    relist(cell, |shards| {
                        shards.retain(|entry| entry.shard.get() != number);
                    });
                    cell.fixture.gone.insert(number);
                };
                self.each(omit);
                self.omitted.push(number);
                self.count("shard omitted");
            }
            14 | 16 => self.remove(),
            15 => {
                let runs = self.pick(&[Life::Runs]);
                let shown = runs.filter(|number| !self.unshown.contains(number));
                if let Some((number, &of)) = shown.zip(self.omitted.first()) {
                    let record = self.cells[0].shard(of);
                    let (generation, attempts) = (record.generation.get(), record.attempts);
                    let entry = volume_entry(record.active.as_str(), of, generation, attempts);
                    named = Some((number, entry));
                    self.count("transient name");
                }
            }
            _ => {}
        }
        (failed, late, named)
    }

    fn tick(&mut self, tick: usize) -> Vec<String> {
        let (failed, late, named) = self.change(tick);
        self.unreachable = self.unreachable.filter(|&(_, until)| tick <= until);
        let unreachable = self.unreachable.map(|(number, _)| host(number));
        self.each(|cell| {
            let faults = &mut cell.fixture.world.faults;
            (faults.instances, faults.late.0) = (failed, late);
            faults.reports = unreachable.into_iter().collect();
        });
        let [new, every] = &mut self.cells;
        let new = seen_on(new, named);
        READS_EVERY_HOST.set(true);
        let every = seen_on(every, named);
        READS_EVERY_HOST.set(false);
        let mut found = Vec::new();
        for ((name, new), (_, every)) in new.compared.iter().zip(&every.compared) {
            if new != every {
                found.push(format!("{name} {}", apart(new, every)));
            }
        }
        for (at, life) in self.lives.iter().enumerate() {
            let number = at as u64 + 1;
            let writes = matches!(life, Life::Active | Life::Runs | Life::Stopped);
            if writes && !self.unshown.contains(&number) && !new.reads.contains(&number) {
                found.push(format!("host {number} can write and is not read"));
            }
        }
        if !failed {
            for number in std::mem::take(&mut self.unshown) {
                if self.lives[number as usize - 1] == Life::Runs {
                    self.each(|cell| cell.silent.retain(|&silent| silent != number));
                }
            }
        }
        self.drawn[DRAWS.len() - 1] += every.reads.len() - new.reads.len();
        self.accepted += every.accepted;
        self.sent += every.sent;
        found
    }
}

#[test]
fn drawn_histories_read_plan_and_send_as_under_a_loop_that_reads_every_host_on_each_tick() {
    let (mut accepted, mut sent, mut drawn) = (0, 0, [0; DRAWS.len()]);
    let mut apart = Vec::new();
    for seed in 1..=40 {
        let mut history = History::new(seed);
        for tick in 0..160 {
            let differs = history.tick(tick);
            if !differs.is_empty() {
                apart.push(format!("seed {seed}, tick {tick}: {differs:?}"));
                break;
            }
        }
        accepted += history.accepted;
        sent += history.sent;
        for (sum, count) in drawn.iter_mut().zip(history.drawn) {
            *sum += count;
        }
        history.each(|cell| cell.clean());
    }
    assert_eq!(apart, [] as [String; 0]);
    let counted = [
        298, 303, 307, 288, 324, 108, 163, 306, 79, 558, 244, 128_237,
    ];
    assert_eq!((accepted, sent, drawn), (248, 617, counted));
}
