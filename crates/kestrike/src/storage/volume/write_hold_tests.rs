use std::sync::atomic::{AtomicU64, Ordering};

use super::super::super::fill;
use super::super::super::record::RecordConfig;
use super::super::super::volume_fixture::OfKind;
use super::super::pace::HOLD_WRITES;
use super::super::volume_tests::{
    ATTEMPT, ATTEMPT_SERIAL, BUFFER, attach_shaped, device_granting, sized_units, storage_edited,
};
use super::super::write::{Company, HOLD_FULL_US, HOLD_WAIT_US, RunState};
use super::*;
use crate::bind::DeviceKind;

const HOLD: usize = HOLD_WRITES as usize;

const CASE: usize = 2 * HOLD;

type Sets<'s> = Vec<(ExtentReservation<'s, TestPlatform>, WriteSet)>;

fn deep_storage(join: u32) -> Storage<TestPlatform> {
    deep_storage_reading(join, 1)
}

fn deep_storage_reading(join: u32, reads: u32) -> Storage<TestPlatform> {
    storage_changed(reads, |volume| {
        volume.write_join = join;
        volume.slot_count = CASE + 16;
    })
    .expect("valid")
}

fn deep_arena() -> crate::storage::BufferArena<TestPlatform> {
    arena_with(4, HOLD as u32 + 16)
}

fn deep<'s, 'a>(
    storage: &'s Storage<TestPlatform>,
    arena: &'a crate::storage::BufferArena<TestPlatform>,
) -> (TestVolume<'s, 'a>, SimControl) {
    let shape = AttachShape {
        table_depth: HOLD as u16 + 10,
        ..AttachShape::EBS
    };
    let (volume, control) =
        attach_shaped(storage, arena, &shape, device_granting(&shape, BUFFER)).expect("attach");
    assert!(
        volume.write_room() >= HOLD_WRITES + 4,
        "premise: the table leaves the writes four commands above the count"
    );
    (volume, control)
}

fn occupy<'a>(
    volume: &mut TestVolume<'_, 'a>,
    arena: &'a crate::storage::BufferArena<TestPlatform>,
    control: &SimControl,
    sets: &Sets<'_>,
    count: usize,
) {
    control.clear_capture();
    for at in 0..count {
        assert_eq!(segment(volume, arena, sets[2 * at].1, 0, 1), Ok(()));
        volume.flush_writes();
        assert_eq!(
            (accepted_writes(control).len(), volume.open_runs.len()),
            (at + 1, 0),
            "with {at} write commands at the device the run goes out at the flush behind its segment"
        );
    }
    held_matches_census(volume, "the commands at the device");
}

fn start(storage: &Storage<TestPlatform>, sets: &Sets<'_>, index: usize) -> u64 {
    device_byte(storage, sets[index].0.locator()) as u64
}

fn newest(volume: &TestVolume<'_, '_>) -> (RunState, usize, u32) {
    let run = &volume.runs[*volume.open_runs.back().expect("an open run") as usize];
    (run.state, run.members.len(), run.len)
}

fn drain<'a>(volume: &mut TestVolume<'_, 'a>, control: &SimControl) {
    let mut out = Vec::with_capacity(16);
    for _ in 0..4 * HOLD + 16 {
        control.tick(1);
        poll(volume, &mut out);
        volume.flush_writes();
        if control.outstanding() == 0 && volume.open_runs.is_empty() {
            return;
        }
    }
    panic!(
        "{} runs wait and the device holds {} commands",
        volume.open_runs.len(),
        control.outstanding()
    );
}

#[test]
fn a_flush_sends_each_run_below_the_count_and_keeps_the_newest_run_open_from_the_count_on() {
    let storage = deep_storage(JOIN);
    let arena = deep_arena();
    let (mut volume, control) = deep(&storage, &arena);
    let mut units = vec![1; CASE];
    units.extend([1, 1]);
    let sets = adjacent(&storage, &mut volume, &units);
    occupy(&mut volume, &arena, &control, &sets, HOLD);

    assert_eq!(segment(&mut volume, &arena, sets[CASE].1, 1, 1), Ok(()));
    volume.flush_writes();
    assert_eq!(
        (accepted_writes(&control).len(), volume.waiting_runs()),
        (HOLD, 1),
        "with the count at the device the flush sends nothing"
    );
    assert_eq!(newest(&volume), (RunState::Open, 1, UNIT));
    held_matches_census(&volume, "the held run");
    volume.begin_write_turn(3, 0);
    assert_eq!(
        volume.turn_write_room(),
        3,
        "the held run takes no command of the turn's allowance"
    );

    assert_eq!(segment(&mut volume, &arena, sets[CASE + 1].1, 2, 1), Ok(()));
    assert_eq!(
        newest(&volume),
        (RunState::Open, 2, 2 * UNIT),
        "a later segment joins the held run"
    );
    let mut out = Vec::with_capacity(8);
    poll(&mut volume, &mut out);
    volume.flush_writes();
    assert_eq!(
        (accepted_writes(&control).len(), newest(&volume).0),
        (HOLD, RunState::Open),
        "a tick and a flush with the count at the device keep the run open"
    );

    control.tick(1);
    volume.begin_write_turn(3, 0);
    poll(&mut volume, &mut out);
    volume.flush_writes();
    assert_eq!(
        accepted_writes(&control)[HOLD..],
        [(start(&storage, &sets, CASE), 2 * UNIT)],
        "the flush behind the terminal that leaves fewer commands at the device sends the run whole"
    );
    assert!(volume.open_runs.is_empty());
    held_matches_census(&volume, "the run sent");
    drain(&mut volume, &control);
    for index in [CASE, CASE + 1] {
        let progress = volume.write_progress(sets[index].1).expect("live");
        assert!(progress.is_ready(), "set {index}: {progress:?}");
    }
    assert_eq!(volume.write_held, 0);
}
#[test]
fn a_held_run_goes_out_at_the_join_s_bytes_and_stays_beside_a_newer_run_with_the_count_at_the_device()
 {
    let storage = deep_storage(JOIN);
    let arena = deep_arena();
    let (mut volume, control) = deep(&storage, &arena);
    let mut units = vec![1; CASE];
    units.extend([1, 1, 2, 1, 1, 1, 1]);
    let sets = adjacent(&storage, &mut volume, &units);
    occupy(&mut volume, &arena, &control, &sets, HOLD);
    let first = start(&storage, &sets, CASE);

    for (index, units) in [(CASE, 1), (CASE + 1, 1), (CASE + 2, 2)] {
        assert_eq!(
            (accepted_writes(&control).len(), volume.open_runs.len()),
            (HOLD, usize::from(index > CASE)),
            "the run stays open below the join's bytes"
        );
        let paint = index - CASE + 1;
        assert_eq!(
            segment(&mut volume, &arena, sets[index].1, paint, units),
            Ok(())
        );
        volume.flush_writes();
    }
    assert_eq!(
        accepted_writes(&control)[HOLD..],
        [(first, JOIN)],
        "the flush sends the run once it holds the join's bytes"
    );
    assert_eq!(control.outstanding(), HOLD + 1);

    assert_eq!(segment(&mut volume, &arena, sets[CASE + 4].1, 5, 1), Ok(()));
    volume.flush_writes();
    assert_eq!(newest(&volume), (RunState::Open, 1, UNIT));
    assert_eq!(segment(&mut volume, &arena, sets[CASE + 6].1, 7, 1), Ok(()));
    assert_eq!(
        volume.open_runs.len(),
        2,
        "premise: a gap opens a run behind the held one"
    );
    volume.flush_writes();
    let unit = u64::from(UNIT);
    let states: Vec<_> = (volume.open_runs.iter())
        .map(|index| {
            let run = &volume.runs[*index as usize];
            (run.state, run.start, run.len)
        })
        .collect();
    assert_eq!(
        (states, accepted_writes(&control).len()),
        (
            vec![
                (RunState::Open, first + 5 * unit, UNIT),
                (RunState::Open, first + 7 * unit, UNIT)
            ],
            HOLD + 1
        ),
        "the flush sends neither run and both stay open in the order of their places"
    );
    held_matches_census(&volume, "two runs held");

    drain(&mut volume, &control);
    let mut joined = vec![paint(1); UNIT as usize];
    joined.extend(vec![paint(2); UNIT as usize]);
    joined.extend(vec![paint(3); 2 * UNIT as usize]);
    assert_eq!(
        control.device(first as usize, JOIN as usize),
        joined,
        "each member joined across the flushes lands at its own bytes"
    );
    for index in [CASE, CASE + 1, CASE + 2, CASE + 4, CASE + 6] {
        let progress = volume.write_progress(sets[index].1).expect("live");
        assert!(progress.is_ready(), "set {index}: {progress:?}");
    }
    assert_eq!(volume.write_held, 0);
}
#[test]
fn a_segment_sent_as_its_own_command_goes_out_behind_the_held_run() {
    let storage = deep_storage(2 * UNIT);
    let arena = deep_arena();
    let (mut volume, control) = deep(&storage, &arena);
    let mut units = vec![1; CASE];
    units.extend([1, 1, 3]);
    let sets = adjacent(&storage, &mut volume, &units);
    occupy(&mut volume, &arena, &control, &sets, HOLD);
    assert_eq!(segment(&mut volume, &arena, sets[CASE].1, 1, 1), Ok(()));
    volume.flush_writes();
    assert_eq!(
        (accepted_writes(&control).len(), newest(&volume)),
        (HOLD, (RunState::Open, 1, UNIT)),
        "premise: the run is held below the join's two units"
    );
    assert_eq!(
        segment(&mut volume, &arena, sets[CASE + 2].1, 3, 3),
        Ok(()),
        "a segment longer than the join is accepted with a run held"
    );
    let first = start(&storage, &sets, CASE);
    assert_eq!(
        accepted_writes(&control)[HOLD..],
        [(first, UNIT), (first + 2 * u64::from(UNIT), 3 * UNIT)],
        "the flush ahead of the segment sends the held run, then the segment goes out"
    );
    assert!(volume.open_runs.is_empty());
    held_matches_census(&volume, "the segment's command");
    drain(&mut volume, &control);
    for index in [CASE, CASE + 2] {
        let progress = volume.write_progress(sets[index].1).expect("live");
        assert!(progress.is_ready(), "set {index}: {progress:?}");
    }
}
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum End {
    Close,
    Withdrawal,
    Cutoff,
    Loss,
    Tenure,
    LossBesideTerminals,
}

