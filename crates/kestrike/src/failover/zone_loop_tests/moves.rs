use crate::failover::records::{Host, ShardRecord, VolumeId};
use crate::failover::report::tests::bare;
use crate::failover::report::{Phase, RecordedRole, VolumeEntry, held_tenure};
use crate::failover::retire::Target;
use crate::failover::serving::State;
use crate::failover::zone_loop::plan::{Step, Survey};
use crate::failover::zone_loop::slot::{MOVE_WINDOW_US, MOVES_MAX, STALE_SERVES, UNCOUNTED};
use crate::failover::zone_loop::status::{Blocker, Moved, ShardState};
use crate::storage::store::{Key, Outcome as Written, Store, Tracked, Write};

use super::actuate::{Cell, owner as owner_client, plant_shard, relist, shard, take_over};
use super::directory::instance;
use super::observe::in_use;
use super::slot_host::{part_tick, publishing_tick};
use super::successor::held_round;
use super::takeover_fence::{TICKS, marked, run};
use super::units::slot_host;

type Row = (ShardState, Option<Blocker>);

const BOUND: Row = (ShardState::NoCandidate, Some(Blocker::MoveBound));

fn enrolled(cell: &Cell) -> bool {
    let named = cell.shard(1).standby;
    named.is_some_and(|named| cell.volume(1).enrolled(named).is_some())
}

fn zone(shards: u32) -> (Cell, Host) {
    let mut cell = Cell::new(6, shards);
    cell.fixture.waiting = true;
    cell.run_until(120, enrolled);
    let owner = cell.shard(1).owner;
    (cell, owner)
}

fn row(survey: &Survey) -> (Row, Option<Moved>) {
    let mut rows = survey.status().shards.iter();
    let status = rows.find(|status| status.shard == shard(1)).unwrap();
    ((status.state, status.blocker), status.moved)
}

fn enrolls(survey: &Survey) -> bool {
    let enrollment = |step: &Step| {
        let kind = matches!(
            step,
            Step::Reserve { .. }
                | Step::RecordAttach { .. }
                | Step::Attach { .. }
                | Step::Designate { .. }
        );
        kind && step.shard() == shard(1)
    };
    survey.plan().steps.iter().any(enrollment)
}

pub(super) fn serving(record: &ShardRecord) -> VolumeEntry {
    VolumeEntry {
        shard: record.shard,
        tenure: held_tenure(Target::of(record)),
        phase: Some(Phase::Serving),
        serving: Some(State::Serving),
        ..bare(record.active.as_str(), RecordedRole::Owner)
    }
}

pub(super) fn round(cell: &mut Cell, host: Host, entries: &[VolumeEntry]) -> Survey {
    let survey = cell.survey_of(|number| match number == host.get() {
        true => entries.to_vec(),
        false => Vec::new(),
    });
    cell.actuate(&survey);
    cell.after_actuate();
    survey
}

/// The owner's fence mark is a precondition for the standby's takeover.
fn hand_over(cell: &mut Cell) -> Host {
    if !enrolled(cell) {
        cell.run_until(TICKS, enrolled);
    }
    let record = cell.shard(1);
    run(cell, record.standby, TICKS, |cell| {
        marked(&cell.volume(1), record.owner)
    });
    assert!(marked(&cell.volume(1), record.owner), "the fence's mark");
    take_over(cell, 1)
}

fn at_the_bound(shards: u32) -> (Cell, [Host; 3], u64) {
    let (mut cell, first) = zone(shards);
    let second = hand_over(&mut cell);
    let third = hand_over(&mut cell);
    let last_us = cell.now_us;
    let (survey, _) = cell.tick();
    assert_eq!(row(&survey).0, BOUND);
    (cell, [first, second, third], last_us)
}

