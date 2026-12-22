//! The first tick with output room whose `now` is at or past `deadline` ends the read
//! `Done { TimedOut }`, also when its command's terminal arrives in that tick; the record, buffer and right stay
//! held until its commands' terminals.
//!
//! The scenarios drive one read of one command through the owner's fixtures and decide every run into a value
//! before they assert. The terminal is a failed one, a device error status and again a short transfer, on an open
//! and on a lost volume, because a successful terminal at the deadline ends `TimedOut` through the tick's deadline
//! pass whatever `apply_read` decides. The tick that takes the terminal is the read's first tick, so it is the
//! first tick with output room at or past the deadline, and the failed terminal never applies in an earlier tick.

use std::panic::{AssertUnwindSafe, catch_unwind};

use super::lifecycle_tests::{dones, step};
use super::volume_tests::{
    CHUNK, SESSION, TICK, arena_with, attach, last_submitted, place, record, storage,
};
use super::{ReadEvent, ReadStatus};
use crate::storage::device::sim::{Fault, Unwind};
use crate::storage::device::{DeviceStatus, PoolKind};

/// The deadline of the read under test, in the tick clock's units.
const DEADLINE: u64 = 10;
/// Output slots of every tick: more than the two spare slots a tick needs to serve.
const ROOM: usize = 8;

/// The two failed terminals, each with the status its read ends with when no deadline has passed.
const FAILED: [(Fault, ReadStatus); 2] = [
    (
        Fault::Status(DeviceStatus::Kernel(-5)),
        ReadStatus::DeviceError,
    ),
    (Fault::Short { units: 1 }, ReadStatus::Short),
];

/// What one read of one failed command showed.
#[derive(Debug, PartialEq, Eq)]
struct Witness {
    /// Whether the read's own `Done`, and no other event, came out of the tick that took the terminal.
    own: bool,
    /// The statuses of the `Done`s of the tick that took the terminal.
    ended: Vec<ReadStatus>,
    /// Commands the volume quarantined, by its report after that tick.
    quarantines: u64,
    /// Reads the report counts as timed out after that tick.
    timed_out: u64,
    /// Live read records after that tick.
    live: u32,
    /// Response buffers the pool counts as quarantined or held by storage after that tick.
    buffers_held: u32,
    /// `Done`s of the ticks after it, through two ticks past the deadline.
    later: Vec<ReadStatus>,
}

#[unit_fixture]
/// Admits one read of one command with deadline `DEADLINE`, plants `fault` on the command, loses the volume
/// when `lose`, and runs the read's first tick at `now`: one device step, which posts the failed terminal, then
/// one tick with `ROOM` empty output slots. Ticks follow at every later instant through `DEADLINE + 2`.
///
/// Panics under the premise's name when the fixture did not form: the read was not admitted, the volume was
/// not lost as asked, or the first tick did not take exactly the one failed terminal.
fn failed_terminal(fault: Fault, lose: bool, now: u64) -> Witness {
    let storage = storage(2);
    let arena = arena_with(2, 2);
    let (mut volume, control) = attach(&storage, &arena, TICK);
    let placed = record(0, 0, CHUNK, SESSION, 37);
    place(&storage, &control, &placed);
    let op = volume
        .read_raw(&placed.read, DEADLINE)
        .expect("premise: the read is admitted");
    control.fault(last_submitted(&control), fault);
    let mut out: Vec<ReadEvent<'_>> = Vec::with_capacity(ROOM);
    if lose {
        control.unwind_next(Some(Unwind::Pick));
        let unwound = catch_unwind(AssertUnwindSafe(|| {
            let _ = volume.poll_storage(0, &mut out);
        }))
        .is_err();
        assert!(
            unwound && volume.is_lost(),
            "premise: a driver call that unwinds in the poll loses the volume"
        );
        assert!(
            out.is_empty(),
            "premise: the call that lost the volume delivered nothing"
        );
    }
    assert_eq!(
        volume.is_lost(),
        lose,
        "premise: the volume is lost only when asked"
    );
    let before = volume.report();
    assert_eq!(
        (before.reads_failed, before.reads_done, before.timed_out),
        (0, 0, 0),
        "premise: no terminal applied and nothing timed out before the read's first tick"
    );
    assert_eq!(
        volume.reads.live(),
        1,
        "premise: the read is live before its first tick"
    );
    assert!(
        out.is_empty() && out.capacity() >= 2,
        "premise: the first tick has output room"
    );

    step(&mut volume, &control, now, &mut out);
    let report = volume.report();
    assert_eq!(
        (report.reads_failed, report.reads_done),
        (1, 0),
        "premise: the tick at {now} took the command's failed terminal"
    );
    let events = out.len();
    let first = dones(&mut out);
    let pool = arena.report(PoolKind::ReadResponse);
    let mut witness = Witness {
        own: events == 1 && first.len() == 1 && first[0].0 == op,
        ended: first.iter().map(|&(_, status)| status).collect(),
        quarantines: report.quarantines,
        timed_out: report.timed_out,
        live: volume.reads.live(),
        buffers_held: pool.quarantined + pool.storage,
        later: Vec::new(),
    };
    for later in now + 1..=DEADLINE + 2 {
        step(&mut volume, &control, later, &mut out);
        witness
            .later
            .extend(dones(&mut out).into_iter().map(|(_, status)| status));
    }
    witness
}

#[unit_fixture]
/// The witness of a read that ended once with `status` in the tick that took its terminal: its record is free,
/// nothing is quarantined, no buffer stays with storage and no later tick delivers a second `Done`.
fn ended_once(status: ReadStatus) -> Witness {
    Witness {
        own: true,
        ended: vec![status],
        quarantines: 0,
        timed_out: u64::from(status == ReadStatus::TimedOut),
        live: 0,
        buffers_held: 0,
        later: Vec::new(),
    }
}

