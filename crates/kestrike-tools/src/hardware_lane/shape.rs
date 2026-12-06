//! The operations of Python's object model that the manifest check applies to a decoded JSON value, and
//! the [`Fault`] for a kind of value Python raises an error on at that operation.
//!
//! An object acts as a dict, an array as a list and a string as a `str` of code points. A number, a
//! boolean and null are neither iterable nor keyed, and an array or an object is no set member or key.
//!
//! An iteration and a test of a set read the value where it stands, one item at a time: an object's key,
//! an array's item, a string's code point. Each runs in memory that is independent of the count of the
//! value's items.

use std::fmt;

use crate::json::{Integer, Object, Value};
use crate::python::{self, repr};
use crate::text::Text;

/// The [`kind`] of a string.
const STRING: &str = "a string";

/// The kind of `value`, with its article, as a fault's statement names it.
pub(super) fn kind(value: &Value) -> &'static str {
    match value {
        Value::Object(_) => "an object",
        Value::Array(_) => "an array",
        Value::String(_) => STRING,
        Value::Integer(_) => "an integer",
        Value::Float(_) => "a float",
        Value::Bool(_) => "a boolean",
        Value::Null => "null",
    }
}

/// A value of a kind Python cannot read at an operation of the check. Each variant but the last two holds
/// the value's [`kind`].
#[derive(Clone, Debug, PartialEq, Eq)]
pub(super) enum Fault {
    /// A value read by key or by a method of a dict.
    Keyed(&'static str),
    /// A value iterated or tested for a member.
    Iterated(&'static str),
    /// A value used as a set member or a key.
    Hashed(&'static str),
    /// A value whose items are counted.
    Counted(&'static str),
    /// A value read by a method of a string.
    Text(&'static str),
    /// A key the indexed object lacks, as its repr. Its text words the absence for a profile's
    /// roles, so a caller that indexes another object words the absence itself.
    Absent(String),
    /// An integer whose value rounds past the largest finite double.
    Overflow,
}

impl fmt::Display for Fault {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self {
            Self::Keyed(kind) => write!(f, "{kind} stands where an object is read by key"),
            Self::Iterated(kind) => write!(f, "{kind} stands where items are read"),
            Self::Hashed(kind) => write!(f, "{kind} stands where a key or a set member is read"),
            Self::Counted(kind) => write!(f, "{kind} stands where items are counted"),
            Self::Text(kind) => write!(f, "{kind} stands where a string is read"),
            Self::Absent(key) => write!(f, "no role {key} stands in the profile's roles"),
            Self::Overflow => {
                write!(
                    f,
                    "an integer too large for a float stands where a finite number is read"
                )
            }
        }
    }
}

/// A value the check iterates, read where it stands: an object by its keys, an array by its items and a
/// string by its code points.
#[derive(Clone, Copy)]
enum Iterable<'a> {
    Keys(&'a Object),
    Entries(&'a [Value]),
    CodePoints(&'a Text),
}

impl<'a> Iterable<'a> {
    fn of(value: &'a Value) -> Result<Self, Fault> {
        match value {
            Value::Object(object) => Ok(Self::Keys(object)),
            Value::Array(entries) => Ok(Self::Entries(entries)),
            Value::String(text) => Ok(Self::CodePoints(text)),
            _ => Err(Fault::Iterated(kind(value))),
        }
    }

    fn iter(self) -> impl Iterator<Item = Item<'a>> {
        match self {
            Self::Keys(object) => Items::Keys(object.iter().map(|(key, _)| Item::Key(key))),
            Self::Entries(entries) => Items::Entries(entries.iter().map(Item::Entry)),
            Self::CodePoints(text) => Items::CodePoints(text.code_points().map(Item::CodePoint)),
        }
    }
}

/// The iteration of an [`Iterable`], over the one kind of value it reads.
enum Items<Keys, Entries, CodePoints> {
    Keys(Keys),
    Entries(Entries),
    CodePoints(CodePoints),
}

impl<'a, Keys, Entries, CodePoints> Iterator for Items<Keys, Entries, CodePoints>
where
    Keys: Iterator<Item = Item<'a>>,
    Entries: Iterator<Item = Item<'a>>,
    CodePoints: Iterator<Item = Item<'a>>,
{
    type Item = Item<'a>;

    fn next(&mut self) -> Option<Item<'a>> {
        match self {
            Self::Keys(keys) => keys.next(),
            Self::Entries(entries) => entries.next(),
            Self::CodePoints(codes) => codes.next(),
        }
    }
}

/// One item of an iteration: an object's key, an array's item, or one code point of a string, which the
/// check reads as a string of that code point.
#[derive(Clone, Copy, Debug, PartialEq)]
pub(super) enum Item<'a> {
    Key(&'a Text),
    Entry(&'a Value),
    CodePoint(u32),
}

/// The code point `text` is, where it holds exactly one.
fn sole(text: &str) -> Option<u32> {
    let mut codes = text.chars();
    match (codes.next(), codes.next()) {
        (Some(code), None) => Some(u32::from(code)),
        _ => None,
    }
}

impl<'a> Item<'a> {
    /// `is` is `item == name`. An item that is no string equals no name.
    fn is(self, name: &str) -> bool {
        match self {
            Self::Key(text) | Self::Entry(Value::String(text)) => text == &name,
            Self::Entry(_) => false,
            Self::CodePoint(code) => sole(name) == Some(code),
        }
    }

    /// The object the item is, where the check reads it by key or calls a method of a dict.
    pub(super) fn object(self) -> Result<&'a Object, Fault> {
        match self {
            Self::Entry(value) => object(value),
            Self::Key(_) | Self::CodePoint(_) => Err(Fault::Keyed(STRING)),
        }
    }

    /// `starts_with` is `item.startswith(prefix)`.
    pub(super) fn starts_with(self, prefix: &str) -> Result<bool, Fault> {
        match self {
            Self::Key(text) | Self::Entry(Value::String(text)) => {
                Ok(text.as_bytes().starts_with(prefix.as_bytes()))
            }
            Self::Entry(other) => Err(Fault::Text(kind(other))),
            Self::CodePoint(code) => Ok(prefix.is_empty() || sole(prefix) == Some(code)),
        }
    }
}

/// `items` is the iteration of `value`: an object's keys, an array's items and a string's code points, each
/// read when the iteration reaches it.
pub(super) fn items(value: &Value) -> Result<impl Iterator<Item = Item<'_>>, Fault> {
    Iterable::of(value).map(Iterable::iter)
}

/// `set(value)`, read where the value stands: each test of the set iterates the value's items. Every item
/// is one a set holds, since [`members`] refuses an array that holds an array or an object.
#[derive(Clone, Copy)]
pub(super) struct Members<'a>(Iterable<'a>);

/// `keys` is `set(object)`: an object's keys.
pub(super) fn keys(object: &Object) -> Members<'_> {
    Members(Iterable::Keys(object))
}

/// `members` is `set(value)`: an object's keys, an array's items and a string's code points. A number, a
/// boolean or null is the fault [`Fault::Iterated`]. An array is read to its end, and its first item that
/// is an array or an object is the fault [`Fault::Hashed`]; a key and a code point are strings, which a
/// set holds.
pub(super) fn members(value: &Value) -> Result<Members<'_>, Fault> {
    let read = Iterable::of(value)?;
    if let Iterable::Entries(entries) = read {
        let unhashable = entries
            .iter()
            .find(|entry| matches!(entry, Value::Array(_) | Value::Object(_)));
        if let Some(entry) = unhashable {
            return Err(Fault::Hashed(kind(entry)));
        }
    }
    Ok(Members(read))
}

