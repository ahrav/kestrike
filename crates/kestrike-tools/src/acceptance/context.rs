//! The acceptance context of the committed documents. [`context`] reads the manifest, the catalog,
//! the Quint manifest and the sizing worksheet once each and takes each one's digest from the bytes
//! of that one read; it parses the three documents from those bytes and returns the worksheet as the
//! bytes read.

use std::collections::HashSet;
use std::path::Path;

use super::{Context, ROWS, need};
use crate::hit_gate::{self, Form, ObligationIds, Refusal, parse, read_document, read_file};
use crate::json::{Object, Value};
use crate::measurement_frame::{self as mf, CLASSES, Sources};
use crate::python::{hexdigest, type_name};
use crate::recovery_packages::{self as rp, KINDS};
use crate::text::{Text, text};

/// The acceptance record's path below the checkout's top.
pub const RECORD: &str = "verification/measurement/acceptance.json";

const NAMES: [&str; CLASSES.len()] = {
    let mut names = [""; CLASSES.len()];
    let mut at = 0;
    while at < CLASSES.len() {
        names[at] = CLASSES[at].0;
        at += 1;
    }
    names
};

/// `context` reads the manifest at `manifest`, the catalog at `obligations`, the Quint manifest at
/// `quint`, the measurement records of the directory `records` and the sizing worksheet at `sizing`,
/// and returns the context with the revision log from `records`. The context's `open` holds the
/// items of [`hit_gate::check`], [`mf::check`] and [`rp::check`] in that order, each item once at
/// its first place.
///
/// The caller must supply a `sources` whose root is an absolute, resolved path, and names documents
/// the caller trusts. The caller must also meet the preconditions of [`mf::check`]. [`mf::check`]
/// can start Git's listing of the tracked files, Cargo, the lister and the Python command. Each
/// child runs under the limit of `sources`.
///
/// # Errors
///
/// `context` returns the first of these, in this order: a refusal of [`read_document`]; a refusal
/// of [`read_file`] under `catalog`, then under `Quint manifest`; a refusal of [`parse`] under
/// `catalog`; a fault for a catalog that is no object, holds no `records`, holds `records` that are
/// a number, a boolean or null, or holds a record that is no object or holds no `id`; a fault of
/// [`ObligationIds::of`]; `malformed catalog: a record id repeats`; a refusal of
/// [`hit_gate::check`], of [`mf::load`] and of [`read_file`] under `sizing worksheet`; a fault for
/// a manifest without `qualification`; a refusal of [`mf::check`] and of [`rp::check`]; a fault for
/// a record whose id is no text; and a refusal of [`parse`] under `Quint manifest`. Each refusal of
/// another function reaches the caller unchanged.
pub fn context(
    sources: &mut Sources,
    manifest: &Path,
    obligations: &Path,
    records: &Path,
    quint: &Path,
    sizing: &Path,
) -> Result<(Context, Value), Refusal> {
    let (document, manifest_sha256) = read_document(manifest, Form::Text)?;
    let catalog_data = read_file(obligations, Form::Text, &Text::from("catalog"), None)?;
    let quint_data = read_file(quint, Form::Path, &Text::from("Quint manifest"), None)?;
    let catalog = parse(&catalog_data, &Text::from("catalog"))?;
    let entries = entries(&catalog)?;
    let ids = entries
        .iter()
        .enumerate()
        .map(|(at, entry)| id(at, entry).cloned())
        .collect::<Result<Vec<_>, _>>()?;
    let set = ObligationIds::of(&ids)?;
    need(
        set.len() == ids.len(),
        || Text::from("a record id repeats"),
        "catalog",
    )?;
    let mut open = hit_gate::check(&document, &set)?;
    let (records, log) = mf::load(records)?;
    let sizing = read_file(sizing, Form::Path, &Text::from("sizing worksheet"), None)?;
    let qualification = qualification(&document)?;
    open.extend(mf::check(sources, &records, &log, qualification, None)?);
    open.extend(rp::check(&document)?);
    let catalog = by_id(catalog, &ids)?;
    let quint = parse(&quint_data, &Text::from("Quint manifest"))?;
    let context = Context {
        document,
        manifest_sha256,
        records,
        open: first_places(open),
        catalog,
        quint,
        catalog_sha256: hexdigest(&catalog_data),
        quint_sha256: hexdigest(&quint_data),
        sizing_sha256: hexdigest(&sizing),
        sizing,
        classes: &NAMES,
        rows: ROWS,
        kinds: &KINDS,
    };
    Ok((context, log))
}

/// A nonempty object or text under `records` iterates as texts, so its first entry faults as
/// record 0.
fn entries(catalog: &Value) -> Result<&[Value], Refusal> {
    let Value::Object(top) = catalog else {
        return Err(Refusal::fault(text!(
            "catalog is of type ",
            type_name(catalog),
            ", where an object with records is read"
        )));
    };
    let records = top
        .get("records")
        .ok_or_else(|| Refusal::fault(Text::from("catalog holds no records")))?;
    match records {
        Value::Array(items) => Ok(items),
        Value::Object(object) if object.is_empty() => Ok(&[]),
        Value::String(text) if text.is_empty() => Ok(&[]),
        Value::Object(_) | Value::String(_) => Err(Refusal::fault(Text::from(
            "catalog holds record 0 of type str, where an object with an id is read",
        ))),
        other => Err(Refusal::fault(text!(
            "catalog holds records of type ",
            type_name(other),
            ", which holds no items"
        ))),
    }
}

fn id(at: usize, entry: &Value) -> Result<&Value, Refusal> {
    let Value::Object(entry) = entry else {
        return Err(Refusal::fault(text!(
            "catalog holds record ",
            at,
            " of type ",
            type_name(entry),
            ", where an object with an id is read"
        )));
    };
    entry
        .get("id")
        .ok_or_else(|| Refusal::fault(text!("catalog holds record ", at, " without an id")))
}

fn by_id(catalog: Value, ids: &[Value]) -> Result<Object, Refusal> {
    let entries = match catalog {
        Value::Object(mut top) => match top.remove("records") {
            Some(Value::Array(items)) => items,
            _ => Vec::new(),
        },
        _ => Vec::new(),
    };
    let mut catalog = Object::new();
    for (at, (entry, id)) in entries.into_iter().zip(ids).enumerate() {
        match id {
            Value::String(key) => catalog.insert(key.clone(), entry),
            other => {
                return Err(Refusal::fault(text!(
                    "catalog holds record ",
                    at,
                    " whose id is of type ",
                    type_name(other),
                    ", where a text names the record"
                )));
            }
        }
    }
    Ok(catalog)
}

fn qualification(document: &Value) -> Result<&Value, Refusal> {
    match document {
        Value::Object(top) => top.get("qualification"),
        _ => None,
    }
    .ok_or_else(|| Refusal::fault(Text::from("the manifest holds no qualification")))
}

fn first_places(items: Vec<Text>) -> Vec<Text> {
    let mut seen = HashSet::new();
    items
        .into_iter()
        .filter(|item| seen.insert(item.clone()))
        .collect()
}

#[cfg(test)]
#[path = "context_tests.rs"]
mod tests;
