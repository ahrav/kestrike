use std::cell::RefCell;

use crate::failover::fresh::tests::registrant;
use crate::failover::loss::tests::{Plant, with_plant};
use crate::failover::loss::{Cause, Decision, Health, Phase, Receipt, WriterHeld};
use crate::failover::reconcile::{
    OperatorRelease, PageZero, ReconcileError, Reconciler, StandbyGate,
};
use crate::failover::records::{
    CoveragePage, ERA, EventKind, Host, Record, ShardRecord, VolumeId, VolumeRecord, VolumeState,
};
use crate::failover::report::alarm_tests::fired_on_parts;
use crate::failover::report::status::verdict_at;
use crate::failover::retire::{Retirement, Role, Target, Trigger};
use crate::failover::sim::{host, layout};
use crate::failover::takeover::Check;
use crate::failover::zone_loop::Tick;
use crate::failover::zone_loop::actuate::{Outcome, Reason, Verdict};
use crate::failover::zone_loop::config::ZoneBounds;
use crate::failover::zone_loop::deploy::Predecessor;
use crate::failover::zone_loop::evidence::{
    HostEvidence, InstanceState, ListedVolumeState, VolumeStatus,
};
use crate::failover::zone_loop::observe::{Exit, ShardRecords};
use crate::failover::zone_loop::plan::Step;
use crate::failover::zone_loop::replace::Replaced;
use crate::failover::zone_loop::status::{Blocker, ShardState};
use crate::storage::store::sim::PageZeroGranted;
use crate::storage::store::{Key, Refusal, StoreError};

use super::actuate::{
    Cell, attach_pair, fence, owner, plant_record, plant_shard, reconciler_client, shard, stored,
};
use super::config::{bounds, config_of};
use super::directory::instance;
use super::observe::{S, condition, error, in_use, reconciler, volume};
use super::rejection::spent_writes;
use super::replace::{FLIP_TICKS, receipt, record_of, warning};
use super::slot_host::publishing_tick;
use super::spend::foreign_instance;
use super::takeover_detach::{Table, invalidate, local_of, take_over};
use super::takeover_fence::{FRESH_US, free_host, nominating};
use super::unfenced::{create_unstarted, round, row_of};
use super::world::Event;

const HOSTS: u64 = 8;

fn released() -> ZoneBounds {
    let mut config = config_of(8);
    config.unfenced_exit = Some(OperatorRelease::diagnosed());
    config.validate().unwrap()
}

fn open() -> (WriterHeld, PageZeroGranted) {
    (WriterHeld::caused(), PageZeroGranted::set())
}

fn replace(cell: &mut Cell, number: u32) -> ShardRecord {
    let first = cell.shard(number);
    cell.fixture.world.volume(volume(number), error());
    cell.run_until(FLIP_TICKS, |cell| {
        cell.shard(number).generation > first.generation
    });
    let named = cell.shard(number);
    assert_eq!((named.attempts, named.standby), (0, None));
    named
}

fn replaced_zone(bounds: ZoneBounds) -> (Cell, ShardRecord) {
    let mut cell = Cell::with(HOSTS, 2, true, bounds);
    cell.run_until(80, Cell::designated);
    let named = replace(&mut cell, 1);
    (cell, named)
}

fn unfenced_zone(bounds: ZoneBounds) -> (Cell, ShardRecord) {
    let (mut cell, named) = replaced_zone(bounds);
    cell.lose(named.owner.get());
    (cell, named)
}

fn returns(cell: &mut Cell, number: u64) {
    let mut found = cell.fixture.world.instances.iter_mut();
    let listed = found.find(|listed| listed.instance == instance(number));
    listed.unwrap().state = InstanceState::Running;
    cell.silent.retain(|&silent| silent != number);
}

fn first_acquisition(cell: &Cell, number: u32) {
    let mut client = owner(cell.store());
    let read = client.read::<ShardRecord>(Key::Shard(shard(number)));
    client.bump(&read.unwrap()).unwrap();
    fence(cell.store(), number);
}

fn effects(outcomes: &[Outcome]) -> Vec<Replaced> {
    let advanced = outcomes
        .iter()
        .filter(|outcome| outcome.verdict == Verdict::Advance);
    advanced.filter_map(|outcome| outcome.replaced).collect()
}

fn kind(effect: Replaced) -> &'static str {
    match effect {
        Replaced::Decided(_) => "decide",
        Replaced::Created(_) => "create",
        Replaced::Recorded => "record",
        Replaced::Requested(_) => "attach",
        Replaced::Named => "name",
        Replaced::Sealed => "seal",
        Replaced::Flipped => "flip",
        Replaced::Abandoned => "abandon",
        Replaced::Fenced(_) | Replaced::Settled(_) | Replaced::Latched | Replaced::Rejected => {
            "other"
        }
    }
}

fn replaces(tick: &Tick, number: u32) -> bool {
    let steps = &tick.survey.plan().steps;
    let of = |step: &Step| matches!(step, Step::Replace { shard, .. } if shard.get() == number);
    steps.iter().any(of)
}

fn creates(cell: &Cell) -> usize {
    cell.fixture.world.provider.created.len()
}

/// The first version of shard 1's receipt stored behind `planted` that states the loss as its cause.
fn first_loss(cell: &Cell, planted: &Receipt) -> Option<Receipt> {
    let store = cell.store().0.borrow();
    let versions = store.versions(&Key::Replacement(shard(1))).iter();
    let read = versions.map(|item| Receipt::decode(&item.value).unwrap());
    let mut behind = read.skip_while(|receipt| receipt != planted).skip(1);
    behind.find(|receipt| receipt.cause == Cause::Loss)
}

fn detaches(cell: &Cell, of: &ShardRecord) -> usize {
    let events = cell.fixture.world.events();
    let detach = |event: &&Event| matches!(event, Event::Detach(volume, _) if *volume == of.active);
    events.iter().filter(detach).count()
}

fn page_fence(cell: &Cell, number: u32) -> u64 {
    stored::<CoveragePage>(cell.store(), Key::Page(shard(number), 0)).fence
}

fn exit_of(owner: &ShardRecord, run: u32) -> Cause {
    Cause::OwnerLostUnfenced {
        owner: owner.owner,
        attempts: owner.attempts,
        run,
    }
}

fn until(cell: &mut Cell, wanted: Replaced) -> Vec<&'static str> {
    let mut kinds = Vec::new();
    for _ in 0..FLIP_TICKS {
        let (_, outcomes) = round(cell);
        let made = effects(&outcomes);
        kinds.extend(made.iter().map(|&effect| kind(effect)));
        if made.contains(&wanted) {
            return kinds;
        }
    }
    panic!("no {wanted:?} within {FLIP_TICKS} ticks: {kinds:?}");
}

#[test]
fn a_lost_first_owner_of_a_replaced_shard_is_replaced_behind_the_seal() {
    let _open = open();
    let (mut cell, named) = unfenced_zone(released());
    let made = creates(&cell);
    let units = round(&mut cell).0.survey.plan().inflight;
    let mut kinds = until(&mut cell, Replaced::Sealed);
    assert_eq!(detaches(&cell, &named), 0, "the seal precedes every detach");
    let sealed = (named.generation.get() + 1) << 32;
    assert_eq!(page_fence(&cell, 1), sealed);
    assert_eq!(cell.shard(1).generation, named.generation);
    kinds.extend(until(&mut cell, Replaced::Flipped));
    let order = [
        "decide", "create", "record", "attach", "name", "seal", "flip",
    ];
    assert_eq!(kinds, order);
    assert!(detaches(&cell, &named) > 0);
    let after = cell.shard(1);
    let moved = (
        after.generation.get(),
        after.attempts,
        after.standby,
        after.spare,
    );
    assert_eq!(moved, (named.generation.get() + 1, 0, None, None));
    assert_ne!(after.owner, named.owner);
    let kept = receipt(&cell, 1).unwrap();
    let read = (kept.phase, kept.held, kept.attempt, kept.cause);
    let wanted = (Phase::Created(after.active), false, 1, exit_of(&named, 1));
    assert_eq!(read, wanted);
    assert_eq!(page_fence(&cell, 1), sealed);
    assert_eq!(creates(&cell), made + 1);
    assert_eq!(record_of(&cell, named.active).state, VolumeState::Retired);
    for _ in 0..10 {
        let (tick, _) = round(&mut cell);
        assert!(!replaces(&tick, 1));
        assert_eq!(tick.survey.plan().inflight, units);
    }
    assert_eq!((cell.shard(1), creates(&cell)), (after, made + 1));
}

fn idle(cell: &mut Cell, named: &ShardRecord) {
    let made = creates(cell);
    for _ in 0..40 {
        let (tick, _) = round(cell);
        assert!(!replaces(&tick, 1));
        assert_eq!(row_of(&tick, 1), (ShardState::Initial, None));
        assert_eq!(read(&tick, 1).page_zero, None, "a page read, exit closed");
    }
    let kept = receipt(cell, 1).unwrap();
    assert_eq!(kept.request.generation, named.generation);
    assert_eq!((cell.shard(1), creates(cell)), (*named, made));
}

#[test]
fn the_exit_stays_closed_without_its_release_its_receipt_format_or_its_page_grant() {
    {
        let _open = open();
        let (mut cell, named) = unfenced_zone(bounds());
        idle(&mut cell, &named);
    }
    for marks in [false, true] {
        let _granted = PageZeroGranted::set();
        let _held = (!marks).then(WriterHeld::set);
        let (mut cell, named) = unfenced_zone(released());
        idle(&mut cell, &named);
    }
    let _raised = WriterHeld::caused();
    let (mut cell, named) = unfenced_zone(released());
    let fenced = page_fence(&cell, 1);
    until(&mut cell, Replaced::Named);
    let denied = ReconcileError::Store(StoreError::Refused(Refusal::Denied));
    let alarm = Verdict::Alarm(Reason::Step(denied));
    for _ in 0..40 {
        let (_, outcomes) = round(&mut cell);
        assert!(outcomes.iter().any(|outcome| outcome.verdict == alarm));
    }
    let record = cell.shard(1);
    assert_eq!(record.generation, named.generation);
    assert!(record.spare.is_some());
    assert_eq!((detaches(&cell, &named), page_fence(&cell, 1)), (0, fenced));
}

#[test]
fn a_silent_owner_is_a_wait_and_a_lost_owner_starts_the_exit() {
    let _open = open();
    let (mut cell, named) = replaced_zone(released());
    cell.silent.push(named.owner.get());
    let mut unknown = 0;
    for _ in 0..12 {
        let (tick, _) = round(&mut cell);
        assert!(!replaces(&tick, 1));
        unknown += tick.part.hosts.verdicts[verdict_at(HostEvidence::Unknown)];
        assert_eq!(tick.part.hosts.verdicts[verdict_at(HostEvidence::Lost)], 0);
    }
    assert!(unknown > 0, "the silent owner reads unknown");
    assert_eq!(
        receipt(&cell, 1).unwrap().request.generation,
        named.generation
    );
    cell.lose(named.owner.get());
    until(&mut cell, Replaced::Created(Ok(())));
    assert_eq!(receipt(&cell, 1).unwrap().cause, exit_of(&named, 1));
}

#[test]
fn a_host_lost_behind_a_fenced_generation_is_never_replaced() {
    let _open = open();
    for plant in [None, Some(Plant::ExitIgnoresFence)] {
        let (mut cell, _) = replaced_zone(released());
        first_acquisition(&cell, 1);
        let named = cell.shard(1);
        assert_eq!(named.attempts, 1);
        cell.lose(named.owner.get());
        let run = |cell: &mut Cell| (0..60).filter(|_| replaces(&round(cell).0, 1)).count();
        let planned = match plant {
            None => run(&mut cell),
            Some(plant) => with_plant(plant, || run(&mut cell)),
        };
        let started = receipt(&cell, 1).unwrap().request.generation > named.generation;
        let breaks = plant.is_some();
        assert_eq!((planned > 0, started), (breaks, breaks), "{plant:?}");
        assert_eq!(cell.shard(1).active, named.active);
        if !breaks {
            let (tick, _) = round(&mut cell);
            let held = read(&tick, 1);
            let looked = (held.page(), held.judgement.complete);
            assert_eq!(looked, (Some(PageZero::Fenced), false), "a lookup");
        }
    }
}

#[test]
fn a_new_shard_whose_first_owner_is_lost_stays_a_wait() {
    let _open = open();
    for plant in [None, Some(Plant::ExitIgnoresReplacement)] {
        let mut cell = Cell::with(4, 1, true, released());
        let first = host(4);
        create_unstarted(&mut cell, 2, first);
        let named = cell.shard(2);
        cell.lose(first.get());
        let run = |cell: &mut Cell| (0..40).filter(|_| replaces(&round(cell).0, 2)).count();
        let planned = match plant {
            None => run(&mut cell),
            Some(plant) => with_plant(plant, || run(&mut cell)),
        };
        assert_eq!(planned > 0, plant.is_some(), "{plant:?}");
        assert!(receipt(&cell, 2).is_none());
        assert_eq!((cell.shard(2), creates(&cell)), (named, 0));
    }
}

#[test]
fn a_lost_volume_is_replaced_on_the_first_flip_s_road_with_no_seal() {
    let _open = open();
    for plant in [None, Some(Plant::SealsEveryFlip)] {
        let mut cell = Cell::with(HOSTS, 2, true, released());
        cell.run_until(80, Cell::designated);
        let first = cell.shard(1);
        let fenced = page_fence(&cell, 1);
        cell.fixture.world.volume(volume(1), error());
        let run = |cell: &mut Cell| {
            let mut kinds = Vec::new();
            for _ in 0..FLIP_TICKS {
                let made = effects(&round(cell).1);
                kinds.extend(made.iter().map(|&effect| kind(effect)));
            }
            kinds
        };
        let kinds = match plant {
            None => run(&mut cell),
            Some(plant) => with_plant(plant, || run(&mut cell)),
        };
        let flipped = cell.shard(1).generation > first.generation;
        assert_eq!(flipped, plant.is_none(), "{plant:?}");
        assert_eq!(page_fence(&cell, 1), fenced);
        if plant.is_none() {
            let road = ["decide", "create", "record", "attach", "name", "flip"];
            assert_eq!(kinds, road);
            assert_eq!(receipt(&cell, 1).unwrap().cause, Cause::Loss);
        }
    }
}

