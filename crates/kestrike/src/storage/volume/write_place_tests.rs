use std::sync::atomic::{AtomicU64, Ordering};

use super::super::super::fill;
use super::super::super::owner_fixture::write_tokens;
use super::super::pace::{HOLD_EASY, HOLD_NEAR_FULL, HOLD_WRITES, Pace};
use super::super::volume_tests::{ATTEMPT_SERIAL, BUFFER, attach_shaped, device_granting};
use super::super::write::RunState;
use super::*;
use crate::storage::device::sim::SimDisk;

const HOLD: usize = HOLD_WRITES as usize;

const CASE: usize = 2 * HOLD;

type Sets<'s> = Vec<(ExtentReservation<'s, TestPlatform>, WriteSet)>;

fn start(storage: &Storage<TestPlatform>, sets: &Sets<'_>, index: usize) -> u64 {
    device_byte(storage, sets[index].0.locator()) as u64
}

const BROAD: AttachShape = AttachShape {
    table_depth: 48,
    ..AttachShape::EBS
};

fn broad<'s, 'a>(
    storage: &'s Storage<TestPlatform>,
    arena: &'a crate::storage::BufferArena<TestPlatform>,
) -> (TestVolume<'s, 'a>, SimControl) {
    broad_over(storage, arena, device_granting(&BROAD, BUFFER))
}

fn broad_over<'s, 'a>(
    storage: &'s Storage<TestPlatform>,
    arena: &'a crate::storage::BufferArena<TestPlatform>,
    device: (SimDisk, SimControl),
) -> (TestVolume<'s, 'a>, SimControl) {
    let (volume, control) = attach_shaped(storage, arena, &BROAD, device).expect("attach");
    assert!(
        volume.write_room() >= 39,
        "premise: the table leaves the writes the 39 commands of the hdd kind's plan"
    );
    (volume, control)
}

fn broad_storage(slots: usize) -> Storage<TestPlatform> {
    storage_changed(1, |volume| {
        volume.write_join = JOIN;
        volume.slot_count = slots;
    })
    .expect("valid")
}

fn striped_set(index: usize) -> u8 {
    0x21 + (index % 0xC0) as u8
}

fn offer_set<'a>(
    volume: &mut TestVolume<'_, 'a>,
    arena: &'a crate::storage::BufferArena<TestPlatform>,
    sets: &Sets<'_>,
    index: usize,
) -> Result<(), Refusal> {
    let units = sets[index].0.locator().len_units();
    let mut buffer = arena
        .acquire(PoolKind::ReceiveWrite)
        .expect("a free buffer");
    buffer.bytes_mut()[..(units * UNIT) as usize].fill(striped_set(index));
    (volume.write_at(sets[index].1, buffer, 0)).map_err(|(_, refusal)| refusal)
}

fn holds_its_bytes(
    storage: &Storage<TestPlatform>,
    volume: &TestVolume<'_, '_>,
    control: &SimControl,
    sets: &Sets<'_>,
    index: usize,
) {
    let progress = volume.write_progress(sets[index].1).expect("live");
    assert!(
        progress.is_ready() && progress.outstanding_commands == 0,
        "set {index}: {progress:?}"
    );
    let len = (sets[index].0.locator().len_units() * UNIT) as usize;
    let at = start(storage, sets, index) as usize;
    assert_eq!(
        control.device(at, len),
        vec![striped_set(index); len],
        "set {index}"
    );
    assert_eq!(slot_refs(storage, &sets[index].0), 0, "set {index}");
}

fn drain_broad<'a>(volume: &mut TestVolume<'_, 'a>, control: &SimControl) {
    let mut out = Vec::with_capacity(16);
    for _ in 0..256 {
        control.tick(1);
        poll(volume, &mut out);
        volume.flush_writes();
        held_matches_census(volume, "a turn of the drain");
        if control.outstanding() == 0 && volume.open_runs.is_empty() {
            return;
        }
    }
    panic!("{} runs wait", volume.open_runs.len());
}

#[test]
fn small_bodies_whole_ahead_of_the_large_ones_placed_before_them_go_out_in_the_order_of_their_places()
 {
    const PAIRS: usize = 8;
    let storage = broad_storage(CASE + 2 * PAIRS + 4);
    let arena = arena_with(4, 40);
    let (mut volume, control) = broad(&storage, &arena);
    let mut units = vec![1; CASE];
    units.extend([3, 2].repeat(PAIRS));
    let sets = adjacent(&storage, &mut volume, &units);
    occupy(&mut volume, &arena, &control, &sets);
    let (large, small) = (
        (0..PAIRS).map(|pair| CASE + 2 * pair),
        (0..PAIRS).map(|pair| CASE + 2 * pair + 1),
    );
    for index in small.chain(large) {
        assert_eq!(offer_set(&mut volume, &arena, &sets, index), Ok(()));
        volume.flush_writes();
        held_matches_census(&volume, "a body taken");
    }
    drain_broad(&mut volume, &control);
    let first = start(&storage, &sets, CASE);
    let bytes = 5 * PAIRS as u64 * u64::from(UNIT);
    let writes = &accepted_writes(&control)[HOLD..];
    let expected: Vec<_> = (0..bytes)
        .step_by(JOIN as usize)
        .map(|at| (first + at, JOIN.min((bytes - at) as u32)))
        .collect();
    assert_eq!(
        writes, expected,
        "each command begins where the last one ended and holds the join's bytes"
    );
    for index in CASE..sets.len() {
        holds_its_bytes(&storage, &volume, &control, &sets, index);
    }
    assert_eq!(volume.write_held, 0);
}

