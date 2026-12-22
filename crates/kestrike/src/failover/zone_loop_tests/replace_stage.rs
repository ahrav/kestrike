//! In `zone_loop::replace`, shard 1's `Replace` verdict changes from the expected wait to `Alarm(Fence)` when its
//! loss stage reaches `ZoneBounds::fence_us`.

use crate::failover::attachments::InstanceId;
use crate::failover::loss::Phase;
use crate::failover::records::{ERA, EventKind, Host, ShardRecord, VolumeId, VolumeState};
use crate::failover::zone_loop::actuate::{Outcome, Reason, Verdict};
use crate::failover::zone_loop::plan::{Step, Survey};

use super::super::actuate::{Cell, plant_record, shard};
use super::super::observe::{S, error, in_use};
use super::super::turns::replace_of;
use super::super::world::Event;
use super::{FLIP_TICKS, flipped, lost_zone, named, receipt, warning};

const TICK_US: u64 = 10 * S;

/// `Turn` records the tick's start time, shard 1's `Replace` verdict, and the volume IDs requested for detach
/// during the tick.
struct Turn {
    at: u64,
    verdict: Option<Verdict>,
    detached: Vec<VolumeId>,
}

fn turn(cell: &mut Cell) -> Turn {
    let (at, from) = (cell.now_us, cell.fixture.world.events().len());
    let (_, outcomes) = cell.tick();
    turned(cell, (at, from), &outcomes)
}

fn turned(cell: &Cell, (at, from): (u64, usize), outcomes: &[Outcome]) -> Turn {
    let events = cell.fixture.world.events();
    let detached = events[from..].iter().filter_map(|event| match *event {
        Event::Detach(volume, _) => Some(volume),
        _ => None,
    });
    Turn {
        at,
        verdict: replace_of(outcomes, 1).map(|step| step.verdict),
        detached: detached.collect(),
    }
}

fn listed(cell: &Cell, volume: VolumeId) -> Vec<String> {
    let rows = cell.fixture.world.volumes.iter();
    let row = rows.clone().find(|row| row.volume == volume).unwrap();
    row.attachments.clone()
}

fn clean(cell: &mut Cell, volume: VolumeId) {
    for id in listed(cell, volume) {
        let instance = InstanceId::new(&id).expect("a listed instance");
        cell.fixture.world.detach(volume, instance);
    }
    assert!(listed(cell, volume).is_empty());
}

/// `created` returns the volume ID and start time of the first tick it observes ending with shard 1's receipt in
/// `Phase::Created` for `attempt`.
fn created(cell: &mut Cell, attempt: u32) -> (VolumeId, u64) {
    for _ in 0..FLIP_TICKS {
        let at = cell.now_us;
        turn(cell);
        let Some(held) = receipt(cell, 1) else {
            continue;
        };
        if let (true, Phase::Created(volume)) = (held.attempt == attempt, held.phase) {
            return (volume, at);
        }
    }
    panic!("no spare of attempt {attempt} within {FLIP_TICKS} ticks");
}

fn stage_bound(cell: &Cell) -> u64 {
    let from = cell
        .zone
        .stage_from(shard(1))
        .expect("the loop counts shard 1's loss stage");
    from + cell.bounds.fence_us()
}

/// Runs `step` through `last` and asserts `waits` ahead of `bound` and `Alarm(Fence)` from `bound` on. Each turn
/// keeps the displaced volume's detach requests at zero and `flipped(cell, lost)` false. `alarms_through` returns
/// the number of alarm turns.
fn alarms_through(
    cell: &mut Cell,
    lost: &ShardRecord,
    (bound, last): (u64, u64),
    waits: Verdict,
    mut step: impl FnMut(&mut Cell) -> Turn,
) -> usize {
    let mut alarms = 0;
    while cell.now_us <= last {
        let waited = step(cell);
        let expected = match waited.at >= bound {
            true => Verdict::Alarm(Reason::Fence),
            false => waits,
        };
        assert_eq!(waited.verdict, Some(expected), "{} {bound}", waited.at);
        assert!(!waited.detached.contains(&lost.active), "{}", waited.at);
        assert!(!flipped(cell, lost), "{}", waited.at);
        alarms += usize::from(expected == Verdict::Alarm(Reason::Fence));
    }
    alarms
}

#[test]
fn a_wait_ahead_of_the_fence_over_a_clean_listing_at_every_survey_alarms_fence_at_the_stage_s_bound()
 {
    let (mut cell, lost) = lost_zone();
    let spare = named(&mut cell);
    clean(&mut cell, lost.active);
    for _ in 0..FLIP_TICKS {
        if cell.zone.fence_from(shard(1)).is_some() {
            break;
        }
        turn(&mut cell);
    }
    let fenced = cell
        .zone
        .fence_from(shard(1))
        .expect("the loop holds the fence");
    cell.fixture.world.volume(spare, warning());
    let bound = stage_bound(&cell);
    let fence_bound = fenced + cell.bounds.fence_us();
    assert!(bound < fence_bound, "{bound} {fence_bound}");
    let unhealthy = Verdict::Wait(Reason::Unhealthy);
    let through = (bound, fence_bound + TICK_US);
    let alarms = alarms_through(&mut cell, &lost, through, unhealthy, |cell| {
        assert_eq!(listed(cell, lost.active), Vec::<String>::new());
        turn(cell)
    });
    assert!(alarms > 2, "{alarms}");
    assert_eq!(cell.zone.fence_from(shard(1)), Some(fenced));
}