#[test]
fn a_second_exit_in_a_row_starts_held_and_pages_until_an_operator_releases_it() {
    let _open = open();
    let (mut cell, named) = unfenced_zone(released());
    until(&mut cell, Replaced::Flipped);
    let second = cell.shard(1);
    assert_eq!(receipt(&cell, 1).unwrap().cause, exit_of(&named, 1));
    cell.lose(second.owner.get());
    let made = creates(&cell);
    let mut parts = Vec::new();
    let mut rows = Vec::new();
    for _ in 0..40 {
        let (tick, _) = round(&mut cell);
        rows.push(row_of(&tick, 1));
        parts.push(tick.part);
    }
    let held = receipt(&cell, 1).unwrap();
    let read = (held.phase, held.held, held.released, held.cause);
    assert_eq!(read, (Phase::Open, true, false, exit_of(&second, 2)));
    assert_eq!(held.request.generation.get(), second.generation.get() + 1);
    assert_eq!((cell.shard(1), creates(&cell)), (second, made));
    let holding = (ShardState::ReplacementHeld, Some(Blocker::CorrelatedHold));
    assert_eq!(rows.last(), Some(&holding));
    assert_eq!(fired_on_parts("replacement-held", &parts), 1);
    let mut operator = Reconciler::new(reconciler_client(cell.store()));
    let released = operator.release_hold(&OperatorRelease::diagnosed(), &held);
    assert!(released.unwrap().value().released);
    until(&mut cell, Replaced::Flipped);
    let third = cell.shard(1);
    assert_eq!(third.generation.get(), second.generation.get() + 1);
    assert_eq!(creates(&cell), made + 1);
    assert_eq!(receipt(&cell, 1).unwrap().cause, exit_of(&second, 2));
}

fn pending(cell: &Cell, number: u32) -> Option<Receipt> {
    let record = cell.shard(number);
    receipt(cell, number).filter(|kept| kept.request.generation > record.generation)
}

#[test]
fn one_lost_host_named_for_two_unfenced_shards_is_replaced_for_each_in_turn() {
    let _open = open();
    let mut cell = Cell::with(4, 5, true, released());
    cell.run_until(200, Cell::designated);
    let named = [replace(&mut cell, 1), replace(&mut cell, 5)];
    assert_eq!(named[0].owner, named[1].owner);
    cell.lose(named[0].owner.get());
    let made = creates(&cell);
    let flipped = |cell: &Cell| {
        let after = [cell.shard(1), cell.shard(5)];
        (after.iter().zip(&named)).all(|(after, named)| after.generation > named.generation)
    };
    for _ in 0..2 * FLIP_TICKS {
        round(&mut cell);
        let open = [pending(&cell, 1), pending(&cell, 5)];
        let started = open.iter().flatten();
        assert!(started.clone().all(|kept| !kept.held));
        let units = started.filter(|kept| kept.phase != Phase::Open).count();
        assert!(units <= 1, "one replacement unit in the zone");
        if flipped(&cell) {
            break;
        }
    }
    assert!(flipped(&cell));
    assert_eq!(creates(&cell), made + 2);
    for (number, named) in [1, 5].into_iter().zip(&named) {
        assert_eq!(receipt(&cell, number).unwrap().cause, exit_of(named, 1));
        assert_eq!(record_of(&cell, named.active).state, VolumeState::Retired);
    }
}

#[test]
fn two_owners_lost_on_one_tick_hold_each_other_s_exit() {
    let _open = open();
    let mut cell = Cell::with(HOSTS, 2, true, released());
    cell.run_until(80, Cell::designated);
    let named = [replace(&mut cell, 1), replace(&mut cell, 2)];
    assert_ne!(named[0].owner, named[1].owner);
    let made = creates(&cell);
    for owner in named {
        cell.lose(owner.owner.get());
    }
    for _ in 0..60 {
        round(&mut cell);
    }
    for (number, named) in [1, 2].into_iter().zip(&named) {
        let held = pending(&cell, number).expect("a held start");
        assert_eq!((held.phase, held.held), (Phase::Open, true));
        assert_eq!(held.cause, exit_of(named, 1));
        assert_eq!(cell.shard(number), *named);
    }
    assert_eq!(creates(&cell), made);
}

#[test]
fn a_host_that_returns_behind_the_seal_changes_nothing_of_the_flip() {
    let _open = open();
    let (mut cell, named) = unfenced_zone(released());
    until(&mut cell, Replaced::Sealed);
    returns(&mut cell, named.owner.get());
    let mut live = 0;
    for _ in 0..FLIP_TICKS {
        let (tick, _) = round(&mut cell);
        let lost = tick.part.hosts.verdicts[verdict_at(HostEvidence::Lost)];
        live += usize::from(lost == 0);
        if cell.shard(1).generation > named.generation {
            break;
        }
    }
    assert!(live > 0, "the owner read live ahead of the flip");
    let after = cell.shard(1);
    assert_eq!(after.generation.get(), named.generation.get() + 1);
    assert_eq!(
        receipt(&cell, 1).unwrap().phase,
        Phase::Created(after.active)
    );
}

#[test]
fn a_fence_of_the_generation_ahead_of_the_seal_ends_the_exit_and_withdraws_the_spare() {
    let _open = open();
    let (mut cell, named) = unfenced_zone(released());
    until(&mut cell, Replaced::Named);
    let spare = cell.shard(1).spare.unwrap().0;
    returns(&mut cell, named.owner.get());
    first_acquisition(&cell, 1);
    let fenced = page_fence(&cell, 1);
    assert_eq!(fenced, (named.generation.get() << 32) | 2);
    let kinds = until(&mut cell, Replaced::Abandoned);
    assert!(!kinds.contains(&"seal"));
    let made = creates(&cell);
    for _ in 0..30 {
        let (_, outcomes) = round(&mut cell);
        assert_eq!(effects(&outcomes), []);
    }
    let record = cell.shard(1);
    assert_eq!((record.generation, record.spare), (named.generation, None));
    assert_eq!(record_of(&cell, spare).state, VolumeState::Retired);
    let kept = receipt(&cell, 1).unwrap();
    let read = (kept.attempt, kept.phase, kept.held, kept.cause);
    assert_eq!(read, (2, Phase::Open, false, Cause::Loss));
    let untouched = (
        creates(&cell),
        detaches(&cell, &named),
        page_fence(&cell, 1),
    );
    assert_eq!(untouched, (made, 0, fenced));
}

#[test]
fn an_exit_whose_owner_returns_unfenced_waits_and_pages_past_the_loss_stage_s_bound() {
    let _open = open();
    let (mut cell, named) = unfenced_zone(released());
    cell.run_until(60, |cell| pending(cell, 1).is_some());
    let from_us = cell.now_us;
    until(&mut cell, Replaced::Named);
    returns(&mut cell, named.owner.get());
    let (fenced, bound_us) = (page_fence(&cell, 1), cell.bounds.fence_us());
    let mut paged = None;
    for _ in 0..FLIP_TICKS {
        let (_, outcomes) = round(&mut cell);
        assert_eq!(effects(&outcomes), []);
        let alarm = Verdict::Alarm(Reason::Fence);
        if outcomes.iter().any(|outcome| outcome.verdict == alarm) {
            paged.get_or_insert(cell.now_us - from_us);
        }
    }
    let record = cell.shard(1);
    assert_eq!(record.generation, named.generation);
    assert!(record.spare.is_some());
    assert_eq!((detaches(&cell, &named), page_fence(&cell, 1)), (0, fenced));
    let paged = paged.expect("an alarm past the stage's bound");
    let late_us = bound_us + 2 * cell.bounds.config().tick_us;
    assert!(paged >= bound_us && paged <= late_us, "{paged} {bound_us}");
}

#[test]
fn a_seal_the_store_denies_pages_past_the_loss_stage_s_bound() {
    let _raised = WriterHeld::caused();
    let (mut cell, named) = unfenced_zone(released());
    cell.run_until(60, |cell| pending(cell, 1).is_some());
    let from_us = cell.now_us;
    until(&mut cell, Replaced::Named);
    let (fenced, bound_us) = (page_fence(&cell, 1), cell.bounds.fence_us());
    let denied = ReconcileError::Store(StoreError::Refused(Refusal::Denied));
    let (mut refused, mut paged) = (0, None);
    for _ in 0..FLIP_TICKS {
        let (_, outcomes) = round(&mut cell);
        assert_eq!(effects(&outcomes), []);
        let step = Verdict::Alarm(Reason::Step(denied));
        refused += usize::from(outcomes.iter().any(|outcome| outcome.verdict == step));
        let alarm = Verdict::Alarm(Reason::Fence);
        if outcomes.iter().any(|outcome| outcome.verdict == alarm) {
            paged.get_or_insert(cell.now_us - from_us);
        }
    }
    assert!(refused > 0, "the denial ahead of the bound");
    assert_eq!((detaches(&cell, &named), page_fence(&cell, 1)), (0, fenced));
    let paged = paged.expect("an alarm past the stage's bound");
    let late_us = bound_us + 2 * cell.bounds.config().tick_us;
    assert!(paged >= bound_us && paged <= late_us, "{paged} {bound_us}");
}

fn page_writes(cell: &Cell, number: u32) -> usize {
    let key = Key::Page(shard(number), 0);
    cell.store().0.borrow().versions(&key).len()
}

fn rejected(cell: &mut Cell) {
    for _ in 0..20 {
        let (_, outcomes) = round(cell);
        let made = |outcome: &Outcome| outcome.replaced == Some(Replaced::Rejected);
        if outcomes.iter().any(made) {
            return;
        }
    }
    panic!("no rejection within 20 ticks");
}

#[test]
fn a_volume_loss_behind_the_exit_s_start_keeps_the_seal_ahead_of_every_detach() {
    let _open = open();
    let (mut cell, named) = unfenced_zone(released());
    cell.run_until(60, |cell| pending(cell, 1).is_some());
    cell.fixture.world.volume(named.active, error());
    let mut sealed = false;
    for _ in 0..FLIP_TICKS {
        let (tick, outcomes) = round(&mut cell);
        assert!(sealed || detaches(&cell, &named) == 0, "{outcomes:?}");
        if effects(&outcomes).contains(&Replaced::Sealed) {
            let judged = read(&tick, 1).judgement;
            assert_eq!(
                (judged.health, judged.confirmed),
                (Some(Health::Lost), true)
            );
            sealed = true;
        }
        if cell.shard(1).generation > named.generation {
            break;
        }
    }
    assert!(sealed);
    let next = named.generation.get() + 1;
    assert_eq!(cell.shard(1).generation.get(), next);
    assert_eq!(page_fence(&cell, 1), next << 32);
}

#[test]
fn a_spare_rejected_ahead_of_the_seal_takes_page_0_past_the_version_a_seal_read() {
    let _open = open();
    let (mut cell, named) = unfenced_zone(released());
    until(&mut cell, Replaced::Named);
    let spare = cell.shard(1).spare.unwrap().0;
    let before = (page_fence(&cell, 1), page_writes(&cell, 1));
    cell.fixture.world.attach(spare, foreign_instance());
    for closed in [false, true] {
        match closed {
            true => cell.bounds = config_of(8).validate().unwrap(),
            false => cell.faults.borrow_mut().unread = Some(Key::Page(shard(1), 0)),
        }
        cell.restart();
        for _ in 0..12 {
            round(&mut cell);
            let stands = (record_of(&cell, spare).state, page_writes(&cell, 1));
            assert_eq!(stands, (VolumeState::Fresh, before.1), "closed {closed}");
        }
        cell.faults.borrow_mut().unread = None;
        cell.bounds = released();
    }
    cell.restart();
    rejected(&mut cell);
    assert_eq!(record_of(&cell, spare).state, VolumeState::Retired);
    assert_eq!(
        (page_fence(&cell, 1), page_writes(&cell, 1)),
        (before.0, before.1 + 1)
    );
    let made = creates(&cell);
    for _ in 0..20 {
        let (_, outcomes) = round(&mut cell);
        assert_eq!(effects(&outcomes), [], "{outcomes:?}");
    }
    let waits = (
        cell.shard(1).generation,
        page_fence(&cell, 1),
        creates(&cell),
    );
    assert_eq!(waits, (named.generation, before.0, made));
    assert_eq!(detaches(&cell, &named), 0);
}

#[test]
fn a_lost_spare_ahead_of_the_seal_is_withdrawn_only_behind_a_reading_of_page_0() {
    let _open = open();
    let (mut cell, _) = unfenced_zone(released());
    until(&mut cell, Replaced::Named);
    let spare = cell.shard(1).spare.unwrap().0;
    let before = page_writes(&cell, 1);
    cell.faults.borrow_mut().unread = Some(Key::Page(shard(1), 0));
    cell.fixture.world.volume(spare, error());
    for _ in 0..FLIP_TICKS {
        round(&mut cell);
        let stands = (
            record_of(&cell, spare).state,
            receipt(&cell, 1).unwrap().attempt,
        );
        assert_eq!(
            stands,
            (VolumeState::Fresh, 1),
            "a withdrawal on no reading"
        );
    }
    cell.faults.borrow_mut().unread = None;
    cell.run_until(FLIP_TICKS, |cell| receipt(cell, 1).unwrap().attempt == 2);
    assert_eq!(record_of(&cell, spare).state, VolumeState::Retired);
    assert!(
        page_writes(&cell, 1) > before,
        "the withdrawal's page write"
    );
}

#[test]
fn a_spare_rejected_behind_the_seal_gives_way_to_the_next_attempt_s_and_the_flip_stands() {
    for listing in ["available", "impaired", "unlisted"] {
        let _open = open();
        let (mut cell, named) = unfenced_zone(released());
        until(&mut cell, Replaced::Sealed);
        let spare = cell.shard(1).spare.unwrap().0;
        let made = creates(&cell);
        cell.fixture.world.attach(spare, foreign_instance());
        rejected(&mut cell);
        match listing {
            "impaired" => {
                let impaired = condition(ListedVolumeState::InUse, VolumeStatus::Impaired);
                cell.fixture.world.volume(spare, impaired);
            }
            "unlisted" => (cell.fixture.world.volumes).retain(|listed| listed.volume != spare),
            _ => {}
        }
        cell.run_until(2 * FLIP_TICKS, |cell| {
            cell.shard(1).generation > named.generation
        });
        let after = cell.shard(1);
        assert_eq!(after.generation.get(), named.generation.get() + 1);
        assert_ne!(after.active, spare);
        assert_eq!(record_of(&cell, spare).state, VolumeState::Retired);
        assert_eq!(creates(&cell), made + 1, "{listing}");
        let kept = receipt(&cell, 1).unwrap();
        let read = (kept.attempt, kept.phase, kept.cause);
        assert_eq!(read, (2, Phase::Created(after.active), exit_of(&named, 1)));
    }
}

#[test]
fn spares_rejected_behind_one_seal_stop_at_the_attempts_bound_and_wait_for_a_person() {
    let _open = open();
    let (mut cell, named) = unfenced_zone(released());
    until(&mut cell, Replaced::Sealed);
    let max = cell.bounds.config().create_attempts_max;
    let made = creates(&cell);
    for attempt in 1..=max {
        cell.run_until(FLIP_TICKS, |cell| {
            let kept = receipt(cell, 1).unwrap();
            kept.attempt == attempt && kept.phase.volume().is_some()
        });
        let spare = receipt(&cell, 1).unwrap().phase.volume().unwrap();
        cell.fixture.world.attach(spare, foreign_instance());
        rejected(&mut cell);
        assert_eq!(record_of(&cell, spare).state, VolumeState::Retired);
    }
    let mut alarms = 0;
    for _ in 0..40 {
        let (_, outcomes) = round(&mut cell);
        let raised = |outcome: &&Outcome| outcome.verdict == Verdict::Alarm(Reason::Attempts);
        alarms += outcomes.iter().filter(raised).count();
    }
    let kept = receipt(&cell, 1).unwrap();
    assert_eq!((kept.attempt, kept.phase), (max + 1, Phase::Open));
    assert_eq!(creates(&cell), made + max as usize - 1);
    assert!(alarms > 0);
    let sealed = (named.generation.get() + 1) << 32;
    let stands = (cell.shard(1).generation, page_fence(&cell, 1));
    assert_eq!(stands, (named.generation, sealed));
}