#[test]
fn a_close_a_loss_a_withdrawal_or_an_ended_token_ends_the_held_run_unwritten_with_the_count_at_the_device()
 {
    let ends = [
        (End::Close, None, true),
        (End::Withdrawal, Some(Refusal::Closed), false),
        (End::Cutoff, Some(Refusal::Closed), false),
        (End::Loss, Some(Refusal::DeviceLost), true),
        (End::Tenure, Some(Refusal::Closed), false),
        (End::LossBesideTerminals, Some(Refusal::DeviceLost), true),
    ];
    let forms = [
        (false, false, "by count"),
        (true, false, "at no room"),
        (true, true, "while an upload waits"),
    ];
    let rows = (forms.iter()).flat_map(|&form| ends.iter().map(move |&end| (form, end)));
    for ((full, waits, form), (end, refusal, device_failed)) in rows {
        let storage = if full {
            full_storage(JOIN)
        } else {
            deep_storage(JOIN)
        };
        let arena = deep_arena();
        let (mut volume, control) = if full {
            wide(&storage, &arena)
        } else {
            deep(&storage, &arena)
        };
        if full && !waits {
            volume.bound_open_writes(HOLD_WRITES + 1);
        }
        let mut units = vec![1; CASE];
        units.extend([1, 1]);
        let sets = adjacent(&storage, &mut volume, &units);
        let free = arena.report(PoolKind::ReceiveWrite).free;
        occupy(&mut volume, &arena, &control, &sets, HOLD);
        let run = [CASE - 1, CASE];
        let first = start(&storage, &sets, run[0]) as usize;
        let before = control.device(first, 2 * UNIT as usize);
        if waits {
            volume.begin_write_turn(8, TURN_US);
            volume.expect_company(Company::Waits);
        }
        for index in run {
            let paint = index - run[0] + 1;
            assert_eq!(
                segment(&mut volume, &arena, sets[index].1, paint, 1),
                Ok(())
            );
            volume.flush_writes();
        }
        if waits {
            volume.begin_write_turn(8, TURN_US + HOLD_WAIT_US);
        }
        let mut out = Vec::with_capacity(8);
        poll(&mut volume, &mut out);
        assert_eq!(
            (accepted_writes(&control).len(), newest(&volume)),
            (HOLD, (RunState::Open, 2, 2 * UNIT)),
            "{form}: {end:?}: premise: the run is held through three flushes"
        );
        assert_eq!(
            volume.write_room() == 0,
            full && !waits,
            "{form}: {end:?}: premise: the hold at no room stands with no room left, the hold by count with room"
        );
        match end {
            End::Close => {
                let _ = volume.close();
            }
            End::Withdrawal => {
                let _ = storage.withdraw();
                volume.flush_writes();
            }
            End::Cutoff => {
                storage.close();
                volume.flush_writes();
            }
            End::Loss => {
                control.set_gone();
                poll(&mut volume, &mut out);
                assert!(volume.is_lost(), "premise: the poll read the loss");
                volume.flush_writes();
            }
            End::Tenure => {
                volume.serve_later_tenure();
                volume.flush_writes();
            }
            End::LossBesideTerminals => {
                control.tick(64);
                control.set_gone();
                volume.table.poll(&mut volume.scratch);
                assert!(
                    volume.scratch.len() == HOLD && volume.table.recorded_loss() && !volume.lost,
                    "{form}: premise: the table's poll took the terminals of the commands at the device and recorded the loss, and the volume has read neither"
                );
                assert_eq!(
                    (
                        (volume.write_held as usize).checked_sub(volume.open_runs.len()),
                        volume.write_room() == 0,
                        newest(&volume)
                    ),
                    (Some(HOLD), full && !waits, (RunState::Open, 2, 2 * UNIT)),
                    "{form}: premise: beside the taken terminals the commands still count at the device and the run is open, so the hold's own test still keeps the run"
                );
                volume.flush_writes();
                assert!(
                    volume.scratch.len() == HOLD && volume.lost,
                    "{form}: the flush reads the recorded loss and applies no taken terminal"
                );
            }
        }
        assert!(
            volume.open_runs.is_empty(),
            "{form}: {end:?}: the run ends at the flush or the close"
        );
        if matches!(end, End::Withdrawal | End::Cutoff | End::Tenure) {
            assert_eq!(
                control.outstanding(),
                HOLD,
                "{form}: {end:?}: the count still stands at the device"
            );
            drain(&mut volume, &control);
        }
        assert_eq!(
            accepted_writes(&control).len(),
            HOLD,
            "{form}: {end:?}: the flush sends nothing"
        );
        assert_eq!(
            control.device(first, 2 * UNIT as usize),
            before,
            "{form}: {end:?}: no byte of the run reaches the device"
        );
        for index in run {
            let set = sets[index].1;
            let progress = volume.write_progress(set).expect("live");
            assert!(
                progress.failed
                    && progress.outstanding_commands == 0
                    && progress.completed_units == 0,
                "{form}: {end:?}: set {index}: {progress:?}"
            );
            assert_eq!(
                (volume.write_refusal(set), volume.write_terminal_failed(set)),
                (refusal, Some(device_failed)),
                "{form}: {end:?}: set {index}"
            );
            assert_eq!(
                slot_refs(&storage, &sets[index].0),
                0,
                "{form}: {end:?}: set {index}"
            );
        }
        if end == End::LossBesideTerminals {
            poll(&mut volume, &mut out);
            assert!(
                volume.scratch.is_empty(),
                "{form}: the next poll applies the taken terminals"
            );
            for index in (0..HOLD).map(|at| 2 * at) {
                let set = sets[index].1;
                let progress = volume.write_progress(set).expect("live");
                assert!(
                    progress.failed
                        && progress.outstanding_commands == 0
                        && progress.completed_units == 0,
                    "{form}: a command's set behind its terminal on the lost device: set {index}: {progress:?}"
                );
                assert_eq!(
                    (
                        volume.write_terminal_failed(set),
                        slot_refs(&storage, &sets[index].0)
                    ),
                    (Some(true), 0),
                    "{form}: set {index}"
                );
            }
            assert_eq!(volume.write_held, 0, "{form}: no set keeps a command");
            held_matches_census(&volume, "the terminals behind the loss");
            assert_eq!(
                arena.report(PoolKind::ReceiveWrite).free,
                free,
                "{form}: no set, run or command keeps a buffer"
            );
        }
    }
}
#[test]
fn a_fill_that_ends_or_is_revoked_beside_its_held_run_leaves_what_it_leaves_beside_its_command_at_the_device()
 {
    static WORD: AtomicU64 = AtomicU64::new(0);
    for (bit, ended) in [(1, true), (2, false)] {
        let mut ends = Vec::new();
        for held in [true, false] {
            WORD.store(ATTEMPT_SERIAL.get() << 2, Ordering::Relaxed);
            let storage = deep_storage(JOIN);
            let arena = deep_arena();
            let (mut volume, control) = deep(&storage, &arena);
            let sets = adjacent(&storage, &mut volume, &[1; CASE + 1]);
            let (reservation, set) = (&sets[CASE].0, sets[CASE].1);
            let record = volume.writes.get_mut(set.slot, set.generation);
            record.expect("live").attempt = &WORD;
            occupy(
                &mut volume,
                &arena,
                &control,
                &sets,
                HOLD - usize::from(!held),
            );
            assert_eq!(segment(&mut volume, &arena, set, 1, 1), Ok(()));
            volume.flush_writes();
            assert_eq!(
                (volume.open_runs.len(), control.outstanding()),
                (usize::from(held), HOLD),
                "held {held}: premise: the run is held at the count and is a command below it"
            );
            let word = WORD.fetch_or(bit, Ordering::Relaxed) | bit;
            assert_eq!(
                (fill::ended(word, ATTEMPT_SERIAL), fill::revoked(word)),
                (ended, !ended),
                "premise: the fill's word reads ended or revoked"
            );
            let mut out = Vec::with_capacity(8);
            poll(&mut volume, &mut out);
            volume.flush_writes();
            let between = (
                volume.open_runs.len(),
                slot_refs(&storage, reservation),
                volume.write_outstanding(set),
                volume.write_sets(),
            );
            assert_eq!(
                between,
                (usize::from(held), 1, Some(1), CASE as u32 + 1),
                "held {held}: the set, its right and its place stand until the command's terminal"
            );
            drain(&mut volume, &control);
            let first = start(&storage, &sets, CASE) as usize;
            ends.push((
                control.device(first, UNIT as usize),
                slot_refs(&storage, reservation),
                volume.write_progress(set),
                volume.write_sets(),
            ));
        }
        assert_eq!(
            ends[0], ends[1],
            "bit {bit}: the held run ends as the command at the device does"
        );
        let (bytes, refs, progress, sets) = &ends[0];
        assert_eq!(
            (bytes, *refs),
            (&vec![paint(1); UNIT as usize], 0),
            "bit {bit}: the member is written whole and its right returns"
        );
        if ended {
            assert_eq!(
                (*progress, *sets),
                (None, CASE as u32),
                "the terminal frees the ended fill's set"
            );
        } else {
            assert!(
                progress.is_some_and(|progress| progress.is_ready()),
                "the revoked fill's set completes its unit: {progress:?}"
            );
        }
    }
}
#[test]
fn a_run_that_a_flush_sealed_goes_out_at_the_next_flush_with_the_count_at_the_device() {
    let storage = deep_storage(JOIN);
    let arena = deep_arena();
    let (mut volume, control) = deep(&storage, &arena);
    let mut units = vec![1; CASE];
    units.extend([1, 1, 1]);
    let sets = adjacent(&storage, &mut volume, &units);
    occupy(&mut volume, &arena, &control, &sets, HOLD - 1);
    volume.begin_write_turn(0, 0);
    assert_eq!(segment(&mut volume, &arena, sets[CASE].1, 1, 1), Ok(()));
    volume.flush_writes();
    assert_eq!(
        (accepted_writes(&control).len(), newest(&volume)),
        (HOLD - 1, (RunState::Sealed, 1, UNIT)),
        "premise: below the count the flush tries the run, and the spent allowance seals it"
    );
    let mut buffer = arena
        .acquire(PoolKind::ReceiveWrite)
        .expect("a free buffer");
    buffer.bytes_mut()[..IO_UNIT].fill(paint(2));
    assert!(
        volume.write_empty_record(sets[CASE + 2].1, buffer).is_ok(),
        "premise: an empty record's command brings the count to the device"
    );
    assert_eq!(control.outstanding(), HOLD);
    volume.begin_write_turn(1, 0);
    assert_eq!(
        volume.turn_write_room(),
        0,
        "the sealed run takes the turn's one command"
    );
    volume.flush_writes();
    assert_eq!(
        accepted_writes(&control)[HOLD..],
        [(start(&storage, &sets, CASE), UNIT)],
        "the sealed run goes out with the count at the device"
    );
    assert!(volume.open_runs.is_empty());
    held_matches_census(&volume, "the sealed run sent");
    drain(&mut volume, &control);
}
#[test]
fn a_run_that_the_count_holds_stays_open_at_a_spent_allowance_and_takes_a_later_segment() {
    let storage = deep_storage(JOIN);
    let arena = deep_arena();
    let (mut volume, control) = deep(&storage, &arena);
    let mut units = vec![1; CASE];
    units.extend([1, 1]);
    let sets = adjacent(&storage, &mut volume, &units);
    occupy(&mut volume, &arena, &control, &sets, HOLD);
    assert_eq!(segment(&mut volume, &arena, sets[CASE].1, 1, 1), Ok(()));
    volume.begin_write_turn(0, 0);
    volume.flush_writes();
    assert_eq!(
        (accepted_writes(&control).len(), newest(&volume)),
        (HOLD, (RunState::Open, 1, UNIT)),
        "the flush tries no run that the count holds, so a spent allowance seals none"
    );
    assert_eq!(segment(&mut volume, &arena, sets[CASE + 1].1, 2, 1), Ok(()));
    volume.begin_write_turn(1, 0);
    volume.flush_writes();
    assert_eq!(
        (accepted_writes(&control).len(), newest(&volume)),
        (HOLD, (RunState::Open, 2, 2 * UNIT)),
        "the next turn's flush holds the run with the later segment"
    );
    control.tick(1);
    let mut out = Vec::with_capacity(8);
    poll(&mut volume, &mut out);
    volume.flush_writes();
    assert_eq!(
        accepted_writes(&control)[HOLD..],
        [(start(&storage, &sets, CASE), 2 * UNIT)],
        "the terminal that takes the device below the count sends the run whole"
    );
    held_matches_census(&volume, "the held run sent");
    drain(&mut volume, &control);
}
#[test]
fn a_flush_that_a_spent_allowance_stops_at_an_older_run_leaves_the_newest_run_open() {
    let storage = deep_storage(JOIN);
    let arena = deep_arena();
    let (mut volume, control) = deep(&storage, &arena);
    let mut units = vec![1; CASE];
    units.extend([1, 1, 1, 1]);
    let sets = adjacent(&storage, &mut volume, &units);
    occupy(&mut volume, &arena, &control, &sets, HOLD - 1);
    for index in [CASE, CASE + 2] {
        assert_eq!(segment(&mut volume, &arena, sets[index].1, 1, 1), Ok(()));
    }
    volume.begin_write_turn(0, 0);
    volume.flush_writes();
    let states: Vec<_> = (volume.open_runs.iter())
        .map(|index| volume.runs[*index as usize].state)
        .collect();
    assert_eq!(
        (states, accepted_writes(&control).len()),
        (vec![RunState::Sealed, RunState::Open], HOLD - 1),
        "the spent allowance stops the flush at the older run and leaves the newest open"
    );
    assert_eq!(segment(&mut volume, &arena, sets[CASE + 3].1, 2, 1), Ok(()));
    assert_eq!(newest(&volume), (RunState::Open, 2, 2 * UNIT));
    volume.begin_write_turn(2, 0);
    volume.flush_writes();
    assert_eq!(
        accepted_writes(&control)[HOLD - 1..],
        [(start(&storage, &sets, CASE), UNIT)],
        "the older run goes out and the count holds the newest"
    );
    assert_eq!(newest(&volume).0, RunState::Open);
    drain(&mut volume, &control);
}
#[test]
fn a_read_takes_the_kept_slot_beside_a_held_run_and_a_second_read_waits_for_one_write_terminal() {
    use super::super::volume_tests::last_submitted;
    const READS: u32 = 3;
    let storage = deep_storage_reading(JOIN, READS);
    let arena = deep_arena();
    let (mut volume, control) = deep(&storage, &arena);
    let room = volume.write_room() as usize;
    assert_eq!(
        room as u32,
        volume.write_share() + 1 + READS - 1,
        "premise: the idle volume lends each read slot but one"
    );
    let beside = room - HOLD - 1;
    let mut units = vec![1; CASE];
    units.extend(vec![2; beside + 1]);
    let sets = adjacent(&storage, &mut volume, &units);
    occupy(&mut volume, &arena, &control, &sets, HOLD);
    for (_, set) in &sets[CASE..=CASE + beside] {
        assert_eq!(last_unit(&mut volume, &arena, *set, 1, 1), Ok(()));
    }
    volume.flush_writes();
    assert_eq!(
        (
            accepted_writes(&control).len(),
            volume.open_runs.len(),
            newest(&volume),
            volume.write_room(),
            volume.borrowed_read_slots(),
            volume.share_full()
        ),
        (
            HOLD,
            room - HOLD,
            (RunState::Open, 1, UNIT),
            0,
            READS - 1,
            false
        ),
        "premise: the writes and the held runs hold every lent read slot, and one read slot stays"
    );
    held_matches_census(&volume, "the lent slots held");

    let placed = [0, 16].map(|unit| record(unit, 0, CHUNK, SESSION, 60 + unit));
    for placed in &placed {
        place(&storage, &control, placed);
    }
    let submitted = volume.report().reads_submitted;
    let _first = volume
        .read_raw(&placed[0].read, u64::MAX)
        .expect("admitted");
    assert_eq!(
        volume.report().reads_submitted,
        submitted + 1,
        "a read takes the kept slot at once beside the held run"
    );
    control.hold(last_submitted(&control));
    let _second = volume
        .read_raw(&placed[1].read, u64::MAX)
        .expect("admitted");
    let mut out = Vec::with_capacity(8);
    poll(&mut volume, &mut out);
    assert_eq!(
        (volume.report().reads_submitted, volume.share_full()),
        (submitted + 1, true),
        "premise: the second read waits while the writes hold the other read slots"
    );

    control.tick(1);
    poll(&mut volume, &mut out);
    assert_eq!(
        (
            volume.report().reads_submitted,
            volume.report().writes_done,
            newest(&volume).0,
            accepted_writes(&control).len()
        ),
        (submitted + 2, 1, RunState::Open, HOLD),
        "one write terminal gives the second read its slot while the runs stay held"
    );
    held_matches_census(&volume, "the read's slot");
}

