//! [`manifest_roots`] returns the crate roots that a Cargo manifest's text leaves in place.
//!
//! [`Roots`] holds whether `src/lib.rs` is the library's root, whether the manifest leaves the
//! discovery of binaries on (`autobins`), the normalized paths of the `bin` tables, and the
//! candidate source paths for eligible pathless `bin` tables. Eligibility requires a non-empty
//! string `package.name` and a unique string `bin.name` containing no `/`. A text that starts
//! with U+FEFF, that `DeTable::parse` refuses or
//! that holds an integer with no digit, with a digit outside ASCII or with a digit outside its radix
//! gives [`Roots::none`].

use std::collections::{BTreeMap, BTreeSet};

use toml::de::{DeTable, DeValue};

use crate::hit_gate::Refusal;
use crate::paths::normalize;
use crate::text::text;

/// The crate roots that [`manifest_roots`] reads from one manifest's text. `named` holds the
/// normalized explicit `bin` paths. `inferred` holds one list of candidate paths for each
/// `bin` table that has a text `name` and no `path`, where the package has a non-empty text `name`,
/// the binary's name holds no `/` and one `bin` table alone gives that name. Both sets are empty
/// where `bin` is no array, an element of it is no table or an explicit `path` is no text.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Roots {
    library: bool,
    autobins: bool,
    named: BTreeSet<String>,
    inferred: BTreeSet<Vec<String>>,
}

impl Roots {
    /// [`manifest_roots`] returns this value for a leading U+FEFF, for a TOML parse error, and for an
    /// integer that has no digit or a digit that is no ASCII digit of its radix. Both flags are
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
/// - `autobins` holds where `package` is absent, or is a table whose `autobins` is absent or the
///   boolean `true`. A `package` of another kind than a table gives `false`.
/// - `manifest_roots` leaves both sets empty if `bin` has a non-array value, an array element has a
///   non-table value, or an explicit `path` has a non-string value.
/// - `inferred` holds the candidate paths of each `bin` table that has a text `name` and lacks a
///   `path`, when `package` is a table with a non-empty text `name`, the binary's name is free of
///   `/` and exactly one `bin` table gives that name.
/// - `DeTable::parse` reads TOML 1.1: a second of 60, a year of 0000, a lowercase `t` or `z` in a
///   datetime and an integer of any length parse; more than 80 keys in a header or a dotted key,
///   more than 80 nested arrays or inline tables, a lone carriage return in a multi-line basic
///   string, a dotted key whose path passes through a table that a header defined, and a dotted key
///   that sets a key of the last element of an array of tables give [`Roots::none`]; a dotted key
///   that makes only new tables, as one that makes a child table inside that element, parses.
///
/// # Errors
///
/// `manifest_roots` returns a fault if spawning the reader thread fails.
pub fn manifest_roots(manifest: &str) -> Result<Roots, Refusal> {
    roots_on(STACK, manifest)
}

/// `roots_on` returns the roots of `manifest`, which [`decode`] reads on a thread that `roots_on`
/// starts and joins. `roots_on` requests a stack of `stack` bytes for that thread.
///
/// # Errors
///
/// `roots_on` returns the fault `the manifest's reader thread does not start: <reason>` when the
/// thread does not start.
pub(super) fn roots_on(stack: usize, manifest: &str) -> Result<Roots, Refusal> {
    on_stack(stack, "the manifest's reader thread", || decode(manifest))
}

/// Each thread that [`on_stack`] started in a test process: the thread that called `on_stack`, the
/// thread it started and the stack size it requested.
#[cfg(test)]
pub(super) static STARTS: std::sync::Mutex<
    Vec<(std::thread::ThreadId, std::thread::ThreadId, usize)>,
> = std::sync::Mutex::new(Vec::new());

pub(super) fn on_stack<T: Send>(
    stack: usize,
    subject: &str,
    work: impl FnOnce() -> T + Send,
) -> Result<T, Refusal> {
    std::thread::scope(|scope| {
        let worker = std::thread::Builder::new()
            .stack_size(stack)
            .spawn_scoped(scope, work)
            .map_err(|error| {
                Refusal::fault(text!(subject, " does not start: ", error.to_string()))
            })?;
        #[cfg(test)]
        STARTS
            .lock()
            .unwrap_or_else(std::sync::PoisonError::into_inner)
            .push((std::thread::current().id(), worker.thread().id(), stack));
        Ok(worker
            .join()
            .unwrap_or_else(|panic| std::panic::resume_unwind(panic)))
    })
}

const STACK: usize = 64 << 20;

/// [`roots_on`] is the sole caller of `decode` and runs it as the whole work of a thread, so
/// `decode` has that thread's stack to itself. [`manifest_roots`] requests [`STACK`] bytes for
/// that thread.
fn decode(manifest: &str) -> Roots {
    if manifest.starts_with('\u{feff}') {
        return Roots::none();
    }
    let Ok(document) = DeTable::parse(manifest) else {
        return Roots::none();
    };
    if !integers(document.get_ref()) {
        return Roots::none();
    }
    let document = document.get_ref();
    let member = |key: &str| document.get(key).map(|value| value.get_ref());
    let (package, autobins) = match member("package") {
        None => (None, true),
        Some(DeValue::Table(package)) => {
            let autobins = package
                .get("autobins")
                .is_none_or(|autobins| matches!(autobins.get_ref(), DeValue::Boolean(true)));
            (Some(package), autobins)
        }
        Some(_) => (None, false),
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
    let mut inferred = BTreeSet::new();
    if let Some(own) = own {
        let mut given: BTreeMap<&str, usize> = BTreeMap::new();
        for name in tables.iter().filter_map(|table| text(table, "name")) {
            *given.entry(name).or_default() += 1;
        }
        inferred = tables
            .iter()
            .filter(|table| !table.contains_key("path"))
            .filter_map(|table| text(table, "name"))
            .filter(|name| !name.contains('/'))
            .filter(|name| given.get(name) == Some(&1))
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

fn text<'t>(table: &'t DeTable<'_>, key: &str) -> Option<&'t str> {
    match table.get(key).map(|value| value.get_ref()) {
        Some(DeValue::String(value)) => Some(value.as_ref()),
        _ => None,
    }
}

/// `DeTable::parse` admits a radix prefix with no digit and a decimal integer whose text holds a
/// character outside `0` to `9` behind an underscore: `integers` holds where each integer of
/// `value` has at least one digit and every digit is ASCII in its radix, as TOML's grammar asks.
fn integers<'v, 'i>(value: &'v DeTable<'i>) -> bool {
    let mut pending: Vec<Box<dyn Iterator<Item = &'v DeValue<'i>> + 'v>> =
        vec![Box::new(value.values().map(|item| item.get_ref()))];
    while let Some(items) = pending.last_mut() {
        let Some(value) = items.next() else {
            pending.pop();
            continue;
        };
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
            DeValue::Array(items) => {
                pending.push(Box::new(items.iter().map(|item| item.get_ref())))
            }
            DeValue::Table(table) => {
                pending.push(Box::new(table.values().map(|item| item.get_ref())));
            }
            _ => {}
        }
    }
    true
}

#[cfg(test)]
#[path = "manifest_tests.rs"]
mod tests;
