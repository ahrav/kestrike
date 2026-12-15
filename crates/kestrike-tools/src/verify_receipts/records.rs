//! The judgments of the catalog read its records through [`records_of`], so each fails for the same
//! catalog shapes: a catalog that is no object, and a `records` member that is null, a boolean or a
//! number. A judgment that refuses a record of another shape than the catalog's rule builds the
//! refusal through [`malformed`], so each names the record and words the rule the same way.

use super::fault::Fault;
#[cfg(any(test, target_os = "linux"))]
use super::report::Refusal;
#[cfg(any(test, target_os = "linux"))]
use super::shapes::check_shape;
use super::values::members;

use crate::json::Value;
#[cfg(any(test, target_os = "linux"))]
use crate::json::{Integer, Text};
use crate::python;

/// The code of the refusal of a record that [`check_shape`] fails.
#[cfg(any(test, target_os = "linux"))]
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
#[cfg(any(test, target_os = "linux"))]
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

/// `keyed` yields the refusals of the items [`unlisted`] counts, in index order. Each item is a
/// text, so the refusal names it by its index.
#[cfg(any(test, target_os = "linux"))]
pub(super) fn keyed(catalog: &Value, fuzz: &[Text]) -> impl Iterator<Item = Refusal> {
    let item = Value::String(Text::default());
    (0..unlisted(catalog)).filter_map(move |index| malformed(index, &item, fuzz))
}

#[cfg(test)]
mod tests {
    use super::{keyed, records_of, unlisted};
    use crate::json;

    /// [`records_of`] returns an empty sequence when `records` is an object or text. With empty
    /// `fuzz`, [`keyed`] yields one refusal per object key or text code point, in zero-based
    /// index order, and an empty sequence for an empty object, an empty text and a list.
    #[test]
    fn a_records_object_or_text_lends_no_record() {
        for records in [r#"{"x": 1, "y": 2}"#, r#""two code points: é𝄞""#] {
            let catalog = json::parse(&format!(r#"{{"records": {records}}}"#)).unwrap();
            let lent = records_of(&catalog).unwrap();
            assert!(lent.is_empty(), "{records}: {} items", lent.len());
            let items = if records.starts_with('{') { 2 } else { 19 };
            assert_eq!(unlisted(&catalog), items);
            let refused: Vec<String> = keyed(&catalog, &[])
                .map(|refusal| json::line(&refusal.record))
                .collect();
            let places: Vec<String> = (0..items).map(|place| place.to_string()).collect();
            assert_eq!(refused, places);
        }
        for records in ["{}", r#""""#, "[]"] {
            let catalog = json::parse(&format!(r#"{{"records": {records}}}"#)).unwrap();
            assert_eq!(keyed(&catalog, &[]).count(), 0, "{records}");
        }
    }
}
