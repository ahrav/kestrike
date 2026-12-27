//! [`lines`] computes the `MEASURE` lines of one run with the repository's nearest rank, its 95
//! percent rank interval and its line text.
//!
//! A latency line stands on the requests its row expects. `hit-latency-p50`, `-p90` and `-p99`
//! expect the steady GETs of a key of the population, which in the hit gate's form is every
//! GET, `hit-latency-large-p99` those of them whose body is `large_object_bytes`, and
//! `fill-latency-p99` the steady GETs of a key outside the population, each with the
//! fill directly behind it. A request of a hit row ended with another outcome where its GET is
//! no hit, and one of the fills' row where its GET ended as anything but a miss, a hit among
//! them, or where its fill is not acknowledged: the miss is the request's planned course. Where more than one in
//! a thousand of a row's expected requests ended with another outcome, the others times 1,000
//! above the expected, the row gives a note with both counts and no line; under that bound its
//! line stands on the latencies of the requests that ended as it expects, the hits' and the
//! acknowledged fills'. A latency row's value stands at the
//! nearest rank of its quantile, and its `low` and `high` at the two ranks of
//! `measure::bounds::ranks`.
//!
//! A throughput line stands on the requests its phase started, which are the phase's rows: a
//! row is intended at or behind its phase's begin and ends at or ahead of its end.
//! `hit-throughput` expects each of the saturation phase's GETs to end as a hit, which the
//! driver gives only behind its comparison of every returned byte, and `fill-throughput` each
//! of the load phase's fills to end acknowledged. The requests are counted by record size, the
//! body size of a class of the workload file, the classes of one body size together. Where a
//! record size of positive weight has no request that the phase started, or more than one in a
//! thousand of the requests of one record size ended otherwise, the others times 1,000 above
//! the started, the row gives a note with the counts by record size and no line. Under that
//! bound the figure is the body bytes of the requests that ended as the row expects over
//! the phase's span, as [`rate`] gives it, with the least and the greatest rate among ten
//! equal parts of the span beside it, a request counting in the part its end falls in. A
//! driver's file is read beside the caps of `cap`: the line's `value` is the lesser of the
//! figure and the row's cap, and its `low` and `high` the lesser of each of those two rates and
//! the cap, so no line stands above the wire's limit at the client class's sustained rate; the
//! record states the figure ahead of the cap. A row with no counting
//! sample, with no rank on one side of the interval or, for a throughput row under its bound,
//! over a phase that spans no time gives a note and no line. Through the command only the load
//! phase reaches the note of a span of no time: `schedule::held` refuses a saturation phase
//! that spans less than `saturation_s`.
//!
//! A throughput row also stands on its phase's width. A closed loop holds the workload file's
//! `concurrency` requests in flight, and a phase that ran under that width, as one whose
//! client admitted one request at a time, gives the rate of a narrower run under the kind's
//! name. The phase's mean count of requests in flight is the sum of each row's end less its
//! start, over every row of the phase, divided by the phase's span, the span its rate divides
//! by. Where that mean is under 0.95 of the `concurrency`, as [`WIDTH_HELD`] states it, the row
//! gives a note with the mean and no line; a mean at the bound gives the line. A phase that
//! breaks the bound by record size gives that bound's note alone: its mean stands in the
//! record. The steady phase's count in flight follows from its offered rate, and no latency row
//! reads it.
//!
//! A throughput row also stands on the slot time its phase's other outcomes held. The bound by
//! record size counts requests and holds no time, and the width counts a row of every outcome:
//! one request that ends otherwise can hold one of the phase's `concurrency` slots through the
//! whole span, and the phase passes both while its rate is the rate of the slots that were
//! left. A phase's slot time is the workload file's `concurrency` times its span, and a row
//! that ended otherwise than the row expects held its end less its start of it. Where those
//! rows together held more than a twentieth of the slot time, as [`OTHERS_HELD`] states it,
//! the row gives a note with both figures and no line; a phase at the bound gives the line. A
//! phase that breaks the bound by record size or stands under its width gives that bound's
//! note alone. The record states the share that those rows held of each closed phase's slot
//! time as `held_share`, rounded up to a thousandth, also where the line is withheld.
//!
//! A driver's file whose header states `debug_assertions` as `true` gives no line of either
//! kind and one note: the driver ran with debug assertions, and its lines are no lines of the
//! kind. Its verdict names no row, so a targets file adds no note of a row left out. Such a
//! file is still refused where a latency row counts more samples than the limit of
//! one measure. The hit gate's file, whose GETs all stand in one steady
//! phase, gives the four hit-latency rows alone.