#[test]
fn a_sealed_exit_takes_no_hold_when_its_volume_reads_lost_beside_an_impaired_one() {
    for (respared, unread) in [(false, false), (true, false), (false, true)] {
        let _open = open();
        let (mut cell, named) = unfenced_zone(released());
        until(&mut cell, Replaced::Sealed);
        if respared {
            let spare = cell.shard(1).spare.unwrap().0;
            cell.fixture.world.attach(spare, foreign_instance());
            rejected(&mut cell);
        }
        let impaired = condition(ListedVolumeState::InUse, VolumeStatus::Impaired);
        cell.fixture.world.volume(volume(2), impaired);
        cell.fixture.world.volume(named.active, error());
        cell.faults.borrow_mut().unread = unread.then_some(Key::Page(shard(1), 0));
        let mut confirmed = false;
        for tick in 0..2 * FLIP_TICKS {
            if tick == 8 {
                cell.faults.borrow_mut().unread = None;
            }
            let (tick, _) = round(&mut cell);
            let judged = read(&tick, 1).judgement;
            confirmed |= judged.confirmed && judged.others > 0;
            let due = cell.zone.hold_due(zone_of(&tick), read(&tick, 1));
            let held = receipt(&cell, 1).unwrap().held;
            assert!(!held && !due, "a hold behind the seal, {respared} {unread}");
            if cell.shard(1).generation > named.generation {
                break;
            }
        }
        assert!(confirmed, "the survey read the loss beside another");
        let next = named.generation.get() + 1;
        assert_eq!(cell.shard(1).generation.get(), next, "{respared} {unread}");
    }
}

#[test]
fn a_move_that_holds_the_spare_s_host_holds_the_seal_until_it_ends() {
    use crate::failover::rollout::Bounds;
    let _open = open();
    let (mut cell, named) = unfenced_zone(released());
    until(&mut cell, Replaced::Named);
    let fence = page_fence(&cell, 1);
    let attacher = cell.shard(1).spare.unwrap().1;
    assert_ne!(attacher, named.owner);
    cell.bounds = cell.bounds.clone().served();
    cell.restart();
    let gate = StandbyGate::qualified();
    let bounds = Bounds::new(1, 1, 10 * S, 600 * S, 300 * S, 30 * S, 0, u64::MAX).unwrap();
    let deadline = core::num::NonZeroU32::new(20_000_000).unwrap();
    let opened = (cell.zone).open_deploy(&gate, bounds, deadline, 100, Predecessor::Read);
    assert_eq!(opened, Ok(()));
    let ids = [7, 8].map(|byte| crate::failover::rollout::MoveId::new([byte; 16]));
    let moves = vec![(attacher, ids[0]), (named.owner, ids[1])];
    let rebuilt = (cell.zone).rebuild_deploy(Vec::new(), moves, None, cell.now_us);
    assert_eq!(rebuilt, Some(Ok(())));
    for tick in 0..12 {
        let (_, outcomes) = round(&mut cell);
        assert_eq!(effects(&outcomes), [], "tick {tick}: {outcomes:?}");
        assert_eq!(page_fence(&cell, 1), fence, "tick {tick}");
    }
    assert_eq!(detaches(&cell, &named), 0);
    let ended = crate::failover::rollout::Command::HostMoved {
        host: attacher,
        id: ids[0],
    };
    assert_eq!(cell.zone.phased(ended), Ok(()));
    let kinds = until(&mut cell, Replaced::Sealed);
    assert!(
        cell.zone.moving().holds(named.owner),
        "the other move stands"
    );
    assert_eq!(kinds, ["seal"]);
    until(&mut cell, Replaced::Flipped);
    assert_eq!(cell.shard(1).generation.get(), named.generation.get() + 1);
}

#[test]
fn a_volume_loss_behind_an_ended_exit_is_held_on_its_own_evidence() {
    let _open = open();
    let (mut cell, named) = replaced_zone(released());
    let impaired = condition(ListedVolumeState::InUse, VolumeStatus::Impaired);
    cell.fixture.world.volume(volume(2), impaired);
    cell.lose(named.owner.get());
    cell.run_until(60, |cell| pending(cell, 1).is_some());
    let held = pending(&cell, 1).unwrap();
    assert_eq!((held.held, held.cause), (true, exit_of(&named, 1)));
    cell.fixture.world.volume(volume(2), in_use());
    let mut operator = Reconciler::new(reconciler_client(cell.store()));
    let released = operator.release_hold(&OperatorRelease::diagnosed(), &held);
    assert!(released.unwrap().value().released);
    until(&mut cell, Replaced::Named);
    returns(&mut cell, named.owner.get());
    first_acquisition(&cell, 1);
    until(&mut cell, Replaced::Abandoned);
    let ended = receipt(&cell, 1).unwrap();
    let read = (ended.attempt, ended.phase, ended.held, ended.released);
    assert_eq!(
        (read, ended.cause),
        ((2, Phase::Open, false, false), Cause::Loss)
    );
    let made = creates(&cell);
    cell.fixture.world.volume(volume(2), impaired);
    cell.fixture.world.volume(named.active, error());
    for _ in 0..40 {
        round(&mut cell);
    }
    let latched = receipt(&cell, 1).unwrap();
    let read = (latched.attempt, latched.phase, latched.held, latched.cause);
    assert_eq!(read, (2, Phase::Open, true, Cause::Loss));
    assert_eq!(
        (creates(&cell), cell.shard(1).generation),
        (made, named.generation)
    );
    let late = operator.release_hold(&OperatorRelease::diagnosed(), &held);
    assert_eq!(late.err(), Some(ReconcileError::Stale));
    for _ in 0..40 {
        round(&mut cell);
    }
    assert_eq!(receipt(&cell, 1).unwrap(), latched);
    assert_eq!(creates(&cell), made);
}

fn plant_cause(cell: &Cell, number: u32, cause: Cause) {
    use crate::storage::store::{Outcome, Store, Tracked, Write};
    let key = Key::Replacement(shard(number));
    let planted = Receipt {
        cause,
        ..receipt(cell, number).unwrap()
    };
    let expect = cell.store().0.borrow().current(&key).unwrap().version;
    let value = planted.encoded(&key).unwrap();
    let written = (cell.store().clone()).write(&key, &Write::Exact { expect, value });
    assert!(matches!(written, Outcome::Committed(_)), "{written:?}");
}

#[test]
fn an_open_exit_ends_at_its_owner_s_fence_and_at_another_owner_and_a_later_loss_stands_alone() {
    for fenced in [true, false] {
        let _open = open();
        let (mut cell, named) = replaced_zone(released());
        let impaired = condition(ListedVolumeState::InUse, VolumeStatus::Impaired);
        cell.fixture.world.volume(volume(2), impaired);
        cell.lose(named.owner.get());
        cell.run_until(60, |cell| pending(cell, 1).is_some());
        let held = pending(&cell, 1).unwrap();
        let started = (held.held, held.phase, held.cause);
        assert_eq!(started, (true, Phase::Open, exit_of(&named, 1)));
        let mut operator = Reconciler::new(reconciler_client(cell.store()));
        let released = operator.release_hold(&OperatorRelease::diagnosed(), &held);
        assert!(released.unwrap().value().released);
        returns(&mut cell, named.owner.get());
        match fenced {
            true => first_acquisition(&cell, 1),
            false => {
                let cause = Cause::OwnerLostUnfenced {
                    owner: host(named.owner.get() + 1),
                    attempts: 0,
                    run: 1,
                };
                plant_cause(&cell, 1, cause);
                cell.fixture.world.volume(volume(2), in_use());
            }
        }
        let made = creates(&cell);
        for _ in 0..40 {
            round(&mut cell);
        }
        let ended = receipt(&cell, 1).unwrap();
        let read = (ended.attempt, ended.phase, ended.held, ended.released);
        assert_eq!(read, (1, Phase::Open, false, false), "fenced {fenced}");
        assert_eq!((ended.cause, creates(&cell)), (Cause::Loss, made));
        cell.fixture.world.volume(named.active, error());
        for _ in 0..40 {
            round(&mut cell);
        }
        let after = receipt(&cell, 1).unwrap();
        assert_eq!((after.cause, after.attempt), (Cause::Loss, 1));
        let stands = (after.held, after.phase.volume().is_some(), creates(&cell));
        assert_eq!(stands, (fenced, !fenced, made + usize::from(!fenced)));
    }
}

#[test]
fn an_issued_exit_behind_its_owner_s_fence_settles_its_token_by_read_and_then_ends() {
    let _open = open();
    let (mut cell, named) = unfenced_zone(released());
    cell.fixture.world.provider.lose = usize::MAX;
    cell.run_until(60, |cell| {
        pending(cell, 1).is_some_and(|kept| kept.phase == Phase::Issued)
    });
    returns(&mut cell, named.owner.get());
    first_acquisition(&cell, 1);
    let (calls, made) = (cell.fixture.world.provider.calls, creates(&cell));
    assert_eq!(made, 2, "the create whose reply was lost made its volume");
    let orphan = cell.fixture.world.provider.created[1].1;
    for _ in 0..60 {
        round(&mut cell);
    }
    let ended = receipt(&cell, 1).unwrap();
    let read = (ended.attempt, ended.phase, ended.held, ended.cause);
    assert_eq!(read, (2, Phase::Open, false, Cause::Loss));
    assert_eq!(record_of(&cell, orphan).state, VolumeState::Retired);
    let provider = &cell.fixture.world.provider;
    assert_eq!((provider.calls, creates(&cell)), (calls, made));
    assert!(provider.reads > 0, "the token was settled by read");
    assert_eq!(cell.shard(1).generation, named.generation);
}

#[test]
fn a_shard_behind_an_exit_that_its_owner_s_fence_ended_gets_its_standby_s_enrollment() {
    let _open = open();
    let (mut cell, named) = unfenced_zone(released());
    until(&mut cell, Replaced::Named);
    returns(&mut cell, named.owner.get());
    first_acquisition(&cell, 1);
    until(&mut cell, Replaced::Abandoned);
    let ended = receipt(&cell, 1).unwrap();
    let left = (ended.attempt, ended.phase, ended.held, ended.cause);
    assert_eq!(left, (2, Phase::Open, false, Cause::Loss));
    let made = creates(&cell);
    let (mut reserved, mut records) = (0, 0);
    for _ in 0..40 {
        let (_, outcomes) = round(&mut cell);
        for outcome in &outcomes {
            match outcome.step {
                Step::Reserve { shard: at, .. } if at == shard(1) => {
                    reserved += usize::from(outcome.verdict == Verdict::Advance);
                }
                Step::RecordAttach { shard: at, .. } if at == shard(1) => records += 1,
                _ => {}
            }
        }
    }
    assert_eq!(reserved, 1, "one reservation of the shard's standby");
    assert!(records > 0, "the standby's attach record is planned");
    let record = cell.shard(1);
    let kept = (record.generation, record.owner, record.spare);
    assert_eq!(kept, (named.generation, named.owner, None));
    assert_eq!(receipt(&cell, 1).unwrap(), ended);
    assert_eq!(creates(&cell), made);
}

fn read(tick: &Tick, number: u32) -> &ShardRecords {
    let zone = tick.survey.observation().zone.as_ref().unwrap();
    let view = zone.shards.iter().find(|view| view.shard == shard(number));
    view.unwrap().records.as_ref().unwrap().as_ref().unwrap()
}

#[test]
fn two_owners_lost_beside_an_unread_shard_start_no_unheld_exit_and_start_held_once_it_reads() {
    let _open = open();
    let mut cell = Cell::with(HOSTS, 2, true, released());
    cell.run_until(80, Cell::designated);
    let named = [replace(&mut cell, 1), replace(&mut cell, 2)];
    assert_ne!(named[0].owner, named[1].owner);
    cell.faults.borrow_mut().unread = Some(Key::Shard(shard(2)));
    for owner in named {
        cell.lose(owner.owner.get());
    }
    let mut lost = false;
    for _ in 0..40 {
        let (tick, _) = round(&mut cell);
        lost |= read(&tick, 1).page_zero == Some(Ok(PageZero::Unfenced));
        assert!(
            pending(&cell, 1).is_none(),
            "a start beside an unread shard"
        );
    }
    assert!(lost, "the survey read the first shard's owner lost");
    cell.faults.borrow_mut().unread = None;
    for _ in 0..60 {
        round(&mut cell);
    }
    for (number, named) in [1, 2].into_iter().zip(&named) {
        let held = pending(&cell, number).expect("a held start");
        assert_eq!((held.phase, held.held), (Phase::Open, true));
        assert_eq!(held.cause, exit_of(named, 1));
    }
}

#[test]
fn an_impaired_volume_that_no_shard_names_holds_the_exit_s_start() {
    let _open = open();
    let (mut cell, named) = replaced_zone(released());
    let orphan = VolumeId::new("vol-0e").unwrap();
    reconciler(cell.store())
        .provision(
            shard(2),
            orphan,
            layout(),
            crate::failover::records::Reach::Shared,
        )
        .unwrap();
    let impaired = condition(ListedVolumeState::InUse, VolumeStatus::Impaired);
    cell.fixture.world.volume(orphan, impaired);
    let made = creates(&cell);
    for _ in 0..6 {
        let (tick, _) = round(&mut cell);
        assert_eq!(read(&tick, 1).page_zero, None, "a page read, owner live");
    }
    cell.lose(named.owner.get());
    cell.run_until(60, |cell| pending(cell, 1).is_some());
    let started = pending(&cell, 1).unwrap();
    let state = (started.phase, started.held, started.cause);
    assert_eq!(state, (Phase::Open, true, exit_of(&named, 1)));
    for _ in 0..20 {
        let (tick, _) = round(&mut cell);
        assert_eq!(read(&tick, 1).page_zero, None, "a page read, receipt held");
    }
    assert_eq!(creates(&cell), made);
}

