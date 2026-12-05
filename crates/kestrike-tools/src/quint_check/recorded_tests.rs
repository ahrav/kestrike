//! A recorded document contains a top-level `recorded` object whose members name the commit, the blobs,
//! the interpreter, the Unicode version, the recorder's command and each model's SHA-256 the rows were
//! taken from. [`read`] refuses a document whose head lacks one of those members or names another blob than
//! its caller states.

use std::sync::LazyLock;

use super::Pairs;
use super::case::{Command, Expected, Fields};
use crate::json::{self, Object, Value};

pub(super) const SESSION_TEXT: &str = include_str!("session_recorded.json");
pub(super) const NAMES_TEXT: &str = include_str!("names_recorded.json");

pub(super) const SESSION_BLOBS: [(&str, &str); 4] = [
    ("quint/check.py", "f12da7c2e3ad7d480e42a776b8c4d31af8a4d52f"),
    (
        "quint/allowance_check.py",
        "dd9a3540d0bef8e49551de2fcd8eaf997df8cbd0",
    ),
    (
        "quint/creation_check.py",
        "80b1ce6fd22361cacf76cb06313262620ff9d3c9",
    ),
    (
        "quint/parked_check.py",
        "2e99ab978e186ff357621563a5a03cf0e8d15b7a",
    ),
];
pub(super) const NAMES_BLOBS: [(&str, &str); 1] =
    [("quint/check.py", "f12da7c2e3ad7d480e42a776b8c4d31af8a4d52f")];

const HEAD: [&str; 6] = [
    "commit",
    "blobs",
    "interpreter",
    "unicode",
    "command",
    "models",
];

pub(super) struct Recorded {
    pub head: Object,
    pub body: Object,
}

pub(super) fn read(text: &str, blobs: &[(&str, &str)]) -> Result<Recorded, String> {
    let Ok(Value::Object(body)) = json::parse_unique(text) else {
        return Err("the document is no JSON object with each key once".to_owned());
    };
    let Some(Value::Object(head)) = body.get("recorded") else {
        return Err("the document has no head `recorded`".to_owned());
    };
    if let Some(member) = HEAD.iter().find(|member| head.get(member).is_none()) {
        return Err(format!("the head lacks `{member}`"));
    }
    let Some(Value::Object(named)) = head.get("blobs") else {
        return Err("the head's `blobs` is no object".to_owned());
    };
    for &(path, blob) in blobs {
        match named.get(path) {
            Some(Value::String(found)) if *found == blob => {}
            other => return Err(format!("the head names {path} as {other:?}, not {blob}")),
        }
    }
    let head = head.clone();
    Ok(Recorded { head, body })
}

pub(super) static SESSION: LazyLock<Recorded> =
    LazyLock::new(|| read(SESSION_TEXT, &SESSION_BLOBS).expect("the session rows read"));
pub(super) static NAMES: LazyLock<Recorded> =
    LazyLock::new(|| read(NAMES_TEXT, &NAMES_BLOBS).expect("the recorded names read"));

pub(super) fn rows<'a>(recorded: &'a Recorded, member: &str) -> &'a [Value] {
    match recorded.body.get(member) {
        Some(Value::Array(rows)) => rows,
        other => panic!("the document holds the rows {member}, not {other:?}"),
    }
}

pub(super) fn text(value: &Value) -> String {
    match value {
        Value::String(text) => text.to_str().expect("a recorded text is UTF-8").to_owned(),
        other => panic!("{other:?} is no text"),
    }
}

pub(super) fn items(value: &Value) -> &[Value] {
    match value {
        Value::Array(items) => items,
        other => panic!("{other:?} is no list"),
    }
}

pub(super) fn texts(value: &Value) -> Vec<String> {
    items(value).iter().map(text).collect()
}

pub(super) fn pairs(value: &Value) -> Pairs {
    items(value)
        .iter()
        .map(|pair| match items(pair) {
            [name, value] => (text(name), text(value)),
            other => panic!("{other:?} is no pair"),
        })
        .collect()
}

fn optional<T>(value: &Value, read: impl Fn(&Value) -> T) -> Option<T> {
    (*value != Value::Null).then(|| read(value))
}

fn count(value: &Value) -> usize {
    match value {
        Value::Integer(count) => count.to_string().parse().expect("a count fits usize"),
        other => panic!("{other:?} is no count"),
    }
}
fn command(value: &Value) -> Command {
    match text(value).as_str() {
        "typecheck" => Command::Typecheck,
        "replay" => Command::Replay,
        "simulate" => Command::Simulate,
        "tlc" => Command::Tlc,
        other => panic!("{other} is no command"),
    }
}

fn expected(value: &Value) -> Expected {
    match text(value).as_str() {
        "ok" => Expected::Ok,
        "violation" => Expected::Violation,
        other => panic!("{other} is no outcome"),
    }
}

