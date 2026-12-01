use std::sync::LazyLock;

use crate::json::{self, Object, Value};
use crate::python;

pub(crate) const DOCUMENTS_FILE: &str = "documents_recorded.json";
const DOCUMENTS: &str = include_str!("documents_recorded.json");

struct Recorded {
    head: Object,
    documents: Vec<(String, String)>,
}

static RECORDED: LazyLock<Recorded> =
    LazyLock::new(|| read(DOCUMENTS).unwrap_or_else(|why| panic!("{why}")));

fn read(text: &str) -> Result<Recorded, String> {
    let mut members = object(text)?.into_members();
    let head = match members.next() {
        Some((key, Value::Object(head))) if key.to_str() == Some("recorded") => head,
        _ => return Err("the documents file opens with an object recorded".to_owned()),
    };
    let documents = members
        .map(|(path, document)| match (path.to_str(), &document) {
            (Some(path), Value::String(document)) => document
                .to_str()
                .map(|document| (path.to_owned(), document.to_owned()))
                .ok_or_else(|| format!("the document {path} is text")),
            _ => Err(format!(
                "a document is a text under its path, not {document:?}"
            )),
        })
        .collect::<Result<_, _>>()?;
    Ok(Recorded { head, documents })
}

pub(crate) fn object(text: &str) -> Result<Object, String> {
    match json::parse_unique(text) {
        Ok(Value::Object(document)) => Ok(document),
        Ok(other) => Err(format!("a recorded file is an object, not {other:?}")),
        Err(why) => Err(format!(
            "a recorded file is JSON with distinct keys: {why:?}"
        )),
    }
}

pub(crate) fn text_of(value: Option<&Value>) -> Option<&str> {
    match value {
        Some(Value::String(text)) => text.to_str(),
        _ => None,
    }
}

/// The member `name` of the documents file's `recorded` object.
pub(crate) fn head(name: &str) -> &'static str {
    text_of(RECORDED.head.get(name))
        .unwrap_or_else(|| panic!("the documents file records a text {name}"))
}

/// Each recorded document's repository path and text, in the file's order.
pub(crate) fn documents() -> impl Iterator<Item = (&'static str, &'static str)> {
    RECORDED
        .documents
        .iter()
        .map(|(path, document)| (path.as_str(), document.as_str()))
}

/// # Panics
///
/// `document` panics when the documents file records no document at `path`.
pub(crate) fn document(path: &str) -> &'static str {
    documents()
        .find(|&(recorded, _)| recorded == path)
        .map(|(_, document)| document)
        .unwrap_or_else(|| panic!("the documents file records {path}"))
}

/// `admitted` returns `values` as an object when its `recorded` member names [`DOCUMENTS_FILE`], the
/// SHA-256 of that file's bytes, and the commit and the script blob that file records. The error names
/// the first of those members, in that order, that differs.
pub(crate) fn admitted(values: &str) -> Result<Object, String> {
    let values = object(values)?;
    let Some(Value::Object(named)) = values.get("recorded") else {
        return Err("a values file holds an object recorded".to_owned());
    };
    let digest = python::hexdigest(DOCUMENTS.as_bytes());
    for (key, expected) in [
        ("documents", DOCUMENTS_FILE),
        ("documents_sha256", digest.as_str()),
        ("commit", head("commit")),
        ("script", head("script")),
    ] {
        if text_of(named.get(key)) != Some(expected) {
            return Err(format!(
                "the values file names another {key}: {:?}",
                named.get(key)
            ));
        }
    }
    Ok(values)
}

pub(crate) struct Row<'v> {
    pub(crate) name: &'v str,
    pub(crate) used: &'v str,
    pub(crate) input: &'v str,
    pub(crate) pair: Option<&'v str>,
    pub(crate) result: &'v Value,
}

/// # Panics
///
/// `rows` panics when `values` holds no array `rows` of objects with a text `name`, `use` and `input`
/// and a `result`.
pub(crate) fn rows(values: &Object) -> Vec<Row<'_>> {
    let Some(Value::Array(rows)) = values.get("rows") else {
        panic!("the values file holds an array rows");
    };
    rows.iter()
        .map(|row| {
            let Value::Object(row) = row else {
                panic!("a row is an object, not {row:?}");
            };
            let field = |key| {
                text_of(row.get(key))
                    .unwrap_or_else(|| panic!("the row {row:?} holds a text {key}"))
            };
            Row {
                name: field("name"),
                used: field("use"),
                input: field("input"),
                pair: text_of(row.get("pair")),
                result: row
                    .get("result")
                    .unwrap_or_else(|| panic!("the row {row:?} holds a result")),
            }
        })
        .collect()
}

/// `one_apart` takes the common head and tail off `one` and `other`. It returns true when the rests
/// hold one character and at most one character, in either order, or when both rests are runs of one
/// repeated character each, of one length.
pub(crate) fn one_apart(one: &str, other: &str) -> bool {
    let (one, other): (Vec<char>, Vec<char>) = (one.chars().collect(), other.chars().collect());
    let head = one.iter().zip(&other).take_while(|(a, b)| a == b).count();
    let (one, other) = (&one[head..], &other[head..]);
    let tail = one
        .iter()
        .rev()
        .zip(other.iter().rev())
        .take_while(|(a, b)| a == b)
        .count();
    let (one, other) = (&one[..one.len() - tail], &other[..other.len() - tail]);
    let run = |part: &[char]| part.iter().all(|c| *c == part[0]);
    match (one.len(), other.len()) {
        (0, 0) => false,
        (0, 1) | (1, 0) | (1, 1) => true,
        (a, b) => a == b && run(one) && run(other),
    }
}

fn shown<'v>(used: &str, result: &'v Value) -> Vec<&'v Value> {
    match (used, result) {
        ("visible", Value::Array(lines)) => lines
            .iter()
            .map(|line| match line {
                Value::Array(pair) => &pair[0],
                other => other,
            })
            .collect(),
        _ => vec![result],
    }
}

/// The count of rows that name a pair.
///
/// # Panics
///
/// `pairs_hold` panics where a row names a pair that no row of its use holds, where [`one_apart`]
/// returns false for the two inputs, or where the two rows record one result.
pub(crate) fn pairs_hold(rows: &[Row<'_>]) -> usize {
    let mut paired = 0;
    for row in rows {
        let Some(pair) = row.pair else { continue };
        let other = rows
            .iter()
            .find(|other| other.name == pair && other.used == row.used)
            .unwrap_or_else(|| panic!("the row {:?} has its pair {pair:?}", row.name));
        assert!(
            one_apart(row.input, other.input),
            "{:?} and {:?} differ in one character",
            row.input,
            other.input
        );
        assert_ne!(
            shown(row.used, row.result),
            shown(row.used, other.result),
            "{:?} and {pair:?}",
            row.name
        );
        paired += 1;
    }
    paired
}
