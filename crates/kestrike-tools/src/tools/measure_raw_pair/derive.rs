//! [`derive`] computes the kind's seven `MEASURE` lines from the volume's and the wire's raw samples by the
//! ceiling run's derivation.
//!
//! A latency line is the volume's nearest-rank quantile over the counting rows of its open part plus the wire's
//! median over the same rows of the mix: the reads and the hits for the three hit quantiles, those of the large
//! object for `hit-latency-large-p99`, the writes and the fills for `fill-latency-p99`. Its `low` and `high` are
//! the volume's values at the two ranks of the 95 percent interval plus that median. A throughput line is the
//! smaller of the volume's and the wire's body bytes a second in the rate part at depth `concurrency`, with
//! `low` and `high` the least and greatest of ten equal parts of that part. A rate part holds its depth for its
//! first `saturation_s` and then starts no row, so that span is what a rate and its ten parts are taken over: a
//! row that ends behind it counts for no rate. A latency runs from a row's intended send to its end. A row whose
//! outcome is not `ok` counts for no line, and a note counts such rows.

use super::raw::{Part, Raw, Sample, saturation_us};
use crate::measure::bounds::{self, P50, P90, P99, Quantile};
use crate::measure::judge::{Line, Unit, Verdict};
use crate::measure::workload::Workload;

/// The rows of the kind, in the order their lines print.
pub const ROWS: [&str; 7] = [
    "hit-latency-p50",
    "hit-latency-p90",
    "hit-latency-p99",
    "hit-latency-large-p99",
    "fill-latency-p99",
    "hit-throughput",
    "fill-throughput",
];

const MICROS: u128 = 1_000_000;

/// The latencies, in ascending order, of the counting rows of `part` whose key stands above the population as
/// `above` says and that `counts` admits.
pub fn latencies(part: &Part, above: bool, counts: impl Fn(&Sample) -> bool) -> Vec<u32> {
    let counting = |sample: &&Sample| sample.ok && sample.above == above && counts(sample);
    let mut sorted: Vec<u32> = part
        .samples
        .iter()
        .filter(counting)
        .map(|sample| sample.latency_us)
        .collect();
    sorted.sort_unstable();
    sorted
}

/// The value of `sorted` at the nearest rank of `q`, with the values at the low and the high rank of its 95
/// percent interval, or `None` where `sorted` is empty or gives no such rank on a side.
///
/// # Panics
///
/// If `sorted` holds more values than `bounds::COUNT_MAX`, the most rows of a part of an accepted file.
pub fn quantile(sorted: &[u32], q: Quantile) -> Option<[u64; 3]> {
    let n = u64::try_from(sorted.len()).ok().filter(|n| *n > 0)?;
    let ranks = bounds::ranks(n, q);
    let at = |rank: u64| u64::from(sorted[rank as usize - 1]);
    Some([at(q.nearest_rank(n)), at(ranks.low()?), at(ranks.high()?)])
}

/// The value of `sorted` at the nearest rank of one half, or `None` where `sorted` is empty.
pub fn median(sorted: &[u32]) -> Option<u64> {
    let n = u64::try_from(sorted.len()).ok().filter(|n| *n > 0)?;
    Some(u64::from(sorted[P50.nearest_rank(n) as usize - 1]))
}

/// The body bytes a second of the counting rows of `part` that end inside its first `window_us` microseconds, the
/// span in which a rate part holds its depth, with the least and the greatest rate of ten equal parts of that
/// window, each row counted in the tenth its end falls in. A row that ends behind the window belongs to the
/// part's drain and counts for no rate. `None` where the window has no length or no counting row ends in it.
///
/// # Panics
///
/// If a row ends ahead of the part's begin or holds a class `bodies` has no entry for; an accepted file holds
/// neither.
pub fn rate(part: &Part, bodies: &[u64], window_us: u64) -> Option<[u128; 3]> {
    let window = u128::from(window_us);
    let (mut tenths, mut total) = ([0u128; 10], 0u128);
    for sample in part.samples.iter().filter(|sample| sample.ok) {
        let offset = u128::from(sample.end_us - part.begin_us);
        if offset >= window {
            continue;
        }
        let bytes = u128::from(bodies[usize::from(sample.class)]);
        tenths[(offset * 10 / window) as usize] += bytes;
        total += bytes;
    }
    if total == 0 {
        return None;
    }
    let rates = tenths.map(|bytes| bytes * MICROS * 10 / window);
    let (least, greatest) = (rates.iter().min()?, rates.iter().max()?);
    Some([total * MICROS / window, *least, *greatest])
}

/// The lines of `workload`'s kind from the two accepted files, with a note for each line that has no value and
/// one for each file's rows that count for no measure.
pub fn derive(workload: &Workload, volume: &Raw, wire: &Raw) -> Verdict {
    let bodies = workload.object_bytes();
    let large =
        |sample: &Sample| bodies[usize::from(sample.class)] == workload.large_object_bytes();
    let every = |_: &Sample| true;
    let (mut lines, mut notes) = (Vec::new(), Vec::new());
    let [p50, p90, p99, large_p99, fill_p99, hit_rate, fill_rate] = ROWS;
    let mut latency = |name: &'static str,
                       q: Quantile,
                       above: bool,
                       counts: &dyn Fn(&Sample) -> bool| {
        let device = quantile(&latencies(volume.open(), above, counts), q);
        let transport = median(&latencies(wire.open(), above, counts));
        match (device, transport) {
            (Some(device), Some(median)) => {
                let [value, low, high] = device.map(|micros| u128::from(micros + median));
                lines.push(Line::clamped(name, Unit::MicrosAsMillis, value, low, high));
            }
            (None, _) => notes.push(format!(
                "{name}: the volume's open part holds too few counting rows for a value with its 95 percent ranks"
            )),
            (_, None) => notes.push(format!("{name}: the wire's open part holds no counting row")),
        }
    };
    latency(p50, P50, false, &every);
    latency(p90, P90, false, &every);
    latency(p99, P99, false, &every);
    latency(large_p99, P99, false, &large);
    latency(fill_p99, P99, true, &every);
    let window_us = saturation_us(workload);
    for (name, above) in [(hit_rate, false), (fill_rate, true)] {
        match (
            rate(volume.rate(above), bodies, window_us),
            rate(wire.rate(above), bodies, window_us),
        ) {
            (Some(device), Some(transport)) => {
                let [value, low, high] = if transport[0] < device[0] {
                    transport
                } else {
                    device
                };
                lines.push(Line::clamped(name, Unit::Count, value, low, high));
            }
            _ => notes.push(format!(
                "{name}: a part at depth concurrency holds no counting row that ends in its saturation_s"
            )),
        }
    }
    for raw in [volume, wire] {
        let failed = |part: &Part| part.samples.iter().filter(|sample| !sample.ok).count();
        let counts: Vec<String> = raw
            .which
            .parts()
            .iter()
            .zip(&raw.parts)
            .map(|(name, part)| format!("{name} {}", failed(part)))
            .collect();
        notes.push(format!(
            "{}: rows that are {} count for no measure: {}",
            raw.which.word(),
            raw.which.failed(),
            counts.join(", ")
        ));
    }
    Verdict::new(workload.kind(), &ROWS, lines, notes)
}

#[cfg(test)]
#[path = "derive_tests.rs"]
pub(crate) mod tests;
