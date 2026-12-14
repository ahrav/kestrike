#![cfg(target_os = "linux")]

use crate::quint_family_cli::{Refusal, Sources, check_with};

const REFUSALS: &[Refusal<'_>] = &[
    Refusal {
        id: "typecheck-error",
        exit: 1,
        python_exception: Some("RuntimeError"),
    },
    Refusal {
        id: "child-nonzero",
        exit: 1,
        python_exception: Some("RuntimeError"),
    },
    Refusal {
        id: "unordered-violation",
        exit: 1,
        python_exception: Some("RuntimeError"),
    },
    Refusal {
        id: "short-search",
        exit: 1,
        python_exception: Some("RuntimeError"),
    },
];

#[test]
fn fill_replays_its_frozen_cli_outcomes_and_refusals() {
    check_with(
        "fill",
        24,
        Sources {
            module_path: "quint/fill_check.py",
            module_blob: "e705e6baaf41f2e6004aa75fce3b9218d76b4e93",
            model_path: "quint/fill.qnt",
            model_blob: "c34dfe2c2d9c2d000fbf6f27a7b180e40bf96a70",
        },
        REFUSALS,
        include_str!("quint_fill_cli_recorded.json"),
    );
}
