//! Python-style `len`, `int`, `round`, `repr`, `str`, the type's name and truth for JSON values, their
//! equality and order ([`equal`], [`same`], [`less`] and [`sorted`]), `repr` and the format `g` for floats, [`hexdigest`] for the SHA-256 hex of bytes, [`say`], which writes one
//! line with its control characters and surrogates escaped, and the digit rules of a string:
//! [`isdigit`], [`digit_value`], [`ascii_digits`], [`int_digits`] and [`decimal`], which reads a run
//! through [`int_digits`].
//!
//! A JSON value stands for the Python value `json.loads` gives for it: an object is a `dict`, an array
//! a `list`, `null` is `None`, and an integer, a float, a boolean and a string are Python's own.

use std::borrow::{Borrow, Cow};
use std::cmp::Ordering;
use std::collections::TryReserveError;
use std::fmt::{self, Write as _};
use std::io::{self, Write};
use std::num::NonZeroUsize;
use std::os::unix::process::ExitStatusExt;
use std::process::ExitStatus;
use std::sync::LazyLock;

use sha2::{Digest, Sha256};

use crate::classes::{Class, is_digit};
use crate::json::{Integer, MAX_INTEGER_DIGITS, Object, Value};
use crate::text::{
    Text, is_space, no_memory, push_backslashed, push_repr, try_format, try_join_str,
};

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
    let refused = || {
        format!(
            "invalid literal for int() with base 10: {}",
            text.repr_prefix(200)
        )
    };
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

/// The class name Python 3 gives an `OSError` of the error number `code`: the subclass its fixed
/// table maps the number to, else `OSError`.
pub(crate) fn os_error_class(code: i32) -> &'static str {
    match code {
        libc::EAGAIN | libc::EALREADY | libc::EINPROGRESS => "BlockingIOError",
        libc::ECHILD => "ChildProcessError",
        libc::EPIPE | libc::ESHUTDOWN => "BrokenPipeError",
        libc::ECONNABORTED => "ConnectionAbortedError",
        libc::ECONNREFUSED => "ConnectionRefusedError",
        libc::ECONNRESET => "ConnectionResetError",
        libc::EEXIST => "FileExistsError",
        libc::ENOENT => "FileNotFoundError",
        libc::EISDIR => "IsADirectoryError",
        libc::ENOTDIR => "NotADirectoryError",
        libc::EINTR => "InterruptedError",
        libc::EACCES | libc::EPERM => "PermissionError",
        libc::ESRCH => "ProcessLookupError",
        libc::ETIMEDOUT => "TimeoutError",
        _ => "OSError",
    }
}

/// `repr_float` follows Python's `repr` of a float: the shortest digits that read back to the value, in
/// fixed notation for decimal exponents -4 to 15 with at least one digit after the point (`53.0`, `-0.0`,
/// `0.0001`), else in scientific notation with a signed exponent of at least two digits (`1e+16`, `1e-05`,
/// `1.5e-07`); `nan`, `inf` and `-inf` for the non-finite floats.
pub fn repr_float(value: f64) -> String {
    try_repr_float(value).unwrap_or_else(no_memory)
}

pub(crate) fn try_repr_float(value: f64) -> Result<String, TryReserveError> {
    with_float_text(value, |s| try_format(format_args!("{s}")))
        .expect("a float's text holds at most `FLOAT_TEXT_BYTES` bytes")
}

/// `with_float_text` calls `then` with the text of [`repr_float`] for `value`, finite or not, and
/// returns `Ok` containing the result of `then`. `#[inline(never)]` keeps the [`FloatText`] and the
/// arrays of [`float_text`] in this call's own stack frames, apart from the frame of a recursive
/// caller.
///
/// # Errors
///
/// `with_float_text` returns `Err(Overlong)` ahead of any call of `then` when the text exceeds
/// [`FLOAT_TEXT_BYTES`] bytes.
#[inline(never)]
pub(crate) fn with_float_text<R>(value: f64, then: impl FnOnce(&str) -> R) -> Result<R, Overlong> {
    Ok(then(float_text(value)?.as_str()))
}

