//! A `PayloadFull` refusal on a fragmented volume and the charge it leaves promised.
//!
//! The promise counts free units in total, so a fragmented volume can refuse
//! `PayloadFull` with the charge still promised; the caller retries once extents return, or cancels.
//!
//! Each test builds its own heap-backed storage, splits the free units into runs shorter than one
//! full extent with direct reservations cancelled around a pinned unit, and promises a multi-extent
//! object. The judgments read the builder (`placed()`, `remaining()`), the escrow through
//! `Storage::pool_report().escrow_units` and the pool's telemetry, and the free set under the gate.

use super::ExtentReservation;
use super::builder::{Builder, PromiseError};
use super::builder_tests::budget;
use super::config::StorageConfig;
use super::geometry::EXTENT_PAYLOAD;
use super::layout::IO_UNIT;
use super::owner::Storage;
use super::placement::PlacementConfig;
use super::reserve::ReserveError;
use super::test_platform::TestPlatform;

/// The body of a two-extent object.
const TWO: usize = EXTENT_PAYLOAD as usize + 1000;
/// The body of a three-extent object.
const THREE: usize = 2 * EXTENT_PAYLOAD as usize + 1000;
const SLOTS: usize = 6;
/// The clean reserve of these volumes, in units: a promise needs its charge and this many free.
const CLEAN_RESERVE: u64 = 1;

const PAYLOAD_FULL: PromiseError = PromiseError::Reserve(ReserveError::PayloadFull);

/// A storage of `units` units whose largest body is `body_cap` bytes.
fn storage(units: usize, body_cap: usize) -> Storage<TestPlatform> {
    let mut volume = crate::storage::test_volume(units * IO_UNIT, SLOTS);
    volume.alloc_search_words = crate::storage::work_bound(units as u64, SLOTS, 64);
    volume.block_roots = 1;
    let config = StorageConfig {
        page_size: 4096,
        engine_budget: 1 << 26,
        body_cap,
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
    storage.promise(Some(0), Some(body), &mut budget()).expect(
        "premise: the free units hold the charge and the clean reserve, so the promise succeeds",
    )
}

/// A direct object of `units` units.
fn direct(storage: &Storage<TestPlatform>, units: u64) -> ExtentReservation<'_, TestPlatform> {
    storage
        .reserve(
            Some(0),
            Some(units as usize * IO_UNIT - 2048),
            &mut budget(),
        )
        .expect("premise: a direct reservation on a volume with room succeeds")
}

/// What a refused placement must leave as it was.
#[derive(Debug, Clone, PartialEq, Eq)]
struct Kept {
    /// `PoolReport::escrow_units`.
    reported_escrow: u64,
    /// The pool's escrow counter.
    escrow: u64,
    free_units: u64,
    free_set: Vec<(u64, u64)>,
    placed: u32,
    remaining: u64,
}

#[unit_fixture]
fn free_set(storage: &Storage<TestPlatform>) -> Vec<(u64, u64)> {
    let live = storage.live_pool().unwrap();
    let mut access = live.lock().unwrap();
    let set = access.tables().extents().free_set();
    access.release();
    set
}

fn escrow(storage: &Storage<TestPlatform>) -> u64 {
    storage.pool_report().unwrap().escrow_units
}

fn kept(storage: &Storage<TestPlatform>, builder: &Builder<'_, TestPlatform>) -> Kept {
    let live = storage.live_pool().unwrap();
    let mut access = live.lock().unwrap();
    let mut tables = access.tables();
    let free_units = tables.free_units();
    let free_set = tables.extents().free_set();
    access.release();
    Kept {
        reported_escrow: escrow(storage),
        escrow: live.telemetry().escrow(),
        free_units,
        free_set,
        placed: builder.placed(),
        remaining: builder.remaining(),
    }
}

#[unit_fixture]
/// Service calls until one returns nothing.
fn serve_out(storage: &Storage<TestPlatform>) {
    for _ in 0..6 {
        let report = storage.service(&mut budget()).unwrap();
        if report.partial == 0 && report.serviced == 0 {
            return;
        }
    }
    panic!("premise: service ends within the object's extents");
}

#[unit_fixture]
/// An 82-unit volume whose free units are a 40-unit run and a 41-unit run around one pinned unit.
fn two_short_runs(storage: &Storage<TestPlatform>) -> ExtentReservation<'_, TestPlatform> {
    let first = direct(storage, 40);
    let pin = direct(storage, 1);
    let second = direct(storage, 40);
    first.cancel().unwrap();
    second.cancel().unwrap();
    assert_eq!(
        free_set(storage),
        [(0, 40), (41, 41)],
        "premise: the free units lie in a 40-unit and a 41-unit run"
    );
    pin
}

