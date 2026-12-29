//! The header is verified before any chunk, chunks verify in order, and a buffer hands off its
//! verified chunks only once all of them verified or the first failing chunk ended the
//! operation. Header bytes are never exposed, and a failed or quiesced read command's buffer
//! returns uninspected.
//!
//! Every test reads one record through `Volume::read_raw` over the simulated device and holds
//! the events `poll_storage` returned, in arrival order, against the payload the fixture wrote.
//!
//! - The four `a_damaged_chunk_*` tests change one payload byte of chunk k on the device. The
//!   read must end `Done { ChunkMismatch { index: k } }` as its last event, and its `Chunk`
//!   events must tile exactly the payload of chunks 0..k, each carrying its range's bytes of
//!   the written payload. k is the first chunk of the second command (that command hands off
//!   nothing), the second chunk of the second command, the second chunk of the first command,
//!   and chunk 0 (no `Chunk` at all).
//!
//! - The control reads the same records undamaged: the events carry exactly the payload, so no
//!   header byte and no byte of a damaged chunk is among them.
//!
//! - A command that ends failed or short, as the first command or as the second, and a command
//!   the device stop quiesces, deliver the read's `Done` with no `Chunk` of that command.
//!
//! Every `Done` is held with whether it carried `info`, which it does exactly when the first header
//! verified: a read that verified a chunk or failed one carries it, and a read whose first command
//! ended failed, short or quiesced carries none, although that command's buffer may hold the whole
//! header.
//!
//! A read returns what its events carried after the volume, the arena and the storage are
//! dropped; a read that panics inside the cache leaves its fixtures undropped and is reported
//! as a value. `handoff_span_tests` reads its records through the same `read` and holds them to
//! the same `hands_off_exactly_then_done`, with and without a command submitted ahead.

use std::ops::Range;
use std::panic::{AssertUnwindSafe, catch_unwind};

use super::super::device::sim::{Fault, QuiesceMode};
use super::super::device::{DeviceStatus, IO_UNIT, QuiesceProgress, Quiesced, Released, SECTOR};
use super::super::record::RecordLayout;
use super::super::restart_sessions;
use super::super::volume_fixture::step;
use super::volume_tests::{
    BUFFER, CHUNK, SESSION, TICK, arena, attach, last_submitted, place, record, storage,
    storage_reading_ahead, submits,
};
use super::{ReadEvent, ReadStatus};

/// Bytes a short or partial fault moves where its case needs a whole chunk in the faulted command's buffer:
/// whole units and sectors, at least one window, so the command's first window arrives whole, and less than
/// the command, so the read still ends short or failed.
const MOVED: u32 = 3 * IO_UNIT as u32;

/// The earlier record uses `EARLIER + u64::from(body)` as its seed.
const EARLIER: u64 = 0x0661;

const _: () = assert!(
    MOVED.is_multiple_of(SECTOR as u32) && CHUNK <= MOVED && MOVED < BUFFER,
    "the faults move whole sectors, a whole window and less than a command"
);

/// What the scene does to the read.
#[derive(Clone, Copy, Debug)]
pub(super) enum Scene {
    /// The record is on the device as written.
    Intact,
    /// One payload byte of this chunk is changed on the device.
    Damaged(u32),
    /// The device holds the entire earlier record for the same place.
    Earlier,
    /// The indexed chunk takes its payload bytes from the corresponding chunk of the earlier record.
    Older(u32),
    /// The read's command of this index (0 is the first) ends with this fault.
    Faulted(usize, Fault),
}

/// One event of the read, in arrival order.
#[derive(Debug, PartialEq)]
pub(super) enum Seen {
    /// A `Chunk`: its payload range and its bytes.
    Chunk(Range<u64>, Vec<u8>),
    /// A `Done`: its status, and whether it carried `info`.
    Done(ReadStatus, bool),
}

/// What one read through the volume carried.
pub(super) struct Read {
    /// The record's payload as the fixture wrote it, before any damage.
    pub(super) payload: Vec<u8>,
    /// The record's layout.
    pub(super) layout: RecordLayout,
    /// The record's header length in bytes.
    pub(super) header: u64,
    /// The read's events in arrival order.
    pub(super) events: Vec<Seen>,
    /// The commands the read submitted.
    pub(super) commands: usize,
    /// Whether the volume counted a command submitted ahead, sampled once the read was admitted and, for a
    /// read that asks for a command ahead, granted.
    pub(super) took_ahead: bool,
}

