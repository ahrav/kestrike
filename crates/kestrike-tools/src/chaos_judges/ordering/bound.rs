//! The arithmetic of the ordering figure: the one-sided Clopper-Pearson lower bound of a catch rate, found
//! by bisection on the binomial tail, and the forms in which a receipt and a detail write a proportion.
//!
//! [`lower_bound`] returns the bisection's own estimate, which agrees with the exact bound to a relative
//! 1e-7 over the runs and the confidences the figure admits ([`super::figure::MOST_RUNS`],
//! [`super::figure::MOST_CONFIDENCE`]). A figure's proportions are finite. [`written`], [`percent`] and
//! [`floored`] panic on positive infinity; for a NaN, [`written`] returns the NaN, [`percent`] returns
//! `NaN%` and [`floored`] returns `NaN`.

use std::cmp::Ordering;

use super::storage::formatted;
use crate::chaos_judges::core::Verdict;
use crate::python::{try_format_g, try_repr_float};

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

/// `ln Γ(x)` for a whole `x` of 1 or more: exactly 0 at 1 and 2, and above them Lanczos' approximation,
/// with Horner's rule in `x` below 5 and in `1 / x` from 5.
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

/// `lower_bound` is the one-sided Clopper-Pearson lower bound of a catch rate, the rate at which
/// `P(X >= caught)` equals `1 - confidence`, for `caught <= runs` and a confidence of at least 0.5. It is
/// 0 without a catch and `(1 - confidence)^(1 / runs)` with every run caught. Between the two it is the
/// lower end of the last interval of a bisection of at most 100 steps on [`tail`], which starts at 0 and
/// `caught / runs`: at a confidence of at least 0.5 the rate lies at or below `caught / runs`.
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

/// `shortest` returns the digits of the shortest decimal that reads back as `value` and the power of
/// ten of its first digit. An even last digit breaks ties. The digits begin and end with a digit other
/// than 0.
///
/// # Panics
///
/// `shortest` panics if `value` is non-finite or at most zero.
fn shortest(value: f64) -> Result<(String, i64), Verdict> {
    assert!(
        value.is_finite() && value > 0.0,
        "{value} is no positive finite proportion"
    );
    let written = try_repr_float(value)?;
    let (mantissa, exponent) = written.split_once('e').unwrap_or((&written, "0"));
    let exponent: i64 = exponent.parse().expect("a signed decimal exponent");
    let (whole, fraction) = mantissa.split_once('.').unwrap_or((mantissa, ""));
    let mut digits = formatted(format_args!("{whole}{fraction}"))?;
    let zeros = digits.len() - digits.trim_start_matches('0').len();
    let ahead = i64::try_from(whole.len()).expect("a digit count");
    let first = ahead - 1 - i64::try_from(zeros).expect("a digit count") + exponent;
    digits.drain(..zeros);
    digits.truncate(digits.trim_end_matches('0').len());
    Ok((digits, first))
}

/// [`written`] uses `Rounding` to decide whether to increment the last kept digit.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(super) enum Rounding {
    /// `written` truncates the decimal, so the result is at most `value`.
    Down,
    /// `written` rounds to the nearest value at the kept precision, with an even last digit on a tie.
    Nearest,
}

/// `written` rounds the shortest decimal of `value` for the receipt, keeping at most nine fractional
/// digits for values of 0.0001 or more and at most nine significant digits for smaller positive values,
/// as `rounding` specifies. `written` returns 0 for nonpositive inputs and returns a NaN unchanged.
///
/// # Panics
///
/// `written` panics on positive infinity. A figure's proportions are finite.
pub(super) fn written(value: f64, rounding: Rounding) -> Result<f64, Verdict> {
    if value.is_nan() {
        return Ok(value);
    }
    if value <= 0.0 {
        return Ok(0.0);
    }
    let (digits, first) = shortest(value)?;
    let kept = if first >= -4 { first + 10 } else { 9 };
    let Some(kept) = usize::try_from(kept)
        .ok()
        .filter(|&kept| kept < digits.len())
    else {
        return Ok(value);
    };
    let (head, rest) = digits.split_at(kept);
    let head: u64 = head.parse().expect("at most sixteen digits");
    // The dropped digits end with a digit other than 0, so they are half of the last kept digit's unit
    // exactly where they are the one digit 5, and above the half where they sort behind it.
    let up = match rounding {
        Rounding::Down => false,
        Rounding::Nearest => match rest.cmp("5") {
            Ordering::Less => false,
            Ordering::Equal => head % 2 == 1,
            Ordering::Greater => true,
        },
    };
    let quantum = first - i64::try_from(kept).expect("a digit count") + 1;
    let text = formatted(format_args!("{}e{quantum}", head + u64::from(up)))?;
    Ok(text
        .parse()
        .expect("digits and a power of ten read as a float"))
}

