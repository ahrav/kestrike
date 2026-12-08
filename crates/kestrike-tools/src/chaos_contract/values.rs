//! The value forms of a chaos ledger: which JSON values count as text, as a number and as a map of
//! digests, a parameter's range, the rows of a section by id, and the paths a ledger may name. An absent
//! member and `null` are one state: [`get`] gives `null` for both.

use std::collections::HashMap;
use std::sync::LazyLock;

use regex::Regex;

use crate::chaos_judges::core::finite;
use crate::classes::compiled;
use crate::json::{Integer, Object, Text, Value};
use crate::paths::parts_os;
use crate::python::{equal, less};
use crate::text::is_space;

static NULL: Value = Value::Null;
static EMPTY: LazyLock<Object> = LazyLock::new(Object::new);
static ZERO: LazyLock<Value> = LazyLock::new(|| Value::Integer(Integer::from(0u64)));
static ONE: LazyLock<Value> = LazyLock::new(|| Value::Integer(Integer::from(1u64)));

pub static SHA256: LazyLock<Regex> = LazyLock::new(|| compiled(r"\A[0-9a-f]{64}\n?\z"));

/// The objects of a ledger whose member names the schema fixes.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Table {
    Top,
    Fence,
    Probe,
    Invariant,
    Property,
    Source,
    Control,
    Scenario,
    Excluded,
}

impl Table {
    pub fn name(self) -> &'static str {
        match self {
            Self::Top => "top",
            Self::Fence => "fence",
            Self::Probe => "probe",
            Self::Invariant => "invariant",
            Self::Property => "property",
            Self::Source => "source",
            Self::Control => "control",
            Self::Scenario => "scenario",
            Self::Excluded => "excluded",
        }
    }

    pub fn fields(self) -> &'static [&'static str] {
        match self {
            Self::Top => &[
                "schema",
                "system",
                "fences",
                "invariants",
                "scenarios",
                "excluded",
            ],
            Self::Fence => &["id", "text", "enforced_by", "probe"],
            Self::Probe => &["command", "expect", "identity"],
            Self::Invariant => &[
                "id",
                "property",
                "kind",
                "judge",
                "threshold",
                "oracle",
                "witness",
                "control",
            ],
            Self::Property => &["text", "agreed", "source"],
            Self::Source => &["kind", "ref"],
            Self::Control => &["kind", "how", "scenario", "expect", "defect"],
            Self::Scenario => &[
                "id",
                "text",
                "source",
                "load",
                "fault",
                "injection_oracle",
                "reach",
                "load_delivery",
                "restoration",
                "stop_conditions",
                "deadline_s",
                "judge",
                "invariants",
                "runs_required",
                "status",
                "parent",
            ],
            Self::Excluded => &["property", "reason", "detail"],
        }
    }
}

/// The parameter objects of a ledger: every member is a number except those [`Parameters::text_keys`]
/// names, which hold text.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Parameters {
    Witness,
    Threshold,
    Load,
    Fault,
    Reach,
    LoadDelivery,
}

impl Parameters {
    pub fn name(self) -> &'static str {
        match self {
            Self::Witness => "witness",
            Self::Threshold => "threshold",
            Self::Load => "load",
            Self::Fault => "fault",
            Self::Reach => "reach",
            Self::LoadDelivery => "load_delivery",
        }
    }

    /// The names in code point order.
    pub fn text_keys(self) -> &'static [&'static str] {
        match self {
            Self::Witness => &["check", "expect"],
            Self::Threshold => &["measured"],
            Self::Load => &["reference"],
            Self::Fault => &["kind", "target"],
            Self::Reach => &["text"],
            Self::LoadDelivery => &[],
        }
    }
}

pub fn get<'a>(object: &'a Object, key: &str) -> &'a Value {
    object.get(key).unwrap_or(&NULL)
}

/// `text` holds for a string with a code point outside Python's white space, so U+00A0 and U+001F are no
/// text and U+200B and U+FEFF are.
pub fn text(value: &Value) -> bool {
    matches!(value, Value::String(text) if nonblank(text))
}

pub fn is_string(value: &Value, wanted: &str) -> bool {
    matches!(value, Value::String(found) if *found == wanted)
}

pub fn one_of(value: &Value, words: &[&str]) -> bool {
    words.iter().any(|word| is_string(value, word))
}

fn nonblank(text: &Text) -> bool {
    text.code_points().any(|code| !is_space(code))
}

/// `number` holds for an integer of any size and a finite float; a boolean is no number.
pub fn number(value: &Value) -> bool {
    finite(value)
}

pub fn positive(value: &Value) -> bool {
    number(value) && less(&ZERO, value) == Some(true)
}

