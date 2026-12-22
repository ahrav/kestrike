//! The refund of an ended builder and what stays claimable beside another builder.
//!
//! The builder is the unique owner of its remaining charge, so every subtraction from the
//! escrow `U` is bounded by it: `U` is the sum of every builder's remaining charge, and the gate-held read
//! bounds it from above, so `0 <= U <= free`. Each ending path takes the builder's remaining charge, so the
//! refund happens once.
//!
//! Every test runs `ends`: two builders hold promises on one storage, a three-extent builder that placed
//! `placed` extents and a two-extent builder that placed none. The first builder ends by a drop, by a cancel
//! that finds the pool gate busy, or by a cancel with the gate free. The escrow read after the end, and again
//! after service returned the placed extents, must equal the other builder's remaining charge exactly. Direct
//! claims then take free units until one unit is claimable by the test's own count `free - R - U`, where `U`
//! is the other builder's remaining charge: a claim of two units must refuse `CleanReserve` and a claim of one
//! must succeed. The other builder then places every extent, and the storage ends whole with the escrow at
//! zero.
//!
//! - The scenarios end a builder that placed one or two of its three extents by a drop and by a busy-gate
//!   cancel, the two ends that refund without the gate.
//! - The counterparts run the same steps where the remaining charge is taken another way: the cancel with the gate
//!   free, and each end of a builder that placed nothing, whose remaining charge is its whole charge.

use super::budget::WorkBudget;
use super::builder::{Builder, PromiseError};
use super::builder_tests::{budget, snapshot};
use super::config::StorageConfig;
use super::geometry::EXTENT_PAYLOAD;
use super::layout::IO_UNIT;
use super::owner::Storage;
use super::placement::PlacementConfig;
use super::reserve::ReserveError;
use super::test_platform::TestPlatform;

/// The body of a two-extent object.
const TWO: usize = EXTENT_PAYLOAD as usize + 1000;
/// The body of a three-extent object, the largest the storage admits.
const THREE: usize = 2 * EXTENT_PAYLOAD as usize + 1000;
const SLOTS: usize = 16;
const UNITS: usize = 200;
/// The largest direct claim the scenario makes, in units: its body fits one extent.
const FILLER: u64 = 32;

#[derive(Debug, Clone, Copy)]
enum End {
    Drop,
    CancelBusy,
    CancelFree,
}

/// A storage of `UNITS` units and `SLOTS` slots whose largest object has three extents, as `storage::builder_tests` builds its own.
fn storage() -> Storage<TestPlatform> {
    let mut volume = crate::storage::test_volume(UNITS * IO_UNIT, SLOTS);
    volume.alloc_search_words = crate::storage::work_bound(UNITS as u64, SLOTS, 64);
    volume.block_roots = 1;
    let config = StorageConfig {
        page_size: 4096,
        engine_budget: 1 << 26,
        body_cap: THREE,
        metadata_cap: Some(0),
        lease_limit: 16,
        object_rights: 8,
        reader_limit: 2,
        volume,
    };
    Storage::initialize(
        &config.validate().unwrap(),
        &PlacementConfig { control_home: 0 },
        TestPlatform::heap(4096),
    )
    .unwrap()
}

#[unit_fixture]
fn promise(storage: &Storage<TestPlatform>, body: usize) -> Builder<'_, TestPlatform> {
    match storage.promise(Some(0), Some(body), &mut budget()) {
        Ok(builder) => builder,
        Err(refusal) => panic!("premise: the storage promises {body} bytes: {refusal:?}"),
    }
}

/// A direct claim of `units` units.
fn direct(
    storage: &Storage<TestPlatform>,
    units: u64,
) -> Result<super::ExtentReservation<'_, TestPlatform>, ReserveError> {
    storage.reserve(
        Some(0),
        Some(units as usize * IO_UNIT - 2048),
        &mut budget(),
    )
}

#[unit_fixture]
/// The escrow as the pool's telemetry, the gate-held read and the pool report show it.
fn escrows(storage: &Storage<TestPlatform>) -> [u64; 3] {
    let live = storage.live_pool().unwrap();
    let held = {
        let _access = live.lock().unwrap();
        live.telemetry().escrow()
    };
    [
        live.telemetry().escrow(),
        held,
        storage.pool_report().unwrap().escrow_units,
    ]
}

#[unit_fixture]
/// The free units and the clean reserve `R`, read under the gate.
fn free_and_reserve(storage: &Storage<TestPlatform>) -> (u64, u64) {
    let live = storage.live_pool().unwrap();
    let mut access = live.lock().unwrap();
    let mut tables = access.tables();
    (tables.free_units(), live.image.reserve_units)
}

#[unit_fixture]
/// Service calls until one returns nothing.
fn serve_out(storage: &Storage<TestPlatform>) {
    for _ in 0..8 {
        let report = storage.service(&mut budget()).unwrap();
        if report.partial == 0 && report.serviced == 0 {
            return;
        }
    }
    panic!("premise: service ends within eight calls");
}

