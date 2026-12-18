//! The volume's eight command slots comprise a read share of three, a metadata slot, and a write share of four. When reads and metadata are idle, the volume admits seven writes and reserves one slot for a read.

use super::super::checkpoint::PossiblyNamed;
use super::super::device::sim::{Fault, SimControl};
use super::super::device::{DeviceStatus, IO_UNIT, PoolKind, Refusal};
use super::super::volume_fixture::step;
use super::attach::Bound;
use super::placement_tests::default_prefix_layout;
use super::volume_tests::{
    CHUNK, DEPTH, SESSION, TICK, TestVolume, arena_with, attach, last_submitted, place, record,
    storage_shared, write, write_set,
};
use super::{ReadEvent, ReadOp, ReadStatus};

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
        assert!(
            !volume.share_full(),
            "a freed borrowed slot returns to the reads"
        );
    }
    control.release(held.pop().expect("a held write"));
    step(&mut volume, &control, &mut out);
    assert_eq!(volume.write_room(), 1);
    assert!(!volume.share_full(), "no write holds a read slot");
    assert!(out.is_empty(), "the held read delivered {out:?}");
}

/// A read stays live between commands, so `write_room()` remains limited to `write_share() + METADATA` even when all read slots are free.
#[test]
fn a_live_read_between_commands_keeps_the_room_to_the_write_and_metadata_shares() {
    let storage = storage_shared(READS, READS);
    let arena = arena_with(4, 9);
    let (mut volume, control) = attach(&storage, &arena, TICK);
    let record = record(3, 0, 4 * CHUNK, SESSION, 1);
    place(&storage, &control, &record);
    let op = volume.read_raw(&record.read, u64::MAX).expect("admitted");
    let mut out = Vec::with_capacity(16);
    let delivered = (0..8).any(|_| {
        step(&mut volume, &control, &mut out);
        let chunk = (out.iter())
            .any(|event| matches!(event, ReadEvent::Chunk { op: read, .. } if *read == op));
        out.clear();
        chunk
    });
    assert!(delivered, "the read's first command delivered a chunk");
    assert_eq!(volume.read_free, READS, "the read holds no command");
    let shares = volume.write_share() + METADATA;
    assert_eq!(volume.write_room(), shares, "a live read ends the lending");
    let mut reservations = Vec::new();
    for _ in 0..shares {
        let (reservation, set) = write_set(&storage, &mut volume, 1);
        let buffer = arena.acquire(PoolKind::ReceiveWrite).expect("free");
        write(&mut volume, set, buffer, 0).expect("room");
        control.hold(last_submitted(&control));
        reservations.push(reservation);
    }
    let (reservation, late) = write_set(&storage, &mut volume, 1);
    reservations.push(reservation);
    let buffer = arena.acquire(PoolKind::ReceiveWrite).expect("free");
    let (_, refusal) = write(&mut volume, late, buffer, 0).expect_err("no room");
    assert_eq!(refusal, Refusal::TableFull { abandoned: 0 });
    assert_eq!(volume.table_report().free_slots, READS);
    assert!(!volume.share_full());
}

/// When a write in a lent read slot fails, only its set fails. The other sets reach `is_ready()`, `write_held` returns to zero, and `write_room()` returns to `idle`.
#[test]
fn a_failed_write_in_a_lent_slot_fails_its_set_and_returns_the_slot() {
    let storage = storage_shared(READS, READS);
    let arena = arena_with(4, 9);
    let (mut volume, control) = attach(&storage, &arena, TICK);
    let idle = volume.write_room();
    let (mut sets, mut tokens, mut reservations) = (Vec::new(), Vec::new(), Vec::new());
    for _ in 0..idle {
        let (reservation, set) = write_set(&storage, &mut volume, 1);
        let buffer = arena.acquire(PoolKind::ReceiveWrite).expect("free");
        write(&mut volume, set, buffer, 0).expect("room");
        let token = last_submitted(&control);
        control.hold(token);
        sets.push(set);
        tokens.push(token);
        reservations.push(reservation);
    }
    let lent = *tokens.last().expect("a write");
    control.fault(lent, Fault::Status(DeviceStatus::Kernel(-5)));
    for token in &tokens {
        control.release(*token);
    }
    let mut out = Vec::with_capacity(16);
    for _ in 0..4 {
        step(&mut volume, &control, &mut out);
    }
    let ended: Vec<_> = (sets.iter())
        .map(|set| volume.write_progress(*set).expect("live"))
        .map(|progress| (progress.failed, progress.is_ready()))
        .collect();
    let mut expected = vec![(false, true); idle as usize - 1];
    expected.push((true, false));
    assert_eq!(ended, expected, "only the lent write's set fails");
    assert_eq!((volume.write_held, volume.write_room()), (0, idle));
}

/// The device clock at which the gray delay releases the first held write; each later write waits one `STEP` more.
const UNTIL: u64 = 1_000;

const STEP: u64 = 10;

/// Reads admitted on the first turn, behind the writes that fill the idle room; one newcomer arrives on each later turn.
const FIRST: usize = 3;

const NEWCOMERS: usize = 12;

#[derive(Debug, Clone, Copy, PartialEq)]
struct Arrival {
    op: ReadOp,
    at: u64,
    /// Whether the read share was full or a read waited for it when the read arrived.
    behind: bool,
    /// `marked` records whether the admitted read carries a wait mark for the read share.
    marked: bool,
}

