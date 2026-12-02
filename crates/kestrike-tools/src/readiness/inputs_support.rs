//! The cases read `inputs_recorded.json`, whose rows judge the commit and script that its `recorded`
//! member names, using the context identified by `recorded.context_sha256`.

use std::collections::BTreeSet;
use std::sync::LazyLock;

use super::Context;
use super::record_support::{CONTEXT, CONTEXT_FILE, context, record};
use crate::hit_gate::test_support::top;
use crate::json::{self, Object, Value};
use crate::measurement_frame::edits_support::{apply, string};
use crate::measurement_frame::test_support::{items, members};
use crate::python;
use crate::text::Text;

pub(crate) const ROWS: &str = include_str!("inputs_recorded.json");

static DOCUMENT: LazyLock<Object> =
    LazyLock::new(|| admitted(ROWS, CONTEXT).unwrap_or_else(|why| panic!("{why}")));

fn hexadecimal(value: Option<&Value>) -> bool {
    matches!(value, Some(Value::String(found)) if found.len() == 40
        && found.to_str().is_some_and(|found| found.bytes().all(|byte| byte.is_ascii_digit() || (b'a'..=b'f').contains(&byte))))
}

/// `admitted` returns the rows document when its `recorded` member names [`CONTEXT_FILE`] with the
/// SHA-256 of `context`'s bytes, a commit and a script blob of 40 lowercase hexadecimal digits, and
/// nonempty strings under `python`, `command` and `program`. If `rows` fails to parse as an
/// object, the error reports the parse result. Otherwise, the error names the first member that
/// fails validation.
pub(crate) fn admitted(rows: &str, context: &str) -> Result<Object, String> {
    let document = match json::parse_unique(rows) {
        Ok(Value::Object(document)) => document,
        other => return Err(format!("the rows file is a JSON object, not {other:?}")),
    };
    let Some(Value::Object(head)) = document.get("recorded") else {
        return Err("the rows file holds an object recorded".to_owned());
    };
    let digest = python::hexdigest(context.as_bytes());
    for (key, expected) in [
        ("context", CONTEXT_FILE),
        ("context_sha256", digest.as_str()),
    ] {
        if !matches!(head.get(key), Some(Value::String(found)) if *found == expected) {
            return Err(format!(
                "the rows file names another {key}: {:?}",
                head.get(key)
            ));
        }
    }
    for key in ["commit", "script"] {
        if !hexadecimal(head.get(key)) {
            return Err(format!("the rows file names no {key}: {:?}", head.get(key)));
        }
    }
    for key in ["python", "command", "program"] {
        if !matches!(head.get(key), Some(Value::String(found)) if !found.is_empty()) {
            return Err(format!("the rows file holds no {key}"));
        }
    }
    Ok(document)
}

fn member(name: &str) -> &'static Value {
    DOCUMENT
        .get(name)
        .unwrap_or_else(|| panic!("the rows file holds {name}"))
}

pub(crate) fn head() -> &'static Object {
    members(member("recorded"))
}

pub(crate) fn rows() -> &'static [Value] {
    items(member("rows"))
}

pub(crate) fn vocabulary() -> &'static Object {
    members(member("vocabulary"))
}

fn passing() -> &'static Object {
    members(member("passing"))
}

fn passing_member(name: &str) -> &'static Value {
    passing()
        .get(name)
        .unwrap_or_else(|| panic!("the passing arrangement holds {name}"))
}

pub(crate) fn runbook_ids(value: &Value) -> BTreeSet<Text> {
    items(value).iter().map(string).cloned().collect()
}

pub(crate) fn passing_ids() -> BTreeSet<Text> {
    runbook_ids(passing_member("runbook_ids"))
}

pub(crate) fn evidence() -> &'static Object {
    members(passing_member("evidence"))
}

static RECORD: LazyLock<Object> = LazyLock::new(|| {
    let mut record = Value::Object(record());
    apply(&mut record, passing_member("record"));
    members(&record).clone()
});

fn passing_context() -> Context {
    let mut ctx = context(top());
    let steps = members(passing_member("context"));
    let step = |name: &str| {
        steps
            .get(name)
            .unwrap_or_else(|| panic!("the passing context's steps hold {name}"))
    };
    let mut files = Object::new();
    for (key, data) in &ctx.files {
        let data = data.as_ref().map_or(Value::Null, |data| {
            Value::String(Text::from(
                String::from_utf8(data.clone()).expect("a pinned file is UTF-8"),
            ))
        });
        files.insert(*key, data);
    }
    let mut files = Value::Object(files);
    apply(&mut files, step("files"));
    let files = members(&files);
    for (key, data) in &mut ctx.files {
        *data = match files.get(key) {
            Some(Value::Null) => None,
            Some(Value::String(text)) => Some(
                text.to_str()
                    .expect("a pinned file is UTF-8")
                    .as_bytes()
                    .to_vec(),
            ),
            other => panic!("a pinned file is a text or null, not {other:?}"),
        };
    }
    apply(&mut ctx.acceptance, step("acceptance"));
    apply(&mut ctx.fis, step("fis"));
    let mut gamedays = ctx.gamedays.take().unwrap_or(Value::Null);
    apply(&mut gamedays, step("gamedays"));
    ctx.gamedays = (!matches!(gamedays, Value::Null)).then_some(gamedays);
    for name in ["acceptance_cited", "catalog"] {
        assert!(
            items(step(name)).is_empty(),
            "the passing context keeps {name} as recorded"
        );
    }
    ctx
}

/// The arguments of `check_inputs` for `row`: the passing inputs, record and context with the row's
/// steps applied, and the row's runbook ids or the passing ones.
pub(crate) fn arranged(row: &Value) -> (Value, Object, Context, BTreeSet<Text>) {
    let row = members(row);
    let mut inputs = passing_member("inputs").clone();
    if let Some(steps) = row.get("inputs") {
        apply(&mut inputs, steps);
    }
    let mut record = Value::Object(RECORD.clone());
    if let Some(steps) = row.get("record") {
        apply(&mut record, steps);
    }
    let mut ctx = passing_context();
    if let Some(steps) = row.get("fis") {
        apply(&mut ctx.fis, steps);
    }
    let ids = row.get("runbook_ids").map_or_else(passing_ids, runbook_ids);
    (inputs, members(&record).clone(), ctx, ids)
}

/// `accepted` panics if `row` lacks the `accepted` key. It returns `None` for null, and otherwise
/// applies the row's steps to the recorded evidence's acceptance receipt.
pub(crate) fn accepted(row: &Value) -> Option<Value> {
    match members(row).get("accepted") {
        Some(Value::Null) => None,
        Some(steps) => {
            let mut accepted = evidence()
                .get("acceptance")
                .expect("the evidence holds the acceptance receipt")
                .clone();
            apply(&mut accepted, steps);
            Some(accepted)
        }
        None => panic!("an acceptance row names its receipt"),
    }
}
