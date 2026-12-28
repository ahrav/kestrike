use crate::failover::records::Host;
use crate::failover::report::Health;
use crate::failover::sim::host;
use crate::failover::zone_loop::plan::{Step, Survey, Unit};
use crate::failover::zone_loop::status::{Blocker, ShardState};

use super::actuate::{Cell, take_over};
use super::observe::S;
use super::survey::state_of;
use super::takeover_fence::{FRESH_US, nominating};
use super::units::slot_host;

const TICK_US: u64 = 10 * S;

type Row = (ShardState, Option<Blocker>);

const PROTECTED: Row = (ShardState::Protected, None);
const NAMES_SILENT: Option<Blocker> = Some(Blocker::StandbySilent);
const UNHEALTHY: Row = (ShardState::StandbyUnhealthy, NAMES_SILENT);

fn standbys(cell: &Cell) -> Vec<Option<u64>> {
    let shards = 1..=cell.fixture.shards;
    let named = shards.map(|number| cell.shard(number).standby.map(Host::get));
    named.collect()
}

fn owners(cell: &Cell) -> Vec<u64> {
    let shards = 1..=cell.fixture.shards;
    shards
        .map(|number| cell.shard(number).owner.get())
        .collect()
}

fn steps(survey: &Survey) -> Vec<u32> {
    let steps = survey.plan().steps.iter();
    steps.map(|step: &Step| step.shard().get()).collect()
}

fn rows(survey: &Survey, shards: u32) -> Vec<Row> {
    (1..=shards)
        .map(|number| state_of(survey.plan(), number))
        .collect()
}

fn declare(cell: &mut Cell, hosts: &[u64], health: Health) {
    let sealed = hosts.iter().map(|&number| (number, health));
    cell.fixture.health.extend(sealed);
}

/// H2 and H3 serve as standbys for each other's shards.
fn ring(shards: u32) -> Cell {
    let mut cell = Cell::new(6, shards);
    cell.fixture.waiting = true;
    cell.silent.extend([1, 5]);
    cell.run_until(120, Cell::designated);
    cell.silent.clear();
    for _ in 0..4 {
        cell.tick();
    }
    let named = standbys(&cell);
    assert_eq!(named[..2], [Some(3), Some(2)]);
    assert_eq!(named.get(2).copied().flatten(), (shards == 3).then_some(3));
    assert_eq!(owners(&cell)[..2], [2, 3]);
    cell
}

#[test]
fn two_hosts_that_stand_for_each_other_and_read_unhealthy_yield_their_roles_and_both_shards_move() {
    let mut cell = ring(2);
    declare(&mut cell, &[2, 3], Health::Unhealthy);
    for at in 0..2 {
        let (survey, _) = cell.tick();
        assert_eq!(rows(&survey, 2), [PROTECTED; 2], "report {at}");
        assert_eq!(steps(&survey), [0u32; 0]);
    }
    let (survey, _) = cell.tick();
    for number in [1, 2] {
        let (state, blocker) = state_of(survey.plan(), number);
        assert!(matches!(state, ShardState::Enrolling { .. }), "{state:?}");
        assert_eq!(blocker, NAMES_SILENT, "shard {number}");
    }
    cell.run_until(20, |cell| standbys(cell) == [Some(1), Some(4)]);
    assert_eq!(take_over(&cell, 1), host(1));
    assert_eq!(take_over(&cell, 2), host(4));
    declare(&mut cell, &[2, 3], Health::Healthy);
    cell.run_until(40, Cell::designated);
    assert_eq!(owners(&cell), [1, 4]);
}

