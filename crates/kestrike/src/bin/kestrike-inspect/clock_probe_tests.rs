//! The word's decisions, over words and readings the cases write out and a clock that only the cases move: the
//! lines `report` prints with the exit status they stand for, how long `take` goes on reading, what `words`
//! takes from a command line, the wait that `wait` builds from it, and the report `reported` writes over two
//! inputs that give nothing.

use std::cell::{Cell, RefCell};
use std::ffi::OsString;
use std::path::Path;
use std::time::Duration;

use kestrike::storage::portable::{
    DEFAULT_MARKER, DEFAULT_SEGMENT, MarkerRead, Reading, SegmentV2Inputs,
};
use kestrike::storage::{ClockScale, SegmentV2, Trust, Untrusted};

use crate::clock_probe::{PAUSE, Taken, Wait, report, reported, take, wait, words};

/// The width the cases give the word, in nanoseconds.
const WIDTH: u64 = 1_000_000;
const EARLIEST: u64 = 1_700_000_000_000_000_000;

fn trusted(width: u64) -> Reading {
    Reading {
        earliest: EARLIEST,
        latest: EARLIEST + width,
        trust: Trust::Trusted,
    }
}

fn inputs(snapshot: bool, marker: MarkerRead) -> SegmentV2Inputs {
    SegmentV2Inputs {
        opened: true,
        snapshot,
        marker,
    }
}

/// One reading, taken at the run's start.
fn once(reading: Reading) -> Taken {
    Taken {
        reading,
        readings: 1,
        waited: Duration::ZERO,
    }
}

const PASSING: SegmentV2Inputs = SegmentV2Inputs {
    opened: true,
    snapshot: true,
    marker: MarkerRead::Equal,
};

/// A trusted reading exactly as wide as the given width, behind a snapshot and an equal marker, is the one report
/// that ends 0, and its three lines are exact.
#[test]
fn a_trusted_reading_inside_the_width_behind_two_passing_reads_ends_0() {
    let (lines, status) = report(PASSING, &once(trusted(WIDTH)), WIDTH);
    assert_eq!(
        lines,
        "read=1 readable\nread=2 equal\nread=3 trust=trusted cause=none earliest=1700000000000000000 latest=1700000000001000000 width=inside readings=1 waited-ms=0\n"
    );
    assert_eq!(status, 0);
    // A narrower reading lies inside the width as well.
    let (lines, status) = report(PASSING, &once(trusted(WIDTH - 1)), WIDTH);
    assert!(lines.contains(" width=inside "), "{lines}");
    assert_eq!(status, 0);
}

/// A trusted reading one nanosecond wider than the given width ends 1 and prints its bounds as trusted. So does
/// a trusted reading whose bounds stand out of order, which has no width to lie inside the given one.
#[test]
fn a_trusted_reading_wider_than_the_width_ends_1() {
    let (lines, status) = report(PASSING, &once(trusted(WIDTH + 1)), WIDTH);
    assert_eq!(
        lines,
        "read=1 readable\nread=2 equal\nread=3 trust=trusted cause=none earliest=1700000000000000000 latest=1700000000001000001 width=wider readings=1 waited-ms=0\n"
    );
    assert_eq!(status, 1);
    let inverted = Reading {
        earliest: EARLIEST + 1,
        latest: EARLIEST,
        trust: Trust::Trusted,
    };
    let (lines, status) = report(PASSING, &once(inverted), WIDTH);
    assert!(lines.contains(" width=wider "), "{lines}");
    assert_eq!(status, 1);
}

/// The reading an AArch64 reader gives behind a writer's update, `UnorderedWriter`, ends 1 beside two passing
/// reads, under its variant name and with no width judged.
#[test]
fn an_unordered_writer_s_reading_ends_1_beside_two_passing_reads() {
    let reading = Reading::untrusted(Untrusted::UnorderedWriter);
    let (lines, status) = report(PASSING, &once(reading), WIDTH);
    assert_eq!(
        lines,
        "read=1 readable\nread=2 equal\nread=3 trust=untrusted cause=UnorderedWriter earliest=0 latest=0 width=unjudged readings=1 waited-ms=0\n"
    );
    assert_eq!(status, 1);
}

