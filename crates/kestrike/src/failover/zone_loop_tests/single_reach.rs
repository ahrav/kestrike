//! The zone loop over a shard whose record states `Instance` or `Attached` reach, with the owner's host lost and
//! the active volume unlisted or in `error`: over a run longer than the configured loss run, with every shard read,
//! the loop plans no step for the shard and writes none of its records, while the same fixture at `Shared` reach
//! plans the replacement and writes its receipt.

use crate::failover::loss::Phase;
use crate::failover::records::{Reach, ShardRecord};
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

fn keys(cell: &Cell) -> Vec<Key> {
    let record = cell.shard(1);
    let mut keys = vec![
        Key::Standbys(ZONE),
        Key::Shard(id(1)),
        Key::Volume(record.active),
        Key::Replacement(id(1)),
    ];
    keys.extend((0..record.pages.get()).map(|page| Key::Page(id(1), page)));
    keys
}

fn commits(cell: &Cell) -> Vec<(Key, usize)> {
    let held = cell.store().0.borrow();
    let count = |key: Key| (key, held.commit_count(&key));
    keys(cell).into_iter().map(count).collect()
}

fn written(cell: &Cell, before: &[(Key, usize)]) -> Vec<Key> {
    let after = commits(cell);
    let moved = after
        .iter()
        .zip(before)
        .filter(|(now, then)| now.1 != then.1);
    moved.map(|(now, _)| now.0).collect()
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

fn run(cell: &mut Cell) -> (Vec<Survey>, Vec<(Key, usize)>) {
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
                let found = planned(survey);
                assert_eq!(
                    found,
                    Vec::<String>::new(),
                    "{reach:?} unlisted {unlisted} tick {tick}"
                );
            }
            assert_eq!(
                written(&cell, &before),
                Vec::<Key>::new(),
                "{reach:?} unlisted {unlisted}"
            );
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
fn a_survey_row_planted_as_replacing_trips_the_loop_check() {
    let mut cell = lost_owner(Reach::Instance, false);
    let (surveys, _) = run(&mut cell);
    let mut planted = surveys.last().unwrap().clone();
    assert_eq!(planned(&planted), Vec::<String>::new());
    let row = planted
        .plan
        .shards
        .iter_mut()
        .find(|plan| plan.shard == id(1));
    row.unwrap().state = ShardState::Replacing { phase: Phase::Open };
    assert_eq!(planned(&planted).len(), 1, "the planted control");
}

/// Negative control for the store check: a census entry written for the single-reach shard shows as a written key.
#[test]
#[should_panic(expected = "a single-reach shard takes no census entry")]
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
    assert_eq!(
        written(&cell, &before),
        Vec::<Key>::new(),
        "a single-reach shard takes no census entry"
    );
}

fn states(surveys: &[Survey]) -> Vec<ShardState> {
    let row = |survey: &Survey| {
        survey
            .plan
            .shards
            .iter()
            .find(|plan| plan.shard == id(1))
            .map(|row| row.state)
    };
    surveys.iter().filter_map(row).collect()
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
        assert!(
            seen.iter()
                .all(|state| *state == ShardState::StandbyUnknown),
            "{reach:?}: {seen:?}"
        );
    }
}
