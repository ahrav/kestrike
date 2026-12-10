//! Register cases against the rows recorded from the script. The document holds the blob
//! of `quint/register_check.py`, `44932870de8a3c32aa4ccc94b0ba27f7485dcf21`, which the tests compare
//! with the frozen module's blob.

use super::super::recorded_tests::control;
use super::*;

const DOCUMENT: &str = include_str!("register_recorded.json");

#[test]
fn recorded_rows_hold_and_the_model_digest_and_reach_rows_hold_while_the_model_blob_matches_and_each_changed_row_fails()
 {
    control(DOCUMENT, FAMILY_NAME, 30);
}
