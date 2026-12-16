//! The forms by which a ledger entry names a record of the obligation catalog. A row names its
//! record in its `judge`, a lane-backed property in its `intent.ref`, and a held property's
//! `check` names the record with the commit its lane judged. [`record`] finds the named record in
//! a catalog.

use super::admit::CATALOG;
use super::fault::Fault;
use super::records::records_of;
use crate::classes::is_word;
use crate::json::{Object, Text, Value};

/// The form of a row's judge.
pub(super) const JUDGE_FORM: &str = "scripts/tool.sh verify-receipts row --ledger <ledger path> --row <row id> --job <lane> --record <record id>";
/// The count of a judge's words: the command's three, and each of four options with its value.
const JUDGE_WORDS: usize = 11;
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

/// `word` holds for a text that names one thing in one word: it holds a character and no white
/// space or control character.
fn word(word: &str) -> bool {
    !(word.is_empty() || word.contains(|c: char| c.is_whitespace() || c.is_control()))
}

/// `words` cuts `written` at each space into at most one word more than a judge holds, so a
/// text of many spaces costs the reader no more than a judge does.
pub(super) fn words(written: &str) -> Vec<&str> {
    written.splitn(JUDGE_WORDS + 1, ' ').collect()
}

/// `judge` reads the `judge` of `row` where it has [`JUDGE_FORM`], its words one space apart.
/// Each of the four it names is a [`word`] that the command's reader takes as a value: none
/// opens with `-`, which that reader takes as an option.
pub(super) fn judge(row: &Object) -> Option<Judge<'_>> {
    let [
        "scripts/tool.sh",
        "verify-receipts",
        "row",
        "--ledger",
        ledger,
        "--row",
        row,
        "--job",
        job,
        "--record",
        record,
    ] = words(text(row, "judge")?)[..]
    else {
        return None;
    };
    let value = |named: &&str| word(named) && !named.starts_with('-');
    let whole = [ledger, row, job, record].iter().all(value);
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

/// `linked` is the record id that the `intent.ref` of `property` names behind [`REF_FORM`]: one
/// [`word`], so that a refusal that names it is one line.
pub(super) fn linked(property: &Object) -> Option<&str> {
    let id = reference(property)?.to_str()?.strip_prefix(REF_FORM)?;
    word(id).then_some(id)
}

/// `names_catalog` holds where `named`, an `intent.ref` that [`linked`] does not read, holds the
/// catalog's path as a path of its own: no part of a longer path stands ahead of it but a `./`
/// that opens the path, and none of a longer name behind it, an extension among them. A text
/// that names another file whose path only holds the catalog's, a file of another directory or
/// of an address among them, is none of the rule's.
pub(super) fn names_catalog(named: &Text) -> bool {
    let held: Vec<u32> = named.code_points().collect();
    let path: Vec<u32> = CATALOG.chars().map(u32::from).collect();
    let joined = |code: Option<&u32>, marks: &str| {
        let read = code.and_then(|code| char::from_u32(*code));
        read.is_some_and(|c| c.is_alphanumeric() || marks.contains(c))
    };
    let stands = |at: usize| {
        let behind = at + path.len();
        let longer = joined(held.get(behind), "_-/")
            || (held.get(behind) == Some(&u32::from('.')) && joined(held.get(behind + 1), "_-"));
        let ahead = |back: usize| at.checked_sub(back).and_then(|before| held.get(before));
        let is = |back: usize, c: char| ahead(back) == Some(&u32::from(c));
        let opened = is(1, '/') && is(2, '.') && !joined(ahead(3), "._-/");
        held[at..].starts_with(&path) && !longer && (opened || !joined(ahead(1), "._-/"))
    };
    (0..held.len()).any(stands)
}

/// What a held property's `check` names: `<job>:<record id>@<commit>`.
#[derive(Debug, PartialEq, Eq)]
pub(super) struct Check<'a> {
    pub job: &'a str,
    pub record: &'a str,
    pub commit: &'a str,
}

/// `check` reads `value` where it is a text of the lane form: a job in the characters a
/// workflow's job name holds, a record id of one [`word`], and the commit in 40 lower-case
/// hexadecimal digits.
pub(super) fn check(value: Option<&Value>) -> Option<Check<'_>> {
    let Some(Value::String(written)) = value else {
        return None;
    };
    let (named, commit) = written.to_str()?.rsplit_once('@')?;
    let (job, record) = named.split_once(':')?;
    let whole = commit.len() == 40 && crate::git::is_object_id(commit);
    let lane = !job.is_empty() && job.chars().all(|c| is_word(c) || c == '-');
    (whole && lane && word(record)).then_some(Check {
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
