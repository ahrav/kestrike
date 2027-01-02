//! These tests use adjacent extent reservations to exercise `write_join` on the simulated device.

use std::cell::Cell;
use std::panic::{AssertUnwindSafe, catch_unwind};
use std::rc::Rc;

use super::super::ExtentReservation;
use super::super::device::sim::{Captured, Fault, Unwind};
use super::super::device::{
    DeviceStatus, Disk, IO_UNIT, Operation, PoolKind, Refusal, RefusalReason, SubmitRefusal,
};
use super::super::owner::Storage;
use super::super::readiness::State as Readiness;
use super::super::test_platform::TestPlatform;
use super::super::volume_fixture::{device_byte, pools_on};
use super::authority::ServingClock;
use super::authority_tests::Clock;
use super::volume_tests::{
    CHUNK, DEPTH, SESSION, TICK, TestVolume, arena_with, attach, attach_shaped, device_granting,
    place, record, storage_changed, storage_for_shape, write_set,
};
use super::write::WriteSet;
use super::{AttachError, ReadEvent, ReadStatus, TickConfig, Volume};
use crate::failover::serving::Operation as Admitted;
use crate::storage::AttachShape;
use crate::storage::device::sim::SimControl;

const JOIN: u32 = 16384;
const UNIT: u32 = IO_UNIT as u32;

fn joined_storage(join: u32) -> Storage<TestPlatform> {
    storage_changed(1, |volume| volume.write_join = join).expect("valid")
}

fn full_joined_storage(join: u32) -> Storage<TestPlatform> {
    storage_changed(1, |volume| {
        volume.write_join = join;
        volume.hold_full = true;
    })
    .expect("valid")
}

pub(super) fn adjacent<'s, D: Disk>(
    storage: &'s Storage<TestPlatform>,
    volume: &mut Volume<'s, '_, TestPlatform, D>,
    units: &[u32],
) -> Vec<(ExtentReservation<'s, TestPlatform>, WriteSet)> {
    let sets: Vec<_> = (units.iter())
        .map(|&units| write_set(storage, volume, units))
        .collect();
    for pair in sets.windows(2) {
        let (before, after) = (pair[0].0.locator(), pair[1].0.locator());
        assert_eq!(
            before.start_unit() + u64::from(before.len_units()),
            after.start_unit(),
            "premise: consecutive reservations are adjacent"
        );
    }
    sets
}

pub(super) fn paint(index: usize) -> u8 {
    0x11 * (index as u8 + 1)
}

pub(super) fn segment<'a, D: Disk>(
    volume: &mut Volume<'_, 'a, TestPlatform, D>,
    arena: &'a crate::storage::BufferArena<TestPlatform>,
    set: WriteSet,
    index: usize,
    units: u32,
) -> Result<(), Refusal> {
    let mut buffer = arena
        .acquire(PoolKind::ReceiveWrite)
        .expect("a free buffer");
    buffer.bytes_mut()[..(units * UNIT) as usize].fill(paint(index));
    volume
        .write_at(set, buffer, 0)
        .map_err(|(_, refusal)| refusal)
}

fn last_unit<'a>(
    volume: &mut TestVolume<'_, 'a>,
    arena: &'a crate::storage::BufferArena<TestPlatform>,
    set: WriteSet,
    index: usize,
    offset: u32,
) -> Result<(), Refusal> {
    let mut buffer = arena
        .acquire(PoolKind::ReceiveWrite)
        .expect("a free buffer");
    buffer.bytes_mut()[..IO_UNIT].fill(paint(index));
    volume
        .write_at(set, buffer, offset)
        .map_err(|(_, refusal)| refusal)
}

pub(super) fn accepted_writes(control: &SimControl) -> Vec<(u64, u32)> {
    let capture = control.capture();
    assert!(!capture.overflow, "premise: the capture holds every event");
    (capture.events.iter())
        .filter_map(|event| match event {
            Captured::Submitted {
                operation: Operation::Write,
                device,
                ..
            } => Some((device.start(), device.byte_len())),
            _ => None,
        })
        .collect()
}

/// `census` independently computes the expected value of `write_held`.
fn census<D: Disk>(volume: &Volume<'_, '_, TestPlatform, D>) -> u32 {
    let mapped = (volume.tokens.iter().flatten())
        .filter(|mapped| {
            matches!(
                mapped.owner,
                super::attach::Owner::Write { .. } | super::attach::Owner::Run(_)
            )
        })
        .count() as u32;
    volume.open_runs.len() as u32 + mapped + volume.unwound_writes
}

fn held_matches_census<D: Disk>(volume: &Volume<'_, '_, TestPlatform, D>, step: &str) {
    assert_eq!(volume.write_held, census(volume), "{step}: write_held");
}

fn slot_refs(
    storage: &Storage<TestPlatform>,
    reservation: &ExtentReservation<'_, TestPlatform>,
) -> usize {
    let pool = storage.live_pool().expect("live");
    super::super::word::refs(pool.word(reservation.id().slot_index()))
}

fn poll<'a>(volume: &mut TestVolume<'_, 'a>, out: &mut Vec<ReadEvent<'a>>) {
    out.clear();
    volume.poll_storage(0, out);
}

#[test]
fn adjacent_segments_append_and_prepend_into_one_command_of_at_most_the_join() {
    let storage = joined_storage(JOIN);
    let arena = arena_with(4, 8);
    let (mut volume, control) = attach(&storage, &arena, TICK);
    let sets = adjacent(&storage, &mut volume, &[1, 1, 1, 1, 1]);
    control.clear_capture();
    for index in [1, 2, 0, 3, 4] {
        assert_eq!(
            segment(&mut volume, &arena, sets[index].1, index, 1),
            Ok(())
        );
        held_matches_census(&volume, "a segment taken");
    }
    assert_eq!(
        (volume.open_runs.len(), volume.write_held),
        (2, 2),
        "four members fill the join and the fifth opens a second run"
    );
    assert_eq!(accepted_writes(&control), [], "no command before the flush");
    for (index, (reservation, set)) in sets.iter().enumerate() {
        let progress = volume.write_progress(*set).expect("live");
        assert_eq!(
            (progress.outstanding_commands, progress.submitted_units),
            (1, 1),
            "set {index}"
        );
        assert_eq!(
            slot_refs(&storage, reservation),
            1,
            "set {index} holds its right"
        );
    }
    let mut out = Vec::with_capacity(8);
    poll(&mut volume, &mut out);
    held_matches_census(&volume, "the flush");
    let first = device_byte(&storage, sets[0].0.locator()) as u64;
    assert_eq!(
        accepted_writes(&control),
        [(first, JOIN), (first + u64::from(JOIN), UNIT)],
        "one command of the join's four units and one of the fifth"
    );
    let report = volume.report();
    assert_eq!((report.writes_submitted, report.write_members), (2, 5));
    super::super::volume_fixture::settle(&mut volume, &control);
    held_matches_census(&volume, "the terminals");
    let bytes = control.device(first as usize, 5 * IO_UNIT);
    for index in 0..5 {
        let unit = &bytes[index * IO_UNIT..(index + 1) * IO_UNIT];
        assert!(
            unit.iter().all(|&byte| byte == paint(index)),
            "set {index}'s unit holds its own bytes"
        );
    }
    for (index, (reservation, set)) in sets.iter().enumerate() {
        let progress = volume.write_progress(*set).expect("live");
        assert!(progress.is_ready(), "set {index}: {progress:?}");
        assert_eq!(progress.outstanding_commands, 0);
        assert_eq!(
            slot_refs(&storage, reservation),
            0,
            "set {index}'s right ends"
        );
    }
    let report = volume.report();
    assert_eq!((report.writes_done, report.writes_failed), (2, 0));
    assert_eq!(volume.write_held, 0);
}

fn bounded_at_two_units(plant: impl FnOnce(&mut TestVolume<'_, '_>)) {
    let storage = joined_storage(2 * UNIT);
    let arena = arena_with(4, 8);
    let (mut volume, control) = attach(&storage, &arena, TICK);
    plant(&mut volume);
    let sets = adjacent(&storage, &mut volume, &[1, 1, 1]);
    control.clear_capture();
    for index in [1, 0, 2] {
        assert_eq!(
            segment(&mut volume, &arena, sets[index].1, index, 1),
            Ok(())
        );
    }
    assert_eq!(
        volume.open_runs.len(),
        2,
        "two members fill the join and the third opens a second run"
    );
    let mut out = Vec::with_capacity(8);
    poll(&mut volume, &mut out);
    let first = device_byte(&storage, sets[0].0.locator()) as u64;
    assert_eq!(
        accepted_writes(&control),
        [(first, 2 * UNIT), (first + 2 * u64::from(UNIT), UNIT)]
    );
    super::super::volume_fixture::settle(&mut volume, &control);
    held_matches_census(&volume, "the terminals");
}

#[test]
fn a_member_past_the_join_s_bytes_and_members_opens_a_second_run() {
    bounded_at_two_units(|_| {});
}

#[test]
fn a_segment_past_the_join_at_a_run_s_front_or_at_an_older_run_s_end_opens_its_own_run_whole() {
    let unit = u64::from(UNIT);
    opens_its_own_run_whole(&[2, 1], &[1, 0], &[(0, 2 * UNIT), (2 * unit, UNIT)]);
    opens_its_own_run_whole(
        &[1, 2, 1, 1],
        &[0, 3, 1],
        &[(0, 2 * UNIT), (2 * unit, UNIT), (4 * unit, UNIT)],
    );
}

fn opens_its_own_run_whole(units: &[u32], order: &[usize], writes: &[(u64, u32)]) {
    let storage = joined_storage(2 * UNIT);
    let arena = arena_with(4, 8);
    let (mut volume, control) = attach(&storage, &arena, TICK);
    let sets = adjacent(&storage, &mut volume, units);
    control.clear_capture();
    for &index in order {
        assert_eq!(
            segment(&mut volume, &arena, sets[index].1, index, units[index]),
            Ok(())
        );
    }
    assert_eq!(
        volume.open_runs.len(),
        order.len(),
        "{units:?}: the two-unit segment opens a run of its own"
    );
    let mut out = Vec::with_capacity(8);
    poll(&mut volume, &mut out);
    held_matches_census(&volume, "the flush");
    super::super::volume_fixture::settle(&mut volume, &control);
    let first = device_byte(&storage, sets[0].0.locator()) as u64;
    assert_eq!(
        accepted_writes(&control),
        Vec::from_iter(writes.iter().map(|&(at, len)| (first + at, len))),
        "{units:?}: the runs go out in the order of their places, and the first takes what continues it up to the join"
    );
    for &index in order {
        let progress = volume.write_progress(sets[index].1).expect("live");
        assert!(progress.is_ready(), "{units:?}: set {index}: {progress:?}");
        let at = device_byte(&storage, sets[index].0.locator());
        let len = (units[index] * UNIT) as usize;
        assert_eq!(control.device(at, len), vec![paint(index); len]);
    }
    held_matches_census(&volume, "the terminals");
}

#[test]
#[should_panic(expected = "two members fill the join and the third opens a second run")]
fn negative_control_a_bound_past_the_join_lets_a_third_member_join_and_fails_the_bound_check() {
    bounded_at_two_units(|volume| volume.write_join = 4 * UNIT);
}

#[test]
fn a_join_takes_no_room_and_a_segment_past_a_gap_refuses_table_full_at_zero_room() {
    // The room, the join and the refused segment take two sets more than the room: nine where the device lends its read share.
    let storage = storage_changed(4, |volume| {
        volume.write_join = JOIN;
        volume.hold_full = true;
        volume.slot_count = 16;
    })
    .expect("valid");
    let arena = arena_with(4, 16);
    let (mut volume, control) = attach(&storage, &arena, TICK);
    let room = volume.write_room() as usize;
    assert!(room >= 2, "premise: the write share holds two runs");
    let mut units = vec![2; room];
    units.extend([1, 2]);
    let sets = adjacent(&storage, &mut volume, &units);
    for index in 0..room {
        assert_eq!(
            last_unit(&mut volume, &arena, sets[index].1, index, units[index] - 1),
            Ok(())
        );
        assert_eq!(volume.open_runs.len(), index + 1, "a gap opens a run");
        held_matches_census(&volume, "a run opened");
    }
    assert_eq!(volume.write_room(), 0, "premise: the runs hold every slot");
    assert_eq!(
        last_unit(&mut volume, &arena, sets[room].1, room, units[room] - 1),
        Ok(()),
        "a join at room 0"
    );
    assert_eq!(volume.open_runs.len(), room);
    held_matches_census(&volume, "the join");
    let alone = room + 1;
    let refused = last_unit(&mut volume, &arena, sets[alone].1, alone, units[alone] - 1);
    assert!(
        matches!(refused, Err(Refusal::TableFull { .. })),
        "{refused:?}"
    );
    let progress = volume.write_progress(sets[alone].1).expect("live");
    assert_eq!(
        (progress.outstanding_commands, progress.submitted_units),
        (0, 0)
    );
    assert_eq!(slot_refs(&storage, &sets[alone].0), 0, "no right installed");
    held_matches_census(&volume, "the refusal");
    control.clear_capture();
    let mut out = Vec::with_capacity(8);
    poll(&mut volume, &mut out);
    let joined = device_byte(&storage, sets[room - 1].0.locator()) as u64 + u64::from(UNIT);
    let writes = accepted_writes(&control);
    assert_eq!(writes.len(), room, "one command a run");
    assert!(
        writes.contains(&(joined, 2 * UNIT)),
        "the joined run: {writes:?}"
    );
    assert_eq!(volume.report().write_members, room as u64 + 1);
    super::super::volume_fixture::settle(&mut volume, &control);
    held_matches_census(&volume, "the terminals");
    for (index, (reservation, set)) in sets.iter().enumerate().take(room + 1) {
        let progress = volume.write_progress(*set).expect("live");
        assert_eq!(progress.completed_units, 1, "set {index}");
        assert_eq!(slot_refs(&storage, reservation), 0, "set {index}");
    }
}

#[test]
fn a_device_held_buffer_at_zero_room_is_refused_table_full_ahead_of_the_hold_assertion() {
    for join in [0, JOIN] {
        let storage = storage_changed(4, |volume| volume.write_join = join).expect("valid");
        let arena = arena_with(4, 16);
        let (mut volume, _control) = attach(&storage, &arena, TICK);
        let room = volume.write_room() as usize;
        let sets = adjacent(&storage, &mut volume, &vec![2; room + 1]);
        for (index, (_, set)) in sets.iter().enumerate().take(room) {
            assert_eq!(last_unit(&mut volume, &arena, *set, index, 1), Ok(()));
        }
        assert_eq!(
            volume.write_room(),
            0,
            "premise: join {join}: no write room"
        );
        let (reservation, set) = &sets[room];
        let before = volume.write_progress(*set);
        let buffer = arena
            .acquire(PoolKind::ReceiveWrite)
            .expect("a free buffer");
        let place = buffer.bytes().as_ptr();
        let hold =
            (buffer.source(0..IO_UNIT).expect("in range").hold()).expect("a device reference");
        assert!(buffer.device_held(), "premise: the device holds the buffer");
        let (back, refusal) = volume
            .write_at(*set, buffer, 1)
            .expect_err("refused at zero room");
        assert!(
            matches!(refusal, Refusal::TableFull { .. }),
            "join {join}: {refusal:?}"
        );
        assert_eq!(back.bytes().as_ptr(), place, "join {join}: the same buffer");
        drop(back);
        drop(hold);
        assert_eq!(volume.write_progress(*set), before, "join {join}");
        assert_eq!(slot_refs(&storage, reservation), 0, "join {join}");
        held_matches_census(&volume, "the refusal");
    }
}

#[test]
fn a_segment_under_another_token_opens_its_own_run_and_the_older_run_is_refused_at_the_flush() {
    let storage = joined_storage(JOIN);
    let arena = arena_with(4, 8);
    let (mut volume, control) = attach(&storage, &arena, TICK);
    let (older, older_set) = write_set(&storage, &mut volume, 1);
    assert_eq!(segment(&mut volume, &arena, older_set, 0, 1), Ok(()));
    volume.serve_later_tenure();
    let (newer, newer_set) = write_set(&storage, &mut volume, 1);
    assert_eq!(
        older.locator().start_unit() + 1,
        newer.locator().start_unit(),
        "premise: the newer set's range starts where the older run ends"
    );
    assert_eq!(segment(&mut volume, &arena, newer_set, 1, 1), Ok(()));
    assert_eq!(volume.open_runs.len(), 2, "another token opens a run");
    control.clear_capture();
    let mut out = Vec::with_capacity(8);
    poll(&mut volume, &mut out);
    held_matches_census(&volume, "the flush");
    let newer_start = device_byte(&storage, newer.locator()) as u64;
    assert_eq!(
        accepted_writes(&control),
        [(newer_start, UNIT)],
        "the older run is never written"
    );
    let failed = volume.write_progress(older_set).expect("live");
    assert!(
        failed.failed && failed.outstanding_commands == 0 && failed.outstanding_units == 0,
        "{failed:?}"
    );
    assert_eq!(
        volume.write_terminal_failed(older_set),
        Some(false),
        "no device fault"
    );
    assert_eq!(
        slot_refs(&storage, &older),
        0,
        "the refused member's right is released"
    );
    super::super::volume_fixture::settle(&mut volume, &control);
    assert!(volume.write_progress(newer_set).expect("live").is_ready());
    held_matches_census(&volume, "the terminal");
    assert_eq!(volume.write_held, 0);
}

#[test]
fn a_full_device_queue_keeps_the_run_and_any_other_refusal_fails_every_member() {
    let storage = joined_storage(JOIN);
    let arena = arena_with(4, 8);
    let (mut volume, control) = attach(&storage, &arena, TICK);
    let sets = adjacent(&storage, &mut volume, &[1, 1]);
    for (index, (_, set)) in sets.iter().enumerate() {
        assert_eq!(segment(&mut volume, &arena, *set, index, 1), Ok(()));
    }
    control.clear_capture();
    control.refuse_next(super::volume_tests::queue_full());
    let mut out = Vec::with_capacity(8);
    poll(&mut volume, &mut out);
    assert_eq!(
        (volume.open_runs.len(), volume.write_held),
        (1, 1),
        "a full queue keeps the run"
    );
    assert_eq!(volume.report().writes_refused, 1);
    held_matches_census(&volume, "the busy refusal");
    control.refuse_next(SubmitRefusal {
        reason: RefusalReason::InvalidRange,
        code: None,
    });
    poll(&mut volume, &mut out);
    held_matches_census(&volume, "the refusal");
    assert_eq!((volume.open_runs.len(), volume.write_held), (0, 0));
    assert_eq!(accepted_writes(&control), [], "nothing was written");
    for (index, (reservation, set)) in sets.iter().enumerate() {
        let progress = volume.write_progress(*set).expect("live");
        assert!(
            progress.failed
                && progress.outstanding_commands == 0
                && progress.outstanding_units == 0,
            "set {index}"
        );
        assert_eq!(
            volume.write_terminal_failed(*set),
            Some(true),
            "set {index}"
        );
        assert_eq!(
            slot_refs(&storage, reservation),
            0,
            "set {index}'s right ends"
        );
    }
    assert_eq!(volume.write_ends(), 2, "one end a member");
}

/// A run retained after a queue-full refusal keeps its membership and precedes later runs on retry.
#[test]
fn a_run_a_full_queue_sends_back_takes_no_member_and_its_retry_writes_it_whole() {
    let storage = joined_storage(JOIN);
    let arena = arena_with(4, 8);
    let (mut volume, control) = attach(&storage, &arena, TICK);
    let sets = adjacent(&storage, &mut volume, &[1, 1, 1]);
    for (index, (_, set)) in sets.iter().enumerate().take(2) {
        assert_eq!(segment(&mut volume, &arena, *set, index, 1), Ok(()));
    }
    control.clear_capture();
    control.refuse_next(super::volume_tests::queue_full());
    let mut out = Vec::with_capacity(8);
    poll(&mut volume, &mut out);
    assert_eq!(
        volume.open_runs.len(),
        1,
        "premise: the full queue keeps the run"
    );
    assert_eq!(segment(&mut volume, &arena, sets[2].1, 2, 1), Ok(()));
    assert_eq!(volume.open_runs.len(), 2, "the kept run takes no member");
    held_matches_census(&volume, "the later segment");
    poll(&mut volume, &mut out);
    let first = device_byte(&storage, sets[0].0.locator()) as u64;
    assert_eq!(
        accepted_writes(&control),
        [(first, 2 * UNIT), (first + 2 * u64::from(UNIT), UNIT)]
    );
    super::super::volume_fixture::settle(&mut volume, &control);
    let bytes = control.device(first as usize, 3 * IO_UNIT);
    for unit in 0..3 {
        let read = &bytes[unit * IO_UNIT..(unit + 1) * IO_UNIT];
        assert!(read.iter().all(|&byte| byte == paint(unit)), "unit {unit}");
    }
    for (index, (reservation, set)) in sets.iter().enumerate() {
        let progress = volume.write_progress(*set).expect("live");
        assert!(progress.is_ready(), "set {index}: {progress:?}");
        assert_eq!(slot_refs(&storage, reservation), 0, "set {index}");
    }
    held_matches_census(&volume, "the terminals");
}

/// A segment longer than `write_join` goes out at once as its own command, as at a join size of 0.
#[test]
fn a_segment_longer_than_the_join_is_submitted_alone_at_once() {
    let storage = joined_storage(2 * UNIT);
    let arena = arena_with(4, 8);
    let (mut volume, control) = attach(&storage, &arena, TICK);
    let (reservation, set) = write_set(&storage, &mut volume, 3);
    control.clear_capture();
    assert_eq!(segment(&mut volume, &arena, set, 0, 3), Ok(()));
    assert_eq!(volume.open_runs.len(), 0, "no run holds it");
    let start = device_byte(&storage, reservation.locator()) as u64;
    assert_eq!(accepted_writes(&control), [(start, 3 * UNIT)]);
    held_matches_census(&volume, "the submit");
    super::super::volume_fixture::settle(&mut volume, &control);
    assert!(volume.write_progress(set).expect("live").is_ready());
    assert_eq!(slot_refs(&storage, &reservation), 0);
    assert_eq!(volume.report().write_members, 1);
}

