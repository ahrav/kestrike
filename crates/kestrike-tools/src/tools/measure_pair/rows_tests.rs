//! The nearest-rank property of the latency lines, with its control, and the throughput lines.

use super::super::fixtures::{
    Desk, counted, driver, errored, gate, latencies, number, rows, with, workload,
};
use crate::measure::bounds::{self, P50, P90, P99, Quantile};
use crate::measure::judge::{Line, Unit, Verdict};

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
        let head = format!("MEASURE {{\"target\": \"io2.{name}\", ");
        let line = out.lines().find(|line| line.starts_with(&head));
        let line = line.expect("the row's line");
        let nearest = n * a / b + u64::from(!(n * a).is_multiple_of(*b));
        let value = format!("\"value\": {}, ", at(nearest));
        assert!(
            line.contains(&value),
            "{name} stands at another rank than the nearest: {line}"
        );
        let bounds = format!("\"low\": {}, \"high\": {}}}", at(low), at(high));
        assert!(line.ends_with(&bounds), "{name} holds other bounds: {line}");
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
    let ended = Desk::new().lines(&refilled, &[]);
    assert_eq!(ended.code, 0, "{:?}", ended.err);
    let rows = samples(&refilled);
    assert_eq!((rows[0].len(), rows[2].len()), (2_400, 799));
    nearest_rank_held(&ended.out, &latency_rows(&rows));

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
    let ended = Desk::new().lines(&found, &[]);
    assert_eq!(ended.code, 0, "{:?}", ended.err);
    let rows = samples(&found);
    assert_eq!(rows[0].len(), 2_401);
    nearest_rank_held(&ended.out, &latency_rows(&rows)[..4]);
}

/// The planted mutation: the nearest rank's ceiling division replaced by a floor division. The
/// fixture's 2,401 steady hits, no two of one latency, put p50 at rank 1,201, and the floor gives
/// rank 1,200, so the value assertion of [`nearest_rank_held`] fails on the planted lines.
#[test]
#[should_panic(expected = "hit-latency-p50 stands at another rank than the nearest")]
fn negative_control_a_floor_rank_stands_at_another_value() {
    let samples = samples(&driver());
    let n = samples[0].len() as u64;
    assert_eq!((n / 2, n.div_ceil(2)), (1_200, 1_201), "of {n} hits");
    let figures = latency_rows(&samples);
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
    let planted = Verdict::new("io2", &[], lines.to_vec(), Vec::new());
    nearest_rank_held(&planted.text(), &figures);
}

/// Each throughput line holds the body bytes of its phase's hits or acknowledged fills over the
/// phase's span, in bytes a second, and as `low` and `high` the least and the greatest rate among
/// ten equal parts of the span, a row counting in the part its end falls in. A saturation GET
/// that ended in an error counts for neither.
#[test]
fn each_throughput_line_holds_its_phase_s_body_bytes_over_its_span() {
    let driver = driver();
    let driver = errored(&driver, rows(&driver, "saturation").start + 3);
    let ended = Desk::new().lines(&driver, &[]);
    assert_eq!(ended.code, 0, "{:?}", ended.err);
    for (name, phase) in [
        ("hit-throughput", "saturation"),
        ("fill-throughput", "load"),
    ] {
        let place = rows(&driver, phase);
        let stamp = |line: &str| {
            let digits = line
                .rsplit(':')
                .next()
                .map(|stamp| stamp.trim_end_matches('}'));
            digits.expect("a stamp").parse::<u128>().expect("a number")
        };
        let (begin, end) = (stamp(&driver[place.start - 1]), stamp(&driver[place.end]));
        let span = end - begin;
        let mut parts = [0u128; 10];
        let counting = |line: &&String| line.contains("\"hit\"") || line.contains("\"acked\"");
        for line in driver[place].iter().filter(counting) {
            let part = (u128::from(number(line, 2)) - begin) * 10 / span;
            parts[part.min(9) as usize] += u128::from(number(line, 5));
        }
        let rate = |bytes: u128, over: u128| bytes * 1_000_000 / over;
        let tenths = parts.map(|bytes| rate(bytes * 10, span));
        let line = format!(
            "MEASURE {{\"target\": \"io2.{name}\", \"value\": {}, \"low\": {}, \"high\": {}}}",
            rate(parts.iter().sum(), span),
            tenths.iter().min().expect("ten parts"),
            tenths.iter().max().expect("ten parts"),
        );
        assert!(
            ended.out.lines().any(|found| found == line),
            "{line}\n{}",
            ended.out
        );
    }
}
