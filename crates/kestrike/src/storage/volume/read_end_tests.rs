//! A device read refuses `HeaderMismatch::Lengths` for a header whose lengths end past the bytes the read
//! covers: the header is read with its lengths checked against the locator's units and the read's end, the
//! locator's tail only bounds the read, and the header is verified before any chunk.
//!
//! Each test places one sealed one-extent record on the simulated device and reads it with `Volume::read_raw`
//! under a locator of the record's unit count whose tail ends the read at a chosen sector. Two records are
//! read, each under tails that stop short of the record length its header's lengths derive and under its true
//! tail. `LONG` is read under one short tail, the first sector of its last unit, set once from a length one
//! byte into that unit and once from that sector's end: `ExtentLocator::ending_at` rounds both to the same
//! tail, and the premise on the locator's end fails for the one-byte length if it rounds down. `SHORT` is read
//! under two short tails, the first sector of its last unit and one sector short of its true end. A short tail
//! must finish `Done` with `Lengths` naming the header's two lengths, with no verified header, no `Chunk`
//! before it, no payload byte and no device byte moved past the tail's sector. The true tail must give the
//! record's chunks, then `Done` `Complete` under the verified header, with exactly the record's payload.
//!
//! Each read decides its verdict into plain values, lets its fixtures go, and the test asserts afterwards, so a
//! failure ends in a result line. A read that panics inside the cache, or that reaches no `Done`, leaks its
//! fixtures and reports the panic as its verdict.

use std::panic::{AssertUnwindSafe, catch_unwind};

use super::super::device::{IO_UNIT, SECTOR};
use super::super::record::HeaderMismatch;
use super::super::volume_fixture::drive;
use super::ReadStatus;
use super::volume_tests::{CHUNK, SESSION, TICK, arena, attach, moved, place, record, storage};

const SECTOR_BYTES: u64 = SECTOR as u64;
const UNIT_BYTES: u64 = IO_UNIT as u64;

/// A placed record's inputs: its start unit, the two lengths its header states and its seed. The lengths are
/// the tests' own inputs, so the expected mismatch is built from them and not read back from the cache.
#[derive(Debug, Clone, Copy)]
struct Placed {
    start_unit: u64,
    metadata_len: u32,
    body_len: u32,
    seed: u64,
}

/// A record of two whole chunks and a part, read under [`End::FirstByte`], [`End::FirstSector`] and its true end.
const LONG: Placed = Placed {
    start_unit: 3,
    metadata_len: 100,
    body_len: 2 * CHUNK + 2_000,
    seed: 1,
};

/// A record of one whole chunk and a part, read under [`End::FirstSector`], [`End::OneSectorShort`] and its true
/// end.
const SHORT: Placed = Placed {
    start_unit: 5,
    metadata_len: 64,
    body_len: CHUNK + 3_000,
    seed: 2,
};

/// Where a read's locator says the record ends.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum End {
    /// One byte into the last unit: the read covers the last unit's first sector.
    FirstByte,
    /// The end of the last unit's first sector.
    FirstSector,
    /// One sector short of the sector the record's last byte is in.
    OneSectorShort,
    /// The sector the record's last byte is in.
    True,
}

/// What one read showed, in plain values.
#[derive(Debug)]
struct Seen {
    status: ReadStatus,
    /// Whether the read's events carried a verified header's information.
    header: bool,
    /// The payload bytes of each `Chunk` the read emitted before its `Done`, in order.
    chunks: Vec<u64>,
    /// Payload bytes the read delivered.
    delivered: Vec<u8>,
    /// The payload the record holds.
    payload: Vec<u8>,
    /// Bytes the device executed for this read.
    moved: u64,
    /// Where the locator ends the read, from the record's start, and the record length the header's lengths
    /// derive.
    read_end: u64,
    record_len: u64,
}