/// One past the last payload byte of the chunks before chunk `index`, from the record format: the header
/// lies in window 0, so chunk 0 holds the payload bytes of window 0 behind the header and chunk `i` holds
/// the payload bytes of window `i`.
fn chunks_before(header: u64, index: u32) -> u64 {
    if index == 0 {
        0
    } else {
        u64::from(index) * u64::from(CHUNK) - header
    }
}

/// Places a record of `body` whole chunks of body, changed or faulted as `scene` says, reads it to its
/// `Done` granting one further command after each `Chunk`, steps twice more to see what follows the `Done`,
/// and returns the events with every fixture dropped. With `ahead` the storage's reads hold a command ahead
/// and the read is granted once before its header verifies, so it submits its second command ahead. `Err`
/// names a premise that failed to form or a panic of the read.
pub(super) fn read(body: u32, scene: Scene, ahead: bool) -> Result<Read, String> {
    // The record is sealed under `SESSION`, the session of the first fixture authority a thread draws, so
    // each read restarts the thread's session sequence before it attaches its volume.
    let _sessions = restart_sessions();
    let storage = if ahead {
        storage_reading_ahead(2)
    } else {
        storage(2)
    };
    let arena = arena();
    let (mut volume, control) = attach(&storage, &arena, TICK);
    let seed = match scene {
        Scene::Earlier => EARLIER,
        _ => 0x0997,
    };
    let mut placed = record(0, 0, body * CHUNK, SESSION, seed + u64::from(body));
    let (payload, layout) = (placed.payload.clone(), placed.layout);
    let (c, header) = (u64::from(CHUNK), layout.header_bytes() as u64);
    let premise = if BUFFER != 2 * CHUNK || header >= c {
        Err("premise: a command holds two windows and the header lies in window 0".to_string())
    } else {
        Ok(())
    };
    if let Scene::Damaged(index) = scene {
        // Chunk 0 begins behind the header; every later chunk begins at its window's first byte.
        let at = if index == 0 {
            header + 5
        } else {
            u64::from(index) * c + 5
        };
        if index >= layout.chunk_count() || at >= header + layout.payload_len() {
            return Err(format!(
                "premise: chunk {index} has no payload byte at record byte {at}"
            ));
        }
        placed.bytes[at as usize] ^= 0x40;
    }
    if let Scene::Older(index) = scene {
        let earlier = record(0, 0, body * CHUNK, SESSION, EARLIER + u64::from(body));
        let from = if index == 0 {
            header
        } else {
            u64::from(index) * c
        };
        let to = ((u64::from(index) + 1) * c).min(header + layout.payload_len());
        let chunk = from as usize..to as usize;
        if index >= layout.chunk_count()
            || earlier.bytes[chunk.clone()] == placed.bytes[chunk.clone()]
        {
            return Err(format!(
                "premise: chunk {index} of the earlier record differs from the later record's"
            ));
        }
        placed.bytes[chunk.clone()].copy_from_slice(&earlier.bytes[chunk]);
    }
    place(&storage, &control, &placed);
    let before = submits(&control);
    let outcome = catch_unwind(AssertUnwindSafe(|| {
        let op = volume
            .read_raw(&placed.read, u64::MAX)
            .map_err(|refusal| format!("premise: the read was refused admission: {refusal:?}"))?;
        if ahead {
            // Granted while the first command is outstanding, the read submits its second command ahead.
            let _ = volume.grant_read(op);
        }
        let took_ahead = volume.report().reads_ahead != 0;
        let mut events = Vec::new();
        let mut faulted = false;
        let fault = |faulted: &mut bool| {
            if let Scene::Faulted(command, fault) = scene
                && !*faulted
                && submits(&control) - before == command + 1
            {
                control.fault(last_submitted(&control), fault);
                *faulted = true;
            }
        };
        fault(&mut faulted);
        let mut out = Vec::with_capacity(8);
        let mut after_done = 0;
        for _ in 0..64 {
            step(&mut volume, &control, &mut out);
            for event in out.drain(..) {
                match event {
                    ReadEvent::Chunk { range, chunk, .. } => {
                        events.push(Seen::Chunk(range, chunk.bytes().to_vec()));
                        // Each later command needs its own grant; a refused grant is the read's own end.
                        let _ = volume.grant_read(op);
                        fault(&mut faulted);
                    }
                    ReadEvent::Done { status, info, .. } => {
                        events.push(Seen::Done(status, info.is_some()));
                    }
                }
            }
            fault(&mut faulted);
            if events.iter().any(|event| matches!(event, Seen::Done(..)))
                && control.outstanding() == 0
            {
                after_done += 1;
                if after_done > 2 {
                    break;
                }
            }
        }
        if matches!(scene, Scene::Faulted(..)) && !faulted {
            return Err(
                "premise: the read never submitted the command the scene faults".to_string(),
            );
        }
        Ok::<_, String>(Read {
            payload,
            layout,
            header,
            events,
            commands: submits(&control) - before,
            took_ahead,
        })
    }));
    let seen = match outcome {
        Ok(seen) => premise.and(seen),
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
            return Err(format!("the read panicked inside the cache: {text}"));
        }
    };
    drop(volume);
    drop(arena);
    drop(storage);
    seen
}

