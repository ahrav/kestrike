//! The read share: reads hold at most `read_commands` table slots concurrently, reads admitted past them wait under a kept grant for a slot, and the remaining slots stay available for writes.

use super::super::device::{PoolKind, RefusalReason, SubmitRefusal};
use super::super::ledger::EngineBudget;
use super::lifecycle_tests::{dones, step};
use super::volume_tests::TestVolume;
use super::volume_tests::{
    CHUNK, DEPTH, SESSION, TICK, arena_with, attach, device, last_submitted, place, queue_full,
    record, storage_changed, storage_shared, storage_shared_reading_ahead, write, write_set,
};
use super::{AttachError, Grant, ReadStatus, TickConfig, TickReport, Volume};
use crate::sim::round::turn_until;
use crate::sim::round::{Act, Actor, round};

#[test]
fn reads_past_the_read_share_wait_and_each_submits_as_a_slot_frees() {
    let storage = storage_shared(3, 1);
    let arena = arena_with(3, 1);
    let (mut volume, control) = attach(&storage, &arena, TICK);
    let mut ops = Vec::new();
    for at in 0..3 {
        let placed = record(at * 10, 0, CHUNK, SESSION, at + 1);
        place(&storage, &control, &placed);
        ops.push(volume.read_raw(&placed.read, u64::MAX).expect("admitted"));
    }
    let report = volume.report();
    assert_eq!((report.reads_submitted, report.reads_waited), (1, 2));
    assert_eq!(volume.table_report().pending, 1);
    assert_eq!(arena.report(PoolKind::ReadResponse).free, 2);
    let mut out = Vec::with_capacity(16);
    let mut ended = Vec::new();
    for _ in 0..32 {
        step(&mut volume, &control, 0, &mut out);
        assert!(
            volume.table_report().pending <= 1,
            "one read command at a time"
        );
        ended.extend(dones(&mut out));
        if ended.len() == ops.len() {
            break;
        }
    }
    assert_eq!(ended.len(), 3);
    assert!(
        ended
            .iter()
            .all(|(_, status)| *status == ReadStatus::Complete)
    );
    assert_eq!(volume.report().reads_submitted, 3);
}

#[test]
fn a_waiting_read_ends_timed_out_at_its_deadline_without_a_command() {
    let storage = storage_shared(2, 1);
    let arena = arena_with(2, 1);
    let (mut volume, control) = attach(&storage, &arena, TICK);
    let first = record(0, 0, CHUNK, SESSION, 1);
    let second = record(10, 0, CHUNK, SESSION, 2);
    place(&storage, &control, &first);
    place(&storage, &control, &second);
    let held = volume.read_raw(&first.read, u64::MAX).expect("admitted");
    let token = last_submitted(&control);
    control.hold(token);
    let waiting = volume.read_raw(&second.read, 50).expect("admitted");
    let mut out = Vec::with_capacity(16);
    step(&mut volume, &control, 50, &mut out);
    assert_eq!(dones(&mut out), [(waiting, ReadStatus::TimedOut)]);
    assert_eq!(volume.report().reads_submitted, 1);
    assert_eq!(volume.table_report().pending, 1);
    control.release(token);
    let mut ended = Vec::new();
    for _ in 0..8 {
        step(&mut volume, &control, 50, &mut out);
        ended.extend(dones(&mut out));
    }
    assert_eq!(ended, [(held, ReadStatus::Complete)]);
}

#[test]
fn writes_keep_the_slots_outside_the_read_share() {
    let storage = storage_shared(4, 1);
    let arena = arena_with(4, 2);
    let (mut volume, control) = attach(&storage, &arena, TICK);
    let mut held = None;
    for at in 0..4 {
        let placed = record(at * 10, 0, CHUNK, SESSION, at + 1);
        place(&storage, &control, &placed);
        volume.read_raw(&placed.read, u64::MAX).expect("admitted");
        held.get_or_insert_with(|| {
            let token = last_submitted(&control);
            control.hold(token);
            token
        });
    }
    assert_eq!(volume.report().reads_waited, 3);
    let (_reservation, set) = write_set(&storage, &mut volume, 1);
    let buffer = arena.acquire(PoolKind::ReceiveWrite).expect("free");
    write(&mut volume, set, buffer, 0).expect("a write slot outside the read share");
    assert_eq!(volume.table_report().pending, 2);
    assert_eq!(volume.report().reads_submitted, 1);
}

#[test]
fn attach_admits_more_read_records_than_the_depth_with_a_share_below_it() {
    let refuse = |read_ops, read_commands| {
        let storage = storage_shared(read_ops, read_commands);
        let arena = arena_with(2, 1);
        let (disk, _control) = device(7);
        let mut budget = EngineBudget::new(1 << 24);
        Volume::attach(
            &storage,
            &arena,
            disk,
            crate::storage::portable::scripted::ScriptedClock::trusted(),
            crate::storage::ServingAuthority::fixture(),
            DEPTH,
            TICK,
            &mut budget,
        )
        .err()
        .map(|(error, _)| error)
    };
    assert_eq!(refuse(20, 6), None);
    assert_eq!(
        refuse(20, 7),
        Some(AttachError::MetadataCommandsOutOfRange {
            read_commands: 7,
            metadata_commands: 1,
            reservation_commands: 0,
            depth: DEPTH
        })
    );
    for read_commands in [0, u32::from(DEPTH)] {
        assert_eq!(
            refuse(20, read_commands),
            Some(AttachError::ReadCommandsOutOfRange {
                read_commands,
                depth: DEPTH
            })
        );
    }
}

