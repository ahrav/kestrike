//! The tests compare burst cases with the rows recorded from the script. The document holds the blob
//! of `quint/burst_check.py`, `cd0bd1f4694084c8bfef2bcd650e3da37fdb1cd3`, which the tests compare
//! with the frozen module's blob.

use super::super::recorded_tests::control;
use super::*;

const DOCUMENT: &str = include_str!("burst_recorded.json");

#[test]
fn recorded_rows_hold_and_the_model_digest_holds_while_the_model_blob_matches_and_each_changed_row_fails()
 {
    control(DOCUMENT, FAMILY_NAME, 33);
}
