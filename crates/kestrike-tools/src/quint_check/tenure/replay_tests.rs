//! The `tenure-replay` case requires committed traces as inputs.

use std::ffi::OsStr;
use std::path::Path;

use super::*;
use crate::quint_check::case_tests::{array, object, text};
use crate::quint_check::{DISPATCH, recorded_tests, verify_fixtures};

const WRITER_RECORDED: &str = include_str!("writer_recorded.json");
fn rows(key: &str) -> Vec<Value> {
    recorded_tests::rows(WRITER_RECORDED, key).unwrap()
}

#[test]
fn each_trace_starts_at_its_root_and_steps_its_recipe() {
    let rows = rows("rows");
    let declared = replay_declaration().unwrap();
    assert_eq!((rows.len(), declared.traces().len()), (23, 23));
    let frames = project(|recipe| Ok(recipe.frame())).unwrap();
    assert_eq!(frames.len(), rows.len());
    for ((row, trace), frame) in rows.iter().zip(declared.traces()).zip(frames) {
        let row = object(row);
        assert_eq!(trace.name(), text(row.get("name").unwrap()));
        assert_eq!(trace.model(), "tenure.qnt");
        assert_eq!(frame, text(row.get("case").unwrap()));
        let mut metadata = object(row.get("meta").unwrap()).clone();
        assert!(metadata.remove("model_sha256").is_some());
        assert_eq!(trace.metadata(), &metadata, "{}", trace.name());
    }
}

#[test]
fn tenure_replay_binds_the_committed_traces() {
    let top = Path::new(env!("CARGO_MANIFEST_DIR")).join("../..");
    let source = top.join("quint");
    let declared = replay_declaration().unwrap();
    assert_eq!(declared.traces().len(), 23);
    verify_fixtures(
        &top.join(declared.directory()),
        &source,
        declared.key(),
        declared.traces(),
    )
    .unwrap();
}

#[test]
fn the_handoff_replay_binds_its_own_traces_and_runs_its_test_in_the_failover_target() {
    let cases = super::super::cases::family_cases().unwrap();
    let replay = cases.last().unwrap();
    assert_eq!(replay.fields().name, "tenure-handoff-replay");
    let source = Path::new(env!("CARGO_MANIFEST_DIR")).join("../../quint");
    let declared = DISPATCH.replay_traces(replay).unwrap().unwrap();
    let steps: Vec<_> = (declared.traces().iter())
        .map(|trace| (trace.name(), trace.steps().clone()))
        .collect();
    assert_eq!(
        steps,
        [
            ("handoffAcknowledged", Integer::from(4_usize)),
            ("handoffUnknownCommitted", Integer::from(4_usize)),
            ("handoffUnknownUncommitted", Integer::from(3_usize)),
        ]
    );
    DISPATCH.inputs(replay, &source).unwrap();
    let (quint, evidence) = (OsStr::new("quint"), Path::new("evidence"));
    let argv = DISPATCH.command(replay, quint, evidence, None, None);
    let argv = argv.unwrap();
    let argv: Vec<_> = argv.iter().map(|word| word.to_str().unwrap()).collect();
    #[rustfmt::skip]
    let expected = [
        "cargo", "test", "-p", "kestrike", "--test", "failover_unit", "--", "--ignored", "--exact",
        "host::duties::transfer_tests::handoff_replay_tests::generated_handoff_traces_replay", "--nocapture",
    ];
    assert_eq!(argv, expected);
}

#[test]
fn a_recipe_that_names_an_action_the_replay_maps_to_no_call_is_refused_before_its_run() {
    let rows = rows("refusals");
    let mut checked = 0;
    for row in &rows {
        let row = object(row);
        let Some(actions) = row.get("recipe") else {
            continue;
        };
        let actions: Vec<_> = array(actions).iter().map(text).collect();
        let refused = recipe("polled", "serving", &[&actions]).unwrap_err();
        let expected = match text(row.get("class").unwrap()) {
            "ValueError" => text(row.get("error").unwrap()),
            "TypeError" => "polled: a recipe action starts with no word",
            other => panic!("unexpected recorded refusal {other}"),
        };
        assert_eq!(refused.0, expected, "{actions:?}");
        checked += 1;
    }
    assert_eq!(checked, 3);
}

#[test]
fn a_recipe_with_an_unknown_root_is_refused() {
    for (root, expected) in [("retired", "'retired'"), ("retired's", "\"retired's\"")] {
        let refused = recipe("root-miss", root, &[&["decideAny"]]).unwrap_err();
        assert_eq!(refused.to_string(), expected);
    }
}

#[test]
fn the_recipes_name_every_action_the_generator_admits() {
    let declared = replay_declaration().unwrap();
    let mut named = BTreeSet::new();
    for trace in declared.traces() {
        let Some(Value::Array(actions)) = trace.metadata().get("recipe") else {
            panic!("{} needs a recipe", trace.name());
        };
        let actions: Vec<_> = actions
            .iter()
            .map(crate::quint_check::case_tests::text)
            .collect();
        named.extend(words(trace.name(), &actions).unwrap());
    }
    assert_eq!(named, ACTIONS.into_iter().collect());
}