#[test]
fn a_shard_whose_standby_is_one_of_the_two_gets_another_standby_that_takes_it_over_when_its_owner_ends()
 {
    let mut cell = ring(3);
    declare(&mut cell, &[2, 3], Health::Unhealthy);
    cell.run_until(20, |cell| standbys(cell) == [Some(1), Some(4), Some(5)]);
    assert_eq!(owners(&cell), [2, 3, 4]);
    cell.lose(4);
    for _ in 0..3 {
        cell.tick();
    }
    assert_eq!(take_over(&cell, 3), host(5));
    let mut twin = ring(3);
    twin.lose(4);
    for _ in 0..3 {
        twin.tick();
    }
    assert_eq!(take_over(&twin, 3), host(3));
}

#[test]
fn one_quiet_process_moves_its_shard_and_no_standby_role_of_its_host() {
    let mut cell = ring(2);
    declare(&mut cell, &[2], Health::Unhealthy);
    for at in 0..2 {
        let (survey, _) = cell.tick();
        assert_eq!(rows(&survey, 2), [PROTECTED; 2], "report {at}");
        assert_eq!(steps(&survey), [0u32; 0]);
    }
    assert_eq!(take_over(&cell, 1), host(3));
    declare(&mut cell, &[2], Health::Healthy);
    for at in 0..20 {
        let (survey, _) = cell.tick();
        assert_eq!(state_of(survey.plan(), 2), PROTECTED, "tick {at}");
        assert!(steps(&survey).iter().all(|&shard| shard == 1));
        assert_eq!(standbys(&cell)[1], Some(2), "tick {at}");
    }
    assert!(cell.designated());
}

#[test]
fn two_unhealthy_reports_a_healthy_one_and_two_unhealthy_reports_move_no_role() {
    let mut cell = ring(2);
    let unhealthy = [true, true, false, true, true, false, false];
    for (at, unhealthy) in unhealthy.into_iter().enumerate() {
        let health = match unhealthy {
            true => Health::Unhealthy,
            false => Health::Healthy,
        };
        declare(&mut cell, &[2, 3], health);
        let (survey, _) = cell.tick();
        assert_eq!(rows(&survey, 2), [PROTECTED; 2], "report {at}");
        assert_eq!(steps(&survey), [0u32; 0]);
        assert_eq!(standbys(&cell), [Some(3), Some(2)]);
    }
}

#[test]
fn an_owner_lost_beside_a_standby_that_reads_unhealthy_yields_nothing() {
    let mut cell = ring(2);
    cell.lose(2);
    declare(&mut cell, &[3], Health::Unhealthy);
    for at in 0..15 {
        let (survey, _) = cell.tick();
        assert_eq!(state_of(survey.plan(), 1), PROTECTED, "tick {at}");
        assert!(steps(&survey).iter().all(|&shard| shard != 1));
        assert_eq!(standbys(&cell)[0], Some(3), "tick {at}");
    }
    cell.fixture.suspects.insert(3, 5_000_000);
    let (survey, _) = cell.tick();
    let suspecting = (ShardState::Protected, Some(Blocker::SelfSuspect));
    assert_eq!(state_of(survey.plan(), 1), suspecting);
}

#[test]
fn a_zone_whose_every_host_reads_unhealthy_names_the_reason_and_moves_no_role() {
    let mut cell = ring(2);
    declare(&mut cell, &[1, 2, 3, 4, 5, 6], Health::Unhealthy);
    for at in 0..30 {
        let (survey, _) = cell.tick();
        let expected = match at < 2 {
            true => PROTECTED,
            false => UNHEALTHY,
        };
        assert_eq!(rows(&survey, 2), [expected; 2], "report {at}");
        assert_eq!(steps(&survey), [0u32; 0]);
        assert_eq!(standbys(&cell), [Some(3), Some(2)]);
    }
}

/// The census entry's host of shard 1 keeps its attach unenrolled and seals two unhealthy reports, one below the
/// count.
fn entry_below_the_count(cell: &mut Cell) -> Host {
    let entry = slot_host(cell, 1).unwrap();
    cell.unenrolled.push(entry.get());
    declare(cell, &[entry.get()], Health::Unhealthy);
    for at in 0..2 {
        cell.tick();
        assert_eq!(slot_host(cell, 1), Some(entry), "report {at}");
    }
    entry
}