/// The set's extent starts on the volume's last payload unit and spans three, so its segment of at most the join ends past the volume.
/// The refusal returns the caller's buffer and preserves the slot reference count, the set's write progress, the open-run count, and the device's accepted writes.
#[test]
fn a_joining_segment_that_ends_past_the_volume_is_refused_out_of_capacity_with_its_buffer() {
    use super::volume_tests::{ATTEMPT, ATTEMPT_SERIAL};
    let storage = joined_storage(JOIN);
    let arena = arena_with(4, 8);
    let (mut volume, control) = attach(&storage, &arena, TICK);
    let (reservation, inside) = write_set(&storage, &mut volume, 3);
    volume.end_fill(inside);
    let last = storage.pool().descriptor().geometry.payload_units() - 1;
    let past = super::super::extent::ExtentLocator::new(last, 3).expect("a locator");
    let set = volume
        .begin_fill(reservation.id(), past, 3, &ATTEMPT, ATTEMPT_SERIAL)
        .expect("a set");
    control.clear_capture();
    let standing = |volume: &TestVolume<'_, '_>| {
        (
            volume.write_progress(set),
            volume.open_runs.len(),
            accepted_writes(&control),
            slot_refs(&storage, &reservation),
        )
    };
    let before = standing(&volume);

    let buffer = arena.acquire(PoolKind::ReceiveWrite).expect("free");
    let index = buffer.index();
    let refused = volume
        .write_at(set, buffer, 0)
        .map_err(|(buffer, refusal)| (buffer.index(), refusal));
    assert_eq!(refused, Err((index, Refusal::OutOfCapacity)));
    assert_eq!(standing(&volume), before);
    volume.end_fill(set);
    drop(reservation);
}

/// `write_at` at a nonzero join returns `ForeignArena` for another arena's buffer and preserves the set's command and unit counts and its slot right.
#[test]
fn a_segment_the_table_would_refuse_is_refused_before_its_right_is_installed() {
    let storage = joined_storage(JOIN);
    let arena = arena_with(4, 8);
    let other = arena_with(4, 8);
    let (mut volume, _control) = attach(&storage, &arena, TICK);
    let (reservation, set) = write_set(&storage, &mut volume, 1);
    let buffer = other
        .acquire(PoolKind::ReceiveWrite)
        .expect("a free buffer");
    let refused = volume
        .write_at(set, buffer, 0)
        .map_err(|(_, refusal)| refusal);
    assert_eq!(refused, Err(Refusal::ForeignArena));
    let progress = volume.write_progress(set).expect("live");
    assert_eq!(
        (progress.outstanding_commands, progress.submitted_units),
        (0, 0)
    );
    assert_eq!(slot_refs(&storage, &reservation), 0);
    assert_eq!((volume.open_runs.len(), volume.write_held), (0, 0));
}

/// At `write_join` values `0` and `JOIN`, `write_at` returns the same device-held buffer before the device-hold assertion, with `ForeignArena` for a foreign `ReceiveWrite` buffer and `ReservationBuffer` for a foreign `Reservation` buffer. Both refusals preserve write progress and slot references for both sets, `write_held`, and the sequence of member counts across `open_runs`.
#[test]
fn a_device_held_foreign_or_reservation_buffer_is_refused_ahead_of_the_hold_assertion() {
    for join in [0, JOIN] {
        let storage = joined_storage(join);
        let arena = arena_with(4, 8);
        let other = super::super::volume_fixture::pools_maintained(
            TestPlatform::heap(4096),
            (4, super::volume_tests::BUFFER),
            (8, super::volume_tests::BUFFER),
            (1, 4096),
            1,
        );
        let (mut volume, _control) = attach(&storage, &arena, TICK);
        let sets = adjacent(&storage, &mut volume, &[1, 1]);
        assert_eq!(segment(&mut volume, &arena, sets[0].1, 0, 1), Ok(()));
        let members = |volume: &TestVolume<'_, '_>| {
            (volume.open_runs.iter())
                .map(|&index| {
                    let run = &volume.runs[index as usize];
                    let sets: Vec<_> = (run.members.iter())
                        .map(|member| (member.set, member.incarnation, member.units))
                        .collect();
                    (run.start, run.len, run.token, sets)
                })
                .collect::<Vec<_>>()
        };
        let (held, runs) = (volume.write_held, members(&volume));
        let own = |volume: &TestVolume<'_, '_>| {
            (volume.open_runs.iter())
                .filter_map(|&index| volume.runs[index as usize].buffer.as_ref())
                .map(|buffer| (buffer.bytes().as_ptr(), buffer.bytes()[..IO_UNIT].to_vec()))
                .collect::<Vec<_>>()
        };
        let held_bytes = own(&volume);
        assert_eq!(
            held_bytes.len(),
            usize::from(join > 0),
            "premise: join {join}: a run holds the first segment's bytes"
        );
        let first = volume.write_progress(sets[0].1).expect("live");
        let second = volume.write_progress(sets[1].1).expect("live");
        assert_eq!(
            held, 1,
            "premise: join {join}: the first segment holds a write"
        );
        for (kind, refusal) in [
            (PoolKind::ReceiveWrite, Refusal::ForeignArena),
            (PoolKind::Reservation, Refusal::ReservationBuffer),
        ] {
            let buffer = other.acquire(kind).expect("a free buffer");
            let (identity, place) = (buffer.identity(), buffer.bytes().as_ptr());
            let hold =
                (buffer.source(0..IO_UNIT).expect("in range").hold()).expect("a device reference");
            assert!(
                buffer.device_held(),
                "premise: the {kind:?} buffer is device-held"
            );
            let (back, refused) = volume
                .write_at(sets[1].1, buffer, 0)
                .expect_err("the table's refusal");
            assert_eq!(refused, refusal, "join {join}: {kind:?}");
            assert_eq!(
                (back.kind(), back.identity(), back.bytes().as_ptr()),
                (kind, identity, place),
                "join {join}: the same buffer comes back"
            );
            assert!(
                back.belongs_to(other.pools()) && !back.belongs_to(arena.pools()),
                "join {join}: {kind:?}: the buffer of the other arena comes back"
            );
            drop(back);
            drop(hold);
            assert_eq!(
                own(&volume),
                held_bytes,
                "join {join}: {kind:?}: the run keeps its own buffer and bytes"
            );
            assert_eq!(
                volume.write_progress(sets[1].1),
                Some(second),
                "join {join}: {kind:?}"
            );
            assert_eq!(
                (
                    second.outstanding_commands,
                    second.outstanding_units,
                    second.submitted_units
                ),
                (0, 0, 0),
                "premise: join {join}: the refused set holds nothing"
            );
            assert_eq!(slot_refs(&storage, &sets[1].0), 0, "join {join}: {kind:?}");
            assert_eq!(slot_refs(&storage, &sets[0].0), 1, "join {join}: {kind:?}");
            assert_eq!(
                volume.write_progress(sets[0].1),
                Some(first),
                "join {join}: {kind:?}"
            );
            assert_eq!(
                (volume.write_held, members(&volume)),
                (held, runs.clone()),
                "join {join}: {kind:?}"
            );
            held_matches_census(&volume, "the refusal");
        }
    }
}

/// At the join, `write_at` panics on a device-held `ReceiveWrite` buffer from the volume's arena. The panic preserves the target set's `write_progress` and the volume's `write_held` count; the target slot has zero references and `open_runs` has one entry.
#[test]
fn a_device_held_buffer_of_the_volume_s_own_arena_meets_the_hold_assertion() {
    let storage = joined_storage(JOIN);
    let arena = arena_with(4, 8);
    let (mut volume, _control) = attach(&storage, &arena, TICK);
    let sets = adjacent(&storage, &mut volume, &[1, 1]);
    assert_eq!(segment(&mut volume, &arena, sets[0].1, 0, 1), Ok(()));
    let (before, held) = (volume.write_progress(sets[1].1), volume.write_held);
    let buffer = arena
        .acquire(PoolKind::ReceiveWrite)
        .expect("a free buffer");
    let hold = (buffer.source(0..IO_UNIT).expect("in range").hold()).expect("a device reference");
    assert!(
        buffer.device_held() && buffer.belongs_to(arena.pools()),
        "premise: an admissible buffer the device holds"
    );
    let panicked = catch_unwind(AssertUnwindSafe(|| {
        let _ = volume.write_at(sets[1].1, buffer, 0);
    }));
    drop(hold);
    let payload = panicked.expect_err("the hold assertion");
    let message = (payload.downcast_ref::<&str>().copied())
        .or_else(|| payload.downcast_ref::<String>().map(String::as_str))
        .unwrap_or_default();
    assert_eq!(message, "a buffer a device reads takes no device write");
    assert_eq!(volume.write_progress(sets[1].1), before);
    assert_eq!(slot_refs(&storage, &sets[1].0), 0);
    assert_eq!((volume.write_held, volume.open_runs.len()), (held, 1));
    held_matches_census(&volume, "the assertion");
}

/// At a nonzero `write_join` the write-set array holds the live fills' sets and a set for each member the run records hold.
#[test]
fn the_write_set_array_holds_a_set_for_each_member_a_run_record_holds() {
    for (join, members) in [(0, 1), (JOIN, (JOIN / UNIT) as usize)] {
        let storage = joined_storage(join);
        let arena = arena_with(4, 8);
        let (volume, _control) = attach(&storage, &arena, TICK);
        assert_eq!(
            volume.writes.len() as usize,
            storage.fill_records + volume.tokens.len() * members,
            "write_join {join}"
        );
    }
}

/// Prepending the two-unit member fills the three-unit `write_join` byte limit with only two members, so the byte limit forces the next member into a second run.
#[test]
fn members_of_several_units_join_by_their_bytes_below_the_member_bound() {
    let storage = joined_storage(3 * UNIT);
    let arena = arena_with(4, 8);
    let (mut volume, control) = attach(&storage, &arena, TICK);
    let sets = adjacent(&storage, &mut volume, &[2, 1, 1]);
    control.clear_capture();
    for (index, units) in [(1, 1), (0, 2), (2, 1)] {
        assert_eq!(
            segment(&mut volume, &arena, sets[index].1, index, units),
            Ok(())
        );
    }
    assert_eq!(
        volume.open_runs.len(),
        2,
        "the byte bound opens a second run"
    );
    let mut out = Vec::with_capacity(8);
    poll(&mut volume, &mut out);
    let first = device_byte(&storage, sets[0].0.locator()) as u64;
    assert_eq!(
        accepted_writes(&control),
        [(first, 3 * UNIT), (first + 3 * u64::from(UNIT), UNIT)]
    );
    super::super::volume_fixture::settle(&mut volume, &control);
    let bytes = control.device(first as usize, 4 * IO_UNIT);
    for (unit, owner) in [0, 0, 1, 2].into_iter().enumerate() {
        let read = &bytes[unit * IO_UNIT..(unit + 1) * IO_UNIT];
        assert!(read.iter().all(|&byte| byte == paint(owner)), "unit {unit}");
    }
    for (index, (_, set)) in sets.iter().enumerate() {
        let progress = volume.write_progress(*set).expect("live");
        assert!(progress.is_ready(), "set {index}: {progress:?}");
    }
    held_matches_census(&volume, "the terminals");
}

/// Joining requires the destination buffer to hold the combined run. If the source buffer is shorter than its segment or belongs to another arena, `write_at` returns the buffer and preserves the set's `outstanding_commands`, `submitted_units`, and slot reference count.
#[test]
fn a_buffer_too_short_for_the_run_opens_its_own_run_and_a_refused_buffer_comes_back_unchanged() {
    for prepend in [false, true] {
        let storage = joined_storage(JOIN);
        let arena = arena_with(4, 8);
        let (mut volume, control) = attach(&storage, &arena, TICK);
        let sets = adjacent(&storage, &mut volume, &[1, 1]);
        control.clear_capture();
        let (short, long) = (0, 1);
        let order = if prepend {
            [long, short]
        } else {
            [short, long]
        };
        for index in order {
            let kind = if index == short {
                PoolKind::Maintenance
            } else {
                PoolKind::ReceiveWrite
            };
            let mut buffer = arena.acquire(kind).expect("a free buffer");
            if index == short {
                assert!(
                    buffer.capacity() < 2 * IO_UNIT,
                    "premise: a one-unit buffer"
                );
            }
            buffer.bytes_mut()[..IO_UNIT].fill(paint(index));
            let set = sets[index].1;
            assert!(volume.write_at(set, buffer, 0).is_ok(), "prepend {prepend}");
        }
        assert_eq!(
            volume.open_runs.len(),
            2,
            "prepend {prepend}: no run holds both"
        );
        held_matches_census(&volume, "the two runs");
        for (index, (reservation, _)) in sets.iter().enumerate() {
            assert_eq!(
                slot_refs(&storage, reservation),
                1,
                "prepend {prepend}: set {index}"
            );
        }
        let mut out = Vec::with_capacity(8);
        poll(&mut volume, &mut out);
        assert_eq!(accepted_writes(&control).len(), 2, "prepend {prepend}");
        super::super::volume_fixture::settle(&mut volume, &control);
        for (index, (reservation, set)) in sets.iter().enumerate() {
            let progress = volume.write_progress(*set).expect("live");
            assert!(progress.is_ready(), "prepend {prepend}: set {index}");
            assert_eq!(slot_refs(&storage, reservation), 0);
        }
    }
    let storage = joined_storage(JOIN);
    let arena = arena_with(4, 8);
    let other = arena_with(4, 8);
    let (mut volume, _control) = attach(&storage, &arena, TICK);
    let sets = adjacent(&storage, &mut volume, &[1, 2]);
    assert_eq!(segment(&mut volume, &arena, sets[0].1, 0, 1), Ok(()));
    let small = arena.acquire(PoolKind::Maintenance).expect("a free buffer");
    let (back, refusal) = volume
        .write_at(sets[1].1, small, 0)
        .expect_err("a two-unit segment overruns a one-unit buffer");
    assert_eq!(
        (refusal, back.kind()),
        (Refusal::SpanTooLong, PoolKind::Maintenance)
    );
    drop(back);
    let foreign = other
        .acquire(PoolKind::ReceiveWrite)
        .expect("a free buffer");
    let (back, refusal) = volume
        .write_at(sets[1].1, foreign, 0)
        .expect_err("an appended segment of another arena");
    assert_eq!(refusal, Refusal::ForeignArena);
    assert!(
        !back.belongs_to(arena.pools()),
        "the foreign buffer comes back"
    );
    let progress = volume.write_progress(sets[1].1).expect("live");
    assert_eq!(
        (progress.outstanding_commands, progress.submitted_units),
        (0, 0)
    );
    assert_eq!(slot_refs(&storage, &sets[1].0), 0);
    assert_eq!(slot_refs(&storage, &sets[0].0), 1);
    assert_eq!(volume.runs[volume.open_runs[0] as usize].members.len(), 1);
    held_matches_census(&volume, "the refusals");
}

/// After storage withdrawal or close, the flush refuses the waiting run before submission and marks each member's set failed with `write_terminal_failed` equal to `Some(false)`.
#[test]
fn a_withdrawal_or_the_storage_cutoff_refuses_a_waiting_run_at_the_flush() {
    for close in [false, true] {
        let storage = joined_storage(JOIN);
        let arena = arena_with(4, 8);
        let (mut volume, control, sets) = joined_pair(&storage, &arena);
        if close {
            storage.close();
        } else {
            let _ = storage.withdraw();
        }
        let mut out = Vec::with_capacity(8);
        poll(&mut volume, &mut out);
        assert_eq!(accepted_writes(&control), [], "close {close}");
        every_member_failed(&storage, &volume, &sets, "the flush after the cutoff");
        for (_, set) in &sets {
            assert_eq!(
                volume.write_terminal_failed(*set),
                Some(false),
                "close {close}"
            );
        }
    }
}

/// A `DeviceGone` refusal during flush marks the volume lost, halts its metadata, and fails remaining open runs as device failures before submission.
/// Zero output capacity isolates the submit refusal as the loss signal. The single-run case checks that the flush's final submission latches the loss on refusal.
#[test]
fn a_lost_submit_at_the_flush_fails_the_runs_behind_it_as_device_failures() {
    for members in [&[0][..], &[0, 2]] {
        let storage = joined_storage(JOIN);
        let arena = arena_with(4, 8);
        let (mut volume, control) = attach(&storage, &arena, TICK);
        let sets = adjacent(&storage, &mut volume, &[1, 1, 1]);
        for &index in members {
            assert_eq!(
                segment(&mut volume, &arena, sets[index].1, index, 1),
                Ok(())
            );
        }
        let runs = members.len();
        assert_eq!(
            volume.open_runs.len(),
            runs,
            "premise: a gap opens two runs"
        );
        control.clear_capture();
        control.refuse_next(SubmitRefusal {
            reason: RefusalReason::DeviceGone,
            code: None,
        });
        let out = Vec::new();
        volume.poll_terminals(0, &out);
        assert!(
            volume.lost,
            "{runs} runs: the refused submit latches the loss"
        );
        assert!(
            halted(&storage),
            "{runs} runs: the refused submit halts the metadata"
        );
        assert_eq!(
            accepted_writes(&control),
            [],
            "no run behind the loss is submitted"
        );
        assert_eq!(
            volume.report().writes_refused,
            1,
            "the run behind the loss ends with no submit attempt"
        );
        for &index in members {
            let set = sets[index].1;
            let progress = volume.write_progress(set).expect("live");
            assert!(
                progress.failed
                    && progress.outstanding_commands == 0
                    && progress.outstanding_units == 0,
                "set {index}"
            );
            assert_eq!(volume.write_terminal_failed(set), Some(true), "set {index}");
            assert_eq!(slot_refs(&storage, &sets[index].0), 0, "set {index}");
        }
        assert_eq!((volume.open_runs.len(), volume.write_held), (0, 0));
    }
}

fn halted(storage: &Storage<TestPlatform>) -> bool {
    let pool = storage.live_pool().expect("live");
    pool.journal_words()
        .halted
        .load(std::sync::atomic::Ordering::Relaxed)
}

/// `is_lost` can report device loss before the table or volume records it. The next flush fails every member as a device failure.
#[test]
fn a_loss_read_by_the_receive_path_before_the_poll_fails_every_member_as_a_device_failure() {
    let storage = joined_storage(JOIN);
    let arena = arena_with(4, 8);
    let (mut volume, control, sets) = joined_pair(&storage, &arena);
    control.set_gone();
    assert!(volume.is_lost(), "premise: the receive path reads the loss");
    assert!(
        !volume.table.recorded_loss() && !volume.lost,
        "premise: neither the table nor the volume recorded it"
    );
    let mut out = Vec::with_capacity(8);
    poll(&mut volume, &mut out);
    assert_eq!(accepted_writes(&control), []);
    every_member_failed(&storage, &volume, &sets, "the flush behind the read");
    for (index, (_, set)) in sets.iter().enumerate() {
        assert_eq!(
            volume.write_terminal_failed(*set),
            Some(true),
            "set {index}"
        );
    }
}

/// When the driver latches device loss while refusing a submission with `QueueFull` or `InvalidRange`, the flush stops at that submission and fails both the refused run and the following run as device failures.
#[test]
fn a_loss_latched_in_a_refused_submit_of_another_reason_fails_every_run_as_a_device_failure() {
    for reason in [RefusalReason::QueueFull, RefusalReason::InvalidRange] {
        let storage = joined_storage(JOIN);
        let arena = arena_with(4, 8);
        let (mut volume, control) = attach(&storage, &arena, TICK);
        let sets = adjacent(&storage, &mut volume, &[1, 1, 1]);
        for index in [0, 2] {
            assert_eq!(
                segment(&mut volume, &arena, sets[index].1, index, 1),
                Ok(())
            );
        }
        assert_eq!(volume.open_runs.len(), 2, "premise: a gap opens two runs");
        control.clear_capture();
        control.latch_gone_at_refusal();
        control.refuse_next(SubmitRefusal { reason, code: None });
        let out = Vec::new();
        volume.poll_terminals(0, &out);
        assert!(
            control.gone(),
            "{reason:?}: premise: the refused call latched the loss"
        );
        assert!(
            volume.lost && halted(&storage),
            "{reason:?}: the flush records the loss"
        );
        assert_eq!(volume.report().writes_refused, 1, "{reason:?}");
        assert_eq!(accepted_writes(&control), [], "{reason:?}");
        for index in [0, 2] {
            let set = sets[index].1;
            let progress = volume.write_progress(set).expect("live");
            assert!(
                progress.failed
                    && progress.outstanding_commands == 0
                    && progress.outstanding_units == 0,
                "{reason:?}: set {index}"
            );
            assert_eq!(
                volume.write_terminal_failed(set),
                Some(true),
                "{reason:?}: set {index}"
            );
            assert_eq!(
                slot_refs(&storage, &sets[index].0),
                0,
                "{reason:?}: set {index}"
            );
        }
        let refused = if reason == RefusalReason::QueueFull {
            Refusal::DeviceLost
        } else {
            Refusal::Device(SubmitRefusal { reason, code: None })
        };
        assert_eq!(
            [0, 2].map(|index| volume.write_refusal(sets[index].1)),
            [Some(refused), Some(Refusal::DeviceLost)],
            "{reason:?}: the refused run saves its cause, a full queue behind the loss as the loss, and the run behind it the loss"
        );
        assert_eq!(
            (volume.open_runs.len(), volume.write_held),
            (0, 0),
            "{reason:?}"
        );
    }
}

/// With a taken terminal in `scratch`, `poll_terminals` seals the open run on a live volume and fails every open run once the table records a loss.
#[test]
fn a_flush_behind_a_taken_terminal_seals_its_runs_and_on_loss_fails_them() {
    let storage = full_joined_storage(JOIN);
    let arena = arena_with(4, 8);
    let (mut volume, control) = attach(&storage, &arena, TICK);
    let sets = adjacent(&storage, &mut volume, &[1, 1, 1]);
    assert_eq!(segment(&mut volume, &arena, sets[0].1, 0, 1), Ok(()));
    let mut out = Vec::with_capacity(8);
    poll(&mut volume, &mut out);
    assert_eq!(
        volume.report().writes_submitted,
        1,
        "premise: the first run is out"
    );
    assert_eq!(segment(&mut volume, &arena, sets[1].1, 1, 1), Ok(()));
    control.tick(64);
    volume.table.poll(&mut volume.scratch);
    assert!(
        volume.scratch.len() == 1 && !volume.table.recorded_loss(),
        "premise: a live volume holds the first run's taken terminal"
    );
    let full = Vec::new();
    volume.poll_terminals(0, &full);
    assert_eq!(
        (volume.scratch.len(), volume.open_runs.len()),
        (1, 1),
        "the flush defers behind the taken terminal"
    );
    assert_eq!(segment(&mut volume, &arena, sets[2].1, 2, 1), Ok(()));
    assert_eq!(
        volume.open_runs.len(),
        2,
        "the deferred flush sealed its run, so the adjacent segment of the next pass opens its own"
    );
    let first = volume.open_runs[0] as usize;
    assert_eq!(volume.runs[first].members.len(), 1);
    held_matches_census(&volume, "the deferred flush");
    control.set_gone();
    volume.table.poll(&mut volume.scratch);
    assert!(
        volume.scratch.len() == 1 && volume.table.recorded_loss(),
        "premise: the loss is recorded behind the same taken terminal"
    );
    volume.poll_terminals(0, &full);
    assert_eq!(
        volume.open_runs.len(),
        0,
        "the loss fails both waiting runs"
    );
    for index in [1, 2] {
        assert_eq!(
            volume.write_terminal_failed(sets[index].1),
            Some(true),
            "set {index}"
        );
        assert_eq!(slot_refs(&storage, &sets[index].0), 0, "set {index}");
    }
    held_matches_census(&volume, "the loss behind the taken terminal");
    poll(&mut volume, &mut out);
    written_behind_the_loss(&storage, &volume, &sets[0], "the terminal behind the loss");
}

