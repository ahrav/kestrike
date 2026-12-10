//! The definitions the chaos judges and the contract validator share.

use crate::json::{self, Object, Text, UniqueError, Value};
use crate::python::hexdigest;
use crate::python_errors::unicode_decode_text;
use crate::tools::chaos_validate_contract::fallible;

use super::decode::{self, Fault};

/// The exit of a judge: `Held` and `Broken` decide the row's check on complete evidence, `Invalid` is
/// evidence that supports no verdict or a fault of the judge, and `Incomplete` is evidence the run left
/// short.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Code {
    Held = 0,
    Broken = 1,
    Invalid = 2,
    Incomplete = 3,
}

pub const HELD: Code = Code::Held;
pub const BROKEN: Code = Code::Broken;
pub const INVALID: Code = Code::Invalid;
pub const INCOMPLETE: Code = Code::Incomplete;

/// The word of each code, at the index of its exit.
pub const OUTCOMES: [&str; 4] = ["held", "broken", "invalid", "incomplete"];

impl Code {
    pub fn exit(self) -> u8 {
        self as u8
    }

    pub fn word(self) -> &'static str {
        OUTCOMES[usize::from(self.exit())]
    }
}

/// Judges skip these status document members because their values depend on the wall clock.
pub const WALL_CLOCK_KEYS: [&str; 4] = ["elapsed_s", "runs_per_s", "operations_per_s", "busy_us"];

/// The most bytes the ledger may hold.
pub const LEDGER_BYTES: u64 = 1 << 24;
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

/// `nesting_reserved` is [`nesting`] with each growth of its stack reserved first.
///
/// # Errors
///
/// `nesting_reserved` returns the first `try_reserve` error.
fn nesting_reserved(value: &Value) -> Result<usize, std::collections::TryReserveError> {
    let mut deepest = 0;
    let mut open = Vec::new();
    open.try_reserve(1)?;
    open.push((value, 1));
    while let Some((value, depth)) = open.pop() {
        match value {
            Value::Array(items) => {
                open.try_reserve(items.len())?;
                open.extend(items.iter().map(|item| (item, depth + 1)));
            }
            Value::Object(object) => {
                open.try_reserve(object.len())?;
                open.extend(object.iter().map(|(_, member)| (member, depth + 1)));
            }
            _ => continue,
        }
        deepest = deepest.max(depth);
    }
    Ok(deepest)
}

/// `row_digest` is the SHA-256, in hexadecimal, of `row` without its top-level `status`, written with
/// sorted names, `,` and `:` as separators and every code point above ASCII escaped. The writer's
/// recursion depth follows the nesting depth of `row`; [`parse`] limits the values it returns to
/// [`LEVELS`] levels.
pub fn row_digest(row: &Object) -> String {
    hexdigest(json::text_sorted(&Value::Object(row.without("status"))).as_bytes())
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

/// A detail line writes [`ParseError::class`] before the words that `Display` gives.
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum ParseError {
    /// The offset marks the first invalid UTF-8 sequence.
    Unicode(usize),
    Syntax(json::Error),
    /// An integer holds more than [`json::MAX_INTEGER_DIGITS`] digits.
    Digits(json::Error),
    /// The member's name stands twice in one object.
    Repeated(Text),
    /// The document nests past the levels the script's interpreter reads, or past the reader's own
    /// limit.
    Deep,
    /// The reader failed to reserve memory; `Display` writes an empty string.
    Memory(json::Unfit),
    /// The class of the exception Python 3.9 raises on the same bytes, and the words of its `str`.
    Raised(&'static str, String),
}

impl ParseError {
    pub fn class(&self) -> &'static str {
        match self {
            Self::Unicode(_) => "UnicodeDecodeError",
            Self::Syntax(_) => "JSONDecodeError",
            Self::Repeated(_) | Self::Digits(_) | Self::Deep => "ValueError",
            Self::Memory(_) => "MemoryError",
            Self::Raised(class, _) => class,
        }
    }

    /// `memory` holds for a failed memory reservation: the reader's, or one of the nesting check or
    /// of the scan for the interpreter's first error. Both the nesting check and the scan report
    /// reservation failures as `Raised` with the class `MemoryError` and empty words.
    pub fn memory(&self) -> bool {
        self.class() == MEMORY
    }
}

const MEMORY: &str = "MemoryError";

impl std::fmt::Display for ParseError {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        match self {
            Self::Unicode(at) => write!(f, "the bytes are no UTF-8 from offset {at}"),
            Self::Syntax(error) | Self::Digits(error) => error.fmt(f),
            Self::Repeated(name) => f.write_str(&decode::words("", &Fault::Repeated(name.clone()))),
            Self::Deep => f.write_str(&decode::words("", &Fault::Deep)),
            Self::Memory(_) => Ok(()),
            Self::Raised(_, words) => f.write_str(words),
        }
    }
}

