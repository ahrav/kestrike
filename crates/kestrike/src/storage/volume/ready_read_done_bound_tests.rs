//! Every ready read delivers a Done within read_ops calls with room.
//!
//! A volume of n = read_ops read slots, n = 2 and n = 4, has a byte budget that verifies one read a call.
//! Every slot holds a short read whose bytes arrived, and each read that completes is reissued at once into
//! the slot it freed, so every slot stays live. `gap` calls whose output has one spare slot come before each
//! call whose output has exactly two, which serves one read: its `Chunk` and its `Done`. The runs with calls without room
//! take gap = 1 and gap = 2; the sibling runs the same steps with gap = 0, every call with room.
//!
//! Each run records what every call showed and asserts nothing about the cursor rule while it runs. The
//! tests then judge the record: after each call with room every slot delivered a `Done` within the last n
//! calls with room, counted from the first, and every call without room returned an empty report, pushed no
//! event and left the cursor where it was.
//!
//! The alternating calls follow `storage::volume::cursor_tests`, whose `blocked` and `roomy` are private.

use super::super::device::sim::SimControl;
use super::lifecycle_tests::dones;
use super::volume_tests::{
    Record, SESSION, TICK, TestVolume, arena_with, attach, place, record, storage,
};
use super::{ReadOp, ReadStatus, TickConfig, TickReport};

/// Spare output slots of a call without room.
const BLOCKED: usize = 1;

/// Spare output slots of a call with room: one read's `Chunk` and `Done` fill them.
const ROOMY: usize = 2;

/// Calls with room each run makes, in multiples of `read_ops`.
const LAPS: usize = 4;

/// What one call without room showed: its report, the events it pushed, and the cursor before and after.
type Narrow = (TickReport, usize, u32, u32);

/// What one call with room showed: its report, the outcomes it delivered and the events it pushed.
type Wide = (TickReport, Vec<(ReadOp, ReadStatus)>, usize);

/// One run's record: the slot count, the bytes one read folds, every call without room in order, and
/// every call with room in order.
struct Seen {
    n: usize,
    budget: usize,
    narrow: Vec<Narrow>,
    wide: Vec<Wide>,
}

/// One device step, then a call whose output has one spare slot.
fn blocked(volume: &mut TestVolume<'_, '_>, control: &SimControl) -> Narrow {
    control.tick(8);
    let mut narrow = Vec::with_capacity(BLOCKED);
    assert_eq!(narrow.capacity(), BLOCKED, "premise: one spare slot");
    let before = volume.cursor;
    let report = volume.poll_storage(0, &mut narrow);
    (report, narrow.len(), before, volume.cursor)
}

/// One device step, then a call whose output has exactly two spare slots.
fn roomy(volume: &mut TestVolume<'_, '_>, control: &SimControl) -> Wide {
    control.tick(8);
    let mut out = Vec::with_capacity(ROOMY);
    assert_eq!(out.capacity(), ROOMY, "premise: two spare slots");
    let report = volume.poll_storage(0, &mut out);
    let pushed = out.len();
    (report, dones(&mut out), pushed)
}

/// Header and payload bytes of `record`, which a tick folds to verify it.
fn folded(record: &Record) -> usize {
    record.layout.header_bytes() + record.layout.payload_len() as usize
}