#[test]
fn a_census_entry_s_host_at_the_unhealthy_count_yields_its_slot_to_a_host_that_can_take_it() {
    let mut cell = Cell::new(6, 1);
    cell.fixture.waiting = true;
    cell.run_until(40, |cell| slot_host(cell, 1).is_some());
    let entry = entry_below_the_count(&mut cell);
    cell.run_until(4, |cell| slot_host(cell, 1) != Some(entry));
    assert!(cell.volume(1).live(entry).is_some());
    assert_eq!(cell.shard(1).standby, None);
    cell.run_until(10, Cell::designated);
    assert_eq!(cell.shard(1).standby, slot_host(&cell, 1));
    assert_ne!(cell.shard(1).standby, Some(entry));
}

#[test]
fn a_census_entry_s_host_at_the_unhealthy_count_keeps_its_entry_where_placement_admits_no_other_host()
 {
    let mut cell = Cell::new(6, 1);
    cell.fixture.waiting = true;
    cell.run_until(80, Cell::designated);
    let first = cell.shard(1).standby.unwrap();
    cell.lose(first.get());
    cell.run_until(40, |cell| {
        slot_host(cell, 1).is_some_and(|host| host != first)
    });
    let entry = entry_below_the_count(&mut cell);
    let placement = (ShardState::NoCandidate, Some(Blocker::Placement));
    for at in 0..8 {
        let (survey, _) = cell.tick();
        assert_eq!(state_of(survey.plan(), 1), placement, "tick {at}");
        assert_eq!(steps(&survey), [0u32; 0], "tick {at}");
        let held = (cell.shard(1).standby, slot_host(&cell, 1));
        assert_eq!(held, (Some(first), Some(entry)), "tick {at}");
    }
    cell.unenrolled.clear();
    declare(&mut cell, &[entry.get()], Health::Healthy);
    cell.run_until(10, |cell| cell.shard(1).standby == Some(entry));
}

#[test]
fn the_successor_of_a_standby_that_yields_as_unhealthy_is_designated_once_its_own_wait_entry_stands()
 {
    let mut cell = Cell::new(6, 1);
    cell.fixture.waiting = true;
    cell.run_until(80, Cell::designated);
    let named = cell.shard(1).standby.unwrap();
    let others = (1..=6).filter(|&number| number != named.get());
    cell.fixture
        .stopped
        .extend(others.map(|number| (number, 1)));
    declare(&mut cell, &[named.get()], Health::Unhealthy);
    let slot = |cell: &Cell| slot_host(cell, 1);
    let enrolled = |cell: &Cell| {
        slot(cell).is_some_and(|host| host != named && cell.volume(1).enrolled(host).is_some())
    };
    cell.run_until(20, enrolled);
    let successor = slot(&cell).unwrap();
    for at in 0..8 {
        let (survey, _) = cell.tick();
        let (state, blocker) = state_of(survey.plan(), 1);
        assert!(
            matches!(state, ShardState::Enrolling { host, .. } if host == successor),
            "tick {at}: {state:?}"
        );
        assert_eq!(blocker, NAMES_SILENT, "tick {at}");
        assert_eq!((steps(&survey), survey.plan().inflight), (vec![], 0));
        assert_eq!(cell.shard(1).standby, Some(named), "tick {at}");
    }
    cell.fixture.stopped.clear();
    let (survey, _) = cell.tick();
    let designates =
        |step: &Step| matches!(step, Step::Designate { host, .. } if *host == successor);
    assert!(survey.plan().steps.iter().any(designates));
    assert_eq!(survey.plan().shards[0].unit, Unit::Held);
    assert_eq!(cell.shard(1).standby, Some(successor));
}

