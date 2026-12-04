//! The hand row `within` of `tables/RB-host-replacement.json` lists, for each runbook step, a
//! `document`, a `region` of cuts, the mark `follows`, a `length` in `char`s and a `mark`. The hand
//! case asserts that the first `length` chars behind `follows` contain `mark`. The hand rows of
//! `tables/RB-zone-return.json` hold an `anchor` that the headings of a `document` give and, under
//! each label of `CLEARED`, a `region` whose sentences with `mark` each hold `in`. `TABLES` names
//! each table this module opens, and `READ` each hand row it reads.

#![cfg(target_os = "linux")]

use std::collections::BTreeMap;

use kestrike_tools::json::{Object, Value};
use kestrike_tools::readiness;
use kestrike_tools::text::Text;

use crate::readiness_words::{Region, Table, cut, document, hand, hand_rows, sentences, table};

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

const RETURN: &str = "RB-zone-return";

const STOPS: &str =
    "a_committed_return_stops_on_an_active_volume_the_joined_listing_does_not_read_available";

const ANCHOR: &str = "anchor";

const CLEARED: [&str; 2] = ["restoration", "abort"];

/// `READ` lists `(table, case, label)` for each hand row this module reads, in the order of
/// `TABLES` and of each table's rows.
const READ: [(&str, &str, &str); 4] = [
    (HOSTS, CHARGES, WITHIN),
    (RETURN, STOPS, ANCHOR),
    (RETURN, STOPS, CLEARED[0]),
    (RETURN, STOPS, CLEARED[1]),
];

const STEP_KEYS: [&str; 5] = ["document", "region", "follows", "length", "mark"];

fn head(slice: &str, length: usize) -> String {
    slice.chars().take(length).collect()
}

/// `text` returns the nonempty text under `key` of `object`, which failure messages call `name`.
fn text<'a>(object: &'a Object, name: &str, key: &str) -> &'a str {
    match object.get(key) {
        Some(Value::String(text)) => match text.to_str() {
            Some("") => panic!("{name}: the key {key} is empty"),
            Some(text) => text,
            None => panic!("{name}: the key {key} holds a lone surrogate"),
        },
        _ => panic!("{name}: the key {key} is no text"),
    }
}

/// `unknown` panics where a key of `object`, which failure messages call `name`, lies outside
/// `keys`.
fn unknown(object: &Object, name: &str, keys: &[&str]) {
    if let Some((key, _)) = object
        .iter()
        .find(|(key, _)| !keys.iter().any(|known| key.to_str() == Some(*known)))
    {
        panic!("{name}: the key {} is unknown", key.repr());
    }
}

/// `region` panics if `document(path)` or `cut` fails or if `cut` returns `Region::Value`.
fn region(name: &str, path: &str, cuts: &Value) -> String {
    let source = document(path).unwrap_or_else(|failure| panic!("{name} {path}: {failure}"));
    region_of(name, path, &source, cuts)
}

/// `region_of` panics if `cut` fails on `source`, the text of the document `path`, or returns
/// `Region::Value`.
fn region_of(name: &str, path: &str, source: &str, cuts: &Value) -> String {
    match cut(source, cuts) {
        Ok(Region::Text(slice)) => slice,
        Ok(Region::Value(_)) => panic!("{name} {path}: the region is no text"),
        Err(failure) => panic!("{name} {path}: {failure}"),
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
        let name = format!("step {at}");
        unknown(step, &name, &STEP_KEYS);
        let path = text(step, &name, "document");
        let Some(Value::Array(cuts)) = step.get("region") else {
            panic!("step {at} {path}: the region is no list");
        };
        let follows = text(step, &name, "follows");
        let mark = text(step, &name, "mark");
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
        let mut cuts = cuts.clone();
        cuts.push(Value::Object(after));
        let slice = region(&name, path, &Value::Array(cuts));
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

/// `words` returns the object of the hand row `label` of `STOPS`, whose keys lie within `keys`.
fn words<'a>(table: &'a Table, label: &str, keys: &[&str]) -> &'a Object {
    let words = hand(table, STOPS, label).unwrap_or_else(|refused| panic!("{refused}"));
    let Value::Object(words) = words else {
        panic!("the hand row {label} holds no object");
    };
    unknown(words, label, keys);
    words
}

