//! Watchdog cases against the rows recorded from the script. The document holds the blob
//! of `quint/watchdog_check.py`, `b759a56f35bc1a810793f0a06845b41ab3742197`, which the tests compare
//! with the frozen module's blob.

use super::super::recorded_tests::control;
use super::*;

const DOCUMENT: &str = include_str!("watchdog_recorded.json");

#[test]
fn recorded_rows_hold_and_the_model_digest_holds_while_the_model_blob_matches_and_each_changed_row_fails()
 {
    control(DOCUMENT, FAMILY_NAME, 24);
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

#[test]
fn traces_come_from_each_kill_s_mutant_and_refuse_a_kill_that_names_none() {
    let mutants: [(&str, &[&str], forms::Mutation); 2] = [
        ("Held", &["pass(2)", "rearm", "wake(0)"], ("a", "b")),
        ("Plain", &["rearm"], ("a", "b")),
    ];
    assert_eq!(
        traces(&[("Held", "rearm")], &mutants),
        Ok(vec![("Held", Integer::from(3usize))])
    );
    assert_eq!(
        traces(&[("Held", "rearm"), ("Absent", "rearm")], &mutants)
            .unwrap_err()
            .to_string(),
        "watchdog: the kill Absent names no mutant"
    );
    assert_eq!(
        traces(&[("Held", "wake(3)")], &mutants)
            .unwrap_err()
            .to_string(),
        "watchdog-mutant-Held: the recipe holds no wake(3)"
    );
    let generated = cases(None).unwrap();
    let traced: Vec<_> = generated
        .iter()
        .filter(|c| !c.fields().mutations.is_empty() && c.fields().trace.is_some())
        .map(|c| c.fields().name.as_str())
        .collect();
    assert_eq!(traced, ["watchdog-mutant-DeadlineFromOwnArm"]);
}
