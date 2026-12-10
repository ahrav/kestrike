//! Judges treat a missing member as JSON `null` in ledger rows and evidence files.
//!
//! A count is a nonnegative integer of at most [`MAX_INTEGER_DIGITS`] decimal digits, the most the JSON
//! reader takes: [`Count`] stores values up to 2^64 - 1 as a `u64` and larger values as the record's
//! [`Integer`]. A [`Sum`] of counts is exact up to that many digits.

use std::cmp::Ordering;
use std::fmt;

use crate::json::{Integer, MAX_INTEGER_DIGITS, Object, Text, Value};
use crate::python;
use crate::text::{TryPiece, no_memory, try_format, try_text};
use crate::tools::chaos_validate_contract::fallible;

use super::{INVALID, Verdict};

static NULL: Value = Value::Null;

/// A count of a record or a floor of a row: an integer of at least 0.
#[derive(Debug, PartialEq, Eq, PartialOrd, Ord)]
pub struct Count(Width);

impl Clone for Count {
    fn clone(&self) -> Self {
        self.try_clone().unwrap_or_else(no_memory)
    }
}

impl TryPiece for Count {
    fn try_push_to(&self, text: &mut Text) -> Result<(), std::collections::TryReserveError> {
        match &self.0 {
            Width::Narrow(number) => number.try_push_to(text),
            Width::Wide(integer) => integer.try_push_to(text),
        }
    }
}

/// `Wide` holds an integer above 2^64 - 1 alone, so the derived order is the numeric one.
#[derive(Debug, PartialEq, Eq, PartialOrd, Ord)]
enum Width {
    Narrow(u64),
    Wide(Integer),
}

impl Count {
    pub const ZERO: Self = Self(Width::Narrow(0));

    /// `narrow` is the count as a `u64`, and `None` for a count above 2^64 - 1.
    pub fn narrow(&self) -> Option<u64> {
        match &self.0 {
            Width::Narrow(number) => Some(*number),
            Width::Wide(_) => None,
        }
    }

    /// `capped` is the count cut at 2^64 - 1. A capped total of counts is the saturating sum of its
    /// capped counts.
    pub fn capped(&self) -> u64 {
        self.narrow().unwrap_or(u64::MAX)
    }

    pub fn integer(&self) -> Integer {
        self.try_integer().unwrap_or_else(no_memory)
    }

    pub(crate) fn try_clone(&self) -> Result<Self, Verdict> {
        Ok(match &self.0 {
            Width::Narrow(number) => Self::from(*number),
            Width::Wide(integer) => Self(Width::Wide(integer.try_clone()?)),
        })
    }

    pub(crate) fn try_integer(&self) -> Result<Integer, Verdict> {
        Ok(match &self.0 {
            Width::Narrow(number) => Integer::try_unsigned((*number).into())?,
            Width::Wide(integer) => integer.try_clone()?,
        })
    }

    pub(crate) fn try_plus(&self, other: &Self) -> Result<Sum, Verdict> {
        try_total([self, other])
    }

    pub fn plus(&self, other: &Self) -> Sum {
        self.try_plus(other).unwrap_or_else(no_memory)
    }

    pub fn at_most_times(&self, base: &Self, factor: u32) -> bool {
        self.try_at_most_times(base, factor)
            .unwrap_or_else(no_memory)
    }

    pub(crate) fn try_at_most_times(&self, base: &Self, factor: u32) -> Result<bool, Verdict> {
        if let (Some(count), Some(base)) = (self.narrow(), base.narrow()) {
            return Ok(u128::from(count) <= u128::from(base) * u128::from(factor));
        }
        if factor == 0 {
            return Ok(*self == 0);
        }
        let count = try_format(format_args!("{self}"))?;
        let product = scaled(&try_format(format_args!("{base}"))?, factor)?;
        Ok((count.len(), count.as_str()) <= (product.len(), product.as_str()))
    }
}

/// Multiplies canonical unsigned decimal digits by a positive factor.
fn scaled(digits: &str, factor: u32) -> Result<String, Verdict> {
    let mut product = Vec::new();
    product.try_reserve_exact(digits.len().saturating_add(10))?;
    let mut carry = 0_u64;
    for digit in digits.bytes().rev() {
        let step = u64::from(digit - b'0') * u64::from(factor) + carry;
        product.push(b'0' + (step % 10) as u8);
        carry = step / 10;
    }
    while carry > 0 {
        product.push(b'0' + (carry % 10) as u8);
        carry /= 10;
    }
    product.reverse();
    Ok(String::from_utf8(product).expect("digits are ASCII"))
}