/// After two moves with no served tenure, the shard keeps its third owner and its standby enrollment waits while
/// the move bound holds.
#[test]
fn a_second_move_with_no_served_tenure_names_no_standby_and_reads_move_bound() {
    let (mut cell, [first, second, third], last_us) = at_the_bound(1);
    assert!(third != first && third != second);
    let moved = Moved {
        count: MOVES_MAX,
        last_us,
    };
    for tick in 0..60 {
        let round = part_tick(&mut cell);
        assert_eq!(row(&round.survey), (BOUND, Some(moved)), "tick {tick}");
        assert!(!enrolls(&round.survey), "tick {tick}");
        let blocked = round.part.blockers[Blocker::MoveBound.position()];
        assert_eq!((blocked, round.part.moved_unserved), (1, 1), "tick {tick}");
        cell.actuate(&round.survey);
        cell.after_actuate();
        let record = cell.shard(1);
        assert_eq!((record.owner, record.standby), (third, None), "tick {tick}");
    }
    cell.clean();
}

#[test]
fn the_window_ends_the_hold_and_the_shard_stays_unserved_until_its_owner_serves() {
    let (mut cell, _, last_us) = at_the_bound(1);
    while cell.now_us < last_us + MOVE_WINDOW_US {
        let at_us = cell.now_us;
        let (survey, _) = cell.tick();
        assert_eq!(row(&survey).0, BOUND, "at {at_us}");
    }
    let (survey, _) = cell.tick();
    let (state, moved) = row(&survey);
    assert!(matches!(state.0, ShardState::Enrolling { .. }), "{state:?}");
    assert_eq!(moved, Some(Moved { count: 0, last_us }));
    cell.run_until(TICKS, enrolled);
    let named = part_tick(&mut cell);
    let blocked = named.part.blockers[Blocker::MoveBound.position()];
    assert_eq!((blocked, named.part.moved_unserved), (0, 1));
    cell.actuate(&named.survey);
    cell.after_actuate();
    let record = cell.shard(1);
    let survey = round(&mut cell, record.owner, &[serving(&record)]);
    assert_eq!(row(&survey).1, None);
    assert_eq!(part_tick(&mut cell).part.moved_unserved, 0);
}

#[test]
fn a_served_tenure_of_the_present_owner_ends_the_bound() {
    let (mut cell, ..) = at_the_bound(1);
    let record = cell.shard(1);
    let survey = round(&mut cell, record.owner, &[serving(&record)]);
    let (state, moved) = row(&survey);
    assert!(matches!(state.0, ShardState::Enrolling { .. }), "{state:?}");
    assert_eq!(moved, None);
    cell.run_until(TICKS, enrolled);
    cell.clean();
}

/// A serving entry counts as served only from the record's owner, at the record's tenure, in a fresh report.
#[test]
fn a_missing_a_foreign_and_a_stale_report_keep_the_bound() {
    let (mut cell, [_, second, third], last_us) = at_the_bound(1);
    let record = cell.shard(1);
    let count = MOVES_MAX;
    let held = (BOUND, Some(Moved { count, last_us }));
    let (survey, _) = cell.tick();
    assert_eq!(row(&survey), held, "no entry");
    let survey = round(&mut cell, second, &[serving(&record)]);
    assert_eq!(row(&survey), held, "another host's entry");
    let mut earlier = record;
    earlier.attempts -= 1;
    let survey = round(&mut cell, third, &[serving(&earlier)]);
    assert_eq!(row(&survey), held, "the owner's entry at an earlier tenure");
    let survey = stale_survey(&mut cell, &record);
    assert_eq!(row(&survey), held, "a report older than the fresh window");
    cell.silent.clear();
    let survey = round(&mut cell, third, &[serving(&record)]);
    assert_eq!(row(&survey).1, None, "the owner's next report");
}

fn stale_survey(cell: &mut Cell, record: &ShardRecord) -> Survey {
    cell.faults.borrow_mut().unread = Some(Key::Shard(shard(1)));
    let unread = round(cell, record.owner, &[serving(record)]);
    assert!(matches!(row(&unread).0.0, ShardState::Unobserved(_)));
    cell.silent.push(record.owner.get());
    for _ in 0..4 {
        cell.tick();
    }
    cell.faults.borrow_mut().unread = None;
    cell.tick().0
}

