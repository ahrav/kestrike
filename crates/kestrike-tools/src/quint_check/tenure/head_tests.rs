//! These tests compare each tenure table and builder result with values recorded from the family's
//! script, which the recording names by its blob.

use std::sync::LazyLock;

use super::*;
use crate::json::Value;
use crate::quint_check::case_tests::{array, object, pairs, text, texts};
use crate::quint_check::recorded_tests;
use crate::red_green::tree::blob_id;

const DOCUMENT: &str = include_str!("head_recorded.json");

fn script_blob() -> String {
    blob_id::<sha1::Sha1>(include_bytes!("../../../../../quint/check.py"))
}

static TABLES: LazyLock<Vec<(String, Value)>> = LazyLock::new(|| {
    recorded_tests::rows(DOCUMENT, &script_blob(), "tables")
        .unwrap()
        .iter()
        .map(|row| {
            let row = object(row);
            assert_eq!(row.len(), 2, "{row:?}");
            let name = text(row.get("name").unwrap()).to_owned();
            (name, row.get("value").unwrap().clone())
        })
        .collect()
});

static CALLS: LazyLock<Vec<(String, Vec<Value>, Value)>> = LazyLock::new(|| {
    recorded_tests::rows(DOCUMENT, &script_blob(), "calls")
        .unwrap()
        .iter()
        .map(|row| {
            let row = object(row);
            assert_eq!(row.len(), 3, "{row:?}");
            let function = text(row.get("function").unwrap()).to_owned();
            let args = array(row.get("args").unwrap()).to_vec();
            (function, args, row.get("result").unwrap().clone())
        })
        .collect()
});

fn table(name: &str) -> &'static Value {
    TABLES
        .iter()
        .find(|(recorded, _)| recorded == name)
        .map(|(_, value)| value)
        .unwrap_or_else(|| panic!("no recorded table {name}"))
}

fn calls(function: &str) -> impl Iterator<Item = &'static (String, Vec<Value>, Value)> {
    CALLS.iter().filter(move |(name, _, _)| name == function)
}

fn owned(names: &[&str]) -> Vec<String> {
    names.iter().map(|name| name.to_string()).collect()
}

fn owned_pairs(rows: &[(&str, &str)]) -> Vec<(String, String)> {
    rows.iter()
        .map(|(a, b)| (a.to_string(), b.to_string()))
        .collect()
}

fn entries(v: &Value) -> Vec<(String, String)> {
    object(v)
        .iter()
        .map(|(key, v)| (key.to_str().unwrap().to_owned(), text(v).to_owned()))
        .collect()
}

fn pair(v: &Value) -> (String, String) {
    pairs(&Value::Array(vec![v.clone()])).remove(0)
}

fn flag(v: &Value) -> bool {
    let Value::Bool(b) = v else {
        panic!("expected a flag: {v:?}")
    };
    *b
}

fn recorded_schedule(v: &Value) -> Option<(String, Vec<(String, String)>)> {
    let schedule = object(v);
    if schedule.is_empty() {
        return None;
    }
    assert_eq!(schedule.len(), 2, "{v:?}");
    let step = text(schedule.get("step").unwrap()).to_owned();
    Some((step, entries(schedule.get("settings").unwrap())))
}

fn our_schedule(schedule: Schedule) -> (String, Vec<(String, String)>) {
    (schedule.step.into(), owned_pairs(schedule.settings))
}
#[test]
fn the_recording_names_the_tree_s_blobs() {
    assert!(recorded_tests::rows(DOCUMENT, &script_blob(), "tables").is_ok());
    assert_eq!(
        recorded_tests::blobs(DOCUMENT).unwrap(),
        [
            (
                "quint/tenure_check.py".to_owned(),
                blob_id::<sha1::Sha1>(include_bytes!("../../../../../quint/tenure_check.py")),
            ),
            (
                "quint/standbys_check.py".to_owned(),
                blob_id::<sha1::Sha1>(include_bytes!("../../../../../quint/standbys_check.py")),
            ),
        ]
    );
}

#[test]
fn every_recorded_table_and_call_is_one_the_cases_compare() {
    let names: Vec<&str> = TABLES.iter().map(|(name, _)| name.as_str()).collect();
    assert_eq!(
        names,
        [
            "CONSTANTS",
            "INVARIANTS",
            "TAKEOVER_INVARIANTS",
            "WITNESSES",
            "FLIP_CONDITION",
            "DEVICE_FAILURE_RETIRES",
            "DEVICE_FAILURE_TARGET",
            "RECORDED_HOLDER_RETIRES",
            "CONFIRMED",
            "TAKEOVER_HOLDER",
            "NAMED",
            "TENURE_CHECK",
            "BIND_WITHOUT_EVENT",
            "MUTANTS",
            "RESTART_ONLY",
            "RESTART_ALSO",
            "RESTART_STEP",
            "RESTART_CASES",
            "TAKEOVER_STEP",
            "TAKEOVER_CASES",
        ]
    );
    let counts =
        ["schedule", "fresh_foreign_attach", "mid_tenure", "arm"].map(|f| calls(f).count());
    assert_eq!(counts, [83, 2, 4, 4]);
    assert_eq!(CALLS.len(), counts.iter().sum::<usize>());
}

