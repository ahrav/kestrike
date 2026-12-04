//! A JSON reader that preserves document order, the writers [`text`], [`text_sorted`], [`dump`],
//! [`line`], [`line_sorted`], [`indented`], [`indented_in_order`], [`indented_by`],
//! [`indented_by_nonfinite`] and [`indented_unescaped`], and the [`Integer`] of at most
//! [`MAX_INTEGER_DIGITS`] digits,
//! which adds, steps down by one and sums without passing that bound.
//!
//! Beyond strict JSON, [`parse`] takes `NaN`, `Infinity` and `-Infinity` as non-finite floats, reads a float
//! that overflows as an infinity, and keeps an unmatched surrogate escape as a lone surrogate while it joins an
//! escaped high and low surrogate pair into one scalar. A repeated key keeps its first position and takes its
//! last value, and `-0` reads as the integer zero; [`parse_unique`] refuses a repeated key instead, and
//! [`parse_members`] keeps every member of an object, a repeated key's included.
//! The strict read also refuses the three constants and a fractional number whose decimal value is not
//! the shortest form of a finite double, so each float it reads stands for the decimal the text spells.
//! The reader refuses nesting past [`MAX_DEPTH`] and an integer
//! token of more than [`MAX_INTEGER_DIGITS`] digits. It keeps the containers it has entered on the heap, so
//! reading a level of nesting costs no call. A value the reader discards, such as the earlier value of a
//! repeated key or the values read before a refusal, is dropped with calls on each of its levels.
//! The compact writers write non-finite floats as `NaN`,
//! `Infinity` and `-Infinity`, which strict JSON readers refuse.
//! [`indented_in_order`], [`indented_by_nonfinite`] and [`indented_unescaped`] write non-finite floats
//! as `NaN`, `Infinity` and `-Infinity`. [`indented`] returns `Err(NonFinite)` for these values.

use std::cmp::Ordering;
use std::collections::hash_map::Entry;
use std::collections::{HashMap, HashSet};
use std::fmt;
use std::ops::Range;

use crate::decimal::{nearest_double, spells_shortest};
use crate::python::repr_float;
pub use crate::text::Text;

/// The deepest nesting of arrays and objects the reader takes.
pub const MAX_DEPTH: usize = 1000;

/// The most decimal digits an integer token of [`parse`] and an [`Integer`] hold.
pub const MAX_INTEGER_DIGITS: usize = 4300;

/// The reason of the error for nesting past [`MAX_DEPTH`].
pub const DEPTH_REASON: &str = "nesting deeper than the reader takes";

/// The count of members from which [`parse`] finds a key of an open object through an index of the
/// keys read so far. Up to it a search of the members costs no more than hashing each key.
const INDEXED: usize = 64;

#[derive(Clone, Debug, PartialEq)]
pub enum Value {
    Object(Object),
    Array(Vec<Value>),
    String(Text),
    Integer(Integer),
    Float(f64),
    Bool(bool),
    Null,
}

/// An integer of at most [`MAX_INTEGER_DIGITS`] decimal digits, held as its sign and its digits without
/// leading zeros, so each writer emits only integers that [`parse`] reads back.
///
/// Zero has `negative == false` and `digits == "0"`, so each integer has one representation and [`Ord`]
/// compares integers numerically.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Integer {
    negative: bool,
    digits: String,
}

impl Integer {
    /// The integer that `negative` and the ASCII decimal `digits` spell, or `None` when `digits` is empty or
    /// holds a byte other than a digit, or when more than [`MAX_INTEGER_DIGITS`] digits remain after
    /// `from_digits` strips leading zeros. All-zero digits give zero whatever `negative` says.
    pub fn from_digits(negative: bool, digits: &str) -> Option<Self> {
        if digits.is_empty() || !digits.bytes().all(|byte| byte.is_ascii_digit()) {
            return None;
        }
        let digits = digits.trim_start_matches('0');
        if digits.len() > MAX_INTEGER_DIGITS {
            return None;
        }
        Some(if digits.is_empty() {
            Self {
                negative: false,
                digits: "0".to_owned(),
            }
        } else {
            Self {
                negative,
                digits: digits.to_owned(),
            }
        })
    }
}

impl Integer {
    /// `checked_add` is the sum of the two integers, or `None` when it holds more than
    /// [`MAX_INTEGER_DIGITS`] digits.
    fn checked_add(&self, other: &Self) -> Option<Self> {
        if self.negative == other.negative {
            return Self::from_digits(self.negative, &add_digits(&self.digits, &other.digits));
        }
        let (larger, smaller) = match self.magnitude(other) {
            Ordering::Less => (other, self),
            _ => (self, other),
        };
        Self::from_digits(
            larger.negative,
            &subtract_digits(&larger.digits, &smaller.digits),
        )
    }

    /// `minus_one` is the integer one below, or `None` when it holds more than [`MAX_INTEGER_DIGITS`]
    /// digits.
    pub fn minus_one(&self) -> Option<Self> {
        self.checked_add(&Self {
            negative: true,
            digits: "1".to_owned(),
        })
    }

    /// `sum` adds `items` from zero, as Python's `sum` does, or returns `None` once a partial sum holds
    /// more than [`MAX_INTEGER_DIGITS`] digits.
    pub fn sum<'a>(items: impl IntoIterator<Item = &'a Self>) -> Option<Self> {
        items
            .into_iter()
            .try_fold(Self::from(0u64), |total, item| total.checked_add(item))
    }

    fn magnitude(&self, other: &Self) -> Ordering {
        self.digits
            .len()
            .cmp(&other.digits.len())
            .then_with(|| self.digits.cmp(&other.digits))
    }
}