#[test]
fn the_control_that_reads_a_report_of_any_age_as_fresh_ends_the_bound_on_a_stale_report() {
    let (mut cell, ..) = at_the_bound(1);
    let record = cell.shard(1);
    STALE_SERVES.set(true);
    let survey = stale_survey(&mut cell, &record);
    STALE_SERVES.set(false);
    assert_eq!(
        row(&survey).1,
        None,
        "the planted freshness ends the bound on a report older than the fresh window"
    );
}

#[test]
fn the_control_that_counts_no_move_names_a_third_standby() {
    UNCOUNTED.set(true);
    let (mut cell, _) = zone(1);
    hand_over(&mut cell);
    hand_over(&mut cell);
    cell.run_until(TICKS, enrolled);
    UNCOUNTED.set(false);
    assert!(
        enrolled(&cell),
        "the planted count gives a shard that moved twice with no served tenure a third standby"
    );
}

/// A move is a change of the record's owner between two reads of one loop.
#[test]
fn a_restart_on_one_host_a_nomination_and_a_new_loop_s_first_read_count_no_move() {
    let (mut cell, _) = zone(1);
    hand_over(&mut cell);
    cell.run_until(TICKS, enrolled);
    let mut client = owner_client(cell.store());
    let read = client.read::<ShardRecord>(Key::Shard(shard(1))).unwrap();
    client.bump(&read).unwrap();
    cell.run_until(TICKS, enrolled);
    let record = cell.shard(1);
    assert_eq!(record.attempts, read.value().attempts + 1);
    run(&mut cell, record.standby, TICKS, |cell| {
        marked(&cell.volume(1), record.owner)
    });
    let (survey, _) = cell.tick();
    assert_eq!(row(&survey), ((ShardState::Protected, None), None));
    cell.restart();
    cell.tick();
    take_over(&cell, 1);
    cell.run_until(TICKS, enrolled);
    hand_over(&mut cell);
    let (survey, _) = cell.tick();
    assert_eq!(row(&survey).0, BOUND, "the new loop's second move");
}

/// A shard the directory lists again starts a new count.
#[test]
fn a_shard_the_directory_lists_again_reads_as_a_first_read() {
    let (mut cell, ..) = at_the_bound(2);
    let listed = cell.fixture.listing.clone();
    let listed = listed.unwrap_or_else(|| super::directory::listing(6, 2));
    relist(&mut cell, |shards| {
        shards.retain(|entry| entry.shard != shard(1))
    });
    cell.tick();
    relist(&mut cell, |shards| shards.clone_from(&listed.shards));
    let (survey, _) = cell.tick();
    assert_eq!(row(&survey).1, None);
    hand_over(&mut cell);
    let (survey, _) = cell.tick();
    assert_ne!(row(&survey).0, BOUND, "one move");
    hand_over(&mut cell);
    let (survey, _) = cell.tick();
    assert_eq!(row(&survey).0, BOUND, "two moves");
}

#[test]
fn a_new_active_volume_starts_a_new_count() {
    let (mut cell, [.., third], _) = at_the_bound(1);
    let next = VolumeId::new("vol-0f").unwrap();
    let mut copy = cell.volume(1);
    copy.volume = next;
    let key = Key::Volume(next);
    let mut store = cell.store().clone();
    let written = store.write(&key, &Write::Create(copy.encoded(&key).unwrap()));
    assert!(matches!(written, Written::Committed(_)), "{written:?}");
    cell.fixture.world.volume(next, in_use());
    cell.fixture.world.attach(next, instance(third.get()));
    plant_shard(&cell, 1, |record| record.active = next);
    let (survey, _) = cell.tick();
    let (state, moved) = row(&survey);
    assert!(state != BOUND && moved.is_none(), "{state:?}");
}

#[test]
fn a_return_to_the_first_owner_counts_and_the_plan_names_it_where_no_other_host_is_left() {
    let (mut cell, first) = zone(1);
    let second = hand_over(&mut cell);
    for number in 1..=6 {
        let bystander = Host::new(number).unwrap();
        if bystander != first && bystander != second {
            cell.drain(bystander);
        }
    }
    cell.run_until(TICKS, enrolled);
    assert_eq!(cell.shard(1).standby, Some(first));
    assert_eq!(hand_over(&mut cell), first);
    let (survey, _) = cell.tick();
    assert_eq!(row(&survey).0, BOUND);
}

