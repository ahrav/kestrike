//! The ignore registry names each ignored test by its key, the cfg, target and id of its row, with the
//! row's class and cause. [`load_registry`] reads the registry's file through [`read`] and checks each row,
//! [`policy_gaps`] lists the gaps of the `flaky-quarantine` rows on a given day, and [`judge_registry`] finds
//! the row that declares each test of an `--ignored` listing.

use std::collections::HashMap;
use std::path::Path;

use super::day::Day;
use super::input::read;
use super::summaries::{Error, INVENTORY_MISMATCH, Refusal, TOOL_FAILURE};
use crate::json::{self, Object, Value};
use crate::python;
use crate::text::{Text, text};

/// The classes a row can take, in sorted order.
pub const CLASSES: [&str; 9] = [
    "brittle-bound",
    "cell-privileged",
    "compatibility-exclusion",
    "diagnostic-replay",
    "flaky-quarantine",
    "guest-privileged",
    "hardware-privileged",
    "interpreter-exclusion",
    "search-bound",
];

/// The members that [`policy_gaps`] requires of a `flaky-quarantine` row as nonempty strings;
/// [`load_registry`] keeps these members in the row's object for that check.
pub const QUARANTINE_FIELDS: [&str; 5] = ["ticket", "date", "expiry", "recipe", "first_failure"];

/// The most days after its `date` that [`policy_gaps`] admits for a quarantine's `expiry`.
pub const MAX_QUARANTINE_DAYS: u32 = 90;

pub(super) const QUARANTINE: &str = "flaky-quarantine";

/// The deepest nesting of arrays and objects that [`load_registry`] takes, counted as the brackets of the
/// text outside strings. Python's `json` module raises `RecursionError` at a depth that its recursion limit
/// and the frames above the call set, near 990 levels under the default limit; the committed registry
/// nests fewer than ten levels.
pub const MAX_REGISTRY_DEPTH: usize = 256;
const MALFORMED: &str = ": the baseline must be a 40-digit lowercase hexadecimal revision";
const NEEDS: &str = " needs cfg, target, id and cause text";
const FLAKY: &str = " is flaky-quarantine but its cause states no flakiness";

/// `Key` names a row by its `cfg`, its `target` (the module for a row of the cfg `loom`) and its `id`. The
/// derived order compares `cfg`, then `target`, then `id`, the order in which [`judge_registry`] sorts the
/// rows it finds.
#[derive(Clone, Debug, PartialEq, Eq, PartialOrd, Ord, Hash)]
pub struct Key {
    pub cfg: Text,
    pub target: Text,
    pub id: Text,
}

/// `Row` holds a registry object whose `cfg`, `target` and `id` are strings, whose `class` is one of
/// [`CLASSES`], and whose `cause` is truthy in Python.
#[derive(Clone, Debug, PartialEq)]
pub struct Row {
    key: Key,
    class: &'static str,
    object: Object,
}

impl Row {
    pub fn key(&self) -> &Key {
        &self.key
    }

    pub fn class(&self) -> &'static str {
        self.class
    }

    /// The row's object with every member the file gives it.
    pub fn object(&self) -> &Object {
        &self.object
    }
}

/// `Registry` holds the rows in the file's order, each key once.
#[derive(Clone, Debug, Default, PartialEq)]
pub struct Registry {
    rows: Vec<Row>,
    index: HashMap<Key, usize>,
}

impl Registry {
    pub fn rows(&self) -> &[Row] {
        &self.rows
    }

    pub fn get(&self, key: &Key) -> Option<&Row> {
        self.index.get(key).map(|&at| &self.rows[at])
    }
}