#[derive(Debug, Default)]
struct Delayed {
    idle: u32,
    share: u32,
    arrivals: Vec<Arrival>,
    firsts: Vec<(ReadOp, u64)>,
    ends: Vec<(ReadOp, u64, ReadStatus)>,
    in_flight: Vec<(u64, u32)>,
    /// The clock and `write_held` when the staged metadata command reached the device.
    journal: Option<(u64, u32)>,
    refused: u64,
    /// Whether a set was ready ahead of `UNTIL`.
    early: bool,
    /// Every set ready, `write_held` and `write_room()` at the history's end.
    settled: (bool, u32, u32),
}

/// Within one owner turn, newcomers see terminal updates before storage preparation runs.
fn turn_at<'a>(
    volume: &mut TestVolume<'_, 'a>,
    control: &SimControl,
    now: u64,
    out: &mut Vec<ReadEvent<'a>>,
    arrive: impl FnOnce(&mut TestVolume<'_, 'a>),
) {
    control.advance_to(now);
    control.tick(64);
    volume.poll_terminals(now, out);
    arrive(volume);
    let _ = volume.poll_storage_prepared(now, out);
}

fn delayed_history() -> Delayed {
    let storage = storage_shared((FIRST + NEWCOMERS) as u32, READS);
    let arena = arena_with((FIRST + NEWCOMERS) as u32, 9);
    let (mut volume, control) = attach(&storage, &arena, TICK);
    let mut seen = Delayed {
        idle: volume.write_room(),
        share: volume.write_share(),
        ..Delayed::default()
    };
    let (mut sets, mut reservations) = (Vec::new(), Vec::new());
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
    let refused = volume.report().reads_refused;
    let records: Vec<_> = (0..(FIRST + NEWCOMERS) as u64)
        .map(|at| record(10 * at, 0, CHUNK, SESSION, at + 1))
        .collect();
    for record in &records {
        place(&storage, &control, record);
    }
    let mut out = Vec::with_capacity(64);
    let (mut next, mut bound) = (0, 0);
    for turn in 0..2 * UNTIL / STEP {
        let now = turn * STEP;
        let arriving = if turn == 0 { FIRST } else { 1 };
        let arrivals = &mut seen.arrivals;
        turn_at(&mut volume, &control, now, &mut out, |volume| {
            for record in records.iter().skip(next).take(arriving) {
                let behind = volume.share_full() || volume.waiting.share();
                let op = volume
                    .read_raw(&record.read, now + UNTIL)
                    .expect("admitted");
                let marked = volume.waiting.shares(op.slot);
                arrivals.push(Arrival {
                    op,
                    at: now,
                    behind,
                    marked,
                });
                next += 1;
            }
        });
        for event in out.drain(..) {
            if let ReadEvent::Done { op, status, .. } = event {
                seen.ends.push((op, now, status));
            }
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
        let ready =
            |set: &super::WriteSet| volume.write_progress(*set).is_some_and(|p| p.is_ready());
        seen.early |= now < UNTIL && sets.iter().any(ready);
    }
    seen.refused = volume.report().reads_refused - refused;
    let ready = (sets.iter()).all(|set| volume.write_progress(*set).is_some_and(|p| p.is_ready()));
    seen.settled = (ready, volume.write_held, volume.write_room());
    drop(reservations);
    seen
}

/// Newcomers see terminal updates before storage preparation runs. Staggered write releases expose the order in which waiting reads bind their first tokens and the writes still held when the staged metadata command submits.
#[test]
fn reads_behind_delayed_lent_writes_take_the_kept_slot_in_arrival_order() {
    let seen = delayed_history();
    let depth = u32::from(DEPTH);
    assert_eq!(
        (seen.idle, seen.share),
        (depth - 1, depth - READS - METADATA),
        "the idle room lends every read slot but one"
    );
    let arrived: Vec<_> = seen.arrivals.iter().map(|arrival| arrival.op).collect();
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
        (seen.arrivals.iter()).all(|arrival| arrival.marked == arrival.behind),
        "a read that arrives at a full share or behind a waiting read waits marked: {seen:?}"
    );
    assert!(
        (seen.arrivals.iter().skip(1)).all(|arrival| arrival.behind),
        "every read after the first arrives behind the held writes and a waiting read: {seen:?}"
    );
    assert_eq!(seen.refused, 0, "no read reaches a table refusal: {seen:?}");
    assert_eq!(seen.ends.len(), seen.arrivals.len());
    for &(op, at, status) in &seen.ends {
        let arrival = seen
            .arrivals
            .iter()
            .find(|arrival| arrival.op == op)
            .unwrap();
        assert_eq!(status, ReadStatus::Complete, "{op:?}: {seen:?}");
        assert!(at < arrival.at + UNTIL, "{op:?} ends before its deadline");
    }
    let lent = seen.idle - seen.share - METADATA;
    assert_eq!(
        seen.journal,
        Some((UNTIL + u64::from(lent) * STEP, seen.share + METADATA - 1)),
        "the metadata command waits for {} write terminals: {seen:?}",
        lent + 1
    );
    assert!(
        !seen.early,
        "no set is ready while its write is held: {seen:?}"
    );
    assert_eq!(seen.settled, (true, 0, seen.idle), "{seen:?}");
}
