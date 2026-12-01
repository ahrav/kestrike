//! The recorded context and acceptance record that the acceptance cases read, recorded once at the
//! commit its `recorded` member names and compiled into the test executable. `recorded` shares the
//! parsed object; `members`, `record` and `context` return owned values, so each case edits its own
//! copy.

use std::sync::LazyLock;

use super::{Context, ROWS};
use crate::json::{self, Object, Value};
use crate::measurement_frame::test_support::items;
use crate::measurement_frame::{CLASSES, Record, RecordKind, Records};
use crate::recovery_packages::KINDS;
use crate::text::Text;

/// The name a values file gives the recorded context.
pub(crate) const FILE: &str = "context_recorded.json";

/// The members of the recorded context that a [`Context`] holds, beside its three tables.
pub(crate) const MEMBERS: [&str; 10] = [
    "document",
    "manifest_sha256",
    "records",
    "open",
    "catalog",
    "quint",
    "catalog_sha256",
    "quint_sha256",
    "sizing",
    "sizing_sha256",
];

const NAMES: [&str; 3] = [CLASSES[0].0, CLASSES[1].0, CLASSES[2].0];

static RECORDED: LazyLock<Object> = LazyLock::new(|| {
    match json::parse_unique(include_str!("context_recorded.json"))
        .expect("the recorded context is JSON")
    {
        Value::Object(document) => document,
        other => panic!("the recorded context is an object, not {other:?}"),
    }
});

pub(crate) fn recorded() -> &'static Object {
    &RECORDED
}

fn member(object: &Object, key: &str) -> Value {
    object
        .get(key)
        .unwrap_or_else(|| panic!("the recorded context holds {key}"))
        .clone()
}

pub(crate) fn members() -> Value {
    let mut members = Object::new();
    for key in MEMBERS {
        members.insert(key, member(&RECORDED, key));
    }
    Value::Object(members)
}

pub(crate) fn record() -> Object {
    match member(&RECORDED, "record") {
        Value::Object(record) => record,
        other => panic!("the recorded record is an object, not {other:?}"),
    }
}

pub(crate) fn context() -> Context {
    context_of(members())
}

/// `edited` applies `edits` in order to a fresh copy of the recorded record and context members,
/// and returns the edited record and the context of the edited members.
pub(crate) fn edited(edits: &[Value]) -> (Value, Context) {
    let mut world = Object::new();
    world.insert("record", Value::Object(record()));
    world.insert("ctx", members());
    let mut world = Value::Object(world);
    for edit in edits {
        apply(&mut world, items(edit));
    }
    let Value::Object(mut world) = world else {
        panic!("the world is an object");
    };
    let ctx = context_of(taken(&mut world, "ctx"));
    (taken(&mut world, "record"), ctx)
}

fn text(value: &Value) -> String {
    match value {
        Value::String(text) => text.to_str().expect("a recorded text is UTF-8").to_owned(),
        other => panic!("a text, not {other:?}"),
    }
}

fn taken(object: &mut Object, key: &str) -> Value {
    object
        .remove(key)
        .unwrap_or_else(|| panic!("the context members hold {key}"))
}

/// The context of `members`, an object of the [`MEMBERS`] that may differ from the recorded ones.
/// Each record is the document and the digest that `members` holds under its kind, so an edit of a
/// document keeps the digest beside it.
pub(crate) fn context_of(members: Value) -> Context {
    let Value::Object(mut members) = members else {
        panic!("the context members are an object, not {members:?}");
    };
    let Value::Object(mut records) = taken(&mut members, "records") else {
        panic!("the records are an object");
    };
    let of_kind = |kind: RecordKind| match taken(&mut records, kind.name()) {
        Value::Array(pair) => match <[Value; 2]>::try_from(pair) {
            Ok([document, sha256]) => Record::of(document, text(&sha256)),
            Err(_) => panic!("the {} record is a document and a digest", kind.name()),
        },
        other => panic!("the {} record is an array, not {other:?}", kind.name()),
    };
    let records = Records::of(RecordKind::ALL.map(of_kind));
    let open = match taken(&mut members, "open") {
        Value::Array(items) => items
            .into_iter()
            .map(|item| match item {
                Value::String(item) => item,
                other => panic!("an open item is a text, not {other:?}"),
            })
            .collect(),
        other => panic!("the open items are an array, not {other:?}"),
    };
    let catalog = match taken(&mut members, "catalog") {
        Value::Object(catalog) => catalog,
        other => panic!("the catalog is an object, not {other:?}"),
    };
    Context {
        document: taken(&mut members, "document"),
        manifest_sha256: text(&taken(&mut members, "manifest_sha256")),
        records,
        open,
        catalog,
        quint: taken(&mut members, "quint"),
        catalog_sha256: text(&taken(&mut members, "catalog_sha256")),
        quint_sha256: text(&taken(&mut members, "quint_sha256")),
        sizing: text(&taken(&mut members, "sizing")).into_bytes(),
        sizing_sha256: text(&taken(&mut members, "sizing_sha256")),
        classes: &NAMES,
        rows: ROWS,
        kinds: &KINDS,
    }
}