/// The capacity of a [`FloatText`]: a sign, seventeen digits, a point, `e`, the exponent's sign and
/// three exponent digits.
pub(crate) const FLOAT_TEXT_BYTES: usize = 24;

/// The text of one float, held in the value itself. The longest text of a float fills the
/// [`FLOAT_TEXT_BYTES`] bytes: `-1.7976931348623157e+308`, the least finite `f64`, is one of them.
///
/// `len` is at most [`FLOAT_TEXT_BYTES`], and the bytes ahead of it are the pieces written, each a
/// whole `&str`.
#[derive(Clone, Copy)]
struct FloatText {
    bytes: [u8; FLOAT_TEXT_BYTES],
    len: usize,
}

impl FloatText {
    const EMPTY: Self = Self {
        bytes: [0; FLOAT_TEXT_BYTES],
        len: 0,
    };

    fn as_str(&self) -> &str {
        std::str::from_utf8(&self.bytes[..self.len]).expect("whole pieces of text form a text")
    }
}

impl fmt::Write for FloatText {
    /// Appends `piece` whole. A piece that would pass [`FLOAT_TEXT_BYTES`] bytes is an error and
    /// leaves the text as it was.
    fn write_str(&mut self, piece: &str) -> fmt::Result {
        let end = self.len.checked_add(piece.len()).ok_or(fmt::Error)?;
        let room = self.bytes.get_mut(self.len..end).ok_or(fmt::Error)?;
        room.copy_from_slice(piece.as_bytes());
        self.len = end;
        Ok(())
    }
}

/// The error of [`with_float_text`]: the text would pass [`FLOAT_TEXT_BYTES`] bytes.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(crate) struct Overlong;

impl From<fmt::Error> for Overlong {
    fn from(_: fmt::Error) -> Self {
        Self
    }
}

/// `float_text` writes the text of [`repr_float`] for `value`, finite or not, into a [`FloatText`].
/// It formats through [`fmt::Write`] into fixed-size arrays in its stack frame.
///
/// # Errors
///
/// `float_text` returns `Err(Overlong)` when the text exceeds [`FLOAT_TEXT_BYTES`] bytes.
fn float_text(value: f64) -> Result<FloatText, Overlong> {
    let mut out = FloatText::EMPTY;
    if value.is_nan() {
        out.write_str("nan")?;
        return Ok(out);
    }
    if value.is_infinite() {
        out.write_str(if value > 0.0 { "inf" } else { "-inf" })?;
        return Ok(out);
    }
    let magnitude = value.abs();
    // `{:e}` fixes how many digits the shortest form holds. Rounding the exact value to that many digits, half
    // to even, picks the even final digit when two shortest forms lie equally close. When `magnitude` is
    // an exact power of two, the shorter spacing on its lower side can put the rounded decimal outside its
    // round-trip interval, and the `{:e}` form stands.
    let mut shortest = FloatText::EMPTY;
    write!(shortest, "{magnitude:e}")?;
    let count = shortest
        .as_str()
        .split_once('e')
        .map_or(1, |(mantissa, _)| {
            mantissa.bytes().filter(u8::is_ascii_digit).count()
        });
    let mut rounded = FloatText::EMPTY;
    write!(rounded, "{:.*e}", count - 1, magnitude)?;
    let scientific = if rounded.as_str().parse() == Ok(magnitude) {
        rounded
    } else {
        shortest
    };
    let (mantissa, exponent) = scientific
        .as_str()
        .split_once('e')
        .expect("`{:e}` writes an exponent");
    let exponent: i32 = exponent.parse().expect("`{:e}` writes a decimal exponent");
    if value.is_sign_negative() {
        out.write_str("-")?;
    }
    if !(-4..16).contains(&exponent) {
        let exponent_sign = if exponent < 0 { '-' } else { '+' };
        write!(
            out,
            "{mantissa}e{exponent_sign}{:02}",
            exponent.unsigned_abs()
        )?;
        return Ok(out);
    }
    // `{:e}` writes one digit ahead of the point.
    let (first, rest) = mantissa.split_once('.').unwrap_or((mantissa, ""));
    let Ok(whole) = usize::try_from(exponent) else {
        out.write_str("0.")?;
        for _ in exponent + 1..0 {
            out.write_str("0")?;
        }
        out.write_str(first)?;
        out.write_str(rest)?;
        return Ok(out);
    };
    out.write_str(first)?;
    match rest.split_at_checked(whole) {
        Some((ahead, behind)) if !behind.is_empty() => {
            out.write_str(ahead)?;
            out.write_str(".")?;
            out.write_str(behind)?;
        }
        _ => {
            out.write_str(rest)?;
            for _ in rest.len()..whole {
                out.write_str("0")?;
            }
            out.write_str(".0")?;
        }
    }
    Ok(out)
}

