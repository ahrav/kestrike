#![cfg(target_os = "linux")]

//! The test harness makes `python3` exit with status 99 to expose unexpected bridge calls.

use crate::quint_family_cli::{Refusal, Sources, check_with};

const REFUSALS: &[(&str, i32)] = &[
    ("self-test-76-loss-replay", 1),
    ("self-test-77-loss-replay", 1),
    ("self-test-78-loss-replay", 1),
    ("self-test-79-loss-replay", 1),
    ("self-test-80-loss-replay", 1),
    ("self-test-117-loss-replay", 1),
    ("self-test-119-loss-replay", 124),
    ("self-test-120-loss-replay", 1),
    ("self-test-121-loss-replay", 1),
    ("self-test-236-loss-mutant-host-loss-flips", 1),
    ("self-test-237-loss-mutant-token-omits-shard", 1),
    ("typecheck-error-text", 1),
    ("typecheck-exit-one", 1),
    ("checked-exit-one", 1),
    ("checked-no-ok-marker", 1),
    ("checked-two-terminals", 1),
    ("checked-no-states", 1),
    ("checked-zero-distinct", 1),
    ("checked-queued-states", 1),
    ("checked-wrong-depth", 1),
    ("recipe-wrong-depth", 1),
    ("violation-zero-exit", 1),
    ("violation-no-marker", 1),
    ("violation-wrong-terminal", 1),
    ("violation-initial-state", 1),
    ("violation-misordered-states", 1),
    ("violation-at-prefix-end", 1),
    ("violation-beyond-bound", 1),
    ("violation-short-recipe", 1),
    ("child-incomplete-exit", 124),
];

#[test]
fn loss_cases_match_the_recorded_cli() {
    let refusals: Vec<_> = REFUSALS
        .iter()
        .map(|&(id, exit)| Refusal {
            id,
            exit,
            python_exception: (exit == 1).then_some("RuntimeError"),
        })
        .collect();
    check_with(
        "loss",
        158,
        Sources {
            module_path: "quint/loss_check.py",
            module_blob: "47e32e7f68c9d1109f5c1d6a5da2e90470361a27",
            model_path: "quint/loss.qnt",
            model_blob: "e053180de18c8f7d23685331719eb6c6ba670652",
        },
        &refusals,
        include_str!("../src/quint_check/loss_cli_recorded.json"),
    );
}
