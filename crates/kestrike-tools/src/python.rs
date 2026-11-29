//! Python-style `len`, `int`, `round`, `repr`, `str`, the type's name and truth for JSON values, `repr`
//! and the format `g` for floats, [`hexdigest`] for the SHA-256 hex of bytes, [`say`], which writes one
//! line with its control characters and surrogates escaped, and the digit rules of a string:
//! [`isdigit`], [`digit_value`], [`ascii_digits`], [`int_digits`] and [`decimal`], which reads a run
//! through [`int_digits`].
//!
//! A JSON value stands for the Python value `json.loads` gives for it: an object is a `dict`, an array
//! a `list`, `null` is `None`, and an integer, a float, a boolean and a string are Python's own.

use std::io::{self, Write};
use std::os::unix::process::ExitStatusExt;
use std::process::ExitStatus;

use sha2::{Digest, Sha256};

use crate::classes::is_digit;
use crate::json::{Integer, MAX_INTEGER_DIGITS, Value};
use crate::text::{Text, is_space, push_backslashed, push_repr};

/// The smallest positive `f64` is 2⁻¹⁰⁷⁴, giving `MAX_ROUND_DIGITS` = ⌊1074 × log10(2)⌋.
pub const MAX_ROUND_DIGITS: usize = 323;

/// `len` counts Unicode code points in strings, items in arrays, and members in objects. It returns `None`
/// for numbers, booleans, and null.
pub fn len(value: &Value) -> Option<usize> {
    match value {
        Value::String(text) => Some(text.len()),
        Value::Array(items) => Some(items.len()),
        Value::Object(object) => Some(object.len()),
        Value::Integer(_) | Value::Float(_) | Value::Bool(_) | Value::Null => None,
    }
}

/// `int` preserves integer values, maps `false` to 0 and `true` to 1, and truncates a finite float toward
/// zero. A string takes at most [`MAX_INTEGER_DIGITS`] ASCII digits with an optional leading sign and
/// optional single underscores between digits, after `int` strips `int_space` code points from both ends.
pub fn int(value: &Value) -> Result<Integer, String> {
    let text = match value {
        Value::Integer(integer) => return Ok(integer.clone()),
        Value::Bool(flag) => return Ok(Integer::from(u64::from(*flag))),
        Value::Float(value) if value.is_finite() => {
            let digits = format!("{:.0}", value.abs().trunc());
            return Ok(Integer::from_digits(*value < 0.0, &digits)
                .expect("a whole float prints its digits"));
        }
        Value::Float(value) => {
            return Err(format!(
                "int() takes a finite float, not {}",
                repr_float(*value)
            ));
        }
        Value::String(text) => text,
        Value::Array(_) | Value::Object(_) | Value::Null => {
            return Err("int() takes a string or a number".to_owned());
        }
    };
    let refused = || format!("invalid literal for int() with base 10: {}", text.repr());
    let trimmed = text
        .to_str()
        .ok_or_else(refused)?
        .trim_matches(|code: char| int_space(u32::from(code)));
    let (negative, body) = match trimmed.as_bytes().first() {
        Some(b'-') => (true, &trimmed[1..]),
        Some(b'+') => (false, &trimmed[1..]),
        _ => (false, trimmed),
    };
    let bytes = body.as_bytes();
    let mut end = 0;
    while end < bytes.len() {
        let joins =
            bytes[end] == b'_' && end > 0 && bytes.get(end + 1).is_some_and(u8::is_ascii_digit);
        if !bytes[end].is_ascii_digit() && !joins {
            break;
        }
        end += 1;
    }
    if bytes.get(end) == Some(&b'_') {
        return Err(refused());
    }
    let run = bytes[..end]
        .iter()
        .filter(|byte| byte.is_ascii_digit())
        .count();
    if run > MAX_INTEGER_DIGITS {
        return Err(format!(
            "a string of {run} digits passes the limit of {MAX_INTEGER_DIGITS} for integer conversion"
        ));
    }
    if end < bytes.len() || end == 0 {
        return Err(refused());
    }
    Integer::from_digits(negative, &body.replace('_', "")).ok_or_else(refused)
}

