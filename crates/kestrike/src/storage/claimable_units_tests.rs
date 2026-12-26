//! `DomainReport::reserve_units` is the clean reserve `R`, and
//! `claimable_units` is the free units above `R` and the escrow `U` of units
//! promised to builders, or zero. A claim of `C` charged units passes the clean
//! reserve check exactly when `C <= claimable_units`.
//!
//! Each test builds a storage with watermarks, a clean reserve of `R` units and
//! a sequence arena, fills it to a chosen number of free units, and reads
//! `domain_report()`. The report is judged twice: against the formula
//! `free_units.saturating_sub(R + U)`, and against the claim check itself, by a
//! claim of `claimable_units + 1` units, which must refuse `CleanReserve` and
//! change nothing, then by a claim of `claimable_units` units, which must pass.

use super::budget::WorkBudget;
use super::config::StorageConfig;
use super::geometry::EXTENT_PAYLOAD;
use super::lookup_tests::{key, publish};
use super::maintain::DomainReport;
use super::owner::Storage;
use super::placement::PlacementConfig;
use super::publish_tests::{PAGE, index_config, storage_config};
use super::reserve::ReserveError;
use super::test_platform::TestPlatform;
use super::volume::VolumeWatermarks;
use crate::index::IndexConfig;
use crate::storage::IO_UNIT;

/// The clean reserve of the fixture, set apart from the test volume's
/// default so the report's `reserve_units` is read against this value.
const R: u64 = 3;
/// Payload units of the fixture volume.
const UNITS: usize = 205;
const SLOTS: usize = 40;
/// Units each resident's record charges.
const RESIDENT: usize = 7;
/// The body of a two-extent object, the largest the fixture admits: 63
/// units in its first extent and one in its second.
const TWO: usize = EXTENT_PAYLOAD as usize + 1000;
/// The charge of a promise of [`TWO`].
const PROMISED: u64 = 64;

fn generous() -> WorkBudget {
    WorkBudget::new(1 << 16)
}

/// A storage of [`UNITS`] units with watermarks, the clean reserve [`R`] and
/// one sequence arena root, so it promises two-extent objects, holding
/// `residents` published objects of [`RESIDENT`] units each.
fn filled(residents: u8) -> Storage<TestPlatform> {
    let limits = vec![SLOTS];
    let fills = vec![2usize];
    let index = IndexConfig {
        fills: &fills,
        ..index_config(&limits, (1, 1), 1)
    };
    let mut volume = crate::storage::test_volume(UNITS * IO_UNIT, SLOTS);
    volume.reserve_units = R;
    volume.maintenance = Some(VolumeWatermarks {
        low_units: R + PROMISED,
        min_free_slots: 1,
        retired_units: u64::MAX,
        apart_units: u64::MAX,
        read_units: 0,
        spare_rights: 0,
    });
    volume.block_roots = 1;
    volume.alloc_search_words = crate::storage::work_bound(UNITS as u64, SLOTS, 64);
    let config = StorageConfig {
        lease_limit: 64,
        body_cap: TWO,
        volume,
        ..storage_config(SLOTS)
    };
    let validated = config.validate().unwrap();
    let index = index.validate(&validated).unwrap();
    let placement = PlacementConfig { control_home: 0 };
    let storage =
        Storage::initialize_indexed(&validated, index, &placement, TestPlatform::heap(PAGE))
            .unwrap();
    storage.platform.ticks(&[Some(1)]);
    for n in 1..=residents {
        // Four metadata bytes precede the body in the record `publish` writes.
        publish(
            &storage,
            key(n),
            u64::MAX,
            &vec![n; RESIDENT * IO_UNIT - 300],
        );
    }
    storage
}

fn report(storage: &Storage<TestPlatform>) -> DomainReport {
    storage.domain_report().unwrap()
}

/// A direct claim whose record charges `units` units, held until dropped.
fn claim(
    storage: &Storage<TestPlatform>,
    units: u64,
) -> Result<super::ExtentReservation<'_, TestPlatform>, ReserveError> {
    storage.reserve(
        Some(4),
        Some(units as usize * IO_UNIT - 300),
        &mut generous(),
    )
}

