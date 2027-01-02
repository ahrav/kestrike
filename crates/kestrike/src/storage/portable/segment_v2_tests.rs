//! The protocol v2 reader over fake segments and scripted clocks: the bracketed body reads, retry and re-evaluation of the cached snapshot, every untrusted cause, the suspend bracket's jitter and resume scripts, and the bound's growth.

macro_rules! unit_test {
    ($($test:tt)*) => { $crate::library_unit_test! { $($test)* } };
}

use std::cell::Cell;
use std::collections::VecDeque;
use std::ffi::OsStr;
use std::rc::Rc;
use std::time::Duration;

use super::clock::{ClockScale, Reading, StartReading, Trust, Untrusted};
use super::clock_writer::ClockWriter;
use super::expiry::NANOS_PER_SECOND;
use super::plant::{Plant, plant};
use super::segment_v2::{
    Attempt, Awaited, BODY_LEN, Body, ClockId, HEADER_LEN, Header, Host, MARKER_LEN, MarkerRead,
    Reader, Reopened, START_WAIT, SegmentV2Error, body, header, opened_waiting,
};
use crate::bind::descriptor_tests::Pending;

const REAL: u64 = 1_700_000_000 * NANOS_PER_SECOND;
const MONO: u64 = 100 * NANOS_PER_SECOND;
const MARKER: u64 = 0xD15C;
const BOOT_OFFSET: u64 = 7 * NANOS_PER_SECOND;

/// The segment's fields; `image` lays them out at their protocol offsets.
#[derive(Clone, Copy)]
pub(super) struct Fields {
    version: u16,
    size: u32,
    generation: u16,
    as_of: u64,
    void_after: u64,
    bound: i64,
    marker: u64,
    drift_ppb: u32,
    status: i32,
    support: u8,
}

pub(super) const SYNCED: Fields = Fields {
    version: 2,
    size: 80,
    generation: 4,
    as_of: MONO - NANOS_PER_SECOND,
    void_after: MONO + 10 * NANOS_PER_SECOND,
    bound: 500_000,
    marker: MARKER,
    drift_ppb: 50_000,
    status: 1,
    support: 1,
};

pub(super) fn image(fields: Fields) -> Vec<u8> {
    let mut bytes = vec![0; 80];
    // The daemon writes the magic as the native-endian words 0x414D_5A4E and 0x4342_0200.
    bytes[..8].copy_from_slice(&[0x4E, 0x5A, 0x4D, 0x41, 0x00, 0x02, 0x42, 0x43]);
    bytes[8..12].copy_from_slice(&fields.size.to_le_bytes());
    bytes[12..14].copy_from_slice(&fields.version.to_le_bytes());
    bytes[14..16].copy_from_slice(&fields.generation.to_le_bytes());
    let instant = |bytes: &mut [u8], at: usize, nanos: u64| {
        bytes[at..at + 8].copy_from_slice(&((nanos / NANOS_PER_SECOND) as i64).to_le_bytes());
        bytes[at + 8..at + 16].copy_from_slice(&((nanos % NANOS_PER_SECOND) as i64).to_le_bytes());
    };
    instant(&mut bytes, 16, fields.as_of);
    instant(&mut bytes, 32, fields.void_after);
    bytes[48..56].copy_from_slice(&fields.bound.to_le_bytes());
    bytes[56..64].copy_from_slice(&fields.marker.to_le_bytes());
    bytes[64..68].copy_from_slice(&fields.drift_ppb.to_le_bytes());
    bytes[68..72].copy_from_slice(&fields.status.to_le_bytes());
    bytes[72] = fields.support;
    bytes
}

/// A fake host: each segment read takes the next queued image, or the last one taken, `None` once nothing was ever queued; each clock takes its next queued sample or repeats its last.
#[derive(Default)]
pub(super) struct Fake {
    images: VecDeque<Option<Vec<u8>>>,
    current: Option<Vec<u8>>,
    marker: Option<u64>,
    clocks: [VecDeque<u64>; 3],
    last: [u64; 3],
    segment_reads: usize,
    /// The count of clock samples taken, each bracket's among them.
    clock_reads: usize,
    /// The offset and the length of each segment read, in order.
    reads: Vec<(u64, usize)>,
    /// `true` means the reader can observe the segment writer's body stores before its odd generation store.
    unordered: bool,
    answers: VecDeque<bool>,
    recorded: Option<ClockWriter>,
    unopened: bool,
    ticking: Option<Rc<Cell<u64>>>,
    slept: u64,
    /// When `ticking` is `Some`, body reads advance the clock by `stall_ns` if `stall_closing` is `false`; otherwise, header reads immediately following a body read advance it.
    stall_ns: u64,
    stall_closing: bool,
    /// When `ticking` is `Some`, each `writer_stores_ordered` call advances the clock by `check_ns`.
    check_ns: u64,
    /// When `ticking` is `Some`, `writer` reads `Gone` and each check answers `false` once the clock reaches `ends_at`.
    ends_at: Option<u64>,
    jitter: VecDeque<u64>,
    empty_table: bool,
    calls: Vec<Call>,
    /// Each call of the host in the order it was made: every clock sample, every check of the writer's order, every read of the segment and of the marker device, and every question for the writer's standing.
    trace: std::cell::RefCell<Vec<Traced>>,
    /// `failing` lists the one-based `clock_reads` values at which `clock` returns `None`.
    failing: Vec<usize>,
    renamed: Rc<Cell<bool>>,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum Call {
    Check,
    Read(u64),
}

/// One call of the host, as [`Fake::trace`] keeps it.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum Traced {
    Clock(ClockId),
    /// `Host::writer_stores_ordered`.
    Order,
    /// A read of the segment at this offset.
    Segment(u64),
    Marker,
    /// `Host::writer`.
    Standing,
}

fn slot(clock: ClockId) -> usize {
    match clock {
        ClockId::Realtime => 0,
        ClockId::Monotonic => 1,
        ClockId::Boottime => 2,
    }
}

impl Fake {
    /// A host whose segment holds `fields`, whose marker device holds the matching marker, and whose clocks read `REAL` and `MONO` with a boot offset of exactly `BOOT_OFFSET`, after one first bracket at monotonic `CONSTRUCTED`.
    pub(super) fn holding(fields: Fields) -> Self {
        let mut host = Self::constructing(fields);
        host.at(MONO);
        host
    }

    /// [`holding`](Self::holding) with no bracket queued behind the first one: the clocks stand at `CONSTRUCTED` until a case queues another bracket.
    fn constructing(fields: Fields) -> Self {
        let mut host = Self {
            current: Some(image(fields)),
            marker: Some(MARKER),
            last: [REAL, MONO, MONO + BOOT_OFFSET],
            ..Self::default()
        };
        host.at(CONSTRUCTED);
        host
    }

    /// Queues one tight bracket at monotonic `mono` with the unchanged boot offset.
    fn at(&mut self, mono: u64) {
        self.clock_queue(ClockId::Monotonic, &[mono, mono]);
        self.clock_queue(ClockId::Boottime, &[mono + BOOT_OFFSET]);
    }

    /// Queues one image per later segment read.
    pub(super) fn then(&mut self, images: impl IntoIterator<Item = Option<Vec<u8>>>) {
        self.images.extend(images);
    }

    fn clock_queue(&mut self, clock: ClockId, samples: &[u64]) {
        self.clocks[slot(clock)].extend(samples.iter().copied());
    }

    /// Queues the monotonic samples of one attempt at `first` and of its bracket from `first` to `second`.
    fn bracketed(&mut self, first: u64, second: u64) {
        self.clock_queue(ClockId::Monotonic, &[first, first, first, second]);
    }

    fn ended(&self) -> bool {
        self.ends_at
            .zip(self.ticking.as_ref())
            .is_some_and(|(at, now)| now.get() >= at)
    }
}

impl Host for Fake {
    fn segment(&mut self, at: u64, bytes: &mut [u8]) -> Option<usize> {
        self.segment_reads += 1;
        self.reads.push((at, bytes.len()));
        self.calls.push(Call::Read(at));
        self.trace.borrow_mut().push(Traced::Segment(at));
        let body = HEADER_LEN as u64;
        let stalls = if self.stall_closing {
            at == 0 && self.reads.iter().rev().nth(1).map(|read| read.0) == Some(body)
        } else {
            at == body
        };
        if stalls && let Some(now) = &self.ticking {
            now.set(now.get() + self.stall_ns);
        }
        if let Some(next) = self.images.pop_front() {
            self.current = next;
        }
        let image = self.current.as_ref()?;
        let at = at as usize;
        let count = bytes.len().min(image.len().saturating_sub(at));
        bytes[..count].copy_from_slice(&image[at..at + count]);
        Some(count)
    }

    fn marker(&mut self, bytes: &mut [u8]) -> Option<usize> {
        self.trace.borrow_mut().push(Traced::Marker);
        let marker = self.marker?;
        bytes[..4].copy_from_slice(&0x4B4C_4356_u32.to_le_bytes());
        bytes[16..24].copy_from_slice(&marker.to_le_bytes());
        Some(MARKER_LEN)
    }

    fn clock(&mut self, clock: ClockId) -> Option<u64> {
        self.clock_reads += 1;
        self.trace.borrow_mut().push(Traced::Clock(clock));
        if self.failing.contains(&self.clock_reads) {
            return None;
        }
        if let Some(now) = &self.ticking {
            return Some(match clock {
                ClockId::Realtime => REAL + now.get().saturating_sub(MONO),
                ClockId::Monotonic => now.get(),
                ClockId::Boottime => {
                    now.set(now.get() + self.jitter.pop_front().unwrap_or(0));
                    now.get() + BOOT_OFFSET + self.slept
                }
            });
        }
        let at = slot(clock);
        if let Some(sample) = self.clocks[at].pop_front() {
            self.last[at] = sample;
        }
        Some(self.last[at])
    }

    fn writer_stores_ordered(&mut self) -> bool {
        self.calls.push(Call::Check);
        self.trace.borrow_mut().push(Traced::Order);
        if let Some(now) = &self.ticking {
            now.set(now.get() + self.check_ns);
        }
        self.answers.pop_front().unwrap_or(!self.unordered) && !self.ended()
    }

    fn writer(&self) -> ClockWriter {
        self.trace.borrow_mut().push(Traced::Standing);
        if self.ended() {
            return ClockWriter::Gone;
        }
        self.recorded.unwrap_or(ClockWriter::Target)
    }

    fn admits_none(&self) -> bool {
        self.empty_table
    }

    fn opened(&self) -> bool {
        !self.unopened
    }

    fn awaits(&self) -> bool {
        !self.unopened
    }

    fn renamed(&mut self) -> bool {
        self.renamed.get()
    }
}

pub(super) const LIMIT: u64 = 50_000;
/// The monotonic instant of a reader's construction, ten seconds before every snapshot's `as_of`.
const CONSTRUCTED: u64 = MONO - 11 * NANOS_PER_SECOND;
/// The monotonic instant of the first reading of a reader that [`primed_over`] builds, one second behind its construction and nine seconds before every snapshot's `as_of`: that reader's second floor.
const FLOORED: u64 = CONSTRUCTED + NANOS_PER_SECOND;

/// A reader built over a segment the daemon wrote before construction, then advanced to `fields`, which the daemon wrote after.
fn reader(fields: Fields) -> Reader<Fake> {
    let mut host = Fake::holding(before_construction(fields));
    host.then([Some(image(fields))]);
    Reader::new(host, ClockScale::UtcSmeared, 3, LIMIT).expect("a valid reader")
}

/// A reader whose daemon wrote `image` after construction, as [`reader`] builds one from fields.
fn reader_over(image: Vec<u8>) -> Reader<Fake> {
    let mut host = Fake::holding(before_construction(SYNCED));
    host.then([Some(image)]);
    Reader::new(host, ClockScale::UtcSmeared, 3, LIMIT).expect("a valid reader")
}

/// [`primed_over`] the image of `fields`.
fn primed(fields: Fields) -> Reader<Fake> {
    primed_over(image(fields))
}

/// A reader built over a segment the daemon wrote before construction, which its first reading read at `FLOORED`, setting its second floor there; the segment then advanced to `image`, which the daemon wrote behind that reading, and the clocks to `MONO`.
fn primed_over(image: Vec<u8>) -> Reader<Fake> {
    let mut host = Fake::constructing(before_construction(SYNCED));
    host.at(FLOORED);
    let mut reader = Reader::new(host, ClockScale::UtcSmeared, 3, LIMIT).expect("a valid reader");
    assert_eq!(
        cause(reader.read()),
        Some(Untrusted::NoWriterUpdate),
        "premise: the first reading reads the body written before construction"
    );
    reader.host_mut().at(MONO);
    reader.host_mut().then([Some(image)]);
    reader
}

/// `fields` at generation 2, written one second before construction.
fn before_construction(fields: Fields) -> Fields {
    Fields {
        generation: 2,
        as_of: CONSTRUCTED - NANOS_PER_SECOND,
        ..fields
    }
}

fn cause(reading: Reading) -> Option<Untrusted> {
    match reading.trust {
        Trust::Trusted => None,
        Trust::Untrusted(cause) => Some(cause),
    }
}

/// A synchronized snapshot one second old with a 500 µs bound and 50,000 ppb drift reads `REAL` within 550,000 ns.
#[test]
fn a_synchronized_snapshot_grows_its_bound_from_as_of_by_the_drift() {
    let read = primed(SYNCED).read();
    assert_eq!(
        read,
        Reading {
            earliest: REAL - 550_000,
            latest: REAL + 550_000,
            trust: Trust::Trusted,
        }
    );
    // The growth rounds up: one nanosecond of drift accrues over any part of 20 ns at 50,000,000 ppb.
    let fine = Fields {
        as_of: MONO - 1,
        drift_ppb: 50_000_000,
        ..SYNCED
    };
    assert_eq!(primed(fine).read().latest, REAL + 500_001);
}

#[test]
fn a_free_running_snapshot_is_trusted() {
    let read = primed(Fields {
        status: 2,
        ..SYNCED
    })
    .read();
    assert_eq!(read.trust, Trust::Trusted);
}

/// Unknown, disrupted and unnamed statuses, a stale void-after, disabled disruption support, an absent or mismatched marker and an unsupported version each read untrusted by their own cause.
#[test]
fn each_snapshot_condition_reads_untrusted_by_its_cause() {
    for (fields, expected) in [
        (
            Fields {
                status: 0,
                ..SYNCED
            },
            Untrusted::Unknown,
        ),
        (
            Fields {
                status: 9,
                ..SYNCED
            },
            Untrusted::Unknown,
        ),
        (
            Fields {
                status: 3,
                ..SYNCED
            },
            Untrusted::Disrupted,
        ),
        (
            Fields {
                void_after: MONO - 1,
                ..SYNCED
            },
            Untrusted::Stale,
        ),
        (
            Fields {
                support: 0,
                ..SYNCED
            },
            Untrusted::DisruptionSupportOff,
        ),
        (
            Fields {
                marker: MARKER + 1,
                ..SYNCED
            },
            Untrusted::MarkerMismatch,
        ),
        (
            Fields {
                version: 3,
                ..SYNCED
            },
            Untrusted::Unsupported,
        ),
        (Fields { size: 79, ..SYNCED }, Untrusted::Missing),
        (
            Fields {
                bound: -1,
                ..SYNCED
            },
            Untrusted::Malformed,
        ),
        (
            Fields {
                drift_ppb: 1_000_000_000,
                ..SYNCED
            },
            Untrusted::Malformed,
        ),
    ] {
        assert_eq!(cause(reader(fields).read()), Some(expected));
        assert_eq!(
            cause(primed(fields).read()),
            Some(expected),
            "behind a first reading that set the second floor"
        );
    }
    // The void-after instant itself is still trusted: by each check at a reader's first reading, which the condition behind the checks refuses, and by a reading behind that one.
    let edge = Fields {
        void_after: MONO,
        ..SYNCED
    };
    assert_eq!(
        cause(reader(edge).read()),
        Some(Untrusted::NoWriterUpdate),
        "a first reading that every check passes"
    );
    assert_eq!(cause(primed(edge).read()), None);
    let mut absent = reader(SYNCED);
    absent_marker(&mut absent);
    assert_eq!(cause(absent.read()), Some(Untrusted::MarkerUnavailable));
    let mut absent = primed(SYNCED);
    absent_marker(&mut absent);
    assert_eq!(cause(absent.read()), Some(Untrusted::MarkerUnavailable));
}

fn absent_marker(reader: &mut Reader<Fake>) {
    reader.host_mut().marker = None;
}

/// Planted `TrustDisrupted`: a reader that trusts a disrupted status fails the disruption check by name. `build` gives the reader: [`reader`], whose first reading judges the disrupted body, or [`primed`], whose second does.
fn disruption_check(build: fn(Fields) -> Reader<Fake>) -> Result<(), &'static str> {
    match cause(
        build(Fields {
            status: 3,
            ..SYNCED
        })
        .read(),
    ) {
        Some(Untrusted::Disrupted) => Ok(()),
        None => Err("a disrupted snapshot was trusted"),
        other => panic!("{other:?}"),
    }
}

/// A disrupted body reads `Disrupted` at a reader's first reading, the first that judges an ordered snapshot, and behind one.
#[test]
fn a_disrupted_snapshot_is_untrusted() {
    assert_eq!(disruption_check(reader), Ok(()));
    assert_eq!(disruption_check(primed), Ok(()));
}

/// The planted reader passes the disrupted status. Behind a first reading its next reading is trusted, which the check names. At a reader's first reading every check then passes and the condition behind the checks refuses the pair, so that reading shows no trust to name.
#[test]
fn a_reader_that_trusts_a_disrupted_status_fails_the_disruption_check() {
    let _planted = plant(Plant::TrustDisrupted);
    assert_eq!(
        disruption_check(primed),
        Err("a disrupted snapshot was trusted")
    );
    let first = reader(Fields {
        status: 3,
        ..SYNCED
    })
    .read();
    assert_eq!(cause(first), Some(Untrusted::NoWriterUpdate));
}

/// A snapshot the daemon wrote before construction shows no writer update at the reader's first reading, which sets the second floor; once the daemon writes again, behind that reading, the reading is trusted.
#[test]
fn a_reader_trusts_only_after_a_writer_update_since_construction() {
    let mut host = Fake::constructing(before_construction(SYNCED));
    host.at(FLOORED);
    let mut reader = Reader::new(host, ClockScale::UtcSmeared, 3, LIMIT).unwrap();
    assert_eq!(cause(reader.read()), Some(Untrusted::NoWriterUpdate));
    reader.host_mut().at(MONO);
    reader.host_mut().then([Some(image(Fields {
        generation: 6,
        ..SYNCED
    }))]);
    assert_eq!(cause(reader.read()), None);
}

#[test]
fn an_unordered_writer_withholds_trust_after_every_other_cause() {
    let read = |fields| {
        let host = Fake {
            unordered: true,
            ..Fake::holding(fields)
        };
        cause(
            Reader::new(host, ClockScale::UtcSmeared, 3, LIMIT)
                .unwrap()
                .read(),
        )
    };
    assert_eq!(read(SYNCED), Some(Untrusted::UnorderedWriter));
    assert_eq!(
        read(before_construction(SYNCED)),
        Some(Untrusted::NoWriterUpdate)
    );
    assert_eq!(
        read(Fields {
            status: 3,
            ..SYNCED
        }),
        Some(Untrusted::Disrupted)
    );
}

/// Bracketing generations that differ, or of which either is odd or zero, refuse the body, so a first read with no snapshot reads untrusted; a short read fails its attempt and, with no snapshot, reads the segment missing.
#[test]
fn a_torn_wiped_or_short_body_fails_its_attempt() {
    let torn = |first: u16, last: u16| {
        [
            Some(image(Fields {
                generation: first,
                ..SYNCED
            })),
            Some(image(SYNCED)),
            Some(image(Fields {
                generation: last,
                ..SYNCED
            })),
        ]
    };
    // Unequal even generations in either order, across the top of the range and differing in the high byte alone; an odd generation at both ends or at one; zero at both ends or at one.
    let refused = [
        (4, 6),
        (6, 4),
        (2, 0xFFFE),
        (0xFFFE, 2),
        (4, 0x0104),
        (5, 5),
        (0xFFFF, 0xFFFF),
        (5, 6),
        (4, 5),
        (0, 0),
        (0, 4),
        (4, 0),
    ];
    for (first, last) in refused {
        let mut host = Fake::holding(Fields {
            generation: 1,
            ..SYNCED
        });
        for _ in 0..3 {
            host.then(torn(first, last));
        }
        let mut reader = Reader::new(host, ClockScale::UtcSmeared, 1, LIMIT).unwrap();
        for _ in 0..2 {
            reader.host_mut().then(torn(first, last));
        }
        assert_eq!(
            cause(reader.read()),
            Some(Untrusted::NoSnapshot),
            "generations {first:#x} and {last:#x}"
        );
    }
    let mut short = Fake::holding(SYNCED);
    short.current = Some(image(SYNCED)[..40].to_vec());
    let mut reader = Reader::new(short, ClockScale::UtcSmeared, 2, LIMIT).unwrap();
    assert_eq!(cause(reader.read()), Some(Untrusted::Missing));
    let mut absent = Fake::holding(SYNCED);
    absent.current = None;
    let mut reader = Reader::new(absent, ClockScale::UtcSmeared, 2, LIMIT).unwrap();
    assert_eq!(cause(reader.read()), Some(Untrusted::Missing));
}

/// An even nonzero generation at both ends accepts the body whatever its bytes: one whose low byte is zero and the largest one read trusted.
#[test]
fn an_even_nonzero_generation_with_a_zero_low_byte_or_at_the_top_of_the_range_is_trusted() {
    for generation in [0x0100, 0xFFFE] {
        let read = primed(Fields {
            generation,
            ..SYNCED
        })
        .read();
        assert_eq!(cause(read), None, "generation {generation:#x}");
        assert_eq!(
            (read.earliest, read.latest),
            (REAL - 550_000, REAL + 550_000),
            "generation {generation:#x}"
        );
    }
}

/// One attempt between two headers of different even generations is a retry that is not short, whether the body between them is the new update's or is torn between the old update and the new; one between two headers of one even nonzero generation returns that generation and the body's fields.
#[test]
fn an_attempt_retries_between_unequal_generations_and_returns_the_body_between_equal_ones() {
    let mut reader = primed(SYNCED);
    assert_eq!(cause(reader.read()), None);
    let newer = Fields {
        generation: 6,
        void_after: SYNCED.void_after + NANOS_PER_SECOND,
        bound: 900_000,
        ..SYNCED
    };
    // The daemon finishes update 6 between the two header reads.
    reader
        .host_mut()
        .then([Some(image(SYNCED)), Some(image(newer)), Some(image(newer))]);
    assert_eq!(reader.attempt(), Attempt::Retry { short: false });
    // The body read lands inside the update: the body's first half is the new update's, with its void-after, and its second half the old one's, with its bound.
    let mut midway = image(newer);
    midway[48..].copy_from_slice(&image(SYNCED)[48..]);
    assert_ne!(midway[16..], image(SYNCED)[16..]);
    assert_ne!(midway[16..], image(newer)[16..]);
    reader
        .host_mut()
        .then([Some(image(SYNCED)), Some(midway), Some(image(newer))]);
    assert_eq!(reader.attempt(), Attempt::Retry { short: false });
    // Update 6 stands: both headers and the body come from it.
    assert_eq!(
        reader.attempt(),
        Attempt::Fresh(
            6,
            Body {
                as_of: SYNCED.as_of,
                void_after: newer.void_after,
                bound: 900_000,
                marker: MARKER,
                drift_ppb: 50_000,
                status: 1,
                disruption_support: true,
            }
        )
    );
}

/// A reading whose attempts all straddle an update keeps the cached snapshot's body, not the body read between the two generations. A reading whose first attempt straddles two updates and whose second reads the last one whole comes from that last body alone.
#[test]
fn a_body_read_between_two_generations_is_never_adopted() {
    let mut reader = primed(SYNCED);
    let cached = reader.read();
    assert_eq!(
        (cause(cached), cached.latest),
        (None, REAL + 550_000),
        "premise: generation 4 is trusted with its bound of 500,000 ns"
    );
    let update = |generation: u16, bound: i64| {
        Some(image(Fields {
            generation,
            bound,
            ..SYNCED
        }))
    };
    // Three attempts, each between generation 4 and generation 6 around the body of update 6.
    for _ in 0..3 {
        reader
            .host_mut()
            .then([update(4, 500_000), update(6, 900_000), update(6, 900_000)]);
    }
    assert_eq!(
        reader.read(),
        cached,
        "the reading adopted the body read between generations 4 and 6"
    );
    // Header 6, the body of update 8, header 10; then update 10 whole.
    reader
        .host_mut()
        .then([update(6, 900_000), update(8, 800_000), update(10, 700_000)]);
    let reading = reader.read();
    assert_eq!(
        (cause(reading), reading.earliest, reading.latest),
        (None, REAL - 750_000, REAL + 750_000),
        "the reading comes from the attempt between two headers of generation 10"
    );
}

/// An odd generation during a write fails every attempt of the reading, which then re-evaluates the cached snapshot: still trusted while its void-after holds, and stale once it passes.
#[test]
fn odd_generations_retry_then_reevaluate_the_cached_snapshot() {
    let mut reader = primed(SYNCED);
    assert_eq!(cause(reader.read()), None);
    let writing = image(Fields {
        generation: 5,
        ..SYNCED
    });
    let before = reader.host_mut().segment_reads;
    reader
        .host_mut()
        .then((0..9).map(|_| Some(writing.clone())));
    assert_eq!(cause(reader.read()), None);
    // Three attempts of three reads each: the header, the body and the header again.
    assert_eq!(reader.host_mut().segment_reads - before, 9);
    let attempt = [
        (0, HEADER_LEN),
        (HEADER_LEN as u64, BODY_LEN),
        (0, HEADER_LEN),
    ];
    assert_eq!(reader.host_mut().reads[before..], [attempt; 3].concat());
    reader.host_mut().at(MONO + 10 * NANOS_PER_SECOND + 1);
    assert_eq!(cause(reader.read()), Some(Untrusted::Stale));
}

/// Read jitter between the bracket's three samples widens it without moving the offset's true value, so it stays trusted; a resume moves boot time ahead of monotonic time and reads suspended.
#[test]
fn a_jittered_bracket_stays_trusted_and_a_resume_reads_suspended() {
    let mut reader = primed(SYNCED);
    assert_eq!(cause(reader.read()), None);
    // The reader stalls 20 µs between each pair of samples: m1 = 2 s, b = 2 s + 20 µs + offset, m2 = 2 s + 40 µs.
    let host = reader.host_mut();
    host.bracketed(
        MONO + 2 * NANOS_PER_SECOND,
        MONO + 2 * NANOS_PER_SECOND + 40_000,
    );
    host.clock_queue(
        ClockId::Boottime,
        &[MONO + 2 * NANOS_PER_SECOND + 20_000 + BOOT_OFFSET],
    );
    assert_eq!(cause(reader.read()), None);
    // A one-second suspend: boot time runs ahead of monotonic time by one more second.
    let host = reader.host_mut();
    host.clock_queue(
        ClockId::Monotonic,
        &[MONO + 3 * NANOS_PER_SECOND, MONO + 3 * NANOS_PER_SECOND],
    );
    host.clock_queue(
        ClockId::Boottime,
        &[MONO + 4 * NANOS_PER_SECOND + BOOT_OFFSET],
    );
    assert_eq!(cause(reader.read()), Some(Untrusted::Suspended));
}

/// A bracket wider than the validated limit fails its attempt; with every bracket that wide the reading has no bounded offset.
#[test]
fn a_bracket_wider_than_its_limit_fails_the_attempt() {
    let mut reader = primed(SYNCED);
    assert_eq!(cause(reader.read()), None);
    let wide = [
        MONO + 5 * NANOS_PER_SECOND,
        MONO + 5 * NANOS_PER_SECOND + LIMIT + 1,
    ];
    let host = reader.host_mut();
    // One wide bracket, then a tight one: the second attempt succeeds.
    host.bracketed(wide[0], wide[1]);
    host.bracketed(
        MONO + 6 * NANOS_PER_SECOND,
        MONO + 6 * NANOS_PER_SECOND + LIMIT,
    );
    host.clock_queue(
        ClockId::Boottime,
        &[
            MONO + 5 * NANOS_PER_SECOND + BOOT_OFFSET,
            MONO + 6 * NANOS_PER_SECOND + BOOT_OFFSET,
        ],
    );
    assert_eq!(cause(reader.read()), None);
    let host = reader.host_mut();
    for _ in 0..3 {
        host.bracketed(wide[0], wide[1]);
    }
    host.clock_queue(ClockId::Monotonic, &wide);
    assert_eq!(cause(reader.read()), Some(Untrusted::UnboundedBracket));
}

