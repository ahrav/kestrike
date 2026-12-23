//! [`observed`] reads how each steady hit of a driver's file arrived and how long each steady
//! fill stood behind its miss, as the lines the command prints on standard error behind its
//! notes. The reading is an observation of the file: it enters no target, no noise reading and
//! no row's computation, and no line, note or record member reads it.
//!
//! The steady rows are walked in the order of their starts, rows of one start in the file's
//! order. A row holds the volume from its start to its end where it is a GET that hit or a
//! fill that was acknowledged or ended in an error; a GET that missed, was refused or failed
//! and a fill that was refused are taken to hold nothing. A row arrives beside a request in
//! flight where it starts at or ahead of the greatest end among the holding rows ahead of it,
//! behind a short gap where it starts less than [`IDLE_US`] microseconds behind that end, idle
//! from that gap on, and first where no holding row stands ahead of it, so its predecessor is
//! unknown. Beside is read from requests and not from commands: a hit of several commands
//! counts as holding between two of them, and the print says so.
//!
//! For each body size among the hits, in ascending order, one line gives the count of each
//! form; the idle share of the arrivals whose form is known, rounded down to a thousandth, or
//! the words that none is known; the median of end less start for each form; and the median,
//! the 99th percentile and the greatest of the hits' starts less their intended sends. For
//! each body size among the steady fills, each of which stands directly behind its miss in a
//! file the schedule took, one line gives their count and the median, the 99th percentile
//! and the greatest of a fill's first attempt less its miss's end, an interval that includes
//! the work ahead of the offer and does not isolate the copy. A median and a 99th percentile
//! are the nearest ranks of `measure::bounds`. A run of the hit gate's form and a driver's run
//! built with debug assertions, whose figures are none of the kind, give no line.

use std::collections::BTreeMap;

use super::run::{Form, Request, Run, Stage, thousandths};
use crate::measure::bounds::{P50, P99, Quantile};
use crate::measure::samples::Outcome;

/// The least gap, in microseconds, with no request in flight behind which an arrival is idle.
const IDLE_US: u64 = 250;

// The words of the forms state the gap.
const _: () = assert!(IDLE_US == 250);

/// The four forms of an arrival, in the order of a line's counts, each with its count's words
/// and its median's.
const FORMS: [(&str, &str); 4] = [
    ("arrived beside a request in flight", "beside"),
    (
        "behind a gap shorter than 250 microseconds with none in flight",
        "short gap",
    ),
    (
        "idle behind 250 microseconds or more with none in flight",
        "idle",
    ),
    ("first or with an unknown predecessor", "first or unknown"),
];

const BESIDE: &str = "beside is read from requests and not from commands: a hit, or a fill that \
                      was acknowledged or failed, is taken to hold the volume from its start to \
                      its end, so a large hit counts as holding between two of its commands. The \
                      reading is an observation: it enters no target, no noise reading and no \
                      row's computation.";

const COPY: &str = "the first attempt of a steady fill less its miss's end includes the work \
                    ahead of the offer and does not isolate the copy; it is an observation and \
                    no member of a target.";

/// The value of `sorted`, which ascends, at the nearest rank of `q`, and `none` for no value.
fn ranked(sorted: &[u64], q: Quantile) -> String {
    let rank = q.nearest_rank(sorted.len() as u64) as usize;
    let value = rank.checked_sub(1).and_then(|at| sorted.get(at));
    value.map_or("none".to_owned(), u64::to_string)
}

/// The median, the 99th percentile and the greatest of `values`, which holds one or more.
fn spread(values: &mut [u64]) -> String {
    values.sort_unstable();
    let (median, high) = (ranked(values, P50), ranked(values, P99));
    let greatest = values.last().copied().unwrap_or_default();
    format!("median {median}, 99th percentile {high}, greatest {greatest}")
}

/// The lines of the reading of `run`, in the module's order, each without the tool's name.
pub(super) fn observed(run: &Run) -> Vec<String> {
    let driven = matches!(
        run.form,
        Form::Driven {
            debug_assertions: false,
            ..
        }
    );
    if !driven {
        return Vec::new();
    }
    let steady = || run.requests.iter().filter(|row| row.stage == Stage::Steady);
    let mut order: Vec<&Request> = steady().collect();
    order.sort_by_key(|row| row.start_us);
    // For each body size, the hits' ends less their starts by form and their lags.
    let mut hits: BTreeMap<u64, ([Vec<u64>; 4], Vec<u64>)> = BTreeMap::new();
    let mut held: Option<u64> = None;
    for row in order {
        let form = match held {
            None => 3,
            Some(held) if row.start_us <= held => 0,
            Some(held) if row.start_us - held < IDLE_US => 1,
            Some(_) => 2,
        };
        let flown = row.end_us - row.start_us;
        if !row.fill && row.outcome == Outcome::Hit {
            let (forms, lags) = hits.entry(row.bytes).or_default();
            forms[form].push(flown);
            // The end less the intended send, less the end less the start.
            lags.push(row.latency_us - flown);
        }
        let holds = match row.fill {
            false => row.outcome == Outcome::Hit,
            true => matches!(row.outcome, Outcome::Acked | Outcome::Error),
        };
        if holds {
            held = Some(held.map_or(row.end_us, |held| held.max(row.end_us)));
        }
    }
    let mut lines = Vec::new();
    for (size, (mut forms, mut lags)) in hits {
        let counts = FORMS.iter().zip(&forms);
        let counts: Vec<String> = counts
            .map(|((words, _), flown)| format!("{} {words}", flown.len()))
            .collect();
        let known = forms[..3].iter().map(Vec::len).sum::<usize>() as u128;
        let share = match thousandths(forms[2].len() as u128, known) {
            Some(share) => {
                format!("idle share {share} of the {known} arrivals whose form is known")
            }
            None => "no arrival's form is known, so no idle share is given".to_owned(),
        };
        let medians = FORMS.iter().zip(&mut forms).map(|((_, word), flown)| {
            flown.sort_unstable();
            format!("{word} {}", ranked(flown, P50))
        });
        let medians: Vec<String> = medians.collect();
        lines.push(format!(
            "steady hits of {size} bytes: {}; {share}; median of end less start in \
             microseconds: {}; lag of a start behind its intended time in microseconds: {}",
            counts.join(", "),
            medians.join(", "),
            spread(&mut lags)
        ));
    }
    if !lines.is_empty() {
        lines.push(BESIDE.to_owned());
    }
    // For each body size, each fill's first attempt less the end of the miss ahead of it.
    let mut fills: BTreeMap<u64, Vec<u64>> = BTreeMap::new();
    let mut miss: Option<&Request> = None;
    for row in steady() {
        if let (true, Some(miss)) = (row.fill, miss) {
            let attempted_us = row.end_us - row.latency_us + row.lag_us;
            let waited = attempted_us.saturating_sub(miss.end_us);
            fills.entry(row.bytes).or_default().push(waited);
        }
        miss = Some(row);
    }
    let copied = !fills.is_empty();
    for (size, mut waited) in fills {
        lines.push(format!(
            "steady fills of {size} bytes behind a miss: {}; first attempt less the miss's end \
             in microseconds: {}",
            waited.len(),
            spread(&mut waited)
        ));
    }
    lines.extend(copied.then(|| COPY.to_owned()));
    lines
}

#[cfg(test)]
#[path = "arrivals_tests.rs"]
mod tests;