/// Reads 1 and 2 are judged by themselves: a trusted reading inside the width ends 1 where the segment gave no
/// snapshot or the marker device gave no equal marker, and each answer prints its own word.
#[test]
fn a_failed_first_or_second_read_ends_1_whatever_the_reading() {
    for (snapshot, marker, first, second) in [
        (false, MarkerRead::Unjudged, "unreadable", "unjudged"),
        (false, MarkerRead::Unreadable, "unreadable", "unreadable"),
        (true, MarkerRead::Unreadable, "readable", "unreadable"),
        (true, MarkerRead::Mismatch, "readable", "mismatch"),
    ] {
        let (lines, status) = report(inputs(snapshot, marker), &once(trusted(1)), WIDTH);
        let expected = format!("read=1 {first}\nread=2 {second}\nread=3 trust=trusted ");
        assert!(lines.starts_with(&expected), "{lines}");
        assert_eq!(status, 1, "{lines}");
    }
}

/// The third line counts the readings and prints the time waited in whole milliseconds.
#[test]
fn the_report_prints_the_count_of_readings_and_the_whole_milliseconds_waited() {
    let taken = Taken {
        reading: Reading::untrusted(Untrusted::NoWriterUpdate),
        readings: 7,
        waited: Duration::from_micros(2_345_999),
    };
    let (lines, status) = report(PASSING, &taken, WIDTH);
    assert!(
        lines.ends_with(
            "read=3 trust=untrusted cause=NoWriterUpdate earliest=0 latest=0 width=unjudged readings=7 waited-ms=2345\n"
        ),
        "{lines}"
    );
    assert_eq!(status, 1);
}

/// Runs `take` over `script`, one reading a call with the last one repeated, and a clock that only the pauses
/// move. Returns what `take` returned and each pause it asked for.
fn taken(wait: Wait, script: &[Reading]) -> (Taken, Vec<Duration>) {
    oversleeping(wait, script, Duration::ZERO)
}

/// [`taken`] with pauses that each last `late` longer than the time they are asked for.
fn oversleeping(wait: Wait, script: &[Reading], late: Duration) -> (Taken, Vec<Duration>) {
    let clock = Cell::new(Duration::ZERO);
    let pauses = RefCell::new(Vec::new());
    let mut at = 0;
    let taken = take(
        &wait,
        || {
            let reading = script[at.min(script.len() - 1)];
            at += 1;
            reading
        },
        || clock.get(),
        |pause| {
            clock.set(clock.get() + pause + late);
            pauses.borrow_mut().push(pause);
        },
    );
    assert_eq!(taken.readings, at as u64, "each reading taken is counted");
    (taken, pauses.into_inner())
}

fn waiting(bound: Duration) -> Wait {
    Wait {
        ordered: true,
        opened: true,
        max_uncertainty_ns: WIDTH,
        bound,
    }
}

/// Inside its bound a wait ends at the first trusted reading no wider than the width: an untrusted reading and a
/// wider trusted one are each followed by one pause and another reading.
#[test]
fn a_wider_trusted_reading_does_not_end_the_wait_and_one_inside_the_width_does() {
    let script = [
        Reading::untrusted(Untrusted::NoWriterUpdate),
        trusted(WIDTH + 1),
        trusted(WIDTH),
        Reading::untrusted(Untrusted::Stale),
    ];
    let (taken, pauses) = taken(waiting(Duration::from_secs(1)), &script);
    assert_eq!(
        taken,
        Taken {
            reading: trusted(WIDTH),
            readings: 3,
            waited: 2 * PAUSE,
        }
    );
    assert_eq!(pauses, [PAUSE, PAUSE]);
}

