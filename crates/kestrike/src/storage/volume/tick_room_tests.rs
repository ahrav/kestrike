//! Calls of the volume's tick with and without room for output.
//!
//! The contract: "a call with fewer than two spare output slots pushes no event, applies no terminal and
//! leaves the cursor; a call with room and nothing to do leaves the cursor". The scenarios drive
//! `Volume::poll_storage` over the simulated device and read the volume's own state: `Volume::cursor`, the
//! table's pending terminals and the events each call pushed.
//!
//! - Alternating room: two short reads on a two-slot volume whose byte budget verifies one read per call, each
//!   reissued on the slot it frees. A call with one spare output slot precedes every call with two. From the
//!   second round on, the call without room runs while a read's arrived bytes wait for the byte budget, which is
//!   work a call with room would serve. Each such call must push nothing, report nothing, leave the terminals
//!   with the table and leave the cursor; each call with room then serves the slot at the cursor and advances it
//!   by one, so each slot delivers a `Done` within `read_ops` calls with room.
//! - The same history with a device step alone where the call without room stood: the sibling, which passes
//!   whatever a call without room does.
//! - The proven stop: a read whose command the device holds, a close that resets the device, and calls without
//!   room once the stop is proven with the read still live. Each must leave the cursor; the next call with room
//!   ends the read `Quiesced` and advances the cursor by one.
//! - Nothing to do: calls with room while the only live read's command is held at the device, and after the
//!   last read ended, return an empty report and leave the cursor.
//!
//! Each history turns what it saw into plain values and lets its fixtures go before a test asserts. A history that unwinds inside the cache
//! leaks its fixtures and reports the panic as its verdict.

use std::panic::{AssertUnwindSafe, catch_unwind};

use super::super::device::sim::{QuiesceMode, SimControl};
use super::lifecycle_tests::dones;
use super::volume_tests::{
    CHUNK, Record, SESSION, TICK, TestVolume, arena_with, attach, last_submitted, place, record,
    storage,
};
use super::{ReadOp, ReadStatus, TickConfig, TickReport};

/// Spare output slots of a call without room.
const NARROW: usize = 1;

/// Spare output slots of a call with room: one read's `Chunk` and `Done` fill them.
const ROOMY: usize = 2;

/// Rounds of the alternating history, in multiples of `read_ops`.
const LAPS: usize = 4;

/// What one call without room showed.
#[derive(Debug, Clone, Copy)]
struct Narrow {
    /// Whether the ready set held a read when the call began: work a call with room would serve.
    ready: bool,
    /// Live reads when the call began.
    live: u32,
    /// Whether the stop was proven when the call returned.
    quiesced: bool,
    /// Whether the call returned the empty report.
    quiet: bool,
    /// Events the call pushed.
    pushed: usize,
    /// `Volume::cursor` before and after the call.
    cursor: (u32, u32),
    /// The table's pending terminals before and after the call.
    pending: (u64, u64),
}

/// What one call with room showed.
#[derive(Debug, Clone)]
struct Roomy {
    report: TickReport,
    /// Events the call pushed.
    pushed: usize,
    /// The reads the call ended, in the order it delivered them.
    ended: Vec<(ReadOp, ReadStatus)>,
    /// `Volume::cursor` before and after the call.
    cursor: (u32, u32),
    /// Live reads when the call began, and whether the stop was proven when it returned.
    live: u32,
    quiesced: bool,
}

/// One device step, then a call whose output has one spare slot.
fn narrow(volume: &mut TestVolume<'_, '_>, control: &SimControl, now: u64) -> Narrow {
    control.tick(8);
    let ready = volume.ready.any();
    let live = volume.reads.live();
    let cursor = volume.cursor;
    let pending = volume.table_report().pending as u64;
    let mut out = Vec::with_capacity(NARROW);
    let report = volume.poll_storage(now, &mut out);
    let pushed = out.len();
    out.clear();
    Narrow {
        ready,
        live,
        quiesced: volume.quiesced,
        quiet: report == TickReport::default(),
        pushed,
        cursor: (cursor, volume.cursor),
        pending: (pending, volume.table_report().pending as u64),
    }
}

