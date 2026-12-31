use crate::failover::reconcile::{Binding, Reconciler, StandbyGate};
use crate::failover::records::{ERA, Host, ShardRecord, VolumeId};
use crate::failover::report::alarm_tests::fired_on_parts;
use crate::failover::report::status::ZonePart;
use crate::failover::report::{Ended, Metadata, Phase, RecordedRole, Refusal, VolumeEntry};
use crate::failover::sim::host;
use crate::failover::standbys::{Need, Population};
use crate::failover::zone_loop::plan::{Step, Survey};
use crate::failover::zone_loop::slot::{MOVE_WINDOW_US, MOVES_MAX, STALE_SERVES, UNCOUNTED};
use crate::failover::zone_loop::sources::Unreachable;
use crate::failover::zone_loop::status::{Blocker, Moved, ShardState};
use crate::host::duties::tests::rewrite;
use crate::storage::store::{Key, Outcome as Written, Store, Tracked, Write};
use crate::storage::store_tests::target_now;

use super::actuate::{
    Cell, owner as owner_client, plant_shard, reconciler_client, relist, shard, take_over,
};
use super::deposed::serving;
use super::directory::instance;
use super::observe::{S, ZONE, in_use};
use super::slot_host::{part_tick, publishing_tick};
use super::successor::held_round;
use super::takeover_fence::{TICKS, enrolled, marked, run};
use super::units::slot_host;

pub(super) type Row = (ShardState, Option<Blocker>);

pub(super) const BOUND: Row = (ShardState::NoCandidate, Some(Blocker::MoveBound));

pub(super) fn zone(shards: u32) -> (Cell, Host) {
    zone_beside(shards, &[])
}

/// The zone of [`zone`], whose directory lists the hosts of `drained` as draining from the loop's first tick on.
pub(super) fn zone_beside(shards: u32, drained: &[Host]) -> (Cell, Host) {
    let mut cell = Cell::new(6, shards);
    cell.fixture.waiting = true;
    cell.fixture.owners_serve = false;
    drained.iter().for_each(|&host| cell.drain(host));
    cell.run_until(120, enrolled);
    let owner = cell.shard(1).owner;
    (cell, owner)
}

pub(super) fn row(survey: &Survey) -> (Row, Option<Moved>) {
    let mut rows = survey.status().shards.iter();
    let status = rows.find(|status| status.shard == shard(1)).unwrap();
    ((status.state, status.blocker), status.moved)
}

