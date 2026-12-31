//! The staggered phases distinguish shared-window totals from per-owner totals.

use super::super::cell::ops::{Op, Outcome};
use super::super::cell::samples::Samples;
use super::super::cell::tape::Header;
use super::super::cell::timed::Sample;
use super::window::{Figures, Span, Tally, Window};

pub(super) const SECOND: u64 = 1_000_000;
const LEAD: u64 = 2 * SECOND;
const LARGE: u64 = 68_000;

pub(super) fn row(end_us: u64, latency_us: u64, op: Op, bytes: u64, outcome: Outcome) -> Sample {
    Sample {
        intended_us: end_us - latency_us,
        start_us: end_us - latency_us,
        end_us,
        op,
        key: 1,
        bytes,
        outcome,
    }
}

fn hit(end_us: u64, latency_us: u64, bytes: u64) -> Sample {
    row(end_us, latency_us, Op::Get, bytes, Outcome::Hit)
}

pub(super) fn text(phases: &[(&'static str, Span, Vec<Sample>)]) -> String {
    let mut samples = Samples::bounded(1 << 20);
    let header = Header {
        kind: "made".to_owned(),
        seed: 1,
        workload_sha256: "0".repeat(64),
    };
    samples.header(&header, "made-run").unwrap();
    for (phase, span, rows) in phases {
        samples.begin(phase, span.begin_us, None).unwrap();
        for &row in rows {
            samples.take(row).unwrap();
        }
        samples.end(span.end_us).unwrap();
    }
    samples.taken_text()
}

pub(super) fn first() -> (Span, Vec<Sample>) {
    let span = Span {
        begin_us: SECOND,
        end_us: 11 * SECOND,
    };
    let rows = (0..40).map(|at| hit(SECOND + at * 250_000, 100, 4096));
    (span, rows.collect())
}

pub(super) fn second() -> (Span, Vec<Sample>) {
    let span = Span {
        begin_us: 3 * SECOND,
        end_us: 12 * SECOND,
    };
    let beside = (0..16).map(|at| {
        let end_us = 3 * SECOND + at * 500_000;
        let latency_us = if end_us == 9 * SECOND { 900 } else { 300 };
        hit(end_us, latency_us, LARGE)
    });
    let alone = (0..16).map(|at| hit(11 * SECOND + at * 62_500, 50_000, LARGE));
    (span, beside.chain(alone).collect())
}

fn figures(count: u64, per_second: u64, ranks: [u64; 3]) -> Figures {
    let [p50_us, p90_us, p99_us] = ranks.map(Some);
    Figures {
        count,
        per_second,
        p50_us,
        p90_us,
        p99_us,
    }
}

fn summed(shared: bool) -> (u64, u64) {
    let owners = [first(), second()];
    let spans = [owners[0].0, owners[1].0];
    let read = |(span, rows): &(Span, Vec<Sample>)| {
        let own = [*span];
        let window = Window::shared(if shared { &spans } else { &own }, LEAD).unwrap();
        let text = text(&[("steady", *span, rows.clone())]);
        Tally::over(&text, window, LARGE).unwrap().read(window).hits
    };
    let [one, other] = [read(&owners[0]), read(&owners[1])];
    (one.count + other.count, one.per_second + other.per_second)
}

#[test]
fn two_shifted_owners_sum_over_the_window_both_share() {
    assert_eq!(
        summed(true),
        (36, 6),
        "the sum holds rows outside the shared window"
    );
}

#[test]
#[should_panic(expected = "the sum holds rows outside the shared window")]
fn negative_control_a_sum_over_each_owner_s_own_window_holds_rows_outside_the_shared_one() {
    assert_eq!(
        summed(false),
        (36, 6),
        "the sum holds rows outside the shared window"
    );
}

#[test]
fn each_owner_and_their_sum_read_the_same_six_seconds() {
    let owners = [first(), second()];
    let window = Window::shared(&[owners[0].0, owners[1].0], LEAD).unwrap();
    assert_eq!(window.bounds(), (5 * SECOND, 11 * SECOND));
    let tally = |(span, rows): &(Span, Vec<Sample>)| {
        let text = text(&[("steady", *span, rows.clone())]);
        Tally::over(&text, window, LARGE).unwrap()
    };
    let mut tallies = [tally(&owners[0]), tally(&owners[1])];
    let one = tallies[0].read(window);
    assert_eq!(one.hits, figures(24, 4, [100, 100, 100]));
    assert_eq!(one.largest, Figures::default());
    let other = tallies[1].read(window);
    assert_eq!(other.hits, figures(12, 2, [300, 300, 900]));
    assert_eq!(other.largest, other.hits);
    let sum = Tally::joined(&tallies).read(window);
    assert_eq!(sum.hits, figures(36, 6, [100, 300, 900]));
    assert_eq!(sum.largest, other.hits);
    assert_eq!((sum.fills, sum.other), (Figures::default(), 0));
}

#[test]
fn a_row_counts_where_its_end_lies_in_the_window_by_its_outcome() {
    let span = Span {
        begin_us: SECOND,
        end_us: 4 * SECOND,
    };
    let window = Window::shared(&[span], SECOND).unwrap();
    let get = |end_us, outcome| row(end_us, 10, Op::Get, 4096, outcome);
    let rows = vec![
        get(2 * SECOND - 1, Outcome::Hit),
        get(2 * SECOND, Outcome::Hit),
        get(3 * SECOND, Outcome::Miss),
        get(3 * SECOND, Outcome::Refused),
        row(3 * SECOND, 70, Op::Fill, 4096, Outcome::Acked),
        row(3 * SECOND, 70, Op::Fill, 4096, Outcome::Error),
        get(4 * SECOND - 1, Outcome::Hit),
        get(4 * SECOND, Outcome::Hit),
    ];
    let mut tally = Tally::over(&text(&[("steady", span, rows)]), window, LARGE).unwrap();
    let read = tally.read(window);
    assert_eq!(read.hits, figures(2, 1, [10, 10, 10]));
    assert_eq!(read.fills, figures(1, 0, [70, 70, 70]));
    assert_eq!(read.other, 3);
}

#[test]
fn owners_that_share_no_reading_have_no_window() {
    let span = |begin_us, end_us| Span { begin_us, end_us };
    assert_eq!(Window::shared(&[], 0), None);
    assert_eq!(Window::shared(&[span(1, 5), span(5, 9)], 0), None);
    assert_eq!(Window::shared(&[span(1, 9)], 8), None);
    assert_eq!(Window::shared(&[span(u64::MAX - 1, u64::MAX)], 2), None);
    let last = Window::shared(&[span(1, 9)], 7).map(Window::bounds);
    assert_eq!(last, Some((8, 9)));
}

#[test]
fn a_line_that_is_no_row_is_refused_by_its_number() {
    let span = Span {
        begin_us: 0,
        end_us: 9,
    };
    let window = Window::shared(&[span], 0).unwrap();
    let whole = text(&[("steady", span, vec![hit(5, 1, 4096)])]);
    assert_eq!(whole.lines().count(), 4);
    for bad in [
        "[4,4,5,\"get\",1,4096]",
        "[4,4,5,\"get\",1,4096,\"hit\",0]",
        "[4,4,5,\"got\",1,4096,\"hit\"]",
        "[4,4,5,\"get\",1,4096,\"won\"]",
        "[6,6,5,\"get\",1,4096,\"hit\"]",
        "[-4,4,5,\"get\",1,4096,\"hit\"]",
        "[4,4,5,\"get\",1,4096,\"acked\"]",
        "[4,4,5,\"fill\",1,4096,\"hit\"]",
        "[4,4,5,\"invalidate\",1,4096,\"acked\"]",
        "[4,4,5,\"get\",1,4096,\"hit\"] x",
        "hit",
        "",
    ] {
        let read = Tally::over(&format!("{whole}{bad}\n"), window, LARGE);
        assert_eq!(read, Err("samples: line 5 is no row".to_owned()), "{bad}");
    }
}
