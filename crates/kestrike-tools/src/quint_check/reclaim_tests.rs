//! The tests compare reclaim cases with the rows recorded from the script. The document holds the blob
//! of `quint/reclaim_check.py`, `ba0c2a160358ec4ab53581a001433decc0d1b845`, which the tests compare
//! with the frozen module's blob.

use super::super::recorded_tests::control;
use super::*;

const DOCUMENT: &str = include_str!("reclaim_recorded.json");

#[test]
fn recorded_rows_hold_and_the_model_digest_and_reach_rows_hold_while_the_model_blob_matches_and_each_changed_row_fails()
 {
    control(DOCUMENT, FAMILY_NAME, 33);
}