/// With a zero boot offset, as on a host that never suspended, each boot-time sample precedes the bracket's later monotonic sample by the read gap, and the reading stays trusted.
#[test]
fn a_zero_boot_offset_stays_trusted_across_read_gaps() {
    let mut host = Fake {
        current: Some(image(before_construction(SYNCED))),
        marker: Some(MARKER),
        last: [REAL, MONO, MONO],
        ..Fake::default()
    };
    host.clock_queue(ClockId::Monotonic, &[CONSTRUCTED, CONSTRUCTED + 40_000]);
    host.clock_queue(ClockId::Boottime, &[CONSTRUCTED + 20_000]);
    host.bracketed(FLOORED, FLOORED + 40_000);
    host.clock_queue(ClockId::Boottime, &[FLOORED + 20_000]);
    let mut reader = Reader::new(host, ClockScale::UtcSmeared, 3, LIMIT).unwrap();
    assert_eq!(
        cause(reader.read()),
        Some(Untrusted::NoWriterUpdate),
        "premise: the first reading reads the body written before construction"
    );
    let host = reader.host_mut();
    host.bracketed(MONO, MONO + 40_000);
    host.clock_queue(ClockId::Boottime, &[MONO + 20_000]);
    host.then([Some(image(SYNCED))]);
    assert_eq!(cause(reader.read()), None);
    // The shortest suspend these brackets detect: one nanosecond longer than their two 20 µs read gaps.
    let later = MONO + NANOS_PER_SECOND;
    let host = reader.host_mut();
    host.bracketed(later, later + 40_000);
    host.clock_queue(ClockId::Boottime, &[later + 40_001 + 20_000]);
    assert_eq!(cause(reader.read()), Some(Untrusted::Suspended));
}

/// A scratch directory of one case's own, for this user alone: mode 0o700 under the suite's checked base.
fn scratch_dir(prefix: &str) -> std::path::PathBuf {
    crate::scratch::own_dir(&crate::bind::fixture::temp_base(), prefix, 0o700)
}

