//! `read_recorded.json` defines the expected case order, input texts and argv for the `read` family.

use std::ffi::{OsStr, OsString};
use std::fs;
use std::path::{Path, PathBuf};

use super::super::case_tests::{array, fields as recorded_fields, object, text};
use super::super::{DISPATCH, recorded_tests};
use super::*;
use crate::json::{self, Value};
use crate::paths::tests::Scratch;
use crate::red_green::tree::blob_id;
use crate::tools::read_fixtures::DEEP_RECIPES;

const DOCUMENT: &str = include_str!("read_recorded.json");

fn top() -> PathBuf {
    Path::new(env!("CARGO_MANIFEST_DIR")).join("../..")
}

fn rows(member: &str) -> Vec<Value> {
    recorded_tests::rows(DOCUMENT, member).unwrap()
}

fn case(row: &Value) -> Case {
    let fields = object(row).get("fields").unwrap();
    assert_eq!(
        object(fields).iter().count(),
        16,
        "a recorded case holds every field"
    );
    Case::try_from(recorded_fields(fields)).unwrap()
}

fn pairs(value: &Value) -> InputTexts {
    array(value)
        .iter()
        .map(|pair| {
            let [name, text_] = array(pair) else {
                panic!("an input is a name and a text: {pair:?}")
            };
            (text(name).to_owned(), text(text_).to_owned())
        })
        .collect()
}

fn family_case(name: &str) -> Case {
    let probe = forms::safety("read").unwrap();
    DISPATCH
        .family_cases(&probe, None)
        .unwrap()
        .into_iter()
        .find(|case| case.fields().name == name)
        .unwrap_or_else(|| panic!("the family declares {name}"))
}

#[test]
fn the_recorded_family_files_hold_the_trees_blobs() {
    let document = json::parse_unique(DOCUMENT).unwrap();
    let head = object(object(&document).get("recorded").unwrap());
    assert_eq!(
        text(head.get("blob").unwrap()),
        blob_id::<sha1::Sha1>(include_bytes!("../../../../quint/read_check.py")),
        "quint/read_check.py"
    );
    let blobs = recorded_tests::blobs(DOCUMENT).unwrap();
    let paths: Vec<&str> = blobs.iter().map(|(path, _)| path.as_str()).collect();
    assert_eq!(paths, ["quint/check.py", "quint/read.qnt"]);
    for (path, id) in blobs.iter().filter(|(path, _)| path != "quint/check.py") {
        let bytes = fs::read(top().join(path)).unwrap();
        assert_eq!(&blob_id::<sha1::Sha1>(&bytes), id, "{path}");
    }
}

#[test]
fn the_family_gives_the_recorded_cases_in_order() {
    let recorded: Vec<Case> = rows("cases").iter().map(case).collect();
    assert_eq!(recorded.len(), 44);
    let probe = forms::safety("read").unwrap();
    assert_eq!(DISPATCH.family_cases(&probe, None).unwrap(), recorded);
}

#[test]
fn each_case_gets_the_recorded_input_texts_and_argv() {
    let source = top().join("quint");
    for row in rows("cases") {
        let case = case(&row);
        let row = object(&row);
        let name = &case.fields().name;
        let inputs = DISPATCH.inputs(&case, &source).unwrap();
        assert_eq!(inputs, pairs(row.get("inputs").unwrap()), "{name}");
        let argv = DISPATCH
            .command(
                &case,
                OsStr::new("quint"),
                Path::new("/evidence"),
                Some(9999),
                None,
            )
            .unwrap();
        let recorded: Vec<OsString> = array(row.get("argv").unwrap())
            .iter()
            .map(|arg| OsString::from(text(arg)))
            .collect();
        assert_eq!(argv, recorded, "{name}");
    }
}

#[test]
fn each_deep_trace_that_extends_a_checked_run_starts_with_the_runs_recipe() {
    for (trace, run) in [
        ("handed_full", "read-deep-run-handed-full"),
        ("cancel_full", "read-deep-run-cancel-full"),
        ("failed_ahead", "read-deep-run-failed-ahead"),
        ("kept_failed_ahead", "read-deep-run-kept-failed-ahead"),
    ] {
        let written = DEEP_RECIPES.iter().find(|(name, _)| *name == trace);
        let (_, recipe) = written.unwrap_or_else(|| panic!("the writer holds {trace}"));
        let checked = DEEP_RUNS.iter().find(|(name, _, _)| *name == run);
        let (_, checked, _) = checked.unwrap_or_else(|| panic!("the family holds {run}"));
        assert!(recipe.starts_with(checked), "{trace} starts with {run}");
    }
}