/// A call whose output has `room` spare slots, after one device step when `step` says so.
fn roomy(
    volume: &mut TestVolume<'_, '_>,
    control: &SimControl,
    now: u64,
    room: usize,
    step: bool,
) -> Roomy {
    if step {
        control.tick(8);
    }
    let live = volume.reads.live();
    let cursor = volume.cursor;
    let mut out = Vec::with_capacity(room);
    let report = volume.poll_storage(now, &mut out);
    let pushed = out.len();
    let ended = dones(&mut out);
    Roomy {
        report,
        pushed,
        ended,
        cursor: (cursor, volume.cursor),
        live,
        quiesced: volume.quiesced,
    }
}

/// The text of a panic a history caught.
fn text_of(panic: Box<dyn std::any::Any + Send>) -> String {
    panic
        .downcast_ref::<String>()
        .cloned()
        .or_else(|| panic.downcast_ref::<&str>().map(|text| text.to_string()))
        .unwrap_or_default()
}

#[unit_fixture]
/// Header and payload bytes of `record`, which a tick folds to verify it.
fn folded(record: &Record) -> usize {
    record.layout.header_bytes() + record.layout.payload_len() as usize
}

/// The alternating history's record.
#[derive(Debug)]
struct Alternation {
    /// `read_ops`: the slots the cursor walks.
    slots: u32,
    /// The byte budget of one call: one read's header and payload.
    budget: usize,
    /// Each round's call without room, when the history makes it, and its call with room.
    rounds: Vec<(Option<Narrow>, Roomy)>,
}

#[unit_fixture]
/// Two short reads in slots 0 and 1, each reissued on the slot it frees, under a byte budget of one read per
/// call. Each round is a device step and, with `narrow_calls`, a call with one spare output slot, then a device
/// step and a call with two. `Err` names a premise that failed to form or a panic inside the cache.
fn alternation(narrow_calls: bool) -> Result<Alternation, String> {
    const NOW: u64 = 10;
    let storage = storage(2);
    let arena = arena_with(4, 1);
    let records = [
        record(0, 0, 100, SESSION, 61),
        record(2, 0, 100, SESSION, 62),
    ];
    let budget = folded(&records[0]);
    let tick = TickConfig {
        validate_bytes: budget,
        ..TICK
    };
    let (mut volume, control) = attach(&storage, &arena, tick);
    let outcome = catch_unwind(AssertUnwindSafe(|| {
        if budget != folded(&records[1]) {
            return Err("premise: the two records fold different byte counts".to_string());
        }
        for (at, record) in records.iter().enumerate() {
            place(&storage, &control, record);
            let op = volume.read_raw(&record.read, u64::MAX).map_err(|refusal| {
                format!("premise: read {at} was refused admission: {refusal:?}")
            })?;
            if op.slot as usize != at {
                return Err(format!("premise: read {at} took slot {}", op.slot));
            }
        }
        let slots = volume.reads.len();
        let mut rounds = Vec::new();
        for round in 0..LAPS * slots as usize {
            let before = if narrow_calls {
                Some(narrow(&mut volume, &control, NOW))
            } else {
                control.tick(8);
                None
            };
            let served = roomy(&mut volume, &control, NOW, ROOMY, true);
            for (op, status) in &served.ended {
                if *status != ReadStatus::Complete {
                    continue;
                }
                let again = volume
                    .read_raw(&records[op.slot as usize].read, u64::MAX)
                    .map_err(|refusal| {
                        format!("premise: round {round}: the reissue was refused: {refusal:?}")
                    })?;
                if again.slot != op.slot {
                    return Err(format!(
                        "premise: round {round}: the reissue took slot {} and not the freed slot {}",
                        again.slot, op.slot
                    ));
                }
            }
            rounds.push((before, served));
        }
        Ok(Alternation {
            slots,
            budget,
            rounds,
        })
    }));
    match outcome {
        Ok(Ok(seen)) => {
            drop(volume);
            drop(arena);
            drop(storage);
            Ok(seen)
        }
        failed => {
            // The history stopped mid-read: its fixtures hold commands and buffers, and their destructors
            // would object while this verdict is still undecided.
            std::mem::forget(volume);
            std::mem::forget(arena);
            std::mem::forget(storage);
            Err(match failed {
                Ok(Err(failure)) => failure,
                Err(panic) => format!("the history panicked inside the cache: {}", text_of(panic)),
                Ok(Ok(_)) => unreachable!("the arm above took the completed history"),
            })
        }
    }
}

