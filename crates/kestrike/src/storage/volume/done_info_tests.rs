//! A `Done`'s `info` is `Some` exactly when the first extent's header verified, so an empty
//! payload's `Complete` carries the record's identity and lengths with no `Chunk` before it, and a first extent's
//! `HeaderMismatch`, or any outcome decided before the first header verified, carries `None`.
//!
//! The scenario places one sealed one-extent record on the simulated device and reads it with `Volume::read_raw`.
//! Four reads meet a first header whose lengths parse and which then fails `check_header`: a flipped byte of the
//! header crc field, a read naming another allocation, a record sealed under another session, and a read naming
//! another key. Three reads end before any header verified: cancelled, timed out, and failed by the device. Each
//! must end with one `Done` whose `info` is `None` and with no `Chunk`. An empty payload must end `Complete` with
//! `Some(info)` naming the record's identity and zero lengths and no `Chunk`, and a read whose third chunk fails
//! its checksum must carry in its `Done` the info its `Chunk` events carried. A control reads the same record
//! with no fault and must end `Complete` with the record's info and payload.
//!
//! Each read turns what it saw into plain values and lets its fixtures go before a test asserts, so a failure
//! fails by its own assertion.

use super::super::device::DeviceStatus;
use super::super::device::sim::Fault;
use super::super::record::{HeaderMismatch, RecordIdentity};
use super::super::volume_fixture::device_byte;
use super::lifecycle_tests::step;
use super::volume_tests::{
    CHUNK, KEY, Record, SESSION, TICK, arena, attach, last_submitted, place, record, storage,
};
use super::{RawRead, ReadEvent, ReadStatus, VerifiedReadInfo};

/// The tick at which the timed-out read's deadline falls.
const DEADLINE: u64 = 10;

/// How a read is brought to its `Done`.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum End {
    /// The device answers every command and every chunk is granted its next command.
    Served,
    /// The read is cancelled while its first command is held on the device.
    Cancelled,
    /// A tick at the read's deadline runs while its first command is held on the device.
    Deadline,
    /// The device fails the read's first command.
    DeviceFailure,
}

/// What one read showed, in plain values.
#[derive(Debug)]
struct Run {
    /// The info each `Chunk` of the read carried, in order.
    chunks: Vec<VerifiedReadInfo>,
    /// The payload bytes the chunks carried, in order.
    delivered: Vec<u8>,
    /// The read's outcome and the info its `Done` carried.
    status: ReadStatus,
    done: Option<VerifiedReadInfo>,
    /// Events that named another operation, and `Done` events past the first.
    strays: usize,
}

/// Writes `bytes` where `placed`'s locator points and reads them under `read` to the `Done`, ending the read as
/// `end` says. `Err` names a premise that failed to form or a read that reached no `Done`.
fn read(placed: &Record, bytes: &[u8], read: RawRead, end: End) -> Result<Run, String> {
    let storage = storage(2);
    let arena = arena();
    let (mut volume, control) = attach(&storage, &arena, TICK);
    place(&storage, &control, placed);
    control.write_device(device_byte(&storage, placed.read.locator), bytes);
    let deadline = if end == End::Deadline {
        DEADLINE
    } else {
        u64::MAX
    };
    let op = volume
        .read_raw(&read, deadline)
        .map_err(|refusal| format!("premise: the read was refused admission: {refusal:?}"))?;
    let token = last_submitted(&control);
    let now = match end {
        End::Served => 0,
        End::Cancelled => {
            control.hold(token);
            if let Err(refusal) = volume.cancel_read(op) {
                control.release(token);
                return Err(format!("premise: the cancel was refused: {refusal:?}"));
            }
            0
        }
        End::Deadline => {
            control.hold(token);
            DEADLINE
        }
        End::DeviceFailure => {
            control.fault(token, Fault::Status(DeviceStatus::Kernel(-5)));
            0
        }
    };
    let mut run = Run {
        chunks: Vec::new(),
        delivered: Vec::new(),
        status: ReadStatus::Quiesced,
        done: None,
        strays: 0,
    };
    let mut ended = false;
    let mut out = Vec::with_capacity(8);
    for _ in 0..64 {
        step(&mut volume, &control, now, &mut out);
        for event in out.drain(..) {
            match event {
                ReadEvent::Chunk {
                    op: of,
                    info,
                    chunk,
                    ..
                } => {
                    // Each later command of the read needs its own grant.
                    let _ = volume.grant_read(op);
                    run.strays += usize::from(of != op || ended);
                    run.chunks.push(info);
                    run.delivered.extend_from_slice(chunk.bytes());
                }
                ReadEvent::Done {
                    op: of,
                    info,
                    status,
                } => {
                    run.strays += usize::from(of != op || ended);
                    if !ended {
                        run.status = status;
                        run.done = info;
                    }
                    ended = true;
                }
            }
        }
        if ended {
            break;
        }
    }
    // A held command's terminal arrives after the outcome and frees its buffer before the fixtures go.
    if matches!(end, End::Cancelled | End::Deadline) {
        control.release(token);
    }
    for _ in 0..4 {
        step(&mut volume, &control, now, &mut out);
        run.strays += out.drain(..).count();
    }
    drop(out);
    drop(volume);
    if ended {
        Ok(run)
    } else {
        Err("the read reached no Done within 64 ticks".to_string())
    }
}