/// When the table has recorded a loss and output has zero capacity, `poll_terminals` fails every open run in the same call. The taken terminal stays in `scratch`.
#[test]
fn a_lost_volume_fails_its_open_runs_behind_a_taken_terminal() {
    let storage = joined_storage(JOIN);
    let arena = arena_with(4, 8);
    let (mut volume, control) = attach(&storage, &arena, TICK);
    let sets = adjacent(&storage, &mut volume, &[1, 1, 1]);
    assert_eq!(segment(&mut volume, &arena, sets[0].1, 0, 1), Ok(()));
    let mut out = Vec::with_capacity(8);
    poll(&mut volume, &mut out);
    assert_eq!(
        volume.report().writes_submitted,
        1,
        "premise: the first run is out"
    );
    for index in [1, 2] {
        assert_eq!(
            segment(&mut volume, &arena, sets[index].1, index, 1),
            Ok(())
        );
    }
    assert_eq!(volume.open_runs.len(), 1, "premise: the later two join");
    control.tick(64);
    control.set_gone();
    volume.table.poll(&mut volume.scratch);
    assert!(
        volume.scratch.len() == 1 && volume.table.recorded_loss(),
        "premise: the poll took the first run's terminal and recorded the loss"
    );
    let full = Vec::new();
    volume.poll_terminals(0, &full);
    assert_eq!(volume.scratch.len(), 1, "the taken terminal still waits");
    assert_eq!(volume.open_runs.len(), 0, "the loss fails the waiting run");
    held_matches_census(&volume, "the flush behind the taken terminal");
    for index in [1, 2] {
        let set = sets[index].1;
        let progress = volume.write_progress(set).expect("live");
        assert!(
            progress.failed
                && progress.outstanding_commands == 0
                && progress.outstanding_units == 0,
            "set {index}"
        );
        assert_eq!(volume.write_terminal_failed(set), Some(true), "set {index}");
        assert_eq!(slot_refs(&storage, &sets[index].0), 0, "set {index}");
    }
    assert_eq!(
        volume.write_outstanding(sets[0].1),
        Some(1),
        "the first run's member waits for its taken terminal"
    );
    poll(&mut volume, &mut out);
    written_behind_the_loss(&storage, &volume, &sets[0], "the terminal behind the loss");
}

/// What a member reads once its joined command's `Written` terminal applied behind the recorded loss. On a lost device the terminal completes no unit: the member ends as a device failure, its count and its set's right are released, and the command counts failed.
fn written_behind_the_loss(
    storage: &Storage<TestPlatform>,
    volume: &TestVolume<'_, '_>,
    (reservation, set): &(ExtentReservation<'_, TestPlatform>, WriteSet),
    step: &str,
) {
    assert!(
        volume.lost && volume.scratch.is_empty(),
        "{step}: premise: the lost volume applied its taken terminal"
    );
    let progress = volume.write_progress(*set).expect("live");
    assert_eq!(
        (
            progress.completed_units,
            progress.outstanding_commands,
            progress.outstanding_units,
            progress.failed
        ),
        (0, 0, 0, true),
        "{step}: {progress:?}"
    );
    assert_eq!(volume.write_terminal_failed(*set), Some(true), "{step}");
    assert_eq!(slot_refs(storage, reservation), 0, "{step}");
    let report = volume.report();
    assert_eq!((report.writes_done, report.writes_failed), (0, 1), "{step}");
    held_matches_census(volume, step);
}
/// A segment longer than `write_join` triggers a flush that submits open runs before the segment.
#[test]
fn a_segment_longer_than_the_join_goes_out_behind_the_runs_already_waiting() {
    let storage = joined_storage(2 * UNIT);
    let arena = arena_with(4, 8);
    let (mut volume, control) = attach(&storage, &arena, TICK);
    let sets = adjacent(&storage, &mut volume, &[1, 3]);
    control.clear_capture();
    assert_eq!(segment(&mut volume, &arena, sets[0].1, 0, 1), Ok(()));
    control.refuse_next(super::volume_tests::queue_full());
    assert!(
        matches!(
            segment(&mut volume, &arena, sets[1].1, 1, 3),
            Err(Refusal::TableFull { .. })
        ),
        "the run the full queue keeps holds the longer segment back"
    );
    assert_eq!(accepted_writes(&control), [], "nothing reaches the device");
    assert_eq!(volume.open_runs.len(), 1, "the earlier run waits whole");
    assert_eq!(volume.write_outstanding(sets[1].1), Some(0));
    assert_eq!(slot_refs(&storage, &sets[1].0), 0);
    held_matches_census(&volume, "the busy flush");
    assert_eq!(segment(&mut volume, &arena, sets[1].1, 1, 3), Ok(()));
    let first = device_byte(&storage, sets[0].0.locator()) as u64;
    assert_eq!(
        accepted_writes(&control),
        [(first, UNIT), (first + u64::from(UNIT), 3 * UNIT)],
        "the waiting run first"
    );
    assert_eq!(volume.open_runs.len(), 0);
    held_matches_census(&volume, "the two submits");
    super::super::volume_fixture::settle(&mut volume, &control);
    for (index, (_, set)) in sets.iter().enumerate() {
        assert!(
            volume.write_progress(*set).expect("live").is_ready(),
            "set {index}"
        );
    }
}

#[test]
fn a_header_longer_than_the_join_is_refused_behind_its_refused_tail() {
    let storage = joined_storage(2 * UNIT);
    let arena = arena_with(4, 8);
    let (mut volume, control) = attach(&storage, &arena, TICK);
    let sets = adjacent(&storage, &mut volume, &[5]);
    let (reservation, set) = &sets[0];
    control.clear_capture();
    assert_eq!(last_unit(&mut volume, &arena, *set, 0, 4), Ok(()));
    assert_eq!(volume.open_runs.len(), 1, "premise: the tail joins a run");
    let refusal = SubmitRefusal {
        reason: RefusalReason::InvalidRange,
        code: None,
    };
    control.refuse_next(refusal);
    assert_eq!(
        segment(&mut volume, &arena, *set, 0, 4),
        Err(Refusal::Device(refusal)),
        "the header takes its tail's refusal"
    );
    assert_eq!(
        accepted_writes(&control),
        [],
        "nothing of the set reaches the device"
    );
    let progress = volume.write_progress(*set).expect("live");
    assert!(
        progress.failed
            && progress.outstanding_commands == 0
            && progress.outstanding_units == 0
            && progress.submitted_units == 1,
        "{progress:?}"
    );
    assert_eq!(slot_refs(&storage, reservation), 0);
    held_matches_census(&volume, "the refused header");
    assert_eq!(
        segment(&mut volume, &arena, *set, 0, 4),
        Err(Refusal::Device(refusal)),
        "a retried header takes the same refusal"
    );
    assert_eq!(accepted_writes(&control), []);
}

#[test]
fn a_flush_marks_the_volume_once_for_a_saved_refusal_and_not_for_a_run_a_full_queue_sends_back() {
    let storage = joined_storage(2 * UNIT);
    let arena = arena_with(4, 8);
    let (mut volume, control) = attach(&storage, &arena, TICK);
    let sets = adjacent(&storage, &mut volume, &[5]);
    let (_, set) = &sets[0];
    assert_eq!(last_unit(&mut volume, &arena, *set, 0, 4), Ok(()));
    assert_eq!(volume.open_runs.len(), 1, "premise: the tail joins a run");
    assert!(!volume.take_refusal_saved(), "a join saves no refusal");
    control.refuse_next(SubmitRefusal {
        reason: RefusalReason::QueueFull,
        code: None,
    });
    assert!(
        matches!(
            segment(&mut volume, &arena, *set, 0, 4),
            Err(Refusal::TableFull { .. })
        ),
        "premise: the header waits behind the run a full queue sent back"
    );
    assert_eq!(volume.open_runs.len(), 1, "premise: the run stays");
    assert!(
        !volume.take_refusal_saved(),
        "a run a full queue sends back saves no refusal"
    );
    let refusal = SubmitRefusal {
        reason: RefusalReason::InvalidRange,
        code: None,
    };
    control.refuse_next(refusal);
    assert_eq!(
        segment(&mut volume, &arena, *set, 0, 4),
        Err(Refusal::Device(refusal)),
        "premise: the flush ahead of the header ends the tail's run unwritten"
    );
    volume.begin_write_turn(1, 0);
    assert!(
        volume.take_refusal_saved(),
        "the flush that write_at runs marks the refusal it saved, and an owner turn that starts ahead of the take leaves the mark"
    );
    assert!(!volume.take_refusal_saved(), "the take clears the mark");
    assert_eq!(
        segment(&mut volume, &arena, *set, 0, 4),
        Err(Refusal::Device(refusal)),
        "premise: a retried header takes the saved refusal"
    );
    assert!(
        !volume.take_refusal_saved(),
        "a segment that takes a saved refusal saves none"
    );
}

/// A member appended behind a multi-unit run lands at the run's byte length.
#[test]
fn a_member_appended_behind_a_multi_unit_run_lands_at_its_byte_offset() {
    let storage = joined_storage(4 * UNIT);
    let arena = arena_with(4, 8);
    let (mut volume, control) = attach(&storage, &arena, TICK);
    let sets = adjacent(&storage, &mut volume, &[1, 2, 1]);
    control.clear_capture();
    for (index, units) in [(0, 1), (1, 2), (2, 1)] {
        assert_eq!(
            segment(&mut volume, &arena, sets[index].1, index, units),
            Ok(())
        );
    }
    assert_eq!(volume.open_runs.len(), 1, "three members fill the join");
    let mut out = Vec::with_capacity(8);
    poll(&mut volume, &mut out);
    let first = device_byte(&storage, sets[0].0.locator()) as u64;
    assert_eq!(accepted_writes(&control), [(first, 4 * UNIT)]);
    super::super::volume_fixture::settle(&mut volume, &control);
    let bytes = control.device(first as usize, 4 * IO_UNIT);
    for (unit, owner) in [0, 1, 1, 2].into_iter().enumerate() {
        let read = &bytes[unit * IO_UNIT..(unit + 1) * IO_UNIT];
        assert!(read.iter().all(|&byte| byte == paint(owner)), "unit {unit}");
    }
    for (index, (_, set)) in sets.iter().enumerate() {
        assert!(
            volume.write_progress(*set).expect("live").is_ready(),
            "set {index}"
        );
    }
}

/// A queue-full refusal of the first run leaves the run queued behind it sealed as well, so an adjacent segment of the next pass opens a third run.
#[test]
fn a_full_queue_seals_the_runs_queued_behind_the_refused_one() {
    let storage = full_joined_storage(JOIN);
    let arena = arena_with(4, 8);
    let (mut volume, control) = attach(&storage, &arena, TICK);
    let sets = adjacent(&storage, &mut volume, &[1, 1, 1, 1]);
    for index in [0, 2] {
        assert_eq!(
            segment(&mut volume, &arena, sets[index].1, index, 1),
            Ok(())
        );
    }
    control.clear_capture();
    control.refuse_next(super::volume_tests::queue_full());
    let mut out = Vec::with_capacity(8);
    poll(&mut volume, &mut out);
    assert_eq!(
        volume.open_runs.len(),
        2,
        "premise: the full queue keeps both runs"
    );
    assert_eq!(segment(&mut volume, &arena, sets[3].1, 3, 1), Ok(()));
    assert_eq!(
        volume.open_runs.len(),
        3,
        "the run behind the refusal takes no member"
    );
    held_matches_census(&volume, "the later segment");
    poll(&mut volume, &mut out);
    let first = device_byte(&storage, sets[0].0.locator()) as u64;
    let unit = u64::from(UNIT);
    assert_eq!(
        accepted_writes(&control),
        [
            (first, UNIT),
            (first + 2 * unit, UNIT),
            (first + 3 * unit, UNIT)
        ]
    );
    super::super::volume_fixture::settle(&mut volume, &control);
    for index in [0, 2, 3] {
        let progress = volume.write_progress(sets[index].1).expect("live");
        assert!(progress.is_ready(), "set {index}: {progress:?}");
    }
    held_matches_census(&volume, "the terminals");
}

/// The fixture keeps a grant for each read so that pending payload reads alone exceed `CROWDED.submit_burst`.
const CROWD: u64 = 4;

const READ_SHARE: u32 = 2;

/// `submit_burst` lets the tick submit a due Report, a staged unit read, and one payload read.
const CROWDED: TickConfig = TickConfig {
    submit_burst: 3,
    terminal_burst: 8,
    validate_bytes: 1 << 20,
};

type Crowded<'s, 'a> = (
    Volume<'s, 'a, TestPlatform, super::gate_fixture::Reserving>,
    SimControl,
    super::gate_fixture::Control,
    Vec<(ExtentReservation<'s, TestPlatform>, WriteSet)>,
);

/// The reserving volume starts its next tick with two open runs, [`CROWD`] payload reads with kept grants, a due periodic Report, and a staged unit read.
fn crowded<'s, 'a>(
    storage: &'s Storage<TestPlatform>,
    arena: &'a crate::storage::BufferArena<TestPlatform>,
    tick: TickConfig,
) -> Crowded<'s, 'a> {
    crowded_with(storage, arena, tick, true)
}

/// [`crowded`] with its two open runs when `runs`, and with no open run otherwise.
fn crowded_with<'s, 'a>(
    storage: &'s Storage<TestPlatform>,
    arena: &'a crate::storage::BufferArena<TestPlatform>,
    tick: TickConfig,
    runs: bool,
) -> Crowded<'s, 'a> {
    use super::gate_fixture::{attach_reserving_ticked, bounds_of, limits, ticks};
    let layout = super::placement_tests::default_prefix_layout();
    let authority = crate::storage::ServingAuthority::fixture().laid_out(layout);
    let (mut volume, control, registry) = attach_reserving_ticked(storage, arena, authority, tick);
    let time = Rc::new(Cell::new(0));
    volume.set_serving_clock(Box::new(Clock(Rc::clone(&time))));
    super::super::volume_fixture::open_stepping(
        &mut volume,
        |rounds| rounds < 64,
        |volume| ticks(volume, &control, 1),
    );
    for index in 0..CROWD {
        let placed = record(index * 16, 0, 3 * CHUNK, SESSION, 50 + index);
        place(storage, &control, &placed);
        let op = volume.read_raw(&placed.read, u64::MAX).expect("admitted");
        volume.grant_read(op).expect("live");
    }
    let possible = super::super::checkpoint::PossiblyNamed::new(
        (crate::net::ownership::Shard::new(7).unwrap(), 2),
        layout,
        None,
    );
    assert!(
        volume.stage_unit_read(&possible, (0, 0)).is_ok(),
        "premise: a unit read stages"
    );
    let sets = adjacent(storage, &mut volume, &[1, 1, 1]);
    if runs {
        for index in [0, 2] {
            assert_eq!(segment(&mut volume, arena, sets[index].1, index, 1), Ok(()));
        }
    }
    assert_eq!(
        volume.open_runs.len(),
        2 * usize::from(runs),
        "premise: two runs wait, or none"
    );
    control.tick(8);
    time.set(bounds_of(limits()).report_period() + 1);
    volume.authority_deadlines();
    assert!(volume.authority_report_due(), "premise: a Report is due");
    (volume, control, registry, sets)
}

fn crowd_storage() -> Storage<TestPlatform> {
    storage_changed(CROWD as u32, |volume| {
        volume.write_join = JOIN;
        volume.read_commands = READ_SHARE;
    })
    .expect("valid")
}

fn crowd_submits(
    volume: &Volume<'_, '_, TestPlatform, super::gate_fixture::Reserving>,
    control: &SimControl,
    registry: &super::gate_fixture::Control,
    before: (usize, u64, usize, usize),
) -> (usize, u64, usize, usize) {
    let now = crowd_counts(volume, control, registry);
    let metadata = now.1 - before.1;
    (
        now.0 - before.0,
        metadata,
        now.2 - before.2 - metadata as usize,
        now.3 - before.3,
    )
}

fn crowd_counts(
    volume: &Volume<'_, '_, TestPlatform, super::gate_fixture::Reserving>,
    control: &SimControl,
    registry: &super::gate_fixture::Control,
) -> (usize, u64, usize, usize) {
    (
        registry.borrow().log.len(),
        volume.report().metadata_submitted,
        control.accepted(Operation::Read),
        control.accepted(Operation::Write),
    )
}

/// With nonzero `write_join`, each open run contributes one joined write to `TickReport::submitted` while leaving the full `submit_burst` available for reads.
/// The due Report, the staged unit read, and one payload read consume all three `submit_burst` slots, leaving three payload reads pending.
#[test]
fn a_tick_submits_each_open_run_beside_its_submit_burst_and_counts_both() {
    let storage = crowd_storage();
    let arena = super::gate_fixture::arena_with(8, 8);
    let (mut volume, control, registry, _sets) = crowded(&storage, &arena, CROWDED);
    let before = crowd_counts(&volume, &control, &registry);
    let mut out = Vec::with_capacity(16);
    let report = volume.poll_storage(0, &mut out);
    let burst = CROWDED.submit_burst as usize;
    assert_eq!(
        crowd_submits(&volume, &control, &registry, before),
        (1, 1, burst - 2, 2),
        "the Report, the unit read and the reads share the burst, and each run goes out beside it"
    );
    assert!(
        burst - 2 < CROWD as usize,
        "premise: reads wait past the burst"
    );
    assert_eq!(report.submitted, CROWDED.submit_burst + 2, "{report:?}");
    assert!(volume.open_runs.is_empty());
    held_matches_census(&volume, "the tick");
}

#[test]
fn a_full_device_queue_at_the_flush_ends_the_ticks_submit_attempts() {
    use super::volume_tests::{queue_full, refused};
    let storage = crowd_storage();
    let arena = super::gate_fixture::arena_with(8, 8);
    let (mut volume, control, registry, sets) = crowded(&storage, &arena, TICK);
    control.refuse_next(queue_full());
    let (before, refusals) = (
        crowd_counts(&volume, &control, &registry),
        refused(&control),
    );
    let mut out = Vec::with_capacity(16);
    let report = volume.poll_storage(0, &mut out);
    assert_eq!(
        (
            refused(&control) - refusals,
            crowd_submits(&volume, &control, &registry, before)
        ),
        (1, (0, 0, 0, 0)),
        "once the device queue refuses the run, the tick attempts no further submit"
    );
    assert_eq!(report.submitted, 0, "{report:?}");
    assert_eq!(volume.open_runs.len(), 2, "the refused runs wait whole");
    held_matches_census(&volume, "the refused flush");
    let report = volume.poll_storage(0, &mut out);
    assert_eq!(
        crowd_submits(&volume, &control, &registry, before),
        (1, 1, READ_SHARE as usize, 2),
        "the next tick submits the runs, the Report, the unit read and the reads"
    );
    assert_eq!(report.submitted, 4 + READ_SHARE, "{report:?}");
    super::super::volume_fixture::settle(&mut volume, &control);
    for index in [0, 2] {
        let progress = volume.write_progress(sets[index].1).expect("live");
        assert!(progress.is_ready(), "set {index}: {progress:?}");
    }
    held_matches_census(&volume, "the terminals");
}

/// A fill that waits for a place of the shares ends no submit of its tick (FILL-WAITS of the `write` module). The device applies the shares of a queue of 48 commands, which keep 12 commands and count 8 reads, to its own queue of eight entries, so no fill finds a place. The tick presents neither run and no submit is refused; the Report, the staged unit read and the reads of the read share leave, as in a tick with no open run. The runs wait whole: once the device applies no shares, the next tick submits both.
#[test]
fn a_fill_that_waits_for_a_place_of_the_shares_ends_no_submit_of_its_tick() {
    waiting_crowd(false);
}

/// The control, planted: a device whose answer promises every fill a place while its submit still holds the shares. The flush presents the first run, the device refuses it as full, and the tick submits nothing more.
#[test]
#[should_panic(
    expected = "behind the runs that wait for a place the tick submits the Report, the unit read and the reads, and no submit is refused"
)]
fn negative_control_a_run_presented_where_the_shares_give_no_place_is_refused_and_ends_the_tick_s_submits()
 {
    waiting_crowd(true);
}

/// The history of [`a_fill_that_waits_for_a_place_of_the_shares_ends_no_submit_of_its_tick`]; with `promised`, over a device that answers every fill a place.
fn waiting_crowd(promised: bool) {
    use super::volume_tests::refused;
    let storage = crowd_storage();
    let arena = super::gate_fixture::arena_with(8, 8);
    let (mut volume, control, registry, sets) = crowded(&storage, &arena, TICK);
    let shares = crate::storage::AttachShape::shares(crate::bind::DeviceKind::Hdd, 48);
    assert_eq!(
        shares.map(|shares| (48 - shares.shared, shares.gets)),
        Some((12, 8)),
        "premise: the shares of a queue of 48 commands keep 12 and count 8 reads, more than the queue's 8 entries"
    );
    control.share(shares);
    if promised {
        control.promise_places();
    }
    let (before, refusals) = (
        crowd_counts(&volume, &control, &registry),
        (refused(&control), registry.borrow().refusals),
    );
    let mut out = Vec::with_capacity(16);
    let report = volume.poll_storage(0, &mut out);
    assert_eq!(
        (
            (refused(&control), registry.borrow().refusals),
            crowd_submits(&volume, &control, &registry, before)
        ),
        (refusals, (1, 1, READ_SHARE as usize, 0)),
        "behind the runs that wait for a place the tick submits the Report, the unit read and the reads, and \
         no submit is refused"
    );
    assert_eq!(report.submitted, 2 + READ_SHARE, "{report:?}");
    assert_eq!(volume.open_runs.len(), 2, "the runs wait whole");
    held_matches_census(&volume, "the waiting runs");
    control.share(None);
    let report = volume.poll_storage(0, &mut out);
    assert_eq!(
        crowd_submits(&volume, &control, &registry, before),
        (1, 1, READ_SHARE as usize, 2),
        "with no shares applied the next tick submits both runs"
    );
    assert_eq!(report.submitted, 2, "{report:?}");
    super::super::volume_fixture::settle(&mut volume, &control);
    for index in [0, 2] {
        let progress = volume.write_progress(sets[index].1).expect("live");
        assert!(progress.is_ready(), "set {index}: {progress:?}");
    }
    held_matches_census(&volume, "the terminals");
}

