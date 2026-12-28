//! These tests count retired-host report reads and retired-volume record reads per tick.

use std::collections::{BTreeMap, BTreeSet};

use crate::failover::reconcile::StandbyGate;
use crate::failover::records::{Host, Reach, VolumeId, VolumeState};
use crate::failover::report::{ExitOperation, VolumeEntry};
use crate::failover::rollout::{Command, Decision, Reason, State};
use crate::failover::sim::{host, instance, layout};
use crate::failover::zone_loop::directory::DirectoryState;
use crate::failover::zone_loop::evidence::{
    Ending, Instance, InstanceState, ListedVolumeState, StatusCheck, VolumeStatus,
};
use crate::failover::zone_loop::observe::{HostView, READS_EVERY_HOST, RESENDS_A_TICK, Settled};
use crate::storage::seeded::SplitMix64;
use crate::storage::store::Key;

use super::actuate::{Cell, plant_stored, relist, shard};
use super::deploy::{deadline, gate_bounds};
use super::directory::{entry, host_key};
use super::observe::{condition, entry as volume_entry, error, id, reconciler, volume};
use super::world::{Event, UNITS};
use super::zone_size::{TICKS, Told, lose_host_1_of, standing, tick_once};

const RETIRED: u64 = 10_001;
const HOSTS: u64 = 48;
const OWED: usize = RESENDS_A_TICK as usize;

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
fn a_lost_host_beside_823_retired_hosts_is_taken_over_as_beside_none() {
    let (beside, alone) = (lost_beside(823, 7_000, false), lost_beside(0, 7_000, false));
    assert_eq!(alone.taken_over.len(), alone.lost_owners);
    assert_eq!(beside.taken_over, alone.taken_over);
    assert_eq!(beside.discards, 0);
    let reads = retired_reads(&beside.surveys);
    assert!(reads.iter().all(|&read| read <= OWED), "{reads:?}");
    assert_eq!(reads.last(), Some(&0), "{reads:?}");
}