/// The record every header fault of this file is applied to: no metadata, one chunk of body, allocation 8.
fn one_chunk() -> Record {
    record(0, 0, CHUNK, SESSION, 8)
}

/// A read's `Run`, or the test's failure under the premise's own name.
fn formed(run: Result<Run, String>, name: &str) -> Run {
    match run {
        Ok(run) => run,
        Err(reason) => panic!("{name}: {reason}"),
    }
}

/// A first header whose lengths parse and which then fails its crc, its allocation, its session or its key ends
/// the read with one `Done` that carries no info, and with no `Chunk`.
#[test]
fn a_first_header_that_fails_after_its_lengths_parse_carries_no_info() {
    let good = one_chunk();
    let mut flipped = good.bytes.clone();
    // Byte 20 is inside the header's crc field (storage::volume::grant_tests flips the same byte).
    flipped[20] ^= 0x01;
    let other_session = record(0, 0, CHUNK, SESSION + 1, 8);
    let cases: [(&str, Vec<u8>, RawRead); 4] = [
        ("header crc", flipped, good.read),
        (
            "allocation",
            good.bytes.clone(),
            RawRead {
                allocation: 9,
                ..good.read
            },
        ),
        ("session", other_session.bytes.clone(), good.read),
        (
            "key",
            good.bytes.clone(),
            RawRead {
                key: [0; 32],
                ..good.read
            },
        ),
    ];
    let runs: Vec<(&str, Run)> = cases
        .into_iter()
        .map(|(name, bytes, read_as)| {
            (
                name,
                formed(read(&good, &bytes, read_as, End::Served), name),
            )
        })
        .collect();
    for (name, run) in &runs {
        let ReadStatus::HeaderMismatch(mismatch) = run.status else {
            panic!(
                "premise: the {name} fault did not end the read at its header: {:?}",
                run.status
            );
        };
        let named = match *name {
            "header crc" => matches!(mismatch, HeaderMismatch::HeaderCrc { .. }),
            "allocation" => matches!(mismatch, HeaderMismatch::Allocation { .. }),
            "session" => matches!(mismatch, HeaderMismatch::Session { .. }),
            _ => mismatch == HeaderMismatch::Key,
        };
        assert!(
            named,
            "premise: the {name} fault ended the read with another mismatch: {mismatch:?}"
        );
    }
    for (name, run) in &runs {
        assert_eq!(
            run.done, None,
            "a first extent's HeaderMismatch carries None, but the {name} mismatch's Done carries info"
        );
        assert!(
            run.chunks.is_empty() && run.delivered.is_empty(),
            "the {name} mismatch was decided before the first header verified, yet {} Chunk events came before its Done",
            run.chunks.len()
        );
        assert_eq!(run.strays, 0, "{name}: one Done and nothing after it");
    }
}

/// A read cancelled, timed out or failed by the device before any header arrived ends with one `Done` that
/// carries no info, and with no `Chunk`.
#[test]
fn an_outcome_decided_before_the_first_header_verified_carries_no_info() {
    let good = one_chunk();
    let cases = [
        ("cancelled", End::Cancelled, ReadStatus::Cancelled),
        ("timed out", End::Deadline, ReadStatus::TimedOut),
        ("device error", End::DeviceFailure, ReadStatus::DeviceError),
    ];
    let runs: Vec<(&str, ReadStatus, Run)> = cases
        .into_iter()
        .map(|(name, end, status)| {
            (
                name,
                status,
                formed(read(&good, &good.bytes, good.read, end), name),
            )
        })
        .collect();
    for (name, status, run) in &runs {
        assert_eq!(
            run.status, *status,
            "premise: the {name} read ended another way"
        );
    }
    for (name, _, run) in &runs {
        assert_eq!(
            run.done, None,
            "an outcome decided before the first header verified carries None, but the {name} read's Done carries info"
        );
        assert!(
            run.chunks.is_empty() && run.delivered.is_empty(),
            "the {name} read exposed a Chunk with no verified header"
        );
        assert_eq!(run.strays, 0, "{name}: one Done and nothing after it");
    }
}

