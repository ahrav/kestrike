//! [`ranks`] estimates the order ranks for a 95% quantile interval using a tail bound of 1/40 per
//! side.
//!
//! For `n` values and a quantile `a/b`, with `B` binomial over `n` trials of chance `a/b`, the
//! lower rank `l` is the largest rank from 1 to `n` with `P(B <= l - 1) <= 1/40`, and the upper
//! rank `u` the smallest with `P(B >= u) <= 1/40`.

/// [`ranks`] accepts counts from 1 through [`COUNT_MAX`].
pub const COUNT_MAX: u64 = 1 << 25;

const SCALE_BITS: u32 = 88;
const DENOMINATOR_MAX: u64 = 1000;
const _: () = assert!(SCALE_BITS + COUNT_MAX.ilog2() + DENOMINATOR_MAX.ilog2() + 1 < 127);

const SIDE: u128 = 40;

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
