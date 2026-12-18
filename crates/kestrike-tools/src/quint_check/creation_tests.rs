//! The tests compare creation cases with the rows of `creation_recorded.json`.

use std::fs;
use std::path::{Path, PathBuf};

use super::super::DISPATCH;
use super::super::case_tests::{fields, object, text};
use super::super::recorded_tests::{blobs, control, rows};
use super::*;
use crate::json;
use crate::paths::tests::Scratch;
use crate::red_green::tree::blob_id;

const DOCUMENT: &str = include_str!("creation_recorded.json");
const FIXTURE_RECORDING: &str = include_str!("creation_fixtures_recorded.json");
const MODULES: [&str; 2] = ["quint/creation_check.py", "quint/creation_fixtures.py"];

/// `Ok` means that `document` names the model and both modules, and that each module under `top` has
/// its recorded blob.
fn modules_match(document: &str, top: &Path) -> Result<(), String> {
    let pairs = blobs(document)?;
    let named = |wanted: &str| pairs.iter().any(|(path, _)| path == wanted);
    if pairs.len() != 3 || !named("quint/creation.qnt") || !MODULES.into_iter().all(named) {
        return Err("recorded.blobs names other files than the model and the two modules".into());
    }
    for (path, id) in pairs
        .iter()
        .filter(|(path, _)| MODULES.contains(&path.as_str()))
    {
        let found = crate::quint_check::sweep_tests::source_blob(top, path)?;
        if found != *id {
            return Err(format!("{path} is blob {found}, recorded {id}"));
        }
    }
    Ok(())
}

fn top() -> PathBuf {
    Path::new(env!("CARGO_MANIFEST_DIR")).join("../..")
}

#[test]
fn the_fixture_recording_holds_while_each_module_has_its_recorded_blob() {
    let top = top();
    modules_match(FIXTURE_RECORDING, &top).unwrap();
    let recorded = blobs(FIXTURE_RECORDING).unwrap();
    for changed in MODULES {
        let scratch = Scratch::new("creation-modules");
        fs::create_dir(scratch.0.join("quint")).unwrap();
        modules_match(FIXTURE_RECORDING, &scratch.0).unwrap();
        let changed_path = scratch.0.join(changed);
        fs::create_dir(&changed_path).unwrap();
        assert!(
            modules_match(FIXTURE_RECORDING, &scratch.0)
                .unwrap_err()
                .starts_with(&format!("{changed}: ")),
            "a read failure does not use the frozen script pin"
        );
        fs::remove_dir(&changed_path).unwrap();
        let bytes = b"a different module\n";
        fs::write(&changed_path, bytes).unwrap();
        let (_, id) = recorded.iter().find(|(path, _)| path == changed).unwrap();
        assert_eq!(
            modules_match(FIXTURE_RECORDING, &scratch.0).unwrap_err(),
            format!(
                "{changed} is blob {}, recorded {id}",
                blob_id::<sha1::Sha1>(bytes)
            )
        );
    }
    let other = FIXTURE_RECORDING.replacen("quint/creation_fixtures.py", "quint/other.py", 1);
    assert_ne!(other, FIXTURE_RECORDING);
    assert_eq!(
        modules_match(&other, &top).unwrap_err(),
        "recorded.blobs names other files than the model and the two modules"
    );
}

fn source() -> PathBuf {
    top().join("quint")
}

fn replay() -> Case {
    cases(None)
        .unwrap()
        .into_iter()
        .find(|case| case.fields().command == Command::Replay)
        .unwrap()
}

#[test]
fn recorded_rows_hold_and_the_model_digest_holds_while_the_model_blob_matches_and_each_changed_row_fails()
 {
    control(DOCUMENT, FAMILY_NAME, 39);
}