/// On an open volume: the failed terminal arrives in the first tick with output room at the deadline,
/// and again in a first tick past it, and the read ends with exactly one `Done { TimedOut }`.
#[test]
fn a_failed_terminal_in_the_tick_at_or_past_the_deadline_ends_the_read_timed_out() {
    for (fault, _) in FAILED {
        for now in [DEADLINE, DEADLINE + 2] {
            assert_eq!(
                failed_terminal(fault, false, now),
                ended_once(ReadStatus::TimedOut),
                "the first tick with output room at or past the deadline ends the read \
                 Done {{ TimedOut }}, also when its command's terminal arrives in that tick \
                 ({fault:?}, tick at {now}, deadline {DEADLINE})"
            );
        }
    }
}

/// On a lost volume: the failed terminal arrives in the first tick with output room at the deadline,
/// and the read ends `TimedOut`, not `Lost`.
#[test]
fn a_failed_terminal_on_a_lost_volume_in_the_tick_at_the_deadline_ends_the_read_timed_out() {
    for (fault, _) in FAILED {
        assert_eq!(
            failed_terminal(fault, true, DEADLINE),
            ended_once(ReadStatus::TimedOut),
            "on a lost volume the first tick with output room at or past the deadline ends \
             the read Done {{ TimedOut }}, not Lost, also when its command's terminal arrives in that \
             tick ({fault:?}, deadline {DEADLINE})"
        );
    }
}

/// The sibling: the same steps with the tick one instant before the deadline. The read ends with its
/// command's failure, on a lost volume with `Lost`, and the ticks at and past the deadline deliver nothing.
#[test]
fn a_failed_terminal_in_a_tick_before_the_deadline_ends_the_read_with_its_failure() {
    for (fault, status) in FAILED {
        assert_eq!(
            failed_terminal(fault, false, DEADLINE - 1),
            ended_once(status),
            "{fault:?} one instant before the deadline"
        );
        assert_eq!(
            failed_terminal(fault, true, DEADLINE - 1),
            ended_once(ReadStatus::Lost),
            "{fault:?} on a lost volume one instant before the deadline"
        );
    }
}

#[unit_fixture]
/// A read with nothing outstanding on a lost volume: its second command waits for a grant the test never gives,
/// so the read stands outside the ready and the waiting set while the caller holds the first command's chunk.
/// A granted read that waits in the waiting set for a response buffer is not among these scenarios.
/// Returns the `Done`s of the first tick after the loss, at `now`, and of the ticks after it through
/// `DEADLINE + 2`.
fn idle_read_on_a_lost_volume(now: u64) -> (Vec<ReadStatus>, Vec<ReadStatus>) {
    let storage = storage(2);
    let arena = arena_with(1, 2);
    let (mut volume, control) = attach(&storage, &arena, TICK);
    let placed = record(16, 0, 4 * CHUNK, SESSION, 38);
    place(&storage, &control, &placed);
    let op = volume
        .read_raw(&placed.read, DEADLINE)
        .expect("premise: the read is admitted");
    let mut out: Vec<ReadEvent<'_>> = Vec::with_capacity(ROOM);
    let mut held = Vec::new();
    for early in 0..4 {
        step(&mut volume, &control, early, &mut out);
        held.extend(out.drain(..).map(|event| match event {
            ReadEvent::Chunk { chunk, .. } => chunk,
            other => panic!("premise: only chunks before the deadline, got {other:?}"),
        }));
    }
    let report = volume.report();
    assert_eq!(
        (
            held.len(),
            report.reads_done,
            volume.read_commands - volume.read_free
        ),
        (1, 1, 0),
        "premise: the first command arrived, the caller holds its chunk and the read has no command outstanding"
    );
    control.unwind_next(Some(Unwind::Pick));
    let unwound = catch_unwind(AssertUnwindSafe(|| {
        let _ = volume.poll_storage(4, &mut out);
    }))
    .is_err();
    assert!(
        unwound && volume.is_lost() && out.is_empty(),
        "premise: a driver call that unwinds in the poll loses the volume and delivers nothing"
    );

    let _ = volume.poll_storage(now, &mut out);
    let first = dones(&mut out);
    assert!(
        first.iter().all(|&(ended, _)| ended == op),
        "premise: every Done names the read"
    );
    let mut later = Vec::new();
    for at in now + 1..=DEADLINE + 2 {
        let _ = volume.poll_storage(at, &mut out);
        later.extend(dones(&mut out).into_iter().map(|(_, status)| status));
    }
    drop(held);
    (first.into_iter().map(|(_, status)| status).collect(), later)
}

/// On a lost volume, for a read with nothing outstanding: the first tick with output room after the
/// loss is at the deadline and ends the read `TimedOut`, not `Lost`, once.
#[test]
fn an_idle_read_on_a_lost_volume_ends_timed_out_at_its_deadline() {
    assert_eq!(
        idle_read_on_a_lost_volume(DEADLINE),
        (vec![ReadStatus::TimedOut], Vec::new()),
        "the first tick with output room at or past the deadline ends the read Done {{ TimedOut }}"
    );
}

/// The sibling: the same steps with the first tick after the loss one instant before the deadline end the read
/// `Lost`, once.
#[test]
fn an_idle_read_on_a_lost_volume_ends_lost_before_its_deadline() {
    assert_eq!(
        idle_read_on_a_lost_volume(DEADLINE - 1),
        (vec![ReadStatus::Lost], Vec::new())
    );
}
