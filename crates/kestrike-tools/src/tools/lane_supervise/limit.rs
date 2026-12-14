//! `limit` returns `None` for malformed input or when the computed seconds exceed `u64::MAX`.

use std::time::Duration;

const EXACT: usize = 18;

/// `limit` reads `text` as one or more ASCII digits, an optional `.` with zero or more digits
/// behind it, and at most one of the units `s`, `m`, `h` and `d`. The default unit is seconds. The
/// unit applies to the entire number: `1.5m` is 90 seconds.
pub fn limit(text: &str) -> Option<Duration> {
    let (number, factor) = match text.as_bytes().last()? {
        b's' => (&text[..text.len() - 1], 1),
        b'm' => (&text[..text.len() - 1], 60),
        b'h' => (&text[..text.len() - 1], 3_600),
        b'd' => (&text[..text.len() - 1], 86_400),
        _ => (text, 1_u64),
    };
    let (whole, fraction) = number.split_once('.').unwrap_or((number, ""));
    let digits = |part: &str| part.bytes().all(|byte| byte.is_ascii_digit());
    if whole.is_empty() || !digits(whole) || !digits(fraction) {
        return None;
    }
    let whole = whole.trim_start_matches('0');
    let seconds = if whole.is_empty() {
        0
    } else {
        whole.parse::<u64>().ok()?.checked_mul(factor)?
    };
    let (seconds_of_fraction, nanoseconds) = scaled(fraction, factor);
    Some(Duration::new(
        seconds.checked_add(seconds_of_fraction)?,
        nanoseconds,
    ))
}

/// `scaled` computes the nanosecond quotient from the first `EXACT` fractional digits and uses the
/// remaining digits only for rounding up. `fraction` holds ASCII digits alone and `factor` is at
/// most 86,400, so the product of an 18-digit number, the factor and 10^9 stays below 2^128.
fn scaled(fraction: &str, factor: u64) -> (u64, u32) {
    let (exact, rest) = fraction.split_at(fraction.len().min(EXACT));
    let numerator = exact
        .bytes()
        .fold(0_u128, |sum, digit| sum * 10 + u128::from(digit - b'0'));
    let denominator = 10_u128.pow(u32::try_from(exact.len()).expect("at most 18 digits"));
    let product = numerator * u128::from(factor) * 1_000_000_000;
    let round_up = product % denominator != 0 || rest.bytes().any(|digit| digit != b'0');
    let nanoseconds = product / denominator + u128::from(round_up);
    let seconds = u64::try_from(nanoseconds / 1_000_000_000).expect("at most the factor");
    let beside = u32::try_from(nanoseconds % 1_000_000_000).expect("below one second");
    (seconds, beside)
}

#[cfg(test)]
#[path = "limit_tests.rs"]
mod tests;
