//! One lane artifact is read for the aggregate in three steps: the walk that accepts a tree of
//! directories and regular files alone, the read of the saved `receipt.json`, and, for the
//! barrier lane, the judgment that derives the lane's receipt from its evidence. [`ingest`]
//! returns one JSON document, the form in which a bounded child hands the result to the
//! aggregating process, and [`Artifact::of`] reads that document there.
//!
//! The barrier lane's scan is judged only for an event that selects the lane. For every other
//! event a barrier artifact with a report stands as a receipt of the job `barriers` that claims
//! no execution, and a barrier artifact this read refuses carries a mark that names it as the
//! barrier lane's, so the aggregate reports it under that lane.

use std::collections::HashSet;
use std::fs;
use std::io;
use std::path::Path;

use super::barrier::{Callers, barrier_judgment, refused};
use super::credit::{Refused, reply_rows};
use super::evidence::named;
use super::fault::Fault;
use super::shapes::receipt_shape_gap;
use super::shared::{dict_of, read_json};
use crate::json::{Object, Text, Value};
use crate::text::text;
use crate::{hit_gate, ownership, python};

/// The barrier lane's job.
pub(super) const BARRIERS: &str = "barriers";

/// The opening of the name of a barrier lane's artifact.
pub(super) const BARRIER_ARTIFACT: &str = "evidence-barriers-";

/// How the aggregate asks for the read of one artifact.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct Reading {
    /// The event selects the barrier lane.
    pub selected: bool,
    /// The read judges the scan of a selected barrier lane. A read with `judge` false answers
    /// such an artifact with `{"scan": true}` and judges nothing.
    pub judge: bool,
}

impl Reading {
    /// `words` is the reading as the two words a child takes behind the revision.
    pub(super) fn words(self) -> [&'static str; 2] {
        [
            if self.selected {
                "selected"
            } else {
                "unselected"
            },
            if self.judge { "judge" } else { "classify" },
        ]
    }

    /// `of` reads the two words of [`Reading::words`], and returns `None` for any other word.
    pub(super) fn of(selected: &str, judge: &str) -> Option<Self> {
        let selected = match selected {
            "selected" => true,
            "unselected" => false,
            _ => return None,
        };
        let judge = match judge {
            "judge" => true,
            "classify" => false,
            _ => return None,
        };
        Some(Self { selected, judge })
    }
}

fn only(name: &str, value: Value) -> Value {
    let mut document = Object::new();
    document.insert(name, value);
    Value::Object(document)
}

/// `left_unread` is the document of an artifact left unread for `reason`. `barrier` marks the
/// artifact as the barrier lane's.
fn left_unread(reason: Text, barrier: bool) -> Value {
    let mut document = Object::new();
    document.insert("refused", Value::String(reason));
    if barrier {
        document.insert("barrier", Value::Bool(true));
    }
    Value::Object(document)
}

fn judged(receipt: Value, refusals: Option<Vec<Refused>>) -> Value {
    let refusals = refusals.map_or(Value::Null, |refusals| reply_rows(&refusals));
    let mut document = Object::new();
    document.insert("receipt", receipt);
    document.insert("refusals", refusals);
    Value::Object(document)
}

/// `regular` holds where `lstat` names a regular file at `path`, and is false for a path with
/// no entry.
fn regular(path: &Path) -> Result<bool, Fault> {
    match fs::symlink_metadata(path) {
        Ok(status) => Ok(status.file_type().is_file()),
        Err(error) if error.kind() == io::ErrorKind::NotFound => Ok(false),
        Err(error) => Err(Fault::system(path, &error)),
    }
}

/// `unjudged` is the receipt of a barrier artifact whose scan is not judged: the job
/// `barriers` with no module, under the run and attempt that `report`, the artifact's
/// `report.json`, records as `identity.ci`, or under an empty `ci` where it records none.
fn unjudged(report: &Value) -> Value {
    let report = dict_of(report);
    let identity = dict_of(report.get("identity").unwrap_or(&Value::Null));
    let ci = match identity.get("ci") {
        None | Some(Value::Null) => Value::Object(Object::new()),
        Some(ci) => ci.clone(),
    };
    let mut receipt = Object::new();
    receipt.insert("job", Value::String(BARRIERS.into()));
    receipt.insert("module", Value::Null);
    receipt.insert("ci", ci);
    Value::Object(receipt)
}

