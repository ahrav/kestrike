//! The gate's two number tests over a decoded value. A boolean is no number to either, and a float is no
//! integer, whatever its value.

use std::sync::LazyLock;

use crate::json::{Integer, Value};

static ZERO: LazyLock<Integer> = LazyLock::new(|| Integer::from(0_u64));
static HIGHEST: LazyLock<Integer> = LazyLock::new(|| Integer::from(u64::MAX));

/// `integer` is whether `value` is a JSON integer from `low` to `high`, both included. A bound may be
/// negative; an absent `low` is 0 and an absent `high` is 2⁶⁴ − 1, one below
/// [`U64`](super::U64). Where `high` is below `low` no value passes, so a caller passes a computed bound
/// below zero, such as the last index of an empty list, as that negative integer.
/// A bound is an [`Integer`], of at most [`MAX_INTEGER_DIGITS`](crate::json::MAX_INTEGER_DIGITS) digits,
/// as every decoded integer is.
pub fn integer(value: &Value, low: Option<&Integer>, high: Option<&Integer>) -> bool {
    let Value::Integer(value) = value else {
        return false;
    };
    value >= low.unwrap_or(&ZERO) && value <= high.unwrap_or(&HIGHEST)
}

/// `positive` is whether `value` is a JSON integer above 0 or a finite float above 0.
pub fn positive(value: &Value) -> bool {
    match value {
        Value::Integer(integer) => *integer > *ZERO,
        Value::Float(float) => float.is_finite() && *float > 0.0,
        _ => false,
    }
}

#[cfg(test)]
#[path = "number_tests.rs"]
mod tests;
