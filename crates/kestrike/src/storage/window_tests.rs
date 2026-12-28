//! Among candidate windows, the kept run favors the fewest residents and breaks ties by favoring the fewest read residents.

use std::sync::atomic::Ordering;

use super::IO_UNIT;
use super::attempt_tests::invalidate;
use super::budget::WorkBudget;
use super::config::StorageConfig;
use super::evict::{Admit, Commit};
use super::extent::HeldPhase;
use super::lookup::LookupError;
use super::lookup_tests::{key, lookup, publish};
use super::maintain::MaintainReport;
use super::maintain_tests::{
    evicted_by, generous, maintain, resident, storage_arena, storage_capped, watermarks,
};
use super::owner::Storage;
use super::owner_fixture::{
    floor_marks, held_units, largest_charge, poison_shard, storage_from_configs,
};
use super::publish_tests::{RETRIES, TRIES, index_config, storage_config};
use super::reserve::ReserveError;
use super::seeded::SplitMix64;
use super::tables::release_extent;
use super::test_platform::TestPlatform;
use super::window::{PASS, REST_PASSES, ROUND, Stepped};
use super::{Maintained, VolumeWatermarks};
use crate::index::{IndexConfig, KeyHasher, ShardIndex};

const UNITS: usize = 32;
const SLOTS: usize = 40;
const KEPT: u64 = 4;

fn volume() -> Storage<TestPlatform> {
    storage_capped(
        UNITS,
        Some(watermarks(5, 1)),
        KEPT as usize * IO_UNIT - 2048,
    )
}

fn free(storage: &Storage<TestPlatform>, keys: &[u8]) {
    for &n in keys {
        invalidate(storage, &key(n)).unwrap();
    }
    let _ = storage.certify(&mut generous()).unwrap();
    storage.service(&mut generous()).unwrap();
}

fn filled(freed: &[u8]) -> Storage<TestPlatform> {
    let storage = volume();
    for n in 1..=31u8 {
        let id = publish(&storage, key(n), u64::MAX, &[n; 100]);
        assert_eq!(held_units(&storage, id), (u64::from(n) - 1, 1));
    }
    free(&storage, freed);
    storage
}

fn read(storage: &Storage<TestPlatform>, keys: &[u8]) {
    let mut reader = storage.register().unwrap();
    for &n in keys {
        drop(lookup(&mut reader, &key(n), RETRIES).unwrap());
    }
}

fn refuse_four(storage: &Storage<TestPlatform>) {
    let body = KEPT as usize * IO_UNIT - 2048;
    let refused = storage
        .reserve(Some(0), Some(body), &mut generous())
        .map(drop);
    assert_eq!(refused, Err(ReserveError::PayloadFull));
    assert_eq!(storage.domain_report().unwrap().kept_run, KEPT);
}

fn missing(storage: &Storage<TestPlatform>, keys: std::ops::RangeInclusive<u8>) -> Vec<u8> {
    let mut reader = storage.register().unwrap();
    keys.filter(|&n| lookup(&mut reader, &key(n), RETRIES).is_err())
        .collect()
}

fn runs(storage: &Storage<TestPlatform>) -> (u64, u64, u64) {
    let domain = storage.domain_report().unwrap();
    (
        domain.free_units,
        domain.longest_run,
        domain.in_flight_units,
    )
}

#[test]
fn a_kept_run_evicts_the_least_read_window_beside_its_longest_free_run() {
    let storage = filled(&[11, 12, 21, 26]);
    read(&storage, &[9, 10, 13]);
    assert_eq!(
        runs(&storage),
        (5, 2, 0),
        "units 10 and 11, 20, 25 and the reserve's 31"
    );
    refuse_four(&storage);
    assert_eq!(
        evicted_by(&storage, 60),
        2,
        "of the windows at units 8, 9 and 10, each two residents, the one at 10 holds one read resident"
    );
    assert_eq!(missing(&storage, 1..=31), [11, 12, 13, 14, 21, 26]);
    assert_eq!(runs(&storage), (7, 4, 0), "units 10 to 13 are one run");
    assert_eq!(storage.maintain_totals().placed, 2);
    assert_eq!(evicted_by(&storage, 60), 0, "the run stands");
}

#[test]
fn a_kept_run_evicts_the_window_of_the_fewest_residents_whatever_they_were_read() {
    let storage = volume();
    for n in 1..=29u8 {
        let body = if n == 9 { resident(3) } else { vec![n; 100] };
        let id = publish(&storage, key(n), u64::MAX, &body);
        let at = match n {
            1..=8 => (u64::from(n) - 1, 1),
            9 => (8, 3),
            _ => (u64::from(n) + 1, 1),
        };
        assert_eq!(held_units(&storage, id), at);
    }
    free(&storage, &[10, 11, 19, 24]);
    read(&storage, &[9]);
    assert_eq!(runs(&storage), (5, 2, 0), "units 11 and 12, 20, 25 and 31");
    refuse_four(&storage);
    assert_eq!(
        evicted_by(&storage, 60),
        1,
        "the window at unit 9 holds the three-unit resident alone, and those at 10 and 11 hold two"
    );
    assert_eq!(missing(&storage, 1..=29), [9, 10, 11, 19, 24]);
    assert_eq!(runs(&storage), (8, 5, 0), "units 8 to 12 are one run");
}

