//! The JSON parse of a file's bytes: one UTF-8 byte order mark dropped, then UTF-8, then one JSON value as
//! [`json::parse`] reads it, with `NaN` and the infinities taken and a repeated key's last value kept.

use super::refusal::Refusal;
use crate::json::{self, Value};
use crate::text::{Text, text};

const UTF8_MARK: &[u8] = b"\xef\xbb\xbf";
const COMMAND_DEPTH: usize = 900;

pub(super) type Decode = fn(&[u8], &Text) -> Result<Value, Refusal>;

/// `parse` decodes `data` as one JSON value. A byte offset in a reason counts from the first byte of
/// `data`, the byte order mark included. A number with a fraction or an exponent stands as the float
/// nearest its exact decimal value, whatever the count of its digits and the size of its exponent.
///
/// The reader tracks open containers iteratively on the heap, and it refuses inputs nested past
/// [`json::MAX_DEPTH`] levels. It drops a value it discards, such as the earlier value of a repeated
/// key, with calls on each of that value's levels, so a thread with a small stack can run out of it
/// on such an input.
///
/// # Errors
///
/// A [`Refusal::refused`] `<what> is not JSON: <reason>`: for bytes that are no UTF-8, the reason
/// `the bytes are not UTF-8 from byte <offset>`; for text that is no JSON value, the reader's reason and
/// its offset, nesting past [`json::MAX_DEPTH`] and an integer of more than
/// [`json::MAX_INTEGER_DIGITS`] digits included. [`Refusal::unfit`] where a reservation fails that
/// [`json::try_parse`] lists under its errors.
pub fn parse(data: &[u8], what: &Text) -> Result<Value, Refusal> {
    let (skipped, decoded) = decoded(data, what)?;
    parse_text(skipped, decoded, what)
}

/// Decode a command input with at most `COMMAND_DEPTH` open containers. The reader's syntax error
/// takes precedence if it stops at or before the bracket that would exceed the limit.
///
/// # Errors
///
/// Returns the errors of [`parse`]. Attempting to enter a container past `COMMAND_DEPTH` returns
/// a depth refusal.
pub(super) fn parse_command(data: &[u8], what: &Text) -> Result<Value, Refusal> {
    let (skipped, decoded) = decoded(data, what)?;
    if let Some(at) = excess_opening(decoded.as_bytes())
        && reaches_value(decoded, at, at)?
    {
        return Err(Refusal::refused(text!(
            what,
            " is not JSON: nesting deeper than ",
            COMMAND_DEPTH,
            " levels"
        )));
    }
    parse_text(skipped, decoded, what)
}

fn parse_text(skipped: usize, decoded: &str, what: &Text) -> Result<Value, Refusal> {
    json::try_parse(decoded)?.map_err(|error| {
        Refusal::refused(text!(
            what,
            " is not JSON: ",
            error.reason(),
            " at byte ",
            skipped + error.offset()
        ))
    })
}

// A syntax error at or before `start` stops the reader before it enters the value.
fn reaches_value(decoded: &str, start: usize, through: usize) -> Result<bool, json::Unfit> {
    Ok(match json::try_parse(&decoded[..=through])? {
        Ok(_) => true,
        Err(error) => error.offset() > start,
    })
}

// Count containers outside quoted strings, including those in values of repeated members.
fn excess_opening(bytes: &[u8]) -> Option<usize> {
    if bytes.len() <= COMMAND_DEPTH {
        return None;
    }
    let mut depth = 0_usize;
    let mut string = false;
    let mut bytes = bytes.iter().copied().enumerate();
    while let Some((at, byte)) = bytes.next() {
        if string {
            match byte {
                b'\\' => {
                    bytes.next();
                }
                b'"' => string = false,
                _ => (),
            }
        } else {
            match byte {
                b'"' => string = true,
                b'}' | b']' => depth = depth.saturating_sub(1),
                b'{' | b'[' => {
                    depth += 1;
                    if depth > COMMAND_DEPTH {
                        return Some(at);
                    }
                }
                _ => (),
            }
        }
    }
    None
}

/// `decoded` drops one UTF-8 byte order mark from `data` and returns the count of bytes dropped, 3 or 0,
/// beside the text of the rest.
///
/// # Errors
///
/// A [`Refusal::refused`] `<what> is not JSON: the bytes are not UTF-8 from byte <offset>`, the offset
/// counted from the first byte of `data`.
pub(crate) fn decoded<'d>(data: &'d [u8], what: &Text) -> Result<(usize, &'d str), Refusal> {
    let refused = |reason: Text| Refusal::refused(text!(what, " is not JSON: ", reason));
    let (skipped, body) = match data.strip_prefix(UTF8_MARK) {
        Some(body) => (UTF8_MARK.len(), body),
        None => (0, data),
    };
    let decoded = std::str::from_utf8(body).map_err(|error| {
        refused(text!(
            "the bytes are not UTF-8 from byte ",
            skipped + error.valid_up_to()
        ))
    })?;
    Ok((skipped, decoded))
}

#[cfg(test)]
#[path = "parse_tests.rs"]
mod tests;
