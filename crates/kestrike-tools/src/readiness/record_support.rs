//! Each case uses the embedded readiness record and context to judge the commit those documents name.

use std::collections::BTreeSet;
use std::path::PathBuf;
use std::sync::LazyLock;

use super::{Cited, Context, PINS};
use crate::json::{self, Object, Value};
use crate::measurement_frame::edits_support::{apply, string};
use crate::measurement_frame::test_support::{items, members};
use crate::python;
use crate::text::Text;

pub(crate) const CONTEXT_FILE: &str = "context_recorded.json";
pub(crate) const CONTEXT: &str = include_str!("context_recorded.json");
pub(crate) const ROWS: &str = include_str!("record_recorded.json");

static RECORDED: LazyLock<Object> = LazyLock::new(|| {
    LazyLock::force(&ROWS_FILE);
    object(CONTEXT).unwrap_or_else(|why| panic!("{why}"))
});

static ROWS_FILE: LazyLock<Object> =
    LazyLock::new(|| admitted_rows(ROWS, CONTEXT).unwrap_or_else(|why| panic!("{why}")));

fn object(text: &str) -> Result<Object, String> {
    match json::parse_unique(text) {
        Ok(Value::Object(document)) => Ok(document),
        Ok(other) => Err(format!("a recorded document is an object, not {other:?}")),
        Err(why) => Err(format!(
            "a recorded document is JSON with distinct keys: {why:?}"
        )),
    }
}

fn head(document: &Object) -> Result<&Object, String> {
    match document.get("recorded") {
        Some(Value::Object(head)) => Ok(head),
        other => Err(format!(
            "a recorded document holds an object recorded, not {other:?}"
        )),
    }
}

fn text_of(value: Option<&Value>) -> Option<&str> {
    match value {
        Some(Value::String(text)) => text.to_str(),
        _ => None,
    }
}

/// `admitted_rows` returns the rows object when its `recorded` member names [`CONTEXT_FILE`], the
/// SHA-256 of the bytes of `context` and the commit that `context` records, a full lowercase
/// hexadecimal object name. A field mismatch yields an error naming the first mismatched field in that
/// order, and a document that fails to parse yields an error as well.
pub(crate) fn admitted_rows(rows: &str, context: &str) -> Result<Object, String> {
    let rows = object(rows)?;
    let named = head(&rows)?;
    let digest = python::hexdigest(context.as_bytes());
    for (key, expected) in [
        ("context", CONTEXT_FILE),
        ("context_sha256", digest.as_str()),
    ] {
        if text_of(named.get(key)) != Some(expected) {
            return Err(format!(
                "the rows file names another {key}: {:?}",
                named.get(key)
            ));
        }
    }
    let recorded = object(context)?;
    let commit = text_of(head(&recorded)?.get("commit"))
        .filter(|commit| {
            commit.len() == 40
                && commit
                    .bytes()
                    .all(|byte| byte.is_ascii_digit() || (b'a'..=b'f').contains(&byte))
        })
        .ok_or("the recorded context names no commit")?;
    if text_of(named.get("commit")) != Some(commit) {
        return Err(format!(
            "the rows file names another commit: {:?}",
            named.get("commit")
        ));
    }
    Ok(rows)
}

pub(crate) fn recorded() -> &'static Object {
    members(member("recorded"))
}

fn member(name: &str) -> &'static Value {
    RECORDED
        .get(name)
        .unwrap_or_else(|| panic!("the recorded context holds {name}"))
}

pub(crate) fn record() -> Object {
    members(member("record")).clone()
}

pub(crate) fn context(root: PathBuf) -> Context {
    built(member("context"), root)
}

pub(crate) fn packages() -> Object {
    members(member("packages")).clone()
}

pub(crate) fn runbook_ids() -> BTreeSet<Text> {
    texts(member("runbook_ids"))
}

pub(crate) fn alarms() -> Option<Object> {
    match member("alarms") {
        Value::Null => None,
        alarms => Some(members(alarms).clone()),
    }
}

pub(crate) fn vocabulary() -> &'static Object {
    members(member("vocabulary"))
}

pub(crate) fn rows() -> &'static [Value] {
    items(ROWS_FILE.get("rows").expect("the rows file holds its rows"))
}

pub(crate) fn edited(row: &Value, root: PathBuf) -> (Object, Context) {
    let [record, context] = edited_documents(row);
    (members(&record).clone(), built(&context, root))
}

pub(crate) fn edited_documents(row: &Value) -> [Value; 2] {
    let row = members(row);
    let mut record = Value::Object(record());
    if let Some(edits) = row.get("record") {
        apply(&mut record, edits);
    }
    let mut context = member("context").clone();
    if let Some(edits) = row.get("files") {
        let files = members(&context)
            .get("files")
            .expect("the context holds files");
        let mut wrapper = Object::new();
        wrapper.insert("files", files.clone());
        let mut wrapper = Value::Object(wrapper);
        apply(&mut wrapper, edits);
        let files = members(&wrapper)
            .get("files")
            .expect("the edits keep files");
        let Value::Object(context) = &mut context else {
            panic!("the context is an object");
        };
        context.insert("files", files.clone());
    }
    [record, context]
}

fn texts(value: &Value) -> BTreeSet<Text> {
    items(value).iter().map(string).cloned().collect()
}

fn built(context: &Value, root: PathBuf) -> Context {
    let context = members(context);
    let get = |name: &str| {
        context
            .get(name)
            .unwrap_or_else(|| panic!("the context holds {name}"))
    };
    let files = members(get("files"))
        .iter()
        .map(|(key, data)| {
            let (key, ..) = PINS
                .iter()
                .find(|(name, ..)| key == name)
                .unwrap_or_else(|| panic!("{key} is a key of the pins"));
            let data = match data {
                Value::Null => None,
                Value::String(text) => Some(
                    text.to_str()
                        .unwrap_or_else(|| panic!("the file {key} is UTF-8"))
                        .as_bytes()
                        .to_vec(),
                ),
                other => panic!("a file is a text or null, not {other:?}"),
            };
            (*key, data)
        })
        .collect();
    let cited = members(get("acceptance_cited"));
    Context {
        files,
        acceptance: get("acceptance").clone(),
        acceptance_cited: Cited {
            sources: texts(cited.get("sources").expect("the cited sources")),
            ids: texts(cited.get("cited").expect("the cited ids")),
        },
        catalog: members(get("catalog")).clone(),
        fis: get("fis").clone(),
        gamedays: match get("gamedays") {
            Value::Null => None,
            gamedays => Some(gamedays.clone()),
        },
        packages: None,
        root,
    }
}