#[test]
fn a_successor_whose_process_is_stopped_takes_no_designation_once_the_standby_reads_healthy_again()
{
    let mut cell = Cell::new(6, 1);
    cell.fixture.waiting = true;
    cell.run_until(80, Cell::designated);
    let named = cell.shard(1).standby.unwrap();
    let others = (1..=6).filter(|&number| number != named.get());
    cell.fixture
        .stopped
        .extend(others.map(|number| (number, 1)));
    declare(&mut cell, &[named.get()], Health::Unhealthy);
    let slot = |cell: &Cell| slot_host(cell, 1);
    let enrolled = |cell: &Cell| {
        slot(cell).is_some_and(|host| host != named && cell.volume(1).enrolled(host).is_some())
    };
    cell.run_until(20, enrolled);
    let successor = slot(&cell).unwrap();
    declare(&mut cell, &[named.get()], Health::Healthy);
    for at in 0..8 {
        let (survey, _) = cell.tick();
        let (state, blocker) = state_of(survey.plan(), 1);
        assert!(
            matches!(state, ShardState::Enrolling { host, .. } if host == successor),
            "tick {at}: {state:?}"
        );
        assert_eq!(blocker, Some(Blocker::NoEligibleHost), "tick {at}");
        assert_eq!(steps(&survey), [0u32; 0], "tick {at}");
        let held = (cell.shard(1).standby, slot(&cell));
        assert_eq!(held, (Some(named), Some(successor)), "tick {at}");
    }
    cell.fixture.stopped.clear();
    cell.run_until(4, |cell| cell.shard(1).standby == Some(successor));
}

#[test]
fn a_successor_whose_report_reads_unhealthy_takes_no_designation_until_a_report_reads_healthy() {
    let mut cell = Cell::new(6, 1);
    cell.fixture.waiting = true;
    cell.run_until(80, Cell::designated);
    let named = cell.shard(1).standby.unwrap();
    let others = (1..=6).filter(|&number| number != named.get());
    cell.fixture
        .stopped
        .extend(others.map(|number| (number, 1)));
    declare(&mut cell, &[named.get()], Health::Unhealthy);
    let slot = |cell: &Cell| slot_host(cell, 1);
    let enrolled = |cell: &Cell| {
        slot(cell).is_some_and(|host| host != named && cell.volume(1).enrolled(host).is_some())
    };
    cell.run_until(20, enrolled);
    let successor = slot(&cell).unwrap();
    cell.fixture.stopped.clear();
    declare(&mut cell, &[successor.get()], Health::Unhealthy);
    for at in 0..2 {
        let (survey, _) = cell.tick();
        assert_eq!(steps(&survey), [0u32; 0], "report {at}");
        let held = (cell.shard(1).standby, slot(&cell));
        assert_eq!(held, (Some(named), Some(successor)), "report {at}");
    }
    for at in 0..8 {
        let (survey, _) = cell.tick();
        assert_eq!(state_of(survey.plan(), 1), UNHEALTHY, "tick {at}");
        assert_eq!(steps(&survey), [0u32; 0], "tick {at}");
        let held = (cell.shard(1).standby, slot(&cell));
        assert_eq!(held, (Some(named), Some(successor)), "tick {at}");
    }
    declare(&mut cell, &[successor.get()], Health::Healthy);
    cell.run_until(4, |cell| cell.shard(1).standby == Some(successor));
}

