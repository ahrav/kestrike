//! Each test recording is a JSON object whose first member `recorded` names the script the rows were
//! recorded from, the blob id of its bytes then, each other tracked file the rows read with its blob
//! id, the interpreter's release and the recorder's command; its second member `rows` holds each call
//! with its arguments and what it returned or raised. The reader accepts a document only when a read of
//! the script and of each input under the top gives the recorded blob id.

use std::fs;
use std::panic::{self, AssertUnwindSafe};
use std::path::{Component, Path, PathBuf};
use std::sync::LazyLock;

use super::{Case, Error};
use crate::json::{self, Object, Value};
use crate::red_green::tree::blob_id;
use crate::text::Text;

pub(super) const SCRIPT: &str = "tla/check.py";

const HEAD: [&str; 5] = ["script", "blob", "inputs", "python", "command"];

/// One recorded call: `result` holds the return value or the exception class and, when present, the
/// sentence the script composed for it.
#[derive(Clone, Debug)]
pub(super) struct Row {
    pub(super) function: String,
    pub(super) arguments: Vec<Value>,
    pub(super) result: Result<Value, Raised>,
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub(super) struct Raised {
    pub(super) class: String,
    pub(super) sentence: Option<String>,
}

pub(super) fn top() -> PathBuf {
    Path::new(env!("CARGO_MANIFEST_DIR")).join("../..")
}

pub(super) fn rows(name: &str, text: &str) -> Vec<Row> {
    read(name, text, &top()).unwrap_or_else(|refusal| panic!("{refusal}"))
}

fn keys(object: &Object) -> Vec<&str> {
    object
        .iter()
        .map(|(key, _)| key.to_str().unwrap_or(""))
        .collect()
}

pub(super) fn read(name: &str, text: &str, top: &Path) -> Result<Vec<Row>, String> {
    let refuse = |reason: &str| format!("the recorded document {name}: {reason}");
    let document = match json::parse_unique(text) {
        Ok(Value::Object(document)) => document,
        Ok(_) => return Err(refuse("the text is no JSON object")),
        Err(error) => return Err(refuse(&format!("the text is no JSON: {error}"))),
    };
    let members = keys(&document);
    if members != ["recorded", "rows"] {
        return Err(refuse(&format!(
            "its members are {members:?}, not recorded and rows"
        )));
    }
    let head =
        object_in(document.get("recorded")).ok_or_else(|| refuse("recorded is no object"))?;
    let held = keys(head);
    if held != HEAD {
        return Err(refuse(&format!("recorded holds {held:?}, not {HEAD:?}")));
    }
    let script = text_in(head.get("script")).ok_or_else(|| refuse("script is no text"))?;
    if script != SCRIPT {
        return Err(refuse(&format!("the script {script} is not {SCRIPT}")));
    }
    for member in ["python", "command"] {
        text_in(head.get(member)).ok_or_else(|| refuse(&format!("{member} is no text")))?;
    }
    let blob = text_in(head.get("blob")).ok_or_else(|| refuse("blob is no text"))?;
    let mut tracked = vec![(script, blob)];
    let inputs = object_in(head.get("inputs")).ok_or_else(|| refuse("inputs is no object"))?;
    for (path, id) in inputs.iter() {
        let path = path
            .to_str()
            .ok_or_else(|| refuse(&format!("the input {path:?} is no UTF-8")))?;
        let id = text_in(Some(id))
            .ok_or_else(|| refuse(&format!("the id of the input {path} is no text")))?;
        tracked.push((path, id));
    }
    for (path, recorded) in tracked {
        if !Path::new(path)
            .components()
            .all(|part| matches!(part, Component::Normal(_)))
        {
            return Err(refuse(&format!(
                "the path {path} is no relative path under the top"
            )));
        }
        let bytes = fs::read(top.join(path)).map_err(|error| {
            refuse(&format!(
                "{path} was recorded as {recorded}, and its read fails: {error}"
            ))
        })?;
        let found = blob_id::<sha1::Sha1>(&bytes);
        if found != recorded {
            return Err(refuse(&format!(
                "{path} was recorded as {recorded}, and the tree holds {found}"
            )));
        }
    }
    let Some(Value::Array(listed)) = document.get("rows") else {
        return Err(refuse("rows is no array"));
    };
    listed
        .iter()
        .enumerate()
        .map(|(at, row)| {
            self::row(row)
                .ok_or_else(|| refuse(&format!("row {at} is no row: {}", json::line(row))))
        })
        .collect()
}

fn object_in(value: Option<&Value>) -> Option<&Object> {
    match value {
        Some(Value::Object(object)) => Some(object),
        _ => None,
    }
}

fn text_in(value: Option<&Value>) -> Option<&str> {
    match value {
        Some(Value::String(text)) => text.to_str(),
        _ => None,
    }
}

/// A row holds `function` and `arguments`, then `returned`, or `raised` with an optional `sentence`.
fn row(value: &Value) -> Option<Row> {
    let row = object_in(Some(value))?;
    let function = text_in(row.get("function"))?.to_owned();
    let Some(Value::Array(arguments)) = row.get("arguments") else {
        return None;
    };
    let result = match keys(row)[..] {
        ["function", "arguments", "returned"] => Ok(row.get("returned")?.clone()),
        ["function", "arguments", "raised"] => Err(Raised {
            class: text_in(row.get("raised"))?.to_owned(),
            sentence: None,
        }),
        ["function", "arguments", "raised", "sentence"] => Err(Raised {
            class: text_in(row.get("raised"))?.to_owned(),
            sentence: Some(text_in(row.get("sentence"))?.to_owned()),
        }),
        _ => return None,
    };
    Some(Row {
        function,
        arguments: arguments.clone(),
        result,
    })
}

/// `raised` returns the recorder's class name for each [`Error`] variant and includes the sentence for
/// `Error::Refused`. A recorder writes the name of the class its `except` clause catches: `ValueError`,
/// `OSError`, `TypeError`, `StopIteration` or `error`.
pub(super) fn raised(error: &Error) -> Raised {
    let (class, sentence) = match error {
        Error::Refused(sentence) => ("ValueError", Some(sentence.to_string())),
        Error::Os { .. } => ("OSError", None),
        Error::Type(_) => ("TypeError", None),
        Error::NoStatus(_) => ("StopIteration", None),
        Error::Pattern(_) => ("error", None),
    };
    Raised {
        class: class.to_owned(),
        sentence,
    }
}

/// `replay` asserts that `call` gives each row of `function` its recorded value or raised class and
/// sentence, after `expected` maps the recorded result, and returns the count of those rows.
pub(super) fn replay(
    rows: &[Row],
    function: &str,
    expected: impl Fn(&Row) -> Result<Value, Raised>,
    call: impl Fn(&[Value]) -> Result<Value, Error>,
) -> usize {
    let mut count = 0;
    for row in rows.iter().filter(|row| row.function == function) {
        let arguments = json::line(&Value::Array(row.arguments.clone()));
        let found = panic::catch_unwind(AssertUnwindSafe(|| call(&row.arguments)))
            .unwrap_or_else(|_| panic!("{function} of {arguments} panics on its row"))
            .map_err(|error| raised(&error));
        assert_eq!(
            found,
            expected(row),
            "{function} of {arguments} differs from its row"
        );
        count += 1;
    }
    assert!(count > 0, "no row records {function}");
    count
}

/// Whether a text of `value` holds `code`: the value itself, an item of a list or the value of an
/// object's member, at any depth.
pub(super) fn holds(value: &Value, code: char) -> bool {
    match value {
        Value::String(text) => text.to_str().is_some_and(|text| text.contains(code)),
        Value::Array(items) => items.iter().any(|item| holds(item, code)),
        Value::Object(members) => members.iter().any(|(_, member)| holds(member, code)),
        _ => false,
    }
}

/// The spelling Python's `repr` gives a code point that Unicode 13.0 leaves unassigned: `\u` and four
/// hexadecimal digits up to U+FFFF, `\U` and eight above it.
pub(super) fn escape_of(code: char) -> String {
    let point = u32::from(code);
    if point < 0x10000 {
        format!("\\u{point:04x}")
    } else {
        format!("\\U{point:08x}")
    }
}

/// `unescaped` reads `sentence` as `repr` writes it, where [`crate::text::Text::repr`] writes `code`
/// itself: an escape of `code` behind an even count of backslashes becomes `code`, and one behind an odd
/// count follows a backslash that `repr` doubled and stays verbatim.
pub(super) fn unescaped(sentence: &str, code: char) -> String {
    let escape = escape_of(code);
    let mut written = String::new();
    let mut rest = sentence;
    while let Some(at) = rest.find(&escape) {
        let before = &rest[..at];
        let slashes = before.len() - before.trim_end_matches('\\').len();
        written.push_str(before);
        if slashes.is_multiple_of(2) {
            written.push(code);
        } else {
            written.push_str(&escape);
        }
        rest = &rest[at + escape.len()..];
    }
    written.push_str(rest);
    written
}

pub(super) fn value(text: &str) -> Value {
    Value::String(Text::from(text))
}

pub(super) fn values<S: AsRef<str>>(items: &[S]) -> Value {
    Value::Array(items.iter().map(|item| value(item.as_ref())).collect())
}

pub(super) fn fields(case: &Case) -> Object {
    let mut settings = Object::new();
    for (name, setting) in &case.settings {
        settings.insert(name.as_str(), value(setting));
    }
    let mut fields = Object::new();
    fields.insert("name", value(&case.name));
    fields.insert("base", value(&case.base));
    fields.insert("module", value(&case.module));
    fields.insert("target", value(&case.target));
    fields.insert("coverage", values(&case.coverage));
    fields.insert("settings", Value::Object(settings));
    fields.insert("spec", value(&case.spec));
    fields.insert(
        "invariant",
        case.invariant.as_deref().map_or(Value::Null, value),
    );
    fields.insert("extra", value(&case.extra));
    fields.insert("symmetry", Value::Bool(case.symmetry));
    fields.insert("expected", value(&case.expected));
    fields.insert(
        "mutation",
        case.mutation
            .as_ref()
            .map_or(Value::Null, |(anchor, replacement)| {
                Value::Array(vec![value(anchor), value(replacement)])
            }),
    );
    fields.insert("ends", values(&case.ends));
    fields.insert("liveness", Value::Bool(case.liveness));
    fields.insert("tier", value(&case.tier));
    fields
}

pub(super) fn member<'v>(object: &'v Object, key: &str) -> &'v Value {
    object
        .get(key)
        .unwrap_or_else(|| panic!("the object lacks {key}"))
}

