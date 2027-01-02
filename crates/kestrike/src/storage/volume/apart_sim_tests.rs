//! On a journaled tenure, `T` limits `retired_units` and `S` limits `apart_units`.

use std::sync::atomic::Ordering;

use super::super::super::evict::Commit;
use super::super::super::evict_tests::generous;
use super::super::super::lookup::LookupError;
use super::super::super::lookup_tests::lookup;
use super::super::super::publication_tests::{drain as serve, payload, reserved};
use super::super::super::publish_tests::{TRIES, budget, key};
use super::super::super::release::PLANT_RETURN_HELD;
use super::super::super::test_platform::TestPlatform;
use super::super::super::volume_fixture::{Device, arena_with};
use super::super::super::writable::{FillReserveError, WritableFill};
use super::super::super::{EXTENT_PAYLOAD, IO_UNIT, Storage};
use super::super::config::VolumeWatermarks;
use super::sim_tests::{sequence_storage_read, storage_changed, storage_with, tenure};
use super::suffix_sim_tests::{expiring, fail_first_write, publish, settle};
use crate::storage::budget::WorkBudget;

const SECOND: u64 = 1_000_000_000;

fn marks(retired_units: u64, apart_units: u64, read_units: u64) -> VolumeWatermarks {
    VolumeWatermarks {
        low_units: 4,
        min_free_slots: 1,
        retired_units,
        apart_units,
        read_units,
        spare_rights: 0,
    }
}

fn charges(storage: &Storage<TestPlatform>) -> (u64, u64, u64) {
    let mut access = storage.live_pool().unwrap().lock().unwrap();
    let mut tables = access.tables();
    let domain = *tables.domain;
    let charges = (
        domain.retired_units,
        domain.apart_units,
        tables.free_units(),
    );
    access.release();
    charges
}

fn sweep(storage: &Storage<TestPlatform>) -> (Option<Commit>, bool) {
    storage.pool().ask_sweep();
    step(storage)
}

fn step(storage: &Storage<TestPlatform>) -> (Option<Commit>, bool) {
    let report = storage.expire_step(&mut generous()).unwrap();
    (report.commit, report.at_bound)
}

fn removed(swept: (Option<Commit>, bool)) -> bool {
    matches!(swept, (Some(Commit::Evicted { .. }), false))
}

fn doomed<'s, 'a>(
    storage: &'s Storage<TestPlatform>,
    dev: &mut Device<'s, 'a>,
    names: std::ops::RangeInclusive<u8>,
) {
    for n in names {
        drop(expiring(storage, dev, n, SECOND));
    }
    settle(storage, &mut dev.volume, &dev.control);
    serve(storage);
    storage.platform.ticks(&[Some(SECOND)]);
}

fn complete<'s, 'a>(
    storage: &'s Storage<TestPlatform>,
    dev: &mut Device<'s, 'a>,
    n: u8,
    mut fill: WritableFill<'s, 'a, TestPlatform>,
) {
    dev.fill(&mut fill, &payload(&key(n), &[n; 40]));
    drop(
        fill.publish(&mut dev.volume, u64::MAX, TRIES, &mut budget())
            .unwrap(),
    );
    for shard in 0..2 {
        let mut budget = WorkBudget::new(1 << 20);
        storage
            .service_fills(crate::index::ShardIndex(shard), 8, &mut budget)
            .unwrap();
    }
}

fn held(storage: &Storage<TestPlatform>, free: u64) -> Result<(), String> {
    let now = charges(storage).2;
    if now == free {
        return Ok(());
    }
    Err(format!(
        "a unit returned under a right: {free} free units became {now}"
    ))
}
#[test]
fn an_expiry_wave_at_the_least_allowance_refuses_no_fill_while_the_pool_stands_free() {
    let storage = storage_with(1, Some(marks(1, 8, 1)));
    let buffers = arena_with(4, 9);
    let mut dev = tenure(&storage, &buffers, 16);
    doomed(&storage, &mut dev, 1..=4);
    let free = charges(&storage).2;
    for n in 1..=4 {
        assert!(removed(sweep(&storage)), "resident {n} of the wave");
    }
    assert_eq!(
        charges(&storage),
        (0, 4, free),
        "the wave's units stand apart from T = 1 and unreturned"
    );
    let fills: Vec<_> = (11..=13)
        .map(|n| reserved(&storage, &key(n), &[n; 40]).map(|fill| (n, fill)))
        .collect::<Result<_, _>>()
        .expect("no fill is refused beside the wave");
    let domain = storage.domain_report().unwrap();
    assert_eq!(
        (
            domain.free_units,
            domain.claimable_units,
            domain.reserve_units
        ),
        (free - 3, free - 4, 1),
        "three claims of one unit leave R free"
    );
    for (n, fill) in fills {
        complete(&storage, &mut dev, n, fill);
    }
    settle(&storage, &mut dev.volume, &dev.control);
    serve(&storage);
    assert_eq!(
        charges(&storage),
        (0, 0, free + 1),
        "the four units returned behind their blocks"
    );
    let mut reader = storage.register().unwrap();
    for n in 1..=4 {
        assert_eq!(
            lookup(&mut reader, &key(n), 4).err(),
            Some(LookupError::Missing)
        );
    }
}

