//! The capture tests check rows recorded by the script and the trace lengths `KILLS` gives. The document
//! holds the blob of `quint/capture_check.py`, `0d0722ba4fba35dbe2148fe94f7424e4bdfb6e74`, which the tests compare
//! with the frozen module's blob. The replay case's rows stand behind the script's: the family declares that
//! case alone, and the tests hold it to the committed traces it binds.

use std::fs;
use std::os::unix::fs::PermissionsExt;
use std::path::Path;

use super::super::DISPATCH;
use super::super::forms_tests::{checkout_quint, probe_unbound_argv};
use super::super::keyops::tests::damage;
use super::super::recorded_tests::{control, retired};
use super::*;
use crate::paths::tests::Scratch;

const DOCUMENT: &str = include_str!("capture_recorded.json");

#[test]
fn recorded_rows_hold_and_the_model_digest_holds_while_the_model_blob_matches_and_each_changed_row_fails()
 {
    control(DOCUMENT, FAMILY_NAME, 19);
}

#[test]
fn the_recording_holds_in_a_tree_without_the_family_module_and_refuses_another_module_blob() {
    retired(DOCUMENT, FAMILY_NAME, 19);
}

#[test]
fn each_argv_takes_the_given_executable_directory_and_port_and_the_replay_s_names_its_test() {
    probe_unbound_argv(DOCUMENT, FAMILY_NAME);
    let replay = replay();
    let argv = (FAMILY.argv)(&replay, "/opt/q".as_ref(), Path::new("/run/x"), None, None);
    assert_eq!(argv, Ok(forms::replay_argv(REPLAY_TEST)));
    assert!(REPLAY_TEST.starts_with("storage::capture_replay_tests::"));
}

fn replay() -> Case {
    let replays = cases(None).unwrap().into_iter();
    let mut replays = replays.filter(|case| case.fields().command == Command::Replay);
    let replay = replays.next().unwrap();
    assert_eq!(replay.fields().name, "capture-replay");
    assert!(replays.next().is_none(), "the family declares one replay");
    replay
}

/// The declaration names the four committed traces in the order of `REPLAY_TRACES`, each with its recipe, its
/// count of steps and the family's model, 43 steps together: the recipes of the three runs and the
/// schedule of the cursor mutant.
#[test]
fn the_replay_declares_each_committed_trace_with_its_recipe_steps_and_model() {
    let replay = replay();
    assert_eq!(
        DISPATCH.replay_steps(&replay).unwrap().unwrap(),
        [13usize, 9, 10, 11].map(Integer::from)
    );
    let declared = DISPATCH.replay_traces(&replay).unwrap().unwrap();
    assert_eq!(
        (declared.directory(), declared.key()),
        (FIXTURES, "capture")
    );
    assert_eq!(declared.traces().len(), REPLAY_TRACES.len());
    for (trace, (name, recipe)) in declared.traces().iter().zip(REPLAY_TRACES) {
        let actions = recipe.iter().map(|&action| Value::String(action.into()));
        let mut metadata = Object::new();
        metadata.insert("recipe", Value::Array(actions.collect()));
        metadata.insert("steps", Value::Integer(Integer::from(recipe.len())));
        assert_eq!((trace.name(), trace.model()), (name, "capture.qnt"));
        assert_eq!(trace.metadata(), &metadata, "{name}");
    }
    let names: Vec<&str> = REPLAY_TRACES.iter().map(|(name, _)| *name).collect();
    assert_eq!(names, ["reuse", "boundExcluded", "overflow", "visited"]);
    let cursor = MUTANTS
        .iter()
        .find(|(name, ..)| *name == "CaptureConsistent-cursor");
    let recipes = [RUNS[0].1, RUNS[1].1, RUNS[2].1, cursor.unwrap().1];
    assert!(REPLAY_TRACES.iter().map(|(_, recipe)| *recipe).eq(recipes));
}

