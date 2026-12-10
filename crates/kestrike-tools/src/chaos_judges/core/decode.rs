//! The first error Python 3.9 raises when it decodes bytes as UTF-8 and reads the text with
//! `json.loads` under a hook that refuses a member named twice, with the words of `str(error)`.
//!
//! The scan follows the interpreter's C scanner token by token and records each `Fault::Decode` with
//! the scanner's message at a byte offset, which [`words`] converts to the code point offset, the line
//! and the column. `levels` is the number of interpreter call levels the scanner has left at its
//! start: each open array or object takes one, the hook takes one more while an object closes, raising
//! the hook's `ValueError` takes two, and raising a `JSONDecodeError` inside a container takes three.
//! A step past `levels` is the interpreter's `RecursionError`.

use std::collections::{HashSet, TryReserveError};
use std::ops::Range;

/// Byte ranges of a top-level member's quoted name and value in the validated UTF-8 input.
pub(super) type MemberSpan = (Range<usize>, Range<usize>);

use crate::json::Text;
use crate::python;
use crate::text::try_format;
use crate::tools::chaos_validate_contract::fallible;

/// The digits of the longest integer the interpreter converts.
const DIGITS: usize = 4300;

const VALUE: &str = "Expecting value";
const NAME: &str = "Expecting property name enclosed in double quotes";
const COLON: &str = "Expecting ':' delimiter";
const COMMA: &str = "Expecting ',' delimiter";
const CONTROL: &str = "Invalid control character at";
const UNTERMINATED: &str = "Unterminated string starting at";
const ESCAPE: &str = "Invalid \\escape";
const HEX: &str = "Invalid \\uXXXX escape";

/// What the interpreter raises on a text.
#[derive(Debug, PartialEq, Eq)]
pub(super) enum Fault {
    /// `Decode` stores the `JSONDecodeError` message and the byte offset that [`words`] converts to a
    /// code point offset.
    Decode(&'static str, usize),
    /// A `RecursionError`.
    Deep,
    /// A `ValueError` for an integer of this many digits.
    Digits(usize),
    /// The hook's `ValueError` for the member name that stands twice.
    Repeated(Text),
    /// A `MemoryError`: a reservation for a name, the name set or a field span failed.
    Memory,
}

/// `words` gives `str(error)` of `fault` raised on `text`: a `JSONDecodeError` names its line, its
/// column and its offset in code points.
pub(super) fn words(text: &str, fault: &Fault) -> Result<String, TryReserveError> {
    match fault {
        Fault::Decode(message, at) => {
            let before = &text[..*at];
            let position = before.chars().count();
            let line = before.matches('\n').count() + 1;
            let column = before
                .rsplit('\n')
                .next()
                .map_or(0, |tail| tail.chars().count())
                + 1;
            try_format(format_args!(
                "{message}: line {line} column {column} (char {position})"
            ))
        }
        Fault::Deep => try_format(format_args!(
            "the document nests deeper than the parser reads"
        )),
        Fault::Digits(digits) => try_format(format_args!(
            "Exceeds the limit ({DIGITS}) for integer string conversion: value has {digits} digits; \
             use sys.set_int_max_str_digits() to increase the limit"
        )),
        Fault::Repeated(name) => repeated_words(name),
        Fault::Memory => Ok(String::new()),
    }
}

pub(super) fn repeated_words(name: &Text) -> Result<String, TryReserveError> {
    let shown = python::try_quoted_3_9(&name.try_prefix(80)?)?;
    try_format(format_args!(
        "the member {shown} stands twice in one object"
    ))
}

struct Scan<'a> {
    s: &'a [u8],
    levels: usize,
}

const fn space(byte: u8) -> bool {
    matches!(byte, b' ' | b'\t' | b'\n' | b'\r')
}

fn hex4(digits: Option<&[u8]>) -> Option<u32> {
    digits?.iter().try_fold(0u32, |code, &digit| {
        Some((code << 4) | char::from(digit).to_digit(16)?)
    })
}

