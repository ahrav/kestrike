//! An owner's end needs a standby's refusal with an age. A further host's end behind the owner's mark needs the
//! refusal alone.

use crate::failover::records::{Host, ShardRecord};
use crate::failover::report::{RecoveryCheck, VolumeEntry};
use crate::failover::zone_loop::actuate::{Outcome, Reason, Verdict};
use crate::failover::zone_loop::evidence::HostEvidence;
use crate::failover::zone_loop::plan::Step;
use crate::net::ownership::ActivatedEpoch;
use crate::storage::store::Key;

use super::actuate::Cell;
use super::observe::S;
use super::takeover_fence::{
    FRESH_US, advanced_end, alarmed, detach_calls, fenced_cell, fenced_under, free_host,
    nominated_tick, nomination, owner_step, plans_end, verdict_of,
};
use super::takeover_set::{attach, marked_owner};

const TICK: u64 = 10 * S;
const WINDOW: u64 = S;

fn cell() -> (Cell, Host, Host) {
    let (cell, owner) = fenced_cell();
    let standby = cell.shard(1).standby.unwrap();
    let bounds = &cell.bounds;
    assert_eq!(bounds.config().tick_us, TICK);
    assert_eq!(bounds.silent_us(), 60 * S);
    (cell, owner, standby)
}

#[test]
fn a_refusal_sealed_with_no_age_sends_no_end_of_a_live_owner_on_any_tick() {
    let (mut cell, owner, standby) = cell();
    let seq = cell.volume(1).live(owner).unwrap();
    for tick in 0..8 {
        let (survey, outcomes) = nominated_tick(&mut cell, standby, None);
        assert_eq!(verdict_of(&survey, owner), HostEvidence::Live, "{tick}");
        assert_eq!(verdict_of(&survey, standby), HostEvidence::Live, "{tick}");
        assert!(!plans_end(&survey, owner), "tick {tick}: an End");
        assert!(!outcomes.iter().any(owner_step(owner)), "tick {tick}");
    }
    assert_eq!(cell.volume(1).live(owner), Some(seq));
    cell.clean();
}

#[test]
fn an_end_held_back_on_its_nomination_s_tick_stays_back_once_the_nomination_ends() {
    let (mut cell, owner, standby) = cell();
    let seq = cell.volume(1).live(owner).unwrap();
    cell.ends = false;
    let (survey, _) = nominated_tick(&mut cell, standby, Some(WINDOW));
    assert!(plans_end(&survey, owner), "the nomination's own tick");
    cell.ends = true;
    for tick in 1..8 {
        let (survey, outcomes) = nominated_tick(&mut cell, standby, None);
        assert!(!plans_end(&survey, owner), "tick {tick}");
        assert!(!outcomes.iter().any(owner_step(owner)), "tick {tick}");
    }
    assert_eq!(cell.volume(1).live(owner), Some(seq));
    cell.clean();
}

#[test]
fn an_owner_that_stays_silent_is_ended_on_the_nomination_s_tick_and_behind_a_late_report() {
    for windows in [1, 3, 5, 7, 9, 11, 13] {
        let age_us = Some(windows * WINDOW);
        for late in 0..=3 {
            let (mut cell, owner, standby) = cell();
            cell.lose(owner.get());
            let row = format!("sealed at {age_us:?}, {late} ticks late");
            cell.ends = late == 0;
            let (survey, mut outcomes) = nominated_tick(&mut cell, standby, age_us);
            assert!(plans_end(&survey, owner), "{row}: the first tick");
            cell.silent.push(standby.get());
            for tick in 1..=late {
                assert!(!outcomes.iter().any(advanced_end(owner)), "{row}");
                cell.ends = tick == late;
                let (survey, next) = cell.tick();
                let read = verdict_of(&survey, standby);
                assert_eq!(read, HostEvidence::Live, "{row}: tick {tick}");
                assert!(plans_end(&survey, owner), "{row}: tick {tick}");
                outcomes = next;
            }
            assert!(outcomes.iter().any(advanced_end(owner)), "{row}");
            assert!(cell.volume(1).ended(owner), "{row}");
            assert_eq!(detach_calls(&cell, owner), 0, "{row}");
            cell.clean();
        }
    }
}