/// `int_space` holds for the code points `int()` and `float()` strip: ASCII space, tab, line feed,
/// vertical tab, form feed and carriage return, and each non-ASCII code point [`is_space`] takes.
pub(crate) fn int_space(code: u32) -> bool {
    matches!(code, 0x9..=0xd | 0x20) || (code >= 0x80 && is_space(code))
}

/// `repr_float` follows Python's `repr` of a float: the shortest digits that read back to the value, in
/// fixed notation for decimal exponents -4 to 15 with at least one digit after the point (`53.0`, `-0.0`,
/// `0.0001`), else in scientific notation with a signed exponent of at least two digits (`1e+16`, `1e-05`,
/// `1.5e-07`); `nan`, `inf` and `-inf` for the non-finite floats.
pub fn repr_float(value: f64) -> String {
    if value.is_nan() {
        return "nan".to_owned();
    }
    if value.is_infinite() {
        return if value > 0.0 { "inf" } else { "-inf" }.to_owned();
    }
    // `{:e}` fixes how many digits the shortest form holds. Rounding the exact value to that many digits, half
    // to even, picks the even final digit when two shortest forms lie equally close. When `value.abs()` is
    // an exact power of two, the shorter spacing on its lower side can put the rounded decimal outside its
    // round-trip interval, and the `{:e}` form stands.
    let shortest = format!("{:e}", value.abs());
    let count = shortest.split_once('e').map_or(1, |(mantissa, _)| {
        mantissa.bytes().filter(u8::is_ascii_digit).count()
    });
    let scientific = Some(format!("{:.*e}", count - 1, value.abs()))
        .filter(|rounded| rounded.parse() == Ok(value.abs()))
        .unwrap_or(shortest);
    let (mantissa, exponent) = scientific
        .split_once('e')
        .expect("`{:e}` writes an exponent");
    let exponent: i32 = exponent.parse().expect("`{:e}` writes a decimal exponent");
    let digits = mantissa.replace('.', "");
    let sign = if value.is_sign_negative() { "-" } else { "" };
    if !(-4..16).contains(&exponent) {
        let (first, rest) = digits.split_at(1);
        let point = if rest.is_empty() { "" } else { "." };
        let exponent_sign = if exponent < 0 { '-' } else { '+' };
        return format!(
            "{sign}{first}{point}{rest}e{exponent_sign}{:02}",
            exponent.abs()
        );
    }
    let before = exponent + 1;
    if before <= 0 {
        let zeros = "0".repeat(before.unsigned_abs() as usize);
        return format!("{sign}0.{zeros}{digits}");
    }
    let before = before as usize;
    if before >= digits.len() {
        let zeros = "0".repeat(before - digits.len());
        return format!("{sign}{digits}{zeros}.0");
    }
    format!("{sign}{}.{}", &digits[..before], &digits[before..])
}

/// `format_g` follows Python's `format(value, 'g')`. It rounds the exact binary value to six significant
/// digits, half to even. It uses fixed notation when the rounded decimal exponent is in `-4..=5`;
/// otherwise it uses scientific notation with a signed exponent of at least two digits. It trims
/// trailing fractional zeros and removes the decimal point when the fraction is empty (`900`, `1295.5`,
/// `1e+06`, `1e-05`, `-0`). It writes `nan`, `inf` and `-inf` for the non-finite floats.
pub fn format_g(value: f64) -> String {
    if value.is_nan() {
        return "nan".to_owned();
    }
    if value.is_infinite() {
        return if value > 0.0 { "inf" } else { "-inf" }.to_owned();
    }
    let sign = if value.is_sign_negative() { "-" } else { "" };
    let magnitude = value.abs();
    let scientific = format!("{magnitude:.5e}");
    let (mantissa, exponent) = scientific
        .split_once('e')
        .expect("`{:e}` writes an exponent");
    let exponent: i32 = exponent.parse().expect("`{:e}` writes a decimal exponent");
    if (-4..6).contains(&exponent) {
        let decimals = (5 - exponent).unsigned_abs() as usize;
        let fixed = format!("{magnitude:.decimals$}");
        return format!("{sign}{}", without_trailing_zeros(&fixed));
    }
    let exponent_sign = if exponent < 0 { '-' } else { '+' };
    format!(
        "{sign}{}e{exponent_sign}{:02}",
        without_trailing_zeros(mantissa),
        exponent.abs()
    )
}