#[test]
fn a_write_share_of_39_open_runs_sends_the_two_lowest_and_each_terminal_sends_the_next() {
    const RUNS: usize = 39;
    let storage = broad_storage(2 * RUNS + 4);
    let arena = arena_with(4, 48);
    let (mut volume, control) = broad(&storage, &arena);
    volume.bound_open_writes(RUNS as u32);
    let sets = adjacent(&storage, &mut volume, &vec![1; 2 * RUNS]);
    control.clear_capture();
    for run in (0..RUNS).rev() {
        assert_eq!(offer_set(&mut volume, &arena, &sets, 2 * run), Ok(()));
    }
    assert_eq!(
        (volume.write_room(), volume.waiting_runs()),
        (0, RUNS as u32),
        "premise: open runs hold every write command and none stands at the device"
    );
    let place = |run: usize| (start(&storage, &sets, 2 * run), UNIT);
    let mut out = Vec::with_capacity(8);
    volume.flush_writes();
    for sent in HOLD..=RUNS {
        assert_eq!(
            accepted_writes(&control),
            Vec::from_iter((0..sent).map(place)),
            "with two writes at the device, and one more run behind each terminal"
        );
        held_matches_census(&volume, "the runs beside the device");
        control.tick(1);
        poll(&mut volume, &mut out);
        volume.flush_writes();
    }
    drain_broad(&mut volume, &control);
    assert_eq!(accepted_writes(&control).len(), RUNS);
    for run in 0..RUNS {
        holds_its_bytes(&storage, &volume, &control, &sets, 2 * run);
    }
    assert_eq!(volume.write_held, 0);
}

fn occupy<'a>(
    volume: &mut TestVolume<'_, 'a>,
    arena: &'a crate::storage::BufferArena<TestPlatform>,
    control: &SimControl,
    sets: &Sets<'_>,
) {
    control.clear_capture();
    for at in 0..HOLD {
        assert_eq!(offer_set(volume, arena, sets, 2 * at), Ok(()));
        volume.flush_writes();
    }
    assert_eq!(
        (accepted_writes(control).len(), volume.open_runs.len()),
        (HOLD, 0),
        "premise: the count of writes stands at the device"
    );
}

fn states(volume: &TestVolume<'_, '_>) -> Vec<(RunState, u64, u32)> {
    (volume.open_runs.iter())
        .map(|index| {
            let run = &volume.runs[*index as usize];
            (run.state, run.start, run.len)
        })
        .collect()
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
fn each_end_of_a_volume_ends_every_held_run_unwritten_and_returns_what_the_runs_hold() {
    let ends = [
        (End::Close, None, true),
        (End::Withdrawal, Some(Refusal::Closed), false),
        (End::Cutoff, Some(Refusal::Closed), false),
        (End::Loss, Some(Refusal::DeviceLost), true),
        (End::Tenure, Some(Refusal::Closed), false),
        (End::LossBesideTerminals, Some(Refusal::DeviceLost), true),
    ];
    const HELD: [usize; 4] = [CASE + 6, CASE + 2, CASE + 4, CASE];
    for (end, refusal, device_failed) in ends {
        let storage = broad_storage(CASE + 16);
        let arena = arena_with(4, 24);
        let (mut volume, control) = broad(&storage, &arena);
        let sets = adjacent(&storage, &mut volume, &[1; CASE + 8]);
        let free = arena.report(PoolKind::ReceiveWrite).free;
        occupy(&mut volume, &arena, &control, &sets);
        for index in HELD {
            assert_eq!(offer_set(&mut volume, &arena, &sets, index), Ok(()));
            volume.flush_writes();
        }
        let mut out = Vec::with_capacity(8);
        poll(&mut volume, &mut out);
        let place = |index: usize| (RunState::Open, start(&storage, &sets, index), UNIT);
        assert_eq!(
            states(&volume),
            [CASE, CASE + 2, CASE + 4, CASE + 6].map(place),
            "{end:?}: premise: four runs are held in the order of their places"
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
                    "premise: the table holds the loss and both terminals, and the volume has read neither"
                );
                volume.flush_writes();
                assert_eq!(volume.scratch.len(), HOLD, "the flush applies no terminal");
            }
        }
        assert!(
            volume.open_runs.is_empty(),
            "{end:?}: one flush or the close ends every held run"
        );
        held_matches_census(&volume, "the end of the held runs");
        assert_eq!(
            accepted_writes(&control).len(),
            HOLD,
            "{end:?}: no held run reaches the device"
        );
        for index in HELD {
            let set = sets[index].1;
            let progress = volume.write_progress(set).expect("live");
            assert!(
                progress.failed
                    && progress.outstanding_commands == 0
                    && progress.completed_units == 0,
                "{end:?}: set {index}: {progress:?}"
            );
            assert_eq!(
                (
                    volume.write_refusal(set),
                    volume.write_terminal_failed(set),
                    slot_refs(&storage, &sets[index].0)
                ),
                (refusal, Some(device_failed), 0),
                "{end:?}: set {index}"
            );
        }
        for _ in 0..8 {
            control.tick(1);
            poll(&mut volume, &mut out);
        }
        assert_eq!(volume.write_held, 0, "{end:?}: no command stays counted");
        held_matches_census(&volume, "the terminals");
        assert_eq!(
            arena.report(PoolKind::ReceiveWrite).free,
            free,
            "{end:?}: every buffer returns"
        );
    }
}

#[test]
fn a_held_run_of_an_ended_token_ends_alone_beside_the_held_runs_of_the_serving_one() {
    let storage = broad_storage(CASE + 16);
    let arena = arena_with(4, 24);
    let (mut volume, control) = broad(&storage, &arena);
    let mut sets = adjacent(&storage, &mut volume, &[1; CASE + 4]);
    occupy(&mut volume, &arena, &control, &sets);
    assert_eq!(offer_set(&mut volume, &arena, &sets, CASE + 2), Ok(()));
    volume.serve_later_tenure();
    let later = sets.len();
    sets.extend([1, 1, 1].map(|units| write_set(&storage, &mut volume, units)));
    for index in [later + 2, later] {
        assert_eq!(offer_set(&mut volume, &arena, &sets, index), Ok(()));
    }
    volume.flush_writes();
    let place = |index: usize| (RunState::Open, start(&storage, &sets, index), UNIT);
    assert_eq!(
        states(&volume),
        [place(later), place(later + 2)],
        "the flush ends the run of the ended token and holds the two others"
    );
    let ended = sets[CASE + 2].1;
    assert_eq!(
        (
            volume.write_refusal(ended),
            volume.write_outstanding(ended),
            slot_refs(&storage, &sets[CASE + 2].0)
        ),
        (Some(Refusal::Closed), Some(0), 0)
    );
    held_matches_census(&volume, "one held run ended");
    drain_broad(&mut volume, &control);
    for index in [later, later + 2] {
        holds_its_bytes(&storage, &volume, &control, &sets, index);
    }
}

