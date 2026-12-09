//! The tests compare watermark cases with the rows of `watermark_recorded.json`.
//! The document holds the blob of `quint/watermark_check.py`,
//! `28f7b2e46f1ae3bb8be1e7d6bc89430a4876f075`, which the tests compare with the frozen module's blob.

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
    let case = restarted(&RUNS).unwrap();
    assert_eq!(case.fields().trace, Some(Integer::from(4usize)));
    assert_eq!(case.fields().recipe[2], "restart");
    let run = "watermark-run-restart-keeps-the-mark";
    let twice = [(run, &["read", "restart", "read", "restart"][..], "true")];
    assert_eq!(
        restarted(&twice).unwrap().fields().trace,
        Some(Integer::from(3usize))
    );
    let none = [(run, &["read", "read"][..], "true")];
    assert_eq!(
        restarted(&none).unwrap_err().to_string(),
        format!("{run}-from-empty-mark: the recipe holds no restart")
    );
    assert_eq!(
        restarted(&[]).unwrap_err().to_string(),
        format!("watermark: no run is named {run}")
    );
    assert_eq!(
        mutation("absent").unwrap_err().to_string(),
        "watermark: no mutant is named absent"
    );
}
