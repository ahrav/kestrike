//! The zone loop over a shard whose record states `Instance` or `Attached` reach, with the owner's host lost and
//! the active volume unlisted or in `error`: over a run longer than the configured loss run, with every shard read,
//! the loop plans no step for the shard and writes none of its records, while the same fixture at `Shared` reach
//! plans the replacement and writes its receipt.

use std::collections::BTreeMap;

use crate::failover::loss::{Decision, Evidence, Health, Phase, Receipt, single_reach};
use crate::failover::records::{Reach, Record, ShardRecord};
use crate::failover::standbys::{Attach, Census, Entry, Population};
use crate::failover::zone_loop::actuate::{Outcome, Reason, Verdict};
use crate::failover::zone_loop::evidence::{VolumeJudgement, loss_run};
use crate::failover::zone_loop::observe::ShardRecords;
use crate::failover::zone_loop::plan::{Step, Survey};
use crate::failover::zone_loop::replace::Replaced;
use crate::failover::zone_loop::status::ShardState;
use crate::host::duties::tests::rewrite;
use crate::storage::store::Key;
use crate::storage::store::sim::Arm;

use super::actuate::{Cell, census_of, hosts_of, owner};
use super::config::config_of;
use super::observe::{S, ZONE, condition, error, id, in_use, owner_of, volume};
use super::world::Event;

const HOSTS: u64 = 6;
const TICKS: usize = 40;

fn commits(cell: &Cell) -> BTreeMap<Key, usize> {
    let held = cell.store().0.borrow();
    held.keys()
        .map(|key| (*key, held.commit_count(key)))
        .collect()
}

fn written(cell: &Cell, before: &BTreeMap<Key, usize>) -> Vec<Key> {
    let after = commits(cell);
    let moved =
        (after.iter()).filter(|(key, count)| before.get(*key).copied().unwrap_or(0) != **count);
    moved.map(|(key, _)| *key).collect()
}

fn assert_no_plan(survey: &Survey, context: &str) {
    let row = survey.plan.shards.iter().find(|plan| plan.shard == id(1));
    let state = row.map(|row| row.state);
    assert!(
        state.is_some_and(|state| !matches!(state, ShardState::Unobserved(_))),
        "the planner assessed shard 1: {context}: {state:?}"
    );
    let found = planned(survey);
    assert!(
        found.is_empty(),
        "a single-reach shard plans no step: {context}: {found:?}"
    );
}

fn assert_no_writes(cell: &Cell, before: &BTreeMap<Key, usize>, context: &str) {
    let moved = written(cell, before);
    assert!(
        moved.is_empty(),
        "a single-reach shard writes no record: {context}: {moved:?}"
    );
}

fn planned(survey: &Survey) -> Vec<String> {
    let mut found: Vec<String> = (survey.plan.steps.iter())
        .filter(|step| step.shard() == id(1))
        .map(|step| format!("{step:?}"))
        .collect();
    let row = survey.plan.shards.iter().find(|plan| plan.shard == id(1));
    let state = row.map(|row| row.state);
    if matches!(
        state,
        Some(ShardState::Replacing { .. } | ShardState::Enrolling { .. })
    ) {
        found.push(format!("{state:?}"));
    }
    found
}

fn judgement(survey: &Survey) -> VolumeJudgement {
    records(survey, 1).judgement
}

fn loss_evidence(survey: &Survey, ticks: u32) -> Option<(ShardRecord, Evidence)> {
    let zone = survey.observation.zone.as_ref().unwrap();
    let census = zone.census.as_ref().unwrap();
    let unread = (zone.shards.iter())
        .filter(|view| view.unread(census))
        .count();
    let records = records(survey, 1);
    Evidence::volume(records, ticks, unread).map(|evidence| (records.record, evidence))
}

fn records(survey: &Survey, number: u32) -> &ShardRecords {
    let zone = survey.observation.zone.as_ref().unwrap();
    let view = zone.shards.iter().find(|view| view.shard == id(number));
    view.unwrap().records.as_ref().unwrap().as_ref().unwrap()
}

const AHEAD_OF_NEIGHBOR: usize = 5;

fn tick_with_neighbor_unread(cell: &mut Cell) -> Survey {
    for _ in 0..AHEAD_OF_NEIGHBOR {
        cell.store().schedule(Arm::Pass);
    }
    cell.store().schedule(Arm::Unavailable);
    let survey = cell.tick().0;
    cell.store().0.borrow_mut().unschedule();
    let zone = survey.observation.zone.as_ref().unwrap();
    let read: Vec<bool> = (zone.shards.iter())
        .map(|view| view.records.is_ok())
        .collect();
    assert_eq!(read, [true, false], "premise: shard 2 alone is unread");
    survey
}

fn attached_pair(loss_ticks: u32) -> Cell {
    let mut config = config_of(8);
    config.loss_ticks = loss_ticks;
    let mut cell = Cell::with(HOSTS, 2, true, config.validate().unwrap());
    for shard in [1, 2] {
        rewrite::<ShardRecord>(cell.store(), Key::Shard(id(shard)), |record| ShardRecord {
            reach: Reach::Attached,
            ..record
        });
    }
    cell.fixture.world.volume(volume(1), error());
    cell
}

fn view_of(survey: &Survey) -> (Option<Health>, bool, u32) {
    let judged = judgement(survey);
    (judged.health, judged.complete, judged.streak)
}