fn without_trailing_zeros(digits: &str) -> &str {
    if digits.contains('.') {
        digits.trim_end_matches('0').trim_end_matches('.')
    } else {
        digits
    }
}

/// `repr` follows Python's `repr` of the value: `None`, `True` and `False`, an integer's digits, a float
/// as [`repr_float`] writes it, a string as [`Text::repr`] writes it, a list as `[a, b]` and an object as
/// `{'k': v}`, members in document order.
pub fn repr(value: &Value) -> String {
    let mut out = String::new();
    push_value_repr(value, &mut out);
    out
}

fn push_value_repr(value: &Value, out: &mut String) {
    match value {
        Value::Null => out.push_str("None"),
        Value::Bool(true) => out.push_str("True"),
        Value::Bool(false) => out.push_str("False"),
        Value::Integer(integer) => out.push_str(&integer.to_string()),
        Value::Float(value) => out.push_str(&repr_float(*value)),
        Value::String(text) => out.push_str(&text.repr()),
        Value::Array(items) => {
            out.push('[');
            for (at, item) in items.iter().enumerate() {
                if at > 0 {
                    out.push_str(", ");
                }
                push_value_repr(item, out);
            }
            out.push(']');
        }
        Value::Object(object) => {
            out.push('{');
            for (at, (key, member)) in object.iter().enumerate() {
                if at > 0 {
                    out.push_str(", ");
                }
                out.push_str(&key.repr());
                out.push_str(": ");
                push_value_repr(member, out);
            }
            out.push('}');
        }
    }
}

/// `type_name` is the name Python gives the type of the value, `type(value).__name__`: `dict`, `list`,
/// `str`, `int`, `float`, `bool` or `NoneType`.
pub fn type_name(value: &Value) -> &'static str {
    match value {
        Value::Object(_) => "dict",
        Value::Array(_) => "list",
        Value::String(_) => "str",
        Value::Integer(_) => "int",
        Value::Float(_) => "float",
        Value::Bool(_) => "bool",
        Value::Null => "NoneType",
    }
}

/// `str_of` follows Python's `str` of the value: a string is itself, and every other value is its
/// [`repr`].
pub fn str_of(value: &Value) -> Text {
    match value {
        Value::String(text) => text.clone(),
        _ => Text::from(repr(value)),
    }
}

/// `iterated` is the members a Python iteration over the JSON value `value` gives: an array's elements,
/// borrowed, an object's keys as strings, or a string's code points as strings of one each; `None` for a
/// number, a boolean or null, which Python cannot iterate.
pub fn iterated(value: &Value) -> Option<std::borrow::Cow<'_, [Value]>> {
    use std::borrow::Cow;
    match value {
        Value::Array(items) => Some(Cow::Borrowed(items)),
        Value::Object(object) => Some(Cow::Owned(
            object
                .iter()
                .map(|(key, _)| Value::String(key.clone()))
                .collect(),
        )),
        Value::String(text) => Some(Cow::Owned(
            text.code_points()
                .map(|code| {
                    Value::String(Text::from_code_points([code]).expect("a code point of a text"))
                })
                .collect(),
        )),
        _ => None,
    }
}

/// `truthy` follows Python's truth of the value: `None`, `False`, a zero integer, a zero float of either
/// sign, and an empty string, list or object are false, and every other value is true, `NaN` included.
pub fn truthy(value: &Value) -> bool {
    match value {
        Value::Null => false,
        Value::Bool(flag) => *flag,
        Value::Integer(integer) => *integer != Integer::from(0u64),
        Value::Float(value) => *value != 0.0,
        Value::String(text) => !text.is_empty(),
        Value::Array(items) => !items.is_empty(),
        Value::Object(object) => !object.is_empty(),
    }
}

