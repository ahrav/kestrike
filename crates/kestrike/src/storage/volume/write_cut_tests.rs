//! These tests use a run with room for part of the next segment to exercise the cut in `join_at` on the simulated device.

use super::super::super::owner_fixture::write_tokens;
use super::super::super::volume_fixture::settle;
use super::super::write::RunState;
use super::*;

const FAILED: Fault = Fault::Status(DeviceStatus::Kernel(-5));

pub(super) fn striped(units: u32, first: u8) -> Vec<u8> {
    (0..units)
        .flat_map(|unit| vec![first + unit as u8; UNIT as usize])
        .collect()
}

pub(super) fn offer<'a>(
    volume: &mut TestVolume<'_, 'a>,
    arena: &'a crate::storage::BufferArena<TestPlatform>,
    set: WriteSet,
    units: u32,
    first: u8,
) -> Result<(), (Vec<u8>, Refusal)> {
    let bytes = striped(units, first);
    let mut buffer = arena
        .acquire(PoolKind::ReceiveWrite)
        .expect("a free buffer");
    buffer.bytes_mut()[..bytes.len()].copy_from_slice(&bytes);
    volume
        .write_at(set, buffer, 0)
        .map_err(|(buffer, refusal)| (buffer.bytes()[..bytes.len()].to_vec(), refusal))
}

pub(super) fn run_of(
    volume: &TestVolume<'_, '_>,
    at: usize,
) -> (RunState, u64, u32, Vec<(WriteSet, u32, u64)>) {
    let run = &volume.runs[volume.open_runs[at] as usize];
    let members = (run.members.iter())
        .map(|member| (member.set, member.units, member.start))
        .collect();
    (run.state, run.start, run.len, members)
}