#[test]
fn a_lost_volume_is_evidence_from_the_zone_s_own_row_once_its_run_completes_and_for_that_shard_alone()
 {
    let ticks = 3;
    let mut cell = attached_pair(ticks);
    assert_eq!(cell.bounds.config().loss_ticks, ticks);
    let lost = Some(Health::Lost);
    let first = cell.tick().0;
    assert!(
        loss_evidence(&first, ticks).is_none(),
        "one view is no complete run: {:?}",
        judgement(&first)
    );
    let unread = tick_with_neighbor_unread(&mut cell);
    assert!(!view_of(&unread).1, "an unread neighbor ends the run");
    assert!(loss_evidence(&unread, ticks).is_none());
    for views in [1, 2] {
        let short = cell.tick().0;
        assert_eq!(
            view_of(&short),
            (lost, true, views),
            "the listing's error run is complete and the run of complete views is short"
        );
        assert!(
            loss_evidence(&short, ticks).is_none(),
            "{views} complete views are no run of {ticks}"
        );
    }
    let survey = cell.tick().0;
    assert_eq!(view_of(&survey), (lost, true, ticks));
    let neighbor = records(&survey, 2);
    let (neighbor, judged) = (neighbor.record, neighbor.judgement);
    let (record, evidence) =
        loss_evidence(&survey, ticks).expect("the view that completes the run gives evidence");
    assert_eq!(record.active, volume(1));
    assert_eq!(
        (judged.health, judged.complete),
        (Some(Health::Available), true),
        "the second shard of the observation reads healthy on a complete view: {judged:?}"
    );
    assert_eq!(
        (neighbor.shard, neighbor.active, neighbor.reach),
        (id(2), volume(2), Reach::Attached)
    );
    assert_eq!(
        single_reach(&neighbor, &evidence),
        Decision::Retain,
        "the healthy shard of the same observation retains"
    );
    assert!(matches!(
        single_reach(&record, &evidence),
        Decision::Provision(request) if request.generation.get() == record.generation.get() + 1
    ));
    let unread = tick_with_neighbor_unread(&mut cell);
    assert_eq!(
        (view_of(&unread).0, view_of(&unread).1),
        (lost, false),
        "the volume stays lost while the neighbor is unread"
    );
    assert!(
        loss_evidence(&unread, ticks).is_none(),
        "a tick with an unread shard gives no evidence"
    );
    let again = cell.tick().0;
    assert_eq!(
        (view_of(&again), judgement(&again).confirmed),
        ((lost, true, 1), true),
        "premise: the loop holds the loss confirmed while its run of complete views begins again"
    );
    assert!(
        loss_evidence(&again, ticks).is_none(),
        "a loss confirmed ahead of the unread shard gives no evidence until its run completes again"
    );
    cell.restart();
    for view in 1..ticks {
        let restarted = cell.tick().0;
        assert!(
            loss_evidence(&restarted, ticks).is_none(),
            "a restarted loop begins its run again, view {view}: {:?}",
            judgement(&restarted)
        );
    }
    let rebuilt = cell.tick().0;
    assert_eq!(view_of(&rebuilt), (lost, true, ticks));
    assert!(loss_evidence(&rebuilt, ticks).is_some());
    (cell.fixture.world.volumes).retain(|listed| listed.volume != volume(2));
    let unlisted = cell.tick().0;
    assert_eq!(
        (view_of(&unlisted).0, view_of(&unlisted).1),
        (lost, false),
        "a listing that omits the neighbor's volume leaves the view incomplete"
    );
    assert!(
        loss_evidence(&unlisted, ticks).is_none(),
        "a volume of the zone with no health value gives no evidence"
    );
    cell.clean();
}

fn lost_owner(reach: Reach, unlisted: bool) -> Cell {
    let cell = Cell::new(HOSTS, 1);
    let attempts = cell.shard(1).attempts;
    lost_owner_at(cell, reach, unlisted, attempts)
}

fn lost_owner_at(mut cell: Cell, reach: Reach, unlisted: bool, attempts: u32) -> Cell {
    rewrite::<ShardRecord>(cell.store(), Key::Shard(id(1)), |record| ShardRecord {
        reach,
        attempts,
        ..record
    });
    assert_eq!(
        (cell.shard(1).reach, cell.shard(1).attempts),
        (reach, attempts)
    );
    cell.lose(owner_of(1, HOSTS).get());
    match unlisted {
        true => (cell.fixture.world.volumes).retain(|listed| listed.volume != volume(1)),
        false => cell.fixture.world.volume(volume(1), error()),
    }
    cell
}

fn run(cell: &mut Cell) -> (Vec<Survey>, BTreeMap<Key, usize>) {
    let before = commits(cell);
    let surveys = (0..TICKS).map(|_| cell.tick().0).collect();
    (surveys, before)
}

#[test]
fn the_loop_plans_nothing_for_a_single_reach_shard_whose_owner_is_lost() {
    let rows = [(0, ShardState::Initial), (1, ShardState::StandbyUnknown)];
    for reach in [Reach::Instance, Reach::Attached] {
        for unlisted in [false, true] {
            for (attempts, retained) in rows {
                let context = format!("{reach:?} unlisted {unlisted} attempts {attempts}");
                let fresh = Cell::new(HOSTS, 1);
                let mut cell = lost_owner_at(fresh, reach, unlisted, attempts);
                let (surveys, before) = run(&mut cell);
                for (tick, survey) in surveys.iter().enumerate() {
                    assert_no_plan(survey, &format!("{context} tick {tick}"));
                }
                assert_no_writes(&cell, &before, &context);
                let last = surveys.last().unwrap();
                assert!(last.observation.complete.store, "every shard read");
                assert!(!last.plan.holds.warm_up);
                if !unlisted {
                    let run = loss_run(cell.bounds.config().loss_ticks);
                    assert!(
                        judgement(last).streak >= run,
                        "{context}: {:?}",
                        judgement(last)
                    );
                    let row = last.plan.shards.iter().find(|plan| plan.shard == id(1));
                    assert_eq!(
                        (judgement(last).health, row.map(|row| row.state)),
                        (Some(Health::Lost), Some(retained)),
                        "{context}: the row of a retained shard behind its complete loss run"
                    );
                }
                cell.clean();
            }
        }
    }
}