/// The directory a case of this file writes in by name admits this user alone, and each directory from the root down to it is one that the suite's check of a scratch base admits, so no other account can lead such a write elsewhere. The mode's assertion reads the nine access bits: a directory made under a base with the set-group bit takes that bit, which grants no account access.
///
/// The case judges both by inputs of its own and by none of its runner's: it runs its body in two children of the test executable, each under a file-creation mask of zero, so a directory asked at another mode than 0o700 keeps that mode. The first child's temporary directory is one the case made for others to write, which the check refuses: a `scratch_dir` that took the temporary directory unchecked would stand in it. There the body passes on a directory under another, checked base, or, on a host that gives no fallback base, on `scratch_dir`'s refusal to make one. The second child's temporary directory is the checked base itself, where a directory is made on every host.
#[test]
fn a_case_s_scratch_directory_admits_this_user_alone_under_a_checked_base() {
    use crate::exact_child::{ExactChild, credited, entered, is_child, report};
    use std::os::unix::fs::PermissionsExt;
    use std::time::{Duration, Instant};

    const CASE: &str = "storage::portable::segment_v2_tests::a_case_s_scratch_directory_admits_this_user_alone_under_a_checked_base";
    /// Set for the child whose temporary directory the check refuses.
    const REFUSED: &str = "KESTRIKE_SEGMENT_V2_REFUSED_TEMPORARY_DIRECTORY";
    let euid = crate::bind::fixture::euid();
    if is_child(CASE) {
        report(&entered(CASE));
        let dir = match std::panic::catch_unwind(|| scratch_dir("segment-v2-own")) {
            Ok(dir) => dir,
            Err(refusal) => {
                let said = refusal.downcast_ref::<String>().map_or("", String::as_str);
                assert!(
                    std::env::var_os(REFUSED).is_some() && said.starts_with("scratch base "),
                    "no directory is made only where the temporary directory is refused: {said}"
                );
                return;
            }
        };
        let mode = std::fs::metadata(&dir).unwrap().permissions().mode() & 0o777;
        std::fs::remove_dir(&dir).unwrap();
        assert_eq!(mode, 0o700, "{}", dir.display());
        let base = dir.parent().unwrap();
        assert_eq!(crate::scratch::checked(base, euid).as_deref(), Ok(base));
        return;
    }
    let base = crate::bind::fixture::temp_base();
    let refused = crate::scratch::own_dir(&base, "segment-v2-refused", 0o700);
    std::fs::set_permissions(&refused, std::fs::Permissions::from_mode(0o777)).unwrap();
    assert!(
        crate::scratch::checked(&refused, euid).is_err(),
        "premise: the check refuses a directory that others can write: {}",
        refused.display()
    );
    let under = |temporary: &std::path::Path, marker: &[(&str, &str)]| {
        let shell = ["-c", r#"umask 0 && exec "$@""#, "sh"];
        let env: Vec<(&str, &OsStr)> = [("TMPDIR", temporary.as_os_str())]
            .into_iter()
            .chain(marker.iter().map(|&(key, value)| (key, OsStr::new(value))))
            .collect();
        ExactChild::spawn_under("sh", &shell, CASE, &env)
            .expect("the child starts")
            .finish(Instant::now() + Duration::from_secs(60))
    };
    let outcomes = [
        (
            "a refused temporary directory",
            under(&refused, &[(REFUSED, "1")]),
        ),
        ("the checked base", under(&base, &[])),
    ];
    let _ = std::fs::remove_dir_all(&refused);
    for (temporary, outcome) in outcomes {
        assert!(credited(CASE, &outcome), "under {temporary}: {outcome:?}");
    }
}

#[cfg(target_arch = "aarch64")]
fn production_reading_of_a_fresh_segment() -> Reading {
    use super::super::os::clock_ticks;
    use super::clock::PhysicalClock;
    use super::segment_v2::SegmentV2;

    let dir = scratch_dir("segment-v2");
    let (segment, marker) = (dir.join("shm0"), dir.join("vmclock0"));
    let mut device = [0; MARKER_LEN];
    device[..4].copy_from_slice(&0x4B4C_4356_u32.to_le_bytes());
    device[16..].copy_from_slice(&MARKER.to_le_bytes());
    std::fs::write(&marker, device).unwrap();
    std::fs::write(&segment, image(SYNCED)).unwrap();
    let mut reader = SegmentV2::open(&segment, &marker, ClockScale::UtcSmeared, 3, 100_000_000)
        .expect("a reader on an admitted target");
    let now = clock_ticks(libc::CLOCK_MONOTONIC).unwrap();
    let fresh = Fields {
        as_of: now,
        void_after: now + 100 * NANOS_PER_SECOND,
        ..SYNCED
    };
    std::fs::write(&segment, image(fresh)).unwrap();
    let reading = reader.read();
    std::fs::remove_dir_all(&dir).unwrap();
    reading
}

/// The production reader runs on the host's own clocks, whose boot offset is zero on a host that never suspended.
#[cfg(target_arch = "x86_64")]
#[test]
fn the_production_reader_trusts_a_fresh_segment_on_the_host_clocks() {
    use super::clock::PhysicalClock;
    use super::segment_v2::SegmentV2;

    let live = Live::shared("segment-v2");
    live.device();
    let mut reader = live.updated(|| {
        SegmentV2::open(
            &live.segment,
            &live.marker,
            ClockScale::UtcSmeared,
            3,
            100_000_000,
        )
        .expect("a reader on an admitted target")
    });
    let reading = reader.read();
    assert_eq!(reading.trust, Trust::Trusted, "{reading:?}");
}

/// On AArch64 the daemon's release store of its odd generation orders only the accesses before it, so its body stores can reach the reader first.
#[cfg(target_arch = "aarch64")]
#[test]
fn the_production_reader_withholds_trust_from_a_fresh_segment_on_aarch64() {
    let cause = cause(production_reading_of_a_fresh_segment());
    assert_eq!(cause, Some(Untrusted::UnorderedWriter));
    println!(
        "isa: writer-order read {:?}; aarch64 ordered=false",
        cause.unwrap()
    );
}

/// A host whose segment and clock device are absent still constructs the production reader, and its first reading is untrusted as `Missing`.
#[test]
fn a_reader_over_absent_files_constructs_and_reads_missing() {
    use super::clock::PhysicalClock;
    use super::segment_v2::SegmentV2;

    let dir = scratch_dir("segment-v2-absent");
    let mut reader = SegmentV2::open(
        &dir.join("shm0"),
        &dir.join("vmclock0"),
        ClockScale::UtcSmeared,
        3,
        100_000_000,
    )
    .expect("a reader on an admitted target");
    let reading = reader.read();
    std::fs::remove_dir(&dir).unwrap();
    assert_eq!(cause(reading), Some(Untrusted::Missing));
}

/// A non-root caller may not open the root-owned `/proc/version` with `O_NOATIME`, so the reader opens it plainly; its kernel-version text layout yields `NoSnapshot`.
#[test]
fn a_segment_opens_without_access_time_permission() {
    use std::fs::OpenOptions;
    use std::os::unix::fs::OpenOptionsExt;
    use std::path::Path;

    use super::clock::PhysicalClock;
    use super::segment_v2::SegmentV2;

    let version = Path::new("/proc/version");
    let noatime = OpenOptions::new()
        .read(true)
        .custom_flags(libc::O_NOATIME)
        .open(version);
    if noatime.is_ok() {
        return;
    }
    let mut reader = SegmentV2::open(version, version, ClockScale::UtcSmeared, 2, 100_000_000)
        .expect("a reader on an admitted target");
    assert!(
        reader.inputs().opened,
        "the constructor's plain open took the file, ahead of every admission"
    );
    assert_eq!(cause(reader.read()), Some(Untrusted::NoSnapshot));

    let live = Live::new("segment-v2-noatime");
    live.device();
    let own = live.dir.join("own");
    live.made_at(&own, 2);
    std::os::unix::fs::symlink(&own, &live.segment).unwrap();
    let mut reader = SegmentV2::open(
        &live.segment,
        &live.marker,
        ClockScale::UtcSmeared,
        2,
        100_000_000,
    )
    .expect("a reader on an admitted target");
    let held = |reader: &mut SegmentV2| {
        let mut bytes = [0; HEADER_LEN];
        assert_eq!(reader.host_mut().segment(0, &mut bytes), Some(HEADER_LEN));
        header(&bytes)
    };
    let _ = reader.read();
    assert_eq!(
        held(&mut reader),
        Header::Generation(2),
        "premise: the reader holds this user's own file"
    );
    std::fs::remove_file(&live.segment).unwrap();
    std::os::unix::fs::symlink(version, &live.segment).unwrap();
    std::thread::sleep(SPACED);
    let _ = reader.read();
    let named = if cfg!(target_arch = "aarch64") {
        Header::Rewriting
    } else {
        Header::Generation(2)
    };
    assert_eq!(
        held(&mut reader),
        named,
        "on AArch64 an admission opens the path again, plainly where `O_NOATIME` is refused, and takes the kernel-version text it names"
    );
}

#[test]
fn construction_refuses_zero_attempts_and_a_zero_bracket_limit() {
    let refused = |attempts, limit| {
        Reader::new(
            Fake::holding(SYNCED),
            ClockScale::UtcSmeared,
            attempts,
            limit,
        )
        .err()
    };
    assert_eq!(refused(0, LIMIT), Some(SegmentV2Error::ZeroReadAttempts));
    assert_eq!(refused(1, 0), Some(SegmentV2Error::ZeroBracketLimit));
    assert_eq!(refused(16, LIMIT), None, "sixteen attempts a reading");
    for above in [17, 1_000, u32::MAX] {
        assert!(refused(above, LIMIT).is_some(), "{above} attempts");
        let named = Some(SegmentV2Error::ReadAttemptsAboveMax);
        assert_eq!(refused(above, LIMIT), named, "{above} attempts");
    }
}

/// The pure decoders read every field at its protocol offset: the generation from bytes 14..16 and the body's instants, bound, marker, drift, status and support flag.
#[test]
fn the_decoders_read_each_field_at_its_offset() {
    let bytes = image(SYNCED);
    let mut head = [0; HEADER_LEN];
    head.copy_from_slice(&bytes[..HEADER_LEN]);
    assert_eq!(header(&head), Header::Generation(4));
    let mut payload = [0; BODY_LEN];
    payload.copy_from_slice(&bytes[HEADER_LEN..]);
    let decoded = body(&payload).unwrap();
    assert_eq!(
        (
            decoded.as_of,
            decoded.void_after,
            decoded.bound,
            decoded.marker,
            decoded.drift_ppb,
            decoded.status,
            decoded.disruption_support
        ),
        (
            SYNCED.as_of,
            SYNCED.void_after,
            500_000,
            MARKER,
            50_000,
            1,
            true
        )
    );
    // A nanosecond field of one second or more is not a time value.
    let mut invalid = payload;
    invalid[8..16].copy_from_slice(&(NANOS_PER_SECOND as i64).to_le_bytes());
    assert_eq!(body(&invalid), Err(Untrusted::Malformed));
    // The support flag is 0 or 1; any other byte is outside the protocol.
    let mut flag = payload;
    flag[56] = 2;
    assert_eq!(body(&flag), Err(Untrusted::Malformed));
    flag[56] = 0;
    assert!(!body(&flag).unwrap().disruption_support);
}

/// A suspend after the daemon wrote a generation the reader has not read yet shows in the first bracket after the resume, so that generation reads suspended; the daemon's next write after the resume is trusted.
#[test]
fn a_suspend_before_a_generation_is_first_read_reads_suspended() {
    let mut reader = primed(SYNCED);
    assert_eq!(cause(reader.read()), None);
    // The daemon writes generation 6 at `as_of = MONO + 1 s`, then the host sleeps for an hour.
    let written = Fields {
        generation: 6,
        as_of: MONO + NANOS_PER_SECOND,
        void_after: MONO + 20 * NANOS_PER_SECOND,
        ..SYNCED
    };
    let host = reader.host_mut();
    host.then([Some(image(written))]);
    let resumed = MONO + 2 * NANOS_PER_SECOND;
    host.clock_queue(ClockId::Monotonic, &[resumed, resumed]);
    host.clock_queue(
        ClockId::Boottime,
        &[resumed + BOOT_OFFSET + 3_600 * NANOS_PER_SECOND],
    );
    assert_eq!(cause(reader.read()), Some(Untrusted::Suspended));
    // A later write after the resume, read at the new offset, is trusted again.
    let host = reader.host_mut();
    host.then([Some(image(Fields {
        generation: 8,
        as_of: resumed + NANOS_PER_SECOND,
        void_after: resumed + 20 * NANOS_PER_SECOND,
        ..SYNCED
    }))]);
    let later = resumed + 2 * NANOS_PER_SECOND;
    host.clock_queue(ClockId::Monotonic, &[later, later]);
    host.clock_queue(
        ClockId::Boottime,
        &[later + BOOT_OFFSET + 3_600 * NANOS_PER_SECOND],
    );
    assert_eq!(cause(reader.read()), None);
}

#[test]
fn a_restarted_daemon_at_a_cached_generation_replaces_the_body() {
    let mut reader = primed(SYNCED);
    assert_eq!(cause(reader.read()), None);
    let wiped = {
        let mut bytes = image(SYNCED);
        bytes[12..16].fill(0);
        bytes[16..].fill(0);
        bytes
    };
    // The wiped file holds the magic, version zero and generation zero.
    reader.host_mut().then((0..9).map(|_| Some(wiped.clone())));
    assert_eq!(cause(reader.read()), Some(Untrusted::NoSnapshot));
    // Generation 4 with `as_of = MONO - 1 s`; this reading's bracket at `MONO` becomes the floor.
    reader.host_mut().then([Some(image(SYNCED))]);
    assert_eq!(cause(reader.read()), Some(Untrusted::NoWriterUpdate));
    assert_eq!(cause(reader.read()), Some(Untrusted::NoWriterUpdate));
    reader.host_mut().then([Some(image(Fields {
        as_of: MONO,
        ..SYNCED
    }))]);
    let read = reader.read();
    assert_eq!(cause(read), None);
    assert_eq!(
        (read.earliest, read.latest),
        (REAL - 500_000, REAL + 500_000)
    );
}

/// Generation zero in the opening header alone, or in the closing header alone, ends the snapshot of an earlier ordered attempt: after three such attempts the reading is `NoSnapshot`.
#[test]
fn a_zero_generation_at_either_end_of_an_attempt_ends_the_held_snapshot() {
    let whole = image(SYNCED);
    let wiped = {
        let mut bytes = whole.clone();
        bytes[12..16].fill(0);
        bytes[16..].fill(0);
        bytes
    };
    let scripts = [
        ("opening", [&wiped, &whole, &whole]),
        ("closing", [&whole, &whole, &wiped]),
    ];
    for (end, reads) in scripts {
        let mut reader = primed(SYNCED);
        assert_eq!(cause(reader.read()), None, "premise: a trusted body");
        for _ in 0..3 {
            let attempt = reads.iter().map(|image| Some((*image).clone()));
            reader.host_mut().then(attempt);
        }
        assert_eq!(
            cause(reader.read()),
            Some(Untrusted::NoSnapshot),
            "generation zero in the {end} header"
        );
    }
}

/// A short read fails one attempt and a later attempt of the same reading succeeds; a short read beside a cached snapshot re-evaluates the snapshot.
#[test]
fn a_short_read_fails_one_attempt() {
    let mut reader = primed(SYNCED);
    let short = image(SYNCED)[..40].to_vec();
    // The first attempt reads the short file three times, the second the full one.
    let host = reader.host_mut();
    host.images.clear();
    host.then((0..3).map(|_| Some(short.clone())));
    host.then([Some(image(SYNCED))]);
    assert_eq!(cause(reader.read()), None);
    reader.host_mut().then((0..9).map(|_| Some(short.clone())));
    assert_eq!(cause(reader.read()), None);
}

/// A short body read still reads the closing header, so every attempt makes three segment reads: three reads of a 40-byte segment, whose body read is short, then three reads of the full one.
#[test]
fn a_short_body_read_still_reads_the_closing_header() {
    let mut reader = primed(SYNCED);
    let short = image(SYNCED)[..40].to_vec();
    let host = reader.host_mut();
    host.images.clear();
    host.then((0..3).map(|_| Some(short.clone())));
    host.then([Some(image(SYNCED))]);
    let before = reader.host_mut().segment_reads;
    assert_eq!(cause(reader.read()), None);
    assert_eq!(reader.host_mut().segment_reads - before, 6);
}

/// A consistent newer body replaces the cached one even when every bracket of its reading is too wide, so its own status decides.
#[test]
fn a_newer_body_replaces_the_cache_when_its_brackets_fail() {
    let mut reader = primed(SYNCED);
    assert_eq!(cause(reader.read()), None);
    let host = reader.host_mut();
    host.then([Some(image(Fields {
        generation: 6,
        status: 0,
        ..SYNCED
    }))]);
    let wide = [MONO + NANOS_PER_SECOND, MONO + NANOS_PER_SECOND + LIMIT + 1];
    for _ in 0..3 {
        host.bracketed(wide[0], wide[1]);
    }
    host.clock_queue(ClockId::Monotonic, &wide);
    assert_eq!(cause(reader.read()), Some(Untrusted::UnboundedBracket));
    reader.host_mut().at(MONO + 2 * NANOS_PER_SECOND);
    assert_eq!(cause(reader.read()), Some(Untrusted::Unknown));
}

/// A snapshot adopted under a jittered bracket keeps trusting a later tight bracket at the true offset.
#[test]
fn a_snapshot_adopted_under_jitter_stays_trusted() {
    let mut reader = primed(SYNCED);
    let host = reader.host_mut();
    host.clock_queue(ClockId::Monotonic, &[MONO, MONO + 40_000]);
    assert_eq!(cause(reader.read()), None);
    reader.host_mut().at(MONO + NANOS_PER_SECOND);
    assert_eq!(cause(reader.read()), None);
}

/// A literal 80-byte segment laid out as the daemon writes it on x86-64 and little-endian AArch64 hosts decodes to its fields: generation 10, `as_of` 12.5 s, `void_after` 1,012.5 s, a 300,000 ns bound, marker 7, 15,000 ppb, synchronized, disruption support on.
#[test]
fn a_golden_daemon_segment_decodes_to_its_fields() {
    #[rustfmt::skip]
    const GOLDEN: [u8; 80] = [
        0x4E, 0x5A, 0x4D, 0x41, 0x00, 0x02, 0x42, 0x43, 0x50, 0x00, 0x00, 0x00, 0x02, 0x00, 0x0A, 0x00,
        0x0C, 0, 0, 0, 0, 0, 0, 0, 0x00, 0x65, 0xCD, 0x1D, 0, 0, 0, 0,
        0xF4, 0x03, 0, 0, 0, 0, 0, 0, 0x00, 0x65, 0xCD, 0x1D, 0, 0, 0, 0,
        0xE0, 0x93, 0x04, 0, 0, 0, 0, 0, 0x07, 0, 0, 0, 0, 0, 0, 0,
        0x98, 0x3A, 0, 0, 0x01, 0, 0, 0, 0x01, 0, 0, 0, 0, 0, 0, 0,
    ];
    let mut head = [0; HEADER_LEN];
    head.copy_from_slice(&GOLDEN[..HEADER_LEN]);
    assert_eq!(header(&head), Header::Generation(10));
    let mut payload = [0; BODY_LEN];
    payload.copy_from_slice(&GOLDEN[HEADER_LEN..]);
    let decoded = body(&payload).unwrap();
    assert_eq!(
        (
            decoded.as_of,
            decoded.void_after,
            decoded.bound,
            decoded.marker
        ),
        (12_500_000_000, 1_012_500_000_000, 300_000, 7)
    );
    assert_eq!(
        (
            decoded.drift_ppb,
            decoded.status,
            decoded.disruption_support
        ),
        (15_000, 1, true)
    );
    // An all-zero file, as a truncated segment shows, is a rewrite and fails the attempt.
    assert_eq!(header(&[0; HEADER_LEN]), Header::Rewriting);
}

/// The big-endian header's magic differs from the little-endian magic, causing `header` to return `Header::Rewriting` even though its generation decodes as the even nonzero value 2,560.
#[test]
fn a_big_endian_daemon_header_reads_as_rewriting() {
    #[rustfmt::skip]
    const BIG_ENDIAN: [u8; HEADER_LEN] = [
        0x41, 0x4D, 0x5A, 0x4E, 0x43, 0x42, 0x02, 0x00, 0x00, 0x00, 0x00, 0x50, 0x00, 0x02, 0x00, 0x0A,
    ];
    assert_eq!(header(&BIG_ENDIAN), Header::Rewriting);
}

/// The reader needs a daemon update after `SegmentV2::open` before it can return `Trust::Trusted`.
#[test]
#[ignore = "needs the hypervisor clock device at /dev/vmclock0 and a synchronized bounded-clock daemon writing the protocol v2 segment at the reader's default path: on AArch64 the audited build of crates/kestrike/clock-daemon running under kestrike-clock.service, which writes /run/kestrike-clock/shm0, with its record at /run/kestrike-clock-writer made by kestrike-clock-record.service; on x86-64 the daemon that writes /var/run/clockbound/shm0"]
fn the_host_daemon_segment_reads_trusted_within_its_bound() {
    use std::path::Path;
    use std::time::{Duration, Instant, SystemTime, UNIX_EPOCH};

    use super::clock::PhysicalClock;
    use super::segment_v2::{DEFAULT_MARKER, DEFAULT_SEGMENT, SegmentV2};

    let mut reader = SegmentV2::open(
        Path::new(DEFAULT_SEGMENT),
        Path::new(DEFAULT_MARKER),
        ClockScale::UtcSmeared,
        4,
        1_000_000,
    )
    .expect("a reader on an admitted target");
    let deadline = Instant::now() + Duration::from_secs(30);
    let reading = loop {
        let reading = reader.read();
        eprintln!("clockbound: reading {reading:?}");
        if reading.trust == Trust::Trusted || Instant::now() > deadline {
            break reading;
        }
        std::thread::sleep(Duration::from_millis(200));
    };
    eprintln!("clockbound: writer {}", reader.writer());
    assert_eq!(
        reading.trust,
        Trust::Trusted,
        "the daemon updated the segment"
    );
    if cfg!(target_arch = "aarch64") {
        assert_eq!(reader.writer(), ClockWriter::Admitted);
    }
    let now = SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .expect("after the epoch")
        .as_nanos() as u64;
    let width = reading.latest - reading.earliest;
    eprintln!("clockbound: trusted width {width} ns");
    assert!(width <= 10_000_000, "a width of {width} ns");
    // The realtime sample follows the reading, so it may pass the latest bound only by the time between them.
    assert!(
        reading.earliest <= now && now <= reading.latest + 100_000_000,
        "realtime {now} outside [{}, {}]",
        reading.earliest,
        reading.latest
    );
    eprintln!("clockbound: realtime within the bound");
}

/// The module states that the snapshot is the last consistent header and body any attempt read. A body between two
/// equal even generations that the reader refuses, as `Malformed` or under an unsupported version, is such a read, so
/// a later reading whose every attempt is torn re-evaluates no older body: it is untrusted.
///
/// Property: the module documentation of `segment_v2.rs`, "The snapshot is the last consistent header and body any
/// attempt read".
#[test]
fn a_refused_consistent_body_leaves_no_older_snapshot_to_trust() {
    let malformed = image(Fields {
        generation: 6,
        support: 2,
        ..SYNCED
    });
    let unsupported = image(Fields {
        generation: 6,
        version: 3,
        ..SYNCED
    });
    let torn = image(Fields {
        generation: 7,
        ..SYNCED
    });
    let mut trusted = Vec::with_capacity(2);
    for (refused, why) in [
        (malformed, Untrusted::Malformed),
        (unsupported, Untrusted::Unsupported),
    ] {
        let mut reader = primed(SYNCED);
        assert_eq!(
            cause(reader.read()),
            None,
            "premise: generation 4 is trusted"
        );
        reader.host_mut().then([Some(refused)]);
        assert_eq!(
            cause(reader.read()),
            Some(why),
            "premise: generation 6 is read whole and refused"
        );
        reader.host_mut().then([Some(torn.clone())]);
        let reading = reader.read();
        if cause(reading).is_none() {
            trusted.push((why, reading));
        }
    }
    assert!(
        trusted.is_empty(),
        "refused at generation 6, then every attempt torn at generation 7, yet trusted: {trusted:?}"
    );
}

/// A reading names only its first failing check, and the marker's check stands behind the status, age and support checks. Behind a snapshot that fails one of those three the reading keeps that check's cause whatever the marker device holds, and `inputs` still answers for the device: equal, another marker, or unreadable.
#[test]
fn the_inputs_answer_for_the_marker_behind_a_snapshot_whose_status_age_or_support_check_fails() {
    for (fields, expected) in [
        (
            Fields {
                status: 3,
                ..SYNCED
            },
            Untrusted::Disrupted,
        ),
        (
            Fields {
                status: 0,
                ..SYNCED
            },
            Untrusted::Unknown,
        ),
        (
            Fields {
                void_after: MONO - 1,
                ..SYNCED
            },
            Untrusted::Stale,
        ),
        (
            Fields {
                support: 0,
                ..SYNCED
            },
            Untrusted::DisruptionSupportOff,
        ),
    ] {
        for (device, answer) in [
            (Some(MARKER), MarkerRead::Equal),
            (Some(MARKER + 1), MarkerRead::Mismatch),
            (Some(MARKER ^ (1 << 63)), MarkerRead::Mismatch),
            (None, MarkerRead::Unreadable),
        ] {
            for build in [reader, primed] {
                let mut reader = build(fields);
                reader.host_mut().marker = device;
                assert_eq!(
                    cause(reader.read()),
                    Some(expected),
                    "the reading keeps the earlier check's cause with the device at {device:?}"
                );
                assert_eq!(
                    reader.inputs(),
                    (true, answer),
                    "behind {expected:?} with the device at {device:?}"
                );
            }
        }
    }
    // One reader over one snapshot answers by the device as it stands at each call, over the marker's whole width.
    let mut reader = reader(SYNCED);
    reader.host_mut().marker = Some(MARKER);
    reader.read();
    assert_eq!(reader.inputs(), (true, MarkerRead::Equal));
    reader.host_mut().marker = Some(MARKER ^ (1 << 63));
    assert_eq!(reader.inputs(), (true, MarkerRead::Mismatch));
}

/// With no snapshot a marker the device gives has nothing to be compared with and reads unjudged, and a device that gives none reads unreadable. No snapshot stands before the first reading, over an absent segment, and behind a consistent body the reader refused.
#[test]
fn the_inputs_of_a_reader_with_no_snapshot_leave_a_readable_marker_unjudged() {
    let mut unread = reader(SYNCED);
    assert_eq!(
        unread.inputs(),
        (false, MarkerRead::Unjudged),
        "no attempt has read the segment yet"
    );
    assert_eq!(
        cause(unread.read()),
        Some(Untrusted::NoWriterUpdate),
        "premise: the first reading reads the segment whole, and the condition behind the checks refuses it"
    );
    assert_eq!(unread.inputs(), (true, MarkerRead::Equal));
    unread.host_mut().then([Some(image(Fields {
        generation: 6,
        as_of: MONO,
        ..SYNCED
    }))]);
    assert_eq!(
        cause(unread.read()),
        None,
        "premise: the reading is trusted"
    );
    assert_eq!(unread.inputs(), (true, MarkerRead::Equal));

    let absent = Fake {
        marker: Some(MARKER),
        last: [REAL, MONO, MONO + BOOT_OFFSET],
        ..Fake::default()
    };
    let mut reader = Reader::new(absent, ClockScale::UtcSmeared, 3, LIMIT).expect("a valid reader");
    assert_eq!(cause(reader.read()), Some(Untrusted::Missing));
    assert_eq!(reader.inputs(), (false, MarkerRead::Unjudged));
    reader.host_mut().marker = None;
    assert_eq!(reader.inputs(), (false, MarkerRead::Unreadable));

    let mut refused = reader_over(image(Fields {
        support: 2,
        ..SYNCED
    }));
    assert_eq!(cause(refused.read()), Some(Untrusted::Malformed));
    assert_eq!(
        refused.inputs(),
        (false, MarkerRead::Unjudged),
        "a refused body leaves no snapshot"
    );
}

/// `inputs` reads the marker device and changes nothing a reading reads. Two readers run one script of daemon updates, torn attempts, a refused body and a changed marker device, and one of them asks for its inputs before and after every reading. Both take the same readings, make the same segment reads in the same order and take the same count of clock samples, so the call takes no bracket of its own.
#[test]
fn readings_and_segment_reads_are_the_same_with_and_without_the_inputs_call() {
    let torn = image(Fields {
        generation: 7,
        ..SYNCED
    });
    let later = image(Fields {
        generation: 8,
        ..SYNCED
    });
    let refused = image(Fields {
        generation: 10,
        version: 3,
        ..SYNCED
    });
    let steps: [(Option<Vec<u8>>, Option<u64>); 7] = [
        (None, Some(MARKER)),
        (Some(torn.clone()), Some(MARKER)),
        (Some(later), Some(MARKER + 1)),
        (None, None),
        (Some(refused), Some(MARKER)),
        (Some(torn), Some(MARKER)),
        (Some(image(SYNCED)), Some(MARKER)),
    ];
    let run = |asks: bool| {
        let mut reader = primed(SYNCED);
        let mut readings = Vec::with_capacity(steps.len());
        for (update, device) in &steps {
            if let Some(update) = update {
                reader.host_mut().then([Some(update.clone())]);
            }
            reader.host_mut().marker = *device;
            if asks {
                let _ = reader.inputs();
            }
            readings.push(reader.read());
            if asks {
                let _ = reader.inputs();
            }
        }
        let host = reader.host_mut();
        (
            readings,
            std::mem::take(&mut host.reads),
            host.segment_reads,
            host.clock_reads,
        )
    };
    let (without, with) = (run(false), run(true));
    assert_eq!(
        without, with,
        "the call changed a reading, a segment read or the count of clock samples"
    );
    let causes: Vec<_> = without.0.iter().map(|reading| cause(*reading)).collect();
    assert_eq!(
        causes,
        [
            None,
            None,
            Some(Untrusted::MarkerMismatch),
            Some(Untrusted::MarkerUnavailable),
            Some(Untrusted::Unsupported),
            Some(Untrusted::NoSnapshot),
            None,
        ],
        "premise: the script reaches a trusted reading, a re-evaluated snapshot, both marker causes, a refused body and a reading with no snapshot"
    );
}

/// Control for the rule that a viewer's verdict comes from the bytes its files hold. One byte of a trusted segment's body is changed, at the status, at the support flag and at the marker, and the reading is no longer trusted and names the changed field by its cause.
#[test]
fn one_changed_byte_of_a_trusted_body_reads_untrusted_by_that_byte_s_cause() {
    let trusted = image(SYNCED);
    assert_eq!(
        cause(primed_over(trusted.clone()).read()),
        None,
        "premise: the unchanged image reads trusted"
    );
    for (at, byte, expected) in [
        (HEADER_LEN + 52, 3, Untrusted::Disrupted),
        (HEADER_LEN + 52, 0, Untrusted::Unknown),
        (HEADER_LEN + 56, 0, Untrusted::DisruptionSupportOff),
        (HEADER_LEN + 56, 2, Untrusted::Malformed),
        (HEADER_LEN + 40, 0x5D, Untrusted::MarkerMismatch),
    ] {
        let mut changed = trusted.clone();
        assert_ne!(changed[at], byte, "premise: offset {at} changes");
        changed[at] = byte;
        assert_eq!(
            cause(primed_over(changed.clone()).read()),
            Some(expected),
            "behind a first reading, one changed byte of the body, at offset {at}, left the reading trusted or named another cause"
        );
        assert_eq!(
            cause(reader_over(changed).read()),
            Some(expected),
            "one changed byte of the body, at offset {at}, left the reading trusted or named another cause"
        );
    }
}

/// A reader over files its caller opened reads as the one that opens the same two paths: with neither file, with the segment alone, with the marker device alone and with both, the first reading's cause and the inputs' answer are equal. A file the caller does not hand over stays absent though its path holds one: over a whole segment and no marker device the pair did not open and the marker reads unreadable.
#[test]
fn a_reader_over_files_its_caller_opened_reads_as_one_that_opens_them() {
    use super::clock::PhysicalClock;
    use super::segment_v2::{MarkerRead, SegmentV2, SegmentV2Inputs};
    use std::fs::File;

    let dir = scratch_dir("segment-v2-files");
    let (segment, marker) = (dir.join("shm0"), dir.join("vmclock0"));
    // A snapshot written before every reader's construction and not yet void, whatever the host's uptime.
    let whole = Fields {
        as_of: 0,
        void_after: (u64::MAX / NANOS_PER_SECOND) * NANOS_PER_SECOND,
        ..SYNCED
    };
    let mut device = [0; MARKER_LEN];
    device[..4].copy_from_slice(&0x4B4C_4356_u32.to_le_bytes());
    device[16..].copy_from_slice(&MARKER.to_le_bytes());
    let read = |mut reader: SegmentV2| (cause(reader.read()), reader.inputs());
    let over = |segment: Option<File>, marker: Option<File>| {
        read(
            SegmentV2::from_files(segment, marker, ClockScale::UtcSmeared, 3, 100_000_000)
                .expect("a reader on an admitted target"),
        )
    };
    let mut found = Vec::new();
    for (with_segment, with_marker) in [(false, false), (true, false), (false, true), (true, true)]
    {
        let _ = std::fs::remove_file(&segment);
        let _ = std::fs::remove_file(&marker);
        if with_segment {
            std::fs::write(&segment, image(whole)).unwrap();
        }
        if with_marker {
            std::fs::write(&marker, device).unwrap();
        }
        let by_path = read(
            SegmentV2::open(&segment, &marker, ClockScale::UtcSmeared, 3, 100_000_000)
                .expect("a reader on an admitted target"),
        );
        assert_eq!(
            over(File::open(&segment).ok(), File::open(&marker).ok()),
            by_path,
            "segment {with_segment}, marker {with_marker}"
        );
        found.push(by_path.0);
    }
    let alone = over(File::open(&segment).ok(), None);
    std::fs::remove_dir_all(&dir).unwrap();
    assert_eq!(
        found,
        [
            Some(Untrusted::Missing),
            Some(Untrusted::MarkerUnavailable),
            Some(Untrusted::Missing),
            Some(Untrusted::NoWriterUpdate),
        ]
    );
    assert_eq!(
        alone,
        (
            Some(Untrusted::MarkerUnavailable),
            SegmentV2Inputs {
                opened: false,
                snapshot: true,
                marker: MarkerRead::Unreadable,
            }
        )
    );
}

/// The production reader answers for its two files beside a reading, and judges the marker device as the reading's verdict does. With neither file nothing opened and no snapshot stands. Over a whole segment, an absent device, a device one byte short and a device with another magic number read `MarkerUnavailable` and unreadable, another marker reads `MarkerMismatch` and mismatch, in its lowest bit and in its highest alike, and the snapshot's marker reads equal behind a reading whose marker check passed. With the marker device alone the pair did not open, and its marker reads unjudged.
#[test]
fn the_production_reader_s_inputs_say_whether_both_files_opened_and_what_they_gave() {
    use super::clock::PhysicalClock;
    use super::segment_v2::{SegmentV2, SegmentV2Inputs};

    let dir = scratch_dir("segment-v2-inputs");
    let (segment, marker) = (dir.join("shm0"), dir.join("vmclock0"));
    let read = || {
        let mut reader = SegmentV2::open(&segment, &marker, ClockScale::UtcSmeared, 3, 100_000_000)
            .expect("a reader on an admitted target");
        (cause(reader.read()), reader.inputs())
    };
    let gave = |opened, snapshot, marker| SegmentV2Inputs {
        opened,
        snapshot,
        marker,
    };
    let mut found = vec![read()];
    // A snapshot stamped at the monotonic clock's origin and void at the last instant the reader decodes: written before every reader's construction, and neither ahead of a host's clock nor stale on it, whatever the host's uptime.
    let whole = Fields {
        as_of: 0,
        void_after: (u64::MAX / NANOS_PER_SECOND) * NANOS_PER_SECOND,
        ..SYNCED
    };
    std::fs::write(&segment, image(whole)).unwrap();
    found.push(read());
    let device = |magic: u32, marker: u64| {
        let mut device = [0; MARKER_LEN];
        device[..4].copy_from_slice(&magic.to_le_bytes());
        device[16..].copy_from_slice(&marker.to_le_bytes());
        device
    };
    let magic = 0x4B4C_4356;
    for bytes in [
        &device(magic, MARKER)[..MARKER_LEN - 1],
        &device(magic + 1, MARKER),
        &device(magic, MARKER + 1),
        &device(magic, MARKER ^ (1 << 63)),
        &device(magic, MARKER),
    ] {
        std::fs::write(&marker, bytes).unwrap();
        found.push(read());
    }
    std::fs::remove_file(&segment).unwrap();
    found.push(read());
    std::fs::remove_dir_all(&dir).unwrap();
    let unavailable = Some(Untrusted::MarkerUnavailable);
    assert_eq!(
        found,
        [
            (
                Some(Untrusted::Missing),
                gave(false, false, MarkerRead::Unreadable)
            ),
            (unavailable, gave(false, true, MarkerRead::Unreadable)),
            (unavailable, gave(true, true, MarkerRead::Unreadable)),
            (unavailable, gave(true, true, MarkerRead::Unreadable)),
            (
                Some(Untrusted::MarkerMismatch),
                gave(true, true, MarkerRead::Mismatch)
            ),
            (
                Some(Untrusted::MarkerMismatch),
                gave(true, true, MarkerRead::Mismatch)
            ),
            (
                Some(Untrusted::NoWriterUpdate),
                gave(true, true, MarkerRead::Equal)
            ),
            (
                Some(Untrusted::Missing),
                gave(false, false, MarkerRead::Unjudged)
            ),
        ]
    );
}

const MS: u64 = 1_000_000;

fn ticking(fields: Fields, now: &Rc<Cell<u64>>) -> Fake {
    Fake {
        current: Some(image(fields)),
        marker: Some(MARKER),
        recorded: Some(ClockWriter::Admitted),
        ticking: Some(Rc::clone(now)),
        ..Fake::default()
    }
}

fn recorded(fields: Fields) -> (Reader<Fake>, Rc<Cell<u64>>) {
    let now = Rc::new(Cell::new(CONSTRUCTED));
    let reader = Reader::new(ticking(fields, &now), ClockScale::UtcSmeared, 3, LIMIT)
        .expect("a valid reader");
    now.set(MONO);
    (reader, now)
}

fn update(generation: u16, as_of: u64) -> Fields {
    Fields {
        generation,
        as_of,
        void_after: as_of + 10 * NANOS_PER_SECOND,
        ..SYNCED
    }
}

fn trusting() -> (Reader<Fake>, Rc<Cell<u64>>) {
    let (mut reader, now) = recorded(SYNCED);
    assert_eq!(cause(reader.read()), Some(Untrusted::NoWriterUpdate));
    reader.host_mut().current = Some(image(update(6, MONO + MS)));
    now.set(MONO + 2 * MS);
    assert_eq!(cause(reader.read()), None);
    (reader, now)
}

#[test]
fn a_recorded_host_trusts_only_a_snapshot_written_at_or_behind_its_writer_s_admission() {
    assert_eq!(
        cause(primed(SYNCED).read()),
        None,
        "control: a host that rests on no record trusts the body written behind its first reading"
    );
    let (mut reader, now) = recorded(SYNCED);
    assert_eq!(cause(reader.read()), Some(Untrusted::NoWriterUpdate));
    reader.host_mut().current = Some(image(update(6, MONO - 1)));
    now.set(MONO + MS);
    assert_eq!(cause(reader.read()), Some(Untrusted::NoWriterUpdate));
    reader.host_mut().current = Some(image(update(8, MONO)));
    now.set(MONO + 2 * MS);
    assert_eq!(cause(reader.read()), None);
}

/// A reader sets its second floor at the bracket of its first ordered snapshot, on a host with no recorded writer as on one that admits its writer, so no reading trusts a body that stood in the segment at construction, whenever the first reading comes. The segment holds generation 4 dated 35 ms behind construction, and nothing writes it again. A first reading 1 s behind construction finds that body behind the clock, so no attempt keeps the pair, and reads it as no writer update: the second floor stands at that reading's bracket, an update dated 1 ns below it reads the same and one dated at it is trusted. A first reading 10 ms behind construction finds the body ahead of the clock and keeps the pair, which the reading 1 s behind construction refuses, and an update dated behind it is trusted.
#[test]
fn a_body_that_stood_at_construction_is_trusted_at_no_first_reading_with_or_without_a_recorded_writer()
 {
    const SECOND: u64 = NANOS_PER_SECOND;
    for recorded in [None, Some(ClockWriter::Admitted)] {
        let constructed = || {
            let now = Rc::new(Cell::new(CONSTRUCTED));
            let host = Fake {
                recorded,
                ..ticking(update(4, CONSTRUCTED + 35 * MS), &now)
            };
            let reader =
                Reader::new(host, ClockScale::UtcSmeared, 3, LIMIT).expect("a valid reader");
            (reader, now)
        };
        let (mut reader, now) = constructed();
        now.set(CONSTRUCTED + SECOND);
        assert_eq!(
            cause(reader.read()),
            Some(Untrusted::NoWriterUpdate),
            "writer {recorded:?}: the body that stood at construction, first read 1 s behind it"
        );
        reader.host_mut().current = Some(image(update(6, CONSTRUCTED + SECOND - 1)));
        now.set(CONSTRUCTED + SECOND + MS);
        assert_eq!(
            cause(reader.read()),
            Some(Untrusted::NoWriterUpdate),
            "writer {recorded:?}: an update dated 1 ns below the first reading's bracket"
        );
        reader.host_mut().current = Some(image(update(8, CONSTRUCTED + SECOND)));
        now.set(CONSTRUCTED + SECOND + 2 * MS);
        assert_eq!(
            cause(reader.read()),
            None,
            "writer {recorded:?}: an update dated at the first reading's bracket"
        );

        let (mut reader, now) = constructed();
        now.set(CONSTRUCTED + 10 * MS);
        assert_eq!(
            cause(reader.read()),
            Some(Untrusted::Malformed),
            "writer {recorded:?}: a first reading 25 ms ahead of the body's `as_of`"
        );
        now.set(CONSTRUCTED + SECOND);
        assert_eq!(
            cause(reader.read()),
            Some(Untrusted::NoWriterUpdate),
            "writer {recorded:?}: the same bytes 1 s behind construction, behind an early first reading"
        );
        reader.host_mut().current = Some(image(update(6, CONSTRUCTED + SECOND + 500 * MS)));
        now.set(CONSTRUCTED + 2 * SECOND);
        assert_eq!(
            cause(reader.read()),
            None,
            "writer {recorded:?}: an update dated behind both readings"
        );
    }
}

/// No reading trusts the generation and body whose judgment set the reader's second floor, on a host with no recorded writer as on one that admits its writer. The segment holds generation 4 dated 35 ms behind construction, and the first reading comes at exactly that instant on a clock that stands through it. The attempt's closing sample equals the body's `as_of`, so the attempt finds nothing ahead of the clock, and both samples of the bracket equal it, so the second floor stands at the body's own date and every check passes. That reading and the next, 1 ms on, read the body as no writer update: the condition behind the checks refuses the pair. On the host that admits its writer the checks hold the first reading, so the second judges the held body with no read of the segment, and a reading reads the segment again 100 ms behind the first. Generation 6 with the same date, read there, is trusted: the second floor is not raised, and another update dated at it passes. A reader that judges the body by its `as_of` alone trusts it at the first reading.
#[test]
fn the_body_that_set_the_second_floor_is_trusted_by_no_reading_and_an_update_dated_at_it_is_trusted()
 {
    const DATED: u64 = CONSTRUCTED + 35 * MS;
    for recorded in [None, Some(ClockWriter::Admitted)] {
        let now = Rc::new(Cell::new(CONSTRUCTED));
        let host = Fake {
            recorded,
            ..ticking(update(4, DATED), &now)
        };
        let mut reader =
            Reader::new(host, ClockScale::UtcSmeared, 3, LIMIT).expect("a valid reader");
        now.set(DATED);
        assert_eq!(
            cause(reader.read()),
            Some(Untrusted::NoWriterUpdate),
            "writer {recorded:?}: the reading that sets the second floor at the body's own `as_of`"
        );
        now.set(DATED + MS);
        assert_eq!(
            cause(reader.read()),
            Some(Untrusted::NoWriterUpdate),
            "writer {recorded:?}: the same bytes at the next reading"
        );
        reader.host_mut().current = Some(image(update(6, DATED)));
        now.set(DATED + 100 * MS);
        assert_eq!(
            cause(reader.read()),
            None,
            "writer {recorded:?}: another generation dated at the second floor, read behind the hold"
        );
    }
}

/// A hold begins where every check of a reading passes, also where the condition behind the checks then refuses that reading. The reader therefore reads the segment and the writer's order again 100 ms behind the attempt that read the held body, and a writer that ended inside the hold is read at the first call behind it. The expected values are worked by hand from the checks. The clock stands at `MONO`, the date of generation 4, at the reader's first reading: every check passes, the reading is the first that judges an ordered snapshot, and the condition refuses the pair it judged. Generation 6, dated 20 ms on, then stands in the segment, and the second call comes 30 ms on. A host that admits its writer holds the first attempt's body: the call reads no segment and judges generation 4 again, which the condition refuses again. A host with no recorded writer holds no reading: the call reads generation 6, 10 ms past its date, and trusts it with its bound of 500,000 ns grown by 500 ns at 50,000 ppb. The admitted writer ends 110 ms on, and the third call comes 120 ms on, behind the hold's 100 ms: the reader takes a new attempt, both checks of the writer's order fail, and generation 6 reads `UnorderedWriter`. A host with no recorded writer does not see a writer end: its third call reads generation 6 again, 100 ms past its date, with its bound grown by 5,000 ns. A reader that began its hold only at a reading the condition trusts reads generation 6 at the second call on the admitting host, holds it from there, and trusts it at the third call with no check of the writer's order.
#[test]
fn a_hold_begins_where_the_checks_pass_and_a_writer_that_ended_inside_it_is_read_at_the_call_behind_it()
 {
    let refused = Reading::untrusted(Untrusted::NoWriterUpdate);
    let trusted = |past: u64, bound: u64| Reading {
        earliest: REAL + past - bound,
        latest: REAL + past + bound,
        trust: Trust::Trusted,
    };
    for (recorded, expected) in [
        (
            Some(ClockWriter::Admitted),
            [
                (refused, 3),
                (refused, 3),
                (Reading::untrusted(Untrusted::UnorderedWriter), 6),
            ],
        ),
        (
            None,
            [
                (refused, 3),
                (trusted(30 * MS, 500_500), 6),
                (trusted(120 * MS, 505_000), 9),
            ],
        ),
    ] {
        let now = Rc::new(Cell::new(CONSTRUCTED));
        let host = Fake {
            recorded,
            ends_at: recorded.map(|_| MONO + 110 * MS),
            ..ticking(update(4, MONO), &now)
        };
        let mut reader =
            Reader::new(host, ClockScale::UtcSmeared, 3, LIMIT).expect("a valid reader");
        let call = |reader: &mut Reader<Fake>, at: u64| {
            now.set(at);
            (reader.read(), reader.host_mut().segment_reads)
        };
        let first = call(&mut reader, MONO);
        reader.host_mut().current = Some(image(update(6, MONO + 20 * MS)));
        let second = call(&mut reader, MONO + 30 * MS);
        let third = call(&mut reader, MONO + 120 * MS);
        assert_eq!(
            [first, second, third],
            expected,
            "writer {recorded:?}: each call's reading with the segment reads made so far; call 1 judges generation 4, call 2 the held generation 4 or generation 6 behind a new attempt, call 3 generation 6 behind a new attempt"
        );
    }
}

/// The condition behind the checks stands only where every check passes and the grown bound fits, so a snapshot that it would refuse keeps the cause of the check that fails, and `settled` answers for that cause. Three histories on a host with no recorded writer. An unordered body dated between the bracket of construction and the bracket that judged the first ordered snapshot passes the floor's check and reads `UnorderedWriter`, which a host that admits no writer reads as settled. A body dated at the second monotonic sample of a bracket that shows a suspend, read by an unordered attempt, reads `UnorderedWriter` as well. The pair that the first reading judges, read while the realtime clock stands 499,999 ns below the top of `u64`, passes every check and reads `Malformed`: its bound of 500,000 ns, grown by 48,250 ns over 965 ms at 50,000 ppb, passes `u64`. A reader that judges the condition ahead of the writer's order or ahead of the bound's growth reads `NoWriterUpdate` in each, and the first two are then not settled.
#[test]
fn a_snapshot_that_the_condition_behind_the_checks_would_refuse_keeps_the_cause_a_check_names() {
    let unrecorded = |fields: Fields, now: &Rc<Cell<u64>>, unordered: bool| Fake {
        recorded: None,
        empty_table: true,
        unordered,
        ..ticking(fields, now)
    };
    let judged = |reader: &mut Reader<Fake>| {
        let reading = reader.read();
        (cause(reading), reader.settled(&reading))
    };

    let now = Rc::new(Cell::new(CONSTRUCTED));
    let host = unrecorded(update(4, CONSTRUCTED + 35 * MS), &now, false);
    let mut reader = Reader::new(host, ClockScale::UtcSmeared, 3, LIMIT).expect("a valid reader");
    now.set(CONSTRUCTED + NANOS_PER_SECOND);
    assert_eq!(
        cause(reader.read()),
        Some(Untrusted::NoWriterUpdate),
        "premise: the first ordered snapshot, judged one second behind construction"
    );
    reader.host_mut().current = Some(image(update(6, CONSTRUCTED + 500 * MS)));
    reader.host_mut().unordered = true;
    now.set(CONSTRUCTED + NANOS_PER_SECOND + MS);
    let between = judged(&mut reader);

    let now = Rc::new(Cell::new(CONSTRUCTED));
    let host = unrecorded(update(4, MONO), &now, true);
    let mut reader = Reader::new(host, ClockScale::UtcSmeared, 3, LIMIT).expect("a valid reader");
    reader.host_mut().slept = NANOS_PER_SECOND;
    now.set(MONO);
    let at_the_suspend = judged(&mut reader);

    let mut host = Fake::constructing(update(4, CONSTRUCTED + 35 * MS));
    host.at(FLOORED);
    let mut reader = Reader::new(host, ClockScale::UtcSmeared, 3, LIMIT).expect("a valid reader");
    reader
        .host_mut()
        .clock_queue(ClockId::Realtime, &[u64::MAX - 499_999]);
    let overflowing = judged(&mut reader);

    assert_eq!(
        [between, at_the_suspend, overflowing],
        [
            (Some(Untrusted::UnorderedWriter), true),
            (Some(Untrusted::UnorderedWriter), true),
            (Some(Untrusted::Malformed), false),
        ],
        "each reading's cause and whether it is settled: an unordered body dated between the bracket of construction and that of the first ordered snapshot; an unordered body dated at the second sample of the bracket that shows a suspend; the pair that the first reading judges, with a bound that passes `u64` once grown"
    );
}

/// The condition behind the checks reads nothing of the host: a reading that it refuses makes the calls of a reading that every check passes, in their number and their order. The lists are written out by hand from `Reader::new`, `Reader::read`, `Reader::attempt`, `Reader::clocks` and `Reader::verdict`. Construction asks for the writer's standing and takes one bracket. The first reading, with the clock at the date of generation 4, takes one attempt (a monotonic sample, the writer's order, the header, the body, the header, the writer's order, a monotonic sample), its bracket, the marker, and the writer's standing, which decides whether the reading is held; the condition then refuses the pair. The second reading, 30 ms on, judges the held body on a host that admits its writer, with a bracket, the marker and the standing and no attempt, and takes a new attempt ahead of them on a host with no recorded writer; the condition refuses the pair again. A reader that asks the host for nothing at construction, that leaves a refused reading unheld, or that refuses ahead of the marker's read makes another list.
#[test]
fn a_reading_that_the_condition_behind_the_checks_refuses_makes_the_calls_of_one_that_every_check_passes()
 {
    use ClockId::{Boottime, Monotonic, Realtime};
    use Traced::{Clock, Marker, Order, Segment, Standing};

    let bracket = [
        Clock(Realtime),
        Clock(Monotonic),
        Clock(Boottime),
        Clock(Monotonic),
    ];
    let attempt = [
        Clock(Monotonic),
        Order,
        Segment(0),
        Segment(HEADER_LEN as u64),
        Segment(0),
        Order,
        Clock(Monotonic),
    ];
    for recorded in [Some(ClockWriter::Admitted), None] {
        let now = Rc::new(Cell::new(CONSTRUCTED));
        let host = Fake {
            recorded,
            ..ticking(update(4, MONO), &now)
        };
        let mut reader =
            Reader::new(host, ClockScale::UtcSmeared, 3, LIMIT).expect("a valid reader");
        let mut calls = vec![Standing];
        calls.extend(bracket);
        assert_eq!(
            *reader.host_mut().trace.borrow(),
            calls,
            "writer {recorded:?}: construction"
        );

        now.set(MONO);
        assert_eq!(cause(reader.read()), Some(Untrusted::NoWriterUpdate));
        calls.extend(attempt);
        calls.extend(bracket);
        calls.extend([Marker, Standing]);
        assert_eq!(
            *reader.host_mut().trace.borrow(),
            calls,
            "writer {recorded:?}: the first reading"
        );

        now.set(MONO + 30 * MS);
        assert_eq!(cause(reader.read()), Some(Untrusted::NoWriterUpdate));
        if recorded.is_none() {
            calls.extend(attempt);
        }
        calls.extend(bracket);
        calls.extend([Marker, Standing]);
        assert_eq!(
            *reader.host_mut().trace.borrow(),
            calls,
            "writer {recorded:?}: the second reading"
        );
    }
}

/// The cause `Suspended` is named by the snapshot's date against the bracket that showed the suspend, and a date does not say on which side of the suspend the body was written. A host suspends for a second and resumes, the writer then publishes generation 6, dated 150 ms behind the reader's last bracket, and the reader's next bracket, 200 ms behind that one, shows the suspend: the body is dated before that bracket's second sample and reads `Suspended`, though the writer wrote it behind the resume. The control: with no suspend the same publication is trusted. On a host with no recorded writer as on one that admits its writer.
#[test]
fn a_body_published_behind_a_resume_and_ahead_of_the_bracket_that_shows_the_suspend_reads_suspended()
 {
    for (recorded, slept) in [
        (None, true),
        (None, false),
        (Some(ClockWriter::Admitted), true),
        (Some(ClockWriter::Admitted), false),
    ] {
        let now = Rc::new(Cell::new(CONSTRUCTED));
        let host = Fake {
            recorded,
            ..ticking(before_construction(SYNCED), &now)
        };
        let mut reader =
            Reader::new(host, ClockScale::UtcSmeared, 3, LIMIT).expect("a valid reader");
        now.set(MONO);
        assert_eq!(
            cause(reader.read()),
            Some(Untrusted::NoWriterUpdate),
            "writer {recorded:?}, premise: a body dated before construction"
        );
        if slept {
            reader.host_mut().slept = NANOS_PER_SECOND;
        }
        reader.host_mut().current = Some(image(update(6, MONO + 150 * MS)));
        now.set(MONO + 200 * MS);
        assert_eq!(
            cause(reader.read()),
            slept.then_some(Untrusted::Suspended),
            "writer {recorded:?}, suspended {slept}: generation 6, published 150 ms behind the last bracket and read 200 ms behind it"
        );
    }
}

/// A reader that trusts generation 4 at the instant of its date, `MONO`, where the clock then stands: its first reading read a body dated before construction and set its second floor there, and generation 4 took that body's place behind that reading.
fn trusting_at_its_date(recorded: Option<ClockWriter>) -> (Reader<Fake>, Rc<Cell<u64>>) {
    let now = Rc::new(Cell::new(CONSTRUCTED));
    let host = Fake {
        recorded,
        ..ticking(before_construction(SYNCED), &now)
    };
    let mut reader = Reader::new(host, ClockScale::UtcSmeared, 3, LIMIT).expect("a valid reader");
    assert_eq!(
        cause(reader.read()),
        Some(Untrusted::NoWriterUpdate),
        "writer {recorded:?}, premise: the first reading reads a body dated before construction"
    );
    reader.host_mut().current = Some(image(update(4, MONO)));
    now.set(MONO);
    assert_eq!(
        cause(reader.read()),
        None,
        "writer {recorded:?}, premise: generation 4, read at the instant of its date"
    );
    (reader, now)
}

/// Fails the next clock sample. Behind a trusted reading on a host that admits its writer that sample opens the bracket that judges the held sample again, so the next reading takes a new attempt.
fn unheld(reader: &mut Reader<Fake>) {
    let read = reader.host_mut().clock_reads;
    reader.host_mut().failing = vec![read + 1];
}

/// Behind a bracket that shows a suspend the reader trusts no snapshot dated at that bracket's second monotonic sample, on a host with no recorded writer as on one that admits its writer: the checks pass such a body, since their floor stands at that sample, and the condition behind them refuses it. A reader trusts generation 4 at the instant of its date, on a clock that stands there, and the boot clock then gains one second, so both monotonic samples of the bracket that shows the suspend equal that date. The bytes that the reader read and trusted ahead of the suspend are refused at that bracket: judged behind a new attempt, and on the host that admits its writer also from its held sample, with no read of the segment. Generation 6 with the same date is refused as well, read 100 ms on, behind the hold that the checks keep on the admitting host. Each reads `NoWriterUpdate`: a stamp at that sample does not say on which side of the suspend the body was written. Generation 8, dated one nanosecond later and read 100 ms behind generation 6, is trusted. A reader whose condition refuses a body dated at that sample only where the sample is also its second floor trusts generation 4 at the bracket that shows the suspend, and generation 6 behind it.
#[test]
fn behind_a_detected_suspend_only_a_snapshot_dated_after_the_bracket_that_showed_it_is_trusted() {
    for (recorded, held) in [
        (None, false),
        (Some(ClockWriter::Admitted), true),
        (Some(ClockWriter::Admitted), false),
    ] {
        let (mut reader, now) = trusting_at_its_date(recorded);
        if recorded.is_some() && !held {
            unheld(&mut reader);
        }
        reader.host_mut().slept = NANOS_PER_SECOND;
        let sampled = reader.host_mut().segment_reads;
        assert_eq!(
            cause(reader.read()),
            Some(Untrusted::NoWriterUpdate),
            "writer {recorded:?}, held {held}: generation 4, trusted ahead of the suspend, at the bracket that shows it"
        );
        assert_eq!(
            reader.host_mut().segment_reads - sampled,
            if held { 0 } else { 3 },
            "writer {recorded:?}, held {held}, premise: the held sample is judged with no read of the segment, and a new attempt reads it three times"
        );
        reader.host_mut().current = Some(image(update(6, MONO)));
        now.set(MONO + 100 * MS);
        assert_eq!(
            cause(reader.read()),
            Some(Untrusted::NoWriterUpdate),
            "writer {recorded:?}, held {held}: another generation dated at that bracket's second sample"
        );
        reader.host_mut().current = Some(image(update(8, MONO + 1)));
        now.set(MONO + 200 * MS);
        assert_eq!(
            cause(reader.read()),
            None,
            "writer {recorded:?}, held {held}: an update dated 1 ns after that sample"
        );
        assert_eq!(
            reader.host_mut().segment_reads - sampled,
            if held { 6 } else { 9 },
            "writer {recorded:?}, held {held}, premise: generations 6 and 8 were each judged behind a new attempt"
        );
    }
}

/// The bracket that judges the snapshot which sets the second floor can itself show a suspend, and a body dated at that bracket's second monotonic sample is then refused, on a host with no recorded writer as on one that admits its writer. A reader trusts generation 4 at the instant of its date, on a clock that stands there. Each attempt of the next reading reads a header of generation zero, so the next ordered snapshot sets the second floor anew, and the boot clock then gains one second. The reading that judges generation 6, dated at that instant, shows the suspend and sets the second floor over generation 6, which it keeps and refuses. Generation 4 then returns with its date and is refused behind a new attempt: the reader read and trusted those bytes ahead of the suspend. Each reads `NoWriterUpdate`: it is dated at that bracket's second sample, which does not say on which side of the suspend the body was written. A reader that passes every body dated at the second floor but the kept pair trusts generation 4 there.
#[test]
fn a_body_dated_at_the_second_floor_is_refused_where_the_bracket_that_set_it_showed_a_suspend() {
    for recorded in [None, Some(ClockWriter::Admitted)] {
        let (mut reader, _now) = trusting_at_its_date(recorded);
        if recorded.is_some() {
            unheld(&mut reader);
        }
        reader.host_mut().current = Some(image(update(0, MONO)));
        assert_eq!(
            cause(reader.read()),
            Some(Untrusted::NoSnapshot),
            "writer {recorded:?}, premise: three attempts that each read a header of generation zero"
        );
        reader.host_mut().slept = NANOS_PER_SECOND;
        reader.host_mut().current = Some(image(update(6, MONO)));
        assert_eq!(
            cause(reader.read()),
            Some(Untrusted::NoWriterUpdate),
            "writer {recorded:?}: generation 6, judged by the reading that shows the suspend and sets the second floor"
        );
        if recorded.is_some() {
            unheld(&mut reader);
        }
        let sampled = reader.host_mut().segment_reads;
        reader.host_mut().current = Some(image(update(4, MONO)));
        assert_eq!(
            (
                cause(reader.read()),
                reader.host_mut().segment_reads - sampled
            ),
            (Some(Untrusted::NoWriterUpdate), 3),
            "writer {recorded:?}: generation 4 again, which the reader trusted ahead of the suspend, behind a new attempt"
        );
    }
}

/// Behind a shown suspend an update stamped at exactly the second monotonic sample of the bracket that showed it reads `NoWriterUpdate`, on a host with no recorded writer as on one that admits its writer: the checks pass it, since their floor stands at that sample, and the condition behind them refuses it under its own cause, which names no suspend. A reader trusts generation 4 at the instant of its date; the boot clock gains one second, and the reading 1 ms on shows the suspend over generation 4, which is dated before that bracket and reads `Suspended` at the floor's check. The writer then stores generation 6, stamped at that bracket's second sample, and the reading 1 ms on refuses it as no writer update. Generation 8, dated 1 ns later and read 100 ms on, behind the hold that the checks keep over generation 6 on the admitting host, is trusted. A reader that names `Suspended` for every snapshot it refuses behind a shown suspend names it for generation 6.
#[test]
fn behind_a_detected_suspend_an_update_stamped_at_the_second_sample_of_the_bracket_that_showed_it_reads_no_writer_update()
 {
    for recorded in [None, Some(ClockWriter::Admitted)] {
        let (mut reader, now) = trusting_at_its_date(recorded);
        reader.host_mut().slept = NANOS_PER_SECOND;
        now.set(MONO + MS);
        assert_eq!(
            cause(reader.read()),
            Some(Untrusted::Suspended),
            "writer {recorded:?}, premise: generation 4, dated before the bracket that shows the suspend"
        );
        reader.host_mut().current = Some(image(update(6, MONO + MS)));
        now.set(MONO + 2 * MS);
        assert_eq!(
            cause(reader.read()),
            Some(Untrusted::NoWriterUpdate),
            "writer {recorded:?}: an update stamped at that bracket's second sample and stored behind it"
        );
        reader.host_mut().current = Some(image(update(8, MONO + MS + 1)));
        now.set(MONO + 102 * MS);
        assert_eq!(
            cause(reader.read()),
            None,
            "writer {recorded:?}: an update dated 1 ns after that sample"
        );
    }
}

/// Behind a shown suspend the generation and body whose judgment set the second floor read `NoWriterUpdate` where they are dated at the second monotonic sample of the bracket that judged them, on a host with no recorded writer as on one that admits its writer: every check passes them, and the condition behind the checks refuses the pair under its own cause. A reader that trusted generation 4 ahead of a suspend reads it as `Suspended` at the bracket that shows the suspend. Each attempt of the next reading reads a header of generation zero, so the next ordered snapshot sets both floors. The writer stores generation 6 behind the suspend, and the reader judges it at the instant of its date on a clock that stands there: both floors stand at that date, so the kept pair alone refuses generation 6, at that reading and at the next, 1 ms on. Generation 8, dated 1 ns before that bracket and read 200 ms on, reads `Suspended`: once a bracket has shown a suspend the floor's check names that cause for each snapshot it refuses, on whichever side of the suspend the body was written, and the case holds that cause as it stands. Generation 10, dated at the second floor, is trusted. A reader that names `Suspended` wherever a bracket has shown a suspend names it for generation 6, and one that names it only before the bracket that showed the suspend names none for generation 8.
#[test]
fn behind_a_detected_suspend_the_body_that_set_the_second_floor_at_its_own_date_reads_no_writer_update()
 {
    for recorded in [None, Some(ClockWriter::Admitted)] {
        let (mut reader, now) = trusting_at_its_date(recorded);
        reader.host_mut().slept = NANOS_PER_SECOND;
        now.set(MONO + MS);
        assert_eq!(
            cause(reader.read()),
            Some(Untrusted::Suspended),
            "writer {recorded:?}, premise: generation 4, trusted ahead of the suspend, at the bracket that shows it"
        );
        reader.host_mut().current = Some(image(update(0, MONO)));
        assert_eq!(
            cause(reader.read()),
            Some(Untrusted::NoSnapshot),
            "writer {recorded:?}, premise: three attempts that each read a header of generation zero"
        );
        reader.host_mut().current = Some(image(update(6, MONO + 2 * MS)));
        now.set(MONO + 2 * MS);
        assert_eq!(
            cause(reader.read()),
            Some(Untrusted::NoWriterUpdate),
            "writer {recorded:?}: generation 6, written behind the suspend, at the reading that sets both floors at its date"
        );
        now.set(MONO + 3 * MS);
        assert_eq!(
            cause(reader.read()),
            Some(Untrusted::NoWriterUpdate),
            "writer {recorded:?}: the same bytes at the next reading"
        );
        reader.host_mut().current = Some(image(update(8, MONO + 2 * MS - 1)));
        now.set(MONO + 200 * MS);
        assert_eq!(
            cause(reader.read()),
            Some(Untrusted::Suspended),
            "writer {recorded:?}: an update dated 1 ns before the bracket that set both floors"
        );
        reader.host_mut().current = Some(image(update(10, MONO + 2 * MS)));
        assert_eq!(
            cause(reader.read()),
            None,
            "writer {recorded:?}: another generation dated at both floors"
        );
    }
}

/// Behind a shown suspend two refusals keep the cause `Suspended`, on a host with no recorded writer as on one that admits its writer: a snapshot that the reader read and trusted ahead of the suspend, dated before the bracket that shows it, and the generation and body last found ahead of the clock, also where their `as_of` lies after that bracket. A reader trusts generation 4 at the instant of its date; the boot clock gains one second, and the reading 1 ms on shows the suspend over generation 4. Generation 6, dated one second ahead of the clock, reads `Malformed` and is the pair found ahead; once the clock has passed its `as_of` the floor passes it and the memory of that find refuses it.
#[test]
fn behind_a_detected_suspend_a_snapshot_trusted_ahead_of_it_and_the_pair_found_ahead_read_suspended()
 {
    for recorded in [None, Some(ClockWriter::Admitted)] {
        let (mut reader, now) = trusting_at_its_date(recorded);
        reader.host_mut().slept = NANOS_PER_SECOND;
        now.set(MONO + MS);
        assert_eq!(
            cause(reader.read()),
            Some(Untrusted::Suspended),
            "writer {recorded:?}: generation 4, trusted ahead of the suspend, at the bracket that shows it"
        );
        reader.host_mut().current = Some(image(update(6, MONO + NANOS_PER_SECOND)));
        now.set(MONO + 2 * MS);
        assert_eq!(
            cause(reader.read()),
            Some(Untrusted::Malformed),
            "writer {recorded:?}, premise: generation 6, dated ahead of the reading's monotonic sample"
        );
        now.set(MONO + 2 * NANOS_PER_SECOND);
        assert_eq!(
            cause(reader.read()),
            Some(Untrusted::Suspended),
            "writer {recorded:?}: the pair found ahead, dated after the bracket that showed the suspend"
        );
    }
}

/// Behind a shown suspend the date that counts is the second monotonic sample of the bracket that showed it, also where that bracket's two samples differ, on a host with no recorded writer as on one that admits its writer. A reader trusts generation 4 at the instant of its date. The boot clock gains one second, and the bracket of the reading 1 ms on takes its first sample at 1 ms and its second 20 µs later: it shows the suspend over generation 4, which reads `Suspended`. Read 2 ms on, a body dated at that bracket's first sample and one dated 10 µs later, between the two samples, lie before the floor of the checks and read `Suspended`; a body dated at the second sample passes the checks and is refused by the condition behind them, as `NoWriterUpdate`; and a body dated 1 ns after the second sample, read 100 ms on, behind the hold that the checks keep on the admitting host, is trusted. A reader that keeps the first sample of that bracket trusts the body dated at the second.
#[test]
fn behind_a_suspend_shown_by_a_bracket_with_two_samples_the_second_sample_is_the_date_that_counts()
{
    const GAP: u64 = 20_000;
    for recorded in [None, Some(ClockWriter::Admitted)] {
        let (mut reader, now) = trusting_at_its_date(recorded);
        reader.host_mut().slept = NANOS_PER_SECOND;
        reader.host_mut().jitter.push_back(GAP);
        now.set(MONO + MS);
        assert_eq!(
            (cause(reader.read()), now.get()),
            (Some(Untrusted::Suspended), MONO + MS + GAP),
            "writer {recorded:?}, premise: generation 4 at the bracket that shows the suspend, whose samples stand 20 µs apart"
        );
        let (first, second) = (MONO + MS, MONO + MS + GAP);
        let mut judged = |generation: u16, as_of: u64, at: u64| {
            reader.host_mut().current = Some(image(update(generation, as_of)));
            now.set(at);
            cause(reader.read())
        };
        assert_eq!(
            [
                judged(6, first, MONO + 2 * MS),
                judged(8, first + GAP / 2, MONO + 2 * MS),
                judged(10, second, MONO + 2 * MS),
                judged(12, second + 1, MONO + 102 * MS),
            ],
            [
                Some(Untrusted::Suspended),
                Some(Untrusted::Suspended),
                Some(Untrusted::NoWriterUpdate),
                None,
            ],
            "writer {recorded:?}: bodies dated at the first sample, between the two, at the second and 1 ns after it"
        );
    }
}

/// The pair whose judgment set the second floor stays refused across an unordered attempt at its own date, on a host with no recorded writer as on one that admits its writer. The clock stands at the date of generation 4 through three readings. The first judges generation 4: every check passes, and the condition behind the checks refuses the pair. The second takes an unordered attempt over the same bytes: they pass the floor's check and read `UnorderedWriter`, the cause of the check that fails, and the reader keeps its pair. The third is ordered again and is the first that judges an ordered snapshot behind the unordered attempt: it sets both floors at the same date, keeps the same pair and refuses it. Generation 6 with that date, read 100 ms on, is trusted. On the admitting host the checks hold the first and the third reading, and the case ends each hold by failing the next clock sample. A reader that lets its pair go at an unordered attempt trusts generation 4 at the third reading, and one that judges the condition ahead of the writer's order names `NoWriterUpdate` at the second.
#[test]
fn the_pair_that_set_the_second_floor_stays_refused_across_an_unordered_attempt_at_its_own_date() {
    const DATED: u64 = CONSTRUCTED + 35 * MS;
    for recorded in [None, Some(ClockWriter::Admitted)] {
        let now = Rc::new(Cell::new(CONSTRUCTED));
        let host = Fake {
            recorded,
            ..ticking(update(4, DATED), &now)
        };
        let mut reader =
            Reader::new(host, ClockScale::UtcSmeared, 3, LIMIT).expect("a valid reader");
        now.set(DATED);
        let first = cause(reader.read());
        if recorded.is_some() {
            unheld(&mut reader);
        }
        reader.host_mut().unordered = true;
        let unordered = cause(reader.read());
        reader.host_mut().unordered = false;
        let third = cause(reader.read());
        reader.host_mut().current = Some(image(update(6, DATED)));
        now.set(DATED + 100 * MS);
        let update = cause(reader.read());
        assert_eq!(
            [first, unordered, third, update],
            [
                Some(Untrusted::NoWriterUpdate),
                Some(Untrusted::UnorderedWriter),
                Some(Untrusted::NoWriterUpdate),
                None,
            ],
            "writer {recorded:?}: generation 4 at its date, the same bytes behind an unordered attempt, the same bytes behind the next ordered one, and generation 6 with that date"
        );
    }
}

/// The reader keeps one pair beside its second floor, so a pair that a later reading displaced is judged by its date alone if it returns: a stated limit, on a host with no recorded writer as on one that admits its writer. The clock stands at the date of generation 4 through four readings. The first judges generation 4 and keeps it as the pair; the condition behind the checks refuses it. Each attempt of the second reads a header of generation zero, so the next ordered snapshot sets both floors anew. The third judges generation 6, dated at the same instant, keeps it in the place of generation 4 and refuses it. Generation 4 then returns with every byte it had: it is dated at both floors and is no longer the kept pair, and the fourth reading trusts it, with its bound of 500,000 ns at its own date. On the admitting host the case ends the hold of the first and of the third reading by failing the next clock sample. A reader that keeps every pair it has refused refuses generation 4 at the fourth reading.
#[test]
fn a_pair_displaced_by_a_second_pair_at_the_same_date_is_judged_by_its_date_if_it_returns() {
    const DATED: u64 = MONO;
    for recorded in [None, Some(ClockWriter::Admitted)] {
        let now = Rc::new(Cell::new(CONSTRUCTED));
        let host = Fake {
            recorded,
            ..ticking(update(4, DATED), &now)
        };
        let mut reader =
            Reader::new(host, ClockScale::UtcSmeared, 3, LIMIT).expect("a valid reader");
        now.set(DATED);
        let mut judged = |generation: u16| {
            reader.host_mut().current = Some(image(update(generation, DATED)));
            let reading = reader.read();
            if recorded.is_some() {
                unheld(&mut reader);
            }
            reading
        };
        let refused = Reading::untrusted(Untrusted::NoWriterUpdate);
        assert_eq!(
            [judged(4), judged(0), judged(6), judged(4)],
            [
                refused,
                Reading::untrusted(Untrusted::NoSnapshot),
                refused,
                Reading {
                    earliest: REAL - 500_000,
                    latest: REAL + 500_000,
                    trust: Trust::Trusted,
                },
            ],
            "writer {recorded:?}: generation 4, three attempts at generation zero, generation 6 with the same date, and generation 4 again"
        );
    }
}

#[test]
fn a_restarted_writer_is_trusted_only_behind_its_own_admission_and_update() {
    let (mut reader, now) = trusting();
    reader.host_mut().unordered = true;
    now.set(MONO + 200 * MS);
    assert_eq!(cause(reader.read()), Some(Untrusted::UnorderedWriter));
    reader.host_mut().unordered = false;
    now.set(MONO + 400 * MS);
    assert_eq!(
        cause(reader.read()),
        Some(Untrusted::NoWriterUpdate),
        "the body the earlier process wrote"
    );
    reader.host_mut().current = Some(image(update(8, MONO + 450 * MS)));
    now.set(MONO + 500 * MS);
    assert_eq!(cause(reader.read()), None);
}

#[test]
fn a_sample_that_spans_its_writer_s_end_is_refused_and_drops_the_held_snapshot() {
    for answers in [[true, false], [false, true], [false, false]] {
        let (mut reader, now) = trusting();
        now.set(MONO + 200 * MS);
        reader.host_mut().current = Some(image(update(8, MONO + 150 * MS)));
        reader.host_mut().answers.extend(answers);
        assert_eq!(
            cause(reader.read()),
            Some(Untrusted::UnorderedWriter),
            "{answers:?}"
        );
    }
    let torn = Fields {
        generation: 7,
        ..update(8, MONO + 150 * MS)
    };
    let (mut reader, now) = trusting();
    now.set(MONO + 200 * MS);
    reader.host_mut().current = Some(image(torn));
    assert_eq!(
        cause(reader.read()),
        None,
        "control: behind torn attempts under a living writer the held snapshot is judged again"
    );
    let (mut reader, now) = trusting();
    now.set(MONO + 200 * MS);
    reader.host_mut().current = Some(image(torn));
    reader.host_mut().answers.extend([true, false]);
    assert_eq!(cause(reader.read()), Some(Untrusted::NoSnapshot));
}

#[test]
fn a_trusted_sample_is_held_for_100_ms_on_a_recorded_host_and_an_untrusted_verdict_ends_the_hold() {
    let mut unrecorded = primed(SYNCED);
    let before = unrecorded.host_mut().segment_reads;
    for reads in [3, 6] {
        assert_eq!(cause(unrecorded.read()), None);
        assert_eq!(
            unrecorded.host_mut().segment_reads - before,
            reads,
            "control: a host that rests on no record samples at each reading"
        );
    }
    let (mut reader, now) = trusting();
    let sampled = reader.host_mut().segment_reads;
    for later in [3 * MS, 50 * MS, 102 * MS - 1] {
        now.set(MONO + later);
        assert_eq!(cause(reader.read()), None, "at {later}");
        assert_eq!(reader.host_mut().segment_reads, sampled, "at {later}");
    }
    now.set(MONO + 102 * MS);
    assert_eq!(cause(reader.read()), None);
    assert_eq!(reader.host_mut().segment_reads, sampled + 3);
    now.set(MONO + 110 * MS);
    reader.host_mut().marker = Some(MARKER + 1);
    assert_eq!(cause(reader.read()), Some(Untrusted::MarkerMismatch));
    assert_eq!(reader.host_mut().segment_reads, sampled + 3);
    now.set(MONO + 111 * MS);
    reader.host_mut().marker = Some(MARKER);
    assert_eq!(cause(reader.read()), None);
    assert_eq!(reader.host_mut().segment_reads, sampled + 6);
}

#[test]
fn the_hold_is_dated_from_the_clock_sample_ahead_of_the_attempt_s_opening_check() {
    let (mut reader, now) = trusting();
    let sampled = reader.host_mut().segment_reads;
    now.set(MONO + 200 * MS);
    reader.host_mut().check_ns = 20 * MS;
    reader.host_mut().stall_ns = 20 * MS;
    assert_eq!(cause(reader.read()), None);
    reader.host_mut().check_ns = 0;
    reader.host_mut().stall_ns = 0;
    assert_eq!(
        (reader.host_mut().segment_reads, now.get()),
        (sampled + 3, MONO + 260 * MS),
        "premise: a sample taken at 200 ms, whose opening check ends at 220 ms and whose clocks read 260 ms"
    );
    now.set(MONO + 300 * MS - 1);
    assert_eq!(cause(reader.read()), None);
    assert_eq!(reader.host_mut().segment_reads, sampled + 3);
    now.set(MONO + 300 * MS);
    assert_eq!(cause(reader.read()), None);
    assert_eq!(
        reader.host_mut().segment_reads,
        sampled + 6,
        "100 ms behind the sample ahead of the opening check, 80 ms behind that check's end and 40 ms behind the sample's clocks"
    );
}

#[test]
fn a_reversed_monotonic_clock_refuses_a_held_snapshot() {
    let (mut reader, now) = trusting();
    let sampled = reader.host_mut().segment_reads;
    now.set(MONO - 1);
    assert_eq!(cause(reader.read()), Some(Untrusted::Malformed));
    assert_eq!(reader.host_mut().segment_reads, sampled + 3);
}

#[test]
fn a_clock_sample_that_fails_trusts_no_attempt_holds_no_sample_and_ends_the_start_s_wait() {
    for sample in [1, 2] {
        let (mut reader, _now) = recorded(SYNCED);
        let read = reader.host_mut().clock_reads;
        reader.host_mut().failing = vec![read + sample];
        assert_eq!(
            reader.attempt(),
            Attempt::Retry { short: false },
            "sample {sample} of the attempt's two"
        );
        assert!(matches!(reader.attempt(), Attempt::Fresh(4, _)), "control");
    }

    let (mut reader, now) = trusting();
    let (sampled, read) = (
        reader.host_mut().segment_reads,
        reader.host_mut().clock_reads,
    );
    now.set(MONO + 50 * MS);
    reader.host_mut().failing = vec![read + 1];
    assert_eq!(cause(reader.read()), None);
    assert_eq!(
        reader.host_mut().segment_reads,
        sampled + 3,
        "inside the hold, a failed bracket takes a new sample"
    );

    let failing = |now: &Rc<Cell<u64>>| Fake {
        failing: vec![5],
        ..ticking(SYNCED, now)
    };
    let (mut reader, pauses) = waited(failing, Duration::from_millis(30), true);
    assert_eq!(
        (pauses, reader.host_mut().segment_reads),
        (Vec::new(), 3),
        "the wait's first sample, behind the four of the reader's construction"
    );
}

#[test]
fn the_floor_rises_behind_an_admission_whose_own_brackets_were_too_wide() {
    let (mut reader, now) = trusting();
    reader.host_mut().unordered = true;
    now.set(MONO + 200 * MS);
    assert_eq!(cause(reader.read()), Some(Untrusted::UnorderedWriter));
    reader.host_mut().unordered = false;
    reader.host_mut().jitter.extend([LIMIT + 1; 3]);
    now.set(MONO + 400 * MS);
    assert_eq!(
        cause(reader.read()),
        Some(Untrusted::NoWriterUpdate),
        "the body the earlier process wrote, judged by the bracket behind three that were too wide"
    );
    reader.host_mut().current = Some(image(update(8, MONO + 450 * MS)));
    now.set(MONO + 500 * MS);
    assert_eq!(cause(reader.read()), None);
}

#[test]
fn an_attempt_checks_the_writer_ahead_of_its_first_read_and_behind_its_last() {
    let (mut reader, _now) = recorded(SYNCED);
    assert!(matches!(reader.attempt(), Attempt::Fresh(4, _)));
    let body = HEADER_LEN as u64;
    assert_eq!(
        reader.host_mut().calls,
        [
            Call::Check,
            Call::Read(0),
            Call::Read(body),
            Call::Read(0),
            Call::Check
        ]
    );
}

#[test]
fn a_held_sample_is_judged_by_each_reading_s_own_clocks() {
    let (mut reader, now) = recorded(SYNCED);
    assert_eq!(cause(reader.read()), Some(Untrusted::NoWriterUpdate));
    reader.host_mut().current = Some(image(Fields {
        generation: 6,
        as_of: MONO + MS,
        void_after: MONO + 50 * MS,
        ..SYNCED
    }));
    now.set(MONO + 2 * MS);
    assert_eq!(cause(reader.read()), None);
    let sampled = reader.host_mut().segment_reads;
    now.set(MONO + 50 * MS + 1);
    assert_eq!(cause(reader.read()), Some(Untrusted::Stale));
    assert_eq!(reader.host_mut().segment_reads, sampled);

    let (mut reader, now) = trusting();
    let sampled = reader.host_mut().segment_reads;
    reader.host_mut().slept = NANOS_PER_SECOND;
    now.set(MONO + 30 * MS);
    assert_eq!(cause(reader.read()), Some(Untrusted::Suspended));
    assert_eq!(reader.host_mut().segment_reads, sampled);
}

/// The last snapshot that a reading found ahead of its monotonic sample is trusted by no later reading, on a host with no recorded writer and on one that admits its writer. Each reader's first reading reads a body dated before construction and sets the second floor over it, so the pair whose judgment set the second floor is that body, and the snapshot that then takes its place and is found ahead is refused by the memory of that find alone. The coarse clock that stamps `as_of` never leads the fine one, so an `as_of` ahead of the sample dates nothing: once the clock passes that `as_of` the same bytes read as no writer update, and as suspended behind a detected suspend, also where the reading that detected the suspend read another update. A later update is judged by its own `as_of`, also one below the refused `as_of`. The memory is the pair: the refused generation over a body that differs in its bound alone, and another generation over the refused body, are each judged by their own `as_of`, and the first reads with the interval of its own bound.
#[test]
fn the_last_snapshot_that_a_reading_found_ahead_of_the_clock_is_trusted_by_no_later_reading() {
    const SECOND: u64 = NANOS_PER_SECOND;
    let refused = |recorded: Option<ClockWriter>| {
        let now = Rc::new(Cell::new(CONSTRUCTED));
        let host = Fake {
            recorded,
            ..ticking(before_construction(SYNCED), &now)
        };
        let mut reader =
            Reader::new(host, ClockScale::UtcSmeared, 3, LIMIT).expect("a valid reader");
        assert_eq!(
            cause(reader.read()),
            Some(Untrusted::NoWriterUpdate),
            "writer {recorded:?}, premise: the first reading reads a body dated before construction"
        );
        reader.host_mut().current = Some(image(update(4, CONSTRUCTED + SECOND)));
        assert_eq!(
            cause(reader.read()),
            Some(Untrusted::Malformed),
            "writer {recorded:?}: an `as_of` one second ahead of the reading's monotonic sample"
        );
        (reader, now)
    };
    for recorded in [None, Some(ClockWriter::Admitted)] {
        let (mut reader, now) = refused(recorded);
        for seconds in [2, 3] {
            now.set(CONSTRUCTED + seconds * SECOND);
            assert_eq!(
                cause(reader.read()),
                Some(Untrusted::NoWriterUpdate),
                "writer {recorded:?}: the refused bytes {seconds} s behind construction, with no update between"
            );
        }
        reader.host_mut().current = Some(image(update(6, CONSTRUCTED + 500 * MS)));
        assert_eq!(
            cause(reader.read()),
            None,
            "writer {recorded:?}: an update dated behind construction and below the refused `as_of`"
        );
        reader.host_mut().current = Some(image(update(8, CONSTRUCTED + 3 * SECOND)));
        now.set(CONSTRUCTED + 4 * SECOND);
        assert_eq!(
            cause(reader.read()),
            None,
            "writer {recorded:?}: an update dated above the refused `as_of`"
        );

        let (mut reader, now) = refused(recorded);
        reader.host_mut().slept = 3_600 * SECOND;
        now.set(CONSTRUCTED + 500 * MS);
        assert_eq!(
            cause(reader.read()),
            Some(Untrusted::Malformed),
            "writer {recorded:?}: the same bytes, still ahead, at the reading that detects an hour's suspend"
        );
        now.set(CONSTRUCTED + 2 * SECOND);
        assert_eq!(
            cause(reader.read()),
            Some(Untrusted::Suspended),
            "writer {recorded:?}: the refused bytes behind the detected suspend, with no update between"
        );

        let (mut reader, now) = refused(recorded);
        reader.host_mut().slept = 3_600 * SECOND;
        reader.host_mut().current = Some(image(update(6, CONSTRUCTED + 250 * MS)));
        now.set(CONSTRUCTED + 500 * MS);
        assert_eq!(
            cause(reader.read()),
            Some(Untrusted::Suspended),
            "writer {recorded:?}: another update, dated below the reading that detects the suspend"
        );
        reader.host_mut().current = Some(image(update(4, CONSTRUCTED + SECOND)));
        now.set(CONSTRUCTED + 2 * SECOND);
        assert_eq!(
            cause(reader.read()),
            Some(Untrusted::Suspended),
            "writer {recorded:?}: the refused generation and body again, behind a suspend detected over another update"
        );

        let (mut reader, now) = refused(recorded);
        reader.host_mut().current = Some(image(Fields {
            bound: 900_000,
            ..update(4, CONSTRUCTED + SECOND)
        }));
        now.set(CONSTRUCTED + 2 * SECOND);
        assert_eq!(
            reader.read(),
            Reading {
                earliest: REAL - 950_000,
                latest: REAL + 950_000,
                trust: Trust::Trusted,
            },
            "writer {recorded:?}: the refused generation over a body that differs from the refused one in its bound alone, whose own bound of 900,000 ns grows over 1 s at 50,000 ppb"
        );

        let (mut reader, now) = refused(recorded);
        reader.host_mut().current = Some(image(update(6, CONSTRUCTED + SECOND)));
        now.set(CONSTRUCTED + 2 * SECOND);
        assert_eq!(
            cause(reader.read()),
            None,
            "writer {recorded:?}: another generation over the refused body, once the clock has passed its `as_of`"
        );
    }
}

/// A reading that ends at its brackets gives no verdict, and the snapshot its attempts read ahead of the clock is still trusted by no later reading. Each host first reads a body dated before construction, the reading at which its reader sets its second floor. The segment then holds a snapshot dated one second behind construction. Every attempt of the next reading reads it whole, each with a closing monotonic sample below that `as_of`, and each of the reading's four brackets is wider than the limit. Two seconds behind construction a tight reading reads the same bytes, with no update between.
#[test]
fn a_reading_that_ends_at_its_brackets_keeps_the_snapshot_it_read_ahead_of_the_clock() {
    const SECOND: u64 = NANOS_PER_SECOND;
    for recorded in [None, Some(ClockWriter::Admitted)] {
        let now = Rc::new(Cell::new(CONSTRUCTED));
        let host = Fake {
            recorded,
            ..ticking(before_construction(SYNCED), &now)
        };
        let mut reader =
            Reader::new(host, ClockScale::UtcSmeared, 3, LIMIT).expect("a valid reader");
        assert_eq!(
            cause(reader.read()),
            Some(Untrusted::NoWriterUpdate),
            "writer {recorded:?}, premise: a body dated before construction"
        );
        reader.host_mut().current = Some(image(update(4, CONSTRUCTED + SECOND)));
        reader.host_mut().jitter.extend([LIMIT + 1; 4]);
        assert_eq!(
            cause(reader.read()),
            Some(Untrusted::UnboundedBracket),
            "writer {recorded:?}: three attempts read the snapshot whole, and the reading's four brackets are each wider than the limit"
        );
        now.set(CONSTRUCTED + 2 * SECOND);
        assert_eq!(
            cause(reader.read()),
            Some(Untrusted::NoWriterUpdate),
            "writer {recorded:?}: the same bytes at a tight reading 2 s behind construction, with no update between"
        );
    }
}

/// A thread that stands still between an attempt's closing monotonic sample and the reading's bracket gives the verdict a sample behind the snapshot's `as_of`, so the verdict's own check does not find the snapshot ahead. The attempt's closing sample, taken behind its three reads, did, and the reading does not trust the snapshot, nor does a later one. Each host first reads a body dated before construction, the reading at which its reader sets its second floor. The segment then holds a snapshot dated one second behind construction: an attempt reads it with both samples at 900 ms, and the bracket behind it reads 1,100 ms. The control: an update dated between its attempt's opening sample and its closing one is trusted, since a sample that precedes the reads does not show the body ahead.
#[test]
fn a_thread_that_stood_behind_its_attempt_keeps_the_snapshot_the_attempt_read_ahead_of_the_clock() {
    const SECOND: u64 = NANOS_PER_SECOND;
    let (early, late) = (CONSTRUCTED + 900 * MS, CONSTRUCTED + 1_100 * MS);
    for recorded in [None, Some(ClockWriter::Admitted)] {
        let host = Fake {
            current: Some(image(before_construction(SYNCED))),
            marker: Some(MARKER),
            last: [REAL, CONSTRUCTED, CONSTRUCTED + BOOT_OFFSET],
            recorded,
            ..Fake::default()
        };
        let mut reader =
            Reader::new(host, ClockScale::UtcSmeared, 3, LIMIT).expect("a valid reader");
        assert_eq!(
            cause(reader.read()),
            Some(Untrusted::NoWriterUpdate),
            "writer {recorded:?}, premise: a body dated before construction"
        );
        let host = reader.host_mut();
        host.current = Some(image(update(4, CONSTRUCTED + SECOND)));
        host.clock_queue(ClockId::Monotonic, &[early, early, late, late]);
        host.clock_queue(ClockId::Boottime, &[late + BOOT_OFFSET]);
        assert_eq!(
            cause(reader.read()),
            Some(Untrusted::NoWriterUpdate),
            "writer {recorded:?}: an attempt that ended 100 ms ahead of the snapshot's `as_of`, judged at a bracket 100 ms behind it"
        );
        reader.host_mut().at(CONSTRUCTED + 2 * SECOND);
        assert_eq!(
            cause(reader.read()),
            Some(Untrusted::NoWriterUpdate),
            "writer {recorded:?}: the same bytes 2 s behind construction, with no update between"
        );
        let (opened, closed) = (
            CONSTRUCTED + 3 * SECOND - 10 * MS,
            CONSTRUCTED + 3 * SECOND + 10 * MS,
        );
        let host = reader.host_mut();
        host.current = Some(image(update(6, CONSTRUCTED + 3 * SECOND)));
        host.clock_queue(ClockId::Monotonic, &[opened, closed]);
        host.clock_queue(ClockId::Boottime, &[closed + BOOT_OFFSET]);
        assert_eq!(
            cause(reader.read()),
            None,
            "writer {recorded:?}, control: an update dated behind its attempt's opening sample and ahead of its closing one"
        );
    }
}

/// The refusal of the snapshot last found ahead of the clock holds where a later reading yields no body and judges the snapshot the reader holds. The reader's first reading reads a body dated before construction and sets the second floor over it, so the pair whose judgment set the second floor is that body and not the snapshot found ahead. Generation 4, dated one second behind construction, then takes that body's place, and the next reading finds it ahead of the clock. Two seconds behind construction every header shows generation 5 under a valid magic number while the writer's order holds: each of the three attempts retries, none is unordered and none reads a wiped file, so the reader keeps its snapshot and judges it again. That snapshot is the pair found ahead, and it reads as no writer update.
#[test]
fn the_snapshot_found_ahead_is_refused_where_a_later_reading_judges_it_from_the_reader_s_hold() {
    const SECOND: u64 = NANOS_PER_SECOND;
    let found = update(4, CONSTRUCTED + SECOND);
    let now = Rc::new(Cell::new(CONSTRUCTED));
    let host = Fake {
        recorded: None,
        ..ticking(before_construction(SYNCED), &now)
    };
    let mut reader = Reader::new(host, ClockScale::UtcSmeared, 3, LIMIT).expect("a valid reader");
    assert_eq!(
        cause(reader.read()),
        Some(Untrusted::NoWriterUpdate),
        "premise: the first reading reads a body dated before construction"
    );
    reader.host_mut().current = Some(image(found));
    assert_eq!(
        cause(reader.read()),
        Some(Untrusted::Malformed),
        "premise: generation 4, dated one second ahead of the reading's monotonic sample"
    );
    reader.host_mut().current = Some(image(Fields {
        generation: 5,
        ..found
    }));
    now.set(CONSTRUCTED + 2 * SECOND);
    let before = reader.host_mut().segment_reads;
    assert_eq!(
        cause(reader.read()),
        Some(Untrusted::NoWriterUpdate),
        "the held generation 4 behind three attempts at generation 5, one second past its `as_of`"
    );
    assert_eq!(
        reader.host_mut().segment_reads - before,
        9,
        "premise: three attempts, none of which yields a body"
    );
}

/// The reader keeps the pair that a reading last found ahead of the clock, whatever the dates of the pairs. One reader finds generation 4, dated four seconds behind construction, ahead of the clock, and then generation 6, dated one second behind construction, ahead as well: generation 6 is the later find and the earlier date. Two seconds behind construction generation 6 stands unchanged, one second past its `as_of`, and reads as no writer update.
#[test]
fn the_pair_last_found_ahead_is_the_one_the_reader_keeps() {
    const SECOND: u64 = NANOS_PER_SECOND;
    let now = Rc::new(Cell::new(CONSTRUCTED));
    let host = Fake {
        recorded: None,
        ..ticking(update(4, CONSTRUCTED + 4 * SECOND), &now)
    };
    let mut reader = Reader::new(host, ClockScale::UtcSmeared, 3, LIMIT).expect("a valid reader");
    assert_eq!(
        cause(reader.read()),
        Some(Untrusted::Malformed),
        "premise: generation 4, dated four seconds ahead of the reading's monotonic sample"
    );
    reader.host_mut().current = Some(image(update(6, CONSTRUCTED + SECOND)));
    now.set(CONSTRUCTED + 500 * MS);
    assert_eq!(
        cause(reader.read()),
        Some(Untrusted::Malformed),
        "premise: generation 6, dated 500 ms ahead of the reading's monotonic sample"
    );
    now.set(CONSTRUCTED + 2 * SECOND);
    assert_eq!(
        cause(reader.read()),
        Some(Untrusted::NoWriterUpdate),
        "generation 6 unchanged, one second past its `as_of`"
    );
}

/// A snapshot that the reader's first reading found ahead of the clock also set the second floor, so it stays refused where a later find displaced it from the memory of the pair found ahead, on a host with no recorded writer as on one that admits its writer. Generation 4, dated four seconds behind construction, stands in the segment at the first reading, which reads `Malformed`: that reading is the first that judges an ordered snapshot, and it keeps generation 4 as the pair that set the second floor. Generation 6, dated one second behind construction, is found ahead 500 ms on and takes the place of generation 4 in the memory of the pair found ahead. Five seconds behind construction generation 4 stands in the segment again with every byte it had: the writer-update check judges it by its `as_of` alone and passes it, and the condition behind the checks refuses it. A reader with the checks alone trusts bytes that stood in the segment before its first reading.
#[test]
fn a_snapshot_found_ahead_at_the_first_reading_and_displaced_by_a_later_find_stays_refused_if_it_returns()
 {
    const SECOND: u64 = NANOS_PER_SECOND;
    for recorded in [None, Some(ClockWriter::Admitted)] {
        let now = Rc::new(Cell::new(CONSTRUCTED));
        let host = Fake {
            recorded,
            ..ticking(update(4, CONSTRUCTED + 4 * SECOND), &now)
        };
        let mut reader =
            Reader::new(host, ClockScale::UtcSmeared, 3, LIMIT).expect("a valid reader");
        let first = cause(reader.read());
        reader.host_mut().current = Some(image(update(6, CONSTRUCTED + SECOND)));
        now.set(CONSTRUCTED + 500 * MS);
        let second = cause(reader.read());
        reader.host_mut().current = Some(image(update(4, CONSTRUCTED + 4 * SECOND)));
        now.set(CONSTRUCTED + 5 * SECOND);
        let returned = cause(reader.read());
        assert_eq!(
            [first, second, returned],
            [
                Some(Untrusted::Malformed),
                Some(Untrusted::Malformed),
                Some(Untrusted::NoWriterUpdate),
            ],
            "writer {recorded:?}: generation 4 ahead of the clock at the first reading, generation 6 ahead of it 500 ms on, and generation 4 again one second past its `as_of`"
        );
    }
}

#[test]
fn a_sample_longer_than_one_second_fails_its_attempt_on_a_recorded_host() {
    let newer = Fields {
        bound: 900_000,
        ..update(8, MONO + 150 * MS)
    };
    let (mut reader, now) = trusting();
    now.set(MONO + 200 * MS);
    reader.host_mut().current = Some(image(newer));
    reader.host_mut().stall_ns = NANOS_PER_SECOND + 1;
    let before = reader.host_mut().segment_reads;
    let reading = reader.read();
    assert_eq!(reader.host_mut().segment_reads - before, 9);
    assert_eq!(cause(reading), None);
    assert_eq!(
        reading.latest - reading.earliest,
        2 * (500_000 + 159_951),
        "the held body's bound of 500,000 ns grown over 3.199000003 s at 50,000 ppb: {reading:?}"
    );

    let (mut reader, now) = trusting();
    now.set(MONO + 200 * MS);
    reader.host_mut().current = Some(image(newer));
    reader.host_mut().stall_ns = NANOS_PER_SECOND;
    let reading = reader.read();
    assert_eq!(cause(reading), None);
    assert_eq!(
        reading.latest - reading.earliest,
        2 * (900_000 + 52_500),
        "the new body's bound of 900,000 ns grown over 1.05 s at 50,000 ppb: {reading:?}"
    );
}

fn unrecorded() -> (Reader<Fake>, Rc<Cell<u64>>) {
    let now = Rc::new(Cell::new(CONSTRUCTED));
    let host = Fake {
        recorded: None,
        ..ticking(before_construction(SYNCED), &now)
    };
    let mut reader = Reader::new(host, ClockScale::UtcSmeared, 3, LIMIT).unwrap();
    now.set(MONO);
    reader.host_mut().current = Some(image(update(4, MONO - NANOS_PER_SECOND)));
    (reader, now)
}

/// A reader on a host with no recorded writer whose first reading, at `CONSTRUCTED`, read a body written before construction and set its second floor there; the clocks then stand at `MONO` and the segment holds generation 4, dated one second before.
fn unrecorded_primed() -> (Reader<Fake>, Rc<Cell<u64>>) {
    let now = Rc::new(Cell::new(CONSTRUCTED));
    let host = Fake {
        recorded: None,
        ..ticking(before_construction(SYNCED), &now)
    };
    let mut reader = Reader::new(host, ClockScale::UtcSmeared, 3, LIMIT).unwrap();
    assert_eq!(
        cause(reader.read()),
        Some(Untrusted::NoWriterUpdate),
        "premise: the first reading reads the body written before construction"
    );
    now.set(MONO);
    reader.host_mut().current = Some(image(update(4, MONO - NANOS_PER_SECOND)));
    (reader, now)
}

/// An attempt longer than one second yields no body. A reader that has read nothing is left with no snapshot behind three such attempts, and a reader that holds the body its first reading read judges that body again.
#[test]
fn an_attempt_longer_than_one_second_fails_on_a_host_with_no_recorded_writer() {
    const OVER: u64 = NANOS_PER_SECOND + 1;
    for (stall_ns, stall_closing, check_ns, slow) in [
        (OVER, false, 0, "a stall ahead of the body read"),
        (OVER, true, 0, "a stall ahead of the closing header read"),
        (0, false, OVER, "each of its two checks"),
        (
            0,
            false,
            NANOS_PER_SECOND / 2 + 1,
            "two checks of half a second and one nanosecond each",
        ),
    ] {
        let (mut reader, _now) = unrecorded();
        let host = reader.host_mut();
        (host.stall_ns, host.stall_closing, host.check_ns) = (stall_ns, stall_closing, check_ns);
        assert_eq!(
            cause(reader.read()),
            Some(Untrusted::NoSnapshot),
            "three attempts, each longer than a second by {slow}"
        );
        assert_eq!(reader.host_mut().segment_reads, 9, "{slow}");

        let (mut reader, _now) = unrecorded_primed();
        let host = reader.host_mut();
        (host.stall_ns, host.stall_closing, host.check_ns) = (stall_ns, stall_closing, check_ns);
        let before = host.segment_reads;
        assert_eq!(
            cause(reader.read()),
            Some(Untrusted::NoWriterUpdate),
            "three attempts, each longer than a second by {slow}, leave the body written before construction"
        );
        assert_eq!(reader.host_mut().segment_reads - before, 9, "{slow}");
    }

    let (mut reader, _now) = unrecorded_primed();
    reader.host_mut().stall_ns = NANOS_PER_SECOND;
    let clock_reads = reader.host_mut().clock_reads;
    let reading = reader.read();
    assert_eq!(cause(reading), None);
    assert_eq!(
        reading.latest - reading.earliest,
        2 * (500_000 + 100_000),
        "the body's bound of 500,000 ns grown over 2 s at 50,000 ppb: {reading:?}"
    );
    assert_eq!(
        reader.host_mut().clock_reads - clock_reads,
        6,
        "the attempt's two samples, the realtime clock and one bracket"
    );
}

#[test]
fn a_refusal_read_by_an_attempt_longer_than_one_second_ends_the_held_snapshot() {
    fn holding() -> (Reader<Fake>, Rc<Cell<u64>>) {
        let (mut reader, now) = unrecorded_primed();
        assert_eq!(cause(reader.read()), None);
        (reader, now)
    }
    let newer = update(8, MONO + 150 * MS);
    let refusals = [
        (
            Fields {
                version: 3,
                ..newer
            },
            Untrusted::Unsupported,
        ),
        (Fields { bound: -1, ..newer }, Untrusted::Malformed),
    ];
    for (refused, why) in refusals {
        for (host, held) in [
            ("no recorded writer", holding as fn() -> _),
            ("an admitted writer", trusting),
        ] {
            let (mut reader, now) = held();
            now.set(now.get() + 200 * MS);
            reader.host_mut().current = Some(image(refused));
            reader.host_mut().stall_ns = NANOS_PER_SECOND + 1;
            let before = reader.host_mut().segment_reads;
            assert_eq!(cause(reader.read()), Some(why), "{host}");
            assert_eq!(reader.host_mut().segment_reads - before, 3, "{host}");

            reader.host_mut().stall_ns = 0;
            reader.host_mut().current = Some(image(update(9, MONO + 150 * MS)));
            assert_eq!(
                cause(reader.read()),
                Some(Untrusted::NoSnapshot),
                "{host}: behind {why:?}, three attempts at an odd generation"
            );
        }
    }
}

#[test]
fn a_short_read_by_an_attempt_longer_than_one_second_reads_missing() {
    let (mut reader, _now) = unrecorded();
    reader.host_mut().current = Some(image(SYNCED)[..79].to_vec());
    reader.host_mut().stall_ns = NANOS_PER_SECOND + 1;
    assert_eq!(cause(reader.read()), Some(Untrusted::Missing));
}

fn stored(generation: u16, low: Fields, high: Fields) -> Vec<u8> {
    let mut bytes = image(Fields { generation, ..low });
    bytes[48..80].copy_from_slice(&image(high)[48..80]);
    bytes
}

fn whole(fields: Fields) -> Body {
    Body {
        as_of: fields.as_of,
        void_after: fields.void_after,
        bound: fields.bound as u64,
        marker: fields.marker,
        drift_ppb: fields.drift_ppb,
        status: fields.status,
        disruption_support: fields.support == 1,
    }
}

#[test]
fn a_body_store_seen_ahead_of_its_odd_generation_is_refused_and_an_ordered_writer_shows_none() {
    let publication = |n: u64| Fields {
        as_of: MONO - (9 - n) * 100 * MS,
        bound: 500_000 + n as i64 * 100_000,
        ..SYNCED
    };
    let bodies = [publication(0), publication(1), publication(2)];
    let mut states = vec![stored(4, bodies[0], bodies[0])];
    for (update, generation) in [(1, 4_u16), (2, 6)] {
        let (old, new) = (bodies[update - 1], bodies[update]);
        states.extend([
            stored(generation + 1, old, old),
            stored(generation + 1, new, old),
            stored(generation + 1, new, new),
            stored(generation + 2, new, new),
        ]);
    }
    let reader_over = |unordered: bool, reads: [&Vec<u8>; 3]| {
        let host = Fake {
            unordered,
            ..Fake::holding(SYNCED)
        };
        let mut reader = Reader::new(host, ClockScale::UtcSmeared, 3, LIMIT).unwrap();
        reader
            .host_mut()
            .then(reads.map(|bytes| Some(bytes.clone())));
        reader
    };
    let published = [
        Attempt::Fresh(4, whole(bodies[0])),
        Attempt::Fresh(6, whole(bodies[1])),
        Attempt::Fresh(8, whole(bodies[2])),
    ];
    let (mut adopted, mut retried) = (0, 0);
    for first in 0..states.len() {
        for second in first..states.len() {
            for third in second..states.len() {
                let reads = [&states[first], &states[second], &states[third]];
                match reader_over(false, reads).attempt() {
                    Attempt::Retry { short: false } => retried += 1,
                    attempt => {
                        assert!(
                            published.contains(&attempt),
                            "reads at states {first}, {second} and {third}: {attempt:?}"
                        );
                        adopted += 1;
                    }
                }
            }
        }
    }
    assert_eq!(
        (adopted, retried),
        (3, 162),
        "of the 165 placements of three reads over nine states, the three inside one even state"
    );
    let early = stored(4, bodies[1], bodies[0]);
    let mixed = Body {
        as_of: bodies[1].as_of,
        void_after: bodies[1].void_after,
        ..whole(bodies[0])
    };
    assert!(!states.contains(&early));
    let reads = [&states[0], &early, &early];
    assert_eq!(
        reader_over(false, reads).attempt(),
        Attempt::Fresh(4, mixed),
        "a reader whose host calls the stores ordered adopts the mixed body"
    );
    assert_eq!(
        reader_over(true, reads).attempt(),
        Attempt::Unordered(4, mixed)
    );
    assert_eq!(
        cause(reader_over(true, reads).read()),
        Some(Untrusted::UnorderedWriter)
    );
}

fn waited_within(
    host: impl FnOnce(&Rc<Cell<u64>>) -> Fake,
    bound: Duration,
    moving: bool,
    stop_at: Option<usize>,
    width_ns: u64,
) -> (Reader<Fake>, Vec<Duration>) {
    let now = Rc::new(Cell::new(MONO));
    let mut pauses = Vec::new();
    let mut asked = 0;
    let reader = Reader::new(host(&now), ClockScale::UtcSmeared, 3, LIMIT).expect("a valid reader");
    let reader = opened_waiting(
        reader,
        bound,
        |time| {
            pauses.push(time);
            if moving {
                now.set(now.get() + time.as_nanos() as u64);
            }
        },
        || {
            asked += 1;
            stop_at.is_some_and(|at| asked >= at)
        },
        width_ns,
    );
    (reader, pauses)
}

fn waited(
    host: impl FnOnce(&Rc<Cell<u64>>) -> Fake,
    bound: Duration,
    moving: bool,
) -> (Reader<Fake>, Vec<Duration>) {
    waited_within(host, bound, moving, None, u64::MAX)
}

const SHORT: Duration = Duration::from_millis(10);

#[test]
fn the_start_s_wait_ends_at_a_requested_stop() {
    let thirty = Duration::from_secs(30);
    let untrusted = |now: &Rc<Cell<u64>>| ticking(SYNCED, now);
    let (mut reader, pauses) = waited_within(untrusted, thirty, true, Some(3), u64::MAX);
    assert_eq!(pauses, vec![SHORT; 2], "the third answer asks the stop");
    assert_eq!(reader.host_mut().segment_reads, 9, "three readings");
    assert_eq!(cause(reader.read()), Some(Untrusted::NoWriterUpdate));

    let (mut reader, pauses) = waited_within(untrusted, thirty, true, Some(1), u64::MAX);
    assert_eq!(pauses, Vec::new(), "a stop requested ahead of the wait");
    assert_eq!(reader.host_mut().segment_reads, 3, "one reading");
}

#[test]
fn the_start_s_wait_passes_a_trusted_reading_wider_than_its_caller_admits() {
    const WIDTH: u64 = 10 * MS;
    let thirty = Duration::from_secs(30);
    let bounded = |bound: u64, generation: u16| Fields {
        bound: bound as i64,
        ..update(generation, MONO)
    };
    let (wide, narrow) = (bounded(6 * MS, 6), bounded(MS, 8));
    // Each reader takes its first reading ahead of its wait, over `SYNCED`, which is dated a second before it: that reading sets the second floor at `MONO` and trusts nothing. The wait then judges the bodies of `updates`, one for each segment read and each dated at the second floor.
    let waited = |updates: Vec<Fields>, bound: Duration| {
        let now = Rc::new(Cell::new(MONO));
        let host = Fake {
            recorded: None,
            ..ticking(SYNCED, &now)
        };
        let mut reader =
            Reader::new(host, ClockScale::UtcSmeared, 3, LIMIT).expect("a valid reader");
        assert_eq!(
            cause(reader.read()),
            Some(Untrusted::NoWriterUpdate),
            "premise: the first reading sets the second floor over the body that stood before it"
        );
        let updates = updates.into_iter().map(|fields| Some(image(fields)));
        reader.host_mut().then(updates);
        let mut pauses = Vec::new();
        let pause = |time: Duration| {
            pauses.push(time);
            now.set(now.get() + time.as_nanos() as u64);
        };
        let reader = opened_waiting(reader, bound, pause, || false, WIDTH);
        (reader, pauses)
    };
    let (mut reader, pauses) = waited([vec![wide; 6], vec![narrow]].concat(), thirty);
    assert_eq!(pauses, vec![SHORT; 2], "two readings 12 ms wide");
    let reading = reader.read();
    assert_eq!(reading.trust, Trust::Trusted);
    assert!(reading.latest - reading.earliest <= WIDTH, "{reading:?}");

    let (mut reader, pauses) = waited(vec![wide], Duration::from_millis(30));
    assert_eq!(pauses, vec![SHORT; 3], "the bound ends the wait");
    let reading = reader.read();
    assert_eq!(reading.trust, Trust::Trusted);
    assert!(reading.latest - reading.earliest > WIDTH, "{reading:?}");

    let (_, pauses) = waited(vec![bounded(5 * MS, 6)], thirty);
    assert_eq!(pauses, Vec::new(), "a reading exactly 10 ms wide");

    // The same waits over a reader that has read nothing. The wait's first reading passes every check, and the condition behind the checks refuses the pair it judged, so the wait goes on to the writer's next publication.
    let unrecorded = |fields: Fields, now: &Rc<Cell<u64>>| Fake {
        recorded: None,
        ..ticking(fields, now)
    };
    let narrows = |now: &Rc<Cell<u64>>| {
        let mut host = unrecorded(wide, now);
        host.then(std::iter::repeat_n(Some(image(wide)), 6).chain([Some(image(narrow))]));
        host
    };
    let (mut reader, pauses) = waited_within(narrows, thirty, true, None, WIDTH);
    assert_eq!(
        pauses,
        vec![SHORT; 2],
        "two readings of the pair that the wait's first reading judged"
    );
    let reading = reader.read();
    assert_eq!(reading.trust, Trust::Trusted);
    assert!(reading.latest - reading.earliest <= WIDTH, "{reading:?}");

    let stays = |now: &Rc<Cell<u64>>| unrecorded(wide, now);
    let (mut reader, pauses) = waited_within(stays, Duration::from_millis(30), true, None, WIDTH);
    assert_eq!(pauses, vec![SHORT; 3], "the bound ends the wait");
    assert_eq!(
        cause(reader.read()),
        Some(Untrusted::NoWriterUpdate),
        "the pair that the wait's first reading judged, with no publication behind it"
    );

    let exact = |now: &Rc<Cell<u64>>| {
        let stood = bounded(5 * MS, 6);
        let next = Fields {
            bound: (5 * MS) as i64,
            ..update(8, MONO + 10 * MS)
        };
        let mut host = unrecorded(stood, now);
        host.then(std::iter::repeat_n(Some(image(stood)), 3).chain([Some(image(next))]));
        host
    };
    let (_, pauses) = waited_within(exact, thirty, true, None, WIDTH);
    assert_eq!(
        pauses,
        vec![SHORT],
        "one pause ahead of the writer's next publication, which reads exactly 10 ms wide"
    );
}

/// Each simulated reading uses the same image for all three segment reads. Readings are 10 ms apart; `turns` is the first synchronized reading's zero-based index.
fn moving(host: &mut Fake, steps: u16, turns: u16) {
    for step in 0..steps {
        let fields = Fields {
            status: i32::from(step >= turns),
            ..update(6 + 2 * step, MONO + u64::from(step) * 10 * MS)
        };
        host.then(std::iter::repeat_n(Some(image(fields)), 3));
    }
}

#[test]
fn the_start_s_wait_goes_on_only_while_the_segment_is_written_and_a_recorded_host_admits_a_process()
{
    let thirty = Duration::from_secs(30);
    let second = vec![SHORT; 100];
    for recorded in [None, Some(ClockWriter::Admitted)] {
        let still = |now: &Rc<Cell<u64>>| Fake {
            recorded,
            ..ticking(
                Fields {
                    status: 0,
                    ..update(6, MONO)
                },
                now,
            )
        };
        let (mut reader, pauses) = waited(still, thirty, true);
        assert_eq!(pauses, second, "a generation that stands on {recorded:?}");
        assert_eq!(cause(reader.read()), Some(Untrusted::Unknown));

        let turns = |now: &Rc<Cell<u64>>| {
            let mut host = Fake {
                recorded,
                ..ticking(SYNCED, now)
            };
            moving(&mut host, 200, 150);
            host
        };
        let (mut reader, pauses) = waited(turns, thirty, true);
        assert_eq!(
            pauses,
            vec![SHORT; 150],
            "a generation that moves under a status that turns at 1.5 s on {recorded:?}"
        );
        assert_eq!(
            reader.host_mut().segment_reads,
            151 * 3,
            "the reading behind the last pause ends the wait"
        );
    }

    let absent = |now: &Rc<Cell<u64>>| {
        let mut host = Fake {
            recorded: Some(ClockWriter::NoRecord),
            unordered: true,
            ..ticking(SYNCED, now)
        };
        moving(&mut host, 200, 0);
        host
    };
    let (mut reader, pauses) = waited(absent, thirty, true);
    assert_eq!(pauses, second, "a record that is absent throughout");
    assert_eq!(reader.host_mut().segment_reads, 101 * 3);

    let living = |now: &Rc<Cell<u64>>| {
        let mut host = ticking(SYNCED, now);
        moving(&mut host, 200, 200);
        host
    };
    let (_, pauses) = waited(living, Duration::from_millis(1_500), true);
    assert_eq!(
        pauses,
        vec![SHORT; 150],
        "control: under an admitted process that writes, the bound ends the wait"
    );

    let halts = |now: &Rc<Cell<u64>>| {
        let mut host = ticking(SYNCED, now);
        moving(&mut host, 50, 200);
        host
    };
    let (_, pauses) = waited(halts, thirty, true);
    assert_eq!(
        pauses,
        vec![SHORT; 149],
        "a generation that last moved at the 50th reading: 49 pauses to it and 100 behind it"
    );

    let ends = |now: &Rc<Cell<u64>>| {
        let mut host = Fake {
            ends_at: Some(MONO + 500 * MS),
            ..ticking(SYNCED, now)
        };
        moving(&mut host, 400, 400);
        host
    };
    let (mut reader, pauses) = waited(ends, thirty, true);
    assert_eq!(
        pauses,
        vec![SHORT; 149],
        "a process last admitted at the 50th reading, under a generation that moves on: 49 pauses to it and 100 behind it"
    );
    assert_eq!(reader.host_mut().writer(), ClockWriter::Gone);
}

#[test]
fn the_start_s_wait_ends_at_the_first_trusted_reading() {
    let (mut reader, pauses) = waited(
        |now| {
            // Four readings of three segment reads each take generation 6, dated 35 ms ahead of the clock, and read `Malformed`; the fifth, at 40 ms, takes another snapshot, generation 8 with the same date.
            let mut host = ticking(update(6, MONO + 35 * MS), now);
            let ahead = std::iter::repeat_n(Some(image(update(6, MONO + 35 * MS))), 4 * 3);
            host.then(ahead.chain([Some(image(update(8, MONO + 35 * MS)))]));
            host
        },
        Duration::from_secs(30),
        true,
    );
    assert_eq!(pauses, vec![SHORT; 4]);
    assert_eq!(cause(reader.read()), None);
}

/// One snapshot dated 35 ms ahead of the clock stands in the segment from the reader's construction on, and no update follows. The wait's readings at 0, 10, 20 and 30 ms find it ahead of the clock and read `Malformed`; each reading from 40 ms on reads the same bytes behind their date as `NoWriterUpdate`, which ends no wait. The generation is first seen at the first reading and never changes, so under a bound of 30 s the wait ends at its idle second: 100 pauses, and the reading at 1,000 ms ends it. Under a bound of 100 ms the wait ends at the bound: ten pauses, and the reading at 100 ms ends it. A reader that trusts the bytes once the clock has passed their date ends either wait behind four pauses, at trust.
#[test]
fn the_start_s_wait_ends_without_trust_over_a_snapshot_it_read_ahead_of_the_clock() {
    for recorded in [None, Some(ClockWriter::Admitted)] {
        let ahead = |now: &Rc<Cell<u64>>| Fake {
            recorded,
            ..ticking(update(6, MONO + 35 * MS), now)
        };
        let (mut reader, pauses) = waited(ahead, Duration::from_secs(30), true);
        assert_eq!(
            pauses,
            vec![SHORT; 100],
            "writer {recorded:?}: the idle second ends the wait"
        );
        assert_eq!(cause(reader.read()), Some(Untrusted::NoWriterUpdate));

        let (mut reader, pauses) = waited(ahead, Duration::from_millis(100), true);
        assert_eq!(
            pauses,
            vec![SHORT; 10],
            "writer {recorded:?}: the bound ends the wait"
        );
        assert_eq!(cause(reader.read()), Some(Untrusted::NoWriterUpdate));
    }
}

#[test]
fn the_start_s_wait_ends_at_its_bound_without_trust() {
    let bound = Duration::from_millis(55);
    let (mut reader, pauses) = waited(|now| ticking(SYNCED, now), bound, true);
    assert_eq!(pauses, vec![SHORT; 6]);
    assert_eq!(cause(reader.read()), Some(Untrusted::NoWriterUpdate));

    let (_, pauses) = waited(|now| ticking(SYNCED, now), bound, false);
    assert_eq!(
        pauses,
        vec![SHORT; 6],
        "a clock that stands still ends the wait by its count of rounds"
    );

    let (mut reader, pauses) = waited(|now| ticking(SYNCED, now), Duration::ZERO, true);
    assert_eq!(pauses, Vec::new());
    assert_eq!(reader.host_mut().segment_reads, 3);
}

#[test]
fn the_start_s_wait_ends_at_once_for_a_living_writer_outside_the_table() {
    let unaudited = |now: &Rc<Cell<u64>>| Fake {
        recorded: Some(ClockWriter::Unaudited),
        unordered: true,
        ..ticking(update(6, MONO), now)
    };
    let (mut reader, pauses) = waited(unaudited, Duration::from_secs(30), true);
    assert_eq!(pauses, Vec::new());
    assert_eq!(cause(reader.read()), Some(Untrusted::UnorderedWriter));

    for standing in [
        ClockWriter::NoRecord,
        ClockWriter::Unseen,
        ClockWriter::Gone,
    ] {
        let waiting = |now: &Rc<Cell<u64>>| Fake {
            recorded: Some(standing),
            unordered: true,
            ..ticking(update(6, MONO), now)
        };
        let (_, pauses) = waited(waiting, Duration::from_millis(30), true);
        assert_eq!(pauses, vec![SHORT; 3], "{standing:?} waits to the bound");
    }
}

#[test]
fn the_start_s_wait_ends_at_once_where_no_wait_changes_the_reading() {
    let thirty = Duration::from_secs(30);
    let empty = |now: &Rc<Cell<u64>>| Fake {
        recorded: Some(ClockWriter::NoRecord),
        unordered: true,
        empty_table: true,
        ..ticking(update(6, MONO), now)
    };
    let (mut reader, pauses) = waited(empty, thirty, true);
    assert_eq!(pauses, Vec::new());
    assert_eq!(cause(reader.read()), Some(Untrusted::UnorderedWriter));

    for (fields, expected) in [
        (
            Fields {
                version: 3,
                ..update(6, MONO)
            },
            Untrusted::Unsupported,
        ),
        (
            Fields {
                support: 0,
                ..update(6, MONO)
            },
            Untrusted::DisruptionSupportOff,
        ),
    ] {
        for recorded in [None, Some(ClockWriter::Admitted)] {
            let hosts = |now: &Rc<Cell<u64>>| Fake {
                recorded,
                ..ticking(fields, now)
            };
            let (mut reader, pauses) = waited(hosts, thirty, true);
            assert_eq!(pauses, Vec::new(), "{expected:?} on {recorded:?}");
            assert_eq!(cause(reader.read()), Some(expected));
        }
    }

    let unknown = |now: &Rc<Cell<u64>>| {
        ticking(
            Fields {
                status: 0,
                ..update(6, MONO)
            },
            now,
        )
    };
    let (_, pauses) = waited(unknown, Duration::from_millis(30), true);
    assert_eq!(
        pauses,
        vec![SHORT; 3],
        "a status a daemon leaves behind its start"
    );
}

#[test]
fn the_start_s_wait_ends_at_once_where_an_input_is_absent_that_no_admission_opens() {
    for recorded in [None, Some(ClockWriter::NoRecord)] {
        let absent = |now: &Rc<Cell<u64>>| Fake {
            current: None,
            unopened: true,
            unordered: recorded.is_some(),
            recorded,
            ..ticking(update(6, MONO + 250 * MS), now)
        };
        let (mut reader, pauses) = waited(absent, Duration::from_secs(30), true);
        assert_eq!(pauses, Vec::new(), "on {recorded:?}");
        assert_eq!(reader.host_mut().segment_reads, 9, "one reading");
        assert_eq!(cause(reader.read()), Some(Untrusted::Missing));

        let standing = |now: &Rc<Cell<u64>>| Fake {
            current: None,
            unordered: recorded.is_some(),
            recorded,
            ..ticking(update(6, MONO + 250 * MS), now)
        };
        let (_, pauses) = waited(standing, Duration::from_millis(30), true);
        assert_eq!(
            pauses,
            vec![SHORT; 3],
            "control on {recorded:?}: inputs that stand and give nothing are waited for"
        );
    }
}

#[test]
fn a_live_writer_s_bodies_are_adopted_whole_and_its_recorded_process_s_end_refuses_them() {
    use std::os::unix::fs::{FileExt, MetadataExt, PermissionsExt};
    use std::sync::atomic::{AtomicBool, Ordering, fence};
    use std::time::Instant;

    use super::super::os::clock_ticks;
    use super::clock::PhysicalClock;
    use super::clock_writer::{WriterRecord, living_start};
    use super::segment_v2::SegmentV2;

    const DIGEST: [u8; 64] = [b'a'; 64];
    const UPDATES: u16 = 2_000;
    let publication = |generation: u16| Fields {
        generation,
        as_of: MONO + u64::from(generation),
        bound: 1_000 + i64::from(generation),
        marker: MARKER + u64::from(generation),
        drift_ppb: u32::from(generation),
        ..SYNCED
    };
    let dir = scratch_dir("segment-v2-writer");
    let (segment, marker, record) = (dir.join("shm0"), dir.join("vmclock0"), dir.join("record"));
    let mut device = [0; MARKER_LEN];
    device[..4].copy_from_slice(&0x4B4C_4356_u32.to_le_bytes());
    device[16..].copy_from_slice(&MARKER.to_le_bytes());
    std::fs::write(&marker, device).unwrap();
    std::fs::write(&segment, image(publication(2))).unwrap();
    let private = std::fs::Permissions::from_mode(0o644);
    std::fs::set_permissions(&segment, private.clone()).unwrap();

    let mut child = sleeper();
    let stat = format!("/proc/{}/stat", child.id());
    let start = living_start(&std::fs::read(&stat).unwrap()).expect("the child lives");
    let boot = std::fs::read("/proc/sys/kernel/random/boot_id").unwrap();
    let meta = std::fs::metadata(&segment).unwrap();
    let euid = crate::bind::fixture::euid();
    let line = WriterRecord {
        boot: boot[..36].try_into().unwrap(),
        pid: child.id(),
        euid,
        start,
        dev: meta.dev(),
        ino: meta.ino(),
        sha256: DIGEST,
    };
    std::fs::write(&record, format!("{line}\n")).unwrap();
    std::fs::set_permissions(&record, private.clone()).unwrap();
    let files = (
        Some(std::fs::File::open(&segment).unwrap()),
        Some(std::fs::File::open(&marker).unwrap()),
    );
    let mut reader = SegmentV2::recorded(files, None, &record, euid, &[DIGEST], 3, 100_000_000);

    let done = AtomicBool::new(false);
    let out = std::fs::OpenOptions::new()
        .write(true)
        .open(&segment)
        .unwrap();
    struct Done<'a>(&'a AtomicBool);
    impl Drop for Done<'_> {
        fn drop(&mut self) {
            self.0.store(true, Ordering::SeqCst);
        }
    }
    let (mut adopted, mut torn) = (0_u32, 0_u32);
    std::thread::scope(|scope| {
        scope.spawn(|| {
            let _done = Done(&done);
            for update in 2..UPDATES {
                let generation = 2 * update;
                let bytes = image(publication(generation));
                out.write_all_at(&(generation - 1).to_le_bytes(), 14)
                    .unwrap();
                fence(Ordering::SeqCst);
                out.write_all_at(&bytes[16..48], 16).unwrap();
                out.write_all_at(&bytes[48..], 48).unwrap();
                fence(Ordering::SeqCst);
                out.write_all_at(&generation.to_le_bytes(), 14).unwrap();
                fence(Ordering::SeqCst);
                std::thread::sleep(Duration::from_micros(50));
            }
        });
        let mut last = false;
        while !last {
            last = done.load(Ordering::SeqCst);
            match reader.attempt() {
                Attempt::Fresh(generation, body) => {
                    assert_eq!(
                        body,
                        whole(publication(generation)),
                        "generation {generation}"
                    );
                    adopted += 1;
                }
                Attempt::Retry { short: false } => torn += 1,
                other => panic!("under a living recorded writer: {other:?}"),
            }
        }
    });
    eprintln!("segment-v2-writer: {adopted} bodies adopted whole, {torn} attempts torn");
    assert!(adopted >= 1, "the attempt behind the writer's last update");

    let publish = |generation: u16| {
        let now = clock_ticks(libc::CLOCK_MONOTONIC).unwrap();
        let fresh = Fields {
            generation,
            as_of: now,
            void_after: now + 100 * NANOS_PER_SECOND,
            ..SYNCED
        };
        std::fs::write(&segment, image(fresh)).unwrap();
    };
    publish(2);
    assert_eq!(cause(reader.read()), Some(Untrusted::NoWriterUpdate));
    assert_eq!(reader.writer(), ClockWriter::Admitted);
    publish(4);
    let reading = reader.read();
    assert_eq!(reading.trust, Trust::Trusted, "{reading:?}");

    std::fs::remove_file(&record).unwrap();
    std::thread::sleep(Duration::from_millis(120));
    assert_eq!(cause(reader.read()), Some(Untrusted::UnorderedWriter));
    assert_eq!(reader.writer(), ClockWriter::NoRecord, "a withdrawn record");
    std::fs::write(&record, format!("{line}\n")).unwrap();
    std::fs::set_permissions(&record, private).unwrap();
    std::thread::sleep(Duration::from_millis(120));
    assert_eq!(
        cause(reader.read()),
        Some(Untrusted::NoWriterUpdate),
        "admitted again behind the body it holds"
    );
    publish(6);
    let reading = reader.read();
    assert_eq!(reading.trust, Trust::Trusted, "{reading:?}");

    child.kill().unwrap();
    let ended = Instant::now() + Duration::from_secs(10);
    while living_start(&std::fs::read(&stat).unwrap()).is_some() {
        assert!(
            Instant::now() < ended,
            "the killed child still reads as living"
        );
        std::thread::sleep(Duration::from_millis(1));
    }
    std::thread::sleep(Duration::from_millis(120));
    assert_eq!(cause(reader.read()), Some(Untrusted::UnorderedWriter));
    assert_eq!(reader.writer(), ClockWriter::Gone, "ended and not reaped");
    child.wait().unwrap();
    std::thread::sleep(Duration::from_millis(120));
    assert_eq!(cause(reader.read()), Some(Untrusted::UnorderedWriter));
    assert_eq!(reader.writer(), ClockWriter::Unseen, "reaped");
    std::fs::remove_dir_all(&dir).unwrap();
}