use std::collections::BTreeMap;

use super::cap::Caps;
use super::run::{Form, Request, Run, Stage, thousandths, thousandths_up};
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

/// The least share of the workload file's `concurrency` that a closed phase's mean count of
/// requests in flight holds for its throughput line, as a numerator and a denominator: 0.95.
/// It is a working value of the kind's measurement.
const WIDTH_HELD: (u128, u128) = (19, 20);

// The record states a mean rounded down to a thousandth, which reads on the bound's side of the
// comparison only where the bound is a whole count of thousandths.
const _: () = assert!((WIDTH_HELD.0 * 1_000).is_multiple_of(WIDTH_HELD.1));

/// The most of a closed phase's slot time, the workload file's `concurrency` times the phase's
/// span, that the phase's rows that ended otherwise than its throughput row expects hold under
/// the row's line, as a numerator and a denominator: a twentieth, the share at which the raw
/// pair's reader passes the lost exchanges of a wire part. It is the value the kind's
/// measurement adopted for this bound.
const OTHERS_HELD: (u128, u128) = (1, 20);

// The record states the share rounded up to a thousandth, which reads on the bound's side of
// the comparison only where the bound is a whole count of thousandths.
const _: () = assert!((OTHERS_HELD.0 * 1_000).is_multiple_of(OTHERS_HELD.1));

/// The two throughput rows of a driver's file, in the order of their lines: each row's name,
/// its closed phase and the outcome it expects of each request the phase started.
const RATES: [(&str, Stage, Outcome); 2] = [
    (ROWS[5], Stage::Saturation, Outcome::Hit),
    (ROWS[6], Stage::Load, Outcome::Acked),
];

/// The one note of a driver's file whose header states `debug_assertions` as `true`.
const REHEARSAL: &str = "the driver ran with debug assertions, and its lines are no lines of \
                         the kind: the file gives no latency line and no throughput line";

struct Figures {
    lines: Vec<Line>,
    notes: Vec<String>,
}

/// What one latency row expects of a run: the count of the requests it expects, the count of
/// those that ended with another outcome, and the latencies of the ones that ended as it
/// expects, which its line stands on.
pub(super) struct Tally {
    pub(super) expected: u64,
    pub(super) others: u64,
    latencies: Vec<u64>,
}

impl Tally {
    /// The tally of a row's expected requests, each as its latency where it ended as the row
    /// expects and `None` where it ended with another outcome.
    fn of(ended: impl Iterator<Item = Option<u64>>) -> Tally {
        let mut tally = Tally {
            expected: 0,
            others: 0,
            latencies: Vec::new(),
        };
        for latency in ended {
            tally.expected += 1;
            match latency {
                Some(latency) => tally.latencies.push(latency),
                None => tally.others += 1,
            }
        }
        tally
    }

    /// Whether more than one in a thousand of the expected requests ended with another outcome.
    fn over(&self) -> bool {
        u128::from(self.others) * 1_000 > u128::from(self.expected)
    }
}

