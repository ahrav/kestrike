//! A deadline or a cancel over an accepted command ends the read once, and the command's record and buffer
//! stay held until the device's own terminal.
//!
//! Every test attaches a volume over the simulated device with one read operation and a read-response
//! pool of four buffers, places one record of one chunk, starts a read of it and holds the read's one
//! command at the device. The counts come from `Volume::table_report` and from `BufferArena::report` of
//! the read-response pool.
//!
//! - `a_read_ended_by_its_deadline_keeps_its_record_and_buffer_until_the_terminal`: a tick at the read's
//!   deadline delivers one `Done { TimedOut }`.
//! - `a_read_ended_by_a_cancel_keeps_its_record_and_buffer_until_the_terminal`: `cancel_read` and the next
//!   tick deliver one `Done { Cancelled }`.
//!   In both, until the device releases the command, the table reports one abandoned command, the pool
//!   one quarantined buffer and three of its four buffers free, a further read is refused `OpsExhausted`,
//!   and later ticks deliver no event and change none of these. After the release the terminal delivers
//!   no event, all four buffers are free, nothing is quarantined or abandoned, and a new read is admitted
//!   and completes.
//! - `a_held_read_that_nothing_ends_completes_with_nothing_quarantined`: the same held command with no
//!   deadline reached and no cancel. Nothing is abandoned or quarantined while it is held, and after the
//!   release the read ends `Complete` with all four buffers free.

use super::super::device::PoolKind;
use super::super::device::sim::SimControl;
use super::lifecycle_tests::{dones, step};
use super::volume_tests::{
    CHUNK, SESSION, TICK, TestVolume, arena, attach, last_submitted, place, record, storage,
};
use super::{ReadEvent, ReadRefusal, ReadStatus};
use crate::storage::BufferArena;
use crate::storage::test_platform::TestPlatform;

/// What an assertion on the custody counts reports when it fails.
const CUSTODY_LOST: &str = "a read ended by its deadline or a cancel did not keep its \
     command's record and buffer until the device's own terminal";

/// The read's deadline in the deadline case, and the tick at which the cancelled read ends.
const DEADLINE: u64 = 10;
/// A deadline no tick of these tests reaches.
const NEVER: u64 = u64::MAX;
/// A time past `DEADLINE` at which later ticks run.
const LATE: u64 = 1 << 40;

/// How the read ends while its command is held.
#[derive(Clone, Copy)]
enum End {
    Deadline,
    Cancel,
}

#[unit_fixture]
/// (abandoned commands, quarantined buffers, free buffers, buffers) of the table and the pool.
fn custody(volume: &TestVolume<'_, '_>, arena: &BufferArena<TestPlatform>) -> (u32, u32, u32, u32) {
    let pool = arena.report(PoolKind::ReadResponse);
    (
        volume.table_report().abandoned,
        pool.quarantined,
        pool.free,
        pool.count,
    )
}

#[unit_fixture]
/// Steps until a `Done` arrives, at most eight times, and returns the `Done` events.
fn until_done<'a>(
    volume: &mut TestVolume<'_, 'a>,
    control: &SimControl,
    now: u64,
    out: &mut Vec<ReadEvent<'a>>,
) -> Vec<(super::ReadOp, ReadStatus)> {
    for _ in 0..8 {
        step(volume, control, now, out);
        let ended = dones(out);
        if !ended.is_empty() {
            return ended;
        }
    }
    Vec::new()
}