#[test]
fn a_leased_resident_moves_the_window_to_a_position_clear_of_it() {
    let storage = filled(&[11, 12, 21, 26]);
    read(&storage, &[9, 10, 13]);
    let mut reader = storage.register().unwrap();
    let lease = lookup(&mut reader, &key(14), RETRIES).unwrap();
    refuse_four(&storage);
    assert_eq!(
        evicted_by(&storage, 60),
        2,
        "the window at unit 10 holds the leased unit 13; of those at 8 and 9, each two read residents, the lower"
    );
    drop(lease);
    assert_eq!(missing(&storage, 1..=31), [9, 10, 11, 12, 21, 26]);
    assert_eq!(runs(&storage), (7, 4, 0), "units 8 to 11 are one run");
}

#[test]
fn a_span_with_a_leased_resident_in_every_position_passes_the_round_to_the_volume_s_first_units() {
    let storage = filled(&[11, 12, 21, 26]);
    let mut reader = storage.register().unwrap();
    let leases = [10, 13].map(|n| lookup(&mut reader, &key(n), RETRIES).unwrap());
    refuse_four(&storage);
    assert_eq!(
        evicted_by(&storage, 60),
        4,
        "units 9 and 12 are leased, so the round's second span is units 0 to 3"
    );
    drop(leases);
    assert_eq!(missing(&storage, 1..=31), [1, 2, 3, 4, 11, 12, 21, 26]);
    assert_eq!(runs(&storage), (9, 4, 0), "units 0 to 3 are one run");
}

#[test]
fn a_round_of_four_spans_with_no_position_rests_for_twelve_passes_of_steps() {
    let storage = filled(&[11, 12, 21, 26]);
    let mut reader = storage.register().unwrap();
    let leases: Vec<_> = (1..=31u8)
        .filter(|n| ![11, 12, 21, 26].contains(n))
        .map(|n| lookup(&mut reader, &key(n), RETRIES).unwrap())
        .collect();
    refuse_four(&storage);
    let live = storage.live_pool().unwrap();
    let step = || {
        let mut access = live.lock().unwrap();
        let (stepped, scanned, named) = storage.maintain.window().step(
            &mut access.tables(),
            live,
            KEPT as u32,
            10,
            (u64::MAX, &|_| false),
        );
        access.release();
        assert!(named.is_none(), "{named:?}");
        (stepped, scanned)
    };
    let round = ROUND as usize * SLOTS / 10;
    let rest = REST_PASSES as usize * SLOTS / 10;
    assert_eq!((round, rest), (16, 48));
    for cycle in 0..2 {
        for n in 1..=round {
            let stepped = match n == round {
                true => Stepped::Resting,
                false => Stepped::Passing,
            };
            assert_eq!(
                step(),
                (stepped, 10),
                "cycle {cycle}, step {n} of the round"
            );
        }
        for n in 1..=rest {
            assert_eq!(
                step(),
                (Stepped::Resting, 0),
                "cycle {cycle}, step {n} of the rest"
            );
        }
    }
    assert_eq!(storage.maintain_totals().evicted, 0);
    drop(leases);
}

#[test]
fn a_window_whose_extents_are_in_flight_is_the_one_window_of_its_run() {
    let storage = filled(&[11, 13, 21, 26]);
    assert_eq!(runs(&storage), (5, 1, 0), "units 10, 12, 20, 25 and 31");
    let mut pinned = storage.register().unwrap();
    let protected = pinned.enter().unwrap();
    refuse_four(&storage);
    assert_eq!(
        evicted_by(&storage, 200),
        2,
        "the window at unit 9 holds the residents of units 9 and 11 beside the free units 10 and 12"
    );
    assert_eq!(
        runs(&storage),
        (5, 1, 2),
        "one free unit and two in flight stand under the kept run of four"
    );
    drop(protected);
    drop(pinned);
    assert_eq!(evicted_by(&storage, 60), 0);
    assert_eq!(missing(&storage, 1..=31), [10, 11, 12, 13, 21, 26]);
    assert_eq!(runs(&storage), (7, 4, 0), "units 9 to 12 are one run");
}

#[test]
fn a_unit_that_no_slot_holds_keeps_the_window_clear_of_it() {
    let storage = filled(&[11, 12, 14, 21, 26]);
    let live = storage.live_pool().unwrap();
    let mut access = live.lock().unwrap();
    let taken = access
        .tables()
        .extents()
        .reserve(1, 0, 1 << 12, &mut generous())
        .unwrap();
    access.release();
    assert_eq!(taken.start_unit(), 13, "the lowest run of one unit");
    refuse_four(&storage);
    assert_eq!(
        evicted_by(&storage, 60),
        2,
        "the window at unit 10 holds unit 13; of those at 8 and 9, each two unread residents, the lower"
    );
    assert_eq!(missing(&storage, 1..=31), [9, 10, 11, 12, 14, 21, 26]);
    assert_eq!(runs(&storage), (7, 4, 0), "units 8 to 11 are one run");
    let mut access = live.lock().unwrap();
    release_extent(
        &mut access.tables().extents(),
        taken,
        HeldPhase::Reserved,
        0,
    );
    access.release();
}