#[test]
fn the_replay_binds_the_recorded_traces() {
    modules_match(FIXTURE_RECORDING, &top()).unwrap();
    let replay = replay();
    let rows = rows(FIXTURE_RECORDING, "traces").unwrap();
    assert_eq!(rows.len(), 26);
    let declared = DISPATCH.replay_traces(&replay).unwrap().unwrap();
    assert_eq!(declared.directory(), FIXTURES);
    assert_eq!(declared.key(), FAMILY_NAME);
    assert_eq!(declared.traces().len(), rows.len());
    let mut steps = Vec::new();
    for (trace, row) in declared.traces().iter().zip(&rows) {
        let row = object(row);
        assert_eq!(row.get("name"), Some(&Value::String(trace.name().into())));
        assert_eq!(row.get("model"), Some(&Value::String(trace.model().into())));
        assert_eq!(
            row.get("metadata"),
            Some(&Value::Object(trace.metadata().clone()))
        );
        let Some(Value::Integer(count)) = object(row.get("metadata").unwrap()).get("steps") else {
            panic!(
                "{}: the recorded metadata holds integer steps",
                trace.name()
            );
        };
        steps.push(count.clone());
    }
    assert_eq!(DISPATCH.replay_steps(&replay).unwrap().unwrap(), steps);
}

#[test]
fn dispatched_cases_match_the_recorded_refusals() {
    let rows = rows(FIXTURE_RECORDING, "refused_cases").unwrap();
    let source = source();
    assert_eq!(rows.len(), 3);
    for row in &rows {
        let row = object(row);
        let case = Case::try_from(fields(row.get("fields").unwrap())).unwrap();
        let refusal = DISPATCH.inputs(&case, &source).unwrap_err().to_string();
        assert_eq!(refusal, text(row.get("reason").unwrap()));
    }
}

#[test]
fn the_replay_binding_matches_each_recorded_refusal() {
    modules_match(FIXTURE_RECORDING, &top()).unwrap();
    let rows = rows(FIXTURE_RECORDING, "refused_bindings").unwrap();
    let rules = [
        "name",
        "model_sha256",
        "recipe",
        "seed",
        "steps",
        "states",
        "shape",
    ];
    assert_eq!(rows.len(), rules.len());
    let replay = replay();
    let top = source();
    let top = top.parent().unwrap();
    let fixtures = top.join(FIXTURES);
    for (row, rule) in rows.iter().map(object).zip(rules) {
        assert_eq!(text(row.get("rule").unwrap()), rule);
        let scratch = Scratch::new("creation-binding");
        let source = scratch.0.join("quint");
        let staged = scratch.0.join(FIXTURES);
        fs::create_dir(&source).unwrap();
        fs::create_dir_all(&staged).unwrap();
        crate::quint_check::sweep_tests::staged(&top.join("quint"), MODEL, &source).unwrap();
        let leaf = "create_then_replay.itf.json";
        for entry in fs::read_dir(&fixtures).unwrap() {
            let entry = entry.unwrap();
            if entry.file_name() != leaf {
                let file = entry.file_name();
                let file = file.to_str().expect("a UTF-8 fixture name");
                crate::quint_check::sweep_tests::staged(&fixtures, file, &staged).unwrap();
            }
        }
        if rule != "name" {
            let raw = crate::quint_check::sweep_tests::source_text(&fixtures, leaf);
            let Value::Object(mut trace) = json::parse_unique(&raw).unwrap() else {
                panic!("trace is an object");
            };
            match rule {
                "shape" => {
                    trace.remove("states").unwrap();
                }
                "states" => {
                    let Some(Value::Array(states)) = trace.get_mut("states") else {
                        panic!("trace has states");
                    };
                    states.pop().unwrap();
                }
                field => {
                    let Some(Value::Object(meta)) = trace.get_mut("#meta") else {
                        panic!("trace has metadata");
                    };
                    let Some(Value::Object(meta)) = meta.get_mut("creation") else {
                        panic!("trace has a creation record");
                    };
                    meta.remove(field).unwrap();
                }
            }
            fs::write(staged.join(leaf), json::dump(&Value::Object(trace))).unwrap();
        }
        let expected = text(row.get("reason").unwrap());
        let observed = DISPATCH.inputs(&replay, &source).unwrap_err().to_string();
        let expected = expected.replace(
            "fixture is malformed: 'states'",
            "fixture is malformed: the trace holds no states",
        );
        assert_eq!(observed, expected, "{rule}");
    }
}

#[test]
fn a_row_the_tables_lack_refuses() {
    assert_eq!(
        row(&witnesses(), "Absent").unwrap_err().to_string(),
        "creation: no row is named Absent"
    );
}
