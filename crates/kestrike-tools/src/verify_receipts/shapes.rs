//! The shape rules of a catalog record, of a saved receipt and of a lane receipt's identity. Each
//! rule returns the sentence of the first test the value fails, or `None` where it passes them all.

use super::shared::{Crash, dict_of};
use crate::json::{Object, Text, Value};
use crate::python;

const FIELDS: [&str; 8] = [
    "id",
    "property",
    "transition",
    "invariant",
    "job",
    "tests",
    "controls",
    "reference",
];

const NEEDS_FIELDS: &str = "needs the fields ['id', 'property', 'transition', 'invariant', 'job', 'tests', 'controls', 'reference']";

/// A record `id` may contain at most `ID_CHARS` characters.
pub const ID_CHARS: usize = 256;

const LONG_ID: &str = "id must hold at most 256 characters";

const RECEIPT_SHAPES: [(&str, &[&str]); 8] = [
    ("job", &["str"]),
    ("module", &["str", "NoneType"]),
    ("ci", &["dict"]),
    ("host", &["dict"]),
    ("completion", &["str"]),
    ("revision", &["str", "NoneType"]),
    ("executed", &["list"]),
    ("executions", &["int"]),
];

fn is_text(value: &Value) -> bool {
    matches!(value, Value::String(_))
}

fn nonempty_text(value: &Value) -> Option<&Text> {
    match value {
        Value::String(text) if !text.is_empty() => Some(text),
        _ => None,
    }
}

fn list_of(value: &Value, each: impl Fn(&Value) -> bool) -> Option<&[Value]> {
    match value {
        Value::Array(items) if items.iter().all(each) => Some(items),
        _ => None,
    }
}

/// `check_shape` returns the sentence of the first rule `record` fails. A record of a lane in
/// `fuzz` may hold empty `tests` and `controls` lists. An `id` holds at most [`ID_CHARS`] code
/// points, and the rule reads at most one code point past that count.
#[must_use]
pub fn check_shape(record: &Value, fuzz: &[Text]) -> Option<&'static str> {
    let Value::Object(record) = record else {
        return Some(NEEDS_FIELDS);
    };
    let [
        Some(id),
        Some(property),
        Some(transition),
        Some(invariant),
        Some(job),
        Some(tests),
        Some(controls),
        Some(_),
    ] = FIELDS.map(|name| record.get(name))
    else {
        return Some(NEEDS_FIELDS);
    };
    let [Some(id), Some(_), Some(_), Some(_), Some(job)] =
        [id, property, transition, invariant, job].map(nonempty_text)
    else {
        return Some("id, property, transition, invariant and job need text");
    };
    if id.code_points().nth(ID_CHARS).is_some() {
        return Some(LONG_ID);
    }
    let Some(tests) = list_of(tests, is_text) else {
        return Some("tests must be a list of names");
    };
    let control = |value: &Value| {
        matches!(value, Value::Object(control)
            if control.get("test").is_some_and(is_text) && control.get("violation").is_some())
    };
    let Some(controls) = list_of(controls, control) else {
        return Some("controls must be a list of {test, violation}");
    };
    if record.get("module").is_some_and(|module| !is_text(module)) {
        return Some("module must be a name");
    }
    if tests.is_empty() && controls.is_empty() && !fuzz.contains(job) {
        return Some("needs a test or a control");
    }
    None
}

/// `receipt_shape_gap` returns the sentence of the first rule `receipt` fails: that it is a JSON
/// object, and then the rules of [`receipt_object_gap`].
#[must_use]
pub fn receipt_shape_gap(receipt: &Value) -> Option<String> {
    let Value::Object(receipt) = receipt else {
        return Some(format!(
            "receipt.json holds {}, no JSON object",
            python::type_name(receipt)
        ));
    };
    receipt_object_gap(receipt)
}

/// `receipt_object_gap` returns the sentence of the first rule the saved receipt's members fail.
#[must_use]
pub fn receipt_object_gap(receipt: &Object) -> Option<String> {
    for (field, kinds) in RECEIPT_SHAPES {
        let Some(value) = receipt.get(field) else {
            continue;
        };
        let kind = python::type_name(value);
        if !kinds.contains(&kind) {
            return Some(format!(
                "the receipt's {field} is {kind}, not {}",
                kinds.join(" or ")
            ));
        }
    }
    if !receipt.get("job").is_some_and(python::truthy) {
        return Some("the receipt names no job".into());
    }
    if let Some(Value::Array(names)) = receipt.get("executed")
        && !names.iter().all(is_text)
    {
        return Some("the receipt's executed names hold a value that is no string".into());
    }
    let ci = dict_of(receipt.get("ci").unwrap_or(&Value::Null));
    if !ci
        .iter()
        .all(|(_, value)| matches!(value, Value::Null | Value::String(_)))
    {
        return Some("the receipt's ci holds a value that is no string or null".into());
    }
    let host = dict_of(receipt.get("host").unwrap_or(&Value::Null));
    if !host.iter().all(|(_, value)| is_text(value)) {
        return Some("the receipt's host holds a value that is no string".into());
    }
    if receipt.get("host").is_some() && ci.iter().any(|(_, value)| !matches!(value, Value::Null)) {
        return Some("the receipt names a host run beside a CI run, attempt or job".into());
    }
    None
}

#[derive(Clone, Copy, Debug)]
pub struct Expected<'a> {
    pub revision: &'a Value,
    pub run: &'a Value,
    pub attempt: &'a Value,
}

/// `identity_gap` reports a host run when `receipt` contains `host`. Otherwise it reports the first
/// of the receipt's revision, run and attempt that is empty by Python's truth or whose text by
/// Python's `str` differs from the text of the `expected` one: a string is its own text and any
/// other value is its [`python::repr_3_9`].
///
/// # Errors
///
/// For a receipt without `host`, `identity_gap` returns a `Crash` naming the type of `ci` where
/// `ci` is true by Python's truth and no object.
pub fn identity_gap(receipt: &Object, expected: Expected<'_>) -> Result<Option<String>, Crash> {
    if let Some(host) = receipt.get("host") {
        return Ok(Some(format!(
            "the receipt is of the host run {}; the aggregate credits a receipt of the workflow's run alone",
            python::repr_3_9(dict_of(host).get("QUINT_HOST_RUN").unwrap_or(&Value::Null))
        )));
    }
    let ci = match receipt.get("ci") {
        Some(Value::Object(ci)) => Some(ci),
        Some(value) if python::truthy(value) => {
            return Err(Crash::new(Text::from(format!(
                "the receipt's ci is {}, neither empty nor a JSON object",
                python::type_name(value)
            ))));
        }
        _ => None,
    };
    let member = |name: &str| ci.and_then(|ci| ci.get(name)).unwrap_or(&Value::Null);
    let recorded = [
        (
            "revision",
            receipt.get("revision").unwrap_or(&Value::Null),
            expected.revision,
        ),
        ("run", member("GITHUB_RUN_ID"), expected.run),
        ("attempt", member("GITHUB_RUN_ATTEMPT"), expected.attempt),
    ];
    let text_of = |value: &Value| match value {
        Value::String(text) => text.clone(),
        _ => Text::from(python::repr_3_9(value)),
    };
    Ok(recorded
        .into_iter()
        .find(|(_, value, wanted)| !python::truthy(value) || text_of(value) != text_of(wanted))
        .map(|(name, value, wanted)| {
            format!(
                "the receipt records {name} {}, not the expected {}",
                python::repr_3_9(value),
                python::repr_3_9(wanted)
            )
        }))
}
