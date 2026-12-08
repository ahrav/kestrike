//! `read_recorded.json` defines the expected case order, input texts and argv for the `read` family.

use std::ffi::{OsStr, OsString};
use std::fs;
use std::path::Path;

use super::super::case_tests::{array, object, text};
use super::super::forms_tests::{probe_unbound_argv, probe_unbound_replay};
use super::super::recorded_tests::{self, control};
use super::super::{CaseFields, Command, DISPATCH, InputTexts};
use super::*;
use crate::json::{self, Value};
use crate::paths::tests::Scratch;
use crate::tools::read_fixtures::DEEP_RECIPES;

const DOCUMENT: &str = include_str!("read_recorded.json");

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
fn the_read_recording_keeps_its_frozen_source_ids() {
    let document = json::parse_unique(DOCUMENT).unwrap();
    let header = object(object(&document).get("recorded").unwrap());
    assert_eq!(
        text(header.get("commit").unwrap()),
        "5c5b6e97349a42e7b54fadc9683003a918d21034"
    );
    assert_eq!(
        text(header.get("blob").unwrap()),
        "8747df080ea10438b2836b802fe1524cc37038d0"
    );
    assert_eq!(text(header.get("python").unwrap()), "3.9.25");
    assert_eq!(
        recorded_tests::blobs(DOCUMENT).unwrap(),
        [
            (
                "quint/read_check.py",
                "5d8a4a25528fc645e8467265ff6374f77348872e"
            ),
            ("quint/read.qnt", "59a845eba40802c4da1e18edd17d66f4f313a918"),
        ]
        .map(|(path, id)| (path.to_owned(), id.to_owned()))
    );
}

#[test]
fn recorded_rows_hold_and_the_model_digest_holds_while_the_model_blob_matches_and_each_changed_row_fails()
 {
    control(DOCUMENT, "read", 44);
}

#[test]
fn an_ordinary_replay_reads_the_model_and_each_argv_takes_the_given_executable_directory_and_port()
{
    probe_unbound_argv(DOCUMENT, "read");
    probe_unbound_replay("read");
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
    for row in recorded_tests::rows(DOCUMENT, "refusals").unwrap() {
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
        "read-simulated: the read command needs an invariant"
    );
    let typecheck = family_case("read-typecheck");
    let argv = DISPATCH
        .command(&typecheck, OsStr::new("q"), Path::new("/e"), None, None)
        .unwrap();
    assert_eq!(argv, ["q", "typecheck", "read.qnt"].map(OsString::from));
}

#[test]
fn a_failed_close_of_the_model_is_refused_ahead_of_its_read_and_gives_no_input_text() {
    let case = family_case("read-safety");
    let bindings = forms::bindings(&CONSTANTS, &case);
    let failing = |file: fs::File| {
        drop(file);
        Err(std::io::Error::other("close failed"))
    };
    for bytes in [&b"module read {}\n"[..], &[0xff]] {
        let scratch = Scratch::new("read-close");
        let model = scratch.0.join("read.qnt");
        fs::write(&model, bytes).unwrap();
        let refusal =
            forms::framed_closing(&case, &scratch.0, "read", &bindings, case::grouped, failing)
                .unwrap_err();
        assert_eq!(
            refusal.to_string(),
            format!("{}: close failed", model.display())
        );
    }
    let scratch = Scratch::new("read-close");
    fs::write(scratch.0.join("read.qnt"), "module read {}\n").unwrap();
    let inputs = DISPATCH.inputs(&case, &scratch.0).unwrap();
    assert_eq!(inputs[0].1, "module read {}\n");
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
