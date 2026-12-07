//! This module decodes reader-visible text in rendered documents. [`unescape`] replaces character
//! references, [`unquote`] decodes percent escapes, and [`decoded`] applies both in that order and
//! then drops each backslash, each control character but the line feed and each format character.
//! Where `blanks` is set, [`decoded`] writes a space for each tab and form feed that stands between
//! the two steps. [`referenced`] reads one character reference of a link's destination as the page
//! reads it there.
//! The tables of named references, replaced numbers, dropped code points and format characters are
//! recorded data of Python 3.9.25 with Unicode 13.0.0, and the first use parses them once. A decimal
//! character reference of more than 4,300 digits, leading zeros counted, is a fault.

use std::collections::{HashMap, HashSet};
use std::sync::LazyLock;

use regex::Regex;

use super::record::code_point;
use crate::classes::compiled;
use crate::hit_gate::Refusal;
use crate::json::{self, Value};
use crate::text::Text;

static UNSEEN: LazyLock<Regex> = LazyLock::new(|| compiled(r"[\x00-\x09\x0b-\x1f\x7f]"));
static BLANKS: LazyLock<Regex> = LazyLock::new(|| compiled(r"[\t\x0c]"));

/// The most decimal digits, leading zeros counted, that the recorded interpreter converts to an integer.
const DIGITS_LIMIT: usize = 4300;

const NAME_LIMIT: usize = 32;

const NAME_ENDS: [char; 8] = ['\t', '\n', '\x0c', ' ', '<', '&', '#', ';'];

/// # Panics
///
/// The first access panics unless `decode_tables.json` is a JSON object where `named` maps names to
/// strings, `replaced` holds `[code point, string]` pairs, and `dropped` and `format` hold arrays of
/// code points.
static TABLES: LazyLock<Tables> = LazyLock::new(|| Tables::new(include_str!("decode_tables.json")));

struct Tables {
    named: HashMap<String, String>,
    replaced: HashMap<u32, String>,
    dropped: HashSet<u32>,
    format: HashSet<u32>,
}

impl Tables {
    fn new(document: &str) -> Self {
        let Ok(Value::Object(document)) = json::parse_unique(document) else {
            panic!("the decoding tables are a JSON object");
        };
        let member = |name: &str| {
            document
                .get(name)
                .unwrap_or_else(|| panic!("the decoding tables hold {name}"))
        };
        let Value::Object(named) = member("named") else {
            panic!("the named references are an object");
        };
        let Value::Array(replaced) = member("replaced") else {
            panic!("the replaced numbers are an array");
        };
        Self {
            named: named
                .iter()
                .map(|(name, value)| (owned(name), owned(text(value))))
                .collect(),
            replaced: replaced
                .iter()
                .map(|pair| match pair {
                    Value::Array(pair) if pair.len() == 2 => {
                        (code_point(&pair[0]), owned(text(&pair[1])))
                    }
                    other => panic!("a replaced number and its text, not {other:?}"),
                })
                .collect(),
            dropped: numbers(member("dropped")),
            format: numbers(member("format")),
        }
    }
}

fn owned(text: &Text) -> String {
    text.to_str()
        .unwrap_or_else(|| panic!("the table's text {text:?} is UTF-8"))
        .to_owned()
}

fn text(value: &Value) -> &Text {
    let Value::String(text) = value else {
        panic!("a text of the table, not {value:?}");
    };
    text
}

fn numbers(value: &Value) -> HashSet<u32> {
    let Value::Array(items) = value else {
        panic!("code points of the table are an array, not {value:?}");
    };
    items.iter().map(code_point).collect()
}

/// `unescape` replaces the character references of `text` in one pass from left to right. A reference
/// is `&` and the longest of `#` with one or more ASCII digits `0` to `9`, `#x` or `#X` with one or more
/// ASCII hexadecimal digits of either case, or a name of
/// 1 to 32 characters other than a tab, a line feed, a form feed, a space, `<`, `&`, `#` and `;`, each
/// including a trailing `;` if present. A number decodes by the replaced numbers' table, as U+FFFD for a
/// surrogate or a number above U+10FFFF, as nothing for a dropped code point, and otherwise as its
/// character. A name the table lacks decodes by its longest prefix of two or more characters that the
/// table holds, with the rest of the name kept, and otherwise stays as written.
///
/// # Errors
///
/// `unescape` returns [`Refusal::fault`] if a decimal reference holds more than 4,300 digits, leading
/// zeros counted.
pub fn unescape(text: &str) -> Result<String, Refusal> {
    if !text.contains('&') {
        return Ok(text.to_owned());
    }
    let mut decoded = String::with_capacity(text.len());
    let mut rest = text;
    while let Some(at) = rest.find('&') {
        decoded.push_str(&rest[..at]);
        let after = &rest[at + 1..];
        let read = if after.starts_with('#') {
            numbered(after, &mut decoded)?
        } else {
            named(after, &mut decoded)
        };
        rest = match read {
            Some(length) => &after[length..],
            None => {
                decoded.push('&');
                after
            }
        };
    }
    decoded.push_str(rest);
    Ok(decoded)
}

