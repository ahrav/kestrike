//! A read of an eleven-chunk body over two-chunk response buffers, on a volume attached with a chosen
//! `read_ahead`, a read share of four table slots and five response buffers, has every command it submits held
//! at the device. The read is then granted `read_ahead + 3` times, and after each grant the run reads what
//! `Volume::can_read_ahead` answered before it, the grant's answer, the commands the table and the device hold,
//! the commands ahead the record holds and whether the grant was kept. The first `read_ahead` grants each
//! submit one command ahead; every later grant is kept without a submit, so the read holds `1 + read_ahead`
//! commands and no more, with table slots, read-share slots and response buffers left over for the command
//! the bound forbids. The terminals are then released and the read is granted `read_ahead + 2` times after
//! every round to its end: it streams `1 + read_ahead` commands at a time and hands off its payload in order.
//!
//! The tests run that history with `read_ahead` 1, 2 and 0. With 0 the volume reads nothing ahead and the read
//! never holds more than one command.
//!
//! Each test reads what its run did into a value, lets the volume, the device and the arena go, and asserts
//! afterwards, so a failure ends in the test's own result line.

use super::super::device::{Operation, PoolKind};
use super::lifecycle_tests::step;
use super::volume_tests::{
    CHUNK, SESSION, TICK, TestVolume, arena_with_reads, attach, last_submitted, place, record,
    storage_reading_ahead_by,
};
use super::{Grant, ReadEvent, ReadOp, ReadStatus};

/// Read records and read-share table slots of the test's storage.
const READ_OPS: u32 = 4;
/// Response buffers of the test's arena.
const BUFFERS: u32 = 5;
/// Rounds of one device step and one tick the streaming phase gets.
const ROUNDS: usize = 64;

/// Commands ahead the record of the read `op` holds, or `None` once its record is free.
fn ahead_of(volume: &TestVolume<'_, '_>, op: ReadOp) -> Option<u8> {
    volume
        .reads
        .get(op.slot, op.generation)
        .map(|record| record.ahead.len())
}

/// Whether the read `op` holds a kept grant, or `None` once its record is free.
fn kept(volume: &TestVolume<'_, '_>, op: ReadOp) -> Option<bool> {
    volume
        .reads
        .get(op.slot, op.generation)
        .map(|record| record.granted)
}

/// One grant made while every command of the read is held at the device.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
struct AtGrant {
    /// What `Volume::can_read_ahead` answered right before the grant.
    could: bool,
    /// The grant's answer, or `None` for a refusal.
    grant: Option<Grant>,
    /// Commands the table holds pending.
    pending: u32,
    /// Commands the device holds outstanding.
    outstanding: usize,
    /// Read-share slots the volume counts as held.
    share_held: u32,
    /// Commands ahead the record holds.
    ahead: Option<u8>,
    /// Reads the device accepted since the read's first command.
    accepted: usize,
    kept: Option<bool>,
}

/// What `1 + read_ahead` held commands leave free, read after the last held grant.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
struct Room {
    /// The volume's `read_ahead` and its read share.
    configured: (u8, u32),
    /// Free table slots.
    table: u32,
    /// Free response buffers.
    buffers: u32,
    lost: bool,
}

#[derive(Debug)]
struct Run {
    /// Before the first grant: the table's pending commands, the device's outstanding commands and the
    /// record's commands ahead.
    first: (u32, usize, Option<u8>),
    grants: Vec<AtGrant>,
    room: Room,
    /// The most commands the table held pending after a round's grants in the streaming phase. A command
    /// whose terminal the volume applied and whose chunks it is still verifying is no longer pending.
    most_pending: u32,
    /// The most response buffers out of the pool after a round's grants in the streaming phase, with every
    /// chunk of the round dropped: one for each command the read holds.
    most_buffers: u32,
    /// The most commands ahead the record held after a round's grants in the streaming phase.
    most_ahead: u8,
    /// Whether every chunk started where the bytes before it ended.
    in_order: bool,
    ended: Vec<ReadStatus>,
    bytes: Vec<u8>,
    payload: Vec<u8>,
}

fn run(read_ahead: u8) -> Run {
    let storage = storage_reading_ahead_by(READ_OPS, read_ahead);
    let arena = arena_with_reads(BUFFERS, 2 * CHUNK);
    let (mut volume, control) = attach(&storage, &arena, TICK);
    let placed = record(0, 0, 11 * CHUNK, SESSION, 1);
    place(&storage, &control, &placed);
    let op = volume.read_raw(&placed.read, u64::MAX).expect("admitted");
    let mut held = vec![last_submitted(&control)];
    control.hold(held[0]);
    let base = control.accepted(Operation::Read);
    let first = (
        volume.table_report().pending,
        control.outstanding(),
        ahead_of(&volume, op),
    );

    let mut grants = Vec::new();
    for _ in 0..usize::from(read_ahead) + 3 {
        let before = control.accepted(Operation::Read);
        let could = volume.can_read_ahead(op.slot);
        let grant = volume.grant_read(op).ok();
        if control.accepted(Operation::Read) > before {
            let token = last_submitted(&control);
            control.hold(token);
            held.push(token);
        }
        grants.push(AtGrant {
            could,
            grant,
            pending: volume.table_report().pending,
            outstanding: control.outstanding(),
            share_held: volume.read_commands - volume.read_free,
            ahead: ahead_of(&volume, op),
            accepted: control.accepted(Operation::Read) - base,
            kept: kept(&volume, op),
        });
    }
    let room = Room {
        configured: (volume.read_ahead, volume.read_commands),
        table: volume.table_report().free_slots,
        buffers: arena.report(PoolKind::ReadResponse).free,
        lost: volume.is_lost(),
    };

    for token in held {
        control.release(token);
    }
    let (mut most_pending, mut most_buffers, mut most_ahead, mut in_order) = (0, 0, 0, true);
    let mut out = Vec::with_capacity(16);
    let mut bytes = Vec::new();
    let mut ended = Vec::new();
    for _ in 0..ROUNDS {
        if !ended.is_empty() {
            break;
        }
        step(&mut volume, &control, 0, &mut out);
        for event in out.drain(..) {
            match event {
                ReadEvent::Chunk { range, chunk, .. } => {
                    in_order &= range.start == bytes.len() as u64;
                    bytes.extend_from_slice(chunk.bytes());
                }
                ReadEvent::Done { status, .. } => ended.push(status),
            }
        }
        if ended.is_empty() {
            for _ in 0..usize::from(read_ahead) + 2 {
                let _ = volume.grant_read(op);
            }
            most_pending = most_pending.max(volume.table_report().pending);
            most_buffers = most_buffers.max(BUFFERS - arena.report(PoolKind::ReadResponse).free);
            most_ahead = most_ahead.max(ahead_of(&volume, op).unwrap_or(0));
        }
    }
    Run {
        first,
        grants,
        room,
        most_pending,
        most_buffers,
        most_ahead,
        in_order,
        ended,
        bytes,
        payload: placed.payload.clone(),
    }
}

