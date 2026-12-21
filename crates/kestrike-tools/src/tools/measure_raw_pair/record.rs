//! [`text`] writes the raw figures of a ceiling run as one JSON object: for each file its header as written
//! and, for each part and each operation of the part, the counts by outcome, the nearest-rank median, p90
//! and p99 of the counting rows' latencies in microseconds, and for a rate part its body bytes a second over
//! the part's first `saturation_s`, the span in which the raw cases hold it at its depth. The open part holds
//! both operations and a rate part its one, whether or not the part holds a row of it: an operation with no
//! counting row holds `null` for each quantile and for the rate. The open part's reads and hits also hold,
//! under `large`, the counts by outcome, the median and the p99 of the large object's rows. Each operation of
//! the open part of either file holds, under `classes`, the counts by outcome and the median, p90 and p99 of
//! each class's rows in the classes' order, of the device and of the transport: the wire's medians there are
//! the ones a latency line adds to the volume's rows of that class. The open part of either file also holds,
//! under `lag_us`, the largest start of a row behind its intended send in microseconds, over its rows of either
//! outcome: the device's and the transport's stand apart, each beside its own
//! part. A row's latency counts from its intended send, so it holds that wait, and the member shows how much of
//! a latency can be a wait ahead of the row's start: the raw case's own lateness and, where the device's queue
//! or the transport's slots had no room for the row, the time until they had. The form holds no stamp that
//! tells the two apart. A part's `begin_us` and `end_us` are the file's own: each file's stamps count
//! microseconds on its own case's clock and compare with stamps of the same file alone. Each rate part of the
//! wire holds, under `lost_share`, the share of its slot time that its lost exchanges held inside its first
//! `saturation_s`, as `derive::lost_slots` takes the two: the part's depth times that span, and for each lost
//! row the wire case's loss time from its start, cut at the span's end. The share is a number of three
//! decimals, rounded up to a thousandth, so a share above the twentieth a throughput line allows never reads
//! at it. The two parts at depth 1 hold the member as the two at depth `concurrency` do, though no line reads
//! theirs, and no part of the volume holds it.
//!
//! The record names the arm of the volume's run. Each header stands as written, so the volume's `facts` hold
//! `held_read_offset_bytes` where the run held a read and `reads_only` where it wrote nothing. The open part
//! of a volume whose run held a read also holds, under `held_read`, the held reads by outcome, which are no
//! rows and count for no figure. A volume whose run wrote nothing holds its three parts, and its open part's
//! write holds no row. The default run's record holds neither member and five parts a file.
//!
//! The record holds the terms of the lines and not the lines. A throughput line's value is the smaller of the
//! two files' rates at depth `concurrency`; the counts by record size that the bound on a throughput line reads,
//! of the rows a rate part started inside its span, stand in no member, and a line that a bound withholds is
//! named with its counts, or with the lost and the allowed slot time, on standard error alone. A latency
//! line is a quantile of sums, which the volume's quantiles
//! and the wire's medians give only where the line counts one record size: the large object's line is its reads'
//! p99 plus the median of its hits, the two figures under `large`, which take the rows of every class of the
//! large object's body size together. No line's `low` and `high` stand in the record: the sums at the two ranks
//! of the 95 percent interval and the least and the greatest of a part's ten tenth rates stand on the printed
//! lines alone, and the ten rates themselves are written nowhere.
//!
//! The record's last member, `reference`, holds the `commit` and the `patches` of the run's reference: the
//! commit and the digest of its patch set that both files met.

use std::fmt::Write;

use super::derive::{by_class, large, latencies, lost_slots, placed, ranked, rate};
use super::raw::{Part, Raw, Sample, Which, saturation_us};
use crate::measure::bounds::{P50, P90, P99, Quantile};
use crate::measure::tape::quoted;
use crate::measure::workload::Workload;

/// The value of `sorted` at the nearest rank of `q` as JSON, `null` where `sorted` is empty.
fn point(sorted: &[u64], q: Quantile) -> String {
    ranked(sorted, q).map_or("null".to_owned(), |value| value.to_string())
}

/// The counts by outcome, as two JSON members, of the rows of `part` that `above` and `counts` select: `ok` and
/// the file's word for a row that counts for no measure.
fn outcomes(part: &Part, above: bool, counts: impl Fn(&Sample) -> bool, which: Which) -> String {
    let selected = |sample: &&Sample| sample.above() == above && counts(sample);
    let rows = part.samples().iter().filter(selected);
    let (all, ok) = (
        rows.clone().count(),
        rows.filter(|sample| sample.ok()).count(),
    );
    format!("\"ok\":{ok},{}:{}", quoted(which.failed()), all - ok)
}

/// The counts by outcome and the median, p90 and p99 of each class's rows of the operation `above` selects, as
/// a JSON array in the classes' order. The rows are read once for the classes' counting rows and once for the
/// rows of each class that count for no measure.
fn classes(part: &Part, above: bool, which: Which, workload: &Workload) -> String {
    let sorted = by_class(part, above, workload.object_bytes().len());
    let mut failed = vec![0usize; sorted.len()];
    let uncounted = |sample: &&Sample| sample.above() == above && !sample.ok();
    for sample in part.samples().iter().filter(uncounted) {
        failed[usize::from(sample.class())] += 1;
    }
    let members = sorted.iter().zip(failed).map(|(sorted, failed)| {
        let counts = format!(
            "\"ok\":{},{}:{failed}",
            sorted.len(),
            quoted(which.failed())
        );
        let [p50, p90, p99] = [P50, P90, P99].map(|q| point(sorted, q));
        format!("{{{counts},\"p50_us\":{p50},\"p90_us\":{p90},\"p99_us\":{p99}}}")
    });
    format!("[{}]", members.collect::<Vec<String>>().join(","))
}

