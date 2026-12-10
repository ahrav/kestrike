#![cfg(target_os = "linux")]

//! Core replay has separate refusals for an incorrect trace count and action count.

use crate::quint_family_cli::{Refusal, Sources, check_with};

#[test]
fn standbys_replays_its_frozen_cli_rows() {
    let refused = |id| Refusal {
        id,
        exit: 1,
        python_exception: Some("RuntimeError"),
    };
    check_with(
        "standbys",
        252,
        Sources {
            module_path: "quint/standbys_check.py",
            module_blob: "d2058c622258a25b280daa90a234e10b947a906a",
            model_path: "quint/standbys.qnt",
            model_blob: "c90de63476596bc2981ad0637a4440d7b9250025",
        },
        &[
            refused("typecheck-error"),
            refused("typecheck-exit"),
            Refusal {
                id: "incomplete-child",
                exit: 124,
                python_exception: None,
            },
            refused("wrong-action-count"),
            refused("wrong-trace-count"),
            refused("missing-agreement"),
            refused("missing-test-footer"),
            refused("replay-child-failure"),
            refused("child-nonzero"),
            refused("missing-success-marker"),
            refused("duplicate-terminal"),
            refused("unexplored"),
            refused("nonempty-queue"),
            refused("short-recipe"),
            refused("short-search"),
            refused("violation-child-zero"),
            refused("violation-wrong-terminal"),
            refused("initial-state-violation"),
            refused("unordered-violation"),
            refused("short-counterexample"),
            refused("reach-exceeds-bound"),
        ],
        include_str!("../src/quint_check/standbys/native_recorded.json"),
    );
}
