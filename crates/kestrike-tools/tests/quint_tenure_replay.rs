#![cfg(target_os = "linux")]

use crate::quint_family_cli::{Refusal, Sources, check_with};

const REFUSALS: [Refusal<'static>; 5] = [
    runtime_error("typecheck-error"),
    runtime_error("child-nonzero"),
    runtime_error("unordered-violation"),
    runtime_error("short-search"),
    runtime_error("replay-wrong-action-total"),
];

const fn runtime_error(id: &str) -> Refusal<'_> {
    Refusal {
        id,
        exit: 1,
        python_exception: Some("RuntimeError"),
    }
}

#[test]
fn tenure_replays_every_frozen_case_and_refusal() {
    check_with(
        "tenure",
        482,
        Sources {
            module_path: "quint/tenure_check.py",
            module_blob: "58142041de519358e8daf0b15e22077888bfc561",
            model_path: "quint/tenure.qnt",
            model_blob: "29c7c198df39204cba72e216f2932c93fa49ab6b",
        },
        &REFUSALS,
        include_str!("quint_tenure_replay_recorded.json"),
    );
}
