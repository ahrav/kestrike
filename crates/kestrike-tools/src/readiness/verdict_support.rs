//! The cases read `verdict_recorded.json`, whose rows hold what the script's own functions and its
//! interpreter's calendar returned, over arguments written as steps over the passing record, graded
//! items and evidence. The rows file names the inputs file's rows and the context it builds on by
//! name and SHA-256, and [`admitted`] holds those names to the documents this crate includes.

use std::sync::LazyLock;

use super::inputs_support::{self, arranged, evidence, passing_context};
use super::record_support::{CONTEXT, CONTEXT_FILE};
use crate::hit_gate::test_support::top;
use crate::json::{self, Object, Value};
use crate::measurement_frame::edits_support::{apply, name, string};
use crate::measurement_frame::test_support::{items, members};
use crate::python;
use crate::text::Text;

pub(crate) const ROWS: &str = include_str!("verdict_recorded.json");

pub(crate) const INPUTS_FILE: &str = "inputs_recorded.json";

static DOCUMENT: LazyLock<Object> = LazyLock::new(|| {
    admitted(ROWS, inputs_support::ROWS, CONTEXT).unwrap_or_else(|why| panic!("{why}"))
});

fn object(text: &str, what: &str) -> Result<Object, String> {
    match json::parse_unique(text) {
        Ok(Value::Object(document)) => Ok(document),
        other => Err(format!("the {what} is a JSON object, not {other:?}")),
    }
}

fn head_of(document: &Object, what: &str) -> Result<Object, String> {
    match document.get("recorded") {
        Some(Value::Object(head)) => Ok(head.clone()),
        _ => Err(format!("the {what} holds an object recorded")),
    }
}

/// `admitted` returns the rows document when [`inputs_support::admitted`] admits `inputs` over
/// `context` and the `recorded` member of `rows` names [`INPUTS_FILE`] with the SHA-256 of `inputs`,
/// [`CONTEXT_FILE`] with the SHA-256 of `context`, and the commit, script blob, test blob, context
/// commit and `python` release of `inputs.recorded`. `inputs_commit` also matches
/// `inputs.recorded.commit`. `command` and `program` each hold a nonempty text. The error names the
/// first failed check.
pub(crate) fn admitted(rows: &str, inputs: &str, context: &str) -> Result<Object, String> {
    let document = object(rows, "rows file")?;
    let head = head_of(&document, "rows file")?;
    let from = inputs_support::admitted(inputs, context)
        .map_err(|why| format!("the inputs file's rows are refused: {why}"))?;
    let from = head_of(&from, "inputs file's rows")?;
    let text = |value: &str| Value::String(Text::from(value));
    let inputs_digest = python::hexdigest(inputs.as_bytes());
    let context_digest = python::hexdigest(context.as_bytes());
    let expected = [
        ("inputs", Some(text(INPUTS_FILE))),
        ("inputs_sha256", Some(text(&inputs_digest))),
        ("inputs_commit", from.get("commit").cloned()),
        ("commit", from.get("commit").cloned()),
        ("script", from.get("script").cloned()),
        ("test", from.get("test").cloned()),
        ("context", Some(text(CONTEXT_FILE))),
        ("context_sha256", Some(text(&context_digest))),
        ("context_commit", from.get("context_commit").cloned()),
        ("python", from.get("python").cloned()),
    ];
    for (key, value) in expected {
        if head.get(key) != value.as_ref() {
            return Err(format!(
                "the rows file names another {key}: {:?}",
                head.get(key)
            ));
        }
    }
    for key in ["command", "program"] {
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

pub(crate) fn rows() -> &'static [Value] {
    items(member("rows"))
}

pub(crate) fn judgments() -> &'static [Value] {
    items(member("judgments"))
}

pub(crate) fn vocabulary() -> &'static Object {
    members(member("vocabulary"))
}

pub(crate) fn january_firsts() -> &'static [Value] {
    items(member("january_firsts"))
}

fn passing(name: &str) -> &'static Object {
    members(
        members(member("passing"))
            .get(name)
            .unwrap_or_else(|| panic!("the passing members hold {name}")),
    )
}

pub(crate) fn passing_items() -> &'static Object {
    passing("items")
}

pub(crate) fn passing_cells() -> &'static Object {
    passing("cells")
}

static PASSING: LazyLock<(Value, Object)> = LazyLock::new(|| {
    let (inputs, record, _, _) = arranged(&Value::Object(Object::new()));
    (inputs, record)
});

/// `EVIDENCE` copies the inputs file's recorded evidence. When `EVIDENCE` copies `acceptance`, it
/// next inserts the passing context's acceptance record under `acceptance_record`.
static EVIDENCE: LazyLock<Object> = LazyLock::new(|| {
    let acceptance = passing_context(&top()).acceptance;
    let mut ev = Object::new();
    for (key, value) in evidence().iter() {
        ev.insert(key.clone(), value.clone());
        if *key == "acceptance" {
            ev.insert("acceptance_record", acceptance.clone());
        }
    }
    ev
});

pub(crate) fn passing_record() -> &'static Object {
    &PASSING.1
}

pub(crate) fn passing_evidence() -> &'static Object {
    &EVIDENCE
}

fn passing_input(key: &str) -> Text {
    string(
        members(&PASSING.0)
            .get(key)
            .expect("the passing inputs hold the key"),
    )
    .clone()
}

