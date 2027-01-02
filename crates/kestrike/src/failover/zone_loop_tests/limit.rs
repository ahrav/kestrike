//! When the start window defers a reservation, the shard's status row reports `Limit::AttachStartsPerWindow`.
//! When the in-flight limit defers it, the row reports `Limit::EnrollInflightMax`. An admitted start reports
//! `None`. `ZoneStatus::holders` lists the shard and host of each unit the admission counted.

use crate::failover::records::Host;
use crate::failover::zone_loop::config::ZoneConfig;
use crate::failover::zone_loop::plan::{Step, Survey};
use crate::failover::zone_loop::status::{Blocker, EnrollPhase, Limit, ShardState};
use crate::net::ownership::Shard;

use super::actuate::{Cell, census_of};
use super::config::config_of;

fn reserves(step: &Step) -> bool {
    matches!(step, Step::Reserve { .. })
}

fn reserved(survey: &Survey) -> Vec<(Shard, Host)> {
    let steps = survey.plan().steps.iter();
    let reserved = steps.filter_map(|step| match *step {
        Step::Reserve { shard, host, .. } => Some((shard, host)),
        _ => None,
    });
    reserved.collect()
}

/// Every waiting shard in these tests needs a start, so its status row reports `Enrolling` in phase `Unreserved`.
fn waiting(survey: &Survey, limit: Limit) -> Vec<Shard> {
    let rows = survey.status().shards.iter();
    let named = rows.filter(|row| row.limit == Some(limit));
    let named = named.inspect(|row| {
        let phase = EnrollPhase::Unreserved;
        assert!(
            matches!(row.state, ShardState::Enrolling { phase: held, .. } if held == phase),
            "{row:?}"
        );
    });
    named.map(|row| row.shard).collect()
}

/// Each shard needs a standby. `first_starts` returns the cell and its first reservation survey before actuation.
fn first_starts(shards: u32, change: impl FnOnce(&mut ZoneConfig)) -> (Cell, Survey) {
    let mut config = config_of(8);
    change(&mut config);
    let mut cell = Cell::with(12, shards, true, config.validate().unwrap());
    let survey = cell.planned(reserves);
    (cell, survey)
}

#[test]
fn a_start_the_full_window_leaves_out_names_the_window_and_an_admitted_start_names_no_limit() {
    let (mut cell, survey) = first_starts(6, |config| {
        config.enroll_inflight_max = 8;
        config.calls_per_tick = 9;
        config.attach_starts_per_window = 2;
    });
    let admitted = reserved(&survey);
    assert_eq!(admitted.len(), 2, "{:?}", survey.plan().steps);
    let left = waiting(&survey, Limit::AttachStartsPerWindow);
    assert_eq!(left.len(), 4, "{:?}", survey.status().shards);
    assert!(admitted.iter().all(|(shard, _)| !left.contains(shard)));
    assert_eq!(waiting(&survey, Limit::EnrollInflightMax), []);
    assert_eq!(survey.status().holders, Some(admitted));
    // The two starts still count against `attach_starts_per_window` on the next survey, while six in-flight
    // units remain free.
    cell.actuate(&survey);
    cell.after_actuate();
    let next = cell.survey();
    assert_eq!(reserved(&next), []);
    assert_eq!(waiting(&next, Limit::AttachStartsPerWindow), left);
    assert_eq!(waiting(&next, Limit::EnrollInflightMax), []);
    cell.clean();
}

#[test]
fn a_start_past_the_in_flight_limit_names_the_units_and_the_status_lists_the_hosts_that_hold_them()
{
    let (mut cell, survey) = first_starts(6, |config| config.enroll_inflight_max = 2);
    let admitted = reserved(&survey);
    assert_eq!(admitted.len(), 2, "{:?}", survey.plan().steps);
    let left = waiting(&survey, Limit::EnrollInflightMax);
    assert_eq!(left.len(), 4, "{:?}", survey.status().shards);
    assert!(admitted.iter().all(|(shard, _)| !left.contains(shard)));
    assert_eq!(waiting(&survey, Limit::AttachStartsPerWindow), []);
    assert_eq!(survey.status().inflight, Some(0));
    assert_eq!(survey.status().holders, Some(admitted));
    cell.actuate(&survey);
    cell.after_actuate();
    for _ in 0..4 {
        let next = cell.survey();
        if next.status().inflight == Some(2) {
            let census = census_of(cell.store()).unwrap();
            let slots = |shard: &Shard| census.slot(*shard).map(|slot| (*shard, slot.host));
            let rows = next.status().shards.iter().map(|row| row.shard);
            let held: Vec<(Shard, Host)> = rows.filter_map(|shard| slots(&shard)).collect();
            assert_eq!(held.len(), 2, "{census:?}");
            assert_eq!(next.status().holders, Some(held));
            assert_eq!(reserved(&next), []);
            assert_eq!(waiting(&next, Limit::EnrollInflightMax), left);
            cell.clean();
            return;
        }
        cell.actuate(&next);
        cell.after_actuate();
    }
    panic!("the census holds two reservations and a survey counts both units in flight");
}

#[test]
fn a_zone_whose_starts_all_fit_names_no_limit_and_lists_the_host_of_each_reservation() {
    let (cell, survey) = first_starts(3, |_| {});
    let admitted = reserved(&survey);
    assert_eq!(admitted.len(), 3, "{:?}", survey.plan().steps);
    let rows = &survey.status().shards;
    assert!(rows.iter().all(|row| row.limit.is_none()), "{rows:?}");
    assert_eq!(survey.status().holders, Some(admitted));
    cell.clean();
}