/// `out_of_range` returns a diagnostic when the number `value` falls outside the range for the
/// parameter name `key`. A maximum share stays below 1 and a minimum above 0, so that some run can miss
/// the limit.
pub fn out_of_range(key: &Text, value: &Value) -> Option<&'static str> {
    let below = |left: &Value, right: &Value| less(left, right) == Some(true);
    let key = key.as_bytes();
    let (min, max) = (key.starts_with(b"min_"), key.starts_with(b"max_"));
    if below(value, &ZERO) {
        Some("is a number of at least 0")
    } else if key.ends_with(b"_share") {
        (below(&ONE, value) || (max && equal(value, &ONE)) || (min && equal(value, &ZERO))).then_some(
            "is a share: from 0 to 1, below 1 for a maximum and above 0 for a minimum, so that some run can miss it",
        )
    } else if min && equal(value, &ZERO) {
        Some("is a minimum above 0: a minimum of 0 asks for nothing")
    } else if key == b"quantile" && !(below(&ZERO, value) && !below(&ONE, value)) {
        Some("is a quantile above 0 and at most 1")
    } else {
        None
    }
}

pub fn digests(value: &Value) -> bool {
    let Value::Object(object) = value else {
        return false;
    };
    !object.is_empty()
        && object.iter().all(|(path, digest)| {
            nonblank(path)
                && matches!(digest, Value::String(digest) if digest.to_str().is_some_and(|digest| SHA256.is_match(digest)))
        })
}

pub fn as_dict(value: &Value) -> &Object {
    match value {
        Value::Object(object) => object,
        _ => &EMPTY,
    }
}

pub fn as_list(value: &Value) -> &[Value] {
    match value {
        Value::Array(items) => items,
        _ => &[],
    }
}

pub fn row_id(row: &Value) -> Option<&Text> {
    match get(as_dict(row), "id") {
        Value::String(id) => Some(id),
        _ => None,
    }
}

pub fn names(value: &Value) -> Vec<&Text> {
    as_list(value)
        .iter()
        .filter_map(|item| match item {
            Value::String(name) => Some(name),
            _ => None,
        })
        .collect()
}

/// The rows of one ledger section by id, in the order each id first stands. A later row with an id
/// that already appears replaces the stored row in place.
#[derive(Clone, Debug, Default, PartialEq)]
pub struct Rows {
    rows: Vec<(Text, Object)>,
    places: HashMap<Text, usize>,
}

impl Rows {
    pub fn get(&self, id: &Text) -> Option<&Object> {
        self.places.get(id).map(|&at| &self.rows[at].1)
    }

    pub fn contains(&self, id: &Text) -> bool {
        self.places.contains_key(id)
    }

    pub fn iter(&self) -> impl Iterator<Item = &(Text, Object)> {
        self.rows.iter()
    }

    pub fn len(&self) -> usize {
        self.rows.len()
    }

    pub fn is_empty(&self) -> bool {
        self.rows.is_empty()
    }
}

impl FromIterator<(Text, Object)> for Rows {
    /// A pair whose id already stands replaces the stored object in place.
    fn from_iter<T: IntoIterator<Item = (Text, Object)>>(pairs: T) -> Self {
        let mut rows = Self::default();
        for (id, content) in pairs {
            rows.put(id, content);
        }
        rows
    }
}

impl Rows {
    fn put(&mut self, id: Text, content: Object) {
        match self.places.get(&id) {
            Some(&at) => self.rows[at].1 = content,
            None => {
                self.places.insert(id.clone(), self.rows.len());
                self.rows.push((id, content));
            }
        }
    }
}

/// `rows_by_id` indexes the objects of the array `section` by their string `id` member. The copy of a
/// row recurses to the nesting depth of that row; [`parse`] limits the values it returns to [`NESTING`]
/// levels.
///
/// [`parse`]: crate::chaos_judges::core::parse
/// [`NESTING`]: crate::chaos_judges::core::NESTING
pub fn rows_by_id(section: &Value) -> Rows {
    let mut rows = Rows::default();
    for row in as_list(section) {
        let Some(id) = row_id(row) else {
            continue;
        };
        let content = as_dict(row).clone();
        rows.put(id.clone(), content);
    }
    rows
}

/// `inside` holds for a [`text`] path that starts with no `/` and has no `..` component; empty and `.`
/// components drop out, so `a//b` and `.` are inside and `a/..` is not.
pub fn inside(path: &Value) -> bool {
    let Value::String(path) = path else {
        return false;
    };
    let bytes = path.as_bytes();
    nonblank(path) && !bytes.starts_with(b"/") && !parts_os(bytes).1.contains(&b"..".as_slice())
}

/// `under` holds where `path` equals an entry of `frozen` without its trailing slashes, or starts with
/// that entry and a `/`. `under` compares the paths byte for byte.
pub fn under(path: &Text, frozen: &[Text]) -> bool {
    let path = path.as_bytes();
    frozen.iter().any(|entry| {
        let entry = entry.as_bytes();
        let kept = &entry[..entry
            .iter()
            .rposition(|&byte| byte != b'/')
            .map_or(0, |at| at + 1)];
        path == kept || (path.starts_with(kept) && path.get(kept.len()) == Some(&b'/'))
    })
}

#[cfg(test)]
#[path = "values_tests.rs"]
mod tests;
