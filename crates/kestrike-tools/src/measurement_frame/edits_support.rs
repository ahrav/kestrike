use std::sync::LazyLock;

use super::records::{RecordKind, Records};
use super::records_support::{build, committed};
use super::test_support::{items, members};
use crate::hit_gate::{Kind, Refusal};
use crate::json::{self, Integer, Object, Value};
use crate::text::Text;

static RECORDED: LazyLock<Object> = LazyLock::new(|| {
    match json::parse_unique(include_str!("recorded_checks.json"))
        .expect("the recorded document is JSON")
    {
        Value::Object(document) => document,
        other => panic!("the recorded document is an object, not {other:?}"),
    }
});

pub(crate) fn rows_at(section: &str, line: Option<u64>) -> Vec<&'static Value> {
    let rows: Vec<_> = all_rows(section)
        .iter()
        .filter(|row| line_of(row) == line)
        .collect();
    assert!(!rows.is_empty(), "{section} holds a row of line {line:?}");
    rows
}

pub(crate) fn all_rows(section: &str) -> &'static [Value] {
    items(
        RECORDED
            .get(section)
            .expect("the document holds the section"),
    )
}

pub(crate) fn line_of(row: &Value) -> Option<u64> {
    match members(row).get("line") {
        Some(Value::Integer(line)) => Some(line.to_string().parse().expect("a line number")),
        Some(Value::Null) => None,
        other => panic!("a row names its line, not {other:?}"),
    }
}

pub(crate) fn name(row: &Value) -> String {
    string(members(row).get("name").expect("a row has a name")).to_string()
}

pub(crate) fn string(value: &Value) -> &Text {
    match value {
        Value::String(text) => text,
        other => panic!("a text, not {other:?}"),
    }
}

pub(crate) fn apply(value: &mut Value, edits: &Value) {
    for edit in items(edits) {
        let edit = items(edit);
        let operation = string(&edit[0]).to_string();
        let path = items(&edit[1]);
        let argument = edit.get(2);
        match (operation.as_str(), path.split_last()) {
            ("set", None) => *value = edit[2].clone(),
            ("reverse", None) => reverse(value),
            ("set" | "drop", Some((key, parents))) => within(value, parents, &mut |parent| {
                place(parent, key, &operation, argument);
            }),
            (operation, Some(_)) => within(value, path, &mut |target| {
                alter(target, operation, argument);
            }),
            (operation, None) => panic!("{operation} names a member"),
        }
    }
}

fn index(array: &[Value], key: &Value) -> usize {
    let Value::Integer(key) = key else {
        panic!("an array index is an integer, not {key:?}");
    };
    let key: i64 = key.to_string().parse().expect("an index of 64 bits");
    let length = i64::try_from(array.len()).expect("an array of fewer than 2^63 members");
    usize::try_from(if key < 0 { key + length } else { key }).expect("an index inside the array")
}

fn within(value: &mut Value, path: &[Value], edit: &mut dyn FnMut(&mut Value)) {
    let Some((key, rest)) = path.split_first() else {
        edit(value);
        return;
    };
    match value {
        Value::Object(object) => {
            let key = string(key);
            let mut member = object
                .get_text(key)
                .unwrap_or_else(|| panic!("the object holds {key:?}"))
                .clone();
            within(&mut member, rest, edit);
            object.insert(key.clone(), member);
        }
        Value::Array(array) => {
            let at = index(array, key);
            within(&mut array[at], rest, edit);
        }
        other => panic!("a container, not {other:?}"),
    }
}

fn reverse(value: &mut Value) {
    match value {
        Value::Object(object) => {
            let mut reversed = Object::new();
            for (key, member) in object.iter().collect::<Vec<_>>().into_iter().rev() {
                reversed.insert(key.clone(), member.clone());
            }
            *object = reversed;
        }
        Value::Array(array) => array.reverse(),
        other => panic!("a reversed value is an object or an array, not {other:?}"),
    }
}

fn place(parent: &mut Value, key: &Value, operation: &str, argument: Option<&Value>) {
    let argument = || argument.expect("the edit holds its value").clone();
    match (operation, parent) {
        ("set", Value::Object(object)) => object.insert(string(key).clone(), argument()),
        ("set", Value::Array(array)) => {
            let at = index(array, key);
            array[at] = argument();
        }
        ("drop", Value::Object(object)) => {
            let key = string(key);
            assert!(object.get_text(key).is_some(), "the object holds {key:?}");
            let mut kept = Object::new();
            for (name, member) in object.iter().filter(|(name, _)| name != key) {
                kept.insert(name.clone(), member.clone());
            }
            *object = kept;
        }
        ("drop", Value::Array(array)) => {
            let at = index(array, key);
            array.remove(at);
        }
        (operation, parent) => panic!("{operation} edits no {parent:?}"),
    }
}

fn alter(target: &mut Value, operation: &str, argument: Option<&Value>) {
    let argument = || argument.expect("the edit holds its value").clone();
    match (operation, &mut *target) {
        ("reverse", _) => reverse(target),
        ("append", Value::String(text)) => match argument() {
            Value::String(tail) => text.push_text(&tail),
            other => panic!("append joins two texts, not {other:?}"),
        },
        ("push", Value::Array(array)) => array.push(argument()),
        ("add", Value::Integer(left)) => match argument() {
            Value::Integer(right) => {
                *target = Value::Integer(Integer::sum([&*left, &right]).expect("a sum in range"));
            }
            other => panic!("add sums two integers, not {other:?}"),
        },
        (operation, target) => panic!("{operation} edits no {target:?}"),
    }
}

pub(crate) fn built(row: &Value) -> (Records, Value) {
    let row = members(row);
    let edits = RecordKind::ALL.map(|kind| {
        row.get(kind.name())
            .map(|edits| move |document: &mut Value| apply(document, edits))
    });
    let [frame, statistics, policy] = edits
        .each_ref()
        .map(|edit| edit.as_ref().map(|edit| edit as &dyn Fn(&mut Value)));
    let relog = matches!(row.get("relog"), Some(Value::Bool(true)));
    let (records, mut log) = build(frame, statistics, policy, relog);
    if let Some(edits) = row.get("log") {
        apply(&mut log, edits);
    }
    (records, log)
}

pub(crate) fn prior(row: &Value) -> Option<Value> {
    let prior = members(row).get("prior")?;
    if matches!(prior, Value::Null) {
        return None;
    }
    let prior = members(prior);
    if let Some(value) = prior.get("value") {
        return Some(value.clone());
    }
    let mut log = committed().1.clone();
    apply(
        &mut log,
        prior.get("log").expect("a prior names its log edits"),
    );
    Some(log)
}

pub(crate) fn assert_outcome<T: std::fmt::Debug>(
    row: &Value,
    found: &Result<T, Refusal>,
    fill: impl Fn(&Text) -> Text,
) {
    let name = name(row);
    let row = members(row);
    if let Some(sentence) = row.get("refusal") {
        let expected = fill(string(sentence));
        match found {
            Err(refusal) => {
                assert_eq!(refusal.kind(), Kind::Refused, "{name}: {refusal}");
                assert_eq!(refusal.sentence(), &expected, "{name}");
            }
            Ok(value) => panic!("{name}: passed with {value:?}, not {expected}"),
        }
    } else {
        assert!(
            matches!(row.get("line"), Some(Value::Null))
                && matches!(row.get("passes"), Some(Value::Bool(true))),
            "{name} records a pass at no line"
        );
        assert!(found.is_ok(), "{name}: {found:?}");
    }
}
