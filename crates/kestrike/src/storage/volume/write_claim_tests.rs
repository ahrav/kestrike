use super::super::super::volume_fixture::settle;
use super::super::volume_tests::queue_full;
use super::*;

fn refused_table_full(offer: Result<(), Refusal>) -> bool {
    matches!(offer, Err(Refusal::TableFull { .. }))
}

#[test]
fn a_claim_refuses_a_run_past_the_turn_s_allowance_and_admits_a_join_and_a_run_within_it() {
    let storage = joined_storage(2 * UNIT);
    let arena = arena_with(4, 8);
    let (mut volume, control) = attach(&storage, &arena, TICK);
    let sets = adjacent(&storage, &mut volume, &[1, 1, 1, 3, 1, 1, 1, 1]);
    let unit = u64::from(UNIT);
    let first = device_byte(&storage, sets[0].0.locator()) as u64;
    volume.begin_write_turn(1);
    for index in [0, 2] {
        assert_eq!(
            segment(&mut volume, &arena, sets[index].1, index, 1),
            Ok(())
        );
    }
    volume.flush_writes();
    assert_eq!(
        (volume.open_runs.len(), volume.turn_write_room()),
        (1, 0),
        "premise: the turn's one command went to the first run and the second waits"
    );
    assert!(
        refused_table_full(segment(&mut volume, &arena, sets[3].1, 3, 3)),
        "the three-unit segment is refused behind the waiting run"
    );
    volume.begin_write_turn(2);
    assert_eq!(
        volume.turn_write_room(),
        1,
        "premise: the new turn has one command beyond the waiting run"
    );
    assert_eq!(
        segment(&mut volume, &arena, sets[4].1, 4, 1),
        Ok(()),
        "a segment opens a run with the command the turn has left"
    );
    assert_eq!(volume.turn_write_room(), 0);
    assert_eq!(
        segment(&mut volume, &arena, sets[5].1, 5, 1),
        Ok(()),
        "an adjacent segment joins the open run at a turn_write_room of zero"
    );
    assert!(
        refused_table_full(segment(&mut volume, &arena, sets[7].1, 7, 1)),
        "a segment that needs a new run is refused at a turn_write_room of zero"
    );
    assert_eq!(volume.open_runs.len(), 2);
    held_matches_census(&volume, "the claim's refusal");
    control.clear_capture();
    assert_eq!(
        segment(&mut volume, &arena, sets[3].1, 3, 3),
        Ok(()),
        "the claim's segment goes out behind the runs its flush submits"
    );
    assert_eq!(
        accepted_writes(&control),
        [
            (first + 2 * unit, UNIT),
            (first + 6 * unit, 2 * UNIT),
            (first + 3 * unit, 3 * UNIT)
        ],
        "the waiting run, the run opened within the allowance with its joined member, then the segment"
    );
    assert_eq!(volume.turn_write_room(), 0);
    assert_eq!(
        segment(&mut volume, &arena, sets[7].1, 7, 1),
        Ok(()),
        "behind the segment's submit a new run opens at a turn_write_room of zero"
    );
    held_matches_census(&volume, "the run behind the claim");
    volume.begin_write_turn(1);
    volume.flush_writes();
    settle(&mut volume, &control);
    for index in [0, 2, 3, 4, 5, 7] {
        let progress = volume.write_progress(sets[index].1).expect("live");
        assert!(progress.is_ready(), "set {index}: {progress:?}");
    }
}

#[test]
fn a_longer_segment_refused_with_a_command_of_the_allowance_left_takes_no_claim() {
    let storage = joined_storage(2 * UNIT);
    let arena = arena_with(4, 8);
    let (mut volume, control) = attach(&storage, &arena, TICK);
    let sets = adjacent(&storage, &mut volume, &[1, 3, 1, 1, 1]);
    volume.begin_write_turn(2);
    assert_eq!(segment(&mut volume, &arena, sets[0].1, 0, 1), Ok(()));
    control.refuse_next(queue_full());
    assert!(
        refused_table_full(segment(&mut volume, &arena, sets[1].1, 1, 3)),
        "premise: the run a full device queue keeps holds the three-unit segment back"
    );
    assert_eq!(
        (volume.open_runs.len(), volume.turn_write_room()),
        (1, 1),
        "premise: the turn has a command left beyond the waiting run"
    );
    for index in [2, 4] {
        assert_eq!(
            segment(&mut volume, &arena, sets[index].1, index, 1),
            Ok(()),
            "segment {index} opens a run: the refused segment took no claim"
        );
    }
    assert_eq!((volume.open_runs.len(), volume.turn_write_room()), (3, 0));
    held_matches_census(&volume, "the runs behind the refusal");
    volume.begin_write_turn(4);
    assert_eq!(segment(&mut volume, &arena, sets[1].1, 1, 3), Ok(()));
    settle(&mut volume, &control);
    for index in [0, 1, 2, 4] {
        let progress = volume.write_progress(sets[index].1).expect("live");
        assert!(progress.is_ready(), "set {index}: {progress:?}");
    }
}