#[test]
fn the_constant_and_the_three_name_lists_are_the_recorded_rows() {
    assert_eq!(entries(table("CONSTANTS")), owned_pairs(CONSTANTS));
    assert_eq!(texts(table("INVARIANTS")), owned(&INVARIANTS));
    assert_eq!(
        texts(table("TAKEOVER_INVARIANTS")),
        owned(&TAKEOVER_INVARIANTS)
    );
    assert_eq!(texts(table("WITNESSES")), owned(&WITNESSES));
}

#[test]
fn the_nine_model_texts_are_the_recorded_texts() {
    for (name, ours) in [
        ("FLIP_CONDITION", FLIP_CONDITION),
        ("CONFIRMED", CONFIRMED),
        ("TAKEOVER_HOLDER", TAKEOVER_HOLDER),
        ("NAMED", NAMED),
        ("TENURE_CHECK", TENURE_CHECK),
    ] {
        assert_eq!(text(table(name)), ours, "{name}");
    }
    for (name, ours) in [
        ("DEVICE_FAILURE_RETIRES", DEVICE_FAILURE_RETIRES),
        ("DEVICE_FAILURE_TARGET", DEVICE_FAILURE_TARGET),
        ("RECORDED_HOLDER_RETIRES", RECORDED_HOLDER_RETIRES),
        ("BIND_WITHOUT_EVENT", BIND_WITHOUT_EVENT),
    ] {
        assert_eq!(pair(table(name)), owned_pairs(&[ours])[0], "{name}");
    }
}

#[test]
fn the_51_mutants_are_the_recorded_rows_in_order() {
    let recorded: Vec<_> = object(table("MUTANTS"))
        .iter()
        .map(|(name, row)| {
            let [invariant, replacements @ ..] = array(row) else {
                panic!("an empty mutant row: {row:?}")
            };
            let replacements: Vec<_> = replacements.iter().map(pair).collect();
            (
                name.to_str().unwrap().to_owned(),
                text(invariant).to_owned(),
                replacements,
            )
        })
        .collect();
    let ours: Vec<_> = MUTANTS
        .iter()
        .map(|(name, invariant, replacements)| {
            (
                name.to_string(),
                invariant.to_string(),
                owned_pairs(replacements),
            )
        })
        .collect();
    assert_eq!(ours, recorded);
    let shapes = [1, 2, 3].map(|n| MUTANTS.iter().filter(|row| row.2.len() == n).count());
    assert_eq!(shapes, [44, 6, 1]);
}
#[test]
fn the_schedule_tables_and_every_recorded_schedule_call_agree() {
    assert_eq!(texts(table("RESTART_ONLY")), owned(&RESTART_ONLY));
    assert_eq!(texts(table("RESTART_ALSO")), owned(&RESTART_ALSO));
    assert_eq!(
        recorded_schedule(table("RESTART_STEP")),
        Some(our_schedule(RESTART_STEP))
    );
    assert_eq!(
        recorded_schedule(table("TAKEOVER_STEP")),
        Some(our_schedule(TAKEOVER_STEP))
    );
    assert_eq!(texts(table("RESTART_CASES")), owned(&RESTART_CASES));
    assert_eq!(texts(table("TAKEOVER_CASES")), owned(&TAKEOVER_CASES));
    let mut states = [0; 4];
    let mut asked = Vec::new();
    for (_, args, result) in calls("schedule") {
        let [name] = args.as_slice() else {
            panic!("schedule takes one name: {args:?}")
        };
        let name = text(name);
        asked.push(name);
        assert_eq!(
            schedule(name).map(our_schedule),
            recorded_schedule(result),
            "{name}"
        );
        let takeover = TAKEOVER_CASES.contains(&name);
        let restart = RESTART_CASES.contains(&name);
        states[usize::from(takeover) * 2 + usize::from(restart)] += 1;
    }
    assert!(states.iter().all(|&n| n > 0), "{states:?}");
    assert!(TAKEOVER_CASES.contains(&"restart-retires-recorded-holder"));
    assert!(RESTART_CASES.contains(&"restart-retires-recorded-holder"));
    let mutants = MUTANTS.iter().map(|row| row.0);
    let listed = RESTART_CASES.iter().chain(TAKEOVER_CASES.iter()).copied();
    for name in listed.chain(mutants).chain(WITNESSES) {
        assert!(asked.contains(&name), "{name} is not asked");
    }
    assert!(asked.contains(&"safety"));
}

#[test]
fn each_builder_gives_the_recorded_actions() {
    for (function, args, result) in CALLS.iter().filter(|(f, _, _)| f != "schedule") {
        let actions = match (function.as_str(), args.as_slice()) {
            ("fresh_foreign_attach", [stale]) => fresh_foreign_attach(flag(stale)),
            ("mid_tenure", [event]) => mid_tenure(text(event), false),
            ("mid_tenure", [event, unregisters]) => mid_tenure(text(event), flag(unregisters)),
            ("arm", [Value::Integer(p)]) => arm(p.to_string().parse().unwrap()),
            call => panic!("unknown call {call:?}"),
        };
        assert_eq!(actions, texts(result), "{function}{args:?}");
    }
}