/// `add_digits` adds two runs of ASCII decimal digits and returns the digits of the sum.
fn add_digits(left: &str, right: &str) -> String {
    let (mut left, mut right) = (left.bytes().rev(), right.bytes().rev());
    let mut sum = Vec::with_capacity(left.len().max(right.len()) + 1);
    let mut carry = 0;
    loop {
        let (one, other) = (left.next(), right.next());
        if one.is_none() && other.is_none() && carry == 0 {
            break;
        }
        let total =
            one.map_or(0, |digit| digit - b'0') + other.map_or(0, |digit| digit - b'0') + carry;
        sum.push(b'0' + total % 10);
        carry = total / 10;
    }
    sum.reverse();
    String::from_utf8(sum).expect("digits are ASCII")
}

/// `subtract_digits` subtracts the ASCII decimal digits `right` from `left`, which spells a value at least
/// as large, and returns the digits of the difference, leading zeros included.
fn subtract_digits(left: &str, right: &str) -> String {
    let mut right = right.bytes().rev();
    let mut difference: Vec<u8> = Vec::with_capacity(left.len());
    let mut borrow = 0;
    for digit in left.bytes().rev() {
        let taken = right.next().map_or(0, |digit| digit - b'0') + borrow;
        let digit = digit - b'0';
        borrow = u8::from(digit < taken);
        difference.push(b'0' + digit + 10 * borrow - taken);
    }
    difference.reverse();
    String::from_utf8(difference).expect("digits are ASCII")
}

impl crate::text::Piece for Integer {
    fn push_to(&self, text: &mut Text) {
        text.push_str(&self.to_string());
    }
}

impl From<u64> for Integer {
    fn from(value: u64) -> Self {
        Self {
            negative: false,
            digits: value.to_string(),
        }
    }
}

impl From<usize> for Integer {
    fn from(value: usize) -> Self {
        Self {
            negative: false,
            digits: value.to_string(),
        }
    }
}

impl fmt::Display for Integer {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        if self.negative {
            f.write_str("-")?;
        }
        f.write_str(&self.digits)
    }
}

impl Ord for Integer {
    fn cmp(&self, other: &Self) -> Ordering {
        let magnitude = || self.magnitude(other);
        match (self.negative, other.negative) {
            (false, false) => magnitude(),
            (true, true) => magnitude().reverse(),
            (false, true) => Ordering::Greater,
            (true, false) => Ordering::Less,
        }
    }
}

impl PartialOrd for Integer {
    fn partial_cmp(&self, other: &Self) -> Option<Ordering> {
        Some(self.cmp(other))
    }
}

/// A JSON object: its members in order, each key once.
#[derive(Clone, Debug, Default, PartialEq)]
pub struct Object(Vec<(Text, Value)>);

impl Object {
    pub fn new() -> Self {
        Self::default()
    }

    pub fn get(&self, key: &str) -> Option<&Value> {
        self.0
            .iter()
            .find(|(name, _)| *name == key)
            .map(|(_, value)| value)
    }

    /// `get_text` is [`Object::get`] for a key of any code points.
    pub fn get_text(&self, key: &Text) -> Option<&Value> {
        self.0
            .iter()
            .find(|(name, _)| name == key)
            .map(|(_, value)| value)
    }

    pub fn get_mut(&mut self, key: &str) -> Option<&mut Value> {
        self.0
            .iter_mut()
            .find(|(name, _)| *name == key)
            .map(|(_, value)| value)
    }

    /// Replaces an existing key's value in place or appends a new member.
    pub fn insert(&mut self, key: impl Into<Text>, value: Value) {
        let key = key.into();
        match self.0.iter_mut().find(|(name, _)| *name == key) {
            Some((_, slot)) => *slot = value,
            None => self.0.push((key, value)),
        }
    }

    /// The remaining members keep their relative order.
    pub fn remove(&mut self, key: &str) -> Option<Value> {
        let at = self.0.iter().position(|(name, _)| *name == key)?;
        Some(self.0.remove(at).1)
    }

    pub(crate) fn without(&self, key: &str) -> Self {
        Self(
            self.0
                .iter()
                .filter(|(name, _)| *name != key)
                .cloned()
                .collect(),
        )
    }

    pub fn len(&self) -> usize {
        self.0.len()
    }

    pub fn is_empty(&self) -> bool {
        self.0.is_empty()
    }

    pub fn iter(&self) -> impl Iterator<Item = &(Text, Value)> {
        self.0.iter()
    }

    /// The members as owned pairs of key and value, in document order, so a caller moves a member out
    /// whatever code points its key holds.
    pub fn into_members(self) -> impl Iterator<Item = (Text, Value)> {
        self.0.into_iter()
    }
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Error {
    offset: usize,
    reason: &'static str,
}

impl Error {
    pub fn offset(&self) -> usize {
        self.offset
    }

    pub fn reason(&self) -> &'static str {
        self.reason
    }
}

impl fmt::Display for Error {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        write!(f, "{} at byte {}", self.reason, self.offset)
    }
}

impl std::error::Error for Error {}

/// `parse` accepts one value surrounded by optional JSON whitespace.
///
/// # Errors
///
/// `parse` returns an error for text that is no JSON value of the forms the module states, for nesting past
/// [`MAX_DEPTH`], for an integer token of more than [`MAX_INTEGER_DIGITS`] digits, and when a
/// non-whitespace byte follows the value. A successful parse can hold a non-finite float.
pub fn parse(text: &str) -> Result<Value, Error> {
    Reader::new(text, Mode::Keep)
        .document()
        .map_err(|error| match error {
            StrictError::Syntax(error) => error,
            StrictError::Repeated(..) | StrictError::Number(_) => {
                unreachable!("a read that keeps repeated keys and every number refuses neither")
            }
        })
}