pub fn format_g(value: f64) -> String {
    try_format_g(value).unwrap_or_else(no_memory)
}

pub(crate) fn try_format_g(value: f64) -> Result<String, TryReserveError> {
    try_format_general(value, SIX)
}

const SIX: NonZeroUsize = NonZeroUsize::new(6).expect("6 is above 0");

const ENOUGH: usize = 1100;

/// `format_general` writes Python's `format(value, f'.{digits}g')` for a count up to `i32::MAX`, and
/// [`format_g`] is that text at six digits; a larger count, which Python's `format` refuses, writes the
/// text of a count of 1,100. It rounds the exact binary value to `digits` significant digits, half to
/// even. It uses fixed notation when the rounded decimal exponent is in `-4..digits`; otherwise it uses
/// scientific notation with a signed exponent of at least two digits. It trims trailing fractional zeros
/// and removes the decimal point when the fraction is empty (at six digits: `900`, `1295.5`, `1e+06`,
/// `1e-05`, `-0`).
/// It writes `nan`, `inf` and `-inf` for the non-finite floats.
pub fn format_general(value: f64, digits: NonZeroUsize) -> String {
    try_format_general(value, digits).unwrap_or_else(no_memory)
}

pub(crate) fn try_format_general(
    value: f64,
    digits: NonZeroUsize,
) -> Result<String, TryReserveError> {
    if !value.is_finite() {
        return try_repr_float(value);
    }
    // A finite double's exact decimal holds at most 767 significant digits and a decimal exponent from
    // -324 to 308, so every count from `ENOUGH` writes the text that `ENOUGH` writes.
    let digits = digits.get().min(ENOUGH);
    let sign = if value.is_sign_negative() { "-" } else { "" };
    let magnitude = value.abs();
    let places = digits - 1;
    let scientific = try_format(format_args!("{magnitude:.places$e}"))?;
    let (mantissa, exponent) = scientific
        .split_once('e')
        .expect("`{:e}` writes an exponent");
    let exponent: i64 = exponent.parse().expect("`{:e}` writes a decimal exponent");
    let count = i64::try_from(digits).expect("`ENOUGH` fits an i64");
    if (-4..count).contains(&exponent) {
        let decimals =
            usize::try_from(count - 1 - exponent).expect("the exponent is below the count");
        let fixed = try_format(format_args!("{magnitude:.decimals$}"))?;
        return try_join_str("", [sign, without_trailing_zeros(&fixed)]);
    }
    let exponent_sign = if exponent < 0 { '-' } else { '+' };
    try_format(format_args!(
        "{sign}{}e{exponent_sign}{:02}",
        without_trailing_zeros(mantissa),
        exponent.abs()
    ))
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
    write_value_repr(value, &mut out, |_| false).expect("a string takes every write");
    out
}

