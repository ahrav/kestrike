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
fn overlap_replays_its_frozen_cli_outcomes_and_refusals() {
    check_with(
        "overlap",
        61,
        Sources {
            module_path: "quint/overlap_check.py",
            module_blob: "3f77bbdb0cedd5e56f2c53c3235f81802650a501",
            model_path: "quint/overlap.qnt",
            model_blob: "420f920d3da2ec2be91f23e9045126830aea90ee",
        },
        REFUSALS,
        include_str!("quint_overlap_cli_recorded.json"),
    );
}