/// A refusal of [`parse_unique`]: an error of [`parse`], or an object that repeats the member `name`,
/// with that object's keys in the order the text spells them, each repeat included, as runs of one key
/// and the count of its spellings in a row.
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum UniqueError {
    Syntax(Error),
    Repeated(Text, Vec<(Text, usize)>),
}

impl fmt::Display for UniqueError {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self {
            Self::Syntax(error) => error.fmt(f),
            Self::Repeated(name, _) => write!(f, "repeated member {name}"),
        }
    }
}

impl std::error::Error for UniqueError {}

/// `parse_unique` reads what [`parse`] reads and refuses an object that holds a key twice.
///
/// Each object is judged when its closing `}` is read, so a syntax error inside an object, and a repeat
/// in an object nested within it, comes first. The name refused is the first key of the object that
/// repeats an earlier one.
///
/// # Errors
///
/// The reader stops at the first object to close that repeats a key and returns
/// [`UniqueError::Repeated`]; a syntax or limit error the reader meets before that close is
/// [`UniqueError::Syntax`]. So a repeat followed by trailing text is [`UniqueError::Repeated`], where
/// [`parse`] refuses the trailing text.
pub fn parse_unique(text: &str) -> Result<Value, UniqueError> {
    Reader::new(text, Mode::Unique)
        .document()
        .map_err(|error| match error {
            StrictError::Syntax(error) => UniqueError::Syntax(error),
            StrictError::Repeated(name, keys) => UniqueError::Repeated(name, keys),
            StrictError::Number(_) => unreachable!("a read that keeps every number refuses none"),
        })
}

/// A number that strict JSON refuses, holding the token as the text spells it.
#[derive(Clone, Debug, PartialEq, Eq)]
pub(crate) enum Unnumber {
    /// `NaN`, `Infinity` or `-Infinity`.
    Constant(&'static str),
    /// A token with a fraction or an exponent whose nearest double is infinite.
    Range(String),
    /// A token with a fraction or an exponent whose decimal value differs from the shortest form of its
    /// nearest double, or whose exponent lies past the range of Python's `decimal` module.
    Digits(String),
}

/// A refusal of the strict read: an error of [`parse`], an object that repeats the member `name`, or a
/// number strict JSON refuses. A repeat of the unique read carries the repeating object's keys as
/// [`UniqueError::Repeated`] holds them.
#[derive(Clone, Debug, PartialEq, Eq)]
pub(crate) enum StrictError {
    Syntax(Error),
    Repeated(Text, Vec<(Text, usize)>),
    Number(Unnumber),
}

/// The words of a refusal of a repeat and of a number: `an object repeats a key`, `the constant NaN is no
/// number`, `the number 1e999 is beyond a double's range` and `the number 0.10000000000000001 holds more
/// digits than a double carries`.
impl fmt::Display for StrictError {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self {
            Self::Syntax(error) => error.fmt(f),
            Self::Repeated(..) => f.write_str("an object repeats a key"),
            Self::Number(Unnumber::Constant(token)) => {
                write!(f, "the constant {token} is no number")
            }
            Self::Number(Unnumber::Range(token)) => {
                write!(f, "the number {token} is beyond a double's range")
            }
            Self::Number(Unnumber::Digits(token)) => {
                write!(
                    f,
                    "the number {token} holds more digits than a double carries"
                )
            }
        }
    }
}

impl std::error::Error for StrictError {}

/// `parse_strict` reads what [`parse_unique`] reads and refuses `NaN`, `Infinity`, `-Infinity`, and a
/// number with a fraction or an exponent unless its decimal value is the shortest form of a finite double.
/// A refused number reads as [`StrictError::Number`]; `1E2`, `0.1` and `-0.0` read as the floats they
/// spell, and `-0` reads as the integer zero.
///
/// # Errors
///
/// The reader stops at the first refusal in document order. A number is judged where it stands and a
/// repeated key when its object closes, so in `[{"k": 1, "k": 2}, NaN]` the repeat comes first and in
/// `{"k": 1, "k": NaN}` the constant does.
#[cfg(target_os = "linux")]
pub(crate) fn parse_strict(text: &str) -> Result<Value, StrictError> {
    Reader::new(text, Mode::Strict).document()
}

/// `parse_members` reads what [`parse`] reads and returns each object as an array of its keys and values in
/// document order, `[key, value, key, value, ...]`, so each member of a repeated key stands in it. An
/// object and an array of the same items read alike in the result.
///
/// # Errors
///
/// `parse_members` refuses what [`parse`] refuses.
pub fn parse_members(text: &str) -> Result<Value, Error> {
    Reader::new(text, Mode::Members)
        .document()
        .map_err(|error| match error {
            StrictError::Syntax(error) => error,
            StrictError::Repeated(..) | StrictError::Number(_) => {
                unreachable!("a read that keeps every member and every number refuses neither")
            }
        })
}