#[unit_fixture]
/// The calls with room of an alternating history: each ends exactly one read `Complete` with its `Chunk` and
/// `Done` and the whole byte budget, serves the slot at the cursor and advances the cursor by one, so each slot
/// delivers a `Done` within `read_ops` calls with room.
fn check_served(seen: &Alternation) {
    let n = seen.slots as usize;
    // The call with room, counted from one, that last delivered each slot's `Done`; zero before the first.
    let mut last = vec![0; n];
    for (index, (_, served)) in seen.rounds.iter().enumerate() {
        let call = index + 1;
        let [(op, status)] = served.ended[..] else {
            panic!(
                "call {call} with room ended {:?}, not one read",
                served.ended
            );
        };
        assert_eq!(status, ReadStatus::Complete, "call {call} with room");
        assert_eq!(
            served.pushed, ROOMY,
            "call {call} with room: the read's Chunk and Done"
        );
        assert_eq!(
            served.report.validated_bytes, seen.budget,
            "call {call} with room: the served read took the whole budget"
        );
        assert_eq!(
            served.cursor.1,
            (served.cursor.0 + 1) % seen.slots,
            "call {call} with room: a call that serves advances the cursor by one"
        );
        assert_eq!(
            op.slot, served.cursor.0,
            "call {call} with room serves the slot at the cursor"
        );
        last[op.slot as usize] = call;
        for (slot, &at) in last.iter().enumerate() {
            assert!(
                call - at < n,
                "slot {slot} starved: no Done in the {n} calls with room through call {call}"
            );
        }
    }
}

/// The first clause, with arrived bytes waiting for the byte budget: every call with one spare output slot
/// pushes no event, returns the empty report, leaves the table's pending terminals with the table and leaves
/// `Volume::cursor`; so the calls with room serve slots 0, 1, 0, 1, ... and no slot starves.
#[test]
fn a_call_without_room_over_a_ready_read_pushes_nothing_applies_no_terminal_and_leaves_the_cursor()
{
    let seen = match alternation(true) {
        Ok(seen) => seen,
        Err(failure) => panic!("{failure}"),
    };
    assert_eq!(seen.slots, 2, "premise: the volume has two read slots");
    assert_eq!(seen.rounds.len(), LAPS * 2, "premise: every round ran");
    for (round, (narrow, _)) in seen.rounds.iter().enumerate() {
        let narrow = narrow.expect("premise: the history makes a call without room each round");
        assert_eq!(
            narrow.live, 2,
            "premise: round {round}: both reads are live at the call without room"
        );
        assert!(
            narrow.pending.0 > 0,
            "premise: round {round}: a terminal waits in the table at the call without room"
        );
        // The first round's reads still await their terminals; from the second round on, the read the last
        // call with room had no byte budget for is ready, which is work a call with room would serve.
        assert_eq!(
            narrow.ready,
            round > 0,
            "premise: round {round}: a ready read is held across the call without room from the second round on"
        );
    }
    for (round, (narrow, _)) in seen.rounds.iter().enumerate() {
        let narrow = narrow.expect("checked above");
        assert_eq!(
            narrow.pushed, 0,
            "round {round}: a call without room pushes no event"
        );
        assert!(
            narrow.quiet,
            "round {round}: a call without room reports nothing"
        );
        assert_eq!(
            narrow.pending.1, narrow.pending.0,
            "round {round}: a call without room leaves the terminals with the table"
        );
        assert_eq!(
            narrow.cursor.1, narrow.cursor.0,
            "round {round}: a call without room leaves the cursor"
        );
    }
    check_served(&seen);
}

