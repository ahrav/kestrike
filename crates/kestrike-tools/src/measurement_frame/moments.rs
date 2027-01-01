//! `median` averages the two middle values in `f64` for even lengths. `stdev` sums values, squares and
//! deviations exactly in units of 2⁻¹⁰⁷⁴ and rounds the mean and the variance once each.

use super::power::square;
use crate::hit_gate::Refusal;
use crate::natural::Natural;
use crate::text::{Text, try_text};

fn refusal(sentence: &str) -> Refusal {
    Refusal::fault(Text::from(sentence))
}

/// The middle of `values` in ascending order, or the mean `(a + b) / 2` of the two middle ones; a fault
/// where `values` is empty or holds a NaN, and where the allocator refuses the room for the order of
/// `values`, which is [`Refusal::unfit`] where it refuses that fault's sentence as well. Equal values
/// keep their input order, so of equal zeros the earlier stays first.
pub fn median(values: &[f64]) -> Result<f64, Refusal> {
    if values.iter().any(|x| x.is_nan()) {
        return Err(refusal("a value of the median is NaN"));
    }
    if values.is_empty() {
        return Err(refusal("the median takes at least one value"));
    }
    let mut order: Vec<usize> = Vec::new();
    order.try_reserve_exact(values.len()).map_err(|_| {
        Refusal::unreserved(try_text!(
            "the median's copy exceeds the memory the allocator grants"
        ))
    })?;
    order.extend(0..values.len());
    order.sort_unstable_by(|&a, &b| {
        values[a]
            .partial_cmp(&values[b])
            .expect("the values hold no NaN")
            .then(a.cmp(&b))
    });
    let n = order.len();
    let at = |i: usize| values[order[i]];
    Ok(if n % 2 == 1 {
        at(n / 2)
    } else {
        (at(n / 2 - 1) + at(n / 2)) / 2.0
    })
}

/// For finite `x`, `exact` returns `|x|` in units of 2⁻¹⁰⁷⁴.
fn exact(x: f64) -> Result<Natural, Refusal> {
    let bits = x.to_bits();
    let field = (bits >> 52) & 0x7ff;
    let fraction = bits & ((1 << 52) - 1);
    if field == 0 {
        Natural::from_u64(fraction)
    } else {
        Natural::from_u64(fraction | 1 << 52)?.shifted(field - 1)
    }
}

/// `Sum` accumulates finite doubles exactly in units of 2⁻¹⁰⁷⁴. Its signed value in those units is
/// `positive - negative`.
struct Sum {
    positive: Natural,
    negative: Natural,
}

impl Sum {
    fn new() -> Self {
        Self {
            positive: Natural::zero(),
            negative: Natural::zero(),
        }
    }

    fn add(&mut self, x: f64) -> Result<(), Refusal> {
        let side = if x < 0.0 {
            &mut self.negative
        } else {
            &mut self.positive
        };
        *side = side.sum(&exact(x)?)?;
        Ok(())
    }

    fn signed(&self) -> Result<(Natural, bool), Refusal> {
        if self.negative > self.positive {
            Ok((self.negative.difference(&self.positive)?, true))
        } else {
            Ok((self.positive.difference(&self.negative)?, false))
        }
    }
}

/// The sample deviation of `values`: the square root of the nearest double of
/// `(T - U * U / n) / (n - 1)`, for `T` and `U` the exact sums of the squares and of the deviations from
/// the nearest double `c` to the exact mean. `stdev` returns `Err` for fewer than two values, a nonfinite
/// input, a nonfinite squared deviation, a variance that is negative or past the largest double, or more
/// than 2³² values.
pub fn stdev(values: &[f64]) -> Result<f64, Refusal> {
    if values.len() < 2 {
        return Err(refusal("the deviation takes at least two values"));
    }
    let n = u64::try_from(values.len()).expect("a slice's length fits a u64");
    let divisor = divisor(n)?;
    if values.iter().any(|x| !x.is_finite()) {
        return Err(refusal("a value of the deviation is no finite number"));
    }
    let mut total = Sum::new();
    for &x in values {
        total.add(x)?;
    }
    let (magnitude, negative) = total.signed()?;
    let mean = magnitude.nearest(n, -1074)?;
    let c = if negative { -mean } else { mean };
    let mut squares = Natural::zero();
    let mut deviations = Sum::new();
    for &x in values {
        let d = x - c;
        let p = square(d);
        if !p.is_finite() {
            return Err(refusal("a deviation's square is past the largest double"));
        }
        squares = squares.sum(&exact(p)?)?;
        deviations.add(d)?;
    }
    let (u, _) = deviations.signed()?;
    variance(&squares, &u, n, divisor).map(f64::sqrt)
}

/// `n (n - 1)` for `n >= 2`; a fault where it passes `u64::MAX`, at more than 2³² values.
fn divisor(n: u64) -> Result<u64, Refusal> {
    n.checked_mul(n - 1)
        .ok_or_else(|| refusal("the deviation's count of values exceeds 2^32"))
}

/// `(T - U * U / n) / (n - 1)` rounded once, for `T` and `U` in units of 2⁻¹⁰⁷⁴: the numerator
/// `n T 2¹⁰⁷⁴ - U²` is in units of 2⁻²¹⁴⁸ and `divisor` is `n (n - 1)`.
fn variance(t: &Natural, u: &Natural, n: u64, divisor: u64) -> Result<f64, Refusal> {
    let scaled = t.product(n)?.shifted(1074)?;
    let u_squared = u.times(u)?;
    if u_squared > scaled {
        return Err(refusal("the sum of squared deviations is negative"));
    }
    scaled.difference(&u_squared)?.nearest(divisor, -2148)
}

#[cfg(test)]
#[path = "moments_tests.rs"]
mod tests;