const LIVE_DIGEST: [u8; 64] = [b'a'; 64];
const SPACED: Duration = Duration::from_millis(120);
/// At 100 updates a second, the kernel's coarse clock changes three times in `TICKS`.
const TICKS: Duration = Duration::from_millis(30);

struct Live {
    dir: std::path::PathBuf,
    segment: std::path::PathBuf,
    marker: std::path::PathBuf,
    record: std::path::PathBuf,
    euid: u32,
    /// `shared` keeps the descriptor open so `segment` continues to resolve to the anonymous tmpfs file.
    shared: Option<std::fs::File>,
}

impl Drop for Live {
    fn drop(&mut self) {
        let _ = std::fs::remove_dir_all(&self.dir);
    }
}

/// `sleeper` spawns `sleep` only when exited children remain waitable.
pub(super) fn sleeper() -> Pending {
    crate::bind::fixture::assert_exited_children_wait();
    let quiet = crate::bind::fixture::spawn_quiet();
    let child = std::process::Command::new("sleep").arg("120").spawn();
    drop(quiet);
    Pending(Some(child.expect("the child starts")))
}

impl Live {
    fn new(name: &str) -> Self {
        Self::under(scratch_dir(name))
    }

    fn under(dir: std::path::PathBuf) -> Self {
        Self {
            segment: dir.join("shm0"),
            marker: dir.join("vmclock0"),
            record: dir.join("record"),
            euid: crate::bind::fixture::euid(),
            dir,
            shared: None,
        }
    }

