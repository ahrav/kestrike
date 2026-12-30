use std::collections::BTreeMap;

use crate::failover::loss::Phase;
use crate::failover::records::{
    Ancestry, NamedCheckpoint, Reach, Record, ShardRecord, Suffix, VolumeRecord,
};
use crate::failover::report::alarm_tests::fired_on_parts;
use crate::failover::report::status::{CLASSES, Class};
use crate::failover::report::tests::bare;
use crate::failover::report::{Members, RecordedRole, VolumeEntry};
use crate::failover::zone_loop::Tick;
use crate::failover::zone_loop::evidence::{ListedVolumeState, VolumeStatus};
use crate::failover::zone_loop::plan::{Survey, Unit};
use crate::failover::zone_loop::status::{Blocker, ShardState};
use crate::host::duties::tests::rewrite;
use crate::net::ownership::session_of;
use crate::storage::store::Key;
use crate::storage::store::sim::Shared;

use super::actuate::{Cell, census_of};
use super::config::config_of;
use super::observe::{S, condition, error, id, volume};
use super::silent::{NAMED, tick as silent_tick, zone as waiting_zone};
use super::slot_host::part_tick;
use super::survey::designate_all;

const HOSTS: u64 = 6;
const TICKS: usize = 40;
pub(super) const NARROW_END: u64 = 0xFFFF_FFFF;

pub(super) fn chain_ending_at(cell: &Cell, end: u64) {
    chain_of(cell.store(), end);
}

