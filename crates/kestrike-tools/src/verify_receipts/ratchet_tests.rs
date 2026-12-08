//! Each test passes a parsed JSON catalog and the path to a scratch list file to `ratchet_judgment`.

use std::fs;

use super::ratchet::ratchet_judgment;
use super::report::Refusal;
use crate::json::{self, Text, Value};
use crate::paths::tests::Scratch;

const LIST: &str = "control-less.json";

fn record(id: &str, rest: &str) -> String {
    format!(
        r#"{{"id": "{id}", "property": "p", "transition": "t", "invariant": "i", "job": "workspace", "tests": ["t"], "reference": "r", {rest}}}"#
    )
}

fn told(refusals: &[Refusal]) -> Vec<(String, String)> {
    refusals
        .iter()
        .map(|refusal| {
            assert_eq!(refusal.code, "control-ratchet");
            let record = match &refusal.record {
                Value::String(id) => id.to_string(),
                Value::Null => "null".to_owned(),
                other => panic!("a text or null, not {other:?}"),
            };
            (record, refusal.reason.to_string())
        })
        .collect()
}

fn judged(records: &[String], list: &str) -> (Vec<(String, String)>, usize) {
    let scratch = Scratch::new("ratchet");
    let path = scratch.0.join(LIST);
    fs::write(&path, list).unwrap();
    let catalog = json::parse(&format!(r#"{{"records": [{}]}}"#, records.join(", "))).unwrap();
    let fuzz = [Text::from("fuzz")];
    let (refusals, count) = ratchet_judgment(&catalog, &path, &fuzz).unwrap();
    (told(&refusals), count)
}

fn pairs(refused: &[(&str, &str)]) -> Vec<(String, String)> {
    refused
        .iter()
        .map(|(record, reason)| ((*record).to_owned(), (*reason).to_owned()))
        .collect()
}

const CONTROL: &str = r#""controls": [{"test": "c", "violation": "v"}]"#;
const BARE: &str = r#""controls": []"#;

#[test]
fn a_record_with_no_control_needs_a_reason_or_an_entry() {
    let records = [
        record("bare", BARE),
        record("listed", BARE),
        record("reasoned", &format!(r#"{BARE}, "no_control": "why""#)),
        record("held", CONTROL),
    ];
    let (refused, count) = judged(&records, r#"["listed"]"#);
    assert_eq!(count, 1);
    assert_eq!(
        refused,
        pairs(&[(
            "bare",
            "has no control, no no_control reason and no entry on control-less.json: add a control, or record the reason it has none in no_control"
        )])
    );
}

#[test]
fn an_entry_names_a_record_with_no_control_and_no_reason() {
    let records = [
        record("bare", BARE),
        record("held", CONTROL),
        record("reasoned", &format!(r#"{BARE}, "no_control": "why""#)),
        r#"{"id": "shapeless"}"#.to_owned(),
    ];
    let (refused, count) = judged(
        &records,
        r#"["absent", "bare", "held", "reasoned", "shapeless"]"#,
    );
    assert_eq!(count, 5);
    assert_eq!(
        refused,
        pairs(&[
            (
                "absent",
                "the control-less.json entry names no catalog record: remove the entry"
            ),
            (
                "held",
                "the record has a control: remove its entry from control-less.json"
            ),
            (
                "reasoned",
                "the record carries a no_control reason: remove its entry from control-less.json"
            ),
        ])
    );
}

#[test]
fn a_reason_is_stated_and_stands_beside_no_control() {
    let reason = |id: &str, controls: &str, reason: &str| {
        record(id, &format!(r#"{controls}, "no_control": {reason}"#))
    };
    let records = [
        reason("blank", BARE, "\" \""),
        reason("flag", BARE, "true"),
        reason("null", BARE, "null"),
        reason("both", CONTROL, "\"why\""),
        reason("blank-both", CONTROL, "null"),
        record("twice", BARE),
        reason("twice", BARE, "\"why\""),
        r#"{"id": "shapeless", "controls": [], "no_control": " "}"#.to_owned(),
    ];
    let (refused, count) = judged(&records, r#"["blank", "flag"]"#);
    assert_eq!(count, 2);
    let state = "no_control must state the reason the record has no control";
    let remove = "the record has a control: remove its no_control member";
    assert_eq!(
        refused,
        pairs(&[
            ("blank", state),
            ("flag", state),
            ("null", state),
            ("both", remove),
            ("blank-both", remove),
        ])
    );
}

#[test]
fn the_list_is_a_sorted_array_of_distinct_ids() {
    let records = [record("a", BARE), record("b", BARE)];
    let unsorted = (
        "null".to_owned(),
        "control-less.json is no sorted list of distinct record ids".to_owned(),
    );
    assert_eq!(judged(&records, r#"["a", "b"]"#), (Vec::new(), 2));
    assert_eq!(
        judged(&records, r#"["b", "a"]"#),
        (vec![unsorted.clone()], 2)
    );
    assert_eq!(judged(&records, r#"["a", "a", "b"]"#), (vec![unsorted], 3));
    let no_list = (
        "null".to_owned(),
        "control-less.json is no list of record ids".to_owned(),
    );
    for list in [r#"{"a": 1}"#, r#"["a", 1]"#, "\"a\"", "null"] {
        assert_eq!(judged(&records, list), (vec![no_list.clone()], 0), "{list}");
    }
}

#[test]
fn a_list_or_a_catalog_that_cannot_be_walked_is_a_crash() {
    let scratch = Scratch::new("ratchet-crash");
    let path = scratch.0.join(LIST);
    let crash = |catalog: &str| {
        let catalog = json::parse(catalog).unwrap();
        match ratchet_judgment(&catalog, &path, &[]) {
            Ok((refusals, count)) => panic!("{} refusals and {count} entries", refusals.len()),
            Err(crash) => crash.to_string(),
        }
    };
    let missing = crash(r#"{"records": []}"#);
    assert!(
        missing.starts_with("Crash: unreadable ") && missing.contains("[Errno 2]"),
        "{missing}"
    );
    fs::write(&path, r#"["a"]"#).unwrap();
    assert_eq!(
        crash("[]"),
        "AttributeError: 'list' object has no attribute 'get'"
    );
    assert_eq!(
        crash(r#"{"records": null}"#),
        "TypeError: 'NoneType' object is not iterable"
    );
    assert_eq!(
        crash(r#"{"records": 3}"#),
        "TypeError: 'int' object is not iterable"
    );
    for catalog in ["{}", r#"{"records": "ab"}"#, r#"{"records": {"a": 1}}"#] {
        let catalog = json::parse(catalog).unwrap();
        let (refusals, count) = ratchet_judgment(&catalog, &path, &[]).unwrap();
        assert_eq!(count, 1);
        assert_eq!(
            told(&refusals),
            pairs(&[(
                "a",
                "the control-less.json entry names no catalog record: remove the entry"
            )])
        );
    }
    fs::write(&path, "{").unwrap();
    assert!(crash("[]").starts_with("Crash: unreadable "));
    fs::write(&path, r#"{"a": 1}"#).unwrap();
    let (refusals, count) = ratchet_judgment(&json::parse("[]").unwrap(), &path, &[]).unwrap();
    assert_eq!((refusals.len(), count), (1, 0));
}
