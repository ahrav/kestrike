use std::collections::BTreeSet;

use toml::de::{DeTable, DeValue};

use crate::hit_gate::Refusal;
use crate::paths::normalize;
use crate::text::text;

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Roots {
    library: bool,
    autobins: bool,
    named: BTreeSet<String>,
    inferred: BTreeSet<Vec<String>>,
}

impl Roots {
    /// [`manifest_roots`] returns this value for a leading U+FEFF or a TOML parse error. Both flags are
    /// false and both sets are empty.
    pub fn none() -> Self {
        Self {
            library: false,
            autobins: false,
            named: BTreeSet::new(),
            inferred: BTreeSet::new(),
        }
    }

    pub fn library(&self) -> bool {
        self.library
    }

    pub fn autobins(&self) -> bool {
        self.autobins
    }

    pub fn named(&self) -> &BTreeSet<String> {
        &self.named
    }

    pub fn inferred(&self) -> &BTreeSet<Vec<String>> {
        &self.inferred
    }
}

/// - `library` holds where `lib` is absent, a table without `path`, or a table whose text `path`
///   normalizes to `src/lib.rs`.
/// - `autobins` defaults to `true`. When `package` is a table containing `autobins`, only boolean
///   `true` enables automatic binary discovery.
/// - `manifest_roots` leaves both sets empty if `bin` has a non-array value, an array element has a
///   non-table value, or an explicit `path` has a non-string value.
///
/// # Errors
///
/// `manifest_roots` returns a fault if spawning the reader thread fails.
pub fn manifest_roots(manifest: &str) -> Result<Roots, Refusal> {
    std::thread::scope(|scope| {
        let reader = std::thread::Builder::new()
            .stack_size(STACK)
            .spawn_scoped(scope, || read(manifest))
            .map_err(|error| {
                Refusal::fault(text!(
                    "the manifest's reader thread does not start: ",
                    error.to_string()
                ))
            })?;
        reader
            .join()
            .map_err(|panic| std::panic::resume_unwind(panic))
    })
}

const STACK: usize = 64 << 20;

fn read(manifest: &str) -> Roots {
    if manifest.starts_with('\u{feff}') {
        return Roots::none();
    }
    let Ok(document) = DeTable::parse(manifest) else {
        return Roots::none();
    };
    if !document
        .get_ref()
        .values()
        .all(|value| integers(value.get_ref()))
    {
        return Roots::none();
    }
    let document = document.get_ref();
    let member = |key: &str| document.get(key).map(|value| value.get_ref());
    let package = match member("package") {
        Some(DeValue::Table(package)) => Some(package),
        _ => None,
    };
    let library = match member("lib") {
        None => true,
        Some(DeValue::Table(lib)) => match lib.get("path").map(|path| path.get_ref()) {
            None => true,
            Some(DeValue::String(path)) => normalize(path.as_bytes()) == b"src/lib.rs",
            Some(_) => false,
        },
        Some(_) => false,
    };
    let autobins = package
        .and_then(|package| package.get("autobins"))
        .is_none_or(|autobins| matches!(autobins.get_ref(), DeValue::Boolean(true)));
    let tables = match member("bin") {
        None => Some(Vec::new()),
        Some(DeValue::Array(items)) => items
            .iter()
            .map(|item| match item.get_ref() {
                DeValue::Table(table) => match table.get("path").map(|path| path.get_ref()) {
                    None | Some(DeValue::String(_)) => Some(table),
                    Some(_) => None,
                },
                _ => None,
            })
            .collect(),
        Some(_) => None,
    };
    let tables = tables.unwrap_or_default();
    let text = |table: &DeTable<'_>, key: &str| match table.get(key).map(|value| value.get_ref()) {
        Some(DeValue::String(value)) => Some(value.to_string()),
        _ => None,
    };
    let named = tables
        .iter()
        .filter_map(|table| text(table, "path"))
        .map(|path| {
            String::from_utf8(normalize(path.as_bytes())).expect("UTF-8 split at `/` stays UTF-8")
        })
        .collect();
    let own = package
        .and_then(|package| text(package, "name"))
        .filter(|own| !own.is_empty());
    let given: Vec<Option<String>> = tables.iter().map(|table| text(table, "name")).collect();
    let mut inferred = BTreeSet::new();
    if let Some(own) = own {
        inferred = tables
            .iter()
            .filter(|table| !table.contains_key("path"))
            .filter_map(|table| text(table, "name"))
            .filter(|name| !name.contains('/'))
            .filter(|name| {
                given
                    .iter()
                    .filter(|other| other.as_ref() == Some(name))
                    .count()
                    == 1
            })
            .map(|name| {
                let mut places = vec![
                    format!("src/bin/{name}.rs"),
                    format!("src/bin/{name}/main.rs"),
                ];
                if name == own {
                    places.push("src/main.rs".to_owned());
                }
                places
            })
            .collect();
    }
    Roots {
        library,
        autobins,
        named,
        inferred,
    }
}

/// `DeTable::parse` keeps an integer's digits as text unchecked: `integers` holds where each integer
/// of `value` has at least one digit and every digit is ASCII in its radix, as TOML's grammar asks.
fn integers(value: &DeValue<'_>) -> bool {
    let mut pending = vec![value];
    while let Some(value) = pending.pop() {
        match value {
            DeValue::Integer(integer) => {
                let text = integer.as_str();
                let digits = match integer.radix() {
                    10 => text.strip_prefix(['+', '-']).unwrap_or(text),
                    _ => text,
                };
                if digits.is_empty() || !digits.chars().all(|digit| digit.is_digit(integer.radix()))
                {
                    return false;
                }
            }
            DeValue::Array(items) => pending.extend(items.iter().map(|item| item.get_ref())),
            DeValue::Table(table) => pending.extend(table.values().map(|item| item.get_ref())),
            _ => {}
        }
    }
    true
}

#[cfg(test)]
#[path = "manifest_tests.rs"]
mod tests;
