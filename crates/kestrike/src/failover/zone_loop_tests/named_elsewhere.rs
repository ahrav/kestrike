//! HOLD-UNDER-NAMED-SHARD in the survey: a shard whose active volume's record names another shard reads
//! `NamedElsewhere`.
//!
//! Each case checks shard 1 when its active volume record names another shard.

use serde_json::Value;

use crate::failover::report::VolumeEntry;
use crate::failover::report::alarm_tests::{catalog, fired_on_parts};
use crate::failover::report::status::ZonePart;
use crate::failover::zone_loop::plan::{Step, Survey};
use crate::failover::zone_loop::status::ShardState;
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

fn reads_named(survey: &Survey, named: Shard, clock: bool, row: &str) {
    let plan = survey.plan();
    let (held, status) = (&plan.shards[0], &survey.status().shards[0]);
    assert_eq!((held.shard, status.shard), (shard(1), shard(1)), "{row}");
    let state = format!(
        "NamedElsewhere {{ volume: {:?}, shard: {named:?} }}",
        volume(1)
    );
    assert_eq!(format!("{:?}", held.state), state, "{row}: {STATE}");
    assert_eq!(status.state, held.state, "{row}: the status row");
    let blocker = format!("{:?}", held.blocker);
    assert_eq!(blocker, "Some(VolumeNamedElsewhere)", "{row}: the blocker");
    assert_eq!(status.blocker, held.blocker, "{row}: the status row");
    assert!(
        !held.protected,
        "{row}: the plan counts no standby on the volume as protection"
    );
    let open = status.exposure_us.is_some();
    assert_eq!(open, clock, "{row}: the exposure clock");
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

#[test]
fn a_shard_whose_active_volume_s_record_names_another_shard_reads_a_state_of_its_own_that_names_both_shards_and_the_volume()
 {
    type Before = fn(&ShardState) -> bool;
    let rows: [(&str, Scene, Before, Shard, bool); 5] = [
        (
            "a designated, enrolled standby",
            protected,
            |state| *state == ShardState::Protected,
            shard(2),
            true,
        ),
        (
            "a standby need",
            enrolling,
            |state| matches!(state, ShardState::Enrolling { .. }),
            shard(2),
            true,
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
            true,
        ),
        (
            "the name of a shard the directory omits",
            protected,
            |state| *state == ShardState::Protected,
            shard(3),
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
    assert!(named.flags.store && clean.flags.store);
    let (mut partial, mut gap) = (named.clone(), clean.clone());
    (partial.flags.store, gap.flags.store) = (false, false);
    assert_eq!(
        fired(&[&named, &clean, &named]),
        2,
        "a tick that read the store and counts no shard ends the firing"
    );
    assert_eq!(
        fired(&[&named, &gap, &named]),
        1,
        "a tick whose store read failed and counts no shard ends no firing"
    );
    assert_eq!(
        fired(&[&partial]),
        1,
        "a tick whose store read failed proves the shards it counts"
    );
}

#[test]
#[should_panic(
    expected = "the row reads the state that names the volume and the shard the volume record names"
)]
fn the_checks_of_a_named_row_fail_at_the_state_of_a_shard_whose_volume_record_names_no_shard() {
    let (mut cell, owned) = protected();
    let survey = surveyed(&mut cell, &owned);
    reads_named(&survey, shard(2), true, "a record that names no shard");
}
