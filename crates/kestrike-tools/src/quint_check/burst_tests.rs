//! The tests compare burst cases with the rows recorded from the script.

use super::super::recorded_tests::{control, family};
use super::*;

const DOCUMENT: &str = include_str!("burst_recorded.json");

#[test]
fn recorded_rows_hold_and_the_model_digest_holds_while_the_model_blob_matches() {
    assert_eq!(family(DOCUMENT, FAMILY_NAME).unwrap().0, 33);
}

#[test]
fn a_changed_recorded_row_fails_the_comparison() {
    control(DOCUMENT, FAMILY_NAME);
}