/// A header-valid empty payload ends `Complete` with the record's identity and zero lengths in its `Done` and no
/// `Chunk` before it.
#[test]
fn an_empty_payload_completes_with_its_info_and_no_chunk() {
    let empty = record(0, 0, 0, SESSION, 3);
    let run = formed(
        read(&empty, &empty.bytes, empty.read, End::Served),
        "empty payload",
    );
    assert_eq!(
        run.status,
        ReadStatus::Complete,
        "premise: the empty record's read did not complete"
    );
    let Some(info) = run.done else {
        panic!(
            "an empty payload's Complete carries the record's identity and lengths, but its Done carries None"
        );
    };
    let identity = RecordIdentity {
        key: KEY,
        allocation: 3,
        session: SESSION,
        version: 0,
    };
    assert_eq!(
        *info.identity(),
        identity,
        "the Done names the record's identity"
    );
    assert_eq!(
        (info.metadata_len(), info.body_len(), info.payload_len()),
        (0, 0, 0),
        "the Done names the empty record's lengths"
    );
    assert!(
        run.chunks.is_empty() && run.delivered.is_empty(),
        "an empty payload's Complete has no Chunk before it"
    );
    assert_eq!(run.strays, 0, "one Done and nothing after it");
}

/// A read whose third chunk fails its checksum carries in its `Done` the info its `Chunk` events carried: the
/// first header verified before the chunk failed.
#[test]
fn a_later_chunk_s_checksum_failure_carries_the_info_its_chunks_carried() {
    let placed = record(0, 37, 3 * CHUNK - 3, SESSION, 5);
    let mut forged = placed.bytes.clone();
    forged[placed.layout.header_bytes() + 2 * CHUNK as usize] ^= 0x01;
    let run = formed(
        read(&placed, &forged, placed.read, End::Served),
        "chunk checksum",
    );
    assert_eq!(
        run.status,
        ReadStatus::ChunkMismatch { index: 2 },
        "premise: the flipped payload byte did not fail the third chunk"
    );
    assert!(
        !run.chunks.is_empty(),
        "premise: no Chunk came before the failed chunk"
    );
    let Some(info) = run.done else {
        panic!("the first header verified, but the ChunkMismatch's Done carries None");
    };
    assert!(
        run.chunks.iter().all(|chunk| *chunk == info),
        "the Done carries {info:?} and its Chunk events carried {:?}",
        run.chunks
    );
    assert_eq!(
        (
            info.identity().key,
            info.identity().allocation,
            info.metadata_len(),
            info.body_len()
        ),
        (KEY, 5, 37, 3 * CHUNK - 3),
        "the Done names the record's identity and lengths"
    );
    assert_eq!(
        run.delivered,
        placed.payload[..placed.layout.chunks(0, 2).end as usize],
        "exactly the two record-aligned chunks before the failed one were handed off"
    );
    assert_eq!(run.strays, 0, "one Done and nothing after it");
}

/// Control: the record the header faults are applied to, read with no fault, ends `Complete` with its info in
/// every `Chunk` and in its `Done`, and with exactly its payload.
#[test]
fn the_same_record_with_no_fault_completes_with_its_info() {
    let good = one_chunk();
    let run = formed(read(&good, &good.bytes, good.read, End::Served), "no fault");
    assert_eq!(run.status, ReadStatus::Complete, "the read completes");
    let Some(info) = run.done else {
        panic!("the first header verified, but the Complete's Done carries None");
    };
    assert_eq!(
        (
            info.identity().key,
            info.identity().allocation,
            info.identity().session,
            info.metadata_len(),
            info.body_len()
        ),
        (KEY, 8, SESSION, 0, CHUNK),
        "the Done names the record's identity and lengths"
    );
    assert!(
        !run.chunks.is_empty() && run.chunks.iter().all(|chunk| *chunk == info),
        "every Chunk carries the Done's info"
    );
    assert_eq!(run.delivered, good.payload, "exactly the record's payload");
    assert_eq!(run.strays, 0, "one Done and nothing after it");
}
