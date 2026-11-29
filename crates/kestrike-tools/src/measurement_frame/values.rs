//! The predicates distinguish booleans from numbers and floats from integers.

use std::collections::BTreeSet;
use std::sync::LazyLock;

use crate::hit_gate::{DIGEST, Refusal, integer, positive};
use crate::json::{Integer, Value};
use crate::text::Text;

static ONE: LazyLock<Integer> = LazyLock::new(|| Integer::from(1_u64));

/// Returns a [`Kind::Refused`](crate::hit_gate::Kind::Refused) refusal with the sentence
/// `malformed measurement records: {message}`.
#[must_use = "the records are refused only where the caller returns the refusal"]
pub fn malformed(message: &Text) -> Refusal {
    let mut sentence = Text::from("malformed measurement records: ");
    sentence.push_text(message);
    Refusal::refused(sentence)
}

/// Whether `value` is a text of at least one code point.
pub fn text(value: &Value) -> bool {
    matches!(value, Value::String(text) if !text.is_empty())
}

/// Whether `value` is a text that [`DIGEST`] matches whole.
pub fn digest(value: &Value) -> bool {
    matches!(value, Value::String(text) if DIGEST.fullmatch(text))
}

/// Whether `value` is an object of the two keys `version` and `sha256`, with an integer from 1 to
/// 2⁶⁴ − 1 under `version` and a [`digest`] under `sha256`.
pub fn is_pin(value: &Value) -> bool {
    pair(value, "version", from_one)
}

/// Whether `value` is an object of the two keys `path` and `sha256`, with a [`text`] under `path` and a
/// [`digest`] under `sha256`.
pub fn is_ref(value: &Value) -> bool {
    pair(value, "path", text)
}

fn pair(value: &Value, key: &str, test: ValueTest) -> bool {
    let Value::Object(object) = value else {
        return false;
    };
    if object.len() != 2 {
        return false;
    }
    match (object.get(key), object.get("sha256")) {
        (Some(member), Some(sha256)) => test(member) && digest(sha256),
        _ => false,
    }
}

/// `fraction` accepts exactly the finite floats strictly between 0 and 1.
pub fn fraction(value: &Value) -> bool {
    positive(value) && matches!(value, Value::Float(float) if *float < 1.0)
}

/// `texts` accepts nonempty lists of distinct values that each pass [`text`].
pub fn texts(value: &Value) -> bool {
    let Value::Array(members) = value else {
        return false;
    };
    if members.is_empty() || !members.iter().all(text) {
        return false;
    }
    let mut seen = BTreeSet::new();
    members
        .iter()
        .all(|member| matches!(member, Value::String(text) if seen.insert(text)))
}

fn from_zero(value: &Value) -> bool {
    integer(value, None, None)
}

fn from_one(value: &Value) -> bool {
    integer(value, Some(&ONE), None)
}

fn boolean(value: &Value) -> bool {
    matches!(value, Value::Bool(_))
}

pub type ValueTest = fn(&Value) -> bool;

/// Each header key with the test of its value, in the order of the header's keys.
const TABLE: [(&str, ValueTest); 18] = [
    ("rate", positive),
    ("locality", text),
    ("ticks_per_second", positive),
    ("b_pages", from_one),
    ("k_slots", from_one),
    ("s_units_per_slot", from_one),
    ("n_max", from_one),
    ("e_max", from_one),
    ("device_model", text),
    ("cpu_family", text),
    ("objects_measured", from_zero),
    ("always_miss_saturates", boolean),
    ("volume_size_bytes", from_one),
    ("iops", positive),
    ("host_sharing", text),
    ("platform_row", text),
    ("workload_sha256", digest),
    ("c_page", from_one),
];

/// [`VALUES`] maps header keys to value tests.
#[derive(Clone, Copy, Debug)]
pub struct Values;

pub const VALUES: Values = Values;

impl Values {
    /// The test of the value under `key`, or `None` for a key outside the 18 keys of the header.
    pub fn get(self, key: &str) -> Option<ValueTest> {
        TABLE
            .iter()
            .find(|(name, _)| *name == key)
            .map(|&(_, test)| test)
    }
}

#[cfg(test)]
#[path = "values_tests.rs"]
mod tests;
