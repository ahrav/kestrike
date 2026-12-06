//! The scan matches exact 32-bit words. A release site accepts `DMB ISH` and `DMB SY`, and an acquire
//! site accepts those two and `DMB ISHLD`. The scan parses a word's text with Python 3.9's
//! `int(text, 16)` syntax.

use crate::python::{digit_value, int_space, is_later_digit};
use crate::text::Text;

pub const DMB_MASK: u32 = 0xFFFF_F0FF;
pub const DMB_BASE: u32 = 0xD503_30BF;

/// Maps bits 11 to 8 of a `DMB` word to a name for each of the 12 named options.
pub const DMB_OPTIONS: [(u32, &str); 12] = [
    (0b1111, "SY"),
    (0b1110, "ST"),
    (0b1101, "LD"),
    (0b1011, "ISH"),
    (0b1010, "ISHST"),
    (0b1001, "ISHLD"),
    (0b0111, "NSH"),
    (0b0110, "NSHST"),
    (0b0101, "NSHLD"),
    (0b0011, "OSH"),
    (0b0010, "OSHST"),
    (0b0001, "OSHLD"),
];

/// `DMB ISH` and `DMB SY`.
pub const RELEASE: [u32; 2] = [0xD503_3BBF, 0xD503_3FBF];

/// The words that suffice for each order, indexed by [`Order`].
pub const SUFFICIENT: [(&str, &[u32]); 2] = [
    ("release", &RELEASE),
    ("acquire", &[RELEASE[0], RELEASE[1], 0xD503_39BF]),
];

/// The memory order a declared site needs.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Order {
    Release = 0,
    Acquire = 1,
}

impl Order {
    /// The order whose [`SUFFICIENT`] key is `name`.
    pub fn named(name: &Text) -> Option<Self> {
        [Self::Release, Self::Acquire]
            .into_iter()
            .find(|order| *name == order.name())
    }

    pub fn name(self) -> &'static str {
        SUFFICIENT[self as usize].0
    }

    pub fn sufficient(self) -> &'static [u32] {
        SUFFICIENT[self as usize].1
    }
}

/// The mnemonic of a `DMB` word, `DMB #<option>` for an option [`DMB_OPTIONS`] leaves unnamed, or
/// `None` for any other instruction.
pub fn decode(word: u32) -> Option<String> {
    if word & DMB_MASK != DMB_BASE {
        return None;
    }
    let option = (word >> 8) & 0xF;
    Some(match DMB_OPTIONS.iter().find(|(bits, _)| *bits == option) {
        Some((_, name)) => format!("DMB {name}"),
        None => format!("DMB #{option}"),
    })
}

/// The byte offset a `BL` word branches to, from -2^27 to 2^27 - 4, or `None` for any other
/// instruction.
pub fn call_offset(word: u32) -> Option<i64> {
    if word & 0xFC00_0000 != 0x9400_0000 {
        return None;
    }
    let imm26 = i64::from(word & 0x03FF_FFFF);
    Some(
        4 * if imm26 & (1 << 25) != 0 {
            imm26 - (1 << 26)
        } else {
            imm26
        },
    )
}

pub fn sufficient(order: Order, word: u32) -> bool {
    order.sufficient().contains(&word)
}

fn ascii_form(text: &Text) -> Option<Vec<u8>> {
    text.to_str()?
        .chars()
        .map(|c| {
            let code = u32::from(c);
            if c.is_ascii() {
                Some(code as u8)
            } else if int_space(code) {
                Some(b' ')
            } else {
                digit_value(c)
                    .filter(|_| !is_later_digit(code))
                    .map(|value| b'0' + value as u8)
            }
        })
        .collect()
}

/// The parser follows Python 3.9's `int(text, 16)` and returns `Some(value)` for an integer from 0 to
/// 2^32 - 1 and `None` for any other integer.
///
/// The parser maps accepted non-ASCII characters to ASCII: white space to a space and each decimal
/// digit of Unicode 13.0 to its ASCII digit. It then takes surrounding ASCII white space, a sign if
/// present, an optional `0x` or `0X` prefix optionally followed by one underscore, and hexadecimal
/// digits of either case, at least one, with at most one underscore between adjacent digits.
///
/// # Errors
///
/// For invalid syntax, an unsupported code point, or a lone surrogate, the parser returns `Err`
/// containing `invalid literal for int() with base 16: ` followed by the first 200 characters of
/// `text.repr()`.
pub fn word_value(text: &Text) -> Result<Option<u32>, Text> {
    let refused = || {
        let mut statement = Text::from("invalid literal for int() with base 16: ");
        let shown: String = text.repr().chars().take(200).collect();
        statement.push_str(&shown);
        statement
    };
    let ascii = ascii_form(text).ok_or_else(refused)?;
    let space = |byte: &u8| matches!(byte, b' ' | b'\t' | b'\n' | 0x0B | 0x0C | b'\r');
    let mut rest = &ascii[ascii.iter().take_while(|byte| space(byte)).count()..];
    let negative = match rest.first() {
        Some(b'-') => {
            rest = &rest[1..];
            true
        }
        Some(b'+') => {
            rest = &rest[1..];
            false
        }
        _ => false,
    };
    if let [b'0', b'x' | b'X', after @ ..] = rest {
        rest = after.strip_prefix(b"_").unwrap_or(after);
    }
    if rest.first() == Some(&b'_') {
        return Err(refused());
    }
    let mut digits = Vec::new();
    let mut previous = 0u8;
    let mut used = 0;
    for &byte in rest {
        if byte == b'_' {
            if previous == b'_' {
                return Err(refused());
            }
        } else if let Some(digit) = char::from(byte).to_digit(16) {
            digits.push(digit);
        } else {
            break;
        }
        previous = byte;
        used += 1;
    }
    if previous == b'_' || digits.is_empty() || !rest[used..].iter().all(space) {
        return Err(refused());
    }
    let significant = &digits[digits.iter().take_while(|&&digit| digit == 0).count()..];
    if significant.is_empty() {
        return Ok(Some(0));
    }
    if negative || significant.len() > 8 {
        return Ok(None);
    }
    Ok(Some(
        significant
            .iter()
            .fold(0, |value, &digit| value << 4 | digit),
    ))
}