/// A denominator above 1075 bits rounds its reciprocal to zero. One extra bit holds a
/// doubled remainder during division.
const LIMBS: usize = 1076_usize.div_ceil(32);
type Limbs = [u32; LIMBS];

fn used(limbs: &Limbs) -> usize {
    limbs
        .iter()
        .rposition(|&limb| limb != 0)
        .map_or(0, |i| i + 1)
}

/// `None` denotes a denominator too large for a nonzero rounded reciprocal.
fn limbs(digits: &str) -> Option<Limbs> {
    let mut limbs = [0_u32; LIMBS];
    for digit in digits.bytes() {
        let mut carry = u64::from(digit - b'0');
        for limb in &mut limbs {
            let wide = u64::from(*limb) * 10 + carry;
            (*limb, carry) = (wide as u32, wide >> 32);
        }
        if carry > 0 {
            return None;
        }
    }
    Some(limbs)
}

/// `product` returns `None` when the product exceeds the limb array.
fn product(left: &Limbs, right: &Limbs) -> Option<Limbs> {
    let mut product = [0_u32; LIMBS];
    let right = &right[..used(right)];
    for (at, &a) in left[..used(left)].iter().enumerate() {
        if a == 0 {
            continue;
        }
        let mut carry = 0_u64;
        for (by, &b) in right.iter().enumerate() {
            // (2^32 - 1)^2 + 2 (2^32 - 1) = 2^64 - 1, so the sum fits a u64.
            let limb = product.get_mut(at + by)?;
            let wide = u64::from(a) * u64::from(b) + u64::from(*limb) + carry;
            (*limb, carry) = (wide as u32, wide >> 32);
        }
        if carry > 0 {
            *product.get_mut(at + right.len())? = carry as u32;
        }
    }
    Some(product)
}

/// Given `rest < orders`, `step` sets `rest` to `(2 * rest) % orders`. `step` returns the next
/// quotient bit: `true` if twice the original `rest` is at least `orders`.
fn step(rest: &mut Limbs, orders: &Limbs) -> bool {
    let mut carry = 0;
    for limb in rest.iter_mut() {
        (*limb, carry) = (*limb << 1 | carry, *limb >> 31);
    }
    debug_assert_eq!(carry, 0, "a doubled remainder fits in 1076 bits");
    if rest.iter().rev().cmp(orders.iter().rev()) == Ordering::Less {
        return false;
    }
    let mut borrow = false;
    for (limb, order) in rest.iter_mut().zip(orders) {
        let (partial, first) = limb.overflowing_sub(*order);
        let (total, second) = partial.overflowing_sub(u32::from(borrow));
        (*limb, borrow) = (total, first || second);
    }
    true
}