/// `ingest` reads the lane artifact at `evidence` and returns one of four documents:
/// `{"refused": <reason>}` for an artifact left unread, with `"barrier": true` where a rule
/// below refuses it under the mark; `{"unread": true}` for one with no receipt;
/// `{"scan": true}` for a selected barrier lane's scan that `reading` does not judge; and
/// `{"receipt": <receipt>, "refusals": <refusals>}` otherwise, where the refusals are null for
/// a receipt that credit has yet to judge.
///
/// An artifact is refused, under no mark, where [`hit_gate::plain_tree`] refuses its tree. An
/// artifact of another lane takes its saved receipt, unjudged, and is refused where that
/// receipt fails [`receipt_shape_gap`]. An artifact is the barrier lane's where its directory's
/// name opens with `evidence-barriers-` or its saved receipt names the job `barriers`. The
/// rules of a barrier artifact, the first that applies:
///
/// - Under a selected lane, an artifact whose `report.json` is a regular file by `lstat` is a
///   scan. A reading that judges gives it the receipt and the refusals of [`barrier_judgment`]
///   at `revision`, with `unbound-input` more for a `receipt.json` that holds null, and
///   refuses it under no mark where that receipt fails [`receipt_shape_gap`].
/// - Under an unselected lane, an artifact with a `report.json` takes the receipt of the job
///   `barriers` with no module and the report's `identity.ci`, unjudged, whatever its saved
///   receipt holds. It is refused under the mark where the report cannot be read and where
///   that receipt fails [`receipt_shape_gap`].
/// - Under an unselected lane, an artifact with no saved receipt is refused under the mark.
/// - An artifact with a saved receipt takes that receipt with its job set to `barriers` and
///   its module to null, under one `unbound-input`, and is refused under the mark where the
///   saved receipt fails [`receipt_shape_gap`].
///
/// # Errors
///
/// `ingest` returns the crash of [`read_json`] for a `receipt.json` that is a regular file and
/// cannot be read, and for an unselected barrier lane's `report.json` whose read found no room
/// ([`super::shared::Crash::found_no_room`]), which is no report that cannot be read; a system
/// fault where the `stat` of `receipt.json` or of `report.json` fails
/// with an error [`ownership::is_file`] returns or the `lstat` of `report.json` fails for
/// another reason than a missing entry, and the faults of [`barrier_judgment`].
pub fn ingest(
    top: &Path,
    evidence: &Path,
    revision: &Text,
    reading: Reading,
    callers: &Callers<'_>,
) -> Result<Value, Fault> {
    let name = Text::from_os(evidence.file_name().unwrap_or_default());
    if let Err(unsafe_tree) = hit_gate::plain_tree(evidence, &text!("lane evidence ", name.repr()))
    {
        return Ok(left_unread(unsafe_tree.sentence().clone(), false));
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
        python::equal(&job, &Value::String(BARRIERS.into()))
    });
    let barrier = name.starts_with(&Text::from(BARRIER_ARTIFACT)) || names_barriers;
    let report = named(evidence, "report.json");
    let reported = regular(&report)?;
    if barrier && reading.selected && reported {
        if !reading.judge {
            return Ok(only("scan", Value::Bool(true)));
        }
        let (receipt, mut refusals) =
            barrier_judgment(top, evidence, revision, saved.as_ref(), callers)?;
        if let Some(gap) = receipt_shape_gap(&receipt) {
            let reason = text!(
                "the receipt derived from the barrier lane's evidence: ",
                gap
            );
            return Ok(left_unread(reason, false));
        }
        if present && saved.is_none() {
            let reason = "the lane's receipt.json holds null";
            refusals.push(refused("unbound-input", Value::String(reason.into())));
        }
        return Ok(judged(receipt, Some(refusals)));
    }
    if barrier && !reading.selected && ownership::is_file(&report)? {
        let receipt = match read_json(&report) {
            Ok(report) => unjudged(&report),
            Err(crash) if crash.found_no_room() => return Err(crash.into()),
            Err(crash) => return Ok(left_unread(crash.sentence().clone(), true)),
        };
        return Ok(match receipt_shape_gap(&receipt) {
            Some(gap) => left_unread(Text::from(gap), true),
            None => judged(receipt, None),
        });
    }
    let Some(saved) = saved else {
        if barrier && !reading.selected {
            let reason = "the barrier lane's artifact holds no report.json and no receipt.json";
            return Ok(left_unread(Text::from(reason), true));
        }
        return Ok(only("unread", Value::Bool(true)));
    };
    if let Some(gap) = receipt_shape_gap(&saved) {
        return Ok(left_unread(Text::from(gap), barrier));
    }
    if barrier {
        let Value::Object(mut receipt) = saved else {
            unreachable!("`receipt_shape_gap` passes an object alone");
        };
        receipt.insert("job", Value::String(BARRIERS.into()));
        receipt.insert("module", Value::Null);
        let reason = "the barrier lane's artifact holds no report.json to judge its scan from";
        let refusals = vec![refused("unbound-input", Value::String(reason.into()))];
        return Ok(judged(Value::Object(receipt), Some(refusals)));
    }
    Ok(judged(saved, None))
}