fn write_value_repr(
    value: &Value,
    out: &mut dyn fmt::Write,
    unassigned: fn(char) -> bool,
) -> fmt::Result {
    match value {
        Value::Null => out.write_str("None"),
        Value::Bool(true) => out.write_str("True"),
        Value::Bool(false) => out.write_str("False"),
        Value::Integer(integer) => write!(out, "{integer}"),
        Value::Float(number) => {
            with_float_text(*number, |piece| out.write_str(piece)).expect("a float fits its buffer")
        }
        Value::String(text) => text.write_repr(out, unassigned),
        Value::Array(items) => {
            out.write_char('[')?;
            for (at, item) in items.iter().enumerate() {
                if at > 0 {
                    out.write_str(", ")?;
                }
                write_value_repr(item, out, unassigned)?;
            }
            out.write_char(']')
        }
        Value::Object(object) => {
            out.write_char('{')?;
            for (at, (key, member)) in object.iter().enumerate() {
                if at > 0 {
                    out.write_str(", ")?;
                }
                key.write_repr(out, unassigned)?;
                out.write_str(": ")?;
                write_value_repr(member, out, unassigned)?;
            }
            out.write_char('}')
        }
    }
}

/// The code points that Python 3.9's `repr` escapes as unassigned: those Unicode 13.0 had not
/// assigned, and the noncharacters.
static UNASSIGNED: LazyLock<Class> = LazyLock::new(|| Class::new(r"[\p{Cn}\P{age:13.0}]"));

/// `value` as Python 3.9's `repr` writes it: [`repr`] with each [`UNASSIGNED`] code point
/// written as its `\u` or `\U` escape.
pub fn repr_3_9(value: &Value) -> String {
    try_repr_3_9(value).unwrap_or_else(no_memory)
}

pub(crate) fn prepare_repr() {
    LazyLock::force(&UNASSIGNED);
}

fn unassigned(c: char) -> bool {
    !c.is_ascii() && UNASSIGNED.contains(c)
}

pub(crate) fn try_repr_3_9(value: &Value) -> Result<String, TryReserveError> {
    crate::text::try_written(|out| write_value_repr(value, out, unassigned))
}

pub(crate) fn try_quoted_3_9(text: &Text) -> Result<String, TryReserveError> {
    crate::text::try_written(|out| text.write_repr(out, unassigned))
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

/// Python 3.9's `str`, which escapes the code points of [`UNASSIGNED`] inside a list or an object.
pub fn str_3_9(value: &Value) -> Text {
    try_str_3_9(value).unwrap_or_else(no_memory)
}

pub(crate) fn try_str_3_9(value: &Value) -> Result<Text, TryReserveError> {
    match value {
        Value::String(text) => text.try_clone(),
        _ => Ok(Text::from(try_repr_3_9(value)?)),
    }
}

/// `iterated` is the members a Python iteration over the JSON value `value` gives: an array's elements,
/// borrowed, an object's keys as strings, or a string's code points as strings of one each; `None` for a
/// number, a boolean or null, which Python cannot iterate.
pub fn iterated(value: &Value) -> Option<std::borrow::Cow<'_, [Value]>> {
    try_iterated(value).unwrap_or_else(no_memory)
}

pub(crate) fn try_iterated(value: &Value) -> Result<Option<Cow<'_, [Value]>>, TryReserveError> {
    let mut items = Vec::new();
    match value {
        Value::Array(items) => return Ok(Some(Cow::Borrowed(items))),
        Value::Object(object) => {
            items.try_reserve_exact(object.len())?;
            for (key, _) in object.iter() {
                items.push(Value::String(key.try_clone()?));
            }
        }
        Value::String(text) => {
            items.try_reserve_exact(text.len())?;
            for code in text.code_points() {
                let mut item = Text::new();
                item.try_reserve(4)?;
                item.push_code_point(code).expect("a code point of a text");
                items.push(Value::String(item));
            }
        }
        _ => return Ok(None),
    }
    Ok(Some(Cow::Owned(items)))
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
    try_hex(bytes).unwrap_or_else(no_memory)
}

