//! [`text`] writes every raw figure of a ceiling run as one JSON object: for each file its header as written
//! and, for each part and each operation the part holds, the counts by outcome, the nearest-rank median, p90
//! and p99 of the counting rows' latencies in microseconds, and for a rate part its body bytes a second over
//! the part's first `saturation_s`, the span in which it holds its depth.

use std::fmt::Write;

use super::derive::{latencies, median, rate};
use super::raw::{Part, Raw};
use crate::measure::bounds::{P90, P99, Quantile};
use crate::measure::tape::quoted;
use crate::measure::workload::Workload;

/// The value of `sorted` at the nearest rank of `q` as JSON, `null` where `sorted` is empty.
fn ranked(sorted: &[u32], q: Quantile) -> String {
    match sorted.len() as u64 {
        0 => "null".to_owned(),
        n => sorted[q.nearest_rank(n) as usize - 1].to_string(),
    }
}

/// One operation's figures in `part`, or `None` where the part holds no row of it. `window_us` is the span a
/// rate part's rate is taken over.
fn figures(
    part: &Part,
    above: bool,
    failed: &str,
    (bodies, window_us): (&[u64], u64),
) -> Option<String> {
    let of = part.samples.iter().filter(|sample| sample.above == above);
    let (rows, ok) = (of.clone().count(), of.filter(|sample| sample.ok).count());
    if rows == 0 {
        return None;
    }
    let sorted = latencies(part, above, |_| true);
    let middle = median(&sorted).map_or("null".to_owned(), |micros| micros.to_string());
    let bytes = match part.depth {
        0 => None,
        _ => rate(part, bodies, window_us).map(|[value, ..]| value),
    };
    Some(format!(
        "{{\"ok\":{ok},{}:{},\"p50_us\":{middle},\"p90_us\":{},\"p99_us\":{},\"bytes_per_s\":{}}}",
        quoted(failed),
        rows - ok,
        ranked(&sorted, P90),
        ranked(&sorted, P99),
        bytes.map_or("null".to_owned(), |rate| rate.to_string())
    ))
}

/// One file's member of the record.
fn file(raw: &Raw, rated: (&[u64], u64)) -> String {
    let mut parts = Vec::new();
    for (name, part) in raw.which.parts().iter().zip(&raw.parts) {
        let mut ops = Vec::new();
        for (above, op) in [false, true].into_iter().zip(raw.which.ops()) {
            if let Some(held) = figures(part, above, raw.which.failed(), rated) {
                ops.push(format!("{}:{held}", quoted(op)));
            }
        }
        let mut text = format!("{{\"part\":{},\"depth\":{}", quoted(name), part.depth);
        write!(
            text,
            ",\"begin_us\":{},\"end_us\":{},\"ops\":{{{}}}}}",
            part.begin_us,
            part.end_us,
            ops.join(",")
        )
        .expect("a string takes every write");
        parts.push(text);
    }
    format!(
        "{{\"header\":{},\"parts\":[{}]}}",
        raw.header,
        parts.join(",")
    )
}

/// The record of `workload`'s ceiling run: one line that holds one JSON object with the members `kind`,
/// `volume` and `wire`.
pub fn text(workload: &Workload, volume: &Raw, wire: &Raw) -> String {
    let rated = (workload.object_bytes(), workload.saturation_s() * 1_000_000);
    format!(
        "{{\"kind\":{},\"volume\":{},\"wire\":{}}}\n",
        quoted(workload.kind()),
        file(volume, rated),
        file(wire, rated)
    )
}

#[cfg(test)]
#[path = "record_tests.rs"]
mod tests;
