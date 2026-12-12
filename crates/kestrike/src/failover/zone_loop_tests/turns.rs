//! WRITE-YIELD and CALL-ROTATION (`zone_loop::actuate`) over schedules in which a step fails or retries on every
//! tick: the step that waits behind it takes its write or its call within a fixed number of ticks.

use crate::failover::loss::Phase;
use crate::failover::records::{ShardRecord, VolumeId};
use crate::failover::zone_loop::actuate::{Outcome, Reason, Verdict};
use crate::failover::zone_loop::plan::Step;
use crate::storage::store::Key;

use super::actuate::{Cell, shard};
use super::config::config_of;
use super::observe::error;
use super::replace::{open_with, receipt, record_of};

fn replace_of(outcomes: &[Outcome], number: u32) -> Option<Outcome> {
    let wanted = |outcome: &&Outcome| {
        outcome.step.shard() == shard(number) && matches!(outcome.step, Step::Replace { .. })
    };
    outcomes.iter().find(wanted).copied()
}

/// Stores a released open receipt of the configured layout for the loss of `lost`'s active volume and lists that
/// volume in error.
fn lose_volume(cell: &mut Cell, lost: &ShardRecord) {
    let layout = cell.bounds.config().replacement;
    open_with(cell, lost, layout, true);
    cell.fixture.world.volume(lost.active, error());
}

fn made(cell: &Cell, number: u32) -> Option<VolumeId> {
    receipt(cell, number).and_then(|held| held.phase.volume())
}

/// Ticks at most 40 times. Recording starts at the first tick on which a `Replace` step reads `Wait(Unknown)`
/// and ends after `ticks` entries: each entry lists the shards whose `Replace` step reads `Wait(Unknown)` on its
/// tick. The second value is the number of the first entry after whose tick `done` holds.
fn failing_turns(
    cell: &mut Cell,
    ticks: usize,
    done: impl Fn(&Cell) -> bool,
) -> (Vec<Vec<u32>>, Option<usize>) {
    let mut turns: Vec<Vec<u32>> = Vec::new();
    let mut finished = None;
    for _ in 0..40 {
        let (_, outcomes) = cell.tick();
        let unknown = |number: &u32| {
            let step = replace_of(&outcomes, *number);
            step.is_some_and(|step| step.verdict == Verdict::Wait(Reason::Unknown))
        };
        let failed: Vec<u32> = (1..=cell.fixture.shards).filter(unknown).collect();
        if turns.is_empty() && failed.is_empty() {
            continue;
        }
        turns.push(failed);
        if finished.is_none() && done(cell) {
            finished = Some(turns.len());
        }
        if turns.len() == ticks {
            break;
        }
    }
    (turns, finished)
}

/// WRITE-YIELD at `writes_per_tick = 1` and `calls_per_tick = 8`, with the probe answering unknown to each write
/// of shard 1's and shard 2's replacement records. A restarted loop holds no call time, so the three `Replace`
/// steps run in plan order: the two attach records, then shard 3's create. Each failing step keeps its mark on
/// the ticks it runs with no write left, so the create takes the third tick's write, behind one failed write of
/// each, and over nine ticks the two take the writes the third shard's step leaves in turn.
#[test]
fn two_replace_steps_whose_writes_fail_on_every_tick_leave_a_third_its_write_on_the_third_tick() {
    let mut config = config_of(8);
    config.replacements_inflight_max = 3;
    let mut cell = Cell::with(6, 3, true, config.clone().validate().unwrap());
    cell.run_until(400, Cell::designated);
    let before = [cell.shard(1), cell.shard(2), cell.shard(3)];
    for record in &before[..2] {
        lose_volume(&mut cell, record);
    }
    for _ in 0..40 {
        cell.tick();
        for number in [1, 2] {
            let key = made(&cell, number).map(Key::Volume);
            let mut faults = cell.faults.borrow_mut();
            let fresh = key.filter(|key| !faults.unwritten.contains(key));
            faults.unwritten.extend(fresh);
        }
        if cell.faults.borrow().unwritten.len() == 2 {
            break;
        }
    }
    let failing = [made(&cell, 1).unwrap(), made(&cell, 2).unwrap()];
    for volume in failing {
        assert!(record_of(&cell, volume).events.is_empty());
    }
    lose_volume(&mut cell, &before[2]);
    config.writes_per_tick = 1;
    cell.bounds = config.validate().unwrap();
    cell.restart();
    let (turns, created) = failing_turns(&mut cell, 9, |cell| made(cell, 3).is_some());
    assert_eq!(created, Some(3), "{turns:?}");
    assert_eq!(turns[..3], [vec![1], vec![2], vec![]], "{turns:?}");
    let charged = |number: u32| turns.iter().filter(|turn| turn.contains(&number)).count();
    assert!(charged(1) >= 2 && charged(2) >= 2, "{turns:?}");
    assert!(charged(1).abs_diff(charged(2)) <= 1, "{turns:?}");
    for volume in failing {
        assert!(record_of(&cell, volume).events.is_empty());
    }
    cell.clean();
}

/// WRITE-YIELD at `writes_per_tick = 1` and `calls_per_tick = 1`, with the probe answering unknown to each write
/// of shard 1's and shard 2's receipts. Each failed issue write returns its step's call, so the steps behind it
/// run with a call and no write left. Each failing step keeps its mark through such a run, and shard 3's create
/// takes the third tick's write and call, behind one failed issue write of each.
#[test]
fn two_creates_that_fail_ahead_of_the_provider_leave_a_third_its_create_on_the_third_tick() {
    let mut config = config_of(8);
    config.writes_per_tick = 1;
    config.replacements_inflight_max = 3;
    let mut cell = Cell::with(6, 3, true, config.validate().unwrap().with_calls(1));
    cell.run_until(400, Cell::designated);
    for record in [cell.shard(1), cell.shard(2), cell.shard(3)] {
        lose_volume(&mut cell, &record);
    }
    let unissued = [1, 2].map(|number| Key::Replacement(shard(number)));
    cell.faults.borrow_mut().unwritten.extend(unissued);
    let (turns, created) = failing_turns(&mut cell, 9, |cell| made(cell, 3).is_some());
    assert_eq!(created, Some(3), "{turns:?}");
    assert_eq!(turns[..3], [vec![1], vec![2], vec![]], "{turns:?}");
    for number in [1, 2] {
        assert_eq!(receipt(&cell, number).unwrap().phase, Phase::Open);
    }
    cell.clean();
}