#[test]
fn the_same_fixture_with_shared_reach_plans_the_replacement() {
    let mut cell = lost_owner(Reach::Shared, false);
    let (surveys, before) = run(&mut cell);
    let replacing = surveys.iter().any(|survey| {
        let row = survey.plan.shards.iter().find(|plan| plan.shard == id(1));
        row.is_some_and(|row| row.state == ShardState::Replacing { phase: Phase::Open })
    });
    assert!(replacing);
    assert!(replaces(&surveys, 1));
    assert!(written(&cell, &before).contains(&Key::Replacement(id(1))));
}

#[test]
#[should_panic(expected = "a single-reach shard plans no step: planted")]
fn a_survey_row_planted_as_replacing_trips_the_loop_check() {
    let mut cell = lost_owner(Reach::Instance, false);
    let (surveys, _) = run(&mut cell);
    let mut planted = surveys.last().unwrap().clone();
    assert!(
        planned(&planted).is_empty(),
        "the unplanted survey plans nothing"
    );
    let row = planted
        .plan
        .shards
        .iter_mut()
        .find(|plan| plan.shard == id(1));
    row.unwrap().state = ShardState::Replacing { phase: Phase::Open };
    assert_no_plan(&planted, "planted");
}

/// Negative control for the store check: a census entry written for the single-reach shard shows as a written key.
#[test]
#[should_panic(expected = "a single-reach shard writes no record: planted census")]
fn negative_control_a_planted_census_entry_trips_the_store_check() {
    let mut cell = lost_owner(Reach::Instance, false);
    let before = commits(&cell);
    let record = cell.shard(1);
    let census = Population { cap: 8 }
        .admit(
            &Census::empty(ZONE),
            &record,
            &crate::failover::standbys::tests::roomy(crate::failover::sim::host(3)),
            Attach::Open,
            |_| None,
            |_| false,
        )
        .unwrap()
        .unwrap();
    let mut client = crate::storage::store_tests::client(cell.store());
    client.create(Key::Standbys(ZONE), census).unwrap();
    cell.tick();
    assert_no_writes(&cell, &before, "planted census");
}

fn states(surveys: &[Survey], number: u32) -> Vec<ShardState> {
    let state = |survey: &Survey| super::survey::state_of(&survey.plan, number).0;
    surveys.iter().map(state).collect()
}

#[test]
fn an_unlisted_volume_leaves_a_shared_shard_its_fresh_need_and_a_single_reach_shard_none() {
    let mut shared = lost_owner(Reach::Shared, true);
    let (surveys, _) = run(&mut shared);
    assert!(
        states(&surveys, 1).contains(&ShardState::NoCandidate),
        "{:?}",
        states(&surveys, 1)
    );
    for reach in [Reach::Instance, Reach::Attached] {
        let mut single = lost_owner(reach, true);
        let (surveys, _) = run(&mut single);
        let seen = states(&surveys, 1);
        assert!(
            seen.iter()
                .all(|state| *state == ShardState::StandbyUnknown),
            "{reach:?}: {seen:?}"
        );
    }
}

fn seed_receipt(cell: &Cell, phase: Phase) -> crate::failover::loss::Receipt {
    let record = cell.shard(1);
    let next = record.generation.get().checked_add(1).unwrap();
    let receipt = crate::failover::loss::Receipt {
        request: crate::failover::loss::Request {
            namespace: record.namespace,
            shard: id(1),
            generation: crate::net::ownership::ShardGeneration::new(next).unwrap(),
        },
        layout: cell.bounds.config().replacement,
        attempt: 1,
        phase,
        held: false,
        released: false,
    };
    let mut client = super::actuate::reconciler_client(cell.store());
    client
        .create(Key::Replacement(id(1)), receipt.clone())
        .unwrap();
    receipt
}

fn store_created(cell: &mut Cell, phase: Phase) {
    if let Phase::Created(made) = phase {
        let layout = cell.bounds.config().replacement;
        let mut reconciler = super::observe::reconciler(cell.store());
        reconciler.provision(made, layout).unwrap();
        cell.fixture.world.volume(made, in_use());
    }
}

fn replaces(surveys: &[Survey], number: u32) -> bool {
    let replace = |step: &Step| matches!(step, Step::Replace { shard, .. } if *shard == id(number));
    (surveys.iter()).any(|survey| survey.plan.steps.iter().any(replace))
}

