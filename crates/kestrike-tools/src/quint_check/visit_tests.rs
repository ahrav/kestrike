use super::super::case_tests::fields as recorded_fields;
use super::super::extent::tests::{cases_follow, member, refusals_follow};
use super::*;

const DOCUMENT: &str = include_str!("visit_recorded.json");

#[test]
fn the_visit_cases_texts_and_commands_are_the_recorded_rows() {
    cases_follow("visit", DOCUMENT, 25);
}

#[test]
fn the_visit_refusals_settings_and_reads_are_the_recorded_rows() {
    refusals_follow("visit", DOCUMENT);
}

#[test]
fn a_mutant_holds_bound_ahead_of_its_own_settings_as_recorded() {
    let made = member("visit", DOCUMENT, "made");
    let [row] = made.as_slice() else {
        panic!("one made mutant: {made:?}")
    };
    let table: [MutantRow; 1] = [(
        "Made",
        &["a"],
        ("x", "y"),
        &[("BOUND", "9"), ("EXTRA", "1")],
    )];
    let cases = generate(&table).unwrap();
    assert_eq!(
        cases.last(),
        Some(&Case::try_from(recorded_fields(row)).unwrap())
    );
    assert_eq!(cases.len(), 2 + WITNESSES.len() + 2 * RUNS.len() + 1);
}
