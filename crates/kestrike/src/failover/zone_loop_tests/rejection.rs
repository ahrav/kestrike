//! `ZoneLoop::keep_rejections` retains a created replacement's rejection when a foreign attachment appears during
//! a hold, even if the attachment ends before release. The `Replace` step raises `ReconcileError::Conflict` when
//! the first entry of the replacement's record reads ended or gone beside another host's live attach.

use crate::failover::loss::{Health, Phase, SettleError};
use crate::failover::reconcile::{OperatorRelease, ReconcileError, StandbyGate};
use crate::failover::records::{EventKind, VolumeId, VolumeState};
use crate::failover::retire::{Retirement, Role, Target, Trigger};
use crate::failover::sim::host;
use crate::failover::zone_loop::actuate::{Reason, Verdict};
use crate::failover::zone_loop::plan::Step;
use crate::failover::zone_loop::replace::Replaced;
use crate::storage::store::Key;

use super::actuate::{Cell, plant_record, shard};
use super::config::config_of;
use super::directory::instance;
use super::observe::{error, in_use};
use super::replace::{
    FENCE_TICKS, FLIP_TICKS, attached, fail_next_write_to, flipped, issued_at, lost_zone, named,
    open_with, peer, receipt, record_of, recorded,
};
use super::spend::{foreign_instance, third_replacement_recorded};
use super::turns::{recorded_third, replace_of, sent, two_attaches_requesting};
use super::world::Event;

fn versions(cell: &Cell, key: Key) -> usize {
    cell.store().0.borrow().versions(&key).len()
}

pub(super) fn step_of(cell: &mut Cell, number: u32) -> (Verdict, Option<Replaced>) {
    let (_, outcomes) = cell.tick();
    let step = replace_of(&outcomes, number).unwrap();
    (step.verdict, step.replaced)
}

const REJECTED: (Verdict, Option<Replaced>) =
    (Verdict::Alarm(Reason::Foreign), Some(Replaced::Rejected));

#[test]
fn a_record_of_two_entries_keeps_no_rejection_whatever_its_first_entry_reads() {
    for kind in [EventKind::Attach, EventKind::Ended, EventKind::Gone] {
        let (mut cell, lost) = lost_zone();
        let replacement = recorded(&mut cell);
        let first = record_of(&cell, replacement).events[0];
        let mut hosts = (1..=cell.fixture.hosts).map(host);
        let other = hosts.find(|&listed| listed != first.host).unwrap();
        plant_record(&cell, replacement, |held| {
            held.events[0].kind = kind;
            held.push(EventKind::Attach, other, first.era);
        });
        let live = instance(other.get());
        cell.fixture.world.attach(replacement, live);
        let key = Key::Volume(replacement);
        let written = versions(&cell, key);
        let conflict = Verdict::Alarm(Reason::Step(ReconcileError::Conflict));
        assert_eq!(step_of(&mut cell, 1), (conflict, None), "{kind:?}");
        assert!(cell.zone.rejected.is_empty(), "{kind:?}");
        let held = record_of(&cell, replacement);
        assert_eq!(held.state, VolumeState::Fresh, "{kind:?}");
        assert_eq!(versions(&cell, key), written, "{kind:?}");
        assert!(!flipped(&cell, &lost), "{kind:?}");
    }
}