#[test]
fn a_held_run_that_no_later_segment_joins_goes_out_behind_the_first_terminal() {
    let storage = deep_storage(JOIN);
    let arena = deep_arena();
    let (mut volume, control) = deep(&storage, &arena);
    let mut units = vec![1; CASE];
    units.extend([1]);
    let sets = adjacent(&storage, &mut volume, &units);
    occupy(&mut volume, &arena, &control, &sets, HOLD);
    assert_eq!(segment(&mut volume, &arena, sets[CASE].1, 1, 1), Ok(()));
    let mut out = Vec::with_capacity(8);
    for _ in 0..3 {
        poll(&mut volume, &mut out);
        volume.flush_writes();
    }
    assert_eq!(
        (accepted_writes(&control).len(), newest(&volume)),
        (HOLD, (RunState::Open, 1, UNIT)),
        "premise: the run is held through three turns with the count at the device"
    );
    control.tick(1);
    poll(&mut volume, &mut out);
    volume.flush_writes();
    assert_eq!(
        accepted_writes(&control)[HOLD..],
        [(start(&storage, &sets, CASE), UNIT)],
        "the first terminal takes the device below the count and the next flush sends the run"
    );
    assert_eq!(
        (volume.open_runs.len(), control.outstanding()),
        (0, HOLD),
        "the other writes still stand at the device"
    );
    held_matches_census(&volume, "the run sent");
}

