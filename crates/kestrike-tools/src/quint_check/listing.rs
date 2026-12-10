//! `quint-check cases` writes one JSON array containing every Quint case of [`DISPATCH`] in its
//! order. Each case object holds the members of [`FIELDS`] in that order; `module` names the
//! projection module of a join case other than its typecheck, and `null` stands for every other
//! `module` and for an unset field.

use std::io;
use std::os::fd::AsFd;
use std::path::Path;

use super::{Case, Command, DISPATCH, Expected, InputTexts, RUN_TABLE};
use crate::json::{self, Integer, Object, Text, Value};
use crate::stream::emit;

#[cfg(test)]
#[path = "listing_tests.rs"]
mod tests;

/// The members of a listed case: the fields of a case declaration in their order, then `inputs` and
/// `module`.
const FIELDS: [&str; 18] = [
    "name",
    "command",
    "settings",
    "invariant",
    "temporal",
    "extra",
    "expected",
    "lasso",
    "family",
    "recipe",
    "mutations",
    "step",
    "trace",
    "depth",
    "after",
    "deadline",
    "inputs",
    "module",
];

#[derive(Debug, PartialEq)]
pub(crate) enum Unlisted {
    /// The text of the library's `Refusal`.
    Refused(String),
    Failed(String),
}

/// `run` writes the listing to standard output and returns 0. For `Unlisted::Refused` it writes the
/// text on standard error; for `Unlisted::Failed` it prefixes the reason with `quint-check: error:`
/// there; both return 2. A failed write returns 120.
pub fn run(top: &Path) -> u8 {
    let (line, code) = match listed(top, RUN_TABLE) {
        Ok(cases) => {
            let text = json::dump(&Value::Array(cases));
            return emit(io::stdout().as_fd(), &text).map_or(120, |()| 0);
        }
        Err(Unlisted::Refused(sentence)) => (format!("{sentence}\n"), 2),
        Err(Unlisted::Failed(reason)) => (format!("quint-check: error: {reason}\n"), 2),
    };
    emit(io::stderr().as_fd(), &line).map_or(120, |()| code)
}

/// `listed` refuses a case whose family `run_table` leaves out, naming the case and its family.
pub(crate) fn listed(top: &Path, run_table: &[&str]) -> Result<Vec<Value>, Unlisted> {
    gathered(top, run_table, true)
}

/// Lists case fields with empty inputs and a null projection module.
pub(crate) fn listed_fields(top: &Path) -> Result<Vec<Value>, Unlisted> {
    gathered(top, RUN_TABLE, false)
}

fn gathered(top: &Path, run_table: &[&str], full: bool) -> Result<Vec<Value>, Unlisted> {
    let source = top.join("quint");
    let refused = |refusal: super::Refusal| Unlisted::Refused(refusal.to_string());
    let cases = DISPATCH.cases(&source).map_err(refused)?;
    let mut listed = Vec::with_capacity(cases.len());
    for case in &cases {
        let f = case.fields();
        if !run_table.contains(&f.family.as_str()) {
            let reason = format!(
                "{}: family {} is in no row of the run table",
                f.name, f.family
            );
            return Err(Unlisted::Failed(reason));
        }
        let row = if full {
            let inputs = DISPATCH.inputs(case, &source).map_err(refused)?;
            case_value(case, &inputs)
        } else {
            case_fields(case, &InputTexts::new(), None)
        };
        listed.push(row.map_err(Unlisted::Failed)?);
    }
    Ok(listed)
}

#[cfg(test)]
fn text_of<'v>(case: &'v Object, member: &str) -> &'v str {
    match case.get(member) {
        Some(Value::String(text)) => text.to_str().unwrap_or(""),
        _ => "",
    }
}

/// `case_value` writes `case` and its `inputs` as a listed case: [`Command`] and [`Expected`] as
/// their lower-case names, `settings` and `inputs` as objects in entry order, each mutation as a
/// two-text array. For a projected join case, `module` names the projection.
///
/// # Errors
///
/// `case_value` returns an error when `depth` has more digits than [`Integer`] can hold.
/// `case_value` rejects a join case that names an unknown projection.
fn case_value(case: &Case, inputs: &InputTexts) -> Result<Value, String> {
    let f = case.fields();
    let module = if f.family == "join" && f.command != Command::Typecheck {
        Some(super::join::projection_module(case).map_err(|error| error.to_string())?)
    } else {
        None
    };
    case_fields(case, inputs, module)
}

fn case_fields(case: &Case, inputs: &InputTexts, module: Option<&str>) -> Result<Value, String> {
    let f = case.fields();
    let text = |text: &str| Value::String(Text::from(text));
    let optional = |held: &Option<String>| held.as_deref().map_or(Value::Null, text);
    let integer = |held: &Option<Integer>| held.clone().map_or(Value::Null, Value::Integer);
    let depth = match &f.depth {
        Some(depth) => Integer::from_digits(false, depth.as_str())
            .map(Value::Integer)
            .ok_or_else(|| format!("the case {:?} holds a depth of too many digits", f.name))?,
        None => Value::Null,
    };
    let mut settings = Object::new();
    for (key, value) in f.settings.entries() {
        settings.insert(key.as_str(), text(value));
    }
    let mut texts = Object::new();
    for (name, value) in inputs {
        texts.insert(name.as_str(), text(value));
    }
    let command = f.command.name();
    let expected = match f.expected {
        Expected::Ok => "ok",
        Expected::Violation => "violation",
    };
    let values = [
        text(&f.name),
        text(command),
        Value::Object(settings),
        optional(&f.invariant),
        optional(&f.temporal),
        text(&f.extra),
        text(expected),
        Value::Bool(f.lasso),
        text(&f.family),
        Value::Array(f.recipe.iter().map(|action| text(action)).collect()),
        Value::Array(
            f.mutations
                .iter()
                .map(|(old, new)| Value::Array(vec![text(old), text(new)]))
                .collect(),
        ),
        optional(&f.step),
        integer(&f.trace),
        depth,
        integer(&f.after),
        integer(&f.deadline),
        Value::Object(texts),
        module.map_or(Value::Null, text),
    ];
    let mut listed = Object::new();
    for (field, value) in FIELDS.iter().zip(values) {
        listed.insert(*field, value);
    }
    Ok(Value::Object(listed))
}
