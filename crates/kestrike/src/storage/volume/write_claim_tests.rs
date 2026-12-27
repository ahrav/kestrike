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
    assert!(
        refused_table_full(segment(&mut volume, &arena, sets[6].1, 6, 1)),
        "a second segment that needs a new run is refused as well: the run beside it holds the join's two units"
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

#[test]
fn a_second_longer_segment_neither_takes_nor_ends_the_claim_and_a_refused_submit_keeps_it() {
    let storage = joined_storage(2 * UNIT);
    let arena = arena_with(4, 8);
    let (mut volume, control) = attach(&storage, &arena, TICK);
    let sets = adjacent(&storage, &mut volume, &[1, 1, 1, 3, 3, 1]);
    volume.begin_write_turn(1);
    for index in [0, 2] {
        assert_eq!(
            segment(&mut volume, &arena, sets[index].1, index, 1),
            Ok(())
        );
    }
    volume.flush_writes();
    for index in [3, 4] {
        assert!(
            refused_table_full(segment(&mut volume, &arena, sets[index].1, index, 3)),
            "premise: three-unit segment {index} is refused behind the waiting run at a turn_write_room of zero"
        );
    }
    volume.begin_write_turn(2);
    assert_eq!(
        segment(&mut volume, &arena, sets[4].1, 4, 3),
        Ok(()),
        "the second refused segment goes out behind the run its flush submits"
    );
    assert_eq!(
        (volume.open_runs.len(), volume.turn_write_room()),
        (0, 0),
        "premise: no run waits and the turn's two commands are spent"
    );
    assert!(
        refused_table_full(segment(&mut volume, &arena, sets[5].1, 5, 1)),
        "the first refused segment's set holds the claim behind the second one's submit"
    );
    control.refuse_next(queue_full());
    assert_eq!(
        segment(&mut volume, &arena, sets[3].1, 3, 3),
        Err(Refusal::Device(queue_full())),
        "premise: the device queue refuses the holder's own command"
    );
    assert!(
        refused_table_full(segment(&mut volume, &arena, sets[5].1, 5, 1)),
        "a refused submit of the holder's command keeps the claim"
    );
    assert_eq!(segment(&mut volume, &arena, sets[3].1, 3, 3), Ok(()));
    assert_eq!(
        segment(&mut volume, &arena, sets[5].1, 5, 1),
        Ok(()),
        "the holder's accepted command ends the claim"
    );
    held_matches_census(&volume, "the run behind the claim");
    volume.begin_write_turn(1);
    volume.flush_writes();
    settle(&mut volume, &control);
    for index in [0, 2, 3, 4, 5] {
        let progress = volume.write_progress(sets[index].1).expect("live");
        assert!(progress.is_ready(), "set {index}: {progress:?}");
    }
}

#[test]
fn a_refusal_that_a_flush_saves_on_the_claim_s_set_ends_the_claim() {
    let storage = joined_storage(2 * UNIT);
    let arena = arena_with(4, 8);
    let (mut volume, control) = attach(&storage, &arena, TICK);
    let sets = adjacent(&storage, &mut volume, &[1, 1, 5, 1, 1, 1, 1]);
    let holder = sets[2].1;
    volume.begin_write_turn(1);
    assert_eq!(segment(&mut volume, &arena, sets[0].1, 0, 1), Ok(()));
    volume.flush_writes();
    assert_eq!(last_unit(&mut volume, &arena, holder, 2, 4), Ok(()));
    assert!(
        refused_table_full(segment(&mut volume, &arena, holder, 2, 4)),
        "premise: the holder's four-unit header is refused behind the run of its own tail"
    );
    assert!(
        refused_table_full(segment(&mut volume, &arena, sets[4].1, 4, 1)),
        "premise: the claim refuses a segment that needs a new run"
    );
    let refusal = SubmitRefusal {
        reason: RefusalReason::InvalidRange,
        code: None,
    };
    control.refuse_next(refusal);
    volume.begin_write_turn(1);
    volume.flush_writes();
    assert_eq!(
        (volume.write_refusal(holder), volume.open_runs.len()),
        (Some(Refusal::Device(refusal)), 0),
        "premise: the flush ended the tail's run unwritten and saved its refusal on the holder's set"
    );
    assert_eq!(segment(&mut volume, &arena, sets[6].1, 6, 1), Ok(()));
    assert_eq!(
        volume.turn_write_room(),
        0,
        "premise: the run just opened holds the turn's one command"
    );
    assert_eq!(
        segment(&mut volume, &arena, sets[4].1, 4, 1),
        Ok(()),
        "the segment the claim refused opens its run at a turn_write_room of zero, the holder's set live"
    );
    assert_eq!(
        segment(&mut volume, &arena, holder, 2, 4),
        Err(Refusal::Device(refusal)),
        "the holder's header takes the saved refusal"
    );
    held_matches_census(&volume, "the runs behind the saved refusal");
    volume.begin_write_turn(2);
    volume.flush_writes();
    settle(&mut volume, &control);
    for index in [0, 4, 6] {
        let progress = volume.write_progress(sets[index].1).expect("live");
        assert!(progress.is_ready(), "set {index}: {progress:?}");
    }
}
