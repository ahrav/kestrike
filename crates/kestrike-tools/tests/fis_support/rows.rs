use std::fs;

use kestrike_tools::json::{Object, Value};

use super::{tree, value};

pub(crate) const RAISES: &str = "<raises>";
pub(crate) const ABSENT: &str = "<absent>";

pub(crate) fn rows(function: &str, case: Option<&str>) -> Vec<(usize, Object)> {
    let path = tree().join("crates/kestrike-tools/tests/fis_controller/rows.json");
    let Value::Array(all) = value(&fs::read_to_string(&path).expect("the rows read")) else {
        panic!("the rows are an array");
    };
    let found: Vec<(usize, Object)> = all
        .into_iter()
        .enumerate()
        .map(|(at, row)| match row {
            Value::Object(row) => (at, row),
            other => panic!("row {at} is {other:?}"),
        })
        .filter(|(_, row)| is(row.get("fn"), function))
        .filter(|(_, row)| case.is_none_or(|case| is(row.get("case"), case)))
        .collect();
    assert!(
        !found.is_empty(),
        "rows of {function} {case:?} stand in the file"
    );
    found
}

pub(crate) fn is(value: Option<&Value>, text: &str) -> bool {
    matches!(value, Some(Value::String(found)) if *found == text)
}

pub(crate) fn changed(base: &Value, row: &Object, key: &str) -> Value {
    let mut out = base.clone();
    let Some(Value::Array(changes)) = row.get(key) else {
        return out;
    };
    for change in changes {
        let Value::Array(pair) = change else {
            panic!("a change is a path and a value");
        };
        let (Value::Array(path), new) = (&pair[0], &pair[1]) else {
            panic!("a change's path is an array");
        };
        let keys: Vec<&str> = path
            .iter()
            .map(|key| match key {
                Value::String(key) => key.to_str().expect("a key is text"),
                other => panic!("a key is a string, not {other:?}"),
            })
            .collect();
        let (last, parents) = keys.split_last().expect("a path names a member");
        let mut at = &mut out;
        for key in parents {
            at = match at {
                Value::Object(members) => members
                    .get_mut(key)
                    .unwrap_or_else(|| panic!("no member {key}")),
                other => panic!("{other:?} holds no member {key}"),
            };
        }
        let Value::Object(members) = at else {
            panic!("{at:?} holds no member {last}");
        };
        if is(Some(new), ABSENT) {
            members.remove(last);
        } else {
            members.insert(*last, new.clone());
        }
    }
    out
}