/// A tick with the share full submits nothing, counts no refusal and does no
/// work however many reads wait; the tick after a slot frees submits waiting
/// reads up to the share, from the waiting cursor, in slot order.
#[test]
fn ticks_with_a_full_share_skip_the_waiting_reads() {
    let storage = storage_shared(10, 2);
    let arena = arena_with(10, 1);
    let (mut volume, control) = attach(&storage, &arena, TICK);
    let mut tokens = Vec::new();
    for at in 0..10 {
        let placed = record(at * 10, 0, CHUNK, SESSION, at + 1);
        place(&storage, &control, &placed);
        volume.read_raw(&placed.read, u64::MAX).expect("admitted");
        if at < 2 {
            let token = last_submitted(&control);
            control.hold(token);
            tokens.push(token);
        }
    }
    let report = volume.report();
    assert_eq!((report.reads_submitted, report.reads_waited), (2, 8));
    assert_eq!((volume.ready.members(), volume.waiting.members()), (0, 8));
    let refused = report.reads_refused;
    let mut out = Vec::with_capacity(16);
    for _ in 0..16 {
        assert_eq!(volume.poll_storage(0, &mut out), TickReport::default());
    }
    assert_eq!(
        volume.report().reads_refused,
        refused,
        "no attempt without room"
    );
    assert_eq!(volume.report().reads_submitted, 2);
    control.release(tokens[0]);
    let mut tick = None;
    turn_until(|| {
        let mut step_disk = || control.tick(1);
        let mut poll = || tick = Some(volume.poll_storage(0, &mut out));
        round(&mut [
            Act::new(Actor::Disk(0), &mut step_disk),
            Act::new(Actor::Volume(0), &mut poll),
        ]);
        tick.is_some_and(|tick| tick.terminals > 0)
    });
    let tick = tick.expect("the round polled the volume");
    assert_eq!((tick.terminals, tick.submitted), (1, 1));
    assert_eq!(volume.report().reads_submitted, 3);
    assert_eq!(volume.waiting.members(), 7);
    assert_eq!(volume.table_report().pending, 2);
    assert_eq!(volume.report().reads_refused, refused);
}

#[test]
fn a_full_read_share_counts_waits_and_no_refusals() {
    let storage = storage_shared(3, 1);
    let arena = arena_with(3, 1);
    let (mut volume, control) = attach(&storage, &arena, TICK);
    // The long read needs another command, whose grant waits while the short read occupies the read share.
    let long = record(0, 0, 4 * CHUNK, SESSION, 1);
    let short = record(40, 0, CHUNK, SESSION, 2);
    place(&storage, &control, &long);
    place(&storage, &control, &short);
    let op = volume.read_raw(&long.read, u64::MAX).expect("admitted");
    volume.read_raw(&short.read, u64::MAX).expect("admitted");
    let report = volume.report();
    assert_eq!(
        (
            report.reads_submitted,
            report.reads_waited,
            report.reads_refused
        ),
        (1, 1, 0),
        "a first command waiting for the share"
    );
    // The long read's terminal frees the share's slot, and the same tick submits the waiting short read into it.
    let mut out = Vec::with_capacity(16);
    turn_until(|| {
        step(&mut volume, &control, 0, &mut out);
        volume.report().reads_submitted > 1
    });
    assert_eq!(volume.report().reads_submitted, 2);
    volume.grant_read(op).expect("live");
    assert_eq!(volume.waiting.members(), 1, "the grant waits for the share");
    let report = volume.report();
    assert_eq!(
        (report.reads_submitted, report.reads_refused),
        (2, 0),
        "a later command waiting for the share"
    );
}

/// A cancelled waiting read leaves the waiting set with its `Done`, so the
/// slot that frees later goes to the next waiting read.
#[test]
fn a_cancelled_waiting_read_ends_and_submits_nothing() {
    let storage = storage_shared(3, 1);
    let arena = arena_with(3, 1);
    let (mut volume, control) = attach(&storage, &arena, TICK);
    let mut ops = Vec::new();
    for at in 0..3 {
        let placed = record(at * 10, 0, CHUNK, SESSION, at + 1);
        place(&storage, &control, &placed);
        ops.push(volume.read_raw(&placed.read, u64::MAX).expect("admitted"));
    }
    let token = last_submitted(&control);
    control.hold(token);
    volume.cancel_read(ops[1]).expect("live");
    assert_eq!((volume.ready.members(), volume.waiting.members()), (1, 1));
    let mut out = Vec::with_capacity(16);
    volume.poll_storage(0, &mut out);
    assert_eq!(dones(&mut out), [(ops[1], ReadStatus::Cancelled)]);
    assert!(volume.read_drained(ops[1]));
    control.release(token);
    let mut ended = Vec::new();
    for _ in 0..16 {
        step(&mut volume, &control, 0, &mut out);
        ended.extend(dones(&mut out));
        if ended.len() == 2 {
            break;
        }
    }
    assert_eq!(
        ended,
        [
            (ops[0], ReadStatus::Complete),
            (ops[2], ReadStatus::Complete)
        ]
    );
    assert_eq!(volume.report().reads_submitted, 2);
}

/// `close` ends a waiting read `Quiesced` without submitting it, and a
/// waiting read whose submit meets a gone device ends `Lost`, as a slot frees.
#[test]
fn close_and_loss_end_a_waiting_read_without_a_command() {
    for lose in [false, true] {
        let storage = storage_shared(2, 1);
        let arena = arena_with(2, 1);
        let (mut volume, control) = attach(&storage, &arena, TICK);
        let first = record(0, 0, CHUNK, SESSION, 1);
        let second = record(10, 0, CHUNK, SESSION, 2);
        place(&storage, &control, &first);
        place(&storage, &control, &second);
        let held = volume.read_raw(&first.read, u64::MAX).expect("admitted");
        let token = last_submitted(&control);
        control.hold(token);
        let waiting = volume.read_raw(&second.read, u64::MAX).expect("admitted");
        assert_eq!(volume.waiting.members(), 1);
        let mut out = Vec::with_capacity(16);
        if lose {
            control.refuse_next(SubmitRefusal {
                reason: RefusalReason::DeviceGone,
                code: None,
            });
            control.release(token);
            let mut ended = Vec::new();
            for _ in 0..8 {
                step(&mut volume, &control, 0, &mut out);
                ended.extend(dones(&mut out));
            }
            assert_eq!(
                ended,
                [(held, ReadStatus::Complete), (waiting, ReadStatus::Lost)]
            );
            assert!(volume.is_lost());
        } else {
            volume.close();
            assert_eq!((volume.ready.members(), volume.waiting.members()), (1, 0));
            volume.poll_storage(0, &mut out);
            assert_eq!(dones(&mut out), [(waiting, ReadStatus::Quiesced)]);
            assert!(!volume.read_drained(held));
        }
        assert_eq!(volume.waiting.members(), 0);
        assert_eq!(volume.report().reads_submitted, 1);
    }
}

