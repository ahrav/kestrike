//! "Sector damage, applied to whole covered sectors through the raw
//! media, ends a read of the header in a typed rejection with no byte and a read of a later payload chunk in
//! that chunk's mismatch after exactly the verified chunks before it; damage to a sector past the payload,
//! which no read covers, earns no rejection."
//!
//! The test publishes one object of three full 8,192-byte chunks and part of a fourth on the simulated
//! device and reads it once undamaged. It then damages one whole 512-byte sector through the device control
//! (`SimControl::damage`) at each of a list of places in turn, reads the object, and restores the sector
//! through the same raw control before the next place. For each place it keeps the read's status, the bytes
//! and ranges it delivered, the damaged sector's first eight bytes and whether the extent read as before
//! after the restore. A last read follows the last restore. The device and the storage are dropped before
//! any judgment.
//!
//! The places, as record offsets: the first header sector; the second sector, inside chunk 0; a sector
//! inside each later chunk and the last whole sector of chunk 2; the first sector past the payload and the
//! last sector of the record's last unit.
//!
//! Judgments, each against the record's layout:
//! - header: `Done { HeaderMismatch(Magic { found }) }` with `found` the damaged magic, and no byte;
//! - chunk `k`: exactly the payload bytes of chunks `0..k`, delivered as whole chunks in order, then
//!   `Done { ChunkMismatch { index: k } }`;
//! - padding: every payload byte and `Done { Complete }`.
//!
//! The control is the two undamaged reads: each completes with the whole payload.

use std::ops::Range;

use super::ReadStatus;
use super::device::IO_UNIT;
use super::device::sim::DAMAGE_XOR;
use super::hit_tests::published;
use super::lease::ExtentLease;
use super::media_fault_tests::{Expect, PAYLOAD};
use super::publish_tests::key;
use super::record::{HeaderMismatch, RecordLayout};
use super::test_platform::TestPlatform;
use super::volume_fixture::{Device, arena, device_byte, drive, extent, settle};
use super::writable_tests::{bytes, wide};

const SECTOR: u64 = 512;

/// What a read delivered and how it ended.
#[derive(Debug, Clone, PartialEq, Eq)]
struct Read {
    status: ReadStatus,
    bytes: Vec<u8>,
    ranges: Vec<Range<u64>>,
}

/// One damaged sector and the read made while it was damaged.
#[derive(Debug)]
struct Case {
    /// The sector's first byte as a record offset.
    at: u64,
    expect: Expect,
    /// The range and attribution the device recorded for the damage, against the sector asked for.
    recorded: bool,
    /// The sector's first eight bytes while damaged.
    head: [u8; 8],
    read: Read,
    /// Whether the record's extent read as before the damage after the sector was restored.
    restored: bool,
}

#[derive(Debug)]
struct Run {
    payload: Vec<u8>,
    layout: RecordLayout,
    /// The read before any damage and the read after the last restore.
    clean: [Read; 2],
    cases: Vec<Case>,
}

/// The places to damage as `(record offset, outcome)`, from the record's layout.
fn places(layout: &RecordLayout) -> Vec<(u64, Expect)> {
    let header = layout.header_bytes() as u64;
    let mut places = vec![(0, Expect::Header), (SECTOR, Expect::Chunk(0))];
    for index in 1..layout.chunk_count() {
        let chunk = layout.chunk(index).expect("a chunk of the record");
        let whole = chunk.end - chunk.start >= 2 * SECTOR;
        let at = header + chunk.start + if whole { SECTOR } else { 0 };
        places.push((at, Expect::Chunk(index)));
    }
    let third = layout.chunk(2).expect("a third chunk");
    places.push((header + third.end - SECTOR, Expect::Chunk(2)));
    let end = layout.record_len().next_multiple_of(SECTOR);
    places.push((end, Expect::Padding));
    places.push((
        layout.record_units() * IO_UNIT as u64 - SECTOR,
        Expect::Padding,
    ));
    places
}

/// Reads the object under a duplicate of `lease` to its end.
fn read<'s>(dev: &mut Device<'s, '_>, lease: &ExtentLease<'s, TestPlatform>) -> Read {
    let op = dev.volume.read(lease.duplicate(), u64::MAX).unwrap();
    let delivered = drive(&mut dev.volume, &dev.control, op);
    Read {
        status: delivered.status,
        bytes: delivered.bytes,
        ranges: delivered.ranges,
    }
}

