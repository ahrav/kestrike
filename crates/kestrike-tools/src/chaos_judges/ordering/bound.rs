//! The arithmetic of the ordering figure: the one-sided Clopper-Pearson lower bound of a catch rate, found
//! by bisection on the binomial tail, and the forms in which a receipt and a detail write a proportion.
//!
//! The bisection agrees with the exact bound to a relative 1e-7 for up to 10,000,000 runs and a
//! confidence up to 0.9999999, and the written bound lies that share below the computed one.

use crate::python::format_g;

const LANCZOS_G: f64 = 6.024_680_040_776_73;

const NUMERATOR: [f64; 13] = [
    23_531_376_880.410_76,
    42_919_803_642.649_1,
    35_711_959_237.355_67,
    17_921_034_426.037_21,
    6_039_542_586.352_028,
    1_439_720_407.311_721_6,
    248_874_557.862_054_17,
    31_426_415.585_400_194,
    2_876_370.628_935_372_5,
    186_056.265_395_223_48,
    8_071.672_002_365_816,
    210.824_277_751_579_36,
    2.506_628_274_631_000_2,
];

const DENOMINATOR: [f64; 13] = [
    0.0,
    39_916_800.0,
    120_543_840.0,
    150_917_976.0,
    105_258_076.0,
    45_995_730.0,
    13_339_535.0,
    2_637_558.0,
    357_423.0,
    32_670.0,
    1_925.0,
    66.0,
    1.0,
];

/// `ln Γ(x)` for a whole `x` of 1 or more by Lanczos' approximation, with Horner's rule in `x` below 5
/// and in `1 / x` from 5.
pub(super) fn lgamma(x: f64) -> f64 {
    if x <= 2.0 {
        return 0.0;
    }
    let (mut numerator, mut denominator) = (0.0, 0.0);
    if x < 5.0 {
        for (a, b) in NUMERATOR.iter().zip(&DENOMINATOR).rev() {
            numerator = numerator * x + a;
            denominator = denominator * x + b;
        }
    } else {
        for (a, b) in NUMERATOR.iter().zip(&DENOMINATOR) {
            numerator = numerator / x + a;
            denominator = denominator / x + b;
        }
    }
    let sum = (numerator / denominator).ln() - LANCZOS_G;
    sum + (x - 0.5) * ((x + LANCZOS_G - 0.5).ln() - 1.0)
}

/// `tail` is `P(X >= caught)` for `X` binomial over `runs` trials at `rate`, for `0 < caught <= runs`,
/// `0 < rate <= caught / runs` and `rate < 1`. Every index from `caught` on lies at or above the mean, so
/// each term is the one before times a ratio below 1, and the sum ends once a term no longer moves it.
pub(super) fn tail(caught: u64, runs: u64, rate: f64) -> f64 {
    let (hits, trials) = (caught as f64, runs as f64);
    let exponent = lgamma(trials + 1.0) - lgamma(hits + 1.0) - lgamma(trials - hits + 1.0)
        + hits * rate.ln()
        + (trials - hits) * (-rate).ln_1p();
    let (mut term, mut total, odds) = (exponent.exp(), 0.0, rate / (1.0 - rate));
    for index in caught..=runs {
        total += term;
        term *= (runs - index) as f64 / (index + 1) as f64 * odds;
        if term <= total * 1e-17 {
            break;
        }
    }
    total
}

/// `lower_bound` is the rate at which `P(X >= caught)` equals `1 - confidence`, for a confidence of at
/// least 0.5, where that rate lies at or below `caught / runs` and the bisection starts.
pub(super) fn lower_bound(caught: u64, runs: u64, confidence: f64) -> f64 {
    let alpha = 1.0 - confidence;
    if caught == 0 {
        return 0.0;
    }
    if caught == runs {
        return alpha.powf(1.0 / runs as f64);
    }
    let (mut low, mut high) = (0.0, caught as f64 / runs as f64);
    for _ in 0..100 {
        let middle = (low + high) / 2.0;
        if middle == low || middle == high {
            break;
        }
        if tail(caught, runs, middle) < alpha {
            low = middle;
        } else {
            high = middle;
        }
    }
    low
}

