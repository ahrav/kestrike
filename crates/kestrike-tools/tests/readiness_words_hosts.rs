//! The hand row `within` of `tables/RB-host-replacement.json` lists, for each runbook step, a
//! `document`, a `region` of cuts, the mark `follows`, a `length` in `char`s and a `mark`. The hand
//! case asserts that the first `length` chars behind `follows` contain `mark`. `TABLES` names each
//! table this module opens.

#![cfg(target_os = "linux")]

use kestrike_tools::json::{Object, Value};
use kestrike_tools::readiness;
use kestrike_tools::text::Text;

use crate::readiness_words::{Region, cut, document, hand, hand_rows, table};

const TABLES: [&str; 7] = [
    "RB-attach-slots",
    "RB-census",
    "RB-handoff",
    "RB-host-replacement",
    "RB-orphan-cleanup",
    "RB-volume-unnamed",
    "RB-zone-return",
];

const HOSTS: &str = "RB-host-replacement";

const CHARGES: &str =
    "a_committed_host_change_charges_each_role_names_its_dispatch_hold_and_proves_a_volumes_origin";

const WITHIN: &str = "within";

const STEP_KEYS: [&str; 5] = ["document", "region", "follows", "length", "mark"];

fn head(slice: &str, length: usize) -> String {
    slice.chars().take(length).collect()
}

fn text<'a>(step: &'a Object, at: usize, key: &str) -> &'a str {
    match step.get(key) {
        Some(Value::String(text)) => match text.to_str() {
            Some("") => panic!("step {at}: the key {key} is empty"),
            Some(text) => text,
            None => panic!("step {at}: the key {key} holds a lone surrogate"),
        },
        _ => panic!("step {at}: the key {key} is no text"),
    }
}

/// The first `length` `char`s behind the first place of `follows` in each step's region contain
/// `mark`. The hand row holds two steps, each with the keys of `STEP_KEYS` alone and the `mark`
/// [`readiness::TBD`].
#[test]
fn a_committed_host_change_charges_each_role_names_its_dispatch_hold_and_proves_a_volumes_origin() {
    let hosts = table(HOSTS).unwrap_or_else(|refused| panic!("{}", refused.join("\n")));
    let words = hand(&hosts, CHARGES, WITHIN).unwrap_or_else(|refused| panic!("{refused}"));
    let Value::Array(steps) = words else {
        panic!("the hand row {WITHIN} holds no list");
    };
    assert_eq!(steps.len(), 2, "the steps of the hand row {WITHIN}");
    for (at, step) in steps.iter().enumerate() {
        let Value::Object(step) = step else {
            panic!("step {at} of the hand row {WITHIN} is no object");
        };
        if let Some((key, _)) = step
            .iter()
            .find(|(key, _)| !STEP_KEYS.iter().any(|known| key.to_str() == Some(*known)))
        {
            panic!("step {at}: the key {} is unknown", key.repr());
        }
        let path = text(step, at, "document");
        let Some(Value::Array(region)) = step.get("region") else {
            panic!("step {at} {path}: the region is no list");
        };
        let follows = text(step, at, "follows");
        let mark = text(step, at, "mark");
        assert_eq!(mark, readiness::TBD, "step {at} {path}: the mark");
        let length = match step.get("length") {
            Some(Value::Integer(length)) => length
                .to_string()
                .parse::<usize>()
                .unwrap_or_else(|_| panic!("step {at} {path}: the length is no count")),
            _ => panic!("step {at} {path}: the length is no integer"),
        };
        let mut after = Object::new();
        after.insert("after", Value::String(Text::from(follows)));
        let mut cuts = region.clone();
        cuts.push(Value::Object(after));
        let source = document(path).unwrap_or_else(|failure| panic!("step {at} {path}: {failure}"));
        let slice = match cut(&source, &Value::Array(cuts)) {
            Ok(Region::Text(slice)) => slice,
            Ok(Region::Value(_)) => panic!("step {at} {path}: the region is no text"),
            Err(failure) => panic!("step {at} {path}: {failure}"),
        };
        let head = head(&slice, length);
        assert!(
            head.contains(mark),
            "step {at} {path}: the {length} characters behind {follows:?} lack {mark:?}: {head:?}"
        );
    }
}

/// `head` counts `char`s: behind two chars of two bytes each, `ab` ends at char 4 and byte 6, so a
/// length of 4 holds `ab` and a length of 3 lacks it.
#[test]
fn the_window_of_the_hand_case_counts_chars() {
    let slice = "\u{e9}\u{e9}ab";
    assert!(head(slice, 4).contains("ab"), "{:?}", head(slice, 4));
    assert!(!head(slice, 3).contains("ab"), "{:?}", head(slice, 3));
}

/// Each table in `TABLES` reads, and `HOSTS` holds their sole hand row: case `CHARGES`, label
/// `WITHIN`. Each hand row needs a Rust case to read it, so a further hand row among the seven tables
/// fails this case.
#[test]
fn the_seven_runbook_tables_stand_and_hold_the_hand_row_this_module_reads() {
    let mut held = Vec::new();
    for name in TABLES {
        let read = table(name).unwrap_or_else(|refused| panic!("{}", refused.join("\n")));
        held.extend(
            hand_rows(&read)
                .into_iter()
                .map(|(case, label)| (name, case.to_owned(), label.to_owned())),
        );
    }
    assert_eq!(
        held,
        [(HOSTS, CHARGES.to_owned(), WITHIN.to_owned())],
        "the hand rows of the seven tables"
    );
}
