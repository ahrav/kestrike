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

/// A span and a window that read alike in whole milliseconds stand on two
/// sides of the window's bound, and each report prints the numbers its
/// verdict compared. The command ran 30,899 ms, so a window is 30,899 / 300
/// = 102.99666… ms, which a `Duration` cuts to 102,996,666 ns. A span of
/// 102,204,166 ns is below that window; a span of 102,996,666 ns is the
/// window itself, which is not below it and is below twice it. In whole
/// milliseconds each span and the window read 102.
#[test]
fn a_span_and_a_window_alike_in_whole_milliseconds_print_the_numbers_their_verdict_compared() {
    let ran = Duration::from_millis(30_899);
    let of = |longest: u64| Series {
        readings: 196,
        elapsed: Duration::from_millis(2004),
        starts: 46,
        longest: Duration::from_nanos(longest),
    };
    assert_eq!(
        of(102_204_166).report(ran),
        "series: 196 readings over 2004 ms, 46 starts\n\
         longest span with no start: 102.204166 ms\n\
         window: 102.996666 ms, the 30899 ms the command ran over 300\n\
         span: below the window\n"
    );
    assert_eq!(
        of(102_996_666).report(ran),
        "series: 196 readings over 2004 ms, 46 starts\n\
         longest span with no start: 102.996666 ms\n\
         window: 102.996666 ms, the 30899 ms the command ran over 300\n\
         span: between the window and twice the window\n"
    );
}

/// The span's line prints a part of a millisecond as digits behind a
/// point, to the last digit that is not 0, with each 0 ahead of it kept:
/// 204,166 ns are 0.204166 ms, 10,000 ns are 0.01 ms, 500 ns are 0.0005 ms
/// and 1 ns is 0.000001 ms. A span of whole milliseconds prints no point.
#[test]
fn the_span_s_line_prints_a_part_of_a_millisecond_to_its_last_digit_that_is_not_0() {
    let line = |longest: u64| {
        let series = Series {
            readings: 1811,
            elapsed: Duration::from_millis(20_005),
            starts: 1021,
            longest: Duration::from_nanos(longest),
        };
        let report = series.report(Duration::from_millis(44_100));
        report.lines().nth(1).map(str::to_owned)
    };
    for (longest, printed) in [
        (994_000_000, "longest span with no start: 994 ms"),
        (102_204_166, "longest span with no start: 102.204166 ms"),
        (100_010_000, "longest span with no start: 100.01 ms"),
        (100_000_500, "longest span with no start: 100.0005 ms"),
        (1, "longest span with no start: 0.000001 ms"),
    ] {
        assert_eq!(line(longest).as_deref(), Some(printed), "{longest} ns");
    }
}

/// The window's line prints the window and the time the command ran in
/// the span's form, so the printed window is the printed time over 300,
/// cut to a whole nanosecond: 44,100 ms over 300 are 147 ms; 30,899 ms
/// over 300 are 102.99666… ms, cut to 102.996666 ms; and 30,003,000,300 ns,
/// which are 30,003.0003 ms, over 300 are 100,010,001 ns, which are
/// 100.010001 ms.
#[test]
fn the_window_s_line_prints_the_window_and_the_time_it_divides_to_the_nanosecond() {
    let line = |ran: u64| {
        let series = Series {
            readings: 1811,
            elapsed: Duration::from_millis(20_005),
            starts: 1021,
            longest: Duration::from_millis(994),
        };
        let report = series.report(Duration::from_nanos(ran));
        report.lines().nth(2).map(str::to_owned)
    };
    for (ran, printed) in [
        (
            44_100_000_000,
            "window: 147 ms, the 44100 ms the command ran over 300",
        ),
        (
            30_899_000_000,
            "window: 102.996666 ms, the 30899 ms the command ran over 300",
        ),
        (
            30_003_000_300,
            "window: 100.010001 ms, the 30003.0003 ms the command ran over 300",
        ),
    ] {
        assert_eq!(line(ran).as_deref(), Some(printed), "{ran} ns");
    }
}
