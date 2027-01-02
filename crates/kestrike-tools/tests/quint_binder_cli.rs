//! Each run has a pinned record of its result and process exit.
#![cfg(target_os = "linux")]

use crate::quint_family_cli::{Refusal, Sources, check_own, check_turned};

/// The sentence with which the tool turns a replay log away.
const NO_AGREEMENT: &str = "binder-replay: core replay failed or reported no agreement";

/// Each row of the frozen runner is played as it was recorded. The runner declared two traces and 232
/// actions, and the family declares three and 294 today. So the recorded log of `run-binder-replay`, which
/// the runner passed, is turned away by its words, and so are the recorded refusal rows of three traces and
/// 232, of two traces and 233 and of each other log of two traces, each by that same sentence, as recorded.
#[test]
fn the_native_cli_gives_the_recorded_binder_results() {
    let refusals = [
        ("typecheck-error", 1),
        ("child-nonzero", 1),
        ("unordered-violation", 1),
        ("short-search", 1),
        ("refuse-binder-replay-wrong-traces", 1),
        ("refuse-binder-replay-wrong-actions", 1),
        ("refuse-binder-replay-no-agreement", 1),
        ("refuse-binder-replay-no-test-pass", 1),
        ("refuse-binder-replay-child-error", 1),
        ("refuse-binder-replay-interrupted", 124),
        ("refuse-binder-campaign-no-terminal", 1),
        ("refuse-binder-campaign-no-completion", 1),
        ("refuse-binder-campaign-no-state", 1),
        ("refuse-binder-campaign-short-recipe", 1),
        ("refuse-binder-mutant-lock-gap-no-violation-marker", 1),
        ("refuse-binder-mutant-lock-gap-no-violation-terminal", 1),
        ("refuse-binder-mutant-lock-gap-false-violation-exit", 1),
        ("refuse-binder-mutant-lock-gap-initial-violation", 1),
        ("refuse-binder-typecheck-typecheck-exit", 1),
    ]
    .map(|(id, exit)| Refusal {
        id,
        exit,
        python_exception: (exit == 1).then_some("RuntimeError"),
    });
    check_turned(
        "binder",
        67,
        Sources {
            module_path: "quint/binder_check.py",
            module_blob: "d696f8cbec08219ce7174e199701851d3959440e",
            model_path: "quint/binder.qnt",
            model_blob: "d1782798472823548411286d76f30fbf3703e711",
        },
        &refusals,
        include_str!("../src/quint_check/binder_cli_recorded.json"),
        &[("binder-replay", NO_AGREEMENT)],
    );
}

/// The seven rows of the family's declaration of three traces and 294 actions are this project's own
/// expectation and no record of the frozen runner: the log of three traces and 294 passes, and the logs of
/// four traces, of 295 actions, of no agreement, of a failed test, of a child's error and of an interrupted
/// child are refused.
#[test]
fn the_native_cli_gives_this_project_s_rows_of_three_binder_traces() {
    check_own(
        "binder",
        7,
        include_str!("../src/quint_check/binder_cli_three_traces.json"),
    );
}