pub(super) fn enrolls(survey: &Survey) -> bool {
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
    let (mut cell, owners, last_us) = at_the_bound(1);
    let deadline = last_us + 3_600 * S;
    let marks = |cell: &Cell| owners.map(|host| cell.zone.survey.slots.owned(shard(1), host));
    while cell.now_us < deadline {
        let at_us = cell.now_us;
        let (survey, _) = cell.tick();
        assert_eq!(row(&survey).0, BOUND, "at {at_us}");
    }
    assert_eq!(cell.now_us, deadline);
    cell.now_us -= 1;
    assert_eq!(row(&cell.survey()).0, BOUND, "1 us ahead of the hour");
    assert_eq!(marks(&cell), [true; 3]);
    cell.now_us += 1;
    let (survey, _) = cell.tick();
    let (state, moved) = row(&survey);
    assert!(matches!(state.0, ShardState::Enrolling { .. }), "{state:?}");
    assert_eq!(moved, Some(Moved { count: 0, last_us }));
    assert_eq!(marks(&cell), [false; 3]);
    cell.run_until(TICKS, enrolled);
    let named = part_tick(&mut cell);
    let blocked = named.part.blockers[Blocker::MoveBound.position()];
    assert_eq!((blocked, named.part.moved_unserved), (0, 1));
    cell.actuate(&named.survey);
    cell.after_actuate();
    hand_over(&mut cell);
    let last_us = cell.now_us;
    let (survey, _) = cell.tick();
    let (state, moved) = row(&survey);
    assert_ne!(state, BOUND, "one change behind the hour");
    assert_eq!(moved, Some(Moved { count: 1, last_us }));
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

#[test]
fn a_tenure_in_phase_serving_ends_the_bound_where_its_entry_withholds_hits_or_states_a_refusal() {
    let denials: [fn(&mut VolumeEntry); 2] = [
        |entry| entry.withheld = true,
        |entry| entry.refusal = Some(Refusal::ReportTimeout),
    ];
    for deny in denials {
        let (mut cell, ..) = at_the_bound(1);
        let record = cell.shard(1);
        let mut entry = serving(&record);
        deny(&mut entry);
        let survey = round(&mut cell, record.owner, &[entry]);
        let (state, moved) = row(&survey);
        assert!(matches!(state.0, ShardState::Enrolling { .. }), "{state:?}");
        assert_eq!(moved, None);
    }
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
    let mut recovering = serving(&record);
    recovering.phase = Some(Phase::Recovering);
    let survey = round(&mut cell, third, &[recovering]);
    assert_eq!(row(&survey), held, "the owner's entry in another phase");
    let survey = stale_survey(&mut cell, &record);
    assert_eq!(row(&survey), held, "a report older than the fresh window");
    cell.silent.clear();
    let survey = round(&mut cell, third, &[serving(&record)]);
    assert_eq!(row(&survey).1, None, "the owner's next report");
}

fn stale_survey(cell: &mut Cell, record: &ShardRecord) -> Survey {
    cell.faults.borrow_mut().unread = Some(Key::Shard(shard(1)));
    let unread = publishing_tick(cell, Some((record.owner, &[serving(record)])));
    let (state, moved) = row(&unread.survey);
    assert!(matches!(state.0, ShardState::Unobserved(_)) && moved.is_some());
    assert_eq!(unread.part.moved_unserved, 1, "an unread shard");
    cell.actuate(&unread.survey);
    cell.after_actuate();
    let unlisted = (cell.zone).tick(Err(Unreachable), &mut cell.fixture.world, cell.now_us);
    assert_eq!(unlisted.part.moved_unserved, 1, "an unread directory");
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
    cell.run_until(60, enrolled);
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
    take_over(&cell, 1);
    let (survey, _) = cell.tick();
    assert_eq!(row(&survey).0, BOUND, "the first loop's second move");
    cell.restart();
    let (survey, _) = cell.tick();
    assert_eq!(row(&survey).1, None, "a new loop's first read");
    hand_over(&mut cell);
    let (survey, _) = cell.tick();
    assert_ne!(row(&survey).0, BOUND, "the new loop's first move");
    hand_over(&mut cell);
    let (survey, _) = cell.tick();
    assert_eq!(row(&survey).0, BOUND, "the new loop's second move");
}

/// A shard the directory lists again starts a new count.
#[test]
fn a_shard_the_directory_lists_again_reads_as_a_first_read() {
    for surveyed in [true, false] {
        let (mut cell, owners, _) = at_the_bound(2);
        cell.run_until(TICKS, |cell| cell.shard(2).standby.is_some());
        let kept = [cell.shard(2).owner, take_over(&cell, 2)];
        cell.tick();
        let history = |cell: &Cell| kept.map(|host| cell.zone.survey.slots.owned(shard(2), host));
        assert_eq!(history(&cell), [true; 2], "{surveyed}");
        let listed = cell.fixture.listing.clone().unwrap();
        relist(&mut cell, |shards| {
            shards.retain(|entry| entry.shard != shard(1))
        });
        if surveyed {
            cell.tick();
        } else {
            let directory = Ok(cell.fixture.directory());
            (cell.zone).observe(directory, &mut cell.fixture.world, cell.now_us);
        }
        relist(&mut cell, |shards| shards.clone_from(&listed.shards));
        let (survey, _) = cell.tick();
        let (state, moved) = row(&survey);
        assert!(state != BOUND && moved.is_none(), "{surveyed}: {state:?}");
        let marks = owners.map(|host| cell.zone.survey.slots.owned(shard(1), host));
        assert_eq!(marks, [false; 3], "{surveyed}");
        assert_eq!(history(&cell), [true; 2], "{surveyed}: the listed shard");
        hand_over(&mut cell);
        let (survey, _) = cell.tick();
        assert_ne!(row(&survey).0, BOUND, "{surveyed}: one move");
        hand_over(&mut cell);
        let (survey, _) = cell.tick();
        assert_eq!(row(&survey).0, BOUND, "{surveyed}: two moves");
    }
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
    hand_over(&mut cell);
    let (survey, _) = cell.tick();
    assert_ne!(row(&survey).0, BOUND, "one move on the new volume");
    hand_over(&mut cell);
    let (survey, _) = cell.tick();
    assert_eq!(row(&survey).0, BOUND, "two moves on the new volume");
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
        let need = Need::Fresh;
        fresh |= matches!(state.0, ShardState::Enrolling { need: held, .. } if held == need);
        if cell.shard(1).standby.is_some() {
            break;
        }
    }
    assert!(fresh && cell.shard(1).standby.is_some());
    hand_over(&mut cell);
    let count = MOVES_MAX + 1;
    let last_us = cell.now_us;
    let (survey, _) = cell.tick();
    assert_eq!(row(&survey), (BOUND, Some(Moved { count, last_us })));
}