#[test]
fn a_stored_receipt_beside_a_single_reach_shard_drives_no_replacement() {
    for reach in [Reach::Instance, Reach::Attached] {
        for phase in [Phase::Open, Phase::Issued, Phase::Created(volume(9))] {
            let mut cell = lost_owner(reach, false);
            let seeded = seed_receipt(&cell, phase);
            store_created(&mut cell, phase);
            let (surveys, before) = run(&mut cell);
            for (tick, survey) in surveys.iter().enumerate() {
                assert_no_plan(survey, &format!("{reach:?} {phase:?} tick {tick}"));
            }
            let last = surveys.last().unwrap();
            assert!(
                last.observation.complete.store,
                "{reach:?} {phase:?}: every shard read"
            );
            judgement(last);
            assert_no_writes(&cell, &before, &format!("{reach:?} {phase:?}"));
            assert_eq!(cell.fixture.world.provider.calls, 0, "{reach:?} {phase:?}");
            let held = cell
                .store()
                .0
                .borrow()
                .current(&Key::Replacement(id(1)))
                .cloned();
            let stored = crate::failover::loss::Receipt::decode(&held.unwrap().value).unwrap();
            assert_eq!(stored, seeded, "{reach:?} {phase:?}");
            cell.clean();
        }
    }
}

#[test]
fn the_same_stored_receipt_beside_a_shared_shard_drives_the_replacement() {
    let mut cell = lost_owner(Reach::Shared, false);
    seed_receipt(&cell, Phase::Open);
    let (surveys, before) = run(&mut cell);
    assert!(replaces(&surveys, 1));
    assert!(cell.fixture.world.provider.calls > 0);
    assert!(written(&cell, &before).contains(&Key::Replacement(id(1))));
}

fn beside_a_lost_shared_shard(reach: Reach, unlisted: bool) -> Cell {
    let mut cell = Cell::new(HOSTS, 2);
    rewrite::<ShardRecord>(cell.store(), Key::Shard(id(1)), |record| ShardRecord {
        reach,
        ..record
    });
    cell.lose(owner_of(2, HOSTS).get());
    cell.fixture.world.volume(volume(2), error());
    match unlisted {
        true => (cell.fixture.world.volumes).retain(|listed| listed.volume != volume(1)),
        false => cell.fixture.world.volume(volume(1), error()),
    }
    cell
}

#[test]
fn an_unlisted_instance_device_leaves_a_lost_shared_neighbor_its_replacement() {
    let mut cell = beside_a_lost_shared_shard(Reach::Instance, true);
    let (surveys, before) = run(&mut cell);
    assert!(replaces(&surveys, 2));
    let open = ShardState::Replacing { phase: Phase::Open };
    assert!(states(&surveys, 2).contains(&open));
    assert!(cell.fixture.world.provider.calls > 0);
    let moved = written(&cell, &before);
    let own = [
        Key::Shard(id(1)),
        Key::Replacement(id(1)),
        Key::Volume(cell.shard(1).active),
    ];
    assert!(
        own.iter().all(|key| !moved.contains(key)),
        "shard 1 keeps its records: {moved:?}"
    );
    assert_eq!(cell.shard(1).reach, Reach::Instance);
}

#[test]
fn an_unlisted_or_impaired_attached_volume_holds_a_lost_shared_neighbor() {
    for (unlisted, held) in [
        (true, ShardState::LossUnconfirmed),
        (false, ShardState::ReplacementHeld),
    ] {
        let mut cell = beside_a_lost_shared_shard(Reach::Attached, unlisted);
        let (surveys, _) = run(&mut cell);
        let seen = states(&surveys, 2);
        assert!(seen.contains(&held), "unlisted {unlisted}: {seen:?}");
        let open = ShardState::Replacing { phase: Phase::Open };
        assert!(!seen.contains(&open), "unlisted {unlisted}: {seen:?}");
        assert_eq!(cell.fixture.world.provider.calls, 0, "unlisted {unlisted}");
        cell.clean();
    }
}

#[test]
fn a_listed_row_in_error_under_an_instance_devices_name_holds_a_lost_shared_neighbor() {
    let mut cell = beside_a_lost_shared_shard(Reach::Instance, false);
    let (surveys, _) = run(&mut cell);
    let seen = states(&surveys, 2);
    assert!(seen.contains(&ShardState::ReplacementHeld), "{seen:?}");
    let open = ShardState::Replacing { phase: Phase::Open };
    assert!(!seen.contains(&open), "{seen:?}");
    assert_eq!(cell.fixture.world.provider.calls, 0);
    cell.clean();
}

#[test]
fn a_stored_receipt_beside_a_single_reach_shard_takes_no_hold_while_a_neighbor_is_lost() {
    for reach in [Reach::Instance, Reach::Attached] {
        let mut cell = beside_a_lost_shared_shard(reach, false);
        let seeded = seed_receipt(&cell, Phase::Open);
        let (surveys, before) = run(&mut cell);
        for (tick, survey) in surveys.iter().enumerate() {
            assert_no_plan(survey, &format!("{reach:?} tick {tick}"));
        }
        let moved = written(&cell, &before);
        let own = [
            Key::Shard(id(1)),
            Key::Replacement(id(1)),
            Key::Volume(cell.shard(1).active),
        ];
        assert!(
            own.iter().all(|key| !moved.contains(key)),
            "{reach:?}: shard 1 keeps its records: {moved:?}"
        );
        let held = (cell.store().0.borrow())
            .current(&Key::Replacement(id(1)))
            .cloned();
        let stored = crate::failover::loss::Receipt::decode(&held.unwrap().value).unwrap();
        assert_eq!(stored, seeded, "{reach:?}");
        assert!(!stored.held, "{reach:?}");
        cell.clean();
    }
}

fn attaching(step: &Step) -> bool {
    matches!(step, Step::Attach { .. })
}

fn attach_of(outcomes: &[Outcome]) -> Outcome {
    *(outcomes.iter())
        .find(|outcome| attaching(&outcome.step))
        .expect("the survey planned a standby attach")
}