#[test]
fn a_window_spares_the_object_published_into_the_kept_run_since_the_run_last_stood() {
    let storage = filled(&[11, 12, 21, 26]);
    refuse_four(&storage);
    assert_eq!(
        evicted_by(&storage, 60),
        2,
        "of the windows at units 8, 9 and 10, each two unread residents, the lowest"
    );
    assert_eq!(runs(&storage), (7, 4, 0), "units 8 to 11, 20, 25 and 31");
    let id = publish(&storage, key(40), u64::MAX, &resident(2));
    assert_eq!(
        held_units(&storage, id),
        (8, 2),
        "the one run of two units or more is the kept run, taken from its start"
    );
    assert_eq!(
        runs(&storage),
        (5, 2, 0),
        "units 10 and 11 stand under the kept run of four, and five free units meet the low mark"
    );
    assert_eq!(
        evicted_by(&storage, 60),
        2,
        "the window at unit 8 holds the new object alone, the one at 9 a unit of it, and the one at 10 two older residents"
    );
    assert_eq!(missing(&storage, 1..=31), [9, 10, 11, 12, 13, 14, 21, 26]);
    assert_eq!(
        missing(&storage, 40..=40),
        [0u8; 0],
        "the new object is found"
    );
    assert_eq!(runs(&storage), (7, 4, 0), "units 10 to 13 are one run");
}

#[test]
fn a_span_with_a_new_object_in_every_position_passes_the_round_on_and_spares_both() {
    let storage = filled(&[11, 12, 21, 26]);
    refuse_four(&storage);
    free(&storage, &[9, 10, 14, 15]);
    assert_eq!(
        runs(&storage),
        (9, 4, 0),
        "units 8 to 11, 13 and 14, 20, 25 and 31"
    );
    assert_eq!(evicted_by(&storage, 60), 0, "the run stands");
    let right = publish(&storage, key(41), u64::MAX, &resident(2));
    let left = publish(&storage, key(40), u64::MAX, &resident(2));
    assert_eq!(
        (held_units(&storage, right), held_units(&storage, left)),
        ((13, 2), (8, 2)),
        "the first takes the run of two units and the second the start of the kept run"
    );
    assert_eq!(runs(&storage), (5, 2, 0), "units 10 and 11, 20, 25 and 31");
    assert_eq!(
        evicted_by(&storage, 60),
        4,
        "the windows at units 8, 9 and 10 each hold a new object, so the round's second span, units 0 to 3, goes"
    );
    assert_eq!(
        missing(&storage, 1..=31),
        [1, 2, 3, 4, 9, 10, 11, 12, 14, 15, 21, 26]
    );
    assert_eq!(
        missing(&storage, 40..=41),
        [0u8; 0],
        "both new objects stay"
    );
    assert_eq!(runs(&storage), (9, 4, 0), "units 0 to 3 are one run");
}

#[test]
fn a_lease_behind_the_new_object_passes_the_round_on_and_spares_the_object() {
    let storage = filled(&[11, 12, 21, 26]);
    refuse_four(&storage);
    assert_eq!(evicted_by(&storage, 60), 2, "the window at unit 8");
    let mut reader = storage.register().unwrap();
    let lease = lookup(&mut reader, &key(13), RETRIES).unwrap();
    let id = publish(&storage, key(40), u64::MAX, &resident(2));
    assert_eq!(held_units(&storage, id), (8, 2));
    assert_eq!(
        evicted_by(&storage, 60),
        4,
        "the windows at units 8 and 9 hold the new object and the one at 10 the leased unit 12, so the round's \
         second span, units 0 to 3, goes"
    );
    drop(lease);
    assert_eq!(
        missing(&storage, 1..=31),
        [1, 2, 3, 4, 9, 10, 11, 12, 21, 26]
    );
    assert_eq!(
        missing(&storage, 40..=40),
        [0u8; 0],
        "the new object is found"
    );
    assert_eq!(runs(&storage), (9, 4, 0), "units 0 to 3 are one run");
}

#[test]
fn a_new_object_is_given_up_behind_a_whole_round_that_found_no_position() {
    let storage = filled(&[11, 12, 21, 26]);
    refuse_four(&storage);
    assert_eq!(evicted_by(&storage, 60), 2, "the window at unit 8");
    let met = storage.maintain.met_step.load(Ordering::Relaxed);
    let mut reader = storage.register().unwrap();
    let leases: Vec<_> = (1..=31u8)
        .filter(|n| ![9, 10, 11, 12, 21, 26].contains(n))
        .map(|n| lookup(&mut reader, &key(n), RETRIES).unwrap())
        .collect();
    let id = publish(&storage, key(40), u64::MAX, &resident(2));
    assert_eq!(held_units(&storage, id), (8, 2));
    let live = storage.live_pool().unwrap();
    let step = || {
        let mut access = live.lock().unwrap();
        let stepped = storage.maintain.window().step(
            &mut access.tables(),
            live,
            KEPT as u32,
            10,
            (met, &|_| false),
        );
        access.release();
        stepped
    };
    let whole = (ROUND as usize + 1) * SLOTS / 10;
    assert_eq!(whole, 20);
    for n in 1..whole {
        assert!(
            matches!(step(), (Stepped::Passing, 10, None)),
            "step {n}: the round's four spans hold the new object or a leased unit in every position"
        );
    }
    let (stepped, scanned, named) = step();
    assert_eq!((stepped, scanned), (Stepped::Named, 10));
    assert_eq!(
        named.map(|(victim, units)| (victim.id, units)),
        Some((id, 2)),
        "behind the round the span around the free run gives up the window at unit 8, which holds the new \
         object alone"
    );
    assert_eq!(evicted_by(&storage, 60), 1);
    drop(leases);
    assert_eq!(missing(&storage, 1..=31), [9, 10, 11, 12, 21, 26]);
    assert_eq!(missing(&storage, 40..=40), [40]);
    assert_eq!(runs(&storage), (7, 4, 0), "units 8 to 11 are one run");
}