#[test]
fn a_loss_the_pick_relays_ends_the_read_whose_bytes_it_returned_and_the_waiting_read_lost() {
    let storage = storage_shared(2, 1);
    let arena = arena_with(2, 1);
    let (mut volume, control) = attach(&storage, &arena, TICK);
    let first = record(0, 0, CHUNK, SESSION, 1);
    let second = record(10, 0, CHUNK, SESSION, 2);
    place(&storage, &control, &first);
    place(&storage, &control, &second);
    let held = volume.read_raw(&first.read, u64::MAX).expect("admitted");
    let token = last_submitted(&control);
    control.hold(token);
    let waiting = volume.read_raw(&second.read, u64::MAX).expect("admitted");
    assert_eq!(volume.waiting.members(), 1);
    let mut out = Vec::with_capacity(16);
    control.set_gone();
    control.release(token);
    let mut ended = Vec::new();
    for _ in 0..8 {
        step(&mut volume, &control, 0, &mut out);
        ended.extend(dones(&mut out));
    }
    assert_eq!(
        ended,
        [(held, ReadStatus::Lost), (waiting, ReadStatus::Lost)]
    );
    assert!(volume.is_lost());
    assert_eq!(volume.waiting.members(), 0);
    assert_eq!(volume.report().reads_submitted, 1);
}

/// When a terminal frees the share, the waiting read keeps priority over a read admitted before the tick.
#[test]
fn a_read_admitted_after_the_share_frees_waits_behind_a_waiting_read() {
    let storage = storage_shared(3, 1);
    let arena = arena_with(3, 1);
    let (mut volume, control) = attach(&storage, &arena, TICK);
    let records: Vec<_> = (0..3)
        .map(|at| record(at * 10, 0, CHUNK, SESSION, at + 1))
        .collect();
    for placed in &records {
        place(&storage, &control, placed);
    }
    let held = volume
        .read_raw(&records[0].read, u64::MAX)
        .expect("admitted");
    let waiting = volume
        .read_raw(&records[1].read, u64::MAX)
        .expect("admitted");
    assert_eq!(volume.report().reads_waited, 1);
    control.tick(8);
    let mut out = Vec::with_capacity(16);
    volume.poll_terminals(0, &out);
    assert!(
        !volume.share_full(),
        "the held read's terminal freed the share"
    );
    let later = volume
        .read_raw(&records[2].read, u64::MAX)
        .expect("admitted");
    assert_eq!(
        (volume.report().reads_submitted, volume.waiting.members()),
        (1, 2),
        "the later read waits behind the waiting read"
    );
    volume.poll_storage_prepared(0, &mut out);
    assert_eq!(dones(&mut out), [(held, ReadStatus::Complete)]);
    assert_eq!(volume.report().reads_submitted, 2);
    assert_eq!(
        volume.waiting.next(0, volume.reads.len()),
        Some(later.slot),
        "the tick submitted the waiting read {waiting:?}"
    );
}

/// A grant after a terminal frees the share joins the waiting set. The tick submits the first waiting read in the
/// waiting pass's cursor order.
#[test]
fn a_grant_after_the_share_frees_waits_behind_a_waiting_read() {
    let storage = storage_shared(3, 1);
    let arena = arena_with(3, 1);
    let (mut volume, control) = attach(&storage, &arena, TICK);
    let long = record(0, 0, 4 * CHUNK, SESSION, 1);
    let shorts = [
        record(40, 0, CHUNK, SESSION, 2),
        record(50, 0, CHUNK, SESSION, 3),
    ];
    place(&storage, &control, &long);
    for placed in &shorts {
        place(&storage, &control, placed);
    }
    let op = volume.read_raw(&long.read, u64::MAX).expect("admitted");
    let mut out = Vec::with_capacity(16);
    turn_until(|| {
        step(&mut volume, &control, 0, &mut out);
        !out.is_empty()
    });
    out.clear();
    volume
        .read_raw(&shorts[0].read, u64::MAX)
        .expect("admitted");
    let waiting = volume
        .read_raw(&shorts[1].read, u64::MAX)
        .expect("admitted");
    let submitted = volume.report().reads_submitted;
    assert_eq!((submitted, volume.waiting.members()), (2, 1));
    control.tick(8);
    volume.poll_terminals(0, &out);
    assert!(
        !volume.share_full(),
        "the short read's terminal freed the share"
    );
    assert_eq!(volume.grant_read(op), Ok(Grant::Added));
    assert_eq!(
        (volume.report().reads_submitted, volume.waiting.members()),
        (submitted, 2),
        "the grant waits behind the waiting read"
    );
    let cursor = volume.waiting_cursor;
    let count = volume.reads.len();
    let first = (0..count)
        .map(|offset| (cursor + offset) % count)
        .find(|&slot| volume.waiting.next(slot, slot + 1).is_some())
        .expect("a waiting read");
    volume.poll_storage_prepared(0, &mut out);
    out.clear();
    assert_eq!(volume.report().reads_submitted, submitted + 1);
    assert_eq!(
        volume.waiting.next(first, first + 1),
        None,
        "the tick submitted the first waiting read from cursor {cursor}, of {op:?} and {waiting:?}"
    );
}

/// A grant whose own submit finds every command of the share held waits for the share, so a read admitted after a terminal frees the share waits behind it, and the tick submits the first of the two from the waiting pass's cursor.
#[test]
fn a_read_admitted_after_the_share_frees_waits_behind_a_grant_that_found_it_full() {
    let storage = storage_shared(3, 1);
    let arena = arena_with(3, 1);
    let (mut volume, control) = attach(&storage, &arena, TICK);
    let long = record(0, 0, 4 * CHUNK, SESSION, 1);
    let shorts = [
        record(40, 0, CHUNK, SESSION, 2),
        record(50, 0, CHUNK, SESSION, 3),
    ];
    place(&storage, &control, &long);
    for placed in &shorts {
        place(&storage, &control, placed);
    }
    let op = volume.read_raw(&long.read, u64::MAX).expect("admitted");
    let mut out = Vec::with_capacity(16);
    turn_until(|| {
        step(&mut volume, &control, 0, &mut out);
        !out.is_empty()
    });
    out.clear();
    volume
        .read_raw(&shorts[0].read, u64::MAX)
        .expect("admitted");
    let submitted = volume.report().reads_submitted;
    assert!(volume.share_full(), "the short read holds the one command");
    assert_eq!(volume.grant_read(op), Ok(Grant::Added));
    assert_eq!(
        (volume.report().reads_submitted, volume.waiting.members()),
        (submitted, 1),
        "the grant waits for the share"
    );
    control.tick(8);
    volume.poll_terminals(0, &out);
    assert!(
        !volume.share_full(),
        "the short read's terminal freed the share"
    );
    let later = volume
        .read_raw(&shorts[1].read, u64::MAX)
        .expect("admitted");
    assert_eq!(
        (volume.report().reads_submitted, volume.waiting.members()),
        (submitted, 2),
        "the later read waits behind the granted read"
    );
    let cursor = volume.waiting_cursor;
    let count = volume.reads.len();
    let first = (0..count)
        .map(|offset| (cursor + offset) % count)
        .find(|&slot| volume.waiting.next(slot, slot + 1).is_some())
        .expect("a waiting read");
    volume.poll_storage_prepared(0, &mut out);
    out.clear();
    assert_eq!(volume.report().reads_submitted, submitted + 1);
    assert_eq!(
        volume.waiting.next(first, first + 1),
        None,
        "the tick submitted the first waiting read from cursor {cursor}, of {op:?} and {later:?}"
    );
}