#[unit_fixture]
/// The steps for a three-extent builder that placed `placed` extents and ends by `end`.
fn ends(end: End, placed: u32) {
    let case = format!("{end:?} after {placed} placed");
    let storage = storage();
    let whole = snapshot(&storage);
    assert_eq!(
        (whole.0, whole.1, whole.2.as_slice()),
        (SLOTS, 0, &[(0, UNITS as u64)][..]),
        "premise: a new storage is whole"
    );
    assert_eq!(escrows(&storage), [0; 3], "premise: nothing is promised");

    let mut other = promise(&storage, TWO);
    let other_charge = other.remaining();
    let mut builder = promise(&storage, THREE);
    let charge = builder.remaining();
    assert!(
        other_charge > 0 && charge > other_charge,
        "premise: both promises hold a charge"
    );
    assert_eq!(
        escrows(&storage),
        [charge + other_charge; 3],
        "{case}: premise: the escrow is both charges"
    );
    for _ in 0..placed {
        let complete = builder
            .place(&mut WorkBudget::new(builder.place_steps()))
            .unwrap();
        assert!(!complete, "premise: the builder places some, not all");
    }
    assert_eq!(builder.placed(), placed, "premise: {placed} extents placed");
    let remaining = builder.remaining();
    assert!(
        remaining > 0 && (placed == 0) == (remaining == charge),
        "premise: placements took their units from the remaining charge"
    );
    assert_eq!(
        escrows(&storage),
        [remaining + other_charge; 3],
        "{case}: premise: the escrow is both remaining charges"
    );

    let live = storage.live_pool().unwrap();
    match end {
        End::Drop => drop(builder),
        End::CancelBusy => {
            let held = live.lock().unwrap();
            assert!(builder.cancel(), "premise: the park takes the slot");
            let escrow = live.telemetry().escrow();
            drop(held);
            assert_eq!(
                escrow,
                other.remaining(),
                "{case}: the gate-free refund subtracts exactly the builder's remaining charge"
            );
        }
        End::CancelFree => assert!(builder.cancel(), "premise: the hold returns the slot"),
    }
    assert_eq!(
        escrows(&storage),
        [other.remaining(); 3],
        "{case}: after the end the escrow is the other builder's remaining charge"
    );
    serve_out(&storage);
    assert_eq!(
        escrows(&storage),
        [other.remaining(); 3],
        "{case}: after service the escrow is the other builder's remaining charge"
    );
    assert_eq!(other.remaining(), other_charge);
    let (free, reserve) = free_and_reserve(&storage);
    assert_eq!(
        free, UNITS as u64,
        "{case}: service returned every placed extent"
    );

    // Direct claims bring the claimable units, by the test's own count, down to one.
    let mut fillers = Vec::new();
    let mut claimable = free - reserve - other.remaining();
    while claimable > 1 {
        let units = FILLER.min(claimable - 1);
        match direct(&storage, units) {
            Ok(filler) => fillers.push(filler),
            Err(refusal) => panic!(
                "{case}: a claim of {units} of {claimable} claimable units refused: {refusal:?}"
            ),
        }
        claimable -= units;
    }
    assert_eq!(
        claimable, 1,
        "premise: the scenario leaves one unit claimable"
    );
    let (free, _) = free_and_reserve(&storage);
    assert_eq!(free - reserve - other.remaining(), 1);
    let before = snapshot(&storage);
    assert_eq!(
        direct(&storage, 2).err(),
        Some(ReserveError::CleanReserve),
        "{case}: a claim of one unit more than free - R - U refuses"
    );
    assert_eq!(snapshot(&storage), before, "the refusal changes nothing");
    match direct(&storage, 1) {
        Ok(last) => fillers.push(last),
        Err(refusal) => {
            panic!("{case}: a claim of exactly free - R - U units refused: {refusal:?}")
        }
    }
    assert_eq!(
        escrows(&storage),
        [other.remaining(); 3],
        "{case}: direct claims leave the escrow alone"
    );
    for filler in fillers {
        filler.cancel().unwrap();
    }

    let complete = other.place(&mut budget());
    assert_eq!(
        complete,
        Ok::<bool, PromiseError>(true),
        "{case}: the other builder places every extent"
    );
    assert_eq!(other.remaining(), 0);
    assert_eq!(
        escrows(&storage),
        [0; 3],
        "{case}: with every promised unit placed the escrow is zero"
    );
    assert!(other.cancel(), "premise: the hold returns the slot");
    serve_out(&storage);
    assert_eq!(snapshot(&storage), whole, "{case}: the storage ends whole");
    assert_eq!(escrows(&storage), [0; 3], "{case}: the escrow ends at zero");
}

/// The scenario: a drop refunds without the gate, and it subtracts the remaining charge, not the whole one.
#[test]
fn a_dropped_builder_that_placed_some_extents_refunds_its_remaining_charge() {
    ends(End::Drop, 1);
    ends(End::Drop, 2);
}

/// The scenario: a cancel that finds the gate busy refunds without the gate, and it subtracts the remaining charge, not the whole one.
#[test]
fn a_busy_gate_cancel_after_some_extents_refunds_its_remaining_charge() {
    ends(End::CancelBusy, 1);
    ends(End::CancelBusy, 2);
}

/// The counterpart: the same steps with the gate free, where the hold settles the remaining charge.
#[test]
fn a_free_gate_cancel_after_some_extents_settles_its_remaining_charge() {
    ends(End::CancelFree, 1);
    ends(End::CancelFree, 2);
}

/// The counterpart: the same steps for a builder that placed nothing, whose remaining charge is its whole charge.
#[test]
fn a_builder_that_placed_nothing_refunds_its_whole_charge_on_every_end() {
    for end in [End::Drop, End::CancelBusy, End::CancelFree] {
        ends(end, 0);
    }
}
