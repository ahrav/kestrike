//! The sign test's power ([`sign_power`], [`floor_powers`]) and the pilot floor it sizes ([`pilot_floor`]),
//! over the normal tail of [`exceedance`] and a private log-gamma. `erf` and `pow` are the C library's.
//! Each double is one `f64` operation per written step, in source order and unfused; reordering or
//! combining operations can change result bits. Both cap comparisons evaluate to `false` for a NaN, so
//! the caps keep it.

use std::iter::FusedIterator;

use super::numbers::{Ranks, ranks};
use super::vocabulary::MAX_CELLS;
use crate::hit_gate::Refusal;
use crate::text::Text;

// SAFETY: both declarations match the C library's signatures. Each function takes its doubles by value,
// reads and writes no memory the caller passes, and accepts every `f64` value, so a call with any
// arguments is sound.
unsafe extern "C" {
    safe fn erf(x: f64) -> f64;
    safe fn pow(x: f64, y: f64) -> f64;
}

/// [`square`] reads `TWO` with a volatile load so the exponent is a runtime value and the call to `pow`
/// stays.
static TWO: f64 = 2.0;

#[cfg(test)]
pub(super) fn raised(x: f64, y: f64) -> f64 {
    pow(x, y)
}

/// `pow(|x|, 2.0)`, which can differ from `x * x` in the last bit; an infinity at a finite `x` is an
/// overflow, which `stdev` refuses.
pub(super) fn square(x: f64) -> f64 {
    // SAFETY: `TWO` is a live, aligned and initialized `f64` static, and no code writes it.
    let two = unsafe { std::ptr::read_volatile(&raw const TWO) };
    pow(x.abs(), two)
}

fn cdf(x: f64) -> f64 {
    let (mean, deviation) = (0.0, 1.0);
    0.5 * (1.0 + erf((x - mean) / (deviation * 2.0f64.sqrt())))
}

/// The chance that a normal contrast of median 0 and deviation `s` exceeds `tolerance`: 0.0 at an `s` of
/// either zero.
pub fn exceedance(s: f64, tolerance: f64) -> f64 {
    if s == 0.0 {
        0.0
    } else {
        1.0 - cdf(tolerance / s)
    }
}

fn refusal(sentence: &str) -> Refusal {
    Refusal::fault(Text::from(sentence))
}

fn exp(x: f64) -> Result<f64, Refusal> {
    let value = x.exp();
    if value.is_infinite() && x.is_finite() {
        return Err(refusal(
            "the exponential of a power's term is past the largest double",
        ));
    }
    Ok(value)
}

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
    39916800.0,
    120543840.0,
    150917976.0,
    105258076.0,
    45995730.0,
    13339535.0,
    2637558.0,
    357423.0,
    32670.0,
    1925.0,
    66.0,
    1.0,
];

/// Lanczos' rational sum at `x >= 1`: Horner's rule in `x` below 5, and in `1 / x` from 5, where powers of
/// `x` can overflow for large `x`.
fn lanczos_sum(x: f64) -> f64 {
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
    numerator / denominator
}

/// `ln Γ(x)` for a whole `x` of 1 or more by Lanczos' approximation; a fault for any other `x` and where the
/// value is past the largest double.
fn lgamma(x: f64) -> Result<f64, Refusal> {
    if !(x.is_finite() && x >= 1.0 && x == x.floor()) {
        return Err(refusal("log-gamma takes a whole number of 1 or more"));
    }
    if x <= 2.0 {
        return Ok(0.0);
    }
    let r = lanczos_sum(x).ln() - LANCZOS_G;
    let r = r + (x - 0.5) * ((x + LANCZOS_G - 0.5).ln() - 1.0);
    if r.is_infinite() {
        return Err(refusal("log-gamma is past the largest double"));
    }
    Ok(r)
}

/// `P(Binomial(n, q) < k)`, summed term by term and capped at 1.0. At `q <= 0` the result is 1.0 for a
/// `k` above 0 and 0.0 at 0, whatever `n` is; at a NaN `q` it is 0.0 at a `k` of 0 and NaN for `k` from 1
/// to `n`. A fault where `q` is 1 or more, at any `k`, and, for `q` between 0 and 1 or NaN, at the term
/// `i == n` that a `k` above `n` reaches.
pub fn sign_power(n: u64, k: u64, q: f64) -> Result<f64, Refusal> {
    if q <= 0.0 {
        return Ok(certain(k));
    }
    if q >= 1.0 {
        return Err(refusal("the sign test's exceedance is 1 or more"));
    }
    let step = q.ln() - (-q).ln_1p();
    let mut term = n as f64 * (-q).ln_1p();
    let mut total = 0.0;
    for i in 0..k {
        total += exp(term)?;
        if i >= n {
            return Err(refusal("the sign test's rank is above its count"));
        }
        term += ((n - i) as f64).ln() - ((i + 1) as f64).ln() + step;
    }
    Ok(if 1.0 < total { 1.0 } else { total })
}

