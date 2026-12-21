//! The form of a step record: one JSON object in which no object repeats a key.
//!
//! [`read`] holds a record to its form and judges none of it. A root that is no object, a member
//! outside an evidence entry that is absent or of another JSON type than the form gives it, a
//! text that is empty, holds white space alone or holds a lone surrogate, and an integer outside
//! 0 to 2^64 - 1 leave the record unread, and so does a member `step` with a number behind it
//! under another key than [`MARKED`]. The member under [`MARKED`] is the one that may be absent
//! from a record that reads: the checks refuse that record. What a readable record says is
//! judged by the checks, so [`read`] keeps a `result` as the word written, an evidence entry as
//! what keeps it from both forms, if anything does, and a signature member on a step ahead as
//! [`Taken::signed`]. Every
//! other member the form does not name is not read.

use crate::json::{self, Object, StrictError, Value};
use crate::text::is_space;

/// The key of the marked step's member. The key is a name and no number: the record's other
/// reader, outside this repository, reads the member under it, so it stays the same whatever
/// number the marked step carries.
pub const MARKED: &str = "step11";

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Record {
    /// The member `runbook`: the runbook as the record's writer read it.
    pub path: String,
    pub revision: u64,
    pub marked_step: u64,
    /// The member `steps`: the steps ahead of the marked step as they were taken.
    pub steps: Vec<Taken>,
    /// The member under [`MARKED`]. A record without it reads, and the checks refuse it in both
    /// modes.
    pub marked: Option<Marked>,
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Taken {
    pub step: u64,
    pub title: String,
    /// Whether the step's Precondition held for the change.
    pub holds: bool,
    pub result: String,
    /// For each evidence entry in order, `None` where it has one of the two forms, and
    /// otherwise the clause [`unformed`] gives for what keeps it from both.
    pub evidence: Vec<Option<String>>,
    /// Whether the member holds the key `signed_by`, whatever its value.
    pub signed: bool,
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Marked {
    pub step: u64,
    pub handed_to: Vec<String>,
    pub signed_by: Vec<String>,
}

/// `filled` is the text of `value` where it is a text that holds more than white space, by the
/// crate's rule of white space ([`is_space`]).
fn filled(value: Option<&Value>) -> Option<&str> {
    let blank = |text: &&str| text.chars().all(|code| is_space(u32::from(code)));
    match value {
        Some(Value::String(text)) => text.to_str().filter(|text| !blank(text)),
        _ => None,
    }
}

/// `ranged` is the integer of `value` where it is one from 0 to 2^64 - 1.
fn ranged(value: Option<&Value>) -> Option<u64> {
    match value {
        Some(Value::Integer(number)) => number.to_string().parse().ok(),
        _ => None,
    }
}

/// `stands` says what stands in the place of a member that has no reading, for the end of a
/// refusal's sentence: that the member is absent, or the JSON type of what it holds.
fn stands(value: Option<&Value>) -> &'static str {
    match value {
        None => "it is absent",
        Some(Value::Null) => "it is null",
        Some(Value::Bool(_)) => "it is true or false",
        Some(Value::Integer(_) | Value::Float(_)) => "it is a number",
        Some(Value::String(_)) => "it is a text",
        Some(Value::Array(_)) => "it is a list",
        Some(Value::Object(_)) => "it is an object",
    }
}

/// `unfilled` is [`stands`] for a member that [`filled`] gives no text for: a text there is
/// blank or holds a lone surrogate.
fn unfilled(value: Option<&Value>) -> &'static str {
    match value {
        Some(Value::String(text)) if text.to_str().is_some() => "it is blank",
        Some(Value::String(_)) => "it holds a lone surrogate",
        other => stands(other),
    }
}

/// `unranged` is [`stands`] for a member that [`ranged`] gives no integer for: a number there
/// lies outside 0 to 2^64 - 1 or is no integer.
fn unranged(value: Option<&Value>) -> &'static str {
    match value {
        Some(Value::Integer(_)) => "it lies outside 0 to 2^64 - 1",
        Some(Value::Float(_)) => "it is no integer",
        other => stands(other),
    }
}