#[test]
fn an_expiry_removal_keeps_its_unit_until_its_block_is_durable_and_refuses_no_fill_meanwhile() {
    let storage = storage_with(1, Some(marks(1, 8, 1)));
    let buffers = arena_with(4, 9);
    let mut dev = tenure(&storage, &buffers, 16);
    doomed(&storage, &mut dev, 1..=1);
    let free = charges(&storage).2;
    let lsn = storage.with_suffix(|log| log.head()).unwrap();
    assert!(removed(sweep(&storage)));
    fail_first_write(&mut dev, lsn);
    serve(&storage);
    let prefix = dev.volume.journal_words.prefix.load(Ordering::Acquire);
    assert!(prefix <= lsn, "premise: the REMOVE block is not durable");
    assert_eq!(
        charges(&storage),
        (0, 1, free),
        "I2: the unit waits for its REMOVE block"
    );
    let fill =
        reserved(&storage, &key(11), &[11; 40]).expect("no fill is refused while the unit waits");
    complete(&storage, &mut dev, 11, fill);
    settle(&storage, &mut dev.volume, &dev.control);
    serve(&storage);
    assert_eq!(
        charges(&storage),
        (0, 0, free),
        "the unit returned once its block persisted"
    );
}

#[test]
fn at_its_bound_the_sweep_rests_and_a_lookup_refuses_each_expired_resident() {
    let storage = storage_with(1, Some(marks(1, 2, 1)));
    let buffers = arena_with(4, 9);
    let mut dev = tenure(&storage, &buffers, 16);
    doomed(&storage, &mut dev, 1..=4);
    let free = charges(&storage).2;
    assert!(removed(sweep(&storage)) && removed(sweep(&storage)));
    assert_eq!(sweep(&storage), (None, true), "S = 2 units is used up");
    assert_eq!(charges(&storage), (0, 2, free));
    let mut reader = storage.register().unwrap();
    let refusals: Vec<_> = (1..=4)
        .filter_map(|n| lookup(&mut reader, &key(n), 4).err())
        .collect();
    let expired = |refusal: &&LookupError| **refusal == LookupError::Expired;
    assert_eq!(
        (refusals.len(), refusals.iter().filter(expired).count()),
        (4, 2),
        "no expired resident is served: two are removed and two refuse Expired"
    );
    let fill = reserved(&storage, &key(11), &[11; 40]).expect("no fill is refused at the bound");
    complete(&storage, &mut dev, 11, fill);
    settle(&storage, &mut dev.volume, &dev.control);
    serve(&storage);
    assert!(
        removed(sweep(&storage)),
        "the sweep goes on once units returned"
    );
}

