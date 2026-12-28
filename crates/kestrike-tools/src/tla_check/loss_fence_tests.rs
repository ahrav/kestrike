use std::fs;

use super::{
    LOSS_FENCE_ACTIONS, LOSS_FENCE_LATE, LOSS_FENCE_LATE_ACTIONS, LOSS_FENCE_LIVE,
    LOSS_FENCE_LIVE_ACTIONS, LOSS_FENCE_STALLED, LOSS_FENCE_STALLED_ACTIONS, LOSS_FENCE_TURNING,
    LOSS_FENCE_TURNING_ACTIONS, cases,
};
use crate::json::{self, Value};
use crate::red_green::tree::blob_id;
use crate::tla_check::recorded_support::{fields, member, object_of, text_of, top, values};

const DOCUMENT: &str = include_str!("loss_fence_recorded.json");

fn document() -> Value {
    json::parse_unique(DOCUMENT).expect("the recorded document is JSON")
}

fn list_of(value: &Value) -> &[Value] {
    match value {
        Value::Array(items) => items,
        other => panic!("{} is no list", json::line(other)),
    }
}

#[test]
fn each_case_is_its_recorded_line_in_order() {
    let document = document();
    let recorded: Vec<String> = list_of(member(object_of(&document), "cases"))
        .iter()
        .map(json::line)
        .collect();
    let declared: Vec<String> = cases()
        .iter()
        .map(|case| json::line(&Value::Object(fields(case))))
        .collect();
    assert_eq!(declared, recorded);
}

#[test]
fn each_table_holds_its_recorded_value() {
    let document = document();
    let tables = object_of(member(object_of(&document), "tables"));
    let settings = |table: &[(&str, &str)]| {
        let rows = table
            .iter()
            .map(|&(name, setting)| values(&[name, setting]));
        Value::Array(rows.collect())
    };
    for (name, table) in [
        ("LOSS_FENCE_ACTIONS", values(LOSS_FENCE_ACTIONS)),
        ("LOSS_FENCE_LIVE_ACTIONS", values(LOSS_FENCE_LIVE_ACTIONS)),
        ("LOSS_FENCE_LIVE", settings(LOSS_FENCE_LIVE)),
        ("LOSS_FENCE_TURNING", settings(LOSS_FENCE_TURNING)),
        (
            "LOSS_FENCE_TURNING_ACTIONS",
            values(LOSS_FENCE_TURNING_ACTIONS),
        ),
        ("LOSS_FENCE_LATE", settings(LOSS_FENCE_LATE)),
        ("LOSS_FENCE_LATE_ACTIONS", values(LOSS_FENCE_LATE_ACTIONS)),
        ("LOSS_FENCE_STALLED", settings(LOSS_FENCE_STALLED)),
        (
            "LOSS_FENCE_STALLED_ACTIONS",
            values(LOSS_FENCE_STALLED_ACTIONS),
        ),
    ] {
        assert_eq!(
            json::line(member(tables, name)),
            json::line(&table),
            "{name}"
        );
    }
    assert_eq!(tables.iter().count(), 9);
}

#[test]
fn each_input_holds_its_recorded_blob() {
    let document = document();
    let recorded = object_of(member(object_of(&document), "recorded"));
    let inputs = object_of(member(recorded, "inputs"));
    let named: Vec<&str> = inputs
        .iter()
        .map(|(path, _)| path.to_str().expect("an input path is UTF-8"))
        .collect();
    assert_eq!(
        named,
        [
            "crates/kestrike-tools/src/tla_check/loss_fence.rs",
            "tla/LossFence.cfg",
            "tla/LossFence.tla",
            "tla/LossFenceMC.tla",
        ]
    );
    for (path, id) in inputs.iter() {
        let path = path.to_str().expect("an input path is UTF-8");
        let bytes = fs::read(top().join(path)).unwrap_or_else(|error| panic!("{path}: {error}"));
        assert_eq!(blob_id::<sha1::Sha1>(&bytes), text_of(id), "{path}");
    }
}

#[test]
fn each_mutation_anchor_stands_once_in_the_model() {
    let model = fs::read_to_string(top().join("tla/LossFence.tla")).expect("the model reads");
    let mutated: Vec<_> = cases()
        .into_iter()
        .filter_map(|case| case.mutation)
        .collect();
    assert_eq!(mutated.len(), 21);
    for (anchor, replacement) in mutated {
        assert_eq!(model.matches(anchor.as_str()).count(), 1, "{anchor:?}");
        assert_ne!(
            model.replacen(&anchor, &replacement, 1),
            model,
            "{anchor:?}"
        );
    }
}