fn object<'v>(value: Option<&'v Value>, at: &str) -> Result<&'v Object, String> {
    match value {
        Some(Value::Object(object)) => Ok(object),
        other => Err(format!("{at} is no object: {}", stands(other))),
    }
}

fn string<'o>(object: &'o Object, at: &str, key: &str) -> Result<&'o str, String> {
    let value = object.get(key);
    filled(value).ok_or_else(|| format!("{at} holds no text `{key}`: {}", unfilled(value)))
}

fn number(object: &Object, at: &str, key: &str) -> Result<u64, String> {
    let value = object.get(key);
    let unread = || {
        format!(
            "{at} holds no number `{key}` from 0 up: {}",
            unranged(value)
        )
    };
    ranged(value).ok_or_else(unread)
}

fn list<'v>(object: &'v Object, at: &str, key: &str) -> Result<&'v [Value], String> {
    match object.get(key) {
        Some(Value::Array(items)) => Ok(items),
        other => Err(format!("{at} holds no list `{key}`: {}", stands(other))),
    }
}

fn texts(object: &Object, at: &str, key: &str) -> Result<Vec<String>, String> {
    list(object, at, key)?
        .iter()
        .map(|item| filled(Some(item)).map(str::to_owned))
        .collect::<Option<_>>()
        .ok_or_else(|| format!("the list `{key}` of {at} holds an item that is no text"))
}

/// `unformed` is `None` for an evidence entry of one of two forms, and otherwise a clause that
/// names the first member that keeps the entry from both, for the end of a refusal's sentence.
/// Each form is an object with a text `shows`: a counted exercise run holds `record` reading
/// `exercises.jsonl` beside `run`, a text or an integer from 0 to 2^64 - 1, and no `id`; a ruled
/// decision holds `record` reading `decisions.jsonl` beside `id`, a text, and no `run`. The
/// clause names `record` first, which says which of the two the entry is, then that form's own
/// member, then `shows`, and ends on what stands in the place of a member with no reading.
fn unformed(entry: &Value) -> Option<String> {
    let Value::Object(entry) = entry else {
        return Some(format!("it is no object: {}", stands(Some(entry))));
    };
    let (run, id, shows) = (entry.get("run"), entry.get("id"), entry.get("shows"));
    let cited = entry.get("record");
    let lacks = match filled(cited) {
        None => format!("it holds no text `record`: {}", unfilled(cited)),
        Some("exercises.jsonl") if id.is_some() => {
            "it cites `exercises.jsonl` and holds an `id`, which a ruled decision holds".to_owned()
        }
        // A run is a text or an integer, so what stands in its place is neither's reading.
        Some("exercises.jsonl") if filled(run).is_none() && ranged(run).is_none() => {
            let found = match run {
                Some(Value::String(_)) => unfilled(run),
                other => unranged(other),
            };
            format!(
                "it cites `exercises.jsonl` and holds no `run` that is a text or an integer from \
                 0 up: {found}"
            )
        }
        Some("decisions.jsonl") if run.is_some() => {
            "it cites `decisions.jsonl` and holds a `run`, which a counted exercise run holds"
                .to_owned()
        }
        Some("decisions.jsonl") if filled(id).is_none() => format!(
            "it cites `decisions.jsonl` and holds no text `id`: {}",
            unfilled(id)
        ),
        Some("exercises.jsonl" | "decisions.jsonl") if filled(shows).is_none() => {
            format!("it holds no text `shows`: {}", unfilled(shows))
        }
        Some("exercises.jsonl" | "decisions.jsonl") => return None,
        Some(other) => {
            format!("its `record` reads `{other}`, neither `exercises.jsonl` nor `decisions.jsonl`")
        }
    };
    Some(lacks)
}