/// The read's events are `Chunk`s that tile exactly payload bytes `0..end` in order, each carrying its
/// range's bytes of the written payload, and then one `Done { status }` with nothing after it, which carries
/// `info` exactly when the first header `verified`.
pub(super) fn hands_off_exactly_then_done(
    seen: &Read,
    end: u64,
    status: ReadStatus,
    verified: bool,
    case: &str,
) {
    let done = seen
        .events
        .iter()
        .position(|event| matches!(event, Seen::Done(..)));
    let ended = done.and_then(|at| match seen.events[at] {
        Seen::Done(status, info) => Some((status, info)),
        Seen::Chunk(..) => None,
    });
    assert_eq!(
        ended.map(|(status, _)| status),
        Some(status),
        "{case}: the read ends with this status"
    );
    assert_eq!(
        done,
        Some(seen.events.len() - 1),
        "{case}: no event follows the read's Done: {:?}",
        seen.events
            .iter()
            .skip(done.map_or(0, |at| at + 1))
            .collect::<Vec<_>>()
    );
    let mut next = 0;
    for event in &seen.events {
        let Seen::Chunk(range, bytes) = event else {
            continue;
        };
        assert_eq!(
            range.start, next,
            "{case}: the chunks arrive in payload order"
        );
        assert_eq!(
            bytes.len() as u64,
            range.end - range.start,
            "{case}: a chunk carries as many bytes as its range names"
        );
        assert!(
            range.end <= end,
            "{case}: no byte at or past payload byte {end} is handed off, got {range:?}"
        );
        assert!(
            bytes[..] == seen.payload[range.start as usize..range.end as usize],
            "{case}: the bytes handed off as {range:?} are that range of the written payload"
        );
        next = range.end;
    }
    assert_eq!(
        next, end,
        "{case}: every payload byte before {end} is handed off"
    );
    assert_eq!(
        ended.map(|(_, info)| info),
        Some(verified),
        "{case}: the Done carries info exactly when the first header verified"
    );
}

/// Reads a record of `body` body chunks whose chunk `damaged` is changed on the device. The damaged chunk
/// lies in the read's command `damaged / 2`, so the read submits that many commands and one more; it ends
/// `ChunkMismatch` at that chunk with exactly the chunks before it handed off, and its `Done` carries the
/// `info` of the header that verified.
fn damaged_read_hands_off_only_the_chunks_before(body: u32, damaged: u32, case: &str) {
    let seen = match read(body, Scene::Damaged(damaged), false) {
        Ok(seen) => seen,
        Err(text) => panic!("{case}: {text}"),
    };
    assert_eq!(
        seen.commands,
        damaged as usize / 2 + 1,
        "premise, {case}: commands hold two chunks each and the read stops at the damaged chunk's command"
    );
    hands_off_exactly_then_done(
        &seen,
        chunks_before(seen.header, damaged),
        ReadStatus::ChunkMismatch { index: damaged },
        true,
        case,
    );
}

