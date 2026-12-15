//! [`derive`] computes the kind's seven `MEASURE` lines from the volume's and the wire's raw samples by the
//! ceiling run's derivation.
//!
//! A latency line is a nearest-rank quantile of sums. Each counting row of the volume's open part that the line
//! counts gives one sum: its own latency plus the wire's median over the counting rows of the wire's open part
//! that carry the same operation, a hit for a read and a fill for a write, and the same class. The line's value
//! is the sum at the quantile's nearest rank, and its `low` and `high` are the sums at the two ranks of the 95
//! percent interval. The three hit quantiles count the reads, `hit-latency-large-p99` the reads of the large
//! object and `fill-latency-p99` the writes. A row of the volume whose class has no counting row on the wire
//! counts for no line, and a note counts such rows. The wire's median is taken for each class because an
//! object's transport grows with its size: the high quantiles of the mix fall among the rows of the large
//! object, and one median over the mix would add a small object's transport to them.
//!
//! A throughput line is the smaller of the volume's and the wire's body bytes a second in the rate part at
//! depth `concurrency`, with `low` and `high` the least and greatest of ten equal parts of that part. A rate
//! part holds its depth for its first `saturation_s` and then starts no row, so that span is what a rate and
//! its ten parts are taken over: a row that ends behind it counts for no rate. A latency runs from a row's
//! intended send to its end. A row whose outcome is not `ok` counts for no line, and a note counts such rows.

use super::raw::{Part, Raw, Sample, Which, saturation_us};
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
pub fn latencies(part: &Part, above: bool, counts: impl Fn(&Sample) -> bool) -> Vec<u64> {
    let counting = |sample: &&Sample| sample.ok() && sample.above() == above && counts(sample);
    let mut sorted: Vec<u64> = part
        .samples()
        .iter()
        .filter(counting)
        .map(|sample| sample.latency_us())
        .collect();
    sorted.sort_unstable();
    sorted
}

/// The latencies, in ascending order for each class, of the counting rows of `part` whose key stands above the
/// population as `above` says: entry `c` holds those of class `c`, of `classes` classes.
///
/// # Panics
///
/// If a row holds a class at or above `classes`; a file accepted against a workload of `classes` classes holds
/// none.
pub fn by_class(part: &Part, above: bool, classes: usize) -> Vec<Vec<u64>> {
    let mut sorted = vec![Vec::new(); classes];
    let counting = |sample: &&Sample| sample.ok() && sample.above() == above;
    for sample in part.samples().iter().filter(counting) {
        sorted[usize::from(sample.class())].push(sample.latency_us());
    }
    for latencies in &mut sorted {
        latencies.sort_unstable();
    }
    sorted
}

/// The value of `sorted` at the nearest rank of `q`, with the values at the low and the high rank of its 95
/// percent interval, or `None` where `sorted` is empty or gives no such rank on a side.
///
/// # Panics
///
/// If `sorted` holds more values than `bounds::COUNT_MAX`, the most rows of a part of an accepted file.
pub fn quantile(sorted: &[u64], q: Quantile) -> Option<[u64; 3]> {
    let n = u64::try_from(sorted.len()).ok().filter(|n| *n > 0)?;
    let ranks = bounds::ranks(n, q);
    let at = |rank: u64| sorted[rank as usize - 1];
    Some([at(q.nearest_rank(n)), at(ranks.low()?), at(ranks.high()?)])
}

/// The value of `sorted` at the nearest rank of one half, or `None` where `sorted` is empty.
pub fn median(sorted: &[u64]) -> Option<u64> {
    let n = u64::try_from(sorted.len()).ok().filter(|n| *n > 0)?;
    Some(sorted[P50.nearest_rank(n) as usize - 1])
}

/// The body bytes of the counting rows of `part` that end inside its first `window_us` microseconds, the span in
/// which a rate part holds its depth, and with them those bytes a second and the least and the greatest rate of
/// ten equal parts of that window, each row counted in the tenth its end falls in. A row that ends behind the
/// window belongs to the part's drain and counts for no rate. `None` where the window has no length or no
/// counting row ends in it.
///
/// # Panics
///
/// If a row ends ahead of the part's begin or holds a class `bodies` has no entry for; an accepted file holds
/// neither.
pub fn rate(part: &Part, bodies: &[u64], window_us: u64) -> Option<(u128, [u128; 3])> {
    let window = u128::from(window_us);
    let (mut tenths, mut total) = ([0u128; 10], 0u128);
    for sample in part.samples().iter().filter(|sample| sample.ok()) {
        let offset = u128::from(sample.end_us() - part.begin_us());
        if offset >= window {
            continue;
        }
        let bytes = u128::from(bodies[usize::from(sample.class())]);
        tenths[(offset * 10 / window) as usize] += bytes;
        total += bytes;
    }
    if total == 0 {
        return None;
    }
    let rates = tenths.map(|bytes| bytes * MICROS * 10 / window);
    let (least, greatest) = (rates.iter().min()?, rates.iter().max()?);
    Some((total, [total * MICROS / window, *least, *greatest]))
}

