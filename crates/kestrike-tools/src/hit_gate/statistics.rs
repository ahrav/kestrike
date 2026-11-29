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

/// `Arm` is a run's letter in its block's order, `ABBA` or `BAAB`. In a candidate block `A` measures the
/// main revision and `B` the candidate. In a null block both letters measure the main revision, and a
/// run keeps the letter of its position.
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
    /// `new` takes the fields in the order of a samples file's columns. It requires
    /// `intended <= attempted <= admitted <= end` and returns `None` on an ordering violation.
    #[must_use]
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

    pub fn intended(&self) -> u64 {
        self.intended
    }

    pub fn attempted(&self) -> u64 {
        self.attempted
    }

    pub fn admitted(&self) -> u64 {
        self.admitted
    }

    pub fn end(&self) -> u64 {
        self.end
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

/// `Run` represents one admitted run of a cell. `source` identifies its routed samples. `null` marks a
/// run of a null block, whose two arms both measure the main revision: its contrast feeds the A/A band,
/// and its samples count for the generator limit and for no arm's pooled figures.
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
///
/// # Panics
///
/// A debug build panics when `values` is unsorted.
pub fn quantile<T: Copy + Ord>(values: &[T], q: (u64, u64)) -> Option<T> {
    debug_assert!(values.is_sorted(), "quantile takes sorted values");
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

/// `latency_us` measures the delay from the intended send to the end, the latency the gate pools.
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

/// `routed` selects the samples of `run` whose source is the run's routed source, of every stratum.
pub fn routed(run: &Run) -> impl Iterator<Item = &Sample> {
    run.samples
        .iter()
        .filter(move |sample| sample.source == run.source)
}

/// `hit_latencies` collects the latency of each hit among `samples`, of any source, in input order. The
/// result is unsorted, and [`quantile`] takes it once it is sorted.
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

/// `shown` writes a value a fault rejects: a null, a boolean or a number as Python writes it, and a
/// text, a list or an object by the name of its type alone (`str`, `list`, `dict`), so a fault's
/// sentence stays short whatever the value holds.
pub(crate) fn shown(value: &Value) -> String {
    match value {
        Value::String(_) | Value::Array(_) | Value::Object(_) => {
            python::type_name(value).to_owned()
        }
        scalar => python::repr(scalar),
    }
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

/// `size` is the text of the size of record `record`, the first member of its list.
fn size(records: &[Value], record: u64) -> Result<Text, Refusal> {
    let entry = usize::try_from(record).ok().and_then(|at| records.get(at));
    match entry {
        Some(Value::Array(fields)) if !fields.is_empty() => Ok(python::str_of(&fields[0])),
        Some(other) => Err(fault(format!(
            "the workload's record {record} is no list that starts with its size: {}",
            shown(other)
        ))),
        None => Err(fault(format!(
            "a sample's record {record} lies past the workload's {} records",
            records.len()
        ))),
    }
}

/// One arm's pooled figures, its sorted hit latencies and the count of its routed samples.
pub(crate) struct Pooled {
    pub(crate) stats: Object,
    pub(crate) hits: Vec<u64>,
    pub(crate) samples: u64,
}

/// `room` reserves space in `values` for exactly `count` more members, and `grow` for at least that
/// many. Each returns a fault that names `what` where the allocator grants no such space, so a cell
/// too large for memory ends in a fault its caller reads.
pub(crate) fn room<T>(values: &mut Vec<T>, count: usize, what: &str) -> Result<(), Refusal> {
    values
        .try_reserve_exact(count)
        .map_err(|_| fault(format!("{what} do not fit in memory")))
}

pub(crate) fn grow<T>(values: &mut Vec<T>, count: usize, what: &str) -> Result<(), Refusal> {
    values
        .try_reserve(count)
        .map_err(|_| fault(format!("{what} do not fit in memory")))
}

/// `filled` collects `values`, `count` of them, into space reserved for all of them, and sorts them.
fn filled(
    values: impl Iterator<Item = u64>,
    count: usize,
    what: &str,
) -> Result<Vec<u64>, Refusal> {
    let mut out = Vec::new();
    room(&mut out, count, what)?;
    out.extend(values);
    out.sort_unstable();
    Ok(out)
}

fn is_hit(sample: &&&Sample) -> bool {
    sample.stratum == Stratum::Hit
}

/// `pool` computes what [`arm_stats`] returns, with the count of the routed samples beside it.
pub(crate) fn pool(runs: &[&Run], records: &[Value]) -> Result<Pooled, Refusal> {
    let routed_count: usize = runs.iter().map(|run| routed(run).count()).sum();
    let residual_count = runs.iter().map(|run| run.samples.len()).sum::<usize>() - routed_count;
    let mut serving: Vec<&Sample> = Vec::new();
    room(&mut serving, routed_count, "an arm's routed samples")?;
    serving.extend(runs.iter().flat_map(|run| routed(run)));
    let mut residual: Vec<&Sample> = Vec::new();
    room(&mut residual, residual_count, "an arm's residual samples")?;
    residual.extend(runs.iter().flat_map(|run| {
        run.samples
            .iter()
            .filter(move |sample| sample.source != run.source)
    }));
    let mut hits = Vec::new();
    let hit_count = serving.iter().filter(is_hit).count();
    room(&mut hits, hit_count, "an arm's hit latencies")?;
    let mut by_record: BTreeMap<u64, Vec<u64>> = BTreeMap::new();
    for sample in serving.iter().filter(is_hit) {
        let latency = latency_us(sample);
        hits.push(latency);
        let bucket = by_record.entry(sample.record).or_default();
        grow(bucket, 1, "a record's hit latencies")?;
        bucket.push(latency);
    }
    hits.sort_unstable();
    let residual_hits = filled(
        residual
            .iter()
            .filter(is_hit)
            .map(|sample| latency_us(sample)),
        residual.iter().filter(is_hit).count(),
        "an arm's residual hit latencies",
    )?;
    let lags = filled(
        serving.iter().map(|sample| lag_us(sample)),
        serving.len(),
        "an arm's lags",
    )?;
    let waits = filled(
        serving.iter().map(|sample| wait_us(sample)),
        serving.len(),
        "an arm's waits",
    )?;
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
    for (record, values) in by_record {
        let bucket = sizes.entry(size(records, record)?).or_default();
        grow(bucket, values.len(), "a size's hit latencies")?;
        bucket.extend(values);
    }
    let mut by_size = Object::new();
    for (size, mut values) in sizes {
        values.sort_unstable();
        let mut figures = Object::new();
        figures.insert("hits", tally(values.len()));
        figures.insert("p90", written(quantile(&values, rank("p90"))));
        figures.insert("p99", written(quantile(&values, p99)));
        by_size.insert(size, Value::Object(figures));
    }
    stats.insert("sizes", Value::Object(by_size));
    let samples = u64::try_from(serving.len()).expect("a count fits a u64");
    Ok(Pooled {
        stats,
        hits,
        samples,
    })
}

/// `arm_stats` pools one arm's figures over `runs` and returns them with the arm's sorted hit latencies
/// in microseconds. Routed samples give the counts, strata, lag and wait figures, and hit quantiles.
/// For other samples, `arm_stats` reports counts by stratum and p99 hit latency. Hits also pool by
/// record size text, sorted by that text. A figure over no sample is `None`. `runs` are runs the
/// admission passed, which bounds a cell's samples at [`MAX_CELL_SAMPLES`](super::MAX_CELL_SAMPLES);
/// `arm_stats` checks no such bound itself.
///
/// # Errors
///
/// A fault where a routed hit names a record that lies past `records`, or one that is no list holding
/// at least its size. Where several routed hits name such records, the fault names the lowest index.
/// A fault where the allocator grants no space for one of the arm's sample-sized lists: the routed and
/// the residual samples, the hit latencies, the lags, the waits and the hits of a record or a size.
/// The maps, the figures and the sentences allocate as any value does.
pub fn arm_stats(runs: &[&Run], records: &[Value]) -> Result<(Object, Vec<u64>), Refusal> {
    pool(runs, records).map(|pooled| (pooled.stats, pooled.hits))
}

#[cfg(test)]
#[path = "statistics_tests.rs"]
pub(crate) mod tests;