/// The tallies of the three hit quantiles' rows, of the large object's row and of the fills'
/// row, in that order. The hit gate's run holds no fill, and its fills' tally expects nothing.
pub(super) fn tallies(workload: &Workload, run: &Run) -> [Tally; 3] {
    let gets = run.requests.iter().enumerate();
    let gets = gets.filter(|(_, get)| get.stage == Stage::Steady && !get.fill);
    let hit = |get: &Request| (get.outcome == Outcome::Hit).then_some(get.latency_us);
    let held = || gets.clone().filter(|(_, get)| !get.absent);
    let large = held().filter(|(_, get)| get.bytes == workload.large_object_bytes());
    let absent = gets.clone().filter(|(_, get)| get.absent);
    let filled = |(at, get): (usize, &Request)| {
        let fill = run.requests.get(at + 1).filter(|fill| fill.fill);
        let fill = fill.filter(|_| get.outcome == Outcome::Miss);
        let acked = fill.filter(|fill| fill.outcome == Outcome::Acked);
        acked.map(|fill| fill.latency_us)
    };
    [
        Tally::of(held().map(|(_, get)| hit(get))),
        Tally::of(large.map(|(_, get)| hit(get))),
        Tally::of(absent.map(filled)),
    ]
}

/// The share of the slot time of `stage`, a closed phase that spans `span` microseconds, that
/// its rows held which ended otherwise than its throughput row expects, as the record states
/// it: a JSON number of at most three decimals rounded up, so a share above [`OTHERS_HELD`]
/// never reads at it. `None` for a phase that spans no time, which has no slot time, and for
/// a phase with no throughput row.
pub(super) fn held_share(
    workload: &Workload,
    run: &Run,
    stage: Stage,
    span: u128,
) -> Option<String> {
    let (_, _, outcome) = RATES.iter().find(|(_, phase, _)| *phase == stage)?;
    let slots = u128::from(workload.concurrency()) * span;
    thousandths_up(run.held_us(stage, *outcome), slots)
}

/// # Errors
///
/// A latency row that counts more samples than [`COUNT_MAX`], also in a driver's file whose
/// header states `debug_assertions` as `true`, which gives no line.
pub(super) fn lines(workload: &Workload, run: &Run, caps: Option<Caps>) -> Result<Verdict, String> {
    lines_within(workload, run, caps, COUNT_MAX)
}

/// The body bytes a second of the requests of `stage` that ended as `outcome`, over the phase's
/// span, rounded down: the figure of a closed phase's throughput row ahead of its cap, and for
/// the steady phase the rate of its hits that the record states. `None` for a
/// phase the run does not open and for one that spans no time.
pub(super) fn rate(run: &Run, stage: Stage, outcome: Outcome) -> Option<u128> {
    let phase = run.phases.iter().find(|phase| phase.stage == stage)?;
    let counted = run.requests.iter();
    let counted = counted.filter(|request| request.stage == stage && request.outcome == outcome);
    let bytes: u128 = counted.map(|request| u128::from(request.bytes)).sum();
    (bytes * MICROS).checked_div(u128::from(phase.end_us - phase.begin_us))
}

