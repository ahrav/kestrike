use crate::failover::records::{Host, Reach, VolumeId, VolumeState};
use crate::failover::report::ReportError;
use crate::failover::sim::{host, layout, on_threads};
use crate::failover::zone_loop::directory::DirectoryState;
use crate::failover::zone_loop::evidence::{ListedVolumeState, VolumeStatus};
use crate::failover::zone_loop::sources::Unreachable;
use crate::storage::store::{AT_ONCE, Key};

use super::actuate::{Cell, plant_stored};
use super::directory::entry;
use super::observe::{Fixture, START, condition, error, id, reconciler};
use super::world::{Answers, Event, UNITS};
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
    let rows = [
        (823, false),
        (4_048, false),
        (4_048, true),
        (0, false),
        (0, true),
    ];
    let told = on_threads(rows.len(), |at| lost_beside(rows[at].0, 7_000, rows[at].1));
    let (told, zones_of_none) = told.split_at(3);
    for (&(retired, started), beside) in rows.iter().zip(told) {
        let alone = &zones_of_none[usize::from(started)];
        let row = format!("{retired} retired, started at the loss: {started}");
        assert_eq!(alone.taken_over.len(), alone.lost_owners, "{row}");
        assert_eq!(beside.taken_over, alone.taken_over, "{row}");
        assert_eq!(beside.discards, 0, "{row}");
        let reads = retired_reads(&beside.surveys);
        let asked = |&read: &usize| read == retired as usize;
        assert!(reads.iter().all(asked), "{row}: {reads:?}");
        let longer = (groups(HOSTS + retired) - groups(HOSTS)) * 7_000;
        let lengths = || beside.lengths.iter().zip(&alone.lengths);
        let apart: Vec<u64> = lengths().map(|(beside, alone)| beside - alone).collect();
        assert!(
            apart.iter().all(|&apart| apart == longer),
            "{row}: {apart:?}"
        );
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
    let replaced = on_threads(2, |at| replaced_beside([1_500, 0][at], 5_000));
    let ((beside, reads), (alone, _)) = (&replaced[0], &replaced[1]);
    assert!(alone.is_some());
    assert_eq!(beside, alone);
    assert_eq!(reads.iter().sum::<usize>(), 0, "{reads:?}");
}

#[test]
fn a_run_s_restart_read_reads_each_of_5_000_retired_volumes_once() {
    let displaced = || {
        let mut cell = standing(HOSTS);
        displace(&mut cell, 5_000, false);
        cell.restart();
        cell.fixture.world.report_us = 5_000;
        lose_host_1_of(cell, 5_000)
    };
    let told = on_threads(2, |at| match at {
        0 => displaced(),
        _ => lost_beside(0, 5_000, true),
    });
    let (beside, alone) = (&told[0], &told[1]);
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

type Read = ([Option<u64>; 4], Vec<u64>, Vec<(Host, ReportError)>);

fn read_under(reshape: fn(&mut Answers)) -> Read {
    let mut fixture = Fixture::new(4, 1);
    (1..=4).for_each(|number| fixture.publish(number, &[]));
    fixture.observe(START);
    (1..=4).for_each(|number| fixture.publish(number, &[]));
    fixture.world.faults.reshaped = Some(reshape);
    let observation = fixture.observe(START + 10_000_000);
    let hosts = &observation.zone.as_ref().unwrap().hosts;
    let held = |at: usize| hosts[at].report.as_ref().map(|report| report.sequence);
    let unheard = hosts.iter().filter(|view| !view.answered);
    let unheard = unheard.map(|view| view.entry.host.get()).collect();
    ([0, 1, 2, 3].map(held), unheard, observation.refused.clone())
}

#[test]
fn each_answer_is_read_at_its_host_s_place_and_a_host_without_one_reads_unreachable() {
    let (old, new) = (Some(1), Some(2));
    let failed = read_under(|answers| answers[1] = Err(Unreachable));
    assert_eq!(failed, ([new, old, new, new], vec![2], vec![]));
    let swapped = read_under(|answers| answers.swap(1, 2));
    let foreign = |number: u64| (host(number), ReportError::Writer);
    let refused = vec![foreign(2), foreign(3)];
    assert_eq!(swapped, ([new, old, old, new], vec![], refused));
    let short = read_under(|answers| answers.truncate(2));
    assert_eq!(short, ([new, new, old, old], vec![3, 4], vec![]));
}