/// The device queue refuses the tick's periodic Report as full, behind the flush that submitted both runs. The tick attempts no further submit: the staged unit read and the reads wait, and the next tick submits the Report, the unit read and the read share's reads.
#[test]
fn a_full_device_queue_at_the_report_ends_the_ticks_submit_attempts() {
    let storage = crowd_storage();
    let arena = super::gate_fixture::arena_with(8, 8);
    let (mut volume, control, registry, _sets) = crowded(&storage, &arena, TICK);
    registry.borrow_mut().refuse = Some(RefusalReason::QueueFull);
    let (before, refusals) = (
        crowd_counts(&volume, &control, &registry),
        registry.borrow().refusals,
    );
    let mut out = Vec::with_capacity(16);
    let report = volume.poll_storage(0, &mut out);
    assert_eq!(
        registry.borrow().refusals - refusals,
        1,
        "premise: the device queue refused the Report once"
    );
    assert_eq!(
        crowd_submits(&volume, &control, &registry, before),
        (0, 0, 0, 2),
        "behind the refused Report the tick submits no unit read and no read"
    );
    assert_eq!(report.submitted, 2, "{report:?}");
    registry.borrow_mut().refuse = None;
    let report = volume.poll_storage(0, &mut out);
    assert_eq!(
        crowd_submits(&volume, &control, &registry, before),
        (1, 1, READ_SHARE as usize, 2),
        "the next tick submits the Report, the unit read and the reads"
    );
    assert_eq!(report.submitted, 2 + READ_SHARE, "{report:?}");
    held_matches_census(&volume, "the next tick");
}

/// The device queue refuses the tick's staged unit read as full, behind its accepted Report. The tick attempts no further submit: the reads wait, and the next tick submits the unit read and the read share's reads.
#[test]
fn a_full_device_queue_at_a_metadata_command_ends_the_ticks_submit_attempts() {
    use super::volume_tests::{queue_full, refused};
    let storage = crowd_storage();
    let arena = super::gate_fixture::arena_with(8, 8);
    let (mut volume, control, registry, _sets) = crowded_with(&storage, &arena, TICK, false);
    control.refuse_next(queue_full());
    let (before, refusals, unsent) = (
        crowd_counts(&volume, &control, &registry),
        refused(&control),
        volume.report().metadata_refused,
    );
    let mut out = Vec::with_capacity(16);
    let report = volume.poll_storage(0, &mut out);
    assert_eq!(
        (
            refused(&control) - refusals,
            volume.report().metadata_refused - unsent
        ),
        (1, 1),
        "premise: the device queue refused the unit read once"
    );
    assert_eq!(
        crowd_submits(&volume, &control, &registry, before),
        (1, 0, 0, 0),
        "behind the refused unit read the tick submits no read"
    );
    assert_eq!(report.submitted, 1, "{report:?}");
    let report = volume.poll_storage(0, &mut out);
    assert_eq!(
        crowd_submits(&volume, &control, &registry, before),
        (1, 1, READ_SHARE as usize, 0),
        "the next tick submits the unit read and the reads"
    );
    assert_eq!(report.submitted, 1 + READ_SHARE, "{report:?}");
}

/// For segments longer than `write_join`, `write_at` samples the serving clock and returns `Err(Refusal::Closed)` at the window end even when the turn's earlier sample still admits the fill.
#[test]
fn a_segment_longer_than_the_join_takes_the_fresh_reading_at_write_at() {
    let storage = joined_storage(2 * UNIT);
    let arena = arena_with(4, 8);
    let (mut volume, control) = attach(&storage, &arena, TICK);
    let time = Rc::new(Cell::new(0));
    volume.authority.clock = Box::new(Clock(Rc::clone(&time)));
    let (reservation, set) = write_set(&storage, &mut volume, 3);
    let end = volume
        .authority
        .machine
        .window_end()
        .expect("premise: the serving window has an end");
    time.set(end - 1);
    let out = Vec::with_capacity(8);
    volume.poll_terminals(0, &out);
    time.set(end);
    assert!(
        volume
            .admit_authority_at_sample(Admitted::Fill, volume.serving_token())
            .is_ok(),
        "premise: the turn's deadline sample still admits"
    );
    control.clear_capture();
    assert_eq!(
        segment(&mut volume, &arena, set, 0, 3),
        Err(Refusal::Closed),
        "the fresh reading at write_at refuses"
    );
    assert_eq!(accepted_writes(&control), []);
    let progress = volume.write_progress(set).expect("live");
    assert_eq!(progress.outstanding_commands, 0);
    assert_eq!(slot_refs(&storage, &reservation), 0);
}

/// A serving clock whose armed step lands between two readings of one call: an armed `(skip, later)` returns the current time for `skip + 1` readings and `later` from the reading after them.
struct Stepping {
    time: Rc<Cell<u64>>,
    step: Rc<Cell<Option<(u32, u64)>>>,
}

impl ServingClock for Stepping {
    fn now_us(&self) -> Option<u64> {
        let now = self.time.get();
        if let Some((skip, later)) = self.step.take() {
            match skip.checked_sub(1) {
                Some(skip) => self.step.set(Some((skip, later))),
                None => self.time.set(later),
            }
        }
        Some(now)
    }
}

/// If the deadline sample admits a segment longer than `write_join` but the pending run's flush reads the window end, the call returns `Err(Refusal::Closed)` and submits zero writes.
#[test]
fn a_segment_longer_than_the_join_is_refused_when_the_flush_ahead_of_it_reads_the_window_s_end() {
    let storage = joined_storage(2 * UNIT);
    let arena = arena_with(4, 8);
    let (mut volume, control) = attach(&storage, &arena, TICK);
    let time = Rc::new(Cell::new(0));
    volume.authority.clock = Box::new(Clock(Rc::clone(&time)));
    let sets = adjacent(&storage, &mut volume, &[1, 3]);
    let end = volume
        .authority
        .machine
        .window_end()
        .expect("premise: the serving window has an end");
    time.set(end - 1);
    let out = Vec::with_capacity(8);
    volume.poll_terminals(0, &out);
    assert_eq!(
        segment(&mut volume, &arena, sets[0].1, 0, 1),
        Ok(()),
        "joined inside the window"
    );
    assert_eq!(volume.open_runs.len(), 1, "premise: a run waits");
    control.clear_capture();
    time.set(end);
    assert_eq!(
        segment(&mut volume, &arena, sets[1].1, 1, 3),
        Err(Refusal::Closed),
        "the reading behind the flush refuses"
    );
    assert_eq!(
        volume.open_runs.len(),
        0,
        "premise: the deadline sample admitted, so the flush ran and ended the run"
    );
    assert_eq!(
        accepted_writes(&control),
        [],
        "no command is submitted behind the window's end"
    );
    every_member_failed(&storage, &volume, &sets[..1], "the flush past the window");
    assert_eq!(volume.write_terminal_failed(sets[0].1), Some(false));
    let progress = volume.write_progress(sets[1].1).expect("live");
    assert_eq!(
        (progress.outstanding_commands, progress.failed),
        (0, false),
        "the refused segment's set keeps its counts"
    );
    assert_eq!(slot_refs(&storage, &sets[1].0), 0);
    assert_eq!(volume.report().writes_submitted, 0);
}

/// For a segment longer than `write_join`, the volume rechecks the serving window after a flush that submitted the waiting run. The flush's reading admits the run, and the next reading is the window end, so the call returns `Err(Refusal::Closed)` with the run's command as the only accepted write.
#[test]
fn a_segment_longer_than_the_join_is_refused_at_the_window_s_end_behind_a_flush_s_submit() {
    let storage = joined_storage(2 * UNIT);
    let arena = arena_with(4, 8);
    let (mut volume, control) = attach(&storage, &arena, TICK);
    let (time, step) = (Rc::new(Cell::new(0)), Rc::new(Cell::new(None)));
    volume.authority.clock = Box::new(Stepping {
        time: Rc::clone(&time),
        step: Rc::clone(&step),
    });
    let sets = adjacent(&storage, &mut volume, &[1, 3]);
    let end = volume
        .authority
        .machine
        .window_end()
        .expect("premise: the serving window has an end");
    time.set(end - 1);
    let out = Vec::with_capacity(8);
    volume.poll_terminals(0, &out);
    assert_eq!(
        segment(&mut volume, &arena, sets[0].1, 0, 1),
        Ok(()),
        "joined inside the window"
    );
    assert_eq!(volume.open_runs.len(), 1, "premise: a run waits");
    control.clear_capture();
    step.set(Some((0, end)));
    assert_eq!(
        segment(&mut volume, &arena, sets[1].1, 1, 3),
        Err(Refusal::Closed),
        "the reading behind the flush's submit refuses"
    );
    assert_eq!(
        (step.get(), time.get()),
        (None, end),
        "premise: the step landed behind the flush's reading, the call's first"
    );
    let first = device_byte(&storage, sets[0].0.locator()) as u64;
    assert_eq!(
        accepted_writes(&control),
        [(first, UNIT)],
        "the flush submitted the waiting run, and no command follows it behind the window's end"
    );
    assert_eq!(volume.open_runs.len(), 0);
    let report = volume.report();
    assert_eq!(
        (report.writes_submitted, report.writes_refused),
        (1, 0),
        "the segment takes no submit attempt"
    );
    let waiting = volume.write_progress(sets[0].1).expect("live");
    assert_eq!(
        (waiting.outstanding_commands, waiting.failed),
        (1, false),
        "the run's member awaits its terminal"
    );
    assert_eq!(slot_refs(&storage, &sets[0].0), 1);
    let progress = volume.write_progress(sets[1].1).expect("live");
    assert_eq!(
        (progress.outstanding_commands, progress.failed),
        (0, false),
        "the refused segment's set keeps its counts"
    );
    assert_eq!(slot_refs(&storage, &sets[1].0), 0);
    held_matches_census(&volume, "the refused segment");
}

#[derive(Debug, Clone, Copy)]
enum Ended {
    Withdrawn,
    Cutoff,
    Lost,
}

/// When the flush ahead of a segment longer than `write_join` ends the waiting run, `write_at` refuses the segment with no submit attempt: `Closed` after a storage withdrawal or close, `DeviceLost` after a lost submit.
#[test]
fn a_segment_longer_than_the_join_is_refused_when_the_flush_ahead_of_it_ends_the_waiting_run() {
    for ended in [Ended::Withdrawn, Ended::Cutoff, Ended::Lost] {
        let storage = joined_storage(2 * UNIT);
        let arena = arena_with(4, 8);
        let (mut volume, control) = attach(&storage, &arena, TICK);
        let sets = adjacent(&storage, &mut volume, &[1, 3]);
        assert_eq!(
            segment(&mut volume, &arena, sets[0].1, 0, 1),
            Ok(()),
            "{ended:?}"
        );
        assert_eq!(volume.open_runs.len(), 1, "premise: a run waits, {ended:?}");
        control.clear_capture();
        match ended {
            Ended::Withdrawn => {
                let _ = storage.withdraw();
            }
            Ended::Cutoff => storage.close(),
            Ended::Lost => control.refuse_next(SubmitRefusal {
                reason: RefusalReason::DeviceGone,
                code: None,
            }),
        }
        let lost = matches!(ended, Ended::Lost);
        assert_eq!(
            segment(&mut volume, &arena, sets[1].1, 1, 3),
            Err(if lost {
                Refusal::DeviceLost
            } else {
                Refusal::Closed
            }),
            "{ended:?}"
        );
        assert_eq!(
            accepted_writes(&control),
            [],
            "{ended:?}: no command is submitted"
        );
        assert_eq!(
            volume.report().writes_refused,
            u64::from(lost),
            "{ended:?}: the segment takes no submit attempt"
        );
        assert_eq!(volume.open_runs.len(), 0, "{ended:?}");
        every_member_failed(&storage, &volume, &sets[..1], "the flush");
        assert_eq!(
            volume.write_terminal_failed(sets[0].1),
            Some(lost),
            "{ended:?}"
        );
        let progress = volume.write_progress(sets[1].1).expect("live");
        assert_eq!(
            (progress.outstanding_commands, progress.failed),
            (0, false),
            "{ended:?}: the refused segment's set keeps its counts"
        );
        assert_eq!(slot_refs(&storage, &sets[1].0), 0, "{ended:?}");
        assert_eq!(
            segment(&mut volume, &arena, sets[1].1, 1, 3),
            Err(if lost {
                Refusal::DeviceLost
            } else {
                Refusal::Closed
            }),
            "{ended:?}: the segment offered again on the same state takes the same refusal"
        );
        assert_eq!(
            accepted_writes(&control),
            [],
            "{ended:?}: the second offer sends no command"
        );
        assert_eq!(
            volume.report().writes_refused,
            u64::from(lost),
            "{ended:?}: the second offer takes no submit attempt"
        );
        assert_eq!(volume.write_outstanding(sets[1].1), Some(0), "{ended:?}");
        assert_eq!(slot_refs(&storage, &sets[1].0), 0, "{ended:?}");
    }
}

