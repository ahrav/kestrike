use std::sync::atomic::{AtomicU64, Ordering};

use super::super::super::fill;
use super::super::volume_tests::{ATTEMPT_SERIAL, BUFFER, attach_shaped, device_granting};
use super::super::write::{HOLD_WRITES, RunState};
use super::*;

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
    write_join: u32,
) -> (TestVolume<'s, 'a>, SimControl) {
    let shape = AttachShape {
        read_ops: 1,
        read_commands: 1,
        read_ahead: 0,
        buffer_bytes: BUFFER,
        table_depth: HOLD as u16 + 10,
        metadata_commands: 1,
        write_join,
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
    let (mut volume, control) = deep(&storage, &arena, JOIN);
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
    volume.begin_write_turn(3);
    assert_eq!(
        volume.turn_write_room(),
        2,
        "the held run holds one command of the turn's allowance"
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
    volume.begin_write_turn(3);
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
fn a_held_run_goes_out_at_the_join_s_bytes_and_behind_a_newer_run_with_the_count_at_the_device() {
    let storage = deep_storage(JOIN);
    let arena = deep_arena();
    let (mut volume, control) = deep(&storage, &arena, JOIN);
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
    assert_eq!(
        accepted_writes(&control)[HOLD + 1..],
        [(first + 5 * unit, UNIT)],
        "the flush sends the run that is no longer the newest"
    );
    assert_eq!(
        (volume.open_runs.len(), newest(&volume)),
        (1, (RunState::Open, 1, UNIT)),
        "the newest run stays open in its place"
    );
    held_matches_census(&volume, "the newer run held");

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
    let (mut volume, control) = deep(&storage, &arena, 2 * UNIT);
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
    ];
    for (end, refusal, device_failed) in ends {
        let storage = deep_storage(JOIN);
        let arena = deep_arena();
        let (mut volume, control) = deep(&storage, &arena, JOIN);
        let mut units = vec![1; CASE];
        units.extend([1, 1]);
        let sets = adjacent(&storage, &mut volume, &units);
        occupy(&mut volume, &arena, &control, &sets, HOLD);
        let first = start(&storage, &sets, CASE) as usize;
        let before = control.device(first, 2 * UNIT as usize);
        for index in [CASE, CASE + 1] {
            let paint = index - CASE + 1;
            assert_eq!(
                segment(&mut volume, &arena, sets[index].1, paint, 1),
                Ok(())
            );
            volume.flush_writes();
        }
        let mut out = Vec::with_capacity(8);
        poll(&mut volume, &mut out);
        assert_eq!(
            (accepted_writes(&control).len(), newest(&volume)),
            (HOLD, (RunState::Open, 2, 2 * UNIT)),
            "{end:?}: premise: the run is held through three flushes"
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
        }
        assert!(
            volume.open_runs.is_empty(),
            "{end:?}: the run ends at the flush or the close"
        );
        if matches!(end, End::Withdrawal | End::Cutoff | End::Tenure) {
            assert_eq!(
                control.outstanding(),
                HOLD,
                "{end:?}: the count still stands at the device"
            );
            drain(&mut volume, &control);
        }
        assert_eq!(accepted_writes(&control).len(), HOLD, "{end:?}");
        assert_eq!(
            control.device(first, 2 * UNIT as usize),
            before,
            "{end:?}: no byte of the run reaches the device"
        );
        for index in [CASE, CASE + 1] {
            let set = sets[index].1;
            let progress = volume.write_progress(set).expect("live");
            assert!(
                progress.failed
                    && progress.outstanding_commands == 0
                    && progress.completed_units == 0,
                "{end:?}: set {index}: {progress:?}"
            );
            assert_eq!(
                (volume.write_refusal(set), volume.write_terminal_failed(set)),
                (refusal, Some(device_failed)),
                "{end:?}: set {index}"
            );
            assert_eq!(
                slot_refs(&storage, &sets[index].0),
                0,
                "{end:?}: set {index}"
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
            let (mut volume, control) = deep(&storage, &arena, JOIN);
            let sets = adjacent(&storage, &mut volume, &vec![1; CASE + 1]);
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
    let (mut volume, control) = deep(&storage, &arena, JOIN);
    let mut units = vec![1; CASE];
    units.extend([1, 1, 1]);
    let sets = adjacent(&storage, &mut volume, &units);
    occupy(&mut volume, &arena, &control, &sets, HOLD - 1);
    volume.begin_write_turn(1);
    for index in [CASE, CASE + 2] {
        assert_eq!(segment(&mut volume, &arena, sets[index].1, 1, 1), Ok(()));
    }
    volume.flush_writes();
    assert_eq!(
        (accepted_writes(&control).len(), newest(&volume)),
        (HOLD, (RunState::Sealed, 1, UNIT)),
        "premise: below the count the flush seals both runs, and the turn's one command sends the first"
    );
    volume.begin_write_turn(1);
    volume.flush_writes();
    assert_eq!(
        accepted_writes(&control)[HOLD..],
        [(start(&storage, &sets, CASE + 2), UNIT)],
        "the sealed run goes out with the count at the device"
    );
    assert!(volume.open_runs.is_empty());
    held_matches_census(&volume, "the sealed run sent");
    drain(&mut volume, &control);
}
#[test]
fn a_read_takes_the_kept_slot_beside_a_held_run_and_a_second_read_waits_for_one_write_terminal() {
    use super::super::volume_tests::last_submitted;
    const READS: u32 = 3;
    let storage = deep_storage_reading(JOIN, READS);
    let arena = deep_arena();
    let (mut volume, control) = deep(&storage, &arena, JOIN);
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
    for index in CASE..=CASE + beside {
        assert_eq!(last_unit(&mut volume, &arena, sets[index].1, 1, 1), Ok(()));
    }
    volume.flush_writes();
    assert_eq!(
        (
            accepted_writes(&control).len(),
            newest(&volume),
            volume.write_room(),
            volume.borrowed_read_slots(),
            volume.share_full()
        ),
        (room - 1, (RunState::Open, 1, UNIT), 0, READS - 1, false),
        "premise: the writes and the held run hold every lent read slot, and one read slot stays"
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
        (submitted + 2, 1, RunState::Open, room - 1),
        "one write terminal gives the second read its slot while the run stays held"
    );
    held_matches_census(&volume, "the read's slot");
}