/// The replay's inputs stand only where the committed directory holds the declared traces and no other,
/// each with its declared recipe, its steps and the digest of the model beside it.
#[test]
fn the_replay_binds_the_committed_traces_and_refuses_each_departure_from_its_declaration() {
    let replay = replay();
    let declared = DISPATCH.replay_traces(&replay).unwrap().unwrap();
    let top = checkout_quint().join("..");
    let names = "capture_replay_fixtures: fixture names differ from the declaration";
    let drifted = "reuse: fixture model, recipe or bounds drifted";
    for (defect, refusal) in [
        ("clean", None),
        ("missing", Some(names)),
        ("extra", Some(names)),
        (
            "short",
            Some("reuse: fixture stopped before its final action"),
        ),
        ("recipe", Some(drifted)),
        ("digest", Some(drifted)),
    ] {
        let scratch = Scratch::new("capture-traces");
        let source = scratch.0.join("quint");
        let directory = scratch.0.join(declared.directory());
        fs::create_dir(&source).unwrap();
        fs::create_dir_all(&directory).unwrap();
        crate::quint_check::sweep_tests::staged(&checkout_quint(), MODEL, &source).unwrap();
        for trace in declared.traces() {
            let leaf = format!("{}.itf.json", trace.name());
            let candidate = directory.join(&leaf);
            crate::quint_check::sweep_tests::staged(
                &top.join(declared.directory()),
                &leaf,
                &directory,
            )
            .unwrap();
            fs::set_permissions(candidate, fs::Permissions::from_mode(0o600)).unwrap();
        }
        damage(&directory, ("reuse", FAMILY_NAME), defect);
        let inputs = DISPATCH.inputs(&replay, &source);
        match refusal {
            None => assert_eq!(inputs.unwrap().len(), 2),
            Some(sentence) => assert_eq!(inputs.unwrap_err().to_string(), sentence, "{defect}"),
        }
    }
}

#[test]
fn a_kill_counts_through_the_named_occurrence_and_refuses_a_recipe_with_fewer() {
    let recipe = ["start", "scan", "remove(0)", "scan", "scan"];
    assert_eq!(
        kill("UnitsExclusive", &recipe, "scan", 0),
        Ok(Integer::from(3usize))
    );
    assert_eq!(
        kill("UnitsExclusive", &recipe, "scan", 1),
        Ok(Integer::from(5usize))
    );
    assert_eq!(
        kill("UnitsExclusive", &recipe[..3], "scan", 1)
            .unwrap_err()
            .to_string(),
        "capture-mutant-UnitsExclusive: the recipe holds scan fewer than 2 times"
    );
}

#[test]
fn traces_come_from_each_kill_s_mutant_and_refuse_a_kill_that_names_none() {
    assert_eq!(
        traces(&KILLS, &MUTANTS),
        Ok(vec![
            ("CaptureConsistent", Integer::from(12usize)),
            ("UnitsExclusive", Integer::from(10usize)),
            ("LedgerConserved", Integer::from(6usize)),
            ("CaptureConsistent-cursor", Integer::from(6usize)),
        ])
    );
    assert_eq!(
        traces(&[("Absent", "scan", 0)], &MUTANTS)
            .unwrap_err()
            .to_string(),
        "capture: the kill Absent names no mutant"
    );
    assert_eq!(
        traces(
            &[("LedgerConserved-release-before-hook", "scan", 1)],
            &MUTANTS
        )
        .unwrap_err()
        .to_string(),
        "capture-mutant-LedgerConserved-release-before-hook: the recipe holds scan fewer than 2 times"
    );
}

#[test]
fn each_traced_capture_mutant_of_the_listing_ends_inside_its_recipe() {
    let mut early = Vec::new();
    for case in super::super::DISPATCH.cases(&checkout_quint()).unwrap() {
        let f = case.fields();
        let last = Integer::from(f.recipe.len() + 1);
        if let Some(trace) = f.trace.as_ref().filter(|t| {
            f.family == FAMILY_NAME
                && !f.mutations.is_empty()
                && !f.recipe.is_empty()
                && **t != last
        }) {
            assert!(
                Integer::from(2usize) <= *trace && *trace < last,
                "{}",
                f.name
            );
            early.push(f.name.clone());
        }
    }
    for name in [
        "capture-mutant-CaptureConsistent",
        "capture-mutant-UnitsExclusive",
        "capture-mutant-LedgerConserved",
        "capture-mutant-CaptureConsistent-cursor",
    ] {
        assert!(early.iter().any(|n| n == name), "{name}");
    }
}
