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
fn mint_replays_its_frozen_cli_outcomes_and_refusals() {
    check_with(
        "mint",
        41,
        Sources {
            module_path: "quint/mint_check.py",
            module_blob: "74859fd8269fa1d9534b85597bb2597823dbe247",
            model_path: "quint/mint.qnt",
            model_blob: "272b14f2dda1f67fdb0e3c6a473132143c644cbe",
        },
        REFUSALS,
        include_str!("quint_mint_cli_recorded.json"),
    );
}