/// [`lines`] with `limit`, at most [`COUNT_MAX`], as the most samples a latency row counts.
fn lines_within(
    workload: &Workload,
    run: &Run,
    caps: Option<Caps>,
    limit: u64,
) -> Result<Verdict, String> {
    let [p50, p90, p99, large_p99, fill_p99, ..] = ROWS;
    let uncounted = || run.requests.iter().filter(|request| !request.counts());
    let planned = |request: &&Request| request.absent && request.outcome == Outcome::Miss;
    let refused = |request: &&Request| request.outcome == Outcome::Refused;
    let (all, planned) = (uncounted().count(), uncounted().filter(planned).count());
    let refused = uncounted().filter(refused).count();
    let failed = all - planned - refused;
    let mut figures = Figures {
        lines: Vec::new(),
        notes: vec![format!(
            "{all} samples are neither a hit nor an acknowledged fill and count for no measure: \
             {planned} planned misses, {refused} refused, {failed} failed"
        )],
    };
    let [hits, large, fills] = tallies(workload, run);
    figures.row_within(&[(p50, P50), (p90, P90), (p99, P99)], hits, limit)?;
    figures.row_within(&[(large_p99, P99)], large, limit)?;
    let rows: &'static [&'static str] = match run.form {
        Form::Gate { .. } => &ROWS[..4],
        Form::Driven {
            debug_assertions, ..
        } => {
            figures.row_within(&[(fill_p99, P99)], fills, limit)?;
            if debug_assertions {
                // A rehearsal is held to the limit of a latency row's samples above, as any
                // file is, and gives none of the figures: its one note stands alone, and its
                // verdict names no row that a targets file could leave out.
                let note = vec![REHEARSAL.to_owned()];
                return Ok(Verdict::new(workload.kind(), &[], Vec::new(), note));
            }
            let (hit, fill) = (caps.map(|caps| caps.hit), caps.map(|caps| caps.fill));
            // The caps stand in the order of `RATES`: the hits' row, then the fills'.
            for ((name, stage, outcome), cap) in RATES.into_iter().zip([hit, fill]) {
                figures.throughput(name, workload, run, (stage, outcome), cap);
            }
            &ROWS
        }
    };
    let (lines, notes) = (figures.lines, figures.notes);
    Ok(Verdict::new(workload.kind(), rows, lines, notes))
}

fn sorted(name: &str, values: impl Iterator<Item = u64>, limit: u64) -> Result<Vec<u64>, String> {
    let mut sorted: Vec<u64> = values.collect();
    if sorted.len() as u64 > limit {
        let count = sorted.len();
        return Err(format!(
            "{name} counts {count} samples, above the limit of one measure"
        ));
    }
    sorted.sort_unstable();
    Ok(sorted)
}

