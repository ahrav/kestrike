//! A row with two outcomes carries its library expectation under `rust`; other rows use the recorded outcome directly.

use super::{Class, End};
use crate::json::{self, Object, Value};
use crate::text::Text;
use std::fmt::Debug;
use std::sync::LazyLock;

pub(super) const SOURCE: &str = include_str!("readers_recorded.json");
pub(super) static RECORD: LazyLock<Value> = LazyLock::new(|| json::parse_unique(SOURCE).unwrap());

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
pub(super) fn rows(k: &str, count: usize) -> &[Value] {
    let rows = array(field(&RECORD, k));
    assert_eq!(rows.len(), count, "{k} row count");
    rows
}
pub(super) fn optional<T>(v: &Value, read: impl FnOnce(&Value) -> T) -> Option<T> {
    (v != &Value::Null).then(|| read(v))
}
fn exceeds_range(v: &Value) -> bool {
    match v {
        Value::Integer(n) => n.to_string().parse::<i128>().is_err(),
        Value::Array(a) => a.iter().any(exceeds_range),
        _ => false,
    }
}

pub(super) fn outcome<T: PartialEq + Debug>(
    actual: Result<T, End>,
    recorded: &Value,
    read: impl FnOnce(&Value) -> T,
    input: &Text,
    literal: Option<&Value>,
) {
    let v = match recorded {
        Value::Object(o) if let Some(python) = o.get("python") => {
            let rust = field(recorded, "rust");
            if let Value::Object(p) = python {
                assert_eq!(string(p.get("raised").unwrap()), "ValueError");
                assert!(!string(field(python, "statement")).is_empty());
                assert_eq!(field(rust, "raised"), field(python, "raised"));
            } else {
                assert!(
                    exceeds_range(python)
                        || literal.is_some_and(|v| match v {
                            Value::Object(o) => o.get("python").is_some_and(exceeds_range),
                            _ => false,
                        }),
                    "difference requires out-of-range integer"
                );
                assert_eq!(
                    End::Refused(text(field(rust, "refused")).clone()),
                    End::range()
                );
            }
            rust
        }
        _ => recorded,
    };
    let expected = match v {
        Value::Object(o) if let Some(r) = o.get("refused") => Err(End::Refused(text(r).clone())),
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

#[test]
#[should_panic(expected = "difference requires out-of-range integer")]
fn an_in_range_answer_cannot_be_replaced_by_a_difference() {
    let v = json::parse(r#"{"python":16,"rust":10}"#).unwrap();
    outcome(Ok(10), &v, num, &Text::from("16"), None);
}

#[test]
fn a_refusal_carries_raw_code_points() {
    let raw = Text::from_code_points([0xd800]).unwrap();
    let End::Refused(sentence) = End::Refused(raw) else {
        panic!("expected a refusal")
    };
    assert_eq!(sentence.code_points().collect::<Vec<_>>(), [0xd800]);
    assert_ne!(sentence, r"\ud800");
}