/// `after` starts at the `#` of a candidate numeric reference. `numbered` appends its decoded text to
/// `decoded` and returns the byte count from `#` through the digits and an optional `;`. It returns
/// `Ok(None)` if no digit of the selected radix follows the prefix.
fn numbered(after: &str, decoded: &mut String) -> Result<Option<usize>, Refusal> {
    let bytes = after.as_bytes();
    let (radix, start) = match bytes.get(1) {
        Some(b'x' | b'X') => (16, 2),
        _ => (10, 1),
    };
    let digits = bytes[start..]
        .iter()
        .take_while(|byte| char::from(**byte).is_digit(radix))
        .count();
    if digits == 0 {
        return Ok(None);
    }
    if radix == 10 && digits > DIGITS_LIMIT {
        return Err(Refusal::fault(Text::from(format!(
            "a decimal character reference of {digits} digits passes the {DIGITS_LIMIT} digits that an integer's text holds"
        ))));
    }
    let end = start + digits;
    let code = u32::from_str_radix(&after[start..end], radix).unwrap_or(u32::MAX);
    let tables = &*TABLES;
    if let Some(replacement) = tables.replaced.get(&code) {
        decoded.push_str(replacement);
    } else if (0xD800..=0xDFFF).contains(&code) || code > 0x10FFFF {
        decoded.push('\u{FFFD}');
    } else if !tables.dropped.contains(&code) {
        decoded.push(char::from_u32(code).expect("a scalar value"));
    }
    Ok(Some(end + usize::from(bytes.get(end) == Some(&b';'))))
}

/// `after` starts immediately after the `&` of a candidate named reference. `named` appends to
/// `decoded` the replacement of the scanned name, or of its longest prefix of two or more characters
/// that the table holds followed by the rest of the name, and returns `Some(end)`, the byte count of the
/// scanned name including a trailing `;`. It returns `None` if the table holds neither.
fn named(after: &str, decoded: &mut String) -> Option<usize> {
    let (count, last) = after
        .char_indices()
        .take_while(|&(_, character)| !NAME_ENDS.contains(&character))
        .take(NAME_LIMIT)
        .enumerate()
        .last()
        .map(|(index, (at, character))| (index + 1, at + character.len_utf8()))?;
    let end = last + usize::from(after[last..].starts_with(';'));
    let shorter = after[..last]
        .char_indices()
        .rev()
        .map(|(at, _)| at)
        .take(count.saturating_sub(2));
    let named = &TABLES.named;
    let (prefix, replacement) = std::iter::once(end)
        .chain((end > last).then_some(last))
        .chain(shorter)
        .find_map(|prefix| Some((prefix, named.get(&after[..prefix])?)))?;
    decoded.push_str(replacement);
    decoded.push_str(&after[prefix..end]);
    Some(end)
}

/// The most digits of a decimal and of a hexadecimal character reference that the page decodes.
const PAGE_DIGITS: (usize, usize) = (7, 6);

