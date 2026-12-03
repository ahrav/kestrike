//! Each row of `rules_recorded.json` pairs an evidence set with the Python reference judge's result.
//! `recorded` identifies the Python reference judge's commit, interpreter, and recorder.
//! Each row names the reference cases that used the evidence and lists the files that differ from the held
//! fixture. A `null` entry marks a file as absent. The row stores the exit code and either the run record
//! or the refusal message. Trimming removes `catalog_sha256` and each rule's `text` from the stored
//! record: the checkout's catalog supplies both.

use std::collections::BTreeMap;
use std::sync::LazyLock;

use crate::gameday::constants::FILE_LIMIT;
use crate::gameday::test_support::{Judging, field, object, profiles, tree};
use crate::gameday::{FleetBounds, encode, judge, load_evidence};
use crate::json::{self, Object, Value, line_sorted};
use crate::python::str_of;
use crate::text::Text;

static RECORDED: LazyLock<Value> = LazyLock::new(|| {
    json::parse(include_str!("rules_recorded.json")).expect("the recorded file is JSON")
});

/// `held_files` maps paths relative to the held fixture root to file contents.
fn held_files() -> BTreeMap<Text, Vec<u8>> {
    let root = tree().join("scripts/gameday-fixtures/held");
    let mut files = BTreeMap::new();
    for dir in ["", "injection/", "records/"] {
        for entry in std::fs::read_dir(root.join(dir)).expect("the fixture lists") {
            let entry = entry.expect("the fixture lists");
            if entry.file_type().expect("the type reads").is_file() {
                let name = entry.file_name().into_string().expect("a UTF-8 name");
                let data = std::fs::read(entry.path()).expect("the fixture reads");
                files.insert(Text::from(format!("{dir}{name}")), data);
            }
        }
    }
    files
}

fn trimmed(record: &Value) -> Value {
    let mut kept = object(record).without("catalog_sha256");
    let mut rules = Object::new();
    for (name, rule) in object(field(record, "rules")).iter() {
        rules.insert(name.clone(), Value::Object(object(rule).without("text")));
    }
    kept.insert("rules", Value::Object(rules));
    Value::Object(kept)
}

/// `judged` returns the row's result fields. On success, it decodes the encoded record before trimming
/// it.
fn judged(files: &BTreeMap<Text, Vec<u8>>, judging: &Judging, profiles: &Value) -> Value {
    let bounds = FleetBounds::new(&tree(), FILE_LIMIT).expect("the top holds no NUL");
    let result = load_evidence(files, &bounds)
        .and_then(|evidence| judge(&evidence, &judging.catalog, profiles));
    let (code, record, refusal) = match result {
        Ok(record) => {
            let data = encode(&record).expect("the record encodes");
            let text = std::str::from_utf8(&data).expect("the record is UTF-8");
            let read = json::parse(text).expect("the record decodes");
            let held = *field(&read, "verdict") == Value::String(Text::from("HELD"));
            (u64::from(!held), trimmed(&read), Value::Null)
        }
        Err(refusal) => (
            2,
            Value::Null,
            Value::String(Text::from(refusal.to_string())),
        ),
    };
    let mut given = Object::new();
    given.insert("code", Value::Integer(code.into()));
    given.insert("record", record);
    given.insert("refusal", refusal);
    Value::Object(given)
}

#[test]
fn each_recorded_evidence_is_judged_to_the_result_the_reference_gives() {
    let [blocked, set] = Judging::both();
    let (held, profiles) = (held_files(), profiles());
    let Value::Array(rows) = field(&RECORDED, "rows") else {
        panic!("the recorded rows are a list");
    };
    assert_eq!(
        *field(field(&RECORDED, "recorded"), "rows"),
        Value::Integer(rows.len().into()),
        "the document holds each row its recorder wrote"
    );
    let mut differing = Vec::new();
    for (at, row) in rows.iter().enumerate() {
        let judging = match str_of(field(row, "catalog")).to_string().as_str() {
            "blocked" => &blocked,
            "set" => &set,
            other => panic!("row {at} names the catalog {other}"),
        };
        let mut files = held.clone();
        for (rel, text) in object(field(row, "files")).iter() {
            match text {
                Value::Null => drop(files.remove(rel)),
                Value::String(text) => drop(files.insert(rel.clone(), text.as_bytes().to_vec())),
                other => panic!("row {at} holds {other:?} for {rel}"),
            }
        }
        let mut stated = Object::new();
        for key in ["code", "record", "refusal"] {
            stated.insert(key, field(row, key).clone());
        }
        let (given, stated) = (judged(&files, judging, &profiles), Value::Object(stated));
        if line_sorted(&given) != line_sorted(&stated) {
            let cases = line_sorted(field(row, "cases"));
            differing.push(format!(
                "row {at} of {cases}:\n the library: {}\n the reference: {}",
                line_sorted(&given),
                line_sorted(&stated)
            ));
        }
    }
    assert!(
        differing.is_empty(),
        "{} of {} rows differ:\n{}",
        differing.len(),
        rows.len(),
        differing.join("\n")
    );
}
