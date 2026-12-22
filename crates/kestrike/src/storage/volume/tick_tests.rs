//! A read's next command and its command ahead when the submit is refused for good, and the grant a command ahead takes: a command ahead refused `DeviceGone` loses the volume, ends the attempt and keeps the read's grant for its next command; a command ahead the device accepts spends the grant, so once it and the current command have handed off no further command reaches the device until the next grant, which admits one; a read whose later command is granted after the serving window expired, on a volume that stays open, ends `Quiesced` with no later byte.

use std::cell::Cell;
use std::rc::Rc;

use super::super::device::sim::SimControl;
use super::super::device::{
    Admission, BufferArena, CommandToken, Operation, PoolKind, RefusalReason, SubmitRefusal,
};
use super::super::owner::Storage;
use super::super::test_platform::TestPlatform;
use super::authority_tests::Clock;
use super::lifecycle_tests::dones;
use super::read_ahead_tests::{Seen, record_events};
use super::volume_tests::{
    CHUNK, Record, SESSION, TICK, TestVolume, arena, arena_with_read_len, attach, last_submitted,
    place, record, storage, storage_reading_ahead,
};
use super::{Grant, ReadEvent, ReadOp, ReadStatus};
use crate::failover::serving::Event;

/// Whether the read `op` holds a kept grant, or `None` once its record is free.
fn kept(volume: &TestVolume<'_, '_>, op: ReadOp) -> Option<bool> {
    volume
        .reads
        .get(op.slot, op.generation)
        .map(|record| record.granted)
}

#[unit_fixture]
fn device_gone() -> SubmitRefusal {
    SubmitRefusal {
        reason: RefusalReason::DeviceGone,
        code: None,
    }
}

#[unit_fixture]
/// Attaches a volume to `storage`, which reads one command ahead, over `arena`'s two two-chunk response buffers,
/// admits a read of a five-chunk body and holds its current command at the device. The read then holds no grant
/// and one response buffer is free for its command ahead. Returns the volume, the device's control, the record,
/// the read and the held command's token.
fn read_with_its_command_held<'s, 'a>(
    storage: &'s Storage<TestPlatform>,
    arena: &'a BufferArena<TestPlatform>,
) -> (TestVolume<'s, 'a>, SimControl, Record, ReadOp, CommandToken) {
    let (mut volume, control) = attach(storage, arena, TICK);
    let placed = record(0, 0, 5 * CHUNK, SESSION, 1);
    place(storage, &control, &placed);
    let op = volume.read_raw(&placed.read, u64::MAX).expect("admitted");
    let current = last_submitted(&control);
    control.hold(current);
    assert_eq!(kept(&volume, op), Some(false), "no grant yet");
    assert_eq!(
        arena.report(PoolKind::ReadResponse).free,
        1,
        "one free response buffer for the command ahead"
    );
    (volume, control, placed, op, current)
}

/// A read of a five-chunk body over two-chunk response buffers on a volume that reads one command ahead, its
/// current command held at the device, is granted while the device refuses the next submit `DeviceGone`. The
/// refusal loses the volume and leaves no command ahead, and the read keeps the grant. After the current command's
/// terminal, a tick ends the read `Lost`. The device accepts no read from the grant to the read's end.
#[test]
fn a_command_ahead_refused_as_device_gone_loses_the_volume_and_keeps_the_grant() {
    use super::lifecycle_tests::step;
    let storage = storage_reading_ahead(2);
    let arena = arena_with_read_len(2 * CHUNK);
    let (mut volume, control, _, op, current) = read_with_its_command_held(&storage, &arena);
    let accepted = control.accepted(Operation::Read);
    assert!(volume.can_read_ahead(op.slot) && !volume.is_lost());

    control.refuse_next(device_gone());
    assert_eq!(volume.grant_read(op), Ok(Grant::Added));
    assert!(volume.is_lost(), "DeviceGone loses the volume");
    assert_eq!(
        (volume.table_report().pending, volume.report().reads_ahead),
        (1, 0),
        "the device refused the command ahead"
    );
    assert_eq!(
        control.accepted(Operation::Read),
        accepted,
        "the device accepted no read at the grant"
    );
    assert_eq!(
        kept(&volume, op),
        Some(true),
        "the refusal keeps the grant for the read's next command"
    );
    assert_eq!(
        arena.report(PoolKind::ReadResponse).free,
        1,
        "the refused command returned its buffer"
    );

    assert_eq!(volume.table_report().admission, Admission::Lost);

    control.release(current);
    let mut out = Vec::with_capacity(16);
    let mut ended = Vec::new();
    for _ in 0..8 {
        if !ended.is_empty() {
            break;
        }
        step(&mut volume, &control, 0, &mut out);
        ended.extend(dones(&mut out));
    }
    assert_eq!(ended, [(op, ReadStatus::Lost)]);
    assert_eq!(
        control.accepted(Operation::Read),
        accepted,
        "the kept grant submitted no command on the lost volume"
    );
}

