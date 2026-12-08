//! Python's reading of a JSON value where a rule writes the value into a sentence or reads its
//! members through Python's `.get`.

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