/// `load_registry` returns the rows of the registry at `path`, whose `baseline` member equals `baseline`.
///
/// # Errors
///
/// `load_registry` propagates refusals and faults from [`read`]. It checks the JSON text, the members `rows` and
/// `baseline`, the baseline's form, the baseline's value, whether `rows` is iterable, and then each row
/// before its key, and returns the first error:
///
/// - [`Error::Fault`] for a text whose parse the allocator refuses, for a text in which the parser meets
///   more than [`json::MAX_DEPTH`] levels ahead of any syntax error, and for a JSON text whose brackets
///   outside strings nest past [`MAX_REGISTRY_DEPTH`] levels, which counts the members that a repeated key
///   replaces.
/// - [`Error::Refused`] with [`TOOL_FAILURE`]: `unreadable registry <path>: ` for invalid JSON that nests
///   at most [`json::MAX_DEPTH`] levels or a document missing `rows` or `baseline`, and
///   `malformed registry <path>: ` for a baseline other than 40 lower-case hexadecimal digits.
/// - [`Error::Refused`] with [`INVENTORY_MISMATCH`] for a baseline other than `baseline`.
/// - [`Error::Fault`] for `rows` that is a number, a boolean or null.
/// - For a row: [`Error::Refused`] with [`TOOL_FAILURE`], `registry row <the row's repr> needs cfg, target,
///   id and cause text`; with [`INVENTORY_MISMATCH`], a class outside [`CLASSES`] or a `flaky-quarantine`
///   row whose cause does not start with `flaky`; and with [`INVENTORY_MISMATCH`], a key met twice.
///
/// `load_registry` requires a truthy `cause`, of any JSON type; for `flaky-quarantine`, the cause must also
/// start with `flaky`. A `rows` member that is an empty string or an empty object loads as no rows.
///
/// [`read`] returns [`Error::Fault`] for either of its two buffers that the allocator refuses. An
/// allocation failure in `load_registry`'s own code outside [`json::try_parse`], including during row
/// vector growth, aborts the process.
pub fn load_registry(path: &Path, baseline: &str) -> Result<Registry, Error> {
    registry_through(path, baseline, &read)
}

pub(super) fn registry_through(
    path: &Path,
    baseline: &str,
    reader: &dyn Fn(&Path) -> Result<Text, Error>,
) -> Result<Registry, Error> {
    let text = reader(path)?;
    // `reader` decodes the file's bytes as UTF-8, so its text holds no lone surrogate.
    let content = text.to_str().expect("a text decoded from UTF-8");
    let parsed = json::try_parse(content).map_err(|unfit| {
        fault(
            path,
            text!(" is refused by the allocator: ", unfit.to_string()),
        )
    })?;
    let deep = || fault(path, text!(" nests past ", MAX_REGISTRY_DEPTH, " levels"));
    let document = parsed.map_err(|error| {
        if error.reason() == json::DEPTH_REASON {
            deep()
        } else {
            unreadable(path, &error.to_string())
        }
    })?;
    if depth(content) > MAX_REGISTRY_DEPTH {
        return Err(deep());
    }
    let Value::Object(mut document) = document else {
        return Err(unreadable(path, "the document is no object"));
    };
    let rows = document
        .remove("rows")
        .ok_or_else(|| unreadable(path, "the document holds no rows"))?;
    let recorded = document
        .get("baseline")
        .ok_or_else(|| unreadable(path, "the document holds no baseline"))?;
    let revision = match recorded {
        Value::String(revision) if revision_like(revision) => revision,
        _ => {
            let words = text!("malformed registry ", path, MALFORMED);
            return Err(refused(TOOL_FAILURE, words));
        }
    };
    if *revision != baseline {
        let words = text!("the registry records baseline ", revision);
        return Err(refused(
            INVENTORY_MISMATCH,
            text!(words, ", the inventory ", baseline),
        ));
    }
    let kind = python::type_name(&rows);
    let rows = match rows {
        Value::Array(items) => items,
        Value::String(text) => first(
            text.code_points()
                .next()
                .map(|code| Text::from_code_points([code]).expect("a code point of a text")),
        ),
        Value::Object(object) => first(object.into_members().next().map(|(key, _)| key)),
        _ => return Err(fault(path, text!(" holds rows of type ", kind))),
    };
    let mut registry = Registry {
        rows: Vec::new(),
        index: HashMap::new(),
    };
    for row in rows {
        let row = checked(row)?;
        if registry.index.contains_key(&row.key) {
            let Key { target, id, .. } = &row.key;
            let words = text!("registry lists ", id, " in ", target, " twice");
            return Err(refused(INVENTORY_MISMATCH, words));
        }
        registry.index.insert(row.key.clone(), registry.rows.len());
        registry.rows.push(row);
    }
    Ok(registry)
}

