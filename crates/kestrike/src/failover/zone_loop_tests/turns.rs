//! WRITE-YIELD and CALL-ROTATION (`zone_loop::actuate`) over schedules in which a step fails or retries on every
//! tick: the step that waits behind it takes its write or its call within a fixed number of ticks.

use std::collections::BTreeSet;

use crate::failover::arbiter::Partition;
use crate::failover::attachments::InstanceId;
use crate::failover::loss::{Phase, Provider, Receipt, Request, SettleError};
use crate::failover::reconcile::{OperatorRelease, ReconcileError, Reconciler};
use crate::failover::records::{EventKind, Host, Layout, ShardRecord, VolumeId, VolumeRecord};
use crate::failover::retire::Target;
use crate::failover::standbys::Need;
use crate::failover::zone_loop::actuate::{Outcome, Reason, Reclaim, Verdict};
use crate::failover::zone_loop::config::{ZoneBounds, ZoneConfig};
use crate::failover::zone_loop::plan::{Step, Survey, Unit};
use crate::failover::zone_loop::replace::Replaced;
use crate::failover::zone_loop::status::{Blocker, ShardState};
use crate::net::ownership::ShardGeneration;
use crate::storage::store::Key;
use crate::storage::store::sim::Arm;

use super::actuate::{Cell, owner, plant_record, plant_volume, reconciler_client, relist, shard};
use super::config::config_of;
use super::directory::instance;
use super::observe::{S, ZONE, error, in_use, unvalued, volume};
use super::reclaim::{record_entry, record_on, release_named, spread_partitions};
use super::replace::{issued_at, open_at, open_with, peer, receipt, record_of, warning};
use super::survey::state_of;
use super::units::{empty_census, slot_host};
use super::world::{AttachFault, DetachFault, Event};

pub(super) fn replace_of(outcomes: &[Outcome], number: u32) -> Option<Outcome> {
    let wanted = |outcome: &&Outcome| {
        outcome.step.shard() == shard(number) && matches!(outcome.step, Step::Replace { .. })
    };
    outcomes.iter().find(wanted).copied()
}

/// Stores a released open receipt of the configured layout for the loss of `lost`'s active volume and lists that
/// volume in error.
pub(super) fn lose_volume(cell: &mut Cell, lost: &ShardRecord) {
    let layout = crate::failover::sim::layout();
    open_with(cell, lost, layout, true);
    cell.fixture.world.volume(lost.active, error());
}