/// `taken` reads the member at the place `index` of `steps`, counted from 0. A sentence on the
/// member names the step it names, where the member's `step` reads, ahead of that place: the
/// checks name a step by its number, and a place in the list is no step's number. The place
/// says its base, since an evidence entry is counted from 1.
fn taken(value: &Value, index: usize) -> Result<Taken, String> {
    let at = format!("item {index} of `steps`, counted from 0,");
    let step = object(Some(value), &at)?;
    let named = number(step, &at, "step")?;
    let at = &format!("the member of step {named} (item {index} of `steps`, counted from 0)");
    let place = format!("`precondition` of {at}");
    let precondition = object(step.get("precondition"), &place)?;
    let Some(Value::Bool(holds)) = precondition.get("holds") else {
        let found = stands(precondition.get("holds"));
        return Err(format!("{place} holds no true or false `holds`: {found}"));
    };
    string(precondition, &place, "reading")?;
    string(step, at, "taken_at")?;
    string(step, at, "prepared_by")?;
    Ok(Taken {
        step: named,
        title: string(step, at, "title")?.to_owned(),
        holds: *holds,
        result: string(step, at, "result")?.to_owned(),
        evidence: list(step, at, "evidence")?.iter().map(unformed).collect(),
        signed: step.get("signed_by").is_some(),
    })
}

/// `read` reads `text` as a step record.
///
/// # Errors
///
/// `read` returns one sentence for a text that is no JSON or whose JSON tree the reader has no
/// memory for, for an object that repeats a key, for a root that is no object, for a member
/// `step` with a number behind it under another key than [`MARKED`], and for the first member
/// outside an evidence entry that is absent (but for the one under [`MARKED`]), of another JSON
/// type than the form gives it, a text that is empty, of white space alone or with a lone
/// surrogate, or an integer outside 0 to 2^64 - 1. The tree's reservation is the one `read`
/// answers with an error: the copies it keeps of a record's texts, of a text the tool caps at
/// 16 MiB, are reserved as any `String` is, and a refused one ends the process.
pub fn read(text: &str) -> Result<Record, String> {
    let value = match json::try_parse_finite(text) {
        Ok(Ok(value)) => value,
        Ok(Err(StrictError::Repeated(key, _))) => {
            return Err(format!("an object repeats the key `{key}`"));
        }
        Ok(Err(error)) => return Err(format!("it is no JSON: {error}")),
        Err(unfit) => return Err(format!("it is not read: {unfit}")),
    };
    let record = object(Some(&value), "the record")?;
    // A marked step's member under its own number would stand unread beside a clean pass.
    let numbered = |key: &str| {
        let digits = key.strip_prefix("step").unwrap_or_default();
        key != MARKED && !digits.is_empty() && digits.bytes().all(|byte| byte.is_ascii_digit())
    };
    if let Some((key, _)) = record
        .iter()
        .find(|(key, _)| key.to_str().is_some_and(numbered))
    {
        return Err(format!(
            "the record holds the member `{key}`, and the marked step's member stands under \
             `{MARKED}` whatever the step's number"
        ));
    }
    let named = object(record.get("runbook"), "`runbook`")?;
    string(named, "`runbook`", "commit")?;
    let steps = list(record, "the record", "steps")?
        .iter()
        .enumerate()
        .map(|(index, step)| taken(step, index))
        .collect::<Result<_, _>>()?;
    let at = format!("`{MARKED}`");
    let marked = match record.get(MARKED) {
        None => None,
        Some(value) => {
            let marked = object(Some(value), &at)?;
            string(marked, &at, "record")?;
            string(marked, &at, "decides")?;
            Some(Marked {
                step: number(marked, &at, "step")?,
                handed_to: texts(marked, &at, "handed_to")?,
                signed_by: texts(marked, &at, "signed_by")?,
            })
        }
    };
    Ok(Record {
        path: string(named, "`runbook`", "path")?.to_owned(),
        revision: number(named, "`runbook`", "revision")?,
        marked_step: number(named, "`runbook`", "marked_step")?,
        steps,
        marked,
    })
}

#[cfg(test)]
#[path = "record_tests.rs"]
mod tests;
