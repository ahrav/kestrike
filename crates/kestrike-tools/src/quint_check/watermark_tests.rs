//! The tests compare watermark cases with the rows of `watermark_recorded.json`.

use std::ffi::{OsStr, OsString};
use std::path::Path;

use super::super::case_tests::{array, object, text};
use super::super::recorded_tests::{self, control};
use super::super::{DISPATCH, names_tests};
use super::*;
use crate::json::Value;

const DOCUMENT: &str = include_str!("watermark_recorded.json");

/// One row for each watermark case of `added_cases.json`, in that document's order: the case, a
/// recorded case whose argv the case shares, the SHA-256 of the case's `watermark.qnt` and the
/// SHA-256 of its `case.qnt`.
const ADDED: [[&str; 4]; 3] = [
    [
        "watermark-run-refused-drop-keeps-the-adopted-floor",
        "watermark-run-drop-refused-behind-another-writers-fifth-version",
        "cb9f15718b785e16de856c764d73e2d0c5c9c183bd96dbee48fdd985c8643f9e",
        "2664c130fb3c0d430dfa1c4c30e7529799ce843675bbfc024e840b0489bf1029",
    ],
    [
        "watermark-run-refused-drop-keeps-the-adopted-floor-reached",
        "watermark-run-drop-refused-behind-another-writers-fifth-version-reached",
        "cb9f15718b785e16de856c764d73e2d0c5c9c183bd96dbee48fdd985c8643f9e",
        "3cd050aeae0513ddef1a04624ddd27ba4d0660036bb51244345a459f9f8711fc",
    ],
    [
        "watermark-mutant-refused-drop-loses-the-floor",
        "watermark-mutant-floor-ignores-activation",
        "313a20cfd0e98b5de09610ad0e92badf11b650f47f3d9dce70f2d2d076f3743a",
        "2664c130fb3c0d430dfa1c4c30e7529799ce843675bbfc024e840b0489bf1029",
    ],
];

#[test]
fn recorded_rows_hold_and_the_model_digest_holds_while_the_model_blob_matches_and_each_changed_row_fails()
 {
    control(DOCUMENT, FAMILY_NAME, 133);
}

/// When the model blob differs from the recorded blob, `row_holds` checks only the `case.qnt` digest
/// using the unmutated case.
#[test]
fn each_added_case_shares_a_recorded_argv_and_renders_the_input_texts_of_its_row() {
    let listed: Vec<&str> = names_tests::ADDED
        .iter()
        .filter(|case| case.family == FAMILY_NAME)
        .map(|case| case.name.as_str())
        .collect();
    assert_eq!(listed, ADDED.map(|row| row[0]));
    let source = Path::new(env!("CARGO_MANIFEST_DIR")).join("../../quint");
    let blobs = recorded_tests::blobs(DOCUMENT).unwrap();
    let model = "quint/watermark.qnt";
    let (_, blob) = blobs.iter().find(|(path, _)| path == model).unwrap();
    let same = recorded_tests::other_blob(&source.join("watermark.qnt"), blob).is_none();
    let inputs = recorded_tests::rows(DOCUMENT, "inputs").unwrap();
    let cases = cases(None).unwrap();
    for [name, recorded, model, instance] in ADDED {
        let named = |row: &&Value| text(object(row).get("name").unwrap()) == recorded;
        let row = inputs.iter().find(named).expect(recorded);
        let argv: Vec<OsString> = array(object(row).get("argv").unwrap())
            .iter()
            .map(|word| text(word).into())
            .collect();
        let case = cases.iter().find(|case| case.fields().name == name);
        let case = case.expect(name);
        let (quint, directory) = (OsStr::new("quint"), Path::new("/evidence"));
        assert_eq!(
            DISPATCH.command(case, quint, directory, Some(9999), None),
            Ok(argv),
            "{name}"
        );
        let texts = [("watermark.qnt", model), ("case.qnt", instance)]
            .map(|(file, digest)| (file.to_owned(), digest.to_owned()));
        let held = recorded_tests::row_holds(case, &texts, &source, "watermark.qnt", same);
        assert_eq!(held, Ok(()), "{name}");
    }
}

#[test]
fn the_restart_mutant_traces_through_the_first_restart_and_a_missing_mutant_refuses() {
    let case = restarted(&RUNS).unwrap();
    assert_eq!(case.fields().trace, Some(Integer::from(4usize)));
    assert_eq!(case.fields().recipe[2], "restart");
    let run = "watermark-run-restart-keeps-the-mark";
    let twice = [(run, &["read", "restart", "read", "restart"][..], "true")];
    assert_eq!(
        restarted(&twice).unwrap().fields().trace,
        Some(Integer::from(3usize))
    );
    let none = [(run, &["read", "read"][..], "true")];
    assert_eq!(
        restarted(&none).unwrap_err().to_string(),
        format!("{run}-from-empty-mark: the recipe holds no restart")
    );
    assert_eq!(
        restarted(&[]).unwrap_err().to_string(),
        format!("watermark: no run is named {run}")
    );
    assert_eq!(
        mutation("absent").unwrap_err().to_string(),
        "watermark: no mutant is named absent"
    );
}
