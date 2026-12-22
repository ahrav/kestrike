//! Calls with room on a closed volume that have nothing to do leave the tick cursor.
//!
//! `tick-cursor-moves-only-on-a-call-that-serves`: "a call with room and nothing to do leaves the
//! cursor". The tree's `cursor_tests::the_cursor_moves_only_on_a_call_that_serves` takes a live read
//! whose command is held at the device as nothing to do, and `read_share_tests` find the waiting set empty after
//! a close.
//!
//! Here a read's command is held at the device and a grant asked for a command ahead that found no room, so
//! the read sits in the waiting set. `Volume::close` follows. A closed volume submits nothing, so every later
//! call has nothing to do until the held command returns.

use crate::storage::volume::TickReport;
use crate::storage::volume::volume_tests::{
    CHUNK, SESSION, TICK, arena_with_reads, attach, last_submitted, place, queue_full, record,
    storage_reading_ahead,
};

/// Why the granted command ahead found no room before the close.
#[derive(Clone, Copy)]
enum Kept {
    /// No grant: the read holds its one command and nothing else.
    None,
    /// The device queue refused the command ahead as full.
    QueueFull,
    /// The arena's one response buffer is with the held command.
    NoBuffer,
}

/// What four polls with room observe on a closed volume whose one live read has its command held at the
/// device.
struct Idle {
    /// Whether the read sat in the waiting set when the grant returned, and after the close.
    waiting: (bool, bool),
    reports: Vec<TickReport>,
    cursors: Vec<u32>,
    events: usize,
    /// Commands at the device after the calls, and submits the calls made.
    commands: (u32, usize),
}

#[unit_fixture]
fn held_read_after_close(kept: Kept) -> Idle {
    let storage = storage_reading_ahead(2);
    let buffers = if matches!(kept, Kept::NoBuffer) { 1 } else { 2 };
    let arena = arena_with_reads(buffers, 2 * CHUNK);
    let (mut volume, control) = attach(&storage, &arena, TICK);
    let placed = record(0, 0, 5 * CHUNK, SESSION, 1);
    place(&storage, &control, &placed);
    let op = volume.read_raw(&placed.read, u64::MAX).expect("admitted");
    let held = last_submitted(&control);
    control.hold(held);
    match kept {
        Kept::None => {}
        Kept::QueueFull => {
            control.refuse_next(queue_full());
            volume.grant_read(op).expect("live");
        }
        Kept::NoBuffer => {
            volume.grant_read(op).expect("live");
        }
    }
    let granted = volume.waiting.any();
    let before = control.accepted(crate::storage::device::Operation::Read);
    let _ = volume.close();
    let closed = volume.waiting.any();
    let mut out = Vec::with_capacity(16);
    let (mut reports, mut cursors) = (Vec::new(), Vec::new());
    for _ in 0..4 {
        control.tick(8);
        reports.push(volume.poll_storage(0, &mut out));
        cursors.push(volume.cursor);
    }
    let events = out.len();
    let commands = (
        volume.table_report().pending,
        control.accepted(crate::storage::device::Operation::Read) - before,
    );
    drop(out);
    drop(volume);
    Idle {
        waiting: (granted, closed),
        reports,
        cursors,
        events,
        commands,
    }
}

#[unit_fixture]
/// The premises each scene shares: the held command is still the only one at the device, the four calls
/// submitted nothing, pushed no event and each returned the empty report.
fn nothing_was_done(idle: &Idle) -> bool {
    idle.commands == (1, 0) && idle.events == 0 && idle.reports == [TickReport::default(); 4]
}

/// The sibling without the fault: a closed volume over a held read with no kept grant leaves the cursor.
#[test]
fn calls_with_room_on_a_closed_volume_over_a_held_read_leave_the_cursor() {
    let idle = held_read_after_close(Kept::None);
    assert_eq!(idle.waiting, (false, false), "premise: no kept grant");
    assert!(nothing_was_done(&idle), "premise: nothing to do");
    assert_eq!(
        idle.cursors, [0; 4],
        "a call with room and nothing to do leaves the cursor"
    );
}

/// The kept grant's command ahead was refused by a full device queue before the close.
#[test]
fn calls_with_room_on_a_closed_volume_leave_the_cursor_when_a_command_ahead_met_a_full_queue() {
    let idle = held_read_after_close(Kept::QueueFull);
    assert!(idle.waiting.0, "premise: the kept grant waits for room");
    assert!(nothing_was_done(&idle), "premise: nothing to do");
    assert_eq!(
        idle.cursors, [0; 4],
        "a call with room and nothing to do leaves the cursor; in the waiting set after the close: {}",
        idle.waiting.1
    );
    assert!(!idle.waiting.1, "after a close the waiting set is empty");
}

/// No fault at all: the kept grant's command ahead found the response pool empty before the close.
#[test]
fn calls_with_room_on_a_closed_volume_leave_the_cursor_when_a_command_ahead_met_an_empty_pool() {
    let idle = held_read_after_close(Kept::NoBuffer);
    assert!(idle.waiting.0, "premise: the kept grant waits for room");
    assert!(nothing_was_done(&idle), "premise: nothing to do");
    assert_eq!(
        idle.cursors, [0; 4],
        "a call with room and nothing to do leaves the cursor; in the waiting set after the close: {}",
        idle.waiting.1
    );
    assert!(!idle.waiting.1, "after a close the waiting set is empty");
}