impl From<u64> for Count {
    fn from(number: u64) -> Self {
        Self(Width::Narrow(number))
    }
}

impl fmt::Display for Count {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        match &self.0 {
            Width::Narrow(number) => number.fmt(f),
            Width::Wide(integer) => integer.fmt(f),
        }
    }
}

impl PartialEq<u64> for Count {
    fn eq(&self, other: &u64) -> bool {
        self.0 == Width::Narrow(*other)
    }
}

impl PartialOrd<u64> for Count {
    fn partial_cmp(&self, other: &u64) -> Option<Ordering> {
        Some(self.0.cmp(&Width::Narrow(*other)))
    }
}

/// A `value` that is no object gives `null` for every `key`.
pub fn member<'a>(value: &'a Value, key: &str) -> &'a Value {
    object(value).map_or(&NULL, |object| held(object, key))
}

pub fn held<'a>(object: &'a Object, key: &str) -> &'a Value {
    object.get(key).unwrap_or(&NULL)
}

pub fn object(value: &Value) -> Option<&Object> {
    match value {
        Value::Object(object) => Some(object),
        _ => None,
    }
}

pub fn string(value: &Value) -> Option<&Text> {
    match value {
        Value::String(text) => Some(text),
        _ => None,
    }
}

pub fn whole(value: &Value) -> Option<&Integer> {
    match value {
        Value::Integer(integer) => Some(integer),
        _ => None,
    }
}

/// `natural` reads a JSON integer of at least 0 as a count. The JSON reader bounds its width at
/// [`MAX_INTEGER_DIGITS`] decimal digits.
pub fn natural(value: &Value) -> Option<Count> {
    try_natural(value).unwrap_or_else(no_memory)
}

pub(crate) fn try_natural(value: &Value) -> Result<Option<Count>, Verdict> {
    let Some(integer) = whole(value) else {
        return Ok(None);
    };
    let (negative, digits) = integer.parts();
    if negative {
        return Ok(None);
    }
    Ok(Some(match digits.parse() {
        Ok(number) => Count(Width::Narrow(number)),
        Err(_) => Count(Width::Wide(integer.try_clone()?)),
    }))
}

pub fn equals(value: &Value, number: u64) -> bool {
    whole(value).is_some_and(|integer| {
        let (negative, digits) = integer.parts();
        !negative && digits.parse::<u64>() == Ok(number)
    })
}

pub fn is_text(value: &Value, expected: &str) -> bool {
    string(value).is_some_and(|text| *text == expected)
}

pub fn cut(text: &Text, most: usize) -> Text {
    try_cut(text, most).unwrap_or_else(no_memory)
}

pub(crate) fn try_cut(text: &Text, most: usize) -> Result<Text, Verdict> {
    Ok(text.try_prefix(most)?)
}

/// `shown` writes `null` as `None`, a boolean as `True` or `False`, a string between quotes, and a list
/// or an object with its members in document order. A code point that Unicode 13.0 leaves unassigned
/// stands as its `\u` or `\U` escape.
pub fn shown(value: &Value) -> String {
    try_shown(value).unwrap_or_else(no_memory)
}

pub(crate) fn try_shown(value: &Value) -> Result<String, Verdict> {
    Ok(python::try_repr_3_9(value)?)
}

/// `quoted` writes `text` as [`shown`] writes a string.
pub fn quoted(text: &Text) -> String {
    try_quoted(text).unwrap_or_else(no_memory)
}

pub(crate) fn try_quoted(text: &Text) -> Result<String, Verdict> {
    Ok(python::try_quoted_3_9(text)?)
}

/// `named` writes a string as it stands and every other value as [`shown`] writes it.
pub fn named(value: &Value) -> Text {
    try_named(value).unwrap_or_else(no_memory)
}

pub(crate) fn try_named(value: &Value) -> Result<Text, Verdict> {
    Ok(python::try_str_3_9(value)?)
}