#[test]
fn an_object_stays_new_behind_sixty_five_later_binds_until_the_run_stands() {
    let storage = filled(&[11, 12, 16, 18, 21, 26]);
    refuse_four(&storage);
    assert_eq!(evicted_by(&storage, 60), 2, "the window at unit 8");
    assert_eq!(
        runs(&storage),
        (9, 4, 0),
        "units 8 to 11, 15, 17, 20, 25 and 31"
    );
    let id = publish(&storage, key(40), u64::MAX, &resident(2));
    assert_eq!(held_units(&storage, id), (8, 2));
    for n in 100..163u8 {
        publish(&storage, key(n), u64::MAX, &[n; 100]);
        free(&storage, &[n]);
    }
    for n in [50, 51] {
        publish(&storage, key(n), u64::MAX, &[n; 100]);
    }
    assert_eq!(
        runs(&storage),
        (5, 2, 0),
        "63 binds left again and two stay in runs of one unit; units 10 and 11 stand"
    );
    assert_eq!(
        evicted_by(&storage, 60),
        2,
        "the windows at units 8 and 9 hold the object, which is new by its step whatever was bound behind it"
    );
    assert_eq!(
        missing(&storage, 1..=31),
        [9, 10, 11, 12, 13, 14, 16, 18, 21, 26]
    );
    assert_eq!(missing(&storage, 40..=40), [0u8; 0], "the object is found");
    assert_eq!(missing(&storage, 50..=51), [0u8; 0]);
    assert_eq!(runs(&storage), (7, 4, 0), "units 10 to 13 are one run");
}

#[test]
fn a_window_s_victim_that_the_journal_refuses_leaves_the_call_with_no_more_work() {
    let storage = filled(&[11, 12, 21, 26]);
    refuse_four(&storage);
    storage.with_suffix(|log| log.hold(true)).unwrap();
    for call in 0..3 {
        let report = maintain(&storage);
        assert_eq!(
            (report.suffix_refused, report.evicted),
            (1, 0),
            "call {call}: the window's first victim is named again and its record refused: {report:?}"
        );
        assert!(
            report.headroom.done && !report.more_work,
            "call {call}: a refused record is no work a turn's next call can do: {report:?}"
        );
    }
    assert_eq!(missing(&storage, 1..=31), [11, 12, 21, 26]);
    storage.with_suffix(|log| log.hold(false)).unwrap();
    assert_eq!(
        evicted_by(&storage, 60),
        2,
        "the same window goes on once the journal takes its records"
    );
    assert_eq!(missing(&storage, 1..=31), [9, 10, 11, 12, 21, 26]);
    assert_eq!(runs(&storage), (7, 4, 0), "units 8 to 11 are one run");
}

#[test]
fn a_new_object_stays_new_while_evictions_in_flight_stand_for_the_kept_run() {
    let storage = filled(&[11, 12, 21, 26]);
    refuse_four(&storage);
    assert_eq!(evicted_by(&storage, 60), 2, "the window at unit 8");
    let singles = [50, 51].map(|n| publish(&storage, key(n), u64::MAX, &[n; 100]));
    assert_eq!(
        singles.map(|id| held_units(&storage, id)),
        [(20, 1), (25, 1)],
        "each takes the lowest run of one unit"
    );
    assert_eq!(runs(&storage), (5, 4, 0), "units 8 to 11 and 31");
    assert_eq!(evicted_by(&storage, 60), 0, "both marks are met");
    read(&storage, &[1, 2, 4]);
    let mut pinned = storage.register().unwrap();
    let protected = pinned.enter().unwrap();
    let id = publish(&storage, key(40), u64::MAX, &resident(2));
    assert_eq!(held_units(&storage, id), (8, 2));
    assert_eq!(runs(&storage), (3, 2, 0), "two units under the low mark");
    assert_eq!(
        evicted_by(&storage, 200),
        2,
        "the hand passes the read keys 1, 2 and 4 and takes keys 3 and 5 for the low mark"
    );
    assert_eq!(
        runs(&storage),
        (3, 2, 2),
        "the two units in flight stand for the low mark and for the kept run"
    );
    drop(protected);
    drop(pinned);
    assert_eq!(
        evicted_by(&storage, 60),
        2,
        "units 2 and 4 return apart, and the window at unit 10 holds two older residents"
    );
    assert_eq!(
        missing(&storage, 1..=31),
        [3, 5, 9, 10, 11, 12, 13, 14, 21, 26]
    );
    assert_eq!(
        missing(&storage, 40..=40),
        [0u8; 0],
        "the new object is found"
    );
    assert_eq!(missing(&storage, 50..=51), [0u8; 0]);
    assert_eq!(runs(&storage), (7, 4, 0), "units 10 to 13 are one run");
}

