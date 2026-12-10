//! The custody tests check rows recorded by the script and the lookup error when an invariant
//! names no listed mutant. The document holds the blob of `quint/custody_check.py`,
//! `ef26dbf54343b1038f769933d89d88b35936eb8b`, which the tests compare with the frozen module's blob.

use super::super::forms_tests::{probe_unbound_argv, probe_unbound_replay};
use super::super::recorded_tests::control;
use super::*;

const DOCUMENT: &str = include_str!("custody_recorded.json");

#[test]
fn recorded_rows_hold_and_the_model_digest_holds_while_the_model_blob_matches_and_each_changed_row_fails()
 {
    control(DOCUMENT, FAMILY_NAME, 40);
}

#[test]
fn an_ordinary_replay_reads_the_model_and_each_argv_takes_the_given_executable_directory_and_port()
{
    probe_unbound_argv(DOCUMENT, FAMILY_NAME);
    probe_unbound_replay(FAMILY_NAME);
}

#[test]
fn the_charged_mutant_takes_its_invariant_s_recipe_and_refuses_an_invariant_that_names_no_mutant() {
    assert_eq!(
        recipe_of(&MUTANTS, "FailedRestartReturnsEvery"),
        Ok(&[
            "send(2, 2, \"none\")",
            "reclaim(true, true, true, false, true)"
        ][..])
    );
    assert_eq!(
        recipe_of(&MUTANTS[..2], "FailedRestartReturnsEvery")
            .unwrap_err()
            .to_string(),
        "custody: no mutant is named FailedRestartReturnsEvery"
    );
    let generated = cases(None).unwrap();
    let charged = generated.last().unwrap().fields();
    assert_eq!(
        charged.name,
        "custody-mutant-FailedRestartReturnsEvery-charged"
    );
    assert_eq!(charged.recipe, MUTANTS[2].1);
}
