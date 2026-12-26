//! HOLD-UNDER-NAMED-SHARD in the survey: a shard whose active volume's record names another shard reads
//! `NamedElsewhere`.
//!
//! Each case reads shard 1 of a zone of two shards: the first two with another shard's name on its active volume's
//! record, the third with no name, where the checks of a named row fail at the state.

use serde_json::Value;

use crate::failover::records::Reach;
use crate::failover::report::VolumeEntry;
use crate::failover::report::alarm_tests::{catalog, fired_on_parts};
use crate::failover::report::status::ZonePart;
use crate::failover::zone_loop::plan::{Step, Survey};
use crate::failover::zone_loop::status::{Blocker, ShardState};
use crate::net::ownership::Shard;

use super::actuate::{Cell, plant_shard, plant_volume, shard};
use super::config::config_of;
use super::observe::{S, volume};

const ROW: &str = "volume-named-elsewhere";

const STATE: &str =
    "the row reads the state that names the volume and the shard the volume record names";

/// Six hosts and two shards. Each shard needs a standby.
fn needing() -> Cell {
    Cell::with(6, 2, true, config_of(8).validate().unwrap())
}

fn designated() -> Cell {
    let mut cell = needing();
    cell.fixture.waiting = true;
    cell.run_until(80, Cell::designated);
    cell
}

fn surveyed(cell: &mut Cell, owned: &[VolumeEntry]) -> Survey {
    let owner = cell.shard(1).owner.get();
    cell.survey_of(|number| match number == owner {
        true => owned.to_vec(),
        false => Vec::new(),
    })
}

/// The checks of a row under the name `named`: the state with the volume and that shard, the blocker, and no line
/// of an enrollment. `protected` is what the plan reads for the shard: false for a record of shared reach, whose
/// exposure clock is then open, and true for a single-reach record, which takes no standby and runs no clock.
fn reads_named(survey: &Survey, named: Shard, protected: bool, row: &str) {
    let plan = survey.plan();
    let (held, status) = (&plan.shards[0], &survey.status().shards[0]);
    assert_eq!((held.shard, status.shard), (shard(1), shard(1)), "{row}");
    let state = ShardState::NamedElsewhere {
        volume: volume(1),
        shard: named,
    };
    assert_eq!(held.state, state, "{row}: {STATE}");
    assert_eq!(status.state, held.state, "{row}: the status row");
    let blocker = Some(Blocker::VolumeNamedElsewhere);
    assert_eq!(held.blocker, blocker, "{row}: the blocker");
    assert_eq!(status.blocker, held.blocker, "{row}: the status row");
    assert_eq!(
        held.protected, protected,
        "{row}: the plan counts no standby on the volume as protection"
    );
    let open = status.exposure_us.is_some();
    assert_eq!(open, !protected, "{row}: the exposure clock");
    let enrolls = |step: &&Step| {
        let line = matches!(
            step,
            Step::Reserve { .. }
                | Step::RecordAttach { .. }
                | Step::Attach { .. }
                | Step::Designate { .. }
        );
        line && step.shard() == shard(1)
    };
    let lines: Vec<&Step> = (plan.steps.iter().chain(&plan.refused))
        .filter(enrolls)
        .collect();
    assert!(lines.is_empty(), "{row}: enrollment lines {lines:?}");
}

/// A `Scene` returns the cell and the entries shard 1's owner publishes for the survey that observes the name.
type Scene = fn() -> (Cell, Vec<VolumeEntry>);

fn protected() -> (Cell, Vec<VolumeEntry>) {
    (designated(), Vec::new())
}

fn enrolling() -> (Cell, Vec<VolumeEntry>) {
    let mut cell = needing();
    cell.planned(|step| step.shard() == shard(1));
    cell.now_us += 10 * S;
    (cell, Vec::new())
}

fn initial() -> (Cell, Vec<VolumeEntry>) {
    let cell = needing();
    plant_shard(&cell, 1, |record| record.attempts = 0);
    (cell, Vec::new())
}

fn retiring() -> (Cell, Vec<VolumeEntry>) {
    let cell = designated();
    let owner = cell.shard(1).owner.get();
    let mut owned = cell.fixture.serves(owner);
    owned.retain(|entry| entry.shard == shard(1));
    assert_eq!(owned.len(), 1, "the owner's serving entry of shard 1");
    owned[0].flip = true;
    (cell, owned)
}

/// A shard record this build cannot store, which the plan reads through `Zone::unwritten`.
fn unstorable() -> (Cell, Vec<VolumeEntry>) {
    let cell = designated();
    super::wide_record::chain_ending_at(&cell, super::wide_record::NARROW_END + 1);
    (cell, Vec::new())
}

/// A single-reach record, which takes no standby: the plan reads it protected in every state.
fn single_reach() -> (Cell, Vec<VolumeEntry>) {
    let cell = needing();
    plant_shard(&cell, 1, |record| record.reach = Reach::Instance);
    (cell, Vec::new())
}