/// `member_spans` reads the object whose `{` is the byte at `at` and gives each of its members in document
/// order as its decoded key and the half-open byte range in `text` of its value's text, which starts and
/// ends on a byte that is no white space. Each occurrence of a repeated key gives a pair of its own. The
/// walk reads from `at` through the object's matching `}` alone.
///
/// # Errors
///
/// `member_spans` returns an error where the byte at `at` is no `{` and where the text from `at` through
/// the object's matching `}` is no object of the forms [`parse`] reads. A member's value counts its depth from itself, so the walk takes a value of
/// [`MAX_DEPTH`] levels and refuses one of `MAX_DEPTH + 1`.
pub fn member_spans(text: &str, at: usize) -> Result<Vec<(Text, Range<usize>)>, Error> {
    fn walk(reader: &mut Reader, spans: &mut Vec<(Text, Range<usize>)>) -> Result<(), StrictError> {
        reader.nest(0)?;
        if reader.peek() == Some(b'}') {
            return Ok(());
        }
        loop {
            let key = reader.key()?;
            let start = reader.at;
            reader.value()?;
            spans.push((key, start..reader.at));
            reader.space();
            if reader.separator(b'}', "expected ',' or '}'")? {
                return Ok(());
            }
        }
    }

    let mut reader = Reader {
        text: text.as_bytes(),
        at,
        mode: Mode::Keep,
    };
    if reader.peek() != Some(b'{') {
        return Err(error_at(at, "expected '{'"));
    }
    let mut spans = Vec::new();
    walk(&mut reader, &mut spans).map_err(|error| match error {
        StrictError::Syntax(error) => error,
        StrictError::Repeated(..) | StrictError::Number(_) => {
            unreachable!("a read that keeps repeated keys and every number refuses neither")
        }
    })?;
    Ok(spans)
}

/// Counts `key` in `runs`, runs of one key and the count of its spellings in a row.
fn tally(runs: &mut Vec<(Text, usize)>, key: Text) {
    match runs.last_mut() {
        Some((last, count)) if *last == key => *count += 1,
        _ => runs.push((key, 1)),
    }
}

/// A container whose closing bracket the reader has yet to read.
enum Open {
    Array(Vec<Value>),
    Object(OpenObject),
}

/// An open object: the key whose value the reader reads next, the members read so far, and what the
/// mode's rule for a repeated key holds of them.
#[derive(Default)]
struct OpenObject {
    key: Text,
    /// The members of a read that returns an object, each key once.
    members: Object,
    /// The keys and values in document order, in the read that keeps every member.
    listed: Vec<Value>,
    /// The place of each key of `members`, in the read that gives a repeated key its last value, once
    /// `members` holds [`INDEXED`] of them.
    places: Option<HashMap<Text, usize>>,
    /// The first key to repeat an earlier one, in the reads that refuse a repeat.
    repeated: Option<Text>,
    /// The keys read up to the first repeat, in the reads that refuse a repeat.
    keys: HashSet<Text>,
    /// The runs of keys the unique read returns with a repeat.
    later: Vec<(Text, usize)>,
}

impl OpenObject {
    /// Takes `value` as the member under the key read last, by the mode's rule for a repeated key.
    fn add(&mut self, mode: Mode, value: Value) {
        let key = std::mem::take(&mut self.key);
        if mode == Mode::Members {
            self.listed.extend([Value::String(key), value]);
        } else if mode == Mode::Keep {
            self.keep(key, value);
        } else if self.repeated.is_none() {
            // The strict read drops the members after the first repeat; the unique read drops their
            // values and tallies their keys for the refusal.
            if self.keys.insert(key.clone()) {
                self.members.0.push((key, value));
            } else {
                if mode == Mode::Unique {
                    for (key, _) in self.members.0.drain(..) {
                        tally(&mut self.later, key);
                    }
                    tally(&mut self.later, key.clone());
                }
                self.repeated = Some(key);
            }
        } else if mode == Mode::Unique {
            tally(&mut self.later, key);
        }
    }

    /// Gives `key` the `value`: a key the object holds takes it at its place, and a new key is appended.
    /// From [`INDEXED`] members on, `places` holds every key of the object and finds the place, so
    /// the read of an object takes time linear in its members.
    fn keep(&mut self, key: Text, value: Value) {
        if self.members.len() < INDEXED {
            self.members.insert(key, value);
            return;
        }
        let members = &mut self.members.0;
        let places = self.places.get_or_insert_with(|| {
            let places = members.iter().enumerate();
            places.map(|(at, (key, _))| (key.clone(), at)).collect()
        });
        match places.entry(key) {
            Entry::Occupied(place) => members[*place.get()].1 = value,
            Entry::Vacant(place) => {
                members.push((place.key().clone(), value));
                place.insert(members.len() - 1);
            }
        }
    }
}

struct Reader<'a> {
    text: &'a [u8],
    at: usize,
    mode: Mode,
}

/// What ends a read beyond a syntax or limit error.
#[derive(Clone, Copy, PartialEq, Eq)]
enum Mode {
    /// Nothing more: a repeated key takes its last value.
    Keep,
    /// A repeated key.
    Unique,
    /// A repeated key, and a number the strict read refuses.
    Strict,
    /// Nothing more, and an object reads as the array of its keys and values, a repeated key's included.
    Members,
}

impl<'a> Reader<'a> {
    fn new(text: &'a str, mode: Mode) -> Self {
        Self {
            text: text.as_bytes(),
            at: 0,
            mode,
        }
    }

    fn document(&mut self) -> Result<Value, StrictError> {
        self.space();
        let value = self.value()?;
        self.space();
        if self.at != self.text.len() {
            return Err(self.error("text after the value"));
        }
        Ok(value)
    }

    fn error(&self, reason: &'static str) -> StrictError {
        StrictError::Syntax(error_at(self.at, reason))
    }