fn fingerprints(storage: &Storage<TestPlatform>, keys: &[u8]) -> Vec<u64> {
    keys.iter()
        .map(|&n| storage.route(&key(n)).unwrap().fingerprint())
        .collect()
}

fn removed_by(storage: &Storage<TestPlatform>, calls: usize) -> Vec<u64> {
    let mut removed = Vec::new();
    for _ in 0..calls {
        let mut report = MaintainReport::default();
        let maintained = storage.maintain_into(&mut generous(), &mut report, |member| {
            removed.push(member.fingerprint);
        });
        assert_eq!(maintained, Ok(None));
    }
    removed
}

#[test]
fn a_window_names_its_victims_outward_from_the_free_run() {
    let storage = filled(&[11, 21, 26, 30]);
    read(&storage, &[8, 14]);
    assert_eq!(runs(&storage), (5, 1, 0), "units 10, 20, 25, 29 and 31");
    refuse_four(&storage);
    assert_eq!(
        removed_by(&storage, 60),
        fingerprints(&storage, &[10, 12, 9]),
        "the window at unit 8 holds no read resident: unit 9 lies beside the free unit, then unit 11, then unit 8"
    );
    assert_eq!(missing(&storage, 1..=31), [9, 10, 11, 12, 21, 26, 30]);
    assert_eq!(runs(&storage), (8, 4, 0), "units 8 to 11 are one run");
}

#[test]
fn a_slot_reused_behind_the_pass_closes_the_positions_over_its_unit() {
    let storage = storage_arena(
        UNITS,
        Some(watermarks(5, 1)),
        KEPT as usize * IO_UNIT - 2048,
        1,
        0,
        31,
    );
    for n in 1..=31u8 {
        let id = publish(&storage, key(n), u64::MAX, &[n; 100]);
        assert_eq!(held_units(&storage, id), (u64::from(n) - 1, 1));
    }
    free(&storage, &[11, 12]);
    let mut reader = storage.register().unwrap();
    let old = lookup(&mut reader, &key(9), RETRIES).unwrap().id();
    drop(reader);
    let live = storage.live_pool().unwrap();
    let step = || {
        let mut access = live.lock().unwrap();
        let stepped = storage.maintain.window().step(
            &mut access.tables(),
            live,
            KEPT as u32,
            10,
            (u64::MAX, &|_| false),
        );
        access.release();
        stepped
    };
    for n in 1..=3 {
        assert!(matches!(step(), (Stepped::Passing, 10, None)), "step {n}");
    }
    free(&storage, &[9]);
    let new = publish(&storage, key(60), u64::MAX, &[60; 100]);
    assert_eq!(
        (new.slot(), held_units(&storage, new)),
        (old.slot(), (8, 1)),
        "every other slot is taken and unit 8 is the one run of one unit below the reserve's"
    );
    assert_ne!(new.incarnation(), old.incarnation());
    let (stepped, scanned, named) = step();
    assert_eq!((stepped, scanned), (Stepped::Named, 1));
    assert_eq!(
        named.map(|(victim, units)| (victim.id.slot().0, units)),
        Some((9, 1)),
        "the window at unit 8 holds a unit of an incarnation the pass did not read; of those at 9 and 10, each \
         two residents, the lower, and its unit 9 lies beside the free run"
    );
    let victims = [(); 2].map(|()| {
        let stepped = storage
            .removal_step(&mut generous(), |_, _| Admit::Place(KEPT as u32))
            .unwrap();
        match stepped.commit {
            Some(Commit::Evicted { victim, .. }) => victim.slot().0,
            other => panic!("a victim of the window at unit 9 ended {other:?}"),
        }
    });
    assert_eq!(victims, [9, 12], "the slots of keys 10 and 13");
    free(&storage, &[]);
    assert_eq!(missing(&storage, 1..=31), [9, 10, 11, 12, 13]);
    assert_eq!(
        missing(&storage, 60..=60),
        [0u8; 0],
        "the new holder of the slot stays"
    );
    assert_eq!(runs(&storage), (5, 4, 0), "units 9 to 12 are one run");
}

#[test]
fn a_claim_into_a_window_lets_its_victims_go_and_costs_one_window_more() {
    let storage = filled(&[11, 12, 17, 21, 26, 29]);
    assert_eq!(
        runs(&storage),
        (7, 2, 0),
        "units 10 and 11, 16, 20, 25, 28 and 31"
    );
    assert_eq!(
        evicted_by(&storage, 1),
        0,
        "the marks are met ahead of the refusal"
    );
    refuse_four(&storage);
    let first = storage
        .removal_step(&mut generous(), |_, _| Admit::Place(KEPT as u32))
        .unwrap();
    assert!(
        matches!(first.commit, Some(Commit::Evicted { victim, .. }) if victim.slot().0 == 9),
        "unit 9 lies beside the free run: {first:?}"
    );
    let claim = publish(&storage, key(40), u64::MAX, &resident(2));
    assert_eq!(
        held_units(&storage, claim),
        (10, 2),
        "the free units of the window"
    );
    assert_eq!(
        evicted_by(&storage, 60),
        3,
        "the window's second victim goes; then of the windows at units 6, 7 and 8 around units 8 and 9 the one clear of the new object"
    );
    assert_eq!(
        missing(&storage, 1..=31),
        [7, 8, 9, 10, 11, 12, 17, 21, 26, 29]
    );
    assert_eq!(
        missing(&storage, 40..=40),
        [0u8; 0],
        "the claim's object is found"
    );
    assert_eq!(runs(&storage), (9, 4, 0), "units 6 to 9 are one run");
}

