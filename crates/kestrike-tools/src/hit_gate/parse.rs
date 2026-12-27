//! The JSON parse of a file's bytes: one UTF-8 byte order mark dropped, then UTF-8, then one JSON value as
//! [`json::parse`] reads it, with `NaN` and the infinities taken and a repeated key's last value kept.
//! [`parse_unique`] and [`parse_command_unique`] refuse an object that repeats a key, at every depth.

use super::refusal::Refusal;
use crate::json::{self, UniqueError, Value};
use crate::text::{Text, text};

const UTF8_MARK: &[u8] = b"\xef\xbb\xbf";
const COMMAND_DEPTH: usize = 900;
const COMMAND_NUMBER_BYTES: usize = 64;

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

/// Decode a command input with at most `COMMAND_DEPTH` open containers and
/// `COMMAND_NUMBER_BYTES` bytes per number token. A syntax error takes precedence if the reader
/// stops at or before the value whose limit would be exceeded.
///
/// # Errors
///
/// Returns the errors of [`parse`]. Attempting to enter a container past `COMMAND_DEPTH` returns
/// a depth refusal. An overlength number token returns a [`Refusal::refused`]
/// `<what> is not JSON: a number token longer than 64 bytes`.
pub(super) fn parse_command(data: &[u8], what: &Text) -> Result<Value, Refusal> {
    let (skipped, decoded) = decoded(data, what)?;
    if decoded.len() > COMMAND_NUMBER_BYTES.min(COMMAND_DEPTH) {
        command_limits(decoded, what)?;
    }
    parse_text(skipped, decoded, what)
}

fn parse_text(skipped: usize, decoded: &str, what: &Text) -> Result<Value, Refusal> {
    json::try_parse(decoded)?.map_err(|error| syntax(skipped, &error, what))
}

fn syntax(skipped: usize, error: &json::Error, what: &Text) -> Refusal {
    Refusal::refused(text!(
        what,
        " is not JSON: ",
        error.reason(),
        " at byte ",
        skipped + error.offset()
    ))
}

/// `parse_unique` decodes `data` as [`parse`] does and refuses an object that repeats a key.
///
/// # Errors
///
/// The errors of [`parse`], and a [`Refusal::refused`] `<what> repeats the object key <key>` with
/// the key written as [`Text::repr`] writes it.
pub fn parse_unique(data: &[u8], what: &Text) -> Result<Value, Refusal> {
    let (skipped, decoded) = decoded(data, what)?;
    unique_text(skipped, decoded, what)
}

/// `parse_command_unique` decodes `data` as [`parse_unique`] does and applies the limits of
/// [`parse_command`] before checking for repeated keys.
///
/// # Errors
///
/// The errors of [`parse_command`] and of [`parse_unique`].
pub(super) fn parse_command_unique(data: &[u8], what: &Text) -> Result<Value, Refusal> {
    let (skipped, decoded) = decoded(data, what)?;
    if decoded.len() > COMMAND_NUMBER_BYTES.min(COMMAND_DEPTH) {
        command_limits(decoded, what)?;
    }
    unique_text(skipped, decoded, what)
}

fn unique_text(skipped: usize, decoded: &str, what: &Text) -> Result<Value, Refusal> {
    json::try_parse_unique(decoded)?.map_err(|error| match error {
        UniqueError::Syntax(error) => syntax(skipped, &error, what),
        UniqueError::Repeated(key, _) => {
            Refusal::refused(text!(what, " repeats the object key ", key.repr()))
        }
    })
}

// A syntax error at or before `start` stops the reader before it enters the value.
fn reaches_value(decoded: &str, start: usize, through: usize) -> Result<bool, json::Unfit> {
    Ok(match json::try_parse(&decoded[..=through])? {
        Ok(_) => true,
        Err(error) => error.offset() > start,
    })
}

// Scan token candidates outside strings, including values of repeated members. Confirm an
// over-limit candidate with the reader. An earlier syntax error leaves the full parse to report it.
#[inline(never)]
fn command_limits(decoded: &str, what: &Text) -> Result<(), Refusal> {
    let bytes = decoded.as_bytes();
    let mut depth = 0_usize;
    let mut string = false;
    let mut scan = bytes.iter().copied().enumerate();
    while let Some((at, byte)) = scan.next() {
        if string {
            match byte {
                b'\\' => {
                    scan.next();
                }
                b'"' => string = false,
                _ => (),
            }
            continue;
        }
        match byte {
            b'"' => string = true,
            b'}' | b']' => depth = depth.saturating_sub(1),
            b'{' | b'[' => {
                depth += 1;
                if depth > COMMAND_DEPTH {
                    if reaches_value(decoded, at, at)? {
                        return Err(Refusal::refused(text!(
                            what,
                            " is not JSON: nesting deeper than ",
                            COMMAND_DEPTH,
                            " levels"
                        )));
                    }
                    break;
                }
            }
            b'-' | b'0'..=b'9' if bytes.len() - at > COMMAND_NUMBER_BYTES => {
                let length = number_prefix_len(&bytes[at..]);
                if length > COMMAND_NUMBER_BYTES {
                    let digit = at + usize::from(byte == b'-');
                    if reaches_value(decoded, at, digit)? {
                        return Err(Refusal::refused(text!(
                            what,
                            " is not JSON: a number token longer than ",
                            COMMAND_NUMBER_BYTES,
                            " bytes"
                        )));
                    }
                    break;
                }
                if length > 1 {
                    scan.nth(length - 2);
                }
            }
            _ => (),
        }
    }
    Ok(())
}

// Include room for an exponent marker at the first byte past the bound, its optional sign and
// its first digit. Count a fraction or exponent only when it contains digits.
fn number_prefix_len(bytes: &[u8]) -> usize {
    let bytes = &bytes[..bytes.len().min(COMMAND_NUMBER_BYTES + 3)];
    let digits = |rest: &[u8]| rest.iter().take_while(|byte| byte.is_ascii_digit()).count();
    let start = usize::from(bytes.first() == Some(&b'-'));
    let mut end = match bytes.get(start) {
        Some(b'0') => start + 1,
        Some(b'1'..=b'9') => start + digits(&bytes[start..]),
        _ => return 0,
    };
    if bytes.get(end) == Some(&b'.') {
        let count = digits(&bytes[end + 1..]);
        if count > 0 {
            end += 1 + count;
        }
    }
    if matches!(bytes.get(end), Some(b'e' | b'E')) {
        let signed = matches!(bytes.get(end + 1), Some(b'+' | b'-'));
        let start = end + 1 + usize::from(signed);
        let count = digits(&bytes[start..]);
        if count > 0 {
            end = start + count;
        }
    }
    end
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
