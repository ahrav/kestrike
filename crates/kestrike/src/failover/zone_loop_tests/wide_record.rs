use std::collections::BTreeMap;

use crate::failover::records::{Ancestry, NamedCheckpoint, Reach, Record, ShardRecord, Suffix};
use crate::failover::report::Members;
use crate::failover::report::alarm_tests::fired_on_parts;
use crate::failover::report::status::{CLASSES, Class};
use crate::failover::zone_loop::plan::Survey;
use crate::failover::zone_loop::status::ShardState;
use crate::host::duties::tests::rewrite;
use crate::net::ownership::session_of;
use crate::storage::store::Key;

use super::actuate::Cell;
use super::observe::{error, id, volume};
use super::slot_host::part_tick;

const HOSTS: u64 = 6;
const TICKS: usize = 40;
const NARROW_END: u64 = 0xFFFF_FFFF;

fn chain_ending_at(cell: &Cell, end: u64) {
    rewrite::<ShardRecord>(cell.store(), Key::Shard(id(1)), |record| {
        let generation = u32::try_from(record.generation.get()).unwrap();
        let session = session_of(generation, 2);
        let suffix = Suffix {
            session,
            start: end - 8,
            certified: end - 8,
            end,
        };
        ShardRecord {
            checkpoint: Some(NamedCheckpoint {
                slot: 0,
                session,
                capture: 1,
                units: 1,
            }),
            cut: end - 8,
            ancestry: Ancestry::new(&[suffix]).unwrap(),
            ..record
        }
    });
}

fn stored_version(cell: &Cell) -> u16 {
    let held = cell.store().0.borrow();
    let item = held.current(&Key::Shard(id(1))).unwrap();
    u16::from_be_bytes([item.value[4], item.value[5]])
}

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

fn planned_for_shard_1(survey: &Survey) -> Vec<String> {
    let mut found: Vec<String> = (survey.plan().steps.iter())
        .chain(&survey.plan().refused)
        .filter(|step| step.shard() == id(1))
        .map(|step| format!("{step:?}"))
        .collect();
    let row = survey.plan().shards.iter().find(|plan| plan.shard == id(1));
    let state = row.map(|row| row.state);
    if matches!(
        state,
        Some(ShardState::Replacing { .. } | ShardState::Enrolling { .. })
    ) {
        found.push(format!("{state:?}"));
    }
    found
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum Owed {
    Designation,
    Enrollment,
    Replacement,
}

fn cell_of(owed: Owed, end: u64) -> (Cell, u16) {
    let mut cell = Cell::new(HOSTS, 1);
    if owed != Owed::Designation {
        cell.run_until(240, Cell::designated);
    }
    chain_ending_at(&cell, end);
    match owed {
        Owed::Designation => {}
        Owed::Enrollment => cell.lose(cell.shard(1).standby.unwrap().get()),
        Owed::Replacement => cell.fixture.world.volume(volume(1), error()),
    }
    let version = stored_version(&cell);
    (cell, version)
}

#[test]
fn the_survey_reads_a_stored_record_of_each_format_from_5_to_7_and_its_row_takes_no_step() {
    type Shape = fn(ShardRecord) -> ShardRecord;
    let unnamed: Shape = |record| ShardRecord {
        standby: None,
        ..record
    };
    let single: Shape = |record| ShardRecord {
        standby: None,
        reach: Reach::Instance,
        ..record
    };
    let shapes: [(u16, Shape, ShardState); 3] = [
        (5, unnamed, ShardState::NoCandidate),
        (6, |record| record, ShardState::Protected),
        (7, single, ShardState::Protected),
    ];
    for (format, shape, state) in shapes {
        let mut cell = Cell::new(HOSTS, 1);
        cell.run_until(240, Cell::designated);
        rewrite::<ShardRecord>(cell.store(), Key::Shard(id(1)), shape);
        chain_ending_at(&cell, NARROW_END + 1);
        assert_eq!(stored_version(&cell), format);
        let before = commits(&cell);
        let (survey, outcomes) = cell.tick();
        assert!(survey.observation().complete.store, "format {format}");
        let zone = survey.observation().zone.as_ref().unwrap();
        let view = zone.shards.iter().find(|view| view.shard == id(1)).unwrap();
        let read = view.records.as_ref().unwrap().as_ref().unwrap().record;
        assert_eq!(read, cell.shard(1), "format {format}");
        let row = survey.plan().shards.iter().find(|plan| plan.shard == id(1));
        let row = row.unwrap();
        assert_eq!((row.state, row.blocker), (state, None), "format {format}");
        assert_eq!(
            planned_for_shard_1(&survey),
            Vec::<String>::new(),
            "format {format}"
        );
        assert!(outcomes.is_empty(), "format {format}: {outcomes:?}");
        assert_eq!(written(&cell, &before), [], "format {format}");
    }
}

#[test]
fn the_loop_leaves_a_shard_of_a_wide_stored_version_alone_and_its_status_reads_silent_at_lsn_ratio_1()
 {
    let arms = [
        (Owed::Designation, 2, 5),
        (Owed::Enrollment, 3, 6),
        (Owed::Replacement, 3, 6),
    ];
    for (owed, narrow, wide) in arms {
        let (mut control, version) = cell_of(owed, NARROW_END);
        assert_eq!(version, narrow, "{owed:?}");
        let before = commits(&control);
        let named = control.shard(1).standby;
        let surveys: Vec<Survey> = (0..TICKS).map(|_| control.tick().0).collect();
        let moved = written(&control, &before);
        let standby = control.shard(1).standby;
        let acted = match owed {
            Owed::Designation => standby.is_some(),
            Owed::Enrollment => standby.is_some() && standby != named,
            Owed::Replacement => moved.contains(&Key::Replacement(id(1))),
        };
        assert!(acted, "{owed:?}: {moved:?}");
        let stepped = |survey: &Survey| !planned_for_shard_1(survey).is_empty();
        assert!(surveys.iter().any(stepped), "{owed:?}");

        let (mut cell, version) = cell_of(owed, NARROW_END + 1);
        assert_eq!(version, wide, "{owed:?}");
        let before = commits(&cell);
        let mut parts = Vec::new();
        for tick in 0..TICKS {
            let round = part_tick(&mut cell);
            let outcomes = cell.actuate(&round.survey);
            cell.after_actuate();
            assert_eq!(
                planned_for_shard_1(&round.survey),
                Vec::<String>::new(),
                "{owed:?} tick {tick}"
            );
            let ran: Vec<_> = (outcomes.iter())
                .filter(|outcome| outcome.step.shard() == id(1))
                .collect();
            assert!(ran.is_empty(), "{owed:?} tick {tick}: {ran:?}");
            parts.push(round.part);
        }
        assert_eq!(written(&cell, &before), [], "{owed:?}");
        let last = parts.last().unwrap();
        let silent = CLASSES.iter().position(|class| *class == Class::Silent);
        assert_eq!(last.classes[silent.unwrap()], 1, "{owed:?}");
        let spent = Members::Known {
            used: NARROW_END,
            limit: NARROW_END,
        };
        assert_eq!(last.budgets.lsn, spent, "{owed:?}");
        assert_eq!(fired_on_parts("budget-lsn", &parts), 1, "{owed:?}");
        cell.clean();
    }
}
