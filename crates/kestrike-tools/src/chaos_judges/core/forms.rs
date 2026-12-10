//! A change to a row's status preserves its receipt identity. Every other member contributes to the digest.

use crate::json::{self, Object, Value};
use crate::python::hexdigest;

/// `nesting` counts the arrays and objects on the deepest path of `value`: 0 for a scalar, 1 for a flat
/// array or object. It walks with a stack on the heap, so a value of any depth is measured.
pub fn nesting(value: &Value) -> usize {
    let mut deepest = 0;
    let mut open = vec![(value, 1)];
    while let Some((value, depth)) = open.pop() {
        match value {
            Value::Array(items) => open.extend(items.iter().map(|item| (item, depth + 1))),
            Value::Object(object) => {
                open.extend(object.iter().map(|(_, member)| (member, depth + 1)));
            }
            _ => continue,
        }
        deepest = deepest.max(depth);
    }
    deepest
}

/// `row_digest` is the SHA-256, in hexadecimal, of `row` without its top-level `status`, written with
/// sorted names, `,` and `:` as separators and every code point above ASCII escaped.
pub fn row_digest(row: &Object) -> String {
    hexdigest(json::text_sorted(&Value::Object(row.without("status"))).as_bytes())
}

pub fn finite(value: &Value) -> bool {
    match value {
        Value::Integer(_) => true,
        Value::Float(number) => number.is_finite(),
        _ => false,
    }
}

/// `stamp` holds for a string of the form `2026-11-20T22:58:00Z`: twenty ASCII characters, a day of the
/// Gregorian calendar in the years 1 to 9999, an hour up to 23, and a minute and a second up to 59.
pub fn stamp(value: &Value) -> bool {
    let Some(bytes) = (match value {
        Value::String(text) => text.to_str().map(str::as_bytes),
        _ => None,
    }) else {
        return false;
    };
    let shaped = bytes.len() == 20
        && bytes
            .iter()
            .zip(b"0000-00-00T00:00:00Z")
            .all(|(&byte, &shape)| match shape {
                b'0' => byte.is_ascii_digit(),
                _ => byte == shape,
            });
    if !shaped {
        return false;
    }
    let field = |at: usize, width: usize| {
        bytes[at..at + width]
            .iter()
            .fold(0u32, |sum, &digit| sum * 10 + u32::from(digit - b'0'))
    };
    let (year, month, day) = (field(0, 4), field(5, 2), field(8, 2));
    let leap = year % 4 == 0 && (year % 100 != 0 || year % 400 == 0);
    let days = match month {
        1 | 3 | 5 | 7 | 8 | 10 | 12 => 31,
        4 | 6 | 9 | 11 => 30,
        2 if leap => 29,
        2 => 28,
        _ => 0,
    };
    year >= 1
        && (1..=days).contains(&day)
        && field(11, 2) <= 23
        && field(14, 2) <= 59
        && field(17, 2) <= 59
}