/// The address-ordered sweep checks the `S` bound before scanning the queue.
#[test]
fn at_its_bound_the_sweep_by_place_reads_no_member_and_takes_the_oldest_once_units_returned() {
    let storage = storage_changed(|config| {
        config.volume.maintenance = Some(marks(1, 2, 1));
        config.volume.write_join = IO_UNIT as u32;
    });
    let buffers = arena_with(4, 9);
    let mut dev = tenure(&storage, &buffers, 16);
    let slots: Vec<usize> = (1..=4)
        .map(|n| expiring(&storage, &mut dev, n, SECOND).id().slot_index())
        .collect();
    settle(&storage, &mut dev.volume, &dev.control);
    serve(&storage);
    storage.platform.ticks(&[Some(SECOND)]);
    let free = charges(&storage).2;
    let step = || {
        storage.pool().ask_sweep();
        let report = storage.expire_step(&mut generous()).unwrap();
        let victim = match report.commit {
            Some(Commit::Evicted { victim, .. }) => Some(victim.slot_index()),
            _ => None,
        };
        (victim, report.visited, report.at_bound)
    };
    assert_eq!(step(), (Some(slots[0]), 1, false));
    assert_eq!(step(), (Some(slots[1]), 1, false));
    assert_eq!(
        step(),
        (None, 0, true),
        "S = 2 units is used up: the step reads no member"
    );
    assert_eq!(charges(&storage), (0, 2, free));
    settle(&storage, &mut dev.volume, &dev.control);
    serve(&storage);
    assert_eq!(
        charges(&storage),
        (0, 0, free + 2),
        "premise: both units returned"
    );
    assert_eq!(step(), (Some(slots[2]), 1, false));
    assert_eq!(step(), (Some(slots[3]), 1, false));
}
#[test]
fn a_claim_at_the_bound_refuses_clean_reserve_and_succeeds_once_the_removals_return() {
    const RESERVE: u64 = 60;
    let storage = storage_changed(|config| {
        config.volume.reserve_units = RESERVE;
        config.volume.maintenance = Some(VolumeWatermarks {
            low_units: RESERVE + 1,
            ..marks(1, 2, 1)
        });
    });
    let buffers = arena_with(4, 9);
    let mut dev = tenure(&storage, &buffers, 16);
    for n in 3..=5 {
        drop(publish(&storage, &mut dev, &key(n), &[n; 40]).unwrap());
    }
    doomed(&storage, &mut dev, 1..=2);
    assert_eq!(
        charges(&storage).2,
        RESERVE,
        "premise: five residents leave R free"
    );
    assert!(removed(sweep(&storage)) && removed(sweep(&storage)));
    assert_eq!(sweep(&storage), (None, true), "S = 2 units is used up");
    let domain = storage.domain_report().unwrap();
    assert_eq!(
        (
            domain.retired_units,
            domain.in_flight_units,
            domain.claimable_units
        ),
        (0, 2, 0),
        "the removals count in flight and no unit is claimable above R"
    );
    assert_eq!(
        reserved(&storage, &key(11), &[11; 40]).err(),
        Some(FillReserveError::CleanReserve),
        "the claim is refused for the units it lacks, with R kept"
    );
    settle(&storage, &mut dev.volume, &dev.control);
    serve(&storage);
    assert_eq!(charges(&storage), (0, 0, RESERVE + 2));
    let fill = reserved(&storage, &key(11), &[11; 40])
        .expect("the claim succeeds once the removals returned");
    complete(&storage, &mut dev, 11, fill);
}

#[test]
fn a_right_held_invalidated_object_leaves_the_allowance_once_its_block_is_durable() {
    let storage = storage_with(1, Some(marks(1, 4, 1)));
    let buffers = arena_with(4, 9);
    let mut dev = tenure(&storage, &buffers, 16);
    let lease = publish(&storage, &mut dev, &key(1), &[1; 40]).unwrap();
    settle(&storage, &mut dev.volume, &dev.control);
    serve(&storage);
    let free = charges(&storage).2;
    let mut budget = WorkBudget::new(1 << 20);
    storage.invalidate(&key(1), 4, &mut budget).unwrap();
    serve(&storage);
    assert_eq!(
        charges(&storage),
        (1, 0, free),
        "the removal charges T while its block is unwritten"
    );
    assert_eq!(
        reserved(&storage, &key(11), &[11; 40]).err(),
        Some(FillReserveError::RetiredPressure),
        "a refusal whose cause is the unwritten removal at T = 1"
    );
    settle(&storage, &mut dev.volume, &dev.control);
    serve(&storage);
    assert_eq!(
        charges(&storage),
        (0, 1, free),
        "the lease alone holds the unit, apart from T"
    );
    held(&storage, free).unwrap();
    let fill = reserved(&storage, &key(11), &[11; 40])
        .expect("no fill is refused for a unit a right holds");
    complete(&storage, &mut dev, 11, fill);
    drop(lease);
    serve(&storage);
    assert_eq!(
        charges(&storage),
        (0, 0, free),
        "the unit returned once the right was gone"
    );
}

