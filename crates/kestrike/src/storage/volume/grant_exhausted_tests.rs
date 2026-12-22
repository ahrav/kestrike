//! `Volume::grant_read` returns `Grant::Exhausted` when the commands a read submitted reach the
//! end of its last extent; otherwise it returns `Grant::Merged` if the read holds a kept grant
//! or `Grant::Added` if it does not.
//!
//! Each run reads one record over two-chunk response buffers, so a command carries two windows:
//! the header and one chunk, or two chunks. A run first grants the read `lead` times, which
//! submits the commands the record has after its first, then holds the read's newest command at
//! the device, grants the read three more times and steps it to its `Done`. After every grant
//! the run reads the grant's answer, whether the read holds a kept grant, whether a command
//! remains for it to submit, and how many read commands the device accepted since the read's
//! first.
//!
//! - A one-command record on a volume that does not read ahead and on one that does: every
//!   grant right after `read` is `Exhausted`.
//!
//! - A two-command record on a volume that does not read ahead: the grant after the first
//!   hand-off submits the last command and is `Added`, and every grant after it is `Exhausted`.
//!
//! - A two-command record on a volume that reads ahead, whose first grant submits the last
//!   command ahead, is the history of
//!   `read_ahead_tests::a_grant_past_a_reads_last_command_is_exhausted_and_unkept`, which makes
//!   the same readings before and after the header verified.
//!
//! - A three-command record on a volume that does not read ahead: with the first command held
//!   the read still has a command to submit, so the first grant is `Added`, the second is
//!   `Merged`, and neither is `Exhausted`.
//!
//! Each test reads what its run did into a value, lets the volume, the device and the arena go,
//! and asserts afterwards.

use super::super::device::Operation;
use super::lifecycle_tests::step;
use super::volume_tests::{
    CHUNK, SESSION, TICK, TestVolume, arena_with_reads, attach, last_submitted, place, record,
    storage, storage_reading_ahead_by,
};
use super::{Grant, ReadEvent, ReadOp, ReadStatus};

/// Rounds of one device step and one tick a phase of a run gets.
const ROUNDS: usize = 16;

/// What one grant did, read right after it.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
struct Granted {
    /// The grant's answer, or `None` for a refusal.
    answer: Option<Grant>,
    /// Whether the read holds a kept grant, or `None` once its record is free.
    kept: Option<bool>,
    /// Whether a command remains for the read to submit, or `None` once its record is free.
    more: Option<bool>,
    /// Read commands the device accepted since the read's first, that one included.
    accepted: usize,
}

#[unit_fixture]
/// The state the answer `Exhausted` leaves: no kept grant, nothing more to submit, `accepted` commands.
fn exhausted(accepted: usize) -> Granted {
    Granted {
        answer: Some(Grant::Exhausted),
        kept: Some(false),
        more: Some(false),
        accepted,
    }
}

/// One read's run.
#[derive(Debug)]
struct Run {
    /// Right after `read`: whether the read holds a kept grant, whether a command remains for it to submit, and
    /// the read commands the device accepted for it.
    admitted: (Option<bool>, Option<bool>, usize),
    /// Payload bytes handed off before the first lead grant.
    before_lead: usize,
    /// The grants that submit the record's commands after its first.
    lead: Vec<Granted>,
    /// The grants while the read's newest command is held at the device.
    held: Vec<Granted>,
    /// Commands ahead the volume counted as submitted, at the end of the run.
    ahead: u64,
    /// Every `Done` status of the run, in order.
    ended: Vec<ReadStatus>,
    /// Read commands the device accepted for the read, at the end of the run.
    accepted: usize,
    /// Every payload byte handed off, in order.
    bytes: Vec<u8>,
    payload: Vec<u8>,
}

/// Where a run places its lead grants.
#[derive(Clone, Copy, PartialEq, Eq)]
enum Lead {
    /// Right after `read`, with the first command held at the device.
    AtRead,
    /// After the first command handed off its first chunk.
    AfterHandOff,
}

fn granted(volume: &mut TestVolume<'_, '_>, op: ReadOp, accepted: impl Fn() -> usize) -> Granted {
    let answer = volume.grant_read(op).ok();
    let record = volume.reads.get(op.slot, op.generation);
    Granted {
        answer,
        kept: record.map(|record| record.granted),
        more: record.map(|record| record.more_to_read()),
        accepted: accepted(),
    }
}

/// Moves the chunk bytes of `out` to `bytes` and its `Done` statuses to `ended`. Every event is dropped, so each
/// chunk's response buffer returns to the pool.
fn collect(out: &mut Vec<ReadEvent<'_>>, bytes: &mut Vec<u8>, ended: &mut Vec<ReadStatus>) {
    for event in out.drain(..) {
        match event {
            ReadEvent::Chunk { chunk, .. } => bytes.extend_from_slice(chunk.bytes()),
            ReadEvent::Done { status, .. } => ended.push(status),
        }
    }
}

