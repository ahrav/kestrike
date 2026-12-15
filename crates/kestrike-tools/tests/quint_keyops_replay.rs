#![cfg(target_os = "linux")]

#[test]
fn the_keyops_cli_matches_the_frozen_run_evidence() {
    use crate::quint_family_cli::{Refusal, Sources, check_with};

    assert!(kestrike_tools::quint_check::RUN_TABLE.contains(&"keyops"));
    let refused = |id| Refusal {
        id,
        exit: 1,
        python_exception: Some("RuntimeError"),
    };
    let refusals = [
        refused("typecheck-error"),
        refused("child-nonzero"),
        refused("unordered-violation"),
        refused("short-search"),
        refused("core-replay-count"),
        Refusal {
            id: "child-incomplete",
            exit: 124,
            python_exception: None,
        },
    ];
    check_with(
        "keyops",
        72,
        Sources {
            module_path: "quint/keyops_check.py",
            module_blob: "af881482c7dc6110d238c06469f39a79ceaf4c50",
            model_path: "quint/keyops.qnt",
            model_blob: "357dd8fbdf12144ec37c371a614e2a9457f9c901",
        },
        &refusals,
        include_str!("../src/quint_check/keyops_cli_recorded.json"),
    );
}
