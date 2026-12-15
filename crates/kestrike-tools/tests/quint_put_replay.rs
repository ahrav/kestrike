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
fn put_replays_its_frozen_cli_outcomes_and_refusals() {
    check_with(
        "put",
        33,
        Sources {
            module_path: "quint/put_check.py",
            module_blob: "264aa4b9bf274499f13fa032c37e3c29c5600710",
            model_path: "quint/put.qnt",
            model_blob: "78f01445ee3f1724b11a33cbe084554026cde3b4",
        },
        REFUSALS,
        include_str!("quint_put_cli_recorded.json"),
    );
}
