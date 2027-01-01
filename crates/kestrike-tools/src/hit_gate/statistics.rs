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
use crate::text::{Text, try_text};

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
#[track_caller]
pub fn quantile<T: Copy + Ord>(values: &[T], q: (u64, u64)) -> Option<T> {
    debug_assert!(
        values.is_sorted(),
        "quantile takes sorted values; of {} values, value {} is below the one before it",
        values.len(),
        values
            .windows(2)
            .position(|pair| pair[1] < pair[0])
            .map_or(0, |at| at + 1)
    );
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

/// `hit_latencies` preserves input order across sources.
pub fn hit_latencies<'a>(
    samples: impl IntoIterator<Item = &'a Sample>,
) -> impl Iterator<Item = u64> {
    samples
        .into_iter()
        .filter(|sample| is_hit(sample))
        .map(latency_us)
}

fn is_hit(sample: &Sample) -> bool {
    sample.stratum == Stratum::Hit
}

/// `ms` returns the nearest `f64` to the exact quotient `value / 1000`, rounding once with ties to even,
/// or `None` where that quotient lies past the largest double and the rounding overflows. `value` is an
/// exact count of microseconds: a whole count, or the decimal that [`microseconds`] returns for a
/// declared millisecond value.
pub fn ms(value: &Decimal) -> Option<f64> {
    let mut scaled = value.clone();
    let mut places = 3_u64;
    loop {
        if let Some(digits) = scaled.whole_digits() {
            let nearest = nearest_double(&format!("{digits}e-{places}"));
            return nearest.is_finite().then_some(nearest);
        }
        scaled = &scaled * 10;
        places += 1;
    }
}

