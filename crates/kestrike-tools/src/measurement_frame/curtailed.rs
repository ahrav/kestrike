//! [`settled`] gives the verdict a member's order bound takes at its fixed horizon from the held-out
//! contrasts in hand, wherever the contrasts still to come cannot change it.
//!
//! Invariant owned by this module:
//!
//! - VERDICT-AT-HORIZON: `settled` returns a verdict exactly where every completion of the contrasts in
//!   hand to the horizon's count gives that verdict, and `None` where two completions give different
//!   ones. A completion adds one `(low, high)` pair of any two values but NaN for each block still to
//!   come, the pairs [`order_bound`](super::numbers::order_bound) takes. The verdict of a completion is
//!   the one [`decide`](super::bound::decide) gives its order bound against the tolerance in an entry
//!   with no reason. A sequence of blocks read to a returned verdict and the same sequence read to its
//!   horizon, each of its blocks holding a contrast, therefore end in one verdict, so a reading that
//!   ends there changes no verdict's chance over such sequences: the curtailed inspection of a single
//!   sampling plan (Girshick, Mosteller and Savage, *Unbiased Estimates for Certain Binomial Sampling
//!   Problems with Applications*, 1946). A block to come that holds no contrast is no completion: the
//!   horizon's entry then holds a reason, which `decide` reads as `INCONCLUSIVE`.
//!
//! With `n` the horizon, `m` contrasts in hand, `r = n - m` to come and `k` the horizon's rank, the
//! horizon's lower side is the k-th smallest of `n` lows. It is least where every low to come is
//! negative infinity, the `(k - r)`-th smallest low in hand, or negative infinity where `k <= r`, and
//! greatest where every low to come is positive infinity, the k-th smallest low in hand, or positive
//! infinity where `k > m`. Lows to come that all hold one value move the side through every value
//! between the two. The upper side, the k-th largest of `n` highs, ranges the same way between the k-th
//! largest high in hand, or negative infinity where `k > m`, and the `(k - r)`-th largest, or positive
//! infinity where `k <= r`, and the lows and the highs to come are chosen apart. `order_bound` gives a
//! side that is no finite number as none, which `decide` reads as neither above the tolerance nor at or
//! under it.

use super::bound::fault;
use super::numbers::order_rank;
use super::vocabulary::{PASS, REGRESSION, UNDECIDED};
use crate::hit_gate::Refusal;
use crate::text::Text;

/// The two extremes of the `rank`-th of the values in hand and `to_come` further values, for a `rank`
/// from 1 to their count together. `ordered` holds the values in hand from the end the rank counts
/// from. The first extreme is the one that further values at that end's infinity, `first`, give, and
/// the second the one that further values at the other end's, `last`, give: the least and the greatest
/// for lows in ascending order, the greatest and the least for highs in descending order.
fn range(ordered: &[f64], rank: u64, to_come: u64, (first, last): (f64, f64)) -> (f64, f64) {
    let at = |place: u64| {
        usize::try_from(place)
            .ok()
            .and_then(|place| ordered.get(place))
            .copied()
    };
    // The further values at `first` stand ahead of every value in hand, so the rank falls on a value in
    // hand only where it is above their count.
    let toward_first = (rank.checked_sub(to_come))
        .and_then(|left| left.checked_sub(1))
        .and_then(at)
        .unwrap_or(first);
    let toward_last = at(rank - 1).unwrap_or(last);
    (toward_first, toward_last)
}

/// The verdict of the order bound at `tail` over `horizon` contrasts against `tolerance`, where the
/// contrasts `seen` decide it whatever the others hold, and `None` where they do not
/// (VERDICT-AT-HORIZON). A horizon whose rank is 0 has no bound, so its verdict is `INCONCLUSIVE` at
/// any contrasts in hand, none among them.
///
/// # Errors
///
/// A fault where `seen` holds more contrasts than `horizon`, where `tolerance` is no finite number,
/// where the rank is above 0 and a contrast holds a NaN, and each fault of [`order_rank`].
pub fn settled(
    seen: &[(f64, f64)],
    horizon: u64,
    tail: f64,
    tolerance: f64,
) -> Result<Option<&'static str>, Refusal> {
    let to_come = u64::try_from(seen.len())
        .ok()
        .and_then(|count| horizon.checked_sub(count))
        .ok_or_else(|| {
            fault(Text::from(
                "the contrasts in hand are more than the fixed horizon's blocks",
            ))
        })?;
    if !tolerance.is_finite() {
        return Err(fault(Text::from(
            "the tolerance of a settled verdict is no finite number",
        )));
    }
    let rank = order_rank(horizon, tail)?;
    if rank == 0 {
        return Ok(Some(UNDECIDED));
    }
    if seen.iter().any(|(low, high)| low.is_nan() || high.is_nan()) {
        return Err(fault(Text::from(
            "a contrast of the settled verdict holds a NaN",
        )));
    }
    let compare = |a: &f64, b: &f64| a.partial_cmp(b).expect("the contrasts hold no NaN");
    let mut lows: Vec<f64> = seen.iter().map(|side| side.0).collect();
    lows.sort_by(compare);
    let mut highs: Vec<f64> = seen.iter().map(|side| side.1).collect();
    highs.sort_by(|a, b| compare(b, a));
    let (least_low, greatest_low) = range(&lows, rank, to_come, (f64::NEG_INFINITY, f64::INFINITY));
    let (greatest_high, least_high) =
        range(&highs, rank, to_come, (f64::INFINITY, f64::NEG_INFINITY));
    // A lower side above the tolerance at every completion, and a finite one, is a regression at each.
    if least_low > tolerance && greatest_low < f64::INFINITY {
        return Ok(Some(REGRESSION));
    }
    // Some completion's lower side is a finite number above the tolerance and another's is not.
    if greatest_low > tolerance && least_low < f64::INFINITY {
        return Ok(None);
    }
    Ok(
        if greatest_high <= tolerance && least_high > f64::NEG_INFINITY {
            Some(PASS)
        } else if least_high > tolerance || greatest_high == f64::NEG_INFINITY {
            Some(UNDECIDED)
        } else {
            None
        },
    )
}

#[cfg(test)]
#[path = "curtailed_tests.rs"]
mod tests;
