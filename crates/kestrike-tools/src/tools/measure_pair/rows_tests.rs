//! The nearest-rank property of the latency lines, with its control, the throughput lines with
//! their bound by record size and their phase's width, and each line against the line the first
//! form's judge gives the
//! same rows.

use std::collections::BTreeMap;

use super::super::fixtures::{
    Desk, SEED, WORKLOAD, admitted, counted, driver, driver_for, earlier, errored, gate, held,
    latencies, member, noted, number, recorded, rows, stamp, text, uncounted, with, workload,
};
use super::super::run::{Form, Phase, Polled, Request, Run, Stage};
use super::super::{driven, record};
use super::{Figures, REHEARSAL, ROWS, Tally, lines_within};
use crate::json;
use crate::measure::bounds::{self, P50, P90, P99, Quantile};
use crate::measure::judge::{self, Line, Unit, Verdict};
use crate::measure::samples::{Outcome, Samples};
use crate::measure::workload::Workload;

/// A latency row: its name, its quantile, the quantile's fraction and its ascending samples.
type Figure<'s> = (&'static str, Quantile, (u64, u64), &'s [u64]);

/// The five latency rows of a driver's file by the role the tape gives each request: the hits
/// among the steady GETs of a key of the population, those of the large object, and the
/// acknowledged fills directly behind a miss of a key outside the population.
fn samples(lines: &[String]) -> [Vec<u64>; 3] {
    let steady = &lines[rows(lines, "steady")];
    let population = workload().population_objects();
    let held = steady.iter().filter(|line| number(line, 4) < population);
    let held: Vec<String> = held
        .filter(|line| line.contains("\"get\""))
        .cloned()
        .collect();
    let filled = steady
        .windows(2)
        .filter(|pair| number(&pair[0], 4) >= population && pair[0].contains("\"miss\""));
    let filled: Vec<String> = filled.map(|pair| pair[1].clone()).collect();
    [
        latencies(&held, 2, "\"hit\""),
        latencies(&held, 2, ",241011,\"hit\""),
        latencies(&filled, 2, "\"acked\""),
    ]
}

/// The place of the steady GET of `lines` that ended as `outcome` with the least latency, among
/// the GETs of another object than the large one.
fn quickest(lines: &[String], outcome: &str) -> usize {
    let ended = rows(lines, "steady")
        .filter(|at| lines[*at].contains(outcome) && !lines[*at].contains(",241011,"));
    let quickest = ended.min_by_key(|at| number(&lines[*at], 2) - number(&lines[*at], 0));
    quickest.expect("a GET of the outcome")
}

fn latency_rows(samples: &[Vec<u64>; 3]) -> [Figure<'_>; 5] {
    [
        ("hit-latency-p50", P50, (1, 2), &samples[0]),
        ("hit-latency-p90", P90, (9, 10), &samples[0]),
        ("hit-latency-p99", P99, (99, 100), &samples[0]),
        ("hit-latency-large-p99", P99, (99, 100), &samples[1]),
        ("fill-latency-p99", P99, (99, 100), &samples[2]),
    ]
}

