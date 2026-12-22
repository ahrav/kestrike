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
const ADDED: [[&str; 4]; 17] = [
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
    [
        "watermark-run-clear-of-a-capture-at-the-flips-zero-refused",
        "watermark-run-clear-of-an-unactivated-capture-refused",
        "44bc221de409610ffd196d7c4202251c31da2101de329120cd3aa1c10c257b9f",
        "bb36519a750a024a05cfcebf87925ed2c416c23cca20faeb4f1cbeeffe5c54ff",
    ],
    [
        "watermark-run-clear-of-a-capture-at-the-flips-zero-refused-reached",
        "watermark-run-clear-of-an-unactivated-capture-refused-reached",
        "44bc221de409610ffd196d7c4202251c31da2101de329120cd3aa1c10c257b9f",
        "44938ab7d9c414111707b531311eee74a2f4e3114e68a090b49d8c8723a15de6",
    ],
    [
        "watermark-run-drop-timeout-behind-another-writers-fifth-version",
        "watermark-run-drop-refused-behind-another-writers-fifth-version",
        "cb9f15718b785e16de856c764d73e2d0c5c9c183bd96dbee48fdd985c8643f9e",
        "a5846a05719272e958170b382724dcf669e5f505ce20ead68708f3f5768f0467",
    ],
    [
        "watermark-run-drop-timeout-behind-another-writers-fifth-version-reached",
        "watermark-run-drop-refused-behind-another-writers-fifth-version-reached",
        "cb9f15718b785e16de856c764d73e2d0c5c9c183bd96dbee48fdd985c8643f9e",
        "d4ab40ecc755963ea149ba4219c87e315ac26572f8e324b4f832545be554ceb2",
    ],
    [
        "watermark-mutant-presence-ignores-activation",
        "watermark-mutant-presence-ignores-the-step",
        "7e9fd245b6c9e6e32987788a69c4084f7323ae377415f83fc41e26fb28b88e73",
        "e0de7b8b0975fedb9f2c0548f770baccb38c03b3c54276b18b5ed44a3b17c3d5",
    ],
    [
        "watermark-mutant-presence-ignores-activation-behind-a-flip",
        "watermark-mutant-presence-ignores-the-step",
        "7e9fd245b6c9e6e32987788a69c4084f7323ae377415f83fc41e26fb28b88e73",
        "d7edd02d66c1f6aef222b07c23f242d54382392bfb8b20e521ec3b847e0529c8",
    ],
    [
        "watermark-mutant-presence-ignores-the-capturing-value",
        "watermark-mutant-presence-ignores-the-step",
        "f4ee8e98ebef94efadc2e1e4baec282b9f0e8a5536c99f1a193035a20f5861d6",
        "4de97f7b74e227025bf0f240de8e516661f950422b00ded8e0523e73559e997f",
    ],
    [
        "watermark-mutant-floor-refuses-the-clear-behind-a-restart",
        "watermark-mutant-floor-refuses-the-clear",
        "215755c8d4daf4500221a7be01a76406dd45d9f6e4446a3178430ebad688f6bc",
        "408743322c0c7128fa81979b799961a97d062c9827e3f5ba74777630ff05c932",
    ],
    [
        "watermark-mutant-floor-binds-every-generation",
        "watermark-mutant-floor-refuses-the-clear",
        "53d173ee3a60a5c79800f628c2a953b68d77b9ee06b5e31cd4b6923e28c4c8e7",
        "5a0a90f2ae25855897354143a17c2ccad2b7ea95141263d81bdcb6008232f009",
    ],
    [
        "watermark-mutant-drop-clears-an-unactivated-capture",
        "watermark-mutant-clears-ignores-the-generation",
        "95fa9f4cfca657c5f808558dedaa5f818dfde82b5e8ae5890cbe4748eded61d6",
        "4d5769eb346895af1a0f828a0d20f4c21d176579cd9dbfaa528f8281d6af7f27",
    ],
    [
        "watermark-mutant-drop-clears-a-capture-at-the-flips-zero",
        "watermark-mutant-clears-ignores-the-generation",
        "95fa9f4cfca657c5f808558dedaa5f818dfde82b5e8ae5890cbe4748eded61d6",
        "b3c6be129c5824af33b279bc19ac5690b82c1613289d6e0ecea48915e0deb407",
    ],
    [
        "watermark-mutant-drop-clears-at-the-capturing-value",
        "watermark-mutant-clears-ignores-the-generation",
        "d755e28abed8b672d9c2974f6004abb398482f873f41581881e499776feac70a",
        "7d0de2133b4a2f01524e6f3b2b8729e9b6e6c4bd050d4e32428603e3eb2d9edf",
    ],
    [
        "watermark-mutant-floor-ignores-the-flips-zero",
        "watermark-mutant-floor-ignores-activation",
        "f71a85c10a9e06dea834d5e2e2226c6620807f40d226aa65c5d6f8091600b8df",
        "bb36519a750a024a05cfcebf87925ed2c416c23cca20faeb4f1cbeeffe5c54ff",
    ],
    [
        "watermark-mutant-drop-timeout-commits-at-any-version",
        "watermark-mutant-floor-ignores-activation",
        "ca41279016f1a31963f1d8eb77714971e04e9e5c9acd78b68dec16cd5fa57ffc",
        "a5846a05719272e958170b382724dcf669e5f505ce20ead68708f3f5768f0467",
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
    let twice: [Run; 1] = [(run, &["read", "restart", "read", "restart"], "true", &[])];
    assert_eq!(
        restarted(&twice).unwrap().fields().trace,
        Some(Integer::from(3usize))
    );
    let none: [Run; 1] = [(run, &["read", "read"], "true", &[])];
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
