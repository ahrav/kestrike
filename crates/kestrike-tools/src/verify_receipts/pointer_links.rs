//! The forms by which a ledger entry names a record of the obligation catalog. A row names its
//! record in its `judge`, a lane-backed property in its `intent.ref`, and a held property's
//! `check` names the record with the commit its lane judged. [`record`] finds the named record in
//! a catalog.

use super::fault::Fault;
use super::records::records_of;
use crate::json::{Object, Text, Value};

/// The form of a row's judge.
pub(super) const JUDGE_FORM: &str = "scripts/tool.sh verify-receipts row --ledger <ledger path> --row <row id> --job <lane> --record <record id>";
/// The opening of an `intent.ref` that links a property to a record.
pub(super) const REF_FORM: &str = "verification/obligations.json, record ";
/// The two statuses a lane-backed property reads.
pub(super) const UNCHECKED: &str = "unchecked";
pub(super) const HELD_BOUNDED: &str = "held-bounded";
/// The members of a held property that its credit writes and its record file holds.
pub(super) const KEPT: [&str; 3] = ["status", "bounds", "check"];

/// `text` is the member `name` of `holder` where it is a text.
pub(super) fn text<'a>(holder: &'a Object, name: &str) -> Option<&'a str> {
    match holder.get(name) {
        Some(Value::String(text)) => text.to_str(),
        _ => None,
    }
}

/// `texts` lends the items of `value` where it is an array of texts.
pub(super) fn texts(value: Option<&Value>) -> Option<Vec<&str>> {
    let Some(Value::Array(items)) = value else {
        return None;
    };
    let texts = items.iter().map(|item| match item {
        Value::String(text) => text.to_str(),
        _ => None,
    });
    texts.collect()
}

/// What a row's judge names.
#[derive(Debug, PartialEq, Eq)]
pub(super) struct Judge<'a> {
    pub ledger: &'a str,
    pub row: &'a str,
    pub job: &'a str,
    pub record: &'a str,
}

/// `judge` reads the `judge` of `row` where it has [`JUDGE_FORM`], its words one space apart,
/// and each of the four it names holds a character and no white space or control character.
pub(super) fn judge(row: &Object) -> Option<Judge<'_>> {
    let written = text(row, "judge")?;
    let words: Vec<&str> = written.split(' ').collect();
    let [.., ledger, _, row, _, job, _, record] = words[..] else {
        return None;
    };
    let form = format!(
        "scripts/tool.sh verify-receipts row --ledger {ledger} --row {row} --job {job} --record {record}"
    );
    let word = |word: &&str| {
        !(word.is_empty() || word.contains(|c: char| c.is_whitespace() || c.is_control()))
    };
    let whole = written == form && [ledger, row, job, record].iter().all(word);
    whole.then_some(Judge {
        ledger,
        row,
        job,
        record,
    })
}

/// `reference` is the `intent.ref` of `property` where it is a text.
pub(super) fn reference(property: &Object) -> Option<&Text> {
    match property.get("intent") {
        Some(Value::Object(intent)) => match intent.get("ref") {
            Some(Value::String(named)) => Some(named),
            _ => None,
        },
        _ => None,
    }
}

/// `linked` is the record id that the `intent.ref` of `property` names behind [`REF_FORM`].
pub(super) fn linked(property: &Object) -> Option<&str> {
    let id = reference(property)?.to_str()?.strip_prefix(REF_FORM)?;
    (!id.is_empty()).then_some(id)
}

/// What a held property's `check` names: `<job>:<record id>@<commit>`.
#[derive(Debug, PartialEq, Eq)]
pub(super) struct Check<'a> {
    pub job: &'a str,
    pub record: &'a str,
    pub commit: &'a str,
}

/// `check` reads `value` where it is a text of the lane form, the commit in 40 lower-case
/// hexadecimal digits.
pub(super) fn check(value: Option<&Value>) -> Option<Check<'_>> {
    let Some(Value::String(written)) = value else {
        return None;
    };
    let (named, commit) = written.to_str()?.rsplit_once('@')?;
    let (job, record) = named.split_once(':')?;
    let whole = commit.len() == 40 && crate::git::is_object_id(commit);
    (whole && !job.is_empty() && !record.is_empty()).then_some(Check {
        job,
        record,
        commit,
    })
}

/// `record` returns the record of `catalog` whose `id` is `id`; a catalog that [`records_of`]
/// refuses is its fault.
pub(super) fn record<'a>(catalog: &'a Value, id: &str) -> Result<Option<&'a Value>, Fault> {
    let named = |record: &&Value| match record {
        Value::Object(record) => text(record, "id") == Some(id),
        _ => false,
    };
    Ok(records_of(catalog)?.iter().find(named))
}