/// One operation's figures in `part` of a file of `which`. The latencies of the operation's rows are dropped
/// ahead of those of the large object and of the classes, so one such list stands at a time.
fn figures(part: &Part, above: bool, which: Which, workload: &Workload) -> String {
    let mut text = {
        let sorted = latencies(part, above, |_| true);
        format!(
            "{{{},\"p50_us\":{},\"p90_us\":{},\"p99_us\":{}",
            outcomes(part, above, |_| true, which),
            point(&sorted, P50),
            point(&sorted, P90),
            point(&sorted, P99),
        )
    };
    let written = match (part.depth(), above) {
        (0, false) => {
            let sorted = latencies(part, above, large(workload));
            write!(
                text,
                ",\"bytes_per_s\":null,\"large\":{{{},\"p50_us\":{},\"p99_us\":{}}}",
                outcomes(part, above, large(workload), which),
                point(&sorted, P50),
                point(&sorted, P99)
            )
        }
        (0, true) => write!(text, ",\"bytes_per_s\":null"),
        _ => {
            let bytes = rate(part, workload.object_bytes(), saturation_us(workload));
            let bytes = bytes.map_or("null".to_owned(), |(_, [rate, ..])| rate.to_string());
            write!(text, ",\"bytes_per_s\":{bytes}")
        }
    };
    written.expect("a string takes every write");
    if part.depth() == 0 {
        let classes = classes(part, above, which, workload);
        write!(text, ",\"classes\":{classes}").expect("a string takes every write");
    }
    text.push('}');
    text
}

/// The share of the slot time of the wire's rate `part` that its lost exchanges held, of the two figures
/// [`lost_slots`] gives over `window_us`, as a JSON number of three decimals rounded up to a thousandth.
///
/// # Panics
///
/// If the part has no slot time: a rate part of an accepted file has a depth of 1 or more, and a workload a
/// `saturation_s` of 1 or more.
fn lost_share(part: &Part, window_us: u64) -> String {
    let (lost, slots) = lost_slots(part, window_us);
    let share = (lost * 1000).div_ceil(slots);
    format!("{}.{:03}", share / 1000, share % 1000)
}

/// One file's member of the record.
fn file(raw: &Raw, workload: &Workload) -> String {
    let which = raw.which();
    let mut parts = Vec::new();
    for (at, part) in raw.parts().iter().enumerate() {
        // The open part holds both operations, the two parts behind it the read or the hit and the last two the
        // write or the fill. A rate part runs over keys of the population, whatever its operation.
        let held: &[bool] = match at {
            0 => &[false, true],
            1 | 2 => &[false],
            _ => &[true],
        };
        let ops: Vec<String> = held
            .iter()
            .map(|&above| {
                let op = quoted(which.ops()[usize::from(above)]);
                format!("{op}:{}", figures(part, above, which, workload))
            })
            .collect();
        let name = quoted(part.name());
        let mut text = format!("{{\"part\":{name},\"depth\":{}", part.depth());
        write!(
            text,
            ",\"begin_us\":{},\"end_us\":{}",
            part.begin_us(),
            part.end_us()
        )
        .expect("a string takes every write");
        if at == 0 {
            write!(text, ",\"lag_us\":{}", part.start_lag_us())
                .expect("a string takes every write");
            // The held read of a volume's run that held one, counted apart from the part's rows.
            if let Some(held) = raw.held_read() {
                let (ok, failed) = (held.ok, held.failed);
                write!(text, ",\"held_read\":{{\"ok\":{ok},\"error\":{failed}}}")
                    .expect("a string takes every write");
            }
        } else if which == Which::Wire {
            let share = lost_share(part, saturation_us(workload));
            write!(text, ",\"lost_share\":{share}").expect("a string takes every write");
        }
        write!(text, ",\"ops\":{{{}}}}}", ops.join(",")).expect("a string takes every write");
        parts.push(text);
    }
    format!(
        "{{\"header\":{},\"parts\":[{}]}}",
        raw.header(),
        parts.join(",")
    )
}

/// The record of `workload`'s ceiling run from the volume's file and the wire's, in that order: one line that
/// holds one JSON object with the members `kind`, `volume`, `wire` and `reference`, the last an object of
/// `commit` and `patches`, the commit and the patch-set digest of the run's reference as `reference` gives
/// them. The two files are a pair the reader
/// accepted against `workload`.
///
/// # Panics
///
/// If the files stand out of their places, as [`placed`] states, or hold a class the workload has no size for,
/// which no file accepted against `workload` does.
pub fn text(workload: &Workload, volume: &Raw, wire: &Raw, reference: (&str, &str)) -> String {
    placed(volume, wire);
    let (commit, patches) = reference;
    format!(
        "{{\"kind\":{},\"volume\":{},\"wire\":{},\"reference\":{{\"commit\":{},\"patches\":{}}}}}\n",
        quoted(workload.kind()),
        file(volume, workload),
        file(wire, workload),
        quoted(commit),
        quoted(patches)
    )
}

#[cfg(test)]
#[path = "record_tests.rs"]
mod tests;
