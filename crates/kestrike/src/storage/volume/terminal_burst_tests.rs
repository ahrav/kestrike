//! One `poll_storage` call applies at most `terminal_burst` terminals. A volume is attached
//! over a table of depth eight with a chosen `terminal_burst`. Six reads of one-command records
//! are admitted, and one device step completes and posts all six commands before the volume is
//! polled, so six terminals wait at the device. The volume is then polled, with no further
//! device step and an output with room for every event, until every read has ended. Each call's
//! `TickReport::terminals` and the rise of the volume's `reads_done + reads_failed` in the call
//! are held against the configured burst; the commands the table still owns and the terminals
//! left in the scratch vector are recorded beside them.
//!
//! With a burst of three the first call applies exactly three terminals and the second the
//! other three. With a burst of six, which the six waiting terminals do not exceed, one call
//! applies all six, so the two calls of the first test are the burst's doing.
//!
//! Each test reads what its run did into a value, lets the volume, the device and the arena go,
//! and asserts afterwards.

use super::volume_tests::{
    CHUNK, DEPTH, Record, SESSION, arena_with, attach, place, record, storage,
};
use super::{ReadEvent, ReadStatus, TickConfig};
use crate::sim::round::{Act, Actor, round};

/// Reads of the history, each one command.
const READS: u32 = 6;
/// Calls the history makes at most; six reads need at most six calls at a burst of one.
const CALLS: usize = 16;
/// Spare output slots of every call: above two events for each read.
const ROOM: usize = 32;

/// What one `poll_storage` call did.
#[derive(Debug, Clone, Copy)]
struct Call {
    /// `TickReport::terminals` of the call.
    terminals: u32,
    /// The rise of `VolumeReport::reads_done + reads_failed` in the call.
    ended_commands: u64,
    /// Commands the table owned pending before and after the call.
    pending: (u32, u32),
    /// Terminals the call left in the volume's scratch vector.
    left_in_scratch: usize,
    /// Spare output slots the call was given.
    room: usize,
}

#[derive(Debug)]
struct Outcome {
    /// Commands the device held outstanding once every read was admitted.
    outstanding_admitted: usize,
    /// Before the first call: commands the device accepted and has not posted, and commands the
    /// table owns pending.
    before_first_call: (usize, u32),
    calls: Vec<Call>,
    /// Reads that ended `Complete`, and reads that ended any other way.
    complete: usize,
    other: usize,
    /// Reads the device accepted over the whole history.
    accepted: usize,
}

/// Six one-command reads on a volume attached with `terminal_burst`, all completed by one device
/// step, then polled without a device step until every read has ended or `CALLS` calls passed.
fn history(terminal_burst: u32) -> Outcome {
    let storage = storage(READS);
    let arena = arena_with(8, 4);
    let tick = TickConfig {
        submit_burst: 2,
        terminal_burst,
        validate_bytes: 1 << 20,
    };
    let (mut volume, control) = attach(&storage, &arena, tick);
    let records: Vec<Record> = (0..u64::from(READS))
        .map(|index| record(index * 16, 0, CHUNK, SESSION, 70 + index))
        .collect();
    let accepted_before = control.accepted(super::super::device::Operation::Read);
    for record in &records {
        place(&storage, &control, record);
        volume.read_raw(&record.read, u64::MAX).expect("admitted");
    }
    let outstanding_admitted = control.outstanding();

    // One device step completes and posts every command; the volume is not polled in it.
    {
        let mut tick = || control.tick(u32::from(DEPTH));
        round(&mut [Act::new(Actor::Disk(0), &mut tick)]);
    }
    let mut outcome = Outcome {
        outstanding_admitted,
        before_first_call: (control.pending(), volume.table_report().pending),
        calls: Vec::new(),
        complete: 0,
        other: 0,
        accepted: 0,
    };

    let mut out = Vec::with_capacity(ROOM);
    for _ in 0..CALLS {
        let ended_before = volume.report().reads_done + volume.report().reads_failed;
        let pending_before = volume.table_report().pending;
        let room = out.capacity() - out.len();
        let mut polled = None;
        {
            let mut poll = || polled = Some(volume.poll_storage(0, &mut out));
            round(&mut [Act::new(Actor::Volume(0), &mut poll)]);
        }
        let report = polled.expect("the round polled the volume");
        outcome.calls.push(Call {
            terminals: report.terminals,
            ended_commands: volume.report().reads_done + volume.report().reads_failed
                - ended_before,
            pending: (pending_before, volume.table_report().pending),
            left_in_scratch: volume.scratch.len(),
            room,
        });
        for event in out.drain(..) {
            if let ReadEvent::Done { status, .. } = event {
                if status == ReadStatus::Complete {
                    outcome.complete += 1;
                } else {
                    outcome.other += 1;
                }
            }
        }
        if outcome.complete + outcome.other == READS as usize {
            break;
        }
    }
    outcome.accepted = control.accepted(super::super::device::Operation::Read) - accepted_before;
    outcome
}

