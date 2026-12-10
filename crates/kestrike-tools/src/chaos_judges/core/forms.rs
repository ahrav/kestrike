//! The definitions the chaos judges and the contract validator share.

use std::borrow::Cow;
use std::collections::TryReserveError;
use std::io::Write as _;
use std::sync::LazyLock;

use sha2::{Digest, Sha256};
use std::os::fd::AsFd as _;

use crate::json::{self, Object, Text, UniqueError, Value};
use crate::python;
use crate::python_errors::unicode_decode_text;
use crate::stream::Unbuffered;
use crate::text::{no_memory, try_format, try_text};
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

/// The most bytes one evidence file may hold.
pub const EVIDENCE_BYTES: u64 = 1 << 28;
/// The most bytes the ledger may hold.
pub const LEDGER_BYTES: u64 = 1 << 24;
/// The most bytes one judge source file may hold.
pub const SOURCE_BYTES: u64 = 1 << 22;

/// The nesting of arrays and objects the contract validator's reads take; [`nesting`] measures it.
pub const NESTING: usize = 256;

/// A decided exit and its detail line, by which a judge's function leaves before its own end.
#[derive(Debug, PartialEq, Eq)]
pub struct Verdict {
    code: Code,
    detail: Cow<'static, Text>,
}

static MEMORY_DETAIL: LazyLock<Text> = LazyLock::new(|| Text::from("judge fault: MemoryError: "));

/// Initializes the shared error detail and the representation's Unicode class before the decision.
pub(crate) fn prepare_decision() {
    LazyLock::force(&MEMORY_DETAIL);
    python::prepare_repr();
}

impl From<TryReserveError> for Verdict {
    fn from(_: TryReserveError) -> Self {
        Self::memory()
    }
}

impl From<json::Unfit> for Verdict {
    fn from(_: json::Unfit) -> Self {
        Self::memory()
    }
}

impl Clone for Verdict {
    fn clone(&self) -> Self {
        self.try_clone().unwrap_or_else(no_memory)
    }
}

impl Verdict {
    pub(crate) fn try_clone(&self) -> Result<Self, Self> {
        let detail = match &self.detail {
            Cow::Borrowed(detail) => Cow::Borrowed(*detail),
            Cow::Owned(detail) => Cow::Owned(detail.try_clone()?),
        };
        Ok(Self {
            code: self.code,
            detail,
        })
    }

    pub(crate) fn into_parts(self) -> (Code, Text) {
        (self.code, self.detail.into_owned())
    }

    pub fn new(code: Code, detail: impl Into<Text>) -> Self {
        Self {
            code,
            detail: Cow::Owned(detail.into()),
        }
    }

    pub(crate) fn memory() -> Self {
        Self {
            code: INVALID,
            detail: Cow::Borrowed(&MEMORY_DETAIL),
        }
    }

    pub fn code(&self) -> Code {
        self.code
    }

    pub fn detail(&self) -> &Text {
        &self.detail
    }
}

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
    try_row_digest(row).unwrap_or_else(no_memory)
}

pub(crate) fn try_row_digest(row: &Object) -> Result<String, Verdict> {
    let value = Value::Object(row.try_without("status")?);
    Ok(python::try_hex(&Sha256::digest(
        json::try_text_sorted(&value)?.as_bytes(),
    ))?)
}

/// `rule_digest` is the SHA-256 of the UTF-8 bytes of `text`, or `None` where `text` holds a lone
/// surrogate, which has no UTF-8 form.
pub fn rule_digest(text: &Text) -> Option<String> {
    try_rule_digest(text).unwrap_or_else(no_memory)
}

pub(crate) fn try_rule_digest(text: &Text) -> Result<Option<String>, Verdict> {
    Ok(text
        .to_str()
        .map(|s| python::try_hex(&Sha256::digest(s.as_bytes())))
        .transpose()?)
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

/// `same` compares the two values' texts with sorted names, so `1`, `1.0` and `true` differ, `0.0`
/// differs from `-0.0`, and `NaN` equals `NaN`. The writer's recursion depth follows the nesting depth
/// of each value; [`parse`] limits the values it returns to [`LEVELS`] levels.
pub fn same(left: &Value, right: &Value) -> bool {
    try_same(left, right).unwrap_or_else(no_memory)
}

pub(crate) fn try_same(left: &Value, right: &Value) -> Result<bool, Verdict> {
    Ok(json::try_line_sorted(left)? == json::try_line_sorted(right)?)
}

/// `unencoded` walks `value` as Python 3.9's sorted JSON encoder visits it: an array's items in
/// order and an object's members in the order of their names. Entering an array or an object
/// takes one of `levels`, and sorting an object of two or more members takes one more while the
/// object is open. `unencoded` gives the words of the `RecursionError` at the first place that
/// needs more than `levels`.
fn unencoded(value: &Value, levels: usize) -> Result<Option<&'static str>, Verdict> {
    let mut open = Vec::new();
    open.try_reserve(1)?;
    open.push((value, 0usize));
    while let Some((value, above)) = open.pop() {
        let depth = above + 1;
        match value {
            Value::Array(_) | Value::Object(_) if depth > levels => {
                return Ok(Some(
                    "maximum recursion depth exceeded while encoding a JSON object",
                ));
            }
            Value::Array(items) => {
                open.try_reserve(items.len())?;
                open.extend(items.iter().rev().map(|item| (item, depth)));
            }
            Value::Object(object) => {
                if object.len() > 1 && depth == levels {
                    return Ok(Some("maximum recursion depth exceeded in comparison"));
                }
                let members = json::in_key_order(object)?;
                open.try_reserve(members.len())?;
                open.extend(members.into_iter().rev().map(|(_, member)| (member, depth)));
            }
            _ => {}
        }
    }
    Ok(None)
}

