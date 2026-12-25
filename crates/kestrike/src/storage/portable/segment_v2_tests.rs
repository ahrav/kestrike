//! The protocol v2 reader over fake segments and scripted clocks: the bracketed body reads, retry and re-evaluation of the cached snapshot, every untrusted cause, the suspend bracket's jitter and resume scripts, and the bound's growth.

macro_rules! unit_test {
    ($($test:tt)*) => { $crate::library_unit_test! { $($test)* } };
}

use std::collections::VecDeque;
use std::ffi::OsStr;

use super::boot::{BootIdentity, BootWitness};
use super::clock::{ClockScale, Reading, Trust, Untrusted};
use super::expiry::NANOS_PER_SECOND;
use super::plant::{Plant, plant};
use super::segment_v2::{
    Attempt, BODY_LEN, Body, ClockId, HEADER_LEN, Header, Host, MARKER_LEN, MarkerRead, Reader,
    SegmentV2Error, body, header,
};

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
    /// For `Some((ahead, marker))`, the device skips `ahead` clock samples, then sets its marker to `marker` on the next sample.
    remarked: Option<(usize, u64)>,
    /// `true` models a process in a child time namespace.
    namespaced: bool,
    /// `true` models a marker whose descriptor is a regular file.
    plain_marker: bool,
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
        let mut host = Self {
            current: Some(image(fields)),
            marker: Some(MARKER),
            last: [REAL, MONO, MONO + BOOT_OFFSET],
            ..Self::default()
        };
        host.at(CONSTRUCTED);
        host.at(MONO);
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
}

impl Host for Fake {
    fn segment(&mut self, at: u64, bytes: &mut [u8]) -> Option<usize> {
        self.segment_reads += 1;
        self.reads.push((at, bytes.len()));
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
        let marker = self.marker?;
        bytes[..4].copy_from_slice(&0x4B4C_4356_u32.to_le_bytes());
        bytes[16..24].copy_from_slice(&marker.to_le_bytes());
        Some(MARKER_LEN)
    }

    fn clock(&mut self, clock: ClockId) -> Option<u64> {
        self.clock_reads += 1;
        self.remarked = match self.remarked.take() {
            Some((0, marker)) => {
                self.marker = Some(marker);
                None
            }
            waiting => waiting.map(|(ahead, marker)| (ahead - 1, marker)),
        };
        let at = slot(clock);
        if let Some(sample) = self.clocks[at].pop_front() {
            self.last[at] = sample;
        }
        Some(self.last[at])
    }

    fn host_time(&mut self) -> bool {
        !self.namespaced
    }

    fn marker_device(&self) -> bool {
        !self.plain_marker
    }

    fn writer_stores_ordered(&self) -> bool {
        !self.unordered
    }
}

pub(super) const LIMIT: u64 = 50_000;
/// The monotonic instant of a reader's construction, ten seconds before every snapshot's `as_of`.
const CONSTRUCTED: u64 = MONO - 11 * NANOS_PER_SECOND;

/// A reader built over a segment the daemon wrote before construction, then advanced to `fields`, which the daemon wrote after.
fn reader(fields: Fields) -> Reader<Fake> {
    reader_of(fields, 3)
}

fn reader_of(fields: Fields, attempts: u32) -> Reader<Fake> {
    let mut host = Fake::holding(before_construction(fields));
    host.then([Some(image(fields))]);
    Reader::new(host, ClockScale::UtcSmeared, attempts, LIMIT).expect("a valid reader")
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
    let read = reader(SYNCED).read();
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
    assert_eq!(reader(fine).read().latest, REAL + 500_001);
}