fn certain(k: u64) -> f64 {
    if k > 0 { 1.0 } else { 0.0 }
}

/// `below` is `P(Binomial(n, q) < k)` at the last pair's count `n` and rank `k`.
#[derive(Debug)]
struct Carried {
    q: f64,
    log_q: f64,
    log_p: f64,
    below: f64,
    k: u64,
}

#[derive(Debug)]
enum Scan {
    Certain,
    Refused,
    Carrying(Carried),
    Ended,
}

/// `FloorPowers` computes each triple on demand from the next pair of [`ranks`]; iteration ends after the
/// first `Err`.
#[derive(Debug)]
pub struct FloorPowers {
    ranks: Ranks,
    scan: Scan,
}

/// The triple `(n, k, P(Binomial(n, q) < k))` for each pair of [`ranks`] at `tail` and `limit`. For `q <= 0`
/// the iterator computes each result from `k` alone; when `0 < q < 1` or `q` is NaN, it updates the running
/// probability. The first item is an `Err` when `q >= 1`, even at a `limit` of 0, and any `Err` is the last
/// item.
pub fn floor_powers(tail: f64, q: f64, limit: u64) -> FloorPowers {
    let scan = if q <= 0.0 {
        Scan::Certain
    } else if q >= 1.0 {
        Scan::Refused
    } else {
        Scan::Carrying(Carried {
            q,
            log_q: q.ln(),
            log_p: (-q).ln_1p(),
            below: 0.0,
            k: 0,
        })
    };
    FloorPowers {
        ranks: ranks(tail, limit),
        scan,
    }
}

fn log_factorial(m: u64) -> Result<f64, Refusal> {
    lgamma((u128::from(m) + 1) as f64)
}

/// `mass` returns `P(Binomial(n, q) = j)` for `log_q = ln(q)` and `log_p = ln(1 - q)`.
fn mass(n: u64, j: u64, log_q: f64, log_p: f64) -> Result<f64, Refusal> {
    exp(
        log_factorial(n)? - log_factorial(j)? - log_factorial(n - j)?
            + j as f64 * log_q
            + (n - j) as f64 * log_p,
    )
}

impl Carried {
    /// Advances `below` from the previous pair to `(n, rank)`: one count up at the old rank subtracts `q`
    /// times the mass at `(n - 1, k - 1)`, then adds the mass at `(n, j)` for each `k <= j < rank`. The
    /// caller passes `n` one above the previous call's count and a `rank` no lower than the previous
    /// rank. `n - j` and `n - 1` stay at or above 0 because each pair has `rank <= n` and `n >= 1`; the
    /// `self.k != 0` guard keeps `self.k - 1` at or above 0.
    fn step(&mut self, n: u64, rank: u64) -> Result<f64, Refusal> {
        if self.k != 0 {
            self.below -= self.q * mass(n - 1, self.k - 1, self.log_q, self.log_p)?;
        }
        for j in self.k..rank {
            self.below += mass(n, j, self.log_q, self.log_p)?;
        }
        self.k = rank;
        let floor = if 0.0 > self.below { 0.0 } else { self.below };
        Ok(if 1.0 < floor { 1.0 } else { floor })
    }
}

impl Iterator for FloorPowers {
    type Item = Result<(u64, u64, f64), Refusal>;

    fn next(&mut self) -> Option<Self::Item> {
        let item = match &mut self.scan {
            Scan::Ended => return None,
            Scan::Refused => Err(refusal("the sign test's exceedance is 1 or more")),
            Scan::Certain => self.ranks.next()?.map(|(n, k)| (n, k, certain(k))),
            Scan::Carrying(carried) => self
                .ranks
                .next()?
                .and_then(|(n, k)| carried.step(n, k).map(|power| (n, k, power))),
        };
        if item.is_err() {
            self.scan = Scan::Ended;
        }
        Some(item)
    }
}

impl FusedIterator for FloorPowers {}

/// The least count `n` up to [`MAX_CELLS`] whose rank `k` is above 0 and whose `P(Binomial(n, q) < k)` is at
/// least `power`, for `q` the [`exceedance`] of `tolerance` at deviation `s`; `None` where no count
/// qualifies or where `q` is 0.5 or more and `power` is above `tail`. An `Err` of [`floor_powers`] passes
/// on.
pub fn pilot_floor(tail: f64, power: f64, s: f64, tolerance: f64) -> Result<Option<u64>, Refusal> {
    let q = exceedance(s, tolerance);
    if q >= 0.5 && power > tail {
        return Ok(None);
    }
    for triple in floor_powers(tail, q, MAX_CELLS) {
        let (n, k, reach) = triple?;
        if k != 0 && reach >= power {
            return Ok(Some(n));
        }
    }
    Ok(None)
}

#[cfg(test)]
#[path = "power_tests.rs"]
mod tests;