pub(crate) fn try_hex(bytes: &[u8]) -> Result<String, TryReserveError> {
    const DIGITS: &[u8; 16] = b"0123456789abcdef";
    let mut text = String::new();
    text.try_reserve_exact(bytes.len().saturating_mul(2))?;
    for &byte in bytes {
        text.push(char::from(DIGITS[usize::from(byte >> 4)]));
        text.push(char::from(DIGITS[usize::from(byte & 15)]));
    }
    Ok(text)
}

pub fn returncode(status: ExitStatus) -> i32 {
    status
        .code()
        .or_else(|| status.signal().map(|signal| -signal))
        .or_else(|| status.stopped_signal().map(|signal| -signal))
        .expect("a waited child exited, or a signal ended or stopped it")
}

/// A JSON number as Python compares it: an integer, with `false` as 0 and `true` as 1, or a float.
enum Number<'a> {
    Whole(Cow<'a, Integer>),
    Real(f64),
}

fn number(value: &Value) -> Option<Number<'_>> {
    match value {
        Value::Bool(flag) => Some(Number::Whole(Cow::Owned(Integer::from(u64::from(*flag))))),
        Value::Integer(integer) => Some(Number::Whole(Cow::Borrowed(integer))),
        Value::Float(float) => Some(Number::Real(*float)),
        _ => None,
    }
}

/// The order of the integer `whole` against the float `real` by their exact values: the float's whole
/// part is compared as an integer of every digit, then its fraction. `None` where `real` is `NaN`.
fn whole_against(whole: &Integer, real: f64) -> Result<Option<Ordering>, TryReserveError> {
    if real.is_nan() {
        return Ok(None);
    }
    if real.is_infinite() {
        return Ok(Some(if real > 0.0 {
            Ordering::Less
        } else {
            Ordering::Greater
        }));
    }
    let (negative, digits) = whole.parts();
    let magnitude = real.trunc().abs();
    let truncated = crate::text::try_format(format_args!("{magnitude:.0}"))?;
    let order = match (negative, real <= -1.0) {
        (true, false) => Ordering::Less,
        (false, true) => Ordering::Greater,
        (negative, _) => {
            let cmp = (digits.len(), digits).cmp(&(truncated.len(), truncated.as_str()));
            if negative { cmp.reverse() } else { cmp }
        }
    };
    Ok(Some(order.then_with(|| {
        0.0_f64
            .partial_cmp(&real.fract())
            .expect("a finite fraction")
    })))
}

fn compare(left: &Number<'_>, right: &Number<'_>) -> Result<Option<Ordering>, TryReserveError> {
    match (left, right) {
        (Number::Whole(left), Number::Whole(right)) => Ok(Some(left.cmp(right))),
        (Number::Real(left), Number::Real(right)) => Ok(left.partial_cmp(right)),
        (Number::Whole(left), Number::Real(right)) => whole_against(left, *right),
        (Number::Real(left), Number::Whole(right)) => {
            Ok(whole_against(right, *left)?.map(Ordering::reverse))
        }
    }
}

/// `equal` is Python's `left == right` for JSON values. Integers, floats and booleans are numbers and
/// compare by exact value, so `1`, `1.0` and `true` are equal, and `NaN` is unequal to every value.
/// Texts compare by code point, arrays member by member in order, objects by their members in any key
/// order, and `null` equals itself. Members of arrays and objects compare by [`same`]. Two values of
/// different groups among number, text, array, object and `null` are unequal.
///
/// The comparison holds the containers it has entered on the heap, so two values of any nesting
/// compare on the same stack.
pub fn equal(left: &Value, right: &Value) -> bool {
    try_equal(left, right).unwrap_or_else(no_memory)
}

pub(crate) fn try_equal(left: &Value, right: &Value) -> Result<bool, TryReserveError> {
    alike(left, right, false)
}