fn key_of(storage: &Storage<TestPlatform>, used: &mut Vec<u8>, poisoned: bool) -> u8 {
    let n = (1..=u8::MAX)
        .find(|n| {
            !used.contains(n)
                && (storage.route(&key(*n)).unwrap().shard() == ShardIndex(0)) == poisoned
        })
        .unwrap();
    used.push(n);
    n
}

#[test]
fn a_window_stands_clear_of_a_resident_of_a_poisoned_shard() {
    let storage = storage_arena(
        UNITS,
        Some(watermarks(5, 1)),
        KEPT as usize * IO_UNIT - 2048,
        2,
        0,
        SLOTS,
    );
    let mut used = Vec::new();
    let at: Vec<u8> = (0..31u64)
        .map(|unit| {
            let n = key_of(&storage, &mut used, unit == 9);
            let id = publish(&storage, key(n), u64::MAX, &[n; 100]);
            assert_eq!(held_units(&storage, id), (unit, 1));
            n
        })
        .collect();
    free(&storage, &[at[10], at[11], at[20], at[25]]);
    assert_eq!(runs(&storage), (5, 2, 0), "units 10 and 11, 20, 25 and 31");
    poison_shard(&storage);
    refuse_four(&storage);
    let reports: Vec<MaintainReport> = (0..60).map(|_| maintain(&storage)).collect();
    assert_eq!(
        reports.iter().map(|report| report.contended).sum::<usize>(),
        0,
        "no commit meets the poisoned shard"
    );
    assert_eq!(
        reports.iter().map(|report| report.evicted).sum::<usize>(),
        2,
        "the windows at units 8 and 9 hold unit 9, whose key the poisoned shard holds; the one at 10 goes"
    );
    let mut reader = storage.register().unwrap();
    let gone: Vec<usize> = (0..31)
        .filter(|&unit| unit != 9 && lookup(&mut reader, &key(at[unit]), RETRIES).is_err())
        .collect();
    assert_eq!(gone, [10, 11, 12, 13, 20, 25]);
    assert_eq!(runs(&storage), (7, 4, 0), "units 10 to 13 are one run");
}

#[test]
fn a_window_whose_commit_meets_a_poisoned_shard_rests_and_tries_no_resident_of_it_again() {
    let storage = filled(&[11, 12, 21, 26]);
    refuse_four(&storage);
    let first = storage
        .removal_step(&mut generous(), |_, _| Admit::Place(KEPT as u32))
        .unwrap();
    assert!(
        matches!(first.commit, Some(Commit::Evicted { .. })),
        "{first:?}"
    );
    poison_shard(&storage);
    let refused = maintain(&storage);
    assert_eq!((refused.contended, refused.evicted), (1, 0), "{refused:?}");
    let rest = maintain(&storage);
    assert!(
        rest.headroom.done && rest.blocked_by_readers_or_io && rest.contended == 0,
        "the refused window rests: {rest:?}"
    );
    let later: Vec<MaintainReport> = (0..60).map(|_| maintain(&storage)).collect();
    assert_eq!(
        later.iter().map(|report| report.contended).sum::<usize>(),
        0,
        "every resident is the poisoned shard's, so no later window names one"
    );
    assert_eq!(storage.maintain_totals().evicted, 0);
}

const FULL_KEYS: usize = 25 * PASS;
const FULL_UNITS: usize = 1_650_000;
const OPEN_FILLS: u32 = 4;
const FOUR_SIZES: [usize; 4] = [8_076, 8_192, 15_743, 241_059];

fn full_volume(units: usize, keys: usize) -> Storage<TestPlatform> {
    let slots = keys + 64;
    let mut volume = super::test_volume(units * IO_UNIT, slots);
    volume.alloc_search_words = super::work_bound(units as u64, slots, 63);
    let mut config = StorageConfig {
        engine_budget: 1 << 28,
        body_cap: 253_888,
        metadata_cap: Some(64),
        volume,
        ..storage_config(slots)
    };
    let largest = largest_charge(&config);
    assert_eq!(largest, 63);
    let retired = 2 * u64::from(OPEN_FILLS) * largest + 1;
    config.volume.maintenance = Some(VolumeWatermarks {
        min_free_slots: slots - keys,
        ..floor_marks(&config, OPEN_FILLS, retired)
    });
    let limits = [slots];
    let index = IndexConfig {
        fills: &[OPEN_FILLS as usize],
        ..index_config(&limits, (1, 1), 2)
    };
    storage_from_configs(&config, &index)
}

fn numbered(n: usize) -> [u8; 32] {
    let mut key = [0xA5; 32];
    key[..8].copy_from_slice(&n.to_le_bytes());
    key
}

