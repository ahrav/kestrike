//! Among candidate windows, the kept run favors the fewest residents and breaks ties by favoring the fewest read residents.

use super::IO_UNIT;
use super::attempt_tests::invalidate;
use super::extent::HeldPhase;
use super::lookup_tests::{key, lookup, publish};
use super::maintain_tests::{evicted_by, generous, maintain, resident, storage_capped, watermarks};
use super::owner::Storage;
use super::owner_fixture::held_units;
use super::publish_tests::RETRIES;
use super::reserve::ReserveError;
use super::tables::release_extent;
use super::test_platform::TestPlatform;
use super::window::{REST_PASSES, ROUND, Stepped};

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
        let (stepped, scanned, named) =
            storage
                .maintain
                .window()
                .step(&mut access.tables(), live, KEPT as u32, 10);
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
fn a_span_with_a_new_object_in_every_position_gives_up_the_position_of_the_fewest() {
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
        1,
        "the windows at units 8, 9 and 10 each hold one new object, and the one at 8 no other resident"
    );
    assert_eq!(missing(&storage, 1..=31), [9, 10, 11, 12, 14, 15, 21, 26]);
    assert_eq!(missing(&storage, 40..=41), [40]);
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