/// `depth` returns the most arrays and objects open at one byte of `text` outside JSON strings, which for
/// a text that parses is its nesting.
pub(super) fn depth(text: &str) -> usize {
    let (mut depth, mut deepest, mut string, mut escaped) = (0_usize, 0, false, false);
    for byte in text.bytes() {
        if string {
            match byte {
                _ if escaped => escaped = false,
                b'\\' => escaped = true,
                b'"' => string = false,
                _ => {}
            }
            continue;
        }
        match byte {
            b'"' => string = true,
            b'[' | b'{' => {
                depth += 1;
                deepest = deepest.max(depth);
            }
            b']' | b'}' => depth = depth.saturating_sub(1),
            _ => {}
        }
    }
    deepest
}

pub(super) fn revision_like(revision: &Text) -> bool {
    let bytes = revision.as_bytes();
    bytes.len() == 40
        && bytes
            .iter()
            .all(|byte| matches!(byte, b'0'..=b'9' | b'a'..=b'f'))
}

/// For a string or an object `rows`, `first` keeps only the string's first code point or the object's first
/// key: [`checked`] refuses every row that is no object, so that member decides the result.
fn first(member: Option<Text>) -> Vec<Value> {
    member.map(Value::String).into_iter().collect()
}

/// `checked` requires an object with string `cfg`, `target` and `id` and a truthy `cause` before it checks
/// `class`; for `flaky-quarantine`, it then requires a string `cause` that starts with `flaky`.
fn checked(row: Value) -> Result<Row, Error> {
    let object = match row {
        Value::Object(object) => object,
        other => return Err(incomplete(&other)),
    };
    let string = |name: &str| match object.get(name) {
        Some(Value::String(text)) => Some(text.clone()),
        _ => None,
    };
    let cause = object.get("cause").is_some_and(python::truthy);
    let (Some(cfg), Some(target), Some(id), true) =
        (string("cfg"), string("target"), string("id"), cause)
    else {
        return Err(incomplete(&Value::Object(object)));
    };
    let class = match object.get("class") {
        Some(Value::String(class)) => CLASSES.iter().copied().find(|name| *class == *name),
        _ => None,
    };
    let Some(class) = class else {
        let found = object
            .get("class")
            .map_or_else(|| "None".to_owned(), python::repr);
        let classes = Value::Array(CLASSES.map(|name| Value::String(Text::from(name))).to_vec());
        let words = text!(
            " has class ",
            found,
            ", not one of ",
            python::repr(&classes)
        );
        return Err(refused(
            INVENTORY_MISMATCH,
            text!("registry row ", id, words),
        ));
    };
    let flaky = || matches!(object.get("cause"), Some(Value::String(cause)) if cause.as_bytes().starts_with(b"flaky"));
    if class == QUARANTINE && !flaky() {
        return Err(refused(
            INVENTORY_MISMATCH,
            text!("registry row ", id, FLAKY),
        ));
    }
    Ok(Row {
        key: Key { cfg, target, id },
        class,
        object,
    })
}

fn incomplete(row: &Value) -> Error {
    refused(
        TOOL_FAILURE,
        text!("registry row ", python::repr(row), NEEDS),
    )
}

/// `policy_gaps` returns one sentence for each `flaky-quarantine` row of `rows` that has a gap, in the
/// order of `rows`. A row's first gap decides its sentence, in this order: a member of
/// [`QUARANTINE_FIELDS`] whose value is missing, an empty string or another JSON type; a `date` or `expiry`
/// that [`Day::parse`] refuses; a `date` after `today`; an `expiry` before the `date`; an `expiry` before
/// `today`; and an `expiry` more than [`MAX_QUARANTINE_DAYS`] days after the `date`.
///
/// # Errors
///
/// [`Error::Fault`] for a `flaky-quarantine` row whose `date` plus [`MAX_QUARANTINE_DAYS`] days passes
/// [`Day::LAST`], where the checks before the last find no gap.
pub fn policy_gaps<'a>(
    rows: impl IntoIterator<Item = &'a Row>,
    today: Day,
) -> Result<Vec<Text>, Error> {
    let mut gaps = Vec::new();
    for row in rows {
        if row.class != QUARANTINE {
            continue;
        }
        if let Some(gap) = gap_of(row, today)? {
            gaps.push(gap);
        }
    }
    Ok(gaps)
}