#[test]
fn a_mutation_target_must_occur_once_and_a_model_that_cannot_be_read_is_refused() {
    let mut labels = Vec::new();
    for row in rows("refusals") {
        let row = object(&row);
        let label = text(row.get("label").unwrap());
        labels.push(label.to_owned());
        let case = family_case(text(row.get("case").unwrap()));
        let scratch = Scratch::new("read-model");
        let model = scratch.0.join("read.qnt");
        match row.get("model").unwrap() {
            Value::String(model_text) => fs::write(&model, model_text.to_str().unwrap()).unwrap(),
            Value::Array(bytes) => {
                let bytes: Vec<u8> = bytes
                    .iter()
                    .map(|byte| match byte {
                        Value::Integer(byte) => byte.to_string().parse().unwrap(),
                        other => panic!("a byte is an integer: {other:?}"),
                    })
                    .collect();
                fs::write(&model, bytes).unwrap();
            }
            Value::Null => {}
            other => panic!("{label}: a model is a text, bytes or null: {other:?}"),
        }
        let outcome = DISPATCH.inputs(&case, &scratch.0);
        if let Some(inputs) = row.get("inputs") {
            assert_eq!(outcome.unwrap(), pairs(inputs), "{label}");
        } else if let Some(refusal) = row.get("refusal") {
            assert_eq!(outcome.unwrap_err().to_string(), text(refusal), "{label}");
        } else {
            let error = match text(row.get("raises").unwrap()) {
                "FileNotFoundError" => fs::read(&model).unwrap_err().to_string(),
                "UnicodeDecodeError" => fs::read_to_string(&model).unwrap_err().to_string(),
                other => panic!("{label}: no rule for {other}"),
            };
            assert_eq!(
                outcome.unwrap_err().to_string(),
                format!("{}: {error}", model.display()),
                "{label}"
            );
        }
        let outcomes = ["inputs", "refusal", "raises"];
        let given = outcomes.iter().filter(|key| row.get(key).is_some()).count();
        assert_eq!(given, 1, "{label}: one outcome a row");
    }
    let expected = [
        "never",
        "once",
        "twice",
        "returns",
        "missing",
        "undecodable",
    ];
    assert_eq!(labels, expected);
}

#[test]
fn a_verify_without_an_invariant_is_refused_and_a_typecheck_names_the_model() {
    let mut fields = CaseFields::new("read-simulated");
    fields.family = "read".into();
    fields.command = Command::Simulate;
    let case = Case::try_from(fields).unwrap();
    let refusal = DISPATCH
        .command(&case, OsStr::new("q"), Path::new("/e"), None, None)
        .unwrap_err();
    assert_eq!(
        refusal.to_string(),
        "read-simulated: the read command names no invariant"
    );
    let typecheck = family_case("read-typecheck");
    let argv = DISPATCH
        .command(&typecheck, OsStr::new("q"), Path::new("/e"), None, None)
        .unwrap();
    assert_eq!(argv, ["q", "typecheck", "read.qnt"].map(OsString::from));
}

#[test]
fn a_row_that_lacks_a_field_is_refused() {
    let row = rows("cases").remove(0);
    let Value::Object(mut fields) = object(&row).get("fields").unwrap().clone() else {
        panic!("the fields are an object")
    };
    fields.remove("deadline");
    let mut short = object(&row).clone();
    short.insert("fields", Value::Object(fields));
    assert!(std::panic::catch_unwind(|| case(&Value::Object(short))).is_err());
    case(&row);
}

#[test]
fn a_line_end_inside_a_mutation_target_is_read_as_a_line_feed_before_the_mutation() {
    let mutant = family_case("read-mutant-OneDone-chunk-after-done");
    let (old, new) = &mutant.fields().mutations[0];
    assert!(old.contains('\n'));
    for end in ["\r\n", "\r"] {
        let scratch = Scratch::new("read-line-ends");
        let model = format!("a\n{old}\nb\n").replace('\n', end);
        fs::write(scratch.0.join("read.qnt"), model).unwrap();
        let inputs = DISPATCH.inputs(&mutant, &scratch.0).unwrap();
        assert_eq!(
            inputs[0],
            ("read.qnt".into(), format!("a\n{new}\nb\n")),
            "{end:?}"
        );
    }
}

#[test]
fn a_failed_close_of_the_model_is_refused_ahead_of_its_read_and_gives_no_input_text() {
    let case = family_case("read-safety");
    let failing = |file: fs::File| {
        drop(file);
        Err(std::io::Error::other("close failed"))
    };
    for bytes in [&b"module read {}\n"[..], &[0xff]] {
        let scratch = Scratch::new("read-close");
        let model = scratch.0.join("read.qnt");
        fs::write(&model, bytes).unwrap();
        let refusal = inputs_closing(&case, &scratch.0, failing).unwrap_err();
        assert_eq!(
            refusal.to_string(),
            format!("{}: close failed", model.display())
        );
    }
    let scratch = Scratch::new("read-close");
    fs::write(scratch.0.join("read.qnt"), "module read {}\n").unwrap();
    let inputs = inputs_closing(&case, &scratch.0, crate::fixtures::close).unwrap();
    assert_eq!(inputs[0].1, "module read {}\n");
}
