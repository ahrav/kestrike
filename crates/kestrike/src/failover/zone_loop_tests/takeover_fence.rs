use crate::failover::records::{EventKind, Host, VolumeRecord};
use crate::failover::zone_loop::actuate::{Outcome, Reason, Reclaim, Verdict};
use crate::failover::zone_loop::config::FENCE_PERIODS;
use crate::failover::zone_loop::plan::Step;

use crate::failover::report::{Phase as OwnerPhase, VolumeEntry};
use crate::failover::zone_loop::plan::HOLD_GRACE_US;

use super::actuate::{Cell, plant_volume, take_over};
use super::directory::instance;
use super::observe::entry;
use super::takeover_detach::{Table, local_of, take_over as run_takeover};
use super::world::{DetachFault, Event};

const TICKS: usize = 400;

fn enrolled(cell: &Cell) -> bool {
    let named = cell.shard(1).standby;
    named.is_some_and(|named| cell.volume(1).enrolled(named).is_some())
}

fn fenced_cell() -> (Cell, Host) {
    let mut cell = Cell::new(6, 1);
    cell.run_until(80, enrolled);
    let owner = cell.shard(1).owner;
    (cell, owner)
}

fn marked(held: &VolumeRecord, owner: Host) -> bool {
    held.deposed(owner).is_some()
}

fn detach_calls(cell: &Cell, host: Host) -> usize {
    let events = cell.fixture.world.events();
    let of = |event: &&Event| matches!(**event, Event::Detach(_, at) if at == instance(host.get()));
    events.iter().filter(of).count()
}

fn listed(cell: &Cell, host: Host) -> bool {
    let instance = instance(host.get());
    cell.listed(1).iter().any(|id| id == instance.as_str())
}

fn run(cell: &mut Cell, ticks: usize, done: impl Fn(&Cell) -> bool) -> Vec<(u64, Vec<Outcome>)> {
    let mut seen = Vec::new();
    for _ in 0..ticks {
        let at = cell.now_us;
        let (_, outcomes) = cell.tick();
        seen.push((at, outcomes));
        if done(cell) {
            break;
        }
    }
    seen
}

fn first_at(seen: &[(u64, Vec<Outcome>)], wanted: impl Fn(&Outcome) -> bool) -> Option<u64> {
    let mut found = seen
        .iter()
        .filter(|(_, outcomes)| outcomes.iter().any(&wanted));
    found.next().map(|(at, _)| *at)
}

fn owner_step(owner: Host) -> impl Fn(&Outcome) -> bool {
    move |outcome: &Outcome| match outcome.step {
        Step::End { host, .. } | Step::Detach { host, .. } | Step::ReleaseAttach { host, .. } => {
            host == owner
        }
        _ => false,
    }
}

fn advanced_end(owner: Host) -> impl Fn(&Outcome) -> bool {
    move |outcome: &Outcome| {
        let end = matches!(outcome.step, Step::End { host, .. } if host == owner);
        end && outcome.verdict == Verdict::Advance
    }
}

fn requested(owner: Host) -> impl Fn(&Outcome) -> bool {
    move |outcome: &Outcome| {
        let detach = matches!(outcome.step, Step::Detach { host, .. } if host == owner);
        detach && outcome.reclaim == Some(Reclaim::DetachRequested)
    }
}

/// The owner's `End` advances before the detach request. The mark follows that request by at least
/// `2 * detach_settle_us`.
#[test]
fn a_lost_owners_fence_ends_then_detaches_then_marks_behind_two_settled_listings() {
    let (mut cell, owner) = fenced_cell();
    let settle = cell.bounds.config().detach_settle_us;
    cell.lose(owner.get());
    let seen = run(&mut cell, TICKS, |cell| marked(&cell.volume(1), owner));
    let held = cell.volume(1);
    assert!(marked(&held, owner), "no mark within {TICKS} ticks");
    let end = first_at(&seen, advanced_end(owner)).unwrap();
    let detach = first_at(&seen, requested(owner)).unwrap();
    let mark = seen.last().unwrap().0;
    assert!(
        end < detach,
        "the end at {end} follows the detach at {detach}"
    );
    assert!(
        mark >= detach + 2 * settle,
        "the mark at {mark}, the detach at {detach}"
    );
    assert!(!listed(&cell, owner));
    let (seq, bound) = held.deposed(owner).unwrap();
    assert_eq!(bound, instance(owner.get()));
    assert!(
        held.pinned(owner, seq).is_some(),
        "the owner's pair stays recorded"
    );
    assert_eq!(cell.shard(1).owner, owner);
    assert_eq!(detach_calls(&cell, owner), 1);
    cell.clean();
}