#[test]
fn a_free_running_snapshot_is_trusted() {
    let read = reader(Fields {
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
    }
    // The void-after instant itself is still trusted.
    let edge = Fields {
        void_after: MONO,
        ..SYNCED
    };
    assert_eq!(cause(reader(edge).read()), None);
    let mut absent = reader(SYNCED);
    absent_marker(&mut absent);
    assert_eq!(cause(absent.read()), Some(Untrusted::MarkerUnavailable));
}

fn absent_marker(reader: &mut Reader<Fake>) {
    reader.host_mut().marker = None;
}

/// Planted `TrustDisrupted`: a reader that trusts a disrupted status fails the disruption check by name.
fn disruption_check() -> Result<(), &'static str> {
    match cause(
        reader(Fields {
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

#[test]
fn a_disrupted_snapshot_is_untrusted() {
    assert_eq!(disruption_check(), Ok(()));
}

#[test]
fn a_reader_that_trusts_a_disrupted_status_fails_the_disruption_check() {
    let _planted = plant(Plant::TrustDisrupted);
    assert_eq!(disruption_check(), Err("a disrupted snapshot was trusted"));
}

/// A snapshot the daemon wrote before construction shows no writer update since; once the daemon writes again the reading is trusted.
#[test]
fn a_reader_trusts_only_after_a_writer_update_since_construction() {
    let host = Fake::holding(before_construction(SYNCED));
    let mut reader = Reader::new(host, ClockScale::UtcSmeared, 3, LIMIT).unwrap();
    assert_eq!(cause(reader.read()), Some(Untrusted::NoWriterUpdate));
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
        let read = reader(Fields {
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
    let mut reader = reader(SYNCED);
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
    let mut reader = reader(SYNCED);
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
    let mut reader = reader(SYNCED);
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
    let mut reader = reader(SYNCED);
    assert_eq!(cause(reader.read()), None);
    // The reader stalls 20 µs between each pair of samples: m1 = 2 s, b = 2 s + 20 µs + offset, m2 = 2 s + 40 µs.
    let host = reader.host_mut();
    host.clock_queue(
        ClockId::Monotonic,
        &[
            MONO + 2 * NANOS_PER_SECOND,
            MONO + 2 * NANOS_PER_SECOND + 40_000,
        ],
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
    let mut reader = reader(SYNCED);
    assert_eq!(cause(reader.read()), None);
    let wide = [
        MONO + 5 * NANOS_PER_SECOND,
        MONO + 5 * NANOS_PER_SECOND + LIMIT + 1,
    ];
    let host = reader.host_mut();
    // One wide bracket, then a tight one: the second attempt succeeds.
    host.clock_queue(ClockId::Monotonic, &wide);
    host.clock_queue(
        ClockId::Monotonic,
        &[
            MONO + 6 * NANOS_PER_SECOND,
            MONO + 6 * NANOS_PER_SECOND + LIMIT,
        ],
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
    for _ in 0..4 {
        host.clock_queue(ClockId::Monotonic, &wide);
    }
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
    for mono in [CONSTRUCTED, MONO] {
        host.clock_queue(ClockId::Monotonic, &[mono, mono + 40_000]);
        host.clock_queue(ClockId::Boottime, &[mono + 20_000]);
    }
    host.then([Some(image(SYNCED))]);
    let mut reader = Reader::new(host, ClockScale::UtcSmeared, 3, LIMIT).unwrap();
    assert_eq!(cause(reader.read()), None);
    // The shortest suspend these brackets detect: one nanosecond longer than their two 20 µs read gaps.
    let later = MONO + NANOS_PER_SECOND;
    let host = reader.host_mut();
    host.clock_queue(ClockId::Monotonic, &[later, later + 40_000]);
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
    let reading = production_reading_of_a_fresh_segment();
    assert_eq!(reading.trust, Trust::Trusted, "{reading:?}");
}

/// On AArch64 the daemon's release store of its odd generation orders only the accesses before it, so its body stores can reach the reader first.
#[cfg(target_arch = "aarch64")]
#[test]
fn the_production_reader_withholds_trust_from_a_fresh_segment_on_aarch64() {
    assert_eq!(
        cause(production_reading_of_a_fresh_segment()),
        Some(Untrusted::UnorderedWriter)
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
    assert_eq!(cause(reader.read()), Some(Untrusted::NoSnapshot));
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
    let mut reader = reader(SYNCED);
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

/// A restarted daemon wipes the segment to generation zero and climbs again; a body at a cached generation number replaces the cached one, so its own fields decide the reading.
#[test]
fn a_restarted_daemon_at_a_cached_generation_replaces_the_body() {
    let mut reader = reader(SYNCED);
    assert_eq!(cause(reader.read()), None);
    let wiped = {
        let mut bytes = image(SYNCED);
        bytes[12..16].fill(0);
        bytes[16..].fill(0);
        bytes
    };
    // The wipe carries the magic, version zero and generation zero: every attempt retries and the cached snapshot stays trusted.
    reader.host_mut().then((0..9).map(|_| Some(wiped.clone())));
    assert_eq!(cause(reader.read()), None);
    reader.host_mut().then([Some(image(Fields {
        status: 0,
        ..SYNCED
    }))]);
    assert_eq!(cause(reader.read()), Some(Untrusted::Unknown));
}

/// A short read fails one attempt and a later attempt of the same reading succeeds; a short read beside a cached snapshot re-evaluates the snapshot.
#[test]
fn a_short_read_fails_one_attempt() {
    let mut reader = reader(SYNCED);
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
    let mut reader = reader(SYNCED);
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
    let mut reader = reader(SYNCED);
    assert_eq!(cause(reader.read()), None);
    let host = reader.host_mut();
    host.then([Some(image(Fields {
        generation: 6,
        status: 0,
        ..SYNCED
    }))]);
    let wide = [MONO + NANOS_PER_SECOND, MONO + NANOS_PER_SECOND + LIMIT + 1];
    for _ in 0..4 {
        host.clock_queue(ClockId::Monotonic, &wide);
    }
    assert_eq!(cause(reader.read()), Some(Untrusted::UnboundedBracket));
    reader.host_mut().at(MONO + 2 * NANOS_PER_SECOND);
    assert_eq!(cause(reader.read()), Some(Untrusted::Unknown));
}

/// A snapshot adopted under a jittered bracket keeps trusting a later tight bracket at the true offset.
#[test]
fn a_snapshot_adopted_under_jitter_stays_trusted() {
    let mut host = Fake::holding(before_construction(SYNCED));
    host.then([Some(image(SYNCED))]);
    let mut reader = Reader::new(host, ClockScale::UtcSmeared, 3, LIMIT).unwrap();
    let host = reader.host_mut();
    host.clock_queue(ClockId::Monotonic, &[MONO, MONO + 40_000]);
    host.clock_queue(ClockId::Boottime, &[MONO + 20_000 + BOOT_OFFSET]);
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

/// On AArch64, `UnorderedWriter` confirms a daemon update after reader construction because `verdict` checks `NoWriterUpdate` before `UnorderedWriter`.
#[test]
#[ignore = "needs a bounded-clock daemon writing the protocol v2 segment at /var/run/clockbound/shm0 and the hypervisor clock device at /dev/vmclock0"]
fn the_host_daemon_segment_reads_trusted_within_its_bound() {
    use std::path::Path;
    use std::time::{Duration, Instant, SystemTime, UNIX_EPOCH};

    use super::clock::PhysicalClock;
    use super::segment_v2::{DEFAULT_MARKER, DEFAULT_SEGMENT, SegmentV2};

    let expected = if cfg!(target_arch = "x86_64") {
        Trust::Trusted
    } else {
        Trust::Untrusted(Untrusted::UnorderedWriter)
    };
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
        if reading.trust == expected || Instant::now() > deadline {
            break reading;
        }
        std::thread::sleep(Duration::from_millis(200));
    };
    assert_eq!(reading.trust, expected, "the daemon updated the segment");
    if expected != Trust::Trusted {
        return;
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
        let mut reader = reader(SYNCED);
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

/// A reader whose daemon wrote `image` after construction, as [`reader`] builds one from fields.
fn reader_over(image: Vec<u8>) -> Reader<Fake> {
    let mut host = Fake::holding(before_construction(SYNCED));
    host.then([Some(image)]);
    Reader::new(host, ClockScale::UtcSmeared, 3, LIMIT).expect("a valid reader")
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
            let mut reader = reader(fields);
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
        let mut reader = reader(SYNCED);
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
        cause(reader_over(trusted.clone()).read()),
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

fn identity() -> BootIdentity {
    BootIdentity::new(
        "i-0123456789abcdef0",
        "0a1b2c3d-4e5f-4a6b-8c7d-9e0f1a2b3c4d",
    )
    .unwrap()
}

#[test]
fn a_witness_holds_the_identity_the_device_s_marker_and_one_bracket_and_changes_no_reading() {
    let mut plain = reader(SYNCED);
    let before = plain.host_mut().clock_reads;
    assert_eq!(plain.witness(), None, "a reader with no identity");
    assert_eq!(plain.host_mut().clock_reads, before);
    let mut reader = reader(SYNCED).identified(identity());
    let segments = reader.host_mut().segment_reads;
    let exact = (BOOT_OFFSET, BOOT_OFFSET);
    assert_eq!(
        reader.witness(),
        BootWitness::new(identity(), MARKER, exact)
    );
    assert_eq!(reader.host_mut().segment_reads, segments);
    assert_eq!(reader.read(), plain.read());
    reader.host_mut().at(MONO + NANOS_PER_SECOND);
    assert_eq!(
        reader.witness(),
        BootWitness::new(identity(), MARKER, exact)
    );
    let host = reader.host_mut();
    host.clock_queue(ClockId::Monotonic, &[MONO, MONO + LIMIT]);
    host.clock_queue(ClockId::Boottime, &[MONO + BOOT_OFFSET + LIMIT / 2]);
    let jitter = (BOOT_OFFSET - LIMIT / 2, BOOT_OFFSET + LIMIT / 2);
    assert_eq!(
        reader.witness(),
        BootWitness::new(identity(), MARKER, jitter)
    );
    reader.host_mut().marker = Some(MARKER + 1);
    reader.host_mut().at(MONO);
    assert_eq!(
        reader.witness(),
        BootWitness::new(identity(), MARKER + 1, exact)
    );
}

#[test]
fn a_witness_is_withheld_without_a_marker_or_a_bounded_bracket() {
    let mut reader = reader(SYNCED).identified(identity());
    assert!(reader.witness().is_some());
    reader.host_mut().marker = None;
    assert_eq!(reader.witness(), None, "no marker device");
    reader.host_mut().marker = Some(MARKER);
    let host = reader.host_mut();
    for _ in 0..3 {
        host.clock_queue(ClockId::Monotonic, &[MONO, MONO + LIMIT + 1]);
        host.clock_queue(ClockId::Boottime, &[MONO + BOOT_OFFSET]);
    }
    let reads = host.clock_reads;
    assert_eq!(
        reader.witness(),
        None,
        "a bracket wider than its limit at each attempt"
    );
    assert_eq!(
        reader.host_mut().clock_reads,
        reads + 12,
        "three attempts of four samples"
    );
    let host = reader.host_mut();
    for after in [MONO + LIMIT + 1, MONO + LIMIT + 1, MONO + LIMIT] {
        host.clock_queue(ClockId::Monotonic, &[MONO, after]);
        host.clock_queue(ClockId::Boottime, &[MONO + BOOT_OFFSET]);
    }
    assert_eq!(
        reader.witness(),
        BootWitness::new(identity(), MARKER, (BOOT_OFFSET - LIMIT, BOOT_OFFSET)),
        "the last attempt's bracket is bounded"
    );
    let host = reader.host_mut();
    host.clock_queue(ClockId::Monotonic, &[MONO, MONO]);
    host.clock_queue(ClockId::Boottime, &[MONO - 1]);
    assert_eq!(reader.witness(), None, "boot time below monotonic time");
    let host = reader.host_mut();
    host.clock_queue(ClockId::Monotonic, &[MONO, MONO - 1]);
    host.clock_queue(ClockId::Boottime, &[MONO + BOOT_OFFSET]);
    assert_eq!(reader.witness(), None, "a monotonic sample that steps back");
    reader.host_mut().at(MONO);
    assert!(reader.witness().is_some());
}

#[test]
fn a_witness_is_withheld_when_the_marker_changes_at_any_clock_sample_between_its_two_marker_reads()
{
    let exact = (BOOT_OFFSET, BOOT_OFFSET);
    let held = BootWitness::new(identity(), MARKER, exact);
    for ahead in 0..4 {
        let mut reader = reader_of(SYNCED, 1).identified(identity());
        assert_eq!(reader.witness(), held, "a marker that stands");
        let reads = reader.host_mut().clock_reads;
        reader.host_mut().remarked = Some((ahead, MARKER + 1));
        reader.host_mut().at(MONO);
        let case = format!("a marker that changes at clock sample {ahead} of the call");
        assert_eq!(reader.witness(), None, "{case}");
        assert_eq!(reader.host_mut().clock_reads, reads + 4, "premise: {case}");
        reader.host_mut().at(MONO);
        assert_eq!(
            reader.witness(),
            BootWitness::new(identity(), MARKER + 1, exact),
            "{case}: the next call reads the new marker on both sides"
        );
    }
}

#[test]
fn a_witness_is_withheld_when_boot_time_passes_the_bracket_limit_between_its_two_boot_time_samples()
{
    const SUSPENDED: u64 = NANOS_PER_SECOND;
    let exact = BootWitness::new(identity(), MARKER, (BOOT_OFFSET, BOOT_OFFSET));
    let behind = (BOOT_OFFSET + SUSPENDED, BOOT_OFFSET + SUSPENDED);
    for (attempts, witness) in [(1, None), (2, BootWitness::new(identity(), MARKER, behind))] {
        let mut reader = reader_of(SYNCED, attempts).identified(identity());
        assert_eq!(
            reader.witness(),
            exact,
            "premise: the bracket the fixture queued"
        );
        let host = reader.host_mut();
        host.clock_queue(ClockId::Monotonic, &[MONO, MONO + 5_000]);
        let boot = MONO + BOOT_OFFSET;
        host.clock_queue(ClockId::Boottime, &[boot, boot + 5_000 + SUSPENDED]);
        assert_eq!(
            reader.witness(),
            witness,
            "{attempts} attempts over a suspend behind the first boot-time sample"
        );
    }
    let mut reader = reader_of(SYNCED, 1).identified(identity());
    assert_eq!(
        reader.witness(),
        exact,
        "premise: the bracket the fixture queued"
    );
    let host = reader.host_mut();
    host.clock_queue(ClockId::Monotonic, &[MONO, MONO]);
    let boot = MONO + BOOT_OFFSET;
    host.clock_queue(ClockId::Boottime, &[boot, boot + LIMIT]);
    assert_eq!(reader.witness(), exact, "boot time at the limit");
    let host = reader.host_mut();
    host.clock_queue(ClockId::Monotonic, &[MONO, MONO]);
    host.clock_queue(ClockId::Boottime, &[boot, boot + LIMIT + 1]);
    assert_eq!(reader.witness(), None, "boot time one past the limit");
    let host = reader.host_mut();
    host.clock_queue(ClockId::Monotonic, &[MONO, MONO]);
    host.clock_queue(ClockId::Boottime, &[boot, boot - 1]);
    assert_eq!(reader.witness(), None, "a boot-time sample that steps back");
}

#[test]
fn a_witness_is_withheld_in_a_time_namespace_that_shifts_both_clocks_by_one_amount() {
    const SHIFT: u64 = 3_600 * NANOS_PER_SECOND;
    let mut reader = reader(SYNCED).identified(identity());
    let held = BootWitness::new(identity(), MARKER, (BOOT_OFFSET, BOOT_OFFSET));
    assert_eq!(reader.witness(), held, "the initial time namespace");
    let host = reader.host_mut();
    host.clock_queue(ClockId::Monotonic, &[MONO + SHIFT, MONO + SHIFT]);
    host.clock_queue(ClockId::Boottime, &[MONO + SHIFT + BOOT_OFFSET]);
    assert_eq!(
        reader.witness(),
        held,
        "equal shifts leave the offset as it was"
    );
    let host = reader.host_mut();
    host.namespaced = true;
    host.clock_queue(ClockId::Monotonic, &[MONO + SHIFT, MONO + SHIFT]);
    host.clock_queue(ClockId::Boottime, &[MONO + SHIFT + BOOT_OFFSET]);
    assert_eq!(reader.witness(), None, "another time namespace");
}

#[test]
fn a_witness_is_withheld_where_the_marker_is_read_from_no_character_device() {
    let mut reader = reader(SYNCED).identified(identity());
    reader.host_mut().plain_marker = true;
    assert_eq!(reader.witness(), None);
    let host = reader.host_mut();
    host.plain_marker = false;
    host.at(MONO);
    let held = BootWitness::new(identity(), MARKER, (BOOT_OFFSET, BOOT_OFFSET));
    assert_eq!(reader.witness(), held);
}

#[test]
fn host_time_is_read_from_a_time_entry_that_names_the_initial_namespace() {
    use super::segment_v2::host_time_in;
    let proc = std::path::Path::new("/proc");
    let initial = super::super::os::in_host_time(proc).expect("the process reads its own entry");
    assert_eq!(host_time_in(proc), initial, "the process's own entries");
    let dir = scratch_dir("segment-v2-ns");
    let ns = dir.join("self/ns");
    std::fs::create_dir_all(&ns).unwrap();
    assert!(!host_time_in(&dir), "no entry");
    std::fs::write(ns.join("uts"), b"").unwrap();
    assert_eq!(super::super::os::in_host_time(&dir).ok(), Some(true));
    assert!(!host_time_in(&dir), "a uts entry and no time entry");
    std::fs::write(ns.join("time"), b"").unwrap();
    assert!(!host_time_in(&dir), "a time entry of another inode");
    std::fs::remove_dir_all(&dir).unwrap();
}

#[test]
fn a_fifo_at_the_segment_s_or_the_marker_s_path_opens_as_an_absent_file_without_blocking() {
    use super::clock::PhysicalClock;
    use super::segment_v2::SegmentV2;
    use std::os::unix::ffi::OsStrExt;
    use std::os::unix::fs::OpenOptionsExt;
    let dir = scratch_dir("segment-v2-fifo");
    let (segment, marker) = (dir.join("shm0"), dir.join("vmclock0"));
    for path in [&segment, &marker] {
        let name = std::ffi::CString::new(path.as_os_str().as_bytes()).unwrap();
        // SAFETY: `name` is a NUL-terminated path that lives through the call.
        assert_eq!(unsafe { libc::mkfifo(name.as_ptr(), 0o600) }, 0);
    }
    let (done, outcome) = std::sync::mpsc::channel();
    let paths = (segment.clone(), marker.clone());
    let opener = std::thread::spawn(move || {
        let opened = SegmentV2::open(&paths.0, &paths.1, ClockScale::UtcSmeared, 3, 100_000_000);
        let mut reader = opened.expect("a reader on an admitted target");
        let inputs = reader.inputs();
        let reading = reader.read();
        let witness = reader
            .identified(identity())
            .marker_as_device()
            .boot_witness();
        done.send((inputs.opened, reading.trust, witness)).unwrap();
    });
    let answer = outcome.recv_timeout(std::time::Duration::from_secs(5));
    while answer.is_err() && !opener.is_finished() {
        for path in [&segment, &marker] {
            let nonblocking = libc::O_NONBLOCK;
            drop(
                std::fs::OpenOptions::new()
                    .write(true)
                    .custom_flags(nonblocking)
                    .open(path),
            );
        }
        std::thread::sleep(std::time::Duration::from_millis(10));
    }
    opener.join().unwrap();
    std::fs::remove_dir_all(&dir).unwrap();
    let missing = Trust::Untrusted(Untrusted::Missing);
    assert_eq!(
        answer.expect("the open returned within five seconds"),
        (false, missing, None)
    );
}

pub(crate) fn marker_file(marker: u64) -> std::fs::File {
    use std::io::Write;
    use std::os::fd::FromRawFd;
    // SAFETY: the name is a NUL-terminated literal that lives through the call.
    let fd = unsafe { libc::memfd_create(c"vmclock0".as_ptr(), libc::MFD_CLOEXEC) };
    assert!(fd >= 0, "the kernel gives an anonymous file");
    // SAFETY: `fd` is an open descriptor that this function alone holds, and the `File` takes it over.
    let mut file = unsafe { std::fs::File::from_raw_fd(fd) };
    let mut device = [0; MARKER_LEN];
    device[..4].copy_from_slice(&0x4B4C_4356_u32.to_le_bytes());
    device[16..].copy_from_slice(&marker.to_le_bytes());
    file.write_all(&device).unwrap();
    file
}

#[test]
fn the_production_reader_reads_its_marker_as_a_device_from_a_character_device_alone() {
    use super::segment_v2::SegmentV2;
    let classified = |marker: Option<std::fs::File>| {
        SegmentV2::from_files(None, marker, ClockScale::UtcSmeared, 3, 100_000_000)
            .expect("a reader on an admitted target")
            .marker_device()
    };
    let device = std::fs::File::open("/dev/null").expect("the null device opens for reading");
    assert!(classified(Some(device)), "a character device");
    assert!(!classified(Some(marker_file(MARKER))), "a regular file");
    assert!(!classified(None), "no marker");
}

#[test]
fn the_production_reader_gives_a_witness_in_the_initial_time_namespace_alone() {
    use super::clock::PhysicalClock;
    use super::segment_v2::SegmentV2;

    let marker = marker_file(MARKER);
    let open = || {
        let marker = marker.try_clone().unwrap();
        SegmentV2::from_files(None, Some(marker), ClockScale::UtcSmeared, 3, 100_000_000)
    };
    let mut plain = open().expect("a reader on an admitted target");
    let mut regular = open().unwrap().identified(identity());
    let mut reader = open().unwrap().identified(identity()).marker_as_device();
    let host_time = super::super::os::in_host_time(std::path::Path::new("/proc"))
        .expect("the process reads its own time namespace");
    let witness = reader.boot_witness();
    assert_eq!(plain.boot_witness(), None, "a reader with no identity");
    assert_eq!(regular.boot_witness(), None, "a marker in a regular file");
    assert_eq!(
        witness.is_some(),
        host_time,
        "in the initial time namespace: {host_time}"
    );
    if let Some(witness) = witness {
        let stamp = super::boot::BootStamp::of(&witness, (3 << 32) + 2).encode();
        assert_eq!(stamp[..48], identity_bytes());
        assert_eq!(stamp[48..56], MARKER.to_le_bytes());
    }
}

fn identity_bytes() -> [u8; 48] {
    let mut bytes = [0; 48];
    bytes[..19].copy_from_slice(b"i-0123456789abcdef0");
    bytes[32..].copy_from_slice(&[
        0x0a, 0x1b, 0x2c, 0x3d, 0x4e, 0x5f, 0x4a, 0x6b, 0x8c, 0x7d, 0x9e, 0x0f, 0x1a, 0x2b, 0x3c,
        0x4d,
    ]);
    bytes
}

const WITHHELD_UNDER_THE_COVER: i32 = 40;
const NO_READER: i32 = 41;
const NOT_SHOWN_AHEAD: i32 = 42;
const NOT_SHOWN_IN_THE_NAMESPACE: i32 = 43;
const ANOTHER_NAMESPACE_BEHIND: i32 = 44;
const SHOWN_UNDER_THE_COVER: i32 = 45;
const GIVEN_UNDER_THE_COVER: i32 = 46;

fn witness_under_a_mount_over_the_time_entry() -> i32 {
    use super::clock::PhysicalClock;
    use super::segment_v2::SegmentV2;
    use crate::bind::configfs_pin_tests::{mount_code, own_user_namespace};
    let reader = || {
        SegmentV2::from_files(
            None,
            Some(marker_file(MARKER)),
            ClockScale::UtcSmeared,
            3,
            100_000_000,
        )
        .map(|reader| reader.identified(identity()).marker_as_device())
    };
    let host = crate::bind::Host::system();
    let initial = super::super::os::in_host_time(&host.proc).ok();
    let Ok(mut ahead) = reader() else {
        return NO_READER;
    };
    if !host.shows_time_entry() || Some(ahead.boot_witness().is_some()) != initial {
        return NOT_SHOWN_AHEAD;
    }
    if let Err(refused) = own_user_namespace(libc::CLONE_NEWNS) {
        return refused;
    }
    if !host.shows_time_entry() {
        return NOT_SHOWN_IN_THE_NAMESPACE;
    }
    let entries = host.proc.join(std::process::id().to_string()).join("ns");
    if let Err(code) = mount_code(&entries, &entries, c"", libc::MS_BIND) {
        return code;
    }
    if super::super::os::in_host_time(&host.proc).ok() != initial {
        return ANOTHER_NAMESPACE_BEHIND;
    }
    let Ok(mut behind) = reader() else {
        return NO_READER;
    };
    match (host.shows_time_entry(), behind.boot_witness()) {
        (false, None) => WITHHELD_UNDER_THE_COVER,
        (true, _) => SHOWN_UNDER_THE_COVER,
        (false, Some(_)) => GIVEN_UNDER_THE_COVER,
    }
}

#[test]
fn the_production_reader_gives_no_witness_while_a_mount_covers_its_time_namespace_entry() {
    crate::bind::fixture::run_body(
        "storage::portable::segment_v2_tests::the_production_reader_gives_no_witness_while_a_mount_covers_its_time_namespace_entry",
        std::time::Duration::from_secs(60),
        || {
            let code = crate::bind::configfs_pin_tests::in_a_copy(
                witness_under_a_mount_over_the_time_entry,
            );
            assert_eq!(
                code, WITHHELD_UNDER_THE_COVER,
                "a copy in a mount namespace of its own binds its namespace directory over itself: \
                 the entry names the same namespace and the reader gives no witness"
            );
        },
    );
}