/// `same` is the equality Python applies to the members of two containers and to a member tested with
/// `in`: one object equals itself before any comparison, and [`equal`] decides the rest. `json.loads`
/// gives every `NaN` of its documents as one float object, so two `NaN` members are the same.
pub fn same(left: &Value, right: &Value) -> bool {
    try_same(left, right).unwrap_or_else(no_memory)
}

pub(crate) fn try_same(left: &Value, right: &Value) -> Result<bool, TryReserveError> {
    alike(left, right, true)
}

/// The pairs of members still to compare in two containers of one length.
enum Pairs<'a, Members> {
    /// The items of two arrays, place by place.
    Items(std::iter::Zip<std::slice::Iter<'a, Value>, std::slice::Iter<'a, Value>>),
    /// The members of the left object, and the right object that is searched for each key.
    Members(Members, &'a Object),
}

/// Whether `left` and `right` are the same, when `member` holds, or equal. The members of two
/// containers are compared as the same, each pair in the order of the left container, and the first
/// pair that differs decides. `open` holds the containers entered and not yet compared to their end,
/// the innermost last.
fn alike(left: &Value, right: &Value, member: bool) -> Result<bool, TryReserveError> {
    let nan = |value: &Value| matches!(value, Value::Float(float) if float.is_nan());
    let mut open = Vec::new();
    let (mut left, mut right, mut member) = (left, right, member);
    loop {
        let matched = match (left, right) {
            _ if member && nan(left) && nan(right) => true,
            (Value::Object(left), Value::Object(right)) => {
                let matched = left.len() == right.len();
                if matched && !left.is_empty() {
                    open.try_reserve(1)?;
                    open.push(Pairs::Members(left.iter(), right));
                }
                matched
            }
            (Value::Array(left), Value::Array(right)) => {
                let matched = left.len() == right.len();
                if matched && !left.is_empty() {
                    open.try_reserve(1)?;
                    open.push(Pairs::Items(left.iter().zip(right)));
                }
                matched
            }
            (Value::String(left), Value::String(right)) => left == right,
            (Value::Null, Value::Null) => true,
            _ => match (number(left), number(right)) {
                (Some(left), Some(right)) => compare(&left, &right)? == Some(Ordering::Equal),
                _ => false,
            },
        };
        if !matched {
            return Ok(false);
        }
        member = true;
        (left, right) = loop {
            let pair = match open.last_mut() {
                None => return Ok(true),
                Some(Pairs::Items(items)) => items.next(),
                Some(Pairs::Members(members, other)) => match members.next() {
                    Some((key, value)) => match other.get_text(key) {
                        Some(found) => Some((value, found)),
                        None => return Ok(false),
                    },
                    None => None,
                },
            };
            let Some(pair) = pair else {
                open.pop();
                continue;
            };
            break pair;
        };
    }
}

/// `less` is Python's `left < right` for JSON values, `None` where Python raises its type error. Texts
/// order by code point. Integers, floats and booleans are numbers and order by exact value, and a
/// comparison with `NaN` is false. Arrays order by their first pair of members that differ under
/// [`same`], which is then the pair ordered, and where every pair is the same the shorter array is the
/// lesser. A pair with an object or `null` on either side, and a pair of two different groups among
/// number, text and array, raise the type error.
pub fn less(left: &Value, right: &Value) -> Option<bool> {
    try_less(left, right).unwrap_or_else(no_memory)
}

pub(crate) fn try_less(left: &Value, right: &Value) -> Result<Option<bool>, TryReserveError> {
    let (mut left, mut right) = (left, right);
    'pair: loop {
        match (left, right) {
            (Value::String(left), Value::String(right)) => return Ok(Some(left < right)),
            (Value::Array(items), Value::Array(others)) => {
                for (one, other) in items.iter().zip(others) {
                    if !try_same(one, other)? {
                        (left, right) = (one, other);
                        continue 'pair;
                    }
                }
                return Ok(Some(items.len() < others.len()));
            }
            _ => {
                return match (number(left), number(right)) {
                    (Some(left), Some(right)) => {
                        Ok(Some(compare(&left, &right)? == Some(Ordering::Less)))
                    }
                    _ => Ok(None),
                };
            }
        }
    }
}