/// `same_within` is [`same`] where the script's encoder has `levels` of the interpreter's call
/// stack left for nested arrays and objects.
///
/// # Errors
///
/// `same_within` returns the words of the `RecursionError` that the encoder raises for `left`, or
/// else for `right`.
pub fn same_within(left: &Value, right: &Value, levels: usize) -> Result<bool, &'static str> {
    compared(left, right, levels).unwrap_or_else(no_memory)
}

fn compared(
    left: &Value,
    right: &Value,
    levels: usize,
) -> Result<Result<bool, &'static str>, Verdict> {
    for value in [left, right] {
        if let Some(words) = unencoded(value, levels)? {
            return Ok(Err(words));
        }
    }
    Ok(Ok(try_same(left, right)?))
}

pub(crate) fn try_same_within(left: &Value, right: &Value, levels: usize) -> Result<bool, Verdict> {
    match compared(left, right, levels)? {
        Ok(same) => Ok(same),
        Err(words) => Err(Verdict::new(
            INVALID,
            try_text!("judge fault: RecursionError: ", words)?,
        )),
    }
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

    /// `try_words` formats the diagnostic. For `Repeated`, it quotes a prefix of the parsed name.
    pub(crate) fn try_words(&self) -> Result<String, TryReserveError> {
        match self {
            Self::Unicode(at) => {
                try_format(format_args!("the bytes are no UTF-8 from offset {at}"))
            }
            Self::Syntax(error) | Self::Digits(error) => try_format(format_args!("{error}")),
            Self::Repeated(name) => decode::repeated_words(name),
            Self::Deep => decode::words("", &Fault::Deep),
            Self::Memory(_) => Ok(String::new()),
            Self::Raised(_, words) => try_format(format_args!("{words}")),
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
        f.write_str(&self.try_words().unwrap_or_else(no_memory))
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
    let class = match fault {
        Fault::Memory => return ParseError::Raised(MEMORY, String::new()),
        Fault::Deep => return ParseError::Deep,
        Fault::Repeated(name) => return ParseError::Repeated(name),
        Fault::Decode(..) => "JSONDecodeError",
        Fault::Digits(_) => "ValueError",
    };
    match fallible(|| decode::words(text, &fault)) {
        Ok(words) => ParseError::Raised(class, words),
        Err(_) => ParseError::Raised(MEMORY, String::new()),
    }
}

/// `identity` reads a suspect key as its class, the text ahead of its first `: ` or the whole key, with
/// an obligation code and a rule digest. A `violation` key whose rest is 88 lowercase hexadecimal digits
/// opening `02` gives, for variant `01` or `02` in digits 3 and 4, the obligation in digits 5 and 6 and
/// the digest in digits 15 to 78, and for variant `04` obligation 0 and no digest. Every other key gives
/// neither.
pub fn identity(key: &Text) -> (Text, Option<u32>, Option<String>) {
    try_identity(key).unwrap_or_else(no_memory)
}

fn class_bytes(key: &Text) -> usize {
    key.as_bytes()
        .windows(2)
        .position(|two| two == b": ")
        .unwrap_or(key.as_bytes().len())
}

pub(crate) fn identity_class_is(key: &Text, class: &str) -> bool {
    !class.contains(": ")
        && key
            .as_bytes()
            .strip_prefix(class.as_bytes())
            .is_some_and(|rest| rest.is_empty() || rest.starts_with(b": "))
}

pub(crate) fn try_identity(key: &Text) -> Result<(Text, Option<u32>, Option<String>), Verdict> {
    let end = class_bytes(key);
    let class = key.try_byte_prefix(end)?;
    let rest = key.as_bytes()[end..]
        .strip_prefix(b": ")
        .unwrap_or_default();
    if !identity_class_is(key, "violation")
        || rest.len() != 88
        || !rest.iter().all(|c| matches!(c, b'0'..=b'9' | b'a'..=b'f'))
    {
        return Ok((class, None, None));
    }
    let digits = std::str::from_utf8(rest).expect("ASCII digits");
    Ok(match (&digits[..2], &digits[2..4]) {
        ("02", "01" | "02") => {
            let obligation =
                u32::from_str_radix(&digits[4..6], 16).expect("two hexadecimal digits");
            let mut digest = String::new();
            digest.try_reserve_exact(64)?;
            digest.push_str(&digits[14..78]);
            (class, Some(obligation), Some(digest))
        }
        ("02", "04") => (class, Some(0), None),
        _ => (class, None, None),
    })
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
    try_without_wall_clock(value).unwrap_or_else(no_memory)
}

pub(crate) fn try_without_wall_clock(value: &Value) -> Result<Value, Verdict> {
    Ok(value.try_clone_kept(|name| !WALL_CLOCK_KEYS.iter().any(|key| *name == *key))?)
}

/// `warn` writes `text` and a line feed to standard error in one `write(2)`, a lone surrogate as
/// `\udXXX`. A failed or short write loses the rest of the line, and the caller goes on. A write past
/// the soft file size limit raises `SIGXFSZ`, so a caller that goes on there first catches the signal
/// with [`crate::stream::catch_file_size_signal`], ignores it, or blocks it with
/// [`crate::stream::block_file_size_signal`].
pub fn warn(text: &Text) {
    let line = format!("{text}\n");
    let _lost = Unbuffered(std::io::stderr().as_fd()).write(line.as_bytes());
}

#[cfg(test)]
#[path = "forms_tests.rs"]
mod tests;

#[cfg(test)]
#[path = "parse_rows_tests.rs"]
mod rows_tests;