/// `yardstick` returns the double nearest `1 / (n * k^max(depth - 1, 0))`, with a tie rounded to the
/// even double, which is the quotient Python's `/` gives for two integers of any size. `n` and `k` are
/// the ASCII decimal digits of integers of at least 1. A product of 2^1075 or more gives 0.
///
/// # Panics
///
/// `yardstick` panics when the product is 0.
pub(super) fn yardstick(n: &str, k: &str, depth: u64) -> f64 {
    let Some(mut orders) = limbs(n) else {
        return 0.0;
    };
    if depth > 1 {
        let Some(k) = limbs(k) else { return 0.0 };
        for _ in 1..depth {
            let Some(next) = product(&orders, &k) else {
                return 0.0;
            };
            orders = next;
        }
    }
    let used = used(&orders);
    let last = orders[..used].last().expect("n and k are at least 1");
    // `length` is the product's bit length: 2^(length - 1) <= orders < 2^length.
    let length = used as u64 * 32 - u64::from(last.leading_zeros());
    // The reciprocal of 2^1075 is half the least positive double, a tie that rounds to 0, and the
    // reciprocal of every greater product lies below it.
    if length > 1075 {
        return 0.0;
    }
    // `power` returns `2^exponent` for `-1074 <= exponent <= 0`.
    let power = |exponent: i64| match exponent < -1022 {
        true => f64::from_bits(1 << (exponent + 1074)),
        false => f64::from_bits(((exponent + 1023) as u64) << 52),
    };
    let scale = |bits: u64| 1 - i64::try_from(length + bits).expect("at most 1128");
    let mut rest = [0_u32; LIMBS];
    rest[used - 1] = 1 << ((length - 1) % 32);
    if rest == orders {
        return power(scale(0));
    }
    // The reciprocal is `t * 2^-length` with `1 < t < 2`. A double keeps 53 bits of `t`, and fewer
    // below 2^-1022, where its least unit is 2^-1074.
    let kept = (1075 - length).min(53);
    let mut bits = 0_u64;
    for _ in 0..kept {
        bits = bits << 1 | u64::from(step(&mut rest, &orders));
    }
    let half = step(&mut rest, &orders);
    let up = half && (rest != [0; LIMBS] || bits & 1 == 1);
    // The rounded bits are at most 2^53 and lie on the double's grid, so the product is exact.
    (bits + u64::from(up)) as f64 * power(scale(kept))
}

/// `fixed` writes `digits` with the first digit at the power of ten `first` in plain notation.
fn fixed(digits: &str, first: i64) -> Result<String, Verdict> {
    let whole = first + 1;
    match usize::try_from(whole) {
        Ok(whole) if whole >= digits.len() => formatted(format_args!("{digits:0<whole$}")),
        Ok(whole) if whole > 0 => {
            formatted(format_args!("{}.{}", &digits[..whole], &digits[whole..]))
        }
        _ => {
            let zeros = usize::try_from(-whole).expect("a count");
            formatted(format_args!("0.{:0<zeros$}{digits}", ""))
        }
    }
}

/// `percent` writes `written(confidence, Rounding::Down)` as a percentage, so a confidence below 1
/// prints below `100%`. A confidence of 0 or less prints as `0%` and a NaN as `NaN%`.
///
/// # Panics
///
/// `percent` panics on positive infinity. A figure's confidence is finite.
pub(super) fn percent(confidence: f64) -> Result<String, Verdict> {
    let held = written(confidence, Rounding::Down)?;
    if held.is_nan() {
        return formatted(format_args!("NaN%"));
    }
    if held <= 0.0 {
        return formatted(format_args!("0%"));
    }
    let (digits, first) = shortest(held)?;
    formatted(format_args!("{}%", fixed(&digits, first + 2)?))
}

/// `floored` writes a lower bound cut down to four significant digits of its exact binary value, in
/// plain notation from 0.0001 up and with an exponent below it, so the printed bound lies at or below
/// the computed one for positive finite inputs. A bound of 0 or less prints as `0` and a NaN as `NaN`.
///
/// # Panics
///
/// `floored` panics on positive infinity. A figure's bounds are finite.
pub(super) fn floored(bound: f64) -> Result<String, Verdict> {
    if bound.is_nan() {
        return formatted(format_args!("NaN"));
    }
    if bound <= 0.0 {
        return formatted(format_args!("0"));
    }
    assert!(bound.is_finite(), "{bound} is no finite bound");
    let exact = formatted(format_args!("{bound:.800e}"))?;
    let (mantissa, exponent) = exact
        .split_once('e')
        .expect("`{:e}` writes a finite float with an exponent");
    let first: i64 = exponent.parse().expect("`{:e}` writes a decimal exponent");
    // The positive mantissa has one digit, a point and 800 fraction digits.
    let digits = formatted(format_args!("{}{}", &mantissa[..1], &mantissa[2..5]))?;
    if first >= -4 {
        return fixed(&digits, first);
    }
    formatted(format_args!("{}.{}e{first}", &digits[..1], &digits[1..]))
}

/// `ceiling` is the bound `-ln(1 - confidence)` on the count a control with zero caught runs stays
/// below, rounded up to one decimal and written without trailing zeros.
pub(super) fn ceiling(confidence: f64) -> Result<String, Verdict> {
    let rounded = (-(1.0 - confidence).ln() * 10.0).ceil() / 10.0;
    Ok(try_format_g(rounded)?)
}

#[cfg(test)]
#[path = "bound_tests.rs"]
mod tests;