#[test]
fn a_right_held_object_past_the_bound_stays_on_the_allowance_until_the_charge_apart_has_room() {
    let storage = storage_with(1, Some(marks(1, 2, 1)));
    let buffers = arena_with(4, 9);
    let mut dev = tenure(&storage, &buffers, 16);
    let first = publish(&storage, &mut dev, &key(1), &[1; 40]).unwrap();
    let second = publish(&storage, &mut dev, &key(2), &[2; 40]).unwrap();
    settle(&storage, &mut dev.volume, &dev.control);
    serve(&storage);
    let free = charges(&storage).2;
    for n in 1..=2 {
        let mut budget = WorkBudget::new(1 << 20);
        storage.invalidate(&key(n), 4, &mut budget).unwrap();
    }
    settle(&storage, &mut dev.volume, &dev.control);
    serve(&storage);
    assert_eq!(
        charges(&storage),
        (1, 1, free),
        "one object stands apart, S = 2 keeps one unit for the sweep, and the other stays at T = 1"
    );
    assert_eq!(
        reserved(&storage, &key(11), &[11; 40]).err(),
        Some(FillReserveError::RetiredPressure),
        "at the bound a fill is refused for the unit that stayed on T"
    );
    drop(first);
    serve(&storage);
    assert_eq!(
        charges(&storage),
        (0, 1, free + 1),
        "one unit returned, and the lease that is left holds its unit apart"
    );
    let fill = reserved(&storage, &key(11), &[11; 40]).expect("no fill is refused once T is clear");
    complete(&storage, &mut dev, 11, fill);
    drop(second);
    serve(&storage);
    assert_eq!(charges(&storage), (0, 0, free + 1));
}

thread_local! {
    static SCENE: std::cell::Cell<Option<&'static Storage<TestPlatform>>> =
        const { std::cell::Cell::new(None) };
}

#[test]
fn a_right_held_move_between_the_sweeps_selection_and_its_commit_leaves_the_expiry_its_room() {
    use super::super::super::evict::INTERPOSE_BEFORE_COMMIT;
    let storage: &'static Storage<TestPlatform> =
        Box::leak(Box::new(storage_with(1, Some(marks(2, 2, 1)))));
    let buffers = Box::leak(Box::new(arena_with(4, 9)));
    let mut dev = tenure(storage, buffers, 16);
    let leases = [1, 2].map(|n| publish(storage, &mut dev, &key(n), &[n; 40]).unwrap());
    doomed(storage, &mut dev, 3..=3);
    let free = charges(storage).2;
    for n in 1..=2 {
        let mut budget = WorkBudget::new(1 << 20);
        storage.invalidate(&key(n), 4, &mut budget).unwrap();
    }
    settle(storage, &mut dev.volume, &dev.control);
    assert_eq!(
        charges(storage),
        (2, 0, free),
        "premise: both leased objects stand on T behind durable removals, unserviced"
    );
    SCENE.with(|scene| scene.set(Some(storage)));
    INTERPOSE_BEFORE_COMMIT
        .with(|hook| hook.set(Some(|| serve(SCENE.with(std::cell::Cell::get).unwrap()))));
    let (commit, at_bound) = sweep(storage);
    let Some(Commit::Evicted { victim, .. }) = commit else {
        panic!("the sweep removes the expired resident: {commit:?}")
    };
    let mut access = storage.live_pool().unwrap().lock().unwrap();
    let expired_apart = access.tables().is_apart(victim.slot_index());
    access.release();
    assert!(
        expired_apart && !at_bound,
        "the expiry's unit stands apart behind the moves that service made under its selection"
    );
    assert_eq!(
        charges(storage),
        (1, 2, free),
        "one leased object moved and the other stays on T, which leaves the sweep its room"
    );
    let fill = reserved(storage, &key(11), &[11; 40]).expect("no fill is refused at T = 2");
    complete(storage, &mut dev, 11, fill);
    drop(leases);
}

