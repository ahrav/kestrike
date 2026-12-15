//! The tests compare report cases with the rows of `report_recorded.json`.
//! The document holds the blob of `quint/report_check.py`,
//! `3a02d84b5afc92809444e4e069be7bdbc6a828f0`, which the tests compare with the frozen module's blob.

use super::super::recorded_tests::control;
use super::*;

const DOCUMENT: &str = include_str!("report_recorded.json");

#[test]
fn recorded_rows_hold_and_the_model_digest_and_reach_rows_hold_while_the_model_blob_matches_and_each_changed_row_fails()
 {
    control(DOCUMENT, FAMILY_NAME, 56);
}
