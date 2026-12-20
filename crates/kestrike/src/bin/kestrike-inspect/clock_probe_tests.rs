//! The word's decisions, over words and readings the cases write out and a clock that only the cases move: the
//! lines `report` prints with the exit status they stand for, how long `take` goes on reading, what `words`
//! takes from a command line, the wait that `wait` builds from it, and the report `reported` writes over two
//! inputs that give nothing and over a fresh segment that the case writes behind the reader's construction.

use std::cell::{Cell, RefCell};
use std::ffi::OsString;
use std::io::{self, Write};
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
        late: false,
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
/// snapshot or the marker device gave no equal marker, and each answer prints its own word. The last row is an
/// answer the reader never gives, an equal marker with no snapshot: it ends 1 by read 1 alone.
#[test]
fn a_failed_first_or_second_read_ends_1_whatever_the_reading() {
    for (snapshot, marker, first, second) in [
        (false, MarkerRead::Unjudged, "unreadable", "unjudged"),
        (false, MarkerRead::Unreadable, "unreadable", "unreadable"),
        (true, MarkerRead::Unreadable, "readable", "unreadable"),
        (true, MarkerRead::Mismatch, "readable", "mismatch"),
        (false, MarkerRead::Equal, "unreadable", "equal"),
    ] {
        let (lines, status) = report(inputs(snapshot, marker), &once(trusted(1)), WIDTH);
        let expected = format!("read=1 {first}\nread=2 {second}\nread=3 trust=trusted ");
        assert!(lines.starts_with(&expected), "{lines}");
        assert_eq!(status, 1, "{lines}");
    }
}

/// The third line counts the readings and prints the time waited in whole milliseconds; the time of a run that
/// ended past its bound is rounded up.
#[test]
fn the_report_prints_the_count_of_readings_and_the_whole_milliseconds_waited() {
    let taken = Taken {
        reading: Reading::untrusted(Untrusted::NoWriterUpdate),
        readings: 7,
        waited: Duration::from_micros(2_345_999),
        late: false,
    };
    let (lines, status) = report(PASSING, &taken, WIDTH);
    assert!(
        lines.ends_with(
            "read=3 trust=untrusted cause=NoWriterUpdate earliest=0 latest=0 width=unjudged readings=7 waited-ms=2345\n"
        ),
        "{lines}"
    );
    let late = Taken {
        waited: Duration::from_micros(2_345_001),
        late: true,
        ..taken
    };
    let (lines, _) = report(PASSING, &late, WIDTH);
    assert!(lines.ends_with(" readings=7 waited-ms=2346\n"), "{lines}");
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
            late: false,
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
            late: false,
        }
    );
    assert_eq!(pauses, [PAUSE, PAUSE, PAUSE / 2]);
}

/// Where the bound is above zero, no reading starts past it and a reading that ends past it earns nothing, the
/// first included; each such run is late. Behind a pause that ends past the bound the run takes no further
/// reading and stands on the one before.
/// A reading that itself outlasts the bound is counted, and the run stands on the reading before it, though it
/// is trusted inside the width. A first reading is timed at its end, so the case's first reading moves the clock
/// itself: one that ends past the bound, as behind a slow open, is the reading the run stands on, it is late,
/// the report prints it with a waited time above the bound, and ends 1; one that ends at the bound itself ended
/// inside the wait and ends 0. At a bound of zero the first reading stands however late and ends 0.
#[test]
fn a_reading_that_ends_past_the_bound_is_no_verdict_inside_the_wait() {
    let floor = Reading::untrusted(Untrusted::NoWriterUpdate);
    let script = [floor, trusted(WIDTH)];
    let (overslept, pauses) = oversleeping(waiting(2 * PAUSE), &script, 3 * PAUSE);
    assert_eq!(
        overslept,
        Taken {
            reading: floor,
            readings: 1,
            waited: 4 * PAUSE,
            late: true,
        }
    );
    assert_eq!(pauses, [PAUSE]);
    assert_eq!(report(PASSING, &overslept, WIDTH).1, 1);
    let clock = Cell::new(Duration::ZERO);
    let mut reads = 0;
    let outlasted = take(
        &waiting(2 * PAUSE),
        || {
            reads += 1;
            if reads == 1 {
                return floor;
            }
            clock.set(clock.get() + 3 * PAUSE);
            trusted(WIDTH)
        },
        || clock.get(),
        |pause| clock.set(clock.get() + pause),
    );
    assert_eq!(
        outlasted,
        Taken {
            reading: floor,
            readings: 2,
            waited: 4 * PAUSE,
            late: true,
        }
    );
    assert_eq!(report(PASSING, &outlasted, WIDTH).1, 1);
    let past = 2 * PAUSE + Duration::from_nanos(1);
    let first = |bound: Duration, ends: Duration| {
        let clock = Cell::new(Duration::ZERO);
        take(
            &waiting(bound),
            || {
                clock.set(ends);
                trusted(WIDTH)
            },
            || clock.get(),
            |_| panic!("a first reading that stands is followed by no pause"),
        )
    };
    let late = first(2 * PAUSE, past);
    assert_eq!(
        late,
        Taken {
            reading: trusted(WIDTH),
            readings: 1,
            waited: past,
            late: true,
        }
    );
    let (lines, status) = report(PASSING, &late, WIDTH);
    assert!(
        lines.ends_with(" width=inside readings=1 waited-ms=21\n"),
        "{lines}"
    );
    assert_eq!(status, 1);
    let at = first(2 * PAUSE, 2 * PAUSE);
    assert_eq!(
        at,
        Taken {
            reading: trusted(WIDTH),
            readings: 1,
            waited: 2 * PAUSE,
            late: false,
        }
    );
    let (lines, status) = report(PASSING, &at, WIDTH);
    assert!(
        lines.ends_with(" width=inside readings=1 waited-ms=20\n"),
        "{lines}"
    );
    assert_eq!(status, 0);
    let alone = first(Duration::ZERO, past);
    assert!(!alone.late);
    assert_eq!(report(PASSING, &alone, WIDTH).1, 0);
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

/// A report's bytes, which a case reads while the run that writes them is under way.
struct Shared<'a>(&'a RefCell<Vec<u8>>);