#[test]
fn a_served_tenure_keeps_a_timed_failure_and_the_failure_s_age_keeps_the_marks() {
    for served in [true, false] {
        let (mut cell, first) = zone(1);
        let second = take_over(&cell, 1);
        let moved_us = cell.now_us;
        for number in 1..=6 {
            let bystander = Host::new(number).unwrap();
            if bystander != first && bystander != second {
                cell.drain(bystander);
            }
        }
        cell.fixture.stopped.insert((first.get(), 1));
        let failed = |cell: &Cell| cell.zone.survey.slots.failed(shard(1), first);
        let owned = |cell: &Cell| cell.zone.survey.slots.owned(shard(1), first);
        for _ in 0..200 {
            if failed(&cell) {
                break;
            }
            held_round(&mut cell, first);
        }
        assert!(failed(&cell) && owned(&cell), "one host holds both");
        if served {
            let record = cell.shard(1);
            round(&mut cell, second, &[serving(&record)]);
            assert!(failed(&cell) && !owned(&cell));
        } else {
            for _ in 0..200 {
                if !failed(&cell) {
                    break;
                }
                cell.tick();
            }
            assert!(!failed(&cell) && owned(&cell));
            assert!(cell.now_us < moved_us + MOVE_WINDOW_US);
        }
    }
}

#[test]
fn two_handoffs_in_an_hour_count_as_moves_and_each_served_tenure_resets_the_count() {
    let (mut cell, _) = zone(1);
    let started_us = cell.now_us;
    let target = take_over(&cell, 1);
    let record = cell.shard(1);
    let survey = round(&mut cell, target, &[serving(&record)]);
    let (state, moved) = row(&survey);
    assert!(state != BOUND && moved.is_none(), "a served handoff");
    cell.run_until(TICKS, enrolled);
    take_over(&cell, 1);
    let (survey, _) = cell.tick();
    assert_ne!(row(&survey).0, BOUND, "one handoff behind a served tenure");
    cell.run_until(TICKS, enrolled);
    take_over(&cell, 1);
    let (survey, _) = cell.tick();
    assert_eq!(row(&survey).0, BOUND, "two handoffs with no served tenure");
    assert!(cell.now_us < started_us + MOVE_WINDOW_US);
    let record = cell.shard(1);
    let survey = round(&mut cell, record.owner, &[serving(&record)]);
    let (state, moved) = row(&survey);
    assert!(state != BOUND && moved.is_none());
}

fn reserve(cell: &Cell, host: Host, lost: Host) {
    let gate = StandbyGate::qualified();
    let mut other = Reconciler::new(reconciler_client(cell.store()));
    let report = crate::failover::standbys::tests::roomy(host);
    let slot = other.reserve(
        &gate,
        &Population { cap: 8 },
        cell.bounds.bounds(),
        ZONE,
        shard(1),
        target_now(cell.store(), shard(1)),
        &report,
        |_| None,
        |_, _, held| held == lost,
    );
    assert_eq!(slot.unwrap().host(), host);
}

fn slot_at_the_bound() -> (Cell, Host, u64) {
    let (cell, owners, last_us) = at_the_bound(1);
    let mut hosts = (1..=6).filter_map(Host::new);
    let free = hosts.find(|host| !owners.contains(host)).unwrap();
    reserve(&cell, free, owners[2]);
    (cell, free, last_us)
}

fn enrolls_at_the_serving_report(cell: &mut Cell, free: Host, last_us: u64) {
    assert!(!cell.zone.survey.slots.failed(shard(1), free));
    let record = cell.shard(1);
    let survey = round(cell, record.owner, &[serving(&record)]);
    let (state, moved) = row(&survey);
    assert!(state != BOUND && moved.is_none(), "{state:?}");
    let window_end = last_us + MOVE_WINDOW_US;
    let ticks = ((window_end - cell.now_us) / (10 * S)) as usize - 1;
    cell.run_until(ticks, enrolled);
    assert!(cell.now_us < window_end);
    assert_eq!(cell.shard(1).standby, Some(free));
}

#[test]
fn a_slot_at_the_bound_holds_no_unit_and_times_out_no_host_and_enrolls_once_the_owner_serves() {
    let (mut cell, free, last_us) = slot_at_the_bound();
    let until = cell.now_us + cell.bounds.config().attach_stuck_us + 20 * S;
    while cell.now_us <= until {
        let (survey, _) = cell.tick();
        assert_eq!(row(&survey).0, BOUND);
        assert_eq!(survey.plan().inflight, 0);
        assert_eq!(slot_host(&cell, 1), Some(free));
    }
    enrolls_at_the_serving_report(&mut cell, free, last_us);
}

#[test]
fn a_slot_at_the_bound_times_out_no_host_over_an_unread_shard_census_or_directory() {
    for unread in [Some(Key::Shard(shard(1))), Some(Key::Standbys(ZONE)), None] {
        let (mut cell, free, last_us) = slot_at_the_bound();
        let (survey, _) = cell.tick();
        assert_eq!(row(&survey).0, BOUND, "{unread:?}");
        cell.faults.borrow_mut().unread = unread;
        let until = cell.now_us + cell.bounds.config().attach_stuck_us + 20 * S;
        let mut surveys = 0;
        while cell.now_us <= until {
            let survey = match unread {
                Some(_) => cell.tick().0,
                None => {
                    let world = &mut cell.fixture.world;
                    let survey = (cell.zone).survey(Err(Unreachable), world, cell.now_us);
                    cell.now_us += 10 * S;
                    survey
                }
            };
            let state = row(&survey).0.0;
            assert!(matches!(state, ShardState::Unobserved(_)), "{unread:?}");
            surveys += 1;
        }
        assert_eq!(surveys, 93, "{unread:?}");
        cell.faults.borrow_mut().unread = None;
        let (survey, _) = cell.tick();
        assert_eq!(row(&survey).0, BOUND, "{unread:?}");
        assert_eq!(slot_host(&cell, 1), Some(free), "{unread:?}");
        enrolls_at_the_serving_report(&mut cell, free, last_us);
    }
}