    fn peek(&self) -> Option<u8> {
        self.text.get(self.at).copied()
    }

    fn rest_starts_with(&self, word: &[u8]) -> bool {
        self.text[self.at..].starts_with(word)
    }

    fn space(&mut self) {
        while matches!(self.peek(), Some(b' ' | b'\t' | b'\n' | b'\r')) {
            self.at += 1;
        }
    }

    fn literal(&mut self, word: &[u8]) -> bool {
        let found = self.rest_starts_with(word);
        if found {
            self.at += word.len();
        }
        found
    }

    fn digits(&mut self) -> usize {
        let start = self.at;
        while matches!(self.peek(), Some(b'0'..=b'9')) {
            self.at += 1;
        }
        self.at - start
    }

    /// Reads one value. The containers the reader has entered and not left stand in `open`, the
    /// innermost last, so the nesting of a value is the length of `open` and reading a level costs no
    /// call. Dropping a finished value does: the earlier value of a repeated key, a member the unique
    /// or the strict read discards, and the values held when a refusal returns are dropped with calls
    /// on each of their levels.
    fn value(&mut self) -> Result<Value, StrictError> {
        let mut open: Vec<Open> = Vec::new();
        loop {
            let mut value = match self.peek() {
                Some(b'{') => {
                    self.nest(open.len())?;
                    if self.peek() != Some(b'}') {
                        let key = self.key()?;
                        open.push(Open::Object(OpenObject {
                            key,
                            ..OpenObject::default()
                        }));
                        continue;
                    }
                    self.at += 1;
                    self.closed(Object::new(), Vec::new())
                }
                Some(b'[') => {
                    self.nest(open.len())?;
                    if self.peek() != Some(b']') {
                        open.push(Open::Array(Vec::new()));
                        continue;
                    }
                    self.at += 1;
                    Value::Array(Vec::new())
                }
                _ => self.scalar()?,
            };
            // `value` is whole. It joins the innermost open container, and a container that closes
            // behind it is the next whole value.
            loop {
                let Some(innermost) = open.last_mut() else {
                    return Ok(value);
                };
                let (close, reason) = match innermost {
                    Open::Array(items) => {
                        items.push(value);
                        (b']', "expected ',' or ']'")
                    }
                    Open::Object(object) => {
                        object.add(self.mode, value);
                        (b'}', "expected ',' or '}'")
                    }
                };
                self.space();
                if !self.separator(close, reason)? {
                    if let Open::Object(object) = innermost {
                        object.key = self.key()?;
                    }
                    break;
                }
                value = match open.pop() {
                    Some(Open::Array(items)) => Value::Array(items),
                    Some(Open::Object(object)) => {
                        // The parser defers the first duplicate-key error until the object closes.
                        if let Some(name) = object.repeated {
                            return Err(StrictError::Repeated(name, object.later));
                        }
                        self.closed(object.members, object.listed)
                    }
                    None => unreachable!("the container that took the value is still open"),
                };
            }
        }
    }

    /// Reads a value that is no array and no object where it stands.
    #[inline]
    fn scalar(&mut self) -> Result<Value, StrictError> {
        match self.peek() {
            Some(b'"') => Ok(Value::String(self.string()?)),
            _ if self.literal(b"null") => Ok(Value::Null),
            _ if self.literal(b"true") => Ok(Value::Bool(true)),
            _ if self.literal(b"false") => Ok(Value::Bool(false)),
            _ if self.literal(b"NaN") => self.constant("NaN", f64::NAN),
            _ if self.literal(b"Infinity") => self.constant("Infinity", f64::INFINITY),
            _ if self.literal(b"-Infinity") => self.constant("-Infinity", f64::NEG_INFINITY),
            Some(b'-' | b'0'..=b'9') => self.number(),
            _ => Err(self.error("expected a value")),
        }
    }

    fn constant(&self, token: &'static str, value: f64) -> Result<Value, StrictError> {
        if self.mode == Mode::Strict {
            return Err(StrictError::Number(Unnumber::Constant(token)));
        }
        Ok(Value::Float(value))
    }

    /// Enters a container at its opening bracket, inside `depth` open ones, and skips the white space
    /// after the bracket; a container that would be level `MAX_DEPTH + 1` is refused at its bracket.
    fn nest(&mut self, depth: usize) -> Result<(), StrictError> {
        if depth >= MAX_DEPTH {
            return Err(self.error(DEPTH_REASON));
        }
        self.at += 1;
        self.space();
        Ok(())
    }

    /// Consumes `,` and the whitespace after it, or `close`, and returns whether `close` ended the list.
    fn separator(&mut self, close: u8, reason: &'static str) -> Result<bool, StrictError> {
        match self.peek() {
            Some(b',') => {
                self.at += 1;
                self.space();
                Ok(false)
            }
            Some(byte) if byte == close => {
                self.at += 1;
                Ok(true)
            }
            _ => Err(self.error(reason)),
        }
    }

    /// Reads a key, the `:` behind it and the white space on both sides of the `:`.
    #[inline]
    fn key(&mut self) -> Result<Text, StrictError> {
        if self.peek() != Some(b'"') {
            return Err(self.error("expected a key"));
        }
        let key = self.string()?;
        self.space();
        if self.peek() != Some(b':') {
            return Err(self.error("expected ':'"));
        }
        self.at += 1;
        self.space();
        Ok(key)
    }

    /// `closed` is the value of a read object: the array of its keys and values when the read keeps every
    /// member, else the object.
    fn closed(&self, members: Object, listed: Vec<Value>) -> Value {
        if self.mode == Mode::Members {
            Value::Array(listed)
        } else {
            Value::Object(members)
        }
    }

