//! The JSON parse of a file's bytes: one UTF-8 byte order mark dropped, then UTF-8, then one JSON value as
//! [`json::parse`] reads it, with `NaN` and the infinities taken and a repeated key's last value kept.

use super::refusal::Refusal;
use crate::json::{self, Value};
use crate::text::{Text, text};

const UTF8_MARK: &[u8] = b"\xef\xbb\xbf";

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
    let refused = |reason: Text| Refusal::refused(text!(what, " is not JSON: ", reason));
    let (skipped, decoded) = decoded(data, what)?;
    json::try_parse(decoded)?
        .map_err(|error| refused(text!(error.reason(), " at byte ", skipped + error.offset())))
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