type Cut<'s, 'a> = (
    TestVolume<'s, 'a>,
    SimControl,
    Vec<(ExtentReservation<'s, TestPlatform>, WriteSet)>,
);

fn cut_pair<'s, 'a>(
    storage: &'s Storage<TestPlatform>,
    arena: &'a crate::storage::BufferArena<TestPlatform>,
) -> Cut<'s, 'a> {
    let (mut volume, control) = attach(storage, arena, TICK);
    let sets = adjacent(storage, &mut volume, &[3, 2]);
    assert_eq!(offer(&mut volume, arena, sets[0].1, 3, 0x10), Ok(()));
    assert_eq!(offer(&mut volume, arena, sets[1].1, 2, 0x20), Ok(()));
    control.clear_capture();
    (volume, control, sets)
}

#[test]
fn a_segment_past_the_newest_run_s_room_is_cut_at_the_join_and_each_part_lands_at_its_own_bytes() {
    let storage = joined_storage(JOIN);
    let arena = arena_with(4, 8);
    let (mut volume, control, sets) = cut_pair(&storage, &arena);
    let (older, newer) = (sets[0].1, sets[1].1);
    let first = device_byte(&storage, sets[0].0.locator()) as u64;
    let unit = u64::from(UNIT);
    assert_eq!(volume.open_runs.len(), 2, "the tail opens a run");
    assert_eq!(
        run_of(&volume, 0),
        (
            RunState::Open,
            first,
            JOIN,
            vec![(older, 3, first), (newer, 1, first + 3 * unit)]
        ),
        "the head fills the newest run to the join as one member"
    );
    assert_eq!(
        run_of(&volume, 1),
        (
            RunState::Open,
            first + 4 * unit,
            UNIT,
            vec![(newer, 1, first + 4 * unit)]
        ),
        "the tail is the next run's member"
    );
    let progress = volume.write_progress(newer).expect("live");
    assert_eq!(
        (
            progress.outstanding_commands,
            progress.outstanding_units,
            progress.submitted_units
        ),
        (2, 2, 2),
        "the set counts a command for each part and the segment's units once"
    );
    assert_eq!(
        slot_refs(&storage, &sets[1].0),
        1,
        "under the set's one right"
    );
    held_matches_census(&volume, "the cut");

    let mut out = Vec::with_capacity(8);
    poll(&mut volume, &mut out);
    assert_eq!(
        accepted_writes(&control),
        [(first, JOIN), (first + 4 * unit, UNIT)],
        "the full run goes out, then the tail's run"
    );
    settle(&mut volume, &control);
    let mut written = striped(3, 0x10);
    written.extend(striped(2, 0x20));
    assert_eq!(
        control.device(first as usize, 5 * UNIT as usize),
        written,
        "each unit of the cut segment lands at its own place"
    );
    for (index, (reservation, set)) in sets.iter().enumerate() {
        let progress = volume.write_progress(*set).expect("live");
        assert!(progress.is_ready(), "set {index}: {progress:?}");
        assert_eq!(slot_refs(&storage, reservation), 0, "set {index}");
    }
    let report = volume.report();
    assert_eq!(
        (
            report.writes_done,
            report.write_members,
            volume.write_ends()
        ),
        (2, 3, 3),
        "two commands of three members"
    );
    held_matches_census(&volume, "the terminals");
}
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum Short {
    Room,
    Records,
}

#[test]
fn a_cut_whose_tail_can_open_no_run_is_refused_table_full_with_nothing_changed() {
    for short in [Short::Room, Short::Records] {
        let storage = storage_changed(4, |volume| {
            volume.write_join = JOIN;
            volume.slot_count = 16;
        })
        .expect("valid");
        let arena = arena_with(4, 16);
        let (mut volume, _control) = attach(&storage, &arena, TICK);
        let runs = match short {
            Short::Room => volume.write_room() as usize,
            Short::Records => 1,
        };
        let mut units = vec![2; runs];
        units.push(4);
        let sets = adjacent(&storage, &mut volume, &units);
        for (index, (_, set)) in sets.iter().enumerate().take(runs) {
            assert_eq!(last_unit(&mut volume, &arena, *set, index, 1), Ok(()));
        }
        let parked: Vec<u32> = match short {
            Short::Room => Vec::new(),
            Short::Records => std::mem::take(&mut volume.idle_runs),
        };
        assert_eq!(
            (volume.write_room() == 0, volume.idle_runs.is_empty()),
            (short == Short::Room, short == Short::Records),
            "{short:?}: premise: one reason alone keeps a run from opening"
        );
        let cut = sets[runs].1;
        let before = (
            volume.open_runs.len(),
            run_of(&volume, runs - 1),
            volume.write_held,
            volume.write_progress(cut),
            slot_refs(&storage, &sets[runs].0),
            arena.report(PoolKind::ReceiveWrite).free,
        );
        assert_eq!(
            (before.1.0, before.1.2),
            (RunState::Open, UNIT),
            "{short:?}: premise: the newest run is open with room for three units of the four"
        );
        let refused = offer(&mut volume, &arena, cut, 4, 0x30);
        assert!(
            matches!(&refused, Err((bytes, Refusal::TableFull { .. })) if *bytes == striped(4, 0x30)),
            "{short:?}: the whole segment comes back as offered: {refused:?}"
        );
        let after = (
            volume.open_runs.len(),
            run_of(&volume, runs - 1),
            volume.write_held,
            volume.write_progress(cut),
            slot_refs(&storage, &sets[runs].0),
            arena.report(PoolKind::ReceiveWrite).free,
        );
        assert_eq!(after, before, "{short:?}: the refusal changes nothing");
        let newest = volume.open_runs[runs - 1] as usize;
        assert_eq!(
            volume.runs[newest].buffer.as_ref().expect("held").bytes()[..UNIT as usize],
            vec![paint(runs - 1); UNIT as usize],
            "{short:?}: the newest run keeps its bytes"
        );
        held_matches_census(&volume, "the refused cut");

        volume.idle_runs.extend(parked);
        if short != Short::Room {
            assert_eq!(
                offer(&mut volume, &arena, cut, 4, 0x30),
                Ok(()),
                "{short:?}: the same segment is cut once a run can open"
            );
            assert_eq!(
                (volume.open_runs.len(), run_of(&volume, runs - 1).2),
                (runs + 1, JOIN)
            );
        }
    }
}
#[test]
fn a_failed_command_of_either_part_fails_the_cut_segment_s_set_once() {
    for failing in [0, 1] {
        let storage = joined_storage(JOIN);
        let arena = arena_with(4, 8);
        let (mut volume, control, sets) = cut_pair(&storage, &arena);
        let (older, newer) = (sets[0].1, sets[1].1);
        let mut out = Vec::with_capacity(8);
        poll(&mut volume, &mut out);
        let tokens = write_tokens(&control);
        assert_eq!(tokens.len(), 2, "premise: the two runs are at the device");
        control.fault(tokens[failing], FAILED);
        control.hold(tokens[1 - failing]);
        settle_held(&mut volume, &control, &mut out);
        let progress = volume.write_progress(newer).expect("live");
        assert_eq!(
            (
                progress.failed,
                progress.outstanding_commands,
                progress.outstanding_units,
                progress.completed_units,
                slot_refs(&storage, &sets[1].0)
            ),
            (true, 1, 1, 0, 1),
            "part {failing}: the failed part fails the set, and the other part keeps the set's right"
        );
        control.release(tokens[1 - failing]);
        settle(&mut volume, &control);
        let progress = volume.write_progress(newer).expect("live");
        assert_eq!(
            (
                progress.failed,
                progress.outstanding_commands,
                progress.outstanding_units,
                progress.completed_units,
                slot_refs(&storage, &sets[1].0)
            ),
            (true, 0, 0, 1, 0),
            "part {failing}: the written part completes its unit and the right returns once"
        );
        assert_eq!(volume.write_terminal_failed(newer), Some(true));
        let beside = volume.write_progress(older).expect("live");
        assert_eq!(
            (beside.failed, beside.is_ready()),
            (failing == 0, failing == 1),
            "part {failing}: the set beside the head shares the head's command alone"
        );
        let report = volume.report();
        assert_eq!(
            (
                report.writes_done,
                report.writes_failed,
                volume.write_ends()
            ),
            (1, 1, 3),
            "part {failing}: one command of the two failed"
        );
        held_matches_census(&volume, "the terminals");
        assert_eq!(volume.write_held, 0);
    }
}

fn settle_held<'a>(
    volume: &mut TestVolume<'_, 'a>,
    control: &SimControl,
    out: &mut Vec<ReadEvent<'a>>,
) {
    for _ in 0..4 {
        control.tick(8);
        poll(volume, out);
    }
    assert_eq!(
        control.outstanding(),
        1,
        "premise: the held command alone stays at the device"
    );
}