crate::sim::round::generated_corpus!(generated_orders_keep_every_listed_outcome:
    a_cancelled_waiting_read_ends_and_submits_nothing,
    a_full_read_share_counts_waits_and_no_refusals,
    a_waiting_read_ends_timed_out_at_its_deadline_without_a_command,
    close_and_loss_end_a_waiting_read_without_a_command,
    reads_past_the_read_share_wait_and_each_submits_as_a_slot_frees,
    ticks_with_a_full_share_skip_the_waiting_reads,
);

/// A grant whose command ahead finds every command of the share held waits for the share, so a read admitted after a terminal frees the share waits behind it.
#[test]
fn a_read_admitted_after_the_share_frees_waits_behind_a_command_ahead_that_found_it_full() {
    let storage = storage_shared_reading_ahead(3, 2);
    let arena = arena_with(4, 1);
    let (mut volume, control) = attach(&storage, &arena, TICK);
    let long = record(0, 0, 5 * CHUNK, SESSION, 1);
    let shorts = [
        record(40, 0, CHUNK, SESSION, 2),
        record(50, 0, CHUNK, SESSION, 3),
    ];
    place(&storage, &control, &long);
    for placed in &shorts {
        place(&storage, &control, placed);
    }
    let op = volume.read_raw(&long.read, u64::MAX).expect("admitted");
    control.hold(last_submitted(&control));
    volume
        .read_raw(&shorts[0].read, u64::MAX)
        .expect("admitted");
    let submitted = volume.report().reads_submitted;
    assert!(
        volume.share_full(),
        "the long and the short read hold both commands"
    );
    assert_eq!(volume.grant_read(op), Ok(Grant::Added));
    assert_eq!(
        (
            volume.report().reads_ahead,
            volume.report().reads_submitted,
            volume.waiting.members()
        ),
        (0, submitted, 1),
        "the command ahead waits for the share"
    );
    control.tick(8);
    let mut out = Vec::with_capacity(16);
    volume.poll_terminals(0, &out);
    assert!(
        !volume.share_full(),
        "the short read's terminal freed a command"
    );
    let later = volume
        .read_raw(&shorts[1].read, u64::MAX)
        .expect("admitted");
    assert_eq!(
        (volume.report().reads_submitted, volume.waiting.members()),
        (submitted, 2),
        "the later read {later:?} waits behind the command ahead"
    );
    volume.poll_storage_prepared(0, &mut out);
    assert_eq!(volume.report().reads_submitted, submitted + 1);
}

/// A retried grant whose command ahead submits with room in the share leaves the waiting set and its share mark, so a read admitted after it submits in its own call.
#[test]
fn a_retried_grant_whose_command_ahead_submits_defers_no_newcomer() {
    let storage = storage_shared_reading_ahead(4, 3);
    let arena = arena_with(8, 1);
    let (mut volume, control) = attach(&storage, &arena, TICK);
    let long = record(0, 0, 5 * CHUNK, SESSION, 1);
    let shorts = [
        record(40, 0, CHUNK, SESSION, 2),
        record(50, 0, CHUNK, SESSION, 3),
        record(60, 0, CHUNK, SESSION, 4),
    ];
    place(&storage, &control, &long);
    for placed in &shorts {
        place(&storage, &control, placed);
    }
    let op = volume.read_raw(&long.read, u64::MAX).expect("admitted");
    control.hold(last_submitted(&control));
    for placed in &shorts[..2] {
        volume.read_raw(&placed.read, u64::MAX).expect("admitted");
    }
    assert!(
        volume.share_full(),
        "the long and two short reads hold every command"
    );
    assert_eq!(volume.grant_read(op), Ok(Grant::Added));
    assert_eq!(
        (volume.report().reads_ahead, volume.waiting.shares(op.slot)),
        (0, true),
        "the command ahead waits for the share"
    );
    control.tick(8);
    let out = Vec::with_capacity(16);
    volume.poll_terminals(0, &out);
    assert!(
        !volume.share_full(),
        "the short reads' terminals freed two commands"
    );
    assert_eq!(volume.grant_read(op), Ok(Grant::Merged));
    assert_eq!(
        (
            volume.report().reads_ahead,
            volume.share_full(),
            volume.waiting.members()
        ),
        (1, false, 0),
        "the retried grant submits its command ahead and leaves the waiting set"
    );
    let submitted = volume.report().reads_submitted;
    let later = volume
        .read_raw(&shorts[2].read, u64::MAX)
        .expect("admitted");
    assert_eq!(
        (volume.report().reads_submitted, volume.waiting.members()),
        (submitted + 1, 0),
        "the later read {later:?} submits in its own call"
    );
}

/// A retried grant whose command ahead the device refuses with room in the share keeps its grant in the waiting set and leaves the share subset, so a read admitted after it submits in its own call.
#[test]
fn a_retried_grant_whose_command_ahead_is_refused_with_room_defers_no_newcomer() {
    let storage = storage_shared_reading_ahead(4, 3);
    let arena = arena_with(8, 1);
    let (mut volume, control) = attach(&storage, &arena, TICK);
    let long = record(0, 0, 5 * CHUNK, SESSION, 1);
    let shorts = [
        record(40, 0, CHUNK, SESSION, 2),
        record(50, 0, CHUNK, SESSION, 3),
        record(60, 0, CHUNK, SESSION, 4),
    ];
    place(&storage, &control, &long);
    for placed in &shorts {
        place(&storage, &control, placed);
    }
    let op = volume.read_raw(&long.read, u64::MAX).expect("admitted");
    control.hold(last_submitted(&control));
    for placed in &shorts[..2] {
        volume.read_raw(&placed.read, u64::MAX).expect("admitted");
    }
    assert_eq!(volume.grant_read(op), Ok(Grant::Added));
    assert!(
        volume.share_full() && volume.waiting.shares(op.slot),
        "the command ahead waits for the share"
    );
    control.tick(8);
    let out = Vec::with_capacity(16);
    volume.poll_terminals(0, &out);
    control.refuse_next(SubmitRefusal {
        reason: RefusalReason::InvalidRange,
        code: None,
    });
    assert_eq!(volume.grant_read(op), Ok(Grant::Merged));
    assert_eq!(
        (
            volume.report().reads_ahead,
            volume.share_full(),
            volume.waiting.members(),
            volume.waiting.shares(op.slot)
        ),
        (0, false, 1, false),
        "the refused command ahead found room in the share, so the read waits outside the share subset"
    );
    let submitted = volume.report().reads_submitted;
    let later = volume
        .read_raw(&shorts[2].read, u64::MAX)
        .expect("admitted");
    assert_eq!(
        volume.report().reads_submitted,
        submitted + 1,
        "the later read {later:?} submits in its own call"
    );
}