fn raise(cell: &Cell) {
    let mut client = super::actuate::owner(cell.store());
    let key = Key::Shard(cell.shard(1).shard);
    let read = client.read::<ShardRecord>(key).unwrap();
    client.bump(&read).unwrap();
    assert_eq!(cell.shard(1).attempts, read.value().attempts + 1);
}

#[test]
fn a_raise_between_the_plan_and_the_end_keeps_the_owner_and_no_later_tick_ends_him() {
    let (mut cell, owner, standby) = cell();
    let entry = nomination(&cell, FRESH_US);
    let nominate = |cell: &mut Cell| {
        cell.survey_of(|number| match number == standby.get() {
            true => vec![entry],
            false => Vec::new(),
        })
    };
    let survey = nominate(&mut cell);
    assert!(plans_end(&survey, owner), "the plan ahead of the raise");
    raise(&cell);
    let (raised, held) = (cell.shard(1), cell.volume(1));
    let outcomes = cell.actuate(&survey);
    cell.after_actuate();
    let waits = |of: &Outcome| {
        let end = matches!(of.step, Step::End { host, .. } if host == owner);
        end && of.verdict == Verdict::Wait(Reason::Moved)
    };
    assert!(outcomes.iter().any(waits), "{outcomes:?}");
    for tick in 0..8 {
        let survey = nominate(&mut cell);
        assert!(!plans_end(&survey, owner), "tick {tick}");
        let outcomes = cell.actuate(&survey);
        cell.after_actuate();
        assert!(!outcomes.iter().any(owner_step(owner)), "tick {tick}");
    }
    assert_eq!((cell.shard(1), cell.volume(1)), (raised, held));
    cell.clean();
}

fn fence_alarms(ages: impl Fn(usize) -> Option<u64>) -> (Vec<usize>, bool) {
    let mut config = super::config::config_of(8);
    config.silent_periods = 50;
    config.detach_settle_us = 131 * S;
    let bounds = config.validate().unwrap();
    assert!(bounds.fence_us() + TICK + WINDOW < bounds.silent_us());
    let (mut cell, owner) = fenced_under(bounds);
    let standby = cell.shard(1).standby.unwrap();
    cell.ends = false;
    let mut alarms = Vec::new();
    for tick in 0..50 {
        let (_, outcomes) = nominated_tick(&mut cell, standby, ages(tick));
        if outcomes.iter().any(alarmed(owner, Reason::Fence)) {
            alarms.push(tick);
        }
    }
    let live = cell.volume(1).live(owner).is_some();
    (alarms, live)
}

#[test]
fn a_nomination_that_ended_leaves_no_end_awaited_under_a_fence_bound_below_the_silent_window() {
    let (ended, live) = fence_alarms(|tick| (tick == 0).then_some(WINDOW));
    assert_eq!((ended, live), (Vec::new(), true), "one attempt, then none");
    let (standing, live) = fence_alarms(|_| Some(WINDOW));
    assert!(live, "the withheld End");
    assert_eq!(standing.first(), Some(&40), "a standing nomination");
}

fn ended_owner() -> (Cell, Host, Host) {
    let (mut cell, owner, standby) = cell();
    cell.drops = false;
    cell.lose(owner.get());
    nominated_tick(&mut cell, standby, Some(WINDOW));
    let held = cell.volume(1);
    assert!(held.ended(owner) && held.deposed(owner).is_none());
    (cell, owner, standby)
}