/// `sorted` orders `items` by [`less`] in the steps by which CPython 3.9 sorts a list of fewer than
/// 64 items: the run at the start, which is reversed where it strictly descends, then each later
/// item placed by a binary search for the last position it is not below. Where the items have one
/// order the result is the list Python's `sorted` gives, equal items in their first order.
///
/// A `NaN` is below and above no number, so with one among the items the result depends on which
/// pairs are compared, and so does whether two items without an order ever meet. These steps compare
/// the pairs CPython compares, so a list of fewer than 64 items gets CPython's result, `NaN` or not.
/// CPython merges runs from 64 items on, so a longer list that holds a `NaN` can get another order
/// here than CPython's, and where its items are arrays a type error that CPython's merge passes by,
/// or the reverse.
///
/// Both statements of CPython's result hold where CPython completes each comparison. CPython raises
/// a recursion error on a comparison of arrays nested past its recursion limit, which depends on the
/// interpreter's settings and its call stack; `less` compares such arrays.
///
/// # Errors
///
/// The first compared pair `less` cannot order, as the two items of the list themselves.
pub fn sorted<T: Borrow<Value>>(mut items: Vec<T>) -> Result<Vec<T>, Unordered<T>> {
    match order(&mut items) {
        Ok(()) => Ok(items),
        Err((later, earlier)) => {
            // `later` is the higher index, so its removal leaves the item at `earlier` in place.
            let later = items.swap_remove(later);
            let earlier = items.swap_remove(earlier);
            Err(Unordered { later, earlier })
        }
    }
}

/// Two items of a list that [`less`] cannot order, by their places in the list when [`sorted`]
/// compared them.
#[derive(Debug, PartialEq)]
pub struct Unordered<T> {
    pub later: T,
    pub earlier: T,
}

