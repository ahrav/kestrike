//! Rules apply Python semantics to JSON values.

use super::fault::Fault;
use crate::json::{Object, Text, Value};
use crate::python;

/// `said` is the text Python 3.9's `str` gives `value`: a string is its own text, and every other
/// value is its [`python::repr_3_9`].
pub(super) fn said(value: &Value) -> Text {
    match value {
        Value::String(text) => text.clone(),
        _ => Text::from(python::repr_3_9(value)),
    }
}

pub(super) fn listed<'a>(names: impl IntoIterator<Item = &'a Text>) -> String {
    python::repr_3_9(&Value::Array(
        names.into_iter().cloned().map(Value::String).collect(),
    ))
}

/// # Errors
///
/// `members` returns an `AttributeError` fault where `value` is no object, the fault of Python's
/// `.get` on a value that is no dictionary.
pub(super) fn members(value: &Value) -> Result<&Object, Fault> {
    match value {
        Value::Object(members) => Ok(members),
        _ => Err(Fault::new(
            "AttributeError",
            format!(
                "'{}' object has no attribute 'get'",
                python::type_name(value)
            ),
        )),
    }
}

/// # Errors
///
/// `member` returns a `TypeError` fault where `value` is no object, and a `KeyError` fault where
/// the object holds no member `name`.
pub(super) fn member<'a>(value: &'a Value, name: &str) -> Result<&'a Value, Fault> {
    let Value::Object(members) = value else {
        return Err(Fault::new(
            "TypeError",
            format!("a {} holds no member '{name}'", python::type_name(value)),
        ));
    };
    members
        .get(name)
        .ok_or_else(|| Fault::new("KeyError", format!("'{name}'")))
}

/// `items` returns an array's elements, and no item for an empty object or an empty string,
/// which Python iterates as nothing.
///
/// # Errors
///
/// `items` returns a `TypeError` fault for every other value, since a rule reads members of each
/// item and an object's keys and a string's code points hold none.
pub(super) fn items<'a>(value: &'a Value, what: &str) -> Result<&'a [Value], Fault> {
    match value {
        Value::Array(items) => Ok(items),
        Value::Object(members) if members.is_empty() => Ok(&[]),
        Value::String(text) if text.is_empty() => Ok(&[]),
        _ => Err(Fault::new(
            "TypeError",
            format!("{what} are a {}, no list", python::type_name(value)),
        )),
    }
}

/// `holds` is Python's `text in container`: `text` stands in a string as a run of its code
/// points, in an array as an item equal to it and in an object as one of its names.
///
/// # Errors
///
/// `holds` returns a `TypeError` fault for a container that is a number, a boolean or `null`.
#[cfg(target_os = "linux")]
pub(super) fn holds(container: &Value, text: &Text) -> Result<bool, Fault> {
    match container {
        Value::String(held) => Ok(held.contains(text)),
        Value::Array(items) => Ok(items
            .iter()
            .any(|item| matches!(item, Value::String(item) if item == text))),
        Value::Object(members) => Ok(members.get_text(text).is_some()),
        other => Err(Fault::new(
            "TypeError",
            format!(
                "argument of type '{}' is not iterable",
                python::type_name(other)
            ),
        )),
    }
}

/// `key` is `value` where Python takes it as a key of a dictionary: a string, a number, a boolean
/// or `null`.
pub(super) fn key(value: &Value) -> Result<&Value, Fault> {
    match value {
        Value::Array(_) | Value::Object(_) => Err(Fault::new(
            "TypeError",
            format!("unhashable type: '{}'", python::type_name(value)),
        )),
        _ => Ok(value),
    }
}
