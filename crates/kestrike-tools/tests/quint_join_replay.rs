#![cfg(target_os = "linux")]
//! The test compares join outcomes from the native CLI with the recorded case and refusal rows.

use crate::quint_family_cli::{Refusal, Sources, check_with};

#[test]
fn join_matches_the_frozen_cli_recording() {
    let rejected = |id| Refusal {
        id,
        exit: 1,
        python_exception: Some("RuntimeError"),
    };
    check_with(
        "join",
        24,
        Sources {
            module_path: "quint/join_check.py",
            module_blob: "88f1df6c29bf1ad017d9c3200af495b98b33b59f",
            model_path: "quint/joins.qnt",
            model_blob: "33a49f389b9b47c02d69d0727ec39ffdd4bf167a",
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
            rejected("after-lower-bound"),
            rejected("after-upper-bound"),
        ],
        include_str!("../src/quint_check/join_cli_recorded.json"),
    );
}
