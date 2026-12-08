#![cfg(target_os = "linux")]
//! The test compares coverage outcomes from the native CLI with the recorded case and refusal rows.

use crate::quint_family_cli::{Refusal, Sources, check_with};

#[test]
fn coverage_matches_the_frozen_cli_recording() {
    let rejected = |id| Refusal {
        id,
        exit: 1,
        python_exception: Some("RuntimeError"),
    };
    check_with(
        "coverage",
        44,
        Sources {
            module_path: "quint/coverage_check.py",
            module_blob: "a4760b1f26944abfe4e5bc703864ff2301669a50",
            model_path: "quint/coverage.qnt",
            model_blob: "dec3333bfc8183c0a97c5fa0396a674626a1f6e5",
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
        ],
        include_str!("../src/quint_check/coverage_cli_recorded.json"),
    );
}