#[test]
fn a_reserved_slot_below_the_bound_times_out_no_host_over_an_unread_shard_census_or_directory() {
    for unread in [Some(Key::Shard(shard(1))), Some(Key::Standbys(ZONE)), None] {
        let mut cell = Cell::new(6, 1);
        cell.fixture.waiting = true;
        cell.run_until(20, |cell| slot_host(cell, 1).is_some());
        let free = slot_host(&cell, 1).unwrap();
        assert!(cell.volume(1).live(free).is_none(), "{unread:?}");
        let records = |survey: &Survey| {
            let of = |step: &Step| matches!(*step, Step::RecordAttach { host, .. } if host == free);
            survey.plan().steps.iter().any(of)
        };
        let survey = cell.survey();
        assert!(records(&survey), "{unread:?}: the slot's first survey");
        assert!(row(&survey).0 != BOUND, "{unread:?}");
        cell.now_us += 10 * S;
        cell.faults.borrow_mut().unread = unread;
        let until = cell.now_us + cell.bounds.config().attach_stuck_us + 20 * S;
        let mut surveys = 0;
        while cell.now_us <= until {
            let survey = match unread {
                Some(_) => cell.tick().0,
                None => {
                    let world = &mut cell.fixture.world;
                    let survey = (cell.zone).survey(Err(Unreachable), world, cell.now_us);
                    cell.now_us += 10 * S;
                    survey
                }
            };
            let state = row(&survey).0.0;
            assert!(matches!(state, ShardState::Unobserved(_)), "{unread:?}");
            surveys += 1;
        }
        assert_eq!(surveys, 93, "{unread:?}");
        cell.faults.borrow_mut().unread = None;
        let survey = cell.survey();
        let failed = survey.failed().contains(&(shard(1), free));
        assert!(
            !failed && records(&survey),
            "{unread:?}: the first whole read behind 930 s of surveys that gave the slot no step"
        );
        cell.run_until(30, enrolled);
        assert_eq!(cell.shard(1).standby, Some(free), "{unread:?}");
    }
}

#[test]
fn a_slot_host_s_recorded_attach_at_the_bound_is_not_ended_as_stuck() {
    let (mut cell, free, _) = slot_at_the_bound();
    cell.unenrolled.push(free.get());
    let active = cell.shard(1).active;
    let binding = Binding {
        instance: instance(free.get()),
        unbound: &[],
        listing: None,
        stated: &[],
    };
    let mut other = Reconciler::new(reconciler_client(cell.store()));
    let bounds = *cell.bounds.bounds();
    let gate = StandbyGate::qualified();
    let recorded = other.record_standby(&gate, shard(1), active, free, ERA, &bounds, &binding);
    recorded.unwrap();
    cell.fixture.world.attach(active, instance(free.get()));
    let attach = cell.volume(1).live(free);
    assert!(attach.is_some());
    let until = cell.now_us + cell.bounds.config().attach_stuck_us + 20 * S;
    while cell.now_us <= until {
        let (survey, _) = cell.tick();
        assert_eq!(row(&survey).0, BOUND);
        let ends = |step: &Step| matches!(*step, Step::End { host, .. } if host == free);
        assert!(!survey.plan().steps.iter().any(ends), "at {}", cell.now_us);
        assert_eq!(slot_host(&cell, 1), Some(free));
    }
    assert_eq!(cell.volume(1).live(free), attach);
    assert!(cell.volume(1).enrolled(free).is_none());
}

