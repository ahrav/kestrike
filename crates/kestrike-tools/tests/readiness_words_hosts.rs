//! The hand row `within` of `tables/RB-host-replacement.json` lists, for each runbook step, a
//! `document`, a `region` of cuts, the mark `follows`, a `length` in `char`s and a `mark`. The hand
//! case asserts that the first `length` chars behind `follows` contain `mark`. `TABLES` names each
//! table this module opens.

#![cfg(target_os = "linux")]

use kestrike_tools::json::{Object, Value};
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

fn text<'a>(step: &'a Object, key: &str) -> &'a str {
    match step.get(key) {
        Some(Value::String(text)) => text
            .to_str()
            .unwrap_or_else(|| panic!("the key {key} holds a lone surrogate")),
        _ => panic!("the key {key} is no text"),
    }
}

/// The first `length` `char`s behind the first place of `follows` in each step's region contain
/// `mark`.
#[test]
fn a_committed_host_change_charges_each_role_names_its_dispatch_hold_and_proves_a_volumes_origin() {
    let hosts = table(HOSTS).unwrap_or_else(|refused| panic!("{}", refused.join("\n")));
    let words = hand(&hosts, CHARGES, WITHIN).unwrap_or_else(|refused| panic!("{refused}"));
    let Value::Array(steps) = words else {
        panic!("the hand row {WITHIN} holds no list");
    };
    assert!(!steps.is_empty(), "the hand row {WITHIN} holds no step");
    for step in steps {
        let Value::Object(step) = step else {
            panic!("a step of the hand row {WITHIN} is no object");
        };
        let path = text(step, "document");
        let Some(Value::Array(region)) = step.get("region") else {
            panic!("{path}: the region is no list");
        };
        let follows = text(step, "follows");
        let mark = text(step, "mark");
        let length = match step.get("length") {
            Some(Value::Integer(length)) => length
                .to_string()
                .parse::<usize>()
                .unwrap_or_else(|_| panic!("{path}: the length is no count")),
            _ => panic!("{path}: the length is no integer"),
        };
        let mut after = Object::new();
        after.insert("after", Value::String(Text::from(follows)));
        let mut cuts = region.clone();
        cuts.push(Value::Object(after));
        let source = document(path).unwrap_or_else(|failure| panic!("{path}: {failure}"));
        let slice = match cut(&source, &Value::Array(cuts)) {
            Ok(Region::Text(slice)) => slice,
            Ok(Region::Value(_)) => panic!("{path}: the region is no text"),
            Err(failure) => panic!("{path}: {failure}"),
        };
        let head: String = slice.chars().take(length).collect();
        assert!(
            head.contains(mark),
            "{path}: the {length} characters behind {follows:?} lack {mark:?}: {head:?}"
        );
    }
}

/// Each table of `TABLES` reads with one row or more, and their hand rows are the one row that
/// `CHARGES` reads.
#[test]
fn the_seven_runbook_tables_stand_and_hold_the_hand_row_this_module_reads() {
    let mut held = Vec::new();
    for name in TABLES {
        let read = table(name).unwrap_or_else(|refused| panic!("{}", refused.join("\n")));
        assert!(!read.rows().is_empty(), "tables/{name}.json holds no row");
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