/// Publishes the object, reads it, damages each place in turn with a read and a restore, and reads it again.
fn run() -> Run {
    let storage = wide(2, 8);
    let buffers = arena();
    let mut dev = Device::new(&storage, &buffers);
    let payload = bytes(PAYLOAD, 3);
    let lease = published(&storage, &mut dev, &key(1), 0, &payload);
    let locator = storage.live_pool().unwrap().records()[lease.id().slot_index()].locator();
    let base = device_byte(&storage, locator) as u64;
    let layout = storage.record.layout(0, PAYLOAD as u32);
    let before = extent(&storage, &dev.control, locator);
    let first = read(&mut dev, &lease);
    let mut cases = Vec::new();
    for (at, expect) in places(&layout) {
        let sector = base + at;
        let damage = dev.control.damage(sector, SECTOR);
        let left = dev.control.device(sector as usize, SECTOR as usize);
        let seen = read(&mut dev, &lease);
        // Undo the damage through the same raw control, so each case reads one damaged sector.
        let undone: Vec<u8> = left.iter().map(|byte| byte ^ DAMAGE_XOR).collect();
        dev.control.write_device(sector as usize, &undone);
        cases.push(Case {
            at,
            expect,
            recorded: (damage.start, damage.len, damage.token) == (sector, SECTOR, None),
            head: left[..8].try_into().unwrap(),
            read: seen,
            restored: extent(&storage, &dev.control, locator) == before,
        });
    }
    let last = read(&mut dev, &lease);
    drop(lease);
    settle(&mut dev.volume, &dev.control);
    Run {
        payload,
        layout,
        clean: [first, last],
        cases,
    }
}

#[unit_fixture]
/// The premises every test rests on: the layout puts the places where the test says, each damage was
/// one whole sector of raw media, and each restore left the extent as it was.
fn premises(run: &Run) {
    let layout = &run.layout;
    let header = layout.header_bytes() as u64;
    assert_eq!(
        layout.payload_len(),
        PAYLOAD as u64,
        "premise: the record holds the whole payload"
    );
    assert!(
        layout.chunk_count() >= 4
            && layout
                .chunk(1)
                .is_some_and(|chunk| chunk.end - chunk.start == 8192),
        "premise: three full chunks and part of a fourth: {layout:?}"
    );
    assert!(
        header <= SECTOR,
        "premise: the header ends inside the first sector, so the second lies in chunk 0: {header}"
    );
    for case in &run.cases {
        let at = case.at;
        assert!(
            at % SECTOR == 0 && at + SECTOR <= layout.record_units() * IO_UNIT as u64,
            "premise: the damage at {at} is one whole sector of the record's units"
        );
        match case.expect {
            Expect::Header => assert_eq!(at, 0, "premise: the first header sector"),
            Expect::Chunk(index) => {
                let chunk = layout.chunk(index).expect("premise: a chunk of the record");
                assert!(
                    header + chunk.start <= at + SECTOR && at < header + chunk.end,
                    "premise: the sector at {at} covers a byte of chunk {index}"
                );
                assert!(
                    at >= header + chunk.start || index == 0,
                    "premise: the sector at {at} covers no byte of a chunk before {index}"
                );
                assert!(
                    at + SECTOR <= header + chunk.end || index + 1 == layout.chunk_count(),
                    "premise: the sector at {at} covers no byte of a chunk after {index}"
                );
            }
            Expect::Padding => assert!(
                at >= layout.record_len(),
                "premise: the sector at {at} lies past the payload"
            ),
        }
        assert!(
            case.recorded,
            "premise: the device recorded the damage at {at} as that sector of raw media"
        );
        assert!(
            case.restored,
            "premise: the restore after the damage at {at} left the extent as it was"
        );
    }
}

#[unit_fixture]
/// Whether `ranges` are deliveries of whole chunks in payload order that cover exactly the payload bytes
/// before `end`: each starts where the one before it ended, the first at byte 0, each ends on the end of a
/// chunk, and the last ends at `end`.
fn whole_chunks(layout: &RecordLayout, ranges: &[Range<u64>], end: u64) -> bool {
    let ends: Vec<u64> = (0..layout.chunk_count())
        .filter_map(|index| layout.chunk(index))
        .map(|chunk| chunk.end)
        .collect();
    let mut next = 0;
    for range in ranges {
        if range.start != next || range.end <= range.start || !ends.contains(&range.end) {
            return false;
        }
        next = range.end;
    }
    next == end
}