fn stepped(base: &Object, steps: Option<&Value>) -> Object {
    let mut value = Value::Object(base.clone());
    if let Some(steps) = steps {
        apply(&mut value, steps);
    }
    match value {
        Value::Object(object) => object,
        other => panic!("the steps give an object, not {other:?}"),
    }
}

pub(crate) struct Arguments {
    pub(crate) record: Object,
    pub(crate) items: Object,
    pub(crate) ev: Object,
    pub(crate) exceptions: Vec<Value>,
    pub(crate) revision: Text,
    pub(crate) today: Option<Text>,
}

fn named(rows: &'static [Value], name: &Text) -> &'static Object {
    rows.iter()
        .map(members)
        .find(|row| row.get("name").map(string) == Some(name))
        .unwrap_or_else(|| panic!("the rows file holds {name:?}"))
}

pub(crate) fn function(row: &Value) -> &str {
    string(
        members(row)
            .get("function")
            .expect("a row names its function"),
    )
    .to_str()
    .expect("a function's name is UTF-8")
}

/// A row that names a `judgment` takes its arguments from that judgment. Its `verdict` and
/// `valid_until` rows take as exceptions the value that the judgment's `register` row records.
pub(crate) fn arguments(value: &Value) -> Arguments {
    let row = members(value);
    let judgment = row.get("judgment");
    let source = match judgment {
        Some(judgment) => named(judgments(), string(judgment)),
        None => row,
    };
    let mut exceptions = source
        .get("exceptions")
        .map_or_else(Vec::new, |found| items(found).to_vec());
    if let Some(judgment) = judgment
        && matches!(function(value), "verdict" | "valid_until")
    {
        let registered = rows()
            .iter()
            .map(members)
            .find(|other| {
                other.get("judgment") == Some(judgment)
                    && other.get("function").map(string) == Some(&Text::from("register"))
            })
            .expect("a judgment records its register");
        let expected = members(registered.get("expected").expect("a row records its value"));
        exceptions = items(expected.get("value").expect("the register gives a value")).to_vec();
    }
    Arguments {
        record: stepped(passing_record(), source.get("record")),
        items: stepped(passing_items(), source.get("items")),
        ev: stepped(&EVIDENCE, source.get("ev")),
        exceptions,
        revision: source
            .get("revision")
            .map_or_else(|| passing_input("revision"), |found| string(found).clone()),
        today: match source.get("today") {
            Some(Value::Null) => None,
            Some(today) => Some(string(today).clone()),
            None => Some(passing_input("date")),
        },
    }
}

pub(crate) fn expected(row: &Value) -> Object {
    recorded_outcome(row).unwrap_or_else(|why| panic!("{why}"))
}

/// `recorded_outcome` returns the recorded outcome unchanged when it is one member `value` or one
/// nonempty text `fault`, and for a `class_cells` row of one array `steps` it applies `steps` to the
/// passing cells and returns the result under `value`.
///
/// # Errors
///
/// The error opens with the row's name and states the rule that refused: a row without `expected`,
/// an `expected` that is no object, a member that stands beside another, `steps` in a row of another
/// function or of another kind than an array, a `fault` that is no nonempty text, or an object that
/// holds none of the three members. Where an outcome breaks several rules, the error names the
/// first of `steps`, `fault` and `value` that the outcome holds, and states the member's place
/// beside another ahead of its kind.
///
/// # Panics
///
/// `recorded_outcome` panics if `row` is no object, if a refused row holds no text `name`, if a row
/// of one array `steps` holds no text `function`, or if the steps of a `class_cells` row are no
/// edits of the passing cells that leave an object.
pub(crate) fn recorded_outcome(row: &Value) -> Result<Object, String> {
    let refused = |rule: &str| Err(format!("{}: {rule}", name(row)));
    let Some(recorded) = members(row).get("expected") else {
        return refused("the row records no outcome under expected");
    };
    let shown = || json::text(recorded);
    let Value::Object(expected) = recorded else {
        return refused(&format!(
            "the recorded outcome is an object, not {}",
            shown()
        ));
    };
    let Some((key, held)) = ["steps", "fault", "value"]
        .into_iter()
        .find_map(|key| expected.get(key).map(|held| (key, held)))
    else {
        return refused(&format!(
            "the recorded outcome holds one of value, fault or steps, not {}",
            shown()
        ));
    };
    if expected.len() != 1 {
        return refused(&format!(
            "the member {key} of a recorded outcome stands alone, not in {}",
            shown()
        ));
    }
    match (key, held) {
        ("steps", Value::Array(_)) if function(row) == "class_cells" => {
            let mut value = Object::new();
            value.insert("value", Value::Object(stepped(passing_cells(), Some(held))));
            Ok(value)
        }
        ("steps", Value::Array(_)) => refused(&format!(
            "recorded steps stand in a row of class_cells, not of {}",
            function(row)
        )),
        ("steps", _) => refused(&format!("recorded steps are an array, not {}", shown())),
        ("fault", Value::String(class)) if !class.is_empty() => Ok(expected.clone()),
        ("fault", _) => refused(&format!(
            "a recorded fault is a nonempty text, not {}",
            shown()
        )),
        _ => Ok(expected.clone()),
    }
}
