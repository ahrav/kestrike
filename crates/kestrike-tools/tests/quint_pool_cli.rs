#![cfg(target_os = "linux")]

//! The pool replay pins the declared case count and the source blobs of the recording.

use crate::quint_family_cli::{Refusal, Sources, check_with};

const REFUSALS: [&str; 16] = [
    "typecheck-error",
    "child-nonzero",
    "unordered-violation",
    "short-search",
    "typecheck-status",
    "incomplete",
    "pass-marker",
    "pass-terminal",
    "violation-status",
    "violation-marker",
    "violation-terminal",
    "missing-states",
    "zero-states",
    "queued",
    "initial-violation",
    "mutant-recipe-end",
];

#[test]
fn native_pool_outcomes_match_the_recording() {
    let refusals = REFUSALS.map(|id| {
        let incomplete = id == "incomplete";
        Refusal {
            id,
            exit: if incomplete { 124 } else { 1 },
            python_exception: (!incomplete).then_some("RuntimeError"),
        }
    });
    check_with(
        "pool",
        42,
        Sources {
            module_path: "quint/pool_check.py",
            module_blob: "55a6486bfebdf0112eb7645adbaeb58d62a18017",
            model_path: "quint/pool.qnt",
            model_blob: "6ca1fdeaccc8bd211bf3fb8f8910e4a51bd450a8",
        },
        &refusals,
        include_str!("quint_pool_cli_recorded.json"),
    );
}
