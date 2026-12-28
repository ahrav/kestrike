//! These tests count retired-host report reads and retired-volume record reads per tick.

use crate::failover::reconcile::StandbyGate;
use crate::failover::records::{Reach, VolumeId, VolumeState};
use crate::failover::sim::{host, instance, layout};
use crate::failover::zone_loop::directory::DirectoryState;
use crate::failover::zone_loop::evidence::{
    Instance, InstanceState, ListedVolumeState, StatusCheck, VolumeStatus,
};
use crate::failover::zone_loop::observe::{HostView, READS_EVERY_HOST, RESENDS_A_TICK};
use crate::storage::seeded::SplitMix64;
use crate::storage::store::Key;

use super::actuate::{Cell, plant_stored};
use super::deploy::{deadline, gate_bounds};
use super::directory::entry;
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

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum Life {
    Active,
    Runs,
    Stopped,
    Ended,
    Absent,
}

#[derive(Debug, PartialEq, Eq)]
struct Seen {
    verdicts: String,
    views: String,
    rows: String,
    gate: String,
    acts: String,
    records: String,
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
        self.each(|cell| {
            let gate = StandbyGate::qualified();
            let opened = (cell.zone).open_served(&gate, gate_bounds(), deadline(), started_s);
            assert_eq!(opened, Ok(()));
            let rebuilt = (cell.zone).rebuild_deploy(Vec::new(), Vec::new(), None, cell.now_us);
            assert_eq!(rebuilt, Some(Ok(())));
        });
    }

    fn tick(&mut self) -> ([Seen; 2], usize) {
        let mut seen = Vec::new();
        self.each(|cell| seen.push(seen_on(cell)));
        let owed = self.cells[0].zone.reports_owed;
        assert_eq!(self.cells[1].zone.reports_owed, 0);
        let [new, every] = <[Seen; 2]>::try_from(seen).unwrap();
        ([new, every], owed)
    }
}

fn seen_on(cell: &mut Cell) -> Seen {
    let survey = cell.survey();
    let answers = cell.zone.gate_answers(&survey, cell.now_us);
    let gate = format!(
        "{:?}",
        answers.map(|[(outcome, sends, _), _]| (outcome, sends))
    );
    let outcomes = cell.try_actuate(&survey);
    cell.after_actuate();
    let zone = survey.observation().zone.as_ref().unwrap();
    let retired = |view: &&HostView| view.entry.state == DirectoryState::Retired;
    let view = |view: &HostView| {
        let sequence = view.report.as_ref().map(|report| report.sequence);
        let read = (view.answered, view.read, sequence);
        (view.entry.host, read, view.last_stated, view.down)
    };
    let verdicts: Vec<_> = (zone.hosts.iter())
        .map(|view| (view.entry.host, view.verdict))
        .collect();
    let views: Vec<_> = zone.hosts.iter().filter(retired).map(view).collect();
    let rows: Vec<_> = (survey.status().shards.iter())
        .map(|row| (row.shard, row.state, row.blocker))
        .collect();
    let records = cell.snapshot();
    Seen {
        verdicts: format!("{verdicts:?}"),
        views: format!("{views:?}"),
        rows: format!("{rows:?}"),
        gate,
        acts: format!("{:?} {outcomes:?}", survey.plan().steps),
        records: format!("{:?} {:?}", records.shards, records.census),
    }
}

const ZONE_HOSTS: u64 = 24;
const ZONE_SHARDS: u32 = 6;

fn turn(cell: &mut Cell, number: u64, from: Life, to: Life) {
    let running = Instance {
        instance: instance(number),
        state: InstanceState::Running,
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
            listed.push(running);
            cell.silent.retain(|&silent| silent != number);
        }
        Life::Stopped | Life::Ended => {
            let state = match to {
                Life::Stopped => InstanceState::Stopped,
                _ => InstanceState::Terminated,
            };
            let listed = &mut cell.fixture.world.instances;
            listed.iter_mut().find(|row| own(row)).unwrap().state = state;
            silence(cell);
        }
        Life::Absent => {
            cell.fixture.world.instances.retain(|row| !own(row));
            silence(cell);
        }
    }
}

fn change(draws: &mut SplitMix64, lives: &mut [Life], pair: &mut Pair) -> bool {
    let event = draws.below(12);
    let (from, to): (&[Life], Life) = match event {
        0 | 1 => (&[Life::Active], Life::Runs),
        2 => (&[Life::Runs, Life::Stopped], Life::Ended),
        3 => (&[Life::Runs], Life::Stopped),
        4 => (&[Life::Runs, Life::Stopped, Life::Ended], Life::Absent),
        5 => (&[Life::Stopped, Life::Absent], Life::Runs),
        _ => (&[], Life::Active),
    };
    let found: Vec<usize> = (0..lives.len())
        .filter(|&at| from.contains(&lives[at]))
        .collect();
    let active = lives.iter().filter(|life| **life == Life::Active).count();
    if !found.is_empty() && (event > 1 || active > 8) {
        let at = found[draws.below(found.len() as u64) as usize];
        let (number, was) = (at as u64 + 1, lives[at]);
        pair.each(|cell| turn(cell, number, was, to));
        lives[at] = to;
    }
    if event == 6 {
        pair.each(Cell::restart);
        pair.open();
    }
    event == 7
}

fn history(seed: u64, ticks: usize) -> (usize, usize) {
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
    let rows = [0, 12, 40][draws.below(3) as usize];
    pair.each(|cell| retire_rows(cell, rows));
    let mut lives = vec![Life::Active; ZONE_HOSTS as usize];
    let (mut compared, mut owed_ticks) = (0, 0);
    for tick in 0..ticks {
        let unlisted = change(&mut draws, &mut lives, &mut pair);
        pair.each(|cell| cell.fixture.world.faults.instances = unlisted);
        let ([new, every], owed) = pair.tick();
        match owed {
            0 => {
                assert_eq!(new, every, "seed {seed}, tick {tick}, {lives:?}");
                compared += 1;
            }
            _ => {
                assert!(new.gate.contains("state: Held"), "{}", new.gate);
                owed_ticks += 1;
            }
        }
    }
    (compared, owed_ticks)
}

#[test]
fn drawn_histories_read_as_under_a_loop_that_reads_every_host_but_on_a_tick_with_an_owed_read() {
    let (mut compared, mut owed) = (0, 0);
    for seed in 1..=40 {
        let (same, skipped) = history(seed, 160);
        compared += same;
        owed += skipped;
    }
    assert_eq!((compared, owed), (5_034, 1_366));
}
