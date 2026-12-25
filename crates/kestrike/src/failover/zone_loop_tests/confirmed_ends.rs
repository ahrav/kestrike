//! A shard write-back advances the version even when the record is unchanged, so the parked flip fails its
//! `Write::Exact` condition on release.

use crate::failover::flip::flipped;
use crate::failover::records::{EventKind, Host, Record, ShardRecord, VolumeId};
use crate::failover::sim::host;
use crate::failover::zone_loop::actuate::{Outcome, Reason, Reclaim, Verdict};
use crate::failover::zone_loop::plan::{Step, Survey};
use crate::storage::store::sim::Arm;
use crate::storage::store::{Key, Outcome as Written, Refusal, Store, Write};

use super::actuate::{Cell, Site, reconciler_client, shard};
use super::config::config_of;
use super::directory::instance;
use super::observe::volume;
use super::reclaim::{plant_entry, record_entry};
use super::takeover_fence::{FRESH_US, fenced_cell, marked, nomination};
use super::world::Event;

fn tenure() -> Key {
    Key::Shard(shard(1))
}

fn end(host: Host) -> Step {
    let shard = shard(1);
    Step::End {
        shard,
        host,
        fenced: false,
    }
}

fn detach(host: Host) -> Step {
    let shard = shard(1);
    Step::Detach { shard, host }
}

fn detached(host: Host) -> Event {
    Event::Detach(volume(1), instance(host.get()))
}

fn park_flip(cell: &Cell) {
    let spare = VolumeId::new("vol-0f00000000000000f").unwrap();
    let named = ShardRecord {
        spare: Some((spare, host(2))),
        ..cell.shard(1)
    };
    let mut store = cell.store().clone();
    let expect = store.0.borrow().current(&tenure()).unwrap().version;
    let value = flipped(&named).unwrap().encode();
    store.schedule(Arm::Hold);
    let parked = store.write(&tenure(), &Write::Exact { expect, value });
    assert_eq!(parked, Written::Unknown);
}

fn refuses_the_parked_flip(cell: &Cell) {
    let released = cell.store().release();
    assert_eq!(released, [Written::NotCommitted(Refusal::Condition)]);
    assert_eq!(cell.shard(1).active, volume(1));
}

fn peer_writes_the_shard_first(cell: &Cell) {
    let store = cell.store().clone();
    let peer = move || {
        let mut peer = reconciler_client(&store);
        let read = peer.read::<ShardRecord>(tenure()).unwrap();
        peer.replace(&read, *read.value()).unwrap();
    };
    *cell.hook.borrow_mut() = Some((tenure(), Box::new(peer)));
}

fn planned_end() -> (Cell, Host, Survey) {
    let mut cell = Cell::new(6, 1);
    cell.run_until(40, Cell::designated);
    let third = record_entry(&cell, host(5));
    cell.fixture.world.attach(volume(1), instance(5));
    cell.lose(5);
    let survey = cell.planned(|step| *step == end(third));
    (cell, third, survey)
}

fn step_of(outcomes: &[Outcome], step: Step) -> Outcome {
    *outcomes.iter().find(|held| held.step == step).unwrap()
}

fn writes_and_detaches(cell: &Cell, from: usize) -> Vec<Event> {
    let events = cell.fixture.world.events();
    let kept =
        |event: &&Event| **event == Event::Write(tenure()) || matches!(event, Event::Detach(..));
    events[from..].iter().filter(kept).copied().collect()
}

fn detach_tick(cell: &mut Cell, of: Host) -> (Vec<Event>, Outcome) {
    for _ in 0..10 {
        let from = cell.fixture.world.events().len();
        let (_, outcomes) = cell.tick();
        if let Some(outcome) = outcomes.iter().find(|held| held.step == detach(of)) {
            return (writes_and_detaches(cell, from), *outcome);
        }
    }
    panic!("no tick plans the detach");
}

#[test]
fn a_restart_between_an_ends_two_writes_writes_the_shard_back_ahead_of_the_detach() {
    let (mut cell, third, survey) = planned_end();
    park_flip(&cell);
    let effects = cell.faults.borrow().effects();
    cell.faults.borrow_mut().at = Some((effects + 1, Arm::Timeout { commit: false }));
    let ended = step_of(&cell.actuate(&survey), end(third)).verdict;
    assert_eq!(ended, Verdict::Wait(Reason::Unknown));
    let cut = cell.faults.borrow().sites[effects..effects + 2].to_vec();
    let volume_write = Site::Write(Key::Volume(volume(1)));
    assert_eq!(cut, [volume_write, Site::Write(tenure())]);
    assert!(cell.volume(1).ended(third));
    cell.after_actuate();
    assert_eq!(cell.restarts, 1);
    let (seen, outcome) = detach_tick(&mut cell, third);
    assert_eq!(outcome.reclaim, Some(Reclaim::DetachRequested));
    assert_eq!(seen, [Event::Write(tenure()), detached(third)]);
    refuses_the_parked_flip(&cell);
    cell.clean();
}

#[test]
fn a_detach_behind_a_refused_end_writes_the_shard_back_and_behind_a_returned_end_writes_nothing() {
    for refused in [false, true] {
        let (mut cell, third, survey) = planned_end();
        match refused {
            true => peer_writes_the_shard_first(&cell),
            false => park_flip(&cell),
        }
        let ended = step_of(&cell.actuate(&survey), end(third)).verdict;
        let (verdict, expected) = match refused {
            true => (
                Verdict::Wait(Reason::Moved),
                vec![Event::Write(tenure()), detached(third)],
            ),
            false => (Verdict::Advance, vec![detached(third)]),
        };
        assert_eq!(ended, verdict, "refused {refused}");
        assert!(cell.volume(1).ended(third), "refused {refused}");
        if refused {
            park_flip(&cell);
        }
        cell.after_actuate();
        let (seen, _) = detach_tick(&mut cell, third);
        assert_eq!(seen, expected, "refused {refused}");
        refuses_the_parked_flip(&cell);
        cell.clean();
    }
}