impl std::error::Error for ParseError {}

/// The arrays and objects the script's interpreter reads nested where a judge reads the ledger: its
/// limit of 1,000 call levels less the eight that stand at that read.
pub const LEVELS: usize = 992;

pub fn parse(data: &[u8]) -> Result<Value, ParseError> {
    parse_within(data, LEVELS)
}

/// `parse_within` reads one JSON document from strict UTF-8 bytes. It accepts `NaN`, top-level
/// scalars, and escaped lone surrogates. `levels` sets the interpreter's nesting budget for arrays
/// and objects.
///
/// # Errors
///
/// UTF-8 decoding runs first over the whole of `data`, and its error is [`ParseError::Raised`] with
/// the interpreter's words. When the reader refuses the text or the value's nesting reaches `levels`,
/// `parse_within` calls `decode::fault`. If it returns `None`, `parse_within` returns the reader's
/// value or maps its error. Otherwise, `parse_within` reports the first fault in text order:
/// [`ParseError::Raised`] for a `JSONDecodeError` and for an integer of more than 4,300 digits,
/// [`ParseError::Deep`] for nesting past `levels`, and [`ParseError::Repeated`] for a member named
/// twice in an object that has closed.
/// A failed memory reservation is an error for which [`ParseError::memory`] holds: the reader's
/// pass and the nesting check run inside [`fallible`], and `decode::fault` reports a failed
/// reservation as `Fault::Memory`.
pub fn parse_within(data: &[u8], levels: usize) -> Result<Value, ParseError> {
    let text = utf8(data)?;
    let read = fallible(|| json::try_parse_unique(text)).map_err(ParseError::Memory)?;
    // The scanner's own recursion follows `levels`, so the budget stays within the reader's depth.
    let levels = levels.min(json::MAX_DEPTH);
    let unreserved = |_| ParseError::Raised(MEMORY, String::new());
    if let Ok(value) = &read
        && fallible(|| nesting_reserved(value)).map_err(unreserved)? < levels
    {
        return read.map_err(|_| ParseError::Deep);
    }
    match decode::fault(text, levels) {
        Some(fault) => Err(scanned(text, fault)),
        None => read.map_err(|error| match error {
            UniqueError::Syntax(error) if error.reason() == json::DEPTH_REASON => ParseError::Deep,
            UniqueError::Syntax(error) if error.reason() == json::DIGITS_REASON => {
                ParseError::Digits(error)
            }
            UniqueError::Syntax(error) => ParseError::Syntax(error),
            UniqueError::Repeated(name, _) => ParseError::Repeated(name),
        }),
    }
}

pub(super) fn utf8(data: &[u8]) -> Result<&str, ParseError> {
    std::str::from_utf8(data).map_err(|_| {
        ParseError::Raised(
            "UnicodeDecodeError",
            unicode_decode_text(data).unwrap_or_default(),
        )
    })
}

pub(super) fn scanned(text: &str, fault: Fault) -> ParseError {
    match fault {
        Fault::Memory => ParseError::Raised(MEMORY, String::new()),
        Fault::Deep => ParseError::Deep,
        Fault::Repeated(name) => ParseError::Repeated(name),
        Fault::Decode(..) => ParseError::Raised("JSONDecodeError", decode::words(text, &fault)),
        Fault::Digits(_) => ParseError::Raised("ValueError", decode::words(text, &fault)),
    }
}

pub fn finite(value: &Value) -> bool {
    match value {
        Value::Integer(_) => true,
        Value::Float(number) => number.is_finite(),
        _ => false,
    }
}

/// `without_wall_clock` copies `value` without the members named in [`WALL_CLOCK_KEYS`] at any depth,
/// each object's other members in their order. Its recursion depth follows the nesting depth of
/// `value`; [`parse`] limits the values it returns to [`LEVELS`] levels.
pub fn without_wall_clock(value: &Value) -> Value {
    match value {
        Value::Object(object) => {
            let mut kept = Object::new();
            for (name, member) in object.iter() {
                if !WALL_CLOCK_KEYS.iter().any(|key| *name == *key) {
                    kept.insert(name.clone(), without_wall_clock(member));
                }
            }
            Value::Object(kept)
        }
        Value::Array(items) => Value::Array(items.iter().map(without_wall_clock).collect()),
        other => other.clone(),
    }
}