#[test]
fn a_detach_that_sticks_alarms_fence_at_the_bound_and_a_force_detach_marks_behind_two_listings() {
    let (mut cell, owner) = fenced_cell();
    let config = cell.bounds.config();
    let (settle, tick) = (config.detach_settle_us, config.tick_us);
    cell.fixture
        .world
        .faults
        .detach
        .extend(vec![DetachFault::Lingers; 64]);
    cell.lose(owner.get());
    let alarmed = |outcome: &Outcome| {
        owner_step(owner)(outcome) && outcome.verdict == Verdict::Alarm(Reason::Fence)
    };
    let mut seen = Vec::new();
    for _ in 0..TICKS {
        let at = cell.now_us;
        let (_, outcomes) = cell.tick();
        let stop = outcomes.iter().any(alarmed);
        seen.push((at, outcomes));
        if stop {
            break;
        }
    }
    let first = first_at(&seen, requested(owner)).unwrap();
    let alarm = first_at(&seen, alarmed).unwrap();
    let bound = settle * FENCE_PERIODS;
    assert!(
        alarm >= first + bound,
        "the alarm at {alarm}, the first detach at {first}"
    );
    assert!(
        alarm <= first + bound + 2 * tick,
        "the alarm at {alarm}, the first detach at {first}"
    );
    assert!(detach_calls(&cell, owner) >= FENCE_PERIODS as usize);
    assert!(
        !marked(&cell.volume(1), owner),
        "no mark while the owner is listed"
    );

    cell.fixture.world.faults.detach.clear();
    let forced = cell.now_us;
    let (volume, bound_instance) = (cell.shard(1).active, instance(owner.get()));
    cell.fixture.world.detach(volume, bound_instance);
    run(&mut cell, TICKS, |cell| marked(&cell.volume(1), owner));
    assert!(
        marked(&cell.volume(1), owner),
        "no mark after the force-detach"
    );
    assert!(
        cell.now_us >= forced + 2 * settle,
        "the mark came before two settled listings"
    );
    cell.clean();
}

#[test]
fn an_owners_ended_entry_takes_the_detach_and_the_mark_with_no_end() {
    let (mut cell, owner) = fenced_cell();
    let seq = cell.volume(1).live(owner).unwrap();
    plant_volume(&cell, 1, |held| {
        let entry = held
            .events
            .iter_mut()
            .find(|entry| entry.seq == seq)
            .unwrap();
        (entry.kind, entry.instance) = (EventKind::Ended, Some(instance(owner.get())));
    });
    let seen = run(&mut cell, TICKS, |cell| marked(&cell.volume(1), owner));
    assert!(
        marked(&cell.volume(1), owner),
        "no mark within {TICKS} ticks"
    );
    assert_eq!(first_at(&seen, advanced_end(owner)), None);
    assert!(first_at(&seen, requested(owner)).is_some());
    cell.clean();
}

#[test]
fn a_lost_standby_starts_no_fence_of_its_owner() {
    let (mut cell, owner) = fenced_cell();
    let standby = cell.shard(1).standby.unwrap();
    cell.lose(owner.get());
    cell.lose(standby.get());
    for _ in 0..40 {
        let named = cell.shard(1).standby == Some(standby);
        let (_, outcomes) = cell.tick();
        let ended = outcomes.iter().any(advanced_end(owner));
        assert!(!(named && ended), "{outcomes:?}");
    }
    cell.clean();
}

