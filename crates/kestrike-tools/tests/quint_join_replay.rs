#![cfg(target_os = "linux")]
//! The test compares join outcomes from the native CLI with the recorded case and refusal rows.

use kestrike_tools::json::{self, Value};

use crate::quint_family_cli::{Refusal, Sources, check_with};

const DOCUMENT: &str = include_str!("../src/quint_check/join_cli_recorded.json");

#[test]
fn join_matches_the_frozen_cli_recording() {
    check_recording(DOCUMENT);
}

#[test]
#[should_panic(expected = "every named CLI outcome is recorded")]
fn join_replay_rejects_an_empty_run() {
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
        "join",
        24,
        Sources {
            module_path: "quint/join_check.py",
            module_blob: "88f1df6c29bf1ad017d9c3200af495b98b33b59f",
            model_path: "quint/joins.qnt",
            model_blob: "33a49f389b9b47c02d69d0727ec39ffdd4bf167a",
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
            rejected("after-lower-bound"),
            rejected("after-upper-bound"),
        ],
        document,
    );
}
