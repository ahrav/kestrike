//! These tests check the rules of `shapes` against rows from `shapes_recorded.json`, and the names
//! of the texts its header pins against the header's walk.

use super::shapes::{Expected, ID_CHARS, check_shape, identity_gap, receipt_shape_gap};
use super::test_support::{SHAPES, args, ascii_or_utf8, case, field, items, object, recorded_rows};
use crate::json::{self, Text, Value};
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

/// The rule admits an `id` of 256 characters and fails one of 257 by the id's own sentence. It
/// counts characters, so a two-byte and a four-byte character count once each, and it stands
/// ahead of the rule on `tests`.
#[test]
fn a_record_s_id_holds_at_most_256_characters() {
    const LONG: &str = "id must hold at most 256 characters";
    assert_eq!(LONG, format!("id must hold at most {ID_CHARS} characters"));
    let record = |id: &str, tests: &str| {
        let members = r#""property": "p", "transition": "t", "invariant": "i", "job": "campaigns""#;
        let rest = format!(r#""tests": {tests}, "controls": [], "reference": "r""#);
        json::parse(&format!(r#"{{"id": "{id}", {members}, {rest}}}"#)).expect("the record is JSON")
    };
    let named = r#"["a::one"]"#;
    for unit in ["x", "\u{e9}", "\u{1d11e}"] {
        let at = check_shape(&record(&unit.repeat(ID_CHARS), named), &[]);
        assert_eq!(at, None, "{unit}");
        let past = check_shape(&record(&unit.repeat(ID_CHARS + 1), named), &[]);
        assert_eq!(past, Some(LONG), "{unit}");
    }
    let unlisted = check_shape(&record(&"x".repeat(ID_CHARS + 1), "7"), &[]);
    assert_eq!(unlisted, Some(LONG));
    let unlisted = check_shape(&record(&"x".repeat(ID_CHARS), "7"), &[]);
    assert_eq!(unlisted, Some("tests must be a list of names"));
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

/// The header of the recorded document pins one text of the recorded script for each name of its
/// walk, 17 in all, so each name the rows ran through has its digest in the document.
#[test]
fn the_recorded_header_pins_a_text_for_each_name_of_its_walk() {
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
}
