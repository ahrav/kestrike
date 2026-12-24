use std::cell::Cell;
use std::fs;
use std::io;
use std::os::unix::fs::OpenOptionsExt;
use std::sync::mpsc;
use std::time::Duration;

use super::fixture::{Fixture, make_fifo};
use super::starts::{Lost, STAT_BYTES, Series, Span, series};

const MS: Duration = Duration::from_millis(1);

const STOCK: &str =
    "/dev/nvme0n1p1 / xfs rw 0 0\nproc /proc proc rw 0 0\nsysfs /sys sysfs rw 0 0\n";

fn stat(fixture: &Fixture, count: u64) {
    fixture.file(
        "proc/stat",
        &format!("cpu  1 2 3\nintr 7\nprocesses {count}\nprocs_running 1\n"),
    );
}

fn clock(times: &[u64]) -> impl FnMut() -> Duration + '_ {
    let mut times = times.iter();
    move || Duration::from_millis(*times.next().expect("the series read the clock once more"))
}

fn found(read: Result<Series, Lost>) -> Series {
    read.expect("the series has a result")
}

#[test]
fn a_series_over_an_unchanged_count_spans_its_whole_length() {
    let fixture = Fixture::new(512);
    stat(&fixture, 4242);
    let tick = Cell::new(0_u32);
    let read = series(
        &fixture.host,
        100 * MS,
        || 10 * MS * tick.get(),
        |pause| {
            assert_eq!(pause, 10 * MS);
            tick.set(tick.get() + 1);
            Ok(())
        },
    );
    assert_eq!(
        found(read),
        Series {
            readings: 10,
            elapsed: 100 * MS,
            starts: 0,
            longest: 100 * MS,
        }
    );
}

#[test]
fn a_series_ends_a_span_at_the_last_reading_ahead_of_a_moved_count() {
    let fixture = Fixture::new(512);
    stat(&fixture, 100);
    let tick = Cell::new(0_u32);
    let read = series(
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
            Ok(())
        },
    );
    assert_eq!(
        found(read),
        Series {
            readings: 10,
            elapsed: 100 * MS,
            starts: 3,
            longest: 30 * MS,
        }
    );
}

#[test]
fn the_longest_span_is_the_longest_measured_on_the_clock_and_not_the_last() {
    let fixture = Fixture::new(512);
    stat(&fixture, 100);
    let tick = Cell::new(0_u32);
    let times = [
        5, 15, 15, 35, 35, 45, 45, 75, 75, 85, 85, 95, 95, 105, 105, 115, 115,
    ];
    let read = series(&fixture.host, 105 * MS, clock(&times), |_| {
        tick.set(tick.get() + 1);
        match tick.get() {
            4 => stat(&fixture, 101),
            7 => stat(&fixture, 105),
            _ => {}
        }
        Ok(())
    });
    assert_eq!(
        found(read),
        Series {
            readings: 8,
            elapsed: 110 * MS,
            starts: 5,
            longest: 40 * MS,
        }
    );
}

#[test]
fn the_time_between_a_count_and_the_clock_s_reading_behind_it_is_in_no_span() {
    let fixture = Fixture::new(512);
    stat(&fixture, 100);
    let tick = Cell::new(0_u32);
    let times = [0, 10, 10, 20, 60, 70, 70, 80, 80, 90, 90, 100, 150];
    let read = series(&fixture.host, 100 * MS, clock(&times), |_| {
        tick.set(tick.get() + 1);
        if tick.get() == 3 {
            stat(&fixture, 101);
        }
        Ok(())
    });
    assert_eq!(
        found(read),
        Series {
            readings: 6,
            elapsed: 150 * MS,
            starts: 1,
            longest: 30 * MS,
        }
    );
}