fn joined_pair<'s, 'a>(
    storage: &'s Storage<TestPlatform>,
    arena: &'a crate::storage::BufferArena<TestPlatform>,
) -> (
    TestVolume<'s, 'a>,
    SimControl,
    Vec<(ExtentReservation<'s, TestPlatform>, WriteSet)>,
) {
    let (mut volume, control) = attach(storage, arena, TICK);
    let sets = adjacent(storage, &mut volume, &[1, 1]);
    for (index, (_, set)) in sets.iter().enumerate() {
        assert_eq!(segment(&mut volume, arena, *set, index, 1), Ok(()));
        held_matches_census(&volume, "a joined segment");
    }
    assert_eq!(volume.open_runs.len(), 1, "premise: the two members join");
    control.clear_capture();
    (volume, control, sets)
}

fn every_member_failed(
    storage: &Storage<TestPlatform>,
    volume: &TestVolume<'_, '_>,
    sets: &[(ExtentReservation<'_, TestPlatform>, WriteSet)],
    step: &str,
) {
    held_matches_census(volume, step);
    for (index, (reservation, set)) in sets.iter().enumerate() {
        let progress = volume.write_progress(*set).expect("live");
        assert!(
            progress.failed
                && progress.outstanding_commands == 0
                && progress.outstanding_units == 0
                && progress.completed_units == 0,
            "{step}: set {index}: {progress:?}"
        );
        assert_eq!(
            slot_refs(storage, reservation),
            0,
            "{step}: set {index}'s right ends"
        );
    }
    assert_eq!(volume.write_held, 0, "{step}");
}

#[test]
fn a_failed_terminal_fails_every_member_of_its_command() {
    let storage = joined_storage(JOIN);
    let arena = arena_with(4, 8);
    let (mut volume, control, sets) = joined_pair(&storage, &arena);
    let mut out = Vec::with_capacity(8);
    poll(&mut volume, &mut out);
    held_matches_census(&volume, "the submit");
    let token = super::volume_tests::last_submitted(&control);
    control.fault(token, Fault::Status(DeviceStatus::Kernel(-5)));
    super::super::volume_fixture::settle(&mut volume, &control);
    held_matches_census(&volume, "the failed terminal");
    every_member_failed(&storage, &volume, &sets, "the failed terminal");
    let report = volume.report();
    assert_eq!(
        (report.writes_done, report.writes_failed),
        (0, 1),
        "one command failed"
    );
    assert_eq!(volume.write_ends(), 2, "one end a member");
}

fn close_to_the_proven_stop<'a>(
    volume: &mut TestVolume<'_, 'a>,
    control: &SimControl,
    out: &mut Vec<ReadEvent<'a>>,
    row: &str,
) {
    control.set_quiesce(super::super::device::sim::QuiesceMode::Reset);
    let mut progress = volume.close();
    held_matches_census(volume, &format!("{row}: the close"));
    for _ in 0..4 {
        poll(volume, out);
        held_matches_census(volume, &format!("{row}: a poll behind the close"));
        progress = volume.close();
        held_matches_census(volume, &format!("{row}: a later close"));
    }
    assert!(
        matches!(progress, super::super::device::QuiesceProgress::Quiesced(_)),
        "{row}: {progress:?}"
    );
    poll(volume, out);
    held_matches_census(volume, &format!("{row}: the proven stop"));
}

#[test]
fn an_unwound_submit_fails_every_member_at_the_proven_stop_and_uncharges_its_slot_once() {
    let storage = joined_storage(JOIN);
    let arena = arena_with(4, 8);
    let (mut volume, control, sets) = joined_pair(&storage, &arena);
    control.unwind_next(Some(Unwind::Submit));
    let mut out = Vec::with_capacity(8);
    let unwound = catch_unwind(AssertUnwindSafe(|| volume.poll_storage(0, &mut out)));
    control.unwind_next(None);
    assert!(unwound.is_err(), "premise: the submit unwinds");
    assert_eq!((volume.write_held, volume.unwound_writes), (1, 1));
    held_matches_census(&volume, "the unwind");
    for (index, (reservation, set)) in sets.iter().enumerate() {
        assert_eq!(
            volume.write_outstanding(*set),
            Some(1),
            "set {index} stays counted"
        );
        assert_eq!(
            slot_refs(&storage, reservation),
            1,
            "set {index} keeps its right"
        );
    }
    close_to_the_proven_stop(&mut volume, &control, &mut out, "the unwound submit");
    every_member_failed(&storage, &volume, &sets, "the proven stop");
    for (_, set) in &sets {
        assert_eq!(volume.write_terminal_failed(*set), Some(true));
    }
}

#[test]
fn close_fails_every_open_run_before_the_quiesce_with_nothing_written() {
    let storage = joined_storage(JOIN);
    let arena = arena_with(4, 8);
    let (mut volume, control, sets) = joined_pair(&storage, &arena);
    let free = arena.report(PoolKind::ReceiveWrite).free;
    let _ = volume.close();
    held_matches_census(&volume, "the close");
    assert_eq!(volume.open_runs.len(), 0);
    every_member_failed(&storage, &volume, &sets, "the close");
    assert_eq!(
        arena.report(PoolKind::ReceiveWrite).free,
        free + 1,
        "the run's buffer returns"
    );
    let mut out = Vec::with_capacity(8);
    poll(&mut volume, &mut out);
    held_matches_census(&volume, "the poll behind the close");
    assert_eq!(
        accepted_writes(&control),
        [],
        "nothing enters the closing table"
    );
}

#[test]
fn a_lost_device_fails_every_open_run_and_refuses_a_later_segment_lost() {
    let storage = joined_storage(JOIN);
    let arena = arena_with(4, 8);
    let (mut volume, control, sets) = joined_pair(&storage, &arena);
    let (_later_reservation, later) = write_set(&storage, &mut volume, 1);
    control.set_gone();
    let mut out = Vec::with_capacity(8);
    poll(&mut volume, &mut out);
    held_matches_census(&volume, "the poll that meets the loss");
    poll(&mut volume, &mut out);
    held_matches_census(&volume, "the poll behind the loss");
    assert!(volume.is_lost(), "premise: the volume saw the loss");
    every_member_failed(&storage, &volume, &sets, "the loss");
    assert_eq!(accepted_writes(&control), []);
    assert!(matches!(
        segment(&mut volume, &arena, later, 2, 1),
        Err(Refusal::DeviceLost)
    ));
    held_matches_census(&volume, "the refused segment");
    assert_eq!(volume.write_outstanding(later), Some(0));
}

#[test]
fn a_member_whose_window_ends_between_its_join_and_the_flush_is_never_written_and_its_set_fails() {
    let storage = joined_storage(JOIN);
    let arena = arena_with(4, 8);
    let (mut volume, control) = attach(&storage, &arena, TICK);
    let time = Rc::new(Cell::new(0));
    volume.authority.clock = Box::new(Clock(Rc::clone(&time)));
    let sets = adjacent(&storage, &mut volume, &[1, 1]);
    let end = volume
        .authority
        .machine
        .window_end()
        .expect("premise: the serving window has an end");
    time.set(end - 1);
    let mut out = Vec::with_capacity(8);
    volume.poll_terminals(0, &out);
    for (index, (_, set)) in sets.iter().enumerate() {
        assert_eq!(
            segment(&mut volume, &arena, *set, index, 1),
            Ok(()),
            "joined inside the window"
        );
    }
    assert_eq!(volume.open_runs.len(), 1);
    time.set(end);
    assert!(
        volume
            .admit_authority(Admitted::Fill, volume.serving_token())
            .is_err(),
        "premise: the window ended"
    );
    assert!(
        volume
            .admit_authority_at_sample(Admitted::Fill, volume.serving_token())
            .is_ok(),
        "premise: the turn's deadline sample still admits"
    );
    control.clear_capture();
    volume.poll_storage_prepared(0, &mut out);
    assert_eq!(
        accepted_writes(&control),
        [],
        "no member is written after its window"
    );
    every_member_failed(&storage, &volume, &sets, "the flush past the window");
    for (_, set) in &sets {
        assert_eq!(volume.write_terminal_failed(*set), Some(false));
    }
    assert_eq!(volume.report().writes_submitted, 0);
}

#[test]
fn a_member_whose_token_is_refused_at_the_terminal_fails_its_own_set_alone() {
    let storage = joined_storage(JOIN);
    let arena = arena_with(4, 8);
    let (mut volume, control, older) = joined_pair(&storage, &arena);
    let mut out = Vec::with_capacity(8);
    poll(&mut volume, &mut out);
    assert_eq!(
        accepted_writes(&control).len(),
        1,
        "premise: the older run is at the device"
    );
    volume.serve_later_tenure();
    let (newer_reservation, newer) = write_set(&storage, &mut volume, 1);
    assert_eq!(segment(&mut volume, &arena, newer, 2, 1), Ok(()));
    poll(&mut volume, &mut out);
    assert_eq!(accepted_writes(&control).len(), 2);
    super::super::volume_fixture::settle(&mut volume, &control);
    every_member_failed(&storage, &volume, &older, "the older tenure's terminal");
    for (_, set) in &older {
        assert_eq!(
            volume.write_terminal_failed(*set),
            Some(false),
            "the device wrote it"
        );
    }
    let progress = volume.write_progress(newer).expect("live");
    assert!(progress.is_ready(), "{progress:?}");
    assert_eq!(slot_refs(&storage, &newer_reservation), 0);
    let report = volume.report();
    assert_eq!((report.writes_done, report.writes_failed), (1, 1));
}

/// `stale_member` makes the mapped run's reference to `planted` stale and returns a live `WriteSet` for the same record.
fn stale_member(volume: &mut TestVolume<'_, '_>, planted: WriteSet, plant: &str) -> WriteSet {
    if plant == "generation" {
        let record = (volume.writes)
            .take(planted.slot, planted.generation)
            .expect("live");
        let Ok((slot, generation)) = volume.writes.insert(record) else {
            panic!("the freed slot takes the record back")
        };
        assert_eq!(
            slot, planted.slot,
            "premise: the record returns to its slot"
        );
        assert_ne!(
            generation, planted.generation,
            "premise: under a new generation"
        );
        return WriteSet { slot, generation };
    }
    let member = (volume.runs.iter_mut())
        .filter(|run| run.state == super::write::RunState::Mapped)
        .flat_map(|run| run.members.iter_mut())
        .find(|member| member.set == planted)
        .expect("premise: the planted set is a member of the mapped run");
    member.incarnation = member.incarnation.wrapping_add(1);
    planted
}

/// On a generation mismatch, the volume increments `stale` once. The regenerated record retains its progress and slot reference. Only the matching member contributes to `write_ends`; the bystander retains its progress.
#[test]
fn a_member_whose_slot_was_regenerated_is_counted_stale_and_touches_no_other_set() {
    for plant in ["generation", "incarnation"] {
        let storage = joined_storage(JOIN);
        let arena = arena_with(4, 8);
        let (mut volume, control, sets) = joined_pair(&storage, &arena);
        let (_bystander_reservation, bystander) = write_set(&storage, &mut volume, 1);
        let mut out = Vec::with_capacity(8);
        poll(&mut volume, &mut out);
        held_matches_census(&volume, "the submit");
        assert_eq!(
            accepted_writes(&control).len(),
            1,
            "premise: one joined command"
        );
        let planted = sets[0].1;
        let regenerated = stale_member(&mut volume, planted, plant);
        let held = volume.write_progress(regenerated).expect("live");
        let untouched = volume.write_progress(bystander).expect("live");
        let (stale, ends) = (volume.report().stale, volume.write_ends());
        super::super::volume_fixture::settle(&mut volume, &control);
        held_matches_census(&volume, "the terminal");
        assert_eq!(
            volume.report().stale,
            stale + 1,
            "{plant}: the stale member"
        );
        assert_eq!(
            volume.write_ends(),
            ends + 1,
            "{plant}: the other member alone ends"
        );
        assert_eq!(
            volume.write_progress(regenerated),
            Some(held),
            "{plant}: the planted record keeps its counts"
        );
        assert_eq!(slot_refs(&storage, &sets[0].0), 1, "{plant}: and its right");
        let other = volume.write_progress(sets[1].1).expect("live");
        assert!(other.is_ready(), "{plant}: {other:?}");
        assert_eq!(slot_refs(&storage, &sets[1].0), 0, "{plant}");
        assert_eq!(volume.write_progress(bystander), Some(untouched), "{plant}");
        let report = volume.report();
        assert_eq!(
            (report.writes_done, report.writes_failed),
            (0, 1),
            "{plant}"
        );
        assert_eq!(volume.write_held, 0, "{plant}: the run's slot is released");
        assert_eq!(volume.idle_runs.len(), volume.runs.len(), "{plant}");
    }
}

#[test]
fn a_run_of_one_member_is_the_command_a_join_size_of_zero_issues() {
    let observe = |join: u32| {
        let storage = joined_storage(join);
        let arena = arena_with(4, 8);
        let (mut volume, control) = attach(&storage, &arena, TICK);
        let (reservation, set) = write_set(&storage, &mut volume, 3);
        control.clear_capture();
        assert_eq!(segment(&mut volume, &arena, set, 0, 3), Ok(()));
        let mut out = Vec::with_capacity(8);
        poll(&mut volume, &mut out);
        let writes = accepted_writes(&control);
        super::super::volume_fixture::settle(&mut volume, &control);
        let start = device_byte(&storage, reservation.locator());
        let bytes = control.device(start, 3 * IO_UNIT);
        let report = volume.report();
        let progress = volume.write_progress(set).expect("live");
        (
            writes,
            bytes,
            progress,
            (
                report.writes_submitted,
                report.write_members,
                report.writes_done,
            ),
            slot_refs(&storage, &reservation),
        )
    };
    let joined = observe(JOIN);
    assert_eq!(joined, observe(0));
    assert_eq!(joined.0.len(), 1);
    assert_eq!(joined.3, (1, 1, 1));
    assert!(joined.2.is_ready());
}

#[test]
fn a_power_cut_over_a_joined_command_leaves_each_member_s_record_verified_whole_or_refused() {
    cut_over_a_joined_command(false);
    let _nvme = super::super::failed_read_leaves_tests::held(crate::bind::DeviceKind::Nvme);
    cut_over_a_joined_command(false);
}

#[test]
#[should_panic(expected = "verified over media that differs from its record")]
fn negative_control_a_read_that_skips_the_chunk_checksum_accepts_a_torn_member() {
    cut_over_a_joined_command(true);
}

/// With `header_alone`, the test models header-only verification by treating `ReadStatus::ChunkMismatch` as a successful read.
fn cut_over_a_joined_command(header_alone: bool) {
    use super::volume_tests::{SESSION, record_at};

    let (mut whole, mut refused, mut mixed) = (0, 0, 0);
    let (mut by_header, mut by_chunk) = (0, 0);
    for seed in 0..24 {
        let storage = joined_storage(JOIN);
        let arena = arena_with(4, 8);
        let (mut volume, control) = attach(&storage, &arena, TICK);
        let sets = adjacent(&storage, &mut volume, &[1, 1, 1]);
        let records: Vec<_> = (sets.iter().enumerate())
            .map(|(index, (reservation, _))| {
                let start = reservation.locator().start_unit();
                record_at(
                    start,
                    0,
                    600 + 300 * index as u32,
                    SESSION,
                    7 + index as u64,
                )
            })
            .collect();
        for (record, (_, set)) in records.iter().zip(&sets) {
            assert_eq!(record.bytes.len(), IO_UNIT, "premise: a record of one unit");
            let mut buffer = arena
                .acquire(PoolKind::ReceiveWrite)
                .expect("a free buffer");
            buffer.bytes_mut()[..IO_UNIT].copy_from_slice(&record.bytes);
            assert!(volume.write_at(*set, buffer, 0).is_ok());
        }
        control.clear_capture();
        let mut out = Vec::with_capacity(8);
        poll(&mut volume, &mut out);
        let start = device_byte(&storage, sets[0].0.locator()) as u64;
        assert_eq!(
            accepted_writes(&control),
            [(start, 3 * UNIT)],
            "premise: one joined command over the three members waits"
        );
        let cut = control.cut(seed);
        for (_, set) in &sets {
            assert!(
                !volume.write_progress(*set).expect("live").is_ready(),
                "no member is ready"
            );
        }
        let first = device_byte(&storage, sets[0].0.locator());
        let media = control.device(first, 3 * IO_UNIT);
        let restarted = joined_storage(JOIN);
        let buffers = arena_with(4, 8);
        let (mut reader, after) = attach(&restarted, &buffers, TICK);
        assert_eq!(device_byte(&restarted, sets[0].0.locator()), first);
        after.write_device(first, &media);
        let mut landed = Vec::with_capacity(records.len());
        for (index, record) in records.iter().enumerate() {
            let len = (super::super::record::RecordConfig { chunk_len: CHUNK }.validate())
                .expect("valid")
                .layout(0, 600 + 300 * index as u32)
                .record_len() as usize;
            let member = &media[index * IO_UNIT..][..len];
            landed.push(member == &record.bytes[..len]);
            let op = reader.read_raw(&record.read, u64::MAX).expect("admitted");
            let delivered = super::super::volume_fixture::drive(&mut reader, &after, op);
            let torn_past_its_header = matches!(delivered.status, ReadStatus::ChunkMismatch { .. });
            match delivered.status {
                ReadStatus::Complete => {
                    assert!(
                        landed[index],
                        "seed {seed}: member {index} verified over media that differs from its record"
                    );
                    assert_eq!(
                        delivered.bytes, record.payload,
                        "seed {seed}: member {index}"
                    );
                    whole += 1;
                }
                ReadStatus::ChunkMismatch { .. } if header_alone => {
                    assert!(
                        landed[index],
                        "seed {seed}: member {index} verified over media that differs from its record"
                    );
                    whole += 1;
                }
                ReadStatus::HeaderMismatch(_) | ReadStatus::ChunkMismatch { .. } => {
                    assert!(
                        !landed[index],
                        "seed {seed}: member {index} is refused over media that holds its whole record"
                    );
                    assert!(
                        delivered.bytes.is_empty(),
                        "seed {seed}: member {index}'s one chunk delivers no unverified byte"
                    );
                    refused += 1;
                    by_chunk += u32::from(torn_past_its_header);
                    by_header += u32::from(!torn_past_its_header);
                }
                status => panic!(
                    "seed {seed}: member {index} read {status:?}; cut {:?}",
                    cut.sectors
                ),
            }
        }
        mixed += u32::from(landed.contains(&true) && landed.contains(&false));
    }
    assert!(whole > 0 && refused > 0, "whole {whole}, refused {refused}");
    assert!(
        by_header > 0 && by_chunk > 0,
        "each check refuses a member in some seed: the header check {by_header}, the chunk check {by_chunk}"
    );
    assert!(
        mixed > 0,
        "no seed tore the joined command between its members"
    );
}

/// The driver's loss query unwinds behind a submit the device queue refused as full, in a tick's flush and in the flush ahead of a segment longer than `write_join`.
/// The run stands first in `open_runs` through the query, so the unwind leaves it charged and sealed there, close ends both members, and the proven stop finds no set outstanding.
#[test]
fn a_loss_query_that_unwinds_behind_a_refused_submit_leaves_the_run_for_close_to_end() {
    for direct in [false, true] {
        let storage = joined_storage(2 * UNIT);
        let arena = arena_with(4, 8);
        let (mut volume, control) = attach(&storage, &arena, TICK);
        let sets = adjacent(&storage, &mut volume, &[1, 1, 3]);
        for (index, (_, set)) in sets.iter().enumerate().take(2) {
            assert_eq!(segment(&mut volume, &arena, *set, index, 1), Ok(()));
        }
        assert_eq!(
            volume.open_runs.len(),
            1,
            "premise: the two members join, direct {direct}"
        );
        assert_eq!(
            volume.readiness(),
            Readiness::Live,
            "premise: the volume is ready ahead of the unwind, direct {direct}"
        );
        control.clear_capture();
        let queries = control.loss_queries();
        control.refuse_next(super::volume_tests::queue_full());
        control.unwind_next(Some(Unwind::LossQuery));
        let mut out = Vec::with_capacity(8);
        let unwound = catch_unwind(AssertUnwindSafe(|| {
            if direct {
                let _ = segment(&mut volume, &arena, sets[2].1, 2, 3);
            } else {
                volume.poll_storage(0, &mut out);
            }
        }));
        assert!(
            unwound.is_err() && control.scripted_unwind().0.is_none(),
            "premise: the loss query unwinds, direct {direct}"
        );
        assert_eq!(
            (
                volume.report().writes_refused,
                control.loss_queries() - queries
            ),
            (1, 1),
            "premise: the query that unwound is the one behind the refused submit, direct {direct}"
        );
        assert_eq!(
            volume.readiness(),
            Readiness::Withheld,
            "the unwound query withdraws the readiness ahead of any later loss read, direct {direct}"
        );
        assert!(
            volume.armed.get() && volume.is_lost(),
            "the unwound query leaves the volume armed, which reads as lost, direct {direct}"
        );
        assert_eq!(
            (
                volume.open_runs.len(),
                volume.write_held,
                volume.unwound_writes
            ),
            (1, 1, 0),
            "the run waits first in line with its slot, direct {direct}"
        );
        held_matches_census(&volume, "the unwound query");
        for (index, (reservation, set)) in sets.iter().enumerate().take(2) {
            assert_eq!(
                volume.write_outstanding(*set),
                Some(1),
                "set {index} stays counted, direct {direct}"
            );
            assert_eq!(
                slot_refs(&storage, reservation),
                1,
                "set {index} keeps its right, direct {direct}"
            );
        }
        control.set_quiesce(super::super::device::sim::QuiesceMode::Reset);
        let mut progress = volume.close();
        every_member_failed(&storage, &volume, &sets[..2], "the close");
        for (_, set) in &sets[..2] {
            assert_eq!(volume.write_terminal_failed(*set), Some(true));
        }
        for _ in 0..4 {
            poll(&mut volume, &mut out);
            held_matches_census(&volume, "a poll behind the close");
            progress = volume.close();
        }
        assert!(
            matches!(progress, super::super::device::QuiesceProgress::Quiesced(_)),
            "direct {direct}: {progress:?}"
        );
        poll(&mut volume, &mut out);
        every_member_failed(&storage, &volume, &sets[..2], "the proven stop");
        assert_eq!(accepted_writes(&control), [], "direct {direct}");
        assert!(
            volume.release_driver().is_ok(),
            "release finds no write set outstanding, direct {direct}"
        );
    }
}

/// `write_at` flushes queued runs before submitting a segment longer than `write_join`.
/// If a driver submit unwinds during the flush, the volume enters the lost state and keeps the unwound run charged with its sets' rights until a proven stop.
/// On the next flush, the volume's lost state causes the run queued behind the unwound run to fail with `DeviceLost`. The flush records `DeviceLost` on the failed run's set. Retrying the longer segment with `write_at` returns `DeviceLost`.
#[test]
fn an_unwound_submit_in_the_flush_ahead_of_a_longer_segment_loses_the_volume_and_fails_the_run_behind_it()
 {
    for direct in [false, true] {
        let storage = joined_storage(2 * UNIT);
        let arena = arena_with(4, 8);
        let (mut volume, control) = attach(&storage, &arena, TICK);
        let sets = adjacent(&storage, &mut volume, &[2, 2, 3]);
        for (index, (_, set)) in sets.iter().enumerate().take(2) {
            assert_eq!(segment(&mut volume, &arena, *set, index, 2), Ok(()));
        }
        assert_eq!(
            volume.open_runs.len(),
            2,
            "premise: each segment of the join's size fills a run of its own, direct {direct}"
        );
        control.clear_capture();
        control.unwind_next(Some(Unwind::Submit));
        let unwound = catch_unwind(AssertUnwindSafe(|| {
            let _ = segment(&mut volume, &arena, sets[2].1, 2, 3);
        }));
        assert!(
            unwound.is_err() && control.scripted_unwind().0.is_none(),
            "premise: the first run's submit unwinds in the flush `write_at` runs, direct {direct}"
        );
        assert!(
            volume.table.recorded_loss(),
            "the table records the unwound submit as the device's loss, direct {direct}"
        );
        assert!(
            volume.is_lost(),
            "the unwound submit loses the volume, direct {direct}"
        );
        assert_eq!(
            (
                volume.open_runs.len(),
                volume.write_held,
                volume.unwound_writes
            ),
            (1, 2, 1),
            "the unwound run stays charged and the second run waits, direct {direct}"
        );
        held_matches_census(&volume, "the unwind");
        for (index, (reservation, set)) in sets.iter().enumerate().take(2) {
            assert_eq!(
                (
                    volume.write_outstanding(*set),
                    slot_refs(&storage, reservation)
                ),
                (Some(1), 1),
                "set {index} stays counted with its right, direct {direct}"
            );
        }
        let mut out = Vec::with_capacity(8);
        if direct {
            assert_eq!(
                segment(&mut volume, &arena, sets[2].1, 2, 3),
                Err(Refusal::DeviceLost),
                "the segment offered again is refused as lost"
            );
        } else {
            poll(&mut volume, &mut out);
        }
        let report = volume.report();
        assert_eq!(
            (report.writes_submitted, report.writes_refused),
            (0, 0),
            "the flush behind the unwind ends the waiting run with no submit attempt, direct {direct}"
        );
        assert_eq!(accepted_writes(&control), [], "direct {direct}");
        assert_eq!(
            (
                volume.open_runs.len(),
                volume.write_held,
                volume.unwound_writes
            ),
            (0, 1, 1),
            "the run queued behind the unwound one ends, direct {direct}"
        );
        held_matches_census(&volume, "the flush behind the unwind");
        let behind = volume.write_progress(sets[1].1).expect("live");
        assert!(
            behind.failed && behind.outstanding_commands == 0 && behind.completed_units == 0,
            "the set of the run queued behind fails unwritten, direct {direct}: {behind:?}"
        );
        assert_eq!(
            (
                volume.write_refusal(sets[1].1),
                volume.write_terminal_failed(sets[1].1),
                slot_refs(&storage, &sets[1].0)
            ),
            (Some(Refusal::DeviceLost), Some(true), 0),
            "the run queued behind ends as a device failure, direct {direct}"
        );
        assert_eq!(
            (
                volume.write_outstanding(sets[0].1),
                slot_refs(&storage, &sets[0].0)
            ),
            (Some(1), 1),
            "the unwound run's set stays counted until the proven stop, direct {direct}"
        );
        assert_eq!(
            (
                volume.write_outstanding(sets[2].1),
                slot_refs(&storage, &sets[2].0)
            ),
            (Some(0), 0),
            "the longer segment's set counts no command, direct {direct}"
        );
        close_to_the_proven_stop(&mut volume, &control, &mut out, &format!("direct {direct}"));
        every_member_failed(&storage, &volume, &sets[..2], "the proven stop");
        for (_, set) in &sets[..2] {
            assert_eq!(volume.write_terminal_failed(*set), Some(true));
        }
        assert!(
            volume.release_driver().is_ok(),
            "release finds no write set outstanding, direct {direct}"
        );
    }
}

/// After the refused submission's loss query unwinds, `is_lost()` returns true because `armed` is set; `lost` and `table.recorded_loss()` remain false. The first two sets share the sole waiting run. The third set has `units` units available for the next offer.
fn armed_behind_a_caught_unwind<'s, 'a>(
    storage: &'s Storage<TestPlatform>,
    arena: &'a crate::storage::BufferArena<TestPlatform>,
    units: u32,
) -> (
    TestVolume<'s, 'a>,
    SimControl,
    Vec<(ExtentReservation<'s, TestPlatform>, WriteSet)>,
) {
    let (mut volume, control) = attach(storage, arena, TICK);
    let sets = adjacent(storage, &mut volume, &[1, 1, units]);
    for (index, (_, set)) in sets.iter().enumerate().take(2) {
        assert_eq!(segment(&mut volume, arena, *set, index, 1), Ok(()));
    }
    assert_eq!(volume.open_runs.len(), 1, "premise: the two members join");
    control.clear_capture();
    control.refuse_next(super::volume_tests::queue_full());
    control.unwind_next(Some(Unwind::LossQuery));
    let mut out = Vec::with_capacity(8);
    let unwound = catch_unwind(AssertUnwindSafe(|| {
        volume.poll_storage(0, &mut out);
    }));
    assert!(
        unwound.is_err() && control.scripted_unwind().0.is_none(),
        "premise: the loss query behind the refused submit unwinds"
    );
    assert!(
        volume.armed.get() && !volume.lost && !volume.table.recorded_loss(),
        "premise: the caught unwind leaves the volume armed, its loss flag clear and the table's record live"
    );
    assert!(volume.is_lost(), "premise: the armed volume reads as lost");
    assert_eq!(
        (volume.open_runs.len(), volume.write_held),
        (1, 1),
        "premise: the run waits first in line"
    );
    drop(out);
    (volume, control, sets)
}

fn offered_behind_a_caught_unwind(longer: bool) {
    let storage = joined_storage(2 * UNIT);
    let arena = arena_with(4, 8);
    let units = if longer { 3 } else { 1 };
    let (mut volume, control, sets) = armed_behind_a_caught_unwind(&storage, &arena, units);
    let mut out = Vec::with_capacity(8);
    let (calls, queries) = (control.driver_calls(), control.loss_queries());
    let refused = volume.report().writes_refused;
    assert_eq!(
        segment(&mut volume, &arena, sets[2].1, 2, units),
        Err(Refusal::DeviceLost),
        "a write behind the caught unwind is refused as lost"
    );
    assert_eq!(
        (
            control.driver_calls() - calls,
            control.loss_queries() - queries
        ),
        (0, 0),
        "the refused write makes no driver call and no loss query"
    );
    assert_eq!(accepted_writes(&control), [], "no command is submitted");
    assert_eq!(
        volume.report().writes_refused,
        refused,
        "the write takes no submit attempt"
    );
    assert_eq!(
        (
            volume.write_outstanding(sets[2].1),
            slot_refs(&storage, &sets[2].0)
        ),
        (Some(0), 0),
        "the refused write's set counts no command and installs no right"
    );
    if longer {
        assert_eq!(
            volume.open_runs.len(),
            0,
            "the flush ahead of the longer segment ends the waiting run"
        );
        every_member_failed(&storage, &volume, &sets[..2], "the flush behind the unwind");
        for (index, (_, set)) in sets.iter().enumerate().take(2) {
            assert_eq!(
                (
                    volume.write_refusal(*set),
                    volume.write_terminal_failed(*set)
                ),
                (Some(Refusal::DeviceLost), Some(true)),
                "set {index} ends as a device failure"
            );
        }
    } else {
        assert_eq!(
            (volume.open_runs.len(), volume.write_held),
            (1, 1),
            "the refused write opens no run beside the one that waits"
        );
        held_matches_census(&volume, "the refused write");
    }
    control.set_quiesce(super::super::device::sim::QuiesceMode::Reset);
    let mut progress = volume.close();
    every_member_failed(&storage, &volume, &sets[..2], "the close");
    for _ in 0..4 {
        poll(&mut volume, &mut out);
        held_matches_census(&volume, "a poll behind the close");
        progress = volume.close();
    }
    assert!(
        matches!(progress, super::super::device::QuiesceProgress::Quiesced(_)),
        "{progress:?}"
    );
    poll(&mut volume, &mut out);
    every_member_failed(&storage, &volume, &sets[..2], "the proven stop");
    for (_, set) in &sets[..2] {
        assert_eq!(volume.write_terminal_failed(*set), Some(true));
    }
    assert!(
        volume.release_driver().is_ok(),
        "release finds no write set outstanding"
    );
}

#[test]
fn a_serving_clock_that_unwinds_in_the_flush_behind_put_progress_leaves_the_volume_lost_and_the_run_unsubmitted()
 {
    for (unwinds, flush_first) in [(false, false), (true, false), (true, true)] {
        let storage = joined_storage(2 * UNIT);
        let arena = arena_with(4, 8);
        let (mut volume, control) = attach(&storage, &arena, TICK);
        let scripted = Rc::new(Cell::new(false));
        volume.authority.clock =
            Box::new(super::volume_tests::UnwindingClock(Rc::clone(&scripted)));
        let sets = adjacent(&storage, &mut volume, &[1, 1]);
        for (index, (_, set)) in sets.iter().enumerate() {
            assert_eq!(segment(&mut volume, &arena, *set, index, 1), Ok(()));
        }
        assert_eq!(volume.open_runs.len(), 1, "premise: the two members join");
        control.clear_capture();
        let ready = volume.readiness();
        scripted.set(unwinds);
        let unwound = catch_unwind(AssertUnwindSafe(|| volume.flush_writes())).is_err();
        assert_eq!(
            (unwound, scripted.get(), control.gone()),
            (unwinds, false, false),
            "premise: unwinds {unwinds}: the flush's admission reading unwound where scripted, on a live device"
        );
        assert_eq!(
            volume.readiness() == ready,
            !unwinds,
            "unwinds {unwinds}: the unwound flush withdraws readiness"
        );
        assert_eq!(
            volume.is_lost(),
            unwinds,
            "unwinds {unwinds}: the unwound flush leaves the volume lost"
        );
        assert_eq!(
            accepted_writes(&control).len(),
            usize::from(!unwinds),
            "unwinds {unwinds}: the flush that returns submits the run"
        );
        assert!(
            !volume.take_refusal_saved(),
            "unwinds {unwinds}: the first flush saved no refusal, whether it unwound or submitted the run"
        );
        let mut out = Vec::with_capacity(8);
        if flush_first {
            volume.flush_writes();
        } else {
            poll(&mut volume, &mut out);
        }
        assert_eq!(
            volume.is_lost(),
            unwinds,
            "unwinds {unwinds}, flush first {flush_first}: the volume stays lost behind the next call"
        );
        if unwinds {
            let step = if flush_first {
                "the flush first behind the unwound flush"
            } else {
                "the tick first behind the unwound flush"
            };
            assert_eq!(volume.open_runs.len(), 0, "{step} ends the run");
            every_member_failed(&storage, &volume, &sets, step);
            for (index, (_, set)) in sets.iter().enumerate() {
                assert_eq!(
                    (
                        volume.write_refusal(*set),
                        volume.write_terminal_failed(*set)
                    ),
                    (Some(Refusal::DeviceLost), Some(true)),
                    "{step}: saves the loss on set {index}, which ends as a device failure"
                );
            }
        }
        assert_eq!(
            volume.take_refusal_saved(),
            unwinds,
            "unwinds {unwinds}, flush first {flush_first}: the call behind an unwound flush marks the refusal it saved, and the call behind a flush that submitted its run saves none"
        );
        volume.flush_writes();
        poll(&mut volume, &mut out);
        assert_eq!(
            accepted_writes(&control).len(),
            usize::from(!unwinds),
            "unwinds {unwinds}, flush first {flush_first}: no later call submits the run"
        );
        assert!(
            !volume.take_refusal_saved(),
            "unwinds {unwinds}, flush first {flush_first}: no later call saves a second refusal"
        );
        close_to_the_proven_stop(
            &mut volume,
            &control,
            &mut out,
            &format!("unwinds {unwinds}, flush first {flush_first}"),
        );
        if unwinds {
            every_member_failed(&storage, &volume, &sets, "the proven stop");
        }
        assert!(
            volume.release_driver().is_ok(),
            "unwinds {unwinds}: release finds no write set outstanding"
        );
    }
}

#[test]
fn a_segment_short_enough_to_join_offered_behind_a_caught_unwind_is_refused_lost_and_opens_no_run()
{
    offered_behind_a_caught_unwind(false);
}

#[test]
fn a_segment_longer_than_the_join_offered_behind_a_caught_unwind_is_refused_lost_and_ends_the_waiting_run()
 {
    offered_behind_a_caught_unwind(true);
}

/// On an armed volume, `write_at` returns `Err(Refusal::Closed)` before handling loss if the serving machine refuses the token or the volume is closed. Token refusal leaves `armed` set, `lost` false, and the waiting run first in line.
#[test]
fn an_armed_volume_answers_closed_ahead_of_the_loss_and_the_refused_token_s_segment_ends_no_run() {
    for longer in [false, true] {
        let storage = joined_storage(2 * UNIT);
        let arena = arena_with(4, 8);
        let units = if longer { 3 } else { 1 };
        let (mut volume, control, sets) = armed_behind_a_caught_unwind(&storage, &arena, units);
        volume.serve_later_tenure();
        let (calls, queries) = (control.driver_calls(), control.loss_queries());
        assert_eq!(
            segment(&mut volume, &arena, sets[2].1, 2, units),
            Err(Refusal::Closed),
            "longer {longer}: the token's refusal answers ahead of the loss"
        );
        assert_eq!(
            (
                control.driver_calls() - calls,
                control.loss_queries() - queries
            ),
            (0, 0),
            "longer {longer}: the refused segment makes no driver call and no loss query"
        );
        assert!(
            volume.armed.get() && !volume.lost,
            "longer {longer}: the refused segment counts no loss"
        );
        assert_eq!(
            (volume.open_runs.len(), volume.write_held),
            (1, 1),
            "longer {longer}: the refused segment ends no run"
        );
        held_matches_census(&volume, "the refused segment");
        assert_eq!(
            (
                volume.write_outstanding(sets[2].1),
                slot_refs(&storage, &sets[2].0)
            ),
            (Some(0), 0),
            "longer {longer}: the refused segment's set counts no command and installs no right"
        );
    }
    for longer in [false, true] {
        let storage = joined_storage(2 * UNIT);
        let arena = arena_with(4, 8);
        let units = if longer { 3 } else { 1 };
        let (mut volume, control, sets) = armed_behind_a_caught_unwind(&storage, &arena, units);
        control.set_quiesce(super::super::device::sim::QuiesceMode::Reset);
        let _ = volume.close();
        assert!(
            volume.lost && volume.is_closed(),
            "premise: the close of the armed volume counts the loss and closes admission"
        );
        assert_eq!(
            segment(&mut volume, &arena, sets[2].1, 2, units),
            Err(Refusal::Closed),
            "longer {longer}: the close answers ahead of the loss"
        );
        assert_eq!(
            (
                volume.write_outstanding(sets[2].1),
                slot_refs(&storage, &sets[2].0)
            ),
            (Some(0), 0),
            "longer {longer}: the refused segment's set counts no command and installs no right"
        );
    }
}

#[test]
fn a_segment_between_two_open_runs_joins_the_run_opened_first_and_leaves_the_other() {
    const { assert!(3 * UNIT <= JOIN, "premise: the three units fit one join") };
    for first in [0, 2] {
        let storage = full_joined_storage(JOIN);
        let arena = arena_with(4, 8);
        let (mut volume, control) = attach(&storage, &arena, TICK);
        let sets = adjacent(&storage, &mut volume, &[1, 1, 1]);
        control.clear_capture();
        for index in [first, 2 - first] {
            assert_eq!(
                segment(&mut volume, &arena, sets[index].1, index, 1),
                Ok(())
            );
        }
        assert_eq!(
            (volume.open_runs.len(), volume.write_held),
            (2, 2),
            "premise, first {first}: the two segments a unit apart wait in two runs"
        );
        assert_eq!(segment(&mut volume, &arena, sets[1].1, 1, 1), Ok(()));
        held_matches_census(&volume, "the segment between the runs");
        assert_eq!(
            (volume.open_runs.len(), volume.write_held),
            (2, 2),
            "first {first}: the segment joins one run and the other stays its own"
        );
        let mut out = Vec::with_capacity(8);
        poll(&mut volume, &mut out);
        held_matches_census(&volume, "the flush");
        let start = device_byte(&storage, sets[0].0.locator()) as u64;
        let unit = u64::from(UNIT);
        let writes = if first == 0 {
            [(start, 2 * UNIT), (start + 2 * unit, UNIT)]
        } else {
            [(start + unit, 2 * UNIT), (start, UNIT)]
        };
        assert_eq!(
            accepted_writes(&control),
            writes,
            "first {first}: the run opened first leaves with the segment, and the other run alone behind it"
        );
        let report = volume.report();
        assert_eq!((report.writes_submitted, report.write_members), (2, 3));
        super::super::volume_fixture::settle(&mut volume, &control);
        held_matches_census(&volume, "the terminals");
        let bytes = control.device(start as usize, 3 * IO_UNIT);
        for (index, (reservation, set)) in sets.iter().enumerate() {
            let unit = &bytes[index * IO_UNIT..(index + 1) * IO_UNIT];
            assert!(
                unit.iter().all(|&byte| byte == paint(index)),
                "first {first}: set {index}'s unit holds its own bytes"
            );
            let progress = volume.write_progress(*set).expect("live");
            assert!(
                progress.is_ready(),
                "first {first}, set {index}: {progress:?}"
            );
            assert_eq!(
                slot_refs(&storage, reservation),
                0,
                "first {first}: set {index}'s right ends"
            );
        }
        assert_eq!(volume.write_held, 0, "first {first}");
    }
}

const RANGE_REFUSED: SubmitRefusal = SubmitRefusal {
    reason: RefusalReason::InvalidRange,
    code: None,
};

/// A five-unit set at `write_join == write_max` of four units: its one-unit tail and its four-unit header wait in two runs.
fn tail_and_header_at_the_join<'s, 'a>(
    storage: &'s Storage<TestPlatform>,
    arena: &'a crate::storage::BufferArena<TestPlatform>,
    header: bool,
) -> (
    TestVolume<'s, 'a>,
    SimControl,
    (ExtentReservation<'s, TestPlatform>, WriteSet),
) {
    let (mut volume, control) = attach(storage, arena, TICK);
    assert_eq!(
        (volume.segment_len() as u32, volume.write_join),
        (JOIN, JOIN),
        "premise: write_join equals the bytes one command carries"
    );
    let (reservation, set) = write_set(storage, &mut volume, 5);
    control.clear_capture();
    assert_eq!(last_unit(&mut volume, arena, set, 0, 4), Ok(()));
    if header {
        assert_eq!(segment(&mut volume, arena, set, 0, 4), Ok(()));
    }
    assert_eq!(
        volume.open_runs.len(),
        1 + usize::from(header),
        "premise: each segment waits in a run of its own"
    );
    (volume, control, (reservation, set))
}

fn refused_unwritten(
    storage: &Storage<TestPlatform>,
    volume: &TestVolume<'_, '_>,
    control: &SimControl,
    (reservation, set): &(ExtentReservation<'_, TestPlatform>, WriteSet),
    step: &str,
) {
    assert_eq!(
        accepted_writes(control),
        [],
        "{step}: the device takes no command of the set"
    );
    let report = volume.report();
    assert_eq!(
        (report.writes_submitted, report.writes_refused),
        (0, 1),
        "{step}: the tail's run alone takes a submit attempt"
    );
    let progress = volume.write_progress(*set).expect("live");
    assert!(
        progress.failed
            && progress.outstanding_commands == 0
            && progress.outstanding_units == 0
            && progress.completed_units == 0,
        "{step}: {progress:?}"
    );
    assert_eq!(slot_refs(storage, reservation), 0, "{step}");
    assert_eq!(
        (volume.open_runs.len(), volume.write_held),
        (0, 0),
        "{step}"
    );
    held_matches_census(volume, step);
}

/// At `write_join == write_max` the tail and the header of one set wait in two runs before one flush. The device refuses the tail's run for its range, and the flush ends the header's run with no submit attempt.
#[test]
fn a_header_of_the_join_s_size_waiting_in_its_own_run_ends_unwritten_behind_its_refused_tail() {
    let storage = joined_storage(JOIN);
    let arena = arena_with(4, 8);
    let (mut volume, control, set) = tail_and_header_at_the_join(&storage, &arena, true);
    control.refuse_next(RANGE_REFUSED);
    let mut out = Vec::with_capacity(8);
    poll(&mut volume, &mut out);
    refused_unwritten(&storage, &volume, &control, &set, "the flush");
    assert_eq!(volume.write_ends(), 2, "one end a member");
    poll(&mut volume, &mut out);
    refused_unwritten(&storage, &volume, &control, &set, "the next flush");
    assert_eq!(
        segment(&mut volume, &arena, set.1, 0, 4),
        Err(Refusal::Device(RANGE_REFUSED)),
        "a header offered again takes the tail's refusal"
    );
    refused_unwritten(
        &storage,
        &volume,
        &control,
        &set,
        "the header offered again",
    );
}

/// At `write_join == write_max` the header is offered after the flush refused its tail's run: `write_at` returns the saved refusal and the header joins no run.
#[test]
fn a_header_of_the_join_s_size_offered_behind_its_refused_tail_takes_the_refusal_and_joins_no_run()
{
    let storage = joined_storage(JOIN);
    let arena = arena_with(4, 8);
    let (mut volume, control, set) = tail_and_header_at_the_join(&storage, &arena, false);
    control.refuse_next(RANGE_REFUSED);
    let mut out = Vec::with_capacity(8);
    poll(&mut volume, &mut out);
    refused_unwritten(
        &storage,
        &volume,
        &control,
        &set,
        "premise: the refused tail",
    );
    let free = arena.report(PoolKind::ReceiveWrite).free;
    assert_eq!(
        segment(&mut volume, &arena, set.1, 0, 4),
        Err(Refusal::Device(RANGE_REFUSED)),
        "the header takes its tail's refusal"
    );
    assert_eq!(
        arena.report(PoolKind::ReceiveWrite).free,
        free,
        "the refused header's buffer returns"
    );
    refused_unwritten(&storage, &volume, &control, &set, "the refused header");
    poll(&mut volume, &mut out);
    refused_unwritten(&storage, &volume, &control, &set, "the flush behind it");
}

/// Set 0 writes two extents: unit 0, in the run the device refuses for its range, and a unit that shares the later run with a live member, ahead of it or behind it.
/// The flush cuts set 0's member off the later run's end and submits the live member alone, at its own range and with its own bytes.
#[test]
fn a_member_of_a_refused_set_at_an_end_of_its_run_is_cut_and_the_live_member_is_written() {
    for front in [false, true] {
        let storage = joined_storage(JOIN);
        let arena = arena_with(4, 8);
        let (mut volume, control) = attach(&storage, &arena, TICK);
        let sets = adjacent(&storage, &mut volume, &[1, 1, 1, 1]);
        let refused = sets[0].1;
        let (cut, live) = if front { (2, 3) } else { (3, 2) };
        assert_eq!(segment(&mut volume, &arena, refused, 0, 1), Ok(()));
        volume.next_extent(refused, sets[cut].0.locator());
        assert_eq!(segment(&mut volume, &arena, refused, cut, 1), Ok(()));
        assert_eq!(segment(&mut volume, &arena, sets[live].1, live, 1), Ok(()));
        assert_eq!(
            (volume.open_runs.len(), volume.write_outstanding(refused)),
            (2, Some(2)),
            "premise: set 0 holds a member in each run, front {front}"
        );
        let byte = |index: usize| device_byte(&storage, sets[index].0.locator());
        let untouched = control.device(byte(cut), IO_UNIT);
        control.clear_capture();
        control.refuse_next(RANGE_REFUSED);
        let mut out = Vec::with_capacity(8);
        poll(&mut volume, &mut out);
        assert_eq!(
            accepted_writes(&control),
            [(byte(live) as u64, UNIT)],
            "front {front}: the command carries the live member alone"
        );
        let progress = volume.write_progress(refused).expect("live");
        assert!(
            progress.failed
                && progress.outstanding_commands == 0
                && progress.outstanding_units == 0,
            "front {front}: {progress:?}"
        );
        assert_eq!(slot_refs(&storage, &sets[0].0), 0, "front {front}");
        assert_eq!(
            volume.write_outstanding(sets[live].1),
            Some(1),
            "front {front}: the live member awaits its terminal"
        );
        let report = volume.report();
        assert_eq!(
            (
                report.writes_submitted,
                report.write_members,
                report.writes_refused
            ),
            (1, 1, 1),
            "front {front}"
        );
        held_matches_census(&volume, "the cut");
        super::super::volume_fixture::settle(&mut volume, &control);
        assert!(
            volume
                .write_progress(sets[live].1)
                .expect("live")
                .is_ready(),
            "front {front}"
        );
        assert!(
            (control.device(byte(live), IO_UNIT).iter()).all(|&read| read == paint(live)),
            "front {front}: the live member's unit holds its own bytes"
        );
        assert_eq!(
            control.device(byte(cut), IO_UNIT),
            untouched,
            "front {front}: the cut member's unit is as it was"
        );
        assert_eq!(volume.write_ends(), 3, "front {front}: one end a member");
        assert_eq!(volume.idle_runs.len(), volume.runs.len(), "front {front}");
        held_matches_census(&volume, "the terminal");
    }
}

/// Set 0's second member stands between two live members of its run when the device refuses the run of its first for its range. One command writes one unbroken range, so the member stays in the run's command, counted until the terminal, and its set stays failed.
#[test]
fn a_member_of_a_refused_set_between_two_live_members_stays_in_their_command_and_its_set_stays_failed()
 {
    let storage = joined_storage(JOIN);
    let arena = arena_with(4, 8);
    let (mut volume, control) = attach(&storage, &arena, TICK);
    let sets = adjacent(&storage, &mut volume, &[1, 1, 1, 1, 1]);
    let refused = sets[0].1;
    assert_eq!(segment(&mut volume, &arena, refused, 0, 1), Ok(()));
    volume.next_extent(refused, sets[3].0.locator());
    assert_eq!(segment(&mut volume, &arena, sets[2].1, 2, 1), Ok(()));
    assert_eq!(segment(&mut volume, &arena, refused, 3, 1), Ok(()));
    assert_eq!(segment(&mut volume, &arena, sets[4].1, 4, 1), Ok(()));
    assert_eq!(
        volume.open_runs.len(),
        2,
        "premise: set 0's second member joins the later run"
    );
    control.clear_capture();
    control.refuse_next(RANGE_REFUSED);
    let mut out = Vec::with_capacity(8);
    poll(&mut volume, &mut out);
    let start = device_byte(&storage, sets[2].0.locator()) as u64;
    assert_eq!(accepted_writes(&control), [(start, 3 * UNIT)]);
    assert_eq!(
        (
            volume.write_outstanding(refused),
            slot_refs(&storage, &sets[0].0)
        ),
        (Some(1), 1),
        "the enclosed member keeps its count and its set's right until the terminal"
    );
    held_matches_census(&volume, "the flush");
    super::super::volume_fixture::settle(&mut volume, &control);
    for index in [2, 4] {
        assert!(
            volume
                .write_progress(sets[index].1)
                .expect("live")
                .is_ready(),
            "set {index}"
        );
    }
    let progress = volume.write_progress(refused).expect("live");
    assert!(
        progress.failed && !progress.is_ready() && progress.outstanding_commands == 0,
        "{progress:?}"
    );
    assert_eq!(slot_refs(&storage, &sets[0].0), 0);
    held_matches_census(&volume, "the terminal");
}

/// One flush refuses the run of a set's tail for its range and gets a full queue for the next run on a live device, which stays open. The set's header, longer than `write_join`, takes the saved refusal ahead of the `TableFull` of the run that waits.
#[test]
fn a_header_longer_than_the_join_takes_its_tail_s_refusal_while_another_run_waits_behind_a_full_queue()
 {
    let storage = joined_storage(2 * UNIT);
    let arena = arena_with(4, 8);
    let (mut volume, control) = attach(&storage, &arena, TICK);
    let sets = adjacent(&storage, &mut volume, &[5, 1, 1]);
    let (reservation, set) = &sets[0];
    assert_eq!(last_unit(&mut volume, &arena, *set, 0, 4), Ok(()));
    assert_eq!(segment(&mut volume, &arena, sets[2].1, 2, 1), Ok(()));
    assert_eq!(
        volume.open_runs.len(),
        2,
        "premise: the tail's run and a run past a gap wait"
    );
    control.clear_capture();
    let refusal = SubmitRefusal {
        reason: RefusalReason::InvalidRange,
        code: None,
    };
    control.refuse_next(refusal);
    control.refuse_next(super::volume_tests::queue_full());
    assert_eq!(
        segment(&mut volume, &arena, *set, 0, 4),
        Err(Refusal::Device(refusal)),
        "the header takes its tail's refusal"
    );
    assert!(
        !control.gone() && !volume.is_lost(),
        "premise: the device is live"
    );
    let refusals = volume.report().writes_refused;
    assert_eq!(refusals, 2, "premise: the flush met two refusals");

    let waiting = volume.open_runs.len();
    assert_eq!(waiting, 1, "the run behind the full queue still waits");
    assert_eq!(accepted_writes(&control), []);
    let progress = volume.write_progress(*set).expect("live");
    assert!(
        progress.failed && progress.outstanding_commands == 0 && progress.outstanding_units == 0,
        "{progress:?}"
    );
    assert_eq!(slot_refs(&storage, reservation), 0);
    held_matches_census(&volume, "the refused header");
    control.refuse_next(super::volume_tests::queue_full());
    assert_eq!(
        segment(&mut volume, &arena, *set, 0, 4),
        Err(Refusal::Device(refusal)),
        "a header offered again takes the saved refusal ahead of a flush"
    );
    assert_eq!(
        volume.report().writes_refused,
        2,
        "the refused set's segment starts no flush"
    );
    let mut out = Vec::with_capacity(8);
    poll(&mut volume, &mut out);
    assert_eq!(
        volume.report().writes_refused,
        3,
        "premise: the poll's flush takes the scripted full queue"
    );
    poll(&mut volume, &mut out);
    let waiting = device_byte(&storage, sets[2].0.locator()) as u64;
    assert_eq!(accepted_writes(&control), [(waiting, UNIT)]);
    super::super::volume_fixture::settle(&mut volume, &control);
    assert!(volume.write_progress(sets[2].1).expect("live").is_ready());
    held_matches_census(&volume, "the terminal");
}
/// A seven-unit set at a two-unit join sends its three-unit tail and its four-unit header as commands of their own. The tail's call flushes the run that waited, so no run waits at the header's call.
/// The storage closes or withdraws between the two calls: the header takes `Closed` with no submit attempt, and a second offer on the same state takes the same refusal.
#[test]
fn a_segment_longer_than_the_join_is_refused_on_storage_closed_behind_its_set_s_earlier_segment() {
    for close in [false, true] {
        let storage = joined_storage(2 * UNIT);
        let arena = arena_with(4, 8);
        let (mut volume, control) = attach(&storage, &arena, TICK);
        let sets = adjacent(&storage, &mut volume, &[1, 7]);
        let (reservation, set) = &sets[1];
        assert_eq!(segment(&mut volume, &arena, sets[0].1, 0, 1), Ok(()));
        assert_eq!(volume.open_runs.len(), 1, "premise: a run waits");
        control.clear_capture();
        assert_eq!(last_unit(&mut volume, &arena, *set, 1, 4), Ok(()));
        let first = device_byte(&storage, sets[0].0.locator()) as u64;
        let tail = [(first, UNIT), (first + 5 * u64::from(UNIT), 3 * UNIT)];
        assert_eq!(
            accepted_writes(&control),
            tail,
            "premise: the tail's call flushed the run and sent the tail, close {close}"
        );
        assert_eq!(
            volume.open_runs.len(),
            0,
            "premise: no run waits at the header's call, close {close}"
        );
        if close {
            storage.close();
        } else {
            let _ = storage.withdraw();
        }
        for offer in ["first", "second"] {
            assert_eq!(
                segment(&mut volume, &arena, *set, 1, 4),
                Err(Refusal::Closed),
                "close {close}: the {offer} offer of the header"
            );
            assert_eq!(
                accepted_writes(&control),
                tail,
                "close {close}: the {offer} offer sends no command"
            );
            let report = volume.report();
            assert_eq!(
                (report.writes_submitted, report.writes_refused),
                (2, 0),
                "close {close}: the {offer} offer takes no submit attempt"
            );
            let progress = volume.write_progress(*set).expect("live");
            assert_eq!(
                (
                    progress.outstanding_commands,
                    progress.outstanding_units,
                    progress.submitted_units
                ),
                (1, 3, 3),
                "close {close}: the set counts its tail alone behind the {offer} offer"
            );
            assert_eq!(slot_refs(&storage, reservation), 1, "close {close}");
            held_matches_census(&volume, "the refused header");
        }
    }
}

/// A refused run saves its refusal under each member's own identity. A member whose slot holds another generation, or whose recorded allocation incarnation differs, is stale: the record in its slot takes no saved refusal and keeps its counts and its right, and the run's other member takes the refusal.
#[test]
fn a_refused_run_saves_its_refusal_on_the_sets_its_members_name_and_passes_a_stale_member_by() {
    for plant in ["generation", "incarnation"] {
        let storage = joined_storage(JOIN);
        let arena = arena_with(4, 8);
        let (mut volume, control, sets) = joined_pair(&storage, &arena);
        let planted = sets[0].1;
        let regenerated = if plant == "generation" {
            let record = (volume.writes)
                .take(planted.slot, planted.generation)
                .expect("live");
            let Ok((slot, generation)) = volume.writes.insert(record) else {
                panic!("the freed slot takes the record back")
            };
            assert_eq!(
                (slot, generation == planted.generation),
                (planted.slot, false),
                "premise: the record returns to its slot under a new generation"
            );
            WriteSet { slot, generation }
        } else {
            let member = (volume.runs.iter_mut())
                .filter(|run| run.state == super::write::RunState::Open)
                .flat_map(|run| run.members.iter_mut())
                .find(|member| member.set == planted)
                .expect("premise: the planted set is a member of the open run");
            member.incarnation = member.incarnation.wrapping_add(1);
            planted
        };
        let held = volume.write_progress(regenerated).expect("live");
        let stale = volume.report().stale;
        let refusal = SubmitRefusal {
            reason: RefusalReason::InvalidRange,
            code: None,
        };
        control.refuse_next(refusal);
        let mut out = Vec::with_capacity(8);
        poll(&mut volume, &mut out);
        assert_eq!(accepted_writes(&control), [], "{plant}");
        let saved = |volume: &TestVolume<'_, '_>, set: WriteSet| volume.write_refusal(set);
        assert_eq!(
            saved(&volume, regenerated),
            None,
            "{plant}: the record the stale member names takes no saved refusal"
        );
        assert_eq!(
            saved(&volume, sets[1].1),
            Some(Refusal::Device(refusal)),
            "{plant}: the other member's set takes the run's refusal"
        );
        assert_eq!(
            volume.write_progress(regenerated),
            Some(held),
            "{plant}: the planted record keeps its counts"
        );
        assert_eq!(slot_refs(&storage, &sets[0].0), 1, "{plant}: and its right");
        assert_eq!(volume.report().stale, stale + 1, "{plant}");
        assert_eq!(
            (volume.open_runs.len(), volume.write_held),
            (0, 0),
            "{plant}: the run's slot is released"
        );
    }
}

/// The device refuses for its range a run of two members from two sets. Each member's set holds the run's refusal, and each set's later segment, of a further extent and longer than the join, takes that refusal with no submit attempt.
#[test]
fn a_refused_run_of_two_sets_saves_its_refusal_on_each_and_refuses_each_set_s_later_segment() {
    let storage = joined_storage(2 * UNIT);
    let arena = arena_with(4, 8);
    let (mut volume, control) = attach(&storage, &arena, TICK);
    let sets = adjacent(&storage, &mut volume, &[1, 1, 3, 3]);
    for index in [0, 1] {
        assert_eq!(
            segment(&mut volume, &arena, sets[index].1, index, 1),
            Ok(())
        );
    }
    assert_eq!(
        (
            volume.open_runs.len(),
            volume.runs[volume.open_runs[0] as usize].members.len()
        ),
        (1, 2),
        "premise: one run holds a member of each set"
    );
    control.clear_capture();
    let refusal = SubmitRefusal {
        reason: RefusalReason::InvalidRange,
        code: None,
    };
    control.refuse_next(refusal);
    let mut out = Vec::with_capacity(8);
    poll(&mut volume, &mut out);
    every_member_failed(&storage, &volume, &sets[..2], "the refused run");
    for index in [0, 1] {
        let set = sets[index].1;
        assert_eq!(
            volume.write_refusal(set),
            Some(Refusal::Device(refusal)),
            "set {index} holds the run's refusal"
        );
        volume.next_extent(set, sets[index + 2].0.locator());
        assert_eq!(
            segment(&mut volume, &arena, set, index, 3),
            Err(Refusal::Device(refusal)),
            "set {index}'s later segment takes the run's refusal"
        );
        assert_eq!(
            (
                volume.write_outstanding(set),
                slot_refs(&storage, &sets[index].0)
            ),
            (Some(0), 0),
            "set {index} keeps its counts and installs no right"
        );
    }
    assert_eq!(
        accepted_writes(&control),
        [],
        "the device takes no command of either set"
    );
    let report = volume.report();
    assert_eq!(
        (report.writes_submitted, report.writes_refused),
        (0, 1),
        "the run's submit is the one attempt"
    );
    held_matches_census(&volume, "the refused later segments");
}

/// A flush ends a run ahead of any submit for a storage withdrawal, the storage's close cutoff or a loss the receive path read, and saves the refusal on each member's set: `Closed` for the first two and `DeviceLost` for the loss.
/// Each set reads the saved refusal back, and each set's later segment, short enough to join, takes that refusal with no run opened and no submit attempt.
#[test]
fn a_run_refused_ahead_of_its_submit_saves_the_refusal_each_set_s_later_segment_reads_back() {
    for cause in ["withdrawal", "cutoff", "loss"] {
        let storage = joined_storage(JOIN);
        let arena = arena_with(4, 8);
        let (mut volume, control) = attach(&storage, &arena, TICK);
        let sets = adjacent(&storage, &mut volume, &[1, 1, 1, 1]);
        for index in [0, 1] {
            assert_eq!(
                segment(&mut volume, &arena, sets[index].1, index, 1),
                Ok(())
            );
        }
        assert_eq!(
            (
                volume.open_runs.len(),
                volume.runs[volume.open_runs[0] as usize].members.len()
            ),
            (1, 2),
            "premise: one run holds a member of each set, {cause}"
        );
        control.clear_capture();
        let saved = match cause {
            "withdrawal" => {
                let _ = storage.withdraw();
                Refusal::Closed
            }
            "cutoff" => {
                storage.close();
                Refusal::Closed
            }
            _ => {
                control.set_gone();
                assert!(volume.is_lost(), "premise: the receive path reads the loss");
                Refusal::DeviceLost
            }
        };
        let mut out = Vec::with_capacity(8);
        poll(&mut volume, &mut out);
        every_member_failed(&storage, &volume, &sets[..2], cause);
        let attempts = |volume: &TestVolume<'_, '_>| {
            let report = volume.report();
            (report.writes_submitted, report.writes_refused)
        };
        assert_eq!(
            attempts(&volume),
            (0, 0),
            "{cause}: the flush ends the run with no submit attempt"
        );
        for index in [0, 1] {
            let set = sets[index].1;
            assert_eq!(
                volume.write_refusal(set),
                Some(saved),
                "{cause}: set {index} holds the refusal the flush saved"
            );
            assert_eq!(
                volume.write_terminal_failed(set),
                Some(cause == "loss"),
                "{cause}: set {index} fails as a device failure for the loss alone"
            );
            volume.next_extent(set, sets[index + 2].0.locator());
            assert_eq!(
                segment(&mut volume, &arena, set, index, 1),
                Err(saved),
                "{cause}: set {index}'s later segment takes the saved refusal"
            );
            assert_eq!(
                (
                    volume.write_outstanding(set),
                    slot_refs(&storage, &sets[index].0)
                ),
                (Some(0), 0),
                "{cause}: set {index} keeps its counts and installs no right"
            );
        }
        assert_eq!(
            (volume.open_runs.len(), volume.write_held),
            (0, 0),
            "{cause}: the later segments open no run"
        );
        assert_eq!(accepted_writes(&control), [], "{cause}");
        assert_eq!(
            attempts(&volume),
            (0, 0),
            "{cause}: the later segments take no submit attempt"
        );
        held_matches_census(&volume, cause);
    }
}

/// `join_at` judges the write room ahead of the buffer's span. At zero room a segment that needs a new run is refused `TableFull` in a buffer shorter than its span, and the same offer is refused `SpanTooLong` once the runs' terminals return the room.
#[test]
fn a_buffer_shorter_than_its_span_is_refused_table_full_at_zero_room_and_span_too_long_with_room() {
    let storage = storage_changed(4, |volume| volume.write_join = JOIN).expect("valid");
    let arena = arena_with(4, 16);
    let (mut volume, control) = attach(&storage, &arena, TICK);
    let room = volume.write_room() as usize;
    let mut units = vec![2; room];
    units.push(3);
    let sets = adjacent(&storage, &mut volume, &units);
    for (index, (_, set)) in sets.iter().enumerate().take(room) {
        assert_eq!(last_unit(&mut volume, &arena, *set, index, 1), Ok(()));
    }
    assert_eq!(volume.write_room(), 0, "premise: no write room");
    let (reservation, set) = (&sets[room].0, sets[room].1);
    let refusal = short_buffer_offer(&mut volume, &arena, set);
    assert!(
        matches!(refusal, Refusal::TableFull { .. }),
        "at zero room: {refusal:?}"
    );
    let mut out = Vec::with_capacity(8);
    poll(&mut volume, &mut out);
    super::super::volume_fixture::settle(&mut volume, &control);
    assert!(
        volume.write_room() > 0 && volume.open_runs.is_empty(),
        "premise: the terminals returned the room"
    );
    assert_eq!(
        short_buffer_offer(&mut volume, &arena, set),
        Refusal::SpanTooLong,
        "with room"
    );
    let progress = volume.write_progress(set).expect("live");
    assert_eq!(
        (progress.outstanding_commands, progress.submitted_units),
        (0, 0)
    );
    assert_eq!(slot_refs(&storage, reservation), 0, "no right installed");
    held_matches_census(&volume, "the refusals");
}

/// Offers the last two units of `set`'s three-unit extent in the arena's one-unit maintenance buffer and returns the refusal, with the buffer back in its pool. The segment starts one unit past the extent's start, so it is adjacent to no run of an earlier extent.
fn short_buffer_offer<'a>(
    volume: &mut TestVolume<'_, 'a>,
    arena: &'a crate::storage::BufferArena<TestPlatform>,
    set: WriteSet,
) -> Refusal {
    let small = arena.acquire(PoolKind::Maintenance).expect("a free buffer");
    assert!(
        small.capacity() < 2 * IO_UNIT,
        "premise: a one-unit buffer under a two-unit segment"
    );
    let (back, refusal) = volume
        .write_at(set, small, 1)
        .expect_err("the short buffer is refused");
    assert_eq!(back.kind(), PoolKind::Maintenance, "the buffer comes back");
    refusal
}

/// The one-byte code of a saved refusal reads back every refusal a flush can save. A refusal without data and a driver's reason read back as themselves, a driver's own code reads back absent, and a full table or device queue, which the flush saves only behind a loss it read, reads back `DeviceLost`.
#[test]
fn a_saved_refusal_s_code_reads_back_its_refusal_and_a_full_queue_as_the_loss() {
    use super::write::SavedRefusal;
    let device = |reason, code| Refusal::Device(SubmitRefusal { reason, code });
    assert_eq!(size_of::<SavedRefusal>(), 1);
    assert_eq!(SavedRefusal::None.refusal(), None);
    for refusal in [
        Refusal::Closed,
        Refusal::DeviceLost,
        Refusal::Stopped,
        Refusal::ForeignArena,
        Refusal::OutOfCapacity,
        Refusal::TooLong,
        Refusal::SpanTooLong,
        Refusal::Unaligned,
        Refusal::ReservationBuffer,
        Refusal::NotBefore,
        Refusal::TickQuota,
    ] {
        assert_eq!(
            SavedRefusal::of(refusal).refusal(),
            Some(refusal),
            "{refusal:?}"
        );
    }
    for reason in [
        RefusalReason::InvalidRange,
        RefusalReason::DeviceGone,
        RefusalReason::NotVerified,
        RefusalReason::Unsupported,
    ] {
        for code in [None, Some(-22)] {
            assert_eq!(
                SavedRefusal::of(device(reason, code)).refusal(),
                Some(device(reason, None)),
                "{reason:?} with the driver's code {code:?}"
            );
        }
    }
    for full in [
        Refusal::TableFull { abandoned: 3 },
        device(RefusalReason::QueueFull, Some(-11)),
    ] {
        assert_eq!(
            SavedRefusal::of(full).refusal(),
            Some(Refusal::DeviceLost),
            "{full:?}"
        );
    }
}

/// At the deadline sample between the pick that takes a joined command's `Written` terminal and the terminal's apply, the driver latches the device's loss, with the members' token admitted at that sample and with its window ended there, or the driver's loss query unwinds.
/// On the lost device every member completes no unit and its set fails as a device failure, whatever its token reads. Behind the unwound query the run stays charged, and the proven stop ends every member.
#[test]
fn a_loss_latched_between_the_pick_and_the_apply_fails_every_member_of_a_written_command() {
    use super::super::device::sim::AtSample;
    for (act, expired) in [
        (AtSample::Gone, false),
        (AtSample::Gone, true),
        (AtSample::UnwindLossQuery, false),
    ] {
        let storage = joined_storage(JOIN);
        let arena = arena_with(4, 8);
        let (mut volume, control, sets) = joined_pair(&storage, &arena);
        let time = Rc::new(Cell::new(0));
        volume.authority.clock = Box::new(Clock(Rc::clone(&time)));
        let end = volume
            .authority
            .machine
            .window_end()
            .expect("premise: the serving window has an end");
        time.set(end - 1);
        let mut out = Vec::with_capacity(8);
        poll(&mut volume, &mut out);
        assert_eq!(
            accepted_writes(&control).len(),
            1,
            "premise: the joined command is at the device, {act:?}, expired {expired}"
        );
        let clock = std::mem::replace(
            &mut volume.authority.clock,
            Box::new(super::gate_fixture::ZeroClock),
        );
        volume.set_serving_clock(Box::new(control.sampled(clock)));
        control.at_sample(act);
        if expired {
            time.set(end);
        }
        control.tick(64);
        let unwound = catch_unwind(AssertUnwindSafe(|| poll(&mut volume, &mut out))).is_err();
        let unwinds = act == AtSample::UnwindLossQuery;
        assert_eq!(
            (unwound, control.gone()),
            (unwinds, !unwinds),
            "premise: the act landed at the sample behind the pick, {act:?}, expired {expired}"
        );
        if unwinds {
            assert_eq!(
                (volume.write_held, volume.unwound_writes),
                (1, 1),
                "the run stays charged behind the unwound query"
            );
            held_matches_census(&volume, "the unwound query");
            for (index, (reservation, set)) in sets.iter().enumerate() {
                assert_eq!(
                    (
                        volume.write_outstanding(*set),
                        slot_refs(&storage, reservation)
                    ),
                    (Some(1), 1),
                    "set {index} keeps its count and its right"
                );
            }
            control.set_quiesce(super::super::device::sim::QuiesceMode::Reset);
            let mut progress = volume.close();
            for _ in 0..4 {
                poll(&mut volume, &mut out);
                held_matches_census(&volume, "a poll behind the close");
                progress = volume.close();
            }
            assert!(
                matches!(progress, super::super::device::QuiesceProgress::Quiesced(_)),
                "{progress:?}"
            );
            poll(&mut volume, &mut out);
        }
        every_member_failed(&storage, &volume, &sets, "the terminal on the lost device");
        for (index, (_, set)) in sets.iter().enumerate() {
            assert_eq!(
                volume.write_terminal_failed(*set),
                Some(true),
                "set {index} fails as a device failure, {act:?}, expired {expired}"
            );
        }
        if unwinds {
            assert!(
                volume.release_driver().is_ok(),
                "release finds no write set outstanding"
            );
        } else {
            let report = volume.report();
            assert_eq!(
                (report.writes_done, report.writes_failed),
                (0, 1),
                "{act:?}, expired {expired}"
            );
        }
    }
}

/// On a device whose attach facts lend the read share, an idle volume's runs take the write share, the unclaimed metadata slot and each read slot but one, each run charged by the call that opens it. A read admitted ahead of their flush submits its first command into the read slot kept back and ends the lending. The flush behind it submits each run into the slot the run was charged, so the table is full with the read's command outstanding, and the read delivers its payload.
#[test]
fn open_runs_take_every_idle_read_slot_but_one_and_a_read_takes_the_kept_slot_before_their_flush() {
    const READS: u32 = 3;
    let storage = storage_changed(READS, |volume| {
        volume.write_join = JOIN;
        volume.hold_full = true;
    })
    .expect("valid");
    let arena = arena_with(4, 16);
    let (mut volume, control) = attach(&storage, &arena, TICK);
    let depth = u32::from(DEPTH);
    let shares = volume.write_share() + 1;
    assert_eq!(
        shares,
        depth - READS,
        "premise: the write share and one metadata slot"
    );
    assert_eq!(
        volume.write_room(),
        depth - 1,
        "premise: the idle volume lends each read slot but one"
    );
    let runs = depth as usize - 1;
    let sets = adjacent(&storage, &mut volume, &vec![2; runs]);
    for (index, (_, set)) in sets.iter().enumerate() {
        assert_eq!(last_unit(&mut volume, &arena, *set, index, 1), Ok(()));
        assert_eq!(volume.open_runs.len(), index + 1, "a gap opens a run");
    }
    assert_eq!(volume.write_room(), 0, "the runs hold the lent slots");
    assert_eq!(
        volume.table_report().free_slots,
        depth,
        "no run is submitted ahead of its flush"
    );
    assert_eq!(
        volume.borrowed_read_slots(),
        READS - 1,
        "the open runs above the write and metadata shares"
    );
    assert!(!volume.share_full(), "one read slot stays for a read");
    held_matches_census(&volume, "the runs opened");

    let placed = record(3, 0, CHUNK, SESSION, 1);
    place(&storage, &control, &placed);
    let submitted = volume.report().reads_submitted;
    let op = volume.read_raw(&placed.read, u64::MAX).expect("admitted");
    assert_eq!(
        volume.report().reads_submitted,
        submitted + 1,
        "the read's first command takes the slot kept back"
    );
    assert!(
        volume.share_full(),
        "the read holds the one slot the runs left"
    );
    assert_eq!(
        volume.open_runs.len(),
        runs,
        "the read's submit flushes no run"
    );

    control.clear_capture();
    let mut out = Vec::with_capacity(8);
    poll(&mut volume, &mut out);
    assert!(out.is_empty(), "the read's command is outstanding: {out:?}");
    assert_eq!(
        accepted_writes(&control).len(),
        runs,
        "the flush submits each run as one command"
    );
    assert!(volume.open_runs.is_empty());
    assert_eq!(volume.table_report().free_slots, 0);
    assert_eq!(volume.write_room(), 0, "a live read ends the lending");
    held_matches_census(&volume, "the flush");

    let delivered = super::super::volume_fixture::drive(&mut volume, &control, op);
    assert_eq!(delivered.status, ReadStatus::Complete);
    assert_eq!(delivered.bytes, placed.payload);
    super::super::volume_fixture::settle(&mut volume, &control);
    held_matches_census(&volume, "the terminals");
    for (index, (reservation, set)) in sets.iter().enumerate() {
        let progress = volume.write_progress(*set).expect("live");
        assert_eq!(
            (progress.completed_units, progress.failed),
            (1, false),
            "set {index}"
        );
        assert_eq!(slot_refs(&storage, reservation), 0, "set {index}");
    }
    assert_eq!(
        volume.write_room(),
        depth - 1,
        "the idle volume lends again"
    );
}

/// Setting the cell to `Some(skip)` makes `now_us` return `Some(0)` for `skip` calls, unwind on the next call, then resume returning `Some(0)`.
struct UnwindingBehind(Rc<Cell<Option<u32>>>);

impl ServingClock for UnwindingBehind {
    fn now_us(&self) -> Option<u64> {
        if let Some(skip) = self.0.take() {
            match skip.checked_sub(1) {
                Some(skip) => self.0.set(Some(skip)),
                None => std::panic::resume_unwind(Box::new("the serving clock unwinds")),
            }
        }
        Some(0)
    }
}

#[test]
fn a_serving_clock_that_unwinds_in_the_flush_ahead_of_a_longer_segment_leaves_the_volume_lost_and_the_run_unsubmitted()
 {
    use super::write::RunState;
    for unwinds in [false, true] {
        let storage = joined_storage(2 * UNIT);
        let arena = arena_with(4, 8);
        let (mut volume, control) = attach(&storage, &arena, TICK);
        let scripted = Rc::new(Cell::new(None));
        volume.authority.clock = Box::new(UnwindingBehind(Rc::clone(&scripted)));
        let sets = adjacent(&storage, &mut volume, &[1, 1, 3]);
        for (index, (_, set)) in sets.iter().enumerate().take(2) {
            assert_eq!(segment(&mut volume, &arena, *set, index, 1), Ok(()));
        }
        assert_eq!(volume.open_runs.len(), 1, "premise: the two members join");
        let run = volume.open_runs[0] as usize;
        assert_eq!(
            volume.runs[run].state,
            RunState::Open,
            "premise: no flush sealed the run"
        );
        control.clear_capture();
        let ready = volume.readiness();
        let calls = control.driver_calls();
        if unwinds {
            scripted.set(Some(0));
        }
        let offered = catch_unwind(AssertUnwindSafe(|| {
            segment(&mut volume, &arena, sets[2].1, 2, 3)
        }));
        assert_eq!(
            (offered.is_err(), scripted.get(), control.gone()),
            (unwinds, None, false),
            "premise: unwinds {unwinds}: the call's first reading unwound where scripted, on a live device"
        );
        let first = device_byte(&storage, sets[0].0.locator()) as u64;
        if unwinds {
            assert_eq!(
                (volume.open_runs.len(), volume.runs[run].state),
                (1, RunState::Sealed),
                "premise: the reading that unwound is the flush's: the flush sealed the run, which waits first in line"
            );
            assert_eq!(
                control.driver_calls(),
                calls,
                "premise: the flush unwound ahead of any driver call"
            );
        } else {
            assert_eq!(offered.ok(), Some(Ok(())), "the flush that returns");
        }
        assert_eq!(
            volume.readiness() == ready,
            !unwinds,
            "unwinds {unwinds}: the unwound flush withdraws readiness"
        );
        assert_eq!(
            volume.is_lost(),
            unwinds,
            "unwinds {unwinds}: the unwound flush leaves the volume lost"
        );
        let written = if unwinds {
            vec![]
        } else {
            vec![(first, 2 * UNIT), (first + 2 * u64::from(UNIT), 3 * UNIT)]
        };
        assert_eq!(
            accepted_writes(&control),
            written,
            "unwinds {unwinds}: the flush that returns submits the run, and the segment follows it"
        );
        if unwinds {
            assert_eq!(
                segment(&mut volume, &arena, sets[2].1, 2, 3),
                Err(Refusal::DeviceLost),
                "the segment offered again is refused as lost"
            );
            assert_eq!(
                volume.open_runs.len(),
                0,
                "the flush ahead of the second offer ends the run"
            );
            every_member_failed(&storage, &volume, &sets[..2], "the flush behind the unwind");
            for (index, (_, set)) in sets.iter().enumerate().take(2) {
                assert_eq!(
                    (
                        volume.write_refusal(*set),
                        volume.write_terminal_failed(*set)
                    ),
                    (Some(Refusal::DeviceLost), Some(true)),
                    "set {index} ends as a device failure"
                );
            }
            assert_eq!(
                (
                    volume.write_outstanding(sets[2].1),
                    slot_refs(&storage, &sets[2].0)
                ),
                (Some(0), 0),
                "the refused segment's set counts no command and installs no right"
            );
            assert_eq!(
                accepted_writes(&control),
                [],
                "no later call submits the run"
            );
        }
        let mut out = Vec::with_capacity(8);
        control.set_quiesce(super::super::device::sim::QuiesceMode::Reset);
        let mut progress = volume.close();
        for _ in 0..4 {
            poll(&mut volume, &mut out);
            progress = volume.close();
        }
        assert!(
            matches!(progress, super::super::device::QuiesceProgress::Quiesced(_)),
            "unwinds {unwinds}: {progress:?}"
        );
        poll(&mut volume, &mut out);
        assert!(
            volume.release_driver().is_ok(),
            "unwinds {unwinds}: release finds no write set outstanding"
        );
    }
}

#[test]
fn a_quiesced_joined_command_fails_every_member() {
    let storage = joined_storage(JOIN);
    let arena = arena_with(4, 8);
    let (mut volume, control, sets) = joined_pair(&storage, &arena);
    let mut out = Vec::with_capacity(8);
    poll(&mut volume, &mut out);
    assert_eq!(
        (accepted_writes(&control).len(), volume.unwound_writes),
        (1, 0),
        "premise: the device holds the joined command, whose submit returned"
    );
    for (index, (reservation, set)) in sets.iter().enumerate() {
        assert_eq!(
            (
                volume.write_outstanding(*set),
                slot_refs(&storage, reservation)
            ),
            (Some(1), 1),
            "premise: set {index} awaits the command's terminal"
        );
    }
    control.set_quiesce(super::super::device::sim::QuiesceMode::Reset);
    let mut progress = volume.close();
    for _ in 0..4 {
        poll(&mut volume, &mut out);
        held_matches_census(&volume, "a poll behind the close");
        progress = volume.close();
    }
    assert!(
        matches!(progress, super::super::device::QuiesceProgress::Quiesced(_)),
        "{progress:?}"
    );
    poll(&mut volume, &mut out);
    every_member_failed(&storage, &volume, &sets, "the quiesced command");
    for (index, (_, set)) in sets.iter().enumerate() {
        assert_eq!(
            volume.write_terminal_failed(*set),
            Some(true),
            "set {index} fails as a device failure"
        );
    }
    let report = volume.report();
    assert_eq!(
        (report.writes_done, report.writes_failed),
        (0, 1),
        "one command failed"
    );
    assert_eq!(volume.write_ends(), 2, "one end a member");
    assert!(
        volume.release_driver().is_ok(),
        "release finds no write set outstanding"
    );
}

#[test]
fn a_run_whose_metadata_is_no_longer_open_at_the_flush_ends_unwritten_and_fails_each_set() {
    let storage = joined_storage(JOIN);
    let arena = arena_with(4, 8);
    let (mut volume, control, sets) = joined_pair(&storage, &arena);
    volume.metadata.phase = super::metadata::Phase::Ended;
    assert!(
        !volume.admits_payload_writes() && !volume.is_lost() && !control.gone(),
        "premise: the planted phase leaves the metadata closed on a live volume"
    );
    let mut out = Vec::with_capacity(8);
    poll(&mut volume, &mut out);
    assert_eq!(accepted_writes(&control), [], "no member is written");
    let report = volume.report();
    assert_eq!(
        (report.writes_submitted, report.writes_refused),
        (0, 0),
        "the flush ends the run with no submit attempt"
    );
    every_member_failed(&storage, &volume, &sets, "the flush on the closed metadata");
    for (index, (_, set)) in sets.iter().enumerate() {
        assert_eq!(
            (
                volume.write_refusal(*set),
                volume.write_terminal_failed(*set)
            ),
            (Some(Refusal::Closed), Some(false)),
            "set {index} ends refused, with no device failure"
        );
    }
}

#[test]
fn a_run_past_the_turn_s_write_allowance_waits_sealed_and_goes_out_first_in_the_next_turn() {
    use super::write::RunState;
    let storage = full_joined_storage(JOIN);
    let arena = arena_with(4, 8);
    let (mut volume, control) = attach(&storage, &arena, TICK);
    let sets = adjacent(&storage, &mut volume, &[1, 1, 1, 1]);
    volume.begin_write_turn(1, 0);
    for index in [0, 2] {
        assert_eq!(
            segment(&mut volume, &arena, sets[index].1, index, 1),
            Ok(())
        );
    }
    assert_eq!(volume.open_runs.len(), 2, "premise: a gap opens two runs");
    control.clear_capture();
    volume.flush_writes();
    let first = device_byte(&storage, sets[0].0.locator()) as u64;
    let unit = u64::from(UNIT);
    assert_eq!(
        accepted_writes(&control),
        [(first, UNIT)],
        "the turn's one write command goes to the first run"
    );
    assert_eq!(
        volume.open_runs.len(),
        1,
        "the run past the allowance waits"
    );
    let waiting = volume.open_runs[0] as usize;
    assert_eq!(
        volume.runs[waiting].state,
        RunState::Sealed,
        "the waiting run is sealed"
    );
    held_matches_census(&volume, "the spent allowance");
    let mut out = Vec::with_capacity(8);
    poll(&mut volume, &mut out);
    volume.flush_writes();
    assert_eq!(
        accepted_writes(&control).len(),
        1,
        "a later flush of the same turn submits nothing"
    );
    assert_eq!(segment(&mut volume, &arena, sets[3].1, 3, 1), Ok(()));
    assert_eq!(
        (volume.open_runs.len(), volume.runs[waiting].members.len()),
        (2, 1),
        "the sealed run takes no member: the adjacent segment opens a run of its own"
    );
    held_matches_census(&volume, "the later segment");
    volume.begin_write_turn(1, 0);
    volume.flush_writes();
    assert_eq!(
        accepted_writes(&control),
        [(first, UNIT), (first + 2 * unit, UNIT)],
        "the next turn's one command goes to the run that waited, first in line"
    );
    assert_eq!(volume.open_runs.len(), 1, "the later run waits its turn");
    volume.begin_write_turn(1, 0);
    volume.flush_writes();
    assert_eq!(
        accepted_writes(&control),
        [
            (first, UNIT),
            (first + 2 * unit, UNIT),
            (first + 3 * unit, UNIT)
        ]
    );
    super::super::volume_fixture::settle(&mut volume, &control);
    for index in [0, 2, 3] {
        let progress = volume.write_progress(sets[index].1).expect("live");
        assert!(progress.is_ready(), "set {index}: {progress:?}");
        assert_eq!(slot_refs(&storage, &sets[index].0), 0, "set {index}");
    }
    held_matches_census(&volume, "the terminals");
}

#[test]
fn a_joined_segment_over_a_slot_count_above_zero_panics_before_it_joins_a_run() {
    use super::super::word;
    let storage = joined_storage(JOIN);
    let arena = arena_with(4, 8);
    let (mut volume, control) = attach(&storage, &arena, TICK);
    let sets = adjacent(&storage, &mut volume, &[1, 1]);
    assert_eq!(segment(&mut volume, &arena, sets[0].1, 0, 1), Ok(()));
    let (reservation, set) = (&sets[1].0, sets[1].1);
    let slot = reservation.id().slot_index();
    let pool = storage.live_pool().expect("live");
    let clean = pool.word(slot);
    assert_eq!(
        (word::refs(clean), volume.write_outstanding(set)),
        (0, Some(0)),
        "premise: the set counts nothing and its slot holds no right"
    );
    pool.edit_word(slot, |current| current + word::REF);
    let planted = pool.word(slot);
    assert_eq!(word::refs(planted), 1, "premise: the planted count is one");
    let progress = volume.write_progress(set);
    let run = volume.open_runs[0] as usize;
    let held = (
        volume.write_held,
        volume.open_runs.len(),
        volume.runs[run].members.len(),
        volume.runs[run].len,
    );
    control.clear_capture();
    let panicked = catch_unwind(AssertUnwindSafe(|| {
        let _ = segment(&mut volume, &arena, set, 1, 1);
    }));
    let payload = panicked.expect_err("the install's refusal");
    assert_eq!(
        payload.downcast_ref::<&str>(),
        Some(&"a filling slot's count is nonzero or its word names another object")
    );
    assert_eq!(
        pool.word(slot),
        planted,
        "the refused install wrote nothing"
    );
    assert_eq!(
        volume.write_progress(set),
        progress,
        "the set counts nothing"
    );
    assert_eq!(
        (
            volume.write_held,
            volume.open_runs.len(),
            volume.runs[run].members.len(),
            volume.runs[run].len,
        ),
        held,
        "the waiting run takes no member and no byte"
    );
    held_matches_census(&volume, "the refused install");
    pool.edit_word(slot, |_| clean);
    assert_eq!(segment(&mut volume, &arena, set, 1, 1), Ok(()));
    assert_eq!(
        (pool.word(slot), volume.runs[run].members.len()),
        (clean + word::REF, 2),
        "from a zero count the same segment installs one right and joins the run"
    );
    let mut out = Vec::with_capacity(8);
    poll(&mut volume, &mut out);
    super::super::volume_fixture::settle(&mut volume, &control);
    for (index, (reservation, set)) in sets.iter().enumerate() {
        assert!(
            volume.write_progress(*set).expect("live").is_ready(),
            "set {index}"
        );
        assert_eq!(slot_refs(&storage, reservation), 0, "set {index}");
    }
}

#[test]
fn a_member_whose_window_ends_between_its_submit_and_its_terminal_completes_no_unit_and_its_set_fails()
 {
    let storage = joined_storage(JOIN);
    let arena = arena_with(4, 8);
    let (mut volume, control) = attach(&storage, &arena, TICK);
    let time = Rc::new(Cell::new(0));
    volume.authority.clock = Box::new(Clock(Rc::clone(&time)));
    let sets = adjacent(&storage, &mut volume, &[1, 1]);
    let end = volume
        .authority
        .machine
        .window_end()
        .expect("premise: the serving window has an end");
    time.set(end - 1);
    let mut out = Vec::with_capacity(8);
    volume.poll_terminals(0, &out);
    for (index, (_, set)) in sets.iter().enumerate() {
        assert_eq!(
            segment(&mut volume, &arena, *set, index, 1),
            Ok(()),
            "joined inside the window"
        );
    }
    control.clear_capture();
    poll(&mut volume, &mut out);
    let first = device_byte(&storage, sets[0].0.locator());
    assert_eq!(
        accepted_writes(&control),
        [(first as u64, 2 * UNIT)],
        "premise: the joined command is submitted inside the window"
    );
    time.set(end);
    control.tick(64);
    poll(&mut volume, &mut out);
    assert!(
        !control.gone() && !volume.is_lost(),
        "premise: the device is live"
    );
    assert!(
        volume
            .admit_authority_at_sample(Admitted::Fill, volume.serving_token())
            .is_err(),
        "premise: the window ended at the sample the terminal applied behind"
    );
    let bytes = control.device(first, 2 * IO_UNIT);
    for index in 0..2 {
        let unit = &bytes[index * IO_UNIT..(index + 1) * IO_UNIT];
        assert!(
            unit.iter().all(|&byte| byte == paint(index)),
            "premise: the device wrote member {index}'s unit"
        );
    }
    every_member_failed(&storage, &volume, &sets, "the terminal behind the window");
    for (index, (_, set)) in sets.iter().enumerate() {
        assert_eq!(
            volume.write_terminal_failed(*set),
            Some(false),
            "set {index}: the device wrote it"
        );
    }
    let report = volume.report();
    assert_eq!(
        (report.writes_done, report.writes_failed),
        (0, 1),
        "the command counts failed"
    );
}

#[test]
fn a_foreign_or_reservation_buffer_at_zero_room_is_refused_for_its_buffer_ahead_of_table_full() {
    let storage = storage_changed(4, |volume| volume.write_join = JOIN).expect("valid");
    let arena = arena_with(4, 16);
    let other = super::super::volume_fixture::pools_maintained(
        TestPlatform::heap(4096),
        (4, super::volume_tests::BUFFER),
        (8, super::volume_tests::BUFFER),
        (1, 4096),
        1,
    );
    let (mut volume, _control) = attach(&storage, &arena, TICK);
    let room = volume.write_room() as usize;
    let sets = adjacent(&storage, &mut volume, &vec![2; room + 1]);
    for (index, (_, set)) in sets.iter().enumerate().take(room) {
        assert_eq!(last_unit(&mut volume, &arena, *set, index, 1), Ok(()));
    }
    assert_eq!(volume.write_room(), 0, "premise: no write room");
    let (reservation, set) = (&sets[room].0, sets[room].1);
    let before = volume.write_progress(set);
    let runs = volume.open_runs.len();
    for (kind, refusal) in [
        (PoolKind::ReceiveWrite, Refusal::ForeignArena),
        (PoolKind::Reservation, Refusal::ReservationBuffer),
    ] {
        let buffer = other.acquire(kind).expect("a free buffer");
        let (back, refused) = volume
            .write_at(set, buffer, 1)
            .expect_err("refused for its buffer");
        assert_eq!(
            refused, refusal,
            "{kind:?}: the buffer's refusal comes ahead of the TableFull of zero room"
        );
        assert_eq!(back.kind(), kind, "{kind:?}: the same buffer comes back");
        drop(back);
        assert_eq!(volume.write_progress(set), before, "{kind:?}");
        assert_eq!(slot_refs(&storage, reservation), 0, "{kind:?}");
        assert_eq!(volume.open_runs.len(), runs, "{kind:?}: no run opens");
        held_matches_census(&volume, "the refusal");
    }
    let own = arena
        .acquire(PoolKind::ReceiveWrite)
        .expect("a free buffer");
    let (_, refused) = volume
        .write_at(set, own, 1)
        .expect_err("refused at zero room");
    assert!(
        matches!(refused, Refusal::TableFull { .. }),
        "premise: the volume's own buffer meets the TableFull of zero room: {refused:?}"
    );
}

#[test]
fn a_serving_clock_that_unwinds_at_a_write_s_own_reading_leaves_the_volume_lost_and_the_fill_s_retry_lost()
 {
    use super::super::publish_tests::key;
    use super::super::readiness::State;
    use super::super::volume_fixture::{Device, ample_io};
    use super::super::writable_tests::{bytes, reserve};
    use crate::storage::ReceiveError;
    for (join, skip) in [(0, 0), (2 * UNIT, 0), (2 * UNIT, 1)] {
        let row = format!("write_join {join}, the reading behind {skip}");
        let storage = crate::storage::owner_fixture::storage_joining(join);
        let buffers = crate::storage::owner_fixture::arena(8);
        let mut dev = Device::new(&storage, &buffers);
        let scripted = Rc::new(Cell::new(None));
        dev.volume.authority.clock = Box::new(UnwindingBehind(Rc::clone(&scripted)));
        let mut waiting = reserve(&storage, &key(1), 4, 100).expect("a fill record");
        if join > 0 {
            let taken = waiting.receive(&mut dev.volume, &bytes(104, 1), &mut ample_io());
            assert_eq!(taken, Ok(104), "{row}");
            assert_eq!(
                dev.volume.waiting_runs(),
                1,
                "premise: {row}: the one-unit record waits in a run"
            );
        }
        let mut fill = reserve(&storage, &key(2), 4, 10_000).expect("a fill record");
        let input = bytes(10_004, 2);
        dev.control.clear_capture();
        assert_eq!(
            dev.volume.readiness(),
            State::Live,
            "premise: {row}: the volume serves"
        );
        scripted.set(Some(skip));
        let unwound = catch_unwind(AssertUnwindSafe(|| {
            fill.receive(&mut dev.volume, &input, &mut ample_io())
        }))
        .is_err();
        assert_eq!(
            (unwound, scripted.get(), dev.control.gone()),
            (true, None, false),
            "premise: {row}: the scripted reading unwound on a live device"
        );
        assert_eq!(
            accepted_writes(&dev.control).len(),
            usize::from(skip > 0),
            "premise: {row}: the flush that returned submitted the waiting run, and the segment took no command"
        );
        assert_eq!(
            dev.volume.readiness(),
            State::Withheld,
            "{row}: the unwound reading withdraws readiness"
        );
        assert!(
            dev.volume.is_lost(),
            "{row}: the unwound reading leaves the volume lost"
        );
        assert_eq!(
            fill.receive(&mut dev.volume, &[], &mut ample_io()),
            Err(ReceiveError::Lost),
            "{row}: the fill's empty retry reports the loss"
        );
    }
}

#[test]
fn a_joined_run_past_a_131_072_grant_leaves_as_two_commands_and_a_join_above_the_grant_is_refused()
{
    const GRANT: u32 = 131_072;
    let shape = AttachShape::select(GRANT, CHUNK).expect("a grant whose buffer holds the chunk");
    assert_eq!(
        shape.write_join, 0,
        "premise: the selected shape joins nothing, so each join below is the case's own"
    );
    let joined = |write_join| {
        let joining = AttachShape {
            write_join,
            ..shape
        };
        storage_for_shape(&joining, 8 * IO_UNIT)
    };
    let arena_receiving = |receive| {
        let read = (16, shape.buffer_bytes);
        pools_on(TestPlatform::heap(4096), read, (8, receive), 4096)
    };

    let (storage, arena) = (
        joined(shape.buffer_bytes),
        arena_receiving(shape.buffer_bytes),
    );
    let device = device_granting(&shape, GRANT);
    let (mut volume, control) = attach_shaped(&storage, &arena, &shape, device)
        .expect("a join of one selected buffer is at most the grant");
    let sets = adjacent(&storage, &mut volume, &[8; 5]);
    control.clear_capture();
    for (index, (_, set)) in sets.iter().enumerate() {
        assert_eq!(
            segment(&mut volume, &arena, *set, index, 8),
            Ok(()),
            "segment {index}"
        );
    }
    assert_eq!(accepted_writes(&control), [], "no command before the flush");
    let mut out = Vec::with_capacity(8);
    poll(&mut volume, &mut out);
    let first = device_byte(&storage, sets[0].0.locator()) as u64;
    assert_eq!(
        accepted_writes(&control),
        [(first, 131_072), (first + 131_072, 32_768)],
        "the 163,840 bytes leave as a command of the grant and a command of the fifth segment"
    );
    super::super::volume_fixture::settle(&mut volume, &control);
    let written = control.device(first as usize, 5 * 8 * IO_UNIT);
    for (index, units) in written.chunks(8 * IO_UNIT).enumerate() {
        assert!(
            units.iter().all(|&byte| byte == paint(index)),
            "set {index}'s units hold its own bytes"
        );
    }
    let report = volume.report();
    assert_eq!((report.writes_done, report.writes_failed), (2, 0));

    let wide = arena_receiving(AttachShape::EBS.buffer_bytes);
    for write_join in [GRANT + UNIT, 262_144] {
        let storage = joined(write_join);
        let device = device_granting(&shape, GRANT);
        assert_eq!(
            attach_shaped(&storage, &wide, &shape, device).err(),
            Some(AttachError::WriteJoin {
                write_join,
                write_max: GRANT,
            }),
            "a join of {write_join} bytes"
        );
    }
}

#[path = "write_cut_tests.rs"]
mod cuts;

#[path = "write_hold_tests.rs"]
mod holds;

#[path = "write_mark_tests.rs"]
mod marks;

#[path = "write_place_tests.rs"]
mod places;

#[path = "write_pages_tests.rs"]
mod pages;

/// The page behind a run belongs to the run from its segment's join on. A page that was painted and given up leaves the
/// run's command at one unit, and its set's own segment then goes whole.
#[test]
fn a_page_lent_behind_a_run_that_no_segment_joins_is_no_part_of_the_run_s_command() {
    let (storage, arena) = (joined_storage(JOIN), arena_with(4, 6));
    let (mut volume, control) = attach(&storage, &arena, TICK);
    let sets = adjacent(&storage, &mut volume, &[1, 1]);
    control.clear_capture();
    let idle = volume.lay_behind_run(sets[0].1, |_| Ok::<_, ()>(()));
    assert_eq!(idle, Ok(false), "no run is open");
    assert_eq!(segment(&mut volume, &arena, sets[0].1, 0, 1), Ok(()));
    let given_up = volume.lay_behind_run(sets[1].1, |page| {
        assert_eq!(page.len(), IO_UNIT);
        page.fill(paint(3));
        Err(())
    });
    assert_eq!(given_up, Err(()));
    volume.flush_writes();
    assert_eq!(segment(&mut volume, &arena, sets[1].1, 1, 1), Ok(()));
    volume.flush_writes();
    let at = |index: usize| device_byte(&storage, sets[index].0.locator()) as u64;
    assert_eq!(accepted_writes(&control), [(at(0), UNIT), (at(1), UNIT)]);
    control.tick(2);
    poll(&mut volume, &mut Vec::with_capacity(4));
    let stored = |index: usize| control.device(at(index) as usize, IO_UNIT);
    assert_eq!(
        [stored(0), stored(1)],
        [vec![paint(0); IO_UNIT], vec![paint(1); IO_UNIT]]
    );
}