/// The digits of the shortest decimal that reads back as the positive `value`, and the power of ten of
/// its first digit.
fn shortest(value: f64) -> (String, i64) {
    let written = format!("{value:e}");
    let (mantissa, exponent) = written.split_once('e').expect("`{:e}` writes an exponent");
    let digits = mantissa.chars().filter(char::is_ascii_digit).collect();
    (
        digits,
        exponent.parse().expect("`{:e}` writes a decimal exponent"),
    )
}

/// `written` is a proportion as a receipt holds it: nine fraction digits from 0.0001 up and nine
/// significant digits below it, cut down where `down` holds and rounded to nearest, ties to even,
/// otherwise. A value of 0 or less is written as 0.
pub(super) fn written(value: f64, down: bool) -> f64 {
    if value.is_nan() || value <= 0.0 {
        return 0.0;
    }
    let (digits, first) = shortest(value);
    let kept = if first >= -4 { first + 10 } else { 9 };
    let Some(kept) = usize::try_from(kept)
        .ok()
        .filter(|&kept| kept < digits.len())
    else {
        return value;
    };
    let (head, rest) = digits.split_at(kept);
    let head: u64 = head.parse().expect("at most sixteen digits");
    let up = match (down, rest.as_bytes()) {
        (true, _) => false,
        (false, [b'5']) => head % 2 == 1,
        (false, [next, ..]) => *next >= b'5',
        (false, []) => false,
    };
    let quantum = first - i64::try_from(kept).expect("a digit count") + 1;
    let text = format!("{}e{quantum}", head + u64::from(up));
    text.parse()
        .expect("digits and a power of ten read as a float")
}

/// `fixed` writes `digits` with the first digit at the power of ten `first` in plain notation.
fn fixed(digits: &str, first: i64) -> String {
    let whole = first + 1;
    match usize::try_from(whole) {
        Ok(whole) if whole >= digits.len() => {
            format!("{digits}{}", "0".repeat(whole - digits.len()))
        }
        Ok(whole) if whole > 0 => format!("{}.{}", &digits[..whole], &digits[whole..]),
        _ => format!(
            "0.{}{digits}",
            "0".repeat(usize::try_from(-whole).expect("a count"))
        ),
    }
}

/// `percent` writes a confidence as a percentage of the confidence a receipt holds, cut down to nine
/// fraction digits, so a confidence below 1 prints below `100%`.
pub(super) fn percent(confidence: f64) -> String {
    let held = written(confidence, true);
    if held <= 0.0 {
        return "0%".to_owned();
    }
    let (digits, first) = shortest(held);
    format!("{}%", fixed(&digits, first + 2))
}

/// `floored` writes a lower bound cut down to four significant digits of its exact binary value, in
/// plain notation from 0.0001 up and with an exponent below it, so the printed bound lies at or below
/// the computed one.
pub(super) fn floored(bound: f64) -> String {
    if bound.is_nan() || bound <= 0.0 {
        return "0".to_owned();
    }
    let exact = format!("{bound:.800e}");
    let (mantissa, exponent) = exact.split_once('e').expect("`{:e}` writes an exponent");
    let first: i64 = exponent.parse().expect("`{:e}` writes a decimal exponent");
    let digits: String = mantissa
        .chars()
        .filter(char::is_ascii_digit)
        .take(4)
        .collect();
    if first >= -4 {
        return fixed(&digits, first);
    }
    format!("{}.{}e{first}", &digits[..1], &digits[1..])
}

/// `ceiling` is the bound `-ln(1 - confidence)` on the count a control with zero caught runs stays
/// below, rounded up to one decimal and written without trailing zeros.
pub(super) fn ceiling(confidence: f64) -> String {
    format_g((-(1.0 - confidence).ln() * 10.0).ceil() / 10.0)
}

#[cfg(test)]
#[path = "bound_tests.rs"]
mod tests;
