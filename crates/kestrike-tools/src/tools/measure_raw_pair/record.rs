//! [`text`] writes every raw figure of a ceiling run as one JSON object: for each file its header as written
//! and, for each part and each operation the part holds, the counts by outcome, the nearest-rank median, p90
//! and p99 of the counting rows' latencies in microseconds, and for a rate part its body bytes a second over
//! the part's first `saturation_s`, the span in which it holds its depth. The open part's reads and hits also
//! hold, under `large`, the count, the median and the p99 of the large object's rows. The hits and the fills of
//! the wire's open part hold, under `classes`, the count and the median of each class's counting rows in the
//! classes' order: the medians a latency line adds to the volume's rows of that class.

use std::fmt::Write;

use super::derive::{by_class, latencies, placed, rate};
use super::raw::{Part, Raw, Sample, Which, saturation_us};
use crate::measure::bounds::{P50, P90, P99, Quantile};
use crate::measure::tape::quoted;
use crate::measure::workload::Workload;

/// The value of `sorted` at the nearest rank of `q` as JSON, `null` where `sorted` is empty.
fn ranked(sorted: &[u64], q: Quantile) -> String {
    match sorted.len() as u64 {
        0 => "null".to_owned(),
        n => sorted[q.nearest_rank(n) as usize - 1].to_string(),
    }
}

/// One operation's figures in `part` of a file of `which`, or `None` where the part holds no row of it.
fn figures(part: &Part, above: bool, which: Which, workload: &Workload) -> Option<String> {
    let of = part
        .samples()
        .iter()
        .filter(|sample| sample.above() == above);
    let (rows, ok) = (of.clone().count(), of.filter(|sample| sample.ok()).count());
    if rows == 0 {
        return None;
    }
    let bodies = workload.object_bytes();
    let sorted = latencies(part, above, |_| true);
    let mut text = format!(
        "{{\"ok\":{ok},{}:{},\"p50_us\":{},\"p90_us\":{},\"p99_us\":{}",
        quoted(which.failed()),
        rows - ok,
        ranked(&sorted, P50),
        ranked(&sorted, P90),
        ranked(&sorted, P99),
    );
    let written = match (part.depth(), above) {
        (0, false) => {
            let large = |sample: &Sample| {
                bodies[usize::from(sample.class())] == workload.large_object_bytes()
            };
            let sorted = latencies(part, above, large);
            write!(
                text,
                ",\"bytes_per_s\":null,\"large\":{{\"ok\":{},\"p50_us\":{},\"p99_us\":{}}}",
                sorted.len(),
                ranked(&sorted, P50),
                ranked(&sorted, P99)
            )
        }
        (0, true) => write!(text, ",\"bytes_per_s\":null"),
        _ => {
            let bytes = rate(part, bodies, saturation_us(workload));
            let bytes = bytes.map_or("null".to_owned(), |(_, [rate, ..])| rate.to_string());
            write!(text, ",\"bytes_per_s\":{bytes}")
        }
    };
    written.expect("a string takes every write");
    if part.depth() == 0 && which == Which::Wire {
        let classes: Vec<String> = by_class(part, above, bodies.len())
            .iter()
            .map(|sorted| {
                let median = ranked(sorted, P50);
                format!("{{\"ok\":{},\"p50_us\":{median}}}", sorted.len())
            })
            .collect();
        write!(text, ",\"classes\":[{}]", classes.join(",")).expect("a string takes every write");
    }
    text.push('}');
    Some(text)
}

/// One file's member of the record.
fn file(raw: &Raw, workload: &Workload) -> String {
    let mut parts = Vec::new();
    for part in raw.parts() {
        let name = part.name();
        let mut ops = Vec::new();
        for (above, op) in [false, true].into_iter().zip(raw.which().ops()) {
            if let Some(held) = figures(part, above, raw.which(), workload) {
                ops.push(format!("{}:{held}", quoted(op)));
            }
        }
        let mut text = format!("{{\"part\":{},\"depth\":{}", quoted(name), part.depth());
        write!(
            text,
            ",\"begin_us\":{},\"end_us\":{},\"ops\":{{{}}}}}",
            part.begin_us(),
            part.end_us(),
            ops.join(",")
        )
        .expect("a string takes every write");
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
