//! The volume's eight command slots comprise a read share of three, a metadata slot, and a write share of four. When reads and metadata are idle, the volume admits seven writes and reserves one slot for a read.

use super::super::checkpoint::PossiblyNamed;
use super::super::device::sim::SimControl;
use super::super::device::{IO_UNIT, PoolKind, Refusal};
use super::super::volume_fixture::step;
use super::attach::Bound;
use super::placement_tests::default_prefix_layout;
use super::volume_tests::{
    CHUNK, DEPTH, SESSION, TICK, TestVolume, arena_with, attach, last_submitted, place, record,
    storage_shared, write, write_set,
};
use super::{ReadEvent, ReadOp, ReadStatus};
use crate::sim::round::{Act, Actor, round};

const READS: u32 = 3;

const METADATA: u32 = 1;

/// With reads and metadata idle, writes can borrow the metadata slot and two read slots. The volume refuses the eighth write with `TableFull` and admits a read in the remaining slot. While that read is live, `write_room()` becomes positive only when fewer than five writes remain.
#[test]
fn writes_take_every_idle_read_slot_but_one_and_a_live_read_ends_the_lending() {
    let storage = storage_shared(READS, READS);
    let arena = arena_with(4, 9);
    let (mut volume, control) = attach(&storage, &arena, TICK);
    let depth = u32::from(DEPTH);
    assert_eq!(volume.write_share(), depth - READS - METADATA);
    assert_eq!(volume.write_room(), depth - 1);
    let mut held = Vec::new();
    let mut reservations = Vec::new();
    for _ in 0..depth - 1 {
        let (reservation, set) = write_set(&storage, &mut volume, 1);
        let buffer = arena.acquire(PoolKind::ReceiveWrite).expect("free");
        let written = write(&mut volume, set, buffer, 0).map_err(|(_, refusal)| refusal);
        assert_eq!(written, Ok(IO_UNIT as u32));
        let token = last_submitted(&control);
        control.hold(token);
        held.push(token);
        reservations.push(reservation);
    }
    assert_eq!(volume.write_room(), 0);
    assert_eq!(volume.table_report().free_slots, 1);
    let (reservation, late) = write_set(&storage, &mut volume, 1);
    reservations.push(reservation);
    let buffer = arena.acquire(PoolKind::ReceiveWrite).expect("free");
    let (buffer, refusal) = write(&mut volume, late, buffer, 0).expect_err("no room");
    assert_eq!(refusal, Refusal::TableFull { abandoned: 0 });
    drop(buffer);

    let record = record(3, 0, CHUNK, SESSION, 1);
    place(&storage, &control, &record);
    let submitted = volume.report().reads_submitted;
    volume.read_raw(&record.read, u64::MAX).expect("admitted");
    assert_eq!(volume.report().reads_submitted, submitted + 1);
    control.hold(last_submitted(&control));
    assert_eq!(volume.table_report().free_slots, 0);
    assert!(
        volume.share_full(),
        "the read holds the one read slot the writes left"
    );

    let mut out = Vec::with_capacity(16);
    for free_slots in 1..=2 {
        control.release(held.pop().expect("a held write"));
        step(&mut volume, &control, &mut out);
        assert_eq!(volume.table_report().free_slots, free_slots);
        assert_eq!(volume.write_room(), 0);
    }
    control.release(held.pop().expect("a held write"));
    step(&mut volume, &control, &mut out);
    assert_eq!(volume.write_room(), 1);
    assert!(!volume.share_full(), "no write holds a read slot");
    assert!(out.is_empty(), "the held read delivered {out:?}");
}

/// The device clock at which the gray delay releases the first held write; each later write waits one `STEP` more.
const UNTIL: u64 = 1_000;

const STEP: u64 = 10;

fn turn_at<'a>(
    volume: &mut TestVolume<'_, 'a>,
    control: &SimControl,
    now: u64,
    out: &mut Vec<ReadEvent<'a>>,
) {
    control.advance_to(now);
    let mut tick = || control.tick(64);
    let mut poll = || {
        let _ = volume.poll_storage(now, out);
    };
    round(&mut [
        Act::new(Actor::Disk(0), &mut tick),
        Act::new(Actor::Volume(0), &mut poll),
    ]);
}

#[derive(Debug, Default)]
struct Delayed {
    idle: u32,
    share: u32,
    arrivals: Vec<(ReadOp, u64, bool)>,
    firsts: Vec<(ReadOp, u64)>,
    ends: Vec<(ReadOp, u64, ReadStatus)>,
    in_flight: Vec<(u64, u32)>,
    journal: Option<(u64, u32)>,
    refused: u64,
    settled: (bool, u32, u32),
}