/// The grants a volume that holds to the bound makes of `read_ahead + 3` grants to a read whose commands are all
/// held: one command ahead for each of the first `read_ahead`, then a kept grant and no submit.
fn bounded(read_ahead: u8) -> Vec<AtGrant> {
    let held = |commands: u8| AtGrant {
        could: false,
        grant: None,
        pending: u32::from(commands) + 1,
        outstanding: usize::from(commands) + 1,
        share_held: u32::from(commands) + 1,
        ahead: Some(commands),
        accepted: usize::from(commands),
        kept: None,
    };
    let mut grants = Vec::new();
    for submitted in 1..=read_ahead {
        grants.push(AtGrant {
            could: true,
            grant: Some(Grant::Added),
            kept: Some(false),
            ..held(submitted)
        });
    }
    grants.push(AtGrant {
        grant: Some(Grant::Added),
        kept: Some(true),
        ..held(read_ahead)
    });
    for _ in 0..2 {
        grants.push(AtGrant {
            grant: Some(Grant::Merged),
            kept: Some(true),
            ..held(read_ahead)
        });
    }
    grants
}

#[unit_fixture]
/// Judges one run against the bound of `1 + read_ahead` commands and returns what it broke, premises first.
fn judge(read_ahead: u8, run: &Run) -> Vec<String> {
    let mut broken = Vec::new();
    if run.first != (1, 1, Some(0)) {
        broken.push(format!(
            "premise: the read's first command is held alone at the device: {:?}",
            run.first
        ));
    }
    if run.room.configured != (read_ahead, READ_OPS)
        || READ_OPS <= u32::from(read_ahead) + 1
        || run.room.lost
    {
        broken.push(format!(
            "premise: the volume reads {read_ahead} ahead with a share past 1 + read_ahead: {:?}",
            run.room
        ));
    }
    if run.grants != bounded(read_ahead) {
        broken.push(format!(
            "a grant submits a command ahead only while fewer than {read_ahead} are ahead, so the \
             read holds at most {} commands:\n  saw  {:?}\n  want {:?}",
            u32::from(read_ahead) + 1,
            run.grants,
            bounded(read_ahead)
        ));
    }
    let spare = READ_OPS - u32::from(read_ahead) - 1;
    if run.room.table < spare || run.room.buffers != BUFFERS - u32::from(read_ahead) - 1 {
        broken.push(format!(
            "the table and the pool had room for one more command, which only the bound withheld: \
             {:?}",
            run.room
        ));
    }
    if run.most_pending > u32::from(read_ahead) + 1
        || run.most_buffers != u32::from(read_ahead) + 1
        || run.most_ahead != read_ahead
    {
        broken.push(format!(
            "released, the read streams 1 + {read_ahead} commands at a time: most pending {}, most \
             buffers {}, most ahead {}",
            run.most_pending, run.most_buffers, run.most_ahead
        ));
    }
    if run.ended != [ReadStatus::Complete] || !run.in_order || run.bytes != run.payload {
        broken.push(format!(
            "the read hands off its payload in order and completes: ended {:?}, in order {}, {} of {} bytes",
            run.ended,
            run.in_order,
            run.bytes.len(),
            run.payload.len()
        ));
    }
    broken
}

/// A volume that reads one command ahead: the first grant submits the command ahead, every further grant made
/// while both commands are outstanding is kept without a submit, and the read never holds a third command.
#[test]
fn a_read_one_ahead_holds_two_commands_and_keeps_every_further_grant() {
    let run = run(1);
    let broken = judge(1, &run);
    assert!(broken.is_empty(), "{}", broken.join("\n"));
}

/// A volume that reads two commands ahead: two grants submit a command ahead each, and the third and later
/// grants are kept without a submit, so the read never holds a fourth command.
#[test]
fn a_read_two_ahead_holds_three_commands_and_keeps_every_further_grant() {
    let run = run(2);
    let broken = judge(2, &run);
    assert!(broken.is_empty(), "{}", broken.join("\n"));
}

/// The same record on a volume that reads nothing ahead: no grant submits while the first command is
/// outstanding, and the read never holds more than one command.
#[test]
fn a_read_on_a_volume_that_reads_nothing_ahead_holds_one_command() {
    let run = run(0);
    let broken = judge(0, &run);
    assert!(broken.is_empty(), "{}", broken.join("\n"));
}