#[test]
fn a_series_ends_with_its_own_error_where_a_reading_finds_no_count() {
    let fixture = Fixture::new(512);
    fixture.file("proc/stat", "cpu  1 2 3\nprocesses many\n");
    let tick = Cell::new(0_u32);
    let advance = || {
        tick.set(tick.get() + 1);
        10 * MS * tick.get()
    };
    assert!(matches!(
        series(&fixture.host, 100 * MS, advance, |_| Ok(())),
        Err(Lost::Unread)
    ));
    stat(&fixture, 7);
    let tick = Cell::new(0_u32);
    let lost = series(
        &fixture.host,
        100 * MS,
        || 10 * MS * tick.get(),
        |_| {
            tick.set(tick.get() + 1);
            if tick.get() == 3 {
                fixture.file("proc/stat", "cpu  1 2 3\n");
            }
            Ok(())
        },
    );
    assert!(matches!(lost, Err(Lost::Count(2))), "{lost:?}");
}

#[test]
fn a_refused_wait_ends_the_series_ahead_of_the_next_count() {
    let fixture = Fixture::new(512);
    stat(&fixture, 7);
    let tick = Cell::new(0_u32);
    let read = series(
        &fixture.host,
        100 * MS,
        || 10 * MS * tick.get(),
        |_| {
            tick.set(tick.get() + 1);
            if tick.get() == 2 {
                fixture.file("proc/stat", "cpu  1 2 3\n");
                return Err(io::Error::from(io::ErrorKind::PermissionDenied));
            }
            Ok(())
        },
    );
    match read {
        Err(Lost::Pause(error)) => assert_eq!(error.kind(), io::ErrorKind::PermissionDenied),
        other => panic!("the series answered {other:?}"),
    }
}

#[test]
fn a_stat_that_a_mount_covers_gives_no_count() {
    let fixture = Fixture::new(512);
    stat(&fixture, 7);
    fixture.mounts(STOCK);
    let tick = Cell::new(0_u32);
    let even = || 10 * MS * tick.get();
    let step = |_: Duration| -> io::Result<()> {
        tick.set(tick.get() + 1);
        Ok(())
    };
    assert_eq!(
        found(series(&fixture.host, 30 * MS, even, step)).readings,
        3
    );
    let covered = format!("{STOCK}tmpfs /proc/stat tmpfs rw 0 0\n");
    fixture.mounts(&covered);
    tick.set(0);
    assert!(matches!(
        series(&fixture.host, 30 * MS, even, step),
        Err(Lost::Unread)
    ));
    fixture.mounts(STOCK);
    tick.set(0);
    let later = series(&fixture.host, 30 * MS, even, |_| {
        tick.set(tick.get() + 1);
        if tick.get() == 2 {
            fixture.mounts(&covered);
        }
        Ok(())
    });
    assert!(matches!(later, Err(Lost::Count(1))), "{later:?}");
}

#[test]
fn a_stat_above_its_bound_gives_no_count_and_one_at_the_bound_gives_its_count() {
    let fixture = Fixture::new(512);
    let head = "processes 7\nintr";
    let fit = usize::try_from(STAT_BYTES).expect("the bound fits") - head.len();
    let tick = Cell::new(0_u32);
    let even = || 10 * MS * tick.get();
    let step = |_: Duration| -> io::Result<()> {
        tick.set(tick.get() + 1);
        Ok(())
    };
    fixture.file("proc/stat", &format!("{head}{}", " 0".repeat(fit / 2)));
    assert_eq!(found(series(&fixture.host, 10 * MS, even, step)).starts, 0);
    fixture.file("proc/stat", &format!("{head}{} ", " 0".repeat(fit / 2)));
    tick.set(0);
    assert!(matches!(
        series(&fixture.host, 10 * MS, even, step),
        Err(Lost::Unread)
    ));
}