#[test]
fn an_unwound_submit_of_either_part_fails_the_cut_segment_s_set_at_the_proven_stop() {
    for unwinding in [0, 1] {
        let storage = joined_storage(JOIN);
        let arena = arena_with(4, 8);
        let (mut volume, control, sets) = cut_pair(&storage, &arena);
        control.unwind_after(unwinding, Some(Unwind::Submit));
        let mut out = Vec::with_capacity(8);
        let unwound = catch_unwind(AssertUnwindSafe(|| volume.poll_storage(0, &mut out)));
        control.unwind_next(None);
        assert!(unwound.is_err(), "premise: submit {unwinding} unwinds");
        assert_eq!(
            (
                accepted_writes(&control).len(),
                volume.open_runs.len(),
                volume.write_held,
                volume.unwound_writes
            ),
            (unwinding, 1 - unwinding, 2, 1),
            "part {unwinding}: the unwound run stays charged and the other part stands where it stood"
        );
        assert_eq!(
            (
                volume.write_outstanding(sets[1].1),
                slot_refs(&storage, &sets[1].0)
            ),
            (Some(2), 1),
            "part {unwinding}: the set counts both parts under its one right"
        );
        held_matches_census(&volume, "the unwind");
        if unwinding == 0 {
            poll(&mut volume, &mut out);
            assert_eq!(
                (
                    volume.open_runs.len(),
                    volume.write_outstanding(sets[1].1),
                    slot_refs(&storage, &sets[1].0)
                ),
                (0, Some(1), 1),
                "the flush on the lost volume ends the tail's run, and the unwound head keeps the set's right"
            );
        }
        close_to_the_proven_stop(&mut volume, &control, &mut out, "the unwound part");
        every_member_failed(&storage, &volume, &sets, "the proven stop");
        for (_, set) in &sets {
            assert_eq!(volume.write_terminal_failed(*set), Some(true));
        }
        assert_eq!(volume.unwound_writes, 0);
    }
}
#[test]
fn a_segment_under_another_token_opens_its_own_run_whole_beside_the_newest_run_s_room() {
    let storage = joined_storage(JOIN);
    let arena = arena_with(4, 8);
    let (mut volume, _control) = attach(&storage, &arena, TICK);
    let (older, older_set) = write_set(&storage, &mut volume, 3);
    assert_eq!(offer(&mut volume, &arena, older_set, 3, 0x10), Ok(()));
    volume.serve_later_tenure();
    let (newer, newer_set) = write_set(&storage, &mut volume, 2);
    assert_eq!(
        older.locator().start_unit() + 3,
        newer.locator().start_unit(),
        "premise: the newer set's range starts where the older run ends"
    );
    assert_eq!(offer(&mut volume, &arena, newer_set, 2, 0x20), Ok(()));
    let after = device_byte(&storage, newer.locator()) as u64;
    assert_eq!(
        (run_of(&volume, 0).2, run_of(&volume, 1)),
        (
            3 * UNIT,
            (RunState::Open, after, 2 * UNIT, vec![(newer_set, 2, after)])
        ),
        "the run of the earlier token takes no byte of the segment"
    );
    assert_eq!(volume.write_outstanding(newer_set), Some(1));
    held_matches_census(&volume, "the two runs");
}
#[test]
fn a_segment_at_the_end_of_a_sealed_run_or_of_a_run_in_a_short_buffer_opens_its_own_run_whole() {
    for sealed in [true, false] {
        let storage = joined_storage(JOIN);
        let arena = arena_with(4, 8);
        let (mut volume, _control) = attach(&storage, &arena, TICK);
        let units = if sealed { [3, 2] } else { [1, 4] };
        let sets = adjacent(&storage, &mut volume, &units);
        if sealed {
            assert_eq!(offer(&mut volume, &arena, sets[0].1, 3, 0x10), Ok(()));
            volume.begin_write_turn(0, 0);
            volume.flush_writes();
        } else {
            let mut short = arena.acquire(PoolKind::Maintenance).expect("a free buffer");
            short.bytes_mut()[..IO_UNIT].fill(0x10);
            assert!(volume.write_at(sets[0].1, short, 0).is_ok());
        }
        let newest = &volume.runs[volume.open_runs[0] as usize];
        let capacity = newest.buffer.as_ref().expect("held").capacity();
        assert_eq!(
            (newest.state == RunState::Sealed, capacity < JOIN as usize),
            (sealed, !sealed),
            "sealed {sealed}: premise: the newest run is sealed, or its buffer is shorter than the join"
        );
        assert_eq!(
            offer(&mut volume, &arena, sets[1].1, units[1], 0x20),
            Ok(())
        );
        let after = device_byte(&storage, sets[1].0.locator()) as u64;
        assert_eq!(
            (run_of(&volume, 0).2, run_of(&volume, 1)),
            (
                units[0] * UNIT,
                (
                    RunState::Open,
                    after,
                    units[1] * UNIT,
                    vec![(sets[1].1, units[1], after)]
                )
            ),
            "sealed {sealed}: the newest run takes no byte of the segment"
        );
        assert_eq!(volume.write_outstanding(sets[1].1), Some(1));
        held_matches_census(&volume, "the two runs");
    }
}