pub(super) fn made(cell: &Cell, number: u32) -> Option<VolumeId> {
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

#[test]
fn a_tick_whose_clock_refuses_every_spend_keeps_the_marks_of_two_failing_creates() {
    let mut config = config_of(8);
    config.writes_per_tick = 1;
    config.replacements_inflight_max = 3;
    let tick_us = config.tick_us;
    let mut cell = Cell::with(6, 3, true, config.validate().unwrap().with_calls(1));
    cell.run_until(400, Cell::designated);
    for record in [cell.shard(1), cell.shard(2), cell.shard(3)] {
        lose_volume(&mut cell, &record);
    }
    let unissued = [1, 2].map(|number| Key::Replacement(shard(number)));
    cell.faults.borrow_mut().unwritten.extend(unissued);
    let (turns, created) = failing_turns(&mut cell, 2, |cell| made(cell, 3).is_some());
    assert_eq!((turns, created), (vec![vec![1], vec![2]], None));
    assert!(replace_marked(&cell, 1) && replace_marked(&cell, 2));
    cell.stall_us = Some(tick_us);
    let (_, outcomes) = cell.tick();
    cell.stall_us = Some(0);
    let late = Some(Verdict::Wait(Reason::Overrun));
    let verdicts = [1, 2, 3].map(|number| replace_of(&outcomes, number).map(|step| step.verdict));
    assert_eq!(verdicts, [late; 3]);
    assert_eq!(made(&cell, 3), None);
    assert!(replace_marked(&cell, 1) && replace_marked(&cell, 2));
    cell.tick();
    assert!(
        made(&cell, 3).is_some(),
        "shard 3 takes the next usable write"
    );
    for number in [1, 2] {
        assert_eq!(receipt(&cell, number).unwrap().phase, Phase::Open);
    }
    cell.clean();
}

fn ending(step: &Step) -> bool {
    matches!(step, Step::End { .. })
}

/// WRITE-YIELD for a shard's `Replace` step at `writes_per_tick = 2` and `calls_per_tick = 1`. Shard 1 holds a
/// created replacement with its attach event, and its plan ends a lost host's attach of the lost volume. A
/// failing read of that volume's record makes the end wait `Store` on each tick it runs, so shard 1 yields from
/// its end on. Shards 2 and 3 hold issued tokens whose settling reads end `Ambiguous` and are due on each tick.
/// The replacement's attach request goes out on the first tick its listing reads, ahead of both tokens, each
/// token keeps its reads in turn, and the replacement is named spare while the end still fails.
#[test]
fn a_shard_whose_end_fails_on_every_tick_keeps_its_replacement_s_attach_request_in_the_rotation() {
    let mut config = config_of(8);
    config.writes_per_tick = 2;
    config.create_settle_us = config.tick_us;
    config.replacements_inflight_max = 3;
    let mut cell = Cell::with(8, 3, true, config.validate().unwrap().with_calls(1));
    spread_partitions(&mut cell);
    cell.run_until(400, Cell::designated);
    let before = [cell.shard(1), cell.shard(2), cell.shard(3)];
    let named = |host: &Host| {
        let names = |record: &ShardRecord| record.owner == *host || record.standby == Some(*host);
        before.iter().any(names)
    };
    let third = (1..=8)
        .map(crate::failover::sim::host)
        .find(|host| !named(host));
    let third = third.unwrap();
    lose_volume(&mut cell, &before[0]);
    cell.run_until(40, |cell| {
        made(cell, 1).is_some_and(|made| !record_of(cell, made).events.is_empty())
    });
    let replacement = made(&cell, 1).unwrap();
    cell.fixture.world.faults.attachments = true;
    let held = crate::failover::sim::layout();
    let wide = Layout {
        units: held.units + 1,
        ..held
    };
    cell.fixture.world.provider.volume_units = Some(held.units + 2);
    cell.fixture.world.provider.refuses = Some(SettleError::Ambiguous);
    for record in &before[1..] {
        issued_at(&mut cell, record, wide, true);
        cell.fixture.world.volume(record.active, error());
    }
    record_entry(&cell, third);
    cell.lose(third.get());
    let requests = |cell: &Cell| {
        let calls = cell.attach_calls();
        calls
            .iter()
            .filter(|(volume, _)| *volume == replacement)
            .count()
    };
    let failing = |cell: &mut Cell| {
        let survey = cell.survey();
        let ends = survey.plan().steps.iter().any(ending);
        cell.faults.borrow_mut().unread = ends.then_some(Key::Volume(before[0].active));
        let outcomes = cell.actuate(&survey);
        cell.faults.borrow_mut().unread = None;
        cell.after_actuate();
        outcomes
    };
    let failed = |outcomes: &[Outcome]| {
        let end = outcomes.iter().find(|outcome| ending(&outcome.step));
        end.map(|end| end.verdict) == Some(Verdict::Wait(Reason::Store))
    };
    let mut ended = false;
    for _ in 0..60 {
        ended = failed(&failing(&mut cell));
        if ended {
            break;
        }
    }
    assert!(
        ended,
        "the end of the lost host's attach is planned and fails"
    );
    assert_eq!(requests(&cell), 0);
    cell.fixture.world.faults.attachments = false;
    let mut reads = [0_usize; 3];
    let (mut sent, mut failures) = (None, 0);
    for tick in 1..=12 {
        let outcomes = failing(&mut cell);
        failures += usize::from(failed(&outcomes));
        for number in [2, 3] {
            let settled = replace_of(&outcomes, number).and_then(|step| step.replaced);
            reads[number as usize - 1] +=
                usize::from(matches!(settled, Some(Replaced::Settled(_))));
        }
        if sent.is_none() && requests(&cell) > 0 {
            sent = Some(tick);
        }
    }
    assert_eq!(sent, Some(1), "{reads:?}");
    assert!(reads[1] >= 3 && reads[2] >= 3, "{reads:?}");
    assert!(failures >= 1, "{failures}");
    let spare = cell.shard(1).spare.map(|(spare, _)| spare);
    assert_eq!(spare, Some(replacement));
    assert!(!record_of(&cell, before[0].active).ended(third));
}

/// A `Replace` step's verdict stops no step of its shard. At `writes_per_tick = 1`, shard 1's receipt is past
/// `create_attempts_max`, so its `Replace` step raises `Attempts` on every tick, and its plan ends a lost host's
/// attach. The end fails once and yields; shard 2's create fails on every tick and takes the next tick's write;
/// the end takes the third tick's write, behind shard 1's alarm, and ends the attach.
#[test]
fn a_replace_step_that_alarms_on_every_tick_stops_no_yielding_step_of_its_shard() {
    let mut config = config_of(8);
    config.writes_per_tick = 1;
    config.replacements_inflight_max = 2;
    let mut cell = Cell::with(8, 2, true, config.validate().unwrap());
    spread_partitions(&mut cell);
    cell.run_until(400, Cell::designated);
    let before = [cell.shard(1), cell.shard(2)];
    let named = |host: &Host| {
        let names = |record: &ShardRecord| record.owner == *host || record.standby == Some(*host);
        before.iter().any(names)
    };
    let third = (1..=8)
        .map(crate::failover::sim::host)
        .find(|host| !named(host));
    let third = third.unwrap();
    let layout = crate::failover::sim::layout();
    let limit = cell.bounds.config().create_attempts_max;
    open_at(&mut cell, &before[0], (layout, limit + 1), true);
    cell.fixture.world.volume(before[0].active, error());
    lose_volume(&mut cell, &before[1]);
    (cell.faults.borrow_mut().unwritten).push(Key::Replacement(shard(2)));
    record_entry(&cell, third);
    cell.lose(third.get());
    let alarm = Some(Verdict::Alarm(Reason::Attempts));
    let mut verdicts = Vec::new();
    for _ in 0..60 {
        let survey = cell.survey();
        let ends = survey.plan().steps.iter().any(ending);
        let fails = ends && verdicts.is_empty();
        cell.faults.borrow_mut().unread = fails.then_some(Key::Volume(before[0].active));
        let outcomes = cell.actuate(&survey);
        cell.faults.borrow_mut().unread = None;
        cell.after_actuate();
        let end = outcomes.iter().find(|outcome| ending(&outcome.step));
        if let Some(end) = end {
            assert_eq!(replace_of(&outcomes, 1).map(|step| step.verdict), alarm);
            verdicts.push(end.verdict);
        }
        if verdicts.len() == 3 {
            break;
        }
    }
    let store = Verdict::Wait(Reason::Store);
    let budget = Verdict::Wait(Reason::Budget);
    assert_eq!(verdicts, [store, budget, Verdict::Advance]);
    assert!(cell.volume(1).ended(third));
}

/// CALL-ROTATION across a shard's absence from the directory, at `calls_per_tick = 1`. The loop sent attach
/// requests for the created replacements of shards 1 and 2; the directory then omits both shards for longer than
/// `attach_stuck_us`, here the longer of the two times `forget` keeps a request for, and lists them again. Once
/// both steps
/// reach their attachment listing, shard 3 gains an issued token the loop made no call for. The token's settling
/// read takes the next tick's call, and the two replacements send their requests on the two ticks after it, in
/// the order of the loop's last call for each.
#[test]
fn a_token_the_loop_never_called_for_reads_ahead_of_two_relisted_replacements_it_called_for() {
    let mut config = config_of(8);
    config.attach_settle_us = config.tick_us;
    config.create_settle_us = config.tick_us;
    config.replacements_inflight_max = 3;
    let mut cell = Cell::with(6, 3, true, config.validate().unwrap().with_calls(1));
    cell.run_until(400, Cell::designated);
    let before = [cell.shard(1), cell.shard(2), cell.shard(3)];
    let unknown = AttachFault::Unknown { attached: false };
    cell.fixture.world.faults.attach.extend([unknown; 64]);
    for record in &before[..2] {
        lose_volume(&mut cell, record);
    }
    let requests = |cell: &Cell, number: u32| {
        let made = made(cell, number);
        let calls = cell.attach_calls();
        calls
            .iter()
            .filter(|(volume, _)| Some(*volume) == made)
            .count()
    };
    cell.run_until(60, |cell| requests(cell, 1) > 0 && requests(cell, 2) > 0);
    let listed = cell.fixture.listing.clone().unwrap().shards;
    relist(&mut cell, |shards| {
        shards.retain(|entry| entry.shard == shard(3))
    });
    let delisted_us = cell.bounds.config().attach_stuck_us;
    for _ in 0..=delisted_us / (10 * S) {
        cell.tick();
    }
    let sent = [requests(&cell, 1), requests(&cell, 2)];
    relist(&mut cell, |shards| *shards = listed);
    cell.fixture.world.faults.attachments = true;
    let unlisted = |outcomes: &[Outcome], number: u32| {
        let step = replace_of(outcomes, number);
        step.map(|step| step.verdict) == Some(Verdict::Wait(Reason::Unlisted))
    };
    let mut waiting = false;
    for _ in 0..20 {
        let (_, outcomes) = cell.tick();
        waiting = unlisted(&outcomes, 1) && unlisted(&outcomes, 2);
        if waiting {
            break;
        }
    }
    assert!(
        waiting,
        "both relisted replacements reach their attachment listing"
    );
    assert_eq!([requests(&cell, 1), requests(&cell, 2)], sent);
    let held = crate::failover::sim::layout();
    let wide = Layout {
        units: held.units + 1,
        ..held
    };
    cell.fixture.world.provider.volume_units = Some(held.units + 2);
    issued_at(&mut cell, &before[2], wide, true);
    cell.fixture.world.faults.attachments = false;
    let mut calls = Vec::new();
    for _ in 0..3 {
        let (_, outcomes) = cell.tick();
        let called = |number: &u32| {
            let replaced = replace_of(&outcomes, *number).and_then(|step| step.replaced);
            matches!(
                replaced,
                Some(Replaced::Requested(_) | Replaced::Settled(_))
            )
        };
        let turn: Vec<u32> = (1..=3).filter(called).collect();
        calls.push(turn);
    }
    assert_eq!(calls, [vec![3], vec![1], vec![2]]);
    assert_eq!(cell.fixture.world.provider.reads, 1);
    assert_eq!(
        [requests(&cell, 1), requests(&cell, 2)],
        [sent[0] + 1, sent[1] + 1]
    );
}

/// A zone at `enroll_inflight_max = 1` and `calls_per_tick = 2`, the lowest budget validation admits, in which two
/// attach steps request on one tick: shard 1's named standby, past `attach_stuck_us` with no unit, and shard 2's
/// start, which holds the one unit. Every attach request is accepted without landing. Returns the cell, shard
/// 3's record and the standby.
pub(super) fn two_attaches_requesting() -> (Cell, ShardRecord, Host) {
    let (cell, before, standby) = two_attaches_in(3, |_| {});
    (cell, before[2], standby)
}

pub(super) fn two_attaches_in(
    shards: u32,
    change: impl FnOnce(&mut ZoneConfig),
) -> (Cell, Vec<ShardRecord>, Host) {
    let mut config = config_of(8);
    config.attach_settle_us = config.tick_us;
    config.attach_stuck_us = 12 * config.tick_us;
    config.enroll_inflight_max = 1;
    config.calls_per_tick = 2;
    change(&mut config);
    let mut cell = Cell::with(8, shards, true, config.validate().unwrap());
    cell.run_until(400, Cell::designated);
    let before = (1..=shards).map(|number| cell.shard(number)).collect();
    let standby = cell.shard(1).standby.unwrap();
    let requests = |host: Host| move |step: &Step| matches!(step, Step::Attach { host: at, .. } if *at == host);
    release_named(&mut cell, 1, standby);
    cell.planned(requests(standby));
    let other = cell.shard(2).standby.unwrap();
    release_named(&mut cell, 2, other);
    empty_census(&cell);
    cell.run_until(5, |cell| slot_host(cell, 1).is_some());
    assert_eq!(slot_host(&cell, 1), Some(standby));
    (cell.fixture.world.faults.attach).extend([AttachFault::Unlanded; 256]);
    let mut both = false;
    for _ in 0..40 {
        let (survey, outcomes) = cell.tick();
        let planned = survey.plan().steps.iter().filter(attaching).count();
        let requests = sent(&outcomes, 1) + sent(&outcomes, 2);
        both = (planned, survey.plan().inflight, requests) == (2, 1, 2);
        if both {
            break;
        }
    }
    assert!(both, "both attach steps request on one tick");
    (cell, before, standby)
}

fn attaching(step: &&Step) -> bool {
    matches!(step, Step::Attach { .. })
}

/// The attach requests shard `number`'s `Attach` steps sent among `outcomes`.
pub(super) fn sent(outcomes: &[Outcome], number: u32) -> usize {
    let requested = |outcome: &&Outcome| {
        outcome.step.shard() == shard(number)
            && attaching(&&outcome.step)
            && outcome.reply.is_some()
    };
    outcomes.iter().filter(requested).count()
}

/// One tick, with its outcomes and the attachment listings of shards 1 and 2's active volumes it read.
fn listed_tick(cell: &mut Cell) -> (Vec<Outcome>, [usize; 2]) {
    let from = cell.fixture.world.events().len();
    let (_, outcomes) = cell.tick();
    let events = cell.fixture.world.events();
    let listings = [1, 2].map(|number| {
        let read = super::world::Event::Attachments(super::observe::volume(number));
        events[from..]
            .iter()
            .filter(|event| **event == read)
            .count()
    });
    (outcomes, listings)
}

/// CALL-ROTATION's kept call beside the fixture's two attach steps. Shard 3's active volume reads lost. Its
/// `Replace` step waits on the budget on no tick and sends its create on the second tick, the first whose survey
/// admits the loss. Each attach step reads its attachment listing on every tick. Both send their requests on
/// the tick the replacement writes its attach record, which keeps no call, and over the ten ticks the two take
/// the call the `Replace` step leaves in turn.
#[test]
fn two_attach_requests_on_every_tick_leave_a_replacement_s_create_a_call() {
    let (mut cell, before, standby) = two_attaches_requesting();
    lose_volume(&mut cell, &before);
    let (mut created, mut recorded, mut waits) = (None, None, 0);
    let mut turns = [0_usize; 2];
    for tick in 1..=10 {
        let (outcomes, listings) = listed_tick(&mut cell);
        assert_eq!(
            listings,
            [1, 1],
            "tick {tick}: each attach step lists its volume"
        );
        for number in [1, 2] {
            turns[number as usize - 1] += sent(&outcomes, number);
        }
        let step = replace_of(&outcomes, 3);
        let verdict = step.map(|step| step.verdict);
        waits += usize::from(verdict == Some(Verdict::Wait(Reason::Budget)));
        if step.and_then(|step| step.replaced) == Some(Replaced::Recorded) {
            recorded = Some(sent(&outcomes, 1) + sent(&outcomes, 2));
        }
        let made = step.and_then(|step| step.replaced) == Some(Replaced::Created(Ok(())));
        if created.is_none() && made {
            created = Some(tick);
        }
    }
    assert_eq!((created, waits), (Some(2), 0), "{turns:?}");
    assert_eq!(
        recorded,
        Some(2),
        "both attach steps request beside the attach record"
    );
    assert!(turns[0] >= 4 && turns[1] >= 4, "{turns:?}");
    assert!(cell.volume(1).enrolled(standby).is_none());
}

#[test]
fn two_attach_requests_on_every_tick_leave_a_confirming_settling_read_its_call() {
    let (mut cell, before, _) = two_attaches_requesting();
    let layout = crate::failover::sim::layout();
    cell.fixture.world.volume(before.active, error());
    cell.fixture.world.provider.volume_units = Some(layout.units + 1);
    assert!(cell.fixture.world.provider.admits(&layout).is_err());
    settles_beside_two_attach_requests(cell, &before, layout);
}

/// The provider admits every layout, and `Layout::check_created` alone refuses the issued one, of five delta blocks.
/// The volume reads in use, so no loss admits the receipt's create.
#[test]
fn two_attach_requests_on_every_tick_leave_a_settling_read_of_an_admitted_short_layout_its_call() {
    let (mut cell, before, _) = two_attaches_requesting();
    let held = crate::failover::sim::layout();
    let floor = crate::failover::records::prefix_floor(held.slots.into(), held.entries.into());
    let short = Layout {
        units: floor.unwrap() + 5,
        ..held
    };
    cell.fixture.world.volume(before.active, in_use());
    assert_eq!(cell.fixture.world.provider.admits(&short), Ok(()));
    assert!(short.check_created().is_err());
    let served = cell.shard(3);
    let cell = settles_beside_two_attach_requests(cell, &before, short);
    assert_eq!(cell.fixture.world.provider.calls, 0, "no create");
    let now = cell.shard(3);
    assert_eq!(
        (now.active, now.generation),
        (served.active, served.generation)
    );
}

fn settles_beside_two_attach_requests(
    mut cell: Cell,
    before: &ShardRecord,
    layout: Layout,
) -> Cell {
    let issued = issued_at(&mut cell, before, layout, true);
    let settle_ticks = cell.bounds.config().create_settle_us / cell.bounds.config().tick_us;
    let (mut reads, mut waits) = (Vec::new(), 0);
    let mut turns = [0_usize; 2];
    for tick in 1..=settle_ticks + 6 {
        let (outcomes, listings) = listed_tick(&mut cell);
        for number in [1, 2] {
            turns[number as usize - 1] += sent(&outcomes, number);
        }
        let step = replace_of(&outcomes, 3);
        let verdict = step.map(|step| step.verdict);
        waits += usize::from(verdict == Some(Verdict::Wait(Reason::Budget)));
        if let Some(Replaced::Settled(answer)) = step.and_then(|step| step.replaced) {
            reads.push((tick, answer));
            let budget = Verdict::Wait(Reason::Budget);
            let held = |outcome: &&Outcome| attaching(&&outcome.step) && outcome.verdict == budget;
            let competed = (
                listings,
                sent(&outcomes, 1) + sent(&outcomes, 2),
                outcomes.iter().filter(held).count(),
            );
            assert_eq!(competed, ([1, 1], 1, 1), "tick {tick}");
        }
    }
    assert_eq!(waits, 0, "{reads:?} {turns:?}");
    let ticks: Vec<u64> = reads.iter().map(|(tick, _)| *tick).collect();
    assert_eq!(ticks.len(), 2, "{reads:?}");
    assert!(
        reads.iter().all(|(_, answer)| *answer == Ok(None)),
        "{reads:?}"
    );
    assert!(ticks[1] - ticks[0] <= settle_ticks + 1, "{reads:?}");
    assert_eq!(cell.fixture.world.provider.reads, 2);
    let reopened = Receipt {
        attempt: 2,
        phase: Phase::Open,
        ..issued
    };
    assert_eq!(receipt(&cell, 3), Some(reopened));
    assert!(turns[0] >= 4 && turns[1] >= 4, "{turns:?}");
    cell
}

#[test]
fn a_replace_step_the_clock_refused_behind_the_attach_steps_takes_the_next_tick_s_first_call() {
    let (mut cell, before, _) = two_attaches_requesting();
    lose_volume(&mut cell, &before);
    cell.call_us = cell.bounds.config().tick_us / 3 + 1;
    let (mut created, mut refused) = (None, Vec::new());
    let mut requests = 0;
    for tick in 1..=10 {
        let (_, outcomes) = cell.tick();
        requests += sent(&outcomes, 1) + sent(&outcomes, 2);
        let step = replace_of(&outcomes, 3);
        if step.map(|step| step.verdict) == Some(Verdict::Wait(Reason::Overrun)) {
            refused.push(tick);
        }
        let made = step.and_then(|step| step.replaced) == Some(Replaced::Created(Ok(())));
        if created.is_none() && made {
            created = Some(tick);
        }
    }
    assert_eq!(created, Some(refused[0] + 1), "{refused:?}");
    let alternates = refused.windows(2).all(|pair| pair[1] - pair[0] >= 2);
    assert!(alternates, "{refused:?}");
    assert!(requests >= 5, "{requests}");
}

/// A ranked `Replace` step that cannot send a call keeps none. Shard 3 holds a released open receipt while its
/// active volume reads in use, so its step waits `Unconfirmed` on every tick, and both attach steps of the
/// fixture send their requests on each of six ticks.
#[test]
fn an_open_receipt_over_a_volume_that_reads_in_use_keeps_no_call_from_the_attach_steps() {
    let (mut cell, before, _) = two_attaches_requesting();
    let layout = crate::failover::sim::layout();
    open_with(&mut cell, &before, layout, true);
    for tick in 1..=6 {
        let (_, outcomes) = cell.tick();
        let verdict = replace_of(&outcomes, 3).map(|step| step.verdict);
        assert_eq!(
            verdict,
            Some(Verdict::Wait(Reason::Unconfirmed)),
            "tick {tick}"
        );
        assert_eq!(
            [sent(&outcomes, 1), sent(&outcomes, 2)],
            [1, 1],
            "tick {tick}"
        );
    }
    assert_eq!(cell.fixture.world.provider.calls, 0);
}

/// An issued receipt whose layout the provider admits keeps no call on a survey that does not admit the loss.
/// Shard 3 holds a released issued receipt of the configured layout while its active volume reads in use, so
/// its step waits `Unconfirmed` with no provider call on every tick, and both attach steps of the fixture send
/// their requests on each of six ticks.
#[test]
fn an_issued_receipt_of_an_admitted_layout_over_a_volume_that_reads_in_use_keeps_no_call() {
    let (mut cell, before, _) = two_attaches_requesting();
    let layout = crate::failover::sim::layout();
    issued_at(&mut cell, &before, layout, true);
    for tick in 1..=6 {
        let (_, outcomes) = cell.tick();
        let verdict = replace_of(&outcomes, 3).map(|step| step.verdict);
        assert_eq!(
            verdict,
            Some(Verdict::Wait(Reason::Unconfirmed)),
            "tick {tick}"
        );
        assert_eq!(
            [sent(&outcomes, 1), sent(&outcomes, 2)],
            [1, 1],
            "tick {tick}"
        );
    }
    assert_eq!(cell.fixture.world.provider.calls, 0);
    assert_eq!(cell.fixture.world.provider.reads, 0);
}

/// When `complete_loss` admits the loss, the issued receipt reserves one call for `Replace` to repeat the create.
#[test]
fn two_attach_requests_on_every_tick_leave_an_issued_receipt_s_repeated_create_a_call() {
    let (mut cell, before, _) = two_attaches_requesting();
    let layout = crate::failover::sim::layout();
    issued_at(&mut cell, &before, layout, true);
    cell.fixture.world.volume(before.active, error());
    let (mut created, mut waits) = (None, 0);
    for _ in 0..10 {
        let (_, outcomes) = cell.tick();
        let step = replace_of(&outcomes, 3);
        let verdict = step.map(|step| step.verdict);
        waits += usize::from(verdict == Some(Verdict::Wait(Reason::Budget)));
        let made = step.and_then(|step| step.replaced) == Some(Replaced::Created(Ok(())));
        if created.is_none() && made {
            created = Some(sent(&outcomes, 1) + sent(&outcomes, 2));
        }
    }
    assert_eq!((created, waits), (Some(1), 0));
    assert_eq!(cell.fixture.world.provider.calls, 1);
}

pub(super) fn recorded_third(cell: &mut Cell) -> VolumeId {
    for _ in 0..40 {
        let (_, outcomes) = cell.tick();
        let step = replace_of(&outcomes, 3);
        if step.and_then(|step| step.replaced) == Some(Replaced::Recorded) {
            return made(cell, 3).unwrap();
        }
    }
    panic!("no attach record of shard 3's replacement within 40 ticks");
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum Short {
    Spare,
    Used,
    Attacher,
    Rejected,
    Ahead,
    Foreign,
}

/// CALL-ROTATION keeps a call only for a `Replace` step with a call to send. In each [`Short`] state, shard 3's
/// step returns one verdict and sends zero calls on every tick, and both attach steps of the fixture send their
/// requests on each of six ticks.
#[test]
fn a_replace_step_the_survey_reads_short_of_a_call_keeps_none_from_the_attach_steps() {
    let conflict = Verdict::Alarm(Reason::Step(ReconcileError::Conflict));
    let cases = [
        (Short::Spare, Verdict::Alarm(Reason::Spare)),
        (Short::Used, conflict),
        (Short::Attacher, Verdict::Alarm(Reason::Attacher)),
        (Short::Rejected, Verdict::Wait(Reason::Unknown)),
        (Short::Ahead, conflict),
        (
            Short::Foreign,
            Verdict::Alarm(Reason::Step(ReconcileError::ForeignVolume)),
        ),
    ];
    for (short, wanted) in cases {
        let (mut cell, before, _) = two_attaches_requesting();
        cell.fixture.world.volume(before.active, error());
        let layout = crate::failover::sim::layout();
        let mut client = reconciler_client(cell.store());
        if short == Short::Ahead {
            let generation = ShardGeneration::new(before.generation.get() + 2).unwrap();
            let ahead = Receipt {
                request: Request {
                    namespace: before.namespace,
                    shard: shard(3),
                    generation,
                },
                layout,
                attempt: 1,
                phase: Phase::Issued,
                held: false,
                released: true,
                fence: None,
                cause: crate::failover::loss::Cause::Loss,
                judged: None,
            };
            client.create(Key::Replacement(shard(3)), ahead).unwrap();
        } else {
            open_with(&mut cell, &before, layout, true);
            if short == Short::Attacher {
                cell.drain(before.owner);
            }
            let replacement = recorded_third(&mut cell);
            let read = client.read::<VolumeRecord>(Key::Volume(replacement));
            let read = read.unwrap();
            let event = read.value().events[0];
            match short {
                Short::Spare => {
                    let spare = VolumeId::new("vol-0f").unwrap();
                    let mut reconciler = Reconciler::new(reconciler_client(cell.store()));
                    reconciler
                        .provision(
                            shard(3),
                            spare,
                            layout,
                            crate::failover::records::Reach::Shared,
                        )
                        .unwrap();
                    let attached = reconciler.record_attach(spare, event.host, event.era);
                    let target = Target::of(&cell.shard(3));
                    let named = reconciler.add_spare(shard(3), target, &attached.unwrap());
                    named.unwrap();
                    cell.fixture.world.volume(spare, in_use());
                }
                Short::Used => {
                    let mut used = read.value().clone();
                    used.push(EventKind::Detach, event.host, event.era).unwrap();
                    client.replace(&read, used).unwrap();
                }
                Short::Attacher => {
                    assert_ne!(event.host, before.owner);
                    cell.drain(event.host);
                }
                Short::Rejected => {
                    let foreign = InstanceId::new("i-0000beef").unwrap();
                    cell.fixture.world.attach(replacement, foreign);
                    (cell.faults.borrow_mut().unwritten).push(Key::Volume(replacement));
                    cell.tick();
                    assert!(cell.zone.rejected.contains_key(&replacement));
                }
                Short::Foreign => {
                    plant_record(&cell, replacement, |held| held.shard = Some(shard(1)));
                    let attacher = instance(event.host.get());
                    cell.fixture.world.attach(replacement, attacher);
                }
                Short::Ahead => {}
            }
        }
        let calls = cell.fixture.world.provider.calls;
        let requests = cell.attach_calls().len();
        for tick in 1..=6 {
            let (_, outcomes) = cell.tick();
            let verdict = replace_of(&outcomes, 3).map(|step| step.verdict);
            assert_eq!(verdict, Some(wanted), "{short:?}, tick {tick}");
            assert_eq!(
                [sent(&outcomes, 1), sent(&outcomes, 2)],
                [1, 1],
                "{short:?}, tick {tick}"
            );
        }
        assert_eq!(cell.fixture.world.provider.calls, calls, "{short:?}");
        assert_eq!(cell.attach_calls().len(), requests + 12, "{short:?}");
    }
}

/// WRITE-YIELD's mark ends with the write it marked. Shard 1's attach record write returns unknown on each tick
/// and then commits with its reply lost, so its `Replace` step holds a mark while its next effect is an attach
/// request. From there the tick has one write, which shard 4's fresh need takes with a census write that returns
/// unknown, and one call, which shard 2's replacement requests its attach with on every tick. The survey that
/// reads shard 1's attach event ends the mark, and shard 1's request takes the first such tick's call, ahead of
/// shard 2, which called later.
#[test]
fn a_replace_step_whose_marked_write_committed_takes_its_call_in_the_rotation() {
    let mut config = config_of(8);
    config.attach_settle_us = config.tick_us;
    config.writes_per_tick = 2;
    config.replacements_inflight_max = 2;
    let mut cell = Cell::with(
        12,
        4,
        true,
        config.clone().validate().unwrap().with_calls(2),
    );
    cell.run_until(400, Cell::designated);
    let before = [cell.shard(1), cell.shard(2)];
    let fresh = cell.shard(4);
    let unknown = AttachFault::Unknown { attached: false };
    cell.fixture.world.faults.attach.extend([unknown; 256]);
    for record in &before {
        lose_volume(&mut cell, record);
    }
    let requests = |cell: &Cell, number: u32| {
        let made = made(cell, number);
        let calls = cell.attach_calls();
        calls
            .iter()
            .filter(|(volume, _)| Some(*volume) == made)
            .count()
    };
    for _ in 0..60 {
        cell.tick();
        let key = made(&cell, 1).map(Key::Volume);
        let mut faults = cell.faults.borrow_mut();
        let fresh = key.filter(|key| !faults.unwritten.contains(key));
        faults.unwritten.extend(fresh);
        drop(faults);
        if requests(&cell, 2) > 0 && key.is_some() {
            break;
        }
    }
    let first = made(&cell, 1).expect("shard 1's created volume");
    assert!(record_of(&cell, first).events.is_empty());
    assert!(requests(&cell, 2) > 0);
    cell.lose(fresh.owner.get());
    cell.lose(fresh.standby.unwrap().get());
    (cell.faults.borrow_mut().unwritten).push(Key::Standbys(ZONE));
    let reserve_fails = |outcomes: &[Outcome]| {
        let reserve = |outcome: &&Outcome| {
            outcome.step.shard() == shard(4) && matches!(outcome.step, Step::Reserve { .. })
        };
        let verdict = outcomes.iter().find(reserve).map(|step| step.verdict);
        verdict == Some(Verdict::Wait(Reason::Unknown))
    };
    let marked = |cell: &Cell| {
        let mut tried = cell.zone.tried.iter();
        tried.any(|(step, ..)| step.shard() == shard(1) && matches!(step, Step::Replace { .. }))
    };
    let mut contended = false;
    for _ in 0..60 {
        let (_, outcomes) = cell.tick();
        contended = reserve_fails(&outcomes) && marked(&cell);
        if contended {
            break;
        }
    }
    assert!(
        contended,
        "the fresh need's write fails beside shard 1's marked step"
    );
    cell.faults
        .borrow_mut()
        .unwritten
        .retain(|key| *key != Key::Volume(first));
    let store = cell.store().clone();
    let lost_reply = move || store.schedule(Arm::Timeout { commit: true });
    *cell.hook.borrow_mut() = Some((Key::Volume(first), Box::new(lost_reply)));
    let (_, outcomes) = cell.tick();
    let verdict = replace_of(&outcomes, 1).map(|step| step.verdict);
    assert_eq!(verdict, Some(Verdict::Wait(Reason::Unknown)));
    assert_eq!(record_of(&cell, first).events.len(), 1);
    assert!(marked(&cell));
    assert_eq!(requests(&cell, 1), 0);
    config.writes_per_tick = 1;
    let bounds = config.validate().unwrap().with_calls(1);
    cell.zone.bounds = bounds.clone();
    cell.bounds = bounds;
    let others = requests(&cell, 2);
    let mut sent = None;
    for tick in 1..=6 {
        let (_, outcomes) = cell.tick();
        assert!(reserve_fails(&outcomes), "tick {tick}: {outcomes:?}");
        if sent.is_none() && requests(&cell, 1) > 0 {
            sent = Some(tick);
        }
    }
    assert_eq!(sent, Some(1));
    assert_eq!(requests(&cell, 1) + requests(&cell, 2) - others, 6);
}

/// WRITE-YIELD's mark ends with a hold the operator released. Shard 1's replacement, started alone, holds its
/// attach event under an unreleased receipt, and shard 2's holds its attach event under a released one. Each
/// sent an attach request while its shard's active volume read lost and waits while that volume reads in use
/// again. Both active volumes then read in error from one survey on. On the tick that confirms both losses,
/// shard 1's step spends a write on the correlated hold and waits `Held` with a mark, and shard 2's step sends
/// its attach request. The operator releases the hold ahead of the next survey, which so reads the receipt
/// unheld, as the marked call's survey read it, and released. From there the tick has one write, which shard
/// 4's fresh need takes with a census write that returns unknown, and one call. The release ends the mark, and
/// shard 1's request, whose last call is the older, takes the next tick's call; over six ticks the two
/// replacements take the call in turn.
#[test]
fn a_hold_released_between_two_surveys_leaves_the_replace_step_its_call_in_the_rotation() {
    let mut config = config_of(8);
    config.attach_settle_us = config.tick_us;
    config.writes_per_tick = 2;
    config.replacements_inflight_max = 2;
    let mut cell = Cell::with(
        12,
        4,
        true,
        config.clone().validate().unwrap().with_calls(2),
    );
    cell.run_until(400, Cell::designated);
    let before = [cell.shard(1), cell.shard(2)];
    let fresh = cell.shard(4);
    let unknown = AttachFault::Unknown { attached: false };
    cell.fixture.world.faults.attach.extend([unknown; 256]);
    let requests = |cell: &Cell, number: u32| {
        let made = made(cell, number);
        let calls = cell.attach_calls();
        calls
            .iter()
            .filter(|(volume, _)| Some(*volume) == made)
            .count()
    };
    let layout = crate::failover::sim::layout();
    open_with(&mut cell, &before[0], layout, false);
    cell.fixture.world.volume(before[0].active, error());
    cell.run_until(60, |cell| requests(cell, 1) > 0);
    cell.fixture.world.volume(before[0].active, in_use());
    cell.tick();
    lose_volume(&mut cell, &before[1]);
    cell.run_until(60, |cell| requests(cell, 2) > 0);
    for record in &before {
        cell.fixture.world.volume(record.active, unvalued());
    }
    cell.lose(fresh.owner.get());
    cell.lose(fresh.standby.unwrap().get());
    (cell.faults.borrow_mut().unwritten).push(Key::Standbys(ZONE));
    let reserve_fails = |outcomes: &[Outcome]| {
        let reserve = |outcome: &&Outcome| {
            outcome.step.shard() == shard(4) && matches!(outcome.step, Step::Reserve { .. })
        };
        let verdict = outcomes.iter().find(reserve).map(|step| step.verdict);
        verdict == Some(Verdict::Wait(Reason::Unknown))
    };
    let unconfirmed = |outcomes: &[Outcome]| {
        let waits = Some(Verdict::Wait(Reason::Unconfirmed));
        [1, 2].map(|number| replace_of(outcomes, number).map(|step| step.verdict)) == [waits; 2]
    };
    let mut contended = false;
    for _ in 0..60 {
        let (_, outcomes) = cell.tick();
        contended = reserve_fails(&outcomes) && unconfirmed(&outcomes);
        if contended {
            break;
        }
    }
    assert!(
        contended,
        "the fresh need's write fails beside two waiting replacements"
    );
    let unlatched = receipt(&cell, 1).unwrap();
    assert_eq!((unlatched.held, unlatched.released), (false, false));
    let sent = [requests(&cell, 1), requests(&cell, 2)];
    for record in &before {
        cell.fixture.world.volume(record.active, error());
    }
    let marked = |cell: &Cell| {
        let mut tried = cell.zone.tried.iter();
        tried.any(|(step, ..)| step.shard() == shard(1) && matches!(step, Step::Replace { .. }))
    };
    let mut latched = None;
    for _ in 0..6 {
        let (_, outcomes) = cell.tick();
        let first = replace_of(&outcomes, 1).unwrap();
        if first.replaced == Some(Replaced::Latched) {
            latched = Some((first.verdict, reserve_fails(&outcomes), marked(&cell)));
            break;
        }
        assert!(unconfirmed(&outcomes), "{outcomes:?}");
    }
    let held = Verdict::Wait(Reason::Held);
    assert_eq!(latched, Some((held, true, true)));
    assert_eq!(
        [requests(&cell, 1), requests(&cell, 2)],
        [sent[0], sent[1] + 1]
    );
    let latched = receipt(&cell, 1).unwrap();
    assert!(latched.held);
    let released = peer(&cell).release_hold(&OperatorRelease::diagnosed(), latched.request);
    let released = released.unwrap().into_value();
    assert_eq!(
        released,
        Receipt {
            released: true,
            ..unlatched
        }
    );
    config.writes_per_tick = 1;
    let bounds = config.validate().unwrap().with_calls(1);
    cell.zone.bounds = bounds.clone();
    cell.bounds = bounds;
    let mut turns = Vec::new();
    for tick in 1..=6 {
        let earlier = [requests(&cell, 1), requests(&cell, 2)];
        let (_, outcomes) = cell.tick();
        assert!(reserve_fails(&outcomes), "tick {tick}: {outcomes:?}");
        turns.push([1, 2].map(|number| requests(&cell, number) - earlier[number as usize - 1]));
    }
    assert_eq!(turns, [[1, 0], [0, 1]].repeat(3));
}

/// CALL-ROTATION among detaches whose instances stay listed, at one call a tick and a detach settle time of one
/// tick, so each of three shards' detaches is due again on every tick. Each detach keeps its request time through
/// its settle time, and the three take the call in turn for nine ticks.
#[test]
fn three_detaches_that_stay_listed_take_the_tick_s_one_call_in_turn() {
    let mut config = config_of(8);
    config.detach_settle_us = config.tick_us;
    let bounds = config.validate_under_settle_floor(0).unwrap();
    let mut cell = Cell::with(12, 3, true, bounds.with_calls(1));
    spread_partitions(&mut cell);
    let owners = [1, 2, 3].map(|number| cell.shard(number).owner);
    for owner in owners {
        cell.drain(owner);
    }
    cell.run_until(400, Cell::designated);
    let standbys = [1, 2, 3].map(|number| cell.shard(number).standby.unwrap());
    assert!(standbys[0] != standbys[1] && standbys[1] != standbys[2] && standbys[0] != standbys[2]);
    assert!(standbys.iter().all(|standby| !owners.contains(standby)));
    cell.drops = false;
    for standby in standbys {
        cell.lose(standby.get());
    }
    cell.run_until(100, |cell| {
        (1..=3).all(|number| cell.volume(number).ended(standbys[number as usize - 1]))
    });
    (cell.fixture.world.faults.detach).extend([DetachFault::Lingers; 64]);
    cell.drops = true;
    let held = cell.fixture.listing.as_mut().unwrap();
    (held.version, held.zone_hold) = (held.version + 1, true);
    for number in 1..=3 {
        drop_pairs(&cell, number);
    }
    let mut turns: Vec<Vec<u32>> = Vec::new();
    for _ in 0..60 {
        let from = cell.fixture.world.events().len();
        cell.tick();
        let events = cell.fixture.world.events();
        let requested = |number: &u32| {
            let of = super::observe::volume(*number);
            let detach = |event: &Event| matches!(event, Event::Detach(volume, _) if *volume == of);
            events[from..].iter().any(detach)
        };
        let sent: Vec<u32> = (1..=3).filter(requested).collect();
        if !turns.is_empty() || !sent.is_empty() {
            turns.push(sent);
        }
        if turns.len() == 9 {
            break;
        }
    }
    let expected: Vec<Vec<u32>> = [1, 2, 3]
        .repeat(3)
        .into_iter()
        .map(|number| vec![number])
        .collect();
    assert_eq!(turns, expected);
}

/// The kept call withholds an attach step's request and leaves its listing read in the call. At one call a tick,
/// shard 2 holds an issued receipt, which keeps the call, and shard 1 holds an ended entry with its first clean
/// listing kept and a new standby's attach step. The ended entry's instance attaches again behind the survey.
/// The attach step reads the listing that shows it and waits `Budget` with no request, the kept listing ends,
/// the release of the same call waits `Moved`, and the entry stays ended.
#[test]
fn an_attach_step_that_waits_on_the_kept_call_still_shows_its_listing_to_the_release() {
    let (read, cell, first) = attach_and_release_in_one_call(|cell, first| {
        cell.fixture.world.attach(volume(1), instance(first.get()));
    });
    let budget = Some(Verdict::Wait(Reason::Budget));
    let moved = Some(Verdict::Wait(Reason::Moved));
    assert_eq!(read, Some((budget, moved, false, 0)));
    let latest = cell.volume(1).latest(first).map(|(_, event)| event.kind);
    assert_eq!(latest, Some(EventKind::Ended));
}

#[test]
fn an_attach_step_whose_listing_fails_leaves_the_release_of_the_same_call_unlisted() {
    let (read, cell, first) = attach_and_release_in_one_call(|cell, _| {
        let unread = Err(crate::failover::attachments::Unlisted);
        let answers = std::collections::VecDeque::from([unread]);
        cell.fixture.world.faults.answers.insert(volume(1), answers);
    });
    assert!(cell.fixture.world.faults.answers[&volume(1)].is_empty());
    let unlisted = Some(Verdict::Wait(Reason::Unlisted));
    assert_eq!(read, Some((unlisted, unlisted, false, 0)));
    let latest = cell.volume(1).latest(first).map(|(_, event)| event.kind);
    assert_eq!(latest, Some(EventKind::Ended));
}

type Read = (Option<Verdict>, Option<Verdict>, bool, usize);

fn attach_and_release_in_one_call(behind: impl Fn(&mut Cell, Host)) -> (Option<Read>, Cell, Host) {
    let bounds = config_of(8).validate().unwrap().with_calls(1);
    let mut cell = Cell::with(10, 2, true, bounds);
    cell.fixture.waiting = true;
    cell.run_until(400, Cell::designated);
    let first = cell.shard(1).standby.unwrap();
    cell.lose(first.get());
    cell.run_until(300, |cell| !cell.zone.clean.is_empty());
    let second = cell.shard(1).standby.unwrap();
    assert_ne!(second, first);
    cell.lose(second.get());
    let held = crate::failover::sim::layout();
    let wide = Layout {
        units: held.units + 1,
        ..held
    };
    cell.fixture.world.provider.volume_units = Some(held.units + 2);
    cell.fixture.world.provider.refuses = Some(SettleError::Ambiguous);
    let token = cell.shard(2);
    issued_at(&mut cell, &token, wide, true);
    let (seq, _) = cell.volume(1).latest(first).unwrap();
    let attaches = |step: &Step| matches!(step, Step::Attach { shard: of, .. } if *of == shard(1));
    let releases = |step: &Step| matches!(step, Step::ReleaseAttach { host, .. } if *host == first);
    let mut read = None;
    for _ in 0..120 {
        let survey = cell.survey();
        let steps = &survey.plan().steps;
        let fresh = steps.iter().any(attaches) && steps.iter().any(releases);
        let requests = cell.attach_calls().len();
        if fresh {
            assert!(cell.zone.clean.contains_key(&(shard(1), volume(1), seq)));
            behind(&mut cell, first);
        }
        let outcomes = cell.actuate(&survey);
        if fresh {
            let verdict = |wanted: &dyn Fn(&Step) -> bool| {
                let found = outcomes.iter().find(|outcome| wanted(&outcome.step));
                found.map(|outcome| outcome.verdict)
            };
            let kept = cell.zone.clean.contains_key(&(shard(1), volume(1), seq));
            let sent = cell.attach_calls().len() - requests;
            read = Some((verdict(&attaches), verdict(&releases), kept, sent));
            break;
        }
        cell.after_actuate();
    }
    (read, cell, first)
}

/// The shards among 1 to 5 whose active volume a detach request named, and the count of attach requests, among
/// the world's events from `from` on.
pub(super) fn calls_since(cell: &Cell, from: usize) -> (Vec<u32>, usize) {
    let events = cell.fixture.world.events();
    let detached = |event: &Event| match event {
        Event::Detach(of, _) => (1..=5).find(|number| volume(*number) == *of),
        _ => None,
    };
    let detaches = events[from..].iter().filter_map(detached).collect();
    let attach = |event: &&Event| matches!(event, Event::Attach(..));
    (detaches, events[from..].iter().filter(attach).count())
}

/// A zone at `calls` calls a tick, one enrollment unit, and a detach settle time and an attach wait of one tick,
/// in which five shards' detaches stay listed: each shard's first standby was lost and replaced, its entry is
/// ended with its pair dropped, and every detach request is accepted while the listing keeps the instance. Each
/// of the five detaches was requested once and is due again on every tick. The five owners, hosts 2 to 6, share
/// a partition, so no shard's standby is another shard's owner.
fn five_detaches_listed(calls: u32) -> Cell {
    let mut config = config_of(8);
    config.detach_settle_us = config.tick_us;
    config.attach_settle_us = config.tick_us;
    config.enroll_inflight_max = 1;
    config.calls_per_tick = 2;
    let bounds = config.validate_under_settle_floor(0).unwrap();
    five_detaches_listed_under(bounds.with_calls(calls))
}

/// The zone of [`five_detaches_listed`] under `bounds`: each of the five detaches was requested once.
fn five_detaches_listed_under(bounds: ZoneBounds) -> Cell {
    let mut cell = Cell::with(28, 5, true, bounds);
    cell.fixture.waiting = true;
    let mut placed = cell.fixture.listing.clone().unwrap();
    for entry in &mut placed.hosts {
        let owner = (2..=6).contains(&entry.host.get());
        entry.placement.partition = Partition(if owner { 99 } else { entry.host.get() as u32 });
    }
    cell.fixture.listing = Some(placed);
    cell.run_until(600, Cell::designated);
    let standbys = [1, 2, 3, 4, 5].map(|number| cell.shard(number).standby.unwrap());
    cell.drops = false;
    for standby in standbys {
        cell.lose(standby.get());
    }
    cell.run_until(300, |cell| {
        (1..=5).all(|number| {
            let lost = standbys[number as usize - 1];
            let named = cell.shard(number).standby;
            cell.volume(number).ended(lost) && named.is_some_and(|named| !standbys.contains(&named))
        })
    });
    (cell.fixture.world.faults.detach).extend([DetachFault::Lingers; 256]);
    cell.drops = true;
    let from = cell.fixture.world.events().len();
    cell.run_until(20, |cell| {
        let (detaches, attaches) = calls_since(cell, from);
        assert_eq!(attaches, 0);
        (1..=5).all(|number| detaches.contains(&number))
    });
    cell
}

/// CALL-ROTATION's bound for a standby need's attach beside the fixture's five detaches. Shard 1's second standby
/// is lost, and every attach request for its successor is accepted without landing, so the attach is due again
/// on every tick. The attach was never requested and goes out on the first tick that plans it, ahead of the five
/// detaches requested before. Each retry goes out `⌈(5 + 1) / calls⌉` ticks after the request before it, behind
/// one call of each detach, and every tick spends each of its calls.
fn attach_beside_five_listed_detaches(calls: u32) {
    let mut cell = five_detaches_listed(calls);
    let lost = cell.shard(1).standby.unwrap();
    cell.drops = false;
    cell.lose(lost.get());
    (cell.fixture.world.faults.attach).extend([AttachFault::Unlanded; 256]);
    let bound = 6usize.div_ceil(calls as usize);
    let mut turns: Vec<(Vec<u32>, usize)> = Vec::new();
    for _ in 0..80 {
        let from = cell.fixture.world.events().len();
        let (survey, _) = cell.tick();
        let planned = survey.plan().steps.iter().filter(attaching).count();
        if !turns.is_empty() || planned > 0 {
            assert_eq!(planned, 1);
            turns.push(calls_since(&cell, from));
        }
        if turns.len() == 2 * bound + 1 {
            break;
        }
    }
    let spent: Vec<usize> = (turns.iter())
        .map(|(detaches, attaches)| detaches.len() + attaches)
        .collect();
    assert_eq!(spent, vec![calls as usize; 2 * bound + 1], "{turns:?}");
    let sent = |(at, turn): (usize, &(Vec<u32>, usize))| (turn.1 > 0).then_some(at + 1);
    let sends: Vec<usize> = turns.iter().enumerate().filter_map(sent).collect();
    assert_eq!(sends, [1, 1 + bound, 1 + 2 * bound], "{turns:?}");
    for retry in turns[1..].chunks(bound) {
        let mut detaches: Vec<u32> = (retry.iter())
            .flat_map(|(detaches, _)| detaches.clone())
            .collect();
        detaches.sort_unstable();
        assert_eq!(detaches, [1, 2, 3, 4, 5], "{turns:?}");
    }
}

#[test]
fn five_detaches_that_stay_listed_leave_a_standby_need_s_attach_its_turn_at_two_calls_a_tick() {
    attach_beside_five_listed_detaches(2);
}

#[test]
fn five_detaches_that_stay_listed_leave_a_standby_need_s_attach_its_turn_at_one_call_a_tick() {
    attach_beside_five_listed_detaches(1);
}

/// Shard 5 holds an issued receipt whose layout the provider refuses, so its ranked `Replace` step keeps one of
/// each tick's two calls.
fn five_detaches_beside_a_kept_call() -> Cell {
    let mut cell = five_detaches_listed(2);
    let held = crate::failover::sim::layout();
    let wide = Layout {
        units: held.units + 1,
        ..held
    };
    cell.fixture.world.provider.volume_units = Some(held.units + 2);
    cell.fixture.world.provider.refuses = Some(SettleError::Ambiguous);
    let token = cell.shard(5);
    issued_at(&mut cell, &token, wide, true);
    cell
}

/// A ranked `Replace` step reserves one of the tick's two calls, leaving one for `Detach` requests.
/// Shard 5 holds an issued receipt whose layout the provider refuses, so its `Replace` step keeps a call.
/// Each tick sends one detach request; the four remaining `Detach` steps wait `Budget`.
/// Each five-tick round sends one detach request per shard.
#[test]
fn a_replacement_s_kept_call_leaves_five_listed_detaches_one_request_a_tick() {
    let mut cell = five_detaches_beside_a_kept_call();
    let reads = cell.fixture.world.provider.reads;
    let mut turns: Vec<Vec<u32>> = Vec::new();
    for tick in 1..=10 {
        let from = cell.fixture.world.events().len();
        let (_, outcomes) = cell.tick();
        let (detaches, attaches) = calls_since(&cell, from);
        assert_eq!(attaches, 0, "tick {tick}");
        let waits = |outcome: &&Outcome| {
            let detach = matches!(outcome.step, Step::Detach { .. });
            detach && outcome.verdict == Verdict::Wait(Reason::Budget)
        };
        let waiting = outcomes.iter().filter(waits).count();
        assert_eq!(waiting, 4, "tick {tick}: {outcomes:?}");
        let replace = replace_of(&outcomes, 5).map(|step| step.verdict);
        assert!(replace.is_some(), "tick {tick}: {outcomes:?}");
        assert_ne!(replace, Some(Verdict::Wait(Reason::Budget)), "tick {tick}");
        turns.push(detaches);
    }
    assert!(turns.iter().all(|sent| sent.len() == 1), "{turns:?}");
    for round in turns.windows(5) {
        let mut sent: Vec<u32> = round.iter().flatten().copied().collect();
        sent.sort_unstable();
        assert_eq!(sent, [1, 2, 3, 4, 5], "{turns:?}");
    }
    assert!(cell.fixture.world.provider.reads > reads);
}

fn shard_writes_since(cell: &Cell, from: usize) -> Vec<u32> {
    let written = |event: &Event| match event {
        Event::Write(Key::Shard(of)) => (1..=5).find(|number| shard(*number) == *of),
        _ => None,
    };
    let events = cell.fixture.world.events();
    events[from..].iter().filter_map(written).collect()
}

/// The `Detach` step checks the shared calls ahead of its shard record's write-back. A restarted loop holds an
/// empty set of confirmed entries, so each `Detach` step owes that write-back ahead of its first request. Each
/// tick sends at most one detach request and writes a shard record only on that shard's first request after the
/// restart.
#[test]
fn a_detach_that_waits_on_the_kept_call_keeps_its_write_back_for_the_tick_of_its_request() {
    let mut cell = five_detaches_beside_a_kept_call();
    cell.restart();
    let mut confirmed: Vec<u32> = Vec::new();
    for tick in 1..=10 {
        let from = cell.fixture.world.events().len();
        cell.tick();
        let (detaches, _) = calls_since(&cell, from);
        assert!(detaches.len() <= 1, "tick {tick}: {detaches:?}");
        let first: Vec<u32> = (detaches.iter().copied())
            .filter(|number| !confirmed.contains(number))
            .collect();
        assert_eq!(shard_writes_since(&cell, from), first, "tick {tick}");
        for &number in &first {
            let events = &cell.fixture.world.events()[from..];
            let write = events
                .iter()
                .position(|event| *event == Event::Write(Key::Shard(shard(number))));
            let request = events
                .iter()
                .position(|event| matches!(event, Event::Detach(of, _) if *of == volume(number)));
            assert!(write < request, "tick {tick}: {events:?}");
        }
        confirmed.extend(first);
    }
    confirmed.sort_unstable();
    assert_eq!(confirmed, [1, 2, 3, 4, 5]);
}

/// CALL-ROTATION's place for a detach never requested, at one call a tick. Shard 2's first standby was lost and
/// replaced, and its ended entry's pair drops on the tick shard 1 records the attach of a successor to its own
/// lost standby. The next survey plans shard 1's attach, a standby need's that was never requested, ahead of
/// shard 2's detach in plan order. The detach takes the call, the attach waits `Budget`, and the attach goes out
/// on the next tick.
#[test]
fn a_detach_never_requested_takes_the_tick_s_one_call_ahead_of_a_standby_need_s_first_attach() {
    let bounds = config_of(8).validate().unwrap().with_calls(1);
    let mut cell = Cell::with(12, 2, true, bounds);
    cell.fixture.waiting = true;
    spread_partitions(&mut cell);
    cell.run_until(400, Cell::designated);
    let left = cell.shard(2).standby.unwrap();
    cell.drops = false;
    cell.lose(left.get());
    cell.run_until(200, |cell| {
        let named = cell.shard(2).standby;
        cell.volume(2).ended(left) && named.is_some_and(|named| named != left)
    });
    let lost = cell.shard(1).standby.unwrap();
    assert_ne!(lost, left);
    cell.lose(lost.get());
    let attaches = |step: &Step| matches!(step, Step::Attach { shard: of, .. } if *of == shard(1));
    let records =
        |step: &Step| matches!(step, Step::RecordAttach { shard: of, .. } if *of == shard(1));
    let mut planned = None;
    for _ in 0..60 {
        let survey = cell.survey();
        if survey.plan().steps.iter().any(attaches) {
            planned = Some(survey);
            break;
        }
        cell.drops = survey.plan().steps.iter().any(records);
        cell.actuate(&survey);
        cell.after_actuate();
        cell.drops = false;
    }
    let survey = planned.expect("a survey plans shard 1's attach");
    let detach = Step::Detach {
        shard: shard(2),
        host: left,
    };
    let calling = |step: &&Step| matches!(step, Step::Attach { .. } | Step::Detach { .. });
    let calling: Vec<&Step> = survey.plan().steps.iter().filter(calling).collect();
    assert_eq!(calling.len(), 2, "{calling:?}");
    assert!(attaches(calling[0]) && *calling[1] == detach, "{calling:?}");
    let from = cell.fixture.world.events().len();
    let outcomes = cell.actuate(&survey);
    cell.after_actuate();
    assert_eq!(calls_since(&cell, from), (vec![2], 0));
    let waited = outcomes.iter().find(|outcome| attaches(&outcome.step));
    let waited = waited.map(|outcome| outcome.verdict);
    assert_eq!(waited, Some(Verdict::Wait(Reason::Budget)));
    let from = cell.fixture.world.events().len();
    cell.tick();
    assert_eq!(calls_since(&cell, from), (Vec::new(), 1));
}

/// CALL-ROTATION's request time of a detach across a survey that reads no volume listing and so plans no detach.
/// The fixture's five detaches stay listed at one call a tick beside shard 1's attach, which is accepted without
/// landing on every request, and the zone's volume listing fails on every fourth tick. Each detach keeps its
/// place across the failed listing, so the attach goes out again behind one call of each detach, on the ninth and
/// the seventeenth tick. Once the detach requests land and the listing reads, the loop holds no request time of
/// them.
#[test]
fn a_volume_listing_that_fails_on_every_fourth_tick_leaves_each_listed_detach_its_place() {
    detaches_beside_a_failing_read(|cell, unread| cell.fixture.world.faults.volumes = unread);
}

/// A failed census read skips planning for that tick and preserves each listed detach's place in the call
/// rotation.
#[test]
fn a_census_read_that_fails_on_every_fourth_tick_leaves_each_listed_detach_its_place() {
    let census = Key::Standbys(ZONE);
    detaches_beside_a_failing_read(|cell, unread| {
        cell.faults.borrow_mut().unread = unread.then_some(census);
    });
}

fn detaches_beside_a_failing_read(fail: impl Fn(&mut Cell, bool)) {
    let mut cell = five_detaches_listed(1);
    let lost = cell.shard(1).standby.unwrap();
    cell.drops = false;
    cell.lose(lost.get());
    (cell.fixture.world.faults.attach).extend([AttachFault::Unlanded; 256]);
    let mut turns: Vec<(Vec<u32>, usize)> = Vec::new();
    for _ in 0..80 {
        let from = cell.fixture.world.events().len();
        let unread = turns.len() % 4 == 3;
        fail(&mut cell, unread);
        let (survey, _) = cell.tick();
        let planned = survey.plan().steps.iter().filter(attaching).count();
        if !turns.is_empty() || planned > 0 {
            assert_eq!(planned, usize::from(!unread));
            turns.push(calls_since(&cell, from));
        }
        if turns.len() == 17 {
            break;
        }
    }
    let sent = |(at, turn): (usize, &(Vec<u32>, usize))| (turn.1 > 0).then_some(at + 1);
    let sends: Vec<usize> = turns.iter().enumerate().filter_map(sent).collect();
    assert_eq!(sends, [1, 9, 17], "{turns:?}");
    for retry in turns[1..].chunks(8) {
        let mut detaches: Vec<u32> = (retry.iter())
            .flat_map(|(detaches, _)| detaches.clone())
            .collect();
        detaches.sort_unstable();
        assert_eq!(detaches, [1, 2, 3, 4, 5], "{turns:?}");
    }
    assert_eq!(cell.zone.detach_turns.len(), 5);
    fail(&mut cell, false);
    cell.fixture.world.faults.detach.clear();
    cell.run_until(40, |cell| cell.zone.detach_turns.is_empty());
}

/// A zone at one enrollment unit, with an attach wait of one tick and a detach settle time of `settle` ticks, in
/// which two fresh needs retry on every tick with no unit. Shards 1 and 2 each name a standby whose new attach
/// is accepted without landing on every request, so each standby's first request is `attach_stuck_us` old and
/// its slot holds no unit, and each shard's owner is lost. Shard 3's first standby was lost and replaced, and
/// its entry is ended with its pair recorded, so the plan holds no detach of it. The three owners, hosts 2 to
/// 4, share a partition, so no shard's standby is another shard's owner. The fixture is built at two calls a
/// tick, the lowest budget validation admits, and returned at `calls`.
fn two_fresh_retries_with_no_unit(settle: u64, calls: u32) -> Cell {
    let mut config = config_of(8);
    config.attach_settle_us = config.tick_us;
    config.detach_settle_us = settle * config.tick_us;
    config.attach_stuck_us = 12 * config.tick_us;
    config.enroll_inflight_max = 1;
    config.calls_per_tick = 2;
    let bounds = config.validate_under_settle_floor(0).unwrap();
    let mut cell = Cell::with(20, 3, true, bounds.clone());
    cell.fixture.waiting = true;
    let mut placed = cell.fixture.listing.clone().unwrap();
    for entry in &mut placed.hosts {
        let owner = (2..=4).contains(&entry.host.get());
        entry.placement.partition = Partition(if owner { 99 } else { entry.host.get() as u32 });
    }
    cell.fixture.listing = Some(placed);
    cell.run_until(600, Cell::designated);
    let left = cell.shard(3).standby.unwrap();
    cell.drops = false;
    cell.lose(left.get());
    cell.run_until(300, |cell| {
        let named = cell.shard(3).standby;
        let replaced =
            named.is_some_and(|named| named != left && cell.volume(3).enrolled(named).is_some());
        replaced && cell.volume(3).ended(left)
    });
    for number in [1, 2] {
        let standby = cell.shard(number).standby.unwrap();
        release_named(&mut cell, number, standby);
    }
    empty_census(&cell);
    (cell.fixture.world.faults.attach).extend([AttachFault::Unlanded; 512]);
    let overdue = |cell: &mut Cell| {
        let (survey, outcomes) = cell.tick();
        let planned = survey.plan().steps.iter().filter(attaching).count();
        let requests = sent(&outcomes, 1) + sent(&outcomes, 2);
        (planned, survey.plan().inflight, requests) == (2, 0, 2)
    };
    assert!(
        (0..80).any(|_| overdue(&mut cell)),
        "both standbys request past their bound with no unit"
    );
    for number in [1, 2] {
        cell.lose(cell.shard(number).owner.get());
    }
    let retrying = |cell: &mut Cell| {
        let (survey, outcomes) = cell.tick();
        let requests = sent(&outcomes, 1) + sent(&outcomes, 2);
        (fresh_needs(&survey), survey.plan().inflight, requests) == (2, 0, 2)
    };
    assert!(
        (0..40).any(|_| retrying(&mut cell)),
        "both fresh needs request on one tick with no unit"
    );
    let bounds = bounds.with_calls(calls);
    cell.zone.bounds = bounds.clone();
    cell.bounds = bounds;
    cell
}

/// The shards among 1 and 2 that `survey`'s plan reads as enrolling for a fresh need and gives an `Attach` step
/// with no unit.
fn fresh_needs(survey: &Survey) -> usize {
    let retries = |number: &&u32| {
        let plan = survey.plan();
        let enrolling = plan.shards.iter().any(|held| {
            let fresh = matches!(
                held.state,
                ShardState::Enrolling {
                    need: Need::Fresh,
                    ..
                }
            );
            held.shard == shard(**number) && fresh && held.unit == Unit::Absent
        });
        let attaches = |step: &Step| step.shard() == shard(**number) && attaching(&step);
        enrolling && plan.steps.iter().any(attaches)
    };
    [1, 2].iter().filter(retries).count()
}

/// One tick of the fixture's two fresh needs, which holds them to their retries with no unit: the detach
/// requests by shard, and the attach requests for the active volumes of shards 1, 2 and 3.
fn retried_tick(cell: &mut Cell) -> (Vec<u32>, [usize; 3]) {
    let from = cell.fixture.world.events().len();
    let (survey, _) = cell.tick();
    assert_eq!(fresh_needs(&survey), 2);
    let (detaches, _) = calls_since(cell, from);
    let events = cell.fixture.world.events();
    let attaches = [1, 2, 3].map(|number| {
        let attach =
            |event: &&Event| matches!(event, Event::Attach(of, _) if *of == volume(number));
        events[from..].iter().filter(attach).count()
    });
    (detaches, attaches)
}

/// CALL-ROTATION's bound for a detach that stays listed beside the fixture's two fresh needs, at a detach
/// settle time of one tick. Shard 3's ended entry loses its pair, and every detach request is accepted while the
/// listing keeps the instance, so the detach is due again on every tick, as each fresh need's retry is. The
/// detach's first request takes its place ahead of the retries. Each repeat goes out `⌈(2 + 1) / calls⌉` ticks
/// after the request before it, behind one call of each fresh need's retry, every tick spends each of its
/// calls, and each fresh need's attach goes out between two detach requests.
fn detach_beside_two_fresh_retries(calls: u32) {
    let mut cell = two_fresh_retries_with_no_unit(1, calls);
    (cell.fixture.world.faults.detach).extend([DetachFault::Lingers; 64]);
    cell.drops = true;
    let bound = 3usize.div_ceil(calls as usize);
    let mut turns: Vec<(Vec<u32>, [usize; 3])> = Vec::new();
    for _ in 0..40 {
        let turn = retried_tick(&mut cell);
        if !turns.is_empty() || !turn.0.is_empty() {
            turns.push(turn);
        }
        if turns.len() == 3 * bound + 1 {
            break;
        }
    }
    let spent: Vec<usize> = (turns.iter())
        .map(|(detaches, attaches)| detaches.len() + attaches.iter().sum::<usize>())
        .collect();
    assert_eq!(spent, vec![calls as usize; 3 * bound + 1], "{turns:?}");
    let sent = |(at, turn): (usize, &(Vec<u32>, [usize; 3]))| (turn.0 == [3]).then_some(at + 1);
    let sends: Vec<usize> = turns.iter().enumerate().filter_map(sent).collect();
    let expected = [1, 1 + bound, 1 + 2 * bound, 1 + 3 * bound];
    assert_eq!(sends, expected, "{turns:?}");
    for retry in turns[1..].chunks(bound) {
        for number in [0, 1] {
            let requests: usize = retry.iter().map(|(_, attaches)| attaches[number]).sum();
            assert!(requests >= 1, "{turns:?}");
        }
    }
}

#[test]
fn two_fresh_needs_that_retry_with_no_unit_leave_a_listed_detach_its_turn_at_two_calls_a_tick() {
    detach_beside_two_fresh_retries(2);
}

#[test]
fn two_fresh_needs_that_retry_with_no_unit_leave_a_listed_detach_its_turn_at_one_call_a_tick() {
    detach_beside_two_fresh_retries(1);
}

/// CALL-ROTATION's place for a fresh need's retry while a detach settles, at one call a tick and a detach settle
/// time of 13 ticks. Shard 3's second standby is lost beside the fixture's two fresh needs, so the plan holds the
/// attach of its successor, a standby need's that was never requested, which waits `Budget` behind the retries.
/// Then the ended entry of shard 3's first standby loses its pair, and its detach takes one tick's call with its
/// first request while the listing keeps the instance. For the twelve ticks the detach settles, the fresh needs'
/// retries take every call in turn and the standby need's attach waits. On the tick the detach is due again the
/// retries run in the third band, behind the standby need's first request and the detach, which take that
/// tick's call and the next in that order, and the retries take the calls after them.
#[test]
fn a_fresh_need_s_retry_keeps_the_call_from_a_standby_need_until_a_listed_detach_is_due_again() {
    let mut cell = two_fresh_retries_with_no_unit(13, 1);
    let second = cell.shard(3).standby.unwrap();
    cell.lose(second.get());
    let attaches = |step: &Step| matches!(step, Step::Attach { shard: of, .. } if *of == shard(3));
    let mut planned = false;
    for _ in 0..80 {
        let survey = cell.survey();
        planned = survey.plan().steps.iter().any(attaches);
        let outcomes = cell.actuate(&survey);
        cell.after_actuate();
        if planned {
            let waited = outcomes.iter().find(|outcome| attaches(&outcome.step));
            let waited = waited.map(|outcome| outcome.verdict);
            assert_eq!(waited, Some(Verdict::Wait(Reason::Budget)));
            break;
        }
    }
    assert!(planned, "a survey plans the attach of shard 3's successor");
    (cell.fixture.world.faults.detach).extend([DetachFault::Lingers; 64]);
    cell.drops = true;
    let mut turns: Vec<(Vec<u32>, [usize; 3])> = Vec::new();
    for _ in 0..40 {
        let turn = retried_tick(&mut cell);
        if !turns.is_empty() || !turn.0.is_empty() {
            turns.push(turn);
        }
        if turns.len() == 20 {
            break;
        }
    }
    let detach = (vec![3], [0, 0, 0]);
    let retry = |turn: &(Vec<u32>, [usize; 3])| {
        turn.0.is_empty() && turn.1[2] == 0 && turn.1[0] + turn.1[1] == 1
    };
    assert_eq!(turns[0], detach, "{turns:?}");
    assert!(turns[1..13].iter().all(retry), "{turns:?}");
    let first = (Vec::new(), [0, 0, 1]);
    assert_eq!(turns[13..15], [first, detach], "{turns:?}");
    assert!(turns[15..].iter().all(retry), "{turns:?}");
    for span in [&turns[1..13], &turns[15..]] {
        let each = |number: usize| span.iter().map(|turn| turn.1[number]).sum::<usize>();
        assert!(each(0).abs_diff(each(1)) <= 1, "{turns:?}");
    }
}

#[test]
fn a_standby_need_s_first_attach_goes_out_behind_its_reservation_while_e_rises_ahead_of_each_survey()
 {
    let mut cell = two_fresh_retries_with_no_unit(1, 2);
    let second = cell.shard(3).standby.unwrap();
    cell.lose(second.get());
    let attaches = |step: &Step| matches!(step, Step::Attach { shard: of, .. } if *of == shard(3));
    let mut planned = false;
    for _ in 0..80 {
        let survey = cell.survey();
        planned = survey.plan().steps.iter().any(attaches);
        let outcomes = cell.actuate(&survey);
        cell.after_actuate();
        if planned {
            let waited = outcomes.iter().find(|outcome| attaches(&outcome.step));
            let waited = waited.map(|outcome| outcome.verdict);
            assert_eq!(waited, Some(Verdict::Wait(Reason::Budget)));
            break;
        }
    }
    assert!(planned, "a survey plans the attach of shard 3's successor");
    (cell.fixture.world.faults.detach).extend([DetachFault::Lingers; 64]);
    cell.drops = true;
    let reserves = |step: &Step| matches!(step, Step::Reserve { shard: of, .. } if *of == shard(3));
    let mut turns: Vec<(Vec<u32>, [usize; 3])> = Vec::new();
    let mut renewed = 0;
    for _ in 0..8 {
        super::actuate::plant_shard(&cell, 3, |record| record.attempts += 1);
        let from = cell.fixture.world.events().len();
        let (survey, _) = cell.tick();
        assert_eq!(fresh_needs(&survey), 2);
        let steps = &survey.plan().steps;
        let reserve = steps.iter().position(reserves);
        let attach = steps.iter().position(attaches);
        renewed += usize::from(
            reserve
                .zip(attach)
                .is_some_and(|(reserve, attach)| reserve < attach),
        );
        let (detaches, _) = calls_since(&cell, from);
        let events = cell.fixture.world.events();
        let requests = [1, 2, 3].map(|number| {
            let attach =
                |event: &&Event| matches!(event, Event::Attach(of, _) if *of == volume(number));
            events[from..].iter().filter(attach).count()
        });
        turns.push((detaches, requests));
    }
    assert_eq!(
        renewed, 8,
        "premise: each plan holds shard 3's reservation and its attach: {turns:?}"
    );
    let third: usize = turns.iter().map(|turn| turn.1[2]).sum();
    assert!(third >= 1, "{turns:?}");
    let due = turns.iter().filter(|turn| turn.0 == [3]).count();
    assert!(
        due >= 2,
        "premise: the detach of shard 3 is due again: {turns:?}"
    );
}

/// CALL-ROTATION's request time of a detach across surveys whose directory omits its shard. The fixture's five
/// detaches stay listed at one call a tick beside shard 1's attach, which is accepted without landing on every
/// request, and the directory omits shards 2 and 3 on one tick and shards 4 and 5 on the next, in turn. Each
/// detach keeps its place across the ticks that omit its shard, so the attach goes out again behind one call of
/// each detach, on the seventh, the thirteenth and the nineteenth tick. A directory that then lists shard 1 alone
/// for longer than `detach_settle_us + attach_stuck_us` ends the request time of every detach of the shards it
/// omits.
#[test]
fn a_directory_that_omits_two_shards_in_turn_leaves_each_listed_detach_its_place() {
    let mut cell = five_detaches_listed(1);
    let lost = cell.shard(1).standby.unwrap();
    cell.drops = false;
    cell.lose(lost.get());
    (cell.fixture.world.faults.attach).extend([AttachFault::Unlanded; 256]);
    let listed = cell.fixture.listing.clone().unwrap().shards;
    let mut turns: Vec<(Vec<u32>, usize)> = Vec::new();
    for tick in 0..80 {
        let omitted = if tick % 2 == 0 { [2, 3] } else { [4, 5] };
        relist(&mut cell, |shards| {
            *shards = listed.clone();
            shards.retain(|entry| omitted.iter().all(|number| entry.shard != shard(*number)));
        });
        let from = cell.fixture.world.events().len();
        let (survey, _) = cell.tick();
        let planned = survey.plan().steps.iter().filter(attaching).count();
        if !turns.is_empty() || planned > 0 {
            assert_eq!(planned, 1);
            turns.push(calls_since(&cell, from));
        }
        if turns.len() == 19 {
            break;
        }
    }
    let sent = |(at, turn): (usize, &(Vec<u32>, usize))| (turn.1 > 0).then_some(at + 1);
    let sends: Vec<usize> = turns.iter().enumerate().filter_map(sent).collect();
    assert_eq!(sends.first(), Some(&1), "{turns:?}");
    assert_eq!(sends, [1, 7, 13, 19], "{turns:?}");
    for retry in turns[1..].chunks(6) {
        let mut detaches: Vec<u32> = (retry.iter())
            .flat_map(|(detaches, _)| detaches.clone())
            .collect();
        detaches.sort_unstable();
        assert_eq!(detaches, [1, 2, 3, 4, 5], "{turns:?}");
    }
    relist(&mut cell, |shards| {
        *shards = listed.clone();
        shards.retain(|entry| entry.shard == shard(1));
    });
    let config = cell.bounds.config();
    let delisted_us = config.detach_settle_us + config.attach_stuck_us;
    for _ in 0..=delisted_us / config.tick_us {
        cell.tick();
    }
    let kept: Vec<_> = (cell.zone.detach_turns.values())
        .map(|turn| turn.0)
        .collect();
    assert!(kept.iter().all(|of| *of == shard(1)), "{kept:?}");
}

/// CALL-ROTATION's request time of a due detach across one survey whose directory omits its shard, under a
/// validated configuration whose `detach_settle_us` is one tick above `attach_stuck_us`. The fixture's five
/// detaches go out on one tick at eight calls a tick and stay listed. At two calls a tick, the survey on which
/// the five are due again omits shard 5, and the detaches of shards 1 and 2 send. Shard 5's detach keeps its
/// request time across that survey: on the next tick it ranks behind the detaches of shards 3 and 4, which hold
/// the same request time and precede it in plan order, and it sends on the tick after.
#[test]
fn a_due_detach_keeps_its_place_across_one_survey_that_omits_its_shard_at_a_settle_time_above_the_stuck_time()
 {
    let mut config = config_of(8);
    config.detach_settle_us = config.attach_stuck_us + config.tick_us;
    config.standby_target_us = config.detach_settle_us + 1;
    config.debt_max_us = 3 * config.detach_settle_us;
    config.enroll_inflight_max = 1;
    let (settle_us, tick_us) = (config.detach_settle_us, config.tick_us);
    let wide = config.clone().validate().unwrap();
    config.calls_per_tick = 2;
    let narrow = config.validate().unwrap();
    let mut cell = five_detaches_listed_under(wide);
    let requested: BTreeSet<u64> = (cell.zone.detach_turns.values())
        .map(|turn| turn.1)
        .collect();
    assert_eq!(cell.zone.detach_turns.len(), 5);
    assert_eq!(requested.len(), 1, "one tick sent the five requests");
    let due_us = requested.first().unwrap() + settle_us;
    cell.zone.bounds = narrow.clone();
    cell.bounds = narrow;
    let from = cell.fixture.world.events().len();
    while cell.now_us < due_us {
        cell.tick();
    }
    assert_eq!(calls_since(&cell, from), (Vec::new(), 0));
    assert_eq!(cell.now_us, due_us);
    assert!(settle_us / tick_us > 12);
    let listed = cell.fixture.listing.clone().unwrap().shards;
    let turn = |cell: &mut Cell| {
        let from = cell.fixture.world.events().len();
        cell.tick();
        calls_since(cell, from).0
    };
    relist(&mut cell, |shards| {
        shards.retain(|entry| entry.shard != shard(5))
    });
    assert_eq!(turn(&mut cell), [1, 2]);
    relist(&mut cell, |shards| *shards = listed);
    assert_eq!(turn(&mut cell), [3, 4]);
    assert_eq!(turn(&mut cell), [5]);
}

/// Drops the pairs of the ended entries of shard `number`'s active volume.
fn drop_pairs(cell: &Cell, number: u32) {
    let mut client = owner(cell.store());
    let key = Key::Volume(cell.shard(number).active);
    let read = client.read::<VolumeRecord>(key).unwrap();
    let held = read.value();
    let ended =
        |attach: u32| (held.event(attach)).is_some_and(|event| event.kind == EventKind::Ended);
    let mut next = held.clone();
    next.pairs.retain(|pair| !ended(pair.attach));
    if next.pairs.len() < held.pairs.len() {
        client.replace(&read, next).unwrap();
    }
}

/// RELEASE-SETTLED's listing read of the release step, at one call a tick. Shard 1 holds an ended entry with its
/// first clean listing kept and the attach step of a new standby, requested once. Shard 2's ended entry loses
/// its pair, so its detach, never requested, runs ahead of shard 1's attach step and spends the call. The ended
/// entry's instance attaches again behind the survey. Shard 1's attach step waits `Budget` with its listing
/// unread. The release reads the listing in its own step, drops the kept listing and waits `Moved`, and the
/// entry stays ended.
#[test]
fn a_release_reads_the_listing_its_volume_s_attach_step_left_unread_at_a_spent_call_budget() {
    let bounds = config_of(8).validate().unwrap().with_calls(1);
    let mut cell = Cell::with(12, 2, true, bounds);
    cell.fixture.waiting = true;
    spread_partitions(&mut cell);
    cell.run_until(400, Cell::designated);
    let left = cell.shard(2).standby.unwrap();
    cell.drops = false;
    cell.lose(left.get());
    cell.run_until(200, |cell| {
        let named = cell.shard(2).standby;
        cell.volume(2).ended(left) && named.is_some_and(|named| named != left)
    });
    let first = cell.shard(1).standby.unwrap();
    assert_ne!(first, left);
    cell.lose(first.get());
    for _ in 0..300 {
        if !cell.zone.clean.is_empty() {
            break;
        }
        cell.tick();
        drop_pairs(&cell, 1);
    }
    let second = cell.shard(1).standby.unwrap();
    assert_ne!(second, first);
    cell.lose(second.get());
    (cell.fixture.world.faults.attach).extend([AttachFault::Unlanded; 8]);
    let shown = instance(first.get());
    let (seq, _) = cell.volume(1).latest(first).unwrap();
    let attaches = |step: &Step| matches!(step, Step::Attach { shard: of, .. } if *of == shard(1));
    let releases = |step: &Step| matches!(step, Step::ReleaseAttach { host, .. } if *host == first);
    let detach = Step::Detach {
        shard: shard(2),
        host: left,
    };
    let mut read = None;
    for _ in 0..120 {
        let survey = cell.survey();
        let steps = &survey.plan().steps;
        let attaching = steps.iter().any(attaches) && steps.iter().any(releases);
        if !(attaching && steps.contains(&detach)) {
            cell.actuate(&survey);
            cell.after_actuate();
            if attaching {
                drop_pairs(&cell, 2);
            }
            continue;
        }
        assert!(cell.zone.clean.contains_key(&(shard(1), volume(1), seq)));
        cell.fixture.world.attach(volume(1), shown);
        let from = cell.fixture.world.events().len();
        let outcomes = cell.actuate(&survey);
        let verdict = |wanted: &dyn Fn(&Step) -> bool| {
            let found = outcomes.iter().find(|outcome| wanted(&outcome.step));
            found.map(|outcome| outcome.verdict)
        };
        let kept = cell.zone.clean.contains_key(&(shard(1), volume(1), seq));
        let sent = calls_since(&cell, from);
        read = Some((sent, verdict(&attaches), verdict(&releases), kept));
        break;
    }
    let budget = Some(Verdict::Wait(Reason::Budget));
    let moved = Some(Verdict::Wait(Reason::Moved));
    assert_eq!(read, Some(((vec![2], 0), budget, moved, false)));
    let latest = cell.volume(1).latest(first).map(|(_, event)| event.kind);
    assert_eq!(latest, Some(EventKind::Ended));
}

/// The two attach steps and shard 3's `Replace` step share a budget of two calls per tick. Shard 3's replacement
/// holds its attach record. The loop allocates both calls to the two attach steps because the survey shows the
/// replacement attached. The attachment ends between survey and actuation. Both attach steps send their
/// requests and the `Replace` step waits `Moved`. The next survey's row omits the instance, so the loop keeps
/// one call for the `Replace` step, which sends its attach request on that tick.
#[test]
fn a_replacement_s_attachment_that_ends_behind_the_survey_takes_its_request_on_the_next_tick() {
    let (mut cell, before, _) = two_attaches_requesting();
    cell.fixture.world.volume(before.active, error());
    let layout = crate::failover::sim::layout();
    open_with(&mut cell, &before, layout, true);
    let replacement = recorded_third(&mut cell);
    let attacher = instance(record_of(&cell, replacement).events[0].host.get());
    let requests = |cell: &Cell| {
        let calls = cell.attach_calls();
        let made = |(volume, _): &&(VolumeId, InstanceId)| *volume == replacement;
        calls.iter().filter(made).count()
    };
    assert_eq!(requests(&cell), 0);
    cell.fixture.world.attach(replacement, attacher);
    let survey = cell.survey();
    cell.fixture.world.detach(replacement, attacher);
    let outcomes = cell.actuate(&survey);
    cell.after_actuate();
    let step = replace_of(&outcomes, 3).unwrap();
    assert_eq!(
        (step.verdict, step.replaced),
        (Verdict::Wait(Reason::Moved), None)
    );
    assert_eq!([sent(&outcomes, 1), sent(&outcomes, 2)], [1, 1]);
    assert_eq!(requests(&cell), 0);
    let (_, outcomes) = cell.tick();
    let step = replace_of(&outcomes, 3).unwrap();
    assert!(
        matches!(step.replaced, Some(Replaced::Requested(_))),
        "{step:?}"
    );
    assert_eq!(requests(&cell), 1);
    assert_eq!(sent(&outcomes, 1) + sent(&outcomes, 2), 1);
}

/// The attach requests the loop sent for the volume that shard `number`'s receipt records as created.
pub(super) fn replacement_requests(cell: &Cell, number: u32) -> usize {
    let made = made(cell, number);
    let calls = cell.attach_calls();
    let of = |(volume, _): &&(VolumeId, InstanceId)| Some(*volume) == made;
    calls.iter().filter(of).count()
}

/// Whether shard 4's `Reserve` step read `Wait(Unknown)` among `outcomes`.
fn reserve_fails(outcomes: &[Outcome]) -> bool {
    let reserve = |outcome: &&Outcome| {
        outcome.step.shard() == shard(4) && matches!(outcome.step, Step::Reserve { .. })
    };
    let verdict = outcomes.iter().find(reserve).map(|step| step.verdict);
    verdict == Some(Verdict::Wait(Reason::Unknown))
}

/// Whether the loop holds a write-yield mark of shard `number`'s `Replace` step.
pub(super) fn replace_marked(cell: &Cell, number: u32) -> bool {
    let mut tried = cell.zone.tried.iter();
    tried.any(|(step, ..)| step.shard() == shard(number) && matches!(step, Step::Replace { .. }))
}

/// Gives the loop and the cell `config` at one write and one call a tick.
fn one_write_one_call(cell: &mut Cell, mut config: ZoneConfig) {
    config.writes_per_tick = 1;
    let bounds = config.validate().unwrap().with_calls(1);
    cell.zone.bounds = bounds.clone();
    cell.bounds = bounds;
}

/// The attach requests each of `ticks` ticks sent for the replacements of shards 1 and 2. Shard 4's `Reserve`
/// reads `Wait(Unknown)` on every one of them.
fn request_turns(cell: &mut Cell, ticks: usize) -> Vec<[usize; 2]> {
    let mut turns = Vec::new();
    for tick in 1..=ticks {
        let earlier = [1, 2].map(|number| replacement_requests(cell, number));
        let (_, outcomes) = cell.tick();
        assert!(reserve_fails(&outcomes), "tick {tick}: {outcomes:?}");
        turns.push(
            [1, 2].map(|number| replacement_requests(cell, number) - earlier[number as usize - 1]),
        );
    }
    turns
}

/// A zone of four shards at two writes and two calls a tick. The replacements of shards 1 and 2 each hold an
/// attach record under a released receipt, and every attach request returns unknown and attaches nothing, so
/// each `Replace` step sends its request again one tick later. Shard 4 enrolls for a fresh need, and its
/// `Reserve` returns unknown on every tick, so it takes one write of each tick and yields none. Returns the cell
/// after a tick on which that `Reserve` failed, with no mark of shard 1's `Replace` step, and the cell's
/// configuration.
fn two_replacements_beside_a_failing_reserve() -> (Cell, ZoneConfig) {
    let mut config = config_of(8);
    config.attach_settle_us = config.tick_us;
    config.writes_per_tick = 2;
    config.replacements_inflight_max = 2;
    let bounds = config.clone().validate().unwrap().with_calls(2);
    let mut cell = Cell::with(12, 4, true, bounds);
    cell.run_until(400, Cell::designated);
    let before = [cell.shard(1), cell.shard(2)];
    let fresh = cell.shard(4);
    let unknown = AttachFault::Unknown { attached: false };
    cell.fixture.world.faults.attach.extend([unknown; 256]);
    for record in &before {
        lose_volume(&mut cell, record);
    }
    let both = |cell: &Cell| {
        [1, 2]
            .iter()
            .all(|&number| replacement_requests(cell, number) > 0)
    };
    cell.run_until(60, both);
    cell.lose(fresh.owner.get());
    cell.lose(fresh.standby.unwrap().get());
    (cell.faults.borrow_mut().unwritten).push(Key::Standbys(ZONE));
    let contended = (0..60).any(|_| reserve_fails(&cell.tick().1));
    assert!(contended, "the fresh need's census write fails");
    assert!(!replace_marked(&cell, 1));
    (cell, config)
}

/// A `Replace` step's mark ends when a survey reads its replacement's attachment gone. Shard 1's `Replace` step
/// retains its mark after the naming write returns `Wait(Reason::Unknown)` and through a survey whose listing
/// omits the replacement row. The replacement detaches before the next survey. Shard 4's `Reserve` consumes the
/// sole write, leaving shards 1 and 2 to compete for the sole attach call. Once the survey clears its mark,
/// shard 1 can compete for that call again.
#[test]
fn a_replace_step_whose_attachment_ended_after_a_failed_naming_takes_its_call_in_the_rotation() {
    let (mut cell, config) = two_replacements_beside_a_failing_reserve();
    let first = made(&cell, 1).unwrap();
    let attacher = instance(record_of(&cell, first).events[0].host.get());
    cell.fixture.world.attach(first, attacher);
    (cell.faults.borrow_mut().unwritten).push(Key::Shard(shard(1)));
    let (_, outcomes) = cell.tick();
    let step = replace_of(&outcomes, 1).unwrap();
    assert_eq!(
        (step.verdict, step.replaced),
        (Verdict::Wait(Reason::Unknown), None)
    );
    assert!(replace_marked(&cell, 1) && reserve_fails(&outcomes));
    assert_eq!(cell.shard(1).spare, None);
    one_write_one_call(&mut cell, config);
    let rows = &mut cell.fixture.world.volumes;
    let at = rows.iter().position(|row| row.volume == first).unwrap();
    let row = rows.remove(at);
    let (_, outcomes) = cell.tick();
    assert!(replace_marked(&cell, 1) && reserve_fails(&outcomes));
    cell.fixture.world.volumes.insert(at, row);
    cell.fixture.world.detach(first, attacher);
    (cell.faults.borrow_mut().unwritten).retain(|key| *key != Key::Shard(shard(1)));
    assert_eq!(request_turns(&mut cell, 6), [[1, 0], [0, 1]].repeat(3));
    assert_eq!(cell.shard(1).spare, None);
}

/// Shard 1's naming mark records the attachment that its `Replace` step observes in the volume listing. The
/// instance attaches after the survey reads shard 1's replacement row. Shard 1's `Replace` step sees the
/// attachment in the volume listing and attempts to name the spare. The write returns unknown, and the shard
/// record names no spare. The instance detaches before the next survey. With one write and one call per tick,
/// shard 4's `Reserve` takes the write on every tick. The first later survey reads the instance missing and
/// clears the mark. Shards 1 and 2 then send their attach requests on alternate ticks, shard 1 first.
#[test]
fn a_naming_that_failed_over_an_attachment_the_survey_s_row_omitted_leaves_the_attach_request_its_turn()
 {
    let (mut cell, config) = two_replacements_beside_a_failing_reserve();
    let first = made(&cell, 1).unwrap();
    let attacher = instance(record_of(&cell, first).events[0].host.get());
    let survey = cell.survey();
    cell.fixture.world.attach(first, attacher);
    (cell.faults.borrow_mut().unwritten).push(Key::Shard(shard(1)));
    let outcomes = cell.actuate(&survey);
    cell.after_actuate();
    let step = replace_of(&outcomes, 1).unwrap();
    assert_eq!(
        (step.verdict, step.replaced),
        (Verdict::Wait(Reason::Unknown), None)
    );
    assert!(replace_marked(&cell, 1) && reserve_fails(&outcomes));
    assert_eq!(cell.shard(1).spare, None);
    one_write_one_call(&mut cell, config);
    cell.fixture.world.detach(first, attacher);
    (cell.faults.borrow_mut().unwritten).retain(|key| *key != Key::Shard(shard(1)));
    assert_eq!(request_turns(&mut cell, 6), [[1, 0], [0, 1]].repeat(3));
    assert_eq!(cell.shard(1).spare, None);
}

/// A latch's mark ends when a survey reads the correlated hold no longer due. Shard 2's replacement, started
/// alone under an unreleased receipt, sends its attach request on every tick. Shard 1 holds an issued receipt of
/// a layout the provider refuses, and each settling read of its token fails, so its `Replace` step spends a
/// write and a call on every tick and holds a mark. Shard 3's active volume then reads impaired. Shard 2's
/// `Replace` step spends a write on the correlated hold, the write returns unknown, and the receipt stays
/// unheld. Shard 3's volume reads in use again before the next survey, which so reads the hold no longer due.
/// With one write and one call per tick, that survey clears shard 2's mark and shard 1's stands: shard 2 sends
/// its attach request on that tick, and the request and the settling read then take the call on alternate
/// ticks.
#[test]
fn a_latch_that_failed_for_a_hold_no_longer_due_leaves_the_attach_request_its_turn() {
    let mut config = config_of(8);
    config.attach_settle_us = config.tick_us;
    config.create_settle_us = config.tick_us;
    config.writes_per_tick = 2;
    config.replacements_inflight_max = 2;
    let bounds = config.clone().validate().unwrap().with_calls(2);
    let mut cell = Cell::with(12, 4, true, bounds);
    cell.fixture.waiting = true;
    cell.run_until(400, Cell::designated);
    let before = [cell.shard(1), cell.shard(2), cell.shard(3)];
    let unknown = AttachFault::Unknown { attached: false };
    cell.fixture.world.faults.attach.extend([unknown; 256]);
    let layout = crate::failover::sim::layout();
    open_with(&mut cell, &before[1], layout, false);
    cell.fixture.world.volume(before[1].active, error());
    cell.run_until(60, |cell| replacement_requests(cell, 2) > 0);
    let wide = Layout {
        units: layout.units + 1,
        ..layout
    };
    let provider = &mut cell.fixture.world.provider;
    provider.volume_units = Some(layout.units + 2);
    assert!(provider.admits(&wide).is_err());
    provider.refuses = Some(SettleError::Unread);
    issued_at(&mut cell, &before[0], wide, true);
    let calls = |cell: &Cell| {
        [
            replacement_requests(cell, 2),
            cell.fixture.world.provider.reads,
        ]
    };
    let turn = |cell: &mut Cell| {
        let earlier = calls(cell);
        let (_, outcomes) = cell.tick();
        let sent = calls(cell);
        let verdict = |number: u32| replace_of(&outcomes, number).map(|step| step.verdict);
        ([sent[0] - earlier[0], sent[1] - earlier[1]], verdict(2))
    };
    let mut both = false;
    for _ in 0..6 {
        both = turn(&mut cell).0 == [1, 1] && replace_marked(&cell, 1);
        if both {
            break;
        }
    }
    assert!(
        both,
        "the attach request and the failing settling read share a tick"
    );
    assert!(!replace_marked(&cell, 2));
    let unlatched = receipt(&cell, 2).unwrap();
    assert_eq!((unlatched.held, unlatched.released), (false, false));
    cell.fixture.world.volume(before[2].active, warning());
    (cell.faults.borrow_mut().unwritten).push(Key::Replacement(shard(2)));
    let latching = turn(&mut cell);
    assert_eq!(latching, ([0, 1], Some(Verdict::Wait(Reason::Unknown))));
    assert!(replace_marked(&cell, 1) && replace_marked(&cell, 2));
    assert_eq!(receipt(&cell, 2), Some(unlatched.clone()));
    cell.fixture.world.volume(before[2].active, in_use());
    (cell.faults.borrow_mut().unwritten).retain(|key| *key != Key::Replacement(shard(2)));
    one_write_one_call(&mut cell, config);
    let turns: Vec<[usize; 2]> = (0..6).map(|_| turn(&mut cell).0).collect();
    assert_eq!(turns, [[1, 0], [0, 1]].repeat(3));
    assert_eq!(receipt(&cell, 2), Some(unlatched));
}

/// A retirement's mark ends when the created volume lists available again. Shard 1's replacement reads in
/// error until the loop's listing memory reads it lost, and the retirement that shard 1's `Replace` step
/// writes returns unknown: the receipt and the volume record stay as they were. In the first row the mark
/// stands through a survey whose listing holds no row of the replacement; in the second the survey behind the
/// failed retirement reads the volume's row. The volume then lists as it did before the error.
/// With one write and one call per tick, shard 4's `Reserve` takes the write on every tick. The survey that
/// reads the volume available clears the mark, and shards 1 and 2 send their attach requests on alternate
/// ticks, shard 1 first.
#[test]
fn a_retirement_that_failed_for_a_volume_that_lists_available_again_leaves_the_attach_request_its_turn()
 {
    for rowless in [true, false] {
        let (mut cell, config) = two_replacements_beside_a_failing_reserve();
        let first = made(&cell, 1).unwrap();
        let listed = |cell: &Cell| {
            let mut rows = cell.fixture.world.volumes.iter();
            rows.find(|row| row.volume == first).unwrap().condition
        };
        let available = listed(&cell);
        let held = (receipt(&cell, 1), record_of(&cell, first));
        cell.fixture.world.volume(first, error());
        (cell.faults.borrow_mut().unwritten).push(Key::Volume(first));
        let mut retiring = None;
        for _ in 0..12 {
            let (_, outcomes) = cell.tick();
            let step = replace_of(&outcomes, 1).unwrap();
            if step.verdict != Verdict::Wait(Reason::Unhealthy) {
                retiring = Some((step.verdict, step.replaced, reserve_fails(&outcomes)));
                break;
            }
            assert!(!replace_marked(&cell, 1));
        }
        let unknown = Verdict::Wait(Reason::Unknown);
        assert_eq!(retiring, Some((unknown, None, true)));
        assert!(replace_marked(&cell, 1));
        assert_eq!((receipt(&cell, 1), record_of(&cell, first)), held);
        one_write_one_call(&mut cell, config);
        if rowless {
            let rows = &mut cell.fixture.world.volumes;
            let at = rows.iter().position(|row| row.volume == first).unwrap();
            let row = rows.remove(at);
            let (_, outcomes) = cell.tick();
            assert!(replace_marked(&cell, 1) && reserve_fails(&outcomes));
            cell.fixture.world.volumes.insert(at, row);
        }
        cell.fixture.world.volume(first, available);
        (cell.faults.borrow_mut().unwritten).retain(|key| *key != Key::Volume(first));
        let turns = request_turns(&mut cell, 6);
        assert_eq!(turns, [[1, 0], [0, 1]].repeat(3), "rowless {rowless}");
        assert_eq!((receipt(&cell, 1), record_of(&cell, first)), held);
    }
}

/// WRITE-YIELD marks survive a survey whose census read fails. At `writes_per_tick = 1`, each of three shards
/// has a planned end for a lost host's attach, and the end writes for shards 1 and 2 each return
/// `Wait(Reason::Unknown)` when attempted. The census read fails every third tick. Shard 3's end takes the
/// fourth tick's write.
#[test]
fn a_census_read_that_fails_on_every_third_tick_leaves_a_third_shard_s_end_its_write() {
    let mut config = config_of(8);
    let mut cell = Cell::with(12, 3, true, config.clone().validate().unwrap());
    cell.fixture.waiting = true;
    cell.run_until(400, Cell::designated);
    let records = [cell.shard(1), cell.shard(2), cell.shard(3)];
    let named = |host: &Host| {
        let names = |record: &ShardRecord| record.owner == *host || record.standby == Some(*host);
        records.iter().any(names)
    };
    let free: Vec<Host> = (1..=12)
        .map(crate::failover::sim::host)
        .filter(|host| !named(host))
        .collect();
    cell.ends = false;
    for number in 1..=3 {
        let third = record_on(&cell, number, free[number as usize - 1]);
        cell.lose(third.get());
    }
    let ends = |survey: &Survey| {
        survey
            .plan()
            .steps
            .iter()
            .filter(|step| ending(step))
            .count()
    };
    let planned = (0..60).any(|_| ends(&cell.tick().0) == 3);
    assert!(planned, "each shard's plan ends its lost host's attach");
    cell.ends = true;
    let failing = [1, 2].map(|number| Key::Volume(volume(number)));
    cell.faults.borrow_mut().unwritten.extend(failing);
    config.writes_per_tick = 1;
    let bounds = config.validate().unwrap();
    cell.zone.bounds = bounds.clone();
    cell.bounds = bounds;
    let mut turns: Vec<Vec<u32>> = Vec::new();
    let mut ended = None;
    for tick in 1..=7 {
        let unread = tick % 3 == 0;
        cell.faults.borrow_mut().unread = unread.then_some(Key::Standbys(ZONE));
        let survey = cell.survey();
        cell.faults.borrow_mut().unread = None;
        assert_eq!(survey.plan().steps.is_empty(), unread, "{turns:?}");
        let outcomes = cell.actuate(&survey);
        cell.after_actuate();
        let unknown = |number: &u32| {
            let failed = |outcome: &Outcome| {
                outcome.step.shard() == shard(*number)
                    && ending(&outcome.step)
                    && outcome.verdict == Verdict::Wait(Reason::Unknown)
            };
            outcomes.iter().any(failed)
        };
        turns.push((1..=3).filter(unknown).collect());
        if ended.is_none() && cell.volume(3).ended(free[2]) {
            ended = Some(tick);
        }
    }
    assert_eq!(ended, Some(4), "{turns:?}");
    assert_eq!(turns[..4], [vec![1], vec![2], vec![], vec![]], "{turns:?}");
    assert!(turns[4..].iter().flatten().count() >= 2, "{turns:?}");
}

/// A survey clears a detach's recorded request time as soon as its plan omits that detach. At one call a tick,
/// shard 1's detach sends its repeat request, so its request is the latest of the fixture's five. The survey
/// plan omits shard 1's detach, and the test restores the attachment before the next actuation. The returning
/// detach takes that tick's call ahead of the four detaches requested before it.
#[test]
fn a_detach_an_unactuated_survey_planned_away_returns_as_never_requested() {
    let mut cell = five_detaches_listed(1);
    let mut latest = false;
    for _ in 0..10 {
        let from = cell.fixture.world.events().len();
        cell.tick();
        latest = calls_since(&cell, from) == (vec![1], 0);
        if latest {
            break;
        }
    }
    assert!(latest, "shard 1's detach sends its repeat request");
    let mut turns = cell.zone.detach_turns.keys();
    let entry = *turns.find(|(of, _)| *of == volume(1)).unwrap();
    let detaches = |step: &Step| matches!(step, Step::Detach { shard: of, .. } if *of == shard(1));
    cell.fixture.world.detach(entry.0, entry.1);
    let survey = cell.survey();
    assert!(!survey.plan().steps.iter().any(detaches));
    assert_eq!(cell.zone.detach_turns.len(), 4);
    assert!(!cell.zone.detach_turns.contains_key(&entry));
    cell.now_us += 10 * S;
    cell.fixture.world.attach(entry.0, entry.1);
    let from = cell.fixture.world.events().len();
    let (survey, _) = cell.tick();
    assert!(survey.plan().steps.iter().any(detaches));
    assert_eq!(calls_since(&cell, from), (vec![1], 0));
}

/// `spare_host` selects a listed host free of shard assignments and active-volume entries.
fn spare_host(cell: &Cell) -> Host {
    let numbers = 1..=cell.fixture.shards;
    let used = |host: &Host| {
        let named = |number: u32| {
            let record = cell.shard(number);
            let entered = super::actuate::hosts_of(&cell.volume(number)).contains(host);
            record.owner == *host || record.standby == Some(*host) || entered
        };
        cell.silent.contains(&host.get()) || numbers.clone().any(named)
    };
    let mut hosts = (1..=cell.fixture.hosts).map(crate::failover::sim::host);
    hosts.find(|host| !used(host)).unwrap()
}

#[test]
fn an_attach_step_that_alarms_on_an_unbound_entry_leaves_its_shard_s_repeat_detach_its_call() {
    let mut config = config_of(8);
    config.detach_settle_us = config.tick_us;
    let bounds = config.validate_under_settle_floor(0).unwrap();
    let mut cell = Cell::with(12, 1, true, bounds.with_calls(2));
    cell.run_until(400, Cell::designated);
    (cell.fixture.world.faults.detach).extend([DetachFault::Lingers; 256]);
    let first = cell.shard(1).standby.unwrap();
    cell.lose(first.get());
    cell.run_until(300, |cell| {
        let named = cell.shard(1).standby;
        let replaced = named.is_some_and(|named| named != first);
        replaced && cell.volume(1).ended(first) && !cell.zone.detach_turns.is_empty()
    });
    let second = cell.shard(1).standby.unwrap();
    cell.drops = false;
    cell.lose(second.get());
    let records = |step: &Step| matches!(step, Step::RecordAttach { .. });
    let attaches = |step: &Step| matches!(step, Step::Attach { .. });
    let mut recorded = false;
    for _ in 0..60 {
        let (_, outcomes) = cell.tick();
        let record = outcomes.iter().find(|outcome| records(&outcome.step));
        recorded = record.is_some_and(|record| record.verdict == Verdict::Advance);
        if recorded {
            break;
        }
    }
    assert!(recorded, "the successor's attach entry is recorded");
    plant_volume(&cell, 1, |held| {
        let attached = (held.events.iter_mut()).filter(|event| event.kind == EventKind::Attach);
        attached.max_by_key(|event| event.seq).unwrap().instance = None;
    });
    let mut turns = Vec::new();
    for _ in 0..4 {
        let from = cell.fixture.world.events().len();
        let (_, outcomes) = cell.tick();
        let attach = outcomes.iter().find(|outcome| attaches(&outcome.step));
        let attach = attach.map(|outcome| (outcome.verdict, outcome.reply));
        assert_eq!(attach, Some((Verdict::Alarm(Reason::Binding), None)));
        turns.push(calls_since(&cell, from));
    }
    assert_eq!(turns, vec![(vec![1], 0); 4]);
}

/// The scene of the case above with an enrolled slot host in the successor's place. The named standby's process
/// stops, the plan reserves a successor, and the successor enrolls beside the standby it displaces. Its instance
/// then leaves the volume's listing, so the plan holds its `Attach` step, and the named standby's live entry
/// binds no instance, so that step alarms on the record's bindings ahead of any request. The step runs in the
/// fourth band, behind the shard's repeat detach, which keeps its call on each tick. An order that asks the
/// record of the slot host as of an unnamed, enrolled host reads no alarm, runs the step first, and the step's
/// alarm stops the detach on every tick.
#[test]
fn an_attach_step_of_a_displacing_slot_host_that_alarms_leaves_its_shard_s_repeat_detach_its_call()
{
    let mut config = config_of(8);
    config.detach_settle_us = config.tick_us;
    let bounds = config.validate_under_settle_floor(0).unwrap();
    let mut cell = Cell::with(12, 1, true, bounds.with_calls(2));
    cell.fixture.waiting = true;
    cell.run_until(400, Cell::designated);
    (cell.fixture.world.faults.detach).extend([DetachFault::Lingers; 256]);
    let first = cell.shard(1).standby.unwrap();
    cell.lose(first.get());
    cell.run_until(300, |cell| {
        let named = cell.shard(1).standby;
        let replaced = named.is_some_and(|named| named != first);
        replaced && cell.volume(1).ended(first) && !cell.zone.detach_turns.is_empty()
    });
    let second = cell.shard(1).standby.unwrap();
    cell.drops = false;
    cell.fixture.stopped.insert((second.get(), 1));
    cell.run_until(60, |cell| {
        slot_host(cell, 1).is_some_and(|host| host != second)
    });
    let third = slot_host(&cell, 1).unwrap();
    assert!(third != second && third != first, "{third:?}");
    cell.fixture.stopped.insert((third.get(), 1));
    cell.run_until(40, |cell| cell.volume(1).enrolled(third).is_some());
    assert!(cell.volume(1).enrolled(third).is_some());
    assert_eq!(cell.shard(1).standby, Some(second));
    let active = cell.shard(1).active;
    cell.fixture.world.detach(active, instance(third.get()));
    cell.fixture.stopped.remove(&(third.get(), 1));
    plant_volume(&cell, 1, |held| {
        let seq = held.live(second).unwrap();
        let entry = held.events.iter_mut().find(|event| event.seq == seq);
        entry.unwrap().instance = None;
    });
    let attaches = |step: &Step| matches!(*step, Step::Attach { host, .. } if host == third);
    let mut turns = Vec::new();
    for _ in 0..4 {
        let from = cell.fixture.world.events().len();
        let (_, outcomes) = cell.tick();
        let attach = outcomes.iter().find(|outcome| attaches(&outcome.step));
        let attach = attach.map(|outcome| (outcome.verdict, outcome.reply));
        assert_eq!(attach, Some((Verdict::Alarm(Reason::Binding), None)));
        turns.push(calls_since(&cell, from));
    }
    assert_eq!(turns, vec![(vec![1], 0); 4]);
    assert_eq!(cell.shard(1).standby, Some(second));
}

/// Shard 2's `End` can return `Wait(Unknown)` on a tick when the same shard sends its retry. Shard 3's survey
/// sees the requested attachment identifier; its detach sees `"bogus"` during actuation.
#[test]
fn a_fresh_need_s_retry_that_runs_behind_its_shard_s_failing_end_still_sends_its_request() {
    let mut cell = two_fresh_retries_with_no_unit(1, 2);
    (cell.fixture.world.faults.detach).extend([DetachFault::Lingers; 64]);
    cell.drops = true;
    let requested = (0..40).any(|_| retried_tick(&mut cell).0 == [3]);
    assert!(requested, "shard 3's detach sends its first request");
    let mut turns = cell.zone.detach_turns.keys();
    let entry = *turns.find(|(of, _)| *of == volume(3)).unwrap();
    let third = record_on(&cell, 2, spare_host(&cell));
    cell.lose(third.get());
    (cell.faults.borrow_mut().unwritten).push(Key::Volume(volume(2)));
    let end = Step::End {
        shard: shard(2),
        host: third,
        fenced: false,
    };
    let detaches = |step: &Step| matches!(step, Step::Detach { shard: of, .. } if *of == shard(3));
    let list = |cell: &mut Cell, shown: bool| {
        let rows = &mut cell.fixture.world.volumes;
        let row = rows.iter_mut().find(|row| row.volume == entry.0).unwrap();
        let id = entry.1.as_str();
        row.attachments.retain(|held| held != id && held != "bogus");
        let listed = if shown { id } else { "bogus" };
        row.attachments.push(listed.to_owned());
    };
    let mut turns = Vec::new();
    for _ in 0..60 {
        list(&mut cell, true);
        let survey = cell.survey();
        list(&mut cell, false);
        let outcomes = cell.actuate(&survey);
        cell.after_actuate();
        let verdict = |wanted: &dyn Fn(&Step) -> bool| {
            let found = outcomes.iter().find(|outcome| wanted(&outcome.step));
            found.map(|outcome| outcome.verdict)
        };
        let ended = verdict(&|step| *step == end);
        if ended.is_none() && turns.is_empty() {
            continue;
        }
        let sends = [sent(&outcomes, 1), sent(&outcomes, 2)];
        turns.push((ended, verdict(&detaches), sends));
        if turns.len() == 6 {
            break;
        }
    }
    let unknown = Some(Verdict::Wait(Reason::Unknown));
    let unlisted = Some(Verdict::Wait(Reason::Unlisted));
    assert_eq!(turns, vec![(unknown, unlisted, [1, 1]); 6]);
}

/// Shard 1's `End` commits on the same tick that its detach returns `Wait(Unknown)`. At two calls a tick,
/// shard 1's two detaches and shard 2's attach are each due on every tick.
#[test]
fn a_detach_that_returns_unknown_ahead_of_its_shard_s_end_leaves_the_end_its_write() {
    let mut config = config_of(8);
    config.detach_settle_us = config.tick_us;
    config.attach_settle_us = config.tick_us;
    let bounds = config.validate_under_settle_floor(0).unwrap();
    let mut cell = Cell::with(14, 2, true, bounds.with_calls(2));
    spread_partitions(&mut cell);
    cell.run_until(400, Cell::designated);
    (cell.fixture.world.faults.detach).extend([DetachFault::Lingers; 256]);
    for _ in 0..2 {
        let lost = cell.shard(1).standby.unwrap();
        cell.lose(lost.get());
        cell.run_until(300, |cell| {
            let named = cell.shard(1).standby;
            let replaced = named.is_some_and(|named| !cell.silent.contains(&named.get()));
            replaced && cell.volume(1).ended(lost) && cell.designated()
        });
    }
    cell.run_until(20, |cell| cell.zone.detach_turns.len() == 2);
    cell.drops = false;
    let left = cell.shard(2).standby.unwrap();
    cell.lose(left.get());
    (cell.fixture.world.faults.attach).extend([AttachFault::Unlanded; 256]);
    cell.run_until(60, |cell| {
        let calls = cell.attach_calls();
        calls.iter().filter(|(of, _)| *of == volume(2)).count() >= 2
    });
    let third = record_entry(&cell, spare_host(&cell));
    cell.lose(third.get());
    cell.fixture.world.faults.detach.clear();
    let unknown = DetachFault::Unknown { detached: false };
    (cell.fixture.world.faults.detach).extend([unknown; 256]);
    let end = Step::End {
        shard: shard(1),
        host: third,
        fenced: false,
    };
    let mut read = None;
    for _ in 0..60 {
        let (_, outcomes) = cell.tick();
        let Some(ended) = outcomes.iter().find(|outcome| outcome.step == end) else {
            continue;
        };
        let unknown = |outcome: &&Outcome| {
            matches!(outcome.step, Step::Detach { .. })
                && outcome.verdict == Verdict::Wait(Reason::Unknown)
        };
        let detaches = outcomes.iter().filter(unknown).count();
        read = Some((ended.verdict, ended.reclaim, detaches));
        break;
    }
    let ended = (Verdict::Advance, Some(Reclaim::Ended), 1);
    assert_eq!(read, Some(ended));
    assert!(cell.volume(1).ended(third));
}

const FENCE: Verdict = Verdict::Alarm(Reason::Fence);

fn third(cell: &Cell) -> u64 {
    cell.bounds.config().tick_us / 3 + 1
}

fn replaced(outcomes: &[Outcome], number: u32) -> (Option<Verdict>, Option<Replaced>) {
    let step = replace_of(outcomes, number);
    (
        step.map(|step| step.verdict),
        step.and_then(|step| step.replaced),
    )
}

fn detaches(cell: &Cell, volume: VolumeId) -> usize {
    let events = cell.fixture.world.events();
    let of = |event: &&Event| matches!(event, Event::Detach(held, _) if *held == volume);
    events.iter().filter(of).count()
}

#[test]
fn an_overdue_created_stage_whose_attach_the_clock_refuses_takes_the_next_tick_s_first_call() {
    let (mut cell, before, _) = two_attaches_requesting();
    lose_volume(&mut cell, &before);
    cell.run_until(40, |cell| replacement_requests(cell, 3) > 0);
    let from = cell.zone.stage_from(shard(3));
    let bound = from.expect("the loop counts shard 3's loss stage") + cell.bounds.fence_us();
    while cell.now_us <= bound {
        cell.tick();
    }
    cell.call_us = third(&cell);
    let mut turns = Vec::new();
    for _ in 0..9 {
        let earlier = replacement_requests(&cell, 3);
        let (_, outcomes) = cell.tick();
        let requests = replacement_requests(&cell, 3) - earlier;
        turns.push((replaced(&outcomes, 3).0, requests));
    }
    for (verdict, requests) in &turns {
        assert!(*requests > 0 || *verdict == Some(FENCE), "{turns:?}");
    }
    let requested: Vec<usize> = (0..turns.len()).filter(|&at| turns[at].1 > 0).collect();
    assert!(requested.len() >= 2, "{turns:?}");
    let spaced = requested.windows(2).all(|pair| pair[1] - pair[0] == 3);
    assert!(spaced, "{turns:?}");
}

fn overdue_fence_with_listed_instances() -> (Cell, VolumeId) {
    let (mut cell, before, _) = two_attaches_requesting();
    (cell.fixture.world.faults.detach).extend([DetachFault::Lingers; 64]);
    lose_volume(&mut cell, &before);
    let lost = before.active;
    let mut landed = false;
    for _ in 0..80 {
        cell.tick();
        let requested = made(&cell, 3).and_then(|made| {
            let calls = cell.attach_calls();
            calls.into_iter().find(|(volume, _)| *volume == made)
        });
        if let Some((volume, instance)) = requested.filter(|_| !landed) {
            cell.fixture.world.attach(volume, instance);
            landed = true;
        }
        if cell.shard(3).spare.is_some() {
            break;
        }
    }
    assert!(cell.shard(3).spare.is_some(), "shard 3 names its spare");
    let mut overdue = false;
    for _ in 0..400 {
        let earlier = detaches(&cell, lost);
        let (_, outcomes) = cell.tick();
        overdue = replaced(&outcomes, 3).0 == Some(FENCE) && detaches(&cell, lost) > earlier;
        if overdue {
            break;
        }
    }
    assert!(overdue, "a detach goes out under the fence's alarm");
    (cell, lost)
}

#[test]
fn an_overdue_fence_whose_detach_the_clock_refuses_takes_the_next_tick_s_first_call() {
    let (mut cell, lost) = overdue_fence_with_listed_instances();
    let config = cell.bounds.config();
    let settle_ticks = config.detach_settle_us / config.tick_us;
    for _ in 1..settle_ticks {
        cell.tick();
    }
    cell.call_us = third(&cell);
    let earlier = detaches(&cell, lost);
    let (_, outcomes) = cell.tick();
    let refused = (replaced(&outcomes, 3).0, detaches(&cell, lost) - earlier);
    assert_eq!(refused, (Some(FENCE), 0));
    let (_, outcomes) = cell.tick();
    let sent = (replaced(&outcomes, 3).0, detaches(&cell, lost) - earlier);
    assert_eq!(sent, (Some(FENCE), 1));
}

#[test]
fn a_fence_with_two_due_instances_sends_one_detach_on_its_early_turn_and_leaves_an_attach_its_call()
{
    let (mut cell, lost) = overdue_fence_with_listed_instances();
    let config = cell.bounds.config().clone();
    let settle_ticks = config.detach_settle_us / config.tick_us;
    assert_eq!(cell.listed(3).len(), 2, "two instances stay listed");
    cell.stall_us = Some(config.tick_us);
    let earlier = detaches(&cell, lost);
    for _ in 0..2 * settle_ticks + 1 {
        let (_, outcomes) = cell.tick();
        assert_eq!(replaced(&outcomes, 3).0, Some(FENCE), "{outcomes:?}");
    }
    assert_eq!(
        detaches(&cell, lost),
        earlier,
        "the clock refuses every spend"
    );
    cell.stall_us = Some(0);
    let from = cell.fixture.world.events().len();
    let (_, outcomes) = cell.tick();
    let calls: Vec<bool> = (cell.fixture.world.events()[from..].iter())
        .filter_map(|event| match event {
            Event::Detach(volume, _) => Some(*volume == lost),
            Event::Attach(..) => Some(false),
            _ => None,
        })
        .collect();
    assert_eq!(calls, [true, false], "{outcomes:?}");
    assert_eq!(sent(&outcomes, 1) + sent(&outcomes, 2), 1, "{outcomes:?}");
    cell.tick();
    assert_eq!(detaches(&cell, lost) - earlier, 2);
}

fn two_replacements_requesting() -> (Cell, [VolumeId; 2]) {
    let (mut cell, before, _): (Cell, Vec<ShardRecord>, Host) = two_attaches_in(4, |config| {
        config.attach_settle_us = 1;
        config.replacements_inflight_max = 2;
    });
    for record in &before[2..] {
        lose_volume(&mut cell, record);
    }
    let both = |cell: &Cell| {
        [3, 4]
            .iter()
            .all(|&number| replacement_requests(cell, number) > 0)
    };
    cell.run_until(60, both);
    let replacements = [3, 4].map(|number| made(&cell, number).expect("a created volume"));
    (cell, replacements)
}

fn half(cell: &Cell) -> u64 {
    cell.bounds.config().tick_us / 2 - 1
}

fn requests(cell: &mut Cell) -> [usize; 4] {
    let earlier = [3, 4].map(|number| replacement_requests(cell, number));
    let (_, outcomes) = cell.tick();
    let later = [3, 4].map(|number| replacement_requests(cell, number));
    [
        sent(&outcomes, 1),
        sent(&outcomes, 2),
        later[0] - earlier[0],
        later[1] - earlier[1],
    ]
}

fn longest_wait(turns: &[[usize; 4]], steps: &[usize]) -> usize {
    let (mut longest, mut run) = (0, 0);
    for turn in turns {
        let sent = steps.iter().any(|&step| turn[step] > 0);
        run = if sent { 0 } else { run + 1 };
        longest = longest.max(run);
    }
    longest
}

#[test]
fn each_shard_s_call_comes_within_four_ticks_beside_three_other_steps_that_are_due_on_every_tick() {
    let (mut cell, replacements) = two_replacements_requesting();
    cell.fixture.world.faults.unlisted.insert(replacements[1]);
    cell.call_us = half(&cell);
    let early = (0..12).any(|_| requests(&mut cell)[2] > 0);
    assert!(early, "shard 3's replacement sends its request");
    requests(&mut cell);
    cell.fixture.world.faults.unlisted.remove(&replacements[1]);
    let turns: Vec<[usize; 4]> = (0..40).map(|_| requests(&mut cell)).collect();
    for turn in &turns {
        assert_eq!(turn.iter().sum::<usize>(), 1, "{turns:?}");
    }
    assert!(longest_wait(&turns, &[0, 1]) <= 1, "{turns:?}");
    for step in 0..4 {
        assert!(longest_wait(&turns, &[step]) <= 3, "step {step}: {turns:?}");
    }
}

#[test]
fn two_replacements_the_clock_refused_leave_the_attach_steps_their_call() {
    let (mut cell, _) = two_replacements_requesting();
    cell.call_us = half(&cell);
    let (_, outcomes) = cell.tick();
    let late = Some(Verdict::Wait(Reason::Overrun));
    let refused = [3, 4].map(|number| replaced(&outcomes, number).0);
    assert_eq!(refused, [late; 2], "{outcomes:?}");
    cell.call_us = 0;
    let sent = requests(&mut cell);
    assert_eq!(sent[0] + sent[1], 1, "{sent:?}");
    assert_eq!(sent[2] + sent[3], 1, "{sent:?}");
}

#[test]
fn a_marked_step_that_yields_nothing_takes_the_early_turn() {
    let (mut cell, before, _) = two_attaches_requesting();
    lose_volume(&mut cell, &before);
    let receipt = Key::Replacement(shard(3));
    cell.faults.borrow_mut().unwritten.push(receipt);
    cell.run_until(20, |cell| replace_marked(cell, 3));
    (cell.faults.borrow_mut().unwritten).retain(|key| *key != receipt);
    cell.call_us = third(&cell);
    let (_, outcomes) = cell.tick();
    let late = Some(Verdict::Wait(Reason::Overrun));
    assert_eq!(replaced(&outcomes, 3), (late, None), "{outcomes:?}");
    assert!(replace_marked(&cell, 3));
    let (_, outcomes) = cell.tick();
    let created = Some(Replaced::Created(Ok(())));
    assert_eq!(replaced(&outcomes, 3).1, created, "{outcomes:?}");
}

#[test]
fn a_detach_s_request_time_outlasts_the_request_s_return_by_the_settle_and_stuck_times() {
    let mut cell = five_detaches_listed(8);
    let config = cell.bounds.config().clone();
    cell.call_us = config.tick_us / 4;
    cell.tick();
    cell.call_us = 0;
    let entry_us = cell.now_us - config.tick_us;
    let sent: Vec<_> = (cell.zone.detach_turns.iter())
        .filter(|(_, turn)| turn.1 == entry_us)
        .map(|(entry, turn)| (*entry, turn.0))
        .collect();
    assert!(!sent.is_empty());
    relist(&mut cell, |shards| {
        shards.retain(|entry| sent.iter().all(|(_, of)| entry.shard != *of))
    });
    let delisted_us = config.detach_settle_us + config.attach_stuck_us;
    while cell.now_us <= entry_us + delisted_us {
        cell.tick();
    }
    let kept = |cell: &Cell| {
        let turns = &cell.zone.detach_turns;
        (sent.iter())
            .filter(|(entry, _)| turns.contains_key(entry))
            .count()
    };
    assert_eq!(kept(&cell), sent.len());
    cell.tick();
    assert_eq!(kept(&cell), 0);
}

#[test]
fn a_confirmation_that_fails_on_every_tick_leaves_the_other_detaches_the_tick_s_write() {
    let mut config = config_of(8);
    config.detach_settle_us = config.tick_us;
    config.attach_settle_us = config.tick_us;
    config.enroll_inflight_max = 1;
    config.calls_per_tick = 2;
    let wide = config.clone().validate_under_settle_floor(0).unwrap();
    config.writes_per_tick = 1;
    let narrow = config.validate_under_settle_floor(0).unwrap().with_calls(8);
    let mut cell = five_detaches_listed_under(wide.with_calls(8));
    cell.bounds = narrow;
    cell.restart();
    (cell.faults.borrow_mut().unwritten).push(Key::Shard(shard(1)));
    let from = cell.fixture.world.events().len();
    for _ in 0..10 {
        cell.tick();
    }
    let (detaches, _) = calls_since(&cell, from);
    for number in 2..=5 {
        assert!(detaches.contains(&number), "shard {number}: {detaches:?}");
    }
    assert!(!detaches.contains(&1), "{detaches:?}");
}

#[test]
fn a_yielding_step_the_clock_refuses_takes_its_early_turn_within_four_ticks() {
    let (mut cell, before, _) = two_attaches_in(4, |config| {
        config.replacements_inflight_max = 2;
    });
    let receipt = Key::Replacement(shard(3));
    cell.faults.borrow_mut().unwritten.push(receipt);
    for record in &before[2..] {
        lose_volume(&mut cell, record);
    }
    cell.run_until(60, |cell| {
        replace_marked(cell, 3) && replacement_requests(cell, 4) > 0
    });
    (cell.faults.borrow_mut().unwritten).retain(|key| *key != receipt);
    let mut config = cell.bounds.config().clone();
    config.writes_per_tick = 1;
    let narrow = config.validate().unwrap();
    cell.zone.bounds = narrow.clone();
    cell.bounds = narrow;
    cell.call_us = third(&cell);
    let created = Some(Replaced::Created(Ok(())));
    let mut turns = Vec::new();
    for _ in 0..4 {
        let marked = replace_marked(&cell, 3);
        let (_, outcomes) = cell.tick();
        turns.push((marked, replaced(&outcomes, 3), replaced(&outcomes, 4).0));
    }
    assert!(turns[0].0, "{turns:?}");
    let sent = turns.iter().position(|(_, third, _)| third.1 == created);
    let sent = sent.unwrap_or_else(|| panic!("no create in four ticks: {turns:?}"));
    assert!(sent > 0, "{turns:?}");
    let overrun = (Some(Verdict::Wait(Reason::Overrun)), None);
    for (marked, third, _) in &turns[..sent] {
        assert!(*marked && *third == overrun, "{turns:?}");
    }
    assert!(turns[sent].0, "{turns:?}");
}

#[test]
fn a_write_back_that_failed_once_takes_the_write_that_the_tick_s_steps_leave() {
    let mut config = config_of(8);
    config.detach_settle_us = config.tick_us;
    config.attach_settle_us = config.tick_us;
    config.enroll_inflight_max = 1;
    config.calls_per_tick = 2;
    let wide = config.clone().validate_under_settle_floor(0).unwrap();
    config.writes_per_tick = 1;
    let narrow = config.validate_under_settle_floor(0).unwrap().with_calls(8);
    let mut cell = five_detaches_listed_under(wide.with_calls(8));
    cell.bounds = narrow;
    cell.restart();
    (cell.faults.borrow_mut().unwritten).push(Key::Shard(shard(1)));
    cell.fixture.world.faults.unlisted.insert(volume(5));
    let failed = (0..10).any(|_| {
        cell.tick();
        !cell.zone.retried.is_empty()
    });
    assert!(failed, "shard 1's write-back fails once");
    cell.faults.borrow_mut().unwritten.clear();
    let from = cell.fixture.world.events().len();
    for _ in 0..12 {
        cell.tick();
    }
    let (detaches, _) = calls_since(&cell, from);
    for number in 1..=4 {
        assert!(detaches.contains(&number), "shard {number}: {detaches:?}");
    }
    assert!(!detaches.contains(&5), "{detaches:?}");
}

#[test]
fn a_write_back_whose_store_answers_again_goes_ahead_of_a_write_that_fails_on_every_tick() {
    let mut config = config_of(8);
    config.detach_settle_us = config.tick_us;
    config.attach_settle_us = config.tick_us;
    config.enroll_inflight_max = 1;
    config.calls_per_tick = 2;
    let wide = config.clone().validate_under_settle_floor(0).unwrap();
    config.writes_per_tick = 1;
    let narrow = config.validate_under_settle_floor(0).unwrap().with_calls(8);
    let mut cell = five_detaches_listed_under(wide.with_calls(8));
    cell.bounds = narrow;
    cell.restart();
    let record = Key::Shard(shard(1));
    cell.faults.borrow_mut().unwritten.push(record);
    let from = cell.fixture.world.events().len();
    cell.run_until(20, |cell| {
        let (detaches, _) = calls_since(cell, from);
        (2..=5).all(|number| detaches.contains(&number))
    });
    assert!(cell.zone.retried.contains_key(&(shard(1), volume(1))));
    let other = cell.shard(2);
    lose_volume(&mut cell, &other);
    let receipt = Key::Replacement(shard(2));
    cell.faults.borrow_mut().unwritten.push(receipt);
    let unknown = Some(Verdict::Wait(Reason::Unknown));
    let issue = |outcomes: &[Outcome]| replace_of(outcomes, 2).map(|step| step.verdict);
    let failing = (0..20).any(|_| issue(&cell.tick().1) == unknown);
    assert!(failing, "shard 2's issue write fails");
    (cell.faults.borrow_mut().unwritten).retain(|key| *key != record);
    let from = cell.fixture.world.events().len();
    let mut issues = Vec::new();
    for _ in 0..6 {
        issues.push(issue(&cell.tick().1));
    }
    let (detaches, _) = calls_since(&cell, from);
    assert!(detaches.contains(&1), "{detaches:?}: {issues:?}");
    assert!(issues.contains(&unknown), "{issues:?}");
}

#[test]
fn two_failing_write_backs_of_shards_the_directory_omits_in_turn_leave_a_third_its_write() {
    let mut config = config_of(8);
    config.detach_settle_us = config.tick_us;
    config.attach_settle_us = config.tick_us;
    config.enroll_inflight_max = 1;
    config.calls_per_tick = 2;
    let wide = config.clone().validate_under_settle_floor(0).unwrap();
    config.writes_per_tick = 1;
    let narrow = config.validate_under_settle_floor(0).unwrap().with_calls(8);
    let mut cell = five_detaches_listed_under(wide.with_calls(8));
    cell.bounds = narrow;
    cell.restart();
    let failing = [1, 2].map(|number| Key::Shard(shard(number)));
    cell.faults.borrow_mut().unwritten.extend(failing);
    let listed = cell.fixture.listing.clone().unwrap().shards;
    let from = cell.fixture.world.events().len();
    for tick in 0..16 {
        let omitted = shard(1 + tick % 2);
        relist(&mut cell, |shards| {
            *shards = listed.clone();
            shards.retain(|entry| entry.shard != omitted);
        });
        cell.tick();
    }
    let (detaches, _) = calls_since(&cell, from);
    for number in 3..=5 {
        assert!(detaches.contains(&number), "shard {number}: {detaches:?}");
    }
    assert!(
        !detaches.contains(&1) && !detaches.contains(&2),
        "{detaches:?}"
    );
}

#[test]
fn two_requests_of_one_actuation_rank_by_plan_order_whichever_returned_first() {
    let (mut cell, _, _) = two_attaches_in(3, |config| config.attach_settle_us = 1);
    let both = cell.bounds.clone();
    let one = both.clone().with_calls(1);
    let turn = |cell: &mut Cell, bounds: &ZoneBounds| {
        cell.zone.bounds = bounds.clone();
        cell.bounds = bounds.clone();
        let (_, outcomes) = cell.tick();
        [sent(&outcomes, 1), sent(&outcomes, 2)]
    };
    cell.call_us = S;
    assert_eq!(turn(&mut cell, &both), [1, 1]);
    assert_eq!(turn(&mut cell, &one), [1, 0]);
    let from = cell.attach_calls().len();
    assert_eq!(turn(&mut cell, &both), [1, 1]);
    let order: Vec<_> = (cell.attach_calls()[from..].iter())
        .map(|(sent, _)| *sent)
        .collect();
    assert_eq!(order, [volume(2), volume(1)]);
    assert_eq!(turn(&mut cell, &one), [1, 0]);
}

#[test]
fn a_fresh_need_the_census_refuses_yields_its_failing_write_to_the_shard_that_enrolls() {
    let refused = (ShardState::NoCandidate, Some(Blocker::CensusFull));
    let reserving =
        |step: &Step| matches!(step, Step::Reserve { shard: at, .. } if *at == shard(1));
    let verdict = |outcomes: &[Outcome], wanted: &dyn Fn(&Step) -> bool| {
        let ran = outcomes.iter().find(|outcome| wanted(&outcome.step));
        ran.map(|outcome| outcome.verdict)
    };
    let failing = |cell: &mut Cell| {
        let survey = cell.survey();
        let ends = survey.plan().steps.iter().any(ending);
        cell.faults.borrow_mut().unread = ends.then_some(Key::Volume(volume(2)));
        let outcomes = cell.actuate(&survey);
        cell.faults.borrow_mut().unread = None;
        cell.after_actuate();
        (survey, outcomes)
    };
    for units in [1, 2] {
        let mut config = config_of(8);
        config.population_cap = 1;
        config.enroll_inflight_max = units;
        config.writes_per_tick = 1;
        let mut cell = Cell::with(8, 2, true, config.validate().unwrap());
        cell.fixture.waiting = true;
        let third = record_on(&cell, 2, crate::failover::sim::host(8));
        cell.lose(third.get());
        for number in [1, 2] {
            cell.lose(cell.shard(number).owner.get());
        }
        let planned = (0..40).find_map(|_| {
            let (survey, outcomes) = failing(&mut cell);
            let reserves = survey.plan().steps.iter().any(reserving);
            reserves.then_some((survey, outcomes))
        });
        let (survey, outcomes) = planned.expect("shard 1's reservation is planned");
        assert_eq!(state_of(survey.plan(), 2), refused, "units {units}");
        let first = (verdict(&outcomes, &ending), verdict(&outcomes, &reserving));
        let tried = (
            Some(Verdict::Wait(Reason::Store)),
            Some(Verdict::Wait(Reason::Budget)),
        );
        assert_eq!(first, tried, "units {units}: the end takes the first write");
        let (survey, outcomes) = failing(&mut cell);
        assert_eq!(state_of(survey.plan(), 2), refused, "units {units}");
        let second = (verdict(&outcomes, &ending), verdict(&outcomes, &reserving));
        let yielded = (Some(Verdict::Wait(Reason::Budget)), Some(Verdict::Advance));
        assert_eq!(second, yielded, "units {units}: the end yields its turn");
        for _ in 0..12 {
            if cell.shard(1).standby.is_some() {
                break;
            }
            failing(&mut cell);
        }
        assert!(cell.shard(1).standby.is_some(), "units {units}");
        assert!(!cell.volume(2).ended(third), "units {units}: the end fails");
    }
}
