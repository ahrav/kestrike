//! Each expected value is the script's at the base under Python 3.9.25 (`python3 -I`) for the value the
//! same JSON text decodes to, with the same bounds.

use super::{integer, positive};
use crate::json::{Integer, Value, parse};

fn value(text: &str) -> Value {
    parse(text).unwrap_or_else(|error| panic!("{text}: {error}"))
}

fn bound(digits: &str) -> Integer {
    let (negative, digits) = match digits.strip_prefix('-') {
        Some(rest) => (true, rest),
        None => (false, digits),
    };
    Integer::from_digits(negative, digits).expect("a bound's digits")
}

const VALUES: [&str; 16] = [
    "0",
    "-1",
    "1",
    "5",
    "18446744073709551615",
    "18446744073709551616",
    "true",
    "false",
    "1.0",
    "0.5",
    "\"1\"",
    "null",
    "[]",
    "{}",
    "-5",
    "10000000000000000000000000000000000000000",
];

/// A boolean and a float are no integer at any bounds, the default bounds are 0 and 2⁶⁴ − 1, a bound
/// passes at its own value, an absent lower bound is 0 beside a given upper one, bounds past 2⁶⁴ and below zero hold, and an upper bound below the lower one
/// admits nothing.
#[test]
fn integer_admits_a_json_integer_within_its_bounds() {
    #[rustfmt::skip]
    let rows: [(Option<&str>, Option<&str>, [bool; 16]); 8] = [
        (None, None, [true, false, true, true, true, false, false, false, false, false, false, false, false, false, false, false]),
        (Some("1"), None, [false, false, true, true, true, false, false, false, false, false, false, false, false, false, false, false]),
        (Some("1"), Some("1000000"), [false, false, true, true, false, false, false, false, false, false, false, false, false, false, false, false]),
        (Some("0"), Some("-1"), [false; 16]),
        (None, Some("5"), [true, false, true, true, false, false, false, false, false, false, false, false, false, false, false, false]),
        (Some("-10"), Some("10"), [true, true, true, true, false, false, false, false, false, false, false, false, false, false, true, false]),
        (Some("-1000000000000000000000000000000"), Some("10000000000000000000000000000000000000000"),
            [true, true, true, true, true, true, false, false, false, false, false, false, false, false, true, true]),
        (Some("10000000000000000000000000000000000000000"), Some("100000000000000000000000000000000000000000"),
            [false, false, false, false, false, false, false, false, false, false, false, false, false, false, false, true]),
    ];
    for (low, high, expected) in rows {
        let low = low.map(bound);
        let high = high.map(bound);
        let found = VALUES.map(|text| integer(&value(text), low.as_ref(), high.as_ref()));
        assert_eq!(found, expected, "integer(value, {low:?}, {high:?})");
    }
}

/// A boolean, a string, null and an array are not positive; an integer of any size above zero is; a float
/// is where it is finite and above zero, the least subnormal included and NaN and the infinities not.
#[test]
fn positive_admits_a_number_above_zero() {
    let big = format!("1{}", "0".repeat(400));
    #[rustfmt::skip]
    let rows: [(&str, bool); 18] = [
        ("0", false), ("1", true), ("-1", false), ("0.0", false), ("-0.0", false), ("1e-300", true),
        ("5e-324", true), ("Infinity", false), ("-Infinity", false), ("NaN", false), ("true", false),
        ("false", false), ("\"1\"", false), ("null", false), ("[1]", false), (big.as_str(), true),
        ("-0.5", false), ("0.5", true),
    ];
    for (text, expected) in rows {
        assert_eq!(positive(&value(text)), expected, "positive({text})");
    }
}
