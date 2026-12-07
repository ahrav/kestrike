//! A row with two outcomes carries its library expectation under `rust`; other rows use the recorded outcome directly.

use super::{Class, End};
use crate::json::{self, Object, Value};
use crate::text::Text;
use std::fmt::Debug;
use std::sync::LazyLock;

pub(super) static RECORD: LazyLock<Value> = LazyLock::new(|| {
    json::parse_unique(include_str!("readers_recorded.json")).expect("reader records are JSON")
});

pub(super) fn object(v: &Value) -> &Object {
    let Value::Object(o) = v else {
        panic!("expected an object: {v:?}")
    };
    o
}
pub(super) fn field<'a>(v: &'a Value, k: &str) -> &'a Value {
    object(v).get(k).unwrap_or_else(|| panic!("missing {k}"))
}
pub(super) fn array(v: &Value) -> &[Value] {
    let Value::Array(a) = v else {
        panic!("expected an array: {v:?}")
    };
    a
}
pub(super) fn text(v: &Value) -> &Text {
    let Value::String(s) = v else {
        panic!("expected text: {v:?}")
    };
    s
}
pub(super) fn string(v: &Value) -> &str {
    text(v).to_str().unwrap()
}
pub(super) fn num(v: &Value) -> i128 {
    let Value::Integer(n) = v else {
        panic!("expected an integer: {v:?}")
    };
    n.to_string().parse().unwrap()
}
pub(super) fn rows(k: &str) -> &[Value] {
    let rows = array(field(&RECORD, k));
    assert!(!rows.is_empty(), "empty {k}");
    rows
}
pub(super) fn optional<T>(v: &Value, read: impl FnOnce(&Value) -> T) -> Option<T> {
    (v != &Value::Null).then(|| read(v))
}
pub(super) fn outcome<T: PartialEq + Debug>(
    actual: Result<T, End>,
    recorded: &Value,
    read: impl FnOnce(&Value) -> T,
    input: &Text,
) {
    let v = match recorded {
        Value::Object(o) if o.get("python").is_some() => field(recorded, "rust"),
        _ => recorded,
    };
    let expected = match v {
        Value::Object(o) if let Some(r) = o.get("refused") => {
            Err(End::Refused(string(r).to_owned()))
        }
        Value::Object(_) => {
            assert_eq!(string(field(v, "raised")), "ValueError");
            assert_eq!(
                field(field(recorded, "python"), "raised"),
                field(v, "raised")
            );
            Err(End::Raised {
                class: Class::ValueError,
                statement: string(field(v, "statement")).into(),
            })
        }
        v => Ok(read(v)),
    };
    assert_eq!(actual, expected, "{input:?}");
}
