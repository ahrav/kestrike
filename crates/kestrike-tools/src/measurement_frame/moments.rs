//! `median` averages the two middle values in `f64` for even lengths. `stdev` sums values, squares and
//! deviations exactly in units of 2⁻¹⁰⁷⁴ and rounds the mean and the variance once each.

use super::power::square;
use crate::hit_gate::Refusal;
use crate::natural::Natural;
use crate::text::Text;

fn refusal(sentence: &str) -> Refusal {
    Refusal::fault(Text::from(sentence))
}

/// The middle of `values` in ascending order, or the mean `(a + b) / 2` of the two middle ones; a fault
/// where `values` is empty or holds a NaN. The sort is stable, so of equal zeros the earlier stays first.
pub fn median(values: &[f64]) -> Result<f64, Refusal> {
    if values.iter().any(|x| x.is_nan()) {
        return Err(refusal("a value of the median is NaN"));
    }
    if values.is_empty() {
        return Err(refusal("the median takes at least one value"));
    }
    let mut sorted = Vec::new();
    sorted
        .try_reserve_exact(values.len())
        .map_err(|_| refusal("the median's copy exceeds the memory the allocator grants"))?;
    sorted.extend_from_slice(values);
    sorted.sort_by(|a, b| a.partial_cmp(b).expect("the values hold no NaN"));
    let n = sorted.len();
    Ok(if n % 2 == 1 {
        sorted[n / 2]
    } else {
        (sorted[n / 2 - 1] + sorted[n / 2]) / 2.0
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
    if values.iter().any(|x| !x.is_finite()) {
        return Err(refusal("a value of the deviation is no finite number"));
    }
    let n = u64::try_from(values.len()).expect("a slice's length fits a u64");
    let mut total = Sum::new();
    for &x in values {
        total.add(x)?;
    }
    let (magnitude, negative) = total.signed()?;
    let c = magnitude.nearest(n, -1074)?;
    let c = if negative { -c } else { c };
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
    variance(&squares, &u, n).map(f64::sqrt)
}

/// `(T - U * U / n) / (n - 1)` rounded once, for `T` and `U` in units of 2⁻¹⁰⁷⁴: the numerator
/// `n T 2¹⁰⁷⁴ - U²` is in units of 2⁻²¹⁴⁸ and the divisor is `n (n - 1)`.
fn variance(t: &Natural, u: &Natural, n: u64) -> Result<f64, Refusal> {
    let scaled = t.product(n)?.shifted(1074)?;
    let square = u.times(u)?;
    if square > scaled {
        return Err(refusal("the sum of squared deviations is negative"));
    }
    let divisor = n
        .checked_mul(n - 1)
        .ok_or_else(|| refusal("the deviation's count of values exceeds 2^32"))?;
    scaled.difference(&square)?.nearest(divisor, -2148)
}

#[cfg(test)]
#[path = "moments_tests.rs"]
mod tests;
