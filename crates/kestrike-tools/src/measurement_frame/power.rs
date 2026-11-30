//! The sign test's power ([`sign_power`], [`floor_powers`]) and the pilot floor it sizes ([`pilot_floor`]),
//! over the normal tail of [`exceedance`] and a private log-gamma. `erf` and `pow` are the C library's.

use std::iter::FusedIterator;

use super::numbers::{Ranks, ranks};
use super::vocabulary::MAX_CELLS;
use crate::hit_gate::Refusal;
use crate::text::Text;

// SAFETY: both declarations match the C library's signatures, and both functions accept every `f64`
// value, so a call with any arguments is sound.
unsafe extern "C" {
    safe fn erf(x: f64) -> f64;
    safe fn pow(x: f64, y: f64) -> f64;
}

/// The exponent [`square`] reads by a volatile load, so the compiler keeps the call to `pow` where a
/// constant exponent of 2 lets it emit a product.
static TWO: f64 = 2.0;

pub(super) fn power(x: f64, y: f64) -> f64 {
    pow(x, y)
}

/// The square of `x` by `pow` of `|x|` and 2.0, the value Python's float power gives for the exponent 2;
/// an infinity for a finite `x` is the overflow Python raises.
pub(super) fn square(x: f64) -> f64 {
    // SAFETY: `TWO` is a live, aligned and initialized `f64` static, and no code writes it.
    let two = unsafe { std::ptr::read_volatile(&raw const TWO) };
    power(x.abs(), two)
}

fn cdf(x: f64) -> f64 {
    let (mean, deviation) = (0.0, 1.0);
    0.5 * (1.0 + erf((x - mean) / (deviation * 2.0f64.sqrt())))
}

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

/// `e^x`; a fault where a finite `x` gives an infinity, as Python's `math.exp` raises there.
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

/// `P(Binomial(n, q) < k)`, summed term by term; a fault where `q` is 1 or more, or at the term `i == n`
/// that a `k` above `n` reaches.
pub fn sign_power(n: u64, k: u64, q: f64) -> Result<f64, Refusal> {
    if q <= 0.0 {
        return Ok(if k > 0 { 1.0 } else { 0.0 });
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

#[derive(Debug)]
enum Scan {
    Waiting,
    Certain,
    /// `below` is `P(Binomial(n, q) < k)` at the last pair's count `n` and rank `k`.
    Carrying {
        log_q: f64,
        log_p: f64,
        below: f64,
        k: u64,
    },
    Ended,
}

/// `FloorPowers` computes each triple on demand from the next pair of [`ranks`]; iteration ends after the
/// first `Err`.
#[derive(Debug)]
pub struct FloorPowers {
    ranks: Ranks,
    q: f64,
    scan: Scan,
}

pub fn floor_powers(tail: f64, q: f64, limit: u64) -> FloorPowers {
    FloorPowers {
        ranks: ranks(tail, limit),
        q,
        scan: Scan::Waiting,
    }
}

fn whole(count: u64) -> f64 {
    (u128::from(count) + 1) as f64
}

/// `mass` returns `P(Binomial(n, q) = j)` for `log_q = ln(q)` and `log_p = ln(1 - q)`.
fn mass(n: u64, j: u64, log_q: f64, log_p: f64) -> Result<f64, Refusal> {
    exp(
        lgamma(whole(n))? - lgamma(whole(j))? - lgamma(whole(n - j))?
            + j as f64 * log_q
            + (n - j) as f64 * log_p,
    )
}

impl FloorPowers {
    fn carry(&mut self, n: u64, rank: u64) -> Result<f64, Refusal> {
        let Scan::Carrying {
            log_q,
            log_p,
            below,
            k,
        } = &mut self.scan
        else {
            unreachable!("a pair is carried only while the scan carries");
        };
        if *k != 0 {
            *below -= self.q * mass(n - 1, *k - 1, *log_q, *log_p)?;
        }
        for j in *k..rank {
            *below += mass(n, j, *log_q, *log_p)?;
        }
        *k = rank;
        let floor = if 0.0 > *below { 0.0 } else { *below };
        Ok(if 1.0 < floor { 1.0 } else { floor })
    }
}

impl Iterator for FloorPowers {
    type Item = Result<(u64, u64, f64), Refusal>;

    fn next(&mut self) -> Option<Self::Item> {
        if let Scan::Waiting = self.scan {
            let q = self.q;
            self.scan = if q <= 0.0 {
                Scan::Certain
            } else if q >= 1.0 {
                self.scan = Scan::Ended;
                return Some(Err(refusal("the sign test's exceedance is 1 or more")));
            } else {
                Scan::Carrying {
                    log_q: q.ln(),
                    log_p: (-q).ln_1p(),
                    below: 0.0,
                    k: 0,
                }
            };
        }
        if let Scan::Ended = self.scan {
            return None;
        }
        let item = match self.ranks.next()? {
            Ok((n, k)) if matches!(self.scan, Scan::Certain) => {
                Ok((n, k, if k > 0 { 1.0 } else { 0.0 }))
            }
            Ok((n, k)) => self.carry(n, k).map(|power| (n, k, power)),
            Err(fault) => Err(fault),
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
/// qualifies or where `q` is 0.5 or more and `power` is above `tail`.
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
