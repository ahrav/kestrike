//! A `poll_storage` call whose output has fewer than two spare slots pushes no event, applies
//! no terminal and leaves the tick's cursor. Both tests hold four live reads on a four-slot
//! volume over the simulated device and put calls whose output has one spare slot between calls
//! whose output has two. The number of calls without room before each call with room comes from
//! `GAPS`, which includes none, one and several.
//!
//! - `ready_reads_end_in_slot_order_whatever_calls_without_room_fall_between` gives the reads
//!   no deadline. The first call with room applies the four terminals, so from then on every
//!   call without room runs with ready reads in the volume.
//!
//! - `expired_reads_end_in_slot_order_whatever_calls_without_room_fall_between` gives the reads
//!   a deadline the calls have reached, so every call, with room or without, is one that visits
//!   every live record.
//!
//! Each call without room must return the empty report, push nothing, leave the ready set and
//! the live count as they were and leave `volume.cursor`. Each call with room must end exactly
//! the read in the slot the cursor named before the call and advance the cursor by one. So the
//! four reads end in slot order within four calls with room.

use super::super::device::sim::SimControl;
use super::cursor_tests::{BLOCKED, ROOMY};
use super::lifecycle_tests::dones;
use super::volume_tests::{SESSION, TICK, TestVolume, arena_with, attach, place, record, storage};
use super::{ReadStatus, TickReport};

/// Reads of the volume, one in each slot.
const READS: u32 = 4;

/// Calls without room before each of the four calls with room, then after the last.
const GAPS: [usize; 5] = [1, 3, 0, 2, 3];

/// What a call without room must leave: the cursor, the ready reads and the live reads.
fn kept(volume: &TestVolume<'_, '_>) -> (u32, u32, u32) {
    (volume.cursor, volume.ready.members(), volume.reads.live())
}

#[unit_fixture]
/// One device step, then a call at `now` whose output has one spare slot.
/// The call must return the empty report, push nothing and leave the cursor, the ready set and the live count.
fn blocked(volume: &mut TestVolume<'_, '_>, control: &SimControl, now: u64, at: &str) {
    control.tick(8);
    let before = kept(volume);
    let mut narrow = Vec::with_capacity(BLOCKED);
    assert_eq!(narrow.capacity(), BLOCKED);
    let report = volume.poll_storage(now, &mut narrow);
    assert!(
        narrow.is_empty(),
        "{at}: a call without room pushes no event"
    );
    assert_eq!(
        report,
        TickReport::default(),
        "{at}: a call without room reports no terminal and no submit"
    );
    let after = kept(volume);
    assert_eq!(
        (after.1, after.2),
        (before.1, before.2),
        "{at}: a call without room applies no terminal, so the ready and the live reads stay"
    );
    assert_eq!(
        after.0, before.0,
        "{at}: a call without room leaves the cursor"
    );
}

#[unit_fixture]
/// Four reads with deadline `deadline`, polled at `now` with `GAPS` calls without room between the calls with room; every read must end `status`.
fn interleave(deadline: u64, now: u64, status: ReadStatus) {
    let storage = storage(READS);
    let arena = arena_with(READS, 1);
    let (mut volume, control) = attach(&storage, &arena, TICK);
    let mut ops = Vec::new();
    for at in 0..READS {
        let record = record(u64::from(at) * 10, 0, 100, SESSION, 80 + u64::from(at));
        place(&storage, &control, &record);
        let op = volume.read_raw(&record.read, deadline).expect("admitted");
        assert_eq!(op.slot, at, "premise: read {at} holds slot {at}");
        ops.push(op);
    }
    assert_eq!(volume.reads.len(), READS, "premise: one slot for each read");
    assert_eq!(volume.cursor, 0, "premise: a fresh volume's cursor");
    let mut ended = Vec::new();
    let mut applied = 0;
    for (call, &gap) in GAPS.iter().enumerate() {
        for nth in 0..gap {
            let at = format!("call {nth} without room after {call} calls with room");
            blocked(&mut volume, &control, now, &at);
        }
        if call == READS as usize {
            break;
        }
        let first = volume.cursor;
        assert_eq!(
            first as usize, call,
            "the cursor before call {call} with room"
        );
        control.tick(8);
        let mut out = Vec::with_capacity(ROOMY);
        assert_eq!(out.capacity(), ROOMY);
        let report = volume.poll_storage(now, &mut out);
        applied += report.terminals;
        let done = dones(&mut out);
        let [(op, got)] = done[..] else {
            panic!("call {call} with room ended {done:?}");
        };
        assert_eq!(
            (op, got),
            (ops[first as usize], status),
            "call {call} with room ends the read at the cursor"
        );
        assert_eq!(
            volume.cursor,
            (first + 1) % READS,
            "call {call} with room advances the cursor by one"
        );
        ended.push(op.slot);
    }
    assert_eq!(ended, [0, 1, 2, 3], "the reads end in slot order");
    assert_eq!(applied, READS, "only calls with room applied the terminals");
    assert_eq!(volume.reads.live(), 0, "every read ended");
    assert_eq!(volume.cursor, 0, "four calls with room wrap the cursor");
}

#[test]
fn ready_reads_end_in_slot_order_whatever_calls_without_room_fall_between() {
    interleave(u64::MAX, 0, ReadStatus::Complete);
}

#[test]
fn expired_reads_end_in_slot_order_whatever_calls_without_room_fall_between() {
    interleave(10, 10, ReadStatus::TimedOut);
}
