use std::cell::Cell;
use std::time::Duration;

use super::fixture::Fixture;
use super::starts::{Series, Span, series};

const MS: Duration = Duration::from_millis(1);

fn stat(fixture: &Fixture, count: u64) {
    fixture.file(
        "proc/stat",
        &format!("cpu  1 2 3\nintr 7\nprocesses {count}\nprocs_running 1\n"),
    );
}

#[test]
fn a_series_over_an_unchanged_count_spans_its_whole_length() {
    let fixture = Fixture::new(512);
    stat(&fixture, 4242);
    let tick = Cell::new(0_u32);
    let found = series(
        &fixture.host,
        100 * MS,
        || 10 * MS * tick.get(),
        |pause| {
            assert_eq!(pause, 10 * MS);
            tick.set(tick.get() + 1);
        },
    );
    assert_eq!(
        found,
        Some(Series {
            readings: 10,
            elapsed: 100 * MS,
            starts: 0,
            longest: 100 * MS,
        })
    );
}

#[test]
fn a_series_ends_a_span_at_the_last_reading_ahead_of_a_moved_count() {
    let fixture = Fixture::new(512);
    stat(&fixture, 100);
    let tick = Cell::new(0_u32);
    let found = series(
        &fixture.host,
        100 * MS,
        || 10 * MS * tick.get(),
        |_| {
            tick.set(tick.get() + 1);
            match tick.get() {
                3 => stat(&fixture, 102),
                7 => stat(&fixture, 103),
                _ => {}
            }
        },
    );
    assert_eq!(
        found,
        Some(Series {
            readings: 10,
            elapsed: 100 * MS,
            starts: 3,
            longest: 30 * MS,
        })
    );
}

#[test]
fn a_series_ends_with_no_result_where_a_reading_finds_no_count() {
    let fixture = Fixture::new(512);
    fixture.file("proc/stat", "cpu  1 2 3\nprocesses many\n");
    assert_eq!(series(&fixture.host, 100 * MS, || MS, |_| {}), None);
    stat(&fixture, 7);
    let tick = Cell::new(0_u32);
    let lost = series(
        &fixture.host,
        100 * MS,
        || 10 * MS * tick.get(),
        |_| {
            tick.set(tick.get() + 1);
            if tick.get() == 2 {
                fixture.file("proc/stat", "cpu  1 2 3\n");
            }
        },
    );
    assert_eq!(lost, None);
}

#[test]
fn the_longest_span_is_held_against_one_window_and_two() {
    let ran = Duration::from_millis(44_100);
    let of = |longest: u64| Series {
        readings: 1811,
        elapsed: Duration::from_millis(20_005),
        starts: 1021,
        longest: Duration::from_millis(longest),
    };
    for (longest, span) in [
        (0, Span::Below),
        (146, Span::Below),
        (147, Span::Between),
        (293, Span::Between),
        (294, Span::Twice),
        (994, Span::Twice),
    ] {
        assert_eq!(of(longest).span(ran), span, "{longest} ms");
    }
    assert_eq!(
        of(994).report(ran),
        "series: 1811 readings over 20005 ms, 1021 starts\n\
         longest span with no start: 994 ms\n\
         window: 147 ms, the 44100 ms the command ran over 300\n\
         span: at twice the window or above\n"
    );
    assert!(of(121).report(ran).ends_with("span: below the window\n"));
    assert!(
        of(243)
            .report(ran)
            .ends_with("span: between the window and twice the window\n")
    );
}