#[test]
fn a_failed_read_of_page_0_keeps_the_shard_s_records_and_another_shard_s_loss_confirmed() {
    let _open = open();
    let (mut cell, named) = replaced_zone(released());
    let second = cell.shard(2);
    cell.lose(named.owner.get());
    cell.faults.borrow_mut().unread = Some(Key::Page(shard(1), 0));
    cell.fixture.world.volume(second.active, error());
    let mut failed = 0;
    for _ in 0..FLIP_TICKS {
        let (tick, _) = round(&mut cell);
        if read(&tick, 1).page_zero == Some(Err(StoreError::Unavailable)) {
            failed += 1;
            assert!(!tick.survey.observation().complete.store);
        }
        assert!(pending(&cell, 1).is_none(), "a start with no page reading");
        if cell.shard(2).generation > second.generation {
            break;
        }
    }
    assert!(failed > 0, "the survey asked for page 0");
    let replaced = cell.shard(2).generation.get();
    assert_eq!(replaced, second.generation.get() + 1);
    cell.faults.borrow_mut().unread = None;
    cell.run_until(2 * FLIP_TICKS, |cell| {
        cell.shard(1).generation > named.generation
    });
    assert_eq!(receipt(&cell, 1).unwrap().cause, exit_of(&named, 1));
}

#[test]
fn page_0_lost_once_answers_at_its_second_send_and_the_tick_reads_the_store_whole() {
    let _open = open();
    let (mut cell, _) = unfenced_zone(released());
    let mut read_page = 0;
    for _ in 0..FLIP_TICKS {
        cell.faults.borrow_mut().lost = Some(Key::Page(shard(1), 0));
        let tick = super::unfenced::surveyed(&mut cell);
        let sent = cell.faults.borrow_mut().lost.take().is_none();
        let page = read(&tick, 1).page_zero;
        assert_eq!(sent, page.is_some(), "the survey's read of page 0");
        if sent {
            assert_eq!(page, Some(Ok(PageZero::Unfenced)));
            assert!(tick.survey.observation().complete.store);
            assert_eq!(tick.resent, 1);
            read_page += 1;
        }
        cell.actuate(&tick.survey);
        cell.after_actuate();
        if pending(&cell, 1).is_some() {
            break;
        }
    }
    assert!(read_page > 0, "the survey asked for page 0");
    assert!(pending(&cell, 1).is_some(), "the exit starts");
}

#[test]
fn a_loop_restarted_behind_the_spare_s_retirement_ends_the_fenced_out_exit() {
    let _open = open();
    let (mut cell, named) = unfenced_zone(released());
    until(&mut cell, Replaced::Named);
    let spare = cell.shard(1).spare.unwrap().0;
    returns(&mut cell, named.owner.get());
    first_acquisition(&cell, 1);
    let fenced = page_fence(&cell, 1);
    let target = Target::of(&cell.shard(1));
    let request = Retirement::new(shard(1), spare, Role::Spare, target, Trigger::VolumeState);
    let mut other = Reconciler::new(reconciler_client(cell.store()));
    other.retire_spare(shard(1), &request.unwrap()).unwrap();
    assert_eq!(record_of(&cell, spare).state, VolumeState::Retired);
    let standing = receipt(&cell, 1).unwrap();
    assert_eq!(standing.phase, Phase::Created(spare));
    cell.restart();
    assert!(cell.zone.owed.is_empty());
    until(&mut cell, Replaced::Abandoned);
    let ended = receipt(&cell, 1).unwrap();
    let read = (ended.attempt, ended.phase, ended.held, ended.cause);
    assert_eq!(read, (2, Phase::Open, false, Cause::Loss));
    let record = cell.shard(1);
    let kept = (record.generation, record.active, page_fence(&cell, 1));
    assert_eq!(kept, (named.generation, named.active, fenced));
    assert_eq!(detaches(&cell, &named), 0);
}

#[test]
fn a_sealed_exit_flips_behind_a_withdrawn_release_and_behind_a_lowered_writer_s_limit() {
    for lowered in [false, true] {
        let (raised, _granted) = open();
        let (mut cell, named) = unfenced_zone(released());
        until(&mut cell, Replaced::Sealed);
        let sealed = (page_fence(&cell, 1), page_writes(&cell, 1));
        match lowered {
            true => drop(raised),
            false => {
                cell.bounds = config_of(8).validate().unwrap();
                cell.restart();
            }
        }
        assert!(cell.bounds.unfenced_exit().is_none(), "lowered {lowered}");
        cell.run_until(FLIP_TICKS, |cell| {
            cell.shard(1).generation > named.generation
        });
        let next = named.generation.get() + 1;
        assert_eq!(cell.shard(1).generation.get(), next, "lowered {lowered}");
        assert_eq!((page_fence(&cell, 1), page_writes(&cell, 1)), sealed);
        assert_eq!(receipt(&cell, 1).unwrap().cause, exit_of(&named, 1));
    }
}

#[test]
fn an_open_exit_whose_owner_returns_ahead_of_the_create_pages_at_the_loss_stage_s_bound() {
    let _open = open();
    let (mut cell, named) = unfenced_zone(released());
    cell.run_until(60, |cell| pending(cell, 1).is_some());
    let (from_us, made) = (cell.now_us, creates(&cell));
    returns(&mut cell, named.owner.get());
    let bound_us = cell.bounds.fence_us();
    let mut paged = None;
    for _ in 0..FLIP_TICKS {
        let (_, outcomes) = round(&mut cell);
        assert_eq!(effects(&outcomes), []);
        let alarm = Verdict::Alarm(Reason::Fence);
        if outcomes.iter().any(|outcome| outcome.verdict == alarm) {
            paged.get_or_insert(cell.now_us - from_us);
        }
    }
    let kept = pending(&cell, 1).unwrap();
    assert_eq!(
        (kept.phase, kept.held, creates(&cell)),
        (Phase::Open, false, made)
    );
    let paged = paged.expect("an alarm past the stage's bound");
    let late_us = bound_us + 2 * cell.bounds.config().tick_us;
    assert!(paged >= bound_us && paged <= late_us, "{paged} {bound_us}");
}

fn zone_of(tick: &Tick) -> &crate::failover::zone_loop::observe::ZoneView {
    tick.survey.observation().zone.as_ref().unwrap()
}

fn replace_step(tick: &Tick, number: u32) -> Option<Step> {
    let steps = &tick.survey.plan().steps;
    let of = |step: &&Step| matches!(step, Step::Replace { shard, .. } if shard.get() == number);
    steps.iter().find(of).copied()
}

#[test]
fn a_held_start_of_an_exit_runs_on_a_tick_whose_budgets_are_spent() {
    let _open = open();
    let mut cell = Cell::with(HOSTS, 2, true, released());
    cell.run_until(80, Cell::designated);
    let named = [replace(&mut cell, 1), replace(&mut cell, 2)];
    let mut config = config_of(8);
    config.unfenced_exit = Some(OperatorRelease::diagnosed());
    config.writes_per_tick = 1;
    cell.bounds = config.validate().unwrap();
    cell.restart();
    for owner in named {
        cell.lose(owner.owner.get());
    }
    let started = |cell: &Cell| [1, 2].map(|number| pending(cell, number).is_some());
    let mut free = None;
    for _ in 0..60 {
        let (tick, _) = round(&mut cell);
        if started(&cell) != [false, false] {
            free = Some([1, 2].map(|number| cell.zone.free(zone_of(&tick), shard(number))));
            break;
        }
    }
    assert_eq!(free, Some([true, true]), "the survey that plans the starts");
    assert_eq!(started(&cell), [true, true], "both starts on one write");
    for number in [1, 2] {
        let held = pending(&cell, number).expect("a held start");
        assert_eq!((held.phase, held.held), (Phase::Open, true));
    }
}

#[test]
fn an_exit_keeps_a_call_for_its_create_its_attach_and_its_detach_behind_the_seal() {
    let _open = open();
    let (mut cell, named) = unfenced_zone(released());
    let mut kept = Vec::new();
    for _ in 0..FLIP_TICKS {
        let (tick, outcomes) = round(&mut cell);
        if let Some(step) = replace_step(&tick, 1) {
            let calls = cell.zone.calls(zone_of(&tick), &step, &cell.fixture.world);
            let made = outcomes.iter().filter_map(|outcome| outcome.replaced);
            kept.extend(made.map(|effect| (effect, calls)));
        }
        if cell.shard(1).generation > named.generation {
            break;
        }
    }
    let at = |wanted: fn(&Replaced) -> bool| {
        let rows: Vec<bool> = (kept.iter().filter(|row| wanted(&row.0)))
            .map(|row| row.1)
            .collect();
        assert!(!rows.is_empty(), "{kept:?}");
        rows
    };
    let create = at(|effect| matches!(effect, Replaced::Created(_)));
    assert_eq!(create, [true], "the create");
    let attach = at(|effect| matches!(effect, Replaced::Requested(_)));
    assert_eq!(attach, [true], "the attach");
    assert_eq!(
        at(|effect| *effect == Replaced::Sealed),
        [false],
        "the seal"
    );
    let detach = at(|effect| matches!(effect, Replaced::Fenced(_)));
    assert!(detach.iter().all(|&kept| kept), "the detach: {kept:?}");
}

#[test]
fn an_exit_s_attach_its_naming_and_its_flip_designate_and_its_seal_does_not() {
    for unlisted in [false, true] {
        let _open = open();
        let (mut cell, named) = unfenced_zone(released());
        let mut seen = Vec::new();
        for _ in 0..FLIP_TICKS {
            let (tick, outcomes) = round(&mut cell);
            let designates = cell.zone.designates(&tick.survey);
            for effect in effects(&outcomes) {
                seen.push((kind(effect), designates));
                if unlisted && effect == Replaced::Named {
                    let owner = instance(named.owner.get());
                    cell.fixture.world.detach(named.active, owner);
                }
            }
            if cell.shard(1).generation > named.generation {
                break;
            }
        }
        let of = |wanted: &str| {
            let found = seen.iter().find(|(kind, _)| *kind == wanted);
            found.unwrap_or_else(|| panic!("no {wanted}: {seen:?}")).1
        };
        assert_eq!(
            (of("attach"), of("name"), of("seal"), of("flip")),
            (true, true, false, true),
            "unlisted {unlisted}: {seen:?}"
        );
    }
}

/// LOST-VOLUME-LAYOUT and ADMIT-BEFORE-RECEIPT on the unfenced exit: a directory that states another layout than
/// the active volume's record, and a provider that refuses the record's layout, each stop the exit ahead of its
/// receipt. Once the cause is put right the receipt holds the record's layout. An exit that takes the directory's
/// layout and passes neither stop writes its receipt at each stop.
#[test]
fn an_exit_at_a_layout_stop_writes_no_receipt_and_takes_the_record_s_layout_behind_it() {
    let _open = open();
    for refusing in [false, true] {
        let (mut cell, named) = replaced_zone(released());
        let held = record_of(&cell, named.active).layout;
        if refusing {
            cell.fixture.world.provider.volume_units = Some(held.units + 1);
        } else {
            let listing = cell.fixture.listing.as_mut().unwrap();
            listing.version += 1;
            listing.shards[0].layout.units = 2 * held.units;
        }
        cell.lose(named.owner.get());
        let made = creates(&cell);
        let mut stopped = 0;
        for _ in 0..30 {
            let (_, outcomes) = round(&mut cell);
            let layout = |outcome: &&Outcome| {
                let refused = |reason| matches!(reason, Reason::Step(ReconcileError::Layout(_)));
                matches!(outcome.verdict, Verdict::Alarm(reason) if refused(reason))
            };
            stopped += outcomes.iter().filter(layout).count();
            assert!(pending(&cell, 1).is_none(), "refusing {refusing}");
        }
        assert!(
            stopped > 0,
            "refusing {refusing}: the exit reached its stop"
        );
        assert_eq!(creates(&cell), made, "refusing {refusing}");
        if refusing {
            cell.fixture.world.provider.volume_units = None;
        } else {
            let listing = cell.fixture.listing.as_mut().unwrap();
            listing.version += 1;
            listing.shards[0].layout = held;
        }
        until(&mut cell, Replaced::Created(Ok(())));
        let kept = pending(&cell, 1).expect("the exit's receipt");
        assert_eq!(kept.layout, held, "refusing {refusing}");
    }
}

#[test]
fn an_open_exit_waits_out_a_failed_volume_listing_and_is_held_beside_an_impaired_volume() {
    let _open = open();
    let (mut cell, named) = unfenced_zone(released());
    cell.run_until(60, |cell| pending(cell, 1).is_some());
    let started = pending(&cell, 1).unwrap();
    assert_eq!((started.phase, started.held), (Phase::Open, false));
    let made = creates(&cell);
    let impaired = condition(ListedVolumeState::InUse, VolumeStatus::Impaired);
    cell.fixture.world.volume(volume(2), impaired);
    cell.fixture.world.faults.volumes = true;
    for _ in 0..8 {
        let (tick, _) = round(&mut cell);
        assert!(!read(&tick, 1).judgement.complete);
        assert_eq!(
            (pending(&cell, 1), creates(&cell)),
            (Some(started.clone()), made)
        );
    }
    cell.fixture.world.faults.volumes = false;
    let mut free = Vec::new();
    for _ in 0..6 {
        let (tick, _) = round(&mut cell);
        let judged = read(&tick, 1).judgement;
        if judged.complete && judged.others > 0 && !read(&tick, 1).receipt.as_ref().unwrap().held {
            free.push(cell.zone.free(zone_of(&tick), shard(1)));
        }
    }
    assert_eq!(free, [true], "the survey that plans the latch");
    let held = pending(&cell, 1).unwrap();
    let read = (held.phase, held.held, held.cause, creates(&cell));
    assert_eq!(read, (Phase::Open, true, exit_of(&named, 1), made));
}

#[test]
fn an_exit_starts_unheld_only_once_every_other_owner_reads_live_or_lost() {
    let _open = open();
    let mut cell = Cell::with(HOSTS, 2, true, released());
    cell.run_until(80, Cell::designated);
    let named = [replace(&mut cell, 1), replace(&mut cell, 2)];
    assert_ne!(named[0].owner, named[1].owner);
    let other = named[1].owner.get();
    cell.silent.push(other);
    cell.lose(named[0].owner.get());
    let mut unknown = 0;
    for _ in 0..12 {
        let (tick, _) = round(&mut cell);
        unknown += tick.part.hosts.verdicts[verdict_at(HostEvidence::Unknown)];
        assert!(
            pending(&cell, 1).is_none(),
            "a start beside an unread owner"
        );
    }
    assert!(unknown > 0, "the other owner read unknown");
    cell.silent.retain(|&silent| silent != other);
    cell.run_until(60, |cell| pending(cell, 1).is_some());
    let started = pending(&cell, 1).unwrap();
    let read = (started.phase, started.held, started.cause);
    assert_eq!(read, (Phase::Open, false, exit_of(&named[0], 1)));
}

