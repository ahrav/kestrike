//! The reads of the two documents every command of the gate takes: the hardware manifest, checked whole by
//! the hardware lane's rules and named by the SHA-256 of the bytes read, and the set of the obligation
//! catalog's ids.

use std::path::Path;

use super::parse::{Decode, parse};
use super::read::{Form, read_file, spelled};
use super::refusal::Refusal;
use crate::hardware_lane::check_manifest;
use crate::json::Value;
use crate::python::{self, hexdigest, type_name};
use crate::text::{Text, text};

/// `read_document` reads the manifest at `path` once, parses those bytes, checks the document with
/// [`check_manifest`] and returns it with the hexadecimal SHA-256 of the same bytes. The path stands in
/// a read's refusal in `form`.
///
/// The caller must supply a trusted manifest. The reader holds the file's bytes, which
/// [`READ_LIMIT`](super::READ_LIMIT) bounds in size, and the document decoded from them. A refusal that
/// quotes a field uses memory proportional to the field's length. The check's set tests and iterations
/// read fields in place. The stack the parse uses is stated
/// on [`parse`].
///
/// # Errors
///
/// Each refusal of [`read_file`] under `manifest`; each refusal of [`parse`] under `manifest <path>`; the
/// check's refusal as a [`Refusal::refused`] with its sentence, and a check error that holds no sentence as
/// a [`Refusal::fault`].
pub fn read_document(path: &Path, form: Form) -> Result<(Value, String), Refusal> {
    read_document_using(path, form, parse)
}

pub(super) fn read_document_using(
    path: &Path,
    form: Form,
    decode: Decode,
) -> Result<(Value, String), Refusal> {
    read_document_with(path, form, decode, &|path, form| {
        read_file(path, form, &Text::from("manifest"), None)
    })
}

/// A load of a document's bytes from its path in a form.
type Load<'l> = &'l dyn Fn(&Path, Form) -> Result<Vec<u8>, Refusal>;

/// `read_document` over the bytes `load` gives for the path, called once.
fn read_document_with(
    path: &Path,
    form: Form,
    decode: Decode,
    load: Load<'_>,
) -> Result<(Value, String), Refusal> {
    let data = load(path, form)?;
    let what = text!("manifest ", spelled(path, form).as_ref());
    let document = decode(&data, &what)?;
    if let Err(error) = check_manifest(&document) {
        return Err(match error.sentence() {
            Some(sentence) => Refusal::refused(sentence.clone()),
            None => Refusal::fault(text!(what, " cannot be checked: ", error.to_string())),
        });
    }
    Ok((document, hexdigest(&data)))
}

/// `ObligationIds` is the set of a catalog's record ids. Two ids are one member where
/// [`python::same`] holds: `1`, `1.0` and `true` are one member, and so are two NaN.
/// Set equality ignores catalog order and compares by membership, so a caller compares two sets
/// through [`ObligationIds::contains`] in both directions. Building the set compares each id with the
/// members kept before it until one matches, and [`ObligationIds::contains`] compares the value with
/// each member until one matches, so the work for a catalog of `n` distinct ids grows as `n` squared; the
/// caller names a catalog it trusts.
#[derive(Clone, Debug)]
pub struct ObligationIds(Vec<Value>);

impl ObligationIds {
    /// `of` keeps the first id of each [`python::same`] equivalence class of `ids`, in the order of
    /// `ids`.
    ///
    /// # Errors
    ///
    /// `of` returns a [`Refusal::fault`] naming the zero-based position of the first array or object
    /// in `ids`.
    pub fn of(ids: &[Value]) -> Result<Self, Refusal> {
        let mut set = Self(Vec::new());
        for (at, id) in ids.iter().enumerate() {
            if matches!(id, Value::Array(_) | Value::Object(_)) {
                return Err(Refusal::fault(text!(
                    "obligation id ",
                    at,
                    " is of type ",
                    type_name(id),
                    ", which is no set member"
                )));
            }
            if !set.holds(id) {
                set.0.push(id.clone());
            }
        }
        Ok(set)
    }