    /// `shared` places the segment in an anonymous `memfd_create` file, which `fstatfs` reports as tmpfs, and sets `segment` to its `/proc/self/fd` link. A write to that path changes the file in place.
    fn shared(name: &str) -> Self {
        use std::os::fd::{AsRawFd, FromRawFd};
        // SAFETY: `c"shm0"` supplies a valid NUL-terminated name to `memfd_create`.
        let fd = unsafe { libc::memfd_create(c"shm0".as_ptr(), libc::MFD_CLOEXEC) };
        assert!(fd >= 0, "{}", std::io::Error::last_os_error());
        // SAFETY: `memfd_create` succeeded, so `fd` is an open descriptor that this fixture alone owns.
        let file = unsafe { std::fs::File::from_raw_fd(fd) };
        let mut live = Self::new(name);
        live.segment = format!("/proc/self/fd/{}", file.as_raw_fd()).into();
        live.shared = Some(file);
        live
    }

    fn on_disk(name: &str) -> Self {
        let base = crate::bind::fixture::disk_temp_base();
        Self::under(crate::scratch::own_dir(&base, name, 0o700))
    }

    fn on_tmpfs(name: &str) -> Self {
        let base = crate::bind::fixture::tmpfs_or_temp_dir();
        assert!(
            crate::bind::fixture::on_writable_tmpfs(&base),
            "premise not given: /dev/shm is no tmpfs that this user may write, so the case cannot show a trusted \
             body here"
        );
        Self::under(crate::scratch::own_dir(&base, name, 0o700))
    }