#[test]
fn a_loop_that_holds_no_fence_after_an_abandon_alarms_fence_at_the_next_stage_s_bound() {
    let (mut cell, lost) = lost_zone();
    let spare = named(&mut cell);
    cell.fixture.world.volume(spare, error());
    let (next, at) = created(&mut cell, 2);
    cell.fixture.world.volume(next, warning());
    assert_eq!(cell.zone.stage_from(shard(1)), Some(at));
    assert_ne!(cell.zone.fence_attempt(shard(1)), Some(2));
    let bound = stage_bound(&cell);
    let unhealthy = Verdict::Wait(Reason::Unhealthy);
    let alarms = alarms_through(
        &mut cell,
        &lost,
        (bound, bound + TICK_US),
        unhealthy,
        |cell| {
            let waited = turn(cell);
            assert_ne!(cell.zone.fence_attempt(shard(1)), Some(2), "{}", waited.at);
            waited
        },
    );
    assert_eq!(alarms, 2);
}

#[test]
fn a_planned_host_that_moved_at_every_survey_alarms_fence_at_the_stage_s_bound() {
    let (mut cell, lost) = lost_zone();
    let (replacement, at) = created(&mut cell, 1);
    assert_eq!(cell.zone.stage_from(shard(1)), Some(at));
    let bound = stage_bound(&cell);
    let moved = Verdict::Wait(Reason::Moved);
    let alarms = alarms_through(&mut cell, &lost, (bound, bound + TICK_US), moved, |cell| {
        moved_host(cell, replacement)
    });
    assert_eq!(alarms, 2);
    assert_eq!(cell.shard(1).spare, None);
}

fn moved_host(cell: &mut Cell, volume: VolumeId) -> Turn {
    plant_record(cell, volume, |held| {
        held.state = VolumeState::Provisioning;
        held.events.clear();
        held.next = 0;
    });
    let (at, from) = (cell.now_us, cell.fixture.world.events().len());
    let survey = cell.survey();
    let planned = planned_host(&survey);
    let hosts = (1..=cell.fixture.hosts).map(crate::failover::sim::host);
    let other = hosts.filter(|host| Some(*host) != planned).min().unwrap();
    plant_record(cell, volume, |held| {
        held.state = VolumeState::Fresh;
        held.push(EventKind::Attach, other, ERA);
    });
    let outcomes = cell.actuate(&survey);
    cell.after_actuate();
    turned(cell, (at, from), &outcomes)
}

fn planned_host(survey: &Survey) -> Option<Host> {
    let replace = |step: &Step| match *step {
        Step::Replace {
            shard: at, host, ..
        } if at == shard(1) => Some(host),
        _ => None,
    };
    survey.plan().steps.iter().find_map(replace).flatten()
}

#[test]
fn a_stage_that_ends_by_its_flip_ahead_of_the_bound_raises_no_fence_alarm() {
    let (mut cell, lost) = lost_zone();
    let spare = named(&mut cell);
    clean(&mut cell, lost.active);
    cell.fixture.world.volume(spare, warning());
    let bound = stage_bound(&cell);
    for _ in 0..5 {
        let waited = turn(&mut cell);
        let unhealthy = Some(Verdict::Wait(Reason::Unhealthy));
        assert_eq!(waited.verdict, unhealthy, "{}", waited.at);
    }
    cell.fixture.world.volume(spare, in_use());
    let mut flip = None;
    for _ in 0..FLIP_TICKS {
        let waited = turn(&mut cell);
        let fence = Some(Verdict::Alarm(Reason::Fence));
        assert_ne!(waited.verdict, fence, "{}", waited.at);
        if flipped(&cell, &lost) {
            flip = Some(waited.at);
            break;
        }
    }
    let flip = flip.expect("the flip");
    assert!(flip < bound, "{flip} {bound}");
    turn(&mut cell);
    assert_eq!(cell.zone.stage_from(shard(1)), None);
}

#[test]
fn an_unconfirmed_wait_behind_an_unnamed_created_spare_alarms_fence_at_the_stage_s_bound() {
    let (mut cell, lost) = lost_zone();
    created(&mut cell, 1);
    cell.fixture.world.volume(lost.active, in_use());
    let bound = stage_bound(&cell);
    let unconfirmed = Verdict::Wait(Reason::Unconfirmed);
    let through = (bound, bound + 3 * TICK_US);
    let alarms = alarms_through(&mut cell, &lost, through, unconfirmed, |cell| {
        assert_eq!(cell.shard(1).spare, None, "the spare stays unnamed");
        assert_eq!(
            cell.zone.fence_from(shard(1)),
            None,
            "the loop holds no fence"
        );
        turn(cell)
    });
    assert!(alarms > 2, "{alarms}");
}