impl Scan<'_> {
    fn skip(&self, mut at: usize) -> usize {
        while self.s.get(at).is_some_and(|&byte| space(byte)) {
            at += 1;
        }
        at
    }

    /// The `JSONDecodeError` the scanner raises with `open` containers open, or the
    /// `RecursionError` that takes its place when `open + 3 > self.levels`.
    fn raised(&self, message: &'static str, at: usize, open: usize) -> Fault {
        match open + 3 > self.levels {
            true => Fault::Deep,
            false => Fault::Decode(message, at),
        }
    }

    fn term(&self, at: usize, open: usize) -> Result<usize, Fault> {
        let rest = self.s.get(at..).unwrap_or_default();
        let constant = |word: &[u8]| rest.starts_with(word).then_some(at + word.len());
        // The scanner converts `NaN`, `Infinity` and `-Infinity` through a call, which takes one
        // call level.
        let called = |word: &[u8]| match constant(word) {
            Some(_) if open + 1 > self.levels => Err(Fault::Deep),
            found => Ok(found),
        };
        let found = match rest.first() {
            None => return Err(Fault::Decode(VALUE, at)),
            Some(b'"') => return self.string(at + 1, open, None),
            Some(b'{' | b'[') if open + 1 > self.levels => return Err(Fault::Deep),
            Some(b'{') => return self.members(at + 1, open + 1, None),
            Some(b'[') => return self.array(at + 1, open + 1),
            Some(b'n') => constant(b"null"),
            Some(b't') => constant(b"true"),
            Some(b'f') => constant(b"false"),
            Some(b'N') => called(b"NaN")?,
            Some(b'I') => called(b"Infinity")?,
            Some(b'-') => called(b"-Infinity")?,
            Some(_) => None,
        };
        match found {
            Some(next) => Ok(next),
            None => self.number(at),
        }
    }

    fn number(&self, start: usize) -> Result<usize, Fault> {
        let s = self.s;
        let digit = |at: usize| s.get(at).is_some_and(u8::is_ascii_digit);
        let is = |at: usize, bytes: &[u8]| s.get(at).is_some_and(|byte| bytes.contains(byte));
        let mut at = start + usize::from(s[start] == b'-');
        let first = at;
        match s.get(at) {
            Some(b'1'..=b'9') => {
                while digit(at) {
                    at += 1;
                }
            }
            Some(b'0') => at += 1,
            _ => return Err(Fault::Decode(VALUE, start)),
        }
        let whole = at - first;
        let mut float = false;
        if is(at, b".") && digit(at + 1) {
            float = true;
            at += 2;
            while digit(at) {
                at += 1;
            }
        }
        if is(at, b"eE") && at + 1 < s.len() {
            let exponent = at;
            at += 1;
            if is(at, b"+-") && at + 1 < s.len() {
                at += 1;
            }
            while digit(at) {
                at += 1;
            }
            match s[at - 1].is_ascii_digit() {
                true => float = true,
                false => at = exponent,
            }
        }
        match !float && whole > DIGITS {
            true => Err(Fault::Digits(whole)),
            false => Ok(at),
        }
    }

    /// `string` scans from `begin`, the byte behind the opening quote, to the byte behind the closing
    /// one. When `out` is `Some`, `string` appends the decoded code points to the supplied vector.
    fn string(
        &self,
        begin: usize,
        open: usize,
        mut out: Option<&mut Vec<u32>>,
    ) -> Result<usize, Fault> {
        let s = self.s;
        let mut end = begin;
        loop {
            let plain = s[end..]
                .iter()
                .position(|&byte| matches!(byte, b'"' | b'\\' | ..=0x1f));
            let Some(next) = plain.map(|length| end + length) else {
                return Err(self.raised(UNTERMINATED, begin - 1, open));
            };
            if s[next] <= 0x1f {
                return Err(self.raised(CONTROL, next, open));
            }
            if let Some(out) = out.as_mut() {
                let chunk = std::str::from_utf8(&s[end..next]).unwrap_or_default();
                fallible(|| out.try_reserve(chunk.len())).map_err(|_| Fault::Memory)?;
                out.extend(chunk.chars().map(u32::from));
            }
            if s[next] == b'"' {
                return Ok(next + 1);
            }
            let Some(&escape) = s.get(next + 1) else {
                return Err(self.raised(UNTERMINATED, begin - 1, open));
            };
            let code = if escape == b'u' {
                let first = next + 2;
                end = first + 4;
                if end >= s.len() {
                    return Err(self.raised(HEX, first - 1, open));
                }
                let mut code =
                    hex4(s.get(first..end)).ok_or_else(|| self.raised(HEX, end - 5, open))?;
                let paired = (0xd800..0xdc00).contains(&code)
                    && end + 6 < s.len()
                    && s[end..].starts_with(b"\\u");
                if paired {
                    let low = hex4(s.get(end + 2..end + 6))
                        .ok_or_else(|| self.raised(HEX, end + 1, open))?;
                    if (0xdc00..0xe000).contains(&low) {
                        code = 0x1_0000 + ((code - 0xd800) << 10) + (low - 0xdc00);
                        end += 6;
                    }
                }
                code
            } else {
                end = next + 2;
                match escape {
                    b'"' | b'\\' | b'/' => u32::from(escape),
                    b'b' => 0x08,
                    b'f' => 0x0c,
                    b'n' => 0x0a,
                    b'r' => 0x0d,
                    b't' => 0x09,
                    _ => return Err(self.raised(ESCAPE, next, open)),
                }
            };
            if let Some(out) = out.as_mut() {
                fallible(|| out.try_reserve(1)).map_err(|_| Fault::Memory)?;
                out.push(code);
            }
        }
    }

    fn members(
        &self,
        begin: usize,
        open: usize,
        mut spans: Option<&mut Vec<MemberSpan>>,
    ) -> Result<usize, Fault> {
        let s = self.s;
        let mut at = self.skip(begin);
        let mut names = HashSet::new();
        let mut twice = None;
        if s.get(at) != Some(&b'}') {
            loop {
                if s.get(at) != Some(&b'"') {
                    return Err(self.raised(NAME, at, open));
                }
                let mut name = Vec::new();
                let wanted = twice.is_none().then_some(&mut name);
                let start = at;
                let end = self.string(at + 1, open, wanted)?;
                at = self.skip(end);
                if twice.is_none() && names.contains(&name) {
                    twice = Some(name);
                } else {
                    fallible(|| names.try_reserve(1)).map_err(|_| Fault::Memory)?;
                    names.insert(name);
                }
                if s.get(at) != Some(&b':') {
                    return Err(self.raised(COLON, at, open));
                }
                let first = self.skip(at + 1);
                let last = self.term(first, open)?;
                if let Some(spans) = spans.as_deref_mut() {
                    fallible(|| spans.try_reserve(1)).map_err(|_| Fault::Memory)?;
                    spans.push((start..end, first..last));
                }
                at = self.skip(last);
                match s.get(at) {
                    Some(b'}') => break,
                    Some(b',') => at = self.skip(at + 1),
                    _ => return Err(self.raised(COMMA, at, open)),
                }
            }
        }
        let hook = 1 + usize::from(twice.is_some());
        if open + hook > self.levels {
            return Err(Fault::Deep);
        }
        let Some(points) = twice else {
            return Ok(at + 1);
        };
        let mut name = Text::new();
        let bytes = points
            .iter()
            .map(|&p| char::from_u32(p).map_or(3, char::len_utf8))
            .sum();
        fallible(|| name.try_reserve(bytes)).map_err(|_| Fault::Memory)?;
        for point in points {
            name.push_code_point(point)
                .expect("the scanner read a code point");
        }
        Err(Fault::Repeated(name))
    }

    fn array(&self, begin: usize, open: usize) -> Result<usize, Fault> {
        let s = self.s;
        let mut at = self.skip(begin);
        if s.get(at) != Some(&b']') {
            loop {
                at = self.skip(self.term(at, open)?);
                match s.get(at) {
                    Some(b']') => break,
                    Some(b',') => at = self.skip(at + 1),
                    _ => return Err(self.raised(COMMA, at, open)),
                }
            }
        }
        Ok(at + 1)
    }
}

