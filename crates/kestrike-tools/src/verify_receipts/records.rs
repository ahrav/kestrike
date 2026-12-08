//! The judgments of the catalog read its records through [`records_of`], so each fails for the same
//! catalog shapes: a catalog that is no object, and a `records` member that is null, a boolean or a
//! number.

use super::fault::Fault;
use super::values::members;
use std::borrow::Cow;

use crate::json::Value;
use crate::python;
use crate::text::Text;

/// `records_of` returns the items iteration over the `records` member of `catalog` yields: the
/// items of an array, the keys of an object and the code points of a text, each key and code point
/// as a [`Value::String`]. A catalog with no `records` gives an empty list.
///
/// # Errors
///
/// `records_of` returns an `AttributeError` [`Fault`] from [`members`] for a `catalog` that is no
/// object, and a `TypeError` [`Fault`] that names the value's type for a `records` that is null, a
/// boolean or a number.
pub(super) fn records_of(catalog: &Value) -> Result<Cow<'_, [Value]>, Fault> {
    match members(catalog)?.get("records") {
        Some(Value::Array(records)) => Ok(Cow::Borrowed(records)),
        None => Ok(Cow::Borrowed(&[])),
        Some(Value::Object(records)) => Ok(records
            .iter()
            .map(|(key, _)| Value::String(key.clone()))
            .collect()),
        Some(Value::String(records)) => Ok(records
            .code_points()
            .filter_map(|code| Text::from_code_points([code]).map(Value::String))
            .collect()),
        Some(other) => Err(Fault::new(
            "TypeError",
            format!("'{}' object is not iterable", python::type_name(other)),
        )),
    }
}
