use super::tables::*;
use crate::json::{Integer, Object, Value};
use crate::quint_check::Settings;
use crate::quint_check::case_tests::{array, text};
use crate::quint_check::recorded_tests::{blobs, rows};

const RECORDED: &str = include_str!("tables_recorded.json");

fn member(name: &str) -> Vec<Value> {
    let blob = super::fixtures_tests::recorded_runner_blob();
    let family = [(
        "quint/standbys_check.py".to_owned(),
        super::recorded_family_blob(),
    )];
    assert_eq!(blobs(RECORDED).unwrap(), family);
    rows(RECORDED, &blob, name).unwrap()
}

fn texts_value<T: AsRef<str>>(items: &[T]) -> Value {
    Value::Array(
        items
            .iter()
            .map(|item| Value::String(item.as_ref().into()))
            .collect(),
    )
}

fn pairs_value(items: &[(&str, &str)]) -> Value {
    Value::Array(
        items
            .iter()
            .map(|(old, new)| texts_value(&[old, new]))
            .collect(),
    )
}

fn checks_value(checks: Checks) -> Value {
    Value::Array(
        checks
            .iter()
            .map(|(at, check)| {
                let turn = Integer::from_digits(*at < 0, &at.unsigned_abs().to_string()).unwrap();
                Value::Array(vec![Value::Integer(turn), Value::String((*check).into())])
            })
            .collect(),
    )
}

fn instance_value(instance: &Option<Settings>) -> Value {
    let Some(instance) = instance else {
        return Value::Null;
    };
    let mut members = Object::new();
    for (name, text) in instance.entries() {
        members.insert(name.as_str(), Value::String(text.as_str().into()));
    }
    assert_eq!(members.len(), instance.entries().len(), "{instance:?}");
    Value::Object(members)
}

fn hold(table: &str, rust: Vec<(&str, Vec<Value>)>) {
    let recorded = member(table);
    let recorded_names: Vec<&str> = recorded.iter().map(|row| text(&array(row)[0])).collect();
    let rust_names: Vec<&str> = rust.iter().map(|(name, _)| *name).collect();
    assert_eq!(rust_names, recorded_names, "{table}");
    for ((name, parts), row) in rust.iter().zip(&recorded) {
        let row = array(row);
        assert_eq!(row.len(), parts.len() + 1, "{table} {name}");
        for (at, (part, recorded)) in parts.iter().zip(&row[1..]).enumerate() {
            assert_eq!(part, recorded, "{table} {name} part {}", at + 1);
        }
    }
}

#[test]
fn the_tables_recording_names_the_writers_family_blob() {
    assert_eq!(
        blobs(RECORDED).unwrap(),
        [(
            "quint/standbys_check.py".to_owned(),
            super::recorded_family_blob()
        )]
    );
}

#[test]
fn the_runs_are_the_recorded_rows_in_order_part_by_part() {
    let rust = RUNS
        .iter()
        .map(|(name, recipe, outcome, checks, instance)| {
            let parts = vec![
                texts_value(recipe),
                Value::String((*outcome).into()),
                checks_value(checks),
                instance_value(instance),
            ];
            (*name, parts)
        })
        .collect();
    hold("RUNS", rust);
}

#[test]
fn the_mutants_are_the_recorded_rows_in_order_part_by_part() {
    let rust = MUTANTS
        .iter()
        .map(|(name, property, recipe, mutations, instance)| {
            let parts = vec![
                Value::String((*property).into()),
                texts_value(recipe),
                pairs_value(mutations),
                instance_value(instance),
            ];
            (*name, parts)
        })
        .collect();
    hold("MUTANTS", rust);
}

#[test]
fn the_recipes_are_the_recorded_rows_in_order_part_by_part() {
    let rust = RECIPES
        .iter()
        .map(|(name, recipe, outcome, instance)| {
            let parts = vec![
                texts_value(recipe),
                Value::String((*outcome).into()),
                instance_value(instance),
            ];
            (*name, parts)
        })
        .collect();
    hold("RECIPES", rust);
}

#[test]
fn the_tables_hold_25_runs_47_mutants_and_23_recipes_with_each_row_state() {
    let checks = |n: usize| RUNS.iter().filter(|run| run.3.len() == n).count();
    let several = RUNS.iter().filter(|run| run.3.len() > 1).count();
    assert_eq!([RUNS.len(), checks(0), checks(1), several], [25, 3, 5, 17]);
    let instances = RUNS.iter().filter(|run| run.4.is_some()).count();
    assert_eq!(instances, 15);

    let pairs = |n: usize| MUTANTS.iter().filter(|m| m.3.len() == n).count();
    let several = MUTANTS.iter().filter(|m| m.3.len() > 1).count();
    assert_eq!([MUTANTS.len(), pairs(0), pairs(1), several], [47, 4, 42, 1]);
    let instances = MUTANTS.iter().filter(|m| m.4.is_some()).count();
    assert_eq!(instances, 20);

    let instances = RECIPES.iter().filter(|r| r.3.is_some()).count();
    assert_eq!([RECIPES.len(), instances], [23, 2]);
}
#[test]
fn checks_value_keeps_a_negative_turn() {
    let value = checks_value(&[(-1, "safety")]);
    assert_eq!(
        value,
        crate::json::parse_unique(r#"[[-1,"safety"]]"#).unwrap()
    );
}