/// `round` rounds the exact binary value of a finite float to `digits` decimal places, breaking ties to
/// even, as Python's `round(value, digits)` does. When `digits` exceeds [`MAX_ROUND_DIGITS`], the rounded
/// decimal converts back to the original `f64`. An integer stays as it is, a boolean becomes the integer 0
/// or 1, a non-finite float stays as it is, and a string, an array, an object or `null` gives `None`.
pub fn round(value: &Value, digits: usize) -> Option<Value> {
    match value {
        Value::Integer(integer) => Some(Value::Integer(integer.clone())),
        Value::Bool(flag) => Some(Value::Integer(Integer::from(u64::from(*flag)))),
        Value::Float(value) if value.is_finite() && digits <= MAX_ROUND_DIGITS => {
            let rounded = format!("{value:.digits$}");
            Some(Value::Float(
                rounded.parse().expect("a fixed decimal parses as an f64"),
            ))
        }
        Value::Float(value) => Some(Value::Float(*value)),
        Value::String(_) | Value::Array(_) | Value::Object(_) | Value::Null => None,
    }
}

/// `say` writes `line` and a newline. It escapes each code point of U+0000 to U+001F, U+007F to U+009F,
/// U+2028 and U+2029 as Python's `repr` escapes it, writes each surrogate as `\udXXX`, and writes every
/// other code point in UTF-8.
pub fn say(out: &mut impl Write, line: &Text) -> io::Result<()> {
    let mut said = String::new();
    for code in line.code_points() {
        match code {
            0..0x20 | 0x7f..0xa0 | 0x2028 | 0x2029 => push_repr(code, &mut said),
            _ => push_backslashed(code, &mut said),
        }
    }
    said.push('\n');
    out.write_all(said.as_bytes())
}

/// `hexdigest` writes the SHA-256 digest of `bytes` as 64 lowercase hexadecimal digits, as Python's
/// `hashlib.sha256(bytes).hexdigest()` does.
pub fn hexdigest(bytes: &[u8]) -> String {
    hex(&Sha256::digest(bytes))
}

/// `hex` writes each byte as two lowercase hexadecimal digits.
pub(crate) fn hex(bytes: &[u8]) -> String {
    bytes.iter().map(|byte| format!("{byte:02x}")).collect()
}

pub fn returncode(status: ExitStatus) -> i32 {
    status
        .code()
        .or_else(|| status.signal().map(|signal| -signal))
        .or_else(|| status.stopped_signal().map(|signal| -signal))
        .expect("a waited child exited, or a signal ended or stopped it")
}

/// `equal` compares objects by their members in any order and arrays by their items in order, and uses
/// `Value`'s `PartialEq` implementation for scalar comparisons, so `1`, `1.0` and `true` are three
/// values; [`equal_by_value`] is Python's `==`, under which they are one.
pub fn equal(left: &Value, right: &Value) -> bool {
    match (left, right) {
        (Value::Object(left), Value::Object(right)) => {
            left.len() == right.len()
                && left.iter().all(|(key, value)| {
                    right
                        .iter()
                        .any(|(other, found)| other == key && equal(value, found))
                })
        }
        (Value::Array(left), Value::Array(right)) => {
            left.len() == right.len()
                && left
                    .iter()
                    .zip(right)
                    .all(|(left, right)| equal(left, right))
        }
        _ => left == right,
    }
}

/// `equal_by_value` is Python's `==` between two decoded values at any depth, where [`equal`] compares
/// scalars of one kind alone. A number and a boolean compare by value, a boolean as 0 or 1, and an integer
/// meets a float exactly, so `1`, `1.0` and `true` are equal and `2**53 + 1` differs from `2.0**53`. A string
/// equals a string of the same code points and `null` equals `null`; a value of another kind equals none of
/// these. Arrays are equal when their items are equal in order, and objects when they hold the same keys with
/// equal values. Two NaN compared as operands are unequal. Inside two arrays or two objects a NaN equals a
/// NaN at the same place, since the decoder gives one object for every NaN and a container compares an object
/// with itself as equal. The comparison recurses once for each level, so its depth is the depth of the
/// decoded values, at most [`crate::json::MAX_DEPTH`] levels.
pub fn equal_by_value(left: &Value, right: &Value) -> bool {
    equal_at(left, right, false)
}

