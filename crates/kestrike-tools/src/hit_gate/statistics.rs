//! One arm's statistics in a hit-gate cell: typed samples and runs, the nearest-rank quantile, each
//! sample's latency, lag and wait, and the pooled figures of [`arm_stats`].
//!
//! A figure stays a whole count of microseconds until it is written, and a written figure is the
//! millisecond double that [`ms`] rounds once. The functions take their inputs as values, and their one
//! effect is the value they return.

use std::collections::BTreeMap;

use super::{QUANTILES, Refusal, STRATA};
use crate::decimal::{Decimal, nearest_double};
use crate::gameday::exact;
use crate::json::{Integer, Object, Value};
use crate::python;
use crate::text::Text;

/// `Stratum` classifies a sampled GET by outcome. Its discriminants index [`STRATA`].
#[derive(Clone, Copy, Debug, PartialEq, Eq, PartialOrd, Ord)]
pub enum Stratum {
    Hit,
    Miss,
    Refused,
    Error,
}

impl Stratum {
    const ALL: [Self; 4] = [Self::Hit, Self::Miss, Self::Refused, Self::Error];

    pub fn named(name: &str) -> Option<Self> {
        STRATA
            .iter()
            .position(|stratum| *stratum == name)
            .map(|at| Self::ALL[at])
    }

    pub fn name(self) -> &'static str {
        STRATA[self as usize]
    }
}

/// `Arm` is the revision a run measures: `A` the main revision, `B` the candidate.
#[derive(Clone, Copy, Debug, PartialEq, Eq, PartialOrd, Ord)]
pub enum Arm {
    A,
    B,
}

impl Arm {
    pub fn name(self) -> &'static str {
        match self {
            Self::A => "A",
            Self::B => "B",
        }
    }
}

/// `Sample` is one request of a run. Its four times are whole microseconds in order: the intended send,
/// the first attempt, the admission and the end. `record` indexes the workload's records.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct Sample {
    intended: u64,
    attempted: u64,
    admitted: u64,
    end: u64,
    record: u64,
    stratum: Stratum,
    source: u64,
}

impl Sample {
    /// `new` requires `intended <= attempted <= admitted <= end` and returns `None` on an ordering
    /// violation.
    pub fn new(
        intended: u64,
        attempted: u64,
        admitted: u64,
        end: u64,
        record: u64,
        stratum: Stratum,
        source: u64,
    ) -> Option<Self> {
        (intended <= attempted && attempted <= admitted && admitted <= end).then_some(Self {
            intended,
            attempted,
            admitted,
            end,
            record,
            stratum,
            source,
        })
    }

    pub fn record(&self) -> u64 {
        self.record
    }

    pub fn stratum(&self) -> Stratum {
        self.stratum
    }

    pub fn source(&self) -> u64 {
        self.source
    }
}

/// `Run` represents one admitted run of a cell. `source` identifies its routed samples.
#[derive(Clone, Debug, PartialEq)]
pub struct Run {
    pub id: Text,
    pub block: u64,
    pub slot: u64,
    pub arm: Arm,
    pub null: bool,
    pub samples: Vec<Sample>,
    pub source: u64,
}

/// `microseconds` scales milliseconds by 1,000 using exact decimal arithmetic on the integer value or the
/// float's shortest decimal representation. It returns `None` for nonnumeric or nonfinite input.
pub fn microseconds(value: &Value) -> Option<Decimal> {
    exact(value).map(|exact| &exact * 1000)
}

/// `quantile` selects the nearest rank for `q` from sorted `values`: the index `ceil(q * len) - 1`,
/// floored at 0, by integer arithmetic. It returns `None` when the index is out of bounds or the
/// denominator is zero.
pub fn quantile<T: Copy>(values: &[T], q: (u64, u64)) -> Option<T> {
    let (numerator, denominator) = q;
    if denominator == 0 {
        return None;
    }
    let count = u128::try_from(values.len()).ok()?;
    let rank = (u128::from(numerator) * count).div_ceil(u128::from(denominator));
    values
        .get(usize::try_from(rank.saturating_sub(1)).ok()?)
        .copied()
}

pub fn latency_us(sample: &Sample) -> u64 {
    sample.end - sample.intended
}

/// `lag_us` measures the delay from the intended send to the generator's first attempt.
pub fn lag_us(sample: &Sample) -> u64 {
    sample.attempted - sample.intended
}

/// `wait_us` measures the delay from the first attempt to the client's admission.
pub fn wait_us(sample: &Sample) -> u64 {
    sample.admitted - sample.attempted
}

pub fn routed(run: &Run) -> impl Iterator<Item = &Sample> {
    run.samples
        .iter()
        .filter(move |sample| sample.source == run.source)
}

pub fn hit_latencies<'a>(samples: impl IntoIterator<Item = &'a Sample>) -> Vec<u64> {
    samples
        .into_iter()
        .filter(|sample| sample.stratum == Stratum::Hit)
        .map(latency_us)
        .collect()
}

