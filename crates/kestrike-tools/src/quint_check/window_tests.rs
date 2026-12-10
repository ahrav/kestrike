//! The tests compare window cases with the rows of `window_recorded.json`.
//! The document holds the blob of `quint/window_check.py`,
//! `33773d5af23c384a0954c8fc4727bd5607cfe60a`, which the tests compare with the frozen module's blob.

use super::super::recorded_tests::control;
use super::*;

const DOCUMENT: &str = include_str!("window_recorded.json");

#[test]
fn recorded_rows_hold_and_the_model_digest_holds_while_the_model_blob_matches_and_each_changed_row_fails()
 {
    control(DOCUMENT, FAMILY_NAME, 63);
}
