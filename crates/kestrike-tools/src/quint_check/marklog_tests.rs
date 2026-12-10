//! The tests compare marklog cases with the rows recorded from the script. The document holds the blob
//! of `quint/marklog_check.py`, `a33e0092b4898a5ae430cfce219b39bfd9202075`, which the tests compare
//! with the frozen module's blob.

use super::super::forms_tests::{probe_unbound_argv, probe_unbound_replay};
use super::super::recorded_tests::control;
use super::*;

const DOCUMENT: &str = include_str!("marklog_recorded.json");

#[test]
fn recorded_rows_hold_and_the_model_digest_holds_while_the_model_blob_matches_and_each_changed_row_fails()
 {
    control(DOCUMENT, FAMILY_NAME, 33);
}

#[test]
fn an_ordinary_replay_reads_the_model_and_each_argv_takes_the_given_executable_directory_and_port()
{
    probe_unbound_argv(DOCUMENT, FAMILY_NAME);
    probe_unbound_replay(FAMILY_NAME);
}

#[test]
fn a_named_mutation_is_its_row_s_and_a_name_with_no_row_refuses() {
    assert_eq!(
        mutation_of(&MUTANTS, "whole-replacement-tears"),
        Ok((MUTANTS[3].2.0.into(), MUTANTS[3].2.1.into()))
    );
    assert_eq!(
        mutation_of(&MUTANTS[..3], "whole-replacement-tears")
            .unwrap_err()
            .to_string(),
        "marklog: no mutant is named whole-replacement-tears"
    );
    assert_eq!(TEARS, ["read(Set(3))", "crash(Set(1, 2), Set())"]);
}

#[test]
fn the_checked_runs_are_the_first_three_rows_of_the_recipes() {
    let generated = cases(None).unwrap();
    let runs: Vec<_> = generated
        .iter()
        .map(Case::fields)
        .filter(|f| {
            f.name.starts_with("marklog-run-") && f.invariant.as_deref() == Some("runSafety")
        })
        .filter(|f| f.expected == Expected::Ok)
        .map(|f| (f.name.clone(), f.recipe.clone()))
        .collect();
    let rows: Vec<_> = RECIPES[..3]
        .iter()
        .map(|&(name, recipe)| {
            (
                format!("marklog-run-{}", name.replace('_', "-")),
                recipe.iter().map(|&a| a.to_string()).collect::<Vec<_>>(),
            )
        })
        .collect();
    assert_eq!(runs, rows);
}