/// A wait with no such reading ends with the reading taken at its bound, the last of the run's readings: the
/// last pause is cut to the time left, and no reading follows the bound.
#[test]
fn a_wait_with_no_passing_reading_ends_with_the_reading_taken_at_its_bound() {
    let bound = 2 * PAUSE + PAUSE / 2;
    let floor = Reading::untrusted(Untrusted::NoWriterUpdate);
    let script = [floor, floor, floor, trusted(WIDTH + 1)];
    let (taken, pauses) = taken(waiting(bound), &script);
    assert_eq!(
        taken,
        Taken {
            reading: script[3],
            readings: 4,
            waited: bound,
        }
    );
    assert_eq!(pauses, [PAUSE, PAUSE, PAUSE / 2]);
}

/// A reading that ends past the bound earns nothing: behind a pause that oversleeps, a trusted reading inside
/// the width is counted, the run stands on the reading before it, and the report ends 1. The same reading
/// taken first stands whatever the bound, as a run with a bound of zero needs.
#[test]
fn a_reading_that_ends_past_the_bound_is_no_verdict_inside_the_wait() {
    let floor = Reading::untrusted(Untrusted::NoWriterUpdate);
    let script = [floor, trusted(WIDTH)];
    let (late, pauses) = oversleeping(waiting(2 * PAUSE), &script, 3 * PAUSE);
    assert_eq!(
        late,
        Taken {
            reading: floor,
            readings: 2,
            waited: 4 * PAUSE,
        }
    );
    assert_eq!(pauses, [PAUSE]);
    assert_eq!(report(PASSING, &late, WIDTH).1, 1);
    let clock = Cell::new(3 * PAUSE);
    let first = take(
        &waiting(2 * PAUSE),
        || trusted(WIDTH),
        || clock.get(),
        |_| panic!("a first reading that stands is followed by no pause"),
    );
    assert_eq!(
        first,
        Taken {
            reading: trusted(WIDTH),
            readings: 1,
            waited: 3 * PAUSE,
        }
    );
    assert_eq!(report(PASSING, &first, WIDTH).1, 0);
}

/// No wait applies on a target whose reader trusts no reading, or where an input did not open: one reading is
/// taken and no pause, however long the bound, and a passing reading that would follow is never read.
#[test]
fn one_reading_is_taken_where_no_wait_applies() {
    let script = [Reading::untrusted(Untrusted::Missing), trusted(WIDTH)];
    for (ordered, opened) in [(false, true), (true, false), (false, false)] {
        let wait = Wait {
            ordered,
            opened,
            ..waiting(Duration::from_secs(3_600))
        };
        let (taken, pauses) = taken(wait, &script);
        assert_eq!(taken, once(script[0]), "ordered {ordered}, opened {opened}");
        assert_eq!(pauses, [], "ordered {ordered}, opened {opened}");
    }
}

/// A bound of zero takes one reading where a wait applies as well.
#[test]
fn a_bound_of_zero_takes_one_reading() {
    let script = [
        Reading::untrusted(Untrusted::NoWriterUpdate),
        trusted(WIDTH),
    ];
    let (taken, pauses) = taken(waiting(Duration::ZERO), &script);
    assert_eq!(taken, once(script[0]));
    assert_eq!(pauses, []);
}

