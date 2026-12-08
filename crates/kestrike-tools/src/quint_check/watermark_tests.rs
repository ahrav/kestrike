//! The tests compare watermark cases with the rows of `watermark_recorded.json`.

use super::super::recorded_tests::control;
use super::*;

const DOCUMENT: &str = include_str!("watermark_recorded.json");

#[test]
fn recorded_rows_hold_and_the_model_digest_holds_while_the_model_blob_matches_and_each_changed_row_fails()
 {
    control(DOCUMENT, FAMILY_NAME, 56);
}

#[test]
fn the_restart_mutant_traces_through_the_first_restart_and_a_missing_mutant_refuses() {
    let case = restarted().unwrap();
    assert_eq!(case.fields().trace, Some(Integer::from(4usize)));
    assert_eq!(case.fields().recipe[2], "restart");
    assert_eq!(
        mutation("absent").unwrap_err().to_string(),
        "watermark: no mutant is named absent"
    );
}