#[test]
fn a_segment_past_a_held_run_s_room_is_cut_there_and_its_rest_is_the_next_held_run() {
    use super::cuts::{offer, run_of, striped};
    let storage = deep_storage(JOIN);
    let arena = deep_arena();
    let (mut volume, control) = deep(&storage, &arena);
    let mut units = vec![1; CASE];
    units.extend([1, 4]);
    let sets = adjacent(&storage, &mut volume, &units);
    occupy(&mut volume, &arena, &control, &sets, HOLD);
    let first = start(&storage, &sets, CASE);
    let cut = sets[CASE + 1].1;
    assert_eq!(offer(&mut volume, &arena, sets[CASE].1, 1, 0x10), Ok(()));
    volume.flush_writes();
    assert_eq!(
        (accepted_writes(&control).len(), newest(&volume)),
        (HOLD, (RunState::Open, 1, UNIT)),
        "premise: a flush kept the run open with the count at the device"
    );
    assert_eq!(offer(&mut volume, &arena, cut, 4, 0x20), Ok(()));
    volume.flush_writes();
    let unit = u64::from(UNIT);
    assert_eq!(
        accepted_writes(&control)[HOLD..],
        [(first, JOIN)],
        "the held run goes out with the join's bytes"
    );
    assert_eq!(
        (
            volume.open_runs.len(),
            run_of(&volume, 0),
            volume.write_outstanding(cut),
            slot_refs(&storage, &sets[CASE + 1].0)
        ),
        (
            1,
            (
                RunState::Open,
                first + 4 * unit,
                UNIT,
                vec![(cut, 1, first + 4 * unit)]
            ),
            Some(2),
            1
        ),
        "the rest stays open as the newest run, and the set counts both parts under one right"
    );
    held_matches_census(&volume, "the cut into the held run");
    drain(&mut volume, &control);
    let mut written = striped(1, 0x10);
    written.extend(striped(4, 0x20));
    assert_eq!(control.device(first as usize, written.len()), written);
    let progress = volume.write_progress(cut).expect("live");
    assert!(
        progress.is_ready() && slot_refs(&storage, &sets[CASE + 1].0) == 0,
        "{progress:?}"
    );
}

#[test]
fn a_refusal_saved_on_a_cut_segment_s_set_cuts_its_rest_from_the_held_run_at_the_same_flush() {
    use super::cuts::{offer, run_of, striped};
    let storage = deep_storage(JOIN);
    let arena = deep_arena();
    let (mut volume, control) = deep(&storage, &arena);
    let mut units = vec![1; CASE];
    units.extend([3, 2, 1, 1]);
    let sets = adjacent(&storage, &mut volume, &units);
    occupy(&mut volume, &arena, &control, &sets, HOLD);
    let first = start(&storage, &sets, CASE);
    let unit = u64::from(UNIT);
    let before = control.device(first as usize, 5 * UNIT as usize);
    let (cut, live, later) = (sets[CASE + 1].1, sets[CASE + 2].1, sets[CASE + 3].1);
    assert_eq!(offer(&mut volume, &arena, sets[CASE].1, 3, 0x10), Ok(()));
    assert_eq!(offer(&mut volume, &arena, cut, 2, 0x20), Ok(()));
    assert_eq!(offer(&mut volume, &arena, live, 1, 0x30), Ok(()));
    assert_eq!(
        (volume.open_runs.len(), run_of(&volume, 1).2),
        (2, 2 * UNIT),
        "premise: the full run, and behind it the cut segment's rest with a live member"
    );
    control.refuse_next(RANGE_REFUSED);
    volume.flush_writes();
    assert_eq!(
        (accepted_writes(&control).len(), control.outstanding()),
        (HOLD, HOLD),
        "premise: the device refuses the full run's range, and the count still stands"
    );
    let progress = volume.write_progress(cut).expect("live");
    let invalid = SubmitRefusal {
        reason: RefusalReason::InvalidRange,
        code: None,
    };
    assert_eq!(
        (
            progress.failed,
            progress.outstanding_commands,
            progress.outstanding_units,
            progress.completed_units,
            volume.write_refusal(cut),
            slot_refs(&storage, &sets[CASE + 1].0)
        ),
        (true, 0, 0, 0, Some(Refusal::Device(invalid)), 0),
        "both parts of the cut segment end at the flush that refused its head"
    );
    assert_eq!(
        (volume.open_runs.len(), run_of(&volume, 0)),
        (
            1,
            (
                RunState::Open,
                first + 5 * unit,
                UNIT,
                vec![(live, 1, first + 5 * unit)]
            )
        ),
        "the held run keeps its live member alone and stays open"
    );
    held_matches_census(&volume, "the trimmed held run");
    assert_eq!(offer(&mut volume, &arena, later, 1, 0x40), Ok(()));
    assert_eq!(run_of(&volume, 0).2, 2 * UNIT, "a later segment joins it");
    drain(&mut volume, &control);
    assert_eq!(
        control.device(first as usize, 5 * UNIT as usize),
        before,
        "no byte of the refused run or of the cut rest reaches the device"
    );
    let mut written = striped(1, 0x30);
    written.extend(striped(1, 0x40));
    assert_eq!(
        control.device((first + 5 * unit) as usize, 2 * UNIT as usize),
        written,
        "the live member and the later one land at their places"
    );
    for set in [live, later] {
        let progress = volume.write_progress(set).expect("live");
        assert!(progress.is_ready(), "{progress:?}");
    }
}

#[test]
fn a_held_run_whose_serving_window_ends_is_refused_ahead_of_its_submit_below_the_count_and_at_the_next_turn_s_sample_at_it()
 {
    for below in [true, false] {
        let storage = deep_storage(JOIN);
        let arena = deep_arena();
        let (mut volume, control) = deep(&storage, &arena);
        let time = Rc::new(Cell::new(0));
        volume.authority.clock = Box::new(Clock(Rc::clone(&time)));
        let sets = adjacent(&storage, &mut volume, &[1; CASE + 1]);
        let end = (volume.authority.machine.window_end())
            .expect("premise: the serving window has an end");
        time.set(end - 1);
        let mut out = Vec::with_capacity(8);
        volume.poll_terminals(0, &out);
        occupy(&mut volume, &arena, &control, &sets, HOLD);
        let set = sets[CASE].1;
        assert_eq!(segment(&mut volume, &arena, set, 1, 1), Ok(()));
        volume.flush_writes();
        if below {
            control.tick(1);
            poll(&mut volume, &mut out);
        }
        assert_eq!(
            (
                accepted_writes(&control).len(),
                newest(&volume),
                control.outstanding()
            ),
            (HOLD, (RunState::Open, 1, UNIT), HOLD - usize::from(below)),
            "below {below}: premise: the run is open inside the window"
        );
        time.set(end);
        volume.flush_writes();
        if !below {
            let progress = volume.write_progress(set).expect("live");
            assert_eq!(
                (
                    accepted_writes(&control).len(),
                    newest(&volume),
                    progress.completed_units,
                    progress.is_ready()
                ),
                (HOLD, (RunState::Open, 1, UNIT), 0, false),
                "between two turns the run waits on, unwritten and with no unit acknowledged"
            );
            volume.poll_terminals(0, &out);
        }
        assert_eq!(
            (
                accepted_writes(&control).len(),
                volume.open_runs.len(),
                volume.write_refusal(set),
                volume.write_terminal_failed(set)
            ),
            (HOLD, 0, Some(Refusal::Closed), Some(false)),
            "below {below}: the run is refused, and no write follows"
        );
        held_matches_census(&volume, "the refused run");
    }
}

