//! Each test recording is a JSON object whose first member `recorded` names the script the rows were
//! recorded from, the blob id of its bytes then, each other tracked file the rows read with its blob
//! id, the interpreter's release and the recorder's command; its second member `rows` holds each call
//! with its arguments and what it returned or raised. The reader accepts a document only when the
//! checkout contains the recorded bytes of the script and of each input.

use std::fs;
use std::path::{Component, Path};

use crate::json::{self, Object, Value};
use crate::red_green::tree::blob_id;

pub(super) const SCRIPT: &str = "tla/check.py";

const HEAD: [&str; 5] = ["script", "blob", "inputs", "python", "command"];

/// One recorded call: `result` holds the return value or the exception class and, when present, the
/// sentence the script composed for it.
#[derive(Debug)]
pub(super) struct Row {
    pub(super) function: String,
    pub(super) arguments: Vec<Value>,
    pub(super) result: Result<Value, Raised>,
}

#[derive(Debug, PartialEq, Eq)]
pub(super) struct Raised {
    pub(super) class: String,
    pub(super) sentence: Option<String>,
}

pub(super) fn rows(name: &str, text: &str) -> Vec<Row> {
    let top = Path::new(env!("CARGO_MANIFEST_DIR")).join("../..");
    read(name, text, &top).unwrap_or_else(|refusal| panic!("{refusal}"))
}

pub(super) fn read(name: &str, text: &str, top: &Path) -> Result<Vec<Row>, String> {
    let refuse = |reason: String| format!("the recorded document {name}: {reason}");
    let document = match json::parse_unique(text) {
        Ok(Value::Object(document)) => document,
        Ok(_) => return Err(refuse("the text is no JSON object".to_owned())),
        Err(error) => return Err(refuse(format!("the text is no JSON: {error}"))),
    };
    let members: Vec<&str> = document
        .iter()
        .map(|(key, _)| key.to_str().unwrap_or(""))
        .collect();
    if members != ["recorded", "rows"] {
        return Err(refuse(format!(
            "its members are {members:?}, not recorded and rows"
        )));
    }
    let head = object(document.get("recorded"))
        .ok_or_else(|| refuse("recorded is no object".to_owned()))?;
    let held: Vec<&str> = head
        .iter()
        .map(|(key, _)| key.to_str().unwrap_or(""))
        .collect();
    if held != HEAD {
        return Err(refuse(format!("recorded holds {held:?}, not {HEAD:?}")));
    }
    let script =
        string(head.get("script")).ok_or_else(|| refuse("script is no text".to_owned()))?;
    if script != SCRIPT {
        return Err(refuse(format!("the script {script} is not {SCRIPT}")));
    }
    for member in ["python", "command"] {
        string(head.get(member)).ok_or_else(|| refuse(format!("{member} is no text")))?;
    }
    let blob = string(head.get("blob")).ok_or_else(|| refuse("blob is no text".to_owned()))?;
    let mut tracked = vec![(script, blob)];
    let inputs =
        object(head.get("inputs")).ok_or_else(|| refuse("inputs is no object".to_owned()))?;
    for (path, id) in inputs.iter() {
        let path = path
            .to_str()
            .ok_or_else(|| refuse(format!("the input {path:?} is no UTF-8")))?;
        let id = string(Some(id))
            .ok_or_else(|| refuse(format!("the id of the input {path} is no text")))?;
        tracked.push((path, id));
    }
    for (path, recorded) in tracked {
        if !Path::new(path)
            .components()
            .all(|part| matches!(part, Component::Normal(_)))
        {
            return Err(refuse(format!(
                "the path {path} is no relative path under the top"
            )));
        }
        let bytes = fs::read(top.join(path)).map_err(|error| {
            refuse(format!(
                "{path} was recorded as {recorded}, and its read fails: {error}"
            ))
        })?;
        let found = blob_id::<sha1::Sha1>(&bytes);
        if found != recorded {
            return Err(refuse(format!(
                "{path} was recorded as {recorded}, and the tree holds {found}"
            )));
        }
    }
    let Some(Value::Array(listed)) = document.get("rows") else {
        return Err(refuse("rows is no array".to_owned()));
    };
    listed
        .iter()
        .enumerate()
        .map(|(at, row)| {
            self::row(row).ok_or_else(|| refuse(format!("row {at} is no row: {}", json::line(row))))
        })
        .collect()
}

fn object(value: Option<&Value>) -> Option<&Object> {
    match value {
        Some(Value::Object(object)) => Some(object),
        _ => None,
    }
}

fn string(value: Option<&Value>) -> Option<&str> {
    match value {
        Some(Value::String(text)) => text.to_str(),
        _ => None,
    }
}

/// A row holds `function` and `arguments`, then `returned`, or `raised` with an optional `sentence`.
fn row(value: &Value) -> Option<Row> {
    let row = object(Some(value))?;
    let keys: Vec<&str> = row
        .iter()
        .map(|(key, _)| key.to_str().unwrap_or(""))
        .collect();
    let function = string(row.get("function"))?.to_owned();
    let Some(Value::Array(arguments)) = row.get("arguments") else {
        return None;
    };
    let result = match keys[..] {
        ["function", "arguments", "returned"] => Ok(row.get("returned")?.clone()),
        ["function", "arguments", "raised"] => Err(Raised {
            class: string(row.get("raised"))?.to_owned(),
            sentence: None,
        }),
        ["function", "arguments", "raised", "sentence"] => Err(Raised {
            class: string(row.get("raised"))?.to_owned(),
            sentence: Some(string(row.get("sentence"))?.to_owned()),
        }),
        _ => return None,
    };
    Some(Row {
        function,
        arguments: arguments.clone(),
        result,
    })
}
