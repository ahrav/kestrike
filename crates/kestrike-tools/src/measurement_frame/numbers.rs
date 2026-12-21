use std::iter::FusedIterator;

use crate::decimal::nearest_double;
use crate::hit_gate::Refusal;
use crate::json::{Object, Value};
use crate::natural::Natural;
use crate::python::str_of;
use crate::text::{Text, text};

/// A block's paired log contrast `(low, high)`, the values of its uncensored arm A positions in position
/// order, and whether any position is censored.
pub type Contrast = ((f64, f64), Vec<f64>, bool);

/// A position's signed log interval, its value and whether the value is censored.
pub type Observation = ((f64, f64), f64, bool);

fn number(value: &Value) -> Option<f64> {
    match value {
        Value::Integer(integer) => Some(nearest_double(&integer.to_string())),
        Value::Float(x) => Some(*x),
        _ => None,
    }
}

pub fn finite(value: &Value, zero: bool) -> Option<f64> {
    let x = number(value)?;
    (x.is_finite() && (x > 0.0 || zero && x == 0.0)).then_some(x)
}

fn reading(entry: Option<&Value>) -> Option<(&Value, f64, f64)> {
    let Some(whole @ Value::Object(members)) = entry else {
        return None;
    };
    if members.len() != 2 {
        return None;
    }
    let (Some(value), Some(uncertainty)) = (members.get("value"), members.get("uncertainty"))
    else {
        return None;
    };
    Some((whole, finite(value, false)?, finite(uncertainty, true)?))
}

pub fn term_drift(name: &Text, pair: [Option<&Value>; 2]) -> Result<Object, Text> {
    let (Some((start, a, u)), Some((end, b, w))) = (reading(pair[0]), reading(pair[1])) else {
        return Err(text!(
            "calibration term ",
            name,
            " lacks a positive start or end value with a non-negative uncertainty"
        ));
    };
    if a <= u {
        return Err(text!(
            "calibration term ",
            name,
            "'s start uncertainty reaches zero, so its drift is unbounded"
        ));
    }
    let change = (b - a).abs();
    let drift = change / a;
    let least = change - u - w;
    let low = (if least > 0.0 { least } else { 0.0 }) / (a + u);
    let high = (change + u + w) / (a - u);
    if !high.is_finite() {
        return Err(text!(
            "calibration term ",
            name,
            "'s drift is no finite number"
        ));
    }
    let mut entry = Object::new();
    entry.insert("start", start.clone());
    entry.insert("end", end.clone());
    entry.insert("drift", Value::Float(drift));
    entry.insert(
        "range",
        Value::Array(vec![Value::Float(low), Value::Float(high)]),
    );
    Ok(entry)
}

fn lower(direction: &Value) -> bool {
    matches!(direction, Value::String(word) if *word == "lower")
}

pub fn observation(value: Option<&Value>, direction: &Value) -> Option<Observation> {
    let censored = match value {
        Some(Value::Object(members)) if members.len() == 1 => members.get("censored"),
        _ => None,
    };
    let x = finite(censored.or(value)?, false)?;
    let s = if lower(direction) { x.ln() } else { -x.ln() };
    let worse = if censored.is_some() { f64::INFINITY } else { s };
    Some(((s, worse), x, censored.is_some()))
}

fn refusal(sentence: &str) -> Refusal {
    Refusal::fault(Text::from(sentence))
}