#[test]
fn a_retained_exit_waits_under_a_closed_gate_and_ends_at_a_confirmed_volume_loss() {
    for (lowered, named_spare) in [(false, false), (true, false), (false, true)] {
        let (raised, _granted) = open();
        let (mut cell, named) = unfenced_zone(released());
        match named_spare {
            true => drop(until(&mut cell, Replaced::Named)),
            false => drop(cell.run_until(60, |cell| pending(cell, 1).is_some())),
        }
        let started = pending(&cell, 1).unwrap();
        match lowered {
            true => drop(raised),
            false => {
                cell.bounds = config_of(8).validate().unwrap();
                cell.restart();
            }
        }
        assert!(cell.bounds.unfenced_exit().is_none(), "lowered {lowered}");
        let stood = (creates(&cell), page_fence(&cell, 1), page_writes(&cell, 1));
        for _ in 0..12 {
            round(&mut cell);
            let waits = (pending(&cell, 1), creates(&cell), cell.shard(1).generation);
            let still = (Some(started.clone()), stood.0, named.generation);
            assert_eq!(waits, still, "{lowered} {named_spare}");
        }
        cell.fixture.world.volume(named.active, error());
        cell.run_until(2 * FLIP_TICKS, |cell| {
            cell.shard(1).generation > named.generation
        });
        let kept = receipt(&cell, 1).unwrap();
        let moved = u32::from(named_spare);
        assert_eq!(
            (kept.cause, kept.attempt),
            (Cause::Loss, started.attempt + moved)
        );
        if let Phase::Created(spare) = started.phase {
            assert_eq!(record_of(&cell, spare).state, VolumeState::Retired);
        }
        let ended = (creates(&cell), page_fence(&cell, 1), page_writes(&cell, 1));
        assert_eq!(
            ended,
            (stood.0 + 1, stood.1, stood.2),
            "{lowered} {named_spare}"
        );
    }
}

#[test]
fn a_spare_host_whose_report_states_another_instance_holds_the_seal() {
    let _open = open();
    let (mut cell, named) = unfenced_zone(released());
    until(&mut cell, Replaced::Named);
    let attacher = cell.shard(1).spare.unwrap().1.get();
    let fence = page_fence(&cell, 1);
    cell.fixture.stated.insert(attacher, instance(99));
    let mut alarms = 0;
    for _ in 0..20 {
        let (_, outcomes) = round(&mut cell);
        assert_eq!(effects(&outcomes), [], "{outcomes:?}");
        let raised = |outcome: &&Outcome| outcome.verdict == Verdict::Alarm(Reason::RowMismatch);
        alarms += outcomes.iter().filter(raised).count();
    }
    assert!(alarms > 0, "the step raised the contradiction");
    assert_eq!((page_fence(&cell, 1), detaches(&cell, &named)), (fence, 0));
    cell.fixture.stated.insert(attacher, instance(attacher));
    let kinds = until(&mut cell, Replaced::Flipped);
    assert!(kinds.contains(&"seal"), "{kinds:?}");
}

#[test]
fn an_ended_exit_whose_retirement_is_refused_keeps_no_entry_of_the_abandons_owed() {
    use crate::storage::store::{Outcome, Store, Tracked, Write};
    let _open = open();
    let (mut cell, named) = unfenced_zone(released());
    until(&mut cell, Replaced::Named);
    let spare = cell.shard(1).spare.unwrap().0;
    let key = Key::Volume(spare);
    let unnamed = crate::failover::records::VolumeRecord {
        shard: None,
        ..record_of(&cell, spare)
    };
    let expect = cell.store().0.borrow().current(&key).unwrap().version;
    let value = unnamed.encoded(&key).unwrap();
    let written = (cell.store().clone()).write(&key, &Write::Exact { expect, value });
    assert!(matches!(written, Outcome::Committed(_)), "{written:?}");
    returns(&mut cell, named.owner.get());
    first_acquisition(&cell, 1);
    let foreign = Verdict::Alarm(Reason::Step(ReconcileError::ForeignVolume));
    let mut refused = 0;
    for _ in 0..10 {
        let (_, outcomes) = round(&mut cell);
        refused += usize::from(outcomes.iter().any(|outcome| outcome.verdict == foreign));
        assert!(cell.zone.owed.is_empty(), "an entry ahead of any write");
    }
    assert!(refused > 0, "the retirement was refused");
    assert_eq!(record_of(&cell, spare).state, VolumeState::Fresh);
}

#[test]
fn the_survey_s_read_of_page_0_is_sent_again_behind_a_lost_send() {
    let _open = open();
    let (mut cell, _) = unfenced_zone(released());
    cell.run_until(60, |cell| pending(cell, 1).is_some());
    cell.faults.borrow_mut().lost = Some(Key::Page(shard(1), 0));
    let (tick, _) = round(&mut cell);
    assert_eq!(read(&tick, 1).page_zero, Some(Ok(PageZero::Unfenced)));
    assert!(
        cell.faults.borrow().lost.is_none(),
        "the first send was lost"
    );
    assert!(tick.survey.observation().complete.store);
}

#[test]
fn a_page_0_that_the_store_never_held_clears_the_store_s_view_and_starts_no_exit() {
    let _open = open();
    let mut cell = Cell::with(HOSTS, 2, true, released());
    cell.faults.borrow_mut().absent = Some(Key::Page(shard(1), 0));
    cell.run_until(80, |cell| cell.shard(2).standby.is_some());
    let named = replace(&mut cell, 1);
    cell.lose(named.owner.get());
    let mut absent = 0;
    for _ in 0..40 {
        let (tick, _) = round(&mut cell);
        if read(&tick, 1).page_zero == Some(Err(StoreError::Absent)) {
            absent += 1;
            let observation = tick.survey.observation();
            assert!(!observation.complete.store && observation.answered);
        }
        assert!(pending(&cell, 1).is_none(), "a start with no page 0");
    }
    assert!(absent > 0, "the survey asked for page 0");
}

#[test]
fn an_exit_held_beside_another_lost_owner_starts_held_under_a_directory_layout_that_the_provider_refuses()
 {
    let _open = open();
    let mut cell = Cell::with(HOSTS, 2, true, released());
    cell.run_until(80, Cell::designated);
    let named = [replace(&mut cell, 1), replace(&mut cell, 2)];
    assert_ne!(named[0].owner, named[1].owner);
    let stated = cell.fixture.listing.as_ref().unwrap().shards[0].layout;
    let (slots, entries) = (u64::from(stated.slots), u64::from(stated.entries));
    let units = crate::failover::records::prefix_floor(slots, entries).unwrap();
    let recorded = crate::failover::records::Layout { units, ..stated };
    assert_eq!(recorded.check_floor(), Ok(()));
    assert!(recorded.check_created().is_err());
    assert_eq!(stated.check_created(), Ok(()));
    plant_record(&cell, named[0].active, |record| record.layout = recorded);
    cell.fixture.world.provider.volume_units = Some(stated.units + 1);
    let calls = cell.fixture.world.provider.calls;
    for owner in named {
        cell.lose(owner.owner.get());
    }
    for _ in 0..60 {
        round(&mut cell);
    }
    let held = pending(&cell, 1).expect(
        "the record's layout passes the floor alone, the directory's can be created and the provider refuses \
         it: a held start",
    );
    assert_eq!(
        (held.phase, held.held, held.layout),
        (Phase::Open, true, stated)
    );
    assert_eq!(held.cause, exit_of(&named[0], 1));
    assert_eq!(
        cell.fixture.world.provider.calls, calls,
        "no create is asked for"
    );
}

#[test]
fn an_exit_at_a_layout_stop_leaves_the_zone_s_replacement_unit_to_the_next_exit() {
    use crate::failover::records::{Layout, LayoutRefusal, prefix_floor};
    for floor_only in [false, true] {
        let _open = open();
        let mut cell = Cell::with(4, 5, true, released());
        cell.run_until(200, Cell::designated);
        let named = [replace(&mut cell, 1), replace(&mut cell, 5)];
        assert_eq!(named[0].owner, named[1].owner);
        let held = record_of(&cell, named[0].active).layout;
        let units = prefix_floor(u64::from(held.slots), u64::from(held.entries)).unwrap();
        let floor = Layout { units, ..held };
        let refusal = match floor_only {
            true => floor.check_created().unwrap_err(),
            false => LayoutRefusal::Tag { listed: Some(held) },
        };
        let listing = cell.fixture.listing.as_mut().unwrap();
        listing.version += 1;
        if floor_only {
            listing.shards[0].layout = floor;
            plant_record(&cell, named[0].active, |record| record.layout = floor);
        } else {
            listing.shards[0].layout.units = 2 * held.units;
        }
        cell.lose(named[0].owner.get());
        let alarm = Verdict::Alarm(Reason::Step(ReconcileError::Layout(refusal)));
        let mut verdicts = Vec::new();
        for _ in 0..2 * FLIP_TICKS {
            let (tick, outcomes) = round(&mut cell);
            if let Some(step) = replace_of(&outcomes, 1) {
                verdicts.push(step.verdict);
                assert!(
                    step.verdict != alarm || cell.zone.free(zone_of(&tick), shard(1)),
                    "floor only {floor_only}: the step of a kept stop takes its turn on a tick whose budgets \
                     are spent"
                );
            } else if !verdicts.is_empty() {
                verdicts.push(Verdict::Wait(Reason::Unreported));
            }
            if cell.shard(5).generation > named[1].generation {
                break;
            }
        }
        assert!(
            cell.shard(5).generation > named[1].generation,
            "floor only {floor_only}: shard 1's exit stands at its layout stop, and shard 5's exit of the same \
             lost owner flips: {verdicts:?}"
        );
        assert!(!verdicts.is_empty(), "shard 1's exit reached its stop");
        let unraised: Vec<&Verdict> = verdicts.iter().filter(|read| **read != alarm).collect();
        assert_eq!(
            unraised,
            [] as [&Verdict; 0],
            "floor only {floor_only}: each tick from the first stop to shard 5's flip raises shard 1's refusal"
        );
        assert!(pending(&cell, 1).is_none(), "the stop writes no receipt");
        assert_eq!(cell.shard(1), named[0]);
        assert_eq!(receipt(&cell, 5).unwrap().cause, exit_of(&named[1], 1));
    }
}

#[test]
fn an_exit_whose_layout_is_put_right_behind_its_first_refusal_starts_no_receipt_beside_the_exit_that_holds_the_unit()
 {
    use crate::failover::records::LayoutRefusal;
    let _open = open();
    let mut cell = Cell::with(4, 5, true, released());
    cell.run_until(200, Cell::designated);
    let named = [replace(&mut cell, 1), replace(&mut cell, 5)];
    assert_eq!(named[0].owner, named[1].owner);
    let config = cell.bounds.config();
    assert_eq!(config.replacements_inflight_max, 1);
    assert!(config.writes_per_tick >= 2, "two writes left on each tick");
    let held = record_of(&cell, named[0].active).layout;
    let listing = cell.fixture.listing.as_mut().unwrap();
    listing.version += 1;
    listing.shards[0].layout.units = 2 * held.units;
    cell.lose(named[0].owner.get());
    let differs = LayoutRefusal::Tag { listed: Some(held) };
    let alarm = Verdict::Alarm(Reason::Step(ReconcileError::Layout(differs)));
    let refused = |cell: &mut Cell| {
        let (_, outcomes) = round(cell);
        replace_of(&outcomes, 1).map(|step| step.verdict) == Some(alarm)
    };
    assert!((0..2 * FLIP_TICKS).any(|_| refused(&mut cell)));
    assert_eq!((pending(&cell, 1), pending(&cell, 5)), (None, None));
    let listing = cell.fixture.listing.as_mut().unwrap();
    listing.version += 1;
    listing.shards[0].layout = held;
    let (_, outcomes) = round(&mut cell);
    let started: Vec<u32> = [1, 5]
        .into_iter()
        .filter(|&number| pending(&cell, number).is_some_and(|kept| !kept.held))
        .collect();
    assert_eq!(
        started,
        [5],
        "the tick that ends shard 1's stop starts shard 5's receipt, which holds the zone's one unit: {:?}",
        replace_of(&outcomes, 1)
    );
    let flipped = |cell: &Cell| {
        cell.shard(1).generation > named[0].generation
            && cell.shard(5).generation > named[1].generation
    };
    cell.run_until(4 * FLIP_TICKS, flipped);
    assert!(flipped(&cell), "both exits flip behind the stop's end");
}

fn outlived_exit(bounds: ZoneBounds) -> (Cell, ShardRecord, Receipt, usize) {
    outlived_exit_at(bounds, None, true)
}

fn outlived_exit_at(
    bounds: ZoneBounds,
    issued: Option<bool>,
    taken: bool,
) -> (Cell, ShardRecord, Receipt, usize) {
    let (mut cell, named) = unfenced_zone(bounds);
    cell.run_until(60, |cell| pending(cell, 1).is_some());
    if let Some(made) = issued {
        let provider = &mut cell.fixture.world.provider;
        match made {
            true => provider.lose = 1,
            false => provider.unsent = 1,
        }
        let issued = |kept: Receipt| kept.phase == Phase::Issued;
        cell.run_until(60, |cell| pending(cell, 1).is_some_and(issued));
    }
    let made = creates(&cell);
    let exit = pending(&cell, 1).unwrap();
    let phase = match issued {
        Some(_) => Phase::Issued,
        None => Phase::Open,
    };
    assert_eq!(
        (exit.phase, exit.held, exit.cause),
        (phase, false, exit_of(&named, 1)),
        "the exit's receipt stands open, with no create sent, or issued behind a create with no reply"
    );
    returns(&mut cell, named.owner.get());
    first_acquisition(&cell, 1);
    if !taken {
        for _ in 0..2 {
            round(&mut cell);
        }
        assert_eq!(cell.shard(1).owner, named.owner);
        assert_eq!(
            (pending(&cell, 1).as_ref(), issued.is_some()),
            (Some(&exit), true),
            "the owner's fence ended the exit, and its issued receipt stands while its token settles"
        );
        return (cell, named, exit, made);
    }
    let mut reserved = None;
    for _ in 0..60 {
        let (_, outcomes) = round(&mut cell);
        let slot = |outcome: &Outcome| match outcome.step {
            Step::Reserve {
                shard: at, host, ..
            } if at == shard(1) => Some(host),
            _ => None,
        };
        let advanced = |outcome: &&Outcome| outcome.verdict == Verdict::Advance;
        reserved = outcomes.iter().filter(advanced).find_map(slot);
        if reserved.is_some() {
            break;
        }
    }
    let successor = reserved.expect("the loop reserves a standby's slot beside the open exit");
    let served = reconciler_client(cell.store())
        .read::<ShardRecord>(Key::Shard(shard(1)))
        .unwrap();
    let designated = reconciler_client(cell.store())
        .designate(&served, Target::of(served.value()), successor)
        .unwrap();
    owner(cell.store())
        .take_over(&designated, Target::of(designated.value()), successor)
        .unwrap();
    let taken = cell.shard(1);
    assert_eq!(
        (taken.generation, taken.owner, taken.attempts),
        (named.generation, successor, 2),
        "the returned owner served the generation and its standby took the shard over within it"
    );
    assert_ne!(successor, named.owner);
    let kept = match issued {
        Some(_) => exit.clone(),
        None => Receipt {
            cause: Cause::Loss,
            ..exit.clone()
        },
    };
    assert_eq!(
        pending(&cell, 1).as_ref(),
        Some(&kept),
        "an issued receipt of the exit outlives the owner that its cause names, and an open one ended at that \
         owner's fence, at its own attempt"
    );
    (cell, named, exit, made)
}