    /// `contains` is whether `value` is a member.
    ///
    /// # Errors
    ///
    /// A [`Refusal::fault`] for an array or an object, which is no set member.
    pub fn contains(&self, value: &Value) -> Result<bool, Refusal> {
        if matches!(value, Value::Array(_) | Value::Object(_)) {
            return Err(Refusal::fault(text!(
                "a value of type ",
                type_name(value),
                " is looked up among the obligation ids"
            )));
        }
        Ok(self.holds(value))
    }

    fn holds(&self, value: &Value) -> bool {
        self.0.iter().any(|member| python::same(member, value))
    }

    pub fn len(&self) -> usize {
        self.0.len()
    }

    pub fn is_empty(&self) -> bool {
        self.0.is_empty()
    }

    /// The members, each the first id of its member that the catalog lists.
    pub fn iter(&self) -> impl Iterator<Item = &Value> {
        self.0.iter()
    }
}

/// `obligation_ids` reads the catalog at `path`, parses it and returns the set of the `id` of each record
/// of its `records`. `records` is iterated as Python iterates it, so an empty array, an empty object and
/// an empty string each give the empty set. The path stands in a read's refusal in `form`. The cost of
/// building the set is stated on [`ObligationIds`], and the stack the parse uses on [`parse`].
///
/// # Errors
///
/// Each refusal of [`read_file`] under `catalog` and of [`parse`] under `catalog <path>`; and a
/// [`Refusal::fault`] naming `catalog <path>` for a document that is no object, one without `records`, a
/// `records` that is a number, a boolean or null, a record that is no object, a record without `id`, and
/// an `id` that is an array or an object.
pub fn obligation_ids(path: &Path, form: Form) -> Result<ObligationIds, Refusal> {
    obligation_ids_using(path, form, parse)
}

pub(super) fn obligation_ids_using(
    path: &Path,
    form: Form,
    decode: Decode,
) -> Result<ObligationIds, Refusal> {
    let data = read_file(path, form, &Text::from("catalog"), None)?;
    let what = text!("catalog ", spelled(path, form).as_ref());
    let document = decode(&data, &what)?;
    let fault = |rest: Text| Refusal::fault(text!(what, rest));
    let Value::Object(top) = &document else {
        return Err(fault(text!(
            " is of type ",
            type_name(&document),
            ", where an object with records is read"
        )));
    };
    let records = top
        .get("records")
        .ok_or_else(|| fault(Text::from(" holds no records")))?;
    let records: &[Value] = match records {
        Value::Array(items) => items,
        Value::Object(object) if object.is_empty() => &[],
        Value::String(string) if string.as_bytes().is_empty() => &[],
        Value::Object(_) | Value::String(_) => {
            return Err(fault(Text::from(
                " holds record 0 of type str, where an object with an id is read",
            )));
        }
        other => {
            return Err(fault(text!(
                " holds records of type ",
                type_name(other),
                ", which holds no items"
            )));
        }
    };
    let mut ids = ObligationIds(Vec::new());
    for (at, record) in records.iter().enumerate() {
        let Value::Object(record) = record else {
            return Err(fault(text!(
                " holds record ",
                at,
                " of type ",
                type_name(record),
                ", where an object with an id is read"
            )));
        };
        let id = record
            .get("id")
            .ok_or_else(|| fault(text!(" holds record ", at, " without an id")))?;
        if matches!(id, Value::Array(_) | Value::Object(_)) {
            return Err(fault(text!(
                " holds record ",
                at,
                " whose id is of type ",
                type_name(id),
                ", which is no set member"
            )));
        }
        if !ids.holds(id) {
            ids.0.push(id.clone());
        }
    }
    Ok(ids)
}

#[cfg(test)]
#[path = "documents_tests.rs"]
mod tests;