/// Fills the `n` slots of a volume with short reads, then makes `LAPS * n` calls with room, each after
/// `gap` calls without room, reissuing every read a call with room completes into the slot it freed.
fn alternate(n: u32, gap: usize) -> Seen {
    let storage = storage(n);
    let arena = arena_with(2 * n, 1);
    let records: Vec<Record> = (0..u64::from(n))
        .map(|at| record(at * 10, 0, 100, SESSION, 61 + at))
        .collect();
    let budget = folded(&records[0]);
    for record in &records {
        assert_eq!(
            folded(record),
            budget,
            "premise: every read folds the budget"
        );
    }
    let tick = TickConfig {
        validate_bytes: budget,
        ..TICK
    };
    let (mut volume, control) = attach(&storage, &arena, tick);
    for (at, record) in records.iter().enumerate() {
        place(&storage, &control, record);
        let op = volume
            .read_raw(&record.read, u64::MAX)
            .expect("premise: the read is admitted");
        assert_eq!(
            op.slot as usize, at,
            "premise: the reads fill the slots in order"
        );
    }
    let n = volume.reads.len() as usize;
    assert_eq!(n, records.len(), "premise: the volume has read_ops slots");
    let mut seen = Seen {
        n,
        budget,
        narrow: Vec::new(),
        wide: Vec::new(),
    };
    for _ in 0..LAPS * n {
        for _ in 0..gap {
            seen.narrow.push(blocked(&mut volume, &control));
        }
        let wide = roomy(&mut volume, &control);
        for &(op, status) in &wide.1 {
            if status == ReadStatus::Complete {
                let again = volume
                    .read_raw(&records[op.slot as usize].read, u64::MAX)
                    .expect("premise: the reissue is admitted");
                assert_eq!(
                    again.slot, op.slot,
                    "premise: the reissue takes the freed slot"
                );
            }
        }
        seen.wide.push(wide);
    }
    seen
}

/// Premise: each call with room served exactly one read, which completed and took the whole byte budget.
fn each_call_with_room_served_one_read(seen: &Seen) {
    for (at, (report, ended, pushed)) in seen.wide.iter().enumerate() {
        let call = at + 1;
        assert!(
            matches!(ended[..], [(_, ReadStatus::Complete)]),
            "premise: call {call} with room completed one read, not {ended:?}"
        );
        assert_eq!(
            *pushed, ROOMY,
            "premise: call {call} pushed the read's Chunk and Done"
        );
        assert_eq!(
            report.validated_bytes, seen.budget,
            "premise: the read call {call} served took the whole budget"
        );
    }
}

/// after each call with room, every slot delivered a `Done` within the last `n` calls with room.
fn every_slot_is_served_within_read_ops_calls_with_room(seen: &Seen) {
    let n = seen.n;
    // The call with room that last delivered each slot's `Done`; zero before the first.
    let mut last = vec![0; n];
    for (at, (_, ended, _)) in seen.wide.iter().enumerate() {
        let call = at + 1;
        for (op, _) in ended {
            last[op.slot as usize] = call;
        }
        for (slot, &at) in last.iter().enumerate() {
            assert!(
                call - at < n,
                "slot {slot} starved: no Done in the {n} calls with room through call {call}"
            );
        }
    }
}

/// Every call without room returned an empty report, pushed no event and left the cursor where it was.
fn no_call_without_room_did_anything(seen: &Seen) {
    for (at, &(report, pushed, before, after)) in seen.narrow.iter().enumerate() {
        assert_eq!(
            (report, pushed, after),
            (TickReport::default(), 0, before),
            "call {at} without room reported, pushed an event or moved the cursor from {before}"
        );
    }
}

/// Runs `gap` calls without room before each call with room on volumes of two and of four slots, and judges each record.
fn judged(gap: usize) {
    for n in [2, 4] {
        let seen = alternate(n, gap);
        assert_eq!(
            seen.wide.len(),
            LAPS * seen.n,
            "premise: {LAPS} laps of calls with room"
        );
        assert_eq!(
            seen.narrow.len(),
            gap * LAPS * seen.n,
            "premise: {gap} calls without room before each"
        );
        each_call_with_room_served_one_read(&seen);
        every_slot_is_served_within_read_ops_calls_with_room(&seen);
        no_call_without_room_did_anything(&seen);
    }
}

#[test]
fn with_room_on_every_call_each_read_delivers_a_done_within_read_ops_calls() {
    judged(0);
}

#[test]
fn one_call_without_room_before_each_call_with_room_starves_no_ready_read() {
    judged(1);
}

#[test]
fn two_calls_without_room_before_each_call_with_room_starve_no_ready_read() {
    judged(2);
}