#[test]
fn a_standby_attach_planned_before_the_record_reads_single_reach_sends_no_request() {
    for reach in [Reach::Shared, Reach::Instance, Reach::Attached] {
        let mut cell = Cell::new(HOSTS, 1);
        let survey = cell.planned(attaching);
        rewrite::<ShardRecord>(cell.store(), Key::Shard(id(1)), |record| ShardRecord {
            reach,
            ..record
        });
        let calls = cell.attach_calls().len();
        let before = commits(&cell);
        let outcome = attach_of(&cell.actuate(&survey));
        if reach == Reach::Shared {
            assert_eq!(outcome.verdict, Verdict::Advance);
            assert_eq!(cell.attach_calls().len(), calls + 1);
            continue;
        }
        assert_eq!(
            (outcome.verdict, outcome.reply),
            (Verdict::Wait(Reason::Moved), None),
            "{reach:?}"
        );
        assert_eq!(cell.attach_calls().len(), calls, "{reach:?}");
        assert_no_writes(&cell, &before, &format!("{reach:?}"));
        cell.clean();
    }
}

#[test]
fn a_lost_hosts_unenrolled_attach_beside_a_single_reach_record_is_left_as_recorded() {
    for reach in [Reach::Shared, Reach::Instance, Reach::Attached] {
        let mut config = config_of(8);
        config.attach_stuck_us = 120 * S;
        let mut cell = Cell::with(HOSTS, 1, true, config.validate().unwrap());
        cell.run_until(40, |cell| hosts_of(&cell.volume(1)).len() == 2);
        let stuck = hosts_of(&cell.volume(1))[1];
        cell.unenrolled.push(stuck.get());
        assert_eq!(cell.shard(1).standby, None);
        rewrite::<ShardRecord>(cell.store(), Key::Shard(id(1)), |record| ShardRecord {
            reach,
            ..record
        });
        cell.lose(stuck.get());
        let (surveys, before) = run(&mut cell);
        let reclaims = |survey: &Survey| {
            (survey.plan.steps.iter()).any(|step| {
                matches!(
                    step,
                    Step::End { .. } | Step::Detach { .. } | Step::ReleaseAttach { .. }
                )
            })
        };
        if reach == Reach::Shared {
            assert!(surveys.iter().any(reclaims));
            assert!(written(&cell, &before).contains(&Key::Volume(volume(1))));
            continue;
        }
        for (tick, survey) in surveys.iter().enumerate() {
            assert!(!reclaims(survey), "{reach:?} tick {tick}");
        }
        assert_no_writes(&cell, &before, &format!("{reach:?}"));
        assert_eq!(hosts_of(&cell.volume(1)).len(), 2, "{reach:?}");
        cell.clean();
    }
}

type Wanted = fn(&Replaced) -> bool;

/// The first tick of the `Shared` lost-owner fixture whose replace step reports `wanted`.
fn tick_of(wanted: Wanted) -> usize {
    let mut cell = lost_owner(Reach::Shared, false);
    for tick in 0..2 * TICKS {
        let (_, outcomes) = cell.tick();
        let reported = |outcome: &Outcome| outcome.replaced.as_ref().is_some_and(wanted);
        if outcomes.iter().any(reported) {
            return tick;
        }
    }
    panic!("no replace step of the Shared fixture reported the effect");
}

#[test]
fn a_replacement_attach_planned_before_the_record_reads_single_reach_waits_moved() {
    let recorded: Wanted = |replaced| *replaced == Replaced::Recorded;
    let requested: Wanted = |replaced| matches!(replaced, Replaced::Requested(_));
    for (stage, wanted) in [("record", recorded), ("request", requested)] {
        let at = tick_of(wanted);
        for reach in [Reach::Instance, Reach::Attached] {
            let case = format!("{stage} at tick {at}, {reach:?}");
            let mut cell = lost_owner(Reach::Shared, false);
            for _ in 0..at {
                cell.tick();
            }
            let survey = cell.survey();
            rewrite::<ShardRecord>(cell.store(), Key::Shard(id(1)), |record| ShardRecord {
                reach,
                ..record
            });
            let calls = cell.attach_calls().len();
            let before = commits(&cell);
            let outcomes = cell.actuate(&survey);
            let replace = (outcomes.iter())
                .find(|o| matches!(o.step, Step::Replace { shard, .. } if shard == id(1)))
                .expect("the survey planned the replace step");
            assert_eq!(
                (replace.verdict, replace.replaced),
                (Verdict::Wait(Reason::Moved), None),
                "{case}"
            );
            assert_eq!(cell.attach_calls().len(), calls, "{case}");
            assert_no_writes(&cell, &before, &case);
        }
    }
}

/// A census entry for shard 1 under host 4 at the record's target, then the owner's bump, which leaves the entry at
/// an earlier `E`, and the loss of the entry's host.
fn stale_slot(cell: &mut Cell) -> Entry {
    let record = cell.shard(1);
    let census = Population { cap: 8 }
        .admit(
            &Census::empty(ZONE),
            &record,
            &crate::failover::standbys::tests::roomy(crate::failover::sim::host(4)),
            Attach::Open,
            |_| None,
            |_| false,
        )
        .unwrap()
        .unwrap();
    let mut client = crate::storage::store_tests::client(cell.store());
    client.create(Key::Standbys(ZONE), census).unwrap();
    let mut owner = owner(cell.store());
    let read = owner.read::<ShardRecord>(Key::Shard(id(1))).unwrap();
    owner.bump(&read).unwrap();
    cell.lose(4);
    census_of(cell.store()).unwrap().slot(id(1)).unwrap()
}