fn replace_of(outcomes: &[Outcome], number: u32) -> Option<Outcome> {
    let replace = |outcome: &&Outcome| matches!(outcome.step, Step::Replace { shard: at, .. } if at == shard(number));
    outcomes.iter().find(replace).copied()
}

fn flips_by_one_create(cell: &mut Cell, named: &ShardRecord, (made, attempt): (usize, u32)) {
    let mut last = None;
    for _ in 0..2 * FLIP_TICKS {
        let (_, outcomes) = round(cell);
        last = replace_of(&outcomes, 1).map(|step| step.verdict).or(last);
        if cell.shard(1).generation > named.generation {
            break;
        }
    }
    let after = cell.shard(1);
    assert_eq!(
        after.generation.get(),
        named.generation.get() + 1,
        "the volume reads lost behind the takeover and the loss replaces it; the last Replace verdict: {last:?}"
    );
    let kept = receipt(cell, 1).unwrap();
    assert_eq!(
        (kept.cause, kept.phase, kept.attempt),
        (Cause::Loss, Phase::Created(after.active), attempt)
    );
    assert_eq!(
        creates(cell),
        made + 1,
        "one create, under the loss's receipt"
    );
}

#[test]
fn an_open_exit_whose_owner_served_and_then_lost_the_shard_to_a_takeover_gives_way_to_a_confirmed_loss()
 {
    let _open = open();
    let (mut cell, named, exit, made) = outlived_exit(released());
    cell.fixture.world.volume(named.active, error());
    flips_by_one_create(&mut cell, &named, (made, exit.attempt));
}

#[test]
fn an_exit_open_at_the_last_allowed_attempt_keeps_that_attempt_as_a_confirmed_loss() {
    let _open = open();
    let mut config = config_of(8);
    config.unfenced_exit = Some(OperatorRelease::diagnosed());
    config.create_attempts_max = 1;
    let (mut cell, named, exit, made) = outlived_exit(config.validate().unwrap());
    assert_eq!(exit.attempt, 1);
    cell.fixture.world.volume(named.active, error());
    let lost = |cell: &Cell| pending(cell, 1).is_some_and(|kept| kept.cause == Cause::Loss);
    for _ in 0..FLIP_TICKS {
        if lost(&cell) {
            break;
        }
        round(&mut cell);
    }
    let loss = pending(&cell, 1).unwrap();
    assert_eq!(
        (loss.cause, loss.attempt, loss.phase, loss.held),
        (Cause::Loss, exit.attempt, Phase::Open, false),
        "no create went out for the exit's attempt, and the change of cause keeps it"
    );
    let gate = StandbyGate::qualified();
    let mut other = Reconciler::new(reconciler_client(cell.store()));
    let (issued, wrote) = other.create_planned(&gate, &exit, (0, false), &mut cell.fixture.world);
    assert_eq!(
        (issued.map(|_| ()), wrote),
        (Err(ReconcileError::Stale), false),
        "a create planned for the exit's receipt issues nothing under the loss's"
    );
    assert_eq!((pending(&cell, 1), creates(&cell)), (Some(loss), made));
    flips_by_one_create(&mut cell, &named, (made, exit.attempt));
}

#[test]
fn an_issued_exit_that_outlived_its_cause_settles_by_a_read_of_its_token_and_gives_way_to_a_confirmed_loss()
 {
    for made in [false, true] {
        let _open = open();
        let (mut cell, named, exit, before) = outlived_exit_at(released(), Some(made), true);
        let calls = cell.fixture.world.provider.calls;
        cell.fixture.world.volume(named.active, error());
        flips_by_one_create(&mut cell, &named, (before, exit.attempt + 1));
        let provider = &cell.fixture.world.provider;
        let token = exit.token();
        assert!(
            provider.settles.iter().any(|(read, _)| *read == token),
            "made {made}: the loop reads the volumes under the exit's token"
        );
        assert_eq!(
            provider.calls,
            calls + 1,
            "made {made}: the one create behind the takeover is the loss's"
        );
        let under = |(sent, volume): &(String, VolumeId)| (*sent == token).then_some(*volume);
        let settled: Vec<VolumeId> = provider.created.iter().filter_map(under).collect();
        assert_eq!(settled.len(), usize::from(made), "made {made}");
        for volume in settled {
            assert_eq!(
                record_of(&cell, volume).state,
                VolumeState::Retired,
                "made {made}: the volume that the exit's create made is recorded and retired"
            );
        }
    }
}

#[test]
fn an_open_exit_that_outlived_its_cause_is_held_beside_an_impaired_peer_ahead_of_any_create() {
    for spent in [false, true] {
        let _open = open();
        let (mut cell, named, exit, made) = outlived_exit(released());
        let ended = pending(&cell, 1).unwrap();
        let whole = cell.bounds.clone();
        cell.fixture.world.volume(named.active, error());
        cell.fixture.world.volume(volume(2), warning());
        if spent {
            spent_writes(&mut cell, 0);
        }
        let mut latched = None;
        for _ in 0..40 {
            let (_, outcomes) = round(&mut cell);
            let kept = pending(&cell, 1).expect("a receipt pends");
            if kept.held {
                latched = replace_of(&outcomes, 1);
                break;
            }
            assert_eq!(
                kept, ended,
                "spent {spent}: a peer that recovers behind this tick would leave the loss unheld"
            );
        }
        let step = latched.map(|step| (step.verdict, step.replaced));
        assert_eq!(
            step,
            Some((Verdict::Wait(Reason::Held), Some(Replaced::Latched))),
            "spent {spent}: the loss beside an impaired peer latches the hold"
        );
        (cell.bounds, cell.zone.bounds) = (whole.clone(), whole);
        let held = pending(&cell, 1).unwrap();
        assert_eq!(
            (held.phase, held.held, held.released, held.cause),
            (Phase::Open, true, false, Cause::Loss),
            "spent {spent}: the hold stands on the receipt that the exit's end left"
        );
        assert_eq!(held.attempt, exit.attempt, "spent {spent}");
        cell.fixture.world.volume(volume(2), in_use());
        for _ in 0..40 {
            round(&mut cell);
        }
        assert_eq!(
            pending(&cell, 1).as_ref(),
            Some(&held),
            "spent {spent}: the peer recovered, and the one held receipt stands"
        );
        assert_eq!(
            creates(&cell),
            made,
            "spent {spent}: no create ahead of the release"
        );
        let mut operator = Reconciler::new(reconciler_client(cell.store()));
        let released = operator.release_hold(&OperatorRelease::diagnosed(), &held);
        assert!(released.unwrap().value().released);
        flips_by_one_create(&mut cell, &named, (made, held.attempt));
    }
}

/// CORRELATED-HOLD over an issued exit receipt that outlived its cause, on a step whose create waits. With a write
/// left, the loss sends the receipt's settling read, which reads no volume, and the step waits out the settling
/// time; with `spent`, the step has no write for the read and waits on the budget. A peer that reads impaired
/// during that wait, for three ticks or for one spent tick, latches the hold on its first tick, and the hold
/// outlives the peer's recovery. The wrong step this rejects passes the receipt to its create ahead of the hold,
/// returns the create's wait, and then opens and creates the loss's attempt with no operator's release.
fn held_while_its_create_waits(spent: bool, taken: bool) {
    let _open = open();
    let (mut cell, named, exit, made) = outlived_exit_at(released(), Some(false), taken);
    let whole = cell.bounds.clone();
    let token = exit.token();
    let reads = |cell: &Cell| {
        let settles = &cell.fixture.world.provider.settles;
        settles.iter().filter(|(read, _)| *read == token).count()
    };
    let before = reads(&cell);
    cell.fixture.world.volume(named.active, error());
    let (waits, impaired) = match spent {
        true => (Reason::Budget, 1),
        false => (Reason::Settling, 3),
    };
    if spent {
        spent_writes(&mut cell, 0);
    }
    let sent = before + usize::from(!spent);
    let waited = (0..FLIP_TICKS).any(|_| {
        let (_, outcomes) = round(&mut cell);
        let verdict = replace_of(&outcomes, 1).map(|step| step.verdict);
        verdict == Some(Verdict::Wait(waits)) && reads(&cell) == sent
    });
    assert!(waited, "the loss passes the exit's receipt to its create");
    assert_eq!(
        pending(&cell, 1).as_ref(),
        Some(&exit),
        "the create waits behind its settling read, or with no write for one, and the receipt stands unheld"
    );
    let calls = cell.fixture.world.provider.calls;
    cell.fixture.world.volume(volume(2), warning());
    for tick in 0..impaired {
        let (_, outcomes) = round(&mut cell);
        let kept = pending(&cell, 1).unwrap();
        assert_eq!(
            (kept.phase, kept.held, kept.released),
            (Phase::Issued, true, false),
            "impaired tick {tick}: the step stores the hold ahead of the create's wait: {:?}",
            replace_of(&outcomes, 1)
        );
    }
    (cell.bounds, cell.zone.bounds) = (whole.clone(), whole);
    let held = pending(&cell, 1).unwrap();
    cell.fixture.world.volume(volume(2), in_use());
    for _ in 0..80 {
        round(&mut cell);
    }
    assert_eq!(
        pending(&cell, 1).as_ref(),
        Some(&held),
        "the peer recovered and the settling time passed, and the held receipt stands"
    );
    let provider = &cell.fixture.world.provider;
    assert_eq!(
        (creates(&cell), provider.calls, reads(&cell)),
        (made, calls, sent),
        "no create and no further settling read ahead of the release"
    );
    let mut operator = Reconciler::new(reconciler_client(cell.store()));
    let released = operator.release_hold(&OperatorRelease::diagnosed(), &held);
    assert!(released.unwrap().value().released);
    let ended = |cell: &Cell| pending(cell, 1).is_some_and(|kept| kept.cause == Cause::Loss);
    cell.run_until(4 * FLIP_TICKS, ended);
    let loss = pending(&cell, 1).unwrap();
    assert_eq!(
        (loss.phase, loss.held, loss.released, loss.attempt),
        (Phase::Open, true, false, exit.attempt + 1),
        "the exit's release does not serve the loss: the settled token opens the next attempt, and the \
         write that ends it stores the loss's hold"
    );
    assert_eq!(
        creates(&cell),
        made,
        "no create ahead of the loss's own release"
    );
    let released = operator.release_hold(&OperatorRelease::diagnosed(), &loss);
    assert!(released.unwrap().value().released);
    flips_by_one_create(&mut cell, &named, (made, exit.attempt + 1));
}

#[test]
fn an_issued_exit_that_outlived_its_cause_is_held_by_a_peer_impaired_while_its_settling_time_runs()
{
    held_while_its_create_waits(false, true);
}

#[test]
fn an_issued_exit_that_outlived_its_cause_is_held_by_a_peer_impaired_on_a_tick_with_no_write_left()
{
    held_while_its_create_waits(true, true);
}

#[test]
fn an_issued_exit_that_its_owner_s_fence_ended_is_held_by_a_peer_impaired_while_its_settling_time_runs()
 {
    held_while_its_create_waits(false, false);
}

#[test]
fn an_issued_exit_that_its_owner_s_fence_ended_is_held_by_a_peer_impaired_on_a_tick_with_no_write_left()
 {
    held_while_its_create_waits(true, false);
}

fn plant_receipt(cell: &Cell, number: u32, change: impl FnOnce(&mut Receipt)) -> Receipt {
    use crate::storage::store::{Outcome, Store, Tracked, Write};
    let key = Key::Replacement(shard(number));
    let mut planted = receipt(cell, number).unwrap();
    change(&mut planted);
    let expect = cell.store().0.borrow().current(&key).unwrap().version;
    let value = planted.encoded(&key).unwrap();
    let written = (cell.store().clone()).write(&key, &Write::Exact { expect, value });
    assert!(matches!(written, Outcome::Committed(_)), "{written:?}");
    planted
}

#[test]
fn an_exit_that_a_loss_alone_ends_is_held_beside_an_impaired_peer_ahead_of_its_end() {
    let _open = open();
    let (mut cell, named) = unfenced_zone(released());
    cell.run_until(60, |cell| pending(cell, 1).is_some());
    let exit = pending(&cell, 1).unwrap();
    assert_eq!((exit.phase, exit.held), (Phase::Open, false));
    let made = creates(&cell);
    let plain = config_of(8).validate().unwrap();
    (cell.bounds, cell.zone.bounds) = (plain.clone(), plain);
    cell.fixture.world.volume(named.active, error());
    cell.fixture.world.volume(volume(2), warning());
    for _ in 0..40 {
        round(&mut cell);
        if pending(&cell, 1).as_ref() != Some(&exit) {
            break;
        }
    }
    let held = pending(&cell, 1).unwrap();
    assert_eq!(
        (held.phase, held.held, held.cause),
        (Phase::Open, true, exit.cause),
        "a loop with no release ends the exit behind a loss alone, and the hold beside an impaired peer goes first"
    );
    cell.fixture.world.volume(volume(2), in_use());
    for _ in 0..40 {
        round(&mut cell);
    }
    assert_eq!(
        (pending(&cell, 1).as_ref(), creates(&cell)),
        (Some(&held), made),
        "the peer recovered, and the held receipt stands with no create"
    );
    let mut operator = Reconciler::new(reconciler_client(cell.store()));
    let released = operator.release_hold(&OperatorRelease::diagnosed(), &held);
    assert!(released.unwrap().value().released);
    let lost = |cell: &Cell| pending(cell, 1).is_some_and(|kept| kept.cause == Cause::Loss);
    cell.run_until(40, lost);
    let loss = pending(&cell, 1).unwrap();
    assert_eq!(
        (loss.cause, loss.attempt, loss.held, loss.released),
        (Cause::Loss, exit.attempt, true, false),
        "behind the release the loss alone ends the exit at its own attempt, held: the exit's release does not \
         serve the loss"
    );
}