#[test]
fn a_full_volume_of_four_sizes_keeps_a_run_for_each_of_four_open_fills() {
    let storage = full_volume(FULL_UNITS, FULL_KEYS);
    let marks = storage.domain_report().unwrap();
    assert_eq!(
        (marks.low_units, marks.retired_limit),
        (4 * 63 + 505 + 1, 505)
    );
    let least = storage.maintain_minimum();
    let work = || WorkBudget::new(1 << 16);
    let mut stream = SplitMix64::new(14);
    let (mut open, mut first, mut refused) = (Vec::new(), None::<usize>, [0_u32; 4]);
    for n in 0.. {
        if first.is_some_and(|first| n == 2 * first) {
            break;
        }
        let size = n % FOUR_SIZES.len();
        match storage.reserve(Some(0), Some(FOUR_SIZES[size]), &mut work()) {
            Ok(mut claim) => {
                claim.mark_written();
                open.push((n, claim));
            }
            Err(ReserveError::PayloadFull) => refused[size] += 1,
            Err(other) => panic!("fill {n} ended {other:?}"),
        }
        if open.len() == OPEN_FILLS as usize {
            let ended = stream.below(u64::from(OPEN_FILLS)) as usize;
            let (n, claim) = open.swap_remove(ended);
            let completed = claim
                .complete(numbered(n), u64::MAX, &mut work())
                .ok()
                .unwrap();
            completed.publish(TRIES, &mut work()).unwrap();
        }
        let maintained = storage.maintain(&mut WorkBudget::new(least));
        assert!(matches!(maintained, Ok(Maintained::Open(_))));
        if first.is_none() && storage.maintain_totals().evicted > 0 {
            first = Some(n);
        }
    }
    let first = first.expect("the volume filled");
    let (full, totals) = (storage.domain_report().unwrap(), storage.maintain_totals());
    assert_eq!(
        refused, [0; 4],
        "refused of each size in {first} fills behind the first victim, {} victims, {} of them the \
         window's: {full:?}",
        totals.evicted, totals.placed
    );
    assert!(
        full.free_units * 100 <= FULL_UNITS as u64,
        "the residents hold 99 in 100 of the units: {full:?}"
    );
    assert!(
        totals.evicted <= first as u64 + 600,
        "a victim a fill of the same mean, and {} free units of 17 a victim: {} victims",
        full.free_units,
        totals.evicted
    );
    assert_eq!(
        totals.placed, 0,
        "the policy's victims keep the runs, so no window opens"
    );
}

const READ_KEYS: usize = 2 * FULL_KEYS;
const READS: usize = 6 * FULL_KEYS;
const POOL_UNITS: usize = 164_000;

/// `hits` counts second-half GET hits. `sent` and `refused` count second-half reservation attempts and
/// `PayloadFull` refusals by size class.
struct Read {
    hits: u32,
    sent: [u32; 4],
    refused: [u32; 4],
}

fn read_with_four_fills_open(
    storage: &Storage<TestPlatform>,
    class_and_len: impl Fn(usize) -> (usize, usize),
) -> Read {
    let least = storage.maintain_minimum();
    let work = || WorkBudget::new(1 << 16);
    let mut stream = SplitMix64::new(14);
    let mut reader = storage.register().unwrap();
    let mut open = Vec::new();
    let mut read = Read {
        hits: 0,
        sent: [0; 4],
        refused: [0; 4],
    };
    for at in 0..READS {
        let id = stream.below(READ_KEYS as u64) as usize;
        let later = u32::from(at >= READS / 2);
        match lookup(&mut reader, &numbered(id), RETRIES) {
            Ok(lease) => {
                drop(lease);
                read.hits += later;
            }
            Err(LookupError::Missing) if open.iter().any(|(open, _)| *open == id) => {}
            Err(LookupError::Missing) => {
                let (class, len) = class_and_len(id);
                read.sent[class] += later;
                match storage.reserve(Some(0), Some(len), &mut work()) {
                    Ok(mut claim) => {
                        claim.mark_written();
                        open.push((id, claim));
                    }
                    Err(ReserveError::PayloadFull) => read.refused[class] += later,
                    Err(other) => panic!("the fill of key {id} ended {other:?}"),
                }
            }
            Err(other) => panic!("the GET of key {id} ended {other:?}"),
        }
        if open.len() == OPEN_FILLS as usize {
            // The newest fill is the last entry, so an index below it names a fill of an earlier GET.
            let ended = stream.below(u64::from(OPEN_FILLS) - 1) as usize;
            let (id, claim) = open.swap_remove(ended);
            let completed = claim
                .complete(numbered(id), u64::MAX, &mut work())
                .ok()
                .unwrap();
            completed.publish(TRIES, &mut work()).unwrap();
        }
        let maintained = storage.maintain(&mut WorkBudget::new(least));
        assert!(matches!(maintained, Ok(Maintained::Open(_))));
    }
    read
}