#[test]
fn a_loop_started_at_the_loss_beside_4_048_retired_hosts_takes_over_as_beside_none() {
    let (beside, alone) = (lost_beside(4_048, 7_000, true), lost_beside(0, 7_000, true));
    assert_eq!(alone.taken_over.len(), alone.lost_owners);
    assert_eq!(beside.taken_over, alone.taken_over);
    assert_eq!(beside.discards, 0);
    let reads = retired_reads(&beside.surveys);
    assert!(reads.iter().all(|&read| read <= OWED), "{reads:?}");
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

fn report_reads(cell: &Cell, from: usize, number: u64) -> usize {
    let events = cell.fixture.world.events();
    let read = |event: &&Event| **event == Event::Report(host(number));
    events[from..].iter().filter(read).count()
}

#[test]
fn a_retired_host_whose_instance_a_listing_shows_again_is_read_again() {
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
    let from = cell.fixture.world.events().len();
    (0..5).for_each(|_| drop(cell.tick()));
    assert_eq!(report_reads(&cell, from, spare), 0);

    cell.fixture
        .publish(spare, &[volume_entry(volume(2).as_str(), 2, 1, 1)]);
    cell.fixture.world.instances.push(Instance {
        instance: instance(spare),
        state: InstanceState::Running,
        system_check: StatusCheck::Ok,
        instance_check: StatusCheck::Ok,
    });
    cell.tick();
    let from = cell.fixture.world.events().len();
    let (survey, _) = cell.tick();
    assert_eq!(report_reads(&cell, from, spare), 1);
    let views = &survey.observation().zone.as_ref().unwrap().hosts;
    let view = views.iter().find(|view| view.entry.host == host(spare));
    let view = view.unwrap();
    let entries = view.report.as_ref().map(|report| report.entries.len());
    assert_eq!((entries, view.read, view.answered), (Some(1), true, true));
    let from = cell.fixture.world.events().len();
    cell.tick();
    assert_eq!(report_reads(&cell, from, spare), 1);
    cell.clean();
}

#[test]
fn a_host_settled_by_its_absence_is_read_again_at_a_terminated_row_and_no_more_while_the_row_stands()
 {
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
    let from = cell.fixture.world.events().len();
    (0..5).for_each(|_| drop(cell.tick()));
    assert_eq!(report_reads(&cell, from, spare), 0);

    cell.fixture
        .publish(spare, &[volume_entry(volume(2).as_str(), 2, 1, 1)]);
    cell.fixture.world.instances.push(Instance {
        instance: instance(spare),
        state: InstanceState::Terminated,
        system_check: StatusCheck::Ok,
        instance_check: StatusCheck::Ok,
    });
    cell.tick();
    let from = cell.fixture.world.events().len();
    let (survey, _) = cell.tick();
    assert_eq!(report_reads(&cell, from, spare), 1);
    let views = &survey.observation().zone.as_ref().unwrap().hosts;
    let view = views.iter().find(|view| view.entry.host == host(spare));
    let view = view.unwrap();
    let entries = view.report.as_ref().map(|report| report.entries.len());
    assert_eq!((entries, view.read, view.answered), (Some(1), true, true));
    let from = cell.fixture.world.events().len();
    (0..5).for_each(|_| drop(cell.tick()));
    assert_eq!(report_reads(&cell, from, spare), 0);
    cell.clean();
}

fn open(cell: &mut Cell, started_s: u32) {
    let gate = StandbyGate::qualified();
    let opened = (cell.zone).open_served(&gate, gate_bounds(), deadline(), started_s);
    assert_eq!(opened, Ok(()));
    let rebuilt = (cell.zone).rebuild_deploy(Vec::new(), Vec::new(), None, cell.now_us);
    assert_eq!(rebuilt, Some(Ok(())));
}

fn gate_after_a_tick(cell: &mut Cell) -> (State, Option<Reason>) {
    cell.tick();
    let outcome = cell.zone.deployed().unwrap();
    (outcome.state, outcome.reason)
}

const WAITING: (State, Option<Reason>) = (State::Held, Some(Reason::Rebuilding));

#[test]
fn the_gate_stays_held_for_a_retired_host_whose_source_fails_ahead_of_its_first_turn_and_opens_at_its_answer()
 {
    let mut cell = Cell::new(4, 1);
    drop(cell.run_until(80, Cell::designated));
    open(&mut cell, 100);
    let idle = gate_after_a_tick(&mut cell);
    assert_ne!(idle.0, State::Held);
    retire_rows(&mut cell, OWED as u64 + 1);
    let last = host(RETIRED + OWED as u64);
    cell.fixture.world.faults.reports.insert(last);
    for tick in 0..12 {
        assert_eq!(gate_after_a_tick(&mut cell), WAITING, "tick {tick}");
    }
    assert_eq!(cell.zone.reports_owed, 1);
    cell.fixture.world.faults.reports.clear();
    assert_eq!(gate_after_a_tick(&mut cell), idle);
    cell.clean();
}

fn lost_beside_a_source_that_never_answers(retired: u64) -> Told {
    let mut cell = standing(HOSTS);
    retire_rows(&mut cell, retired);
    let unanswered = (RETIRED..RETIRED + retired).map(host);
    cell.fixture.world.faults.reports.extend(unanswered);
    cell.restart();
    open(&mut cell, 100);
    lose_host_1_of(cell, 7_000)
}

#[test]
fn a_lost_host_beside_an_ended_retired_host_whose_source_never_answers_is_taken_over_as_beside_none()
 {
    let beside = lost_beside_a_source_that_never_answers(1);
    let alone = lost_beside_a_source_that_never_answers(0);
    assert_eq!(alone.taken_over.len(), alone.lost_owners);
    assert_eq!(beside.taken_over, alone.taken_over);
}

#[test]
fn the_gate_stays_held_through_the_run_that_recovers_beside_a_source_that_never_answers() {
    let beside = lost_beside_a_source_that_never_answers(1);
    let alone = lost_beside_a_source_that_never_answers(0);
    assert_eq!(beside.taken_over.len(), beside.lost_owners);
    let held = |told: &Told| {
        let waiting = told.gates.iter().filter(|gate| **gate == Some(WAITING));
        waiting.count()
    };
    assert_eq!(held(&beside), beside.gates.len());
    assert!(held(&alone) < alone.gates.len());
    assert_ne!(alone.gates.last(), Some(&Some(WAITING)));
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
    compared: [(&'static str, String); 8],
    views: String,
    inventory: String,
    reads: BTreeSet<u64>,
    acted: bool,
    accepted: bool,
    waiting: bool,
}

fn apart(new: &str, every: &str) -> String {
    let same = new.bytes().zip(every.bytes()).take_while(|(a, b)| a == b);
    let from = same.count().saturating_sub(80);
    let cut = |text: &str| text.chars().skip(from).take(240).collect::<String>();
    format!("at {from}: {} | {}", cut(new), cut(every))
}

impl Seen {
    fn differs(&self, every: &Self, views: bool) -> Vec<String> {
        let mut found = Vec::new();
        for ((name, new), (_, other)) in self.compared.iter().zip(&every.compared) {
            if new != other {
                found.push(format!("{name} {}", apart(new, other)));
            }
        }
        if views && self.views != every.views {
            found.push(format!("views {}", apart(&self.views, &every.views)));
        }
        found
    }
}

struct Pair {
    cells: [Cell; 2],
    started_s: u32,
}

impl Pair {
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

    fn tick(&mut self, named: Option<(u64, VolumeEntry)>) -> [Seen; 2] {
        let [new, every] = &mut self.cells;
        let candidate = seen_on(new, None, named);
        READS_EVERY_HOST.set(true);
        let other = seen_on(every, Some(new.zone.reports_owed), named);
        READS_EVERY_HOST.set(false);
        [candidate, other]
    }
}

fn seen_on(cell: &mut Cell, held: Option<usize>, named: Option<(u64, VolumeEntry)>) -> Seen {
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
    if let Some(owed) = held {
        cell.zone.reports_owed = owed;
    }
    let before = cell.fixture.world.requests.len();
    let outcomes = cell.try_actuate(&survey);
    let outcome = cell.zone.deployed().cloned().unwrap();
    let gate = cell.zone.gate().unwrap();
    let kept: Vec<_> = gate.kept().collect();
    let kept = format!("{kept:?} {:?}", gate.members());
    cell.after_actuate();
    let zone = survey.observation().zone.as_ref().unwrap();
    let retired = |view: &&HostView| view.entry.state == DirectoryState::Retired;
    let sequence = |view: &HostView| view.report.as_ref().map(|report| report.sequence);
    let view = |view: &HostView| {
        let read = (view.answered, view.read, sequence(view));
        (view.entry.host, read, view.last_stated, view.down)
    };
    let verdicts: Vec<_> = (zone.hosts.iter())
        .map(|view| (view.entry.host, view.verdict))
        .collect();
    let views: Vec<_> = zone.hosts.iter().filter(retired).map(view).collect();
    let inventory: Vec<_> = (zone.hosts.iter().filter(retired))
        .map(|view| (view.entry.host, sequence(view)))
        .collect();
    let rows: Vec<_> = (survey.status().shards.iter())
        .map(|row| (row.shard, row.state, row.blocker))
        .collect();
    let records = cell.snapshot();
    let accepts = |decision: &Decision| matches!(decision, Decision::Accepted);
    let accepted = outcome.decisions.iter().any(accepts);
    let decided = |decision: &Decision| match decision {
        Decision::Admitted(action) => format!("{:?}", (action.id, action.host, action.shard)),
        decision => format!("{decision:?}"),
    };
    let decided: Vec<String> = outcome.decisions.iter().map(decided).collect();
    let admitted: Vec<_> = outcome.admitted.iter().map(|action| action.id).collect();
    let gate = (outcome.state, outcome.reason, decided, admitted);
    let sent: Vec<Host> = (cell.fixture.world.requests.iter())
        .map(|(to, _)| *to)
        .collect();
    Seen {
        compared: [
            ("holds", format!("{:?}", survey.status().holds)),
            ("verdicts", format!("{verdicts:?}")),
            ("rows", format!("{rows:?}")),
            ("gate", format!("{gate:?}")),
            ("kept", kept),
            ("acts", format!("{:?} {outcomes:?}", survey.plan().steps)),
            (
                "records",
                format!("{:?} {:?}", records.shards, records.census),
            ),
            ("requests", format!("{sent:?}")),
        ],
        views: format!("{views:?}"),
        inventory: format!("{inventory:?}"),
        reads,
        acted: accepted || !outcome.admitted.is_empty() || sent.len() > before,
        accepted,
        waiting: (outcome.state, outcome.reason) == WAITING,
    }
}

const ZONE_HOSTS: u64 = 24;
const ZONE_SHARDS: u32 = 6;
const DRAWS: [&str; 11] = [
    "restart",
    "listing failed",
    "listing late",
    "source failed",
    "report key",
    "terminated return",
    "handoff",
    "shard omitted",
    "removal",
    "removal accepted",
    "transient name",
];

fn turn(cell: &mut Cell, number: u64, from: Life, to: Life) {
    let row = |state: InstanceState| Instance {
        instance: instance(number),
        state,
        system_check: StatusCheck::Ok,
        instance_check: StatusCheck::Ok,
    };
    let silence = |cell: &mut Cell| {
        if !cell.silent.contains(&number) {
            cell.silent.push(number);
        }
    };
    let own = |row: &Instance| row.instance == instance(number);
    match to {
        Life::Active => {}
        Life::Runs if from == Life::Active => cell.list(host(number), DirectoryState::Retired),
        Life::Runs => {
            let listed = &mut cell.fixture.world.instances;
            listed.retain(|row| !own(row));
            listed.push(row(InstanceState::Running));
            cell.silent.retain(|&silent| silent != number);
        }
        Life::Stopped | Life::Ended => {
            let state = match to {
                Life::Stopped => InstanceState::Stopped,
                _ => InstanceState::Terminated,
            };
            let listed = &mut cell.fixture.world.instances;
            listed.retain(|row| !own(row));
            listed.push(row(state));
            silence(cell);
        }
        Life::Absent => {
            cell.fixture.world.instances.retain(|row| !own(row));
            silence(cell);
        }
    }
}

struct History {
    draws: SplitMix64,
    pair: Pair,
    lives: Vec<Life>,
    rows: u64,
    drawn: [usize; DRAWS.len()],
    started: usize,
    unreachable: Option<(Host, usize, usize)>,
    omitted: Vec<u32>,
    handoffs: u8,
    shown: BTreeSet<u64>,
    returned: BTreeMap<u64, Option<usize>>,
    owed: usize,
    unread: bool,
}

impl History {
    fn new(seed: u64) -> Self {
        let mut draws = SplitMix64::new(seed);
        let cells = [
            Cell::new(ZONE_HOSTS, ZONE_SHARDS),
            Cell::new(ZONE_HOSTS, ZONE_SHARDS),
        ];
        let mut pair = Pair {
            cells,
            started_s: 100,
        };
        pair.each(|cell| drop(cell.run_until(120, Cell::designated)));
        pair.open();
        let rows = [0, 20, 40][draws.below(3) as usize];
        pair.each(|cell| {
            retire_rows(cell, rows);
            for number in RETIRED..RETIRED + rows {
                cell.fixture.rekey(number, &host_key(number));
                cell.fixture.publish(number, &[]);
            }
        });
        Self {
            draws,
            pair,
            lives: vec![Life::Active; ZONE_HOSTS as usize],
            rows,
            drawn: [0; DRAWS.len()],
            started: 0,
            unreachable: None,
            omitted: Vec::new(),
            handoffs: 0,
            shown: BTreeSet::new(),
            returned: BTreeMap::new(),
            owed: 0,
            unread: false,
        }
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

    fn live(&mut self, from: &[Life], to: Life) -> Option<u64> {
        let number = self.pick(from)?;
        let was = self.lives[number as usize - 1];
        let absent = Some(&(Settled::Unpublished, Ending::Absent));
        let held = Some(&(Settled::Held, Ending::Absent));
        let settled = self.pair.cells[0].zone.settled.get(&host(number));
        if was == Life::Absent && (settled == absent || settled == held) {
            self.returned.insert(number, None);
        }
        if to == Life::Absent {
            self.returned.remove(&number);
        }
        if matches!(to, Life::Ended | Life::Absent) {
            self.shown.remove(&number);
        }
        self.pair.each(|cell| turn(cell, number, was, to));
        self.lives[number as usize - 1] = to;
        Some(number)
    }

    fn restart(&mut self, tick: usize) {
        self.pair.each(Cell::restart);
        self.pair.open();
        self.started = tick;
        self.shown.clear();
        self.returned.clear();
        self.count("restart");
        let last = RETIRED + self.rows.saturating_sub(1);
        if self.rows > 0 && self.draws.below(2) == 0 {
            self.unreachable = Some((host(last), tick + 1, tick + 12));
            self.count("source failed");
        }
    }
}

impl History {
    fn listed_shard(&mut self) -> u32 {
        let listed: Vec<u32> = (1..=ZONE_SHARDS)
            .filter(|number| !self.omitted.contains(number))
            .collect();
        listed[self.draws.below(listed.len() as u64) as usize]
    }

    fn command(&mut self, command: Command) {
        self.pair.each(|cell| _ = cell.zone.phased(command.clone()));
    }

    fn remove(&mut self) {
        if let Some(&number) = self.omitted.first() {
            let directory = self.pair.cells[0].fixture.listing.as_ref().unwrap().version;
            let shard = shard(number);
            self.command(Command::Removed { shard, directory });
            self.count("removal");
        }
    }

    fn change(&mut self, tick: usize) -> (bool, bool, Option<(u64, VolumeEntry)>) {
        let settling = tick < self.started + 2;
        let event = self.draws.below(20);
        let (mut failed, mut late, mut named) = (false, false, None);
        let active = (self.lives.iter()).filter(|life| **life == Life::Active);
        let active = active.count();
        match event {
            0 | 1 if active > 8 => drop(self.live(&[Life::Active], Life::Runs)),
            2 => drop(self.live(&[Life::Runs, Life::Stopped], Life::Ended)),
            3 => drop(self.live(&[Life::Runs], Life::Stopped)),
            4 => drop(self.live(&[Life::Runs, Life::Stopped, Life::Ended], Life::Absent)),
            5 => drop(self.live(&[Life::Stopped, Life::Absent], Life::Runs)),
            6 => self.restart(tick),
            7 if !settling => {
                failed = true;
                self.count("listing failed");
            }
            8 if !settling => {
                late = true;
                self.count("listing late");
            }
            9 if self.unreachable.is_none() => {
                let number = match self.rows > 0 && self.draws.below(2) == 0 {
                    true => RETIRED + self.draws.below(self.rows),
                    false => 1 + self.draws.below(ZONE_HOSTS),
                };
                if !self.pair.cells[0].zone.settled.contains_key(&host(number)) {
                    let until = tick + self.draws.below(4) as usize;
                    self.unreachable = Some((host(number), tick, until));
                    self.count("source failed");
                }
            }
            10 => {
                if let Some(number) = self.pick(&[Life::Active, Life::Runs]) {
                    self.count("report key");
                    let key = [0x40 + (self.drawn[4] % 0x80) as u8; 32];
                    self.pair.each(|cell| {
                        cell.fixture.rotate(number, &key);
                        relist(cell, |_| {});
                    });
                }
            }
            11 => {
                if self.live(&[Life::Absent], Life::Ended).is_some() {
                    self.count("terminated return");
                }
            }
            12 if self.handoffs < 250 => {
                let listed = self.listed_shard();
                let record = self.pair.cells[0].shard(listed);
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
                self.pair.each(omit);
                self.omitted.push(number);
                self.count("shard omitted");
            }
            14 => self.remove(),
            15 => {
                let runs = self.pick(&[Life::Runs]);
                if let Some((number, &of)) = runs.zip(self.omitted.get(1)) {
                    let record = self.pair.cells[0].shard(of);
                    let (generation, attempts) = (record.generation.get(), record.attempts);
                    let entry = volume_entry(record.active.as_str(), of, generation, attempts);
                    named = Some((number, entry));
                    self.count("transient name");
                }
            }
            _ => {}
        }
        if event != 14 && (self.owed > 0 || self.unread) && self.draws.below(3) == 0 {
            self.remove();
        }
        (failed, late, named)
    }

    fn tick(&mut self, tick: usize) -> (bool, Vec<String>) {
        let (failed, late, named) = self.change(tick);
        self.unreachable = self.unreachable.filter(|&(.., until)| tick <= until);
        let begun = self.unreachable.filter(|&(_, from, _)| from <= tick);
        let unreachable = begun.map(|(host, ..)| host);
        self.pair.each(|cell| {
            let faults = &mut cell.fixture.world.faults;
            (faults.instances, faults.late.0) = (failed, late);
            faults.reports = unreachable.into_iter().collect();
        });
        let writes = |number: &&u64| {
            let life = self.lives[**number as usize - 1];
            matches!(life, Life::Runs | Life::Stopped)
        };
        let running: Vec<u64> = self.shown.iter().filter(writes).copied().collect();
        let [new, every] = self.pair.tick(named);
        let mut found = Vec::new();
        for number in running {
            if !new.reads.contains(&number) {
                found.push(format!("host {number} runs and is read on no turn"));
            }
        }
        if !failed {
            for (at, life) in self.lives.iter().enumerate() {
                if matches!(life, Life::Runs | Life::Stopped) {
                    self.shown.insert(at as u64 + 1);
                }
            }
            for seen in self.returned.values_mut() {
                seen.get_or_insert(tick);
            }
        }
        let unread = |number: &u64, seen: &mut Option<usize>| {
            !seen.is_some_and(|seen| tick > seen && new.reads.contains(number))
        };
        self.returned.retain(unread);
        let overdue =
            |(_, seen): &(&u64, &Option<usize>)| seen.is_some_and(|seen| tick >= seen + 6);
        let overdue: Vec<_> = self.returned.iter().filter(overdue).collect();
        if !overdue.is_empty() {
            found.push(format!("a listed row and no read behind it: {overdue:?}"));
        }
        self.unread = new.inventory != every.inventory;
        if self.unread && new.acted {
            found.push("the gate acts on an unread report".to_string());
        }
        if new.accepted {
            self.count("removal accepted");
        }
        if new.waiting && new.accepted {
            found.push("the gate accepts a removal while it waits".to_string());
        }
        self.owed = self.pair.cells[0].zone.reports_owed;
        found.extend(new.differs(&every, self.owed == 0));
        (self.owed > 0, found)
    }
}

#[test]
fn drawn_histories_plan_and_send_as_under_a_loop_that_reads_every_host_on_each_tick() {
    let (mut owed, mut drawn) = (0, [0; DRAWS.len()]);
    let mut apart = Vec::new();
    for seed in 1..=40 {
        let mut history = History::new(seed);
        for tick in 0..160 {
            let (owing, differs) = history.tick(tick);
            if !differs.is_empty() {
                let started = history.started;
                apart.push(format!(
                    "seed {seed}, tick {tick}, started {started}, owed {owing}: {differs:?}"
                ));
                break;
            }
            owed += usize::from(owing);
        }
        for (sum, count) in drawn.iter_mut().zip(history.drawn) {
            *sum += count;
        }
    }
    assert_eq!(apart, [] as [String; 0]);
    let counted = [329, 296, 318, 236, 319, 159, 328, 80, 702, 239, 208];
    assert_eq!((owed, drawn), (1_685, counted));
}
