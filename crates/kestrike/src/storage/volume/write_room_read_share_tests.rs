//! The volume has a command table of eight slots: three for reads, one for the metadata command, and a write
//! share of four. The simulated device holds each submitted command, keeping its slot occupied until release.

use super::super::device::{IO_UNIT, PoolKind, Refusal};
use super::super::volume_fixture::step;
use super::volume_tests::{
    CHUNK, DEPTH, SESSION, TICK, arena_with, attach, last_submitted, place, record, storage_shared,
    write, write_set,
};

/// Table slots of the read share: the storage's read commands.
const READS: u32 = 3;

/// With no read live and no metadata command staged, the writes take the write share, the metadata slot and two of
/// the three read slots, and the next write refuses `TableFull` with one table slot free. A read that arrives then
/// submits its first command into that slot. While the read is live the room excludes the read share, the two free
/// read slots included: the writes above the write and metadata shares end and no write takes their place, and
/// the room opens again only once the writes hold fewer slots than those two shares.
#[test]
fn writes_take_every_idle_read_slot_but_one_and_a_live_read_ends_the_lending() {
    let storage = storage_shared(READS, READS);
    let arena = arena_with(4, 9);
    let (mut volume, control) = attach(&storage, &arena, TICK);
    let depth = u32::from(DEPTH);
    assert_eq!(volume.write_share(), depth - READS - 1);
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
    assert!(out.is_empty(), "the held read delivered {out:?}");
}