    fn device(&self) {
        let mut device = [0; MARKER_LEN];
        device[..4].copy_from_slice(&0x4B4C_4356_u32.to_le_bytes());
        device[16..].copy_from_slice(&MARKER.to_le_bytes());
        std::fs::write(&self.marker, device).unwrap();
    }

    fn fresh(generation: u16) -> Vec<u8> {
        Self::aged(generation, 0)
    }

    fn aged(generation: u16, age: u64) -> Vec<u8> {
        let now = super::super::os::clock_ticks(libc::CLOCK_MONOTONIC).unwrap();
        let as_of = now.checked_sub(age);
        image(Fields {
            generation,
            as_of: as_of.expect("premise: the host has run for longer than the image's age"),
            void_after: (u64::MAX / NANOS_PER_SECOND) * NANOS_PER_SECOND,
            ..SYNCED
        })
    }

    fn publish(&self, generation: u16) {
        std::fs::write(&self.segment, Self::fresh(generation)).unwrap();
    }

    fn made_at(&self, path: &std::path::Path, generation: u16) -> u64 {
        self.laid(path, Self::fresh(generation))
    }

    fn laid(&self, path: &std::path::Path, image: Vec<u8>) -> u64 {
        use std::os::unix::fs::{MetadataExt, PermissionsExt};
        let next = self.dir.join("segment.next");
        std::fs::write(&next, image).unwrap();
        std::fs::set_permissions(&next, std::fs::Permissions::from_mode(0o644)).unwrap();
        std::fs::rename(&next, path).unwrap();
        std::fs::metadata(path).unwrap().ino()
    }

    fn made(&self, generation: u16) -> u64 {
        self.made_at(&self.segment, generation)
    }

    /// `behind` leaves the segment unchanged after `open`. Its `as_of` falls after reader construction and before `behind` returns.
    fn behind(
        &self,
        open: impl Fn() -> super::segment_v2::SegmentV2,
    ) -> super::segment_v2::SegmentV2 {
        let clock = || super::super::os::clock_ticks(libc::CLOCK_MONOTONIC).unwrap();
        for _ in 0..8 {
            let as_of = clock() + 50 * MS;
            let ahead = Fields {
                as_of,
                void_after: (u64::MAX / NANOS_PER_SECOND) * NANOS_PER_SECOND,
                ..SYNCED
            };
            std::fs::write(&self.segment, image(ahead)).unwrap();
            let reader = open();
            if clock() < as_of {
                std::thread::sleep(Duration::from_millis(80));
                return reader;
            }
        }
        panic!("premise: a reader opens within 50 ms of the image's write");
    }

    /// `updated` returns the reader `open` makes with a writer's update behind its first reading, which that reader trusts while no write call changes the file. A stand-in for the daemon maps the segment shared and stores through the mapping ahead of `open`. The reader's first reading reads the body stored before `open` and sets its second floor, and the stand-in then stores generation 4, dated behind that reading, through the same mapping. On a tmpfs a store through a mapping that stored before leaves the file's status-change time, which the premise holds.
    fn updated(
        &self,
        open: impl Fn() -> super::segment_v2::SegmentV2,
    ) -> super::segment_v2::SegmentV2 {
        use super::clock::PhysicalClock;
        use std::os::fd::AsRawFd;
        use std::os::unix::fs::MetadataExt;

        self.publish(2);
        let file = std::fs::OpenOptions::new()
            .read(true)
            .write(true)
            .open(&self.segment)
            .unwrap();
        let access = libc::PROT_READ | libc::PROT_WRITE;
        // SAFETY: the call maps the 80 bytes that `publish` wrote to `file` at an address the kernel chooses.
        let mapped = unsafe {
            libc::mmap(
                std::ptr::null_mut(),
                80,
                access,
                libc::MAP_SHARED,
                file.as_raw_fd(),
                0,
            )
        };
        assert_ne!(
            mapped,
            libc::MAP_FAILED,
            "{}",
            std::io::Error::last_os_error()
        );
        let store = |image: Vec<u8>| {
            assert_eq!(image.len(), 80);
            // SAFETY: `mapped` is the writable mapping of 80 bytes made above, `image` holds 80 bytes, and no reference is made into the mapping.
            unsafe { std::ptr::copy_nonoverlapping(image.as_ptr(), mapped.cast::<u8>(), 80) };
        };
        let changed = || {
            let meta = std::fs::metadata(&self.segment).unwrap();
            (meta.ctime(), meta.ctime_nsec())
        };
        store(Self::fresh(2));
        std::thread::sleep(TICKS);
        let mut reader = open();
        assert_eq!(
            cause(reader.read()),
            Some(Untrusted::NoWriterUpdate),
            "premise: the first reading reads the body stored before the reader opened"
        );
        let before = changed();
        store(Self::fresh(4));
        assert_eq!(
            changed(),
            before,
            "premise: a store through a mapping that stored before leaves the file's status-change time"
        );
        // SAFETY: `mapped` is the mapping made above, which nothing else holds.
        assert_eq!(unsafe { libc::munmap(mapped, 80) }, 0);
        reader
    }

    fn records(&self, child: &std::process::Child, file: &std::path::Path) {
        use std::os::unix::fs::{MetadataExt, PermissionsExt};
        let stat = std::fs::read(format!("/proc/{}/stat", child.id())).unwrap();
        let boot = std::fs::read("/proc/sys/kernel/random/boot_id").unwrap();
        let meta = std::fs::metadata(file).unwrap();
        let line = super::clock_writer::WriterRecord {
            boot: boot[..36].try_into().unwrap(),
            pid: child.id(),
            euid: self.euid,
            start: super::clock_writer::living_start(&stat).expect("the child lives"),
            dev: meta.dev(),
            ino: meta.ino(),
            sha256: LIVE_DIGEST,
        };
        let next = self.dir.join("record.next");
        std::fs::write(&next, format!("{line}\n")).unwrap();
        std::fs::set_permissions(&next, std::fs::Permissions::from_mode(0o644)).unwrap();
        std::fs::rename(&next, &self.record).unwrap();
    }

