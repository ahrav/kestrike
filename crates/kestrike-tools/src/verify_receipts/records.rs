//! The judgments of the catalog read its records through [`records_of`], so each fails for the same
//! catalog shapes: a catalog that is no object, and a `records` member that is null, a boolean or a
//! number.

use super::fault::Fault;
use super::values::members;
use crate::json::Value;
use crate::python;

/// `records_of` returns the items of the `records` array of `catalog`. A catalog with no `records`,
/// or whose `records` is an object or a text, gives an empty slice.
///
/// # Errors
///
/// `records_of` returns an `AttributeError` [`Fault`] from [`members`] for a `catalog` that is no
/// object, and a `TypeError` [`Fault`] that names the value's type for a `records` that is null, a
/// boolean or a number.
pub(super) fn records_of(catalog: &Value) -> Result<&[Value], Fault> {
    match members(catalog)?.get("records") {
        Some(Value::Array(records)) => Ok(records),
        None | Some(Value::Object(_) | Value::String(_)) => Ok(&[]),
        Some(other) => Err(Fault::new(
            "TypeError",
            format!("'{}' object is not iterable", python::type_name(other)),
        )),
    }
}
