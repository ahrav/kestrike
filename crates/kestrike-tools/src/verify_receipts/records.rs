//! The judgments of the catalog read its records through [`records_of`], so each fails for the same
//! catalog shapes: a catalog that is no object, and a `records` member that is null, a boolean or a
//! number. A judgment that refuses a record of another shape than the catalog's rule builds the
//! refusal through [`malformed`], so each names the record and words the rule the same way.

use super::fault::Fault;
use super::report::Refusal;
use super::shapes::check_shape;
use super::values::members;

use crate::json::{Integer, Text, Value};
use crate::python;

/// The code of the refusal of a record that [`check_shape`] fails.
const MALFORMED: &str = "malformed-record";

/// `records_of` returns the items of the `records` array of `catalog`, borrowed from it. A catalog
/// with no `records` lends an empty list, and so does a `records` object or text: iteration over
/// those yields keys and code points, which [`unlisted`] counts and which hold no member.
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

/// `malformed` returns the refusal of `record`, the item at `index` of a catalog's `records`, where
/// [`check_shape`] fails it under the lanes of `fuzz`: the code [`MALFORMED`], the sentence of the
/// failed rule as the reason, and as the record its `id`, null for an object without one, or
/// `index` for an item that is no object. It returns `None` for a record the rule admits.
pub(super) fn malformed(index: usize, record: &Value, fuzz: &[Text]) -> Option<Refusal> {
    let problem = check_shape(record, fuzz)?;
    let named = match record {
        Value::Object(record) => record.get("id").cloned().unwrap_or(Value::Null),
        _ => Value::Integer(Integer::from(index)),
    };
    Some(Refusal {
        code: MALFORMED,
        record: named,
        reason: problem.into(),
    })
}

/// `unlisted` is the count of items iteration over a `records` object or text yields: the
/// object's keys or the text's code points. It is 0 for every other catalog.
#[cfg(any(test, target_os = "linux"))]
pub(super) fn unlisted(catalog: &Value) -> usize {
    match catalog {
        Value::Object(catalog) => match catalog.get("records") {
            Some(Value::Object(records)) => records.len(),
            Some(Value::String(records)) => records.len(),
            _ => 0,
        },
        _ => 0,
    }
}

#[cfg(test)]
mod tests {
    use super::{records_of, unlisted};
    use crate::json;

    /// The judgments that read each record's members pass over a key and a code point, so a
    /// `records` object or text lends them no item, whatever its size, and counts its keys or
    /// code points for the admission's refusals.
    #[test]
    fn a_records_object_or_text_lends_no_record() {
        for records in [r#"{"x": 1, "y": 2}"#, r#""two code points: é𝄞""#] {
            let catalog = json::parse(&format!(r#"{{"records": {records}}}"#)).unwrap();
            let lent = records_of(&catalog).unwrap();
            assert!(lent.is_empty(), "{records}: {} items", lent.len());
            assert_eq!(
                unlisted(&catalog),
                if records.starts_with('{') { 2 } else { 19 }
            );
        }
    }
}