/// `lacking` returns each sentence of `region` that holds `mark` and lacks `within`.
///
/// # Errors
///
/// `lacking` refuses a region in which no sentence holds `mark`.
fn lacking(region: &str, mark: &str, within: &str) -> Result<Vec<String>, String> {
    let marked: Vec<String> = sentences(region)
        .into_iter()
        .filter(|part| part.contains(mark))
        .collect();
    if marked.is_empty() {
        return Err(format!("no sentence holds {mark:?}"));
    }
    Ok(marked
        .into_iter()
        .filter(|part| !part.contains(within))
        .collect())
}

/// The headings of the `document` of the hand row `ANCHOR` give its `anchor`. Under each label of
/// `CLEARED`, one sentence or more of the row's `region` holds `mark`, and each of them holds `in`.
/// The rows of `CLEARED` that name one document cut their regions from one read of it.
#[test]
fn a_committed_return_stops_on_an_active_volume_the_joined_listing_does_not_read_available() {
    let returns = table(RETURN).unwrap_or_else(|refused| panic!("{}", refused.join("\n")));
    let anchor = words(&returns, ANCHOR, &["document", "anchor"]);
    let path = text(anchor, ANCHOR, "document");
    let named = text(anchor, ANCHOR, "anchor");
    let source = document(path).unwrap_or_else(|failure| panic!("{ANCHOR} {path}: {failure}"));
    assert!(
        readiness::anchors(&source).contains(named),
        "{ANCHOR} {path}: no heading gives the anchor {named:?}"
    );
    let mut read: BTreeMap<&str, String> = BTreeMap::new();
    for label in CLEARED {
        let row = words(&returns, label, &["document", "region", "mark", "in"]);
        let path = text(row, label, "document");
        let (mark, within) = (text(row, label, "mark"), text(row, label, "in"));
        let Some(cuts) = row.get("region") else {
            panic!("{label} {path}: the region is absent");
        };
        let source = read.entry(path).or_insert_with(|| {
            document(path).unwrap_or_else(|failure| panic!("{label} {path}: {failure}"))
        });
        let found = lacking(&region_of(label, path, source, cuts), mark, within)
            .unwrap_or_else(|refused| panic!("{label} {path}: {refused}"));
        assert!(
            found.is_empty(),
            "{label} {path}: {found:?} hold {mark:?} and lack {within:?}"
        );
    }
}

/// A region that loses its last marked sentence fails the hand case, because `lacking` refuses a
/// text in which no sentence holds the mark.
#[test]
fn lacking_gives_each_marked_sentence_without_the_word_and_refuses_a_text_with_none() {
    let both = "The step clears it by A. Then B follows.";
    assert_eq!(lacking(both, "clears", "by A"), Ok(Vec::new()));
    let apart = "The step clears it. By A it holds.";
    assert_eq!(
        lacking(apart, "clears", "By A"),
        Ok(vec!["The step clears it.".to_owned()])
    );
    assert_eq!(
        lacking("Then B follows.", "clears", "by A"),
        Err("no sentence holds \"clears\"".to_owned())
    );
}

/// Each table in `TABLES` reads, and their hand rows are those of `READ`. Each hand row needs a Rust
/// case to read it, so a further hand row among the seven tables fails this case.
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
    let read: Vec<(&str, String, String)> = READ
        .iter()
        .map(|&(name, case, label)| (name, case.to_owned(), label.to_owned()))
        .collect();
    assert_eq!(held, read, "the hand rows of the seven tables");
}
