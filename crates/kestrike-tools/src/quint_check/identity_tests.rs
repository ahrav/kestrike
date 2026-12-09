//! The tests compare identity cases with the rows of `identity_recorded.json`. The document holds
//! the blob of `quint/identity_check.py`, `b60b5a6f652f91fdf0ce13b56424cae30e00560f`, which the
//! tests compare with the frozen module's blob.

use super::super::recorded_tests::control;
use super::*;

const DOCUMENT: &str = include_str!("identity_recorded.json");

#[test]
fn recorded_rows_hold_and_the_model_digest_holds_while_the_model_blob_matches_and_each_changed_row_fails()
 {
    control(DOCUMENT, FAMILY_NAME, 32);
}