/// Reads a record of `chunks` body chunks on a volume holding `read_ahead` commands ahead, with `lead` grants
/// placed at `at`, then three grants with the newest command held.
fn run(read_ahead: u8, chunks: u32, lead: usize, at: Lead) -> Run {
    let storage = if read_ahead == 0 {
        storage(2)
    } else {
        storage_reading_ahead_by(2, read_ahead)
    };
    let arena = arena_with_reads(5, 2 * CHUNK);
    let (mut volume, control) = attach(&storage, &arena, TICK);
    let placed = record(0, 0, chunks * CHUNK, SESSION, 1);
    place(&storage, &control, &placed);
    let base = control.accepted(Operation::Read);
    let accepted = || control.accepted(Operation::Read) - base;
    let op = volume.read_raw(&placed.read, u64::MAX).expect("admitted");
    let first = last_submitted(&control);
    control.hold(first);
    let admitted = {
        let record = volume.reads.get(op.slot, op.generation);
        (
            record.map(|record| record.granted),
            record.map(|record| record.more_to_read()),
            accepted(),
        )
    };

    let mut out = Vec::with_capacity(16);
    let mut bytes = Vec::new();
    let mut ended = Vec::new();
    if at == Lead::AfterHandOff {
        control.release(first);
        for _ in 0..ROUNDS {
            if !bytes.is_empty() || !ended.is_empty() {
                break;
            }
            step(&mut volume, &control, 0, &mut out);
            collect(&mut out, &mut bytes, &mut ended);
        }
    }
    let before_lead = bytes.len();
    let lead: Vec<Granted> = (0..lead)
        .map(|_| granted(&mut volume, op, accepted))
        .collect();

    let newest = last_submitted(&control);
    if newest != first {
        control.hold(newest);
    }
    let held: Vec<Granted> = (0..3).map(|_| granted(&mut volume, op, accepted)).collect();

    control.release(newest);
    for _ in 0..4 * ROUNDS {
        if !ended.is_empty() {
            break;
        }
        step(&mut volume, &control, 0, &mut out);
        collect(&mut out, &mut bytes, &mut ended);
    }
    Run {
        admitted,
        before_lead,
        lead,
        held,
        ahead: volume.report().reads_ahead,
        ended,
        accepted: accepted(),
        bytes,
        payload: placed.payload.clone(),
    }
}

/// A one-command record, on a volume that does not read ahead and on one that reads three commands ahead: every
/// grant right after `read` is `Exhausted`, keeps no grant and submits no command, and the read completes with
/// its payload.
#[test]
fn a_one_command_read_answers_every_grant_exhausted_right_after_read() {
    let runs = [run(0, 1, 0, Lead::AtRead), run(3, 1, 0, Lead::AtRead)];
    for (run, volume) in runs.iter().zip(["not reading ahead", "reading ahead"]) {
        assert_eq!(
            run.admitted,
            (Some(false), Some(false), 1),
            "premise, {volume}: the read's one command reaches its end and it holds no grant"
        );
        assert_eq!(
            run.held,
            [exhausted(1); 3],
            "{volume}: a grant to a read whose submitted commands reach its end is Exhausted, however \
             often it is called, keeps no grant and submits no command"
        );
        assert_eq!(
            (run.ended.as_slice(), run.accepted, run.ahead),
            (&[ReadStatus::Complete][..], 1, 0),
            "{volume}: the read completes over its one command"
        );
        assert_eq!(
            run.bytes, run.payload,
            "{volume}: the read handed off its payload"
        );
    }
}

/// A two-command record on a volume that does not read ahead: the grant after the first hand-off submits the
/// last command and is `Added`; every grant after it is `Exhausted`, keeps no grant and submits no command.
#[test]
fn a_longer_read_answers_exhausted_once_a_grant_submitted_its_last_command() {
    let run = run(0, 3, 1, Lead::AfterHandOff);
    assert_eq!(
        run.admitted,
        (Some(false), Some(true), 1),
        "premise: after `read` the record has a command left to submit"
    );
    assert!(
        run.before_lead > 0 && run.before_lead < run.payload.len(),
        "premise: the first command handed off a proper prefix of the payload: {} of {} bytes",
        run.before_lead,
        run.payload.len()
    );
    assert_eq!(
        run.lead,
        [Granted {
            answer: Some(Grant::Added),
            kept: Some(false),
            more: Some(false),
            accepted: 2,
        }],
        "the grant after the hand-off submits the read's last command"
    );
    assert_eq!(
        run.held,
        [exhausted(2); 3],
        "with the last command submitted every grant is Exhausted, keeps no grant and submits no \
         command"
    );
    assert_eq!(
        (run.ended.as_slice(), run.accepted, run.ahead),
        (&[ReadStatus::Complete][..], 2, 0),
        "the read completes over its two commands"
    );
    assert_eq!(run.bytes, run.payload, "the read handed off its payload");
}

/// A three-command record on a volume that does not read ahead, granted with its first command
/// held. A command remains for the read to submit, so the first grant is `Added` and kept, every later one is
/// `Merged`, none is `Exhausted`, and the kept grants admit one command.
#[test]
fn a_read_with_a_command_still_to_submit_answers_added_and_then_merged() {
    let run = run(0, 5, 0, Lead::AtRead);
    assert_eq!(
        run.admitted,
        (Some(false), Some(true), 1),
        "premise: after `read` the record has commands left to submit and the read holds no grant"
    );
    let kept = |answer| Granted {
        answer: Some(answer),
        kept: Some(true),
        more: Some(true),
        accepted: 1,
    };
    assert_eq!(
        run.held,
        [kept(Grant::Added), kept(Grant::Merged), kept(Grant::Merged)],
        "a read with a command still to submit answers Added without a kept grant and Merged with one"
    );
    assert_eq!(
        (run.ended.as_slice(), run.accepted),
        (&[][..], 2),
        "the kept grants admitted one more command, and the read waits for the grant of its last one"
    );
    assert!(
        run.bytes.len() < run.payload.len() && run.payload.starts_with(&run.bytes),
        "the two commands handed off a proper prefix of the payload: {} of {} bytes",
        run.bytes.len(),
        run.payload.len()
    );
}