/// Judges the report of `storage` in a state whose free units are `free`
/// and whose escrow is `escrow`: the two fields against the formula,
/// then `claimable_units` against the claim check on both sides of it.
fn judge(storage: &Storage<TestPlatform>, free: u64, escrow: u64) {
    let at = report(storage);
    // Premises: the state the scenario set out to build.
    assert_eq!(at.free_units, free, "premise: free units of the state");
    assert_eq!(at.escrow_units, escrow, "premise: escrow of the state");
    assert!(at.free_slots > 1, "premise: a slot is free for each claim");
    let claimable = free.saturating_sub(R + escrow);
    assert!(
        claimable < 62,
        "premise: one extent holds claimable + 1 units"
    );
    assert!(
        at.longest_run > claimable,
        "premise: a free run fits claimable + 1 units"
    );

    // The report shows the clean reserve and the units above the
    // reserve and the escrow.
    assert_eq!(at.reserve_units, R, "reserve_units is R");
    assert_eq!(
        at.claimable_units, claimable,
        "claimable_units is free units less R less the escrow"
    );

    // A claim of one unit more than the report shows is refused by
    // the clean reserve check, and the refusal changes nothing.
    assert_eq!(
        claim(storage, at.claimable_units + 1).err(),
        Some(ReserveError::CleanReserve),
        "a claim above claimable_units is refused CleanReserve"
    );
    assert_eq!(
        report(storage),
        at,
        "a refused claim changes no report field"
    );

    // A claim of exactly the units the report shows passes, and it
    // is charged those units.
    if at.claimable_units > 0 {
        let held = claim(storage, at.claimable_units);
        assert!(
            held.is_ok(),
            "a claim of claimable_units passes, got {:?}",
            held.as_ref().err()
        );
        let after = report(storage);
        assert_eq!(after.free_units, free - at.claimable_units);
        assert_eq!(after.claimable_units, 0);
        assert_eq!(
            claim(storage, 1).err(),
            Some(ReserveError::CleanReserve),
            "with nothing claimable any claim is refused"
        );
        drop(held);
    }
}

/// Free units of the fixture with `residents` residents.
fn free_with(residents: u8) -> u64 {
    (UNITS - usize::from(residents) * RESIDENT) as u64
}

/// With no promise the escrow is zero and the claimable units are the free
/// units above the reserve. This sibling runs the steps of the two promise
/// tests without a promise.
#[test]
fn no_promise_claimable_is_free_less_reserve() {
    // 21 residents leave 58 free units: 55 claimable above R = 3.
    let storage = filled(21);
    judge(&storage, free_with(21), 0);
}

/// A builder's promise outstanding that leaves units claimable: the report
/// subtracts the escrow, and the claim check agrees on both sides.
#[test]
fn a_promise_lowers_claimable_by_its_escrow() {
    // 15 residents leave 100 free units; the promise escrows 64 of them.
    let storage = filled(15);
    let before = report(&storage);
    assert_eq!(before.claimable_units, free_with(15) - R);
    let builder = storage
        .promise(Some(0), Some(TWO), &mut generous())
        .unwrap();
    assert_eq!(
        builder.remaining(),
        PROMISED,
        "premise: the promise's charge"
    );
    // 100 free, 3 reserved, 64 promised: 33 claimable.
    judge(&storage, free_with(15), PROMISED);
    drop(builder);
}

/// A promise that takes every claimable unit: the report shows zero, and
/// any direct claim is refused `CleanReserve`. Once the builder is dropped
/// its refund ends the escrow, and the report shows the promised units
/// claimable.
#[test]
fn a_promise_of_every_claimable_unit_reads_zero() {
    // 19 residents leave 72 free units, the nearest state above R + 64 = 67
    // that seven-unit residents reach. The promise escrows 64 of them, and
    // a five-unit claim held beside it takes the rest.
    let storage = filled(19);
    let builder = storage
        .promise(Some(0), Some(TWO), &mut generous())
        .unwrap();
    assert_eq!(
        builder.remaining(),
        PROMISED,
        "premise: the promise's charge"
    );
    // 72 free, 3 reserved, 64 promised: 5 claimable, taken by this claim.
    let rest = claim(&storage, 5).unwrap();
    let at = report(&storage);
    assert_eq!(at.free_units, R + PROMISED, "premise: free units are R + U");
    judge(&storage, R + PROMISED, PROMISED);
    // The dropped builder refunds its promise without the pool gate. The
    // five-unit claim is still held, so the free units stay at R + U.
    drop(builder);
    let after = report(&storage);
    assert_eq!(
        (after.free_units, after.escrow_units, after.claimable_units),
        (R + PROMISED, 0, PROMISED),
        "the dropped builder's refund empties the escrow and its units read claimable"
    );
    drop(rest);
}
