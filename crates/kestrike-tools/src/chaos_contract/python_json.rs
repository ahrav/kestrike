//! `raised` names the exception Python 3.9's `json.loads` raises for a text the JSON reader refuses
//! or that nests past the interpreter's recursion limit.

use crate::chaos_contract::python_text::Raised;
use crate::json::{self, MAX_INTEGER_DIGITS};
use crate::python_errors::json_decode_text;

/// What passes the recursion limit: an array or an object that opens, or one of the constants
/// `NaN`, `Infinity` and `-Infinity`, whose reading calls a Python object.
#[derive(Clone, Copy)]
enum Excess {
    Array,
    Object,
    Constant,
}

/// `first_deep` gives the byte offset and the kind of the first [`Excess`] of `text` that stands
/// with `depth` arrays and objects open around it.
fn first_deep(text: &str, depth: usize) -> Option<(usize, Excess)> {
    let mut open: usize = 0;
    let mut quoted = false;
    let mut bytes = text.bytes().enumerate();
    while let Some((at, byte)) = bytes.next() {
        let rest = &text.as_bytes()[at..];
        match (quoted, byte) {
            (true, b'\\') => {
                bytes.next();
            }
            (_, b'"') => quoted = !quoted,
            (false, b'[') if open >= depth => return Some((at, Excess::Array)),
            (false, b'{') if open >= depth => return Some((at, Excess::Object)),
            (false, b'N' | b'I' | b'-')
                if open >= depth
                    && [&b"NaN"[..], b"Infinity", b"-Infinity"]
                        .iter()
                        .any(|constant| rest.starts_with(constant)) =>
            {
                return Some((at, Excess::Constant));
            }
            (false, b'[' | b'{') => open += 1,
            (false, b']' | b'}') => open = open.saturating_sub(1),
            _ => {}
        }
    }
    None
}

fn deep(excess: Excess) -> Raised {
    let place = match excess {
        Excess::Array => "decoding a JSON array from a unicode string",
        Excess::Object => "decoding a JSON object from a unicode string",
        Excess::Constant => "calling a Python object",
    };
    Raised::new(
        "RecursionError",
        format!("maximum recursion depth exceeded while {place}"),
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

/// `open_at` counts the arrays and objects of `text` that stand open at the byte offset `end`.
fn open_at(text: &str, end: usize) -> usize {
    let mut open: usize = 0;
    let mut quoted = false;
    let mut bytes = text.bytes().take(end);
    while let Some(byte) = bytes.next() {
        match (quoted, byte) {
            (true, b'\\') => {
                bytes.next();
            }
            (_, b'"') => quoted = !quoted,
            (false, b'[' | b'{') => open += 1,
            (false, b']' | b'}') => open = open.saturating_sub(1),
            _ => {}
        }
    }
    open
}

/// `scanner` gives the `RecursionError` Python raises in the place of a decode error its C scanner
/// builds with `open` arrays and objects open, where `depth` fit under the recursion limit. The
/// Python 3.9.25 C scanner raises `RecursionError` with 991, 992 or 993 arrays open and the decode
/// error with 990 where 993 fit.
fn scanner(open: usize, depth: usize) -> Option<Raised> {
    let words = match depth.checked_sub(open)? {
        0 | 2 => "maximum recursion depth exceeded while calling a Python object",
        1 => "maximum recursion depth exceeded",
        _ => return None,
    };
    Some(Raised::new("RecursionError", words))
}

/// `raised` gives the exception for `text`, which the reader read (`refused` is `None`) or refused
/// with an error, where `depth` nested arrays and objects fit under the recursion limit.
/// `raised` returns `RecursionError` when [`first_deep`] finds an excess and `refused` is `None`,
/// the excess precedes `error.offset()`, or `error.reason()` is `json::DEPTH_REASON`.
/// For other refusals, `raised` returns `ValueError` for `json::DIGITS_REASON`, the `RecursionError`
/// from [`scanner`] when it returns `Some` and `error.reason()` differs from `"expected a value"`,
/// `"expected a digit"`, and `"text after the value"`, `JSONDecodeError` when [`json_decode_text`]
/// supplies a message, and `ValueError` with `error.to_string()` otherwise.
/// It gives `None` for a text that was read and fits.
pub fn raised(text: &str, refused: Option<&json::Error>, depth: usize) -> Option<Raised> {
    let excess = first_deep(text, depth);
    let Some(error) = refused else {
        return excess.map(|(_, excess)| deep(excess));
    };
    if let Some((at, excess)) = excess
        && (at < error.offset() || error.reason() == json::DEPTH_REASON)
    {
        return Some(deep(excess));
    }
    if error.reason() == json::DIGITS_REASON {
        return Some(wide(text, error.offset()));
    }
    let unwound = [
        "expected a value",
        "expected a digit",
        "text after the value",
    ];
    if !unwound.contains(&error.reason())
        && let Some(raised) = scanner(open_at(text, error.offset()), depth)
    {
        return Some(raised);
    }
    Some(match json_decode_text(text, error) {
        Some(words) => Raised::new("JSONDecodeError", words),
        None => Raised::new("ValueError", error.to_string()),
    })
}