#[unit_fixture]
fn an_ended_read_keeps_custody_until_the_terminal(end: End) {
    let storage = storage(1);
    let arena = arena();
    let (mut volume, control) = attach(&storage, &arena, TICK);
    let record = record(0, 0, CHUNK, SESSION, 30);
    place(&storage, &control, &record);
    assert_eq!(
        custody(&volume, &arena),
        (0, 0, 4, 4),
        "premise: nothing is held before the read"
    );

    let (deadline, status) = match end {
        End::Deadline => (DEADLINE, ReadStatus::TimedOut),
        End::Cancel => (NEVER, ReadStatus::Cancelled),
    };
    let op = volume.read_raw(&record.read, deadline).expect("admitted");
    let token = last_submitted(&control);
    control.hold(token);
    let mut out = Vec::with_capacity(4);
    step(&mut volume, &control, DEADLINE - 1, &mut out);
    assert!(
        out.is_empty(),
        "premise: the held read waits before its deadline or cancel"
    );
    if let End::Cancel = end {
        volume.cancel_read(op).expect("live");
    }
    step(&mut volume, &control, DEADLINE, &mut out);
    assert_eq!(
        dones(&mut out),
        [(op, status)],
        "the read ends once, by its deadline or the cancel"
    );

    assert_eq!(
        custody(&volume, &arena),
        (1, 1, 3, 4),
        "{CUSTODY_LOST}: (abandoned, quarantined, free, buffers) while the command is held"
    );
    assert_eq!(
        volume.read_raw(&record.read, NEVER),
        Err(ReadRefusal::OpsExhausted),
        "{CUSTODY_LOST}: the record was free for another read"
    );
    for now in [DEADLINE + 1, LATE] {
        step(&mut volume, &control, now, &mut out);
    }
    assert!(out.is_empty(), "a tick delivered a second event");
    assert_eq!(
        custody(&volume, &arena),
        (1, 1, 3, 4),
        "{CUSTODY_LOST}: a tick with the command still held changed the counts"
    );

    control.release(token);
    for _ in 0..4 {
        step(&mut volume, &control, LATE, &mut out);
    }
    assert!(out.is_empty(), "the device's terminal delivered an event");
    assert_eq!(
        custody(&volume, &arena),
        (0, 0, 4, 4),
        "the terminal frees the buffer and the record"
    );
    let next = volume
        .read_raw(&record.read, NEVER)
        .expect("a new read is admitted after the terminal");
    assert_eq!(
        until_done(&mut volume, &control, LATE, &mut out),
        [(next, ReadStatus::Complete)]
    );
    let report = volume.report();
    assert_eq!(
        (report.timed_out, report.cancelled, report.quarantines),
        match end {
            End::Deadline => (1, 0, 1),
            End::Cancel => (0, 1, 1),
        }
    );
}

#[test]
fn a_read_ended_by_its_deadline_keeps_its_record_and_buffer_until_the_terminal() {
    an_ended_read_keeps_custody_until_the_terminal(End::Deadline);
}

#[test]
fn a_read_ended_by_a_cancel_keeps_its_record_and_buffer_until_the_terminal() {
    an_ended_read_keeps_custody_until_the_terminal(End::Cancel);
}

#[test]
fn a_held_read_that_nothing_ends_completes_with_nothing_quarantined() {
    let storage = storage(1);
    let arena = arena();
    let (mut volume, control) = attach(&storage, &arena, TICK);
    let record = record(0, 0, CHUNK, SESSION, 30);
    place(&storage, &control, &record);
    let op = volume.read_raw(&record.read, NEVER).expect("admitted");
    let token = last_submitted(&control);
    control.hold(token);
    let mut out = Vec::with_capacity(4);
    for now in [DEADLINE - 1, DEADLINE, DEADLINE + 1, LATE] {
        step(&mut volume, &control, now, &mut out);
    }
    assert!(out.is_empty(), "the held read waits");
    let (abandoned, quarantined, free, buffers) = custody(&volume, &arena);
    assert_eq!(
        (abandoned, quarantined, buffers),
        (0, 0, 4),
        "a live read's held command is neither abandoned nor quarantined"
    );
    assert_eq!(free, 3, "the held command keeps its one buffer");
    control.release(token);
    assert_eq!(
        until_done(&mut volume, &control, LATE, &mut out),
        [(op, ReadStatus::Complete)]
    );
    assert_eq!(custody(&volume, &arena), (0, 0, 4, 4));
    let report = volume.report();
    assert_eq!(
        (report.timed_out, report.cancelled, report.quarantines),
        (0, 0, 0)
    );
}