fn delayed_history() -> Delayed {
    let storage = storage_shared(12, READS);
    let arena = arena_with(12, 9);
    let (mut volume, control) = attach(&storage, &arena, TICK);
    let mut seen = Delayed {
        idle: volume.write_room(),
        share: volume.write_share(),
        ..Delayed::default()
    };
    let mut sets = Vec::new();
    let mut reservations = Vec::new();
    for at in 0..u64::from(seen.idle) {
        let (reservation, set) = write_set(&storage, &mut volume, 1);
        let buffer = arena.acquire(PoolKind::ReceiveWrite).expect("free");
        write(&mut volume, set, buffer, 0).expect("room");
        control.delay(last_submitted(&control), UNTIL + at * STEP);
        sets.push(set);
        reservations.push(reservation);
    }
    let possible = PossiblyNamed::new(
        (crate::net::ownership::Shard::new(7).unwrap(), 2),
        default_prefix_layout(),
        None,
    );
    volume.stage_unit_read(&possible, (0, 0)).expect("staged");
    let staged = volume.report().metadata_submitted;
    let records: Vec<_> = (0..9)
        .map(|at| record(10 * at, 0, CHUNK, SESSION, at + 1))
        .collect();
    for record in &records {
        place(&storage, &control, record);
    }
    let mut out = Vec::with_capacity(64);
    let (mut next, mut bound) = (0, 0);
    for turn in 0..2 * UNTIL / STEP {
        let now = turn * STEP;
        turn_at(&mut volume, &control, now, &mut out);
        for event in out.drain(..) {
            if let ReadEvent::Done { op, status, .. } = event {
                seen.ends.push((op, now, status));
            }
        }
        let arriving = if turn == 0 { 3 } else { 1 };
        for record in records.iter().skip(next).take(arriving) {
            let refused = volume.report().reads_refused;
            let op = volume
                .read_raw(&record.read, now + UNTIL)
                .expect("admitted");
            seen.refused += volume.report().reads_refused - refused;
            let marked = volume.waiting.shares(op.slot);
            seen.arrivals.push((op, now, marked));
            next += 1;
        }
        let (tokens, overflow) = volume.bound_tokens();
        assert!(!overflow, "the binding record holds every token");
        for (_, owner) in &tokens[bound..] {
            if let Bound::Read { slot, generation } = *owner {
                let op = ReadOp { slot, generation };
                if !seen.firsts.iter().any(|(first, _)| *first == op) {
                    seen.firsts.push((op, now));
                }
            }
        }
        bound = tokens.len();
        seen.in_flight.push((now, READS - volume.read_free));
        if seen.journal.is_none() && volume.report().metadata_submitted > staged {
            seen.journal = Some((now, volume.write_held));
        }
    }
    let ready = (sets.iter()).all(|set| volume.write_progress(*set).is_some_and(|p| p.is_ready()));
    seen.settled = (ready, volume.write_held, volume.write_room());
    drop(reservations);
    seen
}

/// Staggered write releases let the test compare first-token binding order with read arrival order, check share marks and table refusals at admission, and count held writes when the staged metadata command submits.
#[test]
fn reads_behind_delayed_lent_writes_take_the_kept_slot_in_arrival_order() {
    let seen = delayed_history();
    let arrived: Vec<_> = seen.arrivals.iter().map(|&(op, _, _)| op).collect();
    let first: Vec<_> = seen.firsts.iter().map(|&(op, _)| op).collect();
    assert_eq!(first, arrived, "first commands in arrival order: {seen:?}");
    assert!(
        seen.firsts.iter().all(|&(_, at)| at < UNTIL),
        "every first command while the writes are held: {seen:?}"
    );
    assert!(
        (seen.in_flight.iter()).all(|&(at, reads)| at >= UNTIL || reads <= 1),
        "one read command at a time behind the held writes: {seen:?}"
    );
    assert!(
        (seen.arrivals.iter().skip(1)).all(|&(_, at, marked)| marked || at > 0),
        "each read refused at the full share waits marked: {seen:?}"
    );
    assert_eq!(seen.refused, 0, "no read reaches a table refusal: {seen:?}");
    assert_eq!(seen.ends.len(), seen.arrivals.len());
    for &(op, at, status) in &seen.ends {
        let arrival = seen
            .arrivals
            .iter()
            .find(|(read, _, _)| *read == op)
            .unwrap();
        assert_eq!(status, ReadStatus::Complete, "{op:?}: {seen:?}");
        assert!(at < arrival.1 + UNTIL, "{op:?} ends before its deadline");
    }
    let terminals = seen.idle - (seen.share + METADATA) + 1;
    assert_eq!(
        seen.journal,
        Some((
            UNTIL + u64::from(terminals - 1) * STEP,
            seen.share + METADATA - 1
        )),
        "the metadata command waits for {terminals} write terminals: {seen:?}"
    );
    assert_eq!(seen.settled, (true, 0, seen.idle), "{seen:?}");
}