    fn reader(&self, paths: bool) -> super::segment_v2::SegmentV2 {
        let files = (
            std::fs::File::open(&self.segment).ok(),
            std::fs::File::open(&self.marker).ok(),
        );
        let paths = paths.then(|| (self.segment.clone(), self.marker.clone()));
        let audited = &[LIVE_DIGEST];
        super::segment_v2::SegmentV2::recorded(
            files,
            paths,
            &self.record,
            self.euid,
            audited,
            3,
            100_000_000,
        )
    }
}

#[test]
fn a_segment_made_anew_behind_a_restart_is_opened_again_at_the_next_admission() {
    use super::clock::PhysicalClock;

    let live = Live::new("segment-v2-anew");
    live.device();
    let before = live.made(2);
    let mut first = sleeper();
    live.records(&first, &live.segment);
    let mut reader = live.reader(true);
    let mut fixed = live.reader(false);
    for reader in [&mut reader, &mut fixed] {
        assert_eq!(cause(reader.read()), Some(Untrusted::NoWriterUpdate));
        assert_eq!(reader.writer(), ClockWriter::Admitted);
        assert_eq!(reader.writer_digest(), Some(LIVE_DIGEST));
    }
    live.publish(4);
    assert_eq!(reader.read().trust, Trust::Trusted);

    let other = live.dir.join("other");
    live.made_at(&other, 40);
    std::fs::rename(&other, &live.segment).unwrap();
    std::thread::sleep(SPACED);
    assert!(
        matches!(reader.attempt(), Attempt::Fresh(4, _)),
        "under an admitted process the reader keeps the file its record names, whatever the path names"
    );
    assert_eq!(reader.writer(), ClockWriter::Admitted);

    first.kill().unwrap();
    first.wait().unwrap();
    std::fs::remove_file(&live.segment).unwrap();
    let after = live.made(2);
    assert_ne!(before, after, "premise: the segment is another file");
    let mut second = sleeper();
    live.records(&second, &live.segment);
    for reader in [&mut reader, &mut fixed] {
        std::thread::sleep(SPACED);
        assert_eq!(cause(reader.read()), Some(Untrusted::UnorderedWriter));
        assert_eq!(reader.writer(), ClockWriter::Gone);
        std::thread::sleep(SPACED);
    }
    assert_eq!(
        cause(reader.read()),
        Some(Untrusted::NoWriterUpdate),
        "the new file's body, written ahead of its writer's admission"
    );
    assert_eq!(reader.writer(), ClockWriter::Admitted);
    live.publish(4);
    assert_eq!(reader.read().trust, Trust::Trusted);

    assert_eq!(cause(fixed.read()), Some(Untrusted::UnorderedWriter));
    assert_eq!(
        fixed.writer(),
        ClockWriter::RecordRefused(super::clock_writer::RecordRefusal::Segment),
        "control: a reader over files it was given opens no path and keeps the file made before"
    );
    second.kill().unwrap();
    second.wait().unwrap();
}

#[test]
fn a_live_case_s_image_dated_101_seconds_back_reads_its_writer_s_cause() {
    use super::clock::PhysicalClock;

    let live = Live::new("segment-v2-aged");
    live.device();
    live.laid(&live.segment, Live::aged(2, 101 * NANOS_PER_SECOND));
    let mut child = sleeper();
    live.records(&child, &live.segment);
    let mut reader = live.reader(true);
    assert_eq!(cause(reader.read()), Some(Untrusted::NoWriterUpdate));
    assert_eq!(reader.writer(), ClockWriter::Admitted);
    child.kill().unwrap();
    child.wait().unwrap();
}

#[test]
fn a_sleeper_dropped_while_it_runs_is_killed_and_reaped() {
    use std::os::unix::fs::FileExt;

    let child = sleeper();
    let stat = std::fs::File::open(format!("/proc/{}/stat", child.id())).unwrap();
    let living = || -> Result<bool, Option<i32>> {
        let mut line = [0; 1024];
        let read = stat.read_at(&mut line, 0);
        let read = read.map_err(|error| error.raw_os_error())?;
        Ok(super::clock_writer::living_start(&line[..read]).is_some())
    };
    assert_eq!(living(), Ok(true), "premise: the sleeper lives");
    drop(child);
    assert_eq!(
        living(),
        Err(Some(libc::ESRCH)),
        "the held descriptor of the dropped sleeper's line"
    );
}

#[test]
fn a_sleeper_starts_no_child_where_an_ended_child_leaves_without_a_wait() {
    const ID: &str = "storage::portable::segment_v2_tests::a_sleeper_starts_no_child_where_an_ended_child_leaves_without_a_wait";
    crate::exact_child::run(ID, Duration::from_secs(60), || {
        // SAFETY: `SIG_IGN` is a valid disposition for `SIGCHLD`.
        let earlier = unsafe { libc::signal(libc::SIGCHLD, libc::SIG_IGN) };
        assert_ne!(earlier, libc::SIG_ERR, "premise: SIGCHLD is ignored");
        let refused = std::panic::catch_unwind(sleeper).err();
        let text = refused.and_then(|refused| refused.downcast_ref::<String>().cloned());
        let text = text.unwrap_or_default();
        assert!(
            text.contains("premise: an exited child stays until this process waits"),
            "the sleeper started or panicked with another text: {text}"
        );
        // SAFETY: a null status pointer is valid for `waitpid`, which then stores no status.
        let waited = unsafe { libc::waitpid(-1, std::ptr::null_mut(), libc::WNOHANG) };
        let error = std::io::Error::last_os_error().raw_os_error();
        assert_eq!(
            (waited, error),
            (-1, Some(libc::ECHILD)),
            "the refused sleeper left this process a child"
        );
    });
}

#[test]
fn a_marker_that_becomes_readable_behind_the_reader_s_construction_is_opened_at_an_admission() {
    use super::clock::PhysicalClock;

    let live = Live::new("segment-v2-marker");
    live.made(2);
    let mut reader = live.reader(true);
    let mut fixed = live.reader(false);
    let reading = reader.read();
    assert_eq!(cause(reading), Some(Untrusted::MarkerUnavailable));
    assert!(
        !reader.settled(&reading),
        "a start waits for a marker that an admission opens again"
    );
    let reading = fixed.read();
    assert!(
        fixed.settled(&reading),
        "a start waits for no marker that nothing opens again"
    );

    live.device();
    let mut child = sleeper();
    live.records(&child, &live.segment);
    std::thread::sleep(SPACED);
    assert_eq!(cause(reader.read()), Some(Untrusted::NoWriterUpdate));
    live.publish(4);
    assert_eq!(reader.read().trust, Trust::Trusted);
    assert!(reader.inputs().opened);

    assert_eq!(cause(fixed.read()), Some(Untrusted::MarkerUnavailable));
    assert_eq!(fixed.writer(), ClockWriter::Admitted);
    assert!(
        !fixed.inputs().opened,
        "control: a reader over files it was given keeps the marker absent"
    );
    child.kill().unwrap();
    child.wait().unwrap();
}

#[test]
fn a_segment_that_did_not_open_ends_a_start_s_wait_and_is_opened_at_a_later_admission() {
    use super::clock::PhysicalClock;

    let live = Live::new("segment-v2-absent");
    live.device();
    let mut reader = live.reader(true);
    let reading = reader.read();
    assert_eq!(cause(reading), Some(Untrusted::Missing));
    assert!(
        reader.settled(&reading),
        "a start waits for no absent segment"
    );
    assert!(!reader.inputs().opened);

    live.made(2);
    let mut child = sleeper();
    live.records(&child, &live.segment);
    std::thread::sleep(SPACED);
    assert_eq!(cause(reader.read()), Some(Untrusted::NoWriterUpdate));
    assert_eq!(reader.writer(), ClockWriter::Admitted);
    live.publish(4);
    assert_eq!(reader.read().trust, Trust::Trusted);
    child.kill().unwrap();
    child.wait().unwrap();
}

#[test]
fn a_reader_that_open_made_opens_an_absent_segment_at_a_later_admission_on_aarch64_alone() {
    use super::clock::PhysicalClock;
    use super::segment_v2::SegmentV2;

    let live = Live::new("segment-v2-open-again");
    live.device();
    let mut reader = SegmentV2::open(
        &live.segment,
        &live.marker,
        ClockScale::UtcSmeared,
        3,
        100_000_000,
    )
    .expect("a reader on an admitted target");
    assert_eq!(cause(reader.read()), Some(Untrusted::Missing));
    assert!(!reader.inputs().opened);

    live.made(2);
    std::thread::sleep(SPACED);
    let reopens = cfg!(target_arch = "aarch64");
    let later = if reopens {
        Untrusted::UnorderedWriter
    } else {
        Untrusted::Missing
    };
    assert_eq!(cause(reader.read()), Some(later));
    assert_eq!(reader.inputs().opened, reopens);
}

#[test]
fn a_reader_with_no_recorded_writer_waits_for_no_absent_marker_and_opens_none_later() {
    use super::clock::PhysicalClock;
    use super::segment_v2::SegmentV2;

    let live = Live::new("segment-v2-unrecorded-marker");
    live.made(2);
    let mut reader = SegmentV2::open(
        &live.segment,
        &live.marker,
        ClockScale::UtcSmeared,
        3,
        100_000_000,
    )
    .expect("a reader on an admitted target")
    .unrecorded();
    let reading = reader.read();
    assert_eq!(cause(reading), Some(Untrusted::MarkerUnavailable));
    assert!(
        reader.settled(&reading),
        "a start waits for no marker that nothing opens again"
    );

    live.device();
    std::thread::sleep(SPACED);
    assert_eq!(cause(reader.read()), Some(Untrusted::MarkerUnavailable));
    assert!(
        !reader.inputs().opened,
        "a reader that rests on no record opens no path again"
    );
}

#[test]
fn a_host_with_no_recorded_writer_answers_ordered_on_x86_64_alone() {
    use super::clock::PhysicalClock;

    let live = Live::shared("segment-v2-unrecorded");
    live.device();
    live.publish(2);
    let mut reader = super::segment_v2::SegmentV2::from_files(
        std::fs::File::open(&live.segment).ok(),
        std::fs::File::open(&live.marker).ok(),
        ClockScale::UtcSmeared,
        3,
        100_000_000,
    )
    .expect("a reader on an admitted target")
    .unrecorded();
    assert_eq!(reader.writer(), ClockWriter::Target);
    std::thread::sleep(TICKS);
    let ordered = cfg!(target_arch = "x86_64");
    assert_eq!(reader.host_mut().writer_stores_ordered(), ordered);
    live.publish(4);
    assert_eq!(cause(reader.read()), Some(Untrusted::UnorderedWriter));
}

/// `Stamp::unchanged` returns `true` only when `changed` repeats the held time and `coarse` supplies a different time. A `None` in either argument yields `false` and preserves the held time.
#[test]
fn a_stamp_answers_for_the_held_time_alone_and_only_off_the_coarse_clock_s_value() {
    let mut stamp = super::segment_v2::Stamp::default();
    let calls = [
        (Some(100), Some(250), false),
        (Some(100), Some(250), true),
        (Some(100), Some(100), false),
        (Some(100), Some(90), true),
        (None, Some(300), false),
        (Some(100), None, false),
        (Some(100), Some(300), true),
        (Some(200), Some(300), false),
        (Some(200), Some(300), true),
        (Some(100), Some(300), false),
    ];
    for (call, (changed, coarse, answer)) in calls.into_iter().enumerate() {
        assert_eq!(stamp.unchanged(changed, coarse), answer, "call {call}");
    }
}

/// With no writer record, the reader trusts a body published behind its first reading while no write call changes the file. After an identical 80-byte in-place rewrite, the reader reports `UnorderedWriter`. On the ordered read 30 ms later, the reader raises the floor past the body's `as_of` and reports `NoWriterUpdate`.
#[test]
fn a_segment_rewritten_in_place_ends_trust_in_the_body_it_held() {
    use super::clock::PhysicalClock;
    use std::os::unix::fs::MetadataExt;

    let live = Live::shared("segment-v2-stamp");
    live.device();
    let mut reader = live.updated(|| {
        super::segment_v2::SegmentV2::stamped(
            std::fs::File::open(&live.segment).ok(),
            std::fs::File::open(&live.marker).ok(),
            3,
            100_000_000,
        )
    });
    assert_eq!(reader.writer(), ClockWriter::Target);
    assert_eq!(
        cause(reader.read()),
        None,
        "premise: the body of the unchanged file is trusted"
    );
    let file = std::fs::metadata(&live.segment).unwrap().ino();
    let same = std::fs::read(&live.segment).unwrap();
    std::fs::write(&live.segment, same).unwrap();
    assert_eq!(
        std::fs::metadata(&live.segment).unwrap().ino(),
        file,
        "premise: the rewrite keeps the file"
    );
    assert_eq!(cause(reader.read()), Some(Untrusted::UnorderedWriter));
    std::thread::sleep(TICKS);
    assert_eq!(cause(reader.read()), Some(Untrusted::NoWriterUpdate));
}

/// A body that stood in the segment's file when the reader opened, dated 50 ms ahead of the clock, is trusted by no reading once the clock has passed its date: nothing wrote the file behind the reader's construction. The reader's first reading, 80 ms behind its construction, judges that body under the writer's order. Every check passes, and the condition behind the checks refuses the pair, at that reading and at the next.
#[test]
fn a_body_that_stood_in_a_real_file_ahead_of_the_clock_at_construction_is_trusted_by_no_reading() {
    use super::clock::PhysicalClock;

    let live = Live::shared("segment-v2-stood");
    live.device();
    let mut reader = live.behind(|| {
        super::segment_v2::SegmentV2::stamped(
            std::fs::File::open(&live.segment).ok(),
            std::fs::File::open(&live.marker).ok(),
            3,
            100_000_000,
        )
    });
    assert_eq!(reader.writer(), ClockWriter::Target);
    for reading in ["first", "second"] {
        assert_eq!(
            cause(reader.read()),
            Some(Untrusted::NoWriterUpdate),
            "the {reading} reading of the body that stood at construction"
        );
        std::thread::sleep(TICKS);
    }
}

/// A disk-backed segment can retain a body from an earlier boot whose `as_of` falls after reader construction. Without a writer record, every read therefore settles as `UnorderedWriter`.
#[test]
fn a_segment_on_a_file_system_that_outlives_a_boot_reads_unordered_at_every_reading() {
    use super::clock::PhysicalClock;

    let live = Live::on_disk("segment-v2-disk");
    live.device();
    let mut reader = live.behind(|| {
        super::segment_v2::SegmentV2::stamped(
            std::fs::File::open(&live.segment).ok(),
            std::fs::File::open(&live.marker).ok(),
            3,
            100_000_000,
        )
    });
    for _ in 0..2 {
        let reading = reader.read();
        assert_eq!(cause(reading), Some(Untrusted::UnorderedWriter));
        assert!(reader.settled(&reading), "a start waits for no later trust");
        std::thread::sleep(TICKS);
    }
}

/// For the on-disk segment, the reader reports `NoWriterUpdate` for a body older than its floor, so a start keeps waiting. The reader reports `UnorderedWriter` for the daemon's next publication, which ends the wait. The snapshot that a reading last found ahead of the clock reports `NoWriterUpdate` once the clock has passed its `as_of`, ahead of the writer's order, so a start keeps waiting until a publication that differs from it.
#[test]
fn a_body_older_than_the_floor_on_such_a_file_system_leaves_the_wait_open_until_a_publication() {
    use super::clock::PhysicalClock;

    let live = Live::on_disk("segment-v2-disk-floor");
    live.device();
    live.publish(2);
    std::thread::sleep(TICKS);
    let mut reader = super::segment_v2::SegmentV2::stamped(
        std::fs::File::open(&live.segment).ok(),
        std::fs::File::open(&live.marker).ok(),
        3,
        100_000_000,
    );
    let reading = reader.read();
    assert_eq!(cause(reading), Some(Untrusted::NoWriterUpdate));
    assert!(
        !reader.settled(&reading),
        "a start waits for the daemon's next publication"
    );
    live.publish(4);
    let reading = reader.read();
    assert_eq!(cause(reading), Some(Untrusted::UnorderedWriter));
    assert!(reader.settled(&reading), "a start waits for no later trust");

    let clock = || super::super::os::clock_ticks(libc::CLOCK_MONOTONIC).unwrap();
    let found_ahead = (0..8).find_map(|_| {
        let as_of = clock() + 250 * MS;
        let ahead = Fields {
            generation: 6,
            as_of,
            void_after: (u64::MAX / NANOS_PER_SECOND) * NANOS_PER_SECOND,
            ..SYNCED
        };
        std::fs::write(&live.segment, image(ahead)).unwrap();
        let reading = reader.read();
        (clock() < as_of).then_some((as_of, reading))
    });
    let (as_of, reading) =
        found_ahead.expect("premise: a reading ends within 250 ms of the image's write");
    assert_eq!(cause(reading), Some(Untrusted::Malformed));
    assert!(
        !reader.settled(&reading),
        "a start waits on behind a snapshot dated ahead of the clock"
    );
    while clock() <= as_of {
        std::thread::sleep(TICKS);
    }
    let reading = reader.read();
    assert_eq!(
        cause(reading),
        Some(Untrusted::NoWriterUpdate),
        "the snapshot that a reading found ahead, read once the clock has passed its `as_of`"
    );
    assert!(
        !reader.settled(&reading),
        "a start waits for a publication that differs from the snapshot found ahead"
    );
    live.publish(8);
    let reading = reader.read();
    assert_eq!(cause(reading), Some(Untrusted::UnorderedWriter));
    assert!(reader.settled(&reading), "a start waits for no later trust");
}

/// A later write can share the segment's `ctime` within one coarse clock tick. If the coarse clock matches `ctime` before the host opens and after `writer_stores_ordered` returns, the call ran within that tick and must return `false`. If `ctime` exceeds the initial clock sample, `writer_stores_ordered` must return `true` for the unchanged file and `false` after the next write.
#[test]
fn a_host_asked_inside_the_clock_value_of_a_write_answers_unordered() {
    use std::os::unix::fs::MetadataExt;

    let coarse = || super::super::os::clock_ticks(libc::CLOCK_REALTIME_COARSE).unwrap();
    for _ in 0..64 {
        let live = Live::shared("segment-v2-tick");
        live.publish(2);
        let meta = std::fs::metadata(&live.segment).unwrap();
        let stamp = u64::try_from(meta.ctime()).unwrap() * NANOS_PER_SECOND
            + u64::try_from(meta.ctime_nsec()).unwrap();
        let before = coarse();
        let mut reader = super::segment_v2::SegmentV2::stamped(
            std::fs::File::open(&live.segment).ok(),
            None,
            3,
            100_000_000,
        );
        let inside = reader.host_mut().writer_stores_ordered();
        if before == stamp && coarse() == stamp {
            assert!(!inside, "a later change at {stamp} carries the same time");
            std::thread::sleep(TICKS);
            assert!(reader.host_mut().writer_stores_ordered());
            return;
        }
        if before < stamp {
            assert!(
                inside,
                "the unchanged file keeps {stamp}, ahead of the coarse clock"
            );
            live.publish(2);
            assert!(
                !reader.host_mut().writer_stores_ordered(),
                "a change behind the read of {stamp}, a time ahead of the coarse clock, carries another time"
            );
            return;
        }
    }
    panic!(
        "premise: one round of 64 stands inside the coarse clock value that stamped its write, or carries a stamp ahead of that clock"
    );
}

/// Unlinking or replacing `segment` changes the status-change time of the file the reader opened, so the next reading is `UnorderedWriter`. The reader's descriptor still gives generation 4, so each later reading is `NoWriterUpdate` while the path names generation 8.
fn a_segment_taken_from_its_path_ends_trust_in_its_body_for_good(name: &str, removed: bool) {
    use super::clock::PhysicalClock;
    use std::os::unix::fs::MetadataExt;

    let live = Live::on_tmpfs(name);
    live.device();
    let mut reader = live.updated(|| {
        super::segment_v2::SegmentV2::stamped(
            std::fs::File::open(&live.segment).ok(),
            std::fs::File::open(&live.marker).ok(),
            3,
            100_000_000,
        )
    });
    assert_eq!(
        cause(reader.read()),
        None,
        "premise: the segment stands on a tmpfs, where the body of the unchanged file is trusted"
    );
    let opened = std::fs::metadata(&live.segment).unwrap().ino();
    if removed {
        std::fs::remove_file(&live.segment).unwrap();
    }
    assert_ne!(live.made(8), opened, "premise: the path names another file");
    assert_eq!(cause(reader.read()), Some(Untrusted::UnorderedWriter));
    for later in 0..4 {
        std::thread::sleep(TICKS);
        assert_eq!(
            cause(reader.read()),
            Some(Untrusted::NoWriterUpdate),
            "reading {later} behind the one that ended the snapshot"
        );
    }
    assert!(
        matches!(reader.attempt(), Attempt::Fresh(4, _)),
        "the host answers for the file the reader opened, whose status-change time stands again"
    );
}

#[test]
fn a_segment_removed_under_its_reader_is_never_trusted_again_inside_its_own_void_after() {
    a_segment_taken_from_its_path_ends_trust_in_its_body_for_good("segment-v2-removed", true);
}

#[test]
fn a_segment_renamed_over_under_its_reader_is_never_trusted_again_inside_its_own_void_after() {
    a_segment_taken_from_its_path_ends_trust_in_its_body_for_good("segment-v2-renamed", false);
}

#[test]
fn a_record_that_names_another_file_than_the_path_s_stays_refused() {
    use super::clock::PhysicalClock;
    use super::clock_writer::RecordRefusal;

    let live = Live::new("segment-v2-other");
    live.device();
    live.made(2);
    let other = live.dir.join("other");
    live.made_at(&other, 2);
    let mut child = sleeper();
    live.records(&child, &other);
    let mut reader = live.reader(true);
    live.publish(4);
    for _ in 0..2 {
        assert_eq!(cause(reader.read()), Some(Untrusted::UnorderedWriter));
        assert_eq!(
            reader.writer(),
            ClockWriter::RecordRefused(RecordRefusal::Segment)
        );
        std::thread::sleep(SPACED);
    }
    std::fs::rename(&other, &live.segment).unwrap();
    std::thread::sleep(SPACED);
    assert_eq!(cause(reader.read()), Some(Untrusted::NoWriterUpdate));
    assert_eq!(
        reader.writer(),
        ClockWriter::Admitted,
        "the path names the recorded file"
    );
    child.kill().unwrap();
    child.wait().unwrap();
}

#[test]
fn a_segment_exchanged_between_the_opening_and_the_closing_check_gives_two_unequal_answers() {
    let live = Live::new("segment-v2-exchange");
    live.device();
    live.made(2);
    let mut reader = live.reader(true);
    let generation = |reader: &mut super::segment_v2::SegmentV2| {
        let mut bytes = [0; HEADER_LEN];
        assert_eq!(reader.host_mut().segment(0, &mut bytes), Some(HEADER_LEN));
        header(&bytes)
    };
    assert!(
        !reader.host_mut().writer_stores_ordered(),
        "the opening check: no record stands"
    );
    assert_eq!(generation(&mut reader), Header::Generation(2));

    std::fs::remove_file(&live.segment).unwrap();
    live.made(8);
    let mut child = sleeper();
    live.records(&child, &live.segment);
    std::thread::sleep(SPACED);
    assert!(
        reader.host_mut().writer_stores_ordered(),
        "the closing check admits the writer of the file made between the two checks"
    );
    assert_eq!(
        generation(&mut reader),
        Header::Generation(8),
        "the closing check exchanged the file, behind the reads of the file before"
    );
    child.kill().unwrap();
    child.wait().unwrap();
}

#[test]
fn an_open_takes_a_regular_segment_and_a_regular_or_character_marker_and_waits_at_no_fifo() {
    use std::os::unix::ffi::OsStrExt;

    use super::segment_v2::SegmentV2;

    #[derive(Debug, Clone, Copy, PartialEq)]
    enum Kind {
        Regular,
        Directory,
        Fifo,
        Null,
    }
    let lay = |path: &std::path::Path, kind: Kind, bytes: Vec<u8>| match kind {
        Kind::Regular => std::fs::write(path, bytes).unwrap(),
        Kind::Directory => std::fs::create_dir(path).unwrap(),
        Kind::Fifo => {
            let name = std::ffi::CString::new(path.as_os_str().as_bytes()).unwrap();
            // SAFETY: `name` is a NUL-terminated path that outlives the call.
            assert_eq!(unsafe { libc::mkfifo(name.as_ptr(), 0o600) }, 0);
        }
        Kind::Null => {}
    };
    let rows = [
        (Kind::Regular, Kind::Regular, true),
        (Kind::Regular, Kind::Null, true),
        (Kind::Directory, Kind::Regular, false),
        (Kind::Null, Kind::Regular, false),
        (Kind::Fifo, Kind::Regular, false),
        (Kind::Regular, Kind::Directory, false),
        (Kind::Regular, Kind::Fifo, false),
    ];
    for (segment, marker, opens) in rows {
        let live = Live::new("segment-v2-kinds");
        let null = std::path::PathBuf::from("/dev/null");
        let named = |kind: Kind, path: &std::path::Path| match kind {
            Kind::Null => null.clone(),
            _ => path.to_path_buf(),
        };
        let paths = (named(segment, &live.segment), named(marker, &live.marker));
        lay(&paths.0, segment, Live::fresh(2));
        lay(&paths.1, marker, vec![0; MARKER_LEN]);
        let (done, waited) = std::sync::mpsc::channel();
        std::thread::spawn(move || {
            let reader = SegmentV2::open(&paths.0, &paths.1, ClockScale::UtcSmeared, 3, LIMIT);
            let _ = done.send(reader.map(|mut reader| reader.inputs().opened));
        });
        assert_eq!(
            waited.recv_timeout(Duration::from_secs(10)),
            Ok(Ok(opens)),
            "a segment that is {segment:?} beside a marker that is {marker:?}"
        );
    }
}

#[test]
fn the_host_s_own_file_metadata_refuses_a_record_or_a_segment_that_others_can_write() {
    use std::os::unix::fs::PermissionsExt;

    use super::clock::PhysicalClock;
    use super::clock_writer::RecordRefusal;

    let live = Live::new("segment-v2-modes");
    live.device();
    live.made(2);
    let mut child = sleeper();
    live.records(&child, &live.segment);
    let mode = |path: &std::path::Path, mode: u32| {
        std::fs::set_permissions(path, std::fs::Permissions::from_mode(mode)).unwrap();
    };
    let standing_under = |owner: u32| {
        let files = (
            std::fs::File::open(&live.segment).ok(),
            std::fs::File::open(&live.marker).ok(),
        );
        let audited = &[LIVE_DIGEST];
        let mut reader = super::segment_v2::SegmentV2::recorded(
            files,
            None,
            &live.record,
            owner,
            audited,
            3,
            100_000_000,
        );
        let _ = reader.read();
        reader.writer()
    };
    let standing = || standing_under(live.euid);
    let refused = ClockWriter::RecordRefused;
    assert_eq!(standing(), ClockWriter::Admitted, "control");
    assert_eq!(
        standing_under(live.euid + 1),
        refused(RecordRefusal::Owner),
        "a record of another user than the reader's record owner"
    );
    for (path, refusal) in [
        (&live.record, RecordRefusal::Owner),
        (&live.segment, RecordRefusal::SegmentOwner),
    ] {
        for writable in [0o664, 0o646] {
            mode(path, writable);
            assert_eq!(standing(), refused(refusal), "{writable:o} at {path:?}");
        }
        mode(path, 0o644);
        assert_eq!(standing(), ClockWriter::Admitted, "644 at {path:?}");
    }
    let kept = live.dir.join("record.kept");
    std::fs::rename(&live.record, &kept).unwrap();
    std::fs::create_dir(&live.record).unwrap();
    assert_eq!(
        standing(),
        refused(RecordRefusal::Owner),
        "a directory at the record's path"
    );
    std::fs::remove_dir(&live.record).unwrap();
    std::os::unix::fs::symlink(&kept, &live.record).unwrap();
    assert_eq!(
        standing(),
        ClockWriter::NoRecord,
        "a link to the record at the record's path"
    );
    child.kill().unwrap();
    child.wait().unwrap();
}

const START_WIDTH: u64 = 10 * MS;

