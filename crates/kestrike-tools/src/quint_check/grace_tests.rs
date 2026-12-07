//! The tests compare grace cases with the rows recorded from the script.

use super::super::recorded_tests::{control, family};
use super::*;

const DOCUMENT: &str = include_str!("grace_recorded.json");

#[test]
fn recorded_rows_hold_and_the_model_digest_and_reach_rows_hold_while_the_model_blob_matches() {
    assert_eq!(family(DOCUMENT, FAMILY_NAME).unwrap().0, 36);
}

#[test]
fn a_changed_recorded_row_fails_the_comparison() {
    control(DOCUMENT, FAMILY_NAME);
}

#[test]
fn the_cases_refuse_without_the_model_text() {
    assert_eq!(
        cases(None).unwrap_err().to_string(),
        "grace: the cases need the model's text"
    );
}
