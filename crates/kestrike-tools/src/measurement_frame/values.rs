//! The tests of a decoded value that the records' rules apply before they read the value, and the
//! refusal of malformed records.
//!
//! Each test returns true or false for every kind of value. A boolean is no number, and a float is no
//! integer.

use std::collections::HashSet;
use std::sync::LazyLock;

use crate::hit_gate::{DIGEST, Refusal, integer, positive};
use crate::json::{Integer, Value};
use crate::text::Text;

static ONE: LazyLock<Integer> = LazyLock::new(|| Integer::from(1_u64));

/// The refusal of kind [`Kind::Refused`](crate::hit_gate::Kind::Refused) whose sentence is
/// `malformed measurement records: ` and then `message`.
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
    let Value::Object(object) = value else {
        return false;
    };
    match (object.len(), object.get("version"), object.get("sha256")) {
        (2, Some(version), Some(sha256)) => integer(version, Some(&ONE), None) && digest(sha256),
        _ => false,
    }
}

/// Whether `value` is an object of the two keys `path` and `sha256`, with a [`text`] under `path` and a
/// [`digest`] under `sha256`.
pub fn is_ref(value: &Value) -> bool {
    let Value::Object(object) = value else {
        return false;
    };
    match (object.len(), object.get("path"), object.get("sha256")) {
        (2, Some(path), Some(sha256)) => text(path) && digest(sha256),
        _ => false,
    }
}

/// Whether `value` passes [`positive`] and is below 1. A positive integer is at least 1, so only a
/// finite float above 0 and below 1 passes.
pub fn fraction(value: &Value) -> bool {
    positive(value) && matches!(value, Value::Float(float) if *float < 1.0)
}

/// Whether `value` is a list of at least one member, each a [`text`], no two of them equal.
pub fn texts(value: &Value) -> bool {
    let Value::Array(members) = value else {
        return false;
    };
    let Some(members) = members
        .iter()
        .map(|member| match member {
            Value::String(text) if !text.is_empty() => Some(text),
            _ => None,
        })
        .collect::<Option<Vec<&Text>>>()
    else {
        return false;
    };
    let mut seen = HashSet::with_capacity(members.len());
    !members.is_empty() && members.into_iter().all(|member| seen.insert(member))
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

/// The lookup of a header value's test by its key, [`VALUES`].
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