#[test]
fn a_segment_that_an_older_run_takes_whole_at_its_front_joins_it_and_the_newest_run_stays() {
    let storage = joined_storage(JOIN);
    let arena = arena_with(4, 8);
    let (mut volume, _control) = attach(&storage, &arena, TICK);
    let sets = adjacent(&storage, &mut volume, &[3, 2, 1]);
    let first = device_byte(&storage, sets[0].0.locator()) as u64;
    let unit = u64::from(UNIT);
    assert_eq!(offer(&mut volume, &arena, sets[2].1, 1, 0x30), Ok(()));
    assert_eq!(offer(&mut volume, &arena, sets[0].1, 3, 0x10), Ok(()));
    assert_eq!(offer(&mut volume, &arena, sets[1].1, 2, 0x20), Ok(()));
    assert_eq!(
        volume.open_runs.len(),
        2,
        "the segment opens no run: the older run takes it whole"
    );
    assert_eq!(
        run_of(&volume, 0),
        (
            RunState::Open,
            first + 3 * unit,
            3 * UNIT,
            vec![
                (sets[2].1, 1, first + 5 * unit),
                (sets[1].1, 2, first + 3 * unit)
            ]
        ),
        "the older run takes the segment at its front"
    );
    assert_eq!(
        run_of(&volume, 1),
        (RunState::Open, first, 3 * UNIT, vec![(sets[0].1, 3, first)]),
        "the newest run, which the segment would overflow, is unchanged"
    );
    assert_eq!(volume.write_outstanding(sets[1].1), Some(1));
    held_matches_census(&volume, "the whole join");
}

