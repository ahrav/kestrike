//! The rows of `tests/fis_controller/rows.json`. A row names its function in `fn` and its group in
//! `case`, holds the function's input, and holds the expected value in `want`.
//! `operator` and `profiles` list changes of the base contract and the checked-in profiles file, each
//! a path and a new value. [`ABSENT`] as a new value removes the member, and [`RAISES`] as an
//! expected value stands for a read that fails.
//!
//! A `validate` row also reads these members:
//! - `mappings`: the bytes of the mappings file; `<unset>` names no file, and `<absent>` names a file
//!   that does not exist. A sentence holds `'<mappings>'` where it names the file.
//! - `described`: the describe reply; `<none>` is no reply at once, and `<slow>` a reply of `{}` that
//!   takes 1 s on the fake clock.
//! - `deadline`: the phase's deadline from the fake clock's start: `none` (as when it is absent),
//!   `live` 60 s after it, `spent` 1 s before it, `expiring` 50 ms after it.
//! - `least`: the least latency the check starts from; absent, the checked-in file's default.
//!
//! An `unbound` row's `want.targets` holds the recorded `unbound_targets`, or [`ABSENT`] where the
//! section holds none; an empty list there is a record of its own.

use std::fs;

use kestrike_tools::json::{Object, Value};

use super::{tree, value};

pub(crate) const RAISES: &str = "<raises>";
pub(crate) const ABSENT: &str = "<absent>";

/// The groups of the file, each a function and a case, as the cases of `tests/fis_controller/` read
/// them.
pub(crate) const GROUPS: [(&str, &str); 22] = [
    ("acknowledged", "readers"),
    ("bound", "binding"),
    ("faulting", "readers"),
    ("listed", "readers"),
    ("observed", "readers"),
    ("observed", "sample"),
    ("paged", "paged"),
    ("paged", "readers"),
    ("partial", "readers"),
    ("readable", "readable"),
    ("template", "least"),
    ("template", "partition"),
    ("template", "template"),
    ("terminal", "readers"),
    ("unbound", "binding"),
    ("validate", "checks"),
    ("validate", "described"),
    ("validate", "mode"),
    ("validate", "multi"),
    ("validate", "one-answer"),
    ("validate", "refuses"),
    ("validate", "standard"),
];

/// Every row of the file, each checked to name a function and a case of [`GROUPS`].
pub(crate) fn all() -> Vec<(usize, Object)> {
    let path = tree().join("crates/kestrike-tools/tests/fis_controller/rows.json");
    let Value::Array(all) = value(&fs::read_to_string(&path).expect("the rows read")) else {
        panic!("the rows are an array");
    };
    all.into_iter()
        .enumerate()
        .map(|(at, row)| match row {
            Value::Object(row) => {
                let name = |key: &str| match row.get(key) {
                    Some(Value::String(name)) => name.to_str().expect("a name is text").to_owned(),
                    other => panic!("row {at}: {key} is {other:?}"),
                };
                let pair = (name("fn"), name("case"));
                assert!(
                    GROUPS
                        .iter()
                        .any(|(function, case)| pair.0 == *function && pair.1 == *case),
                    "row {at}: {pair:?} is no group a case reads"
                );
                (at, row)
            }
            other => panic!("row {at} is {other:?}"),
        })
        .collect()
}

pub(crate) fn rows(function: &str, case: &str) -> Vec<(usize, Object)> {
    let found: Vec<(usize, Object)> = all()
        .into_iter()
        .filter(|(_, row)| is(row.get("fn"), function))
        .filter(|(_, row)| is(row.get("case"), case))
        .collect();
    assert!(
        !found.is_empty(),
        "rows of {function} {case} stand in the file"
    );
    found
}

pub(crate) fn text(value: &Value) -> &str {
    match value {
        Value::String(text) => text.to_str().expect("the row's text is UTF-8"),
        other => panic!("a string, not {other:?}"),
    }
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
            panic!("a change is a path and a value");
        };
        let keys: Vec<&str> = path
            .iter()
            .map(|key| match key {
                Value::String(key) => key.to_str().expect("a key is text"),
                other => panic!("a key is a string, not {other:?}"),
            })
            .collect();
        let new = (!is(Some(new), ABSENT)).then(|| new.clone());
        patch(&mut out, &keys, new);
    }
    out
}

/// `patch` sets the member at `path` of `document` to `new`, or removes it for `None`. Every parent
/// must stand as an object, and a removal must find its member.
///
/// # Panics
///
/// On an empty path, a missing or non-object parent, and the removal of a member that is absent.
pub(crate) fn patch(document: &mut Value, path: &[&str], new: Option<Value>) {
    let (last, parents) = path.split_last().expect("a path names a member");
    let mut at = document;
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
    match new {
        Some(new) => members.insert(*last, new),
        None => {
            members
                .remove(last)
                .unwrap_or_else(|| panic!("no member {last} to remove"));
        }
    }
}
