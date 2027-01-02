use std::cell::{Cell, RefCell};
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
        5, 5, 15, 15, 35, 35, 45, 45, 75, 75, 85, 85, 95, 95, 105, 105, 115, 115,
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
    let times = [0, 0, 10, 10, 20, 60, 70, 70, 80, 80, 90, 90, 100, 150];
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

/// A host on which time passes and tasks start inside the readings of the clock alone, and in the pauses, in
/// which no task starts. `log` holds the instant of each start.
struct Slow<'f> {
    fixture: &'f Fixture,
    now: Cell<Duration>,
    log: RefCell<Vec<Duration>>,
}

impl Slow<'_> {
    /// Passes `span` with `tasks` starts at even distances, the last at its end.
    fn pass(&self, (span, tasks): (Duration, u32)) {
        let began = self.now.get();
        let mut log = self.log.borrow_mut();
        log.extend((1..=tasks).map(|task| began + span * task / tasks));
        self.now.set(began + span);
        stat(self.fixture, 100 + log.len() as u64);
    }
}

#[test]
fn the_printed_time_holds_every_reported_start_and_the_printed_span_none() {
    const STILL: (Duration, u32) = (Duration::ZERO, 0);
    // For each reading of the clock, what passes ahead of its instant and behind it.
    type Turn = [(Duration, u32); 2];
    let rows: [(&str, &[Turn]); 3] = [
        (
            "ten tasks start ahead of each of the first two instants",
            &[[(1000 * MS, 10), (500 * MS, 1)]; 2],
        ),
        (
            "one task starts behind the first instant",
            &[[STILL, (500 * MS, 1)]],
        ),
        (
            "one task starts inside the first millisecond, and the series takes a part of a millisecond more",
            &[
                [STILL; 2],
                [
                    (Duration::from_micros(200), 1),
                    (Duration::from_micros(300), 0),
                ],
            ],
        ),
    ];
    for (name, turns) in rows {
        let fixture = Fixture::new(512);
        let host = Slow {
            fixture: &fixture,
            now: Cell::default(),
            log: RefCell::default(),
        };
        host.pass(STILL);
        let (mut turns, instants) = (turns.iter(), RefCell::new(Vec::new()));
        let elapsed = || {
            let [ahead, behind] = *turns.next().unwrap_or(&[STILL; 2]);
            host.pass(ahead);
            let instant = host.now.get();
            host.pass(behind);
            instants.borrow_mut().push(instant);
            instant
        };
        let pause = |span| {
            host.pass((span, 0));
            Ok(())
        };
        let read = found(series(&fixture.host, 1000 * MS, elapsed, pause));
        let report = read.report(300 * MS);
        let [_, printed, starts, longest, ..] = numbers(&report)[..] else {
            panic!("{name}: {report}");
        };
        let [printed, longest] = [printed, longest].map(Duration::from_millis);
        let (log, instants) = (host.log.borrow(), instants.borrow());
        let end = *instants.last().expect("the series read the clock");
        let inside = (log.iter())
            .filter(|start| end.saturating_sub(printed) < **start && **start <= end)
            .count();
        // Each count stands between two instants. A start behind the second instant of the first count and ahead of the
        // first instant of the last one moved a count.
        let counts = instants.as_chunks::<2>().0;
        let (first, last) = (counts[0], counts[counts.len() - 1]);
        let counted = (log.iter())
            .filter(|start| first[1] < **start && **start <= last[0])
            .count();
        assert!(
            (counted as u64..=inside as u64).contains(&starts),
            "{name}: {report} {inside} starts stand in the printed time, and {counted} moved a count"
        );
        assert!(
            read.elapsed <= printed && printed < read.elapsed + MS,
            "{name}: {report} {read:?}"
        );
        let bounds = [&[Duration::ZERO], log.as_slice(), &[end]].concat();
        let quiet = bounds
            .windows(2)
            .map(|pair| pair[1].saturating_sub(pair[0]));
        let quiet = quiet.max().expect("two bounds");
        // Two counts with no start from ahead of the one to behind the other are equal, so a span joins them.
        let still = |from: &[Duration; 2], to: &[Duration; 2]| {
            !(log.iter()).any(|start| from[0] < *start && *start <= to[1])
        };
        let joined = (counts.iter().enumerate())
            .flat_map(|(at, from)| counts[at + 1..].iter().map(move |to| (from, to)))
            .filter(|(from, to)| still(from, to))
            .map(|(from, to)| to[0].saturating_sub(from[1]));
        let joined = joined.max().expect("two counts with no start between them");
        assert!(
            joined < longest + MS && longest <= quiet,
            "{name}: {report} the host was quiet for {quiet:?} at the longest, and {joined:?} of it between two \
             equal counts"
        );
    }
}

/// The whole numbers of `text`, in order.
fn numbers(text: &str) -> Vec<u64> {
    text.split(|letter: char| !letter.is_ascii_digit())
        .filter_map(|digits| digits.parse().ok())
        .collect()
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

/// A command of 31 s has a window of 103,333,333 and a third nanoseconds, and twice that is 206,666,666 and two
/// thirds.
#[test]
fn a_span_a_part_of_a_nanosecond_short_of_a_bound_stands_below_it() {
    for (longest, span) in [
        (103_333_333, Span::Below),
        (103_333_334, Span::Between),
        (206_666_666, Span::Between),
        (206_666_667, Span::Twice),
    ] {
        let series = Series {
            readings: 1,
            elapsed: Duration::from_secs(20),
            starts: 1,
            longest: Duration::from_nanos(longest),
        };
        assert_eq!(series.span(Duration::from_secs(31)), span, "{longest} ns");
    }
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