/// `same_set_member` is whether two hashable decoded values are one member of a Python set: `==` by
/// value as [`equal_by_value`] compares two scalars, with two NaN one member, since a set finds the one
/// NaN object the decoder gives by identity. An array or an object, on either side, compares as
/// [`equal_by_value`] compares it; it is no member of a Python set, so a caller that stands for a set
/// refuses such a value before it asks, and the answer here says nothing of hashability.
/// The comparison's depth is the depth of the decoded values, as for [`equal_by_value`].
pub fn same_set_member(left: &Value, right: &Value) -> bool {
    equal_at(left, right, true)
}

/// `==` of two values, where `nan_is_nan` says whether two NaN stand as one object. The comparison
/// recurses once for each level of nesting, so its stack use grows with the depth of the two values; a
/// decoded value nests at most [`crate::json::MAX_DEPTH`] levels.
fn equal_at(left: &Value, right: &Value, nan_is_nan: bool) -> bool {
    match (number(left), number(right)) {
        (Some(Number::Integer(left)), Some(Number::Integer(right))) => left == right,
        (Some(Number::Float(left)), Some(Number::Float(right))) => {
            left == right || (nan_is_nan && left.is_nan() && right.is_nan())
        }
        (Some(Number::Integer(integer)), Some(Number::Float(float)))
        | (Some(Number::Float(float)), Some(Number::Integer(integer))) => {
            whole(float).is_some_and(|whole| whole == *integer)
        }
        (None, None) => match (left, right) {
            (Value::Array(left), Value::Array(right)) => {
                left.len() == right.len()
                    && left
                        .iter()
                        .zip(right)
                        .all(|(left, right)| equal_at(left, right, true))
            }
            (Value::Object(left), Value::Object(right)) => {
                left.len() == right.len()
                    && left.iter().all(|(key, value)| {
                        right
                            .get_text(key)
                            .is_some_and(|found| equal_at(value, found, true))
                    })
            }
            _ => left == right,
        },
        _ => false,
    }
}

/// A decoded number as Python's arithmetic reads it: an integer, a boolean as the integer 0 or 1, or a
/// float.
pub(crate) enum Number<'a> {
    Integer(&'a Integer),
    Float(f64),
}

/// The integers 0 and 1, which `false` and `true` stand for.
static BOOLEANS: std::sync::LazyLock<[Integer; 2]> =
    std::sync::LazyLock::new(|| [Integer::from(0_u64), Integer::from(1_u64)]);

/// `number` is the number `value` stands for, and none for a string, an array, an object or `null`.
pub(crate) fn number(value: &Value) -> Option<Number<'_>> {
    match value {
        Value::Integer(integer) => Some(Number::Integer(integer)),
        Value::Bool(flag) => Some(Number::Integer(&BOOLEANS[usize::from(*flag)])),
        Value::Float(float) => Some(Number::Float(*float)),
        _ => None,
    }
}

/// `whole` is the integer a finite float with no fraction equals, and none for any other float.
pub(crate) fn whole(float: f64) -> Option<Integer> {
    if !float.is_finite() || float.fract() != 0.0 {
        return None;
    }
    int(&Value::Float(float)).ok()
}

/// The code points outside category `Nd` for which Python 3.9's `str.isdigit()` holds, under Unicode 13.0.
const OTHER_DIGITS: [(u32, u32); 20] = [
    (0xb2, 0xb3),
    (0xb9, 0xb9),
    (0x1369, 0x1371),
    (0x19da, 0x19da),
    (0x2070, 0x2070),
    (0x2074, 0x2079),
    (0x2080, 0x2089),
    (0x2460, 0x2468),
    (0x2474, 0x247c),
    (0x2488, 0x2490),
    (0x24ea, 0x24ea),
    (0x24f5, 0x24fd),
    (0x24ff, 0x24ff),
    (0x2776, 0x277e),
    (0x2780, 0x2788),
    (0x278a, 0x2792),
    (0x10a40, 0x10a43),
    (0x10e60, 0x10e68),
    (0x11052, 0x1105a),
    (0x1f100, 0x1f10a),
];

