//! Judges treat a missing member as JSON `null` in ledger rows and evidence files.
//!
//! A count is a nonnegative integer of at most [`MAX_INTEGER_DIGITS`] decimal digits, the most the JSON
//! reader takes: [`Count`] stores values up to 2^64 - 1 as a `u64` and larger values as the record's
//! [`Integer`]. A [`Sum`] of counts is exact up to that many digits.

use std::cmp::Ordering;
use std::fmt;

use crate::json::{Integer, MAX_INTEGER_DIGITS, Object, Text, Value};
use crate::python;
use crate::text::text;

use super::{INVALID, Verdict};

static NULL: Value = Value::Null;

/// A count of a record or a floor of a row: an integer of at least 0.
#[derive(Clone, Debug, PartialEq, Eq, PartialOrd, Ord)]
pub struct Count(Width);

/// `Wide` holds an integer above 2^64 - 1 alone, so the derived order is the numeric one.
#[derive(Clone, Debug, PartialEq, Eq, PartialOrd, Ord)]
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
        match &self.0 {
            Width::Narrow(number) => Integer::from(*number),
            Width::Wide(integer) => integer.clone(),
        }
    }

    pub fn plus(&self, other: &Self) -> Sum {
        total([self, other])
    }

    pub fn at_most_times(&self, base: &Self, factor: u32) -> bool {
        if let (Some(count), Some(base)) = (self.narrow(), base.narrow()) {
            return u128::from(count) <= u128::from(base) * u128::from(factor);
        }
        let (count, product) = (self.to_string(), scaled(&base.to_string(), factor));
        (count.len(), count.as_str()) <= (product.len(), product.as_str())
    }
}

/// `scaled` returns the shortest decimal representation of `digits` times `factor`.
fn scaled(digits: &str, factor: u32) -> String {
    let mut product = Vec::with_capacity(digits.len() + 10);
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
    let product = String::from_utf8(product).expect("digits are ASCII");
    match product.trim_start_matches('0') {
        "" => "0".to_owned(),
        trimmed => trimmed.to_owned(),
    }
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
    let integer = whole(value)?;
    let digits = integer.to_string();
    match digits.parse() {
        Ok(number) => Some(Count(Width::Narrow(number))),
        Err(_) if digits.starts_with('-') => None,
        Err(_) => Some(Count(Width::Wide(integer.clone()))),
    }
}

pub fn equals(value: &Value, number: u64) -> bool {
    natural(value).is_some_and(|count| count == number)
}

pub fn is_text(value: &Value, expected: &str) -> bool {
    string(value).is_some_and(|text| *text == expected)
}

pub fn cut(text: &Text, most: usize) -> Text {
    Text::from_code_points(text.code_points().take(most)).expect("the code points of a text")
}

/// `shown` writes `null` as `None`, a boolean as `True` or `False`, a string between quotes, and a list
/// or an object with its members in document order. A code point that Unicode 13.0 leaves unassigned
/// stands as its `\u` or `\U` escape.
pub fn shown(value: &Value) -> String {
    python::repr_3_9(value)
}

/// `quoted` writes `text` as [`shown`] writes a string.
pub fn quoted(text: &Text) -> String {
    python::repr_3_9(&Value::String(text.clone()))
}

/// `named` writes a string as it stands and every other value as [`shown`] writes it.
pub fn named(value: &Value) -> Text {
    python::str_3_9(value)
}

/// `fault` is the `INVALID` verdict for a failure of the judge's own run, with the detail
/// `judge fault: <what>`.
pub fn fault(what: &str) -> Verdict {
    Verdict::new(INVALID, text!("judge fault: ", what))
}

/// `counted` reads `value`, the member `key` of the record `what`, as a count.
///
/// # Errors
///
/// When [`natural`] returns `None`, `counted` returns an `INVALID` verdict that quotes `value`.
pub fn counted(value: &Value, key: &Text, what: &Text) -> Result<Count, Verdict> {
    natural(value).ok_or_else(|| {
        let detail = text!(
            what,
            " records ",
            key,
            " as ",
            shown(value),
            ", which is no count"
        );
        Verdict::new(INVALID, detail)
    })
}

/// A non-object `entry` produces an `INVALID` verdict.
pub fn count(entry: &Value, key: &str, what: &Text) -> Result<Count, Verdict> {
    counted(member(entry, key), &Text::from(key), what)
}

/// `total` is the sum of `counts`. It adds the counts above 2^64 - 1 in ascending order.
pub fn total<'a>(counts: impl IntoIterator<Item = &'a Count>) -> Sum {
    let (mut narrow, mut wide) = (0_u128, Vec::new());
    for count in counts {
        match &count.0 {
            Width::Narrow(number) => {
                let sum = narrow.checked_add(u128::from(*number));
                narrow = sum.expect("memory holds fewer than 2^64 counts");
            }
            Width::Wide(integer) => wide.push(integer),
        }
    }
    if let (true, Ok(sum)) = (wide.is_empty(), u64::try_from(narrow)) {
        return Sum(Some(Count::from(sum)));
    }
    wide.sort();
    let narrow = Integer::from_digits(false, &narrow.to_string());
    let sum = narrow.and_then(|narrow| Integer::sum(std::iter::once(&narrow).chain(wide)));
    Sum(sum.map(|sum| Count(Width::Wide(sum))))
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
        self.0.as_ref().ok_or_else(|| {
            fault(&format!(
                "ValueError: Exceeds the limit ({MAX_INTEGER_DIGITS}) for integer string \
                 conversion; use sys.set_int_max_str_digits() to increase the limit"
            ))
        })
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
