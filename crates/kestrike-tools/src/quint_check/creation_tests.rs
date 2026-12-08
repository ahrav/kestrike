//! The tests compare creation cases with the rows of `creation_recorded.json`.

use std::fs;
use std::path::{Path, PathBuf};

use super::super::DISPATCH;
use super::super::case_tests::{fields, object, text};
use super::super::recorded_tests::{CREATION_CHECK_BLOB, control, rows};
use super::*;
use crate::json;
use crate::paths::tests::Scratch;

const DOCUMENT: &str = include_str!("creation_recorded.json");
const FIXTURE_RECORDING: &str = include_str!("creation_fixtures_recorded.json");
const FROZEN: &str = "7592e8ab22ec6810fe3fce64e2ad1d23224842c1";

fn frozen_provenance(document: &str) -> Result<(), String> {
    let Value::Object(record) = json::parse_unique(document).map_err(|e| e.to_string())? else {
        return Err("expected a corpus object".into());
    };
    let Some(Value::Object(head)) = record.get("recorded") else {
        return Err("missing corpus provenance".into());
    };
    let Some(Value::Object(blobs)) = head.get("blobs") else {
        return Err("missing corpus blobs".into());
    };
    let require = |object: &Object, key: &str, expected: &str| {
        (object.get(key) == Some(&Value::String(expected.into())))
            .then_some(())
            .ok_or_else(|| format!("wrong corpus provenance: {key}"))
    };
    require(head, "commit", FROZEN)?;
    require(head, "blob", "8747df080ea10438b2836b802fe1524cc37038d0")?;
    require(head, "python", "3.9.25")?;
    require(blobs, "quint/creation_check.py", CREATION_CHECK_BLOB)?;
    if record.get("traces").is_some() {
        require(
            blobs,
            "quint/creation_fixtures.py",
            "6065753fef520ebdcdb62800fa447c7e67889092",
        )?;
    }
    require(
        blobs,
        "quint/creation.qnt",
        "799c00e771eeff0c3bae583c5d2a33550fb296ad",
    )
}

#[test]
fn corpus_provenance_rejects_another_frozen_head() {
    for document in [DOCUMENT, FIXTURE_RECORDING] {
        frozen_provenance(document).unwrap();
        let altered = document.replacen(FROZEN, "0123456789abcdef0123456789abcdef01234567", 1);
        assert_eq!(
            frozen_provenance(&altered).unwrap_err(),
            "wrong corpus provenance: commit"
        );
    }
}

fn source() -> PathBuf {
    Path::new(env!("CARGO_MANIFEST_DIR")).join("../../quint")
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
    frozen_provenance(DOCUMENT).unwrap();
    control(DOCUMENT, FAMILY_NAME, 39);
}

#[test]
fn the_replay_binds_the_recorded_traces_and_gets_its_argv() {
    frozen_provenance(FIXTURE_RECORDING).unwrap();
    let replay = replay();
    assert_eq!(replay.fields().name, "creation-replay");
    let source = source();
    let rows = rows(FIXTURE_RECORDING, "traces").unwrap();
    assert_eq!(rows.len(), 26);
    let declared = DISPATCH.replay_traces(&replay).unwrap().unwrap();
    assert_eq!(declared.directory(), FIXTURES);
    assert_eq!(declared.key(), FAMILY_NAME);
    assert_eq!(declared.traces().len(), rows.len());
    for (trace, row) in declared.traces().iter().zip(&rows) {
        let row = object(row);
        assert_eq!(row.get("name"), Some(&Value::String(trace.name().into())));
        assert_eq!(row.get("model"), Some(&Value::String(trace.model().into())));
        assert_eq!(
            row.get("metadata"),
            Some(&Value::Object(trace.metadata().clone()))
        );
    }
    assert_eq!(
        DISPATCH.replay_steps(&replay).unwrap().unwrap(),
        declared
            .traces()
            .iter()
            .map(|trace| trace.steps().clone())
            .collect::<Vec<_>>()
    );
    assert!(DISPATCH.inputs(&replay, &source).is_ok());
    let argv = DISPATCH
        .load_cases(&source)
        .unwrap()
        .command(&replay, "quint".as_ref(), &source, None)
        .unwrap();
    let wanted = [
        "cargo",
        "test",
        "-p",
        "kestrike",
        "--lib",
        "--",
        "--ignored",
        "--exact",
        "failover::reconcile_tests::creation_replay::generated_creation_traces_replay",
        "--nocapture",
    ];
    assert_eq!(argv, wanted);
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
    frozen_provenance(FIXTURE_RECORDING).unwrap();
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
        fs::copy(top.join("quint").join(MODEL), source.join(MODEL)).unwrap();
        let leaf = "create_then_replay.itf.json";
        for entry in fs::read_dir(&fixtures).unwrap() {
            let entry = entry.unwrap();
            if entry.file_name() != leaf {
                fs::copy(entry.path(), staged.join(entry.file_name())).unwrap();
            }
        }
        if rule != "name" {
            let raw = fs::read_to_string(fixtures.join(leaf)).unwrap();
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