/// The sibling: the same reads, device steps and calls with room, with no call without room between them. The
/// calls with room serve slots 0, 1, 0, 1, ... within the same bound.
#[test]
fn the_same_history_with_no_call_without_room_serves_each_slot_within_read_ops_calls() {
    let seen = match alternation(false) {
        Ok(seen) => seen,
        Err(failure) => panic!("{failure}"),
    };
    assert_eq!(seen.slots, 2, "premise: the volume has two read slots");
    assert_eq!(seen.rounds.len(), LAPS * 2, "premise: every round ran");
    assert!(
        seen.rounds.iter().all(|(narrow, _)| narrow.is_none()),
        "premise: the sibling makes no call without room"
    );
    check_served(&seen);
}

/// The stop history's record.
#[derive(Debug)]
struct Stop {
    slots: u32,
    op: ReadOp,
    /// Calls with room while the read's command is held at the device, before the close.
    idle: Vec<Roomy>,
    /// After each `close`: the calls without room, then the round's call with room.
    rounds: Vec<(Vec<Narrow>, Roomy)>,
    /// Calls with room after the read ended.
    after: Vec<Roomy>,
}

/// One read in slot 0 whose command the device holds, calls with room that find nothing to do, then a close
/// over a device that resets. Each round closes, makes a call without room, makes two more once the stop is
/// proven with the read live, and then a call with room. `Err` names a premise that failed to form or a panic
/// inside the cache.
fn stop() -> Result<Stop, String> {
    let storage = storage(2);
    let arena = arena_with(4, 1);
    let (mut volume, control) = attach(&storage, &arena, TICK);
    let outcome = catch_unwind(AssertUnwindSafe(|| {
        let placed = record(0, 0, CHUNK, SESSION, 90);
        place(&storage, &control, &placed);
        let op = volume
            .read_raw(&placed.read, u64::MAX)
            .map_err(|refusal| format!("premise: the read was refused admission: {refusal:?}"))?;
        control.hold(last_submitted(&control));
        let idle = (0..4)
            .map(|_| roomy(&mut volume, &control, 0, 8, true))
            .collect();
        control.set_quiesce(QuiesceMode::Reset);
        let mut rounds = Vec::new();
        let mut ended = false;
        for _ in 0..4 {
            volume.close();
            let mut narrows = vec![narrow(&mut volume, &control, 0)];
            if volume.quiesced && !ended {
                narrows.push(narrow(&mut volume, &control, 0));
                narrows.push(narrow(&mut volume, &control, 0));
            }
            let served = roomy(&mut volume, &control, 0, 8, false);
            ended |= !served.ended.is_empty();
            rounds.push((narrows, served));
        }
        let after = (0..2)
            .map(|_| roomy(&mut volume, &control, 0, 8, false))
            .collect();
        Ok(Stop {
            slots: volume.reads.len(),
            op,
            idle,
            rounds,
            after,
        })
    }));
    match outcome {
        Ok(Ok(seen)) => {
            drop(volume);
            drop(arena);
            drop(storage);
            Ok(seen)
        }
        failed => {
            // As in `alternation`: the fixtures may hold a command and a buffer.
            std::mem::forget(volume);
            std::mem::forget(arena);
            std::mem::forget(storage);
            Err(match failed {
                Ok(Err(failure)) => failure,
                Err(panic) => format!("the history panicked inside the cache: {}", text_of(panic)),
                Ok(Ok(_)) => unreachable!("the arm above took the completed history"),
            })
        }
    }
}