    fn number(&mut self) -> Result<Value, StrictError> {
        let start = self.at;
        let negative = self.peek() == Some(b'-');
        if negative {
            self.at += 1;
        }
        let digits = self.at;
        match self.peek() {
            Some(b'0') => self.at += 1,
            Some(b'1'..=b'9') => {
                self.digits();
            }
            _ => return Err(self.error("expected a digit")),
        }
        let integer = self.at;
        if self.peek() == Some(b'.') && self.text.get(self.at + 1).is_some_and(u8::is_ascii_digit) {
            self.at += 1;
            self.digits();
        }
        if matches!(self.peek(), Some(b'e' | b'E')) {
            let mark = self.at;
            self.at += 1;
            if matches!(self.peek(), Some(b'+' | b'-')) {
                self.at += 1;
            }
            if self.digits() == 0 {
                self.at = mark;
            }
        }
        let text = std::str::from_utf8(&self.text[start..self.at]).expect("a number is ASCII");
        if self.at > integer {
            let value = nearest_double(text);
            if self.mode == Mode::Strict {
                double(text, value).map_err(StrictError::Number)?;
            }
            return Ok(Value::Float(value));
        }
        if integer - digits > MAX_INTEGER_DIGITS {
            return Err(StrictError::Syntax(error_at(
                start,
                "an integer of more digits than the reader takes",
            )));
        }
        Ok(Value::Integer(
            Integer::from_digits(negative, &text[digits - start..])
                .expect("the digits are ASCII digits"),
        ))
    }

    fn string(&mut self) -> Result<Text, StrictError> {
        self.at += 1;
        let mut text = Text::new();
        loop {
            let start = self.at;
            while self
                .peek()
                .is_some_and(|byte| byte != b'"' && byte != b'\\' && byte >= 0x20)
            {
                self.at += 1;
            }
            text.push_str(
                std::str::from_utf8(&self.text[start..self.at])
                    .expect("a run of whole UTF-8 sequences"),
            );
            match self.peek() {
                Some(b'"') => {
                    self.at += 1;
                    return Ok(text);
                }
                Some(b'\\') => {
                    self.at += 1;
                    let code = self.escape()?;
                    text.push_code_point(code)
                        .expect("an escape names at most U+10FFFF");
                }
                Some(_) => return Err(self.error("a control character in a string")),
                None => return Err(self.error("an unterminated string")),
            }
        }
    }

    /// `self.at` must point to the byte after the backslash.
    fn escape(&mut self) -> Result<u32, StrictError> {
        let escaped = match self.peek() {
            Some(b'u') => return self.unicode(),
            Some(b'"') => b'"',
            Some(b'\\') => b'\\',
            Some(b'/') => b'/',
            Some(b'b') => 0x8,
            Some(b'f') => 0xc,
            Some(b'n') => b'\n',
            Some(b'r') => b'\r',
            Some(b't') => b'\t',
            Some(_) => return Err(self.error("an invalid escape")),
            None => return Err(self.error("an unterminated string")),
        };
        self.at += 1;
        Ok(u32::from(escaped))
    }

    /// `self.at` must point to the `u` of the first escape. A high surrogate joins an immediately following
    /// `\u` escape encoding a low surrogate; any other code unit stands alone.
    fn unicode(&mut self) -> Result<u32, StrictError> {
        let first = self.code_unit()?;
        if (0xd800..0xdc00).contains(&first) && self.rest_starts_with(b"\\u") {
            let mark = self.at;
            self.at += 1;
            let second = self.code_unit()?;
            if (0xdc00..0xe000).contains(&second) {
                return Ok(0x10000 + ((first - 0xd800) << 10) + (second - 0xdc00));
            }
            self.at = mark;
        }
        Ok(first)
    }

    fn code_unit(&mut self) -> Result<u32, StrictError> {
        let digits = self
            .text
            .get(self.at + 1..self.at + 5)
            .ok_or(self.error("an invalid \\u escape"))?;
        let mut code = 0;
        for &digit in digits {
            let value = char::from(digit)
                .to_digit(16)
                .ok_or(self.error("an invalid \\u escape"))?;
            code = code * 16 + value;
        }
        self.at += 5;
        Ok(code)
    }
}

/// `double` passes a token with a fraction or an exponent whose nearest double `value` is finite and has the
/// token's decimal value as its shortest form.
fn double(token: &str, value: f64) -> Result<(), Unnumber> {
    if !value.is_finite() {
        return Err(Unnumber::Range(token.to_owned()));
    }
    if spells_shortest(token, value) {
        Ok(())
    } else {
        Err(Unnumber::Digits(token.to_owned()))
    }
}

fn error_at(offset: usize, reason: &'static str) -> Error {
    Error { offset, reason }
}

/// `dump` writes what [`text`] writes, then a newline.
pub fn dump(value: &Value) -> String {
    let mut out = text(value);
    out.push('\n');
    out
}

/// `text` uses the layout of Python's `json.dumps(value, separators=(",", ":"))`: members in document order,
/// `,` between items, `:` after a key, non-ASCII code points as `\uXXXX` escapes, and non-finite floats as
/// `NaN`, `Infinity` and `-Infinity`.
pub fn text(value: &Value) -> String {
    written(value, Layout::COMPACT)
}

/// `line` uses the layout of Python's `json.dumps(value)`: members in document order, `, ` between items,
/// `: ` after a key, non-ASCII code points as `\uXXXX` escapes, non-finite floats as `NaN`, `Infinity`
/// and `-Infinity`, and no newline.
pub fn line(value: &Value) -> String {
    written(value, Layout::LINE)
}