pub fn block_contrast(
    block: &Value,
    member: &Text,
    at: Option<&Value>,
    direction: &Value,
) -> Result<Option<Contrast>, Refusal> {
    let level = at.filter(|at| **at != Value::Null).map(str_of);
    let Some(Value::Array(positions)) = (match block {
        Value::Object(members) => members.get("positions"),
        _ => None,
    }) else {
        return Err(refusal("the block holds no list of positions"));
    };
    let (mut a, mut b, mut values, mut censored) = ((0.0, 0.0), (0.0, 0.0), Vec::new(), false);
    for position in positions {
        let Value::Object(position) = position else {
            return Err(refusal("a position of the block is no object"));
        };
        let Some(Value::Object(outcomes)) = position.get("outcomes") else {
            return Err(refusal(
                "a position of the block holds no object of outcomes",
            ));
        };
        let mut value = outcomes.get_text(member);
        if let Some(level) = &level {
            value = match value {
                Some(Value::Object(levels)) => levels.get_text(level),
                _ => None,
            };
        }
        let Some((interval, x, cut)) = observation(value, direction) else {
            return Ok(None);
        };
        let arm_a = match position.get("arm") {
            Some(Value::String(arm)) if *arm == "A" => true,
            Some(Value::String(arm)) if *arm == "B" => false,
            _ => return Err(refusal("a position of the block names no arm A or B")),
        };
        let sums: &mut (f64, f64) = if arm_a { &mut a } else { &mut b };
        *sums = (sums.0 + interval.0, sums.1 + interval.1);
        censored = censored || cut;
        if arm_a && !cut {
            values.push(x);
        }
    }
    let low = (b.0 - a.1) / 2.0;
    let high = (b.1 - a.0) / 2.0;
    Ok(Some(((low, high), values, censored)))
}

/// A positive tail as `mantissa * 2^exponent`, held exactly.
#[derive(Debug)]
pub(super) struct Room {
    mantissa: Natural,
    exponent: i64,
}

impl Room {
    /// `None` for a tail at or below 0, and a fault for a tail that is no finite number.
    pub(super) fn of(tail: f64) -> Result<Option<Self>, Refusal> {
        if !tail.is_finite() {
            return Err(refusal(
                "the tail of the order statistic is no finite number",
            ));
        }
        if tail <= 0.0 {
            return Ok(None);
        }
        let bits = tail.to_bits();
        let exponent = ((bits >> 52) & 0x7ff) as i64;
        let fraction = bits & ((1 << 52) - 1);
        Ok(Some(if exponent == 0 {
            Self {
                mantissa: Natural::from_u64(fraction)?,
                exponent: -1074,
            }
        } else {
            Self {
                mantissa: Natural::from_u64(fraction | (1 << 52))?,
                exponent: exponent - 1075,
            }
        }))
    }

    /// Whether `sum / 2^n` is at most the tail.
    pub(super) fn admits(&self, sum: &Natural, n: u64) -> Result<bool, Refusal> {
        let shift = i128::from(self.exponent) + i128::from(n);
        Ok(if shift >= 0 {
            *sum <= self
                .mantissa
                .shifted(u64::try_from(shift).unwrap_or(u64::MAX))?
        } else {
            sum.shifted(shift.unsigned_abs() as u64)? <= self.mantissa
        })
    }
}

/// For row `n` and its rank `k`, `total` is the sum of `C(n, j)` over `0 <= j < k`, `at` is `C(n, k)`
/// and `below` is `C(n, k - 1)`, or 0 where `k` is 0.
#[derive(Debug)]
struct Carried {
    /// `None` for a tail at or below 0.
    room: Option<Room>,
    n: u64,
    k: u64,
    total: Natural,
    below: Natural,
    at: Natural,
}

#[derive(Debug)]
enum Run {
    Waiting(f64),
    Carrying(Carried),
    Ended,
}

/// `Ranks` computes each pair of [`ranks`] on demand.
#[derive(Debug)]
pub struct Ranks {
    limit: u64,
    run: Run,
}

pub fn ranks(tail: f64, limit: u64) -> Ranks {
    Ranks {
        limit,
        run: Run::Waiting(tail),
    }
}

fn start(tail: f64) -> Result<Carried, Refusal> {
    Ok(Carried {
        room: Room::of(tail)?,
        n: 0,
        k: 0,
        total: Natural::zero(),
        below: Natural::zero(),
        at: Natural::from_u64(1)?,
    })
}

impl Carried {
    fn admits(&self, sum: &Natural, n: u64) -> Result<bool, Refusal> {
        match &self.room {
            Some(room) => room.admits(sum, n),
            None => Ok(false),
        }
    }

