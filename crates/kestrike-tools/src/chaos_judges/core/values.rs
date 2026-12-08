//! Judges treat a missing member as JSON `null` in ledger rows and evidence files.
//!
//! A count is an integer from 0 through 2^64 - 1, the width of every count a sweep prints.

use crate::json::{Integer, Object, Text, Value};
use crate::python;
use crate::text::text;

use super::{INVALID, Verdict};

static NULL: Value = Value::Null;

/// A `value` that is no object gives `null` for every `key`.
pub fn member<'a>(value: &'a Value, key: &str) -> &'a Value {
    object(value).map_or(&NULL, |object| held(object, key))
}

pub fn held<'a>(object: &'a Object, key: &str) -> &'a Value {
    object.get(key).unwrap_or(&NULL)
}

pub fn object(value: &Value) -> Option<&Object> {
    match value {
        Value::Object(object) => Some(object),
        _ => None,
    }
}

pub fn string(value: &Value) -> Option<&Text> {
    match value {
        Value::String(text) => Some(text),
        _ => None,
    }
}

pub fn whole(value: &Value) -> Option<&Integer> {
    match value {
        Value::Integer(integer) => Some(integer),
        _ => None,
    }
}

/// `natural` accepts only JSON integers from 0 through 2^64 - 1.
pub fn natural(value: &Value) -> Option<u64> {
    whole(value).and_then(|integer| integer.to_string().parse().ok())
}

pub fn equals(value: &Value, number: u64) -> bool {
    natural(value) == Some(number)
}

pub fn is_text(value: &Value, expected: &str) -> bool {
    string(value).is_some_and(|text| *text == expected)
}

pub fn cut(text: &Text, most: usize) -> Text {
    Text::from_code_points(text.code_points().take(most)).expect("the code points of a text")
}

/// `shown` writes `null` as `None`, a boolean as `True` or `False`, a string between quotes, and a list
/// or an object with its members in document order.
pub fn shown(value: &Value) -> String {
    python::repr(value)
}

/// `named` writes a string as it stands and every other value as [`shown`] writes it.
pub fn named(value: &Value) -> Text {
    python::str_of(value)
}

/// `fault` is the `INVALID` verdict for a failure of the judge's own run, with the detail
/// `judge fault: <what>`.
pub fn fault(what: &str) -> Verdict {
    Verdict::new(INVALID, text!("judge fault: ", what))
}

/// `counted` reads `value`, the member `key` of the record `what`, as a count.
///
/// # Errors
///
/// When [`natural`] returns `None`, `counted` returns an `INVALID` verdict that quotes `value`.
pub fn counted(value: &Value, key: &Text, what: &Text) -> Result<u64, Verdict> {
    natural(value).ok_or_else(|| {
        let detail = text!(
            what,
            " records ",
            key,
            " as ",
            shown(value),
            ", which is no count"
        );
        Verdict::new(INVALID, detail)
    })
}

/// A non-object `entry` produces an `INVALID` verdict.
pub fn count(entry: &Value, key: &str, what: &Text) -> Result<u64, Verdict> {
    counted(member(entry, key), &Text::from(key), what)
}

pub fn total(counts: impl IntoIterator<Item = u64>) -> u128 {
    counts.into_iter().map(u128::from).sum()
}