/// `keeping_digest` returns `records` with `edit` applied to the document of `kind`, beside the
/// digest `records` holds for it.
pub(crate) fn keeping_digest(
    records: &Records,
    kind: RecordKind,
    edit: impl FnOnce(&mut Value),
) -> Records {
    let mut edit = Some(edit);
    Records::of(RecordKind::ALL.map(|at| {
        let held = records.get(at);
        let mut document = held.document().clone();
        if at == kind {
            (edit.take().expect("one kind takes the edit"))(&mut document);
        }
        Record::of(document, held.sha256().to_owned())
    }))
}

/// `index` resolves `at` against `len`, counts a negative index from the end, and panics on an
/// index outside the array.
fn index(len: usize, at: &crate::json::Integer) -> usize {
    let at: i64 = at.to_string().parse().expect("an index fits in i64");
    let resolved = if at < 0 {
        i64::try_from(len).ok().and_then(|len| len.checked_add(at))
    } else {
        Some(at)
    };
    resolved
        .and_then(|at| usize::try_from(at).ok())
        .filter(|&at| at < len)
        .unwrap_or_else(|| panic!("the index {at} lies outside an array of {len}"))
}

/// `step` returns the member of `value` that `key` names: an object's member under a text key or an
/// array's member at an integer index that [`index`] resolves.
pub(crate) fn step<'v>(value: &'v mut Value, key: &Value) -> &'v mut Value {
    match (value, key) {
        (Value::Object(object), Value::String(key)) => object
            .get_mut(key.to_str().expect("an edit's key is UTF-8"))
            .unwrap_or_else(|| panic!("the edit's path holds {key:?}")),
        (Value::Array(items), Value::Integer(at)) => {
            let at = index(items.len(), at);
            &mut items[at]
        }
        (value, key) => panic!("the edit's path steps by {key:?} into {value:?}"),
    }
}

/// `apply` applies one recorded edit to `world`, an object of the members `record` and `ctx`. An
/// edit is an operation, a path of keys and indexes from `world`, and for every operation but
/// `delete` a value: `delete` takes exactly two members, the other operations exactly three. `set`
/// assigns the member in place, appends it to its object where absent, or sets an array's index;
/// `delete` removes an object's member or an array's item at an index; `append` pushes the value
/// onto the array the path names; `remove` drops the first member of that array equal to the value.
/// [`index`] resolves each array index in the path.
pub(crate) fn apply(world: &mut Value, edit: &[Value]) {
    let operation = match edit.first() {
        Some(Value::String(operation)) => operation.to_str().expect("an edit names its kind"),
        _ => panic!("the edit {edit:?} names no operation"),
    };
    let members = match operation {
        "delete" => 2,
        "set" | "append" | "remove" => 3,
        other => panic!("the edit {edit:?} names the unknown operation {other}"),
    };
    assert_eq!(
        edit.len(),
        members,
        "the edit {edit:?} holds {members} members"
    );
    let path = items(&edit[1]);
    let (last, steps) = path.split_last().expect("an edit's path is not empty");
    let mut holder = world;
    for key in steps {
        holder = step(holder, key);
    }
    match (operation, holder, last) {
        ("set", Value::Object(object), Value::String(key)) => {
            object.insert(key.clone(), edit[2].clone())
        }
        ("set", Value::Array(array), Value::Integer(at)) => {
            let at = index(array.len(), at);
            array[at] = edit[2].clone();
        }
        ("delete", Value::Object(object), Value::String(key)) => {
            object
                .remove(key.to_str().expect("an edit's key is UTF-8"))
                .expect("a deleted member is present");
        }
        ("delete", Value::Array(array), Value::Integer(at)) => {
            let at = index(array.len(), at);
            array.remove(at);
        }
        ("append", holder, key) => match step(holder, key) {
            Value::Array(array) => array.push(edit[2].clone()),
            other => panic!("an append onto an array, not {other:?}"),
        },
        ("remove", holder, key) => match step(holder, key) {
            Value::Array(array) => {
                let at = array
                    .iter()
                    .position(|item| crate::python::equal(item, &edit[2]))
                    .expect("a removed member is present");
                array.remove(at);
            }
            other => panic!("a remove from an array, not {other:?}"),
        },
        (kind, holder, key) => panic!("the edit {kind} of {key:?} in {holder:?}"),
    }
}

/// `names_context` asserts that the `recorded` member of a values file names [`FILE`] and the
/// commit the recorded context names.
pub(crate) fn names_context(values: &Object) {
    let commit = match RECORDED.get("recorded") {
        Some(Value::Object(recorded)) => member(recorded, "commit"),
        other => panic!("the recorded context names its recording, not {other:?}"),
    };
    let named = match values.get("recorded") {
        Some(Value::Object(recorded)) => member(recorded, "context"),
        other => panic!("the values file names its recording, not {other:?}"),
    };
    let mut expected = Object::new();
    expected.insert("file", Value::String(Text::from(FILE)));
    expected.insert("commit", commit);
    assert_eq!(
        named,
        Value::Object(expected),
        "the context the values file names"
    );
}
