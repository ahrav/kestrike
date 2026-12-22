//! A read whose later command is refused Closed ends with exactly one Done, Quiesced, and no
//! chunk past the first command's; nothing follows the Done and the refused command never reaches the device.
//!
//! The first test reads a three-chunk body over two-chunk response buffers, so the read takes two commands. The
//! first command completes and its two chunks are delivered; the read then waits for a grant. The serving
//! window expires while the volume stays open, and the read is granted its next command: the serving
//! authority's admission refuses that command `Closed`. The tick after the grant must deliver one `Done` with
//! status `Quiesced` and no chunk, eight further ticks must deliver nothing, and the device's count of
//! accepted reads must be what it was before the grant.
//!
//! The twin runs the same steps without the expiry: the granted command reaches the device, the last chunk
//! is delivered and the read ends `Complete`.
//!
//! Each run decides its readings into values, closes the volume and lets the fixtures go, and asserts
//! afterwards.

use std::cell::Cell;
use std::rc::Rc;

use super::super::device::Operation;
use super::super::volume_fixture::step;
use super::authority_tests::Clock;
use super::volume_tests::{CHUNK, SESSION, TICK, arena, attach, place, record, storage};
use super::{Grant, ReadEvent, ReadOp, ReadStatus};
use crate::failover::serving::Event;

/// One delivered event: a chunk's length, or a `Done` with whether it names the read and its status.
#[derive(Debug, PartialEq)]
enum Seen {
    Chunk(usize),
    Done(bool, ReadStatus),
}

/// What one run read.
struct Run {
    /// A `Done` delivered before any grant, which no run expects.
    early: Option<ReadStatus>,
    /// The chunks delivered before the grant are the first command's and a later command remains.
    first: bool,
    /// Reads live before the grant.
    waiting: usize,
    /// The volume is open at the grant.
    open: bool,
    /// The grant's answer.
    granted: Option<Grant>,
    /// The events of the tick after the grant.
    tick: Vec<Seen>,
    /// The events of the eight ticks after it.
    later: Vec<Seen>,
    /// The chunks delivered after the grant are the rest of the body.
    rest: bool,
    /// Bytes of the body past the first command's chunks.
    remaining: usize,
    /// The device's accepted reads before the grant and at the end.
    accepted: (usize, usize),
    /// Reads live and table commands pending at the end.
    left: (usize, usize),
}

/// Maps the delivered events of `out`, appending each chunk's bytes to `bytes`.
fn seen(out: &mut Vec<ReadEvent<'_>>, op: ReadOp, bytes: &mut Vec<u8>) -> Vec<Seen> {
    out.drain(..)
        .map(|event| match event {
            ReadEvent::Chunk { chunk, .. } => {
                bytes.extend_from_slice(chunk.bytes());
                Seen::Chunk(chunk.bytes().len())
            }
            ReadEvent::Done { op: of, status, .. } => Seen::Done(of == op, status),
        })
        .collect()
}

/// Reads a three-chunk body until its first command's chunks are delivered, expires the serving window when
/// `expire`, grants the read its next command and runs nine ticks.
fn run(expire: bool) -> Run {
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
    let mut early = None;
    for _ in 0..16 {
        step(&mut volume, &control, &mut out);
        for event in seen(&mut out, op, &mut bytes) {
            if let Seen::Done(_, status) = event {
                early = Some(status);
            }
        }
        if early.is_some() || (!bytes.is_empty() && control.outstanding() == 0) {
            break;
        }
    }
    let end = record.layout.chunk(1).expect("in range").end as usize;
    let first = bytes == record.payload[..end] && end < record.payload.len();
    let before = control.accepted(Operation::Read);
    let waiting = volume.reads.live() as usize;

    if expire {
        volume.authority_event(Event::Expire { now: 0 });
    }
    let open = !volume.closed;
    let granted = volume.grant_read(op).ok();

    let mut out = Vec::with_capacity(8);
    let mut tail = Vec::new();
    control.tick(64);
    let _ = volume.poll_storage(0, &mut out);
    let tick = seen(&mut out, op, &mut tail);
    for _ in 0..8 {
        step(&mut volume, &control, &mut out);
    }
    let later = seen(&mut out, op, &mut tail);
    let rest = tail == record.payload[end..];
    let accepted = (before, control.accepted(Operation::Read));
    let left = (
        volume.reads.live() as usize,
        volume.table_report().pending as usize,
    );
    volume.close();
    drop(out);
    drop(volume);
    Run {
        early,
        first,
        waiting,
        open,
        granted,
        tick,
        later,
        rest,
        remaining: record.payload.len() - end,
        accepted,
        left,
    }
}

#[unit_fixture]
/// The premises of both runs: no `Done` before the grant, the first command's chunks delivered with a later
/// command remaining, one read waiting, the volume open, and the grant added.
fn premises(run: &Run) -> (Option<ReadStatus>, bool, usize, bool, Option<Grant>) {
    (run.early, run.first, run.waiting, run.open, run.granted)
}

/// A later command granted after the serving window expired, on a volume that stays open, is refused
/// `Closed`: the read ends with one `Done`, `Quiesced`, no further chunk, nothing after the `Done`, and no
/// read reaches the device.
#[test]
fn a_later_command_refused_closed_ends_the_read_with_one_quiesced_done() {
    let run = run(true);
    assert_eq!(
        premises(&run),
        (None, true, 1, true, Some(Grant::Added)),
        "premise: the first command's chunks are delivered and the read is granted on an open volume"
    );
    assert_eq!(
        (run.tick, run.later, run.accepted.1, run.left),
        (
            vec![Seen::Done(true, ReadStatus::Quiesced)],
            Vec::new(),
            run.accepted.0,
            (0, 0)
        ),
        "one Done, Quiesced, no chunk past the first command's, nothing after the Done, and the refused command never reaches the device"
    );
}

/// The twin: the same grant inside the serving window reaches the device, the last chunk is delivered and
/// the read ends `Complete`.
#[test]
fn the_same_grant_inside_the_window_reads_the_rest_and_ends_complete() {
    let run = run(false);
    assert_eq!(
        premises(&run),
        (None, true, 1, true, Some(Grant::Added)),
        "premise: the first command's chunks are delivered and the read is granted on an open volume"
    );
    let mut events = run.tick;
    events.extend(run.later);
    assert_eq!(
        (events, run.rest, run.accepted.1, run.left),
        (
            vec![
                Seen::Chunk(run.remaining),
                Seen::Done(true, ReadStatus::Complete)
            ],
            true,
            run.accepted.0 + 1,
            (0, 0)
        ),
        "the granted command reaches the device, the last chunk is delivered and the read ends Complete"
    );
}