#[test]
fn an_empty_record_goes_out_at_once_beside_a_held_run_and_seals_it() {
    let storage = deep_storage(JOIN);
    let arena = deep_arena();
    let (mut volume, control) = deep(&storage, &arena);
    let mut units = vec![1; CASE];
    units.extend([1, 1, 1]);
    let sets = adjacent(&storage, &mut volume, &units);
    occupy(&mut volume, &arena, &control, &sets, HOLD);
    assert_eq!(segment(&mut volume, &arena, sets[CASE].1, 1, 1), Ok(()));
    volume.flush_writes();
    assert_eq!(
        (accepted_writes(&control).len(), newest(&volume)),
        (HOLD, (RunState::Open, 1, UNIT)),
        "premise: the run is held with the count at the device"
    );
    let mut buffer = arena
        .acquire(PoolKind::ReceiveWrite)
        .expect("a free buffer");
    buffer.bytes_mut()[..IO_UNIT].fill(paint(2));
    assert!(
        volume.write_empty_record(sets[CASE + 2].1, buffer).is_ok(),
        "the empty record's segment is accepted beside the held run"
    );
    assert_eq!(
        accepted_writes(&control)[HOLD..],
        [(start(&storage, &sets, CASE + 2), UNIT)],
        "its command goes out at once and passes the open run by"
    );
    assert_eq!(
        newest(&volume),
        (RunState::Sealed, 1, UNIT),
        "the held run takes no later member behind that command"
    );
    held_matches_census(&volume, "the empty record's command");
    volume.flush_writes();
    assert_eq!(
        accepted_writes(&control)[HOLD + 1..],
        [(start(&storage, &sets, CASE), UNIT)],
        "the next flush sends the sealed run with the count at the device"
    );
    drain(&mut volume, &control);
    for index in [CASE, CASE + 2] {
        let progress = volume.write_progress(sets[index].1).expect("live");
        assert!(progress.is_ready(), "set {index}: {progress:?}");
    }
}

fn full_storage(join: u32) -> Storage<TestPlatform> {
    storage_changed(1, |volume| {
        volume.write_join = join;
        volume.hold_full = true;
        volume.slot_count = CASE + 16;
    })
    .expect("valid")
}

fn wide<'s, 'a>(
    storage: &'s Storage<TestPlatform>,
    arena: &'a crate::storage::BufferArena<TestPlatform>,
) -> (TestVolume<'s, 'a>, SimControl) {
    let shape = AttachShape {
        table_depth: 20,
        ..AttachShape::EBS
    };
    let (volume, control) =
        attach_shaped(storage, arena, &shape, device_granting(&shape, BUFFER)).expect("attach");
    assert!(
        volume.write_room() >= 10,
        "premise: the table leaves the writes ten commands"
    );
    (volume, control)
}

#[test]
fn a_volume_that_holds_at_no_room_sends_a_lone_run_at_its_flush_with_none_to_seven_commands_at_the_device()
 {
    for full in [true, false] {
        let storage = if full {
            full_storage(JOIN)
        } else {
            deep_storage(JOIN)
        };
        let arena = deep_arena();
        let (mut volume, control) = wide(&storage, &arena);
        let sets = adjacent(&storage, &mut volume, &[1; 16]);
        control.clear_capture();
        let mut kept = None;
        for at in 0..8 {
            assert_eq!(segment(&mut volume, &arena, sets[2 * at].1, at, 1), Ok(()));
            volume.flush_writes();
            if volume.waiting_runs() > 0 {
                kept = Some((at, accepted_writes(&control).len()));
                break;
            }
            assert_eq!(
                accepted_writes(&control).len(),
                at + 1,
                "hold at no room {full}: with {at} write commands at the device the run goes out at its flush"
            );
        }
        let held = if full { None } else { Some((HOLD, HOLD)) };
        assert_eq!(
            kept, held,
            "hold at no room {full}: the fill and the commands at the device at which a flush first keeps a run"
        );
        held_matches_census(&volume, "the commands at the device");
    }
}

#[test]
fn at_no_room_the_newest_run_takes_later_segments_and_goes_out_behind_the_terminal_that_leaves_room()
 {
    let storage = full_storage(JOIN);
    let arena = deep_arena();
    let (mut volume, control) = wide(&storage, &arena);
    volume.bound_open_writes(3);
    let sets = adjacent(&storage, &mut volume, &[1; 8]);
    occupy(&mut volume, &arena, &control, &sets, 2);
    assert_eq!(volume.write_room(), 1, "premise: two of three writes stand");

    assert_eq!(segment(&mut volume, &arena, sets[3].1, 3, 1), Ok(()));
    volume.flush_writes();
    assert_eq!(
        (
            accepted_writes(&control).len(),
            volume.write_room(),
            newest(&volume)
        ),
        (2, 0, (RunState::Open, 1, UNIT)),
        "with no room left the flush keeps the run open"
    );
    assert_eq!(
        segment(&mut volume, &arena, sets[4].1, 4, 1),
        Ok(()),
        "a segment that adjoins the kept run joins it at no room"
    );
    assert!(
        matches!(
            segment(&mut volume, &arena, sets[7].1, 7, 1),
            Err(Refusal::TableFull { .. })
        ),
        "a segment that adjoins no run is refused at no room"
    );
    let mut out = Vec::with_capacity(8);
    for _ in 0..3 {
        poll(&mut volume, &mut out);
        volume.flush_writes();
    }
    assert_eq!(
        (accepted_writes(&control).len(), newest(&volume)),
        (2, (RunState::Open, 2, 2 * UNIT)),
        "three turns with no terminal keep the run open"
    );
    held_matches_census(&volume, "the kept run");

    control.tick(1);
    poll(&mut volume, &mut out);
    volume.flush_writes();
    assert_eq!(
        accepted_writes(&control)[2..],
        [(start(&storage, &sets, 3), 2 * UNIT)],
        "the flush behind the terminal that leaves room sends the run whole"
    );
    assert!(volume.open_runs.is_empty());
    drain(&mut volume, &control);
    for index in [3, 4] {
        let progress = volume.write_progress(sets[index].1).expect("live");
        assert!(progress.is_ready(), "set {index}: {progress:?}");
    }
    assert_eq!(volume.write_held, 0);
}

#[test]
fn a_run_at_no_room_goes_out_at_its_flush_while_no_command_stands_at_the_device() {
    let storage = full_storage(JOIN);
    let arena = deep_arena();
    let (mut volume, control) = wide(&storage, &arena);
    volume.bound_open_writes(1);
    let sets = adjacent(&storage, &mut volume, &[1; 2]);
    control.clear_capture();
    assert_eq!(segment(&mut volume, &arena, sets[0].1, 0, 1), Ok(()));
    assert_eq!(
        volume.write_room(),
        0,
        "premise: the run takes the one write"
    );
    volume.flush_writes();
    assert_eq!(
        (accepted_writes(&control).len(), volume.waiting_runs()),
        (1, 0),
        "no terminal would release the run, so the flush sends it"
    );
    drain(&mut volume, &control);
    assert_eq!(volume.write_held, 0);
}

#[test]
fn at_no_room_a_run_whose_segment_adjoins_no_earlier_one_goes_out_at_its_flush() {
    let storage = full_storage(JOIN);
    let arena = deep_arena();
    let (mut volume, control) = wide(&storage, &arena);
    volume.bound_open_writes(3);
    let sets = adjacent(&storage, &mut volume, &[1; 8]);
    occupy(&mut volume, &arena, &control, &sets, 2);
    assert_eq!(segment(&mut volume, &arena, sets[5].1, 5, 1), Ok(()));
    assert_eq!(
        volume.write_room(),
        0,
        "premise: the run takes the last write"
    );
    volume.flush_writes();
    assert_eq!(
        (accepted_writes(&control).len(), volume.waiting_runs()),
        (3, 0),
        "a run that follows no earlier segment's place waits for no later one"
    );
    drain(&mut volume, &control);
    assert_eq!(volume.write_held, 0);
}

const TURN_US: u64 = 1_000;

fn turn_behind_one_write<'s, 'a>(
    storage: &'s Storage<TestPlatform>,
    arena: &'a crate::storage::BufferArena<TestPlatform>,
) -> (TestVolume<'s, 'a>, SimControl, Sets<'s>) {
    let (mut volume, control) = wide(storage, arena);
    let sets = adjacent(storage, &mut volume, &[1; 8]);
    occupy(&mut volume, arena, &control, &sets, 1);
    volume.begin_write_turn(8, TURN_US);
    assert_eq!(segment(&mut volume, arena, sets[1].1, 1, 1), Ok(()));
    assert!(
        volume.write_room() >= 2,
        "premise: the table leaves room beside the run"
    );
    volume.flush_writes();
    (volume, control, sets)
}

#[test]
fn with_room_an_owner_turn_keeps_the_newest_run_open_for_its_wait_and_one_command_carries_what_joined()
 {
    let storage = full_storage(JOIN);
    let arena = deep_arena();
    let (mut volume, control, sets) = turn_behind_one_write(&storage, &arena);
    assert_eq!(
        (accepted_writes(&control).len(), newest(&volume)),
        (1, (RunState::Open, 1, UNIT)),
        "with one write at the device the turn's flush keeps the run open"
    );
    volume.begin_write_turn(8, TURN_US + HOLD_WAIT_US - 1);
    assert_eq!(segment(&mut volume, &arena, sets[2].1, 2, 1), Ok(()));
    volume.flush_writes();
    assert_eq!(
        (accepted_writes(&control).len(), newest(&volume)),
        (1, (RunState::Open, 2, 2 * UNIT)),
        "a turn one microsecond inside the wait joins the next segment and keeps the run"
    );
    held_matches_census(&volume, "the kept run");
    volume.begin_write_turn(8, TURN_US + HOLD_WAIT_US);
    volume.flush_writes();
    assert_eq!(
        accepted_writes(&control)[1..],
        [(start(&storage, &sets, 1), 2 * UNIT)],
        "the turn at the wait's end sends both segments as one command"
    );
    assert!(volume.open_runs.is_empty());
    drain(&mut volume, &control);
    for index in [1, 2] {
        let progress = volume.write_progress(sets[index].1).expect("live");
        assert!(progress.is_ready(), "set {index}: {progress:?}");
    }
    assert_eq!(volume.write_held, 0);
}