fn marked_at_the_third_host_s_end(
    (mut cell, owner, standby): (Cell, Host, Host),
    age_us: Option<u64>,
) -> bool {
    let third = free_host(&cell, &[]);
    attach(&mut cell, third);
    let row = format!("a refusal of age {age_us:?}");
    let (mut marked, mut alarms) = (Vec::new(), 0);
    for _ in 0..120 {
        let (_, outcomes) = nominated_tick(&mut cell, standby, age_us);
        if outcomes.iter().any(advanced_end(third)) {
            marked.push(cell.volume(1).deposed(owner).is_some());
        }
        alarms += usize::from(outcomes.iter().any(alarmed(third, Reason::Fence)));
    }
    assert_eq!((marked.len(), alarms), (1, 0), "{row}");
    let held = cell.volume(1);
    assert!(held.fenced(third) && held.deposed(owner).is_some(), "{row}");
    cell.clean();
    marked[0]
}

const REFUSALS: [Option<u64>; 3] = [None, Some(5 * WINDOW), Some(61 * S)];

#[test]
fn a_third_host_behind_the_owner_s_mark_is_ended_and_marked_with_no_standing_nomination() {
    for age_us in REFUSALS {
        let marked = marked_at_the_third_host_s_end(marked_owner(), age_us);
        assert!(marked, "a refusal of age {age_us:?}");
    }
}

#[test]
fn a_third_host_is_ended_ahead_of_the_mark_of_an_ended_owner_with_no_standing_nomination() {
    for age_us in REFUSALS {
        let marked = marked_at_the_third_host_s_end(ended_owner(), age_us);
        assert!(!marked, "a refusal of age {age_us:?}");
    }
}

#[test]
fn a_third_host_keeps_its_attach_without_a_refusal_at_the_present_tenure_in_a_measured_report() {
    let other = |change: fn(&mut VolumeEntry)| {
        move |cell: &Cell| {
            let mut entry = nomination(cell, FRESH_US);
            change(&mut entry);
            vec![entry]
        }
    };
    type Entries<'a> = (&'a str, Box<dyn Fn(&Cell) -> Vec<VolumeEntry>>);
    let earlier = |entry: &mut VolumeEntry| {
        let (generation, epoch) = entry.tenure.unwrap();
        let epoch = ActivatedEpoch::new(epoch.get() - 2).unwrap();
        assert!(epoch.is_activated());
        entry.tenure = Some((generation, epoch));
    };
    let rows: [Entries<'_>; 4] = [
        ("no entry", Box::new(|_| Vec::new())),
        ("an earlier attempt", Box::new(other(earlier))),
        (
            "another check",
            Box::new(other(|entry| {
                entry.recovery.check = Some(RecoveryCheck::Preempt);
            })),
        ),
        (
            "a standby not named at its seal",
            Box::new(other(|entry| entry.named = Some(false))),
        ),
    ];
    for marked in [true, false] {
        let (mut cell, owner, standby) = match marked {
            true => marked_owner(),
            false => ended_owner(),
        };
        let third = free_host(&cell, &[]);
        attach(&mut cell, third);
        raise(&cell);
        for (row, entries) in &rows {
            let row = format!("the owner marked {marked}: {row}");
            for _ in 0..4 {
                let entries = entries(&cell);
                let survey = cell.survey_of(|number| match number == standby.get() {
                    true => entries.clone(),
                    false => Vec::new(),
                });
                assert!(!plans_end(&survey, third), "{row}");
                cell.actuate(&survey);
                cell.after_actuate();
            }
        }
        let row = format!("the owner marked {marked}");
        let nominate = |cell: &mut Cell| nominated_tick(cell, standby, None).0;
        cell.ends = false;
        let measured = nominate(&mut cell);
        assert!(plans_end(&measured, third), "{row}: a measured report");
        cell.silent.push(standby.get());
        let kept = cell.fixture.world.reports.remove(&standby).unwrap();
        let unread = nominate(&mut cell);
        assert_eq!(verdict_of(&unread, standby), HostEvidence::Live);
        assert!(!plans_end(&unread, third), "{row}: an unmeasured report");
        cell.fixture.world.reports.insert(standby, kept);
        let again = nominate(&mut cell);
        assert_eq!(verdict_of(&again, standby), HostEvidence::Live);
        assert!(!plans_end(&again, third), "{row}: the same report again");
        assert_eq!(cell.volume(1).deposed(owner).is_some(), marked, "{row}");
    }
}