impl Figures {
    /// The rows `quantiles`, which share the tally `tally`: a note for each where more than one
    /// in a thousand of the expected requests ended with another outcome, and otherwise each
    /// row's line or its note over the tally's latencies. `limit`, at most [`COUNT_MAX`], is
    /// the most latencies a tally
    /// counts: a tally past it is refused ahead of the bound on other outcomes, so a row that
    /// the bound would leave out refuses the file all the same.
    ///
    /// # Errors
    ///
    /// A tally that counts more latencies than `limit`, whether or not the bound leaves
    /// its rows out.
    fn row_within(
        &mut self,
        quantiles: &[(&'static str, Quantile)],
        tally: Tally,
        limit: u64,
    ) -> Result<(), String> {
        let over = tally.over();
        let (expected, others) = (tally.expected, tally.others);
        let name = quantiles.first().map_or("", |(name, _)| name);
        let sorted = sorted(name, tally.latencies.into_iter(), limit)?;
        for (name, q) in quantiles {
            if over {
                self.notes.push(format!(
                    "{name}: {others} of the {expected} requests the row expects ended with \
                     another outcome, above one in a thousand"
                ));
            } else {
                self.quantile(name, *q, &sorted);
            }
        }
        Ok(())
    }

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

    /// The line of `name` over the requests that the phase `stage` started, where each record
    /// size of positive weight holds one or more, at most one in a thousand of each record
    /// size's ended otherwise than as `outcome`, the phase's mean count of requests in
    /// flight is at or above [`WIDTH_HELD`] of the workload file's `concurrency`, and the rows
    /// that ended otherwise held at most [`OTHERS_HELD`] of the phase's slot time; a note with
    /// the counts by record size past the first bound, a note for a phase under it that spans
    /// no time, a note with the mean for a phase under its width, and a note with the slot
    /// time the other outcomes held for a phase past the last bound. The line's `value`,
    /// `low` and `high` are each the lesser of the phase's figure and `cap`, where the row has
    /// one.
    fn throughput(
        &mut self,
        name: &'static str,
        workload: &Workload,
        run: &Run,
        (stage, outcome): (Stage, Outcome),
        cap: Option<u128>,
    ) {
        let word = stage.word();
        let started = || run.requests.iter().filter(|request| request.stage == stage);
        // For each record size: whether a class of it has weight, the requests the phase
        // started and those of them that ended otherwise.
        let mut sizes: BTreeMap<u64, (bool, u64, u64)> = BTreeMap::new();
        for (size, weight) in workload.object_bytes().iter().zip(workload.weights()) {
            sizes.entry(*size).or_default().0 |= *weight > 0;
        }
        for request in started() {
            let (_, requests, others) = sizes.entry(request.bytes).or_default();
            *requests += 1;
            *others += u64::from(request.outcome != outcome);
        }
        let over = |&(weighted, requests, others): &(bool, u64, u64)| {
            (weighted && requests == 0) || u128::from(others) * 1_000 > u128::from(requests)
        };
        if sizes.values().any(over) {
            let counts = sizes.iter();
            let counts = counts
                .map(|(size, (_, requests, others))| format!("{size}: {others} of {requests}"));
            let counts = counts.collect::<Vec<_>>().join(", ");
            self.notes.push(format!(
                "{name}: of the requests the phase {word} started, by record size, {counts} \
                 ended with another outcome, above one in a thousand of a record size or with \
                 none started of a record size of positive weight"
            ));
            return;
        }
        let counted = started().filter(|request| request.outcome == outcome);
        let span = run.phases.iter().find(|phase| phase.stage == stage);
        let span = span.map(|phase| (phase.begin_us, u128::from(phase.end_us - phase.begin_us)));
        let Some((begin_us, span)) = span.filter(|(_, span)| *span > 0) else {
            let note = format!("{name}: phase {word} spans no time");
            self.notes.push(note);
            return;
        };
        // 20 times the microseconds in flight against 19 times the concurrency times the span.
        // Both products stand in 128 bits: the microseconds in flight are under 2^97, the
        // workload reader holds the concurrency to 1,024 and the span is under 2^64.
        let (flown, width) = (run.flown_us(stage), u128::from(workload.concurrency()));
        let (share, of) = WIDTH_HELD;
        if flown * of < share * width * span {
            // Neither the span nor the bound's divisor is 0, so both numbers have a text.
            let [held, least] = [(flown, span), (share * width, of)]
                .map(|(dividend, divisor)| thousandths(dividend, divisor).unwrap_or_default());
            self.notes.push(format!(
                "{name}: phase {word} held a mean of {held} requests in flight, under the \
                 {least} that the workload file's concurrency of {width} asks"
            ));
            return;
        }
        // The microseconds in flight of the rows that ended otherwise against a twentieth of
        // the phase's slot time. Both products stand in 128 bits, as the width's do.
        let held = run.held_us(stage, outcome);
        let (share, of) = OTHERS_HELD;
        if held * of > share * width * span {
            let allowed = share * width * span / of;
            self.notes.push(format!(
                "{name}: the requests of phase {word} that ended with another outcome held \
                 {held} microseconds in flight, above the {allowed} that a twentieth of the \
                 phase's slot time, its span times the workload file's concurrency of {width}, \
                 allows"
            ));
            return;
        }
        let mut parts = [0u128; 10];
        for request in counted {
            let offset = u128::from(request.end_us - begin_us);
            let part = usize::try_from(offset * 10 / span).map_or(9, |part| part.min(9));
            parts[part] += u128::from(request.bytes);
        }
        let rates = parts.map(|bytes| bytes * MICROS * 10 / span);
        let low = rates.iter().copied().min().unwrap_or(0);
        let high = rates.iter().copied().max().unwrap_or(0);
        // The span is above 0, so the phase has a rate. Each figure of the line is the lesser
        // of the phase's own and the cap.
        let value = rate(run, stage, outcome).unwrap_or(0);
        let [value, low, high] =
            [value, low, high].map(|figure| cap.map_or(figure, |cap| figure.min(cap)));
        self.lines
            .push(Line::clamped(name, Unit::Count, value, low, high));
    }
}

#[cfg(test)]
#[path = "rows_tests.rs"]
mod tests;
