//! The form of a step record: one JSON object in which no object repeats a key.
//!
//! [`read`] holds a record to its form and judges none of it. A member that is absent, of another
//! JSON type than the form gives it, or an empty text leaves the record unread. What a readable
//! record says is judged by the checks, so [`read`] keeps a `result` as the word written, an
//! evidence entry as whether it has a form and a signature member on a step ahead as
//! [`Taken::signed`]. A member the form does not name is not read.

use crate::json::{self, Object, Value};

/// The key of the marked step's member. The key is a name and no number: it stays the same
/// whatever number the marked step carries.
pub const MARKED: &str = "step11";

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Record {
    /// The member `runbook`: the runbook as the record's writer read it.
    pub path: String,
    pub revision: u64,
    pub marked_step: u64,
    /// The member `steps`: the steps ahead of the marked step as they were taken.
    pub steps: Vec<Taken>,
    /// The member under [`MARKED`], absent from a record that has not reached it.
    pub marked: Option<Marked>,
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Taken {
    pub step: u64,
    pub title: String,
    /// Whether the step's Precondition held for the change.
    pub holds: bool,
    pub result: String,
    /// For each evidence entry in order, whether it has one of the two forms [`formed`] reads.
    pub evidence: Vec<bool>,
    /// Whether the member holds the key `signed_by`, whatever its value.
    pub signed: bool,
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Marked {
    pub step: u64,
    pub handed_to: Vec<String>,
    pub signed_by: Vec<String>,
}

/// `filled` is the text of `value` where it is a text that holds more than white space.
fn filled(value: Option<&Value>) -> Option<&str> {
    match value {
        Some(Value::String(text)) => text.to_str().filter(|text| !text.trim().is_empty()),
        _ => None,
    }
}

fn object<'v>(value: Option<&'v Value>, at: &str) -> Result<&'v Object, String> {
    match value {
        Some(Value::Object(object)) => Ok(object),
        _ => Err(format!("{at} is no object")),
    }
}

fn string(object: &Object, at: &str, key: &str) -> Result<String, String> {
    filled(object.get(key))
        .map(str::to_owned)
        .ok_or_else(|| format!("{at} holds no text `{key}`"))
}

fn number(object: &Object, at: &str, key: &str) -> Result<u64, String> {
    match object.get(key) {
        Some(Value::Integer(number)) => number.to_string().parse().ok(),
        _ => None,
    }
    .ok_or_else(|| format!("{at} holds no number `{key}` from 0 up"))
}

fn list<'v>(object: &'v Object, at: &str, key: &str) -> Result<&'v [Value], String> {
    match object.get(key) {
        Some(Value::Array(items)) => Ok(items),
        _ => Err(format!("{at} holds no list `{key}`")),
    }
}

fn texts(object: &Object, at: &str, key: &str) -> Result<Vec<String>, String> {
    list(object, at, key)?
        .iter()
        .map(|item| filled(Some(item)).map(str::to_owned))
        .collect::<Option<_>>()
        .ok_or_else(|| format!("the list `{key}` of {at} holds an item that is no text"))
}

/// `formed` holds for an evidence entry of one of two forms. Each is an object with a text
/// `shows`: a counted exercise run holds `record` reading `exercises.jsonl` beside `run`, a text
/// or an integer, and no `id`; a ruled decision holds `record` reading `decisions.jsonl` beside
/// `id`, a text, and no `run`.
fn formed(entry: &Value) -> bool {
    let Value::Object(entry) = entry else {
        return false;
    };
    let (run, id) = (entry.get("run"), entry.get("id"));
    let counted = filled(run).is_some() || matches!(run, Some(Value::Integer(_)));
    let cites = match filled(entry.get("record")) {
        Some("exercises.jsonl") => counted && id.is_none(),
        Some("decisions.jsonl") => filled(id).is_some() && run.is_none(),
        _ => false,
    };
    cites && filled(entry.get("shows")).is_some()
}

fn taken(value: &Value, at: &str) -> Result<Taken, String> {
    let step = object(Some(value), at)?;
    let place = format!("`precondition` of {at}");
    let precondition = object(step.get("precondition"), &place)?;
    let Some(Value::Bool(holds)) = precondition.get("holds") else {
        return Err(format!("{place} holds no true or false `holds`"));
    };
    string(precondition, &place, "reading")?;
    string(step, at, "taken_at")?;
    string(step, at, "prepared_by")?;
    Ok(Taken {
        step: number(step, at, "step")?,
        title: string(step, at, "title")?,
        holds: *holds,
        result: string(step, at, "result")?,
        evidence: list(step, at, "evidence")?.iter().map(formed).collect(),
        signed: step.get("signed_by").is_some(),
    })
}

/// `read` reads `text` as a step record.
///
/// # Errors
///
/// `read` returns one sentence for a text that is no JSON, for an object that repeats a key and
/// for the first member that is absent, of another JSON type than the form gives it, or an empty
/// text.
pub fn read(text: &str) -> Result<Record, String> {
    let value = json::parse_unique(text).map_err(|error| match error {
        json::UniqueError::Repeated(key, _) => format!("an object repeats the key `{key}`"),
        json::UniqueError::Syntax(error) => format!("it is no JSON: {error}"),
    })?;
    let record = object(Some(&value), "the record")?;
    let named = object(record.get("runbook"), "`runbook`")?;
    string(named, "`runbook`", "commit")?;
    let steps = list(record, "the record", "steps")?
        .iter()
        .enumerate()
        .map(|(index, step)| taken(step, &format!("item {index} of `steps`")))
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
        path: string(named, "`runbook`", "path")?,
        revision: number(named, "`runbook`", "revision")?,
        marked_step: number(named, "`runbook`", "marked_step")?,
        steps,
        marked,
    })
}

#[cfg(test)]
#[path = "record_tests.rs"]
mod tests;