/// A kept grant whose read reaches its next command in a tick that finds every command of the share held waits for the share, so a read admitted after a terminal frees the share waits behind it.
#[test]
fn a_read_admitted_after_the_share_frees_waits_behind_a_tick_submit_that_found_it_full() {
    let storage = storage_shared(3, 1);
    let arena = arena_with(3, 1);
    // Half a command's bytes per tick, so a command's verification spans two ticks.
    let tick = TickConfig {
        validate_bytes: CHUNK as usize,
        ..TICK
    };
    let (mut volume, control) = attach(&storage, &arena, tick);
    let long = record(0, 0, 4 * CHUNK, SESSION, 1);
    let shorts = [
        record(40, 0, CHUNK, SESSION, 2),
        record(50, 0, CHUNK, SESSION, 3),
    ];
    place(&storage, &control, &long);
    for placed in &shorts {
        place(&storage, &control, placed);
    }
    let op = volume.read_raw(&long.read, u64::MAX).expect("admitted");
    assert_eq!(volume.grant_read(op), Ok(Grant::Added));
    let mut out = Vec::with_capacity(16);
    // The first tick verifies half the first command, and the second hands it off and submits the second command.
    step(&mut volume, &control, 0, &mut out);
    step(&mut volume, &control, 0, &mut out);
    assert_eq!(
        (out.len(), volume.report().reads_submitted),
        (1, 2),
        "the first command's chunk, then the kept grant's second command"
    );
    out.clear();
    assert_eq!(volume.grant_read(op), Ok(Grant::Added));
    step(&mut volume, &control, 0, &mut out);
    assert!(out.is_empty(), "the second command verifies over two ticks");
    assert!(
        !volume.share_full(),
        "the second command's terminal freed the share"
    );
    volume
        .read_raw(&shorts[0].read, u64::MAX)
        .expect("admitted");
    let submitted = volume.report().reads_submitted;
    assert!(volume.share_full(), "the short read holds the one command");
    volume.poll_terminals(0, &out);
    volume.poll_storage_prepared(0, &mut out);
    assert_eq!(out.len(), 1, "the second command's chunk");
    out.clear();
    assert_eq!(
        (volume.report().reads_submitted, volume.waiting.members()),
        (submitted, 1),
        "the long read's third command waits for the share"
    );
    control.tick(8);
    volume.poll_terminals(0, &out);
    assert!(
        !volume.share_full(),
        "the short read's terminal freed the share"
    );
    let later = volume
        .read_raw(&shorts[1].read, u64::MAX)
        .expect("admitted");
    assert_eq!(
        (volume.report().reads_submitted, volume.waiting.members()),
        (submitted, 2),
        "the later read {later:?} waits behind the long read"
    );
    volume.poll_storage_prepared(0, &mut out);
    assert_eq!(volume.report().reads_submitted, submitted + 1);
}

/// A kept grant whose command ahead, submitted in the tick that hands off the read's current command, finds every command of the share held waits for the share, so a read admitted after a terminal frees the share waits behind it.
#[test]
fn a_read_admitted_after_the_share_frees_waits_behind_a_hand_off_submit_that_found_it_full() {
    let storage = storage_shared_reading_ahead(3, 2);
    let arena = arena_with(4, 1);
    let (mut volume, control) = attach(&storage, &arena, TICK);
    let long = record(0, 0, 6 * CHUNK, SESSION, 1);
    let shorts = [
        record(40, 0, CHUNK, SESSION, 2),
        record(50, 0, CHUNK, SESSION, 3),
    ];
    place(&storage, &control, &long);
    for placed in &shorts {
        place(&storage, &control, placed);
    }
    let op = volume.read_raw(&long.read, u64::MAX).expect("admitted");
    assert_eq!(volume.grant_read(op), Ok(Grant::Added));
    assert_eq!(
        (volume.report().reads_ahead, volume.share_full()),
        (1, true),
        "the long read holds both commands, one ahead"
    );
    control.hold(last_submitted(&control));
    assert_eq!(volume.grant_read(op), Ok(Grant::Added));
    assert_eq!(
        volume.waiting.members(),
        0,
        "the grant is kept for the tick that hands off the first command"
    );
    control.tick(8);
    let mut out = Vec::with_capacity(16);
    volume.poll_terminals(0, &out);
    assert!(
        !volume.share_full(),
        "the first command's terminal freed a command"
    );
    volume
        .read_raw(&shorts[0].read, u64::MAX)
        .expect("admitted");
    let submitted = volume.report().reads_submitted;
    assert!(
        volume.share_full(),
        "the command ahead and the short read hold both commands"
    );
    volume.poll_storage_prepared(0, &mut out);
    out.clear();
    assert_eq!(
        (
            volume.report().reads_ahead,
            volume.report().reads_submitted,
            volume.waiting.members()
        ),
        (1, submitted, 1),
        "the hand-off's command ahead waits for the share"
    );
    control.tick(8);
    volume.poll_terminals(0, &out);
    assert!(
        !volume.share_full(),
        "the short read's terminal freed a command"
    );
    let later = volume
        .read_raw(&shorts[1].read, u64::MAX)
        .expect("admitted");
    assert_eq!(
        (volume.report().reads_submitted, volume.waiting.members()),
        (submitted, 2),
        "the later read {later:?} waits behind the command ahead"
    );
    volume.poll_storage_prepared(0, &mut out);
    assert_eq!(
        (volume.report().reads_submitted, volume.waiting.members()),
        (submitted + 1, 1),
        "the tick submitted the first of the two from its cursor"
    );
}

