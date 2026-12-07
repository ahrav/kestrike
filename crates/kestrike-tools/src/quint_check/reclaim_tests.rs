//! The tests compare reclaim cases with the rows recorded from the script.

use super::super::recorded_tests::{control, family};
use super::*;

const DOCUMENT: &str = include_str!("reclaim_recorded.json");

#[test]
fn recorded_rows_hold_and_the_model_digest_and_reach_rows_hold_while_the_model_blob_matches() {
    assert_eq!(family(DOCUMENT, FAMILY_NAME).unwrap().0, 33);
}

#[test]
fn a_changed_recorded_row_fails_the_comparison() {
    control(DOCUMENT, FAMILY_NAME);
}

#[test]
fn the_cases_refuse_without_the_model_text() {
    assert_eq!(
        cases(None).unwrap_err().to_string(),
        "reclaim: the cases need the model's text"
    );
}
