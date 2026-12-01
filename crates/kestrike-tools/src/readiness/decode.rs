use std::collections::{HashMap, HashSet};
use std::sync::LazyLock;

use regex::Regex;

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
                        (number(&pair[0]), owned(text(&pair[1])))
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

fn number(value: &Value) -> u32 {
    let Value::Integer(integer) = value else {
        panic!("a code point of the table, not {value:?}");
    };
    integer
        .to_string()
        .parse()
        .unwrap_or_else(|error| panic!("the code point {integer} fits 32 bits: {error}"))
}

fn numbers(value: &Value) -> HashSet<u32> {
    let Value::Array(items) = value else {
        panic!("code points of the table are an array, not {value:?}");
    };
    items.iter().map(number).collect()
}

/// `unescape` replaces the character references of `text` in one pass from left to right. A reference
/// is `&` and the longest of `#` with decimal digits, `#x` or `#X` with hexadecimal digits, or a name of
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
    let significant = after[start..end].trim_start_matches('0');
    // Seven significant digits of either radix fit a u32; more stand for a number above U+10FFFF.
    let code = match significant.len() {
        0 => 0,
        1..=7 => u32::from_str_radix(significant, radix).expect("ASCII digits of the radix"),
        _ => u32::MAX,
    };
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
    let mut ends: Vec<usize> = after
        .char_indices()
        .take_while(|&(_, character)| !NAME_ENDS.contains(&character))
        .take(NAME_LIMIT)
        .map(|(at, character)| at + character.len_utf8())
        .collect();
    let last = *ends.last()?;
    let end = if after[last..].starts_with(';') {
        ends.push(last + 1);
        last + 1
    } else {
        last
    };
    let named = &TABLES.named;
    if let Some(replacement) = named.get(&after[..end]) {
        decoded.push_str(replacement);
        return Some(end);
    }
    let (prefix, replacement) = (2..ends.len())
        .rev()
        .map(|characters| ends[characters - 1])
        .find_map(|prefix| Some((prefix, named.get(&after[..prefix])?)))?;
    decoded.push_str(replacement);
    decoded.push_str(&after[prefix..end]);
    Some(end)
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
