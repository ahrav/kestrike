//! One lane artifact is read for the aggregate in three steps: the walk that accepts a tree of
//! directories and regular files alone, the read of the saved `receipt.json`, and, for the
//! barrier lane, the judgment that derives the lane's receipt from its evidence. [`ingest`]
//! returns one JSON document, the form in which a bounded child hands the result to the
//! aggregating process, and [`Artifact::of`] reads that document there.

use std::path::Path;

use super::barrier::{Callers, Gap, barrier_judgment};
use super::evidence::named;
use super::fault::Fault;
use super::shapes::receipt_shape_gap;
use super::shared::{dict_of, read_json};
use crate::json::{Object, Text, Value};
use crate::text::text;
use crate::{hit_gate, ownership, python};

/// `refusal` is one refusal as a report writes it: its code, a null record and its reason.
pub(super) fn refusal(code: &str, reason: Value) -> Value {
    let mut row = Object::new();
    row.insert("code", Value::String(code.into()));
    row.insert("record", Value::Null);
    row.insert("reason", reason);
    Value::Object(row)
}

fn only(name: &str, value: Value) -> Value {
    let mut document = Object::new();
    document.insert(name, value);
    Value::Object(document)
}

fn judged(receipt: Value, refusals: Option<Vec<Gap>>) -> Value {
    let refusals = refusals.map_or(Value::Null, |refusals| {
        let rows = refusals
            .into_iter()
            .map(|(code, reason)| refusal(code, reason));
        Value::Array(rows.collect())
    });
    let mut document = Object::new();
    document.insert("receipt", receipt);
    document.insert("refusals", refusals);
    Value::Object(document)
}

/// `ingest` reads the lane artifact at `evidence` and returns one of three documents:
/// `{"refused": <reason>}` for an artifact left unread, `{"unread": true}` for one with no
/// receipt, and `{"receipt": <receipt>, "refusals": <refusals>}` otherwise, where the refusals
/// are null for a saved receipt that credit has yet to judge.
///
/// An artifact is refused where [`hit_gate::plain_tree`] refuses its tree and where its receipt
/// fails [`receipt_shape_gap`]. An artifact is the barrier lane's where its directory's name
/// opens with `evidence-barriers-` or its saved receipt names the job `barriers`. A barrier
/// artifact with a `report.json` takes the receipt and the refusals of [`barrier_judgment`] at
/// `revision`, with `unbound-input` more for a `receipt.json` that holds null; one with a saved
/// receipt and no `report.json` keeps the saved receipt under one `unbound-input`.
///
/// # Errors
///
/// `ingest` returns the crash of [`read_json`] for a `receipt.json` that is a regular file and
/// cannot be read, and the faults of [`barrier_judgment`].
pub fn ingest(
    top: &Path,
    evidence: &Path,
    revision: &Text,
    callers: &Callers<'_>,
) -> Result<Value, Fault> {
    let name = Text::from_os(evidence.file_name().unwrap_or_default());
    let refused = |reason: Text| only("refused", Value::String(reason));
    if let Err(unsafe_tree) = hit_gate::plain_tree(evidence, &text!("lane evidence ", name.repr()))
    {
        return Ok(refused(unsafe_tree.sentence().clone()));
    }
    let path = named(evidence, "receipt.json");
    let present = ownership::is_file(&path)?;
    let saved = if present {
        read_json(&path)?
    } else {
        Value::Null
    };
    let saved = Some(saved).filter(|saved| !matches!(saved, Value::Null));
    let names_barriers = saved.as_ref().is_some_and(|saved| {
        let job = dict_of(saved).get("job").cloned().unwrap_or(Value::Null);
        python::equal(&job, &Value::String("barriers".into()))
    });
    let barrier = name.starts_with(&Text::from("evidence-barriers-")) || names_barriers;
    if barrier && ownership::is_file(&named(evidence, "report.json"))? {
        let (receipt, mut refusals) =
            barrier_judgment(top, evidence, revision, saved.as_ref(), callers)?;
        if let Some(gap) = receipt_shape_gap(&receipt) {
            return Ok(refused(text!(
                "the receipt derived from the barrier lane's evidence: ",
                gap
            )));
        }
        if present && saved.is_none() {
            let reason = "the lane's receipt.json holds null";
            refusals.push(("unbound-input", Value::String(reason.into())));
        }
        return Ok(judged(receipt, Some(refusals)));
    }
    let Some(saved) = saved else {
        return Ok(only("unread", Value::Bool(true)));
    };
    if let Some(gap) = receipt_shape_gap(&saved) {
        return Ok(refused(Text::from(gap)));
    }
    if barrier {
        let reason = "the barrier lane's artifact holds no report.json to judge its scan from";
        let refusals = vec![("unbound-input", Value::String(reason.into()))];
        return Ok(judged(saved, Some(refusals)));
    }
    Ok(judged(saved, None))
}

/// What the aggregating process reads from the document of one artifact.
#[derive(Clone, Debug, PartialEq)]
pub enum Artifact {
    /// The artifact is left unread for this reason.
    Refused(Text),
    /// The artifact holds no receipt.
    Unread,
    /// The artifact's receipt, an object, and the codes of its refusals, or `None` for a
    /// receipt that credit has yet to judge.
    Receipt {
        receipt: Object,
        codes: Option<Vec<Text>>,
    },
}

/// `codes_of` returns the `code` of each refusal in `refusals`, a list of refusal objects.
pub(super) fn codes_of(refusals: &Value) -> Option<Vec<Text>> {
    let Value::Array(rows) = refusals else {
        return None;
    };
    rows.iter()
        .map(|row| match dict_of(row).get("code") {
            Some(Value::String(code)) => Some(code.clone()),
            _ => None,
        })
        .collect()
}

impl Artifact {
    /// `of` reads a document of [`ingest`]. A `refused` member decides ahead of `unread`, and
    /// `unread` ahead of the receipt. A document of any other shape, and a receipt that fails
    /// [`receipt_shape_gap`], is a refused artifact whose reason opens with `what`, so a receipt
    /// `of` returns holds a text `job`, a `ci` that is an object of texts and nulls where it
    /// has one, and a list of texts where it has `executed`.
    pub fn of(what: &Text, document: Value) -> Self {
        let unread = || Self::Refused(text!(what, " returned no artifact document"));
        let Value::Object(mut document) = document else {
            return unread();
        };
        if let Some(reason) = document.remove("refused") {
            return match reason {
                Value::String(reason) => Self::Refused(reason),
                _ => unread(),
            };
        }
        if document.get("unread").is_some() {
            return Self::Unread;
        }
        let Some(receipt) = document.remove("receipt") else {
            return unread();
        };
        if let Some(gap) = receipt_shape_gap(&receipt) {
            return Self::Refused(text!(what, " returned a receipt of no shape: ", gap));
        }
        let Value::Object(receipt) = receipt else {
            return unread();
        };
        let codes = match document.remove("refusals") {
            Some(Value::Null) => None,
            Some(refusals) => match codes_of(&refusals) {
                Some(codes) => Some(codes),
                None => return unread(),
            },
            None => return unread(),
        };
        Self::Receipt { receipt, codes }
    }
}

#[cfg(test)]
#[path = "ingest_tests.rs"]
mod tests;