impl Members<'_> {
    /// Whether `name` is a member. A string is read only for a name of one code point, since no other
    /// name is a member of it.
    pub(super) fn holds(self, name: &str) -> bool {
        match self.0 {
            Iterable::CodePoints(_) if sole(name).is_none() => false,
            read => read.iter().any(|item| item.is(name)),
        }
    }

    /// Whether every name is a member.
    pub(super) fn holds_all(self, names: &[&str]) -> bool {
        names.iter().all(|name| self.holds(name))
    }

    /// Whether every member is one of `names`.
    pub(super) fn within(self, names: &[&str]) -> bool {
        self.0
            .iter()
            .all(|item| names.iter().any(|name| item.is(name)))
    }
}

/// The object `value` is, where the check reads it by key or calls a method of a dict.
pub(super) fn object(value: &Value) -> Result<&Object, Fault> {
    match value {
        Value::Object(object) => Ok(object),
        _ => Err(Fault::Keyed(kind(value))),
    }
}

/// `get` is `value.get(key)`.
pub(super) fn get<'a>(value: &'a Value, key: &str) -> Result<Option<&'a Value>, Fault> {
    object(value).map(|object| object.get(key))
}

/// `index_by` is `object[key]` for a key of any kind; it gives the key's text beside the value.
pub(super) fn index_by<'a>(
    object: &'a Object,
    key: &'a Value,
) -> Result<(&'a Text, &'a Value), Fault> {
    match key {
        Value::String(text) => object
            .get_text(text)
            .map(|value| (text, value))
            .ok_or_else(|| Fault::Absent(text.repr())),
        Value::Array(_) | Value::Object(_) => Err(Fault::Hashed(kind(key))),
        _ => Err(Fault::Absent(repr(key))),
    }
}

