//! [`ranks`] estimates the order ranks for a 95% quantile interval using a tail bound of 1/40 per
//! side.
//!
//! For `n` values and a quantile `a/b`, with `B` binomial over `n` trials of chance `a/b`, the
//! lower rank `l` is the largest rank from 1 to `n` with `P(B <= l - 1) <= 1/40`, and the upper
//! rank `u` the smallest with `P(B >= u) <= 1/40`.
//!
//! The binomial counts independent values. Requests of one tape share the state of the device and
//! of the queue in front of it, so a slow request stands beside slow requests, and a run of `n`
//! such requests holds less evidence than `n` independent ones. [`effective`] counts the
//! independent values a run is worth, and [`stretched`] gives the ranks of that count among the
//! `n` values, the interval a survey takes for a quantile of a clustered sample (Woodruff,
//! *Confidence Intervals for Medians and Other Position Measures*, Journal of the American
//! Statistical Association 47, 1952). The count is that survey's as well (Kish, *Survey
//! Sampling*, 1965; Korn and Graubard, *Confidence Intervals for Proportions with Small Expected
//! Number of Positive Counts Estimated from Survey Data*, Survey Methodology 24, 1998): the
//! values in tape order form [`BATCHES`] consecutive batches, the design effect is the variance
//! of the batches' counts of values above the point over the variance that independent values
//! would give those counts, and the effective count is `n` over the design effect, times the
//! squared ratio of the normal quantile to Student's quantile for the batches' degrees of
//! freedom, and at most `n`.

/// [`ranks`] accepts counts from 1 through [`COUNT_MAX`].
pub const COUNT_MAX: u64 = 1 << 25;

const SCALE_BITS: u32 = 88;
const DENOMINATOR_MAX: u64 = 1000;
const _: () = assert!(SCALE_BITS + COUNT_MAX.ilog2() + DENOMINATOR_MAX.ilog2() + 1 < 127);

const SIDE: u128 = 40;

/// The consecutive batches [`effective`] counts a design effect over.
pub const BATCHES: u64 = 32;

/// `(z / t)^2` as a ratio, rounded down to four digits: `z` = 1.959964 is the normal quantile at
/// 39/40 and `t` = 2.039513 is Student's at 39/40 with `BATCHES - 1` = 31 degrees of freedom.
const STUDENT: (u128, u128) = (9235, 10_000);
const _: () = assert!(BATCHES == 32);

/// The products of [`effective`] fit `u128` for `n` values, `n` at most [`COUNT_MAX`]: the
/// observed term is `BATCHES` times the sum of `BATCHES` squares, each of a distance of at most
/// `n * (n / BATCHES + 1)`, and is multiplied by the ratio's denominator; the independent term
/// is below `BATCHES * n^3 / 4` and is multiplied by `n` and the ratio's numerator, the smaller
/// of the two.
const _: () = assert!(4 * COUNT_MAX.ilog2() + BATCHES.ilog2() + 1 + STUDENT.1.ilog2() + 1 < 127);

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct Quantile {
    numerator: u64,
    denominator: u64,
}

pub const P50: Quantile = Quantile::new(1, 2);
pub const P90: Quantile = Quantile::new(9, 10);
pub const P99: Quantile = Quantile::new(99, 100);

impl Quantile {
    const fn new(numerator: u64, denominator: u64) -> Quantile {
        assert!(0 < numerator && numerator < denominator && denominator <= DENOMINATOR_MAX);
        Quantile {
            numerator,
            denominator,
        }
    }

    /// The nearest rank `ceil(n * a / b)` of `n` values, counted from 1.
    pub fn nearest_rank(self, n: u64) -> u64 {
        let product = u128::from(n) * u128::from(self.numerator);
        let rank = product.div_ceil(u128::from(self.denominator));
        u64::try_from(rank).expect("the rank is at most n")
    }
}

/// `low` and `high` are ranks counted from 1, each `None` where no rank meets its side's bound.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct Ranks {
    low: Option<u64>,
    high: Option<u64>,
}

impl Ranks {
    accessors!(copied { low: Option<u64>, high: Option<u64> } borrowed {});
}

/// `ranks` panics where `n` is 0 or above [`COUNT_MAX`].
pub fn ranks(n: u64, q: Quantile) -> Ranks {
    assert!((1..=COUNT_MAX).contains(&n), "{n} values");
    let (first, masses) = masses(n, q);
    let mut prefix = Vec::with_capacity(masses.len());
    let mut total = 0;
    for mass in &masses {
        total += mass;
        prefix.push(total);
    }
    let at_most = |k: u64| -> u128 {
        match k.checked_sub(first) {
            None => 0,
            Some(at) => prefix.get(at as usize).copied().unwrap_or(total),
        }
    };
    let lowers = partition(n, |r| SIDE * at_most(r - 1) <= total);
    let uppers = partition(n, |r| SIDE * (total - at_most(r - 1)) > total);
    Ranks {
        low: (lowers >= 1).then_some(lowers),
        high: (uppers < n).then_some(uppers + 1),
    }
}

