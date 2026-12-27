//! [`members`] returns each object's decoded member keys and the byte ranges of their values.
//!
//! [`json::try_parse`] decodes each key and validates each value, with depth counted from that
//! value.

use std::ops::Range;

use crate::hit_gate::Refusal;
use crate::json::{self, Value};
use crate::text::Text;

/// Each member's decoded key and the half-open byte range of its value's text, in document order.
pub type Spans = Vec<(Text, Range<usize>)>;

const SPACE: &[u8] = b" \t\n\r";

/// `members` reads the object whose `{` is the byte at `at`, through its matching `}`.
/// Each occurrence of a key contributes one pair. Each range starts at the value's first
/// non-whitespace byte and ends just past its last non-whitespace byte.
/// `members` returns `Ok(None)` when the byte at `at` is not `{` or the object has a syntax error.
///
/// # Errors
///
/// `members` returns [`Refusal::unfit`] if `spans.try_reserve(1)` fails and propagates refusals
/// from [`json::try_parse`].
pub fn members(text: &str, at: usize) -> Result<Option<Spans>, Refusal> {
    let bytes = text.as_bytes();
    if bytes.get(at) != Some(&b'{') {
        return Ok(None);
    }
    let mut spans = Spans::new();
    let mut at = spaced(bytes, at + 1);
    if bytes.get(at) == Some(&b'}') {
        return Ok(Some(spans));
    }
    loop {
        let Some(quote) = string_end(bytes, at) else {
            return Ok(None);
        };
        let Some(Value::String(key)) = read(text, at..quote)? else {
            return Ok(None);
        };
        let colon = spaced(bytes, quote);
        if bytes.get(colon) != Some(&b':') {
            return Ok(None);
        }
        let start = spaced(bytes, colon + 1);
        let Some(stop) = value_stop(bytes, start) else {
            return Ok(None);
        };
        let mut end = stop;
        while end > start && SPACE.contains(&bytes[end - 1]) {
            end -= 1;
        }
        if read(text, start..end)?.is_none() {
            return Ok(None);
        }
        spans.try_reserve(1).map_err(|_| Refusal::unfit())?;
        spans.push((key, start..end));
        if bytes[stop] == b'}' {
            return Ok(Some(spans));
        }
        at = spaced(bytes, stop + 1);
    }
}

fn spaced(bytes: &[u8], mut at: usize) -> usize {
    while bytes.get(at).is_some_and(|byte| SPACE.contains(byte)) {
        at += 1;
    }
    at
}

fn string_end(bytes: &[u8], at: usize) -> Option<usize> {
    if bytes.get(at) != Some(&b'"') {
        return None;
    }
    let mut at = at + 1;
    loop {
        match bytes.get(at)? {
            b'"' => return Some(at + 1),
            b'\\' => at += 2,
            _ => at += 1,
        }
    }
}

fn value_stop(bytes: &[u8], start: usize) -> Option<usize> {
    let (mut at, mut open) = (start, 0_usize);
    loop {
        match bytes.get(at)? {
            b'"' => {
                at = string_end(bytes, at)?;
                continue;
            }
            b'{' | b'[' => open += 1,
            b'}' | b',' if open == 0 => return Some(at),
            b']' if open == 0 => return None,
            b'}' | b']' => open -= 1,
            _ => {}
        }
        at += 1;
    }
}

fn read(text: &str, span: Range<usize>) -> Result<Option<Value>, Refusal> {
    let Some(token) = text.get(span) else {
        return Ok(None);
    };
    Ok(json::try_parse(token)?.ok())
}

#[cfg(test)]
#[path = "spans_tests.rs"]
mod tests;