/// `fault` is the `INVALID` verdict for a failure of the judge's own run, with the detail
/// `judge fault: <what>`.
pub fn fault(what: &str) -> Verdict {
    if what == "MemoryError: " {
        return Verdict::memory();
    }
    match fallible(|| try_text!("judge fault: ", what)) {
        Ok(detail) => Verdict::new(INVALID, detail),
        Err(error) => error.into(),
    }
}

/// `counted` reads `value`, the member `key` of the record `what`, as a count.
///
/// # Errors
///
/// When [`natural`] returns `None`, `counted` returns an `INVALID` verdict that quotes `value`.
pub fn counted(value: &Value, key: &Text, what: &Text) -> Result<Count, Verdict> {
    fallible(|| {
        if let Some(natural) = try_natural(value)? {
            return Ok(natural);
        }
        let detail = try_text!(
            what,
            " records ",
            key,
            " as ",
            try_shown(value)?,
            ", which is no count"
        )?;
        Err(Verdict::new(INVALID, detail))
    })
}

/// A non-object `entry` produces an `INVALID` verdict.
pub fn count(entry: &Value, key: &str, what: &Text) -> Result<Count, Verdict> {
    counted(member(entry, key), &fallible(|| try_text!(key))?, what)
}

/// `total` is the sum of `counts`. It adds the counts above 2^64 - 1 in ascending order.
pub fn total<'a>(counts: impl IntoIterator<Item = &'a Count>) -> Sum {
    try_total(counts).unwrap_or_else(no_memory)
}

pub(crate) fn try_total<'a>(counts: impl IntoIterator<Item = &'a Count>) -> Result<Sum, Verdict> {
    let (mut narrow, mut wide) = (0_u128, Vec::new());
    for count in counts {
        match &count.0 {
            Width::Narrow(number) => {
                let sum = narrow.checked_add(u128::from(*number));
                narrow = sum.expect("memory holds fewer than 2^64 counts");
            }
            Width::Wide(integer) => {
                wide.try_reserve(1)?;
                wide.push(integer);
            }
        }
    }
    if let (true, Ok(sum)) = (wide.is_empty(), u64::try_from(narrow)) {
        return Ok(Sum(Some(Count::from(sum))));
    }
    wide.sort_unstable();
    let mut sum = Integer::try_unsigned(narrow)?;
    for integer in wide {
        let Some(next) = sum.try_add_magnitudes(integer)? else {
            return Ok(Sum(None));
        };
        sum = next;
    }
    Ok(Sum(Some(Count(Width::Wide(sum)))))
}

/// A sum of counts. A sum of more than [`MAX_INTEGER_DIGITS`] decimal digits holds no digits and
/// compares above every count.
#[derive(Clone, Debug)]
pub struct Sum(Option<Count>);

impl Sum {
    /// `exact` is the sum as a count, and `None` for a sum of more than [`MAX_INTEGER_DIGITS`] digits.
    pub fn exact(&self) -> Option<&Count> {
        self.0.as_ref()
    }

    /// `capped` is the sum cut at 2^64 - 1, as a sweep prints a total.
    pub fn capped(&self) -> u64 {
        self.0.as_ref().map_or(u64::MAX, Count::capped)
    }

    /// `printed` is the sum that a detail prints.
    ///
    /// # Errors
    ///
    /// `printed` returns the `INVALID` verdict of a judge fault for a sum of more than
    /// [`MAX_INTEGER_DIGITS`] digits, with the words of the `ValueError` that Python 3.9 raises when
    /// it writes such an integer in decimal.
    pub fn printed(&self) -> Result<&Count, Verdict> {
        if let Some(count) = self.exact() {
            return Ok(count);
        }
        let words = fallible(|| {
            try_format(format_args!(
                "ValueError: Exceeds the limit ({MAX_INTEGER_DIGITS}) for integer string \
             conversion; use sys.set_int_max_str_digits() to increase the limit"
            ))
        })?;
        Err(fault(&words))
    }
}

impl PartialEq<Count> for Sum {
    fn eq(&self, other: &Count) -> bool {
        self.0.as_ref() == Some(other)
    }
}

impl PartialOrd<Count> for Sum {
    fn partial_cmp(&self, other: &Count) -> Option<Ordering> {
        let exact = self.0.as_ref().map(|sum| sum.cmp(other));
        Some(exact.unwrap_or(Ordering::Greater))
    }
}