/// A volume that states 400 operations a second is near them from three in 10 milliseconds on. The segments that the
/// closed window began count, each as one also where one command carried them, and so do its read commands.
#[test]
fn a_run_waits_for_company_with_room_left_only_behind_a_window_near_the_stated_operations() {
    // The stated operations; the writes, the segments of one run and the reads that the window begins; its time; and
    // whether the run behind it waits.
    let rows = [
        (None, [0, 0, 0], 10_000, true),
        (Some(400), [0, 0, 0], 10_000, false),
        (Some(400), [2, 0, 0], 10_000, false),
        (Some(400), [3, 0, 0], 10_000, true),
        (Some(400), [3, 0, 0], 9_999, false),
        (Some(400), [0, 2, 0], 10_000, false),
        (Some(400), [0, 3, 0], 10_000, true),
        (Some(400), [0, 0, 2], 10_000, false),
        (Some(400), [0, 0, 3], 10_000, true),
        (Some(400), [1, 0, 2], 10_000, true),
        (Some(400), [3, 0, 0], 10_001, false),
        (Some(404), [3, 0, 0], 10_000, false),
        (Some(800), [3, 2, 0], 10_000, false),
        (Some(800), [3, 3, 0], 10_000, true),
    ];
    for (stated, [apart, joined, reads], window_us, waits) in rows {
        let row = format!(
            "{stated:?}: {apart} writes, a run of {joined} and {reads} reads in {window_us} us"
        );
        let storage = full_storage(JOIN);
        let arena = deep_arena();
        let (mut volume, control) = wide(&storage, &arena);
        volume.state_operations(stated);
        let sets = adjacent(&storage, &mut volume, &[1; 16]);
        volume.begin_write_turn(8, TURN_US);
        volume.expect_company(Company::Absent);
        for at in 0..apart {
            assert_eq!(segment(&mut volume, &arena, sets[2 * at].1, 0, 1), Ok(()));
            volume.flush_writes();
        }
        for at in 0..joined {
            assert_eq!(segment(&mut volume, &arena, sets[8 + at].1, 0, 1), Ok(()));
        }
        volume.flush_writes();
        let sent = apart + usize::from(joined > 0);
        assert_eq!(accepted_writes(&control).len(), sent, "{row}: premise");
        for unit in (0..reads as u64).map(|at| 40 + 4 * at) {
            let placed = record(unit, 0, CHUNK, SESSION, 60 + unit);
            place(&storage, &control, &placed);
            let op = volume.read_raw(&placed.read, u64::MAX);
            op.expect("admitted");
            drain(&mut volume, &control);
        }
        assert_eq!(
            volume.report().reads_submitted,
            reads as u64,
            "{row}: premise"
        );
        drain(&mut volume, &control);

        volume.begin_write_turn(8, TURN_US + window_us);
        volume.expect_company(Company::Comes);
        assert_eq!(segment(&mut volume, &arena, sets[13].1, 0, 1), Ok(()));
        volume.flush_writes();
        assert_eq!(
            accepted_writes(&control).len(),
            sent + 1,
            "{row}: an idle device"
        );
        assert_eq!(segment(&mut volume, &arena, sets[14].1, 0, 1), Ok(()));
        volume.flush_writes();
        assert!(volume.write_room() >= 2, "{row}: premise: room");
        assert_eq!(volume.waiting_runs(), u32::from(waits), "{row}");
        volume.begin_write_turn(8, TURN_US + window_us + HOLD_WAIT_US);
        volume.flush_writes();
        assert_eq!(volume.waiting_runs(), 0, "{row}: behind the wait");
        drain(&mut volume, &control);
        assert_eq!(volume.write_held, 0, "{row}");
    }
}

/// Far from the stated operations a run still waits with no room left and for an upload that waits for a command.
#[test]
fn far_from_the_stated_operations_no_room_and_a_stalled_upload_keep_the_run_as_near_them() {
    for (places, company, keeps) in [
        (2, Company::Comes, true),
        (2, Company::Absent, false),
        (10, Company::Comes, false),
        (10, Company::Waits, true),
    ] {
        let storage = full_storage(JOIN);
        let arena = deep_arena();
        let (mut volume, control) = wide(&storage, &arena);
        volume.state_operations(Some(1_000_000));
        volume.bound_open_writes(places);
        let sets = adjacent(&storage, &mut volume, &[1; 8]);
        occupy(&mut volume, &arena, &control, &sets, 1);
        volume.begin_write_turn(8, TURN_US);
        volume.expect_company(company);
        assert_eq!(segment(&mut volume, &arena, sets[1].1, 1, 1), Ok(()));
        volume.flush_writes();
        let row = format!("{places} places, {company:?}");
        assert_eq!(volume.waiting_runs(), u32::from(keeps), "{row}");
        drain(&mut volume, &control);
        assert_eq!(volume.write_held, 0, "{row}");
    }
}

#[test]
fn a_run_whose_segment_adjoins_goes_out_at_its_flush_where_no_upload_is_to_come() {
    for full in [false, true] {
        let storage = full_storage(JOIN);
        let arena = deep_arena();
        let (mut volume, control) = wide(&storage, &arena);
        if full {
            volume.bound_open_writes(2);
        }
        let sets = adjacent(&storage, &mut volume, &[1; 8]);
        occupy(&mut volume, &arena, &control, &sets, 1);
        volume.begin_write_turn(8, TURN_US);
        assert_eq!(segment(&mut volume, &arena, sets[1].1, 1, 1), Ok(()));
        assert_eq!(volume.write_room() == 0, full, "premise");
        volume.flush_writes();
        assert_eq!(
            (accepted_writes(&control).len(), volume.waiting_runs()),
            (1, 1),
            "premise: with an upload to come the flush keeps the run"
        );
        volume.expect_company(Company::Absent);
        volume.flush_writes();
        assert_eq!(
            (
                accepted_writes(&control)[1..].to_vec(),
                volume.waiting_runs()
            ),
            (vec![(start(&storage, &sets, 1), UNIT)], 0),
            "no room {full}"
        );
        drain(&mut volume, &control);
        assert_eq!(volume.write_held, 0);
    }
}

#[test]
fn a_run_inside_its_wait_goes_out_at_the_flush_behind_the_last_terminal() {
    let storage = full_storage(JOIN);
    let arena = deep_arena();
    let (mut volume, control, sets) = turn_behind_one_write(&storage, &arena);
    assert_eq!(volume.waiting_runs(), 1, "premise: the flush kept the run");
    let mut out = Vec::with_capacity(8);
    control.tick(1);
    poll(&mut volume, &mut out);
    volume.flush_writes();
    assert_eq!(
        accepted_writes(&control)[1..],
        [(start(&storage, &sets, 1), UNIT)],
        "no command stands at the device, so the same turn's flush sends the run"
    );
    drain(&mut volume, &control);
    assert_eq!(volume.write_held, 0);
}

#[test]
fn a_failed_command_of_a_run_that_waited_fails_every_set_that_joined_it() {
    let storage = full_storage(JOIN);
    let arena = deep_arena();
    let (mut volume, control, sets) = turn_behind_one_write(&storage, &arena);
    assert_eq!(segment(&mut volume, &arena, sets[2].1, 2, 1), Ok(()));
    volume.begin_write_turn(8, TURN_US + HOLD_WAIT_US);
    volume.flush_writes();
    assert_eq!(
        accepted_writes(&control)[1..],
        [(start(&storage, &sets, 1), 2 * UNIT)],
        "premise: one command carries both segments"
    );
    let token = super::super::volume_tests::last_submitted(&control);
    control.fault(token, Fault::Status(DeviceStatus::Kernel(-5)));
    super::super::super::volume_fixture::settle(&mut volume, &control);
    every_member_failed(&storage, &volume, &sets[1..3], "the failed terminal");
    let progress = volume.write_progress(sets[0].1).expect("live");
    assert!(progress.is_ready(), "the command beside it: {progress:?}");
}

#[test]
fn under_an_owner_turn_a_run_goes_out_at_its_flush_at_an_idle_device_on_a_kind_that_holds_at_the_count_and_behind_a_segment_that_adjoins_none()
 {
    let arena = deep_arena();
    let storage = full_storage(JOIN);
    let (mut volume, control) = wide(&storage, &arena);
    let sets = adjacent(&storage, &mut volume, &[1; 8]);
    control.clear_capture();
    volume.begin_write_turn(8, TURN_US);
    assert_eq!(segment(&mut volume, &arena, sets[0].1, 0, 1), Ok(()));
    volume.flush_writes();
    assert_eq!(
        (accepted_writes(&control).len(), volume.waiting_runs()),
        (1, 0),
        "a lone run at an idle device goes out at its turn's flush"
    );
    assert_eq!(segment(&mut volume, &arena, sets[5].1, 5, 1), Ok(()));
    volume.flush_writes();
    assert_eq!(
        (accepted_writes(&control).len(), volume.waiting_runs()),
        (2, 0),
        "a run whose segment follows no earlier segment's place waits for no later one"
    );
    drain(&mut volume, &control);

    let storage = deep_storage(JOIN);
    let (volume, control, _sets) = turn_behind_one_write(&storage, &arena);
    assert_eq!(
        (accepted_writes(&control).len(), volume.waiting_runs()),
        (2, 0),
        "a volume that holds at the count sends the run behind one write at the device"
    );
}

