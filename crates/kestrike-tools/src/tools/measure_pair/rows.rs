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
//! sample, with no rank on one side of the interval or over a phase that spans no time gives a
//! note and no line. The hit gate's file, whose GETs all stand in one steady phase, gives the
//! four hit-latency rows alone.

use super::run::{Form, Run, Stage};
use crate::measure::bounds::{self, COUNT_MAX, P50, P90, P99, Quantile};
use crate::measure::judge::{Line, Unit, Verdict};
use crate::measure::samples::Outcome;
use crate::measure::workload::Workload;

/// The rows of a driver's file, in the order of its lines; the hit gate's file gives the first
/// four.
pub(super) static ROWS: [&str; 7] = [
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
    let [p50, p90, p99, large_p99, fill_p99, hit_rate, fill_rate] = ROWS;
    let steady = |outcome: Outcome| {
        let steady = run.requests.iter();
        let steady = steady.filter(|request| request.stage == Stage::Steady);
        steady.filter(move |request| request.outcome == outcome)
    };
    let uncounted = run.requests.iter().filter(|request| !request.counts());
    let uncounted = uncounted.count();
    let mut figures = Figures {
        lines: Vec::new(),
        notes: vec![format!(
            "{uncounted} samples are neither a hit nor an acknowledged fill and count for no measure"
        )],
    };
    let hits = sorted(p50, steady(Outcome::Hit).map(|hit| hit.latency_us))?;
    for (name, q) in [(p50, P50), (p90, P90), (p99, P99)] {
        figures.quantile(name, q, &hits);
    }
    let large = steady(Outcome::Hit).filter(|hit| hit.bytes == workload.large_object_bytes());
    let large = sorted(large_p99, large.map(|hit| hit.latency_us))?;
    figures.quantile(large_p99, P99, &large);
    let rows: &'static [&'static str] = match run.form {
        Form::Gate { .. } => &ROWS[..4],
        Form::Driven => {
            let fills = sorted(fill_p99, steady(Outcome::Acked).map(|fill| fill.latency_us))?;
            figures.quantile(fill_p99, P99, &fills);
            figures.throughput(hit_rate, run, Stage::Saturation, Outcome::Hit);
            figures.throughput(fill_rate, run, Stage::Load, Outcome::Acked);
            &ROWS
        }
    };
    let (lines, notes) = (figures.lines, figures.notes);
    Ok(Verdict::new(workload.kind(), rows, lines, notes))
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

    /// The line of `name` over the requests of `stage` that ended as `outcome`.
    fn throughput(&mut self, name: &'static str, run: &Run, stage: Stage, outcome: Outcome) {
        let counted = run.requests.iter();
        let counted = counted.filter(|request| request.stage == stage);
        let mut counted = counted
            .filter(|request| request.outcome == outcome)
            .peekable();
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