impl Write for Shared<'_> {
    fn write(&mut self, bytes: &[u8]) -> io::Result<usize> {
        self.0.borrow_mut().extend_from_slice(bytes);
        Ok(bytes.len())
    }

    fn flush(&mut self) -> io::Result<()> {
        Ok(())
    }
}

/// A run over two inputs that opened and give nothing waits to its bound on x86-64 and takes one reading on
/// AArch64; over an input that did not open it takes one reading on x86-64 as well. `/dev/null` opens and gives
/// no byte, so every reading is `Missing`, and no path under it opens; the clock is the case's own and only the
/// pauses move it. The report holds the first line with the paths and the target's name, each read as the
/// reader gave it, and the count of readings behind the pauses the run asked for. The first line is written
/// ahead of the first reading and the three reads behind the last: at each sample of the run's clock, the first
/// of which follows the first reading, the report holds the first line alone.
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
        let out = RefCell::new(Vec::new());
        let held = RefCell::new(Vec::new());
        let status = reported(
            &words,
            reader,
            arch,
            &mut Shared(&out),
            || {
                held.borrow_mut().push(out.borrow().clone());
                clock.get()
            },
            |pause| {
                clock.set(clock.get() + pause);
                pauses.borrow_mut().push(pause);
            },
        )
        .unwrap();
        assert_eq!(status, 1, "{arch} {marker}");
        assert_eq!(pauses.into_inner(), expected, "{arch} {marker}");
        let first = format!(
            "clock-probe segment=\"/dev/null\" marker=\"{marker}\" scale=utc-smeared read-attempts=4 bracket-limit-ns=1000000 max-uncertainty-ns=6 wait-ms=25 arch={arch}\n"
        );
        let held = held.into_inner();
        assert!(
            !held.is_empty() && held.iter().all(|report| *report == first.as_bytes()),
            "{arch} {marker}: the first line stands alone from the first reading to the last"
        );
        assert_eq!(
            String::from_utf8(out.into_inner()).unwrap(),
            format!(
                "{first}read=1 unreadable\nread=2 unreadable\nread=3 trust=untrusted cause=Missing earliest=0 latest=0 width=unjudged {counts}\n"
            )
        );
    }
}

/// The monotonic clock's sample, in nanoseconds since its origin.
#[allow(
    clippy::disallowed_methods,
    reason = "the case stamps a segment for the production reader, which compares it with the host's own monotonic clock: the use lies outside simulation"
)]
fn monotonic_ns() -> u64 {
    let mut sample = libc::timespec {
        tv_sec: 0,
        tv_nsec: 0,
    };
    // SAFETY: `sample` is a valid `timespec`, which the call writes and nothing else reads meanwhile.
    let read = unsafe { libc::clock_gettime(libc::CLOCK_MONOTONIC, &raw mut sample) };
    assert_eq!(read, 0, "the monotonic clock reads");
    u64::try_from(sample.tv_sec).unwrap() * 1_000_000_000 + u64::try_from(sample.tv_nsec).unwrap()
}

/// The 80 bytes of a protocol v2 segment behind an update of the daemon at the monotonic instant `as_of`:
/// generation 4, void an hour behind `as_of`, a bound of 500 µs, the marker `MARKER`, a drift rate of zero,
/// the status synchronized and disruption support on. A trusted reading of it is twice the bound wide.
fn fresh_segment(as_of: u64) -> Vec<u8> {
    let mut bytes = vec![0; 80];
    bytes[..8].copy_from_slice(&[0x4E, 0x5A, 0x4D, 0x41, 0x00, 0x02, 0x42, 0x43]);
    bytes[8..12].copy_from_slice(&80u32.to_le_bytes());
    bytes[12..14].copy_from_slice(&2u16.to_le_bytes());
    bytes[14..16].copy_from_slice(&4u16.to_le_bytes());
    let void_after = as_of + 3_600_000_000_000;
    for (at, instant) in [(16, as_of), (32, void_after)] {
        bytes[at..at + 8].copy_from_slice(&(instant / 1_000_000_000).to_le_bytes());
        bytes[at + 8..at + 16].copy_from_slice(&(instant % 1_000_000_000).to_le_bytes());
    }
    bytes[48..56].copy_from_slice(&BOUND.to_le_bytes());
    bytes[56..64].copy_from_slice(&MARKER.to_le_bytes());
    bytes[68..72].copy_from_slice(&1i32.to_le_bytes());
    bytes[72] = 1;
    bytes
}

