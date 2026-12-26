//! The alarm row `foreign-volume`: the loop's part counts a shard whose active volume's record names another
//! shard under the blocker `ForeignVolume`, and the catalog's row reads that count.

use serde_json::Value;

use crate::failover::report::alarm_tests::{catalog, fired_on_parts};
use crate::failover::report::status::ZonePart;
use crate::net::ownership::Shard;

use super::actuate::{Cell, plant_volume, shard};
use super::config::config_of;
use super::observe::S;

const ROW: &str = "foreign-volume";

const FIRES: &str = "the row fires on the part of a shard whose volume record names another shard";

/// Six hosts and two shards, each with a designated standby that waits.
fn designated() -> Cell {
    let mut cell = Cell::with(6, 2, true, config_of(8).validate().unwrap());
    cell.fixture.waiting = true;
    cell.run_until(80, Cell::designated);
    cell
}

fn label_at(contract: &Value, table: &str, label: &str) -> usize {
    let labels = contract["labels"][table].as_array().unwrap();
    let at = labels.iter().position(|held| held == label);
    at.unwrap_or_else(|| panic!("the status contract's labels.{table} holds no label {label}"))
}

/// The part the loop builds for shard 1's zone with `named` on the record of the shard's active volume.
fn part(named: Option<Shard>) -> ZonePart {
    let mut cell = designated();
    plant_volume(&cell, 1, |held| held.shard = named);
    super::slot_host::part_tick(&mut cell).part
}

fn fired(parts: &[&ZonePart]) -> usize {
    let parts: Vec<ZonePart> = parts.iter().map(|&part| part.clone()).collect();
    fired_on_parts(ROW, &parts)
}

/// The check of a named part: the catalog's row fires once on it.
fn fires(part: &ZonePart) {
    assert_eq!(fired(&[part]), 1, "{FIRES}");
}

#[test]
fn the_loop_s_part_counts_the_shard_under_foreign_volume_and_the_catalog_row_fires_on_it_and_is_quiet_without_the_name()
 {
    let contract = include_str!("../report/status_contract.json");
    let contract: Value = serde_json::from_str(contract).unwrap();
    let (named, clean) = (part(Some(shard(2))), part(None));
    let blocker =
        |part: &ZonePart, label: &str| part.blockers[label_at(&contract, "blockers", label)];
    assert_eq!(
        (blocker(&named, ROW), blocker(&clean, ROW)),
        (1, 0),
        "the part counts the shard under {ROW}"
    );
    assert_eq!(blocker(&named, "standby-silent"), 0);
    // Past the bound of a silent standby the row keeps its label: the survey names the foreign volume over a
    // standby that reads silent. The last tick's survey holds the shard silent, so the count of `standby-silent`
    // is read on a tick that could give the label.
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
    let catalog = catalog();
    let rows = catalog["rows"].as_array().unwrap();
    let row = rows.iter().find(|row| row["id"] == ROW);
    let row = row.unwrap_or_else(|| panic!("the alarm catalog holds no row {ROW}"));
    assert_eq!(row["signal"], format!("zones.blockers.{ROW}"));
    fires(&named);
    assert_eq!(fired(&[&clean]), 0, "the row is quiet with no name");
}

#[test]
#[should_panic(
    expected = "the row fires on the part of a shard whose volume record names another shard"
)]
fn the_check_that_the_row_fires_fails_on_the_part_of_a_shard_whose_volume_record_names_no_shard() {
    fires(&part(None));
}