/// The first clause, after the proven stop: a call with one spare output slot made once the stop is proven,
/// with the read still live, pushes no event and leaves the cursor, as every call without room of the history
/// does; the next call with room ends the read `Quiesced` and advances the cursor by one.
#[test]
fn a_call_without_room_after_the_proven_stop_leaves_the_cursor_and_the_live_read() {
    let seen = match stop() {
        Ok(seen) => seen,
        Err(failure) => panic!("{failure}"),
    };
    let narrows: Vec<Narrow> = seen
        .rounds
        .iter()
        .flat_map(|(narrows, _)| narrows.iter().copied())
        .collect();
    let stopped_live = narrows
        .iter()
        .filter(|narrow| narrow.quiesced && narrow.live == 1)
        .count();
    assert!(
        stopped_live >= 3,
        "premise: three calls without room ran with the stop proven and the read live, saw {narrows:?}"
    );
    let ended: Vec<(ReadOp, ReadStatus)> = seen
        .rounds
        .iter()
        .flat_map(|(_, served)| served.ended.iter().copied())
        .collect();
    assert_eq!(
        ended,
        [(seen.op, ReadStatus::Quiesced)],
        "premise: the close ends the held read Quiesced, once"
    );
    for (at, narrow) in narrows.iter().enumerate() {
        assert_eq!(narrow.pushed, 0, "call {at} without room pushes no event");
        assert!(narrow.quiet, "call {at} without room reports nothing");
        assert_eq!(
            narrow.cursor.1, narrow.cursor.0,
            "call {at} without room leaves the cursor: {narrow:?}"
        );
    }
    for (round, (_, served)) in seen.rounds.iter().enumerate() {
        if served.ended.is_empty() {
            continue;
        }
        assert!(
            served.quiesced,
            "round {round}: the delivering call follows the proven stop"
        );
        assert_eq!(
            served.cursor.1,
            (served.cursor.0 + 1) % seen.slots,
            "round {round}: the call that ends the read advances the cursor by one"
        );
    }
}

/// The second clause: a call with room while the only live read's command is held at the device returns the
/// empty report, pushes nothing and leaves the cursor, and so does a call with room after the stop, once no
/// read is live.
#[test]
fn a_call_with_room_and_nothing_to_do_leaves_the_cursor() {
    let seen = match stop() {
        Ok(seen) => seen,
        Err(failure) => panic!("{failure}"),
    };
    assert_eq!(
        seen.idle.len(),
        4,
        "premise: four calls ran over the held read"
    );
    for (call, idle) in seen.idle.iter().enumerate() {
        assert_eq!(idle.live, 1, "premise: call {call}: the held read is live");
        assert_eq!(
            idle.report,
            TickReport::default(),
            "call {call} over the held read has nothing to do"
        );
        assert_eq!(
            idle.pushed, 0,
            "call {call} over the held read pushes nothing"
        );
        assert_eq!(
            idle.cursor,
            (0, 0),
            "call {call} over the held read leaves the cursor"
        );
    }
    assert_eq!(
        seen.after.len(),
        2,
        "premise: two calls ran after the read ended"
    );
    for (call, after) in seen.after.iter().enumerate() {
        assert_eq!(
            after.live, 0,
            "premise: call {call} after the stop: no read is live"
        );
        assert_eq!(
            after.report,
            TickReport::default(),
            "call {call} after the stop has nothing to do"
        );
        assert_eq!(after.pushed, 0, "call {call} after the stop pushes nothing");
        assert_eq!(
            after.cursor.1, after.cursor.0,
            "call {call} after the stop, with no live read, leaves the cursor"
        );
    }
}
