//! The capture tests check rows recorded by the script and the trace lengths `KILLS` gives. The document
//! holds the blob of `quint/capture_check.py`, `0d0722ba4fba35dbe2148fe94f7424e4bdfb6e74`, which the tests compare
//! with the frozen module's blob.

use super::super::forms_tests::{checkout_quint, probe_unbound_argv, probe_unbound_replay};
use super::super::recorded_tests::{control, retired};
use super::*;

const DOCUMENT: &str = include_str!("capture_recorded.json");

#[test]
fn recorded_rows_hold_and_the_model_digest_holds_while_the_model_blob_matches_and_each_changed_row_fails()
 {
    control(DOCUMENT, FAMILY_NAME, 18);
}

#[test]
fn the_recording_holds_in_a_tree_without_the_family_module_and_refuses_another_module_blob() {
    retired(DOCUMENT, FAMILY_NAME, 18);
}

#[test]
fn an_ordinary_replay_reads_the_model_and_each_argv_takes_the_given_executable_directory_and_port()
{
    probe_unbound_argv(DOCUMENT, FAMILY_NAME);
    probe_unbound_replay(FAMILY_NAME);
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
