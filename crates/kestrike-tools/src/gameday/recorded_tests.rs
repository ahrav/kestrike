//! Each row of `rules_recorded.json` pairs an evidence set with the Python reference judge's result.
//! `recorded` identifies the Python reference judge's commit, interpreter, and recorder.
//! A row's `cases` names the reference cases that judged the evidence, or holds one label that starts
//! `row: ` for an evidence the recorder built beside them. `files` lists the files that differ from the
//! held fixture, and a `null` entry marks a file as absent. `catalog` selects the catalog the replay
//! judges under. The row stores the exit code and either the run record or the refusal message. Trimming
//! removes `catalog_sha256` and each rule's `text` from the stored record: the checkout's catalog supplies
//! both. A row with a `difference` member shows a stated difference of the library from the reference.

use crate::gameday::test_support::{Fixture, Judged, Judging, RECORDED, field, object};
use crate::json::{Integer, Object, Value, line_sorted};
use crate::python::str_of;
use crate::text::Text;

fn trimmed(record: &Value) -> Value {
    let mut kept = object(record).without("catalog_sha256");
    let mut rules = Object::new();
    for (name, rule) in object(field(record, "rules")).iter() {
        rules.insert(name.clone(), Value::Object(object(rule).without("text")));
    }
    kept.insert("rules", Value::Object(rules));
    Value::Object(kept)
}

/// `stated` writes a judgment as a row states it, in the layout of `json.dumps(value, sort_keys=True)`.
fn stated(judged: &Judged) -> String {
    let mut given = Object::new();
    let code = u64::try_from(judged.code).expect("an exit code of 0, 1 or 2");
    given.insert("code", Value::Integer(Integer::from(code)));
    given.insert(
        "record",
        judged.record.as_ref().map_or(Value::Null, trimmed),
    );
    let refusal = judged.refusal.as_deref().map(Text::from);
    given.insert("refusal", refusal.map_or(Value::Null, Value::String));
    line_sorted(&Value::Object(given))
}

/// The escape Python's `repr` writes for U+0378 in a quoted name, and the code point as the library
/// writes it, each as `line_sorted` spells it.
const ESCAPED: (&str, &str) = ("\\\\u0378", "\\u0378");

#[test]
fn each_recorded_evidence_is_judged_to_the_result_the_reference_gives() {
    let [blocked, set] = Judging::both();
    let held = Fixture::held().bytes();
    let Value::Array(rows) = field(&RECORDED, "rows") else {
        panic!("the recorded rows are a list");
    };
    assert_eq!(
        *field(field(&RECORDED, "recorded"), "rows"),
        Value::Integer(rows.len().into()),
        "the document holds each row its recorder wrote"
    );
    let (mut differing, mut differences) = (Vec::new(), 0);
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
        let mut expected = Object::new();
        for key in ["code", "record", "refusal"] {
            expected.insert(key, field(row, key).clone());
        }
        let mut expected = line_sorted(&Value::Object(expected));
        let given = stated(&judging.judged_files(&files));
        if object(row).get("difference").is_some() {
            // The reference's own text differs, and equals the library's once its escape reads as the
            // code point.
            assert_ne!(given, expected, "row {at} shows its stated difference");
            assert!(expected.contains(ESCAPED.0), "row {at} holds the escape");
            expected = expected.replace(ESCAPED.0, ESCAPED.1);
            differences += 1;
        }
        if given != expected {
            let cases = line_sorted(field(row, "cases"));
            differing.push(format!(
                "row {at} of {cases}:\n the library: {given}\n the reference: {expected}"
            ));
        }
    }
    assert_eq!(differences, 2, "the rows of the stated difference");
    assert!(
        differing.is_empty(),
        "{} of {} rows differ:\n{}",
        differing.len(),
        rows.len(),
        differing.join("\n")
    );
}
