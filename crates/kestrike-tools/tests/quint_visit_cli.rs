#![cfg(target_os = "linux")]

//! The independent count of 25 lets the replay detect a truncated roster.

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
fn native_visit_outcomes_match_the_recording() {
    let refusals = REFUSALS.map(|id| {
        let incomplete = id == "incomplete";
        Refusal {
            id,
            exit: if incomplete { 124 } else { 1 },
            python_exception: (!incomplete).then_some("RuntimeError"),
        }
    });
    check_with(
        "visit",
        25,
        Sources {
            module_path: "quint/visit_check.py",
            module_blob: "48ac2562c41ecb35c53558ae76fc121ec83e02fe",
            model_path: "quint/visit.qnt",
            model_blob: "f760bfd56a37c065d28ae0d4f1f27a6684e1c97a",
        },
        &refusals,
        include_str!("quint_visit_cli_recorded.json"),
    );
}