/// A command ahead that waited for the share and that the tick handing off its read's current command retries with room in the share, refused for want of a response buffer, leaves the share subset, so a read admitted later submits in its own call.
#[test]
fn a_hand_off_retry_that_found_the_share_with_room_defers_no_newcomer() {
    let storage = storage_changed(3, |volume| {
        volume.read_commands = 2;
        volume.read_ahead = 2;
    })
    .expect("valid");
    let arena = arena_with(2, 1);
    let (mut volume, control) = attach(&storage, &arena, TICK);
    let long = record(0, 0, 6 * CHUNK, SESSION, 1);
    let short = record(40, 0, CHUNK, SESSION, 2);
    place(&storage, &control, &long);
    place(&storage, &control, &short);
    let op = volume.read_raw(&long.read, u64::MAX).expect("admitted");
    assert_eq!(volume.grant_read(op), Ok(Grant::Added));
    control.hold(last_submitted(&control));
    assert_eq!(volume.grant_read(op), Ok(Grant::Added));
    assert_eq!(
        (
            volume.report().reads_ahead,
            volume.share_full(),
            volume.waiting.share()
        ),
        (1, true, true),
        "the second command ahead waits for the share"
    );
    control.tick(8);
    let mut out = Vec::with_capacity(16);
    volume.poll_terminals(0, &out);
    let submitted = volume.report().reads_submitted;
    volume.poll_storage_prepared(0, &mut out);
    assert_eq!(
        (
            out.len(),
            arena.report(PoolKind::ReadResponse).free,
            volume.share_full()
        ),
        (1, 0, false),
        "the first command's chunk and the command ahead hold both buffers, with one command of the share free"
    );
    assert_eq!(
        (volume.report().reads_submitted, volume.waiting.members()),
        (submitted, 1),
        "the hand-off's command ahead waits for a buffer"
    );
    out.clear();
    volume.read_raw(&short.read, u64::MAX).expect("admitted");
    assert_eq!(
        (volume.report().reads_submitted, volume.waiting.members()),
        (submitted + 1, 1),
        "the later read submits in its own call"
    );
}

/// A kept grant whose read reaches its next command in a tick that has spent its submit burst waits for a command of the share, so a read admitted before the next tick waits behind it.
#[test]
fn a_read_admitted_after_a_spent_submit_burst_waits_behind_the_read_the_burst_left_waiting() {
    let storage = storage_shared(4, 2);
    let arena = arena_with(4, 1);
    let tick = TickConfig {
        submit_burst: 1,
        ..TICK
    };
    let (mut volume, control) = attach(&storage, &arena, tick);
    let longs = [
        record(0, 0, 4 * CHUNK, SESSION, 1),
        record(20, 0, 4 * CHUNK, SESSION, 2),
    ];
    let short = record(40, 0, CHUNK, SESSION, 3);
    for placed in longs.iter().chain([&short]) {
        place(&storage, &control, placed);
    }
    for placed in &longs {
        let op = volume.read_raw(&placed.read, u64::MAX).expect("admitted");
        assert_eq!(volume.grant_read(op), Ok(Grant::Added));
    }
    assert_eq!(
        (volume.report().reads_submitted, volume.waiting.members()),
        (2, 0),
        "each long read keeps its grant for the tick that hands off its first command"
    );
    control.tick(8);
    let mut out = Vec::with_capacity(16);
    volume.poll_terminals(0, &out);
    volume.poll_storage_prepared(0, &mut out);
    out.clear();
    assert_eq!(
        (
            volume.report().reads_submitted,
            volume.waiting.members(),
            volume.share_full()
        ),
        (3, 1, false),
        "the burst submitted one long read's second command and left the other waiting"
    );
    let later = volume.read_raw(&short.read, u64::MAX).expect("admitted");
    assert_eq!(
        (volume.report().reads_submitted, volume.waiting.members()),
        (3, 2),
        "the later read {later:?} waits behind the long read"
    );
    volume.poll_storage_prepared(0, &mut out);
    assert_eq!(
        (volume.report().reads_submitted, volume.waiting.members()),
        (4, 1),
        "the tick submitted the first of the two from its cursor"
    );
}

/// A waiting read whose retry the device queue refuses with room in the share takes a command within the cursor's bound while a read is admitted at each freed command, in the owner's order: the terminals, the admission, the tick.
#[test]
fn a_waiting_read_refused_with_room_in_the_share_submits_while_a_read_is_admitted_at_each_freed_command()
 {
    let storage = storage_shared(5, 1);
    let arena = arena_with(5, 1);
    let (mut volume, control) = attach(&storage, &arena, TICK);
    let records: Vec<_> = (0..9)
        .map(|at| record(at * 10, 0, CHUNK, SESSION, at + 1))
        .collect();
    for placed in &records {
        place(&storage, &control, placed);
    }
    volume
        .read_raw(&records[0].read, u64::MAX)
        .expect("admitted");
    let waiting = volume
        .read_raw(&records[1].read, u64::MAX)
        .expect("admitted");
    control.tick(8);
    control.refuse_next(queue_full());
    let mut out = Vec::with_capacity(16);
    volume.poll_storage(0, &mut out);
    out.clear();
    assert_eq!(
        (
            volume.report().reads_submitted,
            volume.waiting.members(),
            volume.share_full()
        ),
        (1, 1, false),
        "the device queue refused the waiting read's retry with the one command free"
    );
    let submitted = |volume: &TestVolume<'_, '_>| {
        volume
            .waiting
            .next(waiting.slot, waiting.slot + 1)
            .is_none()
    };
    let mut turns = 0;
    for placed in &records[2..] {
        control.tick(8);
        volume.poll_terminals(0, &out);
        volume.read_raw(&placed.read, u64::MAX).expect("admitted");
        volume.poll_storage_prepared(0, &mut out);
        out.clear();
        turns += 1;
        if submitted(&volume) {
            break;
        }
    }
    assert!(
        submitted(&volume),
        "the waiting read {waiting:?} holds no command after {turns} turns that each admitted a read"
    );
    assert!(
        turns <= volume.reads.len() as usize + 1,
        "the waiting read submitted in turn {turns}"
    );
}

