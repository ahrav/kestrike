//! The judgments of the catalog read its records through [`records_of`], so each fails for the same
//! catalog shapes: a catalog that is no object, and a `records` member that is null, a boolean or a
//! number.

use super::shared::Crash;
use crate::json::{Text, Value};
use crate::python;

/// `records_of` returns the items of the `records` array of `catalog`. A catalog with no `records`,
/// or whose `records` is an object or a text, gives an empty slice.
///
/// # Errors
///
/// `records_of` returns a `Crash` that names the value's type for a `catalog` that is no object and
/// for a `records` that is null, a boolean or a number.
pub(super) fn records_of(catalog: &Value) -> Result<&[Value], Crash> {
    let Value::Object(members) = catalog else {
        return Err(Crash::new(Text::from(format!(
            "'{}' object has no attribute 'get'",
            python::type_name(catalog)
        ))));
    };
    match members.get("records") {
        Some(Value::Array(records)) => Ok(records),
        None | Some(Value::Object(_) | Value::String(_)) => Ok(&[]),
        Some(other) => Err(Crash::new(Text::from(format!(
            "'{}' object is not iterable",
            python::type_name(other)
        )))),
    }
}