/// The second command holds chunks 2 and 3. With chunk 2 damaged that command hands off nothing: the read
/// carries chunks 0 and 1, which the first command handed off, and ends `ChunkMismatch { index: 2 }`.
#[test]
fn a_damaged_chunk_first_in_its_command_hands_off_nothing_of_that_command() {
    damaged_read_hands_off_only_the_chunks_before(5, 2, "chunk 2, the first of the second command");
}

/// With chunk 3 damaged the second command hands off chunk 2 alone and the read ends
/// `ChunkMismatch { index: 3 }`.
#[test]
fn a_damaged_chunk_later_in_its_command_hands_off_only_the_chunks_before_it() {
    damaged_read_hands_off_only_the_chunks_before(
        5,
        3,
        "chunk 3, the second of the second command",
    );
}

/// The first command holds chunks 0 and 1. With chunk 1 damaged the read carries chunk 0 alone.
#[test]
fn a_damaged_chunk_second_in_the_first_command_hands_off_chunk_zero_alone() {
    damaged_read_hands_off_only_the_chunks_before(5, 1, "chunk 1, the second of the first command");
}

/// With chunk 0 damaged the header still verifies and the read ends `ChunkMismatch { index: 0 }` with no
/// `Chunk` at all.
#[test]
fn a_damaged_chunk_zero_hands_off_no_chunk() {
    damaged_read_hands_off_only_the_chunks_before(5, 0, "chunk 0");
    damaged_read_hands_off_only_the_chunks_before(
        1,
        0,
        "chunk 0 of a record of one window of body",
    );
}

#[test]
fn an_earlier_record_s_chunk_under_the_later_record_s_header_ends_the_read_at_that_chunk() {
    let whole = match read(5, Scene::Earlier, false) {
        Ok(seen) => seen,
        Err(text) => panic!("the earlier record: {text}"),
    };
    hands_off_exactly_then_done(
        &whole,
        whole.payload.len() as u64,
        ReadStatus::Complete,
        true,
        "the earlier record",
    );
    for planted in 0..5 {
        let case = format!("chunk {planted} of the earlier record under the later header");
        let seen = match read(5, Scene::Older(planted), false) {
            Ok(seen) => seen,
            Err(text) => panic!("{case}: {text}"),
        };
        assert_ne!(seen.payload, whole.payload, "premise, {case}");
        hands_off_exactly_then_done(
            &seen,
            chunks_before(seen.header, planted),
            ReadStatus::ChunkMismatch { index: planted },
            true,
            &case,
        );
    }
}

/// The control: undamaged records arrive as exactly their payload, in order, and end `Complete` with
/// `info`. No header byte is among the bytes handed off.
#[test]
fn an_undamaged_record_arrives_as_exactly_its_payload() {
    for body in [1, 5] {
        let case = format!("an undamaged record of {body} body chunks");
        let seen = match read(body, Scene::Intact, false) {
            Ok(seen) => seen,
            Err(text) => panic!("{case}: {text}"),
        };
        assert_eq!(
            seen.payload.len() as u64,
            u64::from(body) * u64::from(CHUNK),
            "premise, {case}: the payload is the body"
        );
        hands_off_exactly_then_done(
            &seen,
            seen.payload.len() as u64,
            ReadStatus::Complete,
            true,
            &case,
        );
    }
}

/// A first command that ends short or failed delivers the read's `Done` with no `Chunk`, although the
/// device holds the whole intact record. The partial read moves `MOVED` bytes before it fails, which leaves
/// the header and chunk 0 whole in the failed command's buffer; the short read moves one unit, which holds
/// the header and no whole chunk. No header verified, so the `Done` carries no `info`, also where the buffer
/// holds the whole header.
#[test]
fn a_failed_or_short_first_command_delivers_done_with_no_chunk() {
    for (fault, status) in [
        (Fault::Short { units: 1 }, ReadStatus::Short),
        (
            Fault::PartialReadFailure {
                sectors: MOVED / SECTOR as u32,
            },
            ReadStatus::DeviceError,
        ),
        (
            Fault::Status(DeviceStatus::Kernel(-5)),
            ReadStatus::DeviceError,
        ),
    ] {
        let case = format!("the first command ends {fault:?}");
        let seen = match read(5, Scene::Faulted(0, fault), false) {
            Ok(seen) => seen,
            Err(text) => panic!("{case}: {text}"),
        };
        assert_eq!(
            seen.commands, 1,
            "premise, {case}: the read submitted one command"
        );
        hands_off_exactly_then_done(&seen, 0, status, false, &case);
    }
}