#[test]
fn a_start_that_the_operator_s_hold_stops_at_the_full_unit_count_names_no_limit() {
    let (mut cell, survey) = first_starts(6, |config| config.enroll_inflight_max = 2);
    assert_eq!(waiting(&survey, Limit::EnrollInflightMax).len(), 4);
    cell.actuate(&survey);
    cell.after_actuate();
    let mut held = cell.fixture.listing.clone().unwrap();
    held.version += 1;
    held.zone_hold = true;
    cell.fixture.listing = Some(held);
    let under = cell.survey();
    assert!(under.plan().holds.operator);
    assert_eq!(reserved(&under), []);
    let rows = &under.status().shards;
    assert!(rows.iter().all(|row| row.limit.is_none()), "{rows:?}");
}

#[test]
fn a_start_keeps_its_place_in_the_window_through_a_hold_of_the_zone() {
    let (mut cell, survey) = first_starts(3, |config| config.attach_starts_per_window = 1);
    assert_eq!(reserved(&survey).len(), 1);
    cell.actuate(&survey);
    cell.after_actuate();
    let hold = |cell: &mut Cell, on: bool| {
        let listing = cell.fixture.listing.as_mut().unwrap();
        listing.version += 1;
        listing.zone_hold = on;
    };
    hold(&mut cell, true);
    for _ in 0..2 {
        let (under, _) = cell.tick();
        assert!(under.plan().holds.operator);
        assert_eq!(reserved(&under), []);
    }
    hold(&mut cell, false);
    let config = cell.bounds.config();
    for tick in 3..config.attach_window_us / config.tick_us {
        let (inside, _) = cell.tick();
        assert_eq!(reserved(&inside), [], "{tick}");
    }
    let (behind, _) = cell.tick();
    assert_eq!(reserved(&behind).len(), 1);
}

#[test]
fn more_shards_than_the_window_admits_lose_their_standby_s_partition_and_the_rest_start_one_window_later()
 {
    use super::actuate::plant_volume;
    use super::directory::instance;
    use crate::failover::sim::host;
    const HOSTS: u64 = 24;
    const SHARDS: u32 = 18;
    let bounds = config_of(SHARDS as usize).validate().unwrap();
    let mut cell = Cell::with(HOSTS, SHARDS, true, bounds);
    cell.fixture.waiting = true;
    let config = cell.bounds.config();
    let window = (config.attach_window_us / config.tick_us) as usize;
    let admits = config.attach_starts_per_window as usize;
    assert_eq!((admits, window, SHARDS as usize - admits), (16, 60, 2));
    // Every shard's standby stands on a host of partition 0, which holds every third host.
    let partition: Vec<u64> = (1..=HOSTS).filter(|number| number % 3 == 0).collect();
    for number in 1..=SHARDS {
        let owner = super::observe::owner_of(number, HOSTS).get();
        let from = number as usize % partition.len();
        let standby = (partition.iter().cycle().skip(from)).find(|at| **at != owner);
        super::survey::designate_attached(&mut cell.fixture, number, host(*standby.unwrap()));
        plant_volume(&cell, number, |held| {
            for entry in &mut held.events {
                entry.instance = Some(instance(entry.host.get()));
            }
        });
    }
    for _ in 0..20 {
        cell.tick();
    }
    let settled = |survey: &Survey| {
        let rows = survey.status().shards.iter();
        let read = rows.map(|row| (row.state, row.blocker, row.limit));
        read.filter(|row| *row == (ShardState::Protected, None, None))
            .count()
    };
    assert_eq!(settled(&cell.survey()), SHARDS as usize);
    for number in &partition {
        cell.lose(*number);
    }
    let mut starts: Vec<(usize, Shard)> = Vec::new();
    let mut waits: Vec<(usize, Vec<Shard>)> = Vec::new();
    for tick in 0..2 * window {
        let (survey, _) = cell.tick();
        starts.extend(
            reserved(&survey)
                .into_iter()
                .map(|(shard, _)| (tick, shard)),
        );
        let behind = waiting(&survey, Limit::AttachStartsPerWindow);
        if !behind.is_empty() {
            waits.push((tick, behind));
        }
    }
    assert_eq!(starts.len(), SHARDS as usize, "{starts:?}");
    let first = starts[0].0;
    let (inside, later) = starts.split_at(admits);
    assert!(
        inside.iter().all(|(tick, _)| *tick < first + window),
        "{inside:?}"
    );
    assert!(
        later.iter().all(|(tick, _)| *tick == first + window),
        "{later:?}"
    );
    // The two shards past the window's count read its limit on each tick from the first that names it to
    // the last ahead of their start.
    let rest: Vec<Shard> = later.iter().map(|(_, shard)| *shard).collect();
    let named = waits[0].0;
    assert!(named < first + window / 2, "{waits:?}");
    let expected: Vec<(usize, Vec<Shard>)> = (named..first + window)
        .map(|tick| (tick, rest.clone()))
        .collect();
    assert_eq!(waits, expected);
    let last = cell.survey();
    let owners = (1..=SHARDS).map(|number| super::observe::owner_of(number, HOSTS).get());
    let orphaned = owners.filter(|owner| partition.contains(owner)).count();
    let rows = last.status().shards.iter();
    let stalled = rows.filter(|row| row.blocker == Some(Blocker::StandbyStalled));
    let read = (settled(&last), stalled.count());
    assert_eq!(read, (SHARDS as usize - orphaned, orphaned));
}
