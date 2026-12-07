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

/// `check_shape` returns the sentence of the first rule `record` fails. `fuzz` names the lanes
/// whose records may name no test and no control.
pub fn check_shape(record: &Value, fuzz: &[Text]) -> Option<&'static str> {
    let Value::Object(record) = record else {
        return Some(NEEDS_FIELDS);
    };
    let fields: Option<Vec<&Value>> = FIELDS.iter().map(|name| record.get(name)).collect();
    let Some(&[id, property, transition, invariant, job, tests, controls, _]) = fields.as_deref()
    else {
        return Some(NEEDS_FIELDS);
    };
    let texts = [id, property, transition, invariant, job];
    if !texts
        .iter()
        .all(|value| matches!(value, Value::String(text) if !text.is_empty()))
    {
        return Some("id, property, transition, invariant and job need text");
    }
    let Value::Array(tests) = tests else {
        return Some("tests must be a list of names");
    };
    if !tests.iter().all(is_text) {
        return Some("tests must be a list of names");
    }
    let control = |value: &Value| {
        matches!(value, Value::Object(control)
            if control.get("test").is_some_and(is_text) && control.get("violation").is_some())
    };
    let Value::Array(controls) = controls else {
        return Some("controls must be a list of {test, violation}");
    };
    if !controls.iter().all(control) {
        return Some("controls must be a list of {test, violation}");
    }
    if record.get("module").is_some_and(|module| !is_text(module)) {
        return Some("module must be a name");
    }
    let Value::String(job) = job else {
        unreachable!("the text rule holds job to a string")
    };
    if tests.is_empty() && controls.is_empty() && !fuzz.contains(job) {
        return Some("needs a test or a control");
    }
    None
}

/// `receipt_shape_gap` returns the sentence of the first rule `receipt` fails.
pub fn receipt_shape_gap(receipt: &Value) -> Option<String> {
    let Value::Object(receipt) = receipt else {
        return Some(format!(
            "receipt.json holds {}, no JSON object",
            python::type_name(receipt)
        ));
    };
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
    let members = |field: &str| match receipt.get(field) {
        Some(Value::Object(members)) => members.iter().map(|(_, value)| value).collect(),
        _ => Vec::new(),
    };
    if let Some(Value::Array(names)) = receipt.get("executed")
        && !names.iter().all(is_text)
    {
        return Some("the receipt's executed names hold a value that is no string".into());
    }
    let ci = members("ci");
    if !ci
        .iter()
        .all(|value| matches!(value, Value::Null | Value::String(_)))
    {
        return Some("the receipt's ci holds a value that is no string or null".into());
    }
    if !members("host").iter().all(|value| is_text(value)) {
        return Some("the receipt's host holds a value that is no string".into());
    }
    if receipt.get("host").is_some() && ci.iter().any(|value| !matches!(value, Value::Null)) {
        return Some("the receipt names a host run beside a CI run, attempt or job".into());
    }
    None
}

/// `identity_gap` reports a host run when `receipt` contains `host`. Otherwise it reports the first
/// of the receipt's revision, run and attempt that is empty by Python's truth or whose text by
/// [`python::str_of`] differs from the text of `revision`, `run` or `attempt`.
///
/// # Errors
///
/// For a receipt without `host`, `identity_gap` returns a `Crash` naming the type of `ci` where
/// `ci` is true by Python's truth and no object.
pub fn identity_gap(
    receipt: &Object,
    revision: &Value,
    run: &Value,
    attempt: &Value,
) -> Result<Option<String>, Crash> {
    if receipt.get("host").is_some() {
        let host = dict_of(receipt.get("host").unwrap_or(&Value::Null));
        return Ok(Some(format!(
            "the receipt is of the host run {}; the aggregate credits a receipt of the workflow's run alone",
            python::repr(host.get("QUINT_HOST_RUN").unwrap_or(&Value::Null))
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
            revision,
        ),
        ("run", member("GITHUB_RUN_ID"), run),
        ("attempt", member("GITHUB_RUN_ATTEMPT"), attempt),
    ];
    Ok(recorded
        .into_iter()
        .find(|(_, value, wanted)| {
            !python::truthy(value) || python::str_of(value) != python::str_of(wanted)
        })
        .map(|(name, value, wanted)| {
            format!(
                "the receipt records {name} {}, not the expected {}",
                python::repr(value),
                python::repr(wanted)
            )
        }))
}