#[test]
fn one_move_older_than_the_window_counts_nothing_toward_the_bound() {
    let (mut cell, first) = zone(1);
    hand_over(&mut cell);
    let deadline = cell.now_us + 3_600 * S;
    let owned = |cell: &Cell| cell.zone.survey.slots.owned(shard(1), first);
    cell.run_until(TICKS, enrolled);
    let record = cell.shard(1);
    run(&mut cell, record.standby, TICKS, |cell| {
        marked(&cell.volume(1), record.owner)
    });
    while cell.now_us < deadline {
        cell.tick();
        assert!(owned(&cell));
    }
    take_over(&cell, 1);
    let (survey, _) = cell.tick();
    assert!(!owned(&cell));
    assert_ne!(row(&survey).0, BOUND, "one move in the hour");
    hand_over(&mut cell);
    let (survey, _) = cell.tick();
    assert_eq!(row(&survey).0, BOUND, "two moves in the hour");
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

fn holding(record: &ShardRecord) -> VolumeEntry {
    VolumeEntry {
        serving: None,
        phase: Some(Phase::Held),
        ..serving(record)
    }
}

fn began(record: &ShardRecord, phase: Phase, ended: Ended) -> VolumeEntry {
    VolumeEntry {
        phase: Some(phase),
        ended: Some(ended),
        ..VolumeEntry::unobserved(record.active, record.shard)
    }
}

fn shown(record: &ShardRecord) -> [VolumeEntry; 6] {
    [
        VolumeEntry {
            phase: Some(Phase::Starting),
            ..VolumeEntry::unobserved(record.active, record.shard)
        },
        holding(record),
        began(record, Phase::Starting, Ended::Held),
        began(record, Phase::Starting, Ended::Fault),
        began(record, Phase::Recovering, Ended::Rerun),
        VolumeEntry {
            role: Some(RecordedRole::Owner),
            metadata: Some(Metadata::Unsupported),
            ..began(record, Phase::Withdrawn, Ended::Held)
        },
    ]
}

#[test]
fn behind_a_takeover_a_successor_that_shows_a_hold_or_a_short_start_gets_no_standby() {
    for at in 0..6 {
        let (mut cell, first) = zone(1);
        let second = hand_over(&mut cell);
        let last_us = cell.now_us;
        let record = cell.shard(1);
        let shows = shown(&record)[at];
        let moved = Some(Moved { count: 1, last_us });
        for tick in 0..30 {
            let round = publishing_tick(&mut cell, Some((second, &[shows])));
            assert_eq!(row(&round.survey), (BOUND, moved), "{at}: tick {tick}");
            assert!(!enrolls(&round.survey), "{at}: tick {tick}");
            let blocked = round.part.blockers[Blocker::MoveBound.position()];
            assert_eq!((blocked, round.part.moved_unserved), (1, 1), "{at}");
            cell.actuate(&round.survey);
            cell.after_actuate();
            let held = cell.shard(1);
            assert_eq!((held.owner, held.standby), (second, None), "{at}");
        }
        let (survey, _) = cell.tick();
        assert_eq!(
            row(&survey),
            (BOUND, moved),
            "{at}: a report with no entry keeps what an earlier one showed"
        );
        assert!(second != first);
    }
}

#[test]
fn behind_a_takeover_a_successor_s_sealed_store_refusal_withholds_no_standby() {
    use crate::failover::restart::{Check, Failed};
    use crate::storage::page_coverage::FenceRefused;
    use crate::storage::store::StoreError;
    let shown_by = |check: Check| {
        let (mut cell, _) = zone(1);
        let second = hand_over(&mut cell);
        let record = cell.shard(1);
        let run = crate::host::link::tests::run(7);
        let last = crate::host::agent::tests::refused_final(&record, run, check);
        let sealed = last.entry.expect("the refusal's entry");
        let last_us = cell.now_us;
        let round = publishing_tick(&mut cell, Some((second, &[sealed])));
        let (state, moved) = row(&round.survey);
        let paged = (moved, round.part.moved_unserved) == (Some(Moved { count: 1, last_us }), 1);
        (state, enrolls(&round.survey), paged)
    };
    let store = [
        Check::Bump(StoreError::Unavailable),
        Check::Coverage(FenceRefused::Unresolved { page: 0 }),
    ];
    for check in store {
        let (state, enrolls, paged) = shown_by(check.clone());
        assert!(state != BOUND && enrolls, "{check:?}: {state:?}");
        assert!(paged, "{check:?}: the shard counts as moved and unserved");
    }
    let device = shown_by(Check::FirstReport(Failed(None)));
    assert_eq!(device, (BOUND, false, true), "a refusal at a device step");
}

/// A successor's reports in order. Each pair names the report's entry and states whether the row then reads
/// [`BOUND`].
type Shown<'a> = &'a [(&'a str, bool)];

/// Behind a takeover, a successor's sealed store-step refusal ends the hold that its `Starting` entry began. The
/// shard still counts as moved and unserved. A device hold survives the refusal, a later `Starting` entry begins
/// the hold again, and a second move reaches the move bound.
#[test]
fn a_successor_s_sealed_store_refusal_ends_the_hold_its_starting_entry_alone_began() {
    use crate::failover::restart::{Check, Failed};
    use crate::storage::page_coverage::FenceRefused;
    use crate::storage::store::StoreError;
    let entry = |record: &ShardRecord, name: &str| {
        let run = crate::host::link::tests::run(7);
        let sealed = |check| {
            let last = crate::host::agent::tests::refused_final(record, run, check);
            last.entry.expect("the refusal's entry")
        };
        match name {
            "starting" => shown(record)[0],
            "fault" => began(record, Phase::Starting, Ended::Fault),
            "device" => holding(record),
            "first-report" => sealed(Check::FirstReport(Failed(None))),
            "bump" => sealed(Check::Bump(StoreError::Unavailable)),
            "coverage" => sealed(Check::Coverage(FenceRefused::Unresolved { page: 0 })),
            other => panic!("{other}"),
        }
    };
    let runs = |history: Shown| {
        let (mut cell, _) = zone(1);
        let second = hand_over(&mut cell);
        let last_us = cell.now_us;
        let record = cell.shard(1);
        let moved = Some(Moved { count: 1, last_us });
        for (at, &(name, bound)) in history.iter().enumerate() {
            let shows = entry(&record, name);
            let round = publishing_tick(&mut cell, Some((second, &[shows])));
            let (state, unserved) = row(&round.survey);
            let read = (state == BOUND, !enrolls(&round.survey));
            assert_eq!(read, (bound, bound), "{history:?} at {at}: {state:?}");
            let paged = (unserved, round.part.moved_unserved);
            assert_eq!(paged, (moved, 1), "{history:?} at {at}");
            cell.actuate(&round.survey);
            cell.after_actuate();
        }
        cell
    };
    let ended: [Shown; 2] = [
        &[("starting", true), ("coverage", false)],
        &[("fault", true), ("bump", false)],
    ];
    for history in ended {
        let mut cell = runs(history);
        hand_over(&mut cell);
        let (survey, _) = cell.tick();
        assert_eq!(row(&survey).0, BOUND, "{history:?}: the second move");
    }
    let kept: [Shown; 4] = [
        &[("starting", true), ("coverage", false), ("starting", true)],
        &[("device", true), ("coverage", true), ("bump", true)],
        &[
            ("starting", true),
            ("first-report", true),
            ("coverage", true),
        ],
        &[("coverage", false), ("first-report", true), ("bump", true)],
    ];
    for history in kept {
        runs(history);
    }
}

#[test]
fn an_owner_s_matched_bump_hold_beside_a_predecessor_s_device_hold_withholds_no_standby() {
    use crate::host::agent::tests::{held_final, held_unsent_final};
    use crate::host::link::{Run, Status};
    type Built = fn(&ShardRecord, Run) -> Status;
    let shown_by = |own: Option<Built>| {
        let (mut cell, first) = zone(1);
        let second = hand_over(&mut cell);
        let record = cell.shard(1);
        let mut former = holding(&record);
        former.tenure = serving(&ShardRecord {
            attempts: record.attempts - 1,
            ..record
        })
        .tenure;
        let run = crate::host::link::tests::run(7);
        let own = own.map(|build| build(&record, run).entry.expect("the hold's entry"));
        let survey = cell.survey_of(|number| match number {
            of if of == second.get() => own.into_iter().collect(),
            of if of == first.get() => vec![former],
            _ => Vec::new(),
        });
        (row(&survey).0, enrolls(&survey))
    };
    let guarded = (ShardState::NoCandidate, Some(Blocker::DeviceFailureHold));
    assert_eq!(shown_by(None), (guarded, false), "an owner with no entry");
    let holds: [(&str, Built); 2] = [("unknown", held_final), ("unsent", held_unsent_final)];
    let rows = holds.map(|(bump, build)| {
        let ((_, blocker), enrolls) = shown_by(Some(build));
        (bump, blocker, enrolls)
    });
    let enrolled = [
        ("unknown", Some(Blocker::RestartHeld), true),
        ("unsent", None, true),
    ];
    assert_eq!(rows, enrolled);
}

#[test]
fn a_successor_in_its_first_load_gets_its_standby_and_a_later_hold_reads_move_bound_beside_it() {
    let (mut cell, _) = zone(1);
    let second = hand_over(&mut cell);
    let last_us = cell.now_us;
    let (survey, _) = cell.tick();
    let (state, moved) = row(&survey);
    assert!(state != BOUND && moved.is_none(), "{state:?}");
    cell.run_until(TICKS, enrolled);
    let record = cell.shard(1);
    let named = record.standby.expect("the standby of the first load");
    let survey = round(&mut cell, second, &[holding(&record)]);
    let moved = Some(Moved { count: 1, last_us });
    let held = (ShardState::Protected, Some(Blocker::DeviceFailureHold));
    assert_eq!(
        row(&survey),
        (held, moved),
        "an owner's device hold keeps its label"
    );
    let short = began(&record, Phase::Starting, Ended::Held);
    let survey = round(&mut cell, second, &[short]);
    let withheld = (ShardState::Protected, Some(Blocker::MoveBound));
    assert_eq!(row(&survey), (withheld, moved));
    let part = part_tick(&mut cell).part;
    assert_eq!(part.moved_unserved, 1);
    assert_eq!(
        cell.shard(1).standby,
        Some(named),
        "the named standby stays"
    );
}

#[test]
fn a_named_standby_the_listing_omits_keeps_its_attach_request_under_the_move_bound() {
    use super::world::AttachFault;
    use crate::failover::retire::Target;
    use crate::failover::zone_loop::status::EnrollPhase;
    let (mut cell, _) = zone(1);
    let second = hand_over(&mut cell);
    cell.run_until(TICKS, enrolled);
    let record = cell.shard(1);
    let named = record.standby.expect("the standby of the first load");
    let short = began(&record, Phase::Starting, Ended::Held);
    let survey = round(&mut cell, second, &[short]);
    let withheld = (ShardState::Protected, Some(Blocker::MoveBound));
    assert_eq!(row(&survey).0, withheld);
    let refusals = [AttachFault::Refuse; 512];
    cell.fixture.world.faults.attach.extend(refusals);
    cell.fixture
        .world
        .detach(record.active, instance(named.get()));
    let attach = Step::Attach {
        shard: shard(1),
        host: named,
        target: Target::of(&record),
    };
    let (need, phase) = (Need::Standby, EnrollPhase::Recorded);
    let host = named;
    let requesting = (ShardState::Enrolling { need, phase, host }, None);
    let bound = (cell.bounds.config().attach_stuck_us / (10 * S)) as usize;
    let mut rows = Vec::new();
    for tick in 0..bound + 12 {
        let (survey, _) = cell.tick();
        let attaches = |step: &&Step| matches!(step, Step::Attach { .. });
        let requests: Vec<&Step> = survey.plan().steps.iter().filter(attaches).collect();
        assert_eq!(requests, [&attach], "tick {tick}");
        rows.push(row(&survey).0);
    }
    assert_eq!(rows[bound], requesting, "inside the stuck bound");
    assert_eq!(rows[bound + 1..], [BOUND; 11], "past it");
    assert_eq!(cell.shard(1).standby, Some(named));
}

#[test]
fn the_predecessor_s_entry_a_missing_entry_and_a_stale_report_withhold_nothing() {
    let (mut cell, first) = zone(1);
    let second = hand_over(&mut cell);
    let record = cell.shard(1);
    let mut former = holding(&record);
    former.tenure = serving(&ShardRecord {
        attempts: record.attempts - 1,
        ..record
    })
    .tenure;
    let survey = round(&mut cell, first, &[former]);
    let (state, moved) = row(&survey);
    assert!(
        state != BOUND && moved.is_none(),
        "the predecessor: {state:?}"
    );
    let survey = round(&mut cell, second, &[]);
    let (state, moved) = row(&survey);
    assert!(state != BOUND && moved.is_none(), "no entry: {state:?}");

    cell.faults.borrow_mut().unread = Some(Key::Shard(shard(1)));
    let held = [holding(&record)];
    let unread = publishing_tick(&mut cell, Some((second, &held)));
    assert!(matches!(row(&unread.survey).0.0, ShardState::Unobserved(_)));
    cell.actuate(&unread.survey);
    cell.after_actuate();
    cell.silent.push(second.get());
    for _ in 0..4 {
        cell.tick();
    }
    cell.faults.borrow_mut().unread = None;
    let (survey, _) = cell.tick();
    let (state, moved) = row(&survey);
    assert!(
        state != BOUND && moved.is_none(),
        "a stale report: {state:?}"
    );
}

#[test]
fn a_served_tenure_ends_the_hold_and_a_later_hold_of_that_owner_withholds_nothing() {
    let (mut cell, _) = zone(1);
    let second = hand_over(&mut cell);
    let record = cell.shard(1);
    let survey = round(&mut cell, second, &[holding(&record)]);
    assert_eq!(row(&survey).0, BOUND);
    let survey = round(&mut cell, second, &[serving(&record)]);
    let (state, moved) = row(&survey);
    assert!(matches!(state.0, ShardState::Enrolling { .. }), "{state:?}");
    assert_eq!(moved, None);
    let survey = round(&mut cell, second, &[holding(&record)]);
    let (state, moved) = row(&survey);
    assert!(state != BOUND && moved.is_none(), "{state:?}");
}

#[test]
fn a_planned_transfer_s_target_that_shows_a_hold_keeps_its_standby_road() {
    let (mut cell, _) = zone(1);
    let target = take_over(&cell, 1);
    let record = cell.shard(1);
    let survey = round(&mut cell, target, &[holding(&record)]);
    let (state, moved) = row(&survey);
    assert!(state != BOUND && moved.is_none(), "{state:?}");
}

#[test]
fn a_lost_successor_s_fresh_need_passes_the_hold() {
    let (mut cell, _) = zone(1);
    let second = hand_over(&mut cell);
    let record = cell.shard(1);
    let survey = round(&mut cell, second, &[holding(&record)]);
    assert_eq!(row(&survey).0, BOUND);
    cell.lose(second.get());
    let mut fresh = false;
    for _ in 0..TICKS {
        let (survey, _) = cell.tick();
        let state = row(&survey).0.0;
        let need = Need::Fresh;
        fresh |= matches!(state, ShardState::Enrolling { need: held, .. } if held == need);
        if cell.shard(1).standby.is_some() {
            break;
        }
    }
    assert!(fresh && cell.shard(1).standby.is_some());
}

#[test]
fn a_new_loop_names_a_standby_and_holds_the_shard_behind_one_move_more() {
    let (mut cell, _) = zone(1);
    let second = hand_over(&mut cell);
    let record = cell.shard(1);
    let survey = round(&mut cell, second, &[holding(&record)]);
    assert_eq!(row(&survey).0, BOUND);
    cell.restart();
    let survey = round(&mut cell, second, &[holding(&record)]);
    let (state, moved) = row(&survey);
    assert!(state != BOUND && moved.is_none(), "a new loop: {state:?}");
    let third = hand_over(&mut cell);
    let record = cell.shard(1);
    let survey = round(&mut cell, third, &[holding(&record)]);
    assert_eq!(row(&survey).0, BOUND, "the new loop's first move");
    assert!(third != second);
}

pub(super) fn change_owner(cell: &Cell, to: Host) {
    rewrite::<ShardRecord>(cell.store(), Key::Shard(shard(1)), |record| ShardRecord {
        owner: to,
        standby: None,
        attempts: record.attempts + 1,
        ..record
    });
}

fn handed_and_returned(
    ticks: usize,
    (reports_from, instances_from): (usize, usize),
    serves: bool,
) -> Vec<ZonePart> {
    let (mut cell, first) = zone(1);
    let second = cell.shard(1).standby.expect("an enrolled standby");
    cell.restart();
    let hosts: Vec<Host> = (1..=cell.fixture.hosts).map(host).collect();
    let mut parts = Vec::new();
    for tick in 0..ticks {
        let unreachable = hosts.iter().copied().filter(|_| tick < reports_from);
        cell.fixture.world.faults.reports = unreachable.collect();
        cell.fixture.world.faults.instances = tick < instances_from;
        let record = cell.shard(1);
        let entries = [serving(&record)];
        let publisher = serves.then_some((record.owner, &entries[..]));
        let ran = publishing_tick(&mut cell, publisher);
        cell.actuate(&ran.survey);
        cell.after_actuate();
        parts.push(ran.part);
        match tick {
            0 => change_owner(&cell, second),
            1 => change_owner(&cell, first),
            _ => {}
        }
    }
    cell.fixture.world.faults.reports.clear();
    cell.fixture.world.faults.instances = false;
    cell.clean();
    parts
}

fn first_outside_the_hold(parts: &[ZonePart]) -> usize {
    let held = |part: &&ZonePart| part.flags.warm_up;
    parts.iter().take_while(held).count()
}

#[test]
fn a_handoff_and_its_return_under_the_warm_up_hold_page_nobody_while_the_loop_reads_no_report() {
    let parts = handed_and_returned(18, (usize::MAX, 0), false);
    assert_eq!(first_outside_the_hold(&parts), parts.len());
    let counted: Vec<u32> = parts.iter().map(|part| part.moved_unserved).collect();
    assert_eq!(counted[..3], [0, 0, 1], "the second change");
    assert!(counted[3..].iter().all(|&count| count == 1), "{counted:?}");
    assert_eq!(fired_on_parts("moved-unserved", &parts), 0);
    let mut bare = parts;
    bare.iter_mut().for_each(|part| part.flags.warm_up = false);
    assert_eq!(fired_on_parts("moved-unserved", &bare), 1);
}

#[test]
fn the_hold_s_end_pages_for_a_shard_that_is_still_unserved_on_the_first_status_outside_it() {
    for instances_from in [0, 9] {
        let parts = handed_and_returned(15, (6, instances_from), false);
        let out = first_outside_the_hold(&parts);
        assert_eq!(
            out,
            instances_from.max(6),
            "the first tick with each source"
        );
        assert_eq!(parts[out].moved_unserved, 1);
        assert_eq!(fired_on_parts("moved-unserved", &parts[..out]), 0);
        assert_eq!(fired_on_parts("moved-unserved", &parts[..=out]), 1);
        assert_eq!(fired_on_parts("moved-unserved", &parts), 1);
    }
}

#[test]
fn the_hold_s_end_pages_nobody_for_a_shard_whose_served_tenure_the_loop_read_inside_it() {
    let parts = handed_and_returned(15, (6, 9), true);
    let out = first_outside_the_hold(&parts);
    assert_eq!(out, 9);
    let counted: Vec<u32> = parts.iter().map(|part| part.moved_unserved).collect();
    assert_eq!(counted[2..7], [1; 5], "to the first report, a baseline");
    assert_eq!(counted[7..], [0; 8], "behind the report that advanced");
    assert_eq!(fired_on_parts("moved-unserved", &parts), 0);
}