#[test]
fn a_shard_whose_active_volume_s_record_names_another_shard_reads_a_state_of_its_own_that_names_both_shards_and_the_volume()
 {
    type Before = fn(&ShardState) -> bool;
    let rows: [(&str, Scene, Before, Shard, bool); 7] = [
        (
            "a designated, enrolled standby",
            protected,
            |state| *state == ShardState::Protected,
            shard(2),
            false,
        ),
        (
            "a standby need",
            enrolling,
            |state| matches!(state, ShardState::Enrolling { .. }),
            shard(2),
            false,
        ),
        (
            "a record at E = 0",
            initial,
            |state| *state == ShardState::Initial,
            shard(2),
            false,
        ),
        (
            "an owner entry that asks a flip",
            retiring,
            |state| *state == ShardState::RetirementRequested,
            shard(2),
            false,
        ),
        (
            "the name of a shard the directory omits",
            protected,
            |state| *state == ShardState::Protected,
            shard(3),
            false,
        ),
        (
            "a record this build cannot store",
            unstorable,
            |state| *state == ShardState::NoCandidate,
            shard(2),
            false,
        ),
        (
            "a single-reach record",
            single_reach,
            |state| *state == ShardState::Protected,
            shard(2),
            true,
        ),
    ];
    for (row, scene, before, ..) in &rows {
        for own in [None, Some(shard(1))] {
            let (mut cell, owned) = scene();
            plant_volume(&cell, 1, |held| held.shard = own);
            let survey = surveyed(&mut cell, &owned);
            let state = survey.plan().shards[0].state;
            assert!(before(&state), "{row}, naming {own:?}: {state:?}");
        }
    }
    for (row, scene, _, named, clock) in rows {
        let (mut cell, owned) = scene();
        plant_volume(&cell, 1, |held| held.shard = Some(named));
        let survey = surveyed(&mut cell, &owned);
        reads_named(&survey, named, clock, row);
    }
}

fn label_at(contract: &Value, table: &str, label: &str) -> usize {
    let labels = contract["labels"][table].as_array().unwrap();
    let at = labels.iter().position(|held| held == label);
    at.unwrap_or_else(|| panic!("the status contract's labels.{table} holds no label {label}"))
}

#[test]
fn the_loop_s_part_counts_the_shard_under_volume_named_elsewhere_and_the_catalog_row_fires_on_it_and_is_quiet_without_the_name()
 {
    let contract = include_str!("../report/status_contract.json");
    let contract: Value = serde_json::from_str(contract).unwrap();
    let part = |named: Option<Shard>| -> ZonePart {
        let mut cell = designated();
        plant_volume(&cell, 1, |held| held.shard = named);
        super::slot_host::part_tick(&mut cell).part
    };
    let (named, clean) = (part(Some(shard(2))), part(None));
    let blocker =
        |part: &ZonePart, label: &str| part.blockers[label_at(&contract, "blockers", label)];
    let standby =
        |part: &ZonePart, label: &str| part.standby[label_at(&contract, "standby.counts", label)];
    assert_eq!(
        (blocker(&named, ROW), blocker(&clean, ROW)),
        (1, 0),
        "the part counts the shard under {ROW}"
    );
    assert_eq!(blocker(&named, "standby-silent"), 0);
    // Past the bound of a silent standby the row keeps its label: the named standby's wait entry reads no standby
    // role under the name, and the name still reads first. The last tick's survey holds the shard silent, so the
    // count of `standby-silent` is read on a tick that could give the label.
    let late = {
        let mut cell = designated();
        plant_volume(&cell, 1, |held| held.shard = Some(shard(2)));
        let mut tick = super::slot_host::part_tick(&mut cell);
        for _ in 0..15 {
            cell.now_us += 10 * S;
            tick = super::slot_host::part_tick(&mut cell);
        }
        assert!(
            tick.survey.silent().contains(&shard(1)),
            "the last tick's survey reads shard 1's named standby silent"
        );
        tick.part
    };
    assert_eq!(
        (blocker(&late, ROW), blocker(&late, "standby-silent")),
        (1, 0),
        "the row keeps the label past the silent standby's bound"
    );
    let counted = |part: &ZonePart| (standby(part, "named"), standby(part, "within"));
    assert_eq!(
        (counted(&named), counted(&clean)),
        ((1, 1), (2, 0)),
        "shard 1 leaves the standby label it read before the name"
    );
    let catalog = catalog();
    let rows = catalog["rows"].as_array().unwrap();
    let row = rows.iter().find(|row| row["id"] == ROW);
    let row = row.unwrap_or_else(|| panic!("the alarm catalog holds no row {ROW}"));
    assert_eq!(row["signal"], format!("zones.blockers.{ROW}"));
    let fired = |parts: &[&ZonePart]| {
        let parts: Vec<ZonePart> = parts.iter().map(|&part| part.clone()).collect();
        fired_on_parts(ROW, &parts)
    };
    assert_eq!(fired(&[&named]), 1, "the row fires on the named part");
    assert_eq!(fired(&[&clean]), 0, "the row is quiet with no name");
}

#[test]
#[should_panic(
    expected = "the row reads the state that names the volume and the shard the volume record names"
)]
fn the_checks_of_a_named_row_fail_at_the_state_of_a_shard_whose_volume_record_names_no_shard() {
    let (mut cell, owned) = protected();
    let survey = surveyed(&mut cell, &owned);
    reads_named(&survey, shard(2), false, "a record that names no shard");
}