/// `effective` counts the independent values that `ordered`, the values in tape order, are worth
/// for a quantile whose point estimate is `point`: `n` over the design effect of [`BATCHES`]
/// consecutive batches, scaled by [`STUDENT`]. The count is at most `n`, and at least 1 where
/// `ordered` holds a value.
///
/// Value `i` of `n` stands in batch `i * BATCHES / n`, so the batches hold every value and their
/// sizes differ by one at most. With `c` a batch's count of values above `point`, `s` its size
/// and `C` the count of all values above `point`, the design effect is
/// `sum((c - s * C / n)^2) / (BATCHES - 1)`, the variance of the batches' counts around their
/// shares of `C`, over `(n / BATCHES) * (C / n) * (1 - C / n)`, the variance of a batch's count
/// where the values are independent. The count is `n` where the batches give no ratio: fewer
/// values than batches, no value or every value above `point`, or each batch at its share.
///
/// `effective` panics where `ordered` holds more than [`COUNT_MAX`] values.
pub fn effective(ordered: &[u64], point: u64) -> u64 {
    let n = ordered.len() as u64;
    assert!(n <= COUNT_MAX, "{n} values");
    if n < BATCHES {
        return n;
    }
    let mut above = [0u128; BATCHES as usize];
    let mut sizes = [0u128; BATCHES as usize];
    for (at, &value) in ordered.iter().enumerate() {
        let batch = (at as u64 * BATCHES / n) as usize;
        above[batch] += u128::from(value > point);
        sizes[batch] += 1;
    }
    let (count, batches) = (u128::from(n), u128::from(BATCHES));
    let total: u128 = above.iter().sum();
    let squares = above.iter().zip(&sizes).map(|(&above, &size)| {
        let distance = (above * count).abs_diff(size * total);
        distance * distance
    });
    let observed = squares.sum::<u128>() * batches;
    let independent = (batches - 1) * count * total * (count - total);
    if observed == 0 || independent == 0 {
        return n;
    }
    let worth = count * independent * STUDENT.0 / (observed * STUDENT.1);
    u64::try_from(worth).map_or(n, |worth| worth.clamp(1, n))
}

/// The ranks among `n` values of the interval that `effective` independent values give. The count
/// of values at or below the quantile is read as `n / effective` times a binomial count over
/// `effective` trials, which keeps its mean and multiplies its variance by `n / effective`. With
/// `l` and `u` the ranks of [`ranks`] for `effective` values, the lower rank is the largest `L`
/// with `(L - 1) * effective / n <= l - 1` and the upper rank the smallest `U` with
/// `U * effective / n >= u`. For `effective == n` these are `l` and `u`.
///
/// `stretched` panics where `effective` is 0 or above `n`, or `n` is above [`COUNT_MAX`].
pub fn stretched(n: u64, effective: u64, q: Quantile) -> Ranks {
    assert!(effective <= n, "{effective} effective of {n} values");
    let inner = ranks(effective, q);
    let (n, effective) = (u128::from(n), u128::from(effective));
    let rank = |rank: u128| u64::try_from(rank).expect("the rank is at most n");
    Ranks {
        low: inner
            .low
            .map(|low| rank((u128::from(low) - 1) * n / effective + 1)),
        high: inner
            .high
            .map(|high| rank((u128::from(high) * n).div_ceil(effective))),
    }
}

fn partition(n: u64, holds: impl Fn(u64) -> bool) -> u64 {
    let (mut low, mut high) = (0, n);
    while low < high {
        let middle = low + (high - low).div_ceil(2);
        match holds(middle) {
            true => low = middle,
            false => high = middle - 1,
        }
    }
    low
}

/// `masses` represents binomial masses in `u128` fixed point.
fn masses(n: u64, q: Quantile) -> (u64, Vec<u128>) {
    let (a, c) = (
        u128::from(q.numerator),
        u128::from(q.denominator - q.numerator),
    );
    let n128 = u128::from(n);
    let mode = ((n128 + 1) * a / u128::from(q.denominator)).min(n128);
    let one = 1u128 << SCALE_BITS;
    let mut below = Vec::new();
    let (mut mass, mut j) = (one, mode);
    while j > 0 {
        mass = mass * j * c / ((n128 - j + 1) * a);
        if mass == 0 {
            break;
        }
        below.push(mass);
        j -= 1;
    }
    let first = u64::try_from(mode - below.len() as u128).expect("the mode is at most n");
    let mut masses: Vec<u128> = below.into_iter().rev().collect();
    masses.push(one);
    let (mut mass, mut j) = (one, mode);
    while j < n128 {
        mass = mass * (n128 - j) * a / ((j + 1) * c);
        if mass == 0 {
            break;
        }
        masses.push(mass);
        j += 1;
    }
    (first, masses)
}

#[cfg(test)]
#[path = "bounds_tests.rs"]
mod tests;
