//! The signed-rank bound: the rank [`signed_rank`] cuts from the null distribution of Wilcoxon's
//! signed-rank sum, and the interval [`signed_rank_bound`] selects with it among the pairwise means of
//! the contrasts (Wilcoxon, *Individual Comparisons by Ranking Methods*, 1945; Hodges and Lehmann,
//! *Estimates of Location Based on Rank Tests*, 1963).
//!
//! The pairwise means of `n` contrasts are the `n (n + 1) / 2` values `(d_i + d_j) / 2` over `i <= j`,
//! each contrast paired with itself included. Rank the contrasts by their distance from a center `c`,
//! nearest first: the count of pairwise means below `c` is the sum of the ranks of the contrasts below
//! `c`. Where the contrasts are independent, continuous and each symmetric about `c`, a contrast falls
//! below `c` with chance 1/2 whatever its rank, so that count is below `k` with chance `P(T < k)`, `T`
//! the sum of a uniformly drawn set of the ranks `1..=n`. The `k`-th smallest pairwise mean is then
//! above `c` with chance at most the tail, and the `k`-th largest is below it with the same chance.
//!
//! The level is for the center of symmetric contrasts. The order bound holds its level for the median
//! of any independent contrasts; where the contrasts are not symmetric the pairwise means center on
//! another value than the median, and this bound holds no level for the median.
//!
//! The counts of sets are exact integers, so the rank is exact at every tail. The work grows with the
//! cube of the count, and both functions refuse a count above [`SIGNED_RANK_CELLS`].

use super::numbers::Room;
use crate::hit_gate::Refusal;
use crate::natural::Natural;
use crate::text::{Text, text};

/// The largest count of contrasts [`signed_rank`] and [`signed_rank_bound`] take.
pub const SIGNED_RANK_CELLS: u64 = 256;

fn refusal(sentence: &str) -> Refusal {
    Refusal::fault(Text::from(sentence))
}

/// The largest count `k`, up to the `n (n + 1) / 2` pairwise means, with `P(T < k)` at most `tail`, for
/// `T` the sum of a set of the ranks `1..=n` drawn uniformly from the `2^n` sets; 0 for a tail at or
/// below 0.
///
/// # Errors
///
/// A fault where `n` is above [`SIGNED_RANK_CELLS`], where `tail` is no finite number, and where an
/// integer's limbs exceed the memory the allocator grants.
pub fn signed_rank(n: u64, tail: f64) -> Result<u64, Refusal> {
    if n > SIGNED_RANK_CELLS {
        return Err(Refusal::fault(text!(
            "the signed-rank bound takes at most ",
            SIGNED_RANK_CELLS.to_string(),
            " contrasts"
        )));
    }
    let Some(room) = Room::of(tail)? else {
        return Ok(0);
    };
    let ranks = usize::try_from(n).expect("a count within the limit fits a usize");
    let top = ranks * (ranks + 1) / 2;
    // `sets[t]` counts the sets of the ranks taken so far whose sum is `t`. Rank `j` adds to each sum
    // the sets that reach it through `j`, from the largest sum down so that no set takes `j` twice.
    let mut sets: Vec<Natural> = Vec::new();
    sets.resize_with(top + 1, Natural::zero);
    sets[0] = Natural::from_u64(1)?;
    for j in 1..=ranks {
        for t in (j..=j * (j + 1) / 2).rev() {
            let reached = sets[t].sum(&sets[t - j])?;
            sets[t] = reached;
        }
    }
    let mut below = Natural::zero();
    let mut k = 0;
    for at in &sets[..top] {
        let next = below.sum(at)?;
        if !room.admits(&next, n)? {
            break;
        }
        below = next;
        k += 1;
    }
    Ok(k)
}

/// The mean of a pair on one side of the bound. A value at `open`, the infinity that leaves the side
/// unbounded, makes the mean `open` whatever the other value is. The midpoint neither overflows at
/// large values nor loses a small value's last bit, so a value paired with itself gives itself.
fn pair_mean(a: f64, b: f64, open: f64) -> f64 {
    if a == open || b == open {
        open
    } else {
        a.midpoint(b)
    }
}

/// The pairwise means of `values`, each value paired with itself included.
fn pair_means(values: &[f64], open: f64) -> Vec<f64> {
    let mut means = Vec::with_capacity(values.len() * (values.len() + 1) / 2);
    for (at, &a) in values.iter().enumerate() {
        means.extend(values[at..].iter().map(|&b| pair_mean(a, b, open)));
    }
    means
}

/// The interval from the `k`-th smallest pairwise mean of the intervals' low ends to the `k`-th largest
/// pairwise mean of their high ends, `k` the [`signed_rank`] of the intervals' count at `tail`. A side
/// is `None` where `k` is 0 or the side's pairwise mean is no finite number, as where a censored
/// contrast reaches it.
///
/// # Errors
///
/// Each fault of [`signed_rank`], and a fault where the rank is above 0 and an interval holds a NaN.
pub fn signed_rank_bound(intervals: &[(f64, f64)], tail: f64) -> Result<[Option<f64>; 2], Refusal> {
    let count = u64::try_from(intervals.len()).expect("a slice's length fits a u64");
    let k = signed_rank(count, tail)?;
    if k == 0 {
        return Ok([None, None]);
    }
    if intervals
        .iter()
        .any(|(low, high)| low.is_nan() || high.is_nan())
    {
        return Err(refusal("an interval of the signed-rank bound holds a NaN"));
    }
    let index = usize::try_from(k - 1).expect("a rank is at most the pairwise means' count");
    let lows: Vec<f64> = intervals.iter().map(|side| side.0).collect();
    let mut means = pair_means(&lows, f64::NEG_INFINITY);
    let low = *means.select_nth_unstable_by(index, f64::total_cmp).1;
    let highs: Vec<f64> = intervals.iter().map(|side| side.1).collect();
    let mut means = pair_means(&highs, f64::INFINITY);
    let high = *means.select_nth_unstable_by(index, |a, b| b.total_cmp(a)).1;
    Ok([
        low.is_finite().then_some(low),
        high.is_finite().then_some(high),
    ])
}

#[cfg(test)]
#[path = "signed_rank_tests.rs"]
mod tests;
