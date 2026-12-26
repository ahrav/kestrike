use crate::failover::loss::tests::{Plant, with_plant};
use crate::failover::loss::{Cause, Phase, RECEIPT_CAUSE_VERSION, Receipt, WriterHeld};
use crate::failover::reconcile::{OperatorRelease, ReconcileError, Reconciler};
use crate::failover::records::{CoveragePage, ShardRecord, VolumeState};
use crate::failover::report::alarm_tests::fired_on_parts;
use crate::failover::report::status::verdict_at;
use crate::failover::sim::host;
use crate::failover::zone_loop::Tick;
use crate::failover::zone_loop::actuate::{Outcome, Reason, Verdict};
use crate::failover::zone_loop::config::ZoneBounds;
use crate::failover::zone_loop::evidence::{HostEvidence, InstanceState};
use crate::failover::zone_loop::plan::Step;
use crate::failover::zone_loop::replace::Replaced;
use crate::failover::zone_loop::status::{Blocker, ShardState};
use crate::storage::store::sim::PageZeroGranted;
use crate::storage::store::{Key, Refusal, StoreError};

use super::actuate::{Cell, fence, owner, reconciler_client, shard, stored};
use super::config::{bounds, config_of};
use super::directory::instance;
use super::observe::{error, volume};
use super::replace::{FLIP_TICKS, receipt, record_of};
use super::unfenced::{create_unstarted, round, row_of};
use super::world::Event;

const HOSTS: u64 = 8;

fn released() -> ZoneBounds {
    let mut config = config_of(8);
    config.unfenced_exit = Some(OperatorRelease::diagnosed());
    config.validate().unwrap()
}

fn open() -> (WriterHeld, PageZeroGranted) {
    (
        WriterHeld::at(RECEIPT_CAUSE_VERSION),
        PageZeroGranted::set(),
    )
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
    for limit in [RECEIPT_CAUSE_VERSION - 2, RECEIPT_CAUSE_VERSION - 1] {
        let _granted = PageZeroGranted::set();
        let _held = WriterHeld::at(limit);
        let (mut cell, named) = unfenced_zone(released());
        idle(&mut cell, &named);
    }
    let _raised = WriterHeld::at(RECEIPT_CAUSE_VERSION);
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
    let released = operator.release_hold(&OperatorRelease::diagnosed(), held.request);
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
    assert_eq!(read, (2, Phase::Open, false, exit_of(&named, 1)));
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
    until(&mut cell, Replaced::Created(Ok(())));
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
