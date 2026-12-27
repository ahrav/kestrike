//! Watchdog cases against the rows recorded from the script. The document holds the blob
//! of `quint/watchdog_check.py`, `b759a56f35bc1a810793f0a06845b41ab3742197`, which the tests compare
//! with the frozen module's blob.

use super::super::recorded_tests::{self, control};
use super::*;

const DOCUMENT: &str = include_str!("watchdog_recorded.json");

/// One row for each watchdog case of `added_cases.json`, in that document's order: the case, a
/// recorded case with the same argv, and SHA-256 digests for `watchdog.qnt`, `case.qnt` and the
/// case's mutations (hashed as concatenated `old\0new\0` pairs).
const ADDED: [[&str; 5]; 5] = [
    [
        "watchdog-run-latch-at-deadline",
        "watchdog-run-disarm-then-rearm",
        "6f05d0e7fe0a68bc35d91ea7af23610037cb65d6a266f8b04f78345a6ebc88e4",
        "0291b5bdd840210317e4db60ea5ddada5c0c3ca477e1400d665c79d30f37be8b",
        "e3b0c44298fc1c149afbf4c8996fb92427ae41e4649b934ca495991b7852b855",
    ],
    [
        "watchdog-run-latch-at-deadline-reached",
        "watchdog-run-disarm-then-rearm-reached",
        "6f05d0e7fe0a68bc35d91ea7af23610037cb65d6a266f8b04f78345a6ebc88e4",
        "6003f858f781896a0c540d8af9fa5afd96231ecb269170d345d6281d1cd14116",
        "e3b0c44298fc1c149afbf4c8996fb92427ae41e4649b934ca495991b7852b855",
    ],
    [
        "watchdog-run-disarm-at-deadline",
        "watchdog-run-disarm-then-rearm",
        "6f05d0e7fe0a68bc35d91ea7af23610037cb65d6a266f8b04f78345a6ebc88e4",
        "e9c086634a65cd3d78ef34798bc393feb6eda14cebbef87de9f24e0eae8e6272",
        "e3b0c44298fc1c149afbf4c8996fb92427ae41e4649b934ca495991b7852b855",
    ],
    [
        "watchdog-run-disarm-at-deadline-reached",
        "watchdog-run-disarm-then-rearm-reached",
        "6f05d0e7fe0a68bc35d91ea7af23610037cb65d6a266f8b04f78345a6ebc88e4",
        "80b4cbb867edd0424c9e8e5c16de6f505a3218b63cf9eda91b46aed909f69454",
        "e3b0c44298fc1c149afbf4c8996fb92427ae41e4649b934ca495991b7852b855",
    ],
    [
        "watchdog-mutant-disarm-reads-past-the-deadline",
        "watchdog-run-disarm-then-rearm",
        "edb263ca8f6e3955d43e28562b5011ddd8e4fa16649b54724e9c4023a308ff81",
        "e9c086634a65cd3d78ef34798bc393feb6eda14cebbef87de9f24e0eae8e6272",
        "256a570165f138d5cb1d7f31f820380c1ee8bd97deff4d70e9f9310175e58dd7",
    ],
];

#[test]
fn recorded_rows_hold_and_the_model_digest_holds_while_the_model_blob_matches_and_each_changed_row_fails()
 {
    control(DOCUMENT, FAMILY_NAME, 24);
}

/// The test compares the `watchdog.qnt` content digest when the model blob matches the recorded
/// blob. The test always checks the shared argv, the `case.qnt` digest, and the mutation digest.
#[test]
fn each_added_case_shares_a_recorded_argv_and_renders_the_input_texts_of_its_row() {
    recorded_tests::added_hold(DOCUMENT, FAMILY_NAME, &ADDED, &cases(None).unwrap());
}

#[test]
fn the_mutant_of_the_late_reading_holds_the_boundary_run_s_condition_and_the_latch_run_is_that_run_s_start()
 {
    let cases = cases(None).unwrap();
    let named = |name: &str| {
        cases
            .iter()
            .find(|case| case.fields().name == name)
            .unwrap()
    };
    let run = named("watchdog-run-disarm-at-deadline").fields();
    let latch = named("watchdog-run-latch-at-deadline").fields();
    let mutant = named("watchdog-mutant-disarm-reads-past-the-deadline").fields();
    assert_eq!(run.recipe, ["rearm", "pass(2)", "disarm", "disarm"]);
    assert_eq!(latch.recipe, run.recipe[..3]);
    assert!(latch.extra.contains(" and witnessDisarmWinsRace))"));
    assert!(run.extra.contains(" and not(witnessDisarmWinsRace)))"));
    assert_eq!(
        (&mutant.recipe, &mutant.extra, &mutant.settings),
        (&run.recipe, &run.extra, &run.settings)
    );
    assert_eq!(mutant.invariant.as_deref(), Some("runSafety"));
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
    assert_eq!(
        traced,
        [
            "watchdog-mutant-DeadlineFromOwnArm",
            "watchdog-mutant-disarm-reads-past-the-deadline"
        ]
    );
}