#[test]
fn a_fifo_at_stat_gives_no_count_and_no_wait_for_a_writer() {
    let fixture = Fixture::new(512);
    let path = fixture.host.proc.join("stat");
    make_fifo(&path);
    let (sent, received) = mpsc::channel();
    std::thread::spawn(move || {
        let tick = Cell::new(0_u32);
        let read = series(
            &fixture.host,
            10 * MS,
            || 10 * MS * tick.get(),
            |_| {
                tick.set(tick.get() + 1);
                Ok(())
            },
        );
        let _ = sent.send((matches!(read, Err(Lost::Unread)), fixture));
    });
    let answered = received.recv_timeout(Duration::from_secs(60));
    if answered.is_err() {
        let _ = fs::OpenOptions::new()
            .write(true)
            .custom_flags(libc::O_NONBLOCK)
            .open(&path);
    }
    let (unread, _fixture) = answered.expect("the series waited for a writer of the FIFO");
    assert!(unread, "the series took a count from a FIFO");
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

/// A report's `span:` line is the one its two printed figures give by the rule a reader applies to them, and each
/// figure bounds what it stands for on its own side: the span is cut down to a whole millisecond and the window
/// raised to one. The times are ones whose window is no whole millisecond, 42.897 s among them, whose window is
/// 142.99 ms. A report that printed that window cut down, as 142 ms, beside a line judged on the finer value
/// would print `below the window` over a span of 142 ms and a window of 142 ms, and `between` over 285 ms and
/// 142 ms.
#[test]
fn a_report_s_span_line_follows_from_the_two_figures_it_prints() {
    let figure = |line: &str, head: &str| -> u64 {
        let digits = line
            .strip_prefix(head)
            .expect("the line opens as the report's line does");
        let digits = digits
            .split(' ')
            .next()
            .expect("a figure stands behind the head");
        digits.parse().expect("the figure is a whole number")
    };
    for ran_ms in [30_000_u64, 42_897, 44_100, 44_200, 85_797, 999_999_999] {
        for longest_us in (0..=700_000_u64).step_by(137) {
            let series = Series {
                readings: 491,
                elapsed: Duration::from_millis(5_006),
                starts: 54,
                longest: Duration::from_micros(longest_us),
            };
            let report = series.report(Duration::from_millis(ran_ms));
            let lines: Vec<&str> = report.lines().collect();
            let longest = figure(lines[1], "longest span with no start: ");
            let window = figure(lines[2], "window: ");
            assert!(
                longest * 1000 <= longest_us && longest_us < (longest + 1) * 1000,
                "{longest} ms is no span of {longest_us} us cut down"
            );
            assert!(
                (window - 1) * 300 < ran_ms && ran_ms <= window * 300,
                "{window} ms is no window of {ran_ms} ms raised"
            );
            let span = if longest >= 2 * window {
                "span: at twice the window or above"
            } else if longest < window {
                "span: below the window"
            } else {
                "span: between the window and twice the window"
            };
            assert_eq!(lines[3], span, "{longest} ms against {window} ms");
        }
    }
    let of = |longest_us: u64| Series {
        readings: 491,
        elapsed: Duration::from_millis(5_006),
        starts: 54,
        longest: Duration::from_micros(longest_us),
    };
    let ran = Duration::from_millis(42_897);
    assert_eq!(
        of(142_700).report(ran),
        "series: 491 readings over 5006 ms, 54 starts\n\
         longest span with no start: 142 ms\n\
         window: 143 ms, the 42897 ms the command ran over 300\n\
         span: below the window\n"
    );
    for (longest_us, span) in [
        (142_999, Span::Below),
        (143_000, Span::Between),
        (285_999, Span::Between),
        (286_000, Span::Twice),
    ] {
        assert_eq!(of(longest_us).span(ran), span, "{longest_us} us");
    }
    // The window is raised from the whole time: 300 ms and one nanosecond over 300 is above one millisecond,
    // so a span of one millisecond stands below it. A quotient cut to whole nanoseconds ahead of the raise reads
    // one millisecond, and that span as no shorter than its window.
    assert_eq!(of(1_000).span(Duration::new(0, 300_000_001)), Span::Below);
}