/// `row` reads the sixteen fields of one case row, in the record's order.
pub(super) fn row(value: &Value) -> Fields {
    let [
        name,
        given,
        settings,
        invariant,
        temporal,
        extra,
        outcome,
        lasso,
        family,
        recipe,
        mutations,
        step,
        trace,
        depth,
        after,
        deadline,
    ] = items(value)
    else {
        panic!("{value:?} holds other than sixteen fields");
    };
    Fields {
        name: text(name),
        command: command(given),
        settings: pairs(settings),
        invariant: optional(invariant, text),
        temporal: optional(temporal, text),
        extra: text(extra),
        expected: expected(outcome),
        lasso: *lasso == Value::Bool(true),
        family: text(family),
        recipe: texts(recipe),
        mutations: pairs(mutations),
        step: optional(step, text),
        trace: optional(trace, count),
        depth: optional(depth, count),
        after: optional(after, count),
        deadline: optional(deadline, |value| count(value) as u64),
    }
}

/// `made` reads the fields a refusal row names, each absent field at its default.
pub(super) fn made(value: &Value) -> Fields {
    let Value::Object(given) = value else {
        panic!("{value:?} is no object of fields");
    };
    let mut fields = Fields::default();
    for (key, value) in given.iter() {
        match key.to_str().expect("a field name is UTF-8") {
            "name" => fields.name = text(value),
            "command" => fields.command = command(value),
            "settings" => fields.settings = pairs(value),
            "invariant" => fields.invariant = Some(text(value)),
            "temporal" => fields.temporal = Some(text(value)),
            "extra" => fields.extra = text(value),
            "expected" => fields.expected = expected(value),
            "lasso" => fields.lasso = *value == Value::Bool(true),
            "family" => fields.family = text(value),
            "recipe" => fields.recipe = texts(value),
            "mutations" => fields.mutations = pairs(value),
            "step" => fields.step = Some(text(value)),
            "trace" => fields.trace = Some(count(value)),
            "depth" => fields.depth = Some(count(value)),
            "after" => fields.after = Some(count(value)),
            "deadline" => fields.deadline = Some(count(value) as u64),
            other => panic!("{other} is no field"),
        }
    }
    fields
}

pub(super) fn refusal(outcome: &Value) -> Option<String> {
    match outcome {
        Value::Object(object) => object.get("refused").map(text),
        _ => None,
    }
}

/// `refusals` gives the input and the outcome of each row of `kind`, by label.
pub(super) fn refusals(kind: &str) -> Vec<(String, &'static Value, &'static Value)> {
    rows(&SESSION, "refusals")
        .iter()
        .filter_map(|row| match items(row) {
            [given, label, input, outcome] if text(given) == kind => {
                Some((text(label), input, outcome))
            }
            _ => None,
        })
        .collect()
}

#[test]
fn a_document_whose_head_lacks_a_member_or_names_another_blob_is_refused() {
    assert!(read(SESSION_TEXT, &SESSION_BLOBS).is_ok());
    assert!(read(NAMES_TEXT, &NAMES_BLOBS).is_ok());
    for member in HEAD {
        let lacking = SESSION_TEXT.replacen(&format!("\"{member}\":"), "\"elsewhere\":", 1);
        assert_eq!(
            read(&lacking, &SESSION_BLOBS).err(),
            Some(format!("the head lacks `{member}`")),
        );
    }
    let other = [("quint/check.py", "0000000000000000000000000000000000000000")];
    assert!(read(SESSION_TEXT, &other).is_err());
    assert!(read(NAMES_TEXT, &[("quint/session.qnt", SESSION_BLOBS[0].1)]).is_err());
    assert!(read("[]", &[]).is_err());
}

#[test]
fn the_heads_name_the_interpreter_and_no_path_of_the_host() {
    for recorded in [&*SESSION, &*NAMES] {
        assert_eq!(
            recorded.head.get("interpreter").map(text).as_deref(),
            Some("3.9.25")
        );
        assert_eq!(
            recorded.head.get("unicode").map(text).as_deref(),
            Some("13.0.0")
        );
    }
    for document in [SESSION_TEXT, NAMES_TEXT] {
        for host in ["/home/", "/data/", "/tmp/", "/Users/"] {
            assert!(!document.contains(host), "{host}");
        }
    }
}

#[test]
fn a_row_reads_its_sixteen_fields_and_a_changed_row_reads_other_fields() {
    let rows = rows(&SESSION, "cases");
    let fields = row(&rows[0]);
    assert_eq!(fields.name, "typecheck");
    assert_eq!(fields.command, Command::Typecheck);
    let mut changed = items(&rows[0]).to_vec();
    changed[1] = Value::String("replay".into());
    assert_eq!(row(&Value::Array(changed)).command, Command::Replay);
}