/// Fails unless the line of each row in `out` holds as its value the sample at rank
/// `ceil(q * n)`, counted from 1, and as `low` and `high` the samples at the two ranks of
/// `bounds::ranks`.
fn nearest_rank_held(out: &str, figures: &[Figure<'_>]) {
    let ms = |micros: u64| format!("{}.{:03}", micros / 1000, micros % 1000);
    for (name, q, (a, b), sorted) in figures {
        let n = sorted.len() as u64;
        let at = |rank: u64| ms(sorted[rank as usize - 1]);
        let ranks = bounds::ranks(n, *q);
        let (low, high) = (
            ranks.low().expect("a low rank"),
            ranks.high().expect("a high rank"),
        );
        let head = format!("MEASURE {{\"target\": \"io2-served.{name}\", ");
        let line = out.lines().find(|line| line.starts_with(&head));
        let line = line.expect("the row's line");
        let nearest = n * a / b + u64::from(!(n * a).is_multiple_of(*b));
        let value = format!("\"value\": {}, ", at(nearest));
        assert!(
            line.contains(&value),
            "{name} stands at another rank than the nearest: {line}"
        );
        // The bounds close the line's object, or stand ahead of the members the line carries.
        let bounds = format!("\"low\": {}, \"high\": {}", at(low), at(high));
        let behind = line.split_once(&bounds).map(|(_, behind)| behind);
        let closed = behind.is_some_and(|tail| tail == "}" || tail.starts_with(", \"members\": "));
        assert!(closed, "{name} holds other bounds: {line}");
    }
}

/// On each fixture's latencies, each latency line's value is the sample at the nearest rank and
/// its bounds the samples at the two ranks of the 95 percent interval: on the driver fixture's
/// 2,401 steady hits, where no `q * n` is whole, with one hit of another object than the large
/// one ended as an error, where 2,400 hits make each `q * n` a whole rank and one request in
/// 2,401 stands under the bound on other outcomes, and on the four hit rows of the hit gate's
/// fixture.
#[test]
fn each_latency_line_stands_at_the_nearest_rank_between_the_interval_s_ranks() {
    let base = driver();
    let small =
        |at: &usize| base[*at].contains("\"hit\"") && !base[*at].contains(",241011,\"hit\"");
    let small = rows(&base, "steady").find(small);
    let whole = errored(
        &base,
        small.expect("a hit of another object than the large one"),
    );
    assert_eq!(samples(&base)[0].len(), 2_401);
    assert_eq!(samples(&whole)[0].len(), 2_400);
    for driver in [base, whole] {
        let ended = Desk::new().lines(&driver, &[]);
        assert_eq!(ended.code, 0, "{:?}", ended.err);
        nearest_rank_held(&ended.out, &latency_rows(&samples(&driver)));
    }
    let gate = gate();
    let ended = Desk::new().lines(&gate, &[]);
    assert_eq!(ended.code, 0, "{:?}", ended.err);
    let hits = |mark: &str| latencies(&gate[1..], 3, mark);
    let hits = [hits("\"hit\""), hits(",2,\"hit\""), Vec::new()];
    nearest_rank_held(&ended.out, &latency_rows(&hits)[..4]);
}

/// A latency line stands on the requests its row expects by the tape's role, whatever ended
/// as the row's outcome elsewhere. A GET of a key of the population that missed and was filled
/// again, the quickest of the fixture's hits with a fill acknowledged a microsecond behind it,
/// is a request of the hit rows that ended otherwise, and its fill is no sample of the fills'
/// row, whose 799 fills it would lead. A GET of a key outside the population that ended as a
/// hit, the quickest of the fixture's misses, is no sample of the hit rows, whose median it
/// would move.
#[test]
fn each_latency_line_stands_on_the_requests_of_its_row_by_the_tape_s_role() {
    let base = driver();
    let last = base.len() - 1;
    let hit = quickest(&base, "\"hit\"");
    let compared = number(&base[hit], 7);
    let ended = number(&base[hit], 2);
    let mut refilled = base.clone();
    refilled[hit] = with(&with(&base[hit], 6, "\"miss\""), 7, "null");
    let stamps = [(1, ended), (2, ended + 1), (8, ended)].into_iter();
    let fill = stamps.fold(
        with(&refilled[hit], 3, "\"fill\""),
        |row, (place, stamp)| with(&row, place, stamp),
    );
    refilled.insert(hit + 1, with(&fill, 6, "\"acked\""));
    let closing = counted(&refilled[last + 1], "hits", |hits| hits - 1);
    let closing = counted(&closing, "compared_bytes", |bytes| bytes - compared);
    let closing = counted(&closing, "fills", |fills| fills + 1);
    refilled[last + 1] = counted(&closing, "read_back", |read| read + 1);
    let refilled = admitted(&refilled);
    let desk = Desk::new();
    let (ended, record) = recorded(&desk, &refilled, "refilled.json");
    let rows = samples(&refilled);
    assert_eq!((rows[0].len(), rows[2].len()), (2_400, 799));
    nearest_rank_held(&ended.out, &latency_rows(&rows));
    // The record's table by object size holds the fills of the fills' row and not the refill:
    // of the refilled object's size, the acknowledged fills of a key outside the population.
    let (size, population) = (number(&base[hit], 5), workload().population_objects());
    let steady = &refilled[super::super::fixtures::rows(&refilled, "steady")];
    let outside = steady.iter().filter(|line| {
        let sized = line.contains("\"acked\"") && number(line, 5) == size;
        sized && number(line, 4) >= population
    });
    let stated = held(&record, &["sizes", &size.to_string(), "fills", "count"]);
    assert_eq!(stated, outside.count().to_string());
    // For the refilled object's size, the record counts steady hits on population keys and
    // acknowledged fills on keys outside the population.
    let inside = steady.iter().filter(|line| {
        let sized = line.contains("\"hit\"") && number(line, 5) == size;
        sized && number(line, 4) < population
    });
    let stated = held(&record, &["sizes", &size.to_string(), "hits", "count"]);
    assert_eq!(stated, inside.count().to_string());

    let miss = quickest(&base, "\"miss\"");
    let body = number(&base[miss], 5);
    let class = workload()
        .object_bytes()
        .iter()
        .position(|size| *size == body);
    let compared = body + workload().metadata_bytes()[class.expect("a class")];
    let mut found = base.clone();
    found[miss] = with(&with(&base[miss], 6, "\"hit\""), 7, compared);
    found.remove(miss + 1);
    let closing = counted(&found[last - 1], "hits", |hits| hits + 1);
    let closing = counted(&closing, "compared_bytes", |bytes| bytes + compared);
    let closing = counted(&closing, "fills", |fills| fills - 1);
    found[last - 1] = counted(&closing, "read_back", |read| read - 1);
    let found = admitted(&found);
    let ended = Desk::new().lines(&found, &[]);
    assert_eq!(ended.code, 0, "{:?}", ended.err);
    let rows = samples(&found);
    assert_eq!(rows[0].len(), 2_401);
    nearest_rank_held(&ended.out, &latency_rows(&rows)[..4]);
}

/// A tally that counts more latencies than the limit of one measure refuses the file, whether
/// or not the bound on other outcomes would leave its rows out. With five latencies beside
/// seven requests that ended otherwise, of the twelve the rows expect, a limit of four gives
/// the refusal by the count and no note, and a limit of five the two rows' notes and no
/// refusal. The three counts differ, so a limit held to the requests that ended otherwise or
/// to the requests the rows expect refuses the tally under the limit of five.
#[test]
fn a_tally_past_the_sample_limit_is_refused_where_the_bound_would_leave_its_rows_out() {
    let tally = || Tally {
        expected: 12,
        others: 7,
        latencies: vec![7; 5],
    };
    let rows = [("hit-latency-p50", P50), ("hit-latency-p90", P90)];
    let mut figures = Figures {
        lines: Vec::new(),
        notes: Vec::new(),
    };
    let refusal = "hit-latency-p50 counts 5 samples, above the limit of one measure";
    assert_eq!(
        figures.row_within(&rows, tally(), 4),
        Err(refusal.to_owned())
    );
    assert!(figures.lines.is_empty() && figures.notes.is_empty());
    assert_eq!(figures.row_within(&rows, tally(), 5), Ok(()));
    assert!(figures.lines.is_empty(), "the bound leaves both rows out");
    let noted = |row: &str| {
        format!(
            "{row}: 7 of the 12 requests the row expects ended with another outcome, above one in a thousand"
        )
    };
    assert_eq!(
        figures.notes,
        [noted("hit-latency-p50"), noted("hit-latency-p90")]
    );
}

/// For a 95 percent interval, each side qualifies for an order rank when its binomial tail is
/// at most 1/40. Over 5 samples each tail of the median is 1/32, so its note names both
/// sides. The lower tail of the 90th percentile is 1/100,000 and its upper tail
/// 59,049/100,000, so its note names the upper side.
#[test]
fn five_samples_give_the_median_no_rank_and_the_90th_percentile_no_upper_rank() {
    let tally = Tally {
        expected: 5,
        others: 0,
        latencies: vec![30, 10, 50, 20, 40],
    };
    let rows = [("hit-latency-p50", P50), ("hit-latency-p90", P90)];
    let mut figures = Figures {
        lines: Vec::new(),
        notes: Vec::new(),
    };
    assert_eq!(figures.row_within(&rows, tally, 5), Ok(()));
    assert!(figures.lines.is_empty(), "neither row holds both ranks");
    assert_eq!(
        figures.notes,
        [
            "hit-latency-p50: 5 samples give no lower or upper order rank at 95 percent",
            "hit-latency-p90: 5 samples give no upper order rank at 95 percent",
        ]
    );
}

/// A rehearsal is held to the limit of a latency row's samples as any file is, though it gives
/// no figure. A driver's run of six steady hits whose header states `debug_assertions` as
/// `true` is refused under a limit of five samples, by its first row's name, and at a limit of
/// six it gives its one note and no line, where the same hits under `false` print a line. A
/// rehearsal of four hits and five fills behind their misses is refused under a limit of four
/// by the fills' row, the last of the three tallies.
#[test]
fn a_rehearsal_past_the_sample_limit_is_refused_and_at_the_limit_gives_its_one_note() {
    let row = |at: u64, fill: bool, outcome: Outcome| Request {
        stage: Stage::Steady,
        fill,
        absent: outcome != Outcome::Hit,
        outcome,
        owner: Some(0),
        bytes: 8192,
        latency_us: 100 + at,
        lag_us: 0,
        start_us: 1_000 * at,
        end_us: 1_000 * at + 100 + at,
    };
    let driven = |debug_assertions: bool, requests: Vec<Request>| Run {
        form: Form::Driven {
            name: String::new(),
            debug_assertions,
            caller: None,
            pages: Box::new([None, None]),
        },
        seed: SEED,
        zero_unix_us: 0,
        members: Vec::new(),
        mark: None,
        phases: [
            (Stage::Load, 0, 0),
            (Stage::Steady, 0, 100_000),
            (Stage::Saturation, 100_000, 100_000),
        ]
        .map(|(stage, begin_us, end_us)| Phase {
            stage,
            begin_us,
            end_us,
            in_flight: 1,
            counters: None,
            poll: Polled::default(),
        })
        .to_vec(),
        requests,
    };
    let hits = |count: u64| -> Vec<Request> {
        let hits = (0..count).map(|at| row(at, false, Outcome::Hit));
        hits.collect()
    };
    let refused = |row: &str, count: u64| {
        Err(format!(
            "{row} counts {count} samples, above the limit of one measure"
        ))
    };
    let run = driven(true, hits(6));
    assert_eq!(
        lines_within(&workload(), &run, None, 5),
        refused("hit-latency-p50", 6)
    );
    let verdict = lines_within(&workload(), &run, None, 6).expect("a rehearsal at the limit");
    assert!(verdict.lines().is_empty(), "{}", verdict.text());
    assert_eq!(verdict.notes(), [REHEARSAL.to_owned()]);
    let other = lines_within(&workload(), &driven(false, hits(6)), None, 6).expect("six hits");
    assert!(other.text().contains("hit-latency-p50"), "{}", other.text());

    let mut filled = hits(4);
    for at in (4..14).step_by(2) {
        filled.push(row(at, false, Outcome::Miss));
        filled.push(row(at + 1, true, Outcome::Acked));
    }
    let run = driven(true, filled);
    assert_eq!(
        lines_within(&workload(), &run, None, 4),
        refused("fill-latency-p99", 5)
    );
}

/// The planted mutation: the nearest rank's ceiling division replaced by a floor division. The
/// fixture's 2,401 steady hits, no two of one latency, put p50 at rank 1,201, and the floor gives
/// rank 1,200, so the value assertion of [`nearest_rank_held`] fails on the planted lines. The
/// control first requires, as its premise, that the judgment's own lines over that fixture hold
/// that assertion, so a judgment that itself stands at the floor rank fails the control by the
/// premise's words and not by the planted lines.
#[test]
#[should_panic(expected = "hit-latency-p50 stands at another rank than the nearest")]
fn negative_control_a_floor_rank_stands_at_another_value() {
    let samples = samples(&driver());
    let n = samples[0].len() as u64;
    assert_eq!((n / 2, n.div_ceil(2)), (1_200, 1_201), "of {n} hits");
    let figures = latency_rows(&samples);
    let judged = Desk::new().lines(&driver(), &[]);
    let held = std::panic::AssertUnwindSafe(|| nearest_rank_held(&judged.out, &figures));
    assert!(
        judged.code == 0 && std::panic::catch_unwind(held).is_ok(),
        "premise: the judgment's own lines stand at the rank the control plants away from"
    );
    let lines = figures.map(|(name, q, (a, b), sorted)| {
        let n = sorted.len() as u64;
        let at = |rank: Option<u64>| u128::from(sorted[rank.expect("a rank") as usize - 1]);
        let ranks = bounds::ranks(n, q);
        let value = at(Some((n * a / b).max(1)));
        Line::clamped(
            name,
            Unit::MicrosAsMillis,
            value,
            at(ranks.low()),
            at(ranks.high()),
        )
    });
    let planted = Verdict::new("io2-served", &[], lines.to_vec(), Vec::new());
    nearest_rank_held(&planted.text(), &figures);
}

/// `lines` with a saturation phase of `count` hits in place of the fixture's: row `j` is the
/// fixture's row `j % 64` again, the tape's section from its start again where it ends,
/// started `spans(j).0` microseconds behind the phase's begin and ended `spans(j).1` behind it.
/// The closing line holds the counts of the rows, and each row its `order` and `in_flight` as
/// [`admitted`] numbers the file.
fn resaturated(lines: &[String], count: usize, spans: impl Fn(u64) -> (u64, u64)) -> Vec<String> {
    let place = rows(lines, "saturation");
    let cycle = workload().population_objects() as usize;
    // The phase's begin, the stamp of its opening line.
    let begin = stamp(&lines[place.start - 1]);
    let compared = |rows: &[String]| rows.iter().map(|line| number(line, 7)).sum::<u64>();
    let made: Vec<String> = (0..count)
        .map(|j| {
            let (start, end) = spans(j as u64);
            let (start, end) = (begin + start, begin + end);
            let stamps = [(0, start), (1, start), (8, start), (2, end)].into_iter();
            let row = lines[place.start + j % cycle].clone();
            stamps.fold(row, |row, (at, stamp)| with(&row, at, stamp))
        })
        .collect();
    let (old, new) = (compared(&lines[place.clone()]), compared(&made));
    let mut turned = lines[..place.start].to_vec();
    turned.extend(made);
    turned.extend_from_slice(&lines[place.end..]);
    let last = turned.len() - 1;
    let hits = |hits: u64| hits - place.len() as u64 + count as u64;
    let closing = counted(&turned[last], "hits", hits);
    turned[last] = counted(&closing, "compared_bytes", |bytes| bytes - old + new);
    admitted(&turned)
}

/// [`resaturated`] with the rows at equal gaps, each lasting four gaps, so each starts where
/// the fourth ahead of it ends and four are in flight: the phase holds the workload's
/// concurrency by its mean for every `count` of 60 or more. A gap is one second over
/// `count + 3`, and each stamp is its count of gaps rounded down by itself, so the last row
/// ends at the end of the fixture's phase of one second and no rounding adds up.
fn saturated(lines: &[String], count: usize) -> Vec<String> {
    let at = |gaps: u64| gaps * 1_000_000 / (count as u64 + 3);
    resaturated(lines, count, |j| (at(j), at(j + 4)))
}

/// Whether `out` holds `line` as one of its lines.
fn printed(out: &str, line: &str) -> bool {
    out.lines().any(|found| found == line)
}

/// A throughput row stands on its phase's width: the phase's mean count of requests in flight,
/// the sum of each row's end less its start over the phase's span, against 0.95 of the
/// workload's concurrency of 4, a mean of 3.8.
///
/// A serial saturation, 125 GETs of 8,000 microseconds that follow each other through the
/// phase's one second, holds a mean of 1: `hit-throughput` gives its note with the mean and no
/// line, the six other lines stand, and the record states the mean 1 beside the least count in
/// flight, 1, and the most, 2, since each GET starts at the stamp at which the one before it
/// ends. The rows hold every record size and each ended as a hit, so the bound by record size
/// passes the phase and its width alone withholds the line. The mean counts a row of every
/// outcome: with one of the 125 GETs ended in an error the record still states 1. That file
/// breaks the bound by record size as well, one GET of its size ended otherwise among fewer
/// than a thousand, and the row gives that bound's note alone, with none for its width. A row
/// counts in flight from its start to its end and not by its latency. The reader takes no row
/// of a closed phase that is intended ahead of its start, so the two part in no file it
/// reads: in the run of the serial file with each GET's latency counted from the phase's
/// begin, where those latencies over the span would be a mean of 63, the note and the record
/// still state 1.
///
/// A saturation of 95 turns of four GETs of 10,000 microseconds holds 3,800,000 microseconds
/// in flight over the second, a mean at the bound: its line stands. With one GET ended a
/// microsecond sooner the mean stands under the bound, and the row gives its note. A mean is
/// written to its thousandths with each zero among them: 305 such GETs hold 3,050,000
/// microseconds in flight, and the note and the record state 3.05.
///
/// The load is held the same way. The fixture's fills hold 2,680 microseconds in flight; closed
/// at 1,000 microseconds in place of its last fill's end, the phase holds a mean of 2.68, and
/// `fill-throughput` gives its note where `hit-throughput` stands.
///
/// A phase can hold its width and end no request in a tenth of its span. Sixteen turns of four
/// GETs, fifteen of 50,000 microseconds and the last through the 250,000 that are left, hold a
/// mean of 4 and end no GET in the ninth tenth: the line stands with a `low` of 0.
///
/// The mean stands over the phase's whole span, its drain included. A hundred turns of four
/// GETs of 10,000 microseconds hold four in flight through the second in which the loop
/// admits; with one GET of the last turn ended 300,000 microseconds behind the others the
/// phase closes there, and its 4,300,000 microseconds in flight over 1,300,000 are a mean of
/// 3.307: the row gives its note, where a mean over the admitting second alone would read 4.
///
/// The span opens at the phase's opening, whenever its first request starts. A saturation that
/// stands empty for the 100,000 microseconds behind its opening and then holds 90 turns of
/// four GETs of 10,000 microseconds holds 3,600,000 microseconds in flight over the second, a
/// mean of 3.6: the row gives its note and the record states 3.6, where a mean over the span
/// from the first admission would read 4.
///
/// The bound follows the workload file's concurrency. Under a workload of concurrency 5 the
/// fixture's rows, whose phases hold means of 3.88 and 4, stand under 4.75, and both
/// throughput rows give their notes.
#[test]
fn a_throughput_row_gives_a_note_under_its_phase_s_width_and_its_line_at_the_bound() {
    let desk = Desk::new();
    let base = driver();
    let (hits, fills) = (
        ("hit-throughput", "saturation"),
        ("fill-throughput", "load"),
    );
    let under_of = |(row, phase): (&str, &str), mean: &str| {
        format!(
            "measure-pair: {row}: phase {phase} held a mean of {mean} requests in flight, under \
             the 3.8 that the workload file's concurrency of 4 asks"
        )
    };
    let under = |mean: &str| under_of(hits, mean);

    let serial = resaturated(&base, 125, |j| (j * 8_000, (j + 1) * 8_000));
    let (ended, record) = recorded(&desk, &serial, "serial.json");
    assert_eq!(noted(&ended), [uncounted(&serial), under("1.0")]);
    assert!(!ended.out.contains(hits.0), "{}", ended.out);
    assert_eq!(ended.out.lines().count(), ROWS.len() - 1, "{}", ended.out);
    let line = rate_line(&serial, fills.0, fills.1);
    assert!(printed(&ended.out, &line), "{line}\n{}", ended.out);
    for (name, expected) in [
        ("in_flight_mean", "1.0"),
        ("in_flight", "1"),
        ("in_flight_most", "2"),
    ] {
        assert_eq!(held(&record, &[name, hits.1]), expected, "{name}");
    }
    let failed = errored(&serial, rows(&serial, hits.1).start + 5);
    let (ended, record) = recorded(&desk, &failed, "failed.json");
    assert_eq!(held(&record, &["in_flight_mean", hits.1]), "1.0");
    let by_size = left_out(&failed, hits.0, hits.1, "\"hit\"");
    assert_eq!(noted(&ended), [uncounted(&failed), by_size]);
    let read = driven::read(text(&serial).as_bytes()).expect("the serial file reads");
    let mut early = read.run(workload().population_objects());
    let begin = early.phases[2].begin_us;
    let gets = early.requests.iter_mut();
    for get in gets.filter(|get| get.stage == Stage::Saturation) {
        get.latency_us = get.end_us - begin;
    }
    let verdict =
        lines_within(&workload(), &early, None, bounds::COUNT_MAX).expect("the run's lines");
    let bare = |note: String| note.trim_start_matches("measure-pair: ").to_owned();
    let notes = [bare(uncounted(&serial)), bare(under("1.0"))];
    assert_eq!(verdict.notes(), notes);
    assert!(!verdict.text().contains(hits.0), "{}", verdict.text());
    let record = record::text(&workload(), &early, "", None, None);
    let record = json::parse(&record).expect("the record is JSON");
    assert_eq!(held(&record, &["in_flight_mean", hits.1]), "1.0");

    let bound = resaturated(&base, 380, |j| (j / 4 * 10_000, (j / 4 + 1) * 10_000));
    let ended = desk.lines(&bound, &[]);
    assert_eq!(ended.code, 0, "{:?}", ended.err);
    assert_eq!(noted(&ended), [uncounted(&bound)]);
    let line = rate_line(&bound, hits.0, hits.1);
    assert!(printed(&ended.out, &line), "{line}\n{}", ended.out);
    let last = rows(&bound, "saturation").end - 1;
    let mut short = bound.clone();
    short[last] = with(&bound[last], 2, number(&bound[last], 2) - 1);
    let ended = desk.lines(&short, &[]);
    assert_eq!(ended.code, 0, "{:?}", ended.err);
    assert_eq!(noted(&ended), [uncounted(&short), under("3.799")]);
    assert!(!ended.out.contains(hits.0), "{}", ended.out);
    let padded = resaturated(&base, 305, |j| (j / 4 * 10_000, (j / 4 + 1) * 10_000));
    let (ended, record) = recorded(&desk, &padded, "padded.json");
    assert_eq!(noted(&ended), [uncounted(&padded), under("3.05")]);
    assert_eq!(held(&record, &["in_flight_mean", hits.1]), "3.05");

    let closing = rows(&base, "load").end;
    let mut idle = base.clone();
    idle[closing] = counted(&base[closing], "end_us", |_| 1_000);
    let ended = desk.lines(&idle, &[]);
    assert_eq!(ended.code, 0, "{:?}", ended.err);
    assert_eq!(noted(&ended), [uncounted(&idle), under_of(fills, "2.68")]);
    assert!(!ended.out.contains(fills.0), "{}", ended.out);
    let line = rate_line(&idle, hits.0, hits.1);
    assert!(printed(&ended.out, &line), "{line}\n{}", ended.out);

    let turn = |j: u64| match j / 4 {
        15 => (750_000, 1_000_000),
        turn => (turn * 50_000, (turn + 1) * 50_000),
    };
    let gapped = resaturated(&base, 64, turn);
    let ended = desk.lines(&gapped, &[]);
    assert_eq!(ended.code, 0, "{:?}", ended.err);
    assert_eq!(noted(&ended), [uncounted(&gapped)]);
    let line = rate_line(&gapped, hits.0, hits.1);
    assert!(line.contains("\"low\": 0,"), "{line}");
    assert!(printed(&ended.out, &line), "{line}\n{}", ended.out);

    let turn = |j: u64| match j {
        396 => (990_000, 1_300_000),
        j => (j / 4 * 10_000, (j / 4 + 1) * 10_000),
    };
    let mut drained = resaturated(&base, 400, turn);
    let closing = rows(&drained, hits.1).end;
    drained[closing] = counted(&drained[closing], "end_us", |end| end + 300_000);
    let (ended, record) = recorded(&desk, &drained, "drained.json");
    assert_eq!(noted(&ended), [uncounted(&drained), under("3.307")]);
    assert!(!ended.out.contains(hits.0), "{}", ended.out);
    let line = rate_line(&drained, fills.0, fills.1);
    assert!(printed(&ended.out, &line), "{line}\n{}", ended.out);
    assert_eq!(held(&record, &["in_flight_mean", hits.1]), "3.307");

    let turn = |j: u64| (100_000 + j / 4 * 10_000, 110_000 + j / 4 * 10_000);
    let late = resaturated(&base, 360, turn);
    let (ended, record) = recorded(&desk, &late, "late.json");
    assert_eq!(noted(&ended), [uncounted(&late), under("3.6")]);
    assert!(!ended.out.contains(hits.0), "{}", ended.out);
    let line = rate_line(&late, fills.0, fills.1);
    assert!(printed(&ended.out, &line), "{line}\n{}", ended.out);
    assert_eq!(held(&record, &["in_flight_mean", hits.1]), "3.6");

    let wider = WORKLOAD.replace("\"concurrency\": 4", "\"concurrency\": 5");
    desk.put("workload.json", &wider);
    let wider = Workload::read(wider.as_bytes()).expect("the workload reads");
    assert_eq!(wider.concurrency(), 5);
    let five = driver_for(&wider, SEED);
    let ended = desk.lines(&five, &[]);
    assert_eq!((ended.code, ended.out.lines().count()), (0, 5), "{ended:?}");
    let under = |(row, phase): (&str, &str), mean: &str| {
        format!(
            "measure-pair: {row}: phase {phase} held a mean of {mean} requests in flight, under \
             the 4.75 that the workload file's concurrency of 5 asks"
        )
    };
    let notes = [uncounted(&five), under(hits, "3.88"), under(fills, "4.0")];
    assert_eq!(noted(&ended), notes);
}

/// The line of the throughput row `name` over the rows of `phase` in `lines`: the body bytes
/// of the hits or acknowledged fills over the phase's span, in bytes a second, and as `low`
/// and `high` the least and the greatest rate among ten equal parts of the span, a row counting
/// in the part its end falls in.
fn rate_line(lines: &[String], name: &str, phase: &str) -> String {
    let place = rows(lines, phase);
    let stamp = |line: &str| u128::from(stamp(line));
    let (begin, end) = (stamp(&lines[place.start - 1]), stamp(&lines[place.end]));
    let span = end - begin;
    let mut parts = [0u128; 10];
    let counting = |line: &&String| line.contains("\"hit\"") || line.contains("\"acked\"");
    for line in lines[place].iter().filter(counting) {
        let part = (u128::from(number(line, 2)) - begin) * 10 / span;
        parts[part.min(9) as usize] += u128::from(number(line, 5));
    }
    let rate = |bytes: u128, over: u128| bytes * 1_000_000 / over;
    let tenths = parts.map(|bytes| rate(bytes * 10, span));
    format!(
        "MEASURE {{\"target\": \"io2-served.{name}\", \"value\": {}, \"low\": {}, \"high\": {}}}",
        rate(parts.iter().sum(), span),
        tenths.iter().min().expect("ten parts"),
        tenths.iter().max().expect("ten parts"),
    )
}

/// The note of the throughput row `name` that its bound leaves out: for each record size of
/// the fixture workload's four, the count of the rows of `phase` in `lines` and of those among
/// them that do not hold `expected`, the outcome the row expects.
fn left_out(lines: &[String], name: &str, phase: &str, expected: &str) -> String {
    let fixture = workload();
    let sizes = fixture.object_bytes().iter();
    let mut sizes: BTreeMap<u64, (u64, u64)> = sizes.map(|size| (*size, (0, 0))).collect();
    for line in &lines[rows(lines, phase)] {
        let (requests, others) = sizes.get_mut(&number(line, 5)).expect("a record size");
        *requests += 1;
        *others += u64::from(!line.contains(expected));
    }
    let counts = sizes.iter();
    let counts = counts.map(|(size, (requests, others))| format!("{size}: {others} of {requests}"));
    let counts = counts.collect::<Vec<_>>().join(", ");
    format!(
        "measure-pair: {name}: of the requests the phase {phase} started, by record size, \
         {counts} ended with another outcome, above one in a thousand of a record size or with \
         none started of a record size of positive weight"
    )
}

/// Each throughput line holds the body bytes of its phase's hits or acknowledged fills over the
/// phase's span, in bytes a second, and as `low` and `high` the least and the greatest rate among
/// ten equal parts of the span, a row counting in the part its end falls in. A saturation GET
/// that ended in an error counts for neither: among 4,800 saturation GETs it is one of 1,000
/// or more of its record size, under the row's bound. A request that ends at its phase's end
/// counts in the tenth part: the load phase closes at its last fill's end, and the last
/// saturation GET ends at its phase's end. The one note counts the rows of every phase that
/// count for no measure, the saturation GET that ended in an error beside the steady misses.
#[test]
fn each_throughput_line_holds_its_phase_s_body_bytes_over_its_span() {
    let driver = saturated(&driver(), 4_800);
    let place = rows(&driver, "saturation");
    let sized = |size: u64| {
        let sized = driver[place.clone()].iter();
        sized.filter(|line| number(line, 5) == size).count()
    };
    let failed = place
        .clone()
        .find(|at| sized(number(&driver[*at], 5)) >= 1_000);
    let failed = failed.expect("a record size that 1,000 saturation GETs hold");
    let mut driver = errored(&driver, failed);
    let load = rows(&driver, "load");
    let closes = number(&driver[load.end - 1], 2);
    driver[load.end] = counted(&driver[load.end], "end_us", |_| closes);
    let last = place.end - 1;
    assert!(driver[last].contains("\"hit\""), "{}", driver[last]);
    let ends = number(&driver[place.start], 1) + workload().saturation_s() * 1_000_000;
    driver[last] = with(&driver[last], 2, ends);
    let ended = Desk::new().lines(&driver, &[]);
    assert_eq!(ended.code, 0, "{:?}", ended.err);
    assert_eq!(noted(&ended), [uncounted(&driver)]);
    for (name, phase) in [
        ("hit-throughput", "saturation"),
        ("fill-throughput", "load"),
    ] {
        let line = rate_line(&driver, name, phase);
        assert!(
            ended.out.lines().any(|found| found == line),
            "{line}\n{}",
            ended.out
        );
    }
}

/// A throughput row stands on the requests its phase started, counted by record size, and gives
/// a note with those counts and no line past its bound; the other row's line stands.
///
/// Under weights that give every key the 15,743-byte object, with one saturation GET ended in
/// an error: of 999 GETs the one is above one in a thousand and `hit-throughput` gives its
/// note; of 1,000 and of 1,001 it is not, and the line stands on the hits alone. The three
/// record sizes of weight 0 hold no request and leave the line standing.
/// Two errors among 1,999 GETs of the same record size exceed the 0.1% threshold, and two
/// among 2,000 equal it.
///
/// Under the fixture's four sizes: one error among 2,000 saturation GETs is under one in a
/// thousand of the phase and above one in a thousand of its record size, which fewer than
/// 1,000 of them hold, so the row gives its note; a saturation phase of one GET holds no
/// request of three record sizes of positive weight, and the row gives its note with no
/// request ended otherwise; and one load fill refused is above one in a thousand of its
/// record size's fills, so `fill-throughput` gives its note. Each of the three files gives two
/// notes and no third: the first counts the rows of every phase that count for no measure and
/// the second is the row's. The phase of one GET stands under its width as well and gives the
/// bound's note alone.
///
/// Under weights that draw the large object once in 3,000,001, no key of the population is of
/// that record size: neither phase starts a request of it, and both rows give their notes.
#[test]
fn a_throughput_row_gives_a_note_past_its_bound_by_record_size() {
    let desk = Desk::new();
    let named = |out: &str, name: &str| out.contains(&format!("\"io2-served.{name}\""));
    let (hits, fills) = (
        ("hit-throughput", "saturation"),
        ("fill-throughput", "load"),
    );
    let weighted = |weights: &str| {
        let file = WORKLOAD.replace("\"weights\": [1, 1, 1, 1]", weights);
        desk.put("workload.json", &file);
        Workload::read(file.as_bytes()).expect("the workload reads")
    };

    let narrow = driver_for(&weighted("\"weights\": [0, 1, 0, 0]"), SEED);
    for (count, failed, noted) in [
        (999, 1, true),
        (1_000, 1, false),
        (1_001, 1, false),
        (1_999, 2, true),
        (2_000, 2, false),
    ] {
        let lines = saturated(&narrow, count);
        let first = rows(&lines, "saturation").start + 5;
        let lines = (first..first + failed).fold(lines, |lines, at| errored(&lines, at));
        let ended = desk.lines(&lines, &[]);
        assert_eq!(ended.code, 0, "{count}: {:?}", ended.err);
        let note = left_out(&lines, hits.0, hits.1, "\"hit\"");
        let others = format!("15743: {failed} of {count}");
        assert!(note.contains(&others), "{note}");
        assert_eq!(ended.err.contains(&note), noted, "{count}: {:?}", ended.err);
        let line = rate_line(&lines, hits.0, hits.1);
        assert_eq!(printed(&ended.out, &line), !noted, "{count}: {}", ended.out);
        assert_eq!(named(&ended.out, hits.0), !noted, "{count}");
        let line = rate_line(&lines, fills.0, fills.1);
        assert!(printed(&ended.out, &line), "{count}: {}", ended.out);
    }

    weighted("\"weights\": [1, 1, 1, 1]");
    let base = driver();
    let lines = saturated(&base, 2_000);
    let place = rows(&lines, "saturation");
    let sized = |size: u64| {
        let sized = lines[place.clone()].iter();
        sized.filter(|line| number(line, 5) == size).count()
    };
    let failed = place
        .clone()
        .find(|at| sized(number(&lines[*at], 5)) < 1_000);
    let failed = failed.expect("a record size that fewer than 1,000 GETs hold");
    let one = errored(&lines, failed);
    let first = saturated(&base, 1);
    let mut refused = base.clone();
    let fill = rows(&base, "load").start + 3;
    refused[fill] = refused[fill].replace("\"acked\"", "\"refused\"");
    let last = refused.len() - 1;
    refused[last] = counted(&refused[last], "fills", |fills| fills - 1);
    for (lines, out, stands, expected, what) in [
        (one, hits, fills, "\"hit\"", "one error of 2,000"),
        (first, hits, fills, "\"hit\"", "a phase of one GET"),
        (refused, fills, hits, "\"acked\"", "a refused load fill"),
    ] {
        let ended = desk.lines(&lines, &[]);
        assert_eq!(ended.code, 0, "{what}: {:?}", ended.err);
        let note = left_out(&lines, out.0, out.1, expected);
        assert_eq!(noted(&ended), [uncounted(&lines), note], "{what}");
        assert!(!named(&ended.out, out.0), "{what}: {}", ended.out);
        let line = rate_line(&lines, stands.0, stands.1);
        assert!(printed(&ended.out, &line), "{what}: {}", ended.out);
    }
    let note = left_out(&saturated(&base, 1), hits.0, hits.1, "\"hit\"");
    assert_eq!(note.matches(": 0 of 0").count(), 3, "{note}");

    let rare = driver_for(
        &weighted("\"weights\": [1000000, 1000000, 1, 1000000]"),
        SEED,
    );
    let large = |phase: &str| {
        let large = rare[rows(&rare, phase)].iter();
        large.filter(|line| number(line, 5) == 241_011).count()
    };
    assert_eq!((large("load"), large("saturation")), (0, 0));
    let ended = desk.lines(&rare, &[]);
    assert_eq!(ended.code, 0, "{:?}", ended.err);
    for (name, phase, expected) in [(hits.0, hits.1, "\"hit\""), (fills.0, fills.1, "\"acked\"")] {
        let note = left_out(&rare, name, phase, expected);
        assert!(note.contains("241011: 0 of 0"), "{note}");
        assert!(ended.err.contains(&note), "{note}\n{:?}", ended.err);
        assert!(!named(&ended.out, name), "{}", ended.out);
    }
}

/// A throughput row pools request counts across classes with the same body size. A body size
/// has positive weight if any class of that size has positive weight, and each note lists the
/// body size once. The first and fourth classes both use 8,192-byte bodies.
///
/// Of 2,125 saturation GETs under the fixture's weights, 1,000 have 8,192-byte bodies, and
/// each class contributes fewer than 1,000. One failed 8,192-byte GET gives a pooled error
/// rate of 1/1,000, and `hit-throughput` prints its `MEASURE` line. Of 2,124 GETs, 999 have
/// 8,192-byte bodies, and the note of `hit-throughput` lists the size once with that count.
///
/// The first class has weight 0. The fourth has positive weight but receives zero fixture
/// keys. Each closed phase starts zero 8,192-byte requests, and both throughput rows give
/// notes, each with `8192: 0 of 0` once. The same holds with those two weights exchanged.
/// With weight 0 on both classes, both throughput rows print their `MEASURE` lines over
/// phases that start zero 8,192-byte requests.
#[test]
fn two_classes_of_one_body_size_are_one_record_size_of_a_throughput_row() {
    let desk = Desk::new();
    let (hits, fills) = (
        ("hit-throughput", "saturation"),
        ("fill-throughput", "load"),
    );
    let twin = WORKLOAD.replace("8076", "8192");
    let weighted = |weights: &str| {
        let file = twin.replace("[1, 1, 1, 1]", weights);
        desk.put("workload.json", &file);
        Workload::read(file.as_bytes()).expect("the workload reads")
    };
    let past = |(name, phase): (&str, &str), counts: &str| {
        format!(
            "measure-pair: {name}: of the requests the phase {phase} started, by record size, \
             {counts} ended with another outcome, above one in a thousand of a record size or \
             with none started of a record size of positive weight"
        )
    };

    let even = driver_for(&weighted("[1, 1, 1, 1]"), SEED);
    for (count, classes, counts) in [
        (
            2_124,
            (601, 398),
            Some("8192: 1 of 999, 15743: 0 of 563, 241011: 0 of 562"),
        ),
        (2_125, (602, 398), None),
    ] {
        let lines = saturated(&even, count);
        let place = rows(&lines, hits.1);
        let class = |compared: &str| {
            let sized = lines[place.clone()].iter();
            let sized = sized.filter(|line| number(line, 5) == 8_192);
            sized.filter(|line| member(line, 7) == compared).count()
        };
        assert_eq!((class("8240"), class("8192")), classes, "{count}");
        let failed = place.clone().find(|at| number(&lines[*at], 5) == 8_192);
        let lines = errored(&lines, failed.expect("a GET of the size"));
        let ended = desk.lines(&lines, &[]);
        assert_eq!(ended.code, 0, "{count}: {:?}", ended.err);
        let mut notes = vec![uncounted(&lines)];
        notes.extend(counts.map(|counts| past(hits, counts)));
        assert_eq!(noted(&ended), notes, "{count}");
        let line = rate_line(&lines, hits.0, hits.1);
        let stands = counts.is_none();
        assert_eq!(printed(&ended.out, &line), stands, "{count}: {}", ended.out);
    }

    for weights in ["[0, 1000000, 1000000, 1]", "[1, 1000000, 1000000, 0]"] {
        let rare = driver_for(&weighted(weights), SEED);
        let sized = |phase: &str| {
            let sized = rare[rows(&rare, phase)].iter();
            sized.filter(|line| number(line, 5) == 8_192).count()
        };
        assert_eq!((sized(fills.1), sized(hits.1)), (0, 0), "{weights}");
        let ended = desk.lines(&rare, &[]);
        assert_eq!(ended.code, 0, "{weights}: {:?}", ended.err);
        let notes = [
            uncounted(&rare),
            past(hits, "8192: 0 of 0, 15743: 0 of 147, 241011: 0 of 245"),
            past(fills, "8192: 0 of 0, 15743: 0 of 31, 241011: 0 of 33"),
        ];
        assert_eq!(noted(&ended), notes, "{weights}");
    }

    let bare = driver_for(&weighted("[0, 1, 1, 0]"), SEED);
    let ended = desk.lines(&bare, &[]);
    assert_eq!(ended.code, 0, "{:?}", ended.err);
    assert_eq!(noted(&ended), [uncounted(&bare)]);
    for (name, phase) in [hits, fills] {
        let line = rate_line(&bare, name, phase);
        assert!(printed(&ended.out, &line), "{line}\n{}", ended.out);
    }
}

/// The rows of a driver fixture's `lines` as a samples file of the first form, the one
/// `measure::judge` reads: that form's header, each row cut to the seven members the two forms
/// share, the closing line left out, and the phases `restart` and `refill` empty behind the
/// saturation phase.
fn first_form(lines: &[String]) -> String {
    let digest = workload().sha256().to_owned();
    let mut first = vec![format!(
        "{{\"form\":1,\"kind\":\"io2-served\",\"seed\":{SEED},\"workload_sha256\":\"{digest}\",\
         \"run\":\"fixture\"}}"
    )];
    // The first form's phase lines hold a stamp alone, and it holds no line of a read-back.
    let lines = &earlier(lines);
    let closing = lines.len() - 1;
    for line in &lines[1..closing] {
        if !line.starts_with('[') {
            first.push(line.clone());
            continue;
        }
        let shared: Vec<&str> = (0..7).map(|at| member(line, at)).collect();
        first.push(format!("[{}]", shared.join(",")));
    }
    let end = stamp(&lines[closing - 1]);
    for name in ["restart", "refill"] {
        first.push(format!(
            "{{\"phase\":\"{name}\",\"begin_us\":{end},\"command_us\":{end}}}"
        ));
        first.push(format!("{{\"phase\":\"{name}\",\"end_us\":{end}}}"));
    }
    text(&first)
}

/// The seven lines of a driver's file are, text for text, the first seven lines that
/// `measure::judge` gives the same rows in the first form, so a change of the rank, the
/// interval, the unit or the ten parts of a phase in one of the two programs alone
/// fails here: on the fixture's 2,401 steady hits, and with one hit of another object than the
/// large one ended as an error, where 2,400 hits make each `q * n` a whole rank. The judge's
/// eighth line is a row of its restart phase, which a driver's file does not hold.
///
/// A third file holds a load phase of 673 microseconds and a saturation phase of 1,000,007,
/// spans that ten does not divide, with one fill ended 336 microseconds behind the load's
/// begin and one GET ended 900,003 behind the saturation's. A part counted as
/// `floor(10 * elapsed / span)` places those two ends in the parts 4 and 8, and a part counted
/// by the span's tenth rounded down places them in the parts 5 and 9.
#[test]
fn each_line_is_the_line_the_first_form_s_judge_gives_the_same_rows() {
    let base = driver();
    let small =
        |at: &usize| base[*at].contains("\"hit\"") && !base[*at].contains(",241011,\"hit\"");
    let small = rows(&base, "steady").find(small);
    let whole = errored(
        &base,
        small.expect("a hit of another object than the large one"),
    );
    let mut uneven = base.clone();
    for (phase, span, (from, to)) in [
        ("load", 673, (340, 336)),
        ("saturation", 1_000_007, (902_400, 900_003)),
    ] {
        let place = rows(&uneven, phase);
        let begin = stamp(&uneven[place.start - 1]);
        uneven[place.end] = counted(&uneven[place.end], "end_us", |_| begin + span);
        let moved = place
            .clone()
            .find(|at| number(&uneven[*at], 2) == begin + from);
        let moved = moved.expect("a row that ends there");
        uneven[moved] = with(&uneven[moved], 2, begin + to);
    }
    let uneven = admitted(&uneven);
    for driver in [base, whole, uneven] {
        let ended = Desk::new().lines(&driver, &[]);
        assert_eq!(ended.code, 0, "{:?}", ended.err);
        let found: Vec<&str> = ended.out.lines().collect();
        let named = |(line, row): &(&&str, &str)| {
            line.starts_with(&format!("MEASURE {{\"target\": \"io2-served.{row}\", "))
        };
        let named = found.iter().zip(ROWS).filter(named).count();
        assert_eq!((found.len(), named), (7, 7), "{found:?}");
        let samples = Samples::read(first_form(&driver).as_bytes());
        let samples = samples.expect("the first form's reader takes the rows");
        let judged = judge::judge(&workload(), &samples).expect("the judge takes the rows");
        let judged = judged.text();
        assert_eq!(found, judged.lines().take(7).collect::<Vec<_>>());
    }
}

/// A saturation phase built by hand for the workload's concurrency of 4, from 0 to 1,050,000
/// microseconds: three lanes back to back, of requests 1,000 microseconds long, one lane of
/// 1,000 hits of the first record size, one of 1,000 hits of the second, and one of 890 hits
/// of the third and the fourth in turn, of which `fewer` of the last are left out, with a GET
/// of the first size behind them that missed from 890,000 to 1,000,000; and a fourth lane
/// that holds 930 hits of the third size and a GET of the second size that failed from
/// 930,000, inside the second of admission, to 1,050,000, in the drain. The missed GET and
/// the failed one are in flight together from 930,000 to 1,000,000, on two lanes.
fn held_by_two(fewer: u64) -> Run {
    let sizes = workload().object_bytes().to_vec();
    let row = |start: u64, end: u64, class: usize, outcome: Outcome| Request {
        stage: Stage::Saturation,
        fill: false,
        absent: false,
        outcome,
        owner: Some(0),
        bytes: sizes[class],
        latency_us: end - start,
        lag_us: 0,
        start_us: start,
        end_us: end,
    };
    let hit = |at: u64, class: usize| row(1_000 * at, 1_000 * (at + 1), class, Outcome::Hit);
    let mut requests: Vec<Request> = (0..1_000).flat_map(|at| [hit(at, 0), hit(at, 1)]).collect();
    requests.extend((0..890 - fewer).map(|at| hit(at, if at % 2 == 0 { 2 } else { 3 })));
    requests.extend((0..930).map(|at| hit(at, 2)));
    requests.push(row(890_000, 1_000_000, 0, Outcome::Miss));
    requests.push(row(930_000, 1_050_000, 1, Outcome::Error));
    requests.sort_by_key(|request| request.start_us);
    Run {
        form: Form::Driven {
            name: String::new(),
            debug_assertions: false,
            caller: None,
            pages: Box::new([None, None]),
        },
        seed: SEED,
        zero_unix_us: 0,
        members: Vec::new(),
        mark: None,
        phases: [
            (Stage::Load, 0, 0),
            (Stage::Steady, 0, 0),
            (Stage::Saturation, 0, 1_050_000),
        ]
        .map(|(stage, begin_us, end_us)| Phase {
            stage,
            begin_us,
            end_us,
            in_flight: 1,
            counters: None,
            poll: Polled::default(),
        })
        .to_vec(),
        requests,
    }
}

/// The slot time that requests of another outcome held is the sum over every such row, of
/// each outcome, from its start to its end, the drain among it. In [`held_by_two`] a missed
/// GET holds 110,000 microseconds and a failed one 120,000, 50,000 of them behind the second
/// of admission, and the two overlap: one or the other is in flight for 160,000. A twentieth
/// of the phase's slot time, 4 times 1,050,000, is 210,000: each
/// row stands under it, and so do their sum cut at the second of admission, 180,000, and the
/// span with one of them in flight; the
/// sum, 230,000, stands above it. So `hit-throughput` gives the note with 230,000 and no
/// line, and the record states the share 230,000 over 4,200,000 rounded up, 0.055. One of
/// 1,001 requests of each of the two record sizes ended otherwise, inside the bound by
/// record size, and the mean in flight is 4,050,000 over 1,050,000, above 3.8.
///
/// A phase that breaks an earlier bound as well gives that bound's note alone. With 300
/// hits fewer the mean is 3,750,000 over 1,050,000, 3.571, under 3.8, and the note is the
/// width's. With the phase's first hit, one of the first record size, a miss in its place,
/// 2 of that size's 1,001 requests ended otherwise, and the note is the one by record size;
/// the phase holds its four requests in flight as before.
///
/// The case rejects a held time that is the greatest such row's, one that counts failed
/// requests alone, one cut at the phase's second of admission, one that is the span with
/// such a request in flight, and a row that gives the held
/// time's note beside the note of an earlier bound.
#[test]
fn the_held_slot_time_sums_every_row_of_another_outcome_and_yields_to_an_earlier_bound() {
    let row = ROWS[5];
    let noted = |run: &Run| -> Vec<String> {
        let verdict =
            lines_within(&workload(), run, None, bounds::COUNT_MAX).expect("the run's lines");
        assert!(!verdict.text().contains(row), "{}", verdict.text());
        let notes = verdict.notes().iter();
        let notes = notes.filter(|note| note.starts_with(&format!("{row}: ")));
        notes.cloned().collect()
    };
    let run = held_by_two(0);
    let past = format!(
        "{row}: the requests of phase saturation that ended with another outcome held 230000 \
         microseconds in flight, above the 210000 that a twentieth of the phase's slot time, \
         its span times the workload file's concurrency of 4, allows"
    );
    assert_eq!(noted(&run), [past]);
    let record = record::text(&workload(), &run, "", None, None);
    let record = json::parse(&record).expect("the record is JSON");
    assert_eq!(held(&record, &["held_share", "saturation"]), "0.055");

    let narrow = format!(
        "{row}: phase saturation held a mean of 3.571 requests in flight, under the 3.8 that \
         the workload file's concurrency of 4 asks"
    );
    assert_eq!(noted(&held_by_two(300)), [narrow]);

    let mut missed = held_by_two(0);
    let first = &mut missed.requests[0];
    assert_eq!((first.bytes, first.outcome), (8_192, Outcome::Hit));
    first.outcome = Outcome::Miss;
    let counted = format!(
        "{row}: of the requests the phase saturation started, by record size, 8076: 0 of 445, \
         8192: 2 of 1001, 15743: 1 of 1001, 241011: 0 of 1375 ended with another outcome, \
         above one in a thousand of a record size or with none started of a record size of \
         positive weight"
    );
    assert_eq!(noted(&missed), [counted]);
}