fn chain_of(store: &Shared, end: u64) {
    rewrite::<ShardRecord>(store, Key::Shard(id(1)), |record| {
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

fn steps_for_shard_1(survey: &Survey) -> Vec<String> {
    (survey.plan().steps.iter())
        .chain(&survey.plan().refused)
        .filter(|step| step.shard() == id(1))
        .map(|step| format!("{step:?}"))
        .collect()
}

fn row(survey: &Survey, number: u32) -> (ShardState, Option<Blocker>, Unit) {
    let rows = &survey.plan().shards;
    let row = rows.iter().find(|plan| plan.shard == id(number)).unwrap();
    (row.state, row.blocker, row.unit)
}

fn class_count(part: &crate::failover::report::status::ZonePart, class: Class) -> u32 {
    part.classes[CLASSES.iter().position(|each| *each == class).unwrap()]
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
    let _narrow = crate::storage::store_tests::narrow_writer();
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
        (6, |record| record, ShardState::NoCandidate),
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
        assert_eq!(
            row(&survey, 1),
            (state, None, Unit::Absent),
            "format {format}"
        );
        assert_eq!(
            steps_for_shard_1(&survey),
            Vec::<String>::new(),
            "format {format}"
        );
        assert!(outcomes.is_empty(), "format {format}: {outcomes:?}");
        assert_eq!(written(&cell, &before), [], "format {format}");
    }
}

#[test]
fn a_wide_shared_shard_counts_its_named_standby_only_while_that_host_publishes_the_standby_role() {
    let _narrow = crate::storage::store_tests::narrow_writer();
    let mut cell = Cell::new(HOSTS, 1);
    cell.run_until(240, Cell::designated);
    let record = cell.shard(1);
    let standby = record.standby.unwrap().get();
    let publishes = |number: u64| match number == standby {
        true => vec![VolumeEntry {
            shard: id(1),
            ..bare(record.active.as_str(), RecordedRole::Standby)
        }],
        false => Vec::new(),
    };
    let protection = |survey: &Survey| {
        let rows = &survey.plan().shards;
        let found = rows.iter().find(|plan| plan.shard == id(1)).unwrap();
        (found.state, found.protected)
    };
    let narrow = cell.survey();
    assert_eq!(protection(&narrow), (ShardState::Protected, true));
    chain_ending_at(&cell, NARROW_END + 1);
    assert_eq!(stored_version(&cell), 6);
    let unpublished = cell.survey();
    assert_eq!(protection(&unpublished), (ShardState::NoCandidate, false));
    let published = cell.survey_of(publishes);
    assert_eq!(protection(&published), (ShardState::Protected, true));
    assert_eq!(steps_for_shard_1(&published), Vec::<String>::new());
}

#[test]
fn a_wide_shard_keeps_the_readings_of_its_volume_and_plans_no_replacement_over_them() {
    let _narrow = crate::storage::store_tests::narrow_writer();
    let impaired = condition(ListedVolumeState::InUse, VolumeStatus::Impaired);
    let blocked = (ShardState::VolumeImpaired, Some(Blocker::VolumeImpaired));
    let decided = (ShardState::Replacing { phase: Phase::Open }, None);
    let arms = [(impaired, blocked, blocked), (error(), blocked, decided)];
    for (listed, first, last) in arms {
        for end in [NARROW_END, NARROW_END + 1] {
            let mut cell = Cell::new(HOSTS, 1);
            cell.run_until(240, Cell::designated);
            chain_ending_at(&cell, end);
            cell.fixture.world.volume(volume(1), listed);
            let before = commits(&cell);
            let survey = cell.survey();
            let read = row(&survey, 1);
            assert_eq!((read.0, read.1), first, "{listed:?} end {end:#x}");
            if end == NARROW_END {
                continue;
            }
            let mut read = row(&survey, 1);
            for tick in 0..TICKS {
                let (survey, outcomes) = cell.tick();
                assert_eq!(
                    steps_for_shard_1(&survey),
                    Vec::<String>::new(),
                    "{listed:?} tick {tick}"
                );
                assert!(outcomes.is_empty(), "{listed:?} tick {tick}: {outcomes:?}");
                read = row(&survey, 1);
            }
            assert_eq!((read.0, read.1), last, "{listed:?}");
            assert_eq!(written(&cell, &before), [], "{listed:?}");
        }
    }
}

#[test]
fn a_wide_shard_holds_no_enrollment_unit_and_the_next_shard_takes_the_zone_s_one_unit() {
    let _narrow = crate::storage::store_tests::narrow_writer();
    let designated_2 = |widen: bool| {
        let mut config = config_of(8);
        config.enroll_inflight_max = 1;
        let mut cell = Cell::with(HOSTS, 2, true, config.validate().unwrap());
        let mut held = false;
        for _ in 0..TICKS {
            let (survey, _) = cell.tick();
            held = row(&survey, 1).2 == Unit::Held && census_of(cell.store()).is_some();
            if held {
                break;
            }
        }
        assert!(held, "shard 1 takes the one unit first");
        assert_eq!(cell.shard(2).standby, None);
        if widen {
            chain_ending_at(&cell, NARROW_END + 1);
            assert_eq!(stored_version(&cell), 5);
        }
        let mut units = Vec::new();
        for _ in 0..TICKS {
            let (survey, _) = cell.tick();
            units.push(row(&survey, 1).2);
        }
        (cell.shard(1).standby, cell.shard(2).standby, units)
    };
    let (first, second, _) = designated_2(false);
    assert!(first.is_some() && second.is_some(), "{first:?} {second:?}");
    let (first, second, units) = designated_2(true);
    assert_eq!(first, None);
    assert!(
        second.is_some(),
        "shard 2 waits behind the wide shard's unit"
    );
    assert_eq!(units, [Unit::Absent; TICKS]);
}

#[test]
fn the_loop_acts_on_a_shard_of_a_wide_stored_version_and_a_narrow_writer_s_loop_leaves_it_alone() {
    let arms = [
        (Owed::Designation, 2, 5, Class::Silent),
        (Owed::Enrollment, 3, 6, Class::Silent),
        (Owed::Replacement, 3, 6, Class::Cold),
    ];
    for (owed, narrow, wide, class) in arms {
        for (end, format) in [(NARROW_END, narrow), (NARROW_END + 1, wide)] {
            let (mut fresh, version) = cell_of(owed, end);
            assert_eq!(version, format, "{owed:?}");
            let part = part_tick(&mut fresh).part;
            let read = Members::Known {
                used: end,
                limit: (1 << 48) - 1,
            };
            assert_eq!(part.budgets.lsn, read, "{owed:?} at {end:#x}");
            let fired = fired_on_parts("budget-lsn", std::slice::from_ref(&part));
            assert_eq!(fired, 0, "{owed:?} at {end:#x}");
            fresh.clean();

            let (mut control, _) = cell_of(owed, end);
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
            assert!(acted, "{owed:?} at {end:#x}: {moved:?}");
            let stepped = |survey: &Survey| !steps_for_shard_1(survey).is_empty();
            assert!(surveys.iter().any(stepped), "{owed:?} at {end:#x}");
        }

        let _narrow = crate::storage::store_tests::narrow_writer();
        let (mut cell, version) = cell_of(owed, NARROW_END + 1);
        cell.fixture.owners_serve = false;
        assert_eq!(version, wide, "{owed:?}");
        let before = commits(&cell);
        let mut parts = Vec::new();
        for tick in 0..TICKS {
            let round = part_tick(&mut cell);
            let outcomes = cell.actuate(&round.survey);
            cell.after_actuate();
            assert_eq!(
                steps_for_shard_1(&round.survey),
                Vec::<String>::new(),
                "{owed:?} tick {tick}"
            );
            assert_eq!(
                row(&round.survey, 1).2,
                Unit::Absent,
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
        assert_eq!(class_count(last, class), 1, "{owed:?}");
        cell.clean();
    }
}

#[test]
fn a_wide_shard_s_row_and_exposure_clock_stand_from_its_first_wide_survey_and_take_nothing_from_a_silent_standby()
 {
    let _narrow = crate::storage::store_tests::narrow_writer();
    use crate::failover::report::Phase::Standby as Waiting;
    let mut fixture = waiting_zone(1);
    designate_all(&mut fixture);
    let read = |tick: &Tick| {
        let rows = &tick.survey.status().shards;
        let row = rows.iter().find(|row| row.shard == id(1)).unwrap();
        ((row.state, row.blocker), row.exposure_us, row.overdue)
    };
    let narrow = silent_tick(&mut fixture, &[], NAMED);
    assert_eq!(read(&narrow), ((ShardState::Protected, None), None, false));
    assert!(!narrow.survey.silent().contains(&id(1)));

    chain_of(&fixture.store, NARROW_END + 1);
    let stored = {
        let held = fixture.store.0.borrow();
        held.current(&Key::Shard(id(1))).unwrap().value.clone()
    };
    assert_eq!(u16::from_be_bytes([stored[4], stored[5]]), 6);
    let standby = ShardRecord::decode(&stored).unwrap().standby.unwrap();
    let sealed: Vec<_> = (fixture.waits(standby.get()).iter())
        .map(|entry| (entry.shard, entry.phase, entry.role))
        .collect();
    let unrecorded = (id(1), Some(Waiting), Some(RecordedRole::Unrecorded));
    assert_eq!(sealed, [unrecorded], "what the waiting host seals");

    let before = fixture.commits();
    let target_us = fixture.zone.bounds.config().standby_target_us;
    assert_eq!(target_us, 600 * S);
    for at in 1..=70 {
        let tick = silent_tick(&mut fixture, &[], NAMED + at * 10 * S);
        let silent = tick.survey.silent().contains(&id(1));
        assert_eq!(silent, at >= 10, "{at}0 s: the survey's silent set");
        let open_us = (at - 1) * 10 * S;
        let row = ((ShardState::NoCandidate, None), Some(open_us), at >= 62);
        assert_eq!(read(&tick), row, "{at}0 s");
        let named = tick.part.blockers[Blocker::StandbySilent.position()];
        assert_eq!(named, 0, "{at}0 s: the part's silent standbys");
        let plan = tick.survey.plan();
        let unit = plan.shards.iter().find(|row| row.shard == id(1)).unwrap();
        assert_eq!(unit.unit, Unit::Absent, "{at}0 s");
        assert_eq!(plan.inflight, 0, "{at}0 s");
        assert!(plan.steps.is_empty(), "{at}0 s: {:?}", plan.steps);
        assert!(plan.refused.is_empty(), "{at}0 s: {:?}", plan.refused);
    }
    assert_eq!(fixture.commits(), before);
}

#[test]
fn a_wide_shard_whose_named_standby_falls_silent_reads_standby_silent_as_a_narrow_one_does() {
    let rows = [NARROW_END, NARROW_END + 1].map(|end| {
        let mut fixture = waiting_zone(1);
        designate_all(&mut fixture);
        silent_tick(&mut fixture, &[], NAMED);
        chain_of(&fixture.store, end);
        let stored = {
            let held = fixture.store.0.borrow();
            held.current(&Key::Shard(id(1))).unwrap().value.clone()
        };
        let version = u16::from_be_bytes([stored[4], stored[5]]);
        let standby = ShardRecord::decode(&stored).unwrap().standby.unwrap();
        fixture.stopped.insert((standby.get(), 1));
        let read: Vec<_> = (1..=40)
            .map(|at| {
                let tick = silent_tick(&mut fixture, &[], NAMED + at * 10 * S);
                let rows = &tick.survey.status().shards;
                let row = rows.iter().find(|row| row.shard == id(1)).unwrap();
                let counted = tick.part.blockers[Blocker::StandbySilent.position()];
                (row.state, row.blocker, counted)
            })
            .collect();
        (version, read)
    });
    let [(narrow, over_narrow), (wide, over_wide)] = rows;
    assert_eq!((narrow, wide), (3, 6), "premise: the stored formats");
    assert_eq!(
        over_wide, over_narrow,
        "the row and the count over the wide record are the narrow record's at each tick"
    );
    let silent = over_wide
        .iter()
        .filter(|(_, blocker, counted)| (*blocker, *counted) == (Some(Blocker::StandbySilent), 1))
        .count();
    assert!(
        silent > 0,
        "the wide shard's row carries the blocker past the silent bound: {over_wide:?}"
    );
}

#[test]
fn a_wide_shard_whose_standby_lists_the_role_from_no_waiting_process_reads_protected_inside_the_silent_bound_alone()
 {
    let _narrow = crate::storage::store_tests::narrow_writer();
    let mut fixture = waiting_zone(1);
    designate_all(&mut fixture);
    let read = |tick: &Tick| {
        let rows = &tick.survey.status().shards;
        let row = rows.iter().find(|row| row.shard == id(1)).unwrap();
        ((row.state, row.blocker), row.exposure_us)
    };
    let narrow = silent_tick(&mut fixture, &[], NAMED);
    assert_eq!(read(&narrow), ((ShardState::Protected, None), None));

    chain_of(&fixture.store, NARROW_END + 1);
    let record = {
        let held = fixture.store.0.borrow();
        ShardRecord::decode(&held.current(&Key::Shard(id(1))).unwrap().value).unwrap()
    };
    let standby = record.standby.unwrap().get();
    fixture.stopped.insert((standby, 1));
    assert_eq!(
        fixture.waits(standby),
        [],
        "no process of the standby waits"
    );
    let listed = VolumeEntry {
        shard: id(1),
        ..bare(record.active.as_str(), RecordedRole::Standby)
    };
    assert_eq!(listed.phase, None);

    let before = fixture.commits();
    for at in 1..=30 {
        fixture.publish(standby, &[listed]);
        let tick = silent_tick(&mut fixture, &[standby], NAMED + at * 10 * S);
        let silent = tick.survey.silent().contains(&id(1));
        assert_eq!(silent, at >= 10, "{at}0 s: the survey's silent set");
        let row = match silent {
            false => ((ShardState::Protected, None), None),
            true => ((ShardState::NoCandidate, None), Some((at - 10) * 10 * S)),
        };
        assert_eq!(read(&tick), row, "{at}0 s");
        let named = tick.part.blockers[Blocker::StandbySilent.position()];
        assert_eq!(named, 0, "{at}0 s: the part's silent standbys");
        let plan = tick.survey.plan();
        let unit = plan.shards.iter().find(|row| row.shard == id(1)).unwrap();
        assert_eq!(unit.unit, Unit::Absent, "{at}0 s");
        assert!(plan.steps.is_empty(), "{at}0 s: {:?}", plan.steps);
        assert!(plan.refused.is_empty(), "{at}0 s: {:?}", plan.refused);
    }
    assert_eq!(fixture.commits(), before);
}

#[test]
fn a_follower_s_row_takes_no_step_where_a_whole_volume_s_row_owes_one() {
    use crate::failover::identity::Split;
    use crate::failover::records::Follow;
    use crate::host::plan::SplitVolumes;
    let follow = Follow {
        leader: id(2),
        range: Split::new(2, 1).unwrap(),
        under: 3,
    };
    for owed in [Owed::Designation, Owed::Enrollment, Owed::Replacement] {
        for (split, member) in [(true, None), (true, Some(follow)), (false, Some(follow))] {
            let case = format!("{owed:?}, switch {split}, {member:?}");
            let _split = split.then(SplitVolumes::admitted);
            let (mut cell, _) = cell_of(owed, 100);
            rewrite::<ShardRecord>(cell.store(), Key::Shard(id(1)), |record| ShardRecord {
                spare: None,
                standby: record.standby.filter(|_| member.is_none()),
                follow: member,
                ..record
            });
            let before = commits(&cell);
            let steps: Vec<String> = (0..TICKS)
                .flat_map(|_| steps_for_shard_1(&cell.tick().0))
                .collect();
            assert_eq!(steps.is_empty(), member.is_some(), "{case}: {steps:?}");
            if member.is_some() {
                assert_eq!(written(&cell, &before), [], "{case}");
                rewrite::<VolumeRecord>(cell.store(), Key::Volume(volume(1)), |record| {
                    VolumeRecord {
                        shard: Some(follow.leader),
                        ..record
                    }
                });
                let named = row(&cell.tick().0, 1).1;
                assert_eq!(named, Some(Blocker::ForeignVolume), "{case}: its row");
            }
        }
    }
}

/// A split volume's host seals a schema that the loop does not read. The host reads silent and its volume with it, for
/// 2,000 s and more, and the loop takes no step on the volume: its silence is no loss.
#[test]
fn a_loop_that_cannot_read_the_schema_of_a_split_volume_s_host_reads_it_silent_and_takes_no_step() {
    use crate::failover::identity::Split;
    use crate::failover::records::Follow;
    let _split = crate::host::plan::SplitVolumes::admitted();
    let mut cell = Cell::new(HOSTS, 1);
    cell.run_until(240, Cell::designated);
    rewrite::<ShardRecord>(cell.store(), Key::Shard(id(1)), |record| ShardRecord {
        follow: Some(Follow {
            leader: id(1),
            range: Split::new(2, 0).unwrap(),
            under: 0,
        }),
        ..record
    });
    for _ in 0..5 {
        cell.tick();
    }
    let before = cell.shard(1);
    cell.silent.push(before.owner.get());
    let (mut parts, mut steps) = (Vec::new(), Vec::new());
    for _ in 0..200 {
        for number in (1..=HOSTS).filter(|&number| number != before.owner.get()) {
            cell.fixture.publish(number, &[]);
        }
        let bytes = super::refused::other_schema(&mut cell.fixture, before.owner.get());
        cell.fixture.world.reports.insert(before.owner, bytes);
        let directory = Ok(cell.fixture.directory());
        let tick = (cell.zone).tick(directory, &mut cell.fixture.world, cell.now_us);
        cell.actuate(&tick.survey);
        cell.after_actuate();
        steps.extend(steps_for_shard_1(&tick.survey));
        parts.push(tick.part);
    }
    assert_eq!(steps, Vec::<String>::new());
    assert_eq!(cell.shard(1), before);
    let last = parts.last().unwrap();
    assert_eq!(class_count(last, Class::Silent), 1);
    assert_eq!(
        last.hosts.silent,
        Members::Known {
            used: 1,
            limit: HOSTS
        }
    );
    let fired = |id| fired_on_parts(id, &parts);
    assert!(fired("report-schema") > 0);
    assert_eq!((fired("host-silent"), fired("shard-silent")), (1, 1));
    let pages = [
        "fence-overdue",
        "volume-lost",
        "quorum-unreachable",
        "replacement-held",
    ];
    assert_eq!(pages.map(fired), [0; 4]);
}