/// A read whose first submit the device queue refuses with room in the share takes a command within the cursor's bound while a read is admitted at each freed command.
#[test]
fn a_read_first_refused_with_room_in_the_share_submits_while_a_read_is_admitted_at_each_freed_command()
 {
    let storage = storage_shared(5, 1);
    let arena = arena_with(5, 1);
    let (mut volume, control) = attach(&storage, &arena, TICK);
    let records: Vec<_> = (0..8)
        .map(|at| record(at * 10, 0, CHUNK, SESSION, at + 1))
        .collect();
    for placed in &records {
        place(&storage, &control, placed);
    }
    control.refuse_next(queue_full());
    let waiting = volume
        .read_raw(&records[0].read, u64::MAX)
        .expect("admitted");
    assert_eq!(
        (
            volume.report().reads_submitted,
            volume.waiting.members(),
            volume.waiting.share()
        ),
        (0, 1, false),
        "the device queue refused the first submit with the one command free"
    );
    let submitted = |volume: &TestVolume<'_, '_>| {
        volume
            .waiting
            .next(waiting.slot, waiting.slot + 1)
            .is_none()
    };
    let mut out = Vec::with_capacity(16);
    let mut turns = 0;
    for placed in &records[1..] {
        control.tick(8);
        volume.poll_terminals(0, &out);
        volume.read_raw(&placed.read, u64::MAX).expect("admitted");
        volume.poll_storage_prepared(0, &mut out);
        out.clear();
        turns += 1;
        if submitted(&volume) {
            break;
        }
    }
    assert!(
        submitted(&volume),
        "the waiting read {waiting:?} holds no command after {turns} turns that each admitted a read"
    );
    assert!(
        turns <= volume.reads.len() as usize + 1,
        "the waiting read submitted in turn {turns}"
    );
}

/// A read that waits with no mark through a tick that fills the share keeps the command the next turn's terminals call frees, ahead of a read admitted later in that turn.
/// Two queued `QueueFull` refusals each refuse one first submit with the one command free, so both reads wait with no mark; the tick's waiting pass submits the first, which fills the share, and makes no attempt of the second.
#[test]
fn a_read_admitted_after_the_terminals_call_frees_a_full_share_waits_behind_an_unmarked_waiting_read()
 {
    let storage = storage_shared(4, 1);
    let arena = arena_with(4, 1);
    let (mut volume, control) = attach(&storage, &arena, TICK);
    let records: Vec<_> = (0..3)
        .map(|at| record(at * 10, 0, CHUNK, SESSION, at + 1))
        .collect();
    for placed in &records {
        place(&storage, &control, placed);
    }
    control.refuse_next(queue_full());
    control.refuse_next(queue_full());
    let first = volume
        .read_raw(&records[0].read, u64::MAX)
        .expect("admitted");
    let second = volume
        .read_raw(&records[1].read, u64::MAX)
        .expect("admitted");
    assert_eq!(
        (
            volume.report().reads_refused,
            volume.report().reads_submitted,
            volume.waiting.members(),
            volume.waiting.share()
        ),
        (2, 0, 2, false),
        "each queued refusal refused one first submit with the one command free"
    );
    let mut out = Vec::with_capacity(16);
    volume.poll_storage(0, &mut out);
    assert_eq!(
        (
            volume.report().reads_submitted,
            volume.share_full(),
            volume.waiting.members(),
            volume.waiting.shares(second.slot)
        ),
        (1, true, 1, false),
        "the waiting pass submitted the first read, which filled the share, and made no attempt of the second"
    );
    control.tick(8);
    volume.poll_terminals(0, &out);
    assert!(
        !volume.share_full(),
        "the first read's terminal freed the share"
    );
    let later = volume
        .read_raw(&records[2].read, u64::MAX)
        .expect("admitted");
    assert_eq!(
        (volume.report().reads_submitted, volume.waiting.members()),
        (1, 2),
        "the later read waits behind the read that waited through the full share"
    );
    volume.poll_storage_prepared(0, &mut out);
    assert_eq!(dones(&mut out), [(first, ReadStatus::Complete)]);
    assert_eq!(volume.report().reads_submitted, 2);
    assert_eq!(
        volume.waiting.next(0, volume.reads.len()),
        Some(later.slot),
        "the tick submitted the waiting read {second:?}"
    );
}

/// A read that waits with no mark takes a command within two freed commands of a long read that is granted at each of its terminals, in the owner's order: the terminals, the grant, the tick.
/// The long read's next command fills the share of one command in each tick's scan, after which the waiting pass makes no attempt; the terminals call that finds the share full marks the waiting read, so the long read's next command joins the waiting set behind it and the waiting pass serves the two in slot order from its cursor.
#[test]
fn an_unmarked_waiting_read_submits_within_two_freed_commands_of_a_long_read_granted_at_each_terminal()
 {
    let storage = storage_shared(2, 1);
    let arena = arena_with(4, 1);
    let (mut volume, control) = attach(&storage, &arena, TICK);
    let long = record(0, 0, 6 * CHUNK, SESSION, 1);
    let short = record(40, 0, CHUNK, SESSION, 2);
    place(&storage, &control, &long);
    place(&storage, &control, &short);
    let op = volume.read_raw(&long.read, u64::MAX).expect("admitted");
    control.tick(8);
    let mut out = Vec::with_capacity(16);
    volume.poll_terminals(0, &out);
    control.refuse_next(queue_full());
    let waiting = volume.read_raw(&short.read, u64::MAX).expect("admitted");
    assert_eq!(volume.grant_read(op), Ok(Grant::Added));
    volume.poll_storage_prepared(0, &mut out);
    out.clear();
    assert_eq!(
        (
            volume.report().reads_submitted,
            volume.share_full(),
            volume.waiting.members(),
            volume.waiting.shares(waiting.slot)
        ),
        (2, true, 1, false),
        "the long read's next command filled the share and the short read waits with no mark"
    );
    for _ in 0..2 {
        control.tick(8);
        volume.poll_terminals(0, &out);
        assert_eq!(volume.grant_read(op), Ok(Grant::Added));
        volume.poll_storage_prepared(0, &mut out);
        out.clear();
    }
    assert_eq!(
        volume.waiting.next(0, volume.reads.len()),
        Some(op.slot),
        "the short read {waiting:?} took one of the two freed commands and the long read waits for its next"
    );
    assert_eq!(
        (volume.report().reads_submitted, volume.waiting.members()),
        (4, 1)
    );
}

