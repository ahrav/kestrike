//! Each run has a pinned record of its result and process exit.
#![cfg(target_os = "linux")]

use crate::quint_family_cli::{Refusal, Sources, check_with};

#[test]
fn the_native_cli_gives_the_recorded_detect_and_route_results() {
    let detect = [
        ("typecheck-error", 1),
        ("child-nonzero", 1),
        ("unordered-violation", 1),
        ("short-search", 1),
        ("refuse-detect-replay-wrong-traces", 1),
        ("refuse-detect-replay-wrong-actions", 1),
        ("refuse-detect-replay-no-agreement", 1),
        ("refuse-detect-replay-no-test-pass", 1),
        ("refuse-detect-replay-child-error", 1),
        ("refuse-detect-replay-interrupted", 124),
        ("refuse-detect-safety-no-terminal", 1),
        ("refuse-detect-safety-no-completion", 1),
        ("refuse-detect-safety-no-state", 1),
        ("refuse-detect-broken-progress-no-violation-marker", 1),
        ("refuse-detect-broken-progress-no-violation-terminal", 1),
        ("refuse-detect-broken-progress-false-violation-exit", 1),
        ("refuse-detect-broken-progress-initial-violation", 1),
        (
            "refuse-detect-reach-heartbeat-after-declared-no-violation-marker",
            1,
        ),
        (
            "refuse-detect-reach-heartbeat-after-declared-no-violation-terminal",
            1,
        ),
        (
            "refuse-detect-reach-heartbeat-after-declared-false-violation-exit",
            1,
        ),
        (
            "refuse-detect-reach-heartbeat-after-declared-initial-violation",
            1,
        ),
        (
            "refuse-detect-reach-heartbeat-after-declared-before-prefix",
            1,
        ),
        ("refuse-detect-reach-heartbeat-after-declared-past-bound", 1),
        (
            "refuse-detect-mutant-healthy-flat-window-declares-no-violation-marker",
            1,
        ),
        (
            "refuse-detect-mutant-healthy-flat-window-declares-no-violation-terminal",
            1,
        ),
        (
            "refuse-detect-mutant-healthy-flat-window-declares-false-violation-exit",
            1,
        ),
        (
            "refuse-detect-mutant-healthy-flat-window-declares-initial-violation",
            1,
        ),
        (
            "refuse-detect-mutant-healthy-flat-window-declares-unordered",
            1,
        ),
        (
            "refuse-detect-mutant-healthy-flat-window-declares-short-violation-recipe",
            1,
        ),
        ("refuse-detect-typecheck-typecheck-exit", 1),
    ];
    let route = [
        ("typecheck-error", 1),
        ("child-nonzero", 1),
        ("unordered-violation", 1),
        ("short-search", 1),
        ("refuse-route-replay-wrong-traces", 1),
        ("refuse-route-replay-wrong-actions", 1),
        ("refuse-route-replay-no-agreement", 1),
        ("refuse-route-replay-no-test-pass", 1),
        ("refuse-route-replay-child-error", 1),
        ("refuse-route-replay-interrupted", 124),
        ("refuse-route-safety-no-terminal", 1),
        ("refuse-route-safety-no-completion", 1),
        ("refuse-route-safety-no-state", 1),
        ("refuse-route-typecheck-typecheck-exit", 1),
    ];
    for (name, count, model_path, model_blob, probes, document) in [
        (
            "detect",
            55,
            "quint/detect.qnt",
            "87096e5f6ec9f79d4bf68e8a94b140530f4d0e62",
            detect.as_slice(),
            include_str!("../src/quint_check/detect_cli_recorded.json"),
        ),
        (
            "route",
            36,
            "quint/route.qnt",
            "90808322caa94487f384a8d45315abb1e982950e",
            route.as_slice(),
            include_str!("../src/quint_check/route_cli_recorded.json"),
        ),
    ] {
        let refusals: Vec<_> = probes
            .iter()
            .map(|&(id, exit)| Refusal {
                id,
                exit,
                python_exception: (exit == 1).then_some("RuntimeError"),
            })
            .collect();
        check_with(
            name,
            count,
            Sources {
                module_path: "quint/detect_route_check.py",
                module_blob: "8d0d38c2a54a18305209921b30ca67308790f417",
                model_path,
                model_blob,
            },
            &refusals,
            document,
        );
    }
}