pub(super) fn text_of(value: &Value) -> &str {
    text_in(Some(value)).unwrap_or_else(|| panic!("{} is no text", json::line(value)))
}

pub(super) fn object_of(value: &Value) -> &Object {
    object_in(Some(value)).unwrap_or_else(|| panic!("{} is no object", json::line(value)))
}

fn owned(value: &Value) -> String {
    text_of(value).to_owned()
}

fn list(value: &Value) -> Vec<String> {
    match value {
        Value::Array(items) => items.iter().map(owned).collect(),
        other => panic!("{} is no list", json::line(other)),
    }
}

fn flag(value: &Value) -> bool {
    match value {
        Value::Bool(flag) => *flag,
        other => panic!("{} is no boolean", json::line(other)),
    }
}

/// `case_of` reconstructs a `Case` from the object returned by [`fields`].
pub(super) fn case_of(fields: &Object) -> Case {
    let settings = object_of(member(fields, "settings"))
        .iter()
        .map(|(name, value)| {
            (
                name.to_str().expect("a setting's name is UTF-8").to_owned(),
                owned(value),
            )
        })
        .collect();
    let mutation = match member(fields, "mutation") {
        Value::Null => None,
        Value::Array(pair) if pair.len() == 2 => Some((owned(&pair[0]), owned(&pair[1]))),
        other => panic!("the mutation {} is no pair", json::line(other)),
    };
    Case {
        name: owned(member(fields, "name")),
        base: owned(member(fields, "base")),
        module: owned(member(fields, "module")),
        target: owned(member(fields, "target")),
        coverage: list(member(fields, "coverage")),
        settings,
        spec: owned(member(fields, "spec")),
        invariant: match member(fields, "invariant") {
            Value::Null => None,
            value => Some(owned(value)),
        },
        extra: owned(member(fields, "extra")),
        symmetry: flag(member(fields, "symmetry")),
        expected: owned(member(fields, "expected")),
        mutation,
        ends: list(member(fields, "ends")),
        liveness: flag(member(fields, "liveness")),
        tier: owned(member(fields, "tier")),
    }
}

static CASES: LazyLock<Vec<Case>> = LazyLock::new(super::cases);

/// `named` selects the case of [`super::cases`] named by `arguments[0]`; an object in `arguments[1]`
/// replaces the fields it names with its values.
pub(super) fn named(arguments: &[Value]) -> Case {
    let (name, replaced) = match arguments {
        [name] => (owned(name), None),
        [name, Value::Object(replaced)] => (owned(name), Some(replaced)),
        other => panic!(
            "a case's arguments are its name and the fields replaced, not {}",
            json::line(&Value::Array(other.to_vec()))
        ),
    };
    let case = CASES
        .iter()
        .find(|case| case.name == name)
        .unwrap_or_else(|| panic!("no case is named {name}"));
    let mut made = fields(case);
    for (key, value) in replaced.into_iter().flat_map(Object::iter) {
        let key = key.to_str().expect("a field's name is UTF-8");
        assert!(made.get(key).is_some(), "a case has no field {key}");
        made.insert(key, value.clone());
    }
    case_of(&made)
}