/// What the aggregating process reads from the document of one artifact.
#[derive(Clone, Debug, PartialEq)]
pub enum Artifact {
    /// The artifact is a selected barrier lane's and holds a report; a read that judges gives
    /// its receipt.
    Scan,
    /// The artifact is left unread for `reason`. `barrier` holds where the read marked the
    /// artifact as the barrier lane's.
    Refused { reason: Text, barrier: bool },
    /// The artifact holds no receipt.
    Unread,
    /// The artifact's receipt, an object, and the codes of its refusals, or `None` for a
    /// receipt that credit has yet to judge.
    Receipt {
        receipt: Object,
        codes: Option<Vec<Text>>,
    },
}

/// `codes_of` returns the `code` of each row of `refusals`, or `None` where `refusals` is no
/// list, a row holds no text `code`, or two rows hold one code.
pub(super) fn codes_of(refusals: &Value) -> Option<Vec<Text>> {
    let Value::Array(rows) = refusals else {
        return None;
    };
    let mut seen: HashSet<&Text> = HashSet::new();
    let mut codes: Vec<Text> = Vec::new();
    for row in rows {
        let Value::Object(row) = row else {
            return None;
        };
        match row.get("code") {
            Some(Value::String(code)) if seen.insert(code) => codes.push(code.clone()),
            _ => return None,
        }
    }
    Some(codes)
}

impl Artifact {
    /// `unmarked` is an artifact left unread for `reason` under no mark.
    pub(super) fn unmarked(reason: Text) -> Self {
        Self::Refused {
            reason,
            barrier: false,
        }
    }

    /// `of` reads a document of [`ingest`]. A `scan` member decides ahead of `refused`,
    /// `refused` ahead of `unread`, and `unread` ahead of the receipt. A `scan` member and an
    /// `unread` member each count only where the member is true: where one of them decides and
    /// holds any other value, the document is refused as one of no shape and no later member
    /// is read. A document of any other shape, and a receipt that fails [`receipt_shape_gap`],
    /// is a refused artifact whose reason opens with `what`, so a receipt `of` returns holds a
    /// text `job`, a `ci` that is an object of texts and nulls where it has one, and a list of
    /// texts where it has `executed`.
    pub fn of(what: &Text, document: Value) -> Self {
        let unread = || Self::unmarked(text!(what, " returned no artifact document"));
        let Value::Object(mut document) = document else {
            return unread();
        };
        match document.get("scan") {
            Some(Value::Bool(true)) => return Self::Scan,
            Some(_) => return unread(),
            None => {}
        }
        if let Some(reason) = document.remove("refused") {
            let barrier = document.get("barrier").is_some_and(python::truthy);
            return match reason {
                Value::String(reason) => Self::Refused { reason, barrier },
                _ => unread(),
            };
        }
        match document.get("unread") {
            Some(Value::Bool(true)) => return Self::Unread,
            Some(_) => return unread(),
            None => {}
        }
        let Some(receipt) = document.remove("receipt") else {
            return unread();
        };
        if let Some(gap) = receipt_shape_gap(&receipt) {
            return Self::unmarked(text!(what, " returned a receipt of no shape: ", gap));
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
