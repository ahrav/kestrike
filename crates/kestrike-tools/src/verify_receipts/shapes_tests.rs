//! These tests check the rules of `shapes` against rows from `shapes_recorded.json`, and the
//! script's texts against the digests in the header of those rows.

use std::fs;
use std::io;
use std::path::Path;

use super::shapes::{Expected, check_shape, identity_gap, receipt_shape_gap};
use super::test_support::{SHAPES, args, ascii_or_utf8, case, field, items, object, recorded_rows};
use crate::control_text::recorded_tests::{Pinned, pinned_text};
use crate::json::{Text, Value};
use crate::paths::tests::Scratch;
use crate::python;

fn recorded(name: &str) -> &'static Value {
    field(field(&SHAPES, "recorded"), name)
}

fn sentence(row: &Value) -> Option<&str> {
    match field(row, "returned") {
        Value::Null => None,
        returned => Some(ascii_or_utf8(returned)),
    }
}

#[test]
fn a_receipts_host_member_is_a_mapping_of_strings_beside_a_ci_of_nulls() {
    let rows = recorded_rows("receipt_shape_gap");
    assert_eq!(rows.len(), 145);
    for row in rows {
        let gap = receipt_shape_gap(&args(row)[0]);
        assert_eq!(gap.as_deref(), sentence(row), "{}", case(row));
    }
}

#[test]
fn a_record_is_refused_by_its_first_failing_rule() {
    let fuzz: Vec<Text> = items(recorded("fuzz"))
        .iter()
        .map(|lane| Text::from(ascii_or_utf8(lane)))
        .collect();
    assert_eq!(fuzz, [Text::from("fuzz-smoke"), Text::from("fuzz")]);
    let rows = recorded_rows("check_shape");
    assert_eq!(rows.len(), 180);
    for row in rows {
        let lanes: Vec<Text> = object(row).get("fuzz").map_or_else(
            || fuzz.clone(),
            |lanes| {
                items(lanes)
                    .iter()
                    .map(|lane| Text::from(ascii_or_utf8(lane)))
                    .collect()
            },
        );
        let gap = check_shape(&args(row)[0], &lanes);
        assert_eq!(gap, sentence(row), "{}", case(row));
    }
}

#[test]
fn a_lane_credits_only_under_the_complete_expected_identity() {
    let rows = recorded_rows("identity_gap");
    assert_eq!(rows.len(), 87);
    for row in rows {
        let [receipt, expected] = args(row) else {
            panic!("{}: a receipt and the expected identity", case(row))
        };
        let wanted = |name| field(expected, name);
        let expected = Expected {
            revision: wanted("revision"),
            run: wanted("run"),
            attempt: wanted("attempt"),
        };
        let gap = identity_gap(object(receipt), expected);
        if object(row).get("difference").is_some() {
            let kind = python::type_name(field(receipt, "ci"));
            let raised = format!("'{kind}' object has no attribute 'get'");
            assert_eq!(
                ascii_or_utf8(field(row, "message")),
                raised,
                "{}",
                case(row)
            );
            let crash = gap.expect_err(case(row));
            let fault = format!("the receipt's ci is {kind}, neither empty nor a JSON object");
            assert_eq!(
                crash.sentence().to_str(),
                Some(fault.as_str()),
                "{}",
                case(row)
            );
        } else {
            let gap = gap.unwrap_or_else(|crash| panic!("{}: {crash}", case(row)));
            assert_eq!(gap.as_deref(), sentence(row), "{}", case(row));
        }
    }
}

/// `held_texts_agree` returns `Ok(())` when reading `script` yields `io::ErrorKind::NotFound`.
fn held_texts_agree(script: &Path) -> Result<(), String> {
    let source = match fs::read_to_string(script) {
        Ok(source) => source,
        Err(error) if error.kind() == io::ErrorKind::NotFound => return Ok(()),
        Err(error) => return Err(format!("{}: {error}", script.display())),
    };
    let kinds = [
        ("functions", Pinned::Function),
        ("assignments", Pinned::Assignment),
        ("classes", Pinned::Class),
    ];
    for (member, kind) in kinds {
        for (name, digest) in object(field(recorded("texts"), member)).iter() {
            let name = name.to_str().expect("an ASCII name");
            let text = pinned_text(&source, kind, name);
            if python::hexdigest(text.as_bytes()) != ascii_or_utf8(digest) {
                return Err(format!(
                    "the text of {name} differs from the one the rows ran through"
                ));
            }
        }
    }
    Ok(())
}

fn checkout_script() -> std::path::PathBuf {
    Path::new(env!("CARGO_MANIFEST_DIR")).join("../../scripts/verify-receipts.py")
}

#[test]
fn the_checkout_holds_the_texts_the_shape_rows_ran_through() {
    let mut names: Vec<_> = ["functions", "assignments", "classes"]
        .iter()
        .flat_map(|member| object(field(recorded("texts"), member)).iter())
        .map(|(name, _)| name.clone())
        .collect();
    let mut walk: Vec<_> = items(recorded("walk"))
        .iter()
        .map(|name| Text::from(ascii_or_utf8(name)))
        .collect();
    names.sort();
    walk.sort();
    assert_eq!(names, walk);
    assert_eq!(names.len(), 17);
    held_texts_agree(&checkout_script()).unwrap();
}

#[test]
fn a_tree_without_the_script_passes_the_digests_and_a_changed_text_fails_them() {
    let scratch = Scratch::new("pinned-texts");
    let script = scratch.0.join("verify-receipts.py");
    assert_eq!(held_texts_agree(&script), Ok(()));
    let source = match fs::read_to_string(checkout_script()) {
        Ok(source) => source,
        Err(error) if error.kind() == io::ErrorKind::NotFound => return,
        Err(error) => panic!("{}: {error}", checkout_script().display()),
    };
    fs::write(&script, &source).unwrap();
    assert_eq!(held_texts_agree(&script), Ok(()));
    let planted = source.replacen("FIELDS = (\"id\", ", "FIELDS = (\"ID\", ", 1);
    assert_ne!(planted, source);
    fs::write(&script, planted).unwrap();
    assert_eq!(
        held_texts_agree(&script),
        Err("the text of FIELDS differs from the one the rows ran through".into())
    );
}
