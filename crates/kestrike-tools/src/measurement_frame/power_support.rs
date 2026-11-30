use std::sync::LazyLock;

use super::power::exceedance;
use crate::hit_gate::{Kind, Refusal};
use crate::json::{self, Object, Value};
use crate::measurement_frame::numbers_support::{Comparison, comparison, word};
use crate::natural::Natural;

// SAFETY: the declaration matches the C library's `double pow(double, double)`, and `pow` accepts every
// pair of `f64` values by value, so a call with any arguments is sound.
unsafe extern "C" {
    safe fn pow(x: f64, y: f64) -> f64;
}

static RECORDED: LazyLock<Object> = LazyLock::new(|| {
    match json::parse_unique(include_str!("recorded_power.json"))
        .expect("the recorded document is JSON")
    {
        Value::Object(document) => document,
        other => panic!("the recorded document is an object, not {other:?}"),
    }
});

pub(crate) fn rows(name: &str) -> &'static [Value] {
    match RECORDED.get(name) {
        Some(Value::Array(rows)) if !rows.is_empty() => rows,
        other => panic!("the recorded document holds rows of {name}, not {other:?}"),
    }
}

pub(crate) fn recording() -> &'static Value {
    RECORDED.get("recorded").expect("the recording is named")
}

/// `arm` selects the comparison mode for [`within`] using the running host and the document's `recorded`
/// member.
pub(crate) fn arm() -> Comparison {
    comparison(recording())
}

/// A recorded double, written as its 64 bits in sixteen lowercase hexadecimal digits.
pub(crate) fn double(value: &Value) -> f64 {
    let digits = word(value);
    assert!(
        digits.len() == 16
            && digits
                .bytes()
                .all(|b| b.is_ascii_digit() || (b'a'..=b'f').contains(&b)),
        "sixteen lowercase hexadecimal digits, not {digits:?}"
    );
    f64::from_bits(u64::from_str_radix(digits, 16).expect("hexadecimal digits"))
}

pub(crate) fn count(value: &Value) -> u64 {
    match value {
        Value::Integer(integer) => integer.to_string().parse().expect("a count below 2^64"),
        other => panic!("a count, not {other:?}"),
    }
}

pub(crate) fn hex(x: f64) -> String {
    format!("{:016x}", x.to_bits())
}

pub(crate) fn sentence<T: std::fmt::Debug>(result: Result<T, Refusal>) -> String {
    let refusal = result.expect_err("the call is a fault");
    assert_eq!(refusal.kind(), Kind::Fault);
    refusal.to_string()
}

/// 2⁻⁵³, the absolute bound of an exceedance on a host other than the recording's.
pub(crate) const ABSOLUTE: f64 = 1.0 / 9_007_199_254_740_992.0;

/// 2⁻⁴⁰, the relative bound of a power on a host other than the recording's.
pub(crate) const RELATIVE: f64 = 1.0 / 1_099_511_627_776.0;

#[derive(Clone, Copy, Debug, PartialEq)]
pub(crate) enum Bound {
    /// [`ABSOLUTE`], for [`exceedance`].
    Absolute,
    /// The payload holds [`scale`], an upper bound on each term's exponent magnitude. The tolerance equals
    /// `f64::MIN_POSITIVE` when `expected.abs() < f64::MIN_POSITIVE`; otherwise it equals the larger of
    /// `RELATIVE` and `scale * PER_SCALE`, times `expected.abs()`. Where `scale * PER_SCALE` is the larger, a
    /// difference meets the bound strictly below the rounded product `scale * PER_SCALE * expected.abs()`,
    /// so a difference above the exact tolerance fails, and so does one equal to the rounded product.
    Relative(f64),
}

/// `scale` returns `k |ln q| + n |ln(1 - q)|`, an upper bound on each term's exponent magnitude in
/// `P(Binomial(n, q) < k)`; it returns 0 for a `q` outside (0, 1).
pub(crate) fn scale(n: u64, k: u64, q: f64) -> f64 {
    if q > 0.0 && q < 1.0 {
        k as f64 * q.ln().abs() + n as f64 * (-q).ln_1p().abs()
    } else {
        0.0
    }
}

/// 2⁻⁵¹. [`Bound::Relative`] uses `scale * PER_SCALE` as the relative tolerance when that product exceeds
/// `RELATIVE` and `expected.abs() >= f64::MIN_POSITIVE`.
pub(crate) const PER_SCALE: f64 = 1.0 / 2_251_799_813_685_248.0;