/// `contains` is `item in value`: a key of an object, an item of an array equal to `item`, and a substring
/// of a string.
pub(super) fn contains(value: &Value, item: &str) -> Result<bool, Fault> {
    match value {
        Value::Object(object) => Ok(object.get(item).is_some()),
        Value::Array(items) => Ok(items
            .iter()
            .any(|entry| matches!(entry, Value::String(text) if text == &item))),
        Value::String(text) => Ok(substring(text, item)),
        _ => Err(Fault::Iterated(kind(value))),
    }
}

/// Whether `item` stands inside `text`. A text's bytes are UTF-8 with a surrogate in its three-byte form, so
/// a run of bytes equal to `item`'s starts and ends at code points.
fn substring(text: &Text, item: &str) -> bool {
    let needle = item.as_bytes();
    needle.is_empty()
        || text
            .as_bytes()
            .windows(needle.len())
            .any(|window| window == needle)
}

/// `count` is `len(value)`, which counts a string's code points.
pub(super) fn count(value: &Value) -> Result<usize, Fault> {
    python::len(value).ok_or(Fault::Counted(kind(value)))
}

/// `is_integer` is `isinstance(value, int)`, which holds for a boolean.
pub(super) fn is_integer(value: &Value) -> bool {
    matches!(value, Value::Integer(_) | Value::Bool(_))
}

/// `limit` is `isinstance(value, (int, float)) and not isinstance(value, bool) and math.isfinite(value)`
/// followed by `value > 0` where `positive` holds and `value >= 0` otherwise. An integer converts to the
/// nearest double, ties to even, for `math.isfinite`, and one whose value rounds past the largest finite
/// double is a [`Fault::Overflow`].
pub(super) fn limit(value: &Value, positive: bool) -> Result<bool, Fault> {
    let order = match value {
        Value::Integer(integer) => {
            let float = integer.to_string().parse::<f64>().ok();
            if !float.is_some_and(f64::is_finite) {
                return Err(Fault::Overflow);
            }
            integer.cmp(&Integer::from(0_u64))
        }
        Value::Float(float) if float.is_finite() => float
            .partial_cmp(&0.0)
            .expect("a finite float orders against zero"),
        _ => return Ok(false),
    };
    Ok(if positive {
        order.is_gt()
    } else {
        order.is_ge()
    })
}

/// The order of a number against `bound`, with a boolean as 0 or 1; none for another kind or for NaN.
/// Every `u32` is a double exactly, so a float compares with the bound itself.
pub(super) fn compare(value: &Value, bound: u32) -> Option<std::cmp::Ordering> {
    match value {
        Value::Integer(integer) => Some(integer.cmp(&Integer::from(u64::from(bound)))),
        Value::Float(float) => float.partial_cmp(&f64::from(bound)),
        Value::Bool(flag) => Some(u32::from(*flag).cmp(&bound)),
        _ => None,
    }
}

/// `equals` is `value == bound` for a value of any kind.
pub(super) fn equals(value: &Value, bound: u32) -> bool {
    compare(value, bound) == Some(std::cmp::Ordering::Equal)
}

/// `distinct` is `len(set(values))`, an absent value standing as `None`. Numbers that are equal in value
/// are one member, so `1`, `1.0` and `true` are one, and NaN is one member: a set compares by identity
/// first, and every `NaN` of one decoded document is one object.
pub(super) fn distinct<'a>(
    values: impl IntoIterator<Item = Option<&'a Value>>,
) -> Result<usize, Fault> {
    let mut kept: Vec<&Value> = Vec::new();
    for value in values {
        let value = value.unwrap_or(&Value::Null);
        if matches!(value, Value::Array(_) | Value::Object(_)) {
            return Err(Fault::Hashed(kind(value)));
        }
        if !kept.iter().any(|other| python::same(other, value)) {
            kept.push(value);
        }
    }
    Ok(kept.len())
}

#[cfg(test)]
#[path = "shape_tests.rs"]
mod tests;