/// A second command that ends short or failed hands off nothing: the read carries chunks 0 and 1, which
/// the first command handed off, and then its `Done`. The short read reports `MOVED` bytes and the partial
/// read moves as many before it fails, which leaves chunk 2 whole in the command's buffer either way. The
/// `Done` carries the `info` of the header the first command verified.
#[test]
fn a_failed_or_short_later_command_hands_off_nothing_of_its_buffer() {
    for (fault, status) in [
        (
            Fault::Short {
                units: MOVED / IO_UNIT as u32,
            },
            ReadStatus::Short,
        ),
        (
            Fault::PartialReadFailure {
                sectors: MOVED / SECTOR as u32,
            },
            ReadStatus::DeviceError,
        ),
        (
            Fault::Status(DeviceStatus::Kernel(-5)),
            ReadStatus::DeviceError,
        ),
    ] {
        let case = format!("the second command ends {fault:?}");
        let seen = match read(5, Scene::Faulted(1, fault), false) {
            Ok(seen) => seen,
            Err(text) => panic!("{case}: {text}"),
        };
        assert_eq!(
            seen.commands, 2,
            "premise, {case}: the read submitted two commands"
        );
        hands_off_exactly_then_done(&seen, chunks_before(seen.header, 2), status, true, &case);
    }
}

/// A read whose command the device holds when a proven stop quiesces the volume delivers
/// `Done { Quiesced }` once, with no `info`, and no `Chunk`, whether the device never ran the command or
/// moved its bytes into the buffer and posted no completion.
#[test]
fn a_quiesced_command_delivers_done_with_no_chunk() {
    for executed in [false, true] {
        quiesced_read_delivers_done_with_no_chunk(executed);
    }
}

/// Reads a record, keeps the read's command at the device, quiesces the volume by a reset and requires one
/// `Done { Quiesced }` with no `info` and no `Chunk`. With `executed` the device moves the command's bytes
/// first, so the buffer holds the intact record, header included, when the stop is proven; without it the
/// device holds the command unrun.
fn quiesced_read_delivers_done_with_no_chunk(executed: bool) {
    let _sessions = restart_sessions();
    let storage = storage(2);
    let arena = arena();
    let (mut volume, control) = attach(&storage, &arena, TICK);
    let placed = record(0, 0, 5 * CHUNK, SESSION, 0x0997);
    place(&storage, &control, &placed);
    let op = volume
        .read_raw(&placed.read, u64::MAX)
        .expect("premise: the read is admitted");
    let command = last_submitted(&control);
    if executed {
        control.execute(command);
    } else {
        control.hold(command);
    }
    assert_eq!(
        control.executed_unposted(),
        usize::from(executed),
        "premise, executed {executed}: the command's bytes moved only when the device ran it"
    );
    control.set_quiesce(QuiesceMode::Reset);
    let mut progress = volume.close();
    let mut out = Vec::with_capacity(4);
    let mut events = Vec::new();
    for _ in 0..4 {
        volume.poll_storage(0, &mut out);
        events.extend(out.drain(..).map(|event| match event {
            ReadEvent::Chunk { range, chunk, .. } => Seen::Chunk(range, chunk.bytes().to_vec()),
            ReadEvent::Done {
                op: ended,
                status,
                info,
            } => {
                assert_eq!(ended, op, "the Done names the read");
                Seen::Done(status, info.is_some())
            }
        }));
        progress = volume.close();
    }
    drop(out);
    let released = volume.release().map_err(|_| ());
    let returned = arena.release().map_err(|_| ());
    drop(storage);
    assert_eq!(
        progress,
        QuiesceProgress::Quiesced(Quiesced::DeviceStopped),
        "premise, executed {executed}: the stop is proven"
    );
    assert_eq!(
        events,
        [Seen::Done(ReadStatus::Quiesced, false)],
        "executed {executed}: the quiesced read delivers its Done once, with no info, and no Chunk"
    );
    assert_eq!(
        released,
        Ok(Quiesced::DeviceStopped),
        "executed {executed}: the volume releases after the stop"
    );
    assert_eq!(
        returned,
        Ok(Released::Complete),
        "executed {executed}: the quiesced command's buffer returned to the arena"
    );
}