/// Places the record `inputs` describes and reads it under `end`. `Err` names a premise that failed to form or
/// a panic of the read, which a read that reaches no `Done` in 64 ticks ends in.
fn read(inputs: Placed, end: End) -> Result<Seen, String> {
    let storage = storage(2);
    let arena = arena();
    let (mut volume, control) = attach(&storage, &arena, TICK);
    let mut placed = record(
        inputs.start_unit,
        inputs.metadata_len,
        inputs.body_len,
        SESSION,
        inputs.seed,
    );
    let record_len = placed.layout.record_len();
    let units = placed.read.locator.len_units();
    let last_unit = (placed.layout.record_units() - 1) * UNIT_BYTES;
    let true_end = record_len.next_multiple_of(SECTOR_BYTES);
    let read_end = match end {
        End::FirstByte | End::FirstSector => last_unit + SECTOR_BYTES,
        End::OneSectorShort => true_end - SECTOR_BYTES,
        End::True => true_end,
    };
    placed.read.locator = match end {
        End::FirstByte => placed.read.locator.ending_at(last_unit + 1),
        End::FirstSector | End::OneSectorShort => placed.read.locator.ending_at(read_end),
        End::True => placed.read.locator,
    };
    // The record's bytes end past its last unit's first sector and before that unit's last sector, so every
    // short end leaves header-claimed bytes outside the read while the locator keeps the record's unit count.
    // Under `OneSectorShort` the last byte is in the unit's third sector or later, so that end differs from
    // `FirstSector`.
    let premise = if record_len <= last_unit + SECTOR_BYTES || true_end >= last_unit + UNIT_BYTES {
        Err(format!(
            "premise: a record of {record_len} bytes does not end inside its last unit at {last_unit}"
        ))
    } else if end == End::OneSectorShort && true_end < last_unit + 3 * SECTOR_BYTES {
        Err(format!(
            "premise: a record of {record_len} bytes ends before the third sector of its last unit at {last_unit}"
        ))
    } else if placed.read.locator.len_units() != units
        || u64::from(units) != placed.layout.record_units()
    {
        Err("premise: the end changed the locator's unit count".to_string())
    } else if placed.read.locator.record_end() != read_end {
        Err(format!(
            "premise: the locator under {end:?} ends the read at {} and not at {read_end}",
            placed.read.locator.record_end()
        ))
    } else {
        Ok(())
    };
    place(&storage, &control, &placed);
    let before = moved(&control);
    let outcome = catch_unwind(AssertUnwindSafe(|| {
        let op = volume
            .read_raw(&placed.read, u64::MAX)
            .map_err(|refusal| format!("premise: the read was refused admission: {refusal:?}"))?;
        Ok::<_, String>(drive(&mut volume, &control, op))
    }));
    let seen = match outcome {
        Ok(delivered) => premise.and(delivered).map(|delivered| Seen {
            status: delivered.status,
            header: delivered.info.is_some(),
            chunks: delivered
                .ranges
                .iter()
                .map(|range| range.end - range.start)
                .collect(),
            delivered: delivered.bytes,
            payload: placed.payload.clone(),
            moved: moved(&control) - before,
            read_end,
            record_len,
        }),
        Err(panic) => {
            let text = panic
                .downcast_ref::<String>()
                .cloned()
                .or_else(|| panic.downcast_ref::<&str>().map(|text| text.to_string()))
                .unwrap_or_default();
            // The read unwound through the volume: its fixtures hold a command and a buffer mid-read, and
            // their destructors would object while this verdict is still undecided.
            std::mem::forget(volume);
            std::mem::forget(arena);
            std::mem::forget(storage);
            return Err(format!(
                "the read of {inputs:?} under {end:?} panicked inside the cache: {text}"
            ));
        }
    };
    drop(volume);
    drop(arena);
    drop(storage);
    seen
}

/// A header whose lengths end past the bytes the read covers ends the read `Done` with `Lengths`, naming the
/// header's two lengths, as the read's only event: no header is verified, no `Chunk` precedes it, no payload
/// byte is delivered, and the device moved no byte past the end's sector.
#[test]
fn a_header_claiming_bytes_past_the_read_s_end_fails_lengths_and_delivers_nothing() {
    let seen: Vec<(Placed, End, Result<Seen, String>)> = [
        (LONG, End::FirstByte),
        (LONG, End::FirstSector),
        (SHORT, End::FirstSector),
        (SHORT, End::OneSectorShort),
    ]
    .into_iter()
    .map(|(inputs, end)| (inputs, end, read(inputs, end)))
    .collect();
    for (inputs, end, seen) in seen {
        let seen = match seen {
            Ok(seen) => seen,
            Err(failure) => panic!("{failure}"),
        };
        // The end bounds the read: the device moved no byte past its sector, which the header's lengths pass.
        assert!(
            seen.moved <= seen.read_end && seen.read_end < seen.record_len,
            "premise: the read of {inputs:?} under {end:?} moved {} bytes and ends at {} of a record of {} bytes",
            seen.moved,
            seen.read_end,
            seen.record_len
        );
        assert_eq!(
            seen.status,
            ReadStatus::HeaderMismatch(HeaderMismatch::Lengths {
                metadata_len: inputs.metadata_len,
                body_len: inputs.body_len,
            }),
            "a header whose lengths end past the bytes the read of {inputs:?} under {end:?} covers fails Lengths"
        );
        assert!(
            !seen.header,
            "the read of {inputs:?} under {end:?} carried a verified header beside the lengths refusal"
        );
        assert!(
            seen.chunks.is_empty() && seen.delivered.is_empty(),
            "the header is verified before any chunk, and the read of {inputs:?} under {end:?} emitted chunks of {:?} bytes, {} payload bytes in all",
            seen.chunks,
            seen.delivered.len()
        );
    }
}

/// The comparison without the fault: the same records read under their true ends give their chunks in order,
/// then `Done` `Complete` under the verified header, with every payload byte, and the device moves the record's
/// bytes rounded up to its block.
#[test]
fn the_same_record_under_its_true_end_completes_with_every_payload_byte() {
    for inputs in [LONG, SHORT] {
        let seen = match read(inputs, End::True) {
            Ok(seen) => seen,
            Err(failure) => panic!("{failure}"),
        };
        assert_eq!(
            seen.status,
            ReadStatus::Complete,
            "the record {inputs:?} read under its true end completes"
        );
        assert!(
            seen.header,
            "the record {inputs:?} read under its true end completes under its verified header"
        );
        assert_eq!(
            seen.payload.len(),
            (inputs.metadata_len + inputs.body_len) as usize,
            "premise: the record {inputs:?} holds its lengths' payload"
        );
        assert!(
            !seen.chunks.is_empty() && seen.chunks.iter().all(|len| *len > 0),
            "every event of {inputs:?} before Done is a chunk that carries payload: {:?}",
            seen.chunks
        );
        assert!(
            seen.delivered == seen.payload,
            "the read of {inputs:?} under the true end delivers exactly the record's payload: {} of {} bytes",
            seen.delivered.len(),
            seen.payload.len()
        );
        assert_eq!(
            seen.moved,
            seen.record_len.next_multiple_of(SECTOR_BYTES),
            "the read of {inputs:?} under the true end covers the record's bytes, rounded up to the device block"
        );
    }
}
