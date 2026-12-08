use std::path::{Path, PathBuf};

use super::{DERIVED, SAMPLES, samples, scenario_lines, stored, test_lanes};
use crate::json::Value;
use crate::selector::command::load_declared;
use crate::text::Text;

fn top() -> PathBuf {
    Path::new(env!("CARGO_MANIFEST_DIR")).join("../..")
}

fn declared() -> Value {
    load_declared(&top())
        .expect("the checkout's inventory loads")
        .0
}

#[test]
fn the_samples_name_every_test_row_of_the_inventory_in_its_order() {
    let inventory = declared();
    let rows = samples(&inventory).expect("every row has sample lines");
    let ids: Vec<String> = test_lanes(&inventory)
        .into_iter()
        .flat_map(|(_, lane)| super::lane_rows(lane).iter().map(super::row_id))
        .collect();
    let named: Vec<String> = rows.iter().map(|(id, _)| id.to_string()).collect();
    assert_eq!(named, ids);
    assert!(rows.iter().all(|(_, lines)| !lines.is_empty()));
}

#[test]
fn the_stored_rows_are_the_test_rows_less_the_two_derived_ones() {
    let Some(Value::Object(stored_rows)) = super::at(&SAMPLES, &["rows"]) else {
        panic!("the sample file holds its rows");
    };
    assert_eq!(stored_rows.len(), 44);
    for id in DERIVED {
        assert!(stored(id).is_none(), "{id}");
    }
}

#[test]
fn a_row_without_sample_lines_is_refused() {
    let mut inventory = declared();
    let Value::Object(object) = &mut inventory else {
        panic!("an object");
    };
    let Some(Value::Object(lanes)) = object.get_mut("qualified") else {
        panic!("the qualified map");
    };
    let Some(Value::Object(lane)) = lanes.get_mut("campaigns") else {
        panic!("the campaigns lane");
    };
    let Some(Value::Array(rows)) = lane.get_mut("rows") else {
        panic!("its rows");
    };
    let Value::Object(row) = &mut rows[0] else {
        panic!("a row");
    };
    row.insert("id", Value::String(Text::from("a-row-with-no-samples")));
    let refused = samples(&inventory).expect_err("the row has no sample lines");
    assert_eq!(
        refused.to_string(),
        "the qualified row a-row-with-no-samples has no sample lines"
    );
}

#[test]
fn the_fleet_scenario_lines_close_with_the_count_the_situations_and_the_digests() {
    let inventory = declared();
    let (_, lane) = test_lanes(&inventory)
        .into_iter()
        .find(|(name, _)| **name == "long-run")
        .expect("the long-run lane");
    let row = super::lane_rows(lane)
        .iter()
        .find(|row| super::row_id(row) == "fleet-scenarios")
        .expect("the fleet-scenarios row");
    let lines = scenario_lines(row).expect("the lines build");
    let tail: Vec<String> = lines[lines.len() - 3..]
        .iter()
        .map(ToString::to_string)
        .collect();
    assert!(tail[0].starts_with("fleet: scenarios: "), "{tail:?}");
    assert!(tail[0].ends_with(" hostile runs ended in their required outcome on roots 1 to 16, each replayed to an equal report"));
    assert!(
        tail[1].starts_with("fleet: situations reached: "),
        "{tail:?}"
    );
    assert_eq!(
        tail[2],
        "fleet: 123 scenario digests of root 1 reported alike by two fresh processes"
    );
    let judged =
        crate::selector::judge_fleet_scenarios(row, &lines).expect("the judge reads the row");
    assert_eq!(judged, Vec::<Text>::new());
}
