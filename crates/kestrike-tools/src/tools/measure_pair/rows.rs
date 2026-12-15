//! [`lines`] computes the `MEASURE` lines of one run with the repository's nearest rank, its 95
//! percent rank interval and its line text.
//!
//! `hit-latency-p50`, `-p90` and `-p99` take the latencies of the steady hits,
//! `hit-latency-large-p99` those of the steady hits whose body is `large_object_bytes`, and
//! `fill-latency-p99` those of the acknowledged steady fills. A latency row's value stands at the
//! nearest rank of its quantile, and its `low` and `high` at the two ranks of
//! `measure::bounds::ranks`. `hit-throughput` takes the hits of the saturation phase and
//! `fill-throughput` the acknowledged fills of the load phase: the value is their body bytes over
//! the phase's span, and `low` and `high` are the least and the greatest rate among ten equal
//! parts of the span, a request counting in the part its end falls in. A row with no counting
//! sample, or with no rank on one side of the interval, gives a note and no line.

use super::run::{Run, Stage};
use crate::measure::bounds::{self, COUNT_MAX, P50, P90, P99, Quantile};
use crate::measure::judge::{Line, Unit, Verdict};
use crate::measure::workload::Workload;

/// The rows of a driver's file, in the order of its lines.
pub(super) const ROWS: &[&str] = &[
    "hit-latency-p50",
    "hit-latency-p90",
    "hit-latency-p99",
    "hit-latency-large-p99",
    "fill-latency-p99",
    "hit-throughput",
    "fill-throughput",
];

const MICROS: u128 = 1_000_000;

struct Figures {
    lines: Vec<Line>,
    notes: Vec<String>,
}

/// # Errors
///
/// A latency row that counts more samples than [`COUNT_MAX`].
pub(super) fn lines(workload: &Workload, run: &Run) -> Result<Verdict, String> {
    let steady = |fill: bool| {
        let counted = run.requests.iter().filter(|request| request.counts());
        counted.filter(move |request| request.stage == Stage::Steady && request.fill == fill)
    };
    let uncounted = run.requests.iter().filter(|request| !request.counts());
    let uncounted = uncounted.count();
    let mut figures = Figures {
        lines: Vec::new(),
        notes: vec![format!(
            "{uncounted} samples are neither a hit nor an acknowledged fill and count for no measure"
        )],
    };
    let hits = sorted(ROWS[0], steady(false).map(|hit| hit.latency_us))?;
    for (name, q) in [(ROWS[0], P50), (ROWS[1], P90), (ROWS[2], P99)] {
        figures.quantile(name, q, &hits);
    }
    let large = steady(false).filter(|hit| hit.bytes == workload.large_object_bytes());
    let large = sorted(ROWS[3], large.map(|hit| hit.latency_us))?;
    figures.quantile(ROWS[3], P99, &large);
    let fills = sorted(ROWS[4], steady(true).map(|fill| fill.latency_us))?;
    figures.quantile(ROWS[4], P99, &fills);
    figures.throughput(ROWS[5], run, Stage::Saturation);
    figures.throughput(ROWS[6], run, Stage::Load);
    Ok(Verdict::new(
        workload.kind(),
        ROWS,
        figures.lines,
        figures.notes,
    ))
}

fn sorted(name: &str, values: impl Iterator<Item = u64>) -> Result<Vec<u64>, String> {
    let mut sorted: Vec<u64> = values.collect();
    if sorted.len() as u64 > COUNT_MAX {
        let count = sorted.len();
        return Err(format!(
            "{name} counts {count} samples, above the limit of one measure"
        ));
    }
    sorted.sort_unstable();
    Ok(sorted)
}

impl Figures {
    /// `sorted` ascends and holds at most [`COUNT_MAX`] values.
    fn quantile(&mut self, name: &'static str, q: Quantile, sorted: &[u64]) {
        if sorted.is_empty() {
            self.notes.push(format!("{name}: no counting sample"));
            return;
        }
        let n = sorted.len() as u64;
        let ranks = bounds::ranks(n, q);
        let (Some(low), Some(high)) = (ranks.low(), ranks.high()) else {
            let side = match (ranks.low(), ranks.high()) {
                (None, None) => "lower or upper",
                (None, _) => "lower",
                _ => "upper",
            };
            self.notes.push(format!(
                "{name}: {n} samples give no {side} order rank at 95 percent"
            ));
            return;
        };
        let at = |rank: u64| u128::from(sorted[rank as usize - 1]);
        let value = at(q.nearest_rank(n));
        let line = Line::clamped(name, Unit::MicrosAsMillis, value, at(low), at(high));
        self.lines.push(line);
    }

    fn throughput(&mut self, name: &'static str, run: &Run, stage: Stage) {
        let counted = run.requests.iter().filter(|request| request.counts());
        let mut counted = counted.filter(|request| request.stage == stage).peekable();
        let span = run.spans.iter().find(|(held, ..)| *held == stage);
        let span = span.map(|&(_, begin_us, end_us)| (begin_us, u128::from(end_us - begin_us)));
        let (Some((begin_us, span)), Some(_)) =
            (span.filter(|(_, span)| *span > 0), counted.peek())
        else {
            let word = stage.word();
            let note = format!("{name}: phase {word} holds no counting sample or spans no time");
            self.notes.push(note);
            return;
        };
        let mut parts = [0u128; 10];
        for request in counted {
            let offset = u128::from(request.end_us - begin_us);
            let part = usize::try_from(offset * 10 / span).map_or(9, |part| part.min(9));
            parts[part] += u128::from(request.bytes);
        }
        let rates = parts.map(|bytes| bytes * MICROS * 10 / span);
        let low = rates.iter().copied().min().unwrap_or(0);
        let high = rates.iter().copied().max().unwrap_or(0);
        let value = parts.iter().sum::<u128>() * MICROS / span;
        self.lines
            .push(Line::clamped(name, Unit::Count, value, low, high));
    }
}

#[cfg(test)]
#[path = "rows_tests.rs"]
mod tests;
