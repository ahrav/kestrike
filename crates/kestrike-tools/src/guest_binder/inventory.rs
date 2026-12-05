//! An id stays in [`Text`] from the parsed entry to its witness, so an id that holds a lone surrogate
//! reaches the witness list as the parse kept it.

use std::fmt;

use crate::json::Value;
use crate::python;
use crate::text::Text;

/// `member` is the path of the first member that `namespace_ids` refuses, such as
/// `qemu.namespace_cases[2].id`; `found` is the JSON type of its value, or `absent`.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Fault {
    member: String,
    found: &'static str,
}

impl Fault {
    pub fn member(&self) -> &str {
        &self.member
    }

    pub fn found(&self) -> &'static str {
        self.found
    }
}

impl fmt::Display for Fault {
    fn fmt(&self, out: &mut fmt::Formatter<'_>) -> fmt::Result {
        write!(out, "the inventory's {} is {}", self.member, self.found)
    }
}

impl std::error::Error for Fault {}

/// `qemu` is the inventory's parsed `qemu` entry, or `None` for a missing one. The ids come in the
/// order of `qemu.namespace_cases`, each converted by [`python::str_of`]; a `namespace_cases` that is an
/// empty object or an empty string gives an empty vector.
///
/// # Errors
///
/// The function returns a [`Fault`] for the first failed check: `qemu` must be an object,
/// `namespace_cases` an array, an empty object or an empty string, and each element of the array an
/// object with an `id`.
pub fn namespace_ids(qemu: Option<&Value>) -> Result<Vec<Text>, Fault> {
    let Some(Value::Object(qemu)) = qemu else {
        return Err(fault("qemu".to_owned(), qemu));
    };
    let cases = match qemu.get("namespace_cases") {
        Some(Value::Array(cases)) => cases.as_slice(),
        Some(Value::Object(object)) if object.is_empty() => &[],
        Some(Value::String(text)) if text.is_empty() => &[],
        other => return Err(fault("qemu.namespace_cases".to_owned(), other)),
    };
    cases
        .iter()
        .enumerate()
        .map(|(at, case)| {
            let Value::Object(case) = case else {
                return Err(fault(format!("qemu.namespace_cases[{at}]"), Some(case)));
            };
            match case.get("id") {
                Some(id) => Ok(python::str_of(id)),
                None => Err(fault(format!("qemu.namespace_cases[{at}].id"), None)),
            }
        })
        .collect()
}

fn fault(member: String, value: Option<&Value>) -> Fault {
    let found = match value {
        None => "absent",
        Some(Value::Null) => "null",
        Some(Value::Bool(_)) => "a boolean",
        Some(Value::Integer(_) | Value::Float(_)) => "a number",
        Some(Value::String(_)) => "a text",
        Some(Value::Array(_)) => "an array",
        Some(Value::Object(_)) => "an object",
    };
    Fault { member, found }
}