#[test]
fn reclaim_marks_the_fenced_entry_gone_after_the_pairs_drop() {
    let (mut cell, owner) = fenced_cell();
    cell.lose(owner.get());
    run(&mut cell, TICKS, |cell| marked(&cell.volume(1), owner));
    let (seq, _) = cell.volume(1).deposed(owner).unwrap();
    take_over(&cell, 1);
    let gone = |cell: &Cell| {
        let held = cell.volume(1);
        held.event(seq)
            .is_some_and(|entry| entry.kind == EventKind::Gone)
    };
    run(&mut cell, TICKS, gone);
    let held = cell.volume(1);
    assert!(gone(&cell), "{held:?}");
    assert!(held.pinned(owner, seq).is_none());
    let latest = held.latest(owner).map(|(_, event)| event.kind);
    assert_eq!(
        latest,
        Some(EventKind::Detach),
        "the mark stays the host's latest event"
    );
    let closed = crate::failover::standbys::own_entry_closed(&held, owner);
    assert!(
        !closed,
        "the host may attach again once its fenced entry is gone"
    );
    cell.clean();
}

fn held_entry(cell: &Cell) -> VolumeEntry {
    let record = cell.shard(1);
    let mut held = entry("vol-0a", 1, record.generation.get(), record.attempts);
    held.volume = record.active;
    held.phase = Some(OwnerPhase::Held);
    held
}

fn held_tick(cell: &mut Cell, owner: Host, held: bool) -> Vec<Outcome> {
    let entry = held_entry(cell);
    let survey = cell.survey_of(|number| match number == owner.get() && held {
        true => vec![entry],
        false => Vec::new(),
    });
    let outcomes = cell.actuate(&survey);
    cell.after_actuate();
    outcomes
}

#[test]
fn a_holding_live_owner_is_fenced_past_the_hold_grace_and_taken_over() {
    let (mut cell, owner) = fenced_cell();
    let standby = cell.shard(1).standby.unwrap();
    let held_from = cell.now_us;
    let mut ended = None;
    for _ in 0..TICKS {
        let at = cell.now_us;
        let outcomes = held_tick(&mut cell, owner, true);
        if outcomes.iter().any(advanced_end(owner)) {
            ended.get_or_insert(at);
        }
        if marked(&cell.volume(1), owner) {
            break;
        }
    }
    let ended = ended.expect("the loop ended the holding owner's attach");
    assert!(
        ended >= held_from + HOLD_GRACE_US,
        "the end at {ended}, the hold from {held_from}"
    );
    assert!(
        marked(&cell.volume(1), owner),
        "no mark within {TICKS} ticks"
    );
    assert!(!listed(&cell, owner));
    let held = cell.volume(1);
    let (a_pair, c_pair) = (
        held.pinned(owner, held.deposed(owner).unwrap().0).unwrap(),
        held.enrolled(standby).unwrap(),
    );
    let registrant = crate::failover::fresh::tests::registrant;
    let table = core::cell::RefCell::new(Table {
        entries: vec![registrant(a_pair, 1, true), registrant(c_pair, 2, false)],
        rtype: 2,
    });
    let local = local_of(standby, cell.shard(1).active, c_pair);
    let taken = run_takeover(&cell, &table, (standby, c_pair), &local);
    assert!(taken.is_ok(), "{:?}", taken.err());
    assert_eq!(cell.shard(1).owner, standby);
    cell.clean();
}

#[test]
fn an_owner_hold_that_ends_inside_the_grace_is_not_fenced() {
    let (mut cell, owner) = fenced_cell();
    let tick = cell.bounds.config().tick_us;
    let inside = (HOLD_GRACE_US / tick).saturating_sub(1) as usize;
    let mut outcomes = Vec::new();
    for _ in 0..inside {
        outcomes.extend(held_tick(&mut cell, owner, true));
    }
    for _ in 0..40 {
        outcomes.extend(cell.tick().1);
    }
    assert!(!outcomes.iter().any(owner_step(owner)), "{outcomes:?}");
    assert!(
        cell.volume(1).live(owner).is_some(),
        "the owner's attach stays live"
    );
    cell.clean();
}