fn gap_of(row: &Row, today: Day) -> Result<Option<Text>, Error> {
    let id = &row.key.id;
    let missing: Vec<&str> = QUARANTINE_FIELDS
        .into_iter()
        .filter(
            |field| !matches!(row.object.get(field), Some(Value::String(text)) if !text.is_empty()),
        )
        .collect();
    if !missing.is_empty() {
        return Ok(Some(text!(id, " lacks text for ", missing.join(", "))));
    }
    let day = |field: &str| match row.object.get(field) {
        Some(Value::String(text)) if text.as_bytes().len() == 10 => {
            text.to_str().and_then(Day::parse)
        }
        _ => None,
    };
    let (Some(dated), Some(expiry)) = (day("date"), day("expiry")) else {
        return Ok(Some(text!(id, " needs ISO date and expiry fields")));
    };
    let (days, reach) = (
        MAX_QUARANTINE_DAYS.to_string(),
        dated.ordinal() + MAX_QUARANTINE_DAYS,
    );
    let gap = if dated > today {
        text!(id, " is dated ", dated, ", after ", today)
    } else if expiry < dated {
        text!(id, " expires on ", expiry, ", before its date ", dated)
    } else if expiry < today {
        text!(id, " expired on ", expiry)
    } else if reach > Day::LAST.ordinal() {
        let limit = text!(id, " is dated ", dated, ", whose limit of ", days);
        return Err(Error::Fault(text!(limit, " days passes ", Day::LAST)));
    } else if expiry.ordinal() <= reach {
        return Ok(None);
    } else {
        text!(id, " expires more than ", days, " days after ", dated)
    };
    Ok(Some(gap))
}

/// `judge_registry` processes the tests of `ignored`, the parsed `--ignored` listing, by target and then by
/// name, selecting the first matching row in `cfgs` order. The key's parts are the cfg, then `module` for
/// `loom` or the test's target for another cfg, then the test's name; `judge_registry` skips `loom` when
/// `module` is `None`. It returns the result of [`policy_gaps`] on the selected rows sorted by key, one row
/// for each ignored test, so a row that two tests select gives its gap twice.
///
/// # Errors
///
/// [`Error::Refused`] with [`INVENTORY_MISMATCH`]: `ignored tests without a registry row ` and the list of
/// `<target>: <name>` for each unmatched test, where `<target>` is the second part of the first cfg's key,
/// or `None` for `loom` with no module. [`Error::Fault`] where `cfgs` is empty and `ignored` names a test.
/// `judge_registry` propagates faults from [`policy_gaps`].
pub fn judge_registry(
    registry: &Registry,
    cfgs: &[&str],
    module: Option<&Text>,
    ignored: &[(String, Vec<String>)],
    today: Day,
) -> Result<Vec<Text>, Error> {
    let mut tests: Vec<(&str, &str)> = ignored
        .iter()
        .flat_map(|(target, names)| {
            names
                .iter()
                .map(move |name| (target.as_str(), name.as_str()))
        })
        .collect();
    tests.sort_unstable();
    let (mut found, mut missing) = (Vec::new(), Vec::new());
    for (target, name) in tests {
        let place = |cfg: &str| {
            if cfg == "loom" {
                module.cloned()
            } else {
                Some(Text::from(target))
            }
        };
        let row = cfgs.iter().find_map(|&cfg| {
            let key = Key {
                cfg: Text::from(cfg),
                target: place(cfg)?,
                id: Text::from(name),
            };
            registry.get(&key)
        });
        match (row, cfgs.first()) {
            (Some(row), _) => found.push(row),
            (None, Some(&first)) => {
                let place = place(first).unwrap_or_else(|| Text::from("None"));
                let shown = text!(place, ": ", name);
                missing.push(Value::String(shown));
            }
            (None, None) => {
                let words = text!("no cfg is given to find the row of ", target, ": ", name);
                return Err(Error::Fault(words));
            }
        }
    }
    if !missing.is_empty() {
        let list = python::repr(&Value::Array(missing));
        return Err(refused(
            INVENTORY_MISMATCH,
            text!("ignored tests without a registry row ", list),
        ));
    }
    found.sort_by(|left, right| left.key.cmp(&right.key));
    policy_gaps(found, today)
}

fn unreadable(path: &Path, words: &str) -> Error {
    let reason = text!("unreadable registry ", path, ": ", words);
    refused(TOOL_FAILURE, reason)
}

fn fault(path: &Path, words: Text) -> Error {
    Error::Fault(text!("the registry ", path, words))
}

fn refused(code: i32, reason: Text) -> Error {
    Error::Refused(Refusal::new(code, reason))
}

#[cfg(test)]
#[path = "registry_tests.rs"]
mod tests;