#[test]
fn a_power_cut_between_the_two_parts_of_a_cut_segment_leaves_its_record_verified_whole_or_refused()
{
    use super::super::volume_tests::{SESSION, record_at};
    let config = (super::super::super::record::RecordConfig { chunk_len: CHUNK })
        .validate()
        .expect("valid");
    let body_of = |units: u64| {
        (1..6 * CHUNK)
            .rev()
            .find(|&body| config.layout(0, body).record_units() == units)
            .expect("a body of that many units")
    };
    let (mut whole, mut refused, mut head_alone) = (0, 0, 0);
    for seed in 0..48 {
        let storage = joined_storage(JOIN);
        let arena = arena_with(4, 8);
        let (mut volume, control) = attach(&storage, &arena, TICK);
        let sets = adjacent(&storage, &mut volume, &[3, 2]);
        let first = device_byte(&storage, sets[0].0.locator());
        let old = vec![0xEE; 5 * IO_UNIT];
        control.write_device(first, &old);
        let records: Vec<_> = (sets.iter().zip([3, 2]).enumerate())
            .map(|(index, ((reservation, _), units))| {
                let start = reservation.locator().start_unit();
                record_at(start, 0, body_of(units), SESSION, 7 + index as u64)
            })
            .collect();
        for (record, (_, set)) in records.iter().zip(&sets) {
            let mut buffer = arena
                .acquire(PoolKind::ReceiveWrite)
                .expect("a free buffer");
            buffer.bytes_mut()[..record.bytes.len()].copy_from_slice(&record.bytes);
            assert!(volume.write_at(*set, buffer, 0).is_ok());
        }
        control.clear_capture();
        let mut out = Vec::with_capacity(8);
        poll(&mut volume, &mut out);
        let unit = u64::from(UNIT);
        assert_eq!(
            accepted_writes(&control),
            [(first as u64, JOIN), (first as u64 + 4 * unit, UNIT)],
            "premise: the second record's segment is at the device as two commands"
        );
        if seed % 2 == 0 {
            control.execute(write_tokens(&control)[0]);
        }
        let cut = control.cut(seed);
        for (_, set) in &sets {
            assert!(
                !volume.write_progress(*set).expect("live").is_ready(),
                "no set is ready with a terminal still to apply"
            );
        }
        let media = control.device(first, 5 * IO_UNIT);
        let restarted = joined_storage(JOIN);
        let buffers = arena_with(4, 8);
        let (mut reader, after) = attach(&restarted, &buffers, TICK);
        assert_eq!(device_byte(&restarted, sets[0].0.locator()), first);
        after.write_device(first, &media);
        let (head, tail) = (&media[3 * IO_UNIT..4 * IO_UNIT], &media[4 * IO_UNIT..]);
        let split = &records[1].bytes;
        let landed = [
            media[..3 * IO_UNIT] == records[0].bytes[..],
            (head, tail) == (&split[..IO_UNIT], &split[IO_UNIT..]),
        ];
        let stale_tail = head == &split[..IO_UNIT] && tail == &old[..IO_UNIT];
        for (index, record) in records.iter().enumerate() {
            let op = reader.read_raw(&record.read, u64::MAX).expect("admitted");
            let delivered = super::super::super::volume_fixture::drive(&mut reader, &after, op);
            match delivered.status {
                ReadStatus::Complete => {
                    assert!(
                        landed[index],
                        "seed {seed}: record {index} verified over media that differs from it"
                    );
                    assert_eq!(
                        delivered.bytes, record.payload,
                        "seed {seed}: record {index}"
                    );
                    whole += u32::from(index == 1);
                }
                ReadStatus::HeaderMismatch(_) | ReadStatus::ChunkMismatch { .. } => {
                    assert!(
                        !landed[index],
                        "seed {seed}: record {index} is refused over media that holds it whole"
                    );
                    if index == 1 && stale_tail {
                        assert!(
                            matches!(delivered.status, ReadStatus::ChunkMismatch { .. }),
                            "seed {seed}: a landed head over a stale tail ends at the chunk check: {:?}",
                            delivered.status
                        );
                        head_alone += 1;
                    }
                    refused += u32::from(index == 1);
                }
                status => panic!(
                    "seed {seed}: record {index} read {status:?}; cut {:?}",
                    cut.sectors
                ),
            }
        }
    }
    assert!(
        whole > 0 && refused > 0 && head_alone > 0,
        "the cut record read whole in {whole} seeds, refused in {refused}, and with its head alone landed in {head_alone}"
    );
}

