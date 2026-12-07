//! Base prefixes select the digit alphabet. Invalid syntax takes precedence over magnitude, even when an earlier digit already exceeded the integer range.

use super::End;
use crate::classes::compiled;
use crate::json::MAX_INTEGER_DIGITS;
use crate::python::{ascii_digits, int_space};
use crate::text::{Text, strip_str};
use regex::Regex;
use std::sync::LazyLock;

/// A valid literal outside the signed 128-bit range refuses the site. Malformed literals name no immediate.
pub fn immediate(operand: &Text) -> Result<Option<i128>, End> {
    let Some(text) = operand.to_str() else {
        return Ok(None);
    };
    let body = ascii_digits(strip_str(text).trim_start_matches('#'));
    let body = body.trim_matches(|c| int_space(u32::from(c)));
    let negative = body.starts_with('-');
    let unsigned = body.strip_prefix(['+', '-']).unwrap_or(body);
    let radix = match unsigned.as_bytes() {
        [b'0', b'x' | b'X', ..] => 16,
        [b'0', b'o' | b'O', ..] => 8,
        [b'0', b'b' | b'B', ..] => 2,
        _ => 10,
    };
    let digits = if radix == 10 {
        unsigned
    } else {
        unsigned[2..].strip_prefix('_').unwrap_or(&unsigned[2..])
    };
    let zero_decimal = radix == 10 && digits.starts_with('0');
    let mut value = Some(0i128);
    let mut count = 0;
    let mut after_digit = false;
    for c in digits.chars() {
        if c == '_' && after_digit {
            after_digit = false;
            continue;
        }
        let Some(digit) = c.to_digit(radix) else {
            return Ok(None);
        };
        if zero_decimal && digit != 0 {
            return Ok(None);
        }
        count += 1usize;
        after_digit = true;
        let digit = i128::from(digit);
        value = value
            .and_then(|n| n.checked_mul(i128::from(radix)))
            .and_then(|n| n.checked_add(if negative { -digit } else { digit }));
    }
    if !after_digit || (radix == 10 && count > MAX_INTEGER_DIGITS) {
        return Ok(None);
    }
    value.map(Some).ok_or_else(End::range)
}

static UNASSIGNED: LazyLock<Regex> = LazyLock::new(|| compiled(r"[\p{Cn}\P{age:13.0}]"));

/// A syntax refusal quotes the original operand, including surrounding whitespace.
pub fn signed(text: &Text, negative: bool) -> Result<i128, End> {
    let value = immediate(text)?.ok_or_else(|| {
        let quoted = text.repr();
        let quoted = UNASSIGNED.replace_all(&quoted, |c: &regex::Captures<'_>| {
            let code = u32::from(c[0].chars().next().expect("one unassigned scalar"));
            if code <= 0xffff {
                format!("\\u{code:04x}")
            } else {
                format!("\\U{code:08x}")
            }
        });
        End::Refused(format!("an operand {quoted} that names no immediate"))
    })?;
    if negative {
        value.checked_neg().ok_or_else(End::range)
    } else {
        Ok(value)
    }
}