/// The contrast: the same grant with no refusal submits its command ahead and spends the grant, so the kept grant
/// above is the refusal's doing. The device accepts exactly that one read, which takes the last free response
/// buffer, and admission stays open.
#[test]
fn a_command_ahead_the_device_accepts_spends_the_grant() {
    let storage = storage_reading_ahead(2);
    let arena = arena_with_read_len(2 * CHUNK);
    let (mut volume, control, _, op, _) = read_with_its_command_held(&storage, &arena);
    let accepted = control.accepted(Operation::Read);
    assert_eq!(volume.grant_read(op), Ok(Grant::Added));
    assert!(!volume.is_lost());
    assert_eq!(volume.table_report().admission, Admission::Open);
    assert_eq!(
        (volume.table_report().pending, volume.report().reads_ahead),
        (2, 1)
    );
    assert_eq!(
        control.accepted(Operation::Read) - accepted,
        1,
        "the device accepted the command ahead"
    );
    assert_eq!(
        arena.report(PoolKind::ReadResponse).free,
        0,
        "the command ahead holds the response buffer that was free"
    );
    assert_eq!(kept(&volume, op), Some(false));
}

#[unit_fixture]
/// The payload bytes of `trace`'s chunks, in delivery order, and the statuses of its `Done`s. Asserts that the
/// chunks continue one another from payload offset `offset`, each range as long as its bytes, and that a `Done`
/// names the read `op` and is the trace's last event.
fn bytes_and_ends(trace: &[Seen], op: ReadOp, offset: u64) -> (Vec<u8>, Vec<ReadStatus>) {
    let (mut bytes, mut ends) = (Vec::new(), Vec::new());
    let mut next = offset;
    for (at, seen) in trace.iter().enumerate() {
        match seen {
            Seen::Chunk(range, chunk) => {
                assert_eq!(
                    range.start, next,
                    "event {at}: a chunk starts where the payload handed off so far ends"
                );
                assert_eq!(
                    range.end - range.start,
                    chunk.len() as u64,
                    "event {at}: a chunk's range spans its bytes"
                );
                next = range.end;
                bytes.extend_from_slice(chunk);
            }
            Seen::Done(done, status) => {
                assert_eq!(*done, op, "event {at}: the Done names the read");
                assert_eq!(at + 1, trace.len(), "the Done is the trace's last event");
                ends.push(*status);
            }
        }
    }
    (bytes, ends)
}

/// The grant an accepted command ahead spent admits nothing more. Once the current command and the command ahead
/// have reached their terminals and handed off their chunks, the device has accepted no third command, the read
/// holds no kept grant, and it stays open with exactly those two commands' chunks handed off. The next grant is
/// `Added` and admits exactly one command, the read's last, and the read ends `Complete` with its whole payload.
#[test]
fn after_an_accepted_command_ahead_the_next_command_waits_for_its_own_grant() {
    use super::lifecycle_tests::step;
    let storage = storage_reading_ahead(2);
    let arena = arena_with_read_len(2 * CHUNK);
    let (mut volume, control, placed, op, current) = read_with_its_command_held(&storage, &arena);
    let accepted = control.accepted(Operation::Read);
    assert_eq!(volume.grant_read(op), Ok(Grant::Added));
    assert_eq!(
        control.accepted(Operation::Read) - accepted,
        1,
        "premise: the device accepted the command ahead"
    );

    control.release(current);
    let (mut out, mut trace) = (Vec::with_capacity(16), Vec::new());
    for _ in 0..8 {
        step(&mut volume, &control, 0, &mut out);
        record_events(&mut out, &mut trace);
    }
    assert_eq!(
        (volume.table_report().pending, control.outstanding()),
        (0, 0),
        "premise: every submitted command reached its terminal"
    );
    assert_eq!(
        (
            kept(&volume, op),
            control.accepted(Operation::Read) - accepted
        ),
        (Some(false), 1),
        "with the grant spent, no further command reaches the device until the next grant"
    );
    let (handed, early) = bytes_and_ends(&trace, op, 0);
    assert_eq!(early, [], "the read is still open");
    let two = placed.layout.chunk(3).expect("in range").end as usize;
    assert!(two < placed.payload.len(), "a later command remains");
    assert!(
        handed == placed.payload[..two],
        "the two commands handed off their chunks and no later byte: {} of {two} bytes",
        handed.len()
    );

    assert_eq!(
        (
            volume.grant_read(op),
            control.accepted(Operation::Read) - accepted
        ),
        (Ok(Grant::Added), 2),
        "the next grant finds no kept grant and admits one command"
    );
    trace.clear();
    for _ in 0..32 {
        step(&mut volume, &control, 0, &mut out);
        record_events(&mut out, &mut trace);
        if trace.iter().any(|seen| matches!(seen, Seen::Done(..))) {
            break;
        }
    }
    assert_eq!(
        control.accepted(Operation::Read) - accepted,
        2,
        "the read ended on the command its one grant admitted"
    );
    let (rest, ended) = bytes_and_ends(&trace, op, two as u64);
    assert_eq!(ended, [ReadStatus::Complete]);
    assert_eq!(
        [handed, rest].concat(),
        placed.payload,
        "the read handed off its payload"
    );
}