/// With no path the word takes the reader's two default paths, the paths the command for an owner host leaves
/// out; a path it is given is taken as given; each scale's word names its scale; each count is the word's own;
/// and the run's wait is built from those words.
#[test]
fn the_words_take_the_reader_s_default_paths_and_each_scale_by_its_word() {
    let parsed = |more: &[&str], scale: &str| {
        let settings = [
            "--read-attempts",
            "4",
            "--bracket-limit-ns",
            "5",
            "--max-uncertainty-ns",
            "6",
            "--wait-ms",
            "7",
            "--scale",
            scale,
        ];
        let args = more.iter().chain(&settings).map(OsString::from);
        words(args).unwrap_or_else(|refusal| panic!("{refusal}"))
    };
    let defaults = parsed(&[], "utc-stepped");
    assert_eq!(defaults.segment, Path::new(DEFAULT_SEGMENT));
    assert_eq!(defaults.marker, Path::new(DEFAULT_MARKER));
    assert_eq!(defaults.scale, ("utc-stepped", ClockScale::UtcStepped));
    assert_eq!(
        (
            defaults.read_attempts,
            defaults.bracket_limit_ns,
            defaults.max_uncertainty_ns,
            defaults.wait_ms
        ),
        (4, 5, 6, 7)
    );
    let given = parsed(&["--marker", "/b", "--segment", "/a"], "utc-smeared");
    assert_eq!(given.segment, Path::new("/a"));
    assert_eq!(given.marker, Path::new("/b"));
    assert_eq!(given.scale, ("utc-smeared", ClockScale::UtcSmeared));
    // The run's wait is the words' own: the bound in milliseconds, the width, what the reader says of its two
    // inputs, and x86-64 as the one target on which a wait applies.
    for (arch, ordered) in [("x86_64", true), ("aarch64", false)] {
        for opened in [true, false] {
            assert_eq!(
                wait(&defaults, opened, arch),
                Wait {
                    ordered,
                    opened,
                    max_uncertainty_ns: 6,
                    bound: Duration::from_millis(7),
                }
            );
        }
    }
}

/// A run over two inputs that opened and give nothing waits to its bound on x86-64 and takes one reading on
/// AArch64; over an input that did not open it takes one reading on x86-64 as well. `/dev/null` opens and gives
/// no byte, so every reading is `Missing`, and no path under it opens; the clock is the case's own and only the
/// pauses move it. The report holds the first line with the paths and the target's name, each read as the
/// reader gave it, and the count of readings behind the pauses the run asked for.
#[test]
fn a_run_over_two_opened_inputs_waits_to_its_bound_on_x86_64_alone() {
    let waited: &[Duration] = &[PAUSE, PAUSE, PAUSE / 2];
    for (arch, marker, expected, counts) in [
        ("x86_64", "/dev/null", waited, "readings=4 waited-ms=25"),
        ("aarch64", "/dev/null", &[][..], "readings=1 waited-ms=0"),
        (
            "x86_64",
            "/dev/null/absent",
            &[][..],
            "readings=1 waited-ms=0",
        ),
    ] {
        let settings = format!(
            "--segment /dev/null --marker {marker} --scale utc-smeared --read-attempts 4 --bracket-limit-ns 1000000 --max-uncertainty-ns 6 --wait-ms 25"
        );
        let words = words(settings.split(' ').map(OsString::from))
            .unwrap_or_else(|refusal| panic!("{refusal}"));
        let reader = SegmentV2::open(
            &words.segment,
            &words.marker,
            words.scale.1,
            words.read_attempts,
            words.bracket_limit_ns,
        )
        .unwrap();
        let clock = Cell::new(Duration::ZERO);
        let pauses = RefCell::new(Vec::new());
        let mut out = Vec::new();
        let status = reported(
            &words,
            reader,
            arch,
            &mut out,
            || clock.get(),
            |pause| {
                clock.set(clock.get() + pause);
                pauses.borrow_mut().push(pause);
            },
        )
        .unwrap();
        assert_eq!(status, 1, "{arch} {marker}");
        assert_eq!(pauses.into_inner(), expected, "{arch} {marker}");
        assert_eq!(
            String::from_utf8(out).unwrap(),
            format!(
                "clock-probe segment=\"/dev/null\" marker=\"{marker}\" scale=utc-smeared read-attempts=4 bracket-limit-ns=1000000 max-uncertainty-ns=6 wait-ms=25 arch={arch}\nread=1 unreadable\nread=2 unreadable\nread=3 trust=untrusted cause=Missing earliest=0 latest=0 width=unjudged {counts}\n"
            )
        );
    }
}