/// The bound of the fresh segment's snapshot, in nanoseconds.
const BOUND: u64 = 500_000;
const MARKER: u64 = 0xD15C;

/// A fresh segment with an equal marker, through the word's own report, in one thread and with no pause. The
/// case constructs the reader over two files it owns and then writes the segment with an `as_of` sampled behind
/// that construction, so the writer's update stands behind the reader's floor, and calls `reported` with a
/// bound of zero and a clock that stands still. On x86-64 the reading is trusted and twice the bound wide: with
/// that width given the run ends 0 as inside, and with a width one nanosecond short it ends 1 as wider. On
/// AArch64 the reader withholds trust by the writer's order, and the run ends 1 behind two passing reads.
#[test]
fn a_fresh_segment_with_an_equal_marker_ends_0_on_x86_64_and_1_by_the_writer_s_order_on_aarch64() {
    use std::os::fd::{AsRawFd, FromRawFd};

    let anonymous = |name: &std::ffi::CStr| {
        // SAFETY: `name` ends in a NUL byte, and the descriptor the call returns belongs to the file made of it alone.
        let fd = unsafe { libc::memfd_create(name.as_ptr(), libc::MFD_CLOEXEC) };
        assert!(fd >= 0, "{}", io::Error::last_os_error());
        // SAFETY: `fd` is an open descriptor that nothing else owns.
        unsafe { std::fs::File::from_raw_fd(fd) }
    };
    let held = (anonymous(c"shm0"), anonymous(c"vmclock0"));
    let link = |file: &std::fs::File| {
        std::path::PathBuf::from(format!("/proc/self/fd/{}", file.as_raw_fd()))
    };
    let (segment, marker) = (link(&held.0), link(&held.1));
    let mut device = [0; 24];
    device[..4].copy_from_slice(&0x4B4C_4356u32.to_le_bytes());
    device[16..].copy_from_slice(&MARKER.to_le_bytes());
    std::fs::write(&marker, device).unwrap();
    std::fs::write(&segment, fresh_segment(0)).unwrap();
    // Neither file has a name in any directory, so no other account can lead a write by its path elsewhere.
    for path in [&segment, &marker] {
        let names = std::os::unix::fs::MetadataExt::nlink(&std::fs::metadata(path).unwrap());
        assert_eq!(names, 0, "{}", path.display());
    }
    let arch = std::env::consts::ARCH;
    for (width, inside) in [(2 * BOUND, true), (2 * BOUND - 1, false)] {
        let settings = format!(
            "--scale utc-smeared --read-attempts 3 --bracket-limit-ns 100000000 --max-uncertainty-ns {width} --wait-ms 0"
        );
        let paths = [
            "--segment".into(),
            segment.clone().into_os_string(),
            "--marker".into(),
            marker.clone().into_os_string(),
        ];
        let words = words(
            paths
                .into_iter()
                .chain(settings.split(' ').map(OsString::from)),
        )
        .unwrap_or_else(|refusal| panic!("{refusal}"));
        let reader = SegmentV2::open(
            &words.segment,
            &words.marker,
            words.scale.1,
            words.read_attempts,
            words.bracket_limit_ns,
        )
        .unwrap();
        std::fs::write(&segment, fresh_segment(monotonic_ns())).unwrap();
        let mut out = Vec::new();
        let status = reported(
            &words,
            reader,
            arch,
            &mut out,
            || Duration::ZERO,
            |_| panic!("a bound of zero is followed by no pause"),
        )
        .unwrap();
        let out = String::from_utf8(out).unwrap();
        let lines: Vec<&str> = out.lines().collect();
        assert_eq!(lines.len(), 4, "{out}");
        assert_eq!(
            lines[0],
            format!(
                "clock-probe segment={segment:?} marker={marker:?} scale=utc-smeared read-attempts=3 bracket-limit-ns=100000000 max-uncertainty-ns={width} wait-ms=0 arch={arch}"
            )
        );
        assert_eq!(lines[1..3], ["read=1 readable", "read=2 equal"], "{out}");
        if cfg!(target_arch = "x86_64") {
            let judged = if inside { "inside" } else { "wider" };
            assert!(
                lines[3].starts_with("read=3 trust=trusted cause=none earliest="),
                "{out}"
            );
            assert!(
                lines[3].ends_with(&format!(" width={judged} readings=1 waited-ms=0")),
                "{out}"
            );
            assert_eq!(status, u8::from(!inside), "{out}");
        } else {
            assert_eq!(
                lines[3],
                "read=3 trust=untrusted cause=UnorderedWriter earliest=0 latest=0 width=unjudged readings=1 waited-ms=0"
            );
            assert_eq!(status, 1);
        }
    }
}