#[test]
fn one_write_back_confirms_every_ended_entry_the_survey_shows() {
    let mut cell = Cell::new(6, 1);
    cell.run_until(40, Cell::designated);
    let ended = [(); 2].map(|()| plant_entry(&cell, EventKind::Ended));
    for host in ended {
        cell.fixture.world.attach(volume(1), instance(host.get()));
    }
    cell.restart();
    park_flip(&cell);
    let from = cell.fixture.world.events().len();
    drop(detach_tick(&mut cell, ended[0]));
    let seen = writes_and_detaches(&cell, from);
    assert_eq!(seen.len(), 3, "{seen:?}");
    assert_eq!(seen[0], Event::Write(tenure()));
    assert!(ended.iter().all(|host| seen.contains(&detached(*host))));
    refuses_the_parked_flip(&cell);
}

#[test]
fn an_unconfirmed_detach_waits_where_no_write_is_left_or_the_write_back_is_refused() {
    for moved in [false, true] {
        let mut config = config_of(8);
        config.writes_per_tick = 1;
        let mut cell = Cell::with(6, 1, true, config.validate().unwrap());
        cell.run_until(60, Cell::designated);
        let ended = plant_entry(&cell, EventKind::Ended);
        let live = plant_entry(&cell, EventKind::Attach);
        for host in [ended, live] {
            cell.fixture.world.attach(volume(1), instance(host.get()));
        }
        cell.restart();
        let mut survey = cell.survey();
        let (steps, reason) = match moved {
            true => (vec![detach(ended)], Reason::Moved),
            false => (vec![end(live), detach(ended)], Reason::Budget),
        };
        if moved {
            peer_writes_the_shard_first(&cell);
        }
        survey.edit().plan.steps = steps;
        let from = cell.fixture.world.events().len();
        let held = step_of(&cell.actuate(&survey), detach(ended)).verdict;
        assert_eq!(held, Verdict::Wait(reason), "moved {moved}");
        let seen = writes_and_detaches(&cell, from);
        assert!(!seen.contains(&detached(ended)), "moved {moved}: {seen:?}");
        cell.after_actuate();
        let (seen, _) = detach_tick(&mut cell, ended);
        let at = |event: Event| seen.iter().position(|held| *held == event);
        let (wrote, sent) = (at(Event::Write(tenure())), at(detached(ended)));
        assert!(wrote.is_some() && wrote < sent, "moved {moved}: {seen:?}");
    }
}

#[test]
fn a_detach_whose_write_back_gets_no_reply_waits_unknown_and_the_next_tick_writes_it_again() {
    for commit in [false, true] {
        let mut cell = Cell::new(6, 1);
        cell.run_until(40, Cell::designated);
        let ended = plant_entry(&cell, EventKind::Ended);
        cell.fixture.world.attach(volume(1), instance(ended.get()));
        cell.restart();
        let mut survey = cell.survey();
        survey.edit().plan.steps = vec![detach(ended)];
        let effects = cell.faults.borrow().effects();
        cell.faults.borrow_mut().at = Some((effects, Arm::Timeout { commit }));
        let from = cell.fixture.world.events().len();
        let held = step_of(&cell.actuate(&survey), detach(ended)).verdict;
        assert_eq!(held, Verdict::Wait(Reason::Unknown), "commit {commit}");
        let seen = writes_and_detaches(&cell, from);
        assert!(
            !seen.contains(&detached(ended)),
            "commit {commit}: {seen:?}"
        );
        cell.after_actuate();
        let (seen, _) = detach_tick(&mut cell, ended);
        assert_eq!(
            seen,
            [Event::Write(tenure()), detached(ended)],
            "commit {commit}"
        );
    }
}

#[test]
fn an_owners_end_whose_write_back_gets_no_reply_is_written_back_ahead_of_its_detach() {
    for commit in [false, true] {
        let (mut cell, owner) = fenced_cell();
        cell.lose(owner.get());
        let standby = cell.shard(1).standby.unwrap();
        let from = cell.fixture.world.events().len();
        let end = Step::End {
            shard: shard(1),
            host: owner,
            fenced: true,
        };
        let mut armed = false;
        let mut unknown = false;
        for _ in 0..200 {
            let entry = nomination(&cell, FRESH_US);
            let survey = cell.survey_of(|number| match number == standby.get() {
                true => vec![entry],
                false => Vec::new(),
            });
            if !armed && survey.plan().steps.contains(&end) {
                armed = true;
                let effects = cell.faults.borrow().effects();
                cell.faults.borrow_mut().at = Some((effects + 1, Arm::Timeout { commit }));
            }
            let outcomes = cell.actuate(&survey);
            unknown |= outcomes
                .iter()
                .any(|held| held.step == end && held.verdict == Verdict::Wait(Reason::Unknown));
            cell.after_actuate();
            if marked(&cell.volume(1), owner) {
                break;
            }
        }
        assert!(unknown, "commit {commit}");
        assert!(marked(&cell.volume(1), owner), "commit {commit}");
        let seen = writes_and_detaches(&cell, from);
        let write = Event::Write(tenure());
        assert_eq!(seen, [write, write, detached(owner)], "commit {commit}");
    }
}