#[test]
fn a_successor_whose_report_reads_unhealthy_takes_no_designation_and_loses_its_place_on_a_full_volume()
 {
    let mut cell = Cell::new(8, 1);
    cell.fixture.waiting = true;
    cell.run_until(80, Cell::designated);
    let named = cell.shard(1).standby.unwrap();
    let others = (1..=8).filter(|&number| number != named.get());
    cell.fixture
        .stopped
        .extend(others.map(|number| (number, 1)));
    declare(&mut cell, &[named.get()], Health::Unhealthy);
    let slot = |cell: &Cell| slot_host(cell, 1);
    let enrolled = |cell: &Cell| {
        slot(cell).is_some_and(|host| host != named && cell.volume(1).enrolled(host).is_some())
    };
    cell.run_until(20, enrolled);
    let successor = slot(&cell).unwrap();
    cell.fixture.stopped.clear();
    declare(&mut cell, &[successor.get()], Health::Unhealthy);
    for at in 0..2 {
        let (survey, _) = cell.tick();
        assert_eq!(steps(&survey), [0u32; 0], "report {at}");
        let held = (cell.shard(1).standby, slot(&cell));
        assert_eq!(held, (Some(named), Some(successor)), "report {at}");
    }
    let (survey, _) = cell.tick();
    assert_eq!(state_of(survey.plan(), 1), UNHEALTHY);
    let shard = crate::failover::zone_loop::tests::actuate::shard(1);
    let end = Step::End {
        shard,
        host: successor,
        fenced: false,
    };
    assert_eq!(survey.plan().steps, [end]);
    let second = |cell: &Cell| {
        let standby = cell.shard(1).standby;
        standby.is_some_and(|host| host != named && host != successor)
    };
    cell.run_until(20, second);
}

#[test]
fn a_standby_at_the_count_whose_host_stops_reporting_reads_unknown_and_yields_nothing() {
    let mut cell = ring(2);
    declare(&mut cell, &[1, 2, 3, 4, 5, 6], Health::Unhealthy);
    for _ in 0..3 {
        cell.tick();
    }
    cell.silent.push(3);
    let unknown = (ShardState::StandbyUnknown, Some(Blocker::LossUnconfirmed));
    for at in 0..12 {
        let (survey, _) = cell.tick();
        let silent: Vec<u32> = survey.silent().iter().map(|shard| shard.get()).collect();
        let expected = match at < 3 {
            true => ([UNHEALTHY; 2], vec![1, 2]),
            false => ([unknown, PROTECTED], vec![]),
        };
        assert_eq!(
            (rows(&survey, 2), silent),
            (expected.0.to_vec(), expected.1),
            "tick {at}"
        );
        assert_eq!(steps(&survey), [0u32; 0], "tick {at}");
        assert_eq!(standbys(&cell), [Some(3), Some(2)], "tick {at}");
    }
}

#[test]
fn an_owner_lost_while_the_successor_of_a_standby_at_the_count_enrolls_moves_no_role() {
    for enrolled in [false, true] {
        let mut cell = ring(2);
        declare(&mut cell, &[2, 3], Health::Unhealthy);
        let reserved = |cell: &Cell| {
            slot_host(cell, 1).is_some_and(|slot| {
                slot != host(3) && (!enrolled || cell.volume(1).enrolled(slot).is_some())
            })
        };
        cell.run_until(20, reserved);
        let successor = slot_host(&cell, 1);
        assert_eq!(standbys(&cell)[0], Some(3), "enrolled {enrolled}");
        cell.lose(2);
        for at in 0..20 {
            let (survey, _) = cell.tick();
            let held = (standbys(&cell)[0], slot_host(&cell, 1), owners(&cell)[0]);
            assert_eq!(
                held,
                (Some(3), successor, 2),
                "enrolled {enrolled} tick {at}"
            );
            assert!(
                steps(&survey).iter().all(|&shard| shard != 1),
                "enrolled {enrolled} tick {at}: {:?}",
                survey.plan().steps
            );
        }
        let named = successor.map(Host::get);
        cell.run_until(30, |cell| standbys(cell)[0] == named);
        assert_eq!(owners(&cell)[0], 2, "enrolled {enrolled}");
    }
}