/// `referenced` reads `reference` as the page reads a character reference in a link's destination,
/// and returns its text, or `None` where the page keeps the reference as written. A reference is `&`,
/// a body and `;`. A body that the named references' table holds with its `;` decodes to the table's
/// text. A body of `#` and one to seven ASCII digits, or of `#x` or `#X` and one to six ASCII
/// hexadecimal digits of either case, decodes to the character of that number, and to U+FFFD for the
/// number 0, a surrogate and a number above U+10FFFF. `referenced` decodes `&#150;` to U+0096 and
/// `&#1;` to U+0001. More than 4,300 leading decimal digits are a fault, with or without a letter
/// behind them. Otherwise `referenced` returns `None` if the table lacks a named reference's body
/// with its `;`, if the count of digits falls outside the range of its radix, or if a character
/// after the numeric prefix (`#`, `#x` or `#X`) falls outside the digits of its radix.
///
/// # Errors
///
/// `referenced` returns [`Refusal::fault`] if a body of `#` leads with more than 4,300 decimal digits,
/// leading zeros counted, which is the fault of [`unescape`] for the same reference.
pub(super) fn referenced(reference: &str) -> Result<Option<String>, Refusal> {
    let body = reference
        .strip_prefix('&')
        .and_then(|rest| rest.strip_suffix(';'));
    let Some(body) = body else {
        return Ok(None);
    };
    let Some(number) = body.strip_prefix('#') else {
        return Ok(TABLES.named.get(&reference[1..]).cloned());
    };
    let (digits, radix, most) = match number.strip_prefix(['x', 'X']) {
        Some(digits) => (digits, 16, PAGE_DIGITS.1),
        None => (number, 10, PAGE_DIGITS.0),
    };
    let led = digits
        .bytes()
        .take_while(|byte| char::from(*byte).is_digit(radix))
        .count();
    if radix == 10 && led > DIGITS_LIMIT {
        return Err(Refusal::fault(Text::from(format!(
            "a decimal character reference of {led} digits passes the {DIGITS_LIMIT} digits that an integer's text holds"
        ))));
    }
    if led < digits.len() || !(1..=most).contains(&led) {
        return Ok(None);
    }
    let code = u32::from_str_radix(digits, radix).expect("at most seven digits fit 32 bits");
    let read = match char::from_u32(code) {
        Some(read) if code != 0 => read,
        _ => '\u{FFFD}',
    };
    Ok(Some(read.to_string()))
}

/// `unquote` decodes the percent escapes in each longest run of ASCII characters of `text`: `%` and two
/// hexadecimal digits of either case is that byte, any other byte stands for itself, and the run's bytes
/// decode as UTF-8 with U+FFFD for each maximal ill-formed part. Characters outside ASCII remain
/// unchanged.
pub fn unquote(text: &str) -> String {
    if !text.contains('%') {
        return text.to_owned();
    }
    let mut decoded = String::with_capacity(text.len());
    let mut rest = text;
    while !rest.is_empty() {
        let ascii = rest
            .find(|character: char| !character.is_ascii())
            .unwrap_or(rest.len());
        decoded.push_str(&String::from_utf8_lossy(&unquoted(
            &rest.as_bytes()[..ascii],
        )));
        rest = &rest[ascii..];
        let other = rest
            .find(|character: char| character.is_ascii())
            .unwrap_or(rest.len());
        decoded.push_str(&rest[..other]);
        rest = &rest[other..];
    }
    decoded
}

fn unquoted(bytes: &[u8]) -> Vec<u8> {
    let hex = |at: usize| {
        bytes
            .get(at)
            .and_then(|&byte| char::from(byte).to_digit(16))
    };
    let mut unquoted = Vec::with_capacity(bytes.len());
    let mut at = 0;
    while at < bytes.len() {
        if bytes[at] == b'%'
            && let (Some(high), Some(low)) = (hex(at + 1), hex(at + 2))
        {
            unquoted.push(u8::try_from(high << 4 | low).expect("two hexadecimal digits"));
            at += 3;
        } else {
            unquoted.push(bytes[at]);
            at += 1;
        }
    }
    unquoted
}

/// `decoded` applies [`unescape`]; where `blanks` is true, it replaces each tab and form feed by one
/// space. It then applies [`unquote`] and drops every backslash, every character of the category `Cc`
/// but the line feed and every character that Unicode 13.0.0 assigns the category `Cf`.
///
/// # Errors
///
/// `decoded` returns the fault of [`unescape`].
pub fn decoded(text: &str, blanks: bool) -> Result<String, Refusal> {
    let text = unescape(text)?;
    let text = if blanks {
        BLANKS.replace_all(&text, " ").into_owned()
    } else {
        text
    };
    let text = unquote(&text).replace('\\', "");
    if text.is_ascii() {
        return Ok(UNSEEN.replace_all(&text, "").into_owned());
    }
    let format = &TABLES.format;
    Ok(text
        .chars()
        .filter(|&character| {
            character == '\n' || !(character.is_control() || format.contains(&u32::from(character)))
        })
        .collect())
}

/// `unseen` is whether `text` holds an ASCII control character other than the line feed.
pub fn unseen(text: &str) -> bool {
    UNSEEN.is_match(text)
}

#[cfg(test)]
#[path = "decode_tests.rs"]
mod tests;