#[unit_fixture]
/// The promised units are not claimable: with the builder's unplaced charge in escrow, a direct
/// claim one unit larger than the free units outside the escrow and the clean reserve refuses
/// `CleanReserve` and changes nothing.
fn the_charge_is_still_promised(
    storage: &Storage<TestPlatform>,
    builder: &Builder<'_, TestPlatform>,
    before: &Kept,
) {
    let claimable = before.free_units - CLEAN_RESERVE - before.remaining;
    let longest = before.free_set.iter().map(|&(_, len)| len).max().unwrap();
    assert!(
        claimable < longest,
        "premise: a run holds the direct claim, so only the escrow can refuse it"
    );
    assert_eq!(
        storage
            .reserve(
                Some(0),
                Some((claimable + 1) as usize * IO_UNIT - 2048),
                &mut budget()
            )
            .err(),
        Some(ReserveError::CleanReserve),
        "a direct claim may not spend the units the refused builder still has promised"
    );
    assert_eq!(&kept(storage, builder), before);
}

/// A two-extent object on runs of 40 and 41 units: the promise succeeds on the unit total, every
/// placement and retry refuses `PayloadFull`, and each refusal leaves the builder's placement, its
/// remaining charge, the escrow and the free set as they were. Once the pinned unit returns and
/// the runs join, the same builder places both extents and the escrow ends at zero.
#[test]
fn a_fresh_builder_refused_on_short_runs_keeps_its_charge_in_escrow_and_places_after_a_return() {
    let units = 82;
    let storage = storage(units, TWO);
    let pin = two_short_runs(&storage);
    let mut builder = promise(&storage, TWO);
    let charge = builder.remaining();
    assert!(builder.extents() == 2 && builder.placed() == 0);
    assert!(
        charge + CLEAN_RESERVE <= 81,
        "premise: the free units hold the charge and the clean reserve in total"
    );
    let before = kept(&storage, &builder);
    assert_eq!(
        (before.reported_escrow, before.escrow, before.remaining),
        (charge, charge, charge),
        "the promise put the whole charge in escrow"
    );

    for attempt in ["place", "retry", "place again", "retry again"] {
        let refused = if attempt.starts_with("place") {
            builder.place(&mut budget())
        } else {
            builder.retry(&mut budget())
        };
        assert_eq!(refused.err(), Some(PAYLOAD_FULL), "{attempt}");
        assert!(
            builder.wait_units() > 41,
            "premise: the extent the builder waits for is longer than every free run"
        );
        assert_eq!(
            kept(&storage, &builder),
            before,
            "{attempt}: a refused placement keeps the placement, the charge, the escrow and the free set"
        );
    }
    the_charge_is_still_promised(&storage, &builder, &before);

    // The extents return: the pinned unit joins the two runs.
    pin.cancel().unwrap();
    assert_eq!(free_set(&storage), [(0, units as u64)]);
    assert_eq!(
        builder.retry(&mut budget()),
        Ok(true),
        "the same builder places the rest"
    );
    assert!(builder.is_complete());
    assert_eq!((builder.placed(), builder.remaining()), (2, 0));
    let after = kept(&storage, &builder);
    assert_eq!(
        (after.reported_escrow, after.escrow),
        (0, 0),
        "the escrow ends at zero"
    );
    assert_eq!(
        after.free_units,
        units as u64 - charge,
        "the placed extents are the charge, taken from the free units"
    );

    assert!(builder.cancel());
    serve_out(&storage);
    assert_eq!(free_set(&storage), [(0, units as u64)]);
    assert_eq!(escrow(&storage), 0);
}