/// Whether `got` meets the recorded `expected`: a NaN where `expected` is a NaN, whatever their sign and
/// payload bits; otherwise equal bits under [`Comparison::Bits`], and under [`Comparison::OneUnit`] also two
/// finite values within `bound`.
pub(crate) fn within(expected: f64, got: f64, bound: Bound, arm: Comparison) -> bool {
    if expected.is_nan() || got.is_nan() {
        return expected.is_nan() && got.is_nan();
    }
    if expected.to_bits() == got.to_bits() {
        return true;
    }
    if arm == Comparison::Bits {
        return false;
    }
    if !expected.is_finite() || !got.is_finite() {
        return false;
    }
    match bound {
        Bound::Absolute => {
            let difference = expected - got;
            let back = difference - expected;
            let residual = (expected - (difference - back)) + (-got - back);
            match difference.abs().partial_cmp(&ABSOLUTE) {
                Some(std::cmp::Ordering::Less) => true,
                Some(std::cmp::Ordering::Equal) => {
                    residual == 0.0 || (residual < 0.0) != (difference < 0.0)
                }
                _ => false,
            }
        }
        Bound::Relative(_) if expected.abs() < f64::MIN_POSITIVE => {
            (expected - got).abs() <= f64::MIN_POSITIVE
        }
        // The rounded product is the double nearest the exact tolerance, so a difference strictly below it
        // is at most the exact tolerance.
        Bound::Relative(scale) if scale * PER_SCALE > RELATIVE => {
            (expected - got).abs() < scale * PER_SCALE * expected.abs()
        }
        // Division by `RELATIVE` is exact when the quotient is finite; overflow fails the comparison. The
        // subtraction `expected - got` is exact wherever `got` is within a factor of 2 of `expected`.
        Bound::Relative(_) => (expected - got).abs() / RELATIVE <= expected.abs(),
    }
}

/// The rule [`within`] applies for `bound` under `arm`, in the words a failure message prints.
pub(crate) fn rule(bound: Bound, arm: Comparison) -> &'static str {
    match (arm, bound) {
        (Comparison::Bits, _) => "equal bits",
        (Comparison::OneUnit, Bound::Absolute) => "an absolute difference of 2^-53",
        (Comparison::OneUnit, Bound::Relative(_)) => {
            "a relative difference of the larger of 2^-40 and scale * 2^-51, or the least normal double below it"
        }
    }
}

/// The pilot floor by a linear search over `n` from 1 to 4,096 with exact binomial sums: the least `n`
/// whose rank `k`, the largest `k` in `0..=n` satisfying `sum(C(n, i), i < k) <= tail * 2^n`, is positive
/// and whose `sum(C(n, i) q^i (1 - q)^(n - i), i < k)` in doubles reaches `wanted`, where
/// `q = exceedance(s, tolerance)`. It panics at a deviation `s` of 0, a tail that is not positive and
/// finite, and a binomial past the largest double.
pub(crate) fn brute_floor(tail: f64, wanted: f64, s: f64, tolerance: f64) -> Option<u64> {
    assert!(s != 0.0, "the brute floor divides by a deviation of 0");
    assert!(
        tail.is_finite() && tail > 0.0,
        "the tail {tail} is a positive finite number"
    );
    let q = exceedance(s, tolerance);
    let bits = tail.to_bits();
    let field = ((bits >> 52) & 0x7ff) as i64;
    let fraction = bits & ((1 << 52) - 1);
    let (mantissa, exponent) = if field == 0 {
        (fraction, -1074)
    } else {
        (fraction | 1 << 52, field - 1075)
    };
    let mantissa = Natural::from_u64(mantissa).expect("one limb is reserved");
    for n in 1..4097u64 {
        let shift = exponent + n as i64;
        let admits = |sum: &Natural| {
            if shift >= 0 {
                *sum <= mantissa
                    .shifted(shift as u64)
                    .expect("the tail's bound is reserved")
            } else {
                sum.shifted(shift.unsigned_abs())
                    .expect("the sum is reserved")
                    <= mantissa
            }
        };
        let (mut sum, mut binomial) = (Natural::zero(), Natural::from_u64(1).unwrap());
        let (mut k, mut reach) = (0u64, 0.0);
        while k < n {
            let next = sum.sum(&binomial).expect("the sum is reserved");
            if !admits(&next) {
                break;
            }
            sum = next;
            let c = binomial
                .nearest(1, 0)
                .expect("a binomial below the largest double");
            reach += c * pow(q, k as f64) * pow(1.0 - q, (n - k) as f64);
            k += 1;
            binomial = binomial
                .product(n - k + 1)
                .and_then(|value| value.quotient(k))
                .expect("the binomial is reserved");
        }
        if k != 0 && reach >= wanted {
            return Some(n);
        }
    }
    None
}
