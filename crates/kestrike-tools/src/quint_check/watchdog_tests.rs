//! Watchdog cases against the rows recorded from the script.

use super::super::recorded_tests::{control, family};
use super::*;

const DOCUMENT: &str = include_str!("watchdog_recorded.json");

#[test]
fn recorded_rows_hold_and_the_model_digest_holds_while_the_model_blob_matches() {
    assert_eq!(family(DOCUMENT, FAMILY_NAME).unwrap().0, 24);
}

#[test]
fn a_changed_recorded_row_fails_the_comparison() {
    control(DOCUMENT, FAMILY_NAME);
}

#[test]
fn a_kill_counts_through_the_first_named_action_and_refuses_a_recipe_without_it() {
    assert_eq!(
        kill(
            "DeadlineFromOwnArm",
            &["pass(2)", "rearm", "wake(0)", "rearm"],
            "rearm"
        ),
        Ok(Integer::from(3usize))
    );
    assert_eq!(
        kill("DeadlineFromOwnArm", &["pass(2)", "wake(0)"], "rearm")
            .unwrap_err()
            .to_string(),
        "watchdog-mutant-DeadlineFromOwnArm: the recipe holds no rearm"
    );
}