#[test]
fn a_right_held_move_under_the_sweeps_selection_leaves_a_victim_of_three_units_its_room() {
    use super::super::super::evict::INTERPOSE_BEFORE_COMMIT;
    use super::super::super::publication_tests::filled;
    let storage: &'static Storage<TestPlatform> = Box::leak(Box::new(storage_changed(|config| {
        config.body_cap = 2 * IO_UNIT;
        config.volume.maintenance = Some(VolumeWatermarks {
            low_units: config.volume.reserve_units + 3,
            ..marks(3, 4, 1)
        });
    })));
    assert_eq!(
        storage.live_pool().unwrap().image.largest_units,
        3,
        "premise: the largest charge is three units"
    );
    let buffers = Box::leak(Box::new(arena_with(4, 9)));
    let mut dev = tenure(storage, buffers, 16);
    let leases = [1, 2].map(|n| publish(storage, &mut dev, &key(n), &[n; 40]).unwrap());
    let before = charges(storage).2;
    let fill = filled(storage, &mut dev, &key(3), &[3; 2 * IO_UNIT]);
    drop(
        fill.publish(&mut dev.volume, SECOND, TRIES, &mut budget())
            .unwrap(),
    );
    settle(storage, &mut dev.volume, &dev.control);
    serve(storage);
    storage.platform.ticks(&[Some(SECOND)]);
    let free = charges(storage).2;
    assert_eq!(
        before - free,
        3,
        "premise: the expired resident holds three units"
    );
    for n in 1..=2 {
        let mut budget = WorkBudget::new(1 << 20);
        storage.invalidate(&key(n), 4, &mut budget).unwrap();
    }
    settle(storage, &mut dev.volume, &dev.control);
    assert_eq!(
        charges(storage),
        (2, 0, free),
        "premise: both leased objects of one unit stand on T behind durable removals, unserviced"
    );
    SCENE.with(|scene| scene.set(Some(storage)));
    INTERPOSE_BEFORE_COMMIT
        .with(|hook| hook.set(Some(|| serve(SCENE.with(std::cell::Cell::get).unwrap()))));
    let (commit, at_bound) = sweep(storage);
    let Some(Commit::Evicted { victim, .. }) = commit else {
        panic!("the sweep removes the expired resident: {commit:?}")
    };
    let mut access = storage.live_pool().unwrap().lock().unwrap();
    let expired_apart = access.tables().is_apart(victim.slot_index());
    access.release();
    assert!(
        expired_apart && !at_bound,
        "the victim's three units stand apart: under its selection service moved one unit and kept S = 4 a largest charge"
    );
    assert_eq!(
        charges(storage),
        (1, 4, free),
        "one leased object moved, the other stays on T, and the victim's three units fill S"
    );
    drop(leases);
}

fn parked_expiry(serviced_first: bool) {
    use super::suffix_sim_tests::{RETIREMENT_BARRIER, hold_pool_gate_from_the_retirement};
    use crate::storage::allocation::RetireOutcome;
    let storage: &'static Storage<TestPlatform> =
        Box::leak(Box::new(storage_with(1, Some(marks(1, 8, 1)))));
    let buffers = Box::leak(Box::new(arena_with(4, 9)));
    let mut dev = tenure(storage, buffers, 16);
    doomed(storage, &mut dev, 1..=1);
    let free = charges(storage).2;
    let holder = hold_pool_gate_from_the_retirement(storage);
    storage.pool().ask_sweep();
    let report = storage.expire_step(&mut generous()).unwrap();
    RETIREMENT_BARRIER
        .with(|cell| cell.borrow().clone().unwrap())
        .wait();
    holder.join().unwrap();
    assert!(
        matches!(
            report.commit,
            Some(Commit::Evicted {
                retirement: RetireOutcome::Parked,
                ..
            })
        ) && report.mark_pending,
        "premise: the expiry's retirement parked on the held pool gate: {report:?}"
    );
    if serviced_first {
        serve(storage);
        assert_eq!(
            charges(storage),
            (1, 0, free),
            "premise: service retired the park onto T ahead of the mark"
        );
    }
    let applied = storage.evict_step(&mut generous(), |_, _| false).unwrap();
    assert_eq!((applied.stale_marks, applied.mark_pending), (0, false));
    serve(storage);
    assert_eq!(
        charges(storage),
        (0, 1, free),
        "the parked expiry's unit stands apart, unreturned behind its unwritten block"
    );
    let fill = reserved(storage, &key(11), &[11; 40])
        .expect("no fill is refused for a parked expiry at T = 1");
    complete(storage, &mut dev, 11, fill);
    settle(storage, &mut dev.volume, &dev.control);
    serve(storage);
    assert_eq!(charges(storage), (0, 0, free));
}

#[test]
fn a_parked_expiry_settles_its_unit_apart_when_its_mark_meets_the_park() {
    parked_expiry(false);
}

