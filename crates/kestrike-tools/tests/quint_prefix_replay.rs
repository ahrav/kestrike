#![cfg(target_os = "linux")]
//! The test compares prefix outcomes from the native CLI with the recorded case and refusal rows.

use kestrike_tools::json::{self, Value};

use crate::quint_family_cli::{Refusal, Sources, check_with};

const DOCUMENT: &str = include_str!("../src/quint_check/prefix_cli_recorded.json");

#[test]
fn prefix_matches_the_frozen_cli_recording() {
    check_recording(DOCUMENT);
}

#[test]
#[should_panic(expected = "every named CLI outcome is recorded")]
fn prefix_replay_rejects_an_empty_run() {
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
        "prefix",
        30,
        Sources {
            module_path: "quint/prefix_check.py",
            module_blob: "2805cdd52273fc9523e1d5e1c6d5003665a7b559",
            model_path: "quint/prefix.qnt",
            model_blob: "b3ca08feab97bdb0d503220e8d5dac77a56f5d72",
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
            rejected("recipe-final-action"),
            rejected("declared-trace"),
        ],
        document,
    );
}