#[test]
fn a_lost_owner_s_fresh_need_passes_the_bound() {
    let (mut cell, owners, last_us) = at_the_bound(1);
    cell.lose(owners[2].get());
    let mut fresh = false;
    for _ in 0..TICKS {
        let (survey, _) = cell.tick();
        let (state, moved) = row(&survey);
        let count = MOVES_MAX;
        assert_eq!(moved, Some(Moved { count, last_us }));
        fresh |= matches!(state.0, ShardState::Enrolling { .. });
        if cell.shard(1).standby.is_some() {
            break;
        }
    }
    let named = cell.shard(1).standby.expect("a fresh host");
    assert!(fresh && named != owners[2], "{named:?}");
}

#[test]
fn a_served_tenure_keeps_a_timed_failure_and_the_failure_s_age_keeps_the_marks() {
    for served in [true, false] {
        let (mut cell, first) = zone(1);
        let second = hand_over(&mut cell);
        let moved_us = cell.now_us;
        cell.run_until(40, |cell| {
            slot_host(cell, 1).is_some_and(|host| host != second)
        });
        let held = slot_host(&cell, 1).unwrap();
        let failed = |cell: &Cell| cell.zone.survey.slots.failed(shard(1), held);
        let owned = |cell: &Cell| cell.zone.survey.slots.owned(shard(1), first);
        while !failed(&cell) {
            held_round(&mut cell, held);
            assert!(cell.now_us < moved_us + MOVE_WINDOW_US);
        }
        assert!(owned(&cell));
        if served {
            let record = cell.shard(1);
            round(&mut cell, second, &[serving(&record)]);
            assert!(failed(&cell) && !owned(&cell));
        } else {
            while failed(&cell) {
                cell.tick();
            }
            assert!(owned(&cell) && cell.now_us < moved_us + MOVE_WINDOW_US);
        }
    }
}

#[test]
fn two_handoffs_in_an_hour_count_as_moves_and_each_served_tenure_resets_the_count() {
    let (mut cell, _) = zone(1);
    let started_us = cell.now_us;
    for handoff in 0..2 {
        cell.run_until(TICKS, enrolled);
        let target = take_over(&cell, 1);
        let record = cell.shard(1);
        let survey = round(&mut cell, target, &[serving(&record)]);
        let (state, moved) = row(&survey);
        assert!(
            state != BOUND && moved.is_none(),
            "served handoff {handoff}"
        );
    }
    for _ in 0..2 {
        cell.run_until(TICKS, enrolled);
        take_over(&cell, 1);
    }
    let (survey, _) = cell.tick();
    assert_eq!(row(&survey).0, BOUND);
    assert!(cell.now_us < started_us + MOVE_WINDOW_US);
    let record = cell.shard(1);
    let survey = round(&mut cell, record.owner, &[serving(&record)]);
    let (state, moved) = row(&survey);
    assert!(state != BOUND && moved.is_none());
}

#[test]
fn the_loop_s_parts_give_the_moved_unserved_row_its_control_pair() {
    use crate::failover::report::alarm_tests::controls::{self, Twin};
    use crate::failover::report::alarm_tests::fired_on_parts;
    let parts = |serves: bool| {
        let (mut cell, ..) = at_the_bound(1);
        let record = cell.shard(1);
        let entries: &[VolumeEntry] = if serves { &[serving(&record)] } else { &[] };
        let mut parts = Vec::new();
        for _ in 0..3 {
            let round = publishing_tick(&mut cell, Some((record.owner, entries)));
            cell.actuate(&round.survey);
            cell.after_actuate();
            parts.push(round.part);
        }
        parts
    };
    let (fault, clean) = (parts(false), parts(true));
    let counts = Twin {
        fault: fault[2].moved_unserved,
        clean: clean[2].moved_unserved,
    };
    assert_eq!(counts, controls::moved_unserved());
    assert_eq!(fired_on_parts("moved-unserved", &fault), 1);
    assert_eq!(fired_on_parts("moved-unserved", &clean), 0);
}
