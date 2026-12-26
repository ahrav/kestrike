//! An [`Operator`] stores the names from the operator file for each requested role slot.

use crate::json::{self, StrictError, Value};

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Operator {
    path: String,
    slots: Vec<(String, Vec<String>)>,
}

pub fn form(slots: &[&str]) -> String {
    format!(
        "for each of the role slots [{}] the file holds a list of one or more persons' names, \
         each a text of visible ASCII characters, with no blank and no brace, and each once, a \
         letter's case set aside; a pager or a group binds no signer",
        slots.join(", ")
    )
}

fn person(item: &Value) -> Option<&str> {
    let Value::String(name) = item else {
        return None;
    };
    let graphic = |name: &&str| name.bytes().all(|byte| byte.is_ascii_graphic());
    name.to_str()
        .filter(|name| !name.is_empty() && !name.contains(['{', '}']))
        .filter(graphic)
}

impl Operator {
    pub fn read(path: String, text: &str, slots: &[&str]) -> Result<Self, String> {
        let value = match json::try_parse_finite(text) {
            Ok(Ok(value)) => value,
            Ok(Err(StrictError::Syntax(error))) => return Err(format!("it is no JSON: {error}")),
            Ok(Err(StrictError::Repeated(..))) => return Err("an object repeats a key".to_owned()),
            Ok(Err(StrictError::Number(_))) => {
                return Err("it holds a number that strict JSON does not write".to_owned());
            }
            Err(unfit) => return Err(format!("it is not read: {unfit}")),
        };
        let Value::Object(file) = &value else {
            return Err("it is no JSON object".to_owned());
        };
        let mut bound = Vec::with_capacity(slots.len());
        for slot in slots {
            let Some(member) = file.get(slot) else {
                return Err(format!("it holds no role `{slot}`"));
            };
            let malformed = || format!("the role `{slot}` is no such list");
            let Value::Array(items) = member else {
                return Err(malformed());
            };
            let mut names: Vec<String> = Vec::new();
            for item in items {
                let name = person(item).ok_or_else(malformed)?;
                if names.iter().any(|other| other.eq_ignore_ascii_case(name)) {
                    return Err(malformed());
                }
                names.push(name.to_owned());
            }
            if names.is_empty() {
                return Err(malformed());
            }
            bound.push(((*slot).to_owned(), names));
        }
        let mut persons: Vec<&str> = Vec::new();
        for name in bound.iter().flat_map(|(_, names)| names) {
            if !persons.iter().any(|other| other.eq_ignore_ascii_case(name)) {
                persons.push(name);
            }
        }
        if persons.len() < 2 {
            return Err(
                "the role slots list one person between them, and two different persons sign"
                    .to_owned(),
            );
        }
        Ok(Self { path, slots: bound })
    }

    pub fn path(&self) -> &str {
        &self.path
    }

    pub fn holds(&self, signer: &str) -> bool {
        self.slots
            .iter()
            .any(|(_, names)| names.iter().any(|name| name == signer))
    }

    /// `list` returns an empty slice for an unknown slot.
    pub fn list(&self, slot: &str) -> &[String] {
        self.slots
            .iter()
            .find(|(bound, _)| bound == slot)
            .map_or(&[], |(_, names)| names)
    }
}

#[cfg(test)]
#[path = "operator_tests.rs"]
mod tests;