#[unit_fixture]
/// Premises shared by both tests. Six commands reached the device, one each read, and the device
/// posted all six before the first call while the table still owned all six. Every call had
/// ample output room. Every read ended `Complete`, and the calls together applied each command's
/// terminal once and left none in the scratch vector.
fn premises(outcome: &Outcome) {
    assert_eq!(
        (outcome.outstanding_admitted, outcome.accepted),
        (READS as usize, READS as usize),
        "premise: each read is one command, outstanding at the device once admitted: {outcome:?}"
    );
    assert_eq!(
        outcome.before_first_call,
        (0, READS),
        "premise: before the first call the device posted every command and the table owns all \
         six: {outcome:?}"
    );
    assert!(
        outcome.calls.iter().all(|call| call.room == ROOM),
        "premise: every call has {ROOM} spare output slots: {outcome:?}"
    );
    assert_eq!(
        (outcome.complete, outcome.other),
        (READS as usize, 0),
        "premise: every read ends Complete within {CALLS} calls: {outcome:?}"
    );
    assert_eq!(
        outcome.calls.iter().map(|call| call.terminals).sum::<u32>(),
        READS,
        "premise: the calls apply each command's terminal once: {outcome:?}"
    );
    for (index, call) in outcome.calls.iter().enumerate() {
        assert_eq!(
            (call.pending.0 - call.pending.1, call.left_in_scratch),
            (call.terminals, 0),
            "premise: call {index} applies every terminal it takes from the table: {outcome:?}"
        );
    }
}

#[unit_fixture]
/// The bound: no call applies more than `burst` terminals, by the call's own report
/// and by the commands the volume counts as ended in the call.
fn judge(outcome: &Outcome, burst: u32) {
    for (index, call) in outcome.calls.iter().enumerate() {
        assert!(
            call.terminals <= burst,
            "call {index} applied {} terminals with terminal_burst {burst}: {outcome:?}",
            call.terminals
        );
        assert!(
            call.ended_commands <= u64::from(burst),
            "call {index} ended {} read commands with terminal_burst {burst}: {outcome:?}",
            call.ended_commands
        );
    }
}

/// Six terminals wait at the device and the burst is three: the first call applies exactly
/// three and leaves three commands with the table, the second applies the other three, and no
/// call applies more than three.
#[test]
fn a_tick_applies_at_most_terminal_burst_while_more_terminals_wait() {
    const BURST: u32 = 3;
    assert!(BURST < READS && READS <= u32::from(DEPTH));

    let outcome = history(BURST);

    premises(&outcome);
    judge(&outcome, BURST);
    // The burst binds, and the later calls apply the rest.
    let applied: Vec<u32> = outcome.calls.iter().map(|call| call.terminals).collect();
    assert_eq!(
        applied,
        [BURST, READS - BURST],
        "each call applies a whole burst while as many terminals wait: {outcome:?}"
    );
    assert_eq!(
        outcome.calls[0].pending,
        (READS, READS - BURST),
        "the first call leaves the terminals past the burst with the table: {outcome:?}"
    );
}

/// The same six reads with a burst of six, which the waiting terminals do not
/// exceed. The same premises and the same bound hold, and one call applies all six.
#[test]
fn a_burst_of_every_waiting_terminal_applies_them_in_one_call() {
    const BURST: u32 = READS;

    let outcome = history(BURST);

    premises(&outcome);
    judge(&outcome, BURST);
    let applied: Vec<u32> = outcome.calls.iter().map(|call| call.terminals).collect();
    assert_eq!(
        applied,
        [READS],
        "one call applies every waiting terminal: {outcome:?}"
    );
}