fn apart_behind_one_write<'s, 'a>(
    storage: &'s Storage<TestPlatform>,
    arena: &'a crate::storage::BufferArena<TestPlatform>,
    company: Company,
) -> (TestVolume<'s, 'a>, SimControl, Sets<'s>) {
    let (mut volume, control) = wide(storage, arena);
    let sets = adjacent(storage, &mut volume, &[1; 8]);
    occupy(&mut volume, arena, &control, &sets, 1);
    volume.begin_write_turn(8, TURN_US);
    volume.expect_company(company);
    assert_eq!(segment(&mut volume, arena, sets[4].1, 4, 1), Ok(()));
    assert!(volume.write_room() >= 2, "premise: the volume has room");
    volume.flush_writes();
    (volume, control, sets)
}

#[test]
fn while_an_upload_waits_the_newest_run_stays_open_for_a_millisecond_whether_or_not_it_adjoins() {
    let arena = deep_arena();
    let storage = full_storage(JOIN);
    let (mut volume, control, sets) = apart_behind_one_write(&storage, &arena, Company::Waits);
    assert_eq!(
        (accepted_writes(&control).len(), newest(&volume)),
        (1, (RunState::Open, 1, UNIT)),
        "the turn's flush keeps the run"
    );
    volume.begin_write_turn(8, TURN_US + HOLD_FULL_US - 1);
    assert_eq!(segment(&mut volume, &arena, sets[5].1, 5, 1), Ok(()));
    volume.flush_writes();
    assert_eq!(
        (accepted_writes(&control).len(), newest(&volume)),
        (1, (RunState::Open, 2, 2 * UNIT)),
        "a microsecond ahead of the end a later segment joins and the run stays"
    );
    held_matches_census(&volume, "the kept run");
    volume.begin_write_turn(8, TURN_US + HOLD_FULL_US);
    volume.flush_writes();
    assert_eq!(
        accepted_writes(&control)[1..],
        [(start(&storage, &sets, 4), 2 * UNIT)],
        "the turn at the end sends both segments as one command"
    );
    assert!(volume.open_runs.is_empty());
    drain(&mut volume, &control);
    for index in [4, 5] {
        let progress = volume.write_progress(sets[index].1).expect("live");
        assert!(progress.is_ready(), "set {index}: {progress:?}");
    }
    assert_eq!(volume.write_held, 0);
}

#[test]
fn the_first_flush_behind_the_last_wait_or_the_last_terminal_sends_the_run_that_adjoins_none() {
    let arena = deep_arena();
    let storage = full_storage(JOIN);
    let (volume, control, sets) = apart_behind_one_write(&storage, &arena, Company::Comes);
    let apart = |sets: &Sets<'_>| [(start(&storage, sets, 4), UNIT)];
    assert_eq!(
        (
            accepted_writes(&control)[1..].to_vec(),
            volume.waiting_runs()
        ),
        (apart(&sets).to_vec(), 0),
        "with no upload waiting the run goes out in its own turn"
    );
    drop((volume, sets));

    for terminal in [false, true] {
        let storage = full_storage(JOIN);
        let (mut volume, control, sets) = apart_behind_one_write(&storage, &arena, Company::Waits);
        assert_eq!(volume.waiting_runs(), 1, "premise: the flush kept the run");
        volume.begin_write_turn(8, TURN_US + 1);
        if terminal {
            let mut out = Vec::with_capacity(8);
            control.tick(1);
            poll(&mut volume, &mut out);
        } else {
            volume.expect_company(Company::Comes);
        }
        volume.flush_writes();
        assert_eq!(
            accepted_writes(&control)[1..],
            [(start(&storage, &sets, 4), UNIT)],
            "terminal {terminal}"
        );
        drain(&mut volume, &control);
        assert_eq!(volume.write_held, 0, "terminal {terminal}");
    }
}

#[test]
fn a_volume_that_holds_at_the_count_keeps_no_run_for_an_upload_that_waits() {
    let arena = deep_arena();
    let storage = deep_storage(JOIN);
    let (volume, control, _sets) = apart_behind_one_write(&storage, &arena, Company::Waits);
    assert_eq!(
        (accepted_writes(&control).len(), volume.waiting_runs()),
        (2, 0)
    );
}

const WIDE: u32 = 262_144;

const RECORD: u32 = 4;

fn classed_storage(hold_full: bool) -> Storage<TestPlatform> {
    let record = RecordConfig { chunk_len: CHUNK };
    let body_cap = 8 * IO_UNIT;
    let payload = sized_units(record, body_cap) * IO_UNIT;
    storage_edited(payload, (1, 1, 0), record, body_cap, |volume| {
        volume.write_join = WIDE;
        volume.hold_full = hold_full;
        volume.slot_count = 24;
    })
    .expect("valid")
}

fn classed_arena() -> crate::storage::BufferArena<TestPlatform> {
    pools_on(TestPlatform::heap(4096), (4, WIDE), (8, WIDE), 4096)
}

fn classed<'s, 'a>(
    storage: &'s Storage<TestPlatform>,
    arena: &'a crate::storage::BufferArena<TestPlatform>,
) -> (TestVolume<'s, 'a>, SimControl) {
    let shape = AttachShape {
        table_depth: 20,
        ..AttachShape::EBS
    };
    attach_shaped(storage, arena, &shape, device_granting(&shape, WIDE)).expect("attach")
}

#[test]
fn a_run_of_small_records_ends_at_the_small_join_and_a_run_that_holds_a_large_record_at_the_join() {
    let rows = [DeviceKind::Ebs, DeviceKind::Nvme, DeviceKind::Hdd].map(|kind| {
        let row = AttachShape::facts(kind);
        (row.small_join, row.write_join)
    });
    assert_eq!(
        rows,
        [(Some(WIDE), WIDE), (None, 131_072), (None, WIDE)],
        "the two bounds of the ebs, the nvme and the hdd row"
    );
    let ones = |count: usize| vec![1; count];
    let cases: [(bool, Vec<u32>, &[u32], &str); 7] = [
        (
            false,
            ones(17),
            &[17 * UNIT],
            "seventeen small records leave in one command",
        ),
        (
            false,
            vec![RECORD; 17],
            &[WIDE, RECORD * UNIT],
            "the seventeenth small record of four units opens a second run",
        ),
        (
            true,
            ones(17),
            &[17 * UNIT],
            "on the hdd kind seventeen small records leave in one command",
        ),
        (
            false,
            [vec![RECORD; 15], vec![3, 2]].concat(),
            &[WIDE, UNIT],
            "a small record that passes the small join is cut there",
        ),
        (
            false,
            [ones(3), vec![5], ones(12)].concat(),
            &[20 * UNIT],
            "a run that began small takes small records up to the join behind a large one",
        ),
        (
            false,
            [ones(16), vec![5, 1]].concat(),
            &[22 * UNIT],
            "a large record joins a run of small records that stands at the small join",
        ),
        (
            false,
            [vec![5], ones(16)].concat(),
            &[21 * UNIT],
            "a run that began large takes small records up to the join",
        ),
    ];
    for (hdd, units, commands, what) in cases {
        let storage = classed_storage(false);
        let arena = classed_arena();
        let _kind = hdd.then(|| OfKind::hold(|facts| facts.kind = DeviceKind::Hdd));
        let (mut volume, control) = classed(&storage, &arena);
        let sets = adjacent(&storage, &mut volume, &units);
        control.clear_capture();
        for (at, (&units, (_, set))) in units.iter().zip(&sets).enumerate() {
            assert_eq!(
                segment(&mut volume, &arena, *set, at % 15, units),
                Ok(()),
                "{what}: segment {at}"
            );
            held_matches_census(&volume, what);
        }
        volume.flush_writes();
        let first = start(&storage, &sets, 0);
        let mut at = first;
        let expected: Vec<(u64, u32)> = (commands.iter())
            .map(|&len| {
                at += u64::from(len);
                (at - u64::from(len), len)
            })
            .collect();
        assert_eq!(accepted_writes(&control), expected, "{what}");
        drain(&mut volume, &control);
        let mut byte = first as usize;
        for (at, (&units, (_, set))) in units.iter().zip(&sets).enumerate() {
            let len = units as usize * IO_UNIT;
            assert!(
                (control.device(byte, len).iter()).all(|&written| written == paint(at % 15)),
                "{what}: set {at}'s units hold its own bytes"
            );
            byte += len;
            let progress = volume.write_progress(*set).expect("live");
            assert!(progress.is_ready(), "{what}: set {at}: {progress:?}");
        }
        assert_eq!(volume.write_held, 0, "{what}");
    }
}