#[test]
fn a_parked_expiry_settles_its_unit_apart_when_service_retired_the_park_first() {
    parked_expiry(true);
}

/// Service retires a parked expiry onto `T`, where a claim is refused, and the expiry's mark then moves the unit to
/// the charge apart. That opens `T` and frees no unit. The uploads that wait for room look again where `take_room`
/// says that room came back, and the wrong form leaves that word clear.
#[test]
fn the_mark_of_a_parked_expiry_that_moves_its_unit_off_the_allowance_reads_as_a_return_of_room() {
    use super::suffix_sim_tests::{RETIREMENT_BARRIER, hold_pool_gate_from_the_retirement};
    let storage: &'static Storage<TestPlatform> =
        Box::leak(Box::new(storage_with(1, Some(marks(1, 8, 1)))));
    let buffers = Box::leak(Box::new(arena_with(4, 9)));
    let mut dev = tenure(storage, buffers, 16);
    doomed(storage, &mut dev, 1..=1);
    let free = charges(storage).2;
    let holder = hold_pool_gate_from_the_retirement(storage);
    storage.pool().ask_sweep();
    let parked = storage.expire_step(&mut generous()).unwrap();
    RETIREMENT_BARRIER
        .with(|cell| cell.borrow().clone().unwrap())
        .wait();
    holder.join().unwrap();
    assert!(parked.mark_pending, "premise: {parked:?}");
    serve(storage);
    assert_eq!(
        (
            charges(storage),
            reserved(storage, &key(11), &[11; 40]).err()
        ),
        ((1, 0, free), Some(FillReserveError::RetiredPressure)),
        "premise: the unit stands on T and a claim is refused for it"
    );
    let _ = storage.take_room();
    storage.evict_step(&mut generous(), |_, _| false).unwrap();
    assert_eq!(
        (charges(storage), storage.take_room()),
        ((0, 1, free), true)
    );
    drop(reserved(storage, &key(12), &[12; 40]).expect("a claim passes at the open allowance"));
}

#[test]
fn negative_control_a_right_held_unit_returned_early_is_caught() {
    let storage = storage_with(1, Some(marks(1, 4, 1)));
    let buffers = arena_with(4, 9);
    let mut dev = tenure(&storage, &buffers, 16);
    let lease = publish(&storage, &mut dev, &key(1), &[1; 40]).unwrap();
    settle(&storage, &mut dev.volume, &dev.control);
    serve(&storage);
    let free = charges(&storage).2;
    let mut budget = WorkBudget::new(1 << 20);
    storage.invalidate(&key(1), 4, &mut budget).unwrap();
    settle(&storage, &mut dev.volume, &dev.control);
    PLANT_RETURN_HELD.with(|plant| plant.set(true));
    serve(&storage);
    PLANT_RETURN_HELD.with(|plant| plant.set(false));
    assert_eq!(
        held(&storage, free),
        Err(format!(
            "a unit returned under a right: {free} free units became {}",
            free + 1
        ))
    );
    drop(lease);
}
#[test]
fn a_right_held_object_of_several_extents_moves_its_units_once_and_returns_them_extent_by_extent() {
    let storage = sequence_storage_read();
    let buffers = arena_with(4, 9);
    let mut dev = tenure(&storage, &buffers, 16);
    let empty = charges(&storage).2;
    let body = vec![7; EXTENT_PAYLOAD as usize + 1];
    let lease = publish(&storage, &mut dev, &key(1), &body).unwrap();
    settle(&storage, &mut dev.volume, &dev.control);
    serve(&storage);
    let free = charges(&storage).2;
    let units = empty - free;
    let mut budget = WorkBudget::new(1 << 20);
    storage.invalidate(&key(1), 4, &mut budget).unwrap();
    serve(&storage);
    assert_eq!(
        charges(&storage),
        (units, 0, free),
        "both extents charge T while the removal's block is unwritten"
    );
    settle(&storage, &mut dev.volume, &dev.control);
    serve(&storage);
    assert_eq!(
        charges(&storage),
        (0, units, free),
        "both extents moved once and the lease holds them"
    );
    held(&storage, free).unwrap();
    drop(lease);
    let mut returns = Vec::new();
    while charges(&storage).1 != 0 {
        assert!(returns.len() < 4, "the extents return: {returns:?}");
        storage.service(&mut generous()).unwrap();
        let (retired, apart, now) = charges(&storage);
        assert_eq!(
            (retired, apart + now),
            (0, units + free),
            "each unit counts once: apart or free"
        );
        returns.push(now);
    }
    assert_eq!(
        (returns.len(), returns.last()),
        (2, Some(&empty)),
        "one extent a visit: {returns:?}"
    );
}