/// A read of several commands whose next command is granted after the serving window expired, on a volume that stays
/// open, ends `Quiesced`: its one `Done` follows the first command's chunks and no later byte is delivered.
#[test]
fn a_later_command_granted_after_the_window_expired_ends_the_read_quiesced() {
    later_command_granted(Refused::Expired);
}

enum Refused {
    /// The serving window expires before the grant while the volume stays open.
    Expired,
    /// The simulated device returns a scripted `InvalidRange` for the later command while the serving window stays open.
    InvalidRange,
}

#[unit_fixture]
/// `refused` selects how the later command of a three-chunk read is refused.
fn later_command_granted(refused: Refused) {
    use super::super::volume_fixture::step;
    let storage = storage(2);
    let arena = arena();
    let (mut volume, control) = attach(&storage, &arena, TICK);
    volume.authority.clock = Box::new(Clock(Rc::new(Cell::new(0))));
    let record = record(0, 0, 3 * CHUNK, SESSION, 61);
    place(&storage, &control, &record);
    let op = volume.read_raw(&record.read, u64::MAX).expect("admitted");

    // The first command completes and its chunks are handed off; no grant admits a command ahead of it.
    let mut out = Vec::with_capacity(8);
    let mut bytes = Vec::new();
    for _ in 0..16 {
        step(&mut volume, &control, &mut out);
        for event in out.drain(..) {
            match event {
                ReadEvent::Chunk { op: of, chunk, .. } => {
                    assert_eq!(of, op);
                    bytes.extend_from_slice(chunk.bytes());
                }
                ReadEvent::Done { status, .. } => panic!("ended {status:?} before any grant"),
            }
        }
        if !bytes.is_empty() && control.outstanding() == 0 {
            break;
        }
    }
    let first = record.layout.chunk(1).expect("in range").end as usize;
    assert_eq!(bytes, record.payload[..first], "the first command's chunks");
    assert!(first < record.payload.len(), "a later command remains");
    let submitted = control.accepted(Operation::Read);
    assert_eq!(volume.reads.live(), 1, "the read waits for its grant");

    match refused {
        Refused::Expired => {
            volume.authority_event(Event::Expire { now: 0 });
        }
        Refused::InvalidRange => {
            control.refuse_next(SubmitRefusal {
                reason: RefusalReason::InvalidRange,
                code: None,
            });
        }
    }
    assert!(!volume.closed, "the volume stays open");
    volume.grant_read(op).expect("the read is undecided");

    let mut out = Vec::with_capacity(2);
    control.tick(64);
    let _ = volume.poll_storage(0, &mut out);
    let [
        ReadEvent::Done {
            op: done, status, ..
        },
    ] = out.as_slice()
    else {
        panic!("exactly one Done and no chunk: {out:?}");
    };
    assert_eq!(*done, op, "the Done ends the granted read");
    assert_eq!(
        *status,
        ReadStatus::Quiesced,
        "a read whose later command is refused Closed ends Quiesced"
    );
    out.clear();
    for _ in 0..8 {
        step(&mut volume, &control, &mut out);
    }
    assert!(out.is_empty(), "nothing follows the Done");
    assert_eq!(
        control.accepted(Operation::Read),
        submitted,
        "the refused command never reached the device"
    );
    assert_eq!(volume.reads.live(), 0);
    assert_eq!(volume.table_report().pending, 0);
    volume.close();
}

/// The simulated device returns a scripted `InvalidRange` for the later command while the serving window stays open,
/// so the read's single `Done` fails the `Quiesced` status assertion.
#[test]
#[should_panic(expected = "a read whose later command is refused Closed ends Quiesced")]
fn negative_control_a_later_command_the_device_refuses_fails_the_quiesced_end() {
    later_command_granted(Refused::InvalidRange);
}

#[test]
fn a_queue_full_refusal_in_the_call_that_latched_the_loss_loses_the_volume_and_is_not_busy() {
    use super::super::device::Refusal;
    use super::tick::{busy, lost};
    let refusal = |reason| {
        Refusal::Device(SubmitRefusal {
            reason,
            code: Some(libc::ENOMEM),
        })
    };
    let full = refusal(RefusalReason::QueueFull);
    let gone = refusal(RefusalReason::DeviceGone);
    assert!(
        busy(full) && !lost(full),
        "a full queue keeps the command staged"
    );
    assert!(
        lost(gone) && !busy(gone),
        "the loss ends the command and loses the volume"
    );
}