/// `fault` gives what the interpreter raises on `text` with `levels` call levels left, or `None` for a
/// text it reads.
pub(super) fn fault(text: &str, levels: usize) -> Option<Fault> {
    scan(text, levels, None).err()
}

/// Validate the whole text with the same error order as `fault`. For an object, return
/// each member's spans in document order; a valid scalar or array gives `None`.
pub(super) fn members(text: &str, levels: usize) -> Result<Option<Vec<MemberSpan>>, Fault> {
    let mut spans = Vec::new();
    Ok(scan(text, levels, Some(&mut spans))?.then_some(spans))
}

fn scan(text: &str, levels: usize, spans: Option<&mut Vec<MemberSpan>>) -> Result<bool, Fault> {
    if text.starts_with('\u{feff}') {
        let message = "Unexpected UTF-8 BOM (decode using utf-8-sig)";
        return Err(Fault::Decode(message, 0));
    }
    let scan = Scan {
        s: text.as_bytes(),
        levels,
    };
    let at = scan.skip(0);
    let object = scan.s.get(at) == Some(&b'{');
    let next = if object && spans.is_some() && levels > 0 {
        scan.members(at + 1, 1, spans)?
    } else {
        scan.term(at, 0)?
    };
    let end = scan.skip(next);
    if end != text.len() {
        return Err(Fault::Decode("Extra data", end));
    }
    Ok(object)
}

#[cfg(test)]
#[path = "decode_tests.rs"]
mod tests;
