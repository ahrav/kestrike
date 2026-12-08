//! `raised` names the exception Python 3.9's `json.loads` raises for a text the JSON reader refuses
//! or that nests past the interpreter's recursion limit.

use crate::chaos_contract::python_text::Raised;
use crate::json::{self, MAX_INTEGER_DIGITS};
use crate::python_errors::json_decode_text;

/// `first_deep` gives the byte offset and the kind of the first array or object of `text` that opens
/// with `depth` arrays and objects open around it; `true` marks an array. It reads quotes, escapes
/// and brackets alone.
fn first_deep(text: &str, depth: usize) -> Option<(usize, bool)> {
    let mut open: usize = 0;
    let mut quoted = false;
    let mut bytes = text.bytes().enumerate();
    while let Some((at, byte)) = bytes.next() {
        match (quoted, byte) {
            (true, b'\\') => {
                bytes.next();
            }
            (_, b'"') => quoted = !quoted,
            (false, b'[' | b'{') if open >= depth => return Some((at, byte == b'[')),
            (false, b'[' | b'{') => open += 1,
            (false, b']' | b'}') => open = open.saturating_sub(1),
            _ => {}
        }
    }
    None
}

fn deep(array: bool) -> Raised {
    let kind = if array { "array" } else { "object" };
    Raised::new(
        "RecursionError",
        format!(
            "maximum recursion depth exceeded while decoding a JSON {kind} from a unicode string"
        ),
    )
}

/// `wide` returns a `ValueError` reporting the number of consecutive ASCII digits at byte offset
/// `at` after skipping an optional `-`.
fn wide(text: &str, at: usize) -> Raised {
    let digits = text.as_bytes().get(at..).unwrap_or_default();
    let digits = digits.strip_prefix(b"-").unwrap_or(digits);
    let count = digits
        .iter()
        .take_while(|byte| byte.is_ascii_digit())
        .count();
    Raised::new(
        "ValueError",
        format!(
            "Exceeds the limit ({MAX_INTEGER_DIGITS}) for integer string conversion: value has \
             {count} digits; use sys.set_int_max_str_digits() to increase the limit"
        ),
    )
}

/// `raised` gives the exception for `text`, which the reader read (`refused` is `None`) or refused
/// with an error, where `depth` nested arrays and objects fit under the recursion limit.
/// `raised` returns `RecursionError` when nesting exceeds `depth` and `refused` is `None`, the first
/// excess opening precedes `error.offset()`, or `error.reason()` is `json::DEPTH_REASON`.
/// For other refusals, `raised` returns `ValueError` for `json::DIGITS_REASON`, `JSONDecodeError`
/// when [`json_decode_text`] supplies a message, and `ValueError` with `error.to_string()` otherwise.
/// It gives `None` for a text that was read and fits.
pub fn raised(text: &str, refused: Option<&json::Error>, depth: usize) -> Option<Raised> {
    let excess = first_deep(text, depth);
    let Some(error) = refused else {
        return excess.map(|(_, array)| deep(array));
    };
    if let Some((at, array)) = excess
        && (at < error.offset() || error.reason() == json::DEPTH_REASON)
    {
        return Some(deep(array));
    }
    if error.reason() == json::DIGITS_REASON {
        return Some(wide(text, error.offset()));
    }
    Some(match json_decode_text(text, error) {
        Some(words) => Raised::new("JSONDecodeError", words),
        None => Raised::new("ValueError", error.to_string()),
    })
}
