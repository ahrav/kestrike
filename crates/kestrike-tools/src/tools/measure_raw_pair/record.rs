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
//! a latency can be the raw case's own lateness.
//!
//! The record holds the terms of the lines and not the lines. A throughput line's value is the smaller of the
//! two files' rates at depth `concurrency`. A latency line is a quantile of sums, which the volume's quantiles
//! and the wire's medians give only where the line counts one class: the large object's line is its reads' p99
//! plus the median of its class's hits. No line's `low` and `high` stand in the record: the sums at the ranks
//! of the 95 percent interval and the rates of a part's ten tenths stand on the printed lines alone.

use std::fmt::Write;

use super::derive::{by_class, large, latencies, placed, ranked, rate};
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
/// a JSON array in the classes' order.
fn classes(part: &Part, above: bool, which: Which, workload: &Workload) -> String {
    let sorted = by_class(part, above, workload.object_bytes().len());
    let members = sorted.iter().enumerate().map(|(class, sorted)| {
        let of = |sample: &Sample| usize::from(sample.class()) == class;
        let counts = outcomes(part, above, of, which);
        let [p50, p90, p99] = [P50, P90, P99].map(|q| point(sorted, q));
        format!("{{{counts},\"p50_us\":{p50},\"p90_us\":{p90},\"p99_us\":{p99}}}")
    });
    format!("[{}]", members.collect::<Vec<String>>().join(","))
}

/// One operation's figures in `part` of a file of `which`.
fn figures(part: &Part, above: bool, which: Which, workload: &Workload) -> String {
    let sorted = latencies(part, above, |_| true);
    let mut text = format!(
        "{{{},\"p50_us\":{},\"p90_us\":{},\"p99_us\":{}",
        outcomes(part, above, |_| true, which),
        point(&sorted, P50),
        point(&sorted, P90),
        point(&sorted, P99),
    );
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

/// One file's member of the record.
fn file(raw: &Raw, workload: &Workload) -> String {
    let which = raw.which();
    let mut parts = Vec::new();
    for (at, part) in raw.parts().iter().enumerate() {
        // The open part holds both operations, the two parts behind it the operation on a key of the
        // population and the last two the operation on a key above it.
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
/// holds one JSON object with the members `kind`, `volume` and `wire`. The two files are a pair the reader
/// accepted against `workload`.
///
/// # Panics
///
/// If the files stand out of their places, as [`placed`] states, or hold a class the workload has no size for,
/// which no file accepted against `workload` does.
pub fn text(workload: &Workload, volume: &Raw, wire: &Raw) -> String {
    placed(volume, wire);
    format!(
        "{{\"kind\":{},\"volume\":{},\"wire\":{}}}\n",
        quoted(workload.kind()),
        file(volume, workload),
        file(wire, workload)
    )
}

#[cfg(test)]
#[path = "record_tests.rs"]
mod tests;