#[test]
fn a_cut_lands_each_unit_at_its_place_and_each_part_completes_its_own_units_at_every_split() {
    let unit = u64::from(UNIT);
    for (run, offered) in [(1, 4), (2, 3), (2, 4), (3, 2), (3, 3), (3, 4)] {
        let (head, tail) = (4 - run, offered - (4 - run));
        let storage = joined_storage(JOIN);
        let arena = arena_with(4, 8);
        let (mut volume, control) = attach(&storage, &arena, TICK);
        let sets = adjacent(&storage, &mut volume, &[run, offered]);
        let (older, newer) = (sets[0].1, sets[1].1);
        let first = device_byte(&storage, sets[0].0.locator()) as u64;
        assert_eq!(offer(&mut volume, &arena, older, run, 0x10), Ok(()));
        assert_eq!(offer(&mut volume, &arena, newer, offered, 0x20), Ok(()));
        let cut = first + u64::from(run) * unit;
        assert_eq!(
            (run_of(&volume, 0), run_of(&volume, 1)),
            (
                (
                    RunState::Open,
                    first,
                    JOIN,
                    vec![(older, run, first), (newer, head, cut)]
                ),
                (
                    RunState::Open,
                    first + 4 * unit,
                    tail * UNIT,
                    vec![(newer, tail, first + 4 * unit)]
                )
            ),
            "run {run}, offered {offered}: the head fills the run and the rest is the next run"
        );
        control.clear_capture();
        let mut out = Vec::with_capacity(8);
        poll(&mut volume, &mut out);
        assert_eq!(
            accepted_writes(&control),
            [(first, JOIN), (first + 4 * unit, tail * UNIT)],
            "run {run}, offered {offered}"
        );
        let tokens = write_tokens(&control);
        control.hold(tokens[1]);
        settle_held(&mut volume, &control, &mut out);
        let progress = volume.write_progress(newer).expect("live");
        assert_eq!(
            (
                progress.submitted_units,
                progress.completed_units,
                progress.outstanding_units,
                progress.outstanding_commands,
                progress.is_ready(),
                slot_refs(&storage, &sets[1].0)
            ),
            (offered, head, tail, 1, false, 1),
            "run {run}, offered {offered}: the head's terminal completes the head's units alone"
        );
        control.release(tokens[1]);
        settle(&mut volume, &control);
        let progress = volume.write_progress(newer).expect("live");
        assert!(
            progress.is_ready() && slot_refs(&storage, &sets[1].0) == 0,
            "run {run}, offered {offered}: {progress:?}"
        );
        let mut written = striped(run, 0x10);
        written.extend(striped(offered, 0x20));
        assert_eq!(
            control.device(first as usize, written.len()),
            written,
            "run {run}, offered {offered}: each unit lands at its own place"
        );
    }
}

#[test]
fn a_cut_fills_the_run_to_a_join_shorter_than_the_run_s_buffer() {
    let storage = joined_storage(2 * UNIT);
    let arena = arena_with(4, 8);
    let (mut volume, control) = attach(&storage, &arena, TICK);
    let sets = adjacent(&storage, &mut volume, &[1, 2]);
    let first = device_byte(&storage, sets[0].0.locator()) as u64;
    let unit = u64::from(UNIT);
    assert_eq!(offer(&mut volume, &arena, sets[0].1, 1, 0x10), Ok(()));
    let newest = &volume.runs[volume.open_runs[0] as usize];
    assert!(
        newest.buffer.as_ref().expect("held").capacity() > 2 * UNIT as usize,
        "premise: the run's buffer is longer than the join"
    );
    assert_eq!(offer(&mut volume, &arena, sets[1].1, 2, 0x20), Ok(()));
    control.clear_capture();
    let mut out = Vec::with_capacity(8);
    poll(&mut volume, &mut out);
    assert_eq!(
        accepted_writes(&control),
        [(first, 2 * UNIT), (first + 2 * unit, UNIT)],
        "the first command carries the join's two units and the second the rest"
    );
    settle(&mut volume, &control);
    let mut written = striped(1, 0x10);
    written.extend(striped(2, 0x20));
    assert_eq!(control.device(first as usize, 3 * UNIT as usize), written);
    for (index, (_, set)) in sets.iter().enumerate() {
        let progress = volume.write_progress(*set).expect("live");
        assert!(progress.is_ready(), "set {index}: {progress:?}");
    }
}