/// An open receipt of the exit that an operator released and that outlived its owner. The receipt stands through
/// the loss's confirmation on ticks with no write left. A peer reads impaired on one tick, and the write that
/// turns the receipt into the loss's stores the hold, with a write left and with none. The wrong step this
/// rejects writes the loss's receipt unheld, or waits on its budget, and the loss is created with no release of
/// its own once the peer reads healthy.
#[test]
fn a_released_open_exit_that_outlived_its_cause_ends_as_a_held_loss_beside_a_peer_impaired_for_one_tick()
 {
    for spent in [false, true] {
        let _open = open();
        let (mut cell, named, exit, made) = outlived_exit(released());
        let whole = cell.bounds.clone();
        let planted = plant_receipt(&cell, 1, |receipt| {
            receipt.cause = exit.cause;
            receipt.released = true;
        });
        spent_writes(&mut cell, 0);
        cell.fixture.world.volume(named.active, error());
        for _ in 0..20 {
            round(&mut cell);
        }
        let ended = pending(&cell, 1).unwrap();
        assert_eq!(
            (ended.held, ended.released, ended.cause),
            (true, false, Cause::Loss),
            "spent {spent}: the write that ends the released exit stores the loss's hold once the loss is \
             confirmed, on ticks with no write left and ahead of any impaired peer"
        );
        if !spent {
            (cell.bounds, cell.zone.bounds) = (whole.clone(), whole.clone());
        }
        cell.fixture.world.volume(volume(2), warning());
        round(&mut cell);
        cell.fixture.world.volume(volume(2), in_use());
        (cell.bounds, cell.zone.bounds) = (whole.clone(), whole);
        let held = pending(&cell, 1).unwrap();
        let read = (held.phase, held.held, held.released, held.cause);
        assert_eq!(
            (read, held.attempt),
            ((Phase::Open, true, false, Cause::Loss), exit.attempt),
            "spent {spent}: the write that ends the exit stores the loss's hold"
        );
        assert_eq!(
            first_loss(&cell, &planted),
            Some(held.clone()),
            "spent {spent}: no stored version states the loss unheld"
        );
        for _ in 0..40 {
            round(&mut cell);
        }
        assert_eq!(
            (pending(&cell, 1).as_ref(), creates(&cell)),
            (Some(&held), made),
            "spent {spent}: the peer recovered, and the held loss stands with no create"
        );
        let mut operator = Reconciler::new(reconciler_client(cell.store()));
        let released = operator.release_hold(&OperatorRelease::diagnosed(), held.request);
        assert!(released.unwrap().value().released);
        flips_by_one_create(&mut cell, &named, (made, held.attempt));
    }
}

#[test]
fn an_open_exit_whose_cause_names_another_owner_is_held_under_that_cause_on_ticks_with_no_write_left()
 {
    let _open = open();
    let (mut cell, named, exit, made) = outlived_exit(released());
    let planted = plant_receipt(&cell, 1, |receipt| receipt.cause = exit.cause);
    spent_writes(&mut cell, 0);
    cell.fixture.world.volume(named.active, error());
    cell.fixture.world.volume(volume(2), warning());
    for _ in 0..40 {
        round(&mut cell);
        if pending(&cell, 1).as_ref() != Some(&planted) {
            break;
        }
    }
    let held = pending(&cell, 1).unwrap();
    assert_eq!(
        (held.phase, held.held, held.cause, creates(&cell)),
        (Phase::Open, true, exit.cause, made),
        "the end of the exit waits for a write, and the latch stores the hold on the exit's own receipt"
    );
}

#[test]
fn a_create_planned_for_an_issued_exit_settles_by_a_read_where_the_shard_names_another_owner_than_its_cause()
 {
    let _open = open();
    let (mut cell, _, exit, made) = outlived_exit_at(released(), Some(false), true);
    let token = exit.token();
    let reads = |cell: &Cell| {
        let settles = &cell.fixture.world.provider.settles;
        settles.iter().filter(|(read, _)| *read == token).count()
    };
    let (calls, before) = (cell.fixture.world.provider.calls, reads(&cell));
    let gate = StandbyGate::qualified();
    let mut other = Reconciler::new(reconciler_client(cell.store()));
    let (created, _) = other.create_planned(&gate, &exit, (0, false), &mut cell.fixture.world);
    assert!(created.is_err(), "{created:?}");
    assert_eq!(
        (
            cell.fixture.world.provider.calls,
            creates(&cell),
            reads(&cell)
        ),
        (calls, made, before + 1),
        "the step's own read of the shard names another owner than the receipt's cause: one read of the token \
         and no create, whatever its plan read"
    );
    let kept = pending(&cell, 1).unwrap();
    assert_eq!(
        (kept.phase.volume(), kept.cause),
        (None, exit.cause),
        "the settling read records no volume and leaves the exit's cause"
    );
}

#[test]
fn a_latch_over_a_receipt_whose_cause_names_another_owner_holds_it_over_a_fenced_page_and_writes_no_page()
 {
    use crate::storage::store::Tracked;
    let _open = open();
    let (cell, _, exit, _) = outlived_exit_at(released(), Some(false), true);
    first_acquisition(&cell, 1);
    let key = Key::Page(shard(1), 0);
    let page = cell.store().0.borrow().current(&key).unwrap().version;
    let gate = StandbyGate::qualified();
    let mut other = Reconciler::new(reconciler_client(cell.store()));
    let asked = cell.store().0.borrow().requests(&key);
    let latched = other.latch(&gate, &exit).unwrap();
    assert!(latched.value().held);
    assert_eq!(latched.value().cause, exit.cause);
    assert_eq!(cell.store().0.borrow().current(&key).unwrap().version, page);
    assert_eq!(
        cell.store().0.borrow().requests(&key),
        asked,
        "the latch reads no page of an exit that is over"
    );
}

/// A released receipt of the exit that outlived its owner while it stood `Issued`, over a token that made no
/// volume (`made_volume` false) or one, which the loop records as `Created` and withdraws. The active volume's
/// loss is confirmed while the receipt stands, a peer reads impaired for one tick, with a write left or with
/// none, and reads healthy from then on. The write that ends the exit stores the loss's hold: over the empty
/// token at the attempt that the settled token opened, and over the made volume in the abandon's write. The
/// wrong step this rejects ends the exit as an unheld loss, and the create and the flip go out on the exit's
/// release.
fn a_released_exit_ends_as_a_held_loss(made_volume: bool, spent: bool, lapse: bool) {
    let _open = open();
    let (mut cell, named, exit, made) = outlived_exit_at(released(), Some(made_volume), true);
    let whole = cell.bounds.clone();
    let planted = plant_receipt(&cell, 1, |receipt| receipt.released = true);
    spent_writes(&mut cell, 0);
    cell.fixture.world.volume(named.active, error());
    for _ in 0..20 {
        round(&mut cell);
    }
    assert_eq!(
        pending(&cell, 1).as_ref(),
        Some(&planted),
        "premise: the released receipt of the exit stands issued while the loss is confirmed"
    );
    if !spent {
        (cell.bounds, cell.zone.bounds) = (whole.clone(), whole.clone());
    }
    cell.fixture.world.volume(volume(2), warning());
    round(&mut cell);
    cell.fixture.world.volume(volume(2), in_use());
    (cell.bounds, cell.zone.bounds) = (whole.clone(), whole);
    let mut recorded = false;
    let mut lapsed = !lapse;
    for _ in 0..4 * FLIP_TICKS {
        let settled = pending(&cell, 1).is_some_and(|kept| kept.phase != Phase::Issued);
        cell.fixture.world.faults.volumes = settled && !lapsed;
        lapsed |= settled;
        round(&mut cell);
        cell.fixture.world.faults.volumes = false;
        let kept = pending(&cell, 1).unwrap();
        recorded |= matches!(kept.phase, Phase::Created(_));
        if kept.cause == Cause::Loss {
            break;
        }
    }
    assert_eq!(
        recorded, made_volume,
        "a token that made a volume is recorded, and the receipt stands created ahead of its end"
    );
    let held = pending(&cell, 1).unwrap();
    let read = (held.phase, held.held, held.released, held.cause);
    assert_eq!(
        (read, held.attempt),
        ((Phase::Open, true, false, Cause::Loss), exit.attempt + 1),
        "spent {spent}: the write that ends a released exit beside a confirmed loss stores the loss's hold"
    );
    assert_eq!(
        first_loss(&cell, &planted),
        Some(held.clone()),
        "spent {spent}: no stored version states the loss unheld"
    );
    cell.restart();
    for _ in 0..40 {
        round(&mut cell);
    }
    assert_eq!(
        (
            pending(&cell, 1).as_ref(),
            creates(&cell),
            cell.shard(1).generation
        ),
        (Some(&held), made, named.generation),
        "spent {spent}: over a restart the held loss stands, with no create and no flip"
    );
    let mut operator = Reconciler::new(reconciler_client(cell.store()));
    let released = operator.release_hold(&OperatorRelease::diagnosed(), &held);
    assert!(released.unwrap().value().released);
    flips_by_one_create(&mut cell, &named, (made, held.attempt));
}

#[test]
fn a_released_issued_exit_over_an_empty_token_ends_as_a_held_loss_whatever_its_peers_read_at_its_end()
 {
    for spent in [false, true] {
        a_released_exit_ends_as_a_held_loss(false, spent, false);
    }
}

#[test]
fn a_released_exit_whose_token_made_a_volume_ends_from_created_as_a_held_loss_at_the_next_attempt()
{
    for spent in [false, true] {
        a_released_exit_ends_as_a_held_loss(true, spent, false);
    }
}

/// The survey reads an open exit beside an impaired peer, and the owner returns and fences page 0 ahead of the
/// latch. Over a whole volume the latch stores no hold and the next ticks end the exit unheld; over a volume
/// that the survey read lost the hold stands. The wrong latch this rejects holds over every fenced page, and a
/// served shard over a whole volume then stands held with no step that releases it.
#[test]
fn a_latch_behind_the_owner_s_fence_of_page_0_holds_an_exit_only_where_its_survey_read_the_volume_lost()
 {
    for lost in [false, true] {
        let _open = open();
        let (mut cell, named) = unfenced_zone(released());
        cell.run_until(60, |cell| pending(cell, 1).is_some());
        let started = pending(&cell, 1).unwrap();
        assert_eq!((started.phase, started.held), (Phase::Open, false));
        let whole = cell.bounds.clone();
        spent_writes(&mut cell, 0);
        if lost {
            cell.fixture.world.volume(named.active, error());
            for _ in 0..20 {
                round(&mut cell);
            }
        }
        assert_eq!(pending(&cell, 1).as_ref(), Some(&started));
        cell.fixture.world.volume(volume(2), warning());
        let mut latched = false;
        for _ in 0..6 {
            let survey = cell.survey();
            let zone = survey.observation().zone.as_ref().unwrap();
            let view = zone.shards.iter().find(|view| view.shard == shard(1));
            let seen = view.unwrap().records.as_ref().unwrap().as_ref().unwrap();
            let due = seen.judgement.others > 0 && seen.receipt.as_ref() == Some(&started);
            if due {
                returns(&mut cell, named.owner.get());
                first_acquisition(&cell, 1);
            }
            cell.actuate(&survey);
            cell.after_actuate();
            if due {
                latched = true;
                break;
            }
        }
        assert!(latched, "lost {lost}: a survey plans the latch");
        let kept = pending(&cell, 1).unwrap();
        assert_eq!(
            (kept.held, kept.cause, kept.phase),
            (lost, started.cause, Phase::Open),
            "lost {lost}: the latch holds over a fenced page only where its survey read the volume lost"
        );
        cell.fixture.world.volume(volume(2), in_use());
        (cell.bounds, cell.zone.bounds) = (whole.clone(), whole);
        for _ in 0..20 {
            round(&mut cell);
        }
        let after = pending(&cell, 1);
        match lost {
            true => assert_eq!(after.as_ref(), Some(&kept), "the held exit stands"),
            false => assert!(
                (after.as_ref()).is_none_or(|ended| !ended.held && ended.cause == Cause::Loss),
                "the exit that its owner's fence ended ends unheld: {after:?}"
            ),
        }
    }
}

#[test]
fn a_create_planned_for_an_open_exit_is_refused_stale_where_the_shard_names_another_owner_than_its_cause()
 {
    use crate::storage::store::Tracked;
    let _open = open();
    let (mut cell, _, exit, made) = outlived_exit(released());
    let planted = plant_receipt(&cell, 1, |receipt| receipt.cause = exit.cause);
    assert_eq!(planted, exit);
    let key = Key::Replacement(shard(1));
    let version = cell.store().0.borrow().current(&key).unwrap().version;
    let calls = cell.fixture.world.provider.calls;
    let gate = StandbyGate::qualified();
    let mut other = Reconciler::new(reconciler_client(cell.store()));
    let world = &mut cell.fixture.world;
    let (created, wrote) = other.create_planned(&gate, &planted, (0, false), world);
    assert!(matches!(created, Err(ReconcileError::Stale)), "{created:?}");
    assert_eq!(
        (wrote, cell.fixture.world.provider.calls, creates(&cell)),
        (false, calls, made),
        "no issue write and no provider call"
    );
    assert_eq!(
        cell.store().0.borrow().current(&key).unwrap().version,
        version
    );
    assert_eq!(pending(&cell, 1).as_ref(), Some(&planted));
}

/// An unreleased receipt of the exit at `Created`, its volume named spare, whose owner returns and fences page 0.
/// The active volume reads lost beside an impaired peer on ticks with no write left: the latch holds the receipt
/// as it stands, and the hold stands over a restart with the peer healthy and the writes back.
#[test]
fn an_ended_exit_at_created_with_its_spare_named_is_held_beside_an_impaired_peer_and_stands_over_a_restart()
 {
    let _open = open();
    let (mut cell, named) = unfenced_zone(released());
    until(&mut cell, Replaced::Named);
    let spare = cell.shard(1).spare.unwrap().0;
    let exit = pending(&cell, 1).unwrap();
    assert_eq!((exit.phase, exit.held), (Phase::Created(spare), false));
    returns(&mut cell, named.owner.get());
    first_acquisition(&cell, 1);
    let whole = cell.bounds.clone();
    spent_writes(&mut cell, 0);
    cell.fixture.world.volume(named.active, error());
    cell.fixture.world.volume(volume(2), warning());
    cell.run_until(40, |cell| pending(cell, 1).is_some_and(|kept| kept.held));
    let held = pending(&cell, 1).unwrap();
    assert_eq!(
        (held.phase, held.cause, held.released),
        (Phase::Created(spare), exit.cause, false),
        "the latch holds the ended exit at the phase and under the cause it stood at"
    );
    cell.restart();
    cell.fixture.world.volume(volume(2), in_use());
    (cell.bounds, cell.zone.bounds) = (whole.clone(), whole);
    for _ in 0..20 {
        round(&mut cell);
    }
    assert_eq!(pending(&cell, 1).as_ref(), Some(&held));
}