/// `ms` returns the nearest `f64` to the exact quotient `count / 1000`, rounding once with ties to even.
pub fn ms(count: u64) -> f64 {
    nearest_double(&format!("{count}e-3"))
}

/// `rank` requires a `name` from [`QUANTILES`] and returns its quantile fraction.
pub(crate) fn rank(name: &str) -> (u64, u64) {
    QUANTILES
        .iter()
        .find(|(quantile, _)| *quantile == name)
        .map(|(_, rank)| *rank)
        .expect("the rules take a quantile only at a name of QUANTILES")
}

pub(crate) fn fault(sentence: String) -> Refusal {
    Refusal::fault(Text::from(sentence))
}

fn written(count: Option<u64>) -> Value {
    count.map_or(Value::Null, |count| Value::Float(ms(count)))
}

fn tally(count: usize) -> Value {
    Value::Integer(Integer::from(count))
}

fn strata(samples: &[&Sample]) -> Value {
    let mut counts = Object::new();
    for stratum in Stratum::ALL {
        let count = samples
            .iter()
            .filter(|sample| sample.stratum == stratum)
            .count();
        counts.insert(stratum.name(), tally(count));
    }
    Value::Object(counts)
}

fn size(records: &[Value], sample: &Sample) -> Result<Text, Refusal> {
    let record = usize::try_from(sample.record)
        .ok()
        .and_then(|at| records.get(at));
    match record {
        Some(Value::Array(fields)) if !fields.is_empty() => Ok(python::str_of(&fields[0])),
        Some(other) => Err(fault(format!(
            "the workload's record {} is no list that starts with its size: {}",
            sample.record,
            python::repr(other)
        ))),
        None => Err(fault(format!(
            "a sample's record {} lies past the workload's {} records",
            sample.record,
            records.len()
        ))),
    }
}

/// `arm_stats` pools one arm's figures over `runs` and returns them with the arm's sorted hit latencies
/// in microseconds. Routed samples give the counts, strata, lag and wait figures, and hit quantiles.
/// For other samples, `arm_stats` reports counts by stratum and p99 hit latency. Hits also pool by
/// record size text, sorted by that text. A figure over no sample is `None`. `arm_stats` treats an
/// out-of-bounds `record` index or a non-list record as a fault.
pub fn arm_stats(runs: &[&Run], records: &[Value]) -> Result<(Object, Vec<u64>), Refusal> {
    let serving: Vec<&Sample> = runs.iter().flat_map(|run| routed(run)).collect();
    let residual: Vec<&Sample> = runs
        .iter()
        .flat_map(|run| {
            run.samples
                .iter()
                .filter(move |sample| sample.source != run.source)
        })
        .collect();
    let served: Vec<&Sample> = serving
        .iter()
        .copied()
        .filter(|sample| sample.stratum == Stratum::Hit)
        .collect();
    let sorted = |mut values: Vec<u64>| {
        values.sort_unstable();
        values
    };
    let hits = sorted(served.iter().map(|sample| latency_us(sample)).collect());
    let residual_hits = sorted(hit_latencies(residual.iter().copied()));
    let lags = sorted(serving.iter().map(|sample| lag_us(sample)).collect());
    let waits = sorted(serving.iter().map(|sample| wait_us(sample)).collect());
    let p99 = rank("p99");
    let mut stats = Object::new();
    stats.insert("hits", tally(hits.len()));
    stats.insert("samples", tally(serving.len()));
    stats.insert("strata", strata(&serving));
    stats.insert("residual", strata(&residual));
    stats.insert("residual_p99", written(quantile(&residual_hits, p99)));
    stats.insert("pooled_lag_p99", written(quantile(&lags, p99)));
    stats.insert("lag_max", written(lags.last().copied()));
    stats.insert("pooled_wait_p99", written(quantile(&waits, p99)));
    stats.insert("wait_max", written(waits.last().copied()));
    for (name, q) in QUANTILES {
        stats.insert(name, written(quantile(&hits, q)));
    }
    let mut sizes: BTreeMap<Text, Vec<u64>> = BTreeMap::new();
    for sample in &served {
        sizes
            .entry(size(records, sample)?)
            .or_default()
            .push(latency_us(sample));
    }
    let mut by_size = Object::new();
    for (size, values) in sizes {
        let values = sorted(values);
        let mut figures = Object::new();
        figures.insert("hits", tally(values.len()));
        figures.insert("p90", written(quantile(&values, rank("p90"))));
        figures.insert("p99", written(quantile(&values, p99)));
        by_size.insert(size, Value::Object(figures));
    }
    stats.insert("sizes", Value::Object(by_size));
    Ok((stats, hits))
}

#[cfg(test)]
#[path = "statistics_tests.rs"]
pub(crate) mod tests;