#[test]
fn a_revoked_and_an_ended_fill_s_members_ride_in_the_run_that_carries_them_and_leave_their_sets() {
    static WORDS: [AtomicU64; 2] = [AtomicU64::new(0), AtomicU64::new(0)];
    for word in &WORDS {
        word.store(ATTEMPT_SERIAL.get() << 2, Ordering::Relaxed);
    }
    let storage = broad_storage(CASE + 16);
    let arena = arena_with(4, 24);
    let (mut volume, control) = broad(&storage, &arena);
    let sets = adjacent(&storage, &mut volume, &[1; CASE + 6]);
    let [ended, revoked] = [CASE + 1, CASE + 4];
    for (index, word) in [ended, revoked].into_iter().zip(&WORDS) {
        let set = sets[index].1;
        let record = volume.writes.get_mut(set.slot, set.generation);
        record.expect("live").attempt = word;
    }
    occupy(&mut volume, &arena, &control, &sets);
    for index in [CASE + 5, CASE + 4, CASE, CASE + 1] {
        assert_eq!(offer_set(&mut volume, &arena, &sets, index), Ok(()));
    }
    volume.flush_writes();
    assert_eq!(volume.open_runs.len(), 2, "premise: two runs are held");
    let words: Vec<_> = (WORDS.iter().zip([1, 2]))
        .map(|(word, bit)| word.fetch_or(bit, Ordering::Relaxed) | bit)
        .collect();
    assert!(
        fill::ended(words[0], ATTEMPT_SERIAL) && fill::revoked(words[1]),
        "premise: one fill ended and one is revoked"
    );
    let live = volume.write_sets();
    drain_broad(&mut volume, &control);
    let first = start(&storage, &sets, CASE);
    let unit = u64::from(UNIT);
    assert_eq!(
        accepted_writes(&control)[HOLD..],
        [(first, 2 * UNIT), (first + 4 * unit, 2 * UNIT)]
    );
    assert_eq!(
        (volume.write_sets(), volume.write_progress(sets[ended].1)),
        (live - 1, None),
        "the last terminal frees the ended fill's set"
    );
    assert_eq!(slot_refs(&storage, &sets[ended].0), 0);
    for index in [CASE, CASE + 4, CASE + 5] {
        holds_its_bytes(&storage, &volume, &control, &sets, index);
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum Part {
    Neither,
    Head,
    Rest,
}

#[test]
fn a_member_parted_over_two_commands_ends_with_the_later_one_and_fails_with_either() {
    const FAILED: Fault = Fault::Status(DeviceStatus::Kernel(-5));
    for fails in [Part::Neither, Part::Head, Part::Rest] {
        let storage = broad_storage(CASE + 8);
        let arena = arena_with(4, 24);
        let (mut volume, control) = broad(&storage, &arena);
        let mut units = vec![1; CASE];
        units.extend([3, 3]);
        let sets = adjacent(&storage, &mut volume, &units);
        occupy(&mut volume, &arena, &control, &sets);
        let (lower, parted) = (CASE, CASE + 1);
        assert_eq!(offer_set(&mut volume, &arena, &sets, parted), Ok(()));
        volume.flush_writes();
        let ends = volume.write_ends();
        assert_eq!(offer_set(&mut volume, &arena, &sets, lower), Ok(()));
        assert_eq!(volume.open_runs.len(), 2, "premise: the join parts the two");
        volume.flush_writes();
        let first = start(&storage, &sets, lower);
        assert_eq!(accepted_writes(&control)[HOLD..], [(first, JOIN)]);
        assert_eq!(
            states(&volume),
            [(RunState::Open, first + u64::from(JOIN), 2 * UNIT)],
            "{fails:?}: the rest of the parted body stays open at its place"
        );
        let set = sets[parted].1;
        let progress = volume.write_progress(set).expect("live");
        assert_eq!(
            (
                progress.outstanding_commands,
                progress.outstanding_units,
                progress.submitted_units,
                slot_refs(&storage, &sets[parted].0),
                volume.write_ends()
            ),
            (2, 3, 3, 1, ends + 1),
            "{fails:?}: the set counts both commands under one right, and the count of ends tells its reader"
        );
        held_matches_census(&volume, "the parted body");
        let head = *write_tokens(&control)
            .last()
            .expect("the full run's command");
        if fails == Part::Head {
            control.fault(head, FAILED);
        }
        let mut out = Vec::with_capacity(8);
        control.tick(HOLD as u32);
        poll(&mut volume, &mut out);
        volume.flush_writes();
        let rest = *write_tokens(&control).last().expect("the rest's command");
        assert!(rest != head && volume.open_runs.is_empty(), "{fails:?}");
        if fails == Part::Rest {
            control.fault(rest, FAILED);
        }
        control.tick(1);
        poll(&mut volume, &mut out);
        let progress = volume.write_progress(set).expect("live");
        assert_eq!(
            (
                progress.outstanding_commands,
                progress.is_ready(),
                slot_refs(&storage, &sets[parted].0)
            ),
            (1, false, 1),
            "{fails:?}: behind one terminal the set keeps its right and is not ready"
        );
        drain_broad(&mut volume, &control);
        let progress = volume.write_progress(set).expect("live");
        assert_eq!(
            (
                progress.outstanding_commands,
                progress.failed,
                slot_refs(&storage, &sets[parted].0)
            ),
            (0, fails != Part::Neither, 0),
            "{fails:?}: {progress:?}"
        );
        if fails == Part::Neither {
            holds_its_bytes(&storage, &volume, &control, &sets, lower);
            holds_its_bytes(&storage, &volume, &control, &sets, parted);
        }
        assert_eq!(volume.write_held, 0, "{fails:?}");
    }
}

#[test]
fn a_parted_member_of_another_incarnation_ends_stale_in_both_commands_and_leaves_the_live_set() {
    let storage = broad_storage(CASE + 8);
    let arena = arena_with(4, 24);
    let (mut volume, control) = broad(&storage, &arena);
    let mut units = vec![1; CASE];
    units.extend([3, 3]);
    let sets = adjacent(&storage, &mut volume, &units);
    occupy(&mut volume, &arena, &control, &sets);
    let (lower, parted) = (CASE, CASE + 1);
    assert_eq!(offer_set(&mut volume, &arena, &sets, parted), Ok(()));
    let run = volume.open_runs[0] as usize;
    volume.runs[run].members[0].incarnation += 1;
    let before = volume.write_progress(sets[parted].1).expect("live");
    let (ends, stale) = (volume.write_ends(), volume.report().stale);
    assert_eq!(offer_set(&mut volume, &arena, &sets, lower), Ok(()));
    volume.flush_writes();
    assert_eq!(
        (accepted_writes(&control).len(), volume.open_runs.len()),
        (HOLD + 1, 1),
        "premise: the planted member is parted over a command and an open run"
    );
    assert_eq!(volume.write_ends(), ends, "the live set's count stands");
    drain_broad(&mut volume, &control);
    assert_eq!(
        (volume.report().stale - stale, volume.write_held),
        (2, 0),
        "each part ends stale and both commands leave the write share"
    );
    let after = volume.write_progress(sets[parted].1).expect("live");
    assert_eq!(
        (after.outstanding_commands, after.completed_units),
        (before.outstanding_commands, before.completed_units),
        "neither end takes from the live set"
    );
    holds_its_bytes(&storage, &volume, &control, &sets, lower);
}

#[test]
fn a_run_goes_to_the_device_under_a_name_and_one_refused_for_room_stays_first_and_goes_at_the_next_flush()
 {
    let storage = broad_storage(16);
    let arena = arena_with(4, 16);
    let (mut volume, control) = broad(&storage, &arena);
    let sets = adjacent(&storage, &mut volume, &[1; 4]);
    control.clear_capture();
    let (named, _) = control.named_writes();
    control.refuse_next(SubmitRefusal {
        reason: RefusalReason::QueueFull,
        code: None,
    });
    for upload in [0, 2] {
        assert_eq!(offer_set(&mut volume, &arena, &sets, upload), Ok(()));
    }
    volume.flush_writes();
    assert_eq!(accepted_writes(&control), [], "the first run is refused");
    assert_eq!(volume.open_runs.len(), 2, "and holds back the second");
    volume.flush_writes();
    let sent = [0, 2].map(|upload| (start(&storage, &sets, upload), UNIT));
    assert_eq!(accepted_writes(&control), sent, "in the order of places");
    let lanes = control.named_writes();
    assert_eq!(
        lanes,
        (named + 2, None),
        "each run named, no name behind it"
    );
    drain_broad(&mut volume, &control);
    for upload in [0, 2] {
        holds_its_bytes(&storage, &volume, &control, &sets, upload);
    }
}

#[test]
fn one_two_and_three_uploads_go_out_each_at_its_flush_below_two_writes_at_the_device() {
    for uploads in 1..=3 {
        let storage = broad_storage(16);
        let arena = arena_with(4, 16);
        let (mut volume, control) = broad(&storage, &arena);
        let sets = adjacent(&storage, &mut volume, &[1; 6]);
        control.clear_capture();
        for upload in 0..uploads {
            assert_eq!(offer_set(&mut volume, &arena, &sets, 2 * upload), Ok(()));
            volume.flush_writes();
            assert_eq!(
                (accepted_writes(&control).len(), volume.open_runs.len()),
                ((upload + 1).min(HOLD), (upload + 1).saturating_sub(HOLD)),
                "{uploads} uploads: a run waits only behind two writes at the device"
            );
        }
        let mut out = Vec::with_capacity(8);
        control.tick(1);
        poll(&mut volume, &mut out);
        volume.flush_writes();
        assert_eq!(
            accepted_writes(&control),
            Vec::from_iter((0..uploads).map(|upload| (start(&storage, &sets, 2 * upload), UNIT))),
            "{uploads} uploads: one command each, in their order, the third behind one terminal"
        );
        drain_broad(&mut volume, &control);
        for upload in 0..uploads {
            holds_its_bytes(&storage, &volume, &control, &sets, 2 * upload);
        }
    }
}

#[test]
fn runs_ahead_of_the_payload_s_end_go_out_before_the_runs_placed_behind_the_wrap() {
    let storage = broad_storage(48);
    let arena = arena_with(4, 24);
    let (mut volume, control) = broad(&storage, &arena);
    let payload = volume.descriptor.geometry.payload_units();
    let mut sets: Sets<'_> = (0..4)
        .map(|_| write_set(&storage, &mut volume, 1))
        .collect();
    let mut fillers = Vec::new();
    loop {
        let filler = write_set(&storage, &mut volume, 12);
        let end = filler.0.locator().start_unit() + 12;
        fillers.push(filler);
        if end + 24 > payload {
            break;
        }
    }
    sets.extend((0..8).map(|_| write_set(&storage, &mut volume, 1)));
    let high = 4..12;
    assert!(
        sets[4].0.locator().start_unit() > payload / 2 + 64,
        "premise: the later sets lie in the upper half of {payload} units"
    );
    control.clear_capture();
    for index in [high.start, high.start + 2] {
        assert_eq!(offer_set(&mut volume, &arena, &sets, index), Ok(()));
        volume.flush_writes();
    }
    assert_eq!(accepted_writes(&control).len(), HOLD, "premise");
    for index in [2, 0, high.start + 6, high.start + 4] {
        assert_eq!(offer_set(&mut volume, &arena, &sets, index), Ok(()));
        volume.flush_writes();
    }
    let place = |index: usize| (start(&storage, &sets, index), UNIT);
    drain_broad(&mut volume, &control);
    assert_eq!(
        accepted_writes(&control)[HOLD..],
        [high.start + 4, high.start + 6, 0, 2].map(place),
        "the order runs over the payload's end and on at its start"
    );
}

fn mixed(state: &mut u64) -> usize {
    *state = state.wrapping_add(0x9E37_79B9_7F4A_7C15);
    let mut word = (*state ^ (*state >> 30)).wrapping_mul(0xBF58_476D_1CE4_E5B9);
    word = (word ^ (word >> 27)).wrapping_mul(0x94D0_49BB_1331_11EB);
    (word ^ (word >> 31)) as usize
}

/// Returns how often the hold moved to one write, to two and to four while runs waited.
fn arrivals(seed: u64, limit: Option<u64>) -> [usize; 3] {
    const UPLOADS: usize = 32;
    let mut state = seed;
    let storage = broad_storage(96);
    let arena = arena_with(4, 48);
    let (mut volume, control) = broad(&storage, &arena);
    volume.bound_open_writes(39);
    volume.pace = Pace::at(limit);
    let (mut now, mut changes) = (0, [0; 3]);
    let mut sets: Sets<'_> = Vec::new();
    let mut waiting: Vec<(usize, u32)> = Vec::new();
    let mut out = Vec::with_capacity(16);
    let mut written = Vec::new();
    control.clear_capture();
    for step in 0..600 {
        match mixed(&mut state) % 8 {
            0 | 1 if waiting.len() < UPLOADS && sets.len() < 48 => {
                let units = [1, 1, 2, 3, 4, 7][mixed(&mut state) % 6];
                sets.push(write_set(&storage, &mut volume, units));
                waiting.push((sets.len() - 1, 0));
            }
            0..=4 if !waiting.is_empty() => {
                let at = mixed(&mut state) % waiting.len();
                let (index, offset) = waiting[at];
                let units = sets[index].0.locator().len_units();
                let mut buffer = arena
                    .acquire(PoolKind::ReceiveWrite)
                    .expect("a free buffer");
                let len = ((units - offset) * UNIT).min(BUFFER);
                buffer.bytes_mut()[..len as usize].fill(striped_set(index));
                match volume.write_at(sets[index].1, buffer, offset) {
                    Ok(()) if offset + len / UNIT == units => {
                        waiting.swap_remove(at);
                    }
                    Ok(()) => waiting[at].1 = offset + len / UNIT,
                    Err((_, refusal)) => assert!(
                        matches!(refusal, Refusal::TableFull { .. }) && volume.write_room() == 0,
                        "seed {seed}, step {step}: {refusal:?}"
                    ),
                }
            }
            5 => control.tick(1),
            _ => {
                let allowance = mixed(&mut state) % 9;
                now += limit.map_or(0, |_| mixed(&mut state) as u64 % 120_000);
                let hold = volume.pace.hold();
                // Larger uploads and another kind's writes pass the two edges that these pages do not.
                match mixed(&mut state) % 8 {
                    0 => (0..64).for_each(|_| volume.pace.took_segment(65_536)),
                    1 => volume.pace.sent(600_000_000),
                    _ => {}
                }
                volume.begin_write_turn(allowance as u32, now);
                let before = states(&volume);
                if !before.is_empty() && volume.pace.hold() != hold {
                    let to = [HOLD_NEAR_FULL, HOLD_WRITES, HOLD_EASY];
                    let to = to.iter().position(|&hold| hold == volume.pace.hold());
                    changes[to.expect("one of the three holds")] += 1;
                }
                let hold = volume.pace.hold();
                poll(&mut volume, &mut out);
                volume.flush_writes();
                let sent = accepted_writes(&control);
                control.clear_capture();
                let sealed = |start: u64| {
                    (before.iter()).any(|&(state, at, _)| state == RunState::Sealed && at == start)
                };
                let left = states(&volume);
                for &(at, _) in sent.iter().filter(|&&(at, _)| !sealed(at)) {
                    assert!(
                        (left.iter()).all(|&(state, open, _)| state != RunState::Open || at < open),
                        "seed {seed}, step {step}: the command at {at} passed a lower open run: {left:?}"
                    );
                }
                assert!(
                    sent.len() <= allowance,
                    "seed {seed}, step {step}: the turn's allowance"
                );
                let at_device = volume.write_held - volume.waiting_runs();
                assert!(
                    left.is_empty() || at_device >= hold || sent.len() == allowance,
                    "seed {seed}, step {step}: {left:?} wait behind {at_device} writes at a hold of {hold}"
                );
                written.extend(sent);
            }
        }
        held_matches_census(&volume, "a random step");
    }
    for (index, mut offset) in waiting {
        let units = sets[index].0.locator().len_units();
        while offset < units {
            let mut buffer = arena
                .acquire(PoolKind::ReceiveWrite)
                .expect("a free buffer");
            let len = ((units - offset) * UNIT).min(BUFFER);
            buffer.bytes_mut()[..len as usize].fill(striped_set(index));
            if volume.write_at(sets[index].1, buffer, offset).is_ok() {
                offset += len / UNIT;
            }
            volume.begin_write_turn(8, now);
            control.tick(1);
            poll(&mut volume, &mut out);
        }
    }
    for _ in 0..256 {
        volume.begin_write_turn(8, now);
        control.tick(1);
        poll(&mut volume, &mut out);
        volume.flush_writes();
    }
    written.extend(accepted_writes(&control));
    assert_eq!(
        (
            volume.open_runs.len(),
            volume.write_held,
            control.outstanding()
        ),
        (0, 0, 0),
        "seed {seed}: every upload ends"
    );
    assert!(
        written.iter().all(|&(_, len)| len <= JOIN),
        "seed {seed}: no command above the join"
    );
    written.sort_unstable();
    let mut end = start(&storage, &sets, 0);
    for (at, len) in written {
        assert_eq!(at, end, "seed {seed}: each byte is written once");
        end = at + u64::from(len);
    }
    let last = sets.len() - 1;
    let units = u64::from(sets[last].0.locator().len_units());
    assert_eq!(
        end,
        start(&storage, &sets, last) + units * u64::from(UNIT),
        "seed {seed}"
    );
    for index in 0..sets.len() {
        holds_its_bytes(&storage, &volume, &control, &sets, index);
    }
    changes
}

#[test]
fn over_random_arrivals_each_byte_is_written_once_in_the_order_of_places_and_every_upload_ends() {
    for seed in 0..64 {
        assert_eq!(arrivals(seed, None), [0; 3], "seed {seed}: one hold");
    }
}

#[test]
fn over_random_arrivals_a_hold_that_the_rate_moves_both_ways_passes_no_run_over_and_every_upload_ends()
 {
    let mut changes = [0; 3];
    for seed in 0..64 {
        let seen = arrivals(seed, Some(1_000_000_000));
        changes = std::array::from_fn(|to| changes[to] + seen[to]);
    }
    assert!(
        changes.iter().all(|&count| count > 64),
        "premise: the hold rises and falls while runs wait: {changes:?}"
    );
}

#[test]
fn a_run_behind_two_writes_waits_for_the_end_of_both_where_the_hold_falls_to_one() {
    let storage = broad_storage(16);
    let arena = arena_with(4, 16);
    let (mut volume, control) = broad(&storage, &arena);
    let sets = adjacent(&storage, &mut volume, &[1; CASE + 2]);
    volume.pace = Pace::at(Some(1));
    volume.begin_write_turn(8, 0);
    occupy(&mut volume, &arena, &control, &sets);
    assert_eq!(offer_set(&mut volume, &arena, &sets, CASE), Ok(()));
    volume.flush_writes();
    let mut out = Vec::with_capacity(8);
    for ended in 0..HOLD {
        volume.begin_write_turn(8, Pace::WINDOW_US + ended as u64);
        assert_eq!(volume.pace.hold(), HOLD_NEAR_FULL);
        assert_eq!(
            volume.turn_write_room(),
            8,
            "{ended} of the two ended: the turn owes the run no command"
        );
        volume.flush_writes();
        assert_eq!(
            (accepted_writes(&control).len(), states(&volume).len()),
            (HOLD, 1),
            "{ended} of the two ended"
        );
        control.tick(1);
        poll(&mut volume, &mut out);
    }
    volume.flush_writes();
    assert_eq!(
        accepted_writes(&control)[HOLD..],
        [(start(&storage, &sets, CASE), UNIT)],
        "the end of the second write sends the run"
    );
    drain_broad(&mut volume, &control);
    holds_its_bytes(&storage, &volume, &control, &sets, CASE);
}

#[test]
fn a_run_behind_one_write_leaves_beside_it_in_the_turn_that_raises_the_hold_to_two() {
    let storage = broad_storage(16);
    let arena = arena_with(4, 16);
    let (mut volume, control) = broad(&storage, &arena);
    let sets = adjacent(&storage, &mut volume, &[1; 6]);
    control.clear_capture();
    volume.pace = Pace::at(Some(1));
    volume.begin_write_turn(8, 0);
    assert_eq!(offer_set(&mut volume, &arena, &sets, 0), Ok(()));
    volume.flush_writes();
    volume.begin_write_turn(8, Pace::WINDOW_US);
    assert_eq!(volume.pace.hold(), HOLD_NEAR_FULL, "premise");
    assert_eq!(offer_set(&mut volume, &arena, &sets, 2), Ok(()));
    volume.flush_writes();
    assert_eq!(
        (accepted_writes(&control).len(), volume.turn_write_room()),
        (1, 8),
        "the run waits for the one write"
    );
    volume.begin_write_turn(8, 2 * Pace::WINDOW_US);
    assert_eq!(volume.pace.hold(), HOLD_WRITES, "a window with no write");
    assert_eq!(volume.turn_write_room(), 7, "the turn owes the run one");
    volume.flush_writes();
    assert_eq!(control.outstanding(), 2, "the first write still stands");
    assert_eq!(
        accepted_writes(&control),
        [0, 2].map(|index| (start(&storage, &sets, index), UNIT))
    );
    drain_broad(&mut volume, &control);
    for index in [0, 2] {
        holds_its_bytes(&storage, &volume, &control, &sets, index);
    }
}

#[test]
fn a_volume_that_no_owner_turn_drives_keeps_the_hold_of_two_at_any_rate() {
    let storage = broad_storage(16);
    let arena = arena_with(4, 16);
    let (mut volume, control) = broad(&storage, &arena);
    let sets = adjacent(&storage, &mut volume, &[1; 14]);
    volume.pace = Pace::at(Some(1));
    let mut out = Vec::with_capacity(8);
    for round in 0..2 {
        control.clear_capture();
        for at in 0..3 {
            assert_eq!(
                offer_set(&mut volume, &arena, &sets, 6 * round + 2 * at),
                Ok(())
            );
            volume.flush_writes();
        }
        assert_eq!(
            (accepted_writes(&control).len(), states(&volume).len()),
            (HOLD, 1),
            "round {round}"
        );
        for _ in 0..3 {
            control.tick(1);
            poll(&mut volume, &mut out);
        }
        volume.flush_writes();
        drain_broad(&mut volume, &control);
    }
}

#[test]
fn a_payload_write_counts_in_the_rate_once_at_its_acceptance_as_a_run_and_as_its_own_command() {
    const UNITS: [u32; 3] = [1, 1, 4];
    let bytes: u64 = UNITS.iter().map(|&units| u64::from(units * UNIT)).sum();
    for (counted, hold) in [(bytes, HOLD_NEAR_FULL), (bytes + 1, HOLD_WRITES)] {
        let storage = storage_changed(1, |volume| {
            volume.write_join = 2 * UNIT;
            volume.slot_count = 16;
        })
        .expect("valid");
        let arena = arena_with(4, 16);
        let (mut volume, control) = broad(&storage, &arena);
        let sets = adjacent(&storage, &mut volume, &UNITS);
        control.clear_capture();
        volume.pace = Pace::at(Some(4 * counted));
        volume.begin_write_turn(8, 0);
        assert_eq!(offer_set(&mut volume, &arena, &sets, 0), Ok(()));
        assert_eq!(offer_set(&mut volume, &arena, &sets, 1), Ok(()));
        control.refuse_next(super::super::volume_tests::queue_full());
        volume.flush_writes();
        assert_eq!(accepted_writes(&control), [], "premise: the queue is full");
        volume.flush_writes();
        assert_eq!(offer_set(&mut volume, &arena, &sets, 2), Ok(()));
        let first = start(&storage, &sets, 0);
        assert_eq!(
            accepted_writes(&control),
            [
                (first, 2 * UNIT),
                (first + 2 * u64::from(UNIT), UNITS[2] * UNIT)
            ],
            "premise: one run of two uploads and one command above the join"
        );
        volume.begin_write_turn(8, Pace::WINDOW_US);
        assert_eq!(volume.pace.hold(), hold, "{counted} bytes a window");
        drain_broad(&mut volume, &control);
    }
}

/// The two uploads that a run carries and the one above the join's bytes are three segments, and three filled parts stand beside them. Six parts of 65,536 bytes in a window are 1,572,864 bytes a second. That is one byte more than the easy edge of a limit of 1,072,407, and one less than that of 1,072,408.
#[test]
fn each_segment_counts_at_the_easy_edge_once_as_it_comes_in_a_run_and_as_its_own_command() {
    for (limit, hold) in [(1_072_407, HOLD_WRITES), (1_072_408, HOLD_EASY)] {
        let storage = storage_changed(1, |volume| {
            volume.write_join = 2 * UNIT;
            volume.slot_count = 16;
        })
        .expect("valid");
        let arena = arena_with(4, 16);
        let (mut volume, control) = broad(&storage, &arena);
        let sets = adjacent(&storage, &mut volume, &[1, 1, 4]);
        control.clear_capture();
        volume.pace = Pace::at(Some(limit));
        volume.begin_write_turn(8, 0);
        (0..3).for_each(|_| volume.pace.took_segment(65_536));
        assert_eq!(offer_set(&mut volume, &arena, &sets, 0), Ok(()));
        assert_eq!(offer_set(&mut volume, &arena, &sets, 1), Ok(()));
        control.refuse_next(super::super::volume_tests::queue_full());
        volume.flush_writes();
        volume.flush_writes();
        assert_eq!(offer_set(&mut volume, &arena, &sets, 2), Ok(()));
        assert_eq!(
            accepted_writes(&control).len(),
            2,
            "premise: one run of two uploads and one command above the join"
        );
        volume.begin_write_turn(8, Pace::WINDOW_US);
        assert_eq!(volume.pace.hold(), hold, "an edge of {limit}");
        drain_broad(&mut volume, &control);
    }
}

/// A segment counts where a run takes it, so the close of a window counts one that still waits. Each page lacks 57,344 bytes of half its part and a filled part has 65,536 above it, so eight pages and seven filled parts are even.
#[test]
fn uploads_behind_a_window_of_pages_wait_behind_two_writes_and_behind_a_window_of_filled_parts_behind_four()
 {
    const PAGES: usize = 8;
    for (filled, hold, sent, waiting) in [(7, HOLD_WRITES, 2, 1), (8, HOLD_EASY, 4, 1)] {
        let storage = broad_storage(PAGES + 8);
        let arena = arena_with(4, 24);
        let (mut volume, control) = broad(&storage, &arena);
        let sets = adjacent(&storage, &mut volume, &[1; PAGES + 5]);
        volume.pace = Pace::at(Some(393_216_000));
        volume.begin_write_turn(u32::MAX, 0);
        (0..filled).for_each(|_| volume.pace.took_segment(65_536));
        for index in 0..PAGES {
            assert_eq!(offer_set(&mut volume, &arena, &sets, index), Ok(()));
        }
        assert_ne!(states(&volume), [], "premise: uploads still wait");
        volume.begin_write_turn(u32::MAX, Pace::WINDOW_US);
        assert_eq!(volume.pace.hold(), hold, "{filled} filled parts");
        drain_broad(&mut volume, &control);
        control.clear_capture();
        for index in PAGES..PAGES + 5 {
            assert_eq!(offer_set(&mut volume, &arena, &sets, index), Ok(()));
            volume.flush_writes();
        }
        assert_eq!(
            (accepted_writes(&control).len(), volume.open_runs.len()),
            (sent, waiting),
            "{filled} filled parts: five more, each with a flush behind it"
        );
        drain_broad(&mut volume, &control);
        for index in 0..PAGES + 5 {
            holds_its_bytes(&storage, &volume, &control, &sets, index);
        }
    }
}

/// The easy edge of 12,800 GiB is the work of one filled part and 137.4 reads in a window. The reads that the volume sent ahead of a turn count in the window that the turn finds open.
#[test]
fn the_reads_of_a_window_count_in_its_work_once_and_set_the_hold_to_two() {
    for (reads, hold) in [(137, HOLD_EASY), (138, HOLD_WRITES)] {
        let storage = broad_storage(8);
        let arena = arena_with(4, 16);
        let (mut volume, _control) = broad(&storage, &arena);
        volume.report.reads_submitted = 1_000;
        volume.pace = Pace::at(Some(393_216_000));
        let window = |volume: &mut TestVolume<'_, '_>, closed: u64| {
            volume.pace.took_segment(65_536);
            volume.begin_write_turn(8, closed * Pace::WINDOW_US);
        };
        volume.begin_write_turn(8, 0);
        window(&mut volume, 1);
        assert_eq!(
            volume.pace.hold(),
            HOLD_EASY,
            "the reads ahead of the window"
        );
        volume.report.reads_submitted += reads;
        window(&mut volume, 2);
        assert_eq!(volume.pace.hold(), hold, "{reads} reads");
        window(&mut volume, 3);
        assert_eq!(volume.pace.hold(), HOLD_EASY, "{reads} reads, once");
    }
}

/// The driver serves `MEDIA` bytes of a device that is as long or four times as long: the rate of an `st1` volume follows the volume's length, whatever part of it the owner is given.
#[test]
fn an_hdd_volume_takes_its_edge_from_the_length_of_its_device_and_an_ebs_volume_has_none() {
    use super::super::super::volume_fixture::{MEDIA, OfKind, config_for, facts_for};
    use crate::bind::DeviceKind;
    use crate::storage::device::sim::{SimConfig, media, sim_attached_on};
    let opened = |mut pace: Pace| {
        pace.begin_turn(0);
        pace
    };
    let pace = |device: u64| {
        let storage = broad_storage(8);
        let arena = arena_with(4, 8);
        let config = SimConfig {
            queue_depth: u32::from(BROAD.table_depth),
            ..config_for(7)
        };
        let facts = facts_for(device, BUFFER);
        let part = sim_attached_on(config, media(device), facts, 0);
        let (volume, _control) = broad_over(&storage, &arena, part);
        let served = volume.table.geometry().capacity();
        assert_eq!(served, MEDIA, "premise: what the driver serves");
        opened(volume.pace)
    };
    let mut ebs = pace(MEDIA);
    ebs.sent(u32::MAX);
    ebs.begin_turn(Pace::WINDOW_US);
    assert_eq!(ebs.hold(), HOLD_WRITES, "ebs");
    let _hdd = OfKind::hold(|facts| facts.kind = DeviceKind::Hdd);
    let near = |length| AttachShape::near_full_rate(DeviceKind::Hdd, length);
    let of = |length| opened(Pace::of(near, length));
    assert_ne!(
        of(MEDIA),
        of(4 * MEDIA),
        "premise: the length moves the edge"
    );
    for device in [MEDIA, 4 * MEDIA] {
        assert_eq!(pace(device), of(device), "a device of {device} bytes");
    }
}

#[test]
fn a_rate_that_reaches_the_edge_inside_a_turn_moves_the_hold_at_the_start_of_the_next_turn() {
    let storage = broad_storage(16);
    let arena = arena_with(4, 16);
    let (mut volume, control) = broad(&storage, &arena);
    let sets = adjacent(&storage, &mut volume, &[1; 8]);
    control.clear_capture();
    volume.pace = Pace::at(Some(4 * u64::from(UNIT)));
    volume.begin_write_turn(8, 0);
    volume.begin_write_turn(8, Pace::WINDOW_US - 1);
    for (sent, index) in [0, 2].into_iter().enumerate() {
        assert_eq!(offer_set(&mut volume, &arena, &sets, index), Ok(()));
        assert_eq!(volume.turn_write_room(), 7 - sent as u32, "one run is owed");
        volume.flush_writes();
        assert_eq!(
            (volume.pace.hold(), accepted_writes(&control).len()),
            (HOLD_WRITES, sent + 1),
            "the first write brought the window to the edge, and the turn keeps its hold"
        );
    }
    let mut out = Vec::with_capacity(8);
    control.tick(1);
    poll(&mut volume, &mut out);
    volume.begin_write_turn(8, Pace::WINDOW_US);
    assert_eq!(volume.pace.hold(), HOLD_NEAR_FULL);
    assert_eq!(offer_set(&mut volume, &arena, &sets, 4), Ok(()));
    assert_eq!(volume.turn_write_room(), 8, "no run is owed");
    volume.flush_writes();
    assert_eq!(
        (accepted_writes(&control).len(), control.outstanding()),
        (2, 1),
        "the run waits for the one write"
    );
    drain_broad(&mut volume, &control);
    for index in [0, 2, 4] {
        holds_its_bytes(&storage, &volume, &control, &sets, index);
    }
}

struct Counted(Rc<Cell<u32>>);

impl ServingClock for Counted {
    fn now_us(&self) -> Option<u64> {
        self.0.set(self.0.get() + 1);
        Some(0)
    }
}

#[test]
fn a_turn_reads_the_serving_clock_as_often_beside_30_held_runs_as_beside_one() {
    for runs in [1, 10, 30] {
        let storage = broad_storage(2 * (HOLD + runs) + 4);
        let arena = arena_with(4, 48);
        let (mut volume, control) = broad(&storage, &arena);
        let reads = Rc::new(Cell::new(0));
        volume.authority.clock = Box::new(Counted(Rc::clone(&reads)));
        let sets = adjacent(&storage, &mut volume, &vec![1; 2 * (HOLD + runs)]);
        occupy(&mut volume, &arena, &control, &sets);
        for run in HOLD..HOLD + runs {
            assert_eq!(offer_set(&mut volume, &arena, &sets, 2 * run), Ok(()));
        }
        let turn = |volume: &mut TestVolume<'_, '_>| {
            let mut out = Vec::with_capacity(8);
            reads.set(0);
            volume.begin_write_turn(8, 0);
            volume.poll_terminals(0, &out);
            volume.poll_storage_prepared(0, &mut out);
            volume.flush_writes();
            (
                reads.get(),
                accepted_writes(&control).len(),
                volume.open_runs.len(),
            )
        };
        assert_eq!(
            turn(&mut volume),
            (1, HOLD, runs),
            "{runs} held runs: a turn of three flushes that sends nothing reads at its deadline pass alone"
        );
        control.tick(1);
        assert_eq!(
            turn(&mut volume),
            (3, HOLD + 1, runs - 1),
            "{runs} held runs: a second deadline pass behind the terminal, and one reading ahead of the write"
        );
        held_matches_census(&volume, "the runs beside the device");
        volume.begin_write_turn(u32::MAX, 0);
        drain_broad(&mut volume, &control);
        for run in 0..HOLD + runs {
            holds_its_bytes(&storage, &volume, &control, &sets, 2 * run);
        }
    }
}
