//! The waiting flag and the waited units of a builder refused for want of a run.
//!
//! A builder's placement that finds no free run before moving any
//! units sets its waiting flag and records the waited extent's units; a repeated refusal leaves the flag set;
//! a gate or budget refusal leaves it unchanged; the refusal leaves the tables, the placed extents and the
//! remaining charge unchanged; a placement that makes progress clears the flag.
//!
//! The storage holds 82 units and admits objects of two extents. Two direct reservations of 40 units with a
//! one-unit reservation pinned between them are cancelled, which leaves free runs of 40 and 41 units: the
//! free units cover the promise of a two-extent object, and no run holds its first extent.
//!
//! - `a_placement_that_finds_no_run_sets_the_waiting_flag_and_the_waited_units`: the builder's placement
//!   refuses `Reserve(PayloadFull)`, twice, and after each the escrow, the free units, the slot ledger, the
//!   free set, the arena, `placed()` and `remaining()` are as before while `waiting()` is true. A placement
//!   with the gate held by another and one with no budget then refuse `Reserve(Gate)` and
//!   `Reserve(BudgetExhausted)` and leave the flag set. Once the pin is returned, a placement funded for one
//!   extent places the first extent, clears the flag, and takes exactly the units `wait_units()` recorded.
//! - `gate_and_budget_refusals_leave_a_builder_that_does_not_wait_not_waiting`: on the same fragmented
//!   volume a fresh builder's gate and budget refusals change nothing and leave `waiting()` false.
//! - `a_placement_that_finds_its_run_does_not_wait`: the counterpart without the fragmentation. The same promise
//!   on a whole volume places its first extent and never waits.

use super::budget::WorkBudget;
use super::builder::{Builder, PromiseError};
use super::builder_tests::{budget, direct};
use super::config::StorageConfig;
use super::geometry::EXTENT_PAYLOAD;
use super::layout::IO_UNIT;
use super::owner::Storage;
use super::placement::PlacementConfig;
use super::reserve::ReserveError;
use super::test_platform::TestPlatform;

/// The body of a two-extent object, the largest the storage admits.
const TWO: usize = EXTENT_PAYLOAD as usize + 1000;
const SLOTS: usize = 6;
const UNITS: usize = 82;

fn storage() -> Storage<TestPlatform> {
    let mut volume = crate::storage::test_volume(UNITS * IO_UNIT, SLOTS);
    volume.alloc_search_words = crate::storage::work_bound(UNITS as u64, SLOTS, 64);
    volume.block_roots = 1;
    let config = StorageConfig {
        page_size: 4096,
        engine_budget: 1 << 26,
        body_cap: TWO,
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

/// The escrow, the free units, the slot ledger's free and filling counts, the free set and the arena's free
/// bytes, read under the gate.
type Tables = (u64, u64, usize, usize, Vec<(u64, u64)>, u64);

fn tables(storage: &Storage<TestPlatform>) -> Tables {
    let live = storage.live_pool().unwrap();
    let mut access = live.lock().unwrap();
    let mut tables = access.tables();
    let ledger = tables.state.ledger;
    (
        live.telemetry().escrow(),
        tables.free_units(),
        ledger.free,
        ledger.filling,
        tables.extents().free_set(),
        tables.blocks().free_bytes(),
    )
}

/// The tables with the builder's placed extents and remaining charge.
fn state(
    storage: &Storage<TestPlatform>,
    builder: &Builder<'_, TestPlatform>,
) -> (Tables, u32, u64) {
    (tables(storage), builder.placed(), builder.remaining())
}

/// Leaves free runs of 40 and 41 units around the returned one-unit reservation.
fn fragment(storage: &Storage<TestPlatform>) -> super::ExtentReservation<'_, TestPlatform> {
    let first = direct(storage, 40);
    let pin = direct(storage, 1);
    let second = direct(storage, 40);
    first.cancel().unwrap();
    second.cancel().unwrap();
    assert_eq!(
        tables(storage).4,
        [(0, 40), (41, 41)],
        "premise: two runs, each shorter than an extent"
    );
    pin
}

#[unit_fixture]
fn promise(storage: &Storage<TestPlatform>) -> Builder<'_, TestPlatform> {
    storage.promise(Some(0), Some(TWO), &mut budget()).unwrap()
}