/// `line_sorted` uses the layout of Python's `json.dumps(value, sort_keys=True)`: the layout of [`line`]
/// with object keys sorted by code point.
pub fn line_sorted(value: &Value) -> String {
    written(value, Layout::LINE_SORTED)
}

/// `text_sorted` uses the layout of Python's `json.dumps(value, separators=(",", ":"), sort_keys=True)`:
/// the layout of [`text`] with object keys sorted by code point.
pub fn text_sorted(value: &Value) -> String {
    written(value, Layout::COMPACT_SORTED)
}

/// `indented` uses the layout of Python's `json.dumps(value, indent=2, sort_keys=True)`: object keys sorted
/// by code point, each member and item on its own line, two spaces per level, `: ` after a key, and `[]` and
/// `{}` for empty containers.
///
/// # Errors
///
/// `indented` refuses a non-finite float.
pub fn indented(value: &Value) -> Result<String, NonFinite> {
    let mut out = String::new();
    write(value, &mut out, Layout::SORTED)?;
    Ok(out)
}

/// `indented_in_order` uses the layout of Python's `json.dumps(value, indent=2)`: the layout of
/// [`indented`] with members in document order and non-finite floats as `NaN`, `Infinity` and
/// `-Infinity`.
pub fn indented_in_order(value: &Value) -> String {
    written(value, Layout::IN_ORDER)
}

fn written(value: &Value, layout: Layout) -> String {
    let mut out = String::new();
    write(value, &mut out, layout)
        .expect("a layout that writes non-finite floats writes every value");
    out
}

/// `indented_by` uses the layout of [`indented`] with `width` spaces per level, as Python's
/// `json.dumps(value, indent=width, sort_keys=True)` writes it.
///
/// The indented layout starts each member and item on a line of its own with two spaces per level of
/// depth, and a string writes each line break as an escape, so every line's leading spaces count its
/// depth twice.
///
/// # Errors
///
/// `indented_by` refuses a non-finite float.
pub fn indented_by(value: &Value, width: u8) -> Result<String, NonFinite> {
    Ok(reindented(&indented(value)?, width))
}

/// `indented_in_order_by` uses the layout of [`indented_in_order`] with `width` spaces per level, as
/// Python's `json.dumps(value, indent=width)` writes it: members in document order and non-finite floats
/// as `NaN`, `Infinity` and `-Infinity`.
pub fn indented_in_order_by(value: &Value, width: u8) -> String {
    reindented(&indented_in_order(value), width)
}

/// `indented_by_nonfinite` uses the layout of [`indented_by`] and writes a non-finite float as `NaN`,
/// `Infinity` or `-Infinity`, as Python's `json.dumps(value, indent=width, sort_keys=True)` writes it.
pub fn indented_by_nonfinite(value: &Value, width: u8) -> String {
    reindented(&written(value, Layout::SORTED_NONFINITE), width)
}

/// The input uses two spaces per nesting level. JSON strings escape line breaks, so leading spaces on
/// each line belong to the indentation.
fn reindented(two: &str, width: u8) -> String {
    let mut out = String::with_capacity(two.len());
    for (at, line) in two.split('\n').enumerate() {
        if at > 0 {
            out.push('\n');
        }
        let body = line.trim_start_matches(' ');
        let depth = (line.len() - body.len()) / 2;
        out.push_str(&" ".repeat(depth * usize::from(width)));
        out.push_str(body);
    }
    out
}

/// `indented_unescaped` uses the layout of Python's
/// `json.dumps(value, indent=width, sort_keys=True, ensure_ascii=False)`: the layout of [`indented_by`]
/// with every code point from U+0020 up written as itself, `"` and `\` aside, and non-finite floats as
/// `NaN`, `Infinity` and `-Infinity`. A line feed, a carriage return, a tab, a backspace and a form feed
/// take their short escapes. Every other code point below U+0020 takes a `\uXXXX` escape.
///
/// # Errors
///
/// `indented_unescaped` refuses a string or a key that holds a surrogate, which UTF-8 does not encode.
pub fn indented_unescaped(value: &Value, width: u8) -> Result<String, Surrogate> {
    if let Some(code) = surrogate(value) {
        return Err(Surrogate(code));
    }
    Ok(reindented(&written(value, Layout::SORTED_UNESCAPED), width))
}

/// The first surrogate of a key or a string of `value`, in document order.
fn surrogate(value: &Value) -> Option<u32> {
    let of = |text: &Text| {
        text.code_points()
            .find(|code| (0xd800..=0xdfff).contains(code))
    };
    match value {
        Value::String(text) => of(text),
        Value::Array(items) => items.iter().find_map(surrogate),
        Value::Object(object) => object
            .iter()
            .find_map(|(key, member)| of(key).or_else(|| surrogate(member))),
        _ => None,
    }
}

/// A surrogate code point that [`indented_unescaped`] refuses, since UTF-8 does not encode it.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct Surrogate(u32);

impl Surrogate {
    pub fn code(self) -> u32 {
        self.0
    }
}

impl fmt::Display for Surrogate {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        write!(f, "the surrogate U+{:04X} has no UTF-8 form", self.0)
    }
}

impl std::error::Error for Surrogate {}

/// A float [`indented`] and [`indented_by`] refuse: `NaN`, `Infinity` or `-Infinity`.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct NonFinite(f64);

impl NonFinite {
    pub fn value(self) -> f64 {
        self.0
    }
}