fn releases_slot(survey: &Survey) -> bool {
    (survey.plan.steps.iter())
        .any(|step| matches!(step, Step::Release { shard, .. } if *shard == id(1)))
}

#[test]
fn a_stale_census_entry_beside_a_single_reach_shard_is_neither_released_nor_written() {
    for reach in [Reach::Instance, Reach::Attached] {
        for unlisted in [false, true] {
            let case = format!("{reach:?} unlisted {unlisted}");
            let mut cell = lost_owner(reach, unlisted);
            let planted = stale_slot(&mut cell);
            assert_ne!(planted.target.attempts, cell.shard(1).attempts, "{case}");
            let (surveys, before) = run(&mut cell);
            for (tick, survey) in surveys.iter().enumerate() {
                assert_no_plan(survey, &format!("{case} tick {tick}"));
            }
            assert_no_writes(&cell, &before, &case);
            let last = surveys.last().unwrap();
            assert!(last.observation.complete.store && !last.plan.holds.warm_up);
            assert_eq!(
                census_of(cell.store()).unwrap().slot(id(1)),
                Some(planted),
                "{case}"
            );
            cell.clean();
        }
    }
}

#[test]
fn the_same_stale_census_entry_beside_a_shared_shard_is_released() {
    let mut cell = lost_owner(Reach::Shared, false);
    stale_slot(&mut cell);
    let (surveys, before) = run(&mut cell);
    assert!(surveys.iter().any(releases_slot));
    assert!(written(&cell, &before).contains(&Key::Standbys(ZONE)));
}

fn unnamed(survey: &Survey) -> Option<u32> {
    survey.observation.zone.as_ref().unwrap().unnamed
}

#[test]
fn a_listed_active_volume_in_error_is_no_unnamed_volume_of_a_single_reach_shard() {
    for reach in [Reach::Instance, Reach::Attached] {
        let mut cell = lost_owner(reach, false);
        let (surveys, _) = run(&mut cell);
        let counts: Vec<Option<u32>> = surveys.iter().map(unnamed).collect();
        assert!(
            counts.iter().all(|count| *count == Some(0)),
            "{reach:?}: {counts:?}"
        );
        cell.clean();
    }
    let mut shared = lost_owner(Reach::Shared, false);
    assert_eq!(unnamed(&shared.tick().0), Some(0));
}

#[test]
fn a_listed_impaired_active_volume_outside_an_error_run_is_no_unnamed_volume_at_any_reach() {
    use crate::failover::zone_loop::evidence::{ListedVolumeState, VolumeStatus};
    let impaired = condition(ListedVolumeState::InUse, VolumeStatus::Impaired);
    for reach in [Reach::Shared, Reach::Instance, Reach::Attached] {
        let mut cell = Cell::new(HOSTS, 1);
        rewrite::<ShardRecord>(cell.store(), Key::Shard(id(1)), |record| ShardRecord {
            reach,
            ..record
        });
        cell.fixture.world.volume(volume(1), impaired);
        cell.fixture.world.volume(volume(7), impaired);
        let mut reconciler = super::observe::reconciler(cell.store());
        let layout = cell.bounds.config().replacement;
        reconciler.provision(volume(7), layout).unwrap();
        let (surveys, _) = run(&mut cell);
        for (tick, survey) in surveys.iter().enumerate() {
            assert_eq!(unnamed(survey), Some(1), "{reach:?} tick {tick}");
            assert!(
                !judgement(survey).complete,
                "{reach:?} tick {tick}: the call made no lookup"
            );
        }
        cell.clean();
    }
}

#[test]
fn a_created_receipts_impaired_volume_is_unnamed_beside_single_reach_and_named_beside_shared() {
    use crate::failover::zone_loop::evidence::{ListedVolumeState, VolumeStatus};
    let phase = Phase::Created(volume(9));
    let impaired = condition(ListedVolumeState::InUse, VolumeStatus::Impaired);
    for reach in [Reach::Instance, Reach::Attached] {
        let mut cell = Cell::new(HOSTS, 1);
        rewrite::<ShardRecord>(cell.store(), Key::Shard(id(1)), |record| ShardRecord {
            reach,
            ..record
        });
        seed_receipt(&cell, phase);
        store_created(&mut cell, phase);
        cell.fixture.world.volume(volume(9), impaired);
        let (surveys, _) = run(&mut cell);
        for (tick, survey) in surveys.iter().enumerate() {
            assert_eq!(unnamed(survey), Some(1), "{reach:?} tick {tick}");
            assert_no_plan(survey, &format!("{reach:?} tick {tick}"));
        }
    }
    let mut shared = Cell::new(HOSTS, 1);
    seed_receipt(&shared, phase);
    store_created(&mut shared, phase);
    shared.fixture.world.volume(volume(9), impaired);
    assert_eq!(unnamed(&shared.survey()), Some(0));
}

