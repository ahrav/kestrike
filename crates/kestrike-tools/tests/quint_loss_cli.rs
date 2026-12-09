#![cfg(target_os = "linux")]

//! The test harness makes `python3` exit with status 99 to expose unexpected bridge calls.

use std::fs;
use std::path::Path;

use kestrike_tools::json::{self, Value};
use kestrike_tools::red_green::tree::blob_id;

use crate::quint_check::{scratch, tree};
use crate::quint_family_cli::{Refusal, Sources, check_with};

const DOCUMENT: &str = include_str!("../src/quint_check/loss_cli_recorded.json");
const MISSING_CARGO: &str = "loss-replay requires a recorded Cargo stand-in";
const SOURCES: Sources<'_> = Sources {
    module_path: "quint/loss_check.py",
    module_blob: "47e32e7f68c9d1109f5c1d6a5da2e90470361a27",
    model_path: "quint/loss.qnt",
    model_blob: "e053180de18c8f7d23685331719eb6c6ba670652",
};

const REFUSALS: &[(&str, i32)] = &[
    ("self-test-76-loss-replay", 1),
    ("self-test-77-loss-replay", 1),
    ("self-test-78-loss-replay", 1),
    ("self-test-79-loss-replay", 1),
    ("self-test-80-loss-replay", 1),
    ("self-test-117-loss-replay", 1),
    ("self-test-119-loss-replay", 124),
    ("self-test-120-loss-replay", 1),
    ("self-test-121-loss-replay", 1),
    ("self-test-236-loss-mutant-host-loss-flips", 1),
    ("self-test-237-loss-mutant-token-omits-shard", 1),
    ("typecheck-error-text", 1),
    ("typecheck-exit-one", 1),
    ("checked-exit-one", 1),
    ("checked-no-ok-marker", 1),
    ("checked-two-terminals", 1),
    ("checked-no-states", 1),
    ("checked-zero-distinct", 1),
    ("checked-queued-states", 1),
    ("checked-wrong-depth", 1),
    ("recipe-wrong-depth", 1),
    ("violation-zero-exit", 1),
    ("violation-no-marker", 1),
    ("violation-wrong-terminal", 1),
    ("violation-initial-state", 1),
    ("violation-misordered-states", 1),
    ("violation-at-prefix-end", 1),
    ("violation-beyond-bound", 1),
    ("violation-short-recipe", 1),
    ("child-incomplete-exit", 124),
];

fn check_model(root: &Path) -> Result<(), String> {
    let path = SOURCES.model_path;
    let model = fs::read(root.join(path)).map_err(|error| format!("{path}: {error}"))?;
    let actual = blob_id::<sha1::Sha1>(&model);
    let recorded = SOURCES.model_blob;
    if actual != recorded {
        return Err(format!(
            "{path} is blob {actual}, recorded {recorded}: record the loss corpus again"
        ));
    }
    Ok(())
}

#[test]
fn loss_cli_refuses_a_changed_live_model_before_starting_a_case() {
    let root = scratch("#!/bin/sh\nexit 99\n");
    let top = root.0.join("top");
    fs::create_dir_all(top.join("quint")).unwrap();
    let model = b"module loss {}\n";
    fs::write(top.join(SOURCES.model_path), model).unwrap();
    let actual = blob_id::<sha1::Sha1>(model);
    assert_eq!(
        replay(&top, DOCUMENT, |_| panic!("model drift started a case")),
        Err(format!(
            "{} is blob {actual}, recorded {}: record the loss corpus again",
            SOURCES.model_path, SOURCES.model_blob
        ))
    );
}

fn replay(root: &Path, document: &str, compare: impl FnOnce(&str)) -> Result<(), String> {
    let Value::Object(record) = json::parse_unique(document).map_err(|error| error.to_string())?
    else {
        return Err("expected a loss CLI recording object".into());
    };
    if !matches!(record.get("cargo"), Some(Value::String(script)) if script.to_str().is_some_and(|script| !script.is_empty()))
    {
        return Err(MISSING_CARGO.into());
    }
    check_model(root)?;
    compare(document);
    Ok(())
}

#[test]
fn loss_cli_requires_a_cargo_stand_in_before_launch() {
    let Value::Object(mut record) = json::parse_unique(DOCUMENT).unwrap() else {
        panic!("expected a loss CLI recording object");
    };
    assert!(record.remove("cargo").is_some());
    let without_cargo = json::indented_in_order(&Value::Object(record.clone()));
    record.insert("cargo", Value::String("".into()));
    let empty_cargo = json::indented_in_order(&Value::Object(record));
    for document in [without_cargo, empty_cargo] {
        assert_eq!(
            replay(&tree(), &document, |_| panic!(
                "loss replay reached the launch tripwire"
            )),
            Err(MISSING_CARGO.into())
        );
    }
}

#[test]
fn loss_cases_match_the_recorded_cli() {
    replay(&tree(), DOCUMENT, compare_cases).unwrap_or_else(|error| panic!("{error}"));
}

fn compare_cases(document: &str) {
    let refusals: Vec<_> = REFUSALS
        .iter()
        .map(|&(id, exit)| Refusal {
            id,
            exit,
            python_exception: (exit == 1).then_some("RuntimeError"),
        })
        .collect();
    check_with("loss", 158, SOURCES, &refusals, document);
}