#[test]
fn an_expired_resident_stands_with_room_and_leaves_charged_apart_once_the_volume_is_short() {
    const RESERVE: u64 = 60;
    const MARK: u64 = RESERVE + 2;
    let storage = storage_changed(|config| {
        config.volume.reserve_units = RESERVE;
        config.volume.maintenance = Some(VolumeWatermarks {
            low_units: MARK,
            ..marks(1, 2, 1)
        });
    });
    let buffers = arena_with(4, 9);
    let mut dev = tenure(&storage, &buffers, 16);
    doomed(&storage, &mut dev, 1..=3);
    let standing = |storage: &Storage<TestPlatform>| storage.expired_in_place();
    assert_eq!(charges(&storage), (0, 0, MARK));
    assert_eq!(step(&storage), (None, false), "with room the three stand");
    assert_eq!(standing(&storage), Some(3));
    drop(publish(&storage, &mut dev, &key(4), &[4; 40]).unwrap());
    assert!(removed(step(&storage)), "one unit short, one leaves");
    assert_eq!(charges(&storage), (0, 1, MARK - 1), "charged apart from T");
    assert_eq!(
        step(&storage),
        (None, false),
        "its unit in flight meets the mark"
    );
    assert_eq!(standing(&storage), Some(2));
    drop(publish(&storage, &mut dev, &key(5), &[5; 40]).unwrap());
    assert!(removed(step(&storage)), "short again, a second leaves");
    assert_eq!(
        charges(&storage),
        (0, 2, MARK - 2),
        "S = 2 units is used up"
    );
    assert_eq!(
        step(&storage),
        (None, false),
        "with room the step reads no bound"
    );
    assert_eq!(standing(&storage), Some(1));
    settle(&storage, &mut dev.volume, &dev.control);
    serve(&storage);
    assert_eq!(charges(&storage), (0, 0, MARK));
    assert_eq!(
        step(&storage),
        (None, false),
        "the returned units meet the mark"
    );
    let mut reader = storage.register().unwrap();
    assert_eq!(standing(&storage), Some(1));
    let refusals: Vec<_> = (1..=3)
        .filter_map(|n| lookup(&mut reader, &key(n), 4).err())
        .collect();
    let expired = |refusal: &&LookupError| **refusal == LookupError::Expired;
    assert_eq!(
        (refusals.len(), refusals.iter().filter(expired).count()),
        (3, 1)
    );
    for n in 4..=5 {
        drop(lookup(&mut reader, &key(n), 4).unwrap());
    }
}

#[test]
fn a_service_call_whose_every_retired_slot_waits_for_its_block_probes_no_word() {
    let storage = storage_with(1, Some(marks(4, 4, 1)));
    let buffers = arena_with(4, 9);
    let mut dev = tenure(&storage, &buffers, 16);
    for n in 1..=2 {
        drop(publish(&storage, &mut dev, &key(n), &[n; 40]).unwrap());
    }
    settle(&storage, &mut dev.volume, &dev.control);
    serve(&storage);
    let free = charges(&storage).2;
    for n in 1..=2 {
        let mut budget = WorkBudget::new(1 << 20);
        storage.invalidate(&key(n), 4, &mut budget).unwrap();
    }
    serve(&storage);
    let waiting = storage.service(&mut WorkBudget::new(1 << 10)).unwrap();
    assert_eq!(
        (
            waiting.probes,
            waiting.visited,
            waiting.awaiting_journal,
            waiting.pending,
            waiting.budget_exhausted
        ),
        (0, 0, 2, true, false),
        "both retired slots stand in the waiting set, so the call reads no summary word"
    );
    assert_eq!(charges(&storage), (2, 0, free), "no unit returned");
    settle(&storage, &mut dev.volume, &dev.control);
    let returned = storage.service(&mut WorkBudget::new(1 << 10)).unwrap();
    assert_eq!(
        (returned.serviced, returned.awaiting_journal),
        (2, 0),
        "the call behind the block's write visits both slots and returns them"
    );
    assert_eq!(charges(&storage), (0, 0, free + 2));
}