#[test]
fn a_later_generation_receipt_beside_a_single_reach_shard_alone_starts_no_lookup() {
    let read_by = |reach: Reach, phase: Option<Phase>| {
        let mut cell = Cell::new(HOSTS, 1);
        rewrite::<ShardRecord>(cell.store(), Key::Shard(id(1)), |record| ShardRecord {
            reach,
            ..record
        });
        if let Some(phase) = phase {
            let seeded = seed_receipt(&cell, phase);
            assert!(seeded.request.generation > cell.shard(1).generation);
        }
        cell.fixture.world.log.borrow_mut().clear();
        let (surveys, before) = run(&mut cell);
        let context = format!("{reach:?} {phase:?}");
        for (tick, survey) in surveys.iter().enumerate() {
            assert!(!judgement(survey).complete, "{context} tick {tick}");
            assert_no_plan(survey, &format!("{context} tick {tick}"));
        }
        assert_no_writes(&cell, &before, &context);
        reads(&cell)
    };
    for reach in [Reach::Instance, Reach::Attached] {
        let alone = read_by(reach, None);
        assert!(alone.contains(&Key::Replacement(id(1))), "{reach:?}");
        for phase in [Phase::Open, Phase::Issued] {
            assert_eq!(read_by(reach, Some(phase)), alone, "{reach:?} {phase:?}");
        }
    }
    for phase in [Phase::Open, Phase::Issued] {
        let mut shared = Cell::new(HOSTS, 1);
        seed_receipt(&shared, phase);
        assert!(judgement(&shared.tick().0).complete, "{phase:?}");
    }
}

#[test]
fn the_same_created_receipt_beside_a_shared_shard_reads_replacing() {
    let phase = Phase::Created(volume(9));
    let mut cell = lost_owner(Reach::Shared, false);
    seed_receipt(&cell, phase);
    store_created(&mut cell, phase);
    let survey = cell.survey();
    assert_eq!(states(&[survey], 1), [ShardState::Replacing { phase }]);
}

/// Shard 2 `Shared` with its owner lost and its volume in error, shard 1's volume healthy, an issued receipt of a
/// later generation stored beside shard 1, and a listed volume in error that no record names.
fn issued_beside_a_lost_shared_shard(reach: Reach) -> (Cell, crate::failover::loss::Receipt) {
    let mut cell = beside_a_lost_shared_shard(reach, false);
    cell.fixture.world.volume(volume(1), in_use());
    cell.fixture.world.volume(volume(7), error());
    let seeded = seed_receipt(&cell, Phase::Issued);
    (cell, seeded)
}

#[test]
fn an_issued_receipt_beside_a_single_reach_shard_leaves_a_lost_shared_neighbor_its_replacement() {
    for reach in [Reach::Instance, Reach::Attached] {
        let (mut cell, seeded) = issued_beside_a_lost_shared_shard(reach);
        let (surveys, _) = run(&mut cell);
        assert!(replaces(&surveys, 2), "{reach:?}");
        for (tick, survey) in surveys.iter().enumerate() {
            assert_no_plan(survey, &format!("{reach:?} tick {tick}"));
        }
        let held = (cell.store().0.borrow())
            .current(&Key::Replacement(id(1)))
            .cloned();
        let stored = crate::failover::loss::Receipt::decode(&held.unwrap().value).unwrap();
        assert_eq!(stored, seeded, "{reach:?}");
    }
}

#[test]
fn the_same_issued_receipt_beside_a_shared_shard_leaves_the_neighbors_loss_unconfirmed() {
    let (mut cell, _) = issued_beside_a_lost_shared_shard(Reach::Shared);
    let (surveys, _) = run(&mut cell);
    let seen = states(&surveys, 2);
    assert!(seen.contains(&ShardState::LossUnconfirmed), "{seen:?}");
    assert!(!replaces(&surveys, 2), "{seen:?}");
}

/// Returns the keys the loop read since the fixture's log was last cleared.
fn reads(cell: &Cell) -> Vec<Key> {
    let events = cell.fixture.world.events();
    let read = |seen: &Event| match seen {
        Event::Read(key) => Some(*key),
        _ => None,
    };
    events.iter().filter_map(read).collect()
}

fn omitted_after_its_receipt_read(reach: Reach, seen: Phase) -> (Cell, Vec<Survey>, Vec<Key>) {
    let mut cell = beside_a_lost_shared_shard(reach, false);
    cell.fixture.world.volume(volume(1), in_use());
    cell.fixture.world.volume(volume(7), error());
    seed_receipt(&cell, seen);
    for _ in 0..3 {
        let survey = cell.survey();
        assert_eq!(survey.observation.zone.as_ref().unwrap().shards.len(), 2);
        cell.now_us += 10 * S;
    }
    let mut reduced = cell.fixture.listing.clone().unwrap();
    reduced.shards.retain(|entry| entry.shard == id(2));
    reduced.version += 1;
    cell.fixture.listing = Some(reduced);
    rewrite::<Receipt>(cell.store(), Key::Replacement(id(1)), |receipt| Receipt {
        phase: Phase::Issued,
        ..receipt
    });
    cell.fixture.world.log.borrow_mut().clear();
    let (surveys, _) = run(&mut cell);
    for survey in &surveys {
        assert_eq!(survey.observation.zone.as_ref().unwrap().shards.len(), 1);
    }
    let read = reads(&cell);
    (cell, surveys, read)
}