/// A three-extent object whose first hold placed one extent and then found no run for the second:
/// the later placements and retries refuse `PayloadFull` and keep the placed extent, the rest of
/// the charge in escrow and the free set. Once the pinned unit returns, the same builder places
/// the second and third extents and the escrow ends at zero.
#[test]
fn a_builder_that_placed_an_extent_keeps_it_and_the_rest_of_its_charge_through_refusals() {
    let units = 138;
    let storage = storage(units, THREE);
    // One run of a full extent, then a pinned unit, a 62-unit run, a wall and the last units.
    let full = storage
        .reserve(Some(0), Some(EXTENT_PAYLOAD as usize), &mut budget())
        .unwrap();
    let pin = direct(&storage, 1);
    let short = direct(&storage, 62);
    let wall = direct(&storage, 1);
    let last = direct(&storage, 10);
    for claimed in [full, short, last] {
        claimed.cancel().unwrap();
    }
    let set = free_set(&storage);
    let extent = set[0].1;
    assert_eq!(
        set,
        [
            (0, extent),
            (extent + 1, 62),
            (extent + 64, units as u64 - extent - 64)
        ],
        "premise: one run of a full extent and two shorter runs"
    );
    assert!(extent > 62 && units as u64 - extent - 64 < extent);
    let free: u64 = set.iter().map(|&(_, len)| len).sum();

    let mut builder = promise(&storage, THREE);
    let charge = builder.remaining();
    assert_eq!(builder.extents(), 3);
    assert!(
        charge + CLEAN_RESERVE <= free,
        "premise: the free units hold the charge and the clean reserve in total"
    );
    assert_eq!(escrow(&storage), charge);

    // The first hold places the first extent in the only run that holds one.
    assert_eq!(
        builder.place(&mut budget()),
        Ok(false),
        "premise: the first hold places one extent and ends incomplete"
    );
    assert_eq!(
        (builder.placed(), builder.remaining()),
        (1, charge - extent)
    );
    let before = kept(&storage, &builder);
    assert_eq!(
        (before.reported_escrow, before.escrow),
        (charge - extent, charge - extent),
        "the escrow holds the rest of the charge"
    );
    assert_eq!(
        before.free_set,
        [(extent + 1, 62), (extent + 64, units as u64 - extent - 64)]
    );

    for attempt in ["retry", "place", "retry again", "place again"] {
        let refused = if attempt.starts_with("place") {
            builder.place(&mut budget())
        } else {
            builder.retry(&mut budget())
        };
        assert_eq!(refused.err(), Some(PAYLOAD_FULL), "{attempt}");
        assert_eq!(
            builder.wait_units(),
            extent,
            "premise: the builder waits for a full extent"
        );
        assert_eq!(
            kept(&storage, &builder),
            before,
            "{attempt}: a refused placement keeps the earlier extent, the rest of the charge, the escrow and the free set"
        );
    }
    the_charge_is_still_promised(&storage, &builder, &before);

    // The extents return: the pinned unit makes the 62-unit run a full extent.
    pin.cancel().unwrap();
    assert_eq!(free_set(&storage)[0], (extent, extent));
    assert_eq!(
        builder.retry(&mut budget()),
        Ok(true),
        "the same builder places the rest"
    );
    assert!(builder.is_complete());
    assert_eq!((builder.placed(), builder.remaining()), (3, 0));
    let after = kept(&storage, &builder);
    assert_eq!(
        (after.reported_escrow, after.escrow),
        (0, 0),
        "the escrow ends at zero"
    );
    assert_eq!(
        after.free_units,
        free + 1 - charge,
        "the free units gained the pinned unit and lost the placed charge"
    );

    assert!(builder.cancel());
    wall.cancel().unwrap();
    serve_out(&storage);
    assert_eq!(free_set(&storage), [(0, units as u64)]);
    assert_eq!(escrow(&storage), 0);
}

/// The caller's other exit: a builder refused `PayloadFull` still has its whole charge in escrow
/// when it cancels, the cancel refunds that charge once, and the free set is the one the refusal
/// left, so the units are claimable again.
#[test]
fn a_refused_builder_that_cancels_refunds_the_charge_the_refusal_kept() {
    let units = 82;
    let storage = storage(units, TWO);
    let pin = two_short_runs(&storage);
    let mut builder = promise(&storage, TWO);
    let charge = builder.remaining();
    assert_eq!(builder.place(&mut budget()).err(), Some(PAYLOAD_FULL));
    let refused = kept(&storage, &builder);
    assert_eq!(
        (refused.reported_escrow, refused.remaining, refused.placed),
        (charge, charge, 0),
        "the refusal leaves the charge promised"
    );
    the_charge_is_still_promised(&storage, &builder, &refused);
    let blocked = refused.free_units - CLEAN_RESERVE - charge + 1;

    assert!(builder.cancel());
    serve_out(&storage);
    assert_eq!(escrow(&storage), 0, "the cancel refunds the charge");
    assert_eq!(free_set(&storage), [(0, 40), (41, 41)]);
    // The claim the escrow refused now succeeds.
    direct(&storage, blocked).cancel().unwrap();
    pin.cancel().unwrap();
    assert_eq!(free_set(&storage), [(0, units as u64)]);
}

/// The same steps without the fragmentation: with the pinned unit returned before the placement,
/// the first placement finds a run, completes the object and empties the escrow.
#[test]
fn the_same_promise_on_joined_runs_places_at_the_first_call() {
    let units = 82;
    let storage = storage(units, TWO);
    two_short_runs(&storage).cancel().unwrap();
    assert_eq!(free_set(&storage), [(0, units as u64)]);
    let mut builder = promise(&storage, TWO);
    let charge = builder.remaining();
    assert_eq!(escrow(&storage), charge);
    assert_eq!(builder.place(&mut budget()), Ok(true));
    assert!(!builder.waiting());
    assert_eq!((builder.placed(), builder.remaining()), (2, 0));
    let after = kept(&storage, &builder);
    assert_eq!((after.reported_escrow, after.escrow), (0, 0));
    assert_eq!(after.free_units, units as u64 - charge);
    assert!(builder.cancel());
    serve_out(&storage);
    assert_eq!(free_set(&storage), [(0, units as u64)]);
}
