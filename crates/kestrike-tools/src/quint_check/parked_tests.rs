//! The tests compare parked cases with the rows of `parked_recorded.json`. The document holds the
//! blob of `quint/parked_check.py`, `2e99ab978e186ff357621563a5a03cf0e8d15b7a`, which the tests
//! compare with the frozen module's blob.

use super::super::recorded_tests::control;
use super::*;

const DOCUMENT: &str = include_str!("parked_recorded.json");

#[test]
fn recorded_rows_hold_and_the_model_digest_holds_while_the_model_blob_matches_and_each_changed_row_fails()
 {
    control(DOCUMENT, FAMILY_NAME, 45);
}

#[test]
fn a_kill_counts_through_the_second_visit_and_refuses_a_recipe_with_one() {
    assert_eq!(
        kill(
            "OnlyOwedVisited",
            &["park(0, 0)", "visit", "owe(0)", "visit", "visit"]
        ),
        Ok(Integer::from(5usize))
    );
    assert_eq!(
        kill("OnlyOwedVisited", &["visit", "endPass"])
            .unwrap_err()
            .to_string(),
        "parked-mutant-OnlyOwedVisited: the recipe holds no second visit"
    );
}

#[test]
fn traces_come_from_each_kill_s_mutant_and_refuse_a_kill_that_names_none() {
    let mutants: [(&str, Parts, forms::Mutation); 2] = [
        ("Held", &[&["visit"], &["owe(0)", "visit"]], ("a", "b")),
        ("Plain", &[&["visit"]], ("a", "b")),
    ];
    assert_eq!(
        traces(&["Held"], &mutants),
        Ok(vec![("Held", Integer::from(4usize))])
    );
    assert_eq!(
        traces(&["Held", "Absent"], &mutants)
            .unwrap_err()
            .to_string(),
        "parked: the kill Absent names no mutant"
    );
    assert_eq!(
        traces(&["Plain"], &mutants).unwrap_err().to_string(),
        "parked-mutant-Plain: the recipe holds no second visit"
    );
    let generated = cases(None).unwrap();
    let traced: Vec<_> = generated
        .iter()
        .filter(|c| !c.fields().mutations.is_empty() && c.fields().trace.is_some())
        .map(|c| c.fields().name.as_str())
        .collect();
    assert_eq!(traced, ["parked-mutant-OnlyOwedVisited"]);
}