#[test]
fn a_successor_at_the_unhealthy_count_on_a_full_volume_loses_its_attach_to_a_host_that_waits() {
    let mut cell = Cell::new(8, 1);
    cell.fixture.waiting = true;
    cell.run_until(80, Cell::designated);
    let named = cell.shard(1).standby.unwrap();
    let others = (1..=8).filter(|&number| number != named.get());
    cell.fixture
        .stopped
        .extend(others.map(|number| (number, 1)));
    declare(&mut cell, &[named.get()], Health::Unhealthy);
    let slot = |cell: &Cell| slot_host(cell, 1);
    let enrolled = |cell: &Cell| {
        slot(cell).is_some_and(|host| host != named && cell.volume(1).enrolled(host).is_some())
    };
    cell.run_until(20, enrolled);
    let successor = slot(&cell).unwrap();
    cell.fixture.stopped.clear();
    declare(&mut cell, &[successor.get()], Health::Unhealthy);
    for at in 0..2 {
        let (survey, _) = cell.tick();
        assert_eq!(steps(&survey), [0u32; 0], "report {at}");
        let held = (cell.shard(1).standby, slot(&cell));
        assert_eq!(held, (Some(named), Some(successor)), "report {at}");
    }
    let (survey, _) = cell.tick();
    let ends = |step: &Step| matches!(step, Step::End { host, .. } if *host == successor);
    let planned = &survey.plan().steps;
    assert!(
        planned.len() == 1 && planned.iter().all(ends),
        "{planned:?}"
    );
    assert!(cell.volume(1).live(successor).is_none());
    let succeeded = |cell: &Cell| {
        let standby = cell.shard(1).standby;
        standby.is_some_and(|host| host != named && host != successor)
    };
    cell.run_until(8, succeeded);
}

fn nominated(cell: &mut Cell) -> Survey {
    let entry = nominating(&cell.shard(1), FRESH_US);
    let survey = cell.survey_of(|number| match number {
        3 => vec![entry],
        _ => Vec::new(),
    });
    cell.actuate(&survey);
    cell.after_actuate();
    survey
}

fn silent(survey: &Survey) -> Vec<u32> {
    survey.silent().iter().map(|shard| shard.get()).collect()
}

fn first_silent(cell: &mut Cell, number: u32, ticks: usize) -> Option<u64> {
    for _ in 0..ticks {
        let at_us = cell.now_us;
        if silent(&nominated(cell)).contains(&number) {
            return Some(at_us);
        }
    }
    None
}

#[test]
fn a_standby_at_the_count_whose_nomination_stands_keeps_its_role_for_one_takeover_s_bound() {
    use crate::failover::zone_loop::UNWAITED;
    let mut cell = ring(2);
    declare(&mut cell, &[2, 3], Health::Unhealthy);
    let started_us = cell.now_us;
    let counted_us = started_us + 2 * TICK_US;
    assert_eq!(
        first_silent(&mut cell, 2, 3),
        Some(counted_us),
        "H2 nominates nothing: its third unhealthy report names it silent for shard 2"
    );
    let bound_us = cell.bounds.fence_us() + cell.bounds.silent_us();
    assert_eq!(
        bound_us,
        960 * S,
        "three detach settles of 300 s and one silent window of 60 s"
    );
    assert!(
        cell.volume(1).ended(host(2)),
        "H3's nomination ended the owner's attach"
    );
    let past_us = counted_us + bound_us + TICK_US;
    assert_eq!(
        first_silent(&mut cell, 1, 120),
        Some(past_us),
        "H3 keeps its role from its third unhealthy report to the first survey past the bound"
    );
    assert_eq!(standbys(&cell)[0], Some(3));
    cell.run_until(20, |cell| standbys(cell)[0].is_some_and(|named| named != 3));

    let mut taken = ring(2);
    declare(&mut taken, &[2, 3], Health::Unhealthy);
    let marked = |cell: &Cell| cell.volume(1).deposed(host(2)).is_some();
    let mut reserved = Vec::new();
    for _ in 0..90 {
        let survey = nominated(&mut taken);
        reserved.extend(steps(&survey).into_iter().filter(|&shard| shard == 1));
        if marked(&taken) {
            break;
        }
    }
    assert!(marked(&taken), "the fence marks the owner inside the bound");
    assert_eq!(silent(&nominated(&mut taken)), [0u32; 0]);
    assert_eq!(take_over(&taken, 1), host(3));

    let mut unwaited = ring(2);
    declare(&mut unwaited, &[2, 3], Health::Unhealthy);
    UNWAITED.set(true);
    let counted = first_silent(&mut unwaited, 1, 3);
    UNWAITED.set(false);
    assert_eq!(
        counted,
        Some(unwaited.now_us - TICK_US),
        "the control with no wait names H3 silent at its third unhealthy report"
    );
}

