//! The tests compare grace cases with the rows recorded from the script. The document holds the blob
//! of `quint/grace_check.py`, `5c78f27fe29e5a99162246d34716f14dd97e1e3c`, which the tests compare
//! with the frozen module's blob.

use super::super::recorded_tests::control;
use super::*;

const DOCUMENT: &str = include_str!("grace_recorded.json");

#[test]
fn recorded_rows_hold_and_the_model_digest_and_reach_rows_hold_while_the_model_blob_matches_and_each_changed_row_fails()
 {
    control(DOCUMENT, FAMILY_NAME, 36);
}