/// The written millisecond figure of a whole count of microseconds.
pub(crate) fn whole_ms(count: u64) -> f64 {
    ms(&Decimal::from_integer(&Integer::from(count)))
        .expect("a count below 2^64 over 1000 has a double")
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

pub(crate) fn shown(value: &Value) -> String {
    match value {
        Value::String(_) | Value::Array(_) | Value::Object(_) => {
            python::type_name(value).to_owned()
        }
        scalar => python::repr(scalar),
    }
}

fn written(count: Option<u64>) -> Value {
    count.map_or(Value::Null, |count| Value::Float(whole_ms(count)))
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

/// `size` is the text of the size of `entry`, the workload's record `record`: the first member of its
/// list.
fn size(entry: &Value, record: u64) -> Result<Text, Refusal> {
    match entry {
        Value::Array(fields) if !fields.is_empty() => Ok(python::str_of(&fields[0])),
        other => Err(fault(format!(
            "the workload's record {record} is no list that starts with its size: {}",
            shown(other)
        ))),
    }
}

/// One arm's pooled figures, its sorted hit latencies and the count of its routed samples.
pub(crate) struct Pooled {
    pub(crate) stats: Object,
    pub(crate) hits: Vec<u64>,
    pub(crate) samples: u64,
}

#[cfg(test)]
thread_local! {
    /// In the module's tests, the count of reservations [`room`] and [`grow`] grant on this thread
    /// before they refuse each later one. `None` leaves each reservation to the allocator.
    pub(crate) static GRANTS: std::cell::Cell<Option<usize>> = const { std::cell::Cell::new(None) };
}

/// `granted` holds outside the module's tests, and in them while [`GRANTS`] admits one more
/// reservation on this thread.
fn granted() -> bool {
    #[cfg(test)]
    return GRANTS.with(|grants| match grants.get() {
        Some(0) => false,
        Some(left) => {
            grants.set(Some(left - 1));
            true
        }
        None => true,
    });
    #[cfg(not(test))]
    true
}

fn reserved(granted: bool, what: &str) -> Result<(), Refusal> {
    if granted {
        Ok(())
    } else {
        Err(Refusal::unreserved(try_text!(
            what,
            " do not fit in memory"
        )))
    }
}

/// `room` reserves space in `values` for exactly `count` more members, and `grow` for at least that
/// many. Where the allocator refuses the reservation, each returns a fault that names the list
/// `what`, or [`Refusal::unfit`] where it refuses the fault's sentence as well.
pub(crate) fn room<T>(values: &mut Vec<T>, count: usize, what: &str) -> Result<(), Refusal> {
    reserved(granted() && values.try_reserve_exact(count).is_ok(), what)
}

pub(crate) fn grow<T>(values: &mut Vec<T>, count: usize, what: &str) -> Result<(), Refusal> {
    reserved(granted() && values.try_reserve(count).is_ok(), what)
}

/// `gathered` collects what `items` yields into space reserved for exactly that many, counted by a
/// first pass. Both calls of `items` yield the same items; the second pass takes at most the count of
/// the first, so the reserved space holds every member.
pub(crate) fn gathered<T, I: Iterator<Item = T>>(
    items: impl Fn() -> I,
    what: &str,
) -> Result<Vec<T>, Refusal> {
    let count = items().count();
    let mut out = Vec::new();
    room(&mut out, count, what)?;
    out.extend(items().take(count));
    debug_assert_eq!(out.len(), count, "both passes yield the same items");
    Ok(out)
}

pub(crate) fn sorted<I: Iterator<Item = u64>>(
    items: impl Fn() -> I,
    what: &str,
) -> Result<Vec<u64>, Refusal> {
    let mut out = gathered(items, what)?;
    out.sort_unstable();
    Ok(out)
}

/// The p99 and the largest of sorted `values`.
fn tail(values: &[u64]) -> (Value, Value) {
    (
        written(quantile(values, rank("p99"))),
        written(values.last().copied()),
    )
}

/// `by_size` pools the latencies of the hits among `serving` by the text of their record's size, in
/// that text's order. A record's size is written once, at its first hit, which also gives the fault
/// for an unreadable record; later hits of the record find its bucket by the record's index. A hit
/// whose record's index lies past `records` ends the pooling in that record's fault. The arm's first
/// hit, once its index has passed that check, reserves the list of each record's bucket.
fn by_size(serving: &[&Sample], records: &[Value]) -> Result<Object, Refusal> {
    let mut bucket_of: Vec<Option<usize>> = Vec::new();
    let mut keys: BTreeMap<Text, usize> = BTreeMap::new();
    let mut buckets: Vec<Vec<u64>> = Vec::new();
    for sample in serving.iter().filter(|sample| is_hit(sample)) {
        let record = sample.record;
        let at = usize::try_from(record)
            .ok()
            .filter(|&at| at < records.len())
            .ok_or_else(|| {
                fault(format!(
                    "a sample's record {record} lies past the workload's {} records",
                    records.len()
                ))
            })?;
        if bucket_of.is_empty() {
            room(&mut bucket_of, records.len(), "a workload's records")?;
            bucket_of.resize(records.len(), None);
        }
        let bucket = match bucket_of[at] {
            Some(bucket) => bucket,
            None => {
                let key = size(&records[at], record)?;
                let fresh = buckets.len();
                let bucket = *keys.entry(key).or_insert(fresh);
                if bucket == fresh {
                    grow(&mut buckets, 1, "an arm's sizes")?;
                    buckets.push(Vec::new());
                }
                bucket_of[at] = Some(bucket);
                bucket
            }
        };
        grow(&mut buckets[bucket], 1, "a size's hit latencies")?;
        buckets[bucket].push(latency_us(sample));
    }
    let mut out = Object::new();
    for (size, bucket) in keys {
        let mut values = std::mem::take(&mut buckets[bucket]);
        values.sort_unstable();
        let mut figures = Object::new();
        figures.insert("hits", tally(values.len()));
        figures.insert("p90", written(quantile(&values, rank("p90"))));
        figures.insert("p99", written(quantile(&values, rank("p99"))));
        out.insert(size, Value::Object(figures));
    }
    Ok(out)
}

/// `pool` computes what [`arm_stats`] returns, with the count of the routed samples beside it. Each
/// sample-sized list stands only while a figure reads it.
pub(crate) fn pool(runs: &[&Run], records: &[Value]) -> Result<Pooled, Refusal> {
    runs.iter()
        .try_fold(0_usize, |total, run| total.checked_add(run.samples.len()))
        .ok_or_else(|| fault("an arm's samples do not fit in memory".to_owned()))?;
    let residual = gathered(
        || {
            runs.iter().flat_map(|run| {
                run.samples
                    .iter()
                    .filter(move |sample| sample.source != run.source)
            })
        },
        "an arm's residual samples",
    )?;
    let residual_strata = strata(&residual);
    let residual_hits = sorted(
        || hit_latencies(residual.iter().copied()),
        "an arm's residual hit latencies",
    )?;
    drop(residual);
    let residual_p99 = written(quantile(&residual_hits, rank("p99")));
    drop(residual_hits);
    let serving = gathered(
        || runs.iter().flat_map(|run| routed(run)),
        "an arm's routed samples",
    )?;
    let hits = sorted(
        || hit_latencies(serving.iter().copied()),
        "an arm's hit latencies",
    )?;
    let (lag_p99, lag_max) = tail(&sorted(
        || serving.iter().map(|sample| lag_us(sample)),
        "an arm's lags",
    )?);
    let (wait_p99, wait_max) = tail(&sorted(
        || serving.iter().map(|sample| wait_us(sample)),
        "an arm's waits",
    )?);
    let mut stats = Object::new();
    stats.insert("hits", tally(hits.len()));
    stats.insert("samples", tally(serving.len()));
    stats.insert("strata", strata(&serving));
    stats.insert("residual", residual_strata);
    stats.insert("residual_p99", residual_p99);
    stats.insert("pooled_lag_p99", lag_p99);
    stats.insert("lag_max", lag_max);
    stats.insert("pooled_wait_p99", wait_p99);
    stats.insert("wait_max", wait_max);
    for (name, q) in QUANTILES {
        stats.insert(name, written(quantile(&hits, q)));
    }
    stats.insert("sizes", Value::Object(by_size(&serving, records)?));
    let samples = u64::try_from(serving.len()).expect("a count fits a u64");
    Ok(Pooled {
        stats,
        hits,
        samples,
    })
}

/// `arm_stats` pools one arm's figures across all of `runs` and returns them with the arm's sorted
/// hit latencies in whole microseconds. It selects no run: the cell judge passes the runs of one letter
/// of the candidate blocks. Each latency, lag and wait figure of the object is a millisecond double,
/// `Value::Null` over no sample, and each count of hits and of samples, of a stratum and of a size's
/// hits is an integer. Routed samples give the counts, strata, lag and wait figures, and hit
/// quantiles. For other samples, `arm_stats` reports counts by stratum and p99 hit latency. Hits also
/// pool by record size text, sorted by that text. A text nested in a size that is a list or an object
/// is written as [`Text::repr`] writes it, which leaves a code point that Unicode 13.0 does not assign
/// as it is. Such a size shares its key with a text size that spells the same characters, where
/// Python 3.9.25's `repr` escapes the code point and gives two keys. [`judge`](super::judge) judges a
/// cell only on runs that are exactly the cell's declared schedule. The admission holds each of those
/// runs to the protocol's `requests` samples, and [`check`](super::check) bounds the declared runs
/// times `requests` at [`MAX_CELL_SAMPLES`](super::MAX_CELL_SAMPLES), so the runs of a cell on that
/// path, and the runs of one arm among them, hold at most that many samples. A direct caller
/// establishes the sample bound itself.
///
/// # Errors
///
/// A fault where a routed hit names a record that lies past `records`, or one that is no list holding
/// at least its size. Where several routed hits name such records, the fault names the first hit's.
/// A fault, `<what> do not fit in memory`, where the runs' sample counts sum past a `usize`, and for
/// each list the allocator refuses, which is [`Refusal::unfit`] where the allocator refuses that
/// sentence as well. The sample-sized lists are the residual and the routed samples,
/// the residual hit latencies, the hit latencies, the lags, the waits and the hits of a size. Two
/// lists are at most as long as `records`: each record's bucket, and the buckets of the sizes. The
/// arm reserves the record-to-bucket list after validating its first routed hit's record index. It
/// grows the size-bucket list after reading a new size, so a first routed hit past `records`
/// returns its record's fault before either allocation request. Only a routed hit makes either
/// request. The maps, the figures and the sentences use ordinary allocation.
pub fn arm_stats(runs: &[&Run], records: &[Value]) -> Result<(Object, Vec<u64>), Refusal> {
    pool(runs, records).map(|pooled| (pooled.stats, pooled.hits))
}

#[cfg(test)]
#[path = "statistics_tests.rs"]
pub(crate) mod tests;
