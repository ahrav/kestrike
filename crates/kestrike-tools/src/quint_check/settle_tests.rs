//! Settle cases against the rows recorded from the script.

use super::super::recorded_tests::{control, family};
use super::*;

const DOCUMENT: &str = include_str!("settle_recorded.json");

#[test]
fn recorded_rows_hold_and_the_model_digest_holds_while_the_model_blob_matches() {
    assert_eq!(family(DOCUMENT, FAMILY_NAME).unwrap().0, 37);
}

#[test]
fn a_changed_recorded_row_fails_the_comparison() {
    control(DOCUMENT, FAMILY_NAME);
}
