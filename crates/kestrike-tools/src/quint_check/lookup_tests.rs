//! The tests compare lookup cases with the rows recorded from the script. The document holds the blob
//! of `quint/lookup_check.py`, `e7d15c36c3131c84e9e0fdc5b52437eb8a14b14c`, which the tests compare
//! with the frozen module's blob.

use super::super::recorded_tests::control;
use super::*;

const DOCUMENT: &str = include_str!("lookup_recorded.json");

#[test]
fn recorded_rows_hold_and_the_model_digest_and_reach_rows_hold_while_the_model_blob_matches_and_each_changed_row_fails()
 {
    control(DOCUMENT, FAMILY_NAME, 35);
}
