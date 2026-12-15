#![cfg(target_os = "linux")]
//! The test compares preserve outcomes from the native CLI with the recorded case and refusal rows.

use kestrike_tools::json::{self, Value};

use crate::quint_family_cli::{Refusal, Sources, check_with};

const DOCUMENT: &str = include_str!("../src/quint_check/preserve_cli_recorded.json");

#[test]
fn preserve_matches_the_frozen_cli_recording() {
    check_recording(DOCUMENT);
}

#[test]
#[should_panic(expected = "every named CLI outcome is recorded")]
fn preserve_replay_rejects_an_empty_run() {
    let Value::Object(mut corpus) = json::parse_unique(DOCUMENT).unwrap() else {
        panic!("the recording is an object");
    };
    corpus.insert("rows", Value::Array(Vec::new()));
    check_recording(&json::text_sorted(&Value::Object(corpus)));
}

fn check_recording(document: &str) {
    let rejected = |id| Refusal {
        id,
        exit: 1,
        python_exception: Some("RuntimeError"),
    };
    check_with(
        "preserve",
        82,
        Sources {
            module_path: "quint/preserve_check.py",
            module_blob: "43fac07b18bc8fbf38bbf884190a5cc794330181",
            model_path: "quint/preserve.qnt",
            model_blob: "70f12743110baa788126c7d24182ed6e9debf673",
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
            rejected("declared-trace"),
        ],
        document,
    );
}