/// After the directory omits an `Instance` or `Attached` shard whose receipt read `Open` or `Issued` while listed,
/// `issuers` excludes the shard and the loop's reads skip its receipt.
#[test]
fn an_omitted_single_reach_shard_whose_receipt_read_open_or_issued_is_no_remembered_issuer() {
    for reach in [Reach::Instance, Reach::Attached] {
        for seen in [Phase::Open, Phase::Issued] {
            let (cell, surveys, read) = omitted_after_its_receipt_read(reach, seen);
            let context = format!("{reach:?}, last read {seen:?}");
            assert!(!cell.zone.issuers.contains(&id(1)), "{context}");
            assert!(!read.contains(&Key::Replacement(id(1))), "{context}");
            let neighbor = states(&surveys, 2);
            assert!(replaces(&surveys, 2), "{context}: {neighbor:?}");
            assert!(
                !neighbor.contains(&ShardState::LossUnconfirmed),
                "{context}: {neighbor:?}"
            );
            assert!(cell.fixture.world.provider.calls > 0, "{context}");
            let held = (cell.store().0.borrow())
                .current(&Key::Replacement(id(1)))
                .cloned();
            let stored = Receipt::decode(&held.unwrap().value).unwrap();
            assert_eq!(stored.phase, Phase::Issued, "{context}");
        }
    }
}

/// A `Shared` shard whose receipt read `Open` or `Issued` while listed stays in `issuers` after the directory omits
/// it, and each round rereads its receipt.
#[test]
fn the_same_omitted_shared_shard_stays_a_remembered_issuer_and_leaves_the_neighbors_loss_unconfirmed()
 {
    for seen in [Phase::Open, Phase::Issued] {
        let (cell, surveys, read) = omitted_after_its_receipt_read(Reach::Shared, seen);
        assert!(cell.zone.issuers.contains(&id(1)), "last read {seen:?}");
        let rereads = (read.iter()).filter(|key| **key == Key::Replacement(id(1)));
        assert_eq!(rereads.count(), TICKS, "last read {seen:?}");
        let neighbor = states(&surveys, 2);
        assert!(
            (neighbor.iter()).all(|state| *state == ShardState::LossUnconfirmed),
            "last read {seen:?}: {neighbor:?}"
        );
        assert!(!replaces(&surveys, 2), "last read {seen:?}");
        assert_eq!(cell.fixture.world.provider.calls, 0, "last read {seen:?}");
    }
}

/// Shard 2 `Shared` with its owner lost and its volume in error, shard 1's volume healthy, and beside shard 1 a
/// receipt of a later generation that records a created volume the store holds no record of.
fn created_without_a_record_beside_a_lost_shared_shard(reach: Reach) -> Cell {
    let mut cell = beside_a_lost_shared_shard(reach, false);
    cell.fixture.world.volume(volume(1), in_use());
    seed_receipt(&cell, Phase::Created(volume(9)));
    cell
}

#[test]
fn a_created_receipt_with_no_volume_record_beside_a_single_reach_shard_leaves_every_shard_read() {
    for reach in [Reach::Instance, Reach::Attached] {
        let mut cell = created_without_a_record_beside_a_lost_shared_shard(reach);
        let (surveys, _) = run(&mut cell);
        for (tick, survey) in surveys.iter().enumerate() {
            assert_no_plan(survey, &format!("{reach:?} tick {tick}"));
        }
        assert!(replaces(&surveys, 2), "{reach:?}");
        assert!(surveys.last().unwrap().observation.complete.store);
    }
}

#[test]
fn the_same_created_receipt_beside_a_shared_shard_leaves_its_shard_unread_and_the_neighbor_waiting()
{
    let mut cell = created_without_a_record_beside_a_lost_shared_shard(Reach::Shared);
    let (surveys, _) = run(&mut cell);
    let unread = |state: &ShardState| matches!(state, ShardState::Unobserved(_));
    assert!(states(&surveys, 1).iter().all(unread));
    assert!(!replaces(&surveys, 2));
}

/// A zone of two shards at one in-flight enrollment, with a census entry for shard 1 under host 5 at the record's
/// own target.
fn slot_at_target(reach: Reach) -> Cell {
    let mut config = config_of(8);
    config.enroll_inflight_max = 1;
    let cell = Cell::with(HOSTS, 2, true, config.validate().unwrap());
    rewrite::<ShardRecord>(cell.store(), Key::Shard(id(1)), |record| ShardRecord {
        reach,
        ..record
    });
    let census = Population { cap: 8 }
        .admit(
            &Census::empty(ZONE),
            &cell.shard(1),
            &crate::failover::standbys::tests::roomy(crate::failover::sim::host(5)),
            Attach::Open,
            |_| None,
            |_| false,
        )
        .unwrap()
        .unwrap();
    let mut client = crate::storage::store_tests::client(cell.store());
    client.create(Key::Standbys(ZONE), census).unwrap();
    cell
}

fn reserves(survey: &Survey, number: u32) -> bool {
    (survey.plan.steps.iter())
        .any(|step| matches!(step, Step::Reserve { shard, .. } if *shard == id(number)))
}

#[test]
fn a_census_entry_at_the_target_of_a_single_reach_shard_holds_no_in_flight_unit() {
    for reach in [Reach::Instance, Reach::Attached] {
        let mut cell = slot_at_target(reach);
        let (surveys, _) = run(&mut cell);
        assert_eq!(surveys[0].plan.inflight, 0, "{reach:?}");
        assert!(
            surveys.iter().any(|survey| reserves(survey, 2)),
            "{reach:?}"
        );
        assert!(cell.shard(2).standby.is_some(), "{reach:?}");
        assert!(census_of(cell.store()).unwrap().slot(id(1)).is_some());
    }
}

#[test]
fn the_same_census_entry_beside_a_shared_shard_holds_the_in_flight_unit() {
    let mut cell = slot_at_target(Reach::Shared);
    let (surveys, _) = run(&mut cell);
    assert_eq!(surveys[0].plan.inflight, 1);
    let first = surveys.iter().position(|survey| reserves(survey, 2));
    assert!(first.is_some_and(|tick| tick > 3), "{first:?}");
}
