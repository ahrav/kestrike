//! Each run has a pinned record of its result and process exit.
#![cfg(target_os = "linux")]

use crate::quint_family_cli::{Refusal, Sources, check_with};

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
    check_with(
        "binder",
        67,
        Sources {
            module_path: "quint/binder_check.py",
            module_blob: "d696f8cbec08219ce7174e199701851d3959440e",
            model_path: "quint/binder.qnt",
            model_blob: "b6dfacae27b192b0a0c7244ec43c93d9bb284fbd",
        },
        &refusals,
        include_str!("../src/quint_check/binder_cli_recorded.json"),
    );
}
