#![cfg(target_os = "linux")]

//! The independent count of 44 lets the replay detect a truncated roster.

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
fn native_read_outcomes_match_the_recording() {
    let refusals = REFUSALS.map(|id| {
        let incomplete = id == "incomplete";
        Refusal {
            id,
            exit: if incomplete { 124 } else { 1 },
            python_exception: (!incomplete).then_some("RuntimeError"),
        }
    });
    check_with(
        "read",
        44,
        Sources {
            module_path: "quint/read_check.py",
            module_blob: "5d8a4a25528fc645e8467265ff6374f77348872e",
            model_path: "quint/read.qnt",
            model_blob: "59a845eba40802c4da1e18edd17d66f4f313a918",
        },
        &refusals,
        include_str!("quint_read_cli_recorded.json"),
    );
}