fn accepted_reads(control: &SimControl) -> Vec<(u64, u32)> {
    let capture = control.capture();
    assert!(!capture.overflow, "premise: the capture holds every event");
    (capture.events.iter())
        .filter_map(|event| match event {
            Captured::Submitted {
                operation: Operation::Read,
                device,
                ..
            } => Some((device.start(), device.byte_len())),
            _ => None,
        })
        .collect()
}

#[test]
fn a_cut_segment_whose_head_ends_last_is_ready_at_the_head_s_terminal_and_not_at_the_rest_s() {
    let storage = joined_storage(JOIN);
    let arena = arena_with(4, 8);
    let (mut volume, control, sets) = cut_pair(&storage, &arena);
    let cut = sets[1].1;
    let mut out = Vec::with_capacity(8);
    poll(&mut volume, &mut out);
    let tokens = write_tokens(&control);
    assert_eq!(tokens.len(), 2, "premise: both runs are at the device");
    control.hold(tokens[0]);
    settle_held(&mut volume, &control, &mut out);
    let read = |volume: &TestVolume<'_, '_>| {
        let progress = volume.write_progress(cut).expect("live");
        (
            progress.outstanding_commands,
            progress.outstanding_units,
            progress.completed_units,
            progress.is_ready(),
            slot_refs(&storage, &sets[1].0),
        )
    };
    assert_eq!(
        read(&volume),
        (1, 1, 1, false, 1),
        "the later run's terminal completes the rest alone, and the set keeps its right for the head"
    );
    control.release(tokens[0]);
    settle(&mut volume, &control);
    assert_eq!(read(&volume), (0, 0, 2, true, 0));
    held_matches_census(&volume, "the head's terminal");
}

#[test]
fn a_hit_reads_a_cut_object_with_one_command_over_its_one_place_as_it_reads_an_uncut_one() {
    use super::super::volume_tests::{SESSION, record_at};
    let config = (super::super::super::record::RecordConfig { chunk_len: CHUNK })
        .validate()
        .expect("valid");
    let body_of = |units: u64| {
        (1..6 * CHUNK)
            .rev()
            .find(|&body| config.layout(0, body).record_units() == units)
            .expect("a body of that many units")
    };
    let storage = joined_storage(JOIN);
    let arena = arena_with(4, 8);
    let (mut volume, control) = attach(&storage, &arena, TICK);
    let sets = adjacent(&storage, &mut volume, &[3, 2]);
    let records: Vec<_> = (sets.iter().zip([3, 2]).enumerate())
        .map(|(index, ((reservation, _), units))| {
            let start = reservation.locator().start_unit();
            record_at(start, 0, body_of(units), SESSION, 7 + index as u64)
        })
        .collect();
    for (record, (_, set)) in records.iter().zip(&sets) {
        let mut buffer = arena
            .acquire(PoolKind::ReceiveWrite)
            .expect("a free buffer");
        buffer.bytes_mut()[..record.bytes.len()].copy_from_slice(&record.bytes);
        assert!(volume.write_at(*set, buffer, 0).is_ok());
    }
    control.clear_capture();
    let mut out = Vec::with_capacity(8);
    poll(&mut volume, &mut out);
    let first = device_byte(&storage, sets[0].0.locator()) as u64;
    let unit = u64::from(UNIT);
    assert_eq!(
        accepted_writes(&control),
        [(first, JOIN), (first + 4 * unit, UNIT)],
        "premise: two commands wrote the second object"
    );
    settle(&mut volume, &control);
    for (index, (start, units)) in [(first, 3), (first + 3 * unit, 2)].into_iter().enumerate() {
        control.clear_capture();
        let record = &records[index];
        let op = volume.read_raw(&record.read, u64::MAX).expect("admitted");
        let delivered = super::super::super::volume_fixture::drive(&mut volume, &control, op);
        assert_eq!(
            (delivered.status, &delivered.bytes),
            (ReadStatus::Complete, &record.payload),
            "object {index}"
        );
        assert_eq!(
            accepted_reads(&control),
            [(start, units * UNIT)],
            "object {index}"
        );
    }
}