#[test]
fn a_full_volume_of_four_sizes_that_gets_read_keeps_a_run_for_each_of_four_open_fills() {
    let mut storage = full_volume(FULL_UNITS, FULL_KEYS);
    storage.install_hasher(KeyHasher::with_key_pair(14, 28));
    let read = read_with_four_fills_open(&storage, |id| (id % 4, FOUR_SIZES[id % 4]));
    let (full, totals) = (storage.domain_report().unwrap(), storage.maintain_totals());
    assert!(
        read.sent.iter().all(|sent| *sent >= 30_000) && totals.evicted >= 200_000,
        "premise: the later half of the GETs fills 30,000 keys of each size or more over a full volume: \
         {:?} sent, {} victims",
        read.sent,
        totals.evicted
    );
    assert_eq!(
        read.refused, [0; 4],
        "refused of each size among {:?} fills of the later half, {} hits, {} victims, {} of them the \
         window's. The hits set the policy's bits, so its victims lie apart, and a mark on free units \
         in whatever runs refuses the largest size: {full:?}",
        read.sent, read.hits, totals.evicted, totals.placed
    );
    assert!(
        full.free_units * 100 <= FULL_UNITS as u64,
        "the residents hold 99 in 100 of the units: {full:?}"
    );
}

#[test]
fn a_full_pool_of_one_unit_objects_with_one_key_in_a_hundred_at_the_cap_refuses_no_small_fill_and_three_in_a_hundred_of_its_largest_at_the_most()
 {
    let mut storage = full_volume(POOL_UNITS, FULL_KEYS);
    storage.install_hasher(KeyHasher::with_key_pair(14, 28));
    let read = read_with_four_fills_open(&storage, |id| match id % 100 {
        99 => (1, 253_888),
        _ => (0, 1_024),
    });
    let (full, totals) = (storage.domain_report().unwrap(), storage.maintain_totals());
    let (small, large) = (read.sent[0], read.sent[1]);
    assert!(
        small >= 100_000 && large >= 1_000 && totals.evicted >= 200_000,
        "premise: the later half of the GETs fills {small} keys of one unit and {large} at the cap over a \
         full volume, {} victims",
        totals.evicted
    );
    assert_eq!(read.refused[0], 0, "one-unit fills refused: {full:?}");
    assert!(
        read.refused[1] * 100 <= 3 * large,
        "{} of {large} fills at the cap were refused a run, {} of {} victims the window's. The members \
         hold under an eighth of the largest charge, so the mark counts free units in whatever runs and \
         the window makes each run of 63 units behind a refusal: {full:?}",
        read.refused[1],
        totals.placed,
        totals.evicted
    );
    assert!(
        full.free_units * 100 <= POOL_UNITS as u64 && read.hits as usize * 100 >= 49 * (READS / 2),
        "the residents hold 99 in 100 of the units and {} of {} GETs hit, where the keys of the volume \
         are half of the keys read: {full:?}",
        read.hits,
        READS / 2
    );
}

#[test]
fn a_pool_of_middle_sizes_whose_order_is_not_its_place_evicts_to_a_thirty_second_of_the_volume() {
    let (keys, units) = (2 * PASS, 8 * 2 * PASS);
    let storage = full_volume(units + 1, keys);
    let work = || WorkBudget::new(1 << 20);
    let place = |n: usize| {
        let len = 8 * IO_UNIT - 300;
        let mut claim = storage.reserve(Some(0), Some(len), &mut work()).unwrap();
        claim.mark_written();
        let completed = claim
            .complete(numbered(n), u64::MAX, &mut work())
            .ok()
            .unwrap();
        completed.publish(TRIES, &mut work()).unwrap();
    };
    let drop_all = |keys: &[usize]| {
        for &n in keys {
            invalidate(&storage, &numbered(n)).unwrap();
        }
        let _ = storage.certify(&mut work()).unwrap();
        storage.service(&mut work()).unwrap();
    };
    (0..keys).for_each(place);
    assert_eq!(storage.domain_report().unwrap().free_units, 1);
    let mut stream = SplitMix64::new(14);
    let mut drawn: Vec<usize> = (0..keys).collect();
    for at in (1..keys).rev() {
        drawn.swap(at, stream.below(at as u64 + 1) as usize);
    }
    for some in drawn.chunks(64) {
        drop_all(some);
        some.iter().copied().for_each(place);
    }
    for at in (1..keys).rev() {
        drawn.swap(at, stream.below(at as u64 + 1) as usize);
    }
    drop_all(&drawn[..95]);
    let rest = storage.domain_report().unwrap();
    assert_eq!((rest.free_units, rest.low_units), (761, 758));
    assert!(rest.placeable_units < 758 - 62, "premise: {rest:?}");
    assert_eq!(storage.maintain_totals().evicted, 0);
    let least = storage.maintain_minimum();
    for _ in 0..40_000 {
        let maintained = storage.maintain(&mut WorkBudget::new(least));
        assert!(matches!(maintained, Ok(Maintained::Open(_))));
    }
    let (rested, evicted) = (
        storage.domain_report().unwrap(),
        storage.maintain_totals().evicted,
    );
    let bound = (units as u64 + 1) / 32;
    assert_eq!(bound, 2_048);
    assert!(
        evicted * 8 <= bound + rest.retired_limit + 8 - 761,
        "the free units pass the bound by one victim and the units retired at the most, and {evicted} of {} \
         residents left with no fill: {rested:?}",
        keys - 95
    );
    assert_eq!(rested.in_flight, 0, "the volume rests: {rested:?}");
}