/// Page 0 is planted with a fence that reads unjudged. A latch over a receipt whose cause names the record's
/// owner reads the page and is refused `Conflict`, which shows the plant. A latch over the receipt that outlived
/// its owner holds it and leaves the page at the planted version: it reads no page.
#[test]
fn a_latch_over_an_outlived_receipt_holds_it_over_a_page_0_that_reads_unjudged_and_reads_no_page() {
    use crate::storage::store::{Outcome, Store, Tracked, Write};
    let _open = open();
    let (cell, _, exit, _) = outlived_exit_at(released(), Some(false), true);
    let key = Key::Page(shard(1), 0);
    let mut page: CoveragePage = stored(cell.store(), key);
    page.fence |= 1;
    let expect = cell.store().0.borrow().current(&key).unwrap().version;
    let value = page.encoded(&key).unwrap();
    let written = (cell.store().clone()).write(&key, &Write::Exact { expect, value });
    assert!(matches!(written, Outcome::Committed(_)), "{written:?}");
    let planted = cell.store().0.borrow().current(&key).unwrap().version;
    let gate = StandbyGate::qualified();
    let mut other = Reconciler::new(reconciler_client(cell.store()));
    plant_cause(&cell, 1, exit_of(&cell.shard(1), 1));
    let own = pending(&cell, 1).unwrap();
    assert_eq!(
        other.latch(&gate, &own).map(drop),
        Err(ReconcileError::Conflict),
        "premise: page 0 reads unjudged for a receipt whose cause names the record's owner"
    );
    plant_cause(&cell, 1, exit.cause);
    let asked = cell.store().0.borrow().requests(&key);
    let latched = other.latch(&gate, &exit).unwrap();
    assert!(latched.value().held);
    assert_eq!(
        cell.store().0.borrow().current(&key).unwrap().version,
        planted
    );
    assert_eq!(
        cell.store().0.borrow().requests(&key),
        asked,
        "the latch over an exit that is over reads no page"
    );
}

/// The volume listing fails on the first round behind the settled token, so the loop reads no health of the
/// active volume and no confirmed loss on the tick at which the exit would end. The released exit waits through
/// that tick and ends as a held loss once the loss reads confirmed again. The wrong step this rejects ends the
/// exit unheld on the lapsed reading, and the create goes out with no release of the loss.
#[test]
fn a_released_exit_whose_reading_of_the_loss_lapses_on_the_tick_of_its_end_waits_and_ends_as_a_held_loss()
 {
    for made_volume in [false, true] {
        a_released_exit_ends_as_a_held_loss(made_volume, false, true);
    }
}

/// A released receipt of the exit at `Created`, whose spare and active volume both read lost while the owner
/// still reads lost ahead of its fence: the survey plans the spare's withdrawal and no end of the exit. The
/// owner's fence of page 0 lands ahead of the retirement's volume write, so the abandon's own read finds the
/// exit over. The abandon takes the survey's reading of the loss and writes the loss held. The wrong step this
/// rejects passes no reading there and writes the loss unheld beside a confirmed loss.
#[test]
fn a_released_created_exit_whose_owner_fences_page_0_behind_the_survey_is_abandoned_as_a_held_loss()
{
    let _open = open();
    let (mut cell, named) = unfenced_zone(released());
    until(&mut cell, Replaced::Named);
    let spare = cell.shard(1).spare.unwrap().0;
    let mut client = owner(cell.store());
    let read = client.read::<ShardRecord>(Key::Shard(shard(1))).unwrap();
    client.bump(&read).unwrap();
    let exit = plant_receipt(&cell, 1, |receipt| receipt.released = true);
    assert_eq!(exit.phase, Phase::Created(spare));
    cell.fixture.world.volume(named.active, error());
    cell.fixture.world.volume(spare, error());
    let store = cell.store().clone();
    *cell.hook.borrow_mut() = Some((Key::Volume(spare), Box::new(move || fence(&store, 1))));
    let next = exit.attempt + 1;
    cell.run_until(4 * FLIP_TICKS, |cell| {
        receipt(cell, 1).is_some_and(|kept| kept.attempt == next)
    });
    assert!(
        cell.hook.borrow().is_none(),
        "the owner's fence landed ahead of a write of the spare's record"
    );
    let loss = receipt(&cell, 1).unwrap();
    assert_eq!(
        (loss.phase, loss.cause, loss.held, loss.released),
        (Phase::Open, Cause::Loss, true, false),
        "the abandon that finds the exit over writes the loss held on its survey's reading of the loss"
    );
}

/// The same fence behind the survey, over an active volume that reads impaired. The abandon that finds the exit
/// over writes no receipt: the release stands until the volume reads whole or lost, and a loss confirmed later is
/// held. The wrong step this rejects writes the loss unheld on the impaired reading, and its create then goes out
/// with no release of the loss.
#[test]
fn a_released_created_exit_over_behind_a_survey_that_read_the_volume_impaired_waits_and_ends_as_a_held_loss()
 {
    let _open = open();
    let (mut cell, named) = unfenced_zone(released());
    until(&mut cell, Replaced::Named);
    let spare = cell.shard(1).spare.unwrap().0;
    let mut client = owner(cell.store());
    let read = client.read::<ShardRecord>(Key::Shard(shard(1))).unwrap();
    client.bump(&read).unwrap();
    let exit = plant_receipt(&cell, 1, |receipt| receipt.released = true);
    cell.fixture.world.volume(named.active, warning());
    cell.fixture.world.volume(spare, error());
    let store = cell.store().clone();
    *cell.hook.borrow_mut() = Some((Key::Volume(spare), Box::new(move || fence(&store, 1))));
    let retired = |cell: &Cell| {
        let spare = stored::<VolumeRecord>(cell.store(), Key::Volume(spare));
        cell.hook.borrow().is_none() && spare.state >= VolumeState::Retired
    };
    cell.run_until(4 * FLIP_TICKS, retired);
    for _ in 0..4 {
        round(&mut cell);
    }
    let kept = receipt(&cell, 1).unwrap();
    assert_eq!(
        (kept.attempt, kept.cause, kept.released),
        (exit.attempt, exit.cause, true),
        "the release stands over a volume that reads neither whole nor lost"
    );
    cell.fixture.world.volume(named.active, error());
    let next = exit.attempt + 1;
    cell.run_until(4 * FLIP_TICKS, |cell| {
        receipt(cell, 1).is_some_and(|kept| kept.attempt == next)
    });
    let loss = receipt(&cell, 1).unwrap();
    assert_eq!(
        (loss.phase, loss.cause, loss.held, loss.released),
        (Phase::Open, Cause::Loss, true, false)
    );
}

/// Two owners read lost on one tick, each ahead of its fence, and each exit is held beside the other over a
/// whole volume. One owner returns and fences page 0: its exit is over and its hold was written while the exit
/// ran, beside no loss of its volume. The release of that exact hold lets the loop end the exit unheld over the
/// whole volume, and the shard's standby is enrolled.
#[test]
fn a_hold_written_while_an_exit_ran_is_released_once_the_exit_is_over_and_the_shard_enrolls_its_standby()
 {
    let _open = open();
    let mut cell = Cell::with(HOSTS, 2, true, released());
    cell.run_until(80, Cell::designated);
    let named = [replace(&mut cell, 1), replace(&mut cell, 2)];
    assert_ne!(named[0].owner, named[1].owner);
    for owner in named {
        cell.lose(owner.owner.get());
    }
    let held_at = |cell: &Cell, number: u32| pending(cell, number).is_some_and(|kept| kept.held);
    cell.run_until(100, |cell| held_at(cell, 1) && held_at(cell, 2));
    let held = pending(&cell, 1).unwrap();
    assert_eq!(
        (held.phase, held.cause),
        (Phase::Open, exit_of(&named[0], 1))
    );
    returns(&mut cell, named[0].owner.get());
    first_acquisition(&cell, 1);
    for _ in 0..10 {
        round(&mut cell);
    }
    assert_eq!(
        pending(&cell, 1).as_ref(),
        Some(&held),
        "the hold of the exit stands over a whole volume behind the owner's fence"
    );
    let mut operator = Reconciler::new(reconciler_client(cell.store()));
    let released = operator.release_hold(&OperatorRelease::diagnosed(), &held);
    assert!(released.unwrap().value().released);
    let mut reserved = false;
    for _ in 0..80 {
        let (_, outcomes) = round(&mut cell);
        let slot = |outcome: &Outcome| {
            outcome.verdict == Verdict::Advance
                && matches!(outcome.step, Step::Reserve { shard: at, .. } if at == shard(1))
        };
        reserved |= outcomes.iter().any(slot);
        if reserved {
            break;
        }
    }
    let ended = receipt(&cell, 1).unwrap();
    assert_eq!(
        (ended.cause, ended.held, ended.attempt),
        (Cause::Loss, false, held.attempt),
        "behind the release the exit ends unheld over the whole volume"
    );
    assert!(reserved, "the loop reserves a standby's slot for the shard");
}

/// A receipt of the exit whose cause names another owner than the shard record. A latch whose caller read no
/// loss of the active volume leaves it unheld and unchanged; a latch whose caller read the loss holds it.
#[test]
fn a_latch_over_an_outlived_receipt_holds_it_only_for_a_caller_that_read_the_volume_lost() {
    let _open = open();
    let (cell, _, exit, _) = outlived_exit_at(released(), Some(false), true);
    let gate = StandbyGate::qualified();
    let mut other = Reconciler::new(reconciler_client(cell.store()));
    let unheld = other.latch_over(&gate, &exit, false).unwrap();
    assert!(!unheld.value().held, "no loss read: no hold");
    assert_eq!(pending(&cell, 1).as_ref(), Some(&exit));
    let held = other.latch_over(&gate, &exit, true).unwrap();
    assert!(held.value().held);
}

fn bumped(cell: &Cell, number: u32) {
    let mut client = owner(cell.store());
    let read = client.read::<ShardRecord>(Key::Shard(shard(number)));
    client.bump(&read.unwrap()).unwrap();
}

fn stands_by(cell: &mut Cell) -> Host {
    let (record, standby) = (cell.shard(1), free_host(cell, &[]));
    let (bound, bounds) = (instance(standby.get()), *cell.bounds.bounds());
    plant_record(cell, record.active, |held| {
        held.push(EventKind::Attach, standby, ERA).unwrap();
        held.events.last_mut().unwrap().instance = Some(bound);
        for host in [record.owner, standby] {
            let pair = attach_pair(held, host.get());
            *held = held.enroll(host, pair, &bounds).unwrap().unwrap();
        }
    });
    cell.fixture.world.attach(record.active, bound);
    plant_shard(cell, 1, |record| record.standby = Some(standby));
    standby
}

fn nominated_round(cell: &mut Cell, standby: Host) -> (Tick, Vec<Outcome>) {
    let record = cell.shard(1);
    let entries = [nominating(&record, FRESH_US)];
    let waits = record.standby == Some(standby);
    let tick = publishing_tick(cell, waits.then_some((standby, &entries[..])));
    let outcomes = cell.actuate(&tick.survey);
    cell.after_actuate();
    (tick, outcomes)
}

fn takes(cell: &Cell, standby: Host) -> Result<(), Check> {
    let (record, held) = (cell.shard(1), cell.volume(1));
    let pair_of = |host: Host| {
        held.pairs
            .iter()
            .find(|pair| pair.host == host)
            .unwrap()
            .pair
    };
    let (own, holder) = (pair_of(standby), pair_of(record.owner));
    let entries = (held.pairs.iter().zip(1..))
        .map(|(held, at)| registrant(held.pair, at, held.pair == holder))
        .collect();
    let table = RefCell::new(Table { entries, rtype: 2 });
    let local = local_of(standby, held.volume, own);
    let done = take_over(cell, &table, (standby, own), &local).map_err(|refused| refused.check)?;
    assert!(invalidate(cell, done), "the new tenure serves");
    Ok(())
}

fn serves_by_takeover(cell: &mut Cell, standby: Host, ticks: usize) {
    let named = cell.shard(1);
    for _ in 0..ticks {
        match takes(cell, standby) {
            Ok(()) => {
                let after = cell.shard(1);
                let read = (after.generation, after.owner, after.standby);
                assert_eq!(read, (named.generation, standby, None));
                let own = (after.generation.get() << 32) | u64::from(2 * after.attempts);
                assert_eq!(page_fence(cell, 1), own);
                return;
            }
            Err(Check::Unfenced) => {}
            Err(check) => panic!("{check:?}"),
        }
        nominated_round(cell, standby);
        assert_eq!(cell.shard(1).generation, named.generation, "a flip");
    }
    panic!("no takeover within {ticks} ticks");
}

#[test]
fn no_exit_starts_beside_a_named_standby_and_its_takeover_serves_the_shard() {
    let _open = open();
    for marked in [true, false] {
        let (mut cell, named) = replaced_zone(released());
        bumped(&cell, 1);
        let standby = stands_by(&mut cell);
        cell.silent.push(named.owner.get());
        while marked && cell.volume(1).deposed(named.owner).is_none() {
            nominated_round(&mut cell, standby);
        }
        let made = creates(&cell);
        cell.lose(named.owner.get());
        let mut planned = 0;
        for _ in 0..10 {
            let (tick, outcomes) = nominated_round(&mut cell, standby);
            planned += usize::from(replaces(&tick, 1));
            if effects(&outcomes).contains(&Replaced::Sealed) {
                break;
            }
        }
        serves_by_takeover(&mut cell, standby, 100);
        let kept = receipt(&cell, 1).unwrap().request.generation;
        let read = (planned, kept, creates(&cell));
        assert_eq!(read, (0, named.generation, made), "{marked}");
    }
}

#[test]
fn a_standby_named_behind_the_exit_s_start_ends_the_exit_unsealed_and_takes_the_shard_over() {
    let _open = open();
    for surveyed in [false, true] {
        let (mut cell, _) = replaced_zone(released());
        bumped(&cell, 1);
        let named = cell.shard(1);
        cell.lose(named.owner.get());
        until(&mut cell, Replaced::Named);
        let (spare, fenced) = (cell.shard(1).spare.unwrap().0, page_fence(&cell, 1));
        let standby = match surveyed {
            true => stands_by(&mut cell),
            false => {
                let tick = publishing_tick(&mut cell, None);
                let standby = stands_by(&mut cell);
                let outcomes = cell.actuate(&tick.survey);
                cell.after_actuate();
                let refused = replace_of(&outcomes, 1).unwrap();
                let read = (refused.verdict, refused.replaced);
                assert_eq!(read, (Verdict::Wait(Reason::Moved), None));
                standby
            }
        };
        let (tick, outcomes) = nominated_round(&mut cell, standby);
        assert_eq!(read(&tick, 1).exit(), Exit::Ended, "{surveyed}");
        assert_eq!(effects(&outcomes), [Replaced::Abandoned], "{surveyed}");
        assert_eq!(page_fence(&cell, 1), fenced, "{surveyed}");
        assert_eq!(record_of(&cell, spare).state, VolumeState::Retired);
        serves_by_takeover(&mut cell, standby, 100);
        assert_eq!(cell.shard(1).active, named.active, "{surveyed}");
    }
}

#[test]
fn a_name_that_appears_behind_the_seal_ends_no_exit_and_the_flip_replaces_the_generation() {
    let _open = open();
    let (mut cell, _) = replaced_zone(released());
    bumped(&cell, 1);
    let named = cell.shard(1);
    cell.lose(named.owner.get());
    until(&mut cell, Replaced::Sealed);
    stands_by(&mut cell);
    let (tick, _) = round(&mut cell);
    assert_eq!(read(&tick, 1).exit(), Exit::Sealed);
    until(&mut cell, Replaced::Flipped);
    let after = cell.shard(1);
    let moved = (after.generation.get(), after.attempts, after.standby);
    assert_eq!(moved, (named.generation.get() + 1, 0, None));
}
