use std::cmp::Ordering;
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

pub fn finite(value: &Value, zero: bool) -> Option<f64> {
    let x = match value {
        Value::Integer(integer) => nearest_double(&integer.to_string()),
        Value::Float(x) => *x,
        _ => return None,
    };
    (x.is_finite() && (x > 0.0 || zero && x == 0.0)).then_some(x)
}

fn reading(entry: Option<&Value>) -> Option<(&Value, f64, f64)> {
    let Some(whole @ Value::Object(members)) = entry else {
        return None;
    };
    let (Some(value), Some(uncertainty), 2) = (
        members.get("value"),
        members.get("uncertainty"),
        members.len(),
    ) else {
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

fn malformed(sentence: &str) -> Refusal {
    Refusal::fault(Text::from(sentence))
}

fn total(items: impl Iterator<Item = f64>) -> f64 {
    items.fold(0.0, |sum, item| sum + item)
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
        return Err(malformed("the block holds no list of positions"));
    };
    let (mut a, mut b, mut values, mut censored) = (Vec::new(), Vec::new(), Vec::new(), false);
    for position in positions {
        let Value::Object(position) = position else {
            return Err(malformed("a position of the block is no object"));
        };
        let Some(Value::Object(outcomes)) = position.get("outcomes") else {
            return Err(malformed(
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
            _ => return Err(malformed("a position of the block names no arm A or B")),
        };
        if arm_a { &mut a } else { &mut b }.push(interval);
        censored = censored || cut;
        if arm_a && !cut {
            values.push(x);
        }
    }
    let low = (total(b.iter().map(|side: &(f64, f64)| side.0))
        - total(a.iter().map(|side| side.1)))
        / 2.0;
    let high = (total(b.iter().map(|side| side.1)) - total(a.iter().map(|side| side.0))) / 2.0;
    Ok(Some(((low, high), values, censored)))
}

struct Carried {
    /// The tail as `mantissa * 2^exponent`, or `None` for a tail at or below 0.
    room: Option<(Natural, i64)>,
    n: u64,
    k: u64,
    total: Natural,
    below: Natural,
    at: Natural,
}

enum Run {
    Waiting,
    Carrying(Carried),
    Ended,
}

/// `Ranks` computes each pair of [`ranks`] on demand.
pub struct Ranks {
    tail: f64,
    limit: u64,
    run: Run,
}

pub fn ranks(tail: f64, limit: u64) -> Ranks {
    Ranks {
        tail,
        limit,
        run: Run::Waiting,
    }
}

fn start(tail: f64) -> Result<Carried, Refusal> {
    if !tail.is_finite() {
        return Err(malformed(
            "the tail of the order statistic is no finite number",
        ));
    }
    let room = if tail > 0.0 {
        let bits = tail.to_bits();
        let exponent = ((bits >> 52) & 0x7ff) as i64;
        let fraction = bits & ((1 << 52) - 1);
        Some(if exponent == 0 {
            (Natural::from_u64(fraction)?, -1074)
        } else {
            (Natural::from_u64(fraction | (1 << 52))?, exponent - 1075)
        })
    } else {
        None
    };
    Ok(Carried {
        room,
        n: 0,
        k: 0,
        total: Natural::zero(),
        below: Natural::zero(),
        at: Natural::from_u64(1)?,
    })
}

impl Carried {
    fn admits(&self, sum: &Natural, n: u64) -> Result<bool, Refusal> {
        let Some((mantissa, exponent)) = &self.room else {
            return Ok(false);
        };
        let shift = i128::from(*exponent) + i128::from(n);
        Ok(if shift >= 0 {
            *sum <= mantissa.shifted(u64::try_from(shift).unwrap_or(u64::MAX))?
        } else {
            sum.shifted(shift.unsigned_abs() as u64)? <= *mantissa
        })
    }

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
        if let Run::Waiting = self.run {
            match start(self.tail) {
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

fn ordered(mut sides: Vec<f64>, order: impl Fn(&f64, &f64) -> Ordering) -> Vec<f64> {
    sides.sort_by(order);
    sides
}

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
        return Err(malformed("an interval of the order bound holds a NaN"));
    }
    let compare = |a: &f64, b: &f64| a.partial_cmp(b).expect("the intervals hold no NaN");
    let lows = ordered(intervals.iter().map(|side| side.0).collect(), compare);
    let highs = ordered(intervals.iter().map(|side| side.1).collect(), |a, b| {
        compare(b, a)
    });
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
        Value::Integer(integer) => nearest_double(&integer.to_string()),
        Value::Float(x) => *x,
        Value::Bool(flag) => f64::from(u8::from(*flag)),
        _ => return Err(malformed("the smallest effect is no number")),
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