/// `isdigit` holds for one or more code points, each a decimal digit (category `Nd` of the crate's
/// Unicode 16.0 tables) or one of [`OTHER_DIGITS`]; it is Python 3.9's `str.isdigit()` with the digits
/// that Unicode assigned after 13.0 added.
pub(crate) fn isdigit(text: impl IntoIterator<Item = u32>) -> bool {
    let mut any = false;
    for code in text {
        let other = OTHER_DIGITS
            .iter()
            .any(|&(low, high)| (low..=high).contains(&code));
        if !other && !char::from_u32(code).is_some_and(is_digit) {
            return false;
        }
        any = true;
    }
    any
}

/// The value of a decimal digit, a code point of category `Nd`. Those code points stand in runs of ten
/// from zero to nine, and adjoining runs each start at zero, so the count of digits right before it
/// gives its value modulo ten.
pub(crate) fn digit_value(c: char) -> Option<u32> {
    if c.is_ascii_digit() {
        return c.to_digit(10);
    }
    if !is_digit(c) {
        return None;
    }
    let mut before = 0;
    let mut code = u32::from(c);
    while let Some(previous) = code.checked_sub(1).and_then(char::from_u32) {
        if !is_digit(previous) {
            break;
        }
        before += 1;
        code -= 1;
    }
    Some(before % 10)
}

/// `text` with each non-ASCII decimal digit (category `Nd`) written as the ASCII digit of its value, the
/// form in which Python's `int` reads a string's digits.
pub fn ascii_digits(text: &str) -> String {
    text.chars()
        .map(|c| match digit_value(c) {
            Some(value) if !c.is_ascii() => char::from_digit(value, 10).unwrap_or(c),
            _ => c,
        })
        .collect()
}

/// `decimal` applies Python's `int` to `digits`, a run of Unicode decimal digits (category `Nd`).
///
/// # Errors
///
/// `decimal` accepts 1 through [`MAX_INTEGER_DIGITS`] digits, including leading zeros, and returns an
/// error for any other text.
pub fn decimal(digits: &str) -> Result<Integer, String> {
    let refused = || format!("no decimal digits: {}", Text::from(digits).repr());
    if digits.contains('_') {
        return Err(refused());
    }
    int_digits(digits).map_err(|error| match error {
        DigitsError::Empty | DigitsError::NotDecimal(_) => refused(),
        DigitsError::TooMany(count) => format!(
            "a string of {count} digits passes the limit of {MAX_INTEGER_DIGITS} for integer conversion"
        ),
    })
}

/// A run of digits that [`int_digits`] refuses.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(crate) enum DigitsError {
    /// A text that holds no digit.
    Empty,
    /// A code point that is neither a decimal digit nor `_`.
    NotDecimal(char),
    /// The count of digits, more than [`MAX_INTEGER_DIGITS`].
    TooMany(usize),
}

/// `int_digits` drops each underscore of `digits` and reads the decimal digits (category `Nd`) that remain
/// as the nonnegative integer Python's `int` gives for them, each digit by [`digit_value`].
///
/// # Errors
///
/// No digit, a code point that is neither a decimal digit nor `_`, or more than [`MAX_INTEGER_DIGITS`]
/// digits.
pub(crate) fn int_digits(digits: &str) -> Result<Integer, DigitsError> {
    let mut ascii = String::with_capacity(digits.len());
    for c in digits.chars().filter(|&c| c != '_') {
        let value = digit_value(c).ok_or(DigitsError::NotDecimal(c))?;
        ascii.push(char::from_digit(value, 10).expect("a digit's value is below ten"));
    }
    if ascii.len() > MAX_INTEGER_DIGITS {
        return Err(DigitsError::TooMany(ascii.len()));
    }
    Integer::from_digits(false, &ascii).ok_or(DigitsError::Empty)
}

#[cfg(test)]
#[path = "python_tests.rs"]
mod tests;
