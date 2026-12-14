//! The tests compare gate cases with the rows recorded from the script. The document holds the blob
//! of `quint/gate_check.py`, `c2908b0dcd85ae5126c7c2bb7b6becf99cd8a827`, which the tests compare
//! with the frozen module's blob.

use super::super::recorded_tests::control;
use super::*;

const DOCUMENT: &str = include_str!("gate_recorded.json");

#[test]
fn recorded_rows_hold_and_the_model_digest_holds_while_the_model_blob_matches_and_each_changed_row_fails()
 {
    control(DOCUMENT, FAMILY_NAME, 39);
}
