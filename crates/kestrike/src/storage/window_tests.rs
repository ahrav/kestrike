//! Among candidate windows, the kept run favors the fewest residents and breaks ties by favoring the fewest read residents.

use std::ops::Range;
use std::sync::atomic::Ordering;
use std::sync::{Arc, mpsc};
use std::time::Duration;

use super::IO_UNIT;
use super::attempt_tests::{begin, invalidate};
use super::budget::WorkBudget;
use super::config::StorageConfig;
use super::evict::{Admit, Commit, HAND_PASS};
use super::extent::HeldPhase;
use super::layout::record_len;
use super::lookup::LookupError;
use super::lookup_tests::{key, lookup, publish, ticks};
use super::maintain::MaintainReport;
use super::maintain_tests::{
    evicted_by, generous, maintain, resident, storage_arena, storage_capped, watermarks,
};
use super::owner::Storage;
use super::owner_fixture::{
    floor_marks, held_units, largest_charge, poison_shard, storage_from_configs,
};
use super::place::{PlaceLists, REFUSED};
use super::portable::PortableExpiry;
use super::publish_tests::{RETRIES, TRIES, index_config, storage_config};
use super::recovery::{LSN_SHIFT, NO_RECORD};
use super::reserve::{ReserveError, Restored};
use super::seeded::SplitMix64;
use super::tables::{SlotIndex, SlotState, release_extent};
use super::test_platform::TestPlatform;
use super::window::{PASS, REST_CALLS, ROUND, Stepped, rotor_span, span_around};
use super::word;
use super::writable_tests::admit;
use super::{
    AllocationId, ExtentReservation, FillAttempt, FillReserveError, Maintained, VolumeWatermarks,
    WritableFill,
};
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
fn a_round_of_four_spans_with_no_position_rests_for_twelve_calls() {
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
    let members = 27;
    for cycle in 0..2 {
        let build = if cycle == 0 { SLOTS } else { 0 };
        let records = build + ROUND as usize * members;
        let round = records.div_ceil(10);
        assert_eq!(round, [15, 11][cycle]);
        for n in 1..=round {
            let expected = match n == round {
                true => (Stepped::Resting, records - 10 * (round - 1)),
                false => (Stepped::Passing, 10),
            };
            assert_eq!(step(), expected, "cycle {cycle}, step {n} of the round");
        }
        for n in 2..=REST_CALLS {
            assert_eq!(
                step(),
                (Stepped::Resting, 0),
                "cycle {cycle}, call {n} of the rest, whose first is the round's last step"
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
fn a_window_spares_an_object_of_the_kept_run_s_size_behind_a_later_run_that_stood() {
    let body = vec![7; KEPT as usize * IO_UNIT - 2048];
    let storage = filled(&[9, 10, 11, 12, 13, 14, 21, 23]);
    assert_eq!(runs(&storage), (9, 6, 0), "units 8 to 13, 20, 22 and 31");
    assert_eq!(evicted_by(&storage, 60), 0, "a run of six stands");
    let first = publish(&storage, key(40), u64::MAX, &body);
    assert_eq!(held_units(&storage, first), (8, 4));
    free(&storage, &[25, 26, 27, 28]);
    assert_eq!(
        runs(&storage),
        (9, 4, 0),
        "units 12 and 13, 20, 22, 24 to 27 and 31"
    );
    assert_eq!(
        evicted_by(&storage, 60),
        0,
        "a run of four stands behind the first object's publication"
    );
    let second = publish(&storage, key(41), u64::MAX, &body);
    assert_eq!(
        held_units(&storage, second),
        (24, 4),
        "the run of four units is the best fit"
    );
    refuse_four(&storage);
    assert_eq!(runs(&storage), (5, 2, 0), "units 12 and 13, 20, 22 and 31");
    assert_eq!(
        evicted_by(&storage, 60),
        2,
        "the window at unit 10 holds the first object alone, one publication old, and the window at unit 12 two \
         residents of one unit that 17 and 18 publications lie behind, of 21 members. The wrong form counts an \
         object as new until a run next stands, so it gives the first object up as the one victim"
    );
    assert_eq!(
        missing(&storage, 1..=31),
        [9, 10, 11, 12, 13, 14, 15, 16, 21, 23, 25, 26, 27, 28]
    );
    assert_eq!(
        missing(&storage, 40..=41),
        [0u8; 0],
        "both objects of four units are found"
    );
    assert_eq!(runs(&storage), (7, 4, 0), "units 12 to 15 are one run");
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
    let mut reader = storage.register().unwrap();
    let leases: Vec<_> = (1..=31u8)
        .filter(|n| ![9, 10, 11, 12, 21, 26].contains(n))
        .map(|n| lookup(&mut reader, &key(n), RETRIES).unwrap())
        .collect();
    let id = publish(&storage, key(40), u64::MAX, &resident(2));
    assert_eq!(held_units(&storage, id), (8, 2));
    let live = storage.live_pool().unwrap();
    let old = live.insert_step.load(Ordering::Relaxed) - 13;
    let step = || {
        let mut access = live.lock().unwrap();
        let stepped = storage.maintain.window().step(
            &mut access.tables(),
            live,
            KEPT as u32,
            10,
            (old, &|_| false),
        );
        access.release();
        stepped
    };
    let members = 26;
    let whole = ((ROUND as usize + 1) * members).div_ceil(10);
    assert_eq!(whole, 13);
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
fn a_round_that_gives_new_objects_up_and_finds_no_position_rests_for_twelve_calls() {
    let storage = filled(&[11, 12, 21, 26]);
    refuse_four(&storage);
    assert_eq!(evicted_by(&storage, 60), 2, "the window at unit 8");
    let mut reader = storage.register().unwrap();
    let mut leases: Vec<_> = (1..=31u8)
        .filter(|n| ![9, 10, 11, 12, 21, 26].contains(n))
        .map(|n| lookup(&mut reader, &key(n), RETRIES).unwrap())
        .collect();
    let id = publish(&storage, key(40), u64::MAX, &resident(2));
    assert_eq!(held_units(&storage, id), (8, 2));
    let live = storage.live_pool().unwrap();
    let old = live.insert_step.load(Ordering::Relaxed) - 13;
    let step = || {
        let mut access = live.lock().unwrap();
        let (stepped, scanned, named) = storage.maintain.window().step(
            &mut access.tables(),
            live,
            KEPT as u32,
            10,
            (old, &|_| false),
        );
        access.release();
        assert!(named.is_none(), "{named:?}");
        (stepped, scanned)
    };
    let members = 26;
    let round = ROUND as usize * members;
    let spared = round.div_ceil(10);
    assert_eq!((round, spared), (104, 11));
    for n in 1..=spared {
        assert_eq!(
            step(),
            (Stepped::Passing, 10),
            "step {n} of the round that spares the new object"
        );
    }
    leases.push(lookup(&mut reader, &key(40), RETRIES).unwrap());
    for (what, records, stepped) in [
        ("gives new objects up", 2 * round, spared),
        ("spares none", round, 0),
    ] {
        let last = records.div_ceil(10);
        for n in stepped + 1..=last {
            let expected = match n == last {
                true => (Stepped::Resting, records - 10 * (last - 1)),
                false => (Stepped::Passing, 10),
            };
            assert_eq!(step(), expected, "step {n} of the round that {what}");
        }
        for n in 2..=REST_CALLS {
            assert_eq!(
                step(),
                (Stepped::Resting, 0),
                "call {n} of the rest behind the round that {what}, whose first is the round's last step"
            );
        }
    }
    assert_eq!(storage.maintain_totals().evicted, 2);
    drop(leases);
    assert_eq!(missing(&storage, 40..=40), [0u8; 0]);
}

#[test]
fn an_object_published_behind_a_first_reading_that_is_short_is_spared() {
    let storage = filled(&[9, 10, 11, 21, 26, 30]);
    let mut reader = storage.register().unwrap();
    let leases: Vec<_> = (1..=31u8)
        .filter(|n| ![9, 10, 11, 21, 26, 30].contains(n))
        .map(|n| lookup(&mut reader, &key(n), RETRIES).unwrap())
        .collect();
    refuse_four(&storage);
    assert_eq!(
        evicted_by(&storage, 4),
        0,
        "each resident is leased while the stage first reads the run of three units as short"
    );
    let id = publish(&storage, key(40), u64::MAX, &resident(2));
    assert_eq!(held_units(&storage, id), (8, 2));
    drop(leases);
    assert_eq!(runs(&storage), (5, 1, 0), "units 10, 20, 25, 29 and 31");
    assert_eq!(
        evicted_by(&storage, 60),
        3,
        "the windows at units 7, 8 and 9 hold the new object, and the one at 10 three older residents"
    );
    assert_eq!(
        missing(&storage, 1..=31),
        [9, 10, 11, 12, 13, 14, 21, 26, 30]
    );
    assert_eq!(
        missing(&storage, 40..=40),
        [0u8; 0],
        "the new object is found"
    );
    assert_eq!(runs(&storage), (8, 4, 0), "units 10 to 13 are one run");
}

#[test]
fn an_object_published_while_expiry_defers_the_stage_s_first_reading_is_spared() {
    let low = Some(watermarks(10, 1));
    let storage = storage_capped(UNITS, low, KEPT as usize * IO_UNIT - 2048);
    for n in 1..=31u8 {
        let deadline = match n {
            28 => 2_000_000,
            _ => u64::MAX,
        };
        let id = publish(&storage, key(n), deadline, &[n; 100]);
        assert_eq!(held_units(&storage, id), (u64::from(n) - 1, 1));
    }
    free(&storage, &[16, 21, 26, 30]);
    refuse_four(&storage);
    free(&storage, &[9, 10, 11, 12]);
    assert_eq!(
        runs(&storage),
        (9, KEPT, 0),
        "the run of units 8 to 11 stands"
    );
    ticks(&storage, &[Some(3_000_000)]);
    let report = maintain(&storage);
    assert_eq!((report.expired, report.evicted), (1, 0), "{report:?}");
    let id = publish(&storage, key(40), u64::MAX, &resident(2));
    assert_eq!(held_units(&storage, id), (8, 2));
    assert_eq!(
        evicted_by(&storage, 60),
        4,
        "two up to the low mark, and the window at unit 10 for its two older residents, where the \
         windows at units 7, 8 and 9 hold the new object"
    );
    assert_eq!(
        missing(&storage, 1..=31),
        [1, 2, 9, 10, 11, 12, 13, 14, 16, 21, 26, 28, 30]
    );
    assert_eq!(
        missing(&storage, 40..=40),
        [0u8; 0],
        "the new object is found"
    );
}

#[test]
fn a_round_that_found_no_position_gives_up_the_older_of_its_new_residents() {
    let storage = filled(&[11, 12, 13, 14, 15, 16, 21, 26]);
    assert_eq!(runs(&storage), (9, 6, 0), "units 10 to 15, 20, 25 and 31");
    let single = |n: u8| publish(&storage, key(n), u64::MAX, &[n; 100]);
    let double = |n: u8| publish(&storage, key(n), u64::MAX, &resident(2));
    let laid = [
        single(52),
        single(53),
        single(54),
        double(60),
        single(70),
        single(71),
        single(50),
    ];
    assert_eq!(
        laid.map(|id| held_units(&storage, id)),
        [
            (20, 1),
            (25, 1),
            (31, 1),
            (10, 2),
            (12, 1),
            (13, 1),
            (14, 1)
        ]
    );
    free(&storage, &[54]);
    assert_eq!(held_units(&storage, single(51)), (15, 1));
    free(&storage, &[60]);
    let newest = double(40);
    assert_eq!(
        held_units(&storage, newest),
        (10, 2),
        "the newest object lies on one side of units 12 and 13, and two residents of one unit, bound ahead of \
         it, on the other"
    );
    free(&storage, &[70, 71, 52, 53]);
    assert_eq!(runs(&storage), (5, 2, 0), "units 12 and 13, 20, 25 and 31");
    let mut reader = storage.register().unwrap();
    let leases: Vec<_> = (1..=31u8)
        .filter(|n| ![11, 12, 13, 14, 15, 16, 21, 26].contains(n))
        .map(|n| lookup(&mut reader, &key(n), RETRIES).unwrap())
        .collect();
    refuse_four(&storage);
    assert_eq!(
        evicted_by(&storage, 60),
        2,
        "every position of the round's four spans holds a lease or a new resident, so the span around the free \
         run gives one up: the window at unit 12 holds the two residents of one unit, whose younger was bound \
         ahead of the object of two units. The wrong form counts the new residents of a position, so it takes \
         the window at unit 10, which holds the newest object alone"
    );
    drop(leases);
    assert_eq!(
        missing(&storage, 40..=40),
        [0u8; 0],
        "the newest object is found"
    );
    assert_eq!(missing(&storage, 50..=51), [50, 51]);
    assert_eq!(runs(&storage), (7, 4, 0), "units 12 to 15 are one run");
}

/// A volume of 26 members whose object of two units at unit 8 has `later` binds that left again, and two that stay,
/// behind it.
fn object_behind(later: u8) -> Storage<TestPlatform> {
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
    for n in 100..100 + later {
        publish(&storage, key(n), u64::MAX, &[n; 100]);
        free(&storage, &[n]);
    }
    for n in [50, 51] {
        publish(&storage, key(n), u64::MAX, &[n; 100]);
    }
    assert_eq!(
        runs(&storage),
        (5, 2, 0),
        "two binds stay in runs of one unit; units 10 and 11 stand"
    );
    assert_eq!(storage.domain_report().unwrap().members, 26);
    storage
}

#[test]
fn an_object_is_new_to_the_window_until_half_as_many_binds_as_the_volume_has_members_lie_behind_it()
{
    let storage = object_behind(10);
    assert_eq!(
        evicted_by(&storage, 60),
        2,
        "twelve binds lie behind the object, of 26 members, so the windows at units 8 and 9 hold a new object \
         and the one at unit 10 goes"
    );
    assert_eq!(
        missing(&storage, 1..=31),
        [9, 10, 11, 12, 13, 14, 16, 18, 21, 26]
    );
    assert_eq!(missing(&storage, 40..=40), [0u8; 0], "the object is found");
    assert_eq!(missing(&storage, 50..=51), [0u8; 0]);
    assert_eq!(runs(&storage), (7, 4, 0), "units 10 to 13 are one run");

    let storage = object_behind(11);
    assert_eq!(
        evicted_by(&storage, 60),
        1,
        "thirteen binds lie behind the object, so the window at unit 8 holds one resident, the fewest"
    );
    assert_eq!(missing(&storage, 1..=31), [9, 10, 11, 12, 16, 18, 21, 26]);
    assert_eq!(missing(&storage, 40..=40), [40]);
    assert_eq!(missing(&storage, 50..=51), [0u8; 0]);
    assert_eq!(runs(&storage), (7, 4, 0), "units 8 to 11 are one run");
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
fn a_window_s_victim_whose_key_a_live_put_replaces_leaves_the_call_with_no_more_work() {
    let storage = filled(&[11, 12, 21, 26]);
    refuse_four(&storage);
    let attempt = begin(&storage, &key(10)).unwrap();
    for call in 0..3 {
        let report = maintain(&storage);
        assert_eq!(
            (report.replacing, report.evicted),
            (1, 0),
            "call {call}: the window's first victim, the resident of unit 9, is named again and its commit refused: {report:?}"
        );
        assert!(
            report.headroom.done && !report.more_work,
            "call {call}: a victim under a live PUT is no work a turn's next call can do: {report:?}"
        );
    }
    assert_eq!(missing(&storage, 1..=31), [11, 12, 21, 26]);
    attempt.abort();
    assert_eq!(
        evicted_by(&storage, 60),
        2,
        "the same window goes on once the PUT ends"
    );
    assert_eq!(missing(&storage, 1..=31), [9, 10, 11, 12, 21, 26]);
    assert_eq!(runs(&storage), (7, 4, 0), "units 8 to 11 are one run");
}

#[test]
fn a_new_object_stays_new_while_evictions_in_flight_stand_for_the_low_unit_mark() {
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
        4,
        "the hand passes the read keys 1, 2 and 4 and takes keys 3 and 5 for the low mark, and the window at \
         unit 10 takes two older residents for the kept run"
    );
    assert_eq!(
        runs(&storage),
        (3, 2, 4),
        "two units in flight stand for the low mark, and the window waits on its own two"
    );
    drop(protected);
    drop(pinned);
    assert_eq!(
        evicted_by(&storage, 60),
        0,
        "units 2 and 4 return apart, and units 12 and 13 return beside the free units 10 and 11"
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
    let step = |records: usize| {
        let mut access = live.lock().unwrap();
        let stepped = storage.maintain.window().step(
            &mut access.tables(),
            live,
            KEPT as u32,
            records,
            (u64::MAX, &|_| false),
        );
        access.release();
        stepped
    };
    assert!(
        matches!(step(31 + 21), (Stepped::Passing, 52, None)),
        "the 31 slots are listed, and the pass reads the holders of units 30 to 12, 9 and 8"
    );
    free(&storage, &[9]);
    let new = publish(&storage, key(60), u64::MAX, &[60; 100]);
    assert_eq!(
        (new.slot(), held_units(&storage, new)),
        (old.slot(), (8, 1)),
        "every other slot is taken and unit 8 is the one run of one unit below the reserve's"
    );
    assert_ne!(new.incarnation(), old.incarnation());
    let (stepped, scanned, named) = step(10);
    assert_eq!((stepped, scanned), (Stepped::Named, 8));
    assert_eq!(
        named.map(|(victim, units)| (victim.id.slot().0, units)),
        Some((9, 1)),
        "the window at unit 8 holds a unit of an incarnation the pass did not read; of those at 9 and 10, each \
         two residents, the lower, and its unit 9 lies beside the free run"
    );
    let victims = [(); 2].map(|()| {
        let stepped = storage
            .removal_step(&mut generous(), (HAND_PASS, None), |_, _| {
                Admit::Place(KEPT as u32)
            })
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
        .removal_step(&mut generous(), (HAND_PASS, None), |_, _| {
            Admit::Place(KEPT as u32)
        })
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
        .removal_step(&mut generous(), (HAND_PASS, None), |_, _| {
            Admit::Place(KEPT as u32)
        })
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

const FULL_KEYS: usize = 102_400;
const FULL_UNITS: usize = 1_650_000;
const OPEN_FILLS: u32 = 4;
const FOUR_SIZES: [usize; 4] = [8_076, 8_192, 15_743, 241_059];

fn full_volume(units: usize, keys: usize) -> Storage<TestPlatform> {
    joining_volume(units, keys, 0)
}

fn joining_volume(units: usize, keys: usize, write_join: u32) -> Storage<TestPlatform> {
    marked_volume(units, keys, write_join, 1)
}

/// A volume whose low-unit mark is `marks` times its floor.
fn marked_volume(units: usize, keys: usize, write_join: u32, marks: u64) -> Storage<TestPlatform> {
    laid_volume(units, keys, write_join, (marks, 1))
}

fn shaped_volume(units: usize, keys: usize, write_join: u32, parts: u32) -> Storage<TestPlatform> {
    laid_volume(units, keys, write_join, (1, parts))
}

fn laid_volume(
    units: usize,
    keys: usize,
    write_join: u32,
    (marks, parts): (u64, u32),
) -> Storage<TestPlatform> {
    let slots = keys + 64;
    let mut volume = super::test_volume(units * IO_UNIT, slots);
    volume.alloc_search_words = super::work_bound(units as u64, slots, 63);
    volume.write_join = write_join;
    volume.payload_parts = parts;
    let mut config = StorageConfig {
        engine_budget: (1 << 28).max(keys << 8),
        body_cap: 253_888,
        metadata_cap: Some(64),
        volume,
        ..storage_config(slots)
    };
    let largest = largest_charge(&config);
    assert_eq!(largest, 63);
    let retired = 2 * u64::from(OPEN_FILLS) * largest + 1;
    let floor = floor_marks(&config, OPEN_FILLS, retired);
    config.volume.maintenance = Some(VolumeWatermarks {
        min_free_slots: slots - keys,
        low_units: marks * floor.low_units,
        ..floor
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

/// The calls that an owner's hold of 60 ms gives a fill that finds no run, at one maintenance call a round of 100
/// microseconds.
const HOLD: u32 = 600;

#[test]
fn a_full_volume_of_four_sizes_gives_each_of_four_open_fills_its_run_inside_the_owner_s_hold() {
    let placed =
        four_sizes_fill_a_volume_twice_over(&full_volume(FULL_UNITS, FULL_KEYS), FULL_UNITS);
    assert_eq!(
        placed, 0,
        "the mark leaves out the holes of one unit, which no fill of the four sizes fits, so each short call is \
         the policy's and its victims leave the runs: no window opens"
    );
}

/// A payload of 48 GiB holds eight: the first ends at unit 1,638,384, a share of
/// 6 GiB and a step of 256 MiB less the prefix's 16 units. With eight times the keys for 7.6 times the units, the
/// fills refuse none, as on the volume of one part.
#[test]
fn a_full_volume_of_four_sizes_in_eight_parts_keeps_a_run_for_each_of_four_open_fills() {
    let units = 12_582_912;
    let storage = shaped_volume(units, 8 * FULL_KEYS, 0, 8);
    let pool = storage.live_pool().unwrap();
    let mut access = pool.lock().unwrap();
    let part = access.tables().extents().part_of(0);
    access.release();
    assert_eq!(part, (0, 1_638_384), "premise: eight parts");
    let placed = four_sizes_fill_a_volume_twice_over(&storage, units);
    assert_eq!(
        placed, 0,
        "the policy's victims leave a run in each part, so no window opens"
    );
}

/// Fills `storage` of `units` units with four sizes, four fills open at once, for twice the fills that bring the
/// first eviction; no fill is refused inside the owner's hold. Returns the count of the window's victims.
fn four_sizes_fill_a_volume_twice_over(storage: &Storage<TestPlatform>, units: usize) -> u64 {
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
        let mut claimed = storage.reserve(Some(0), Some(FOUR_SIZES[size]), &mut work());
        let mut held = 0;
        while matches!(claimed, Err(ReserveError::PayloadFull)) && held < HOLD {
            let maintained = storage.maintain(&mut WorkBudget::new(least));
            assert!(matches!(maintained, Ok(Maintained::Open(_))));
            held += 1;
            claimed = storage.reserve(Some(0), Some(FOUR_SIZES[size]), &mut work());
        }
        match claimed {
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
        "refused of each size behind a hold of {HOLD} calls in {first} fills behind the first victim, {} \
         victims, {} of them the window's: {full:?}",
        totals.evicted, totals.placed
    );
    assert!(
        full.free_units * 100 <= units as u64,
        "the residents hold 99 in 100 of the units: {full:?}"
    );
    assert!(
        totals.evicted <= first as u64 + full.free_units / 17 + 8,
        "the victims weigh what the fills weigh and the free units, at 17 units each in the queue's turns of \
         four sizes: {} victims, {full:?}",
        totals.evicted
    );
    totals.placed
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
    hold: u32,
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
                let mut claimed = storage.reserve(Some(0), Some(len), &mut work());
                let mut held = 0;
                while matches!(claimed, Err(ReserveError::PayloadFull)) && held < hold {
                    let maintained = storage.maintain(&mut WorkBudget::new(least));
                    assert!(matches!(maintained, Ok(Maintained::Open(_))));
                    held += 1;
                    claimed = storage.reserve(Some(0), Some(len), &mut work());
                }
                match claimed {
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
fn a_full_volume_of_four_sizes_that_gets_read_gives_each_of_four_open_fills_its_run_inside_the_owner_s_hold()
 {
    let mut storage = full_volume(FULL_UNITS, FULL_KEYS);
    storage.install_hasher(KeyHasher::with_key_pair(14, 28));
    let read = read_with_four_fills_open(&storage, HOLD, |id| (id % 4, FOUR_SIZES[id % 4]));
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
        "refused of each size behind a hold of {HOLD} calls among {:?} fills of the later half, {} hits, {} \
         victims, {} of them the window's. The hits set the policy's bits, so its victims lie apart, and \
         the window makes each run: {full:?}",
        read.sent, read.hits, totals.evicted, totals.placed
    );
    assert!(
        full.free_units * 100 <= FULL_UNITS as u64,
        "the residents hold 99 in 100 of the units: {full:?}"
    );
}

#[test]
fn a_full_pool_of_one_unit_objects_with_one_key_in_a_hundred_at_the_cap_refuses_no_small_fill_and_one_in_a_hundred_of_its_largest_at_the_most()
 {
    let mut storage = full_volume(POOL_UNITS, FULL_KEYS);
    storage.install_hasher(KeyHasher::with_key_pair(14, 28));
    let read = read_with_four_fills_open(&storage, 0, |id| match id % 100 {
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
        read.refused[1] * 100 <= large,
        "{} of {large} fills at the cap were refused a run, {} of {} victims the window's. The mark \
         counts free units in whatever runs and the window makes each run of 63 units behind a \
         refusal: {full:?}",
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

fn place(storage: &Storage<TestPlatform>, n: usize, units: usize) {
    let work = || WorkBudget::new(1 << 20);
    let len = (units * IO_UNIT - 300).min(253_888);
    let mut claim = storage.reserve(Some(0), Some(len), &mut work()).unwrap();
    claim.mark_written();
    let completed = claim.complete(numbered(n), u64::MAX, &mut work());
    completed.ok().unwrap().publish(TRIES, &mut work()).unwrap();
}

/// Fills `storage` with `keys` objects of `units` units, gives each another place in a drawn order, and frees
/// `freed` drawn ones.
fn drawn_apart(storage: &Storage<TestPlatform>, keys: usize, units: usize, freed: usize) {
    let work = || WorkBudget::new(1 << 20);
    let drop_all = |keys: &[usize]| {
        for &n in keys {
            invalidate(storage, &numbered(n)).unwrap();
        }
        let _ = storage.certify(&mut work()).unwrap();
        storage.service(&mut work()).unwrap();
    };
    (0..keys).for_each(|n| place(storage, n, units));
    let mut stream = SplitMix64::new(14);
    let mut drawn: Vec<usize> = (0..keys).collect();
    let mut draw = |drawn: &mut Vec<usize>| {
        for at in (1..keys).rev() {
            drawn.swap(at, stream.below(at as u64 + 1) as usize);
        }
    };
    draw(&mut drawn);
    for some in drawn.chunks(64) {
        drop_all(some);
        some.iter().for_each(|&n| place(storage, n, units));
    }
    draw(&mut drawn);
    drop_all(&drawn[..freed]);
    assert_eq!(storage.maintain_totals().evicted, 0);
}

fn refuse_the_largest(storage: &Storage<TestPlatform>) {
    let refused = storage
        .reserve(Some(0), Some(253_888), &mut generous())
        .map(drop);
    assert_eq!(refused, Err(ReserveError::PayloadFull));
    assert_eq!(storage.domain_report().unwrap().kept_run, 63);
}

#[test]
fn a_pool_of_middle_sizes_whose_order_is_not_its_place_evicts_none_while_its_free_units_meet_the_mark()
 {
    let (keys, units) = (8_192, 8 * 8_192);
    let storage = full_volume(units + 1, keys);
    drawn_apart(&storage, keys, 8, 95);
    let rest = storage.domain_report().unwrap();
    assert_eq!((rest.free_units, rest.low_units), (761, 758));
    assert!(rest.placeable_units < 758 - 62, "premise: {rest:?}");
    let least = storage.maintain_minimum();
    for _ in 0..40_000 {
        let maintained = storage.maintain(&mut WorkBudget::new(least));
        assert!(matches!(maintained, Ok(Maintained::Open(_))));
    }
    let (rested, evicted) = (
        storage.domain_report().unwrap(),
        storage.maintain_totals().evicted,
    );
    assert_eq!(
        (evicted, rested.free_units, rested.in_flight),
        (0, 761, 0),
        "the free units meet the mark in whatever runs they lie, so no resident leaves with no fill; the \
         wrong form counts whole charges on a volume whose victims leave in the policy's order and evicts \
         161 residents or more, to a thirty-second of the volume: {rested:?}"
    );
}

#[test]
fn a_build_of_the_lists_goes_on_behind_a_victim_that_the_low_unit_mark_gives_the_policy() {
    let keys = 16 * PASS - 64;
    let storage = full_volume(8 * keys + 1, keys);
    drawn_apart(&storage, keys, 8, 95);
    refuse_the_largest(&storage);
    let mark = storage.domain_report().unwrap().low_units;
    let free = || storage.domain_report().unwrap().free_units;
    let cursor = || storage.live_pool().unwrap().place.cursor();
    assert_eq!((free(), mark, cursor()), (761, 758, 0));
    maintain(&storage);
    assert_eq!(cursor(), PASS, "the first call lists its slots");
    place(&storage, keys, 8);
    assert_eq!(
        free(),
        753,
        "premise: one fill brings the free units under the mark"
    );
    maintain(&storage);
    let behind = storage.maintain_totals();
    assert_eq!(
        (behind.evicted, behind.placed, cursor()),
        (1, 0, 2 * PASS),
        "the policy takes one victim for the mark, and the step behind it in the same call lists the next slots"
    );
    for step in 3..=16 {
        maintain(&storage);
        assert_eq!(cursor(), step * PASS, "call {step} of the build");
    }
    maintain(&storage);
    assert!(
        storage.maintain_totals().placed > 0,
        "the call behind the build names a victim: {:?}",
        storage.domain_report()
    );
}

#[test]
fn a_volume_of_one_place_makes_its_runs_from_the_queue_s_tail_and_opens_no_window() {
    let keys = 64_000;
    let storage = joining_volume(keys + 1, keys, 64);
    let work = || WorkBudget::new(1 << 20);
    (0..keys).for_each(|n| place(&storage, n, 1));
    let mut stream = SplitMix64::new(14);
    let mut drawn: Vec<usize> = (0..keys).collect();
    for at in (1..keys).rev() {
        drawn.swap(at, stream.below(at as u64 + 1) as usize);
    }
    for &n in &drawn[..760] {
        invalidate(&storage, &numbered(n)).unwrap();
    }
    let _ = storage.certify(&mut work()).unwrap();
    storage.service(&mut work()).unwrap();
    refuse_the_largest(&storage);
    evicted_by(&storage, 400);
    let (rested, totals) = (storage.domain_report().unwrap(), storage.maintain_totals());
    assert_eq!(totals.placed, 0, "{totals:?}");
    assert!(
        rested.placeable_units >= 756 && rested.longest_run >= 63,
        "the tail's order is the order of place, so its victims make whole charges: {rested:?}"
    );
}

#[test]
fn a_volume_of_one_place_with_a_run_short_evicts_by_its_policy_while_an_ended_resident_stands() {
    const SECOND_NS: u64 = 1_000_000_000;
    let keys = 64_000;
    let storage = joining_volume(keys + 1, keys, 64);
    let work = || WorkBudget::new(1 << 20);
    (0..keys - 1).for_each(|n| place(&storage, n, 1));
    publish(&storage, numbered(keys - 1), 10 * SECOND_NS, &[1; 100]);
    let mut stream = SplitMix64::new(14);
    let mut drawn: Vec<usize> = (0..keys - 1).collect();
    for at in (1..keys - 1).rev() {
        drawn.swap(at, stream.below(at as u64 + 1) as usize);
    }
    for &n in &drawn[..760] {
        invalidate(&storage, &numbered(n)).unwrap();
    }
    let _ = storage.certify(&mut work()).unwrap();
    storage.service(&mut work()).unwrap();
    storage.platform.ticks(&[Some(10 * SECOND_NS)]);
    refuse_the_largest(&storage);
    let at_rest = storage.domain_report().unwrap();
    assert!(
        storage.expired_in_place() == Some(1)
            && at_rest.free_slots >= at_rest.min_free_slots
            && at_rest.longest_run < at_rest.kept_run,
        "premise: slots free, the run short and one resident ended: {at_rest:?}"
    );
    let least = storage.maintain_minimum();
    let first = (0..8).find_map(|_| match storage.maintain(&mut WorkBudget::new(least)) {
        Ok(Maintained::Open(report)) if report.headroom.ran => Some(report),
        Ok(Maintained::Open(_)) => None,
        other => panic!("a call ended {other:?}"),
    });
    let first = first.expect("a call at the least allowance that reaches the Headroom stage");
    assert!(
        first.evicted > 0 && storage.maintain_totals().placed == 0,
        "the policy takes a victim in its first Headroom step, since its victims make the run on this \
         volume. The wrong form holds the policy until the sweep has covered every slot: {first:?}"
    );
}

#[test]
fn a_call_s_report_names_a_resting_window_and_no_window_that_names_a_victim() {
    let storage = filled(&[11, 12, 21, 26]);
    let mut reader = storage.register().unwrap();
    let leases: Vec<_> = (1..=31u8)
        .filter(|n| ![11, 12, 21, 26].contains(n))
        .map(|n| lookup(&mut reader, &key(n), RETRIES).unwrap())
        .collect();
    refuse_four(&storage);
    let report = maintain(&storage);
    assert_eq!(
        (report.window_resting, report.evicted),
        (true, 0),
        "every resident is leased, so the window's round names no victim and it rests: {report:?}"
    );
    drop(leases);
    let storage = filled(&[11, 12, 21, 26]);
    refuse_four(&storage);
    let report = maintain(&storage);
    assert!(
        !report.window_resting && report.evicted > 0,
        "a window that names its victims does not rest: {report:?}"
    );
}

#[test]
fn a_call_s_report_names_a_round_of_the_policy_that_finds_every_member_leased() {
    let storage = storage_arena(
        164,
        Some(watermarks(6, 1)),
        KEPT as usize * IO_UNIT - 2048,
        1,
        0,
        80,
    );
    for n in 1..=54u8 {
        let id = publish(&storage, key(n), u64::MAX, &resident(3));
        assert_eq!(held_units(&storage, id), (3 * (u64::from(n) - 1), 3));
    }
    free(&storage, &[20]);
    let mut reader = storage.register().unwrap();
    let leases: Vec<_> = (1..=54u8)
        .filter(|&n| n != 20)
        .map(|n| lookup(&mut reader, &key(n), RETRIES).unwrap())
        .collect();
    refuse_four(&storage);
    let report = maintain(&storage);
    let domain = report.domain.unwrap();
    assert_eq!(
        (
            domain.free_units,
            domain.placeable_units,
            domain.longest_run
        ),
        (5, 0, 3),
        "premise: free runs of three and of two units stand a unit under the mark of six"
    );
    assert_eq!(
        (
            report.headroom.visited > 0,
            report.evicted,
            storage.maintain_totals().placed
        ),
        (true, 0, 0),
        "premise: the policy takes the call and finds every member leased: {report:?}"
    );
    assert!(report.window_resting, "no run is being made: {report:?}");
    drop(leases);
    let report = maintain(&storage);
    assert!(
        !report.window_resting && report.evicted > 0,
        "a call of the policy that names a victim makes room for the run: {report:?}"
    );
}

const WIDE_SLOTS: usize = 8192;
const NEAR: usize = 75;
const FAR: usize = 25;

fn wide_volume() -> Storage<TestPlatform> {
    let storage = storage_arena(
        32 + 3 * (NEAR + FAR),
        Some(watermarks(5, 1)),
        KEPT as usize * IO_UNIT - 2048,
        1,
        0,
        WIDE_SLOTS,
    );
    for n in 1..=31u8 {
        let id = publish(&storage, key(n), u64::MAX, &[n; 100]);
        assert_eq!(held_units(&storage, id), (u64::from(n) - 1, 1));
    }
    for n in 0..(NEAR + FAR) as u8 {
        let id = publish(&storage, key(100 + n), u64::MAX, &resident(3));
        assert_eq!(held_units(&storage, id), (31 + 3 * u64::from(n), 3));
    }
    free(&storage, &[11, 12, 21, 26]);
    storage
}

fn lists_equal_the_scan(storage: &Storage<TestPlatform>) {
    let live = storage.live_pool().unwrap();
    let access = live.lock().unwrap();
    let scanned = PlaceLists::scanned(live.records(), live.place.cursor());
    assert_eq!(live.place.listed(), scanned);
    access.release();
}

#[test]
fn a_span_s_pass_reads_the_members_of_its_regions_once_the_lists_stand() {
    let storage = wide_volume();
    let mut reader = storage.register().unwrap();
    let leases: Vec<_> = (1..=31u8)
        .filter(|n| ![11, 12, 21, 26].contains(n))
        .map(|n| lookup(&mut reader, &key(n), RETRIES).unwrap())
        .collect();
    refuse_four(&storage);
    let live = storage.live_pool().unwrap();
    let mut reads = Vec::new();
    while reads.len() < 4 {
        let mut access = live.lock().unwrap();
        let (stepped, scanned, named) = storage.maintain.window().step(
            &mut access.tables(),
            live,
            KEPT as u32,
            4096,
            (u64::MAX, &|_| false),
        );
        access.release();
        assert!(named.is_none(), "{named:?}");
        if (stepped, scanned) != (Stepped::Resting, 0) {
            reads.push((stepped, scanned));
        }
    }
    let members = 27 + NEAR;
    let round = ROUND as usize * members;
    assert_eq!(
        reads,
        [
            (Stepped::Passing, 4096),
            (Stepped::Passing, 4096),
            (Stepped::Resting, round),
            (Stepped::Resting, round)
        ],
        "two calls list the 8,192 slots; from then on a round of four spans reads the {members} holders \
         that start in the span's region four times and none of the {FAR} holders of the next region"
    );
    lists_equal_the_scan(&storage);
    drop(leases);
}

#[test]
fn the_lists_follow_each_fill_and_each_return_behind_the_build_s_cursor() {
    let storage = wide_volume();
    let live = storage.live_pool().unwrap();
    lists_equal_the_scan(&storage);
    let access = live.lock().unwrap();
    assert_eq!(live.place.build(live.records(), 64), Some(64));
    access.release();
    assert!(live.place.cursor() == 64 && !live.place.built());
    lists_equal_the_scan(&storage);
    free(&storage, &[1, 2, 100, 101, 150, 174, 175, 199]);
    for n in 200..=215u8 {
        publish(&storage, key(n), u64::MAX, &[n; 100]);
    }
    lists_equal_the_scan(&storage);
    let access = live.lock().unwrap();
    assert_eq!(
        live.place.build(live.records(), WIDE_SLOTS),
        Some(WIDE_SLOTS - 64)
    );
    access.release();
    assert!(live.place.built());
    lists_equal_the_scan(&storage);
    for n in 216..=221u8 {
        publish(&storage, key(n), u64::MAX, &[n; 100]);
    }
    lists_equal_the_scan(&storage);
    let evicted = evicted_by(&storage, 60);
    assert!(
        evicted >= 1,
        "premise: a volume under its low-unit mark evicts: {evicted}"
    );
    let _ = storage.certify(&mut generous()).unwrap();
    storage.service(&mut generous()).unwrap();
    lists_equal_the_scan(&storage);
    let listed: usize = (live.place.listed().iter())
        .map(|(_, slots)| slots.len())
        .sum();
    assert!(
        listed >= 100,
        "premise: the lists hold the residents: {listed}"
    );
}

#[test]
fn the_return_of_a_slot_that_no_list_holds_leaves_the_lists_as_they_stood() {
    let storage = wide_volume();
    let live = storage.live_pool().unwrap();
    let access = live.lock().unwrap();
    live.place.build(live.records(), WIDE_SLOTS);
    let before = live.place.listed();
    let (free, sole) = (WIDE_SLOTS - 1, before[1].1[0]);
    assert!(
        before.iter().all(|(_, slots)| !slots.contains(&free)),
        "premise: the last slot holds nothing"
    );
    for start in [0, 5, 256, 300] {
        live.place.unlink(free, start);
    }
    assert_eq!(live.place.listed(), before);
    live.place.unlink(sole, 256);
    let after = live.place.listed();
    assert_eq!(
        (after[1].1.len() + 1, after[0].1.len()),
        (before[1].1.len(), before[0].1.len()),
        "a listed slot leaves its own region's list"
    );
    live.place.unlink(sole, 256);
    assert_eq!(
        live.place.listed(),
        after,
        "a second return finds it in no list"
    );
    access.release();
}

#[test]
fn a_pass_paused_on_a_holder_that_returns_reads_the_span_s_holders_again() {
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
    let live = storage.live_pool().unwrap();
    let step = |records: usize| {
        let mut access = live.lock().unwrap();
        let stepped = storage.maintain.window().step(
            &mut access.tables(),
            live,
            KEPT as u32,
            records,
            (u64::MAX, &|_| false),
        );
        access.release();
        stepped
    };
    assert!(
        matches!(step(31 + 19), (Stepped::Passing, 50, None)),
        "the 31 slots are listed, and the pass reads the holders of units 30 to 12 and pauses on unit 9's"
    );
    free(&storage, &[10]);
    let (stepped, scanned, named) = step(64);
    assert_eq!(
        (stepped, scanned),
        (Stepped::Named, 28),
        "the pass reads each of the 28 holders that stand"
    );
    assert_eq!(
        named.map(|(victim, units)| (victim.id.slot().0, units)),
        Some((8, 1)),
        "the windows at units 8 and 9 each hold one resident beside three free units, and the lower is named: \
         the pass read the holder of unit 8, which stood behind the returned holder in its list"
    );
}

#[test]
fn a_refused_allocation_of_the_lists_rests_the_window_and_a_later_call_builds_them() {
    let storage = filled(&[11, 12, 21, 26]);
    read(&storage, &[9, 10, 13]);
    refuse_four(&storage);
    let live = storage.live_pool().unwrap();
    REFUSED.with(|refused| refused.set(true));
    assert_eq!(
        evicted_by(&storage, 60),
        0,
        "each window that opens finds the lists' allocation refused and rests"
    );
    assert_eq!(
        (live.place.cursor(), storage.maintain_totals().placed),
        (0, 0)
    );
    REFUSED.with(|refused| refused.set(false));
    assert_eq!(
        evicted_by(&storage, 60),
        2,
        "the first window behind the rest lists the slots and forms the run"
    );
    assert!(live.place.built());
    assert_eq!(missing(&storage, 1..=31), [11, 12, 13, 14, 21, 26]);
    assert_eq!(runs(&storage), (7, 4, 0), "units 10 to 13 are one run");
    lists_equal_the_scan(&storage);
}

#[test]
fn a_list_that_names_one_of_its_slots_twice_rests_the_window_behind_512_holders() {
    let storage = filled(&[11, 12, 21, 26]);
    refuse_four(&storage);
    let live = storage.live_pool().unwrap();
    let access = live.lock().unwrap();
    assert_eq!(live.place.build(live.records(), SLOTS), Some(SLOTS));
    let first = live.place.first(0).expect("region 0 lists a slot");
    let listed = live.place.listed();
    let last = (listed[0].1.iter())
        .find(|&&slot| live.place.behind(slot).is_none())
        .expect("the list ends");
    live.place.tie(*last, first);
    access.release();
    let step = || {
        let mut access = live.lock().unwrap();
        let (stepped, scanned, named) = storage.maintain.window().step(
            &mut access.tables(),
            live,
            KEPT as u32,
            4096,
            (u64::MAX, &|_| false),
        );
        access.release();
        assert!(named.is_none(), "{named:?}");
        (stepped, scanned)
    };
    for round in 0..2 {
        assert_eq!(
            step(),
            (Stepped::Resting, 512),
            "round {round}: the pass reads the most holders two regions list and rests"
        );
        for call in 2..=REST_CALLS {
            assert_eq!(step(), (Stepped::Resting, 0), "round {round}, call {call}");
        }
    }
    assert_eq!(storage.maintain_totals().evicted, 0);
}

#[test]
fn a_kept_run_short_beside_units_in_flight_that_the_low_unit_mark_needs_opens_a_window() {
    let storage = storage_capped(
        UNITS,
        Some(watermarks(10, 1)),
        KEPT as usize * IO_UNIT - 2048,
    );
    for n in 1..=31u8 {
        let id = publish(&storage, key(n), u64::MAX, &[n; 100]);
        assert_eq!(held_units(&storage, id), (u64::from(n) - 1, 1));
    }
    free(&storage, &[11, 13, 21, 26]);
    read(&storage, &[2, 4, 6, 8]);
    let mut pinned = storage.register().unwrap();
    let protected = pinned.enter().unwrap();
    assert_eq!(
        (evicted_by(&storage, 60), missing(&storage, 1..=10)),
        (5, vec![1, 3, 5, 7, 9]),
        "premise: five free units stand under a low-unit mark of ten, and the hand takes five unread members"
    );
    assert_eq!(
        runs(&storage),
        (5, 1, 5),
        "premise: the five units in flight are those the low-unit mark needs"
    );
    refuse_four(&storage);
    assert_eq!(
        (evicted_by(&storage, 60), storage.maintain_totals().placed),
        (2, 2),
        "no unit in flight stands for the kept run, so a window opens: the one at unit 10 holds the unread \
         residents of units 11 and 13 beside the free units 10 and 12"
    );
    assert_eq!(
        missing(&storage, 1..=31),
        [1, 3, 5, 7, 9, 11, 12, 13, 14, 21, 26]
    );
    assert_eq!(
        runs(&storage),
        (5, 1, 7),
        "the window waits on its two victims in flight and names no other"
    );
    drop(protected);
    drop(pinned);
    assert_eq!(evicted_by(&storage, 60), 0);
    assert_eq!(runs(&storage), (12, 4, 0), "units 10 to 13 are one run");
}

#[test]
fn a_victim_of_the_low_unit_mark_that_overshoots_it_stands_for_no_unit_of_the_kept_run() {
    let storage = storage_capped(
        UNITS,
        Some(watermarks(6, 1)),
        KEPT as usize * IO_UNIT - 2048,
    );
    let mut at = 0;
    for (n, units) in (1..=16u8).zip([2, 2, 2, 2, 2, 2, 1, 2, 2, 2, 2, 2, 2, 2, 2, 1]) {
        let id = publish(&storage, key(n), u64::MAX, &resident(units));
        assert_eq!(held_units(&storage, id), (at, units as u32));
        at += units as u64;
    }
    free(&storage, &[7, 8]);
    assert_eq!(runs(&storage), (5, 3, 0), "units 12 to 14, 30 and 31");
    let mut pinned = storage.register().unwrap();
    let protected = pinned.enter().unwrap();
    assert_eq!(
        (evicted_by(&storage, 20), missing(&storage, 1..=1)),
        (1, vec![1]),
        "premise: five free units stand under a low-unit mark of six, and the hand takes the oldest object"
    );
    assert_eq!(
        runs(&storage),
        (5, 3, 2),
        "premise: the victim's two units pass the mark by one"
    );
    refuse_four(&storage);
    assert_eq!(
        (evicted_by(&storage, 60), storage.maintain_totals().placed),
        (1, 1),
        "the unit in flight past the low-unit mark makes no run, so a window opens: the one at unit 11 \
         holds one object beside the three free units"
    );
    assert_eq!(missing(&storage, 1..=16), [1, 6, 7, 8]);
    assert_eq!(runs(&storage), (5, 3, 4));
    drop(protected);
    drop(pinned);
    assert_eq!(evicted_by(&storage, 60), 0);
    assert_eq!(runs(&storage), (9, 5, 0), "units 10 to 14 are one run");
}

/// A kept run of 59 units beside ten free units that end at unit 2000. On a volume of one part of 4,000 units the
/// span holds each position that takes one of the ten units, 1941 to 2049, 108 units. Where a part ends at unit
/// 2000 the span ends there: the one position 1941 to 2000. Ten free units at a part's first unit 1000 give the
/// one position from 1000, where one part gives 951 to 1059.
#[test]
fn a_window_s_span_holds_the_positions_beside_its_run_inside_the_run_s_part() {
    assert_eq!(span_around(1990, 10, 59, (0, 4000)), (1941, 108));
    assert_eq!(span_around(1990, 10, 59, (1000, 2000)), (1941, 59));
    assert_eq!(span_around(1000, 10, 59, (0, 4000)), (951, 108));
    assert_eq!(span_around(1000, 10, 59, (1000, 2000)), (1000, 59));
    // A run longer than the kept run gives the one position at its start, in any part.
    assert_eq!(span_around(1200, 300, 59, (1000, 2000)), (1200, 59));
    // No free unit: the span is the position at the volume's first unit.
    assert_eq!(span_around(0, 0, 59, (0, 4000)), (0, 59));
}

/// Objects of 7 units fill 48 GiB in eight parts: part 0 holds 234,054 of them and six free units below its end
/// at unit 1,638,384. With its last object and 108 others far apart returned, 776 units are free, above the
/// low-unit mark of 758, and the longest free run is the 13 units below that end. A kept run of 63 units has one
/// position beside them inside part 0, the part's last 63 units, which hold units of eight objects that were
/// all read; the positions across the edge hold objects of part 1 that no one read. The window takes the eight
/// read objects, and the run it makes is the part's last 69 units.
#[test]
fn a_kept_run_beside_a_part_s_edge_is_made_inside_that_part() {
    const EDGE: u64 = 1_638_384;
    const NEXT: u64 = EDGE;
    const FAR: u64 = 8_191_984;
    let (units, keys) = (12_582_912, 1_797_557);
    let storage = shaped_volume(units, keys, 0, 8);
    let work = || WorkBudget::new(1 << 20);
    let (mut last, mut first, mut far) = (Vec::new(), Vec::new(), Vec::new());
    for n in 0..keys {
        let body = Some(7 * IO_UNIT - 300);
        let mut claim = storage.reserve(Some(0), body, &mut work()).unwrap();
        let start = held_units(&storage, claim.id()).0;
        if (EDGE - 69..EDGE).contains(&start) {
            last.push((start, n));
        }
        if (NEXT..NEXT + 63).contains(&start) {
            first.push((start, n));
        }
        if (FAR..FAR + 21).contains(&start) {
            far.push((start, n));
        }
        claim.mark_written();
        let completed = claim.complete(numbered(n), u64::MAX, &mut work());
        completed.ok().unwrap().publish(TRIES, &mut work()).unwrap();
    }
    last.sort_unstable();
    let starts: Vec<u64> = last.iter().map(|object| object.0).collect();
    let expected: Vec<u64> = (1..=9).rev().map(|k| EDGE - 6 - 7 * k).collect();
    assert_eq!(starts, expected, "premise: part 0's last nine objects");
    let read: Vec<usize> = last[..8].iter().map(|object| object.1).collect();
    let returned = (1..=108).map(|k| k * 10_000).chain([last[8].1]);
    for n in returned {
        invalidate(&storage, &numbered(n)).unwrap();
    }
    let _ = storage.certify(&mut work()).unwrap();
    storage.service(&mut work()).unwrap();
    assert_eq!(runs(&storage), (776, 13, 0));
    let live = storage.live_pool().unwrap();
    live.insert_step.fetch_add(keys as u64, Ordering::Relaxed);
    let mut reader = storage.register().unwrap();
    for &n in &read {
        drop(lookup(&mut reader, &numbered(n), RETRIES).unwrap());
    }
    refuse_the_largest(&storage);
    assert_eq!(evicted_by(&storage, 6_000), 8);
    let mut gone = |n: &usize| lookup(&mut reader, &numbered(*n), RETRIES).is_err();
    assert!(
        read.iter().all(&mut gone),
        "the victims are part 0's last objects"
    );
    assert_eq!(runs(&storage), (776 + 56, 69, 0));

    let mut claim = storage
        .reserve(Some(0), Some(253_888), &mut work())
        .unwrap();
    assert_eq!(held_units(&storage, claim.id()), (EDGE - 69, 63));
    claim.mark_written();
    let completed = claim.complete(numbered(keys), u64::MAX, &mut work());
    completed.ok().unwrap().publish(TRIES, &mut work()).unwrap();
    first.sort_unstable();
    let starts: Vec<u64> = first.iter().map(|object| object.0).collect();
    let expected: Vec<u64> = (0..9).map(|k| NEXT + 7 * k).collect();
    assert_eq!(starts, expected, "premise: part 1's first nine objects");
    for object in first[..2].iter().chain(&far) {
        invalidate(&storage, &numbered(object.1)).unwrap();
    }
    let _ = storage.certify(&mut work()).unwrap();
    storage.service(&mut work()).unwrap();
    far.sort_unstable();
    let starts: Vec<u64> = far.iter().map(|object| object.0).collect();
    assert_eq!(
        starts,
        [FAR, FAR + 7, FAR + 14],
        "premise: part 5's first objects"
    );
    assert_eq!(runs(&storage), (832 - 63 + 14 + 21, 21, 0));
    refuse_the_largest(&storage);
    assert_eq!(evicted_by(&storage, 600), 7);
    let seven: Vec<usize> = first[2..].iter().map(|object| object.1).collect();
    assert!(
        seven.iter().all(&mut gone),
        "the victims are part 1's objects"
    );
    assert_eq!(runs(&storage), (804 + 49, 63, 0));
}

/// A volume of eight parts with an index of nine entries: nine runs of 300 units stand in the index, and the
/// run of the volume's first 256 units is dropped. Three reservations of 80 units from each indexed run leave 60
/// units of it, short of a kept run of 63 units. No slot holds a unit, so the window finds no position beside
/// the longest indexed run, and its rotor takes the volume's first 63 units, which are free. That position names
/// no holder, so the step ends with its window and returns, as the step behind it does on the next 63 units.
#[test]
fn a_window_whose_position_is_free_already_ends_its_step() {
    let units = 12_582_912_u64;
    let storage = Arc::new(shaped_volume(units as usize, 8, 0, 8));
    let stepping = Arc::clone(&storage);
    let (sent, received) = mpsc::channel();
    std::thread::spawn(move || {
        let live = stepping.live_pool().unwrap();
        let mut access = live.lock().unwrap();
        let mut tables = access.tables();
        let runs = (0..9).map(|run| (10_000 + 1_000 * run, 300));
        let free: Vec<(u64, u64)> = [(0, 256)].into_iter().chain(runs).collect();
        let ends = free.iter().map(|&(start, len)| start + len);
        let starts = free.iter().map(|run| run.0).skip(1).chain([units]);
        let held: Vec<(u64, u64)> = ends.zip(starts).collect();
        let total: u64 = held.iter().map(|(start, end)| end - start).sum();
        assert!(tables.restore_runs(held.iter().copied(), (total as usize, 0)));
        for _ in 0..27 {
            let reserved = tables.extents().reserve(80, 0, 1 << 12, &mut generous());
            reserved.unwrap();
        }
        for part in 1..8 {
            tables.extents().record_out(part * 1_638_400);
        }
        let extents = tables.extents();
        let read = (
            extents.drops(),
            extents.longest_part_run(),
            extents.longest_free_run(),
        );
        let step = |tables: &mut super::tables::Tables<'_>| {
            let mut window = stepping.maintain.window();
            let (stepped, _, named) =
                window.step(tables, live, 63, 1 << 16, (u64::MAX, &|_| false));
            (stepped, named.is_none())
        };
        let steps = [step(&mut tables), step(&mut tables)];
        access.release();
        sent.send((read, steps)).unwrap();
    });
    let (read, steps) = received
        .recv_timeout(Duration::from_secs(60))
        .expect("the steps return");
    assert_eq!(
        read,
        (1, 60, 256),
        "premise: a dropped run and a short index"
    );
    assert_eq!(steps, [(Stepped::Waiting, true); 2]);
    let live = storage.live_pool().unwrap();
    live.lock().expect("the gate is free").release();
}

/// A rotor span of 59 units that ends at its part's end stays; one that would pass it begins at the next part.
#[test]
fn a_rotor_span_that_would_cross_its_part_s_end_begins_at_the_next_part() {
    assert_eq!(rotor_span(1941, 59, 2000), 1941);
    assert_eq!(rotor_span(1942, 59, 2000), 2000);
    assert_eq!(rotor_span(1990, 59, 4000), 1990);
}

/// Restores the one resident of `from` at its place into `into`, by the restore and the fold of a warm load.
fn loaded(from: &Storage<TestPlatform>, into: &Storage<TestPlatform>, n: usize) {
    let (source, live) = (from.live_pool().unwrap(), into.live_pool().unwrap());
    let route = into.route(&numbered(n)).unwrap();
    let mut access = source.lock().unwrap();
    let slot = access.tables().queue().members()[0];
    let locator = access.tables().held_locator(slot);
    let tail = access.tables().tails[slot];
    let word = source.records()[slot].ident.load(Ordering::Relaxed);
    access.release();
    let (start, units) = (locator.start_unit(), locator.len_units());
    let payload = (source.image.record)
        .payload_of(record_len(units, tail))
        .unwrap();
    let restored = Restored {
        id: AllocationId::new(SlotIndex(slot), word::incarnation(word)),
        session: 1 << 32 | 2,
        version: 1,
        key: numbered(n),
        fingerprint: route.fingerprint(),
        expiry: PortableExpiry {
            deadline_ns: 1 << 40,
            lifetime_ms: 1000,
        },
        expires_at_s: 1 << 30,
        locator,
        tail,
        visited: false,
    };
    let mut access = live.lock().unwrap();
    let mut tables = access.tables();
    let runs = [(start, start + u64::from(units))];
    assert!(tables.restore_runs(runs.into_iter(), (units as usize, payload as usize)));
    let capture = live.capture_lock().unwrap();
    let writer = 1 << 32 | 4;
    let slots = live.records().len();
    let mut lanes = tables.lanes(live, &capture, slots, &[1], None);
    let mut lane = lanes.next().unwrap();
    lane.install(&restored, writer).unwrap();
    let folds = vec![lane.done()];
    drop(lanes);
    tables.fold_lanes(live, &capture, folds, None);
}

#[test]
fn an_object_of_the_largest_size_outlasts_a_warm_load_and_an_idle_owner_on_the_least_volume() {
    let volume = |write_join| joining_volume(63 + 758, 4_096, write_join);
    for (write_join, at) in [(0, 0), (0, 31), (64, 0), (64, 31)] {
        let (first, second) = (volume(write_join), volume(write_join));
        if at > 0 {
            place(&first, 0, at);
        }
        place(&first, 1, 63);
        if at > 0 {
            invalidate(&first, &numbered(0)).unwrap();
            let mut work = WorkBudget::new(1 << 20);
            let _ = first.certify(&mut work).unwrap();
            first.service(&mut work).unwrap();
        }
        assert_eq!(
            evicted_by(&first, 200),
            0,
            "ahead of the load, at unit {at}"
        );
        loaded(&first, &second, 1);
        let rest = second.domain_report().unwrap();
        let whole = if at == 0 { 12 * 63 } else { 11 * 63 };
        assert_eq!(
            (
                rest.free_units,
                rest.low_units,
                rest.placeable_units,
                rest.kept_run
            ),
            (758, 758, whole, 63),
            "premise: the object at unit {at} leaves the mark's units free and {whole} of them in whole charges"
        );
        assert_eq!(evicted_by(&second, 10_000), 0, "at unit {at}: {rest:?}");
        assert_eq!(second.domain_report().unwrap().members, 1);
    }
}

#[path = "turned_volume_tests.rs"]
mod turned_volume;

#[path = "expired_pool_tests.rs"]
mod expired_pool;

#[test]
fn two_runs_wanted_over_a_window_that_rests_cost_the_low_mark_s_lack_once() {
    let body = KEPT as usize * IO_UNIT - 2048;
    let storage = storage_capped(UNITS, Some(watermarks(8, 1)), body);
    for n in 1..=31u8 {
        publish(&storage, key(n), u64::MAX, &[n; 100]);
    }
    free(&storage, &[2, 10, 18, 26]);
    let mut reader = storage.register().unwrap();
    let leases: Vec<_> = (1..=31u8)
        .filter(|n| n % 4 == 0 || *n == 30)
        .map(|n| lookup(&mut reader, &key(n), RETRIES).unwrap())
        .collect();
    refuse_four(&storage);
    let round = || {
        let evicted = evicted_by(&storage, 2 * REST_CALLS as usize + 8);
        let _ = storage.certify(&mut generous()).unwrap();
        storage.service(&mut generous()).unwrap();
        evicted
    };
    let stood = round() + round();
    let domain = storage.domain_report().unwrap();
    assert!(
        domain.free_units >= domain.low_units && domain.longest_run < KEPT,
        "premise: a lease on every fourth unit leaves no run of four, and with one run wanted the hand \
         brought the free units to the mark of 8: {stood} evicted, {domain:?}"
    );
    storage.await_runs(2, 0, 0);
    let first = round();
    let later = [round(), round(), round()];
    assert_eq!(
        (first, later),
        (5, [0, 0, 0]),
        "the mark of 8 lacks 5 units beside the 3 that count with no whole charge free, and the 5 that \
         the hand frees count once they are back"
    );
    drop(leases);
}

/// Two uploads wait for runs of four units, each round the journal takes one block and certifies it, and a reader in
/// grace holds the slots of each eviction. The runs named for the uploads stay on their way until the reader leaves.
#[test]
fn runs_named_for_two_uploads_stand_as_out_while_a_reader_in_grace_holds_their_slots() {
    let storage = storage_capped(
        UNITS,
        Some(watermarks(8, 1)),
        KEPT as usize * IO_UNIT - 2048,
    );
    for n in 1..=31u8 {
        publish(&storage, key(n), u64::MAX, &[n; 100]);
    }
    free(&storage, &[2, 10, 18, 26]);
    refuse_four(&storage);
    let pool = storage.live_pool().unwrap();
    let mut pinned = storage.register().unwrap();
    let protected = pinned.enter().unwrap();
    storage.await_runs(2, 0, 0);
    let round = |block: u64| {
        let position = block << LSN_SHIFT;
        pool.suffix_tail.store(position + 1, Ordering::Release);
        let evicted = evicted_by(&storage, 60);
        let mut access = pool.lock().unwrap();
        let mut tables = access.tables();
        for slot in 0..pool.records().len() {
            if pool.gate_state(slot).0 == SlotState::Retired
                && tables.journal().position(slot) == NO_RECORD
            {
                tables.journal().retire(slot, Some(position), None);
                tables.order(slot);
            }
        }
        access.release();
        pool.journal_words()
            .prefix
            .store(block + 1, Ordering::Release);
        storage.returns.certain.store(block + 1, Ordering::Release);
        let _ = storage.certify(&mut generous()).unwrap();
        storage.service(&mut generous()).unwrap();
        evicted
    };
    let named = round(1);
    let later: Vec<_> = (2..=6).map(&round).collect();
    let domain = storage.domain_report().unwrap();
    assert_eq!(
        (named, later, domain.in_flight),
        (6, vec![0; 5], 6),
        "two runs of four units, each with a unit that is free, are named once and wait on the reader. A run that lands \
         at the certified end of its block is named again in the next two rounds, 14 residents more: {domain:?}"
    );
    drop(protected);
    let behind = round(7);
    let domain = storage.domain_report().unwrap();
    assert_eq!(
        (behind, domain.in_flight, storage.returns.held_from()),
        (0, 0, None),
        "the slots are back: {domain:?}"
    );
    assert!(
        domain.placeable_units >= 8 || domain.longest_run >= KEPT,
        "{domain:?}"
    );
}

#[test]
fn a_removed_object_that_a_lease_alone_holds_leaves_no_run_of_waiting_uploads_on_its_way() {
    let body = KEPT as usize * IO_UNIT - 2048;
    let storage = storage_capped(UNITS, Some(watermarks(8, 1)), body);
    for n in 1..=31u8 {
        publish(&storage, key(n), u64::MAX, &[n; 100]);
    }
    free(&storage, &[2, 10, 18, 26]);
    refuse_four(&storage);
    let pool = storage.live_pool().unwrap();
    let mut reader = storage.register().unwrap();
    let lease = lookup(&mut reader, &key(6), RETRIES).unwrap();
    storage.await_runs(2, 0, 0);
    invalidate(&storage, &key(6)).unwrap();
    let round = |block: u64| {
        let position = block << LSN_SHIFT;
        pool.suffix_tail.store(position + 1, Ordering::Release);
        let evicted = evicted_by(&storage, 60);
        let mut access = pool.lock().unwrap();
        let mut tables = access.tables();
        for slot in 0..pool.records().len() {
            if pool.gate_state(slot).0 == SlotState::Retired
                && tables.journal().position(slot) == NO_RECORD
            {
                tables.journal().retire(slot, Some(position), None);
                tables.order(slot);
            }
        }
        access.release();
        pool.journal_words()
            .prefix
            .store(block + 1, Ordering::Release);
        storage.returns.certain.store(block + 1, Ordering::Release);
        let _ = storage.certify(&mut generous()).unwrap();
        storage.service(&mut generous()).unwrap();
        evicted
    };
    let named = round(1);
    for n in [40, 41] {
        publish(&storage, key(n), u64::MAX, &vec![n; body]);
    }
    let again: Vec<_> = (2..=5).map(&round).collect();
    let domain = storage.domain_report().unwrap();
    assert_eq!(
        (named, again, domain.detached),
        (6, vec![7, 0, 0, 0], 1),
        "two uploads took the runs that the first round made, and two more wait: the next round makes theirs while \
         the lease holds the removed object: {domain:?}"
    );
    assert_eq!(storage.returns.held_from(), None, "{domain:?}");
    drop(lease);
}

#[test]
fn a_window_s_victim_past_the_retired_allowance_stays_and_the_call_names_the_allowance() {
    let marks = VolumeWatermarks {
        retired_units: 4,
        ..watermarks(5, 1)
    };
    let storage = storage_capped(UNITS, Some(marks), KEPT as usize * IO_UNIT - 2048);
    for n in 1..=31u8 {
        let id = publish(&storage, key(n), u64::MAX, &[n; 100]);
        assert_eq!(held_units(&storage, id), (u64::from(n) - 1, 1));
    }
    free(&storage, &[11, 12, 21, 26]);
    read(&storage, &[9, 10, 13]);
    assert_eq!(runs(&storage), (5, 2, 0), "premise");
    refuse_four(&storage);
    let mut pinned = storage.register().unwrap();
    let protected = pinned.enter().unwrap();
    for n in [1, 2] {
        invalidate(&storage, &key(n)).unwrap();
    }
    let before = storage.domain_report().unwrap();
    assert_eq!(
        (before.retired_units, before.retired_limit),
        (2, 4),
        "premise: two units wait for their return under the reader"
    );
    let mut named = false;
    let before_evicted = storage.maintain_totals().evicted;
    for _ in 0..60 {
        named |= maintain(&storage).beyond_allowance;
    }
    let evicted = storage.maintain_totals().evicted - before_evicted;
    let after = storage.domain_report().unwrap();
    assert_eq!((evicted, after.retired_units, named), (1, 3, true));
    drop(protected);
}

#[test]
fn runs_named_for_four_uploads_stay_out_until_the_give_back_has_returned_their_slots() {
    let (keys, units) = (8_192, 8 * 8_192);
    let storage = full_volume(units + 1, keys);
    drawn_apart(&storage, keys, 8, 95);
    let live = storage.live_pool().unwrap();
    let journal = |block: u64| {
        let tail = (block << super::recovery::LSN_SHIFT) + 1;
        live.suffix_tail.store(tail, Ordering::Release);
        live.journal_words().prefix.store(block, Ordering::Release);
        storage.returns.certain.store(block, Ordering::Release);
    };
    journal(5);
    refuse_the_largest(&storage);
    let least = storage.maintain_minimum();
    let calls = |range: std::ops::Range<u64>| {
        for call in range {
            storage.await_runs(4, 0, 1_000 + 100 * call);
            let maintained = storage.maintain(&mut WorkBudget::new(least));
            assert!(matches!(maintained, Ok(Maintained::Open(_))));
        }
        storage.maintain_totals().evicted
    };
    journal(6);
    let made = calls(0..20);
    let named = storage.domain_report().unwrap();
    assert_eq!(
        (named.runs_wanted, named.runs_out, named.in_flight as u64),
        (4, 4, made),
        "premise: four uploads wait, and the residents that left for four runs of 63 units are all in \
         flight, their runs named in block 6: {named:?}"
    );
    journal(7);
    let later = calls(20..60);
    let back = storage.domain_report().unwrap();
    assert_eq!(
        (later - made, back.runs_free, back.in_flight),
        (0, 4, 0),
        "block 6 is certified, and a give-back of a call's least funds returns the slots over several \
         calls. A run is on its way while a slot of it stands in the retired order, so no resident \
         leaves behind the four runs, and the four stand free once the slots are back. A reading that \
         lands a run on the certified end alone finds no run free for those calls and evicts 24 more \
         residents: {back:?}"
    );
}

fn journal_at(storage: &Storage<TestPlatform>, block: u64) {
    let live = storage.live_pool().unwrap();
    let tail = (block << LSN_SHIFT) + 1;
    live.suffix_tail.store(tail, Ordering::Release);
    live.journal_words().prefix.store(block, Ordering::Release);
    storage.returns.certain.store(block, Ordering::Release);
}

fn keeping_63_units() -> Storage<TestPlatform> {
    let (keys, payload) = (8_192, 8 * 8_192);
    let storage = full_volume(payload + 1, keys);
    drawn_apart(&storage, keys, 8, 95);
    journal_at(&storage, 5);
    refuse_the_largest(&storage);
    storage
}

fn claimed(
    storage: &Storage<TestPlatform>,
    units: usize,
) -> Result<ExtentReservation<'_, TestPlatform>, ReserveError> {
    storage.reserve(Some(0), Some(units * IO_UNIT - 2048), &mut generous())
}

fn maintained(storage: &Storage<TestPlatform>, waiting: &[usize], calls: Range<u64>) {
    let least = storage.maintain_minimum();
    for call in calls {
        let runs = storage.runs_for(waiting.iter().map(|units| *units as u64));
        storage.await_runs(runs, 0, 1_000 + 100 * call);
        let maintained = storage.maintain(&mut WorkBudget::new(least));
        assert!(matches!(maintained, Ok(Maintained::Open(_))));
    }
}

/// Uploads of these units wait on a full volume that keeps a run of 63 units, and the journal takes one block with
/// the removals made for them. Returns the runs that the volume wanted, and the uploads that found their room once
/// that block was certified beside those that wait on.
fn granted_behind_one_block(waiting: &[usize]) -> (u64, usize, usize) {
    let storage = keeping_63_units();
    for &units in waiting {
        assert_eq!(
            claimed(&storage, units).map(drop),
            Err(ReserveError::PayloadFull),
            "premise: no hole of the volume holds {units} units"
        );
    }
    journal_at(&storage, 6);
    maintained(&storage, waiting, 0..100);
    let wanted = storage.domain_report().unwrap().runs_wanted;
    journal_at(&storage, 7);
    maintained(&storage, waiting, 100..300);
    let claims = waiting.iter().map(|units| claimed(&storage, *units));
    let granted = claims.filter_map(Result::ok).collect::<Vec<_>>().len();
    (wanted, granted, waiting.len() - granted)
}

#[test]
fn six_uploads_of_half_the_kept_run_find_their_room_behind_one_block_as_six_of_over_half_do() {
    assert_eq!(
        [[32; 6], [31; 6]].map(|waiting| granted_behind_one_block(&waiting)),
        [(6, 6, 0), (3, 6, 0)],
        "a run of 63 units holds one body of 32 units and two of 31, so six bodies of 31 want three runs"
    );
}

/// Each of the two long bodies leaves 23 units of its run, and no body of 31 fits there. The three short ones take a
/// run of 31+31 and a run of 31. So the count is two runs and two more.
#[test]
fn two_long_and_three_short_uploads_want_four_runs_and_find_their_room_behind_one_block() {
    assert_eq!(granted_behind_one_block(&[40, 31, 40, 31, 31]), (4, 5, 0));
}

/// What eight blocks of the journal do for uploads of one length that come at each of them.
struct Waves {
    /// The runs that the volume wanted at the end of each block.
    wanted: Vec<u64>,
    /// The uploads of each block that found their room within it, and those that waited on at its end.
    uploads: Vec<(usize, usize)>,
    /// The residents that the eight blocks evicted.
    evicted: u64,
}

/// Each upload claims its room once it stands. Where one finds no run, those behind it wait too, and a short one counts
/// as [`FillAttempt::reserve_or_keep`] counts an upload that waited.
fn behind_eight_waves(wave: &[usize]) -> Waves {
    let storage = keeping_63_units();
    let (mut held, mut wanted, mut uploads) = (Vec::new(), Vec::new(), Vec::new());
    for block in 6..14 {
        journal_at(&storage, block);
        let (mut left, mut waited) = (wave.to_vec(), false);
        for call in 100 * block..100 * (block + 1) {
            maintained(&storage, &left, call..call + 1);
            while let Some(&units) = left.last() {
                let Ok(claim) = claimed(&storage, units) else {
                    waited = true;
                    break;
                };
                if waited {
                    storage.maintain.take_share(63, units as u64);
                }
                held.push(claim);
                left.pop();
            }
        }
        wanted.push(storage.domain_report().unwrap().runs_wanted);
        uploads.push((wave.len() - left.len(), left.len()));
    }
    let evicted = storage.maintain_totals().evicted;
    Waves {
        wanted,
        uploads,
        evicted,
    }
}

/// No run is back in the first block, so its `wave` uploads wait on. Each later block gives all of its uploads room.
fn from_the_second_block(wave: usize) -> Vec<(usize, usize)> {
    [&[(0, wave)][..], &[(wave, 0); 7]].concat()
}

/// The volume makes up one run a block for the short waves, from residents of 8 units. The first run takes 7 of them
/// beside a hole of 8 units. The body of 31 that goes there leaves 17 units, and the next run takes 6 residents more.
/// Behind it 34 units are left and a hole of 8 stands near, so 3 are enough. Then 35, 36, 37, 38 and 39 units are left,
/// and a run of 63 lacks 4, 4, 4, 4 and 3 residents. That is 35 in all.
#[test]
fn waves_of_one_or_two_short_uploads_evict_for_one_run_at_a_time_and_waves_of_a_long_one_for_more()
{
    let waves = [&[31][..], &[31, 31], &[40]].map(behind_eight_waves);
    assert_eq!(
        waves.each_ref().map(|waves| &waves.uploads),
        [
            &from_the_second_block(1),
            &[&[(0, 2), (1, 1), (2, 0)][..], &[(1, 1); 5]].concat(),
            &from_the_second_block(1),
        ],
        "two short uploads want one run. In the second block the first claim comes while the run is still coming back, \
         and leaves 17 units on one side and 16 on the other. From the fourth block on a block brings back 32 units or \
         less. So one of the two waits on"
    );
    assert_eq!(
        waves.map(|waves| waves.evicted),
        [35, 35, 77],
        "a long upload that waits with no run free doubles the wanted runs. A short one that counted as a run would do \
         so too"
    );
}

#[test]
fn waves_of_six_short_uploads_double_the_wanted_runs_by_the_three_runs_that_each_wave_takes() {
    let waves = behind_eight_waves(&[31; 6]);
    assert_eq!(waves.uploads, from_the_second_block(6));
    assert_eq!(
        waves.wanted[..5],
        [3, 3, 3, 6, 6],
        "each wave waits with no run free and takes three runs, so the goal of three doubles"
    );
}

/// Claims the room of an upload of `units` units as an owner does, which keeps the attempt of an upload that found no
/// run and claims with it again.
fn taken<'s>(
    storage: &'s Storage<TestPlatform>,
    attempt: FillAttempt<'s, TestPlatform>,
    units: usize,
) -> Result<WritableFill<'s, 's, TestPlatform>, FillAttempt<'s, TestPlatform>> {
    let body = units * IO_UNIT - 2048;
    let admitted = admit(storage, 0, body);
    match attempt.reserve_or_keep(admitted, Some(0), Some(body), TRIES, &mut generous()) {
        Ok(fill) => Ok(fill),
        Err((FillReserveError::PayloadFull, Some(attempt))) => Err(attempt),
        Err((refusal, _)) => panic!("premise: a claim lacks nothing but a run: {refusal:?}"),
    }
}

/// A long upload waits in blocks 6 and 7 while no run is free, and takes the run that comes back with the certified end
/// of block 6. A second one waits through the rest of block 7, and leaves in block 8 as its run comes back. Uploads of
/// the units in `short` then claim their room, ahead of the next count of the waiters. Where `waited` holds, they
/// waited beside the second long one. Returns the runs that the volume wanted ahead of those claims and behind the round
/// that took them in, which ends with no upload waiting, and the runs that the uploads took.
fn wanted_around_short_claims(short: &[usize], waited: bool) -> (u64, u64, u64) {
    let storage = keeping_63_units();
    let wanted = || storage.domain_report().unwrap().runs_wanted;
    journal_at(&storage, 6);
    maintained(&storage, &[40], 600..700);
    journal_at(&storage, 7);
    maintained(&storage, &[40], 700..720);
    let first = claimed(&storage, 40).expect("premise: the first run is back");
    let keys = (0..short.len()).map(|n| numbered(100_000 + n));
    let uploads = keys.zip(short).map(|(key, &units)| {
        let attempt = begin(&storage, &key).unwrap();
        match waited {
            true => taken(&storage, attempt, units).expect_err("premise: no run is free"),
            false => attempt,
        }
    });
    let uploads: Vec<_> = uploads.collect();
    let beside = if waited { short } else { &[] };
    let waiting = [&[40], beside].concat();
    maintained(&storage, &waiting, 720..800);
    journal_at(&storage, 8);
    maintained(&storage, &waiting, 800..820);
    let ahead = wanted();
    let claims = uploads.into_iter().zip(short);
    let held: Vec<_> = claims
        .filter_map(|(attempt, units)| taken(&storage, attempt, *units).ok())
        .collect();
    assert_eq!(
        held.len(),
        short.len(),
        "premise: each short upload finds room"
    );
    maintained(&storage, &[], 820..830);
    journal_at(&storage, 9);
    maintained(&storage, &[], 830..840);
    drop((first, held));
    let taken = storage.maintain.runs.taken.load(Ordering::Relaxed);
    (ahead, wanted(), taken)
}

#[test]
fn short_uploads_raise_the_wanted_runs_where_they_waited_and_not_behind_a_long_waiter_that_has_gone()
 {
    assert_eq!(
        (
            wanted_around_short_claims(&[31, 31, 8], false),
            wanted_around_short_claims(&[31, 31], true),
        ),
        ((1, 1, 1), (1, 2, 2)),
        "three short uploads that waited for nothing leave the goal of one run as it was, and the long one's run is the \
         one that counts as taken. Two that waited share a second run, so the round took two and the goal doubles"
    );
}

#[test]
fn the_wanted_runs_fall_to_one_behind_the_last_short_waiter_while_short_uploads_find_room() {
    let storage = keeping_63_units();
    let wanted = (6..12).map(|block| {
        journal_at(&storage, block);
        let waiting: &[usize] = if block < 8 { &[31; 12] } else { &[] };
        for call in 100 * block..100 * (block + 1) {
            maintained(&storage, waiting, call..call + 1);
            if waiting.is_empty() {
                let claim = claimed(&storage, 31);
                claim
                    .expect("a run stands for a short upload")
                    .cancel()
                    .unwrap();
            }
        }
        storage.domain_report().unwrap().runs_wanted
    });
    assert_eq!(
        wanted.collect::<Vec<_>>(),
        [6, 6, 6, 3, 1, 1],
        "twelve bodies of 31 units want six runs, and each block that ends with no waiter and a free run throughout \
         halves them"
    );
}
