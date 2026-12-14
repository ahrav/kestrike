//! Settle cases against the rows recorded from the script. The document holds the blob
//! of `quint/settle_check.py`, `c99ef8d2007587e0300f7b6d5053dc7f45109e1f`, which the tests compare
//! with the frozen module's blob.

use super::super::recorded_tests::control;
use super::*;

const DOCUMENT: &str = include_str!("settle_recorded.json");

#[test]
fn recorded_rows_hold_and_the_model_digest_holds_while_the_model_blob_matches_and_each_changed_row_fails()
 {
    control(DOCUMENT, FAMILY_NAME, 37);
}