    /// `total` and `at` move to row `n + 1` through `below` of row `n`, so `below` changes after them. Each
    /// quotient is exact: `C(n, k - 1) (k - 1) / (n - k + 2)` is `C(n, k - 2)`, and
    /// `C(n, k) (n - k) / (k + 1)` is `C(n, k + 1)`.
    fn step(&mut self) -> Result<(u64, u64), Refusal> {
        let (n, k) = (self.n + 1, self.k);
        let prior = if k >= 2 {
            self.below.product(k - 1)?.quotient(n - k + 1)?
        } else {
            Natural::zero()
        };
        self.total = self.total.product(2)?.difference(&self.below)?;
        let below = self.below.sum(&prior)?;
        self.at = self.at.sum(&self.below)?;
        self.below = below;
        while self.k < n {
            let next = self.total.sum(&self.at)?;
            if !self.admits(&next, n)? {
                break;
            }
            self.total = next;
            let at = self.at.product(n - self.k)?.quotient(self.k + 1)?;
            self.below = std::mem::replace(&mut self.at, at);
            self.k += 1;
        }
        self.n = n;
        Ok((n, self.k))
    }
}

impl Iterator for Ranks {
    type Item = Result<(u64, u64), Refusal>;

    fn next(&mut self) -> Option<Self::Item> {
        if let Run::Waiting(tail) = self.run {
            match start(tail) {
                Ok(carried) => self.run = Run::Carrying(carried),
                Err(fault) => {
                    self.run = Run::Ended;
                    return Some(Err(fault));
                }
            }
        }
        let Run::Carrying(carried) = &mut self.run else {
            return None;
        };
        if carried.n == self.limit {
            self.run = Run::Ended;
            return None;
        }
        let pair = carried.step();
        if pair.is_err() {
            self.run = Run::Ended;
        }
        Some(pair)
    }
}

impl FusedIterator for Ranks {}

pub fn order_rank(n: u64, tail: f64) -> Result<u64, Refusal> {
    ranks(tail, n).try_fold(0, |_, pair| pair.map(|(_, k)| k))
}

/// `order_bound` returns a fault where the rank is above 0 and an interval holds a NaN.
pub fn order_bound(intervals: &[(f64, f64)], tail: f64) -> Result<[Option<f64>; 2], Refusal> {
    let count = u64::try_from(intervals.len()).expect("a slice's length fits a u64");
    let k = order_rank(count, tail)?;
    if k == 0 {
        return Ok([None, None]);
    }
    if intervals
        .iter()
        .any(|(low, high)| low.is_nan() || high.is_nan())
    {
        return Err(refusal("an interval of the order bound holds a NaN"));
    }
    let compare = |a: &f64, b: &f64| a.partial_cmp(b).expect("the intervals hold no NaN");
    let mut lows: Vec<f64> = intervals.iter().map(|side| side.0).collect();
    lows.sort_by(compare);
    let mut highs: Vec<f64> = intervals.iter().map(|side| side.1).collect();
    highs.sort_by(|a, b| compare(b, a));
    let index = usize::try_from(k - 1).expect("a rank is at most the intervals' count");
    let (low, high) = (lows[index], highs[index]);
    Ok([
        low.is_finite().then_some(low),
        high.is_finite().then_some(high),
    ])
}

pub fn tolerance_of(
    effect: &Value,
    center: f64,
    direction: &Value,
) -> Result<Option<f64>, Refusal> {
    let effect = match effect {
        Value::Bool(flag) => f64::from(u8::from(*flag)),
        _ => number(effect).ok_or_else(|| refusal("the smallest effect is no number"))?,
    };
    let ratio = effect / center;
    let value = if lower(direction) {
        ratio.ln_1p()
    } else {
        -(-ratio).ln_1p()
    };
    Ok((value.is_finite() && value > 0.0).then_some(value))
}

#[cfg(test)]
#[path = "numbers_tests.rs"]
mod tests;
