#![cfg(target_os = "linux")]
//! The test compares preserve outcomes from the native CLI with the recorded case and refusal rows.

use crate::quint_family_cli::{Refusal, Sources, check_with};

#[test]
fn preserve_matches_the_frozen_cli_recording() {
    let rejected = |id| Refusal {
        id,
        exit: 1,
        python_exception: Some("RuntimeError"),
    };
    check_with(
        "preserve",
        82,
        Sources {
            module_path: "quint/preserve_check.py",
            module_blob: "43fac07b18bc8fbf38bbf884190a5cc794330181",
            model_path: "quint/preserve.qnt",
            model_blob: "70f12743110baa788126c7d24182ed6e9debf673",
        },
        &[
            rejected("typecheck-error"),
            rejected("child-nonzero"),
            rejected("unordered-violation"),
            rejected("short-search"),
            rejected("typecheck-exit"),
            Refusal {
                id: "interrupted-exit",
                exit: 124,
                python_exception: None,
            },
            rejected("complete-marker"),
            rejected("complete-terminal"),
            rejected("extra-terminal"),
            rejected("missing-states"),
            rejected("zero-distinct"),
            rejected("queued-states"),
            rejected("violation-exit"),
            rejected("violation-marker"),
            rejected("violation-terminal"),
            rejected("violation-extra-terminal"),
            rejected("initial-violation"),
            rejected("declared-trace"),
        ],
        include_str!("../src/quint_check/preserve_cli_recorded.json"),
    );
}