/// The three figures of a throughput line from the volume's and the wire's rate part: the bytes a second, the
/// least tenth and the greatest tenth of the part that counts fewer body bytes inside the window, and of the
/// volume's where both count the same. `None` where either part gives no rate. Both rates are taken over one
/// window, so the counted bytes order them exactly, also where the whole bytes a second of the two are equal.
pub fn slower(volume: &Part, wire: &Part, bodies: &[u64], window_us: u64) -> Option<[u128; 3]> {
    let (device_bytes, device) = rate(volume, bodies, window_us)?;
    let (transport_bytes, transport) = rate(wire, bodies, window_us)?;
    Some(match transport_bytes < device_bytes {
        true => transport,
        false => device,
    })
}

/// Holds the two files of a ceiling run to their places, ahead of any figure read from them.
///
/// # Panics
///
/// If `volume` is no file of the volume or `wire` no file of the wire. The command reads each file under its
/// own word, so no run reaches the panic; it keeps a call with the two files exchanged, or with one file
/// twice, from printing the lines of the wire's rows under the volume's name.
pub fn placed(volume: &Raw, wire: &Raw) {
    let placed = (volume.which(), wire.which()) == (Which::Volume, Which::Wire);
    assert!(
        placed,
        "the volume's file stands first and the wire's second"
    );
}

/// The lines of `workload`'s kind from the volume's file and the wire's, in that order, with a note for each
/// line that has no value, one for each file's rows that count for no measure and one for the volume's rows
/// that count for no latency line. The two files are a pair the reader accepted against `workload` and one
/// schedule of it.
///
/// # Panics
///
/// If the files stand out of their places, as [`placed`] states, or hold a class the workload has no size for,
/// which no file accepted against `workload` does.
pub fn derive(workload: &Workload, volume: &Raw, wire: &Raw) -> Verdict {
    placed(volume, wire);
    let bodies = workload.object_bytes();
    let large =
        |sample: &Sample| bodies[usize::from(sample.class())] == workload.large_object_bytes();
    let every = |_: &Sample| true;
    let (mut lines, mut notes) = (Vec::new(), Vec::new());
    let [p50, p90, p99, large_p99, fill_p99, hit_rate, fill_rate] = ROWS;
    let medians = |above: bool| -> Vec<Option<u64>> {
        let sorted = by_class(wire.open(), above, bodies.len());
        sorted.iter().map(|sorted| median(sorted)).collect()
    };
    let (hits, fills) = (medians(false), medians(true));
    // Writes the lines of `rows`, which count the volume's rows that `above` and `counts` select, and returns
    // how many of those rows carry a class with no counting row on the wire. A sum saturates at the greatest
    // `u64`, which no two latencies below 2^63 microseconds reach.
    let mut latency = |rows: &[(&'static str, Quantile)],
                       above: bool,
                       counts: &dyn Fn(&Sample) -> bool| {
        let medians = if above { &fills } else { &hits };
        let counting = |sample: &&Sample| sample.ok() && sample.above() == above && counts(sample);
        let (mut sums, mut unpaired) = (Vec::new(), 0usize);
        for sample in volume.open().samples().iter().filter(counting) {
            match medians[usize::from(sample.class())] {
                Some(median) => sums.push(sample.latency_us().saturating_add(median)),
                None => unpaired += 1,
            }
        }
        sums.sort_unstable();
        for &(name, q) in rows {
            match quantile(&sums, q) {
                Some(sums) => {
                    let [value, low, high] = sums.map(u128::from);
                    lines.push(Line::clamped(name, Unit::MicrosAsMillis, value, low, high));
                }
                None => notes.push(format!(
                    "{name}: of the volume's {} counting rows of the line, {} carry a class with a counting row \
                     on the wire, too few for a value with its 95 percent ranks",
                    sums.len() + unpaired,
                    sums.len()
                )),
            }
        }
        unpaired
    };
    let reads = latency(&[(p50, P50), (p90, P90), (p99, P99)], false, &every);
    latency(&[(large_p99, P99)], false, &large);
    let writes = latency(&[(fill_p99, P99)], true, &every);
    let window_us = saturation_us(workload);
    for (name, above) in [(hit_rate, false), (fill_rate, true)] {
        match slower(volume.rate(above), wire.rate(above), bodies, window_us) {
            Some([value, low, high]) => {
                lines.push(Line::clamped(name, Unit::Count, value, low, high));
            }
            None => notes.push(format!(
                "{name}: a part at depth concurrency holds no counting row that ends in its saturation_s"
            )),
        }
    }
    for raw in [volume, wire] {
        let failed = |part: &Part| part.samples().iter().filter(|sample| !sample.ok()).count();
        let counts: Vec<String> = raw
            .parts()
            .iter()
            .map(|part| format!("{} {}", part.name(), failed(part)))
            .collect();
        notes.push(format!(
            "{}: rows that are {} count for no measure: {}",
            raw.which().word(),
            raw.which().failed(),
            counts.join(", ")
        ));
    }
    let [read, write] = Which::Volume.ops();
    notes.push(format!(
        "volume: counting rows of the open part whose class holds no counting row on the wire count for no \
         latency line: {read} {reads}, {write} {writes}"
    ));
    Verdict::new(workload.kind(), &ROWS, lines, notes)
}

#[cfg(test)]
#[path = "derive_tests.rs"]
pub(crate) mod tests;