/// Orders `items` in place by the steps of [`sorted`].
///
/// # Errors
///
/// The places of the first compared pair `less` cannot order: the later item's, which is the higher,
/// then the earlier item's.
fn order<T: Borrow<Value>>(items: &mut [T]) -> Result<(), (usize, usize)> {
    let below = |items: &[T], later: usize, earlier: usize| {
        less(items[later].borrow(), items[earlier].borrow()).ok_or((later, earlier))
    };
    if items.len() < 2 {
        return Ok(());
    }
    let mut run = 2;
    if below(items, 1, 0)? {
        while run < items.len() && below(items, run, run - 1)? {
            run += 1;
        }
        items[..run].reverse();
    } else {
        while run < items.len() && !below(items, run, run - 1)? {
            run += 1;
        }
    }
    for placed in run..items.len() {
        let (mut low, mut high) = (0, placed);
        while low < high {
            let middle = low + (high - low) / 2;
            if below(items, placed, middle)? {
                high = middle;
            } else {
                low = middle + 1;
            }
        }
        items[low..=placed].rotate_right(1);
    }
    Ok(())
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

/// The decimal digits (category `Nd`) that Unicode assigned after 13.0, the version of Python 3.9's
/// tables, which the crate's Unicode 16.0 tables hold among their digits.
const LATER_DIGITS: [(u32, u32); 10] = [
    (0x10d40, 0x10d49),
    (0x116d0, 0x116e3),
    (0x11bf0, 0x11bf9),
    (0x11f50, 0x11f59),
    (0x16130, 0x16139),
    (0x16ac0, 0x16ac9),
    (0x16d70, 0x16d79),
    (0x1ccf0, 0x1ccf9),
    (0x1e4f0, 0x1e4f9),
    (0x1e5f1, 0x1e5fa),
];

/// [`LATER_DIGITS`] as the ranges of a regular-expression class.
fn later_ranges() -> String {
    LATER_DIGITS
        .iter()
        .map(|(low, high)| format!(r"\x{{{low:x}}}-\x{{{high:x}}}"))
        .collect()
}

/// The regular-expression class of the decimal digits of Unicode 13.0, which `\d` matches in a `str`
/// pattern of Python 3.9: the crate's `\d` without the digits assigned later.
pub(crate) static DIGIT: LazyLock<String> =
    LazyLock::new(|| format!(r"[\d--[{}]]", later_ranges()));

/// The crate's word class limited to the code points that Unicode 13.0 had assigned, the members of
/// `\w` in a `str` pattern of Python 3.9. The class `\p{age:13.0}` holds each code point assigned in
/// Unicode 13.0 or in a version before it, so a letter, a number or a decimal digit that Unicode
/// assigned later stands outside this class.
pub(crate) static WORD: LazyLock<String> =
    LazyLock::new(|| format!(r"[{}&&\p{{age:13.0}}]", crate::classes::WORD));

static WORD_CLASS: LazyLock<Class> = LazyLock::new(|| Class::new(&WORD));

/// Whether `c` is a member of [`WORD`].
pub(crate) fn is_word(c: char) -> bool {
    if c.is_ascii() {
        c.is_ascii_alphanumeric() || c == '_'
    } else {
        WORD_CLASS.contains(c)
    }
}

static ASSIGNED_CLASS: LazyLock<Class> = LazyLock::new(|| Class::new(r"\p{age:13.0}"));

/// Returns `true` when `c` continues an identifier of Python 3.9: `c` is in `XID_Continue` and
/// Unicode 13.0, the version of that interpreter's tables, had assigned it. U+200C, U+200D, U+30FB
/// and U+FF65 joined `XID_Continue` after Unicode 13.0, so the function returns `false` for them.
pub(crate) fn continues_identifier(c: char) -> bool {
    if c.is_ascii() {
        c.is_ascii_alphanumeric() || c == '_'
    } else {
        unicode_ident::is_xid_continue(c)
            && ASSIGNED_CLASS.contains(c)
            && !matches!(c, '\u{200c}' | '\u{200d}' | '\u{30fb}' | '\u{ff65}')
    }
}

/// Returns `true` when `c` starts an identifier of Python 3.9: `c` is `_`, or is in `XID_Start`
/// and Unicode 13.0 had assigned it.
pub(crate) fn starts_identifier(c: char) -> bool {
    c == '_' || (unicode_ident::is_xid_start(c) && ASSIGNED_CLASS.contains(c))
}

/// Whether `code` is a decimal digit that Unicode assigned after 13.0, which Python 3.9 reads as no
/// digit.
pub(crate) fn is_later_digit(code: u32) -> bool {
    LATER_DIGITS
        .iter()
        .any(|&(low, high)| (low..=high).contains(&code))
}

/// `text` with each non-ASCII decimal digit of Unicode 13.0 written as the ASCII digit of its value, the
/// form in which Python 3.9's `int` reads a string's digits. A digit that Unicode assigned later stays
/// as it is, so [`int`] refuses the text that holds it.
pub fn ascii_digits(text: &str) -> String {
    text.chars()
        .map(|c| match digit_value(c) {
            Some(value) if !c.is_ascii() && !is_later_digit(u32::from(c)) => {
                char::from_digit(value, 10).unwrap_or(c)
            }
            _ => c,
        })
        .collect()
}

/// `int_text` calls [`int`] after [`ascii_digits`] converts each Unicode 13.0 decimal digit to its
/// ASCII equivalent.
pub fn int_text(text: &str) -> Result<Integer, String> {
    int(&Value::String(Text::from(ascii_digits(text).as_str()))).map_err(|error| {
        if error.starts_with("invalid literal") {
            let quoted = Text::from(text).repr();
            format!("invalid literal for int() with base 10: {quoted}")
        } else {
            error
        }
    })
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
pub(crate) mod tests;