fn awaiting(host: Fake) -> Awaited<Fake> {
    let reader = Reader::new(host, ClockScale::UtcSmeared, 3, LIMIT).expect("a valid reader");
    Awaited::new(reader, START_WAIT, &soak_contract(START_WIDTH))
}

type Opens = Box<dyn FnMut() -> Option<Awaited<Fake>>>;

fn opening(
    now: &Rc<Cell<u64>>,
    host: impl Fn(&Rc<Cell<u64>>, u32) -> Fake + 'static,
) -> (Reopened<Fake, Opens>, Rc<Cell<u32>>) {
    let opens = Rc::new(Cell::new(0));
    let (clock, counted) = (Rc::clone(now), Rc::clone(&opens));
    let open: Opens = Box::new(move || {
        counted.set(counted.get() + 1);
        Some(awaiting(host(&clock, counted.get())))
    });
    (Reopened::new(open), opens)
}

fn read_out(
    start: &mut Reopened<Fake, Opens>,
    now: &Rc<Cell<u64>>,
    most: usize,
) -> (usize, StartReading) {
    let mut waited = 0;
    loop {
        let read = start.read();
        if !read.waits || waited == most {
            return (waited, read);
        }
        waited += 1;
        now.set(now.get() + 10 * MS);
    }
}

#[test]
fn a_reader_opened_for_a_start_behind_a_stopped_daemon_ends_its_wait_a_second_later_with_no_trust()
{
    let (mut serving, clock) = trusting();
    clock.set(MONO + 2 * NANOS_PER_SECOND);
    assert_eq!(
        cause(serving.read()),
        None,
        "control: a reader opened ahead of the stop trusts the snapshot it holds"
    );

    for recorded in [None, Some(ClockWriter::Gone)] {
        let now = Rc::new(Cell::new(MONO + 2 * NANOS_PER_SECOND));
        let stood = move |now: &Rc<Cell<u64>>| Fake {
            recorded,
            unordered: recorded.is_some(),
            ..ticking(update(6, MONO + MS), now)
        };
        let (mut start, opens) = opening(&now, move |now, _| stood(now));
        let (waited, last) = read_out(&mut start, &now, 200);
        assert_eq!(
            waited, 100,
            "on {recorded:?}: a second of readings 10 ms apart"
        );
        assert_eq!(cause(last.reading), Some(Untrusted::NoWriterUpdate));
        assert!(!last.waits && last.sample.is_some(), "{last:?}");
        assert!(start.held_mut().is_none(), "the reader whose wait ended");
        assert_eq!(opens.get(), 1);
        assert!(start.read().waits, "the next reading is a new reader's");
        assert_eq!(opens.get(), 2);
    }
}

#[test]
fn a_reader_opened_for_a_start_reads_the_segment_made_anew_that_an_earlier_reader_never_sees() {
    let (mut serving, clock) = trusting();
    clock.set(MONO + 12 * NANOS_PER_SECOND);
    for _ in 0..3 {
        assert_eq!(
            cause(serving.read()),
            Some(Untrusted::Stale),
            "control: the earlier reader holds the file the daemon no longer writes"
        );
        clock.set(clock.get() + NANOS_PER_SECOND);
    }

    // Two inputs on each host. At the first each generation is dated at the instant of the reading that reads it: the reader opens at the date of generation 6, every check of its first reading passes, and the condition behind the checks refuses the pair that reading judged. The host with no recorded writer reads generation 8 at its next reading, so one reading waits. The host that admits its writer holds the first reading for 100 ms, judges the held pair again at each of the nine readings 10 ms apart inside them, and reads generation 8 at the reading 100 ms on, so ten readings wait. At the second input each generation is dated 1 ns earlier, below the sample at which the checks set their floor, so the first reading is refused at the floor's check, nothing is held, and the second reading is trusted on both hosts.
    for (recorded, below) in [
        (None, 0),
        (Some(ClockWriter::Admitted), 0),
        (None, 1),
        (Some(ClockWriter::Admitted), 1),
    ] {
        let now = Rc::new(Cell::new(MONO));
        let anew = move |now: &Rc<Cell<u64>>| {
            let mut host = Fake {
                recorded,
                ..ticking(update(4, MONO - NANOS_PER_SECOND), now)
            };
            for step in 0..200 {
                let fields = update(6 + 2 * step, MONO + u64::from(step) * 10 * MS - below);
                host.then(std::iter::repeat_n(Some(image(fields)), 3));
            }
            host
        };
        let (mut start, opens) = opening(&now, move |now, _| anew(now));
        let (waited, last) = read_out(&mut start, &now, 200);
        if below == 0 {
            assert_eq!(
                waited,
                if recorded.is_some() { 10 } else { 1 },
                "on {recorded:?}, each generation dated at the instant of its reading"
            );
        } else {
            assert!(waited <= 2, "on {recorded:?}: {waited} readings waited");
        }
        assert_eq!(last.reading.trust, Trust::Trusted, "on {recorded:?}");
        assert!(last.reading.latest - last.reading.earliest <= START_WIDTH);
        assert!(last.sample.is_some_and(|sample| sample <= now.get()));
        assert!(!last.waits);
        now.set(now.get() + 10 * MS);
        let again = start.read();
        assert_eq!((again.reading.trust, again.waits), (Trust::Trusted, false));
        assert_eq!(opens.get(), 1, "the reader that read trusted is kept");
    }
}

#[test]
fn a_reader_opened_for_a_start_waits_while_a_daemon_started_ten_seconds_ago_synchronizes() {
    for recorded in [None, Some(ClockWriter::Admitted)] {
        let now = Rc::new(Cell::new(MONO));
        let turns = move |now: &Rc<Cell<u64>>| {
            let mut host = Fake {
                recorded,
                ..ticking(update(4, MONO - NANOS_PER_SECOND), now)
            };
            moving(&mut host, 400, 150);
            host
        };
        let (mut start, opens) = opening(&now, move |now, _| turns(now));
        let first = start.read();
        assert!(first.waits, "on {recorded:?}: {first:?}");
        now.set(now.get() + 10 * MS);
        let (waited, last) = read_out(&mut start, &now, 400);
        assert_eq!(waited, 149, "on {recorded:?}: the status turns at 1.5 s");
        assert_eq!((last.reading.trust, last.waits), (Trust::Trusted, false));
        assert_eq!(opens.get(), 1);

        let now = Rc::new(Cell::new(MONO));
        let never = move |now: &Rc<Cell<u64>>| {
            let mut host = Fake {
                recorded,
                ..ticking(update(4, MONO - NANOS_PER_SECOND), now)
            };
            moving(&mut host, 3_100, 3_100);
            host
        };
        let (mut start, opens) = opening(&now, move |now, _| never(now));
        let (waited, last) = read_out(&mut start, &now, 3_100);
        assert_eq!(waited, 3_000, "on {recorded:?}: the start's 30 s");
        assert_eq!(cause(last.reading), Some(Untrusted::Unknown));
        assert!(!last.waits && start.held_mut().is_none());
        assert_eq!(opens.get(), 1);
    }
}

#[test]
fn a_kept_reader_whose_reading_turns_inside_its_wait_is_replaced_at_once_and_waits_one_bound() {
    let now = Rc::new(Cell::new(MONO));
    let hosts = |now: &Rc<Cell<u64>>, open: u32| {
        let opened = now.get();
        let stood = update(4, opened - NANOS_PER_SECOND);
        let mut host = Fake {
            recorded: None,
            ..ticking(stood, now)
        };
        // Each reader's first reading reads the body that stood when it opened: it sets the second floor and trusts nothing.
        host.then(std::iter::repeat_n(Some(image(stood)), 3));
        let synced = match open {
            1 => 100,
            _ => 0,
        };
        for step in 0..3_200_u16 {
            let fields = Fields {
                status: i32::from(step < synced),
                ..update(6 + 2 * step, opened + u64::from(step) * 10 * MS)
            };
            host.then(std::iter::repeat_n(Some(image(fields)), 3));
        }
        host
    };
    let (mut start, opens) = opening(&now, hosts);
    let first = start.read();
    assert_eq!(
        (cause(first.reading), first.waits),
        (Some(Untrusted::NoWriterUpdate), true),
        "premise: the first reader's first reading sets its second floor over the body that stood when it opened"
    );
    now.set(now.get() + 10 * MS);
    let mut trusted = 0;
    let turned = loop {
        let read = start.read();
        if read.reading.trust != Trust::Trusted {
            break read;
        }
        assert!(!read.waits, "{read:?}");
        trusted += 1;
        now.set(now.get() + 10 * MS);
    };
    assert!((1..=100).contains(&trusted), "{trusted} trusted readings");
    assert_eq!(opens.get(), 2, "the reading that turned is a new reader's");
    assert!(turned.waits, "{turned:?}");
    let (waited, last) = read_out(&mut start, &now, 6_000);
    assert_eq!(waited, 3_000, "the start's 30 s, once");
    assert_eq!(cause(last.reading), Some(Untrusted::Unknown));
    assert!(!last.waits && start.held_mut().is_none());
    assert_eq!(opens.get(), 2);
}

#[test]
fn two_handles_read_one_file_only_where_both_identities_were_read_and_are_equal() {
    use super::clock_writer::FileId;
    use super::segment_v2::replaced;
    let id = |ino| Some(FileId { dev: 7, ino });
    assert!(!replaced(None, None), "no handle and no file at the path");
    assert!(!replaced(Some(id(1)), Some(id(1))));
    assert!(replaced(Some(id(1)), Some(id(2))), "another file");
    assert!(replaced(Some(id(1)), None), "the path opens no longer");
    assert!(replaced(None, Some(id(1))), "a file where none was held");
    assert!(replaced(Some(None), None), "the held identity is unread");
    assert!(replaced(Some(None), Some(None)), "both are unread");
    assert!(replaced(Some(id(1)), Some(None)), "the named one is unread");
    assert!(replaced(Some(None), Some(id(1))));
}

#[test]
fn a_kept_reader_whose_reading_turns_behind_its_wait_is_replaced_by_one_opened_in_the_same_reading()
{
    let now = Rc::new(Cell::new(MONO));
    let anew = |now: &Rc<Cell<u64>>| {
        let mut host = Fake {
            recorded: None,
            ..ticking(update(4, MONO - NANOS_PER_SECOND), now)
        };
        moving(&mut host, 4, 0);
        host
    };
    let (mut start, opens) = opening(&now, move |now, _| anew(now));
    let (_, ready) = read_out(&mut start, &now, 10);
    assert_eq!((ready.reading.trust, ready.waits), (Trust::Trusted, false));
    assert_eq!(opens.get(), 1);

    now.set(now.get() + 40 * NANOS_PER_SECOND);
    let turned = start.read();
    assert_eq!(
        opens.get(),
        2,
        "the kept reader's own reading ended its wait"
    );
    assert!(turned.waits, "the new reader's first reading: {turned:?}");
    assert!(start.held_mut().is_some());
}

#[test]
fn a_start_s_reader_takes_a_reading_as_wide_as_its_contract_admits_and_waits_on_a_wider_one() {
    let read = |bound: i64| {
        let now = Rc::new(Cell::new(MONO));
        let stepping = move |now: &Rc<Cell<u64>>| {
            let mut host = Fake {
                recorded: None,
                ..ticking(update(4, MONO - NANOS_PER_SECOND), now)
            };
            for step in 0..3_100_u16 {
                let fields = Fields {
                    bound,
                    drift_ppb: 0,
                    ..update(6 + 2 * step, MONO + u64::from(step) * 10 * MS)
                };
                host.then(std::iter::repeat_n(Some(image(fields)), 3));
            }
            host
        };
        let (mut start, opens) = opening(&now, move |now, _| stepping(now));
        let (waited, last) = read_out(&mut start, &now, 3_100);
        let width = last.reading.latest - last.reading.earliest;
        assert_eq!((last.reading.trust, last.waits), (Trust::Trusted, false));
        assert_eq!(opens.get(), 1, "a bound of {bound} ns");
        (waited, width, start.held_mut().is_some())
    };
    let admitted = soak_contract(START_WIDTH).max_uncertainty_ns;
    assert_eq!(admitted, 10_000_000);
    let (waited, width, kept) = read(5_000_000);
    assert!(waited <= 2, "{waited} readings waited");
    assert_eq!((width, kept), (10_000_000, true));
    let (waited, width, kept) = read(5_000_001);
    assert_eq!(waited, 3_000, "the start's 30 s");
    assert_eq!((width, kept), (10_000_002, false));
}

#[test]
fn a_start_s_reader_that_cannot_be_opened_reads_missing_and_waits_for_nothing() {
    let none: Opens = Box::new(|| None);
    let read = Reopened::new(none).read();
    let missing = StartReading {
        sample: None,
        reading: Reading::untrusted(Untrusted::Missing),
        waits: false,
    };
    assert_eq!(read, missing);
}

#[test]
fn the_production_start_reader_over_absent_files_reads_missing_and_waits_for_nothing() {
    use super::segment_v2::StartClock;

    let dir = scratch_dir("segment-v2-start-absent");
    let contract = super::contract::ClockContract {
        scale: ClockScale::UtcStepped,
        ..soak_contract(START_WIDTH)
    };
    let open = |attempts: u32| {
        StartClock::new(
            &dir.join("shm0"),
            &dir.join("vmclock0"),
            &contract,
            attempts,
            100_000_000,
            START_WAIT,
        )
    };
    let refused = open(0).err();
    let above = (open(17).err(), open(16).err());
    let mut start = open(3).expect("a reader's settings on an admitted target");
    let provider = start.provider();
    let reads = [start.read(), start.read()];
    std::fs::remove_dir(&dir).unwrap();
    assert_eq!(refused, Some(SegmentV2Error::ZeroReadAttempts));
    assert!(above.0.is_some() && above.1.is_none(), "{above:?}");
    assert_eq!(above.0, Some(SegmentV2Error::ReadAttemptsAboveMax));
    assert_eq!(provider.scale, ClockScale::UtcStepped);
    assert_eq!(provider.bytes, size_of::<super::segment_v2::SegmentV2>());
    for read in reads {
        assert_eq!(cause(read.reading), Some(Untrusted::Missing));
        assert!(!read.waits && read.sample.is_some(), "{read:?}");
    }
}

#[test]
fn a_reader_whose_first_reading_ends_its_wait_with_no_trust_is_dropped_behind_that_reading() {
    let now = Rc::new(Cell::new(MONO));
    let absent = |now: &Rc<Cell<u64>>| Fake {
        current: None,
        unopened: true,
        recorded: None,
        ..ticking(update(6, MONO), now)
    };
    let (mut start, opens) = opening(&now, move |now, _| absent(now));
    for read in 1..=3 {
        let first = start.read();
        assert_eq!(cause(first.reading), Some(Untrusted::Missing));
        assert!(!first.waits && start.held_mut().is_none(), "{first:?}");
        assert_eq!(opens.get(), read, "each reading opens a reader of its own");
        now.set(now.get() + 10 * MS);
    }
}

#[test]
fn a_kept_reader_that_still_trusts_the_snapshot_of_a_daemon_that_stopped_behind_it_is_replaced() {
    for recorded in [None, Some(ClockWriter::Admitted)] {
        let now = Rc::new(Cell::new(MONO));
        let stops = move |now: &Rc<Cell<u64>>, open: u32| {
            let mut host = Fake {
                recorded,
                ..ticking(update(4, MONO - NANOS_PER_SECOND), now)
            };
            match open {
                1 => moving(&mut host, 4, 0),
                _ => host.current = Some(image(update(12, MONO + 30 * MS))),
            }
            host
        };
        let (mut start, opens) = opening(&now, stops);
        let (_, ready) = read_out(&mut start, &now, 10);
        assert_eq!((ready.reading.trust, ready.waits), (Trust::Trusted, false));
        assert_eq!(opens.get(), 1);

        now.set(MONO + 2 * NANOS_PER_SECOND);
        let behind = start.read();
        assert_eq!(
            opens.get(),
            2,
            "on {recorded:?}: the kept reader's snapshot is two seconds old"
        );
        assert_eq!(cause(behind.reading), Some(Untrusted::NoWriterUpdate));
        assert!(behind.waits, "the new reader's first reading: {behind:?}");
        now.set(now.get() + 10 * MS);
        let (waited, last) = read_out(&mut start, &now, 200);
        assert_eq!(
            waited, 99,
            "on {recorded:?}: the rest of the new reader's second"
        );
        assert_eq!(cause(last.reading), Some(Untrusted::NoWriterUpdate));
        assert!(!last.waits && start.held_mut().is_none());
    }
}

#[test]
fn control_a_reader_alone_trusts_the_snapshot_of_a_daemon_that_stopped_behind_it() {
    let now = Rc::new(Cell::new(MONO));
    let mut host = Fake {
        recorded: None,
        ..ticking(update(4, MONO - NANOS_PER_SECOND), &now)
    };
    moving(&mut host, 4, 0);
    let mut alone = awaiting(host);
    let mut ready = alone.read();
    while ready.waits {
        now.set(now.get() + 10 * MS);
        ready = alone.read();
    }
    assert_eq!(ready.reading.trust, Trust::Trusted);
    now.set(MONO + 2 * NANOS_PER_SECOND);
    let behind = alone.read();
    assert_eq!(
        (behind.reading.trust, behind.waits),
        (Trust::Trusted, false)
    );
}

#[test]
fn a_kept_reader_over_a_snapshot_stamped_900_ms_ago_is_kept_and_one_stamped_a_second_ago_is_replaced()
 {
    for recorded in [None, Some(ClockWriter::Admitted)] {
        let now = Rc::new(Cell::new(MONO));
        let stops = move |now: &Rc<Cell<u64>>, open: u32| {
            let mut host = Fake {
                recorded,
                ..ticking(update(4, MONO - NANOS_PER_SECOND), now)
            };
            if open == 1 {
                moving(&mut host, 4, 0);
            }
            host
        };
        let (mut start, opens) = opening(&now, stops);
        for _ in 0..8 {
            start.read();
            now.set(now.get() + 10 * MS);
        }
        let stamped = MONO + 30 * MS;
        assert_eq!(opens.get(), 1, "on {recorded:?}");

        now.set(stamped + 900 * MS);
        let near = start.read();
        assert_eq!((near.reading.trust, near.waits), (Trust::Trusted, false));
        assert_eq!(
            opens.get(),
            1,
            "on {recorded:?}: a snapshot stamped 900 ms ago keeps its reader"
        );
        assert!(start.held_mut().is_some());

        now.set(stamped + NANOS_PER_SECOND);
        start.read();
        assert_eq!(
            opens.get(),
            2,
            "on {recorded:?}: a snapshot stamped a second ago ends its reader"
        );
    }
}

#[test]
fn a_kept_reader_whose_path_names_another_file_is_replaced_by_one_opened_in_the_same_reading() {
    let now = Rc::new(Cell::new(MONO));
    let renamed = Rc::new(Cell::new(false));
    let flag = Rc::clone(&renamed);
    let stood = move |now: &Rc<Cell<u64>>, open: u32| {
        let mut host = Fake {
            recorded: None,
            ..ticking(update(4, MONO - NANOS_PER_SECOND), now)
        };
        match open {
            1 => {
                host.renamed = Rc::clone(&flag);
                moving(&mut host, 400, 0);
            }
            _ => (host.current, host.unopened) = (None, true),
        }
        host
    };
    let (mut start, opens) = opening(&now, stood);
    let (_, ready) = read_out(&mut start, &now, 10);
    assert_eq!((ready.reading.trust, ready.waits), (Trust::Trusted, false));
    now.set(now.get() + 10 * MS);
    let again = start.read();
    assert_eq!((again.reading.trust, again.waits), (Trust::Trusted, false));
    assert_eq!(opens.get(), 1, "the paths name the files the reader holds");

    renamed.set(true);
    now.set(now.get() + 10 * MS);
    let behind = start.read();
    assert_eq!(
        opens.get(),
        2,
        "the kept reader's daemon still writes the file it holds"
    );
    assert_eq!(cause(behind.reading), Some(Untrusted::Missing));
    assert!(!behind.waits && start.held_mut().is_none(), "{behind:?}");
}

#[test]
fn a_linux_host_reads_renamed_once_a_path_names_another_file_or_opens_no_longer() {
    use std::os::unix::fs::PermissionsExt;
    let live = Live::new("segment-v2-renamed");
    live.device();
    live.made(2);
    let open = || {
        let (segment, marker) = (&live.segment, &live.marker);
        super::segment_v2::SegmentV2::open(segment, marker, ClockScale::UtcSmeared, 3, 100_000_000)
            .expect("a reader's settings on an admitted target")
    };
    let mode = |path: &std::path::Path, mode: u32| {
        std::fs::set_permissions(path, std::fs::Permissions::from_mode(mode)).unwrap();
    };
    let mut reader = open();
    assert!(
        !reader.host_mut().renamed(),
        "the paths name the held files"
    );
    assert!(
        !live.reader(false).host_mut().renamed(),
        "a host with no paths"
    );

    live.made(4);
    assert!(
        reader.host_mut().renamed(),
        "another file at the segment's path"
    );
    let mut reader = open();
    assert!(!reader.host_mut().renamed(), "a reader opened behind it");

    mode(&live.segment, 0o000);
    if live.euid != 0 {
        assert!(
            reader.host_mut().renamed(),
            "a segment this user cannot open"
        );
    }
    mode(&live.segment, 0o644);
    assert!(
        !reader.host_mut().renamed(),
        "the same file, readable again"
    );

    std::fs::remove_file(&live.marker).unwrap();
    assert!(reader.host_mut().renamed(), "no file at the marker's path");
    live.device();
    assert!(
        reader.host_mut().renamed(),
        "another file at the marker's path"
    );
    let mut reader = open();
    assert!(!reader.host_mut().renamed());

    std::fs::remove_file(&live.segment).unwrap();
    assert!(reader.host_mut().renamed(), "no file at the segment's path");
    let mut absent = open();
    assert!(
        !absent.host_mut().renamed(),
        "a reader that holds no segment"
    );
}

#[test]
fn a_held_reader_that_read_untrusted_more_than_a_second_ago_is_replaced_by_one_that_waits_anew() {
    const RETRIED: u64 = MONO + 32 * NANOS_PER_SECOND;
    for recorded in [None, Some(ClockWriter::Admitted)] {
        let now = Rc::new(Cell::new(MONO));
        let turns = move |now: &Rc<Cell<u64>>, open: u32| {
            let mut host = Fake {
                recorded,
                ..ticking(update(4, MONO - NANOS_PER_SECOND), now)
            };
            if open == 1 {
                moving(&mut host, 1_200, 1_200);
                return host;
            }
            for step in 0..400_u16 {
                let fields = Fields {
                    status: i32::from(step >= 100),
                    ..update(6 + 2 * step, RETRIED + u64::from(step) * 10 * MS)
                };
                host.then(std::iter::repeat_n(Some(image(fields)), 3));
            }
            host
        };
        let (mut start, opens) = opening(&now, turns);
        assert!(start.read().waits, "on {recorded:?}");
        now.set(now.get() + 900 * MS);
        assert!(start.read().waits, "on {recorded:?}");
        assert_eq!(
            opens.get(),
            1,
            "on {recorded:?}: a waiting reader read 900 ms ago is kept"
        );
        let (waited, last) = read_out(&mut start, &now, 1_000);
        assert_eq!((waited, last.waits), (1_000, true), "on {recorded:?}");
        assert_eq!(opens.get(), 1);

        now.set(RETRIED);
        let retried = start.read();
        assert_eq!(
            opens.get(),
            2,
            "on {recorded:?}: the reader last read 21 s ago, ahead of its wait's end"
        );
        assert!(retried.waits, "the new reader's own wait: {retried:?}");
        now.set(now.get() + 10 * MS);
        let (waited, last) = read_out(&mut start, &now, 400);
        assert_eq!(waited, 99, "on {recorded:?}: the status turns a second on");
        assert_eq!((last.reading.trust, last.waits), (Trust::Trusted, false));
        assert_eq!(opens.get(), 2);
    }
}

#[test]
fn a_waiting_reader_last_read_one_second_ago_is_kept_and_one_read_a_nanosecond_longer_ago_is_replaced()
 {
    for recorded in [None, Some(ClockWriter::Admitted)] {
        let now = Rc::new(Cell::new(MONO));
        let turns = move |now: &Rc<Cell<u64>>, _: u32| {
            let mut host = Fake {
                recorded,
                ..ticking(update(4, MONO - NANOS_PER_SECOND), now)
            };
            for (step, at) in [(0, MONO), (1, MONO + NANOS_PER_SECOND)] {
                let fields = Fields {
                    status: 0,
                    ..update(6 + 2 * step, at)
                };
                host.then(std::iter::repeat_n(Some(image(fields)), 3));
            }
            host
        };
        let (mut start, opens) = opening(&now, turns);
        assert!(start.read().waits, "on {recorded:?}");
        now.set(MONO + NANOS_PER_SECOND);
        assert!(start.read().waits, "on {recorded:?}");
        assert!(start.held_mut().is_some(), "on {recorded:?}");
        assert_eq!(opens.get(), 1, "on {recorded:?}: read one second ago");
        now.set(MONO + 2 * NANOS_PER_SECOND + 1);
        let _ = start.read();
        assert_eq!(
            opens.get(),
            2,
            "on {recorded:?}: read a nanosecond more than a second ago"
        );
    }
}

fn soak_contract(max_uncertainty_ns: u64) -> super::contract::ClockContract {
    super::contract::ClockContract {
        scale: ClockScale::UtcSmeared,
        max_uncertainty_ns,
        rate_error_ppb: 200_000,
        provenance: 1,
    }
}

fn same_verdict(
    contract: &super::contract::ClockContract,
    sample: Option<u64>,
    reading: &Reading,
) -> (u8, String) {
    let verdict =
        super::recovery::Recovery::new(&contract.encode(), contract, reading, sample).verdict();
    let (status, line) = super::owner_clock::line(contract, sample, reading, None);
    assert_eq!(
        status,
        u8::from(verdict.is_err()),
        "{line} against {verdict:?}"
    );
    (status, line)
}

#[test]
fn the_word_matches_the_warm_load_on_each_reading_a_segment_gives() {
    let wide = soak_contract(10_000_000);
    let trusted = primed(SYNCED).read();
    assert_eq!(trusted.trust, Trust::Trusted);
    let (status, line) = same_verdict(&wide, Some(MONO), &trusted);
    assert_eq!(status, 0, "{line}");
    assert!(line.starts_with("trust=trusted reason=none "), "{line}");
    assert!(
        line.contains(&format!("earliest={}", trusted.earliest)),
        "{line}"
    );
    assert!(
        line.contains(&format!("latest={}", trusted.latest)),
        "{line}"
    );
    assert!(line.contains("max_uncertainty_ns=10000000"), "{line}");
    assert!(line.contains("sample=ahead"), "{line}");
    assert!(line.ends_with("digest=absent"), "{line}");

    let disrupted = Fields {
        status: 3,
        ..SYNCED
    };
    let untrusted = reader(disrupted).read();
    assert_eq!(cause(untrusted), Some(Untrusted::Disrupted));
    let (status, line) = same_verdict(&wide, Some(MONO), &untrusted);
    assert_eq!(status, 1, "{line}");
    assert!(line.contains("trust=untrusted"), "{line}");
    assert!(line.contains("sub_reason=Disrupted"), "{line}");

    let (status, line) = same_verdict(&wide, None, &trusted);
    assert_eq!(status, 1, "{line}");
    assert!(line.contains("sub_reason=MissingSample"), "{line}");
    assert!(line.contains("sample=absent"), "{line}");

    let narrow = soak_contract(1);
    let (status, line) = same_verdict(&narrow, Some(MONO), &trusted);
    assert_eq!(status, 1, "{line}");
    assert!(line.contains("sub_reason=WidthExceeded"), "{line}");
    assert!(line.contains("max_uncertainty_ns=1 "), "{line}");

    let mut absent = Reader::new(Fake::default(), ClockScale::UtcSmeared, 3, LIMIT)
        .expect("a reader over an absent segment");
    let missing = absent.read();
    assert_eq!(cause(missing), Some(Untrusted::Missing));
    let (status, line) = same_verdict(&wide, Some(MONO), &missing);
    assert_eq!(status, 1, "{line}");
    assert!(line.contains("sub_reason=Missing"), "{line}");

    let digest = [b'a'; 64];
    let (_, named) = super::owner_clock::line(&wide, Some(MONO), &trusted, Some(&digest));
    assert!(
        named.ends_with(&format!("digest={}", "a".repeat(64))),
        "{named}"
    );
}