#[test]
fn a_foreign_attachment_listed_under_a_hold_retires_the_replacement_after_the_release() {
    let (mut cell, lost) = lost_zone();
    let replacement = attached(&mut cell);
    let request = receipt(&cell, 1).unwrap().request;
    let latched = peer(&cell).latch(&StandbyGate::qualified(), request);
    assert!(latched.unwrap().value().held);
    cell.fixture.world.attach(replacement, foreign_instance());
    for tick in 0..5 {
        let (_, outcomes) = cell.tick();
        assert_eq!(replace_of(&outcomes, 1), None, "tick {tick}");
        let state = record_of(&cell, replacement).state;
        assert_eq!(state, VolumeState::Fresh, "tick {tick}");
    }
    cell.fixture.world.detach(replacement, foreign_instance());
    cell.tick();
    let released = peer(&cell).release_hold(&OperatorRelease::diagnosed(), request);
    assert!(released.unwrap().value().released);
    assert_eq!(step_of(&mut cell, 1), REJECTED);
    assert_eq!(record_of(&cell, replacement).state, VolumeState::Retired);
    assert!(cell.zone.rejected.is_empty());
    for _ in 0..10 {
        cell.tick();
    }
    assert!(!flipped(&cell, &lost));
    assert_eq!(cell.shard(1).spare, None);
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum Alternates {
    Attachment,
    Health,
}

#[test]
fn a_failing_retirement_of_a_kept_rejection_yields_its_write_while_its_row_alternates() {
    for alternates in [Alternates::Attachment, Alternates::Health] {
        let mut config = config_of(8);
        config.writes_per_tick = 1;
        config.replacements_inflight_max = 2;
        let mut cell = Cell::with(4, 2, true, config.validate().unwrap());
        cell.run_until(400, Cell::designated);
        let before = [cell.shard(1), cell.shard(2)];
        let layout = cell.bounds.config().replacement;
        open_with(&mut cell, &before[0], layout, true);
        cell.fixture.world.volume(before[0].active, error());
        let replacement = attached(&mut cell);
        open_with(&mut cell, &before[1], layout, true);
        cell.fixture.world.volume(before[1].active, error());
        let failing = Key::Volume(replacement);
        cell.faults.borrow_mut().unwritten.push(failing);
        let mut advanced = 0;
        let flipped = before[1].generation.get() + 1;
        for tick in 0..12 + FENCE_TICKS {
            if cell.shard(2).generation.get() == flipped {
                break;
            }
            let even = tick % 2 == 0;
            let world = &mut cell.fixture.world;
            world.detach(replacement, foreign_instance());
            if even || alternates == Alternates::Health {
                world.attach(replacement, foreign_instance());
            }
            if alternates == Alternates::Health {
                let listed = if even { in_use() } else { error() };
                world.volume(replacement, listed);
            }
            let (_, outcomes) = cell.tick();
            let second = replace_of(&outcomes, 2);
            advanced += usize::from(second.is_some_and(|step| step.verdict == Verdict::Advance));
            assert!(
                cell.zone.rejected.contains_key(&replacement),
                "{alternates:?}"
            );
        }
        assert!(advanced >= 5, "{alternates:?}: {advanced} advances");
        assert_eq!(cell.shard(2).generation.get(), flipped, "{alternates:?}");
        let held = record_of(&cell, replacement);
        assert!(held.state < VolumeState::Retired, "{alternates:?}");
    }
}

#[test]
fn a_displaced_volume_s_retirement_takes_its_write_ahead_of_a_settling_read_due_on_every_tick() {
    let mut config = config_of(8);
    config.writes_per_tick = 1;
    config.replacements_inflight_max = 2;
    config.create_settle_us = config.tick_us;
    let mut cell = Cell::with(4, 2, true, config.validate().unwrap());
    cell.run_until(400, Cell::designated);
    let before = [cell.shard(1), cell.shard(2)];
    let first = before[0].active;
    cell.fixture.world.volume(first, error());
    named(&mut cell);
    let layout = cell.bounds.config().replacement;
    issued_at(&mut cell, &before[1], layout, true);
    let provider = &mut cell.fixture.world.provider;
    provider.volume_units = Some(layout.units + 1);
    provider.refuses = Some(SettleError::Ambiguous);
    for _ in 0..FLIP_TICKS {
        if flipped(&cell, &before[0]) {
            break;
        }
        if cell.zone.fence_kept(shard(1)).is_some() {
            fail_next_write_to(&cell, Key::Volume(first), Some(Key::Shard(shard(1))));
        }
        cell.tick();
    }
    assert!(flipped(&cell, &before[0]));
    assert_eq!(record_of(&cell, first).state, VolumeState::Active);
    assert!(cell.zone.displaced.contains_key(&(shard(1), first)));
    *cell.hook.borrow_mut() = None;
    *cell.after.borrow_mut() = None;
    cell.faults.borrow_mut().at = None;
    let reads = cell.fixture.world.provider.reads;
    let mut retired = None;
    for tick in 0..8 {
        cell.tick();
        let state = record_of(&cell, first).state;
        retired = retired.or((state == VolumeState::Retired).then_some(tick));
    }
    assert_eq!(retired, Some(0));
    assert!(cell.zone.displaced.is_empty());
    assert_eq!(cell.fixture.world.provider.reads - reads, 7);
    assert_eq!(receipt(&cell, 2).unwrap().phase, Phase::Issued);
}

pub(super) fn lost_on_this_tick(cell: &Cell, volume: VolumeId) -> bool {
    cell.zone.volumes.health(volume, cell.zone.ticks) == Some(Health::Lost)
}

pub(super) fn spent_writes(cell: &mut Cell, writes: u32) {
    let tight = cell.bounds.clone().with_writes(writes);
    (cell.bounds, cell.zone.bounds) = (tight.clone(), tight);
}

#[test]
fn an_abandon_whose_retirement_refuses_ahead_of_its_writes_spends_no_write() {
    let (mut cell, _) = lost_zone();
    let replacement = recorded(&mut cell);
    plant_record(&cell, replacement, |held| held.shard = Some(shard(2)));
    cell.fixture.world.volume(replacement, error());
    let refused = Verdict::Alarm(Reason::Step(ReconcileError::ForeignVolume));
    let abandons = (0..40).any(|_| step_of(&mut cell, 1) == (refused, None));
    assert!(abandons, "the lost replacement's abandon runs");
    let mut rows = Vec::new();
    for writes in [0, 1] {
        spent_writes(&mut cell, writes);
        let from = cell.fixture.world.events().len();
        let (verdict, replaced) = step_of(&mut cell, 1);
        assert!(lost_on_this_tick(&cell, replacement), "writes {writes}");
        let marks = cell.zone.tried.len();
        rows.push((verdict, replaced, cell.writes_since(from), marks));
    }
    assert_eq!(rows, [(refused, None, 0, 0); 2]);
    assert_eq!(record_of(&cell, replacement).state, VolumeState::Fresh);
    let kept = receipt(&cell, 1).map(|held| (held.attempt, held.phase));
    assert_eq!(kept, Some((1, Phase::Created(replacement))));
}

fn spent_tick(cell: &mut Cell) -> impl FnOnce(&mut Cell) + use<> {
    let bounds = cell.bounds.clone();
    let spent = bounds.clone().with_calls(1).with_writes(0);
    (cell.bounds, cell.zone.bounds) = (spent.clone(), spent);
    move |cell| (cell.bounds, cell.zone.bounds) = (bounds.clone(), bounds)
}

#[test]
fn a_retired_replacement_s_foreign_row_keeps_no_rejection_and_takes_no_write() {
    let (mut cell, replacement) = third_replacement_recorded();
    plant_record(&cell, replacement, |held| held.state = VolumeState::Retired);
    cell.fixture.world.attach(replacement, foreign_instance());
    let restore = spent_tick(&mut cell);
    let (_, outcomes) = cell.tick();
    let step = replace_of(&outcomes, 3).unwrap();
    let waits = (Verdict::Wait(Reason::Budget), None);
    assert_eq!((step.verdict, step.replaced), waits);
    assert_eq!(sent(&outcomes, 1) + sent(&outcomes, 2), 1);
    assert!(cell.zone.rejected.is_empty());
    restore(&mut cell);
    let from = cell.fixture.world.events().len();
    let foreign = (Verdict::Alarm(Reason::Foreign), None);
    assert_eq!(step_of(&mut cell, 3), foreign);
    assert_eq!(cell.writes_since(from), 0);
    assert!(cell.zone.rejected.is_empty());
}

#[test]
fn a_held_receipt_s_step_over_a_retiring_row_waits_for_the_budget_on_a_spent_tick() {
    let (mut cell, before, _) = two_attaches_requesting();
    cell.fixture.world.volume(before.active, error());
    let layout = cell.bounds.config().replacement;
    let request = open_with(&mut cell, &before, layout, false).request;
    let replacement = recorded_third(&mut cell);
    cell.fixture.world.attach(replacement, foreign_instance());
    let latched = peer(&cell).latch(&StandbyGate::qualified(), request);
    assert!(latched.unwrap().value().held);
    let _restore = spent_tick(&mut cell);
    let mut survey = cell.survey();
    let replaces =
        |step: &Step| matches!(step, Step::Replace { shard: held, .. } if *held == shard(3));
    assert!(!survey.plan().steps.iter().any(replaces));
    let planted = Step::Replace {
        shard: shard(3),
        target: Target::of(&cell.shard(3)),
        host: None,
    };
    survey.edit().plan.steps.push(planted);
    let outcomes = cell.actuate(&survey);
    let step = replace_of(&outcomes, 3).unwrap();
    let waits = (Verdict::Wait(Reason::Budget), None);
    assert_eq!((step.verdict, step.replaced), waits);
    assert!(cell.zone.rejected.contains_key(&replacement));
    assert_eq!(record_of(&cell, replacement).state, VolumeState::Fresh);
}

#[test]
fn an_abandon_whose_retirement_fails_keeps_the_rejection() {
    let (mut cell, replacement) = third_replacement_recorded();
    cell.fixture.world.attach(replacement, foreign_instance());
    let failing = Key::Volume(replacement);
    cell.faults.borrow_mut().unwritten.push(failing);
    let unknown = (Verdict::Wait(Reason::Unknown), None);
    assert_eq!(step_of(&mut cell, 3), unknown);
    assert!(cell.zone.rejected.contains_key(&replacement));
    cell.fixture.world.detach(replacement, foreign_instance());
    cell.fixture.world.volume(replacement, error());
    let mut abandoning = false;
    for _ in 0..40 {
        let step = step_of(&mut cell, 3);
        abandoning = lost_on_this_tick(&cell, replacement) && step == unknown;
        if abandoning {
            break;
        }
        let waits = [Reason::Unknown, Reason::Unconfirmed].map(Verdict::Wait);
        assert!(waits.contains(&step.0), "{step:?}");
    }
    assert!(abandoning, "the lost replacement's abandon runs");
    assert!(cell.zone.rejected.contains_key(&replacement));
    assert_eq!(record_of(&cell, replacement).state, VolumeState::Fresh);
    let kept = receipt(&cell, 3).map(|held| (held.attempt, held.phase));
    assert_eq!(kept, Some((1, Phase::Created(replacement))));
    cell.faults.borrow_mut().unwritten.clear();
    cell.fixture.world.volume(replacement, in_use());
    assert_eq!(step_of(&mut cell, 3), REJECTED);
    assert_eq!(record_of(&cell, replacement).state, VolumeState::Retired);
    assert_eq!(cell.shard(3).spare, None);
}

#[test]
fn a_kept_rejection_that_a_peer_s_retirement_settled_ends_with_no_volume_write() {
    let (mut cell, replacement) = third_replacement_recorded();
    cell.fixture.world.attach(replacement, foreign_instance());
    let key = Key::Volume(replacement);
    cell.faults.borrow_mut().unwritten.push(key);
    let unknown = (Verdict::Wait(Reason::Unknown), None);
    assert_eq!(step_of(&mut cell, 3), unknown);
    assert!(cell.zone.rejected.contains_key(&replacement));
    let target = Target::of(&cell.shard(3));
    let trigger = Trigger::VolumeState;
    let request = Retirement::new(shard(3), replacement, Role::Spare, target, trigger).unwrap();
    assert!(peer(&cell).retire_spare(shard(3), &request).is_ok());
    assert_eq!(record_of(&cell, replacement).state, VolumeState::Retired);
    cell.faults.borrow_mut().unwritten.clear();
    let written = versions(&cell, key);
    assert_eq!(step_of(&mut cell, 3), REJECTED);
    assert!(cell.zone.rejected.is_empty());
    let from = cell.fixture.world.events().len();
    let foreign = (Verdict::Alarm(Reason::Foreign), None);
    assert_eq!(step_of(&mut cell, 3), foreign);
    assert_eq!(cell.writes_since(from), 0);
    assert!(cell.zone.rejected.is_empty());
    assert_eq!(versions(&cell, key), written);
}

#[test]
fn a_kept_rejection_over_a_record_that_changed_behind_its_sighting_raises_a_conflict() {
    let (mut cell, lost) = lost_zone();
    let replacement = attached(&mut cell);
    let request = receipt(&cell, 1).unwrap().request;
    let latched = peer(&cell).latch(&StandbyGate::qualified(), request);
    assert!(latched.unwrap().value().held);
    cell.fixture.world.attach(replacement, foreign_instance());
    cell.tick();
    assert!(cell.zone.rejected.contains_key(&replacement));
    cell.fixture.world.detach(replacement, foreign_instance());
    let first = record_of(&cell, replacement).events[0];
    let mut hosts = (1..=cell.fixture.hosts).map(host);
    let other = hosts.find(|&listed| listed != first.host).unwrap();
    plant_record(&cell, replacement, |held| {
        held.events[0].kind = EventKind::Ended;
        held.push(EventKind::Attach, other, first.era);
    });
    let released = peer(&cell).release_hold(&OperatorRelease::diagnosed(), request);
    assert!(released.unwrap().value().released);
    let key = Key::Volume(replacement);
    let written = versions(&cell, key);
    let conflict = Verdict::Alarm(Reason::Step(ReconcileError::Conflict));
    for tick in 0..3 {
        assert_eq!(step_of(&mut cell, 1), (conflict, None), "tick {tick}");
    }
    assert_eq!(record_of(&cell, replacement).state, VolumeState::Fresh);
    assert_eq!(versions(&cell, key), written);
    assert!(!flipped(&cell, &lost));
}

#[test]
fn a_displaced_retirement_and_a_settling_read_that_both_fail_take_the_tick_s_write_in_turn() {
    let mut config = config_of(8);
    config.writes_per_tick = 1;
    config.replacements_inflight_max = 2;
    config.create_settle_us = config.tick_us;
    let mut cell = Cell::with(4, 2, true, config.validate().unwrap());
    cell.run_until(400, Cell::designated);
    let before = [cell.shard(1), cell.shard(2)];
    let first = before[0].active;
    cell.fixture.world.volume(first, error());
    named(&mut cell);
    let surveyed = cell.zone.ticks;
    let issued: Vec<u64> = (0..4).map(|_| cell.survey().status().tick).collect();
    assert_eq!(cell.zone.ticks, surveyed + 1);
    assert_eq!(issued[3], issued[0] + 3);
    let layout = cell.bounds.config().replacement;
    issued_at(&mut cell, &before[1], layout, true);
    let provider = &mut cell.fixture.world.provider;
    provider.volume_units = Some(layout.units + 1);
    provider.refuses = Some(SettleError::Ambiguous);
    let key = Key::Volume(first);
    for _ in 0..FLIP_TICKS {
        if flipped(&cell, &before[0]) {
            break;
        }
        if cell.zone.fence_kept(shard(1)).is_some() {
            fail_next_write_to(&cell, key, Some(Key::Shard(shard(1))));
        }
        cell.tick();
    }
    assert!(flipped(&cell, &before[0]));
    let mut turns = Vec::new();
    for _ in 0..8 {
        fail_next_write_to(&cell, key, None);
        let from = cell.fixture.world.events().len();
        let reads = cell.fixture.world.provider.reads;
        cell.tick();
        let events = cell.fixture.world.events();
        let retired = events[from..].contains(&Event::Write(key));
        turns.push((retired, cell.fixture.world.provider.reads > reads));
    }
    let wanted: Vec<(bool, bool)> = (0..8).map(|tick| (tick % 2 == 0, tick % 2 == 1)).collect();
    assert_eq!(turns, wanted);
    assert_eq!(record_of(&cell, first).state, VolumeState::Active);
    assert!(cell.zone.displaced.contains_key(&(shard(1), first)));
}

#[test]
fn an_admitted_abandon_waits_for_a_write_with_no_store_write_and_abandons_on_the_next() {
    let (mut cell, _) = lost_zone();
    let replacement = recorded(&mut cell);
    cell.fixture.world.volume(replacement, error());
    spent_writes(&mut cell, 0);
    let waits = (Verdict::Wait(Reason::Budget), None);
    let mut waited = None;
    for _ in 0..40 {
        let from = cell.fixture.world.events().len();
        if step_of(&mut cell, 1) == waits {
            waited = Some(cell.writes_since(from));
            break;
        }
    }
    assert_eq!(
        waited,
        Some(0),
        "the abandon reaches its spend with no write left"
    );
    assert!(lost_on_this_tick(&cell, replacement));
    assert_eq!(record_of(&cell, replacement).state, VolumeState::Fresh);
    let kept = receipt(&cell, 1).map(|held| (held.attempt, held.phase));
    assert_eq!(kept, Some((1, Phase::Created(replacement))));
    spent_writes(&mut cell, 1);
    let abandoned = (Verdict::Advance, Some(Replaced::Abandoned));
    assert_eq!(step_of(&mut cell, 1), abandoned);
    assert_eq!(record_of(&cell, replacement).state, VolumeState::Retired);
    let next = receipt(&cell, 1).map(|held| (held.attempt, held.phase));
    assert_eq!(next, Some((2, Phase::Open)));
}
