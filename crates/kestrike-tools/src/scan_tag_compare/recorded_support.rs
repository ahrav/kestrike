//! A row with two outcomes carries its library expectation under `rust`; other rows use the recorded outcome directly.

pub(super) use super::witness_support::Reader;
use super::{Class, End};
use crate::json::{self, Integer, Object, Value};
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
pub(super) fn tuple<const N: usize>(v: &Value) -> &[Value; N] {
    array(v).try_into().expect("wrong recorded tuple arity")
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
pub(super) fn integer(v: &Value) -> &Integer {
    let Value::Integer(n) = v else {
        panic!("expected an integer: {v:?}")
    };
    n
}
pub(super) fn num(v: &Value) -> i128 {
    integer(v).to_string().parse().unwrap()
}
pub(super) fn rows(k: &str, count: usize) -> &[Value] {
    let rows = array(field(&RECORD, k));
    assert_eq!(rows.len(), count, "{k} row count");
    rows
}
pub(super) fn optional<T>(v: &Value, read: impl FnOnce(&Value) -> T) -> Option<T> {
    (v != &Value::Null).then(|| read(v))
}
fn raised(v: &Value) -> End {
    assert_eq!(
        object(v).len(),
        2,
        "a raise has only its class and statement"
    );
    assert_eq!(string(field(v, "raised")), "ValueError");
    let statement = string(field(v, "statement"));
    assert!(!statement.is_empty());
    End::Raised {
        class: Class::ValueError,
        statement: statement.into(),
    }
}

fn refusal(v: &Value) -> End {
    assert_eq!(object(v).len(), 1, "a refusal has only its sentence");
    End::Refused(text(field(v, "refused")).clone())
}

pub(super) fn outcome<T: PartialEq + Debug>(
    actual: Result<T, End>,
    recorded: &Value,
    read: impl FnOnce(&Value) -> T,
    input: &Text,
    reader: Reader<'_>,
) {
    let expected = match recorded {
        Value::Object(o) if let Some(python) = o.get("python") => {
            assert_eq!(o.len(), 2, "a difference has two outcomes");
            let rust = field(recorded, "rust");
            if matches!(python, Value::Object(_)) {
                reader.check_raise(input);
                raised(python);
                Err(raised(rust))
            } else {
                assert!(
                    reader.range(input, python),
                    "difference requires out-of-range integer"
                );
                let end = refusal(rust);
                assert_eq!(end, End::range());
                Err(end)
            }
        }
        Value::Object(_) => {
            let end = refusal(recorded);
            assert_ne!(end, End::range(), "range refusal requires a Python witness");
            assert!(matches!(reader, Reader::Signed(..)));
            Err(end)
        }
        v => Ok(read(v)),
    };
    assert_eq!(actual, expected, "{input:?}");
}

#[test]
#[should_panic(expected = "difference requires out-of-range integer")]
fn an_in_range_answer_cannot_be_replaced_by_a_difference() {
    let v = json::parse(r#"{"python":16,"rust":10}"#).unwrap();
    outcome(Ok(10), &v, num, &Text::from("16"), Reader::Immediate);
}

#[test]
#[should_panic(expected = "a raise has only its class and statement")]
fn a_raise_cannot_also_be_a_refusal() {
    let row = json::parse(r#"{"python":{"raised":"ValueError","statement":"count"},"rust":{"raised":"ValueError","statement":"limit","refused":"x"}}"#).unwrap();
    let input = Text::from(format!("v0.b[{}]", "0".repeat(4301)));
    outcome(
        Err(End::Refused("x".into())),
        &row,
        num,
        &input,
        Reader::Lane,
    );
}

#[test]
#[should_panic(expected = "raise requires an over-limit count")]
fn register_number_digits_do_not_authorize_an_arrangement_raise() {
    let row = json::parse(r#"{"python":{"raised":"ValueError","statement":"count"},"rust":{"raised":"ValueError","statement":"limit"}}"#).unwrap();
    let input = Text::from(format!("v{}.2b", "0".repeat(4301)));
    outcome(
        Err(raised(field(&row, "rust"))),
        &row,
        num,
        &input,
        Reader::Register("aarch64"),
    );
}

#[test]
#[should_panic(expected = "range refusal requires a Python witness")]
fn a_range_refusal_needs_both_outcomes() {
    let row =
        json::parse(r#"{"refused":"an integer outside the range the tool computes on"}"#).unwrap();
    outcome(
        Err(End::range()),
        &row,
        num,
        &Text::from("0"),
        Reader::Immediate,
    );
}

#[test]
#[should_panic(expected = "wrong recorded tuple arity")]
fn an_extra_lane_field_is_not_an_overflow_witness() {
    let row = json::parse(r#"{"python":[0,1,170141183460469231731687303715884105728],"rust":{"refused":"an integer outside the range the tool computes on"}}"#).unwrap();
    outcome(
        Err(End::range()),
        &row,
        num,
        &Text::from("v0.b[0]"),
        Reader::Lane,
    );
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