#[test]
fn a_placement_that_finds_no_run_sets_the_waiting_flag_and_the_waited_units() {
    let storage = storage();
    let pin = fragment(&storage);
    let mut builder = promise(&storage);
    let live = storage.live_pool().unwrap();
    let before = state(&storage, &builder);
    assert!(
        before.0.1 >= builder.remaining(),
        "premise: the free units cover the promise"
    );
    assert!(
        !builder.waiting(),
        "premise: a promised builder does not wait"
    );

    let first = builder.place(&mut budget()).err();
    let after_first = (
        state(&storage, &builder),
        builder.waiting(),
        builder.wait_units(),
    );
    let second = builder.place(&mut budget()).err();
    let after_second = (
        state(&storage, &builder),
        builder.waiting(),
        builder.wait_units(),
    );
    let held = live.lock().unwrap();
    let gate = builder.place(&mut budget()).err();
    drop(held);
    let unfunded = builder.place(&mut WorkBudget::new(0)).err();
    let after_refusals = (
        state(&storage, &builder),
        builder.waiting(),
        builder.wait_units(),
    );

    let no_run = Some(PromiseError::Reserve(ReserveError::PayloadFull));
    assert_eq!(
        (&first, &second),
        (&no_run, &no_run),
        "premise: both placements found no free run"
    );
    assert!(
        matches!(gate, Some(PromiseError::Reserve(ReserveError::Gate(_)))),
        "premise: the held gate refused the placement: {gate:?}"
    );
    assert_eq!(
        unfunded,
        Some(PromiseError::Reserve(ReserveError::BudgetExhausted))
    );
    let waited = after_first.2;
    assert_eq!(
        (&after_first.0, after_first.1),
        (&before, true),
        "the no-run refusal sets the waiting flag and changes no table, placement or charge"
    );
    assert_eq!(
        after_second,
        (before.clone(), true, waited),
        "a repeated refusal leaves the flag set and the rest as it was"
    );
    assert_eq!(
        after_refusals,
        (before.clone(), true, waited),
        "a gate or budget refusal leaves the waiting flag unchanged"
    );

    pin.cancel().unwrap();
    let free = tables(&storage).1;
    let funded = builder.place(&mut WorkBudget::new(builder.place_steps()));
    assert_eq!(
        funded.ok(),
        Some(false),
        "premise: the returned pin joins a run that holds the first extent"
    );
    let taken = free - tables(&storage).1;
    assert_eq!(
        (
            builder.placed(),
            builder.waiting(),
            before.2 - builder.remaining(),
            waited
        ),
        (1, false, taken, taken),
        "progress clears the flag, and the waited units were the first extent's"
    );
    assert!(
        taken > 41,
        "premise: the first extent is longer than either run was"
    );
    drop(builder);
}

#[test]
fn gate_and_budget_refusals_leave_a_builder_that_does_not_wait_not_waiting() {
    let storage = storage();
    let pin = fragment(&storage);
    let mut builder = promise(&storage);
    let live = storage.live_pool().unwrap();
    let before = state(&storage, &builder);
    let held = live.lock().unwrap();
    let gate = builder.place(&mut budget()).err();
    drop(held);
    let unfunded = builder.place(&mut WorkBudget::new(0)).err();
    assert!(
        matches!(gate, Some(PromiseError::Reserve(ReserveError::Gate(_)))),
        "premise: the held gate refused the placement: {gate:?}"
    );
    assert_eq!(
        unfunded,
        Some(PromiseError::Reserve(ReserveError::BudgetExhausted))
    );
    assert_eq!(
        (state(&storage, &builder), builder.waiting()),
        (before, false),
        "a gate or budget refusal leaves the waiting flag unchanged"
    );
    drop(builder);
    pin.cancel().unwrap();
}

#[test]
fn a_placement_that_finds_its_run_does_not_wait() {
    let storage = storage();
    let mut builder = promise(&storage);
    let before = state(&storage, &builder);
    let funded = builder.place(&mut WorkBudget::new(builder.place_steps()));
    assert_eq!(
        funded.ok(),
        Some(false),
        "the whole volume holds the first extent"
    );
    assert_eq!(
        (builder.placed(), builder.waiting()),
        (1, false),
        "a placement that made progress does not wait"
    );
    assert!(builder.remaining() < before.2);
    drop(builder);
}