impl fmt::Display for NonFinite {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        write!(f, "the float {} has no JSON form", repr_float(self.0))
    }
}

impl std::error::Error for NonFinite {}

/// How a writer lays a value out: `depth` is `None` in the layouts of one line and the nesting depth of
/// the value in an indented one, `spaced` puts a space after each `,` and `:` of a line, `sort_keys` sorts
/// object keys, `finite_only` refuses non-finite floats, and `ascii` escapes every code point above
/// U+007E.
#[derive(Clone, Copy)]
struct Layout {
    depth: Option<usize>,
    spaced: bool,
    sort_keys: bool,
    finite_only: bool,
    ascii: bool,
}

impl Layout {
    const COMPACT: Self = Self {
        depth: None,
        spaced: false,
        sort_keys: false,
        finite_only: false,
        ascii: true,
    };
    const LINE: Self = Self {
        depth: None,
        spaced: true,
        sort_keys: false,
        finite_only: false,
        ascii: true,
    };
    const LINE_SORTED: Self = Self {
        sort_keys: true,
        ..Self::LINE
    };
    const COMPACT_SORTED: Self = Self {
        sort_keys: true,
        ..Self::COMPACT
    };
    const SORTED: Self = Self {
        depth: Some(0),
        spaced: false,
        sort_keys: true,
        finite_only: true,
        ascii: true,
    };
    const SORTED_UNESCAPED: Self = Self {
        finite_only: false,
        ascii: false,
        ..Self::SORTED
    };
    const SORTED_NONFINITE: Self = Self {
        finite_only: false,
        ..Self::SORTED
    };
    const IN_ORDER: Self = Self {
        depth: Some(0),
        spaced: false,
        sort_keys: false,
        finite_only: false,
        ascii: true,
    };

    fn inner(self) -> Self {
        Self {
            depth: self.depth.map(|depth| depth + 1),
            ..self
        }
    }
}

fn write(value: &Value, out: &mut String, layout: Layout) -> Result<(), NonFinite> {
    match value {
        Value::Object(object) if layout.sort_keys => {
            let mut members: Vec<&(Text, Value)> = object.iter().collect();
            members.sort_by(|left, right| left.0.cmp(&right.0));
            write_items(&members, ('{', '}'), layout, out, |member, out, inner| {
                write_member(member, out, inner)
            })?;
        }
        Value::Object(object) => write_items(&object.0, ('{', '}'), layout, out, write_member)?,
        Value::Array(items) => write_items(items, ('[', ']'), layout, out, write)?,
        Value::String(text) => write_string(text, out, layout.ascii),
        Value::Integer(integer) => out.push_str(&integer.to_string()),
        Value::Float(value) if value.is_finite() => out.push_str(&repr_float(*value)),
        Value::Float(value) if layout.finite_only => return Err(NonFinite(*value)),
        Value::Float(value) if value.is_nan() => out.push_str("NaN"),
        Value::Float(value) if *value > 0.0 => out.push_str("Infinity"),
        Value::Float(_) => out.push_str("-Infinity"),
        Value::Bool(true) => out.push_str("true"),
        Value::Bool(false) => out.push_str("false"),
        Value::Null => out.push_str("null"),
    }
    Ok(())
}

fn write_member(
    (key, member): &(Text, Value),
    out: &mut String,
    inner: Layout,
) -> Result<(), NonFinite> {
    write_string(key, out, inner.ascii);
    out.push_str(if inner.depth.is_some() || inner.spaced {
        ": "
    } else {
        ":"
    });
    write(member, out, inner)
}

fn write_items<T>(
    items: &[T],
    (open, close): (char, char),
    layout: Layout,
    out: &mut String,
    mut each: impl FnMut(&T, &mut String, Layout) -> Result<(), NonFinite>,
) -> Result<(), NonFinite> {
    let line = |out: &mut String, depth: usize| {
        out.push('\n');
        out.push_str(&"  ".repeat(depth));
    };
    out.push(open);
    let inner = layout.inner();
    for (at, item) in items.iter().enumerate() {
        if at > 0 {
            out.push(',');
            if inner.spaced {
                out.push(' ');
            }
        }
        if let Some(depth) = inner.depth {
            line(out, depth);
        }
        each(item, out, inner)?;
    }
    if let (Some(depth), false) = (layout.depth, items.is_empty()) {
        line(out, depth);
    }
    out.push(close);
    Ok(())
}

fn write_string(text: &Text, out: &mut String, ascii: bool) {
    out.push('"');
    for code in text.code_points() {
        let plain = if ascii { 0x20..=0x7e } else { 0x20..=0x10_ffff };
        match code {
            0x22 => out.push_str("\\\""),
            0x5c => out.push_str("\\\\"),
            0xa => out.push_str("\\n"),
            0xd => out.push_str("\\r"),
            0x9 => out.push_str("\\t"),
            0x8 => out.push_str("\\b"),
            0xc => out.push_str("\\f"),
            _ if plain.contains(&code) && char::from_u32(code).is_some() => {
                out.extend(char::from_u32(code));
            }
            0x1_0000.. => {
                let offset = code - 0x1_0000;
                let (high, low) = (0xd800 + (offset >> 10), 0xdc00 + (offset & 0x3ff));
                out.push_str(&format!("\\u{high:04x}\\u{low:04x}"));
            }
            _ => out.push_str(&format!("\\u{code:04x}")),
        }
    }
    out.push('"');
}

#[cfg(test)]
#[path = "json_tests.rs"]
pub(crate) mod tests;