#[test]
fn a_standby_at_the_count_whose_process_stops_behind_the_owner_s_ended_attach_is_read_silent_one_standby_bound_behind_its_last_wait_entry()
 {
    let mut cell = ring(2);
    declare(&mut cell, &[2, 3], Health::Unhealthy);
    let counted_us = cell.now_us + 2 * TICK_US;
    assert_eq!(first_silent(&mut cell, 2, 3), Some(counted_us));
    assert!(
        cell.volume(1).ended(host(2)),
        "H3's nomination ended the owner's attach"
    );
    let bound_us = cell.bounds.standby_silent_us();
    assert_eq!(
        bound_us,
        93 * S,
        "the standby's wait of 63 s and one fresh window of 30 s"
    );
    cell.fixture.stopped.insert((3, 1));
    let mut found = None;
    for _ in 0..120 {
        let at_us = cell.now_us;
        let (survey, _) = cell.tick();
        if silent(&survey).contains(&1) {
            found = Some(at_us);
            break;
        }
    }
    assert_eq!(
        found,
        Some(counted_us + 100 * S),
        "H3's last wait entry stands in the report of its third unhealthy survey; the first survey more than 93 s behind it reads H3 silent"
    );
    assert_eq!(standbys(&cell)[0], Some(3));
    cell.run_until(20, |cell| standbys(cell)[0].is_some_and(|named| named != 3));
    assert!(standbys(&cell)[0].is_some_and(|named| named != 3));
}

fn first_successor(omitted: bool) -> (Option<u64>, u64) {
    use super::world::AttachFault;
    let mut cell = ring(2);
    declare(&mut cell, &[2, 3], Health::Unhealthy);
    let counted_us = cell.now_us + 2 * TICK_US;
    assert_eq!(first_silent(&mut cell, 2, 3), Some(counted_us));
    assert!(
        cell.volume(1).ended(host(2)),
        "H3's nomination ended the owner's attach"
    );
    if omitted {
        let refusals = [AttachFault::Refuse; 2048];
        cell.fixture.world.faults.attach.extend(refusals);
        let active = cell.shard(1).active;
        let listed = super::directory::instance(3);
        cell.fixture.world.detach(active, listed);
    }
    let bound_us = cell.bounds.fence_us() + cell.bounds.silent_us();
    let past_us = counted_us + bound_us + TICK_US;
    let mut first = None;
    while cell.now_us <= past_us + 2 * TICK_US && first.is_none() {
        let at_us = cell.now_us;
        let (survey, _) = cell.tick();
        let reserves =
            |step: &Step| matches!(step, Step::Reserve { .. }) && step.shard().get() == 1;
        let succeeded = survey.plan().steps.iter().any(reserves);
        first = (succeeded || silent(&survey).contains(&1)).then_some(at_us);
    }
    (first, past_us)
}

#[test]
fn a_standby_at_the_count_that_the_listing_omits_keeps_its_role_for_its_takeover_s_bound() {
    let (listed, past_us) = first_successor(false);
    assert_eq!(
        listed,
        Some(past_us),
        "behind the owner's ended attach H3 keeps its role to the first survey past the bound"
    );
    let (omitted, _) = first_successor(true);
    assert_eq!(
        omitted, listed,
        "a listing that omits H3 for 900 s takes nothing from that bound"
    );
}
