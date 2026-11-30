//! The zone loop over a shard whose record states `Instance` or `Attached` reach, with the owner's host lost and
//! the active volume unlisted or in `error`: over a run longer than the configured loss run, with every shard read,
//! the loop plans no step for the shard and writes none of its records, while the same fixture at `Shared` reach
//! plans the replacement and writes its receipt.

use std::collections::BTreeMap;

use crate::failover::loss::Phase;
use crate::failover::records::{Reach, Record, ShardRecord};
use crate::failover::standbys::{Attach, Census, Population};
use crate::failover::zone_loop::evidence::{VolumeJudgement, loss_run};
use crate::failover::zone_loop::plan::{Step, Survey};
use crate::failover::zone_loop::status::ShardState;
use crate::host::duties::tests::rewrite;
use crate::storage::store::Key;

use super::actuate::Cell;
use super::observe::{ZONE, error, id, owner_of, volume};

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
    let shards = &survey.observation.zone.as_ref().unwrap().shards;
    let view = shards.iter().find(|view| view.shard == id(1)).unwrap();
    view.records.as_ref().unwrap().as_ref().unwrap().judgement
}

fn lost_owner(reach: Reach, unlisted: bool) -> Cell {
    let mut cell = Cell::new(HOSTS, 1);
    rewrite::<ShardRecord>(cell.store(), Key::Shard(id(1)), |record| ShardRecord {
        reach,
        ..record
    });
    assert_eq!(cell.shard(1).reach, reach);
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
    for reach in [Reach::Instance, Reach::Attached] {
        for unlisted in [false, true] {
            let mut cell = lost_owner(reach, unlisted);
            let (surveys, before) = run(&mut cell);
            for (tick, survey) in surveys.iter().enumerate() {
                assert_no_plan(
                    survey,
                    &format!("{reach:?} unlisted {unlisted} tick {tick}"),
                );
            }
            assert_no_writes(&cell, &before, &format!("{reach:?} unlisted {unlisted}"));
            let last = surveys.last().unwrap();
            assert!(last.observation.complete.store, "every shard read");
            assert!(!last.plan.holds.warm_up);
            if !unlisted {
                let run = loss_run(cell.bounds.config().loss_ticks);
                assert!(
                    judgement(last).streak >= run,
                    "{reach:?}: {:?}",
                    judgement(last)
                );
            }
            cell.clean();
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
    let replace = |survey: &Survey| {
        (survey.plan.steps.iter())
            .any(|step| matches!(step, Step::Replace { shard, .. } if *shard == id(1)))
    };
    assert!(surveys.iter().any(replace));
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

fn states(surveys: &[Survey]) -> Vec<ShardState> {
    let row = |survey: &Survey| {
        let found = survey.plan.shards.iter().find(|plan| plan.shard == id(1));
        found
            .map(|row| row.state)
            .expect("a plan row for shard 1 on every tick")
    };
    surveys.iter().map(row).collect()
}

#[test]
fn an_unlisted_volume_leaves_a_shared_shard_its_fresh_need_and_a_single_reach_shard_none() {
    let mut shared = lost_owner(Reach::Shared, true);
    let (surveys, _) = run(&mut shared);
    assert!(
        states(&surveys).contains(&ShardState::NoCandidate),
        "{:?}",
        states(&surveys)
    );
    for reach in [Reach::Instance, Reach::Attached] {
        let mut single = lost_owner(reach, true);
        let (surveys, _) = run(&mut single);
        let seen = states(&surveys);
        assert_eq!(seen.len(), TICKS, "{reach:?}: a row on every tick");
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

fn replaces(survey: &Survey) -> bool {
    (survey.plan.steps.iter())
        .any(|step| matches!(step, Step::Replace { shard, .. } if *shard == id(1)))
}

#[test]
fn a_stored_receipt_beside_a_single_reach_shard_drives_no_replacement() {
    for reach in [Reach::Instance, Reach::Attached] {
        for phase in [Phase::Open, Phase::Issued, Phase::Created(volume(9))] {
            let mut cell = lost_owner(reach, false);
            let seeded = seed_receipt(&cell, phase);
            let (surveys, before) = run(&mut cell);
            for (tick, survey) in surveys.iter().enumerate() {
                assert_no_plan(survey, &format!("{reach:?} {phase:?} tick {tick}"));
            }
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
    assert!(surveys.iter().any(replaces));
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

fn replaces_shard_2(surveys: &[Survey]) -> bool {
    surveys.iter().any(|survey| {
        (survey.plan.steps.iter())
            .any(|step| matches!(step, Step::Replace { shard, .. } if *shard == id(2)))
    })
}

#[test]
fn an_unlisted_instance_device_leaves_a_lost_shared_neighbor_its_replacement() {
    let mut cell = beside_a_lost_shared_shard(Reach::Instance, true);
    let (surveys, before) = run(&mut cell);
    assert!(replaces_shard_2(&surveys));
    let open = ShardState::Replacing { phase: Phase::Open };
    assert!(states_of_2(&surveys).contains(&open));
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

fn states_of_2(surveys: &[Survey]) -> Vec<ShardState> {
    let row = |survey: &Survey| {
        (survey.plan.shards.iter())
            .find(|plan| plan.shard == id(2))
            .map(|row| row.state)
    };
    surveys.iter().filter_map(row).collect()
}

#[test]
fn an_unlisted_or_impaired_attached_volume_holds_a_lost_shared_neighbor() {
    for (unlisted, held) in [
        (true, ShardState::LossUnconfirmed),
        (false, ShardState::ReplacementHeld),
    ] {
        let mut cell = beside_a_lost_shared_shard(Reach::Attached, unlisted);
        let (surveys, _) = run(&mut cell);
        let seen = states_of_2(&surveys);
        assert!(seen.contains(&held), "unlisted {unlisted}: {seen:?}");
        let open = ShardState::Replacing { phase: Phase::Open };
        assert!(!seen.contains(&open), "unlisted {unlisted}: {seen:?}");
        assert_eq!(cell.fixture.world.provider.calls, 0, "unlisted {unlisted}");
        cell.clean();
    }
}
