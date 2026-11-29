//! A write the driver refuses returns its charge on the write share.
//!
//! A command is charged before its driver call and uncharged by a definite refusal, its terminal, or the
//! proven stop after a call that unwound. The charge is the volume's count of table slots its writes hold,
//! read through `Volume::write_room()`. These tests cover two of the three releases, the terminal and the
//! definite refusal. They do not run the proven stop after an unwound driver call.

use super::super::device::{IO_UNIT, PoolKind, Refusal};
use super::super::volume_fixture::settle;
use super::volume_tests::{BUFFER, TICK, arena, attach, queue_full, storage, write, write_set};

/// Units one write command carries: a whole receive-write buffer.
const COMMAND_UNITS: u32 = BUFFER / IO_UNIT as u32;
/// Units of the tests' write set: two commands.
const SET_UNITS: u32 = 2 * COMMAND_UNITS;
/// The write room of the idle volume over `storage(1)`.
const IDLE_ROOM: u32 = 7;

#[test]
fn refused_submits_return_their_charge_and_never_use_up_the_write_room() {
    let storage = storage(1);
    let arena = arena();
    let (mut volume, control) = attach(&storage, &arena, TICK);
    let idle = volume.write_room();
    assert_eq!(idle, IDLE_ROOM, "premise: the idle volume's write room");
    let (_reservation, set) = write_set(&storage, &mut volume, SET_UNITS);

    // One accepted write: charged while it is outstanding, uncharged by its terminal.
    let buffer = arena
        .acquire(PoolKind::ReceiveWrite)
        .expect("premise: a free write buffer");
    let first = write(&mut volume, set, buffer, 0).map_err(|(_, refusal)| refusal);
    assert_eq!(first, Ok(BUFFER), "premise: the first write was accepted");
    assert_eq!(
        volume.write_room(),
        idle - 1,
        "an accepted write holds one charge on the write share"
    );
    settle(&mut volume, &control);
    assert_eq!(
        volume.write_room(),
        idle,
        "the write's terminal returned its charge"
    );
    let half = volume.write_progress(set).expect("premise: a live set");
    assert_eq!(
        (half.completed_units, half.outstanding_commands),
        (COMMAND_UNITS, 0),
        "premise: the first command completed"
    );

    // One more refused submit than the write room holds. Each is a definite refusal: the
    // device's driver call answers QueueFull and the buffer comes back.
    let mut buffer = arena
        .acquire(PoolKind::ReceiveWrite)
        .expect("premise: a free write buffer");
    for nth in 1..=idle + 1 {
        control.refuse_next(queue_full());
        let (returned, refusal) = write(&mut volume, set, buffer, COMMAND_UNITS)
            .expect_err("premise: the device refused the submit");
        assert_eq!(
            refusal,
            Refusal::Device(queue_full()),
            "premise: refused submit {nth} was the device's refusal"
        );
        // A definite refusal uncharges the command.
        assert_eq!(
            volume.write_room(),
            idle,
            "refused submit {nth} kept its charge on the write share"
        );
        buffer = returned;
    }
    assert_eq!(
        volume.report().writes_refused,
        u64::from(idle) + 1,
        "premise: the volume counted every refused submit"
    );
    let waiting = volume.write_progress(set).expect("premise: a live set");
    assert_eq!(
        (waiting.submitted_units, waiting.outstanding_commands),
        (COMMAND_UNITS, 0),
        "a refused submit left units or a command outstanding on the set"
    );

    // The same set's write is still accepted and completes the set's units.
    let last = write(&mut volume, set, buffer, COMMAND_UNITS).map_err(|(_, refusal)| refusal);
    assert_eq!(
        last,
        Ok(BUFFER),
        "the refused submits used up the write room"
    );
    assert_eq!(volume.write_room(), idle - 1);
    settle(&mut volume, &control);
    assert_eq!(volume.write_room(), idle);
    let done = volume.write_progress(set).expect("premise: a live set");
    assert!(
        done.is_ready() && done.completed_units == SET_UNITS,
        "the set did not complete its units: {done:?}"
    );
}

#[test]
fn accepted_writes_hold_their_charges_until_their_terminals() {
    // The same set and the same two commands with no refusal: both stay outstanding, so the
    // write room shows two charges, and both return at the terminals.
    let storage = storage(1);
    let arena = arena();
    let (mut volume, control) = attach(&storage, &arena, TICK);
    let idle = volume.write_room();
    assert_eq!(idle, IDLE_ROOM, "premise: the idle volume's write room");
    let (_reservation, set) = write_set(&storage, &mut volume, SET_UNITS);
    for (nth, offset) in [(1, 0), (2, COMMAND_UNITS)] {
        let buffer = arena
            .acquire(PoolKind::ReceiveWrite)
            .expect("premise: a free write buffer");
        let written = write(&mut volume, set, buffer, offset).map_err(|(_, refusal)| refusal);
        assert_eq!(written, Ok(BUFFER), "premise: write {nth} was accepted");
        assert_eq!(
            volume.write_room(),
            idle - nth,
            "accepted write {nth} holds one charge on the write share"
        );
    }
    assert_eq!(volume.report().writes_refused, 0);
    settle(&mut volume, &control);
    assert_eq!(
        volume.write_room(),
        idle,
        "the terminals returned both charges"
    );
    let done = volume.write_progress(set).expect("premise: a live set");
    assert!(
        done.is_ready() && done.completed_units == SET_UNITS,
        "the set did not complete its units: {done:?}"
    );
}
