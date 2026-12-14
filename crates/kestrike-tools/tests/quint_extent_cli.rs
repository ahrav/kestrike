#![cfg(target_os = "linux")]

//! The extent replay pins the declared case count and the source blobs of the recording.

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
fn native_extent_outcomes_match_the_recording() {
    let refusals = REFUSALS.map(|id| {
        let incomplete = id == "incomplete";
        Refusal {
            id,
            exit: if incomplete { 124 } else { 1 },
            python_exception: (!incomplete).then_some("RuntimeError"),
        }
    });
    check_with(
        "extent",
        29,
        Sources {
            module_path: "quint/extent_check.py",
            module_blob: "66adf248fb448a6d7485cb658f4e5140b0adb340",
            model_path: "quint/extent.qnt",
            model_blob: "49daad43f87c30650a3e9759b28f35811eeec7f5",
        },
        &refusals,
        include_str!("quint_extent_cli_recorded.json"),
    );
}
