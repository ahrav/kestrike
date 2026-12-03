//! The cases read `inputs_recorded.json`, whose rows judge the commit and script that its `recorded`
//! member names, using the context identified by `recorded.context_sha256`.

use std::borrow::Cow;
use std::collections::BTreeSet;
use std::path::Path;
use std::sync::LazyLock;

use super::record_support::{CONTEXT, CONTEXT_FILE, context, record};
use super::{Cited, Context};
use crate::hit_gate::test_support::top;
use crate::json::{self, Object, Value};
use crate::measurement_frame::COMMIT;
use crate::measurement_frame::edits_support::{apply, string};
use crate::measurement_frame::test_support::{items, members};
use crate::python;
use crate::text::Text;

pub(crate) const ROWS: &str = include_str!("inputs_recorded.json");

static DOCUMENT: LazyLock<Object> =
    LazyLock::new(|| admitted(ROWS, CONTEXT).unwrap_or_else(|why| panic!("{why}")));

fn hexadecimal(value: Option<&Value>) -> bool {
    matches!(value, Some(Value::String(found)) if COMMIT.fullmatch(found))
}

/// `admitted` returns the rows document when its `recorded` member names [`CONTEXT_FILE`] with the
/// SHA-256 of `context`'s bytes and, under `context_commit`, the commit that `context` records; a
/// commit, a script blob and a test blob of 40 lowercase hexadecimal digits; and nonempty strings
/// under `python`, `command` and `program`. If `rows` or `context` fails to parse as an object, the
/// error reports its parse result. Member validation stops at the first failing member and names
/// it in the error. The digest and commit comparisons establish consistency between the supplied
/// documents.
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
    for key in ["commit", "script", "test"] {
        if !hexadecimal(head.get(key)) {
            return Err(format!("the rows file names no {key}: {:?}", head.get(key)));
        }
    }
    let recorded = match json::parse_unique(context) {
        Ok(Value::Object(recorded)) => recorded,
        other => return Err(format!("the context is a JSON object, not {other:?}")),
    };
    let commit = match recorded.get("recorded") {
        Some(Value::Object(recorded)) => recorded.get("commit"),
        _ => None,
    };
    if !hexadecimal(commit) || head.get("context_commit") != commit {
        return Err(format!(
            "the rows file names another context_commit: {:?}",
            head.get("context_commit")
        ));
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
    into_object(record)
});

fn into_object(value: Value) -> Object {
    match value {
        Value::Object(object) => object,
        other => panic!("an object, not {other:?}"),
    }
}

pub(crate) fn passing_steps() -> &'static Object {
    members(passing_member("context"))
}

/// `passing_digests` maps each of the six members of the script's passing context to the SHA-256
/// of its `json.dumps` text.
pub(crate) fn passing_digests() -> &'static Object {
    members(passing_member("digests"))
}

static PASSING_CONTEXT: LazyLock<Context> = LazyLock::new(stepped_context);

/// `passing_context` returns the recorded context with each member's passing steps applied:
/// `files`, `acceptance`, `acceptance_cited`, `catalog`, `fis` and `gamedays`, and with `root` as
/// its root. It panics on a step member outside those six.
pub(crate) fn passing_context(root: &Path) -> Context {
    let mut ctx = PASSING_CONTEXT.clone();
    ctx.root = root.to_path_buf();
    ctx
}

fn stepped_context() -> Context {
    let mut ctx = context(top());
    for (name, steps) in passing_steps().iter() {
        match name.to_str() {
            Some("files") => apply_to_files(&mut ctx.files, steps),
            Some("acceptance") => apply(&mut ctx.acceptance, steps),
            Some("acceptance_cited") => apply_to_cited(&mut ctx.acceptance_cited, steps),
            Some("catalog") => {
                let mut catalog = Value::Object(std::mem::take(&mut ctx.catalog));
                apply(&mut catalog, steps);
                ctx.catalog = into_object(catalog);
            }
            Some("fis") => apply(&mut ctx.fis, steps),
            Some("gamedays") => {
                let mut gamedays = ctx.gamedays.take().unwrap_or(Value::Null);
                apply(&mut gamedays, steps);
                ctx.gamedays = (!matches!(gamedays, Value::Null)).then_some(gamedays);
            }
            _ => panic!("the passing context's steps name no member {name:?}"),
        }
    }
    ctx
}

fn apply_to_cited(cited: &mut Cited, steps: &Value) {
    let listed =
        |texts: &BTreeSet<Text>| Value::Array(texts.iter().cloned().map(Value::String).collect());
    let mut value = Object::new();
    value.insert("sources", listed(&cited.sources));
    value.insert("cited", listed(&cited.ids));
    let mut value = Value::Object(value);
    apply(&mut value, steps);
    let value = members(&value);
    assert_eq!(
        value.len(),
        2,
        "the cited index holds sources and cited alone"
    );
    let texts = |key: &str| runbook_ids(value.get(key).expect("the cited index keeps its members"));
    *cited = Cited {
        sources: texts("sources"),
        ids: texts("cited"),
    };
}

fn apply_to_files(files: &mut [(&'static str, Option<Vec<u8>>)], steps: &Value) {
    let mut texts = Object::new();
    for (key, data) in files.iter() {
        let data = data.as_ref().map_or(Value::Null, |data| {
            Value::String(Text::from(
                String::from_utf8(data.clone()).expect("a pinned file is UTF-8"),
            ))
        });
        texts.insert(*key, data);
    }
    let mut texts = Value::Object(texts);
    apply(&mut texts, steps);
    let texts = members(&texts);
    assert_eq!(
        texts.len(),
        files.len(),
        "the steps keep the pinned files' keys"
    );
    for (key, data) in files.iter_mut() {
        *data = match texts.get(key) {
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
}

/// `arranged` returns the `check_inputs` arguments in order: inputs, record, context, and runbook
/// ids. The context is the passing context under the checkout's top, borrowed where the row holds
/// no `fis` steps. Row steps update inputs, record, and `ctx.fis` when their keys are present. A
/// row's `runbook_ids` replace the passing ids as the argument alone, and the context keeps the
/// passing index.
pub(crate) fn arranged(row: &Value) -> (Value, Object, Cow<'static, Context>, BTreeSet<Text>) {
    let row = members(row);
    let mut inputs = passing_member("inputs").clone();
    if let Some(steps) = row.get("inputs") {
        apply(&mut inputs, steps);
    }
    let record = match row.get("record") {
        Some(steps) => {
            let mut record = Value::Object(RECORD.clone());
            apply(&mut record, steps);
            into_object(record)
        }
        None => RECORD.clone(),
    };
    let ctx = match row.get("fis") {
        Some(steps) => {
            let mut ctx = PASSING_CONTEXT.clone();
            apply(&mut ctx.fis, steps);
            Cow::Owned(ctx)
        }
        None => Cow::Borrowed(&*PASSING_CONTEXT),
    };
    let ids = row.get("runbook_ids").map_or_else(passing_ids, runbook_ids);
    (inputs, record, ctx, ids)
}

/// `accepted` panics if `row` lacks the `accepted` key. It returns `None` for null, and otherwise
/// applies the row's steps to the recorded acceptance evidence.
pub(crate) fn accepted(row: &Value) -> Option<Value> {
    match members(row).get("accepted") {
        Some(Value::Null) => None,
        Some(steps) => {
            let mut accepted = evidence()
                .get("acceptance")
                .expect("the evidence holds the acceptance evidence")
                .clone();
            apply(&mut accepted, steps);
            Some(accepted)
        }
        None => panic!("an acceptance row names its receipt"),
    }
}