/// A tick that takes the terminal of a full share itself gives the freed command to a read that waits with no mark, ahead of a kept grant's next command that the same tick reaches in its scan.
/// The tick finds every command of the share held before it takes the terminal, which marks the waiting read, so the long read's next command joins the waiting set behind it and the waiting pass submits the first of the two from its cursor.
#[test]
fn an_unmarked_waiting_read_takes_the_command_a_tick_frees_from_a_full_share_ahead_of_a_kept_grant()
{
    let storage = storage_shared(2, 1);
    let arena = arena_with(4, 1);
    let (mut volume, control) = attach(&storage, &arena, TICK);
    let long = record(0, 0, 6 * CHUNK, SESSION, 1);
    let short = record(40, 0, CHUNK, SESSION, 2);
    place(&storage, &control, &long);
    place(&storage, &control, &short);
    control.refuse_next(queue_full());
    let waiting = volume.read_raw(&short.read, u64::MAX).expect("admitted");
    let op = volume.read_raw(&long.read, u64::MAX).expect("admitted");
    assert_eq!(volume.grant_read(op), Ok(Grant::Added));
    assert_eq!(
        (
            volume.report().reads_submitted,
            volume.share_full(),
            volume.waiting.members(),
            volume.waiting.shares(waiting.slot)
        ),
        (1, true, 1, false),
        "the long read holds the one command with a kept grant and the short read waits with no mark"
    );
    control.tick(8);
    let mut out = Vec::with_capacity(16);
    let tick = volume.poll_storage(0, &mut out);
    assert_eq!(
        (tick.terminals, tick.submitted, volume.waiting.members()),
        (1, 1, 1),
        "the tick took the long read's terminal and one of the two reads took the freed command"
    );
    assert_eq!(
        volume.waiting.next(0, volume.reads.len()),
        Some(op.slot),
        "the waiting pass submitted the short read {waiting:?}, the first from its cursor"
    );
}

/// A read that reaches its next command in the tick's scan while another read waits for the share joins the waiting set, and the waiting pass gives the freed command to the first of the two from its cursor.
#[test]
fn a_kept_grant_in_the_scan_waits_behind_a_read_that_waits_for_the_share() {
    for (first, served) in [(1, 1), (0, 0)] {
        let storage = storage_shared(3, 1);
        let arena = arena_with(3, 1);
        let (mut volume, control) = attach(&storage, &arena, TICK);
        let long = record(0, 0, 6 * CHUNK, SESSION, 1);
        let short = record(40, 0, CHUNK, SESSION, 2);
        place(&storage, &control, &long);
        place(&storage, &control, &short);
        let ops = [
            volume.read_raw(&long.read, u64::MAX).expect("admitted"),
            volume.read_raw(&short.read, u64::MAX).expect("admitted"),
        ];
        assert_eq!(volume.grant_read(ops[0]), Ok(Grant::Added));
        assert_eq!(
            (ops[0].slot, ops[1].slot, volume.waiting.members()),
            (0, 1, 1),
            "the short read waits for the share and the long read keeps its grant"
        );
        control.tick(8);
        let mut out = Vec::with_capacity(16);
        volume.poll_terminals(0, &out);
        volume.waiting_cursor = first;
        volume.poll_storage_prepared(0, &mut out);
        assert_eq!(
            (volume.report().reads_submitted, volume.waiting.members()),
            (2, 1),
            "one of the two reads took the freed command, cursor {first}"
        );
        assert_eq!(
            volume.waiting.next(0, volume.reads.len()),
            Some(ops[1 - served].slot),
            "the waiting pass submitted the first of the two from cursor {first}"
        );
    }
}

/// A command ahead that a hand-off would submit while another read waits for the share joins the waiting set, and the waiting pass gives the freed command to the first of the two from its cursor.
#[test]
fn a_hand_off_s_command_ahead_waits_behind_a_read_that_waits_for_the_share() {
    let storage = storage_shared_reading_ahead(3, 2);
    let arena = arena_with(4, 1);
    let (mut volume, control) = attach(&storage, &arena, TICK);
    let long = record(0, 0, 6 * CHUNK, SESSION, 1);
    let short = record(40, 0, CHUNK, SESSION, 2);
    place(&storage, &control, &long);
    place(&storage, &control, &short);
    let op = volume.read_raw(&long.read, u64::MAX).expect("admitted");
    assert_eq!(volume.grant_read(op), Ok(Grant::Added));
    control.hold(last_submitted(&control));
    let waiting = volume.read_raw(&short.read, u64::MAX).expect("admitted");
    assert_eq!(volume.grant_read(op), Ok(Grant::Added));
    assert_eq!(
        (
            volume.report().reads_ahead,
            volume.report().reads_submitted,
            volume.waiting.members()
        ),
        (1, 2, 1),
        "the long read holds both commands with a kept grant and the short read waits for the share"
    );
    control.tick(8);
    let mut out = Vec::with_capacity(16);
    volume.poll_terminals(0, &out);
    volume.waiting_cursor = waiting.slot;
    volume.poll_storage_prepared(0, &mut out);
    assert_eq!(
        (
            volume.report().reads_ahead,
            volume.report().reads_submitted,
            volume.waiting.members()
        ),
        (1, 3, 1),
        "the freed command went to the waiting read and the command ahead waits"
    );
    assert_eq!(
        volume.waiting.next(0, volume.reads.len()),
        Some(op.slot),
        "the long read waits for its command ahead"
    );
}

/// With a free command for each, a read that defers its next command in the scan and the read it defers behind both submit in that call.
#[test]
fn a_deferred_kept_grant_submits_in_its_call_when_the_share_has_room_for_both() {
    let storage = storage_shared(3, 2);
    let arena = arena_with(4, 1);
    let (mut volume, control) = attach(&storage, &arena, TICK);
    let long = record(0, 0, 6 * CHUNK, SESSION, 1);
    let shorts = [
        record(40, 0, CHUNK, SESSION, 2),
        record(50, 0, CHUNK, SESSION, 3),
    ];
    place(&storage, &control, &long);
    for placed in &shorts {
        place(&storage, &control, placed);
    }
    let op = volume.read_raw(&long.read, u64::MAX).expect("admitted");
    volume
        .read_raw(&shorts[0].read, u64::MAX)
        .expect("admitted");
    volume
        .read_raw(&shorts[1].read, u64::MAX)
        .expect("admitted");
    assert_eq!(volume.grant_read(op), Ok(Grant::Added));
    assert_eq!(
        (volume.report().reads_submitted, volume.waiting.members()),
        (2, 1),
        "the second short read waits for the share"
    );
    let mut out = Vec::with_capacity(16);
    let mut tick = None;
    turn_until(|| {
        let mut step_disk = || control.tick(8);
        let mut poll = || tick = Some(volume.poll_storage(0, &mut out));
        round(&mut [
            Act::new(Actor::Disk(0), &mut step_disk),
            Act::new(Actor::Volume(0), &mut poll),
        ]);
        tick.is_some_and(|tick| tick.terminals > 0)
    });
    let tick = tick.expect("the round polled the volume");
    assert_eq!(
        (tick.terminals, tick.submitted, volume.waiting.members()),
        (2, 2, 0),
        "both terminals freed a command, and the waiting read and the long read's next command both submitted"
    );
}