#[test]
fn at_no_room_a_run_of_small_records_is_kept_below_the_small_join_and_goes_out_at_it() {
    let storage = classed_storage(true);
    let arena = classed_arena();
    let (mut volume, control) = classed(&storage, &arena);
    volume.bound_open_writes(3);
    let sets = adjacent(&storage, &mut volume, &[RECORD; 19]);
    occupy(&mut volume, &arena, &control, &sets, 2);
    for (at, (_, set)) in sets.iter().enumerate().skip(3).take(15) {
        assert_eq!(segment(&mut volume, &arena, *set, at % 15, RECORD), Ok(()));
    }
    volume.flush_writes();
    assert_eq!(
        (accepted_writes(&control).len(), newest(&volume)),
        (2, (RunState::Open, 15, 15 * RECORD * UNIT)),
        "one record below the small join the flush keeps the run at no room"
    );
    assert_eq!(segment(&mut volume, &arena, sets[18].1, 3, RECORD), Ok(()));
    volume.flush_writes();
    assert_eq!(
        accepted_writes(&control)[2..],
        [(start(&storage, &sets, 3), WIDE)],
        "at the small join the run goes out at its flush, with no room and no terminal"
    );
    assert!(volume.open_runs.is_empty());
    drain(&mut volume, &control);
    for (at, (_, set)) in sets.iter().enumerate().skip(3) {
        let progress = volume.write_progress(*set).expect("live");
        assert!(progress.is_ready(), "set {at}: {progress:?}");
    }
    assert_eq!(volume.write_held, 0);
}

#[test]
fn a_large_record_placed_in_one_unit_extents_joins_at_the_join_and_not_at_the_small_join() {
    let storage = classed_storage(false);
    let arena = classed_arena();
    let (mut volume, control) = classed(&storage, &arena);
    let places = adjacent(&storage, &mut volume, &[1; 17]);
    let first = &places[0].0;
    let record = volume
        .begin_fill(first.id(), first.locator(), 17, &ATTEMPT, ATTEMPT_SERIAL)
        .expect("a set");
    control.clear_capture();
    for (at, (place, _)) in places.iter().enumerate() {
        volume.next_extent(record, place.locator());
        assert_eq!(
            segment(&mut volume, &arena, record, at % 15, 1),
            Ok(()),
            "extent {at} of the record"
        );
        held_matches_census(&volume, "an extent taken");
    }
    volume.flush_writes();
    assert_eq!(
        accepted_writes(&control),
        [(start(&storage, &places, 0), 17 * UNIT)],
        "the 17 one-unit extents of one large record leave in one command"
    );
    drain(&mut volume, &control);
    let mut byte = start(&storage, &places, 0) as usize;
    for at in 0..places.len() {
        assert!(
            (control.device(byte, IO_UNIT).iter()).all(|&written| written == paint(at % 15)),
            "extent {at} holds its own bytes"
        );
        byte += IO_UNIT;
    }
    let progress = volume.write_progress(record).expect("live");
    assert!(progress.is_ready(), "{progress:?}");
    assert_eq!(volume.write_held, 0);
}

#[test]
fn a_filled_run_ends_at_the_bound_of_the_records_it_holds_and_its_source_keeps_the_bound_of_its_rest()
 {
    const SMALL: u32 = 16 * UNIT;
    let ones = |count: usize| vec![1; count];
    type Row = (Vec<u32>, usize, Option<u32>, (u32, bool), &'static str);
    let rows: [Row; 3] = [
        (
            ones(20),
            10,
            Some(SMALL),
            (4 * UNIT, true),
            "small records fill a command to the small join and leave their rest",
        ),
        (
            [ones(12), vec![5]].concat(),
            12,
            None,
            (17 * UNIT, false),
            "a large record that a small run reaches raises its bound to the join",
        ),
        (
            [vec![5; 11], vec![4, 5], ones(3)].concat(),
            12,
            Some(WIDE),
            (3 * UNIT, true),
            "a source that gave its large record away is bound as small again",
        ),
    ];
    for (records, upper, sent, rest, what) in rows {
        let storage = classed_storage(false);
        let arena = classed_arena();
        let (mut volume, control) = classed(&storage, &arena);
        volume.small_join = Some(SMALL);
        let units = [ones(CASE), records].concat();
        let sets = adjacent(&storage, &mut volume, &units);
        occupy(&mut volume, &arena, &control, &sets, HOLD);
        for index in (CASE + upper..units.len()).chain(CASE..CASE + upper) {
            assert_eq!(
                segment(&mut volume, &arena, sets[index].1, index % 15, units[index]),
                Ok(()),
                "{what}: set {index}"
            );
        }
        assert_eq!(volume.open_runs.len(), 2, "{what}: premise: two runs meet");
        volume.flush_writes();
        let first = start(&storage, &sets, CASE);
        assert_eq!(
            accepted_writes(&control)[HOLD..],
            Vec::from_iter(sent.map(|len| (first, len))),
            "{what}"
        );
        let run = &volume.runs[volume.open_runs[0] as usize];
        assert_eq!(
            (volume.open_runs.len(), (run.len, run.small)),
            (1, rest),
            "{what}"
        );
        held_matches_census(&volume, what);
        drain(&mut volume, &control);
        for index in CASE..units.len() {
            let len = (units[index] * UNIT) as usize;
            assert_eq!(
                control.device(start(&storage, &sets, index) as usize, len),
                vec![paint(index % 15); len],
                "{what}: set {index}"
            );
            let progress = volume.write_progress(sets[index].1).expect("live");
            assert!(progress.is_ready(), "{what}: set {index}: {progress:?}");
        }
    }
}

#[test]
fn the_rest_of_a_cut_segment_waits_as_a_segment_of_its_own_and_goes_out_alone_where_nothing_follows()
 {
    let sent = |cut: bool| {
        let storage = deep_storage(JOIN);
        let arena = deep_arena();
        let (mut volume, control) = deep(&storage, &arena);
        let mut units = vec![1; CASE];
        units.extend(if cut { [3, 2] } else { [4, 1] });
        let sets = adjacent(&storage, &mut volume, &units);
        occupy(&mut volume, &arena, &control, &sets, HOLD);
        let first = start(&storage, &sets, CASE);
        for index in [CASE, CASE + 1] {
            assert_eq!(
                segment(&mut volume, &arena, sets[index].1, 0, units[index]),
                Ok(())
            );
        }
        let mut steps = Vec::new();
        let mut out = Vec::with_capacity(8);
        volume.flush_writes();
        for _ in 0..HOLD + 2 {
            let writes: Vec<_> = (accepted_writes(&control)[HOLD..].iter())
                .map(|&(at, len)| ((at - first) / u64::from(UNIT), len / UNIT))
                .collect();
            steps.push((writes, volume.waiting_runs()));
            control.tick(1);
            poll(&mut volume, &mut out);
            volume.flush_writes();
        }
        for index in [CASE, CASE + 1] {
            let progress = volume.write_progress(sets[index].1).expect("live");
            assert!(progress.is_ready(), "cut {cut}, set {index}: {progress:?}");
        }
        steps
    };
    let whole = (vec![(0, 4)], 1);
    let both = (vec![(0, 4), (4, 1)], 0);
    let mut expected = vec![whole; HOLD];
    expected.extend([both.clone(), both]);
    assert_eq!(
        [sent(true), sent(false)],
        [expected.clone(), expected],
        "the full run goes at the first flush, and what lies behind it, one unit, stays while two writes stand at \
         the device and is a command of its own at the first flush below two"
    );
}

#[test]
fn an_ebs_and_an_nvme_volume_send_the_commands_of_their_own_rows_for_one_order_of_arrivals() {
    let commands = |storage: &Storage<TestPlatform>| {
        let arena = deep_arena();
        let (mut volume, control) = wide(storage, &arena);
        let units = [1, 3, 2, 1, 1, 4, 1, 2, 3, 1, 1, 1];
        let sets = adjacent(storage, &mut volume, &units);
        let first = start(storage, &sets, 0);
        let mut out = Vec::with_capacity(8);
        control.clear_capture();
        for (step, index) in [0, 1, 2, 3, 5, 4, 6, 7, 8, 10, 9, 11]
            .into_iter()
            .enumerate()
        {
            volume.begin_write_turn(8, 10 * step as u64);
            assert_eq!(
                segment(&mut volume, &arena, sets[index].1, 0, units[index]),
                Ok(())
            );
            volume.flush_writes();
            if step % 4 == 3 {
                control.tick(1);
                poll(&mut volume, &mut out);
            }
        }
        for step in 0..16 {
            volume.begin_write_turn(8, 1_000 + 40 * step);
            control.tick(1);
            poll(&mut volume, &mut out);
            volume.flush_writes();
        }
        for (index, (_, set)) in sets.iter().enumerate() {
            let progress = volume.write_progress(*set).expect("live");
            assert!(progress.is_ready(), "set {index}: {progress:?}");
        }
        let writes = accepted_writes(&control).into_iter();
        writes
            .map(|(at, len)| ((at - first) / u64::from(UNIT), len / UNIT))
            .collect::<Vec<_>>()
    };
    let ebs = commands(&full_storage(JOIN));
    let nvme = {
        let _nvme = super::super::super::failed_read_leaves_tests::held(DeviceKind::Nvme);
        commands(&deep_storage(JOIN))
    };
    assert_eq!(
        ebs,
        [
            (0, 1),
            (1, 4),
            (5, 2),
            (8, 4),
            (7, 1),
            (12, 1),
            (13, 4),
            (17, 1),
            (19, 1),
            (18, 1),
            (20, 1)
        ],
        "ebs: the place and the length of each command, in units"
    );
    assert_eq!(
        nvme,
        [
            (0, 1),
            (1, 3),
            (4, 2),
            (6, 1),
            (8, 4),
            (7, 1),
            (13, 2),
            (15, 3),
            (12, 1),
            (18, 3)
        ],
        "nvme: the place and the length of each command, in units"
    );
}