#[unit_fixture]
/// The cases of `run` whose expected outcome `select` accepts; at least `least` of them.
fn cases(run: &Run, least: usize, select: impl Fn(Expect) -> bool) -> Vec<&Case> {
    let cases: Vec<&Case> = run
        .cases
        .iter()
        .filter(|case| select(case.expect))
        .collect();
    assert!(
        cases.len() >= least,
        "premise: the test damages at least {least} such places"
    );
    cases
}

/// Damage to the first header sector ends the read in the magic's typed rejection with no byte.
#[test]
fn a_damaged_header_sector_ends_in_magic_with_no_byte() {
    let run = run();
    premises(&run);
    for case in cases(&run, 1, |expect| expect == Expect::Header) {
        let found = u64::from_le_bytes(case.head);
        assert_eq!(
            (found ^ u64::from_ne_bytes([DAMAGE_XOR; 8])).to_le_bytes(),
            *b"IMGCREC1",
            "premise: the damaged sector starts with the damaged magic"
        );
        assert_eq!(
            case.read.status,
            ReadStatus::HeaderMismatch(HeaderMismatch::Magic { found }),
            "a damaged first header sector ends the read in Magic"
        );
        assert!(
            case.read.bytes.is_empty() && case.read.ranges.is_empty(),
            "a read whose header is rejected delivers no byte: {} bytes",
            case.read.bytes.len()
        );
    }
}

/// Damage inside payload chunk `k` ends the read in that chunk's mismatch after exactly the bytes of the
/// chunks before it.
#[test]
fn a_damaged_payload_sector_ends_in_its_chunks_mismatch_after_the_exact_verified_prefix() {
    let run = run();
    premises(&run);
    let mut later = 0;
    for case in cases(&run, 4, |expect| matches!(expect, Expect::Chunk(_))) {
        let Expect::Chunk(index) = case.expect else {
            unreachable!("selected above");
        };
        later += usize::from(index > 0);
        let chunk = run.layout.chunk(index).expect("a chunk of the record");
        let at = case.at;
        assert_eq!(
            case.read.status,
            ReadStatus::ChunkMismatch { index },
            "damage at {at} ends the read in the mismatch of chunk {index}"
        );
        let prefix = &run.payload[..chunk.start as usize];
        assert_eq!(
            case.read.bytes.len(),
            prefix.len(),
            "damage at {at} in chunk {index}: the read delivers the bytes of the chunks before it, no more and no fewer"
        );
        assert!(
            case.read.bytes == prefix,
            "damage at {at} in chunk {index}: the delivered bytes are the payload's, byte for byte"
        );
        assert!(
            whole_chunks(&run.layout, &case.read.ranges, chunk.start),
            "damage at {at} in chunk {index}: the deliveries are whole chunks in order up to the damaged chunk's start: {:?}",
            case.read.ranges
        );
    }
    assert!(
        later >= 3,
        "premise: the test damages chunks that have verified chunks before them"
    );
}

/// Damage to a sector past the payload, which no read covers, earns no rejection.
#[test]
fn a_damaged_padding_sector_ends_in_complete_with_every_byte() {
    let run = run();
    premises(&run);
    for case in cases(&run, 2, |expect| expect == Expect::Padding) {
        let at = case.at;
        assert_eq!(
            case.read.status,
            ReadStatus::Complete,
            "damage at {at}, past the payload, earns no rejection"
        );
        assert!(
            case.read.bytes == run.payload,
            "damage at {at}, past the payload: the read delivers every payload byte"
        );
    }
}

/// The control: with no sector damaged, before the first damage and after the last restore, the read
/// completes with the whole payload, delivered as whole chunks in order.
#[test]
fn an_undamaged_record_reads_complete_with_the_whole_payload() {
    let run = run();
    premises(&run);
    for (which, read) in run.clean.iter().enumerate() {
        assert_eq!(
            read.status,
            ReadStatus::Complete,
            "undamaged read {which} completes"
        );
        assert!(
            read.bytes == run.payload,
            "undamaged read {which} delivers the whole payload"
        );
        assert!(
            whole_chunks(&run.layout, &read.ranges, PAYLOAD as u64),
            "undamaged read {which} delivers whole chunks in order up to the payload's end: {:?}",
            read.ranges
        );
    }
}
