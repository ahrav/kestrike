//! The capture tests check rows recorded by the script and the trace lengths `KILLS` gives.

use super::super::forms_tests::probe_unbound_family;
use super::super::recorded_tests::control;
use super::*;

const DOCUMENT: &str = include_str!("capture_recorded.json");

#[test]
fn recorded_rows_hold_and_the_model_digest_holds_while_the_model_blob_matches_and_each_changed_row_fails()
 {
    control(DOCUMENT, FAMILY_NAME, 18);
}

#[test]
fn an_ordinary_replay_reads_the_model_and_each_argv_takes_the_given_executable_directory_and_port()
{
    probe_unbound_family(FAMILY_NAME, DOCUMENT);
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
    let generated = cases(None).unwrap();
    let traced: Vec<_> = generated
        .iter()
        .filter(|c| c.fields().trace.is_some())
        .map(|c| c.fields().name.as_str())
        .collect();
    assert_eq!(
        traced,
        [
            "capture-mutant-CaptureConsistent",
            "capture-mutant-UnitsExclusive",
            "capture-mutant-LedgerConserved",
            "capture-mutant-CaptureConsistent-cursor",
        ]
    );
}

#[test]
fn each_traced_capture_mutant_of_the_listing_ends_inside_its_recipe() {
    let quint = std::path::Path::new(env!("CARGO_MANIFEST_DIR")).join("../../quint");
    let mut early = Vec::new();
    for case in super::super::DISPATCH.cases(&quint).unwrap() {
        let f = case.fields();
        if let Some(trace) = f.trace.as_ref().filter(|_| f.family == FAMILY_NAME) {
            let last = Integer::from(f.recipe.len() + 1);
            assert!(
                Integer::from(2usize) <= *trace && *trace < last,
                "{}",
                f.name
            );
            early.push(f.name.clone());
        }
    }
    assert_eq!(
        early,
        [
            "capture-mutant-CaptureConsistent",
            "capture-mutant-UnitsExclusive",
            "capture-mutant-LedgerConserved",
            "capture-mutant-CaptureConsistent-cursor",
        ]
    );
}
