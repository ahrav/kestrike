//! A builder placement whose first pass finds no free run for its extent.
//!
//! The errors of `Builder::place` (`storage/builder.rs`): after `Reserve(TornDown)`,
//! `Reserve(BudgetExhausted)` and `Reserve(Gate)`, the call returns `Reserve(PayloadFull)` when the first
//! pass finds no free run for its extent: the root summary's longest run is shorter than the extent.
//!
//! The storage holds 82 units and admits a body of two extents. Two direct objects of 40 units around
//! a pinned one of 1 unit are reserved and the two outer ones cancelled, so the free set is the runs
//! (0, 40) and (41, 41): 81 free units, which cover the promise of a two-extent object, and no run
//! that holds a full extent.
//!
//! - `a_first_pass_with_no_run_for_its_extent_returns_payload_full`: the promise succeeds, and two
//!   funded `place` calls on the fresh builder each return `Err(Reserve(PayloadFull))`. After each the
//!   escrow, the free and claimable units, the slot ledger, the free runs, the arena, `remaining()`
//!   and `placed()` are what they were before the first call, and `waiting()` is true.
//! - `the_same_promise_places_once_the_pinned_unit_returned`: the counterpart. The same storage and the
//!   same promise, with the pinned unit returned before the first `place`, so the free set is one run
//!   of every unit: the one funded `place` returns `Ok(true)`, the object placed. A complete builder
//!   takes no second call, by the contract of `place`.
//!
//! Each test reads what it judges into plain values, ends the builder, the pin and the storage, and
//! asserts afterwards, premises first. The calls of
//! `place` are counted, never looped on a result.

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
/// Units of the storage: two runs of 40 around one pinned unit, and one more.
const UNITS: usize = 82;
/// The free runs the cancelled objects leave around the pinned unit.
const SHORT_RUNS: [(u64, u64); 2] = [(0, 40), (41, 41)];

/// A storage of `UNITS` units whose largest object has two extents.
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

#[unit_fixture]
/// The free runs, read under the gate.
fn free_runs(storage: &Storage<TestPlatform>) -> Vec<(u64, u64)> {
    let live = storage.live_pool().unwrap();
    let mut access = live.lock().unwrap();
    let mut tables = access.tables();
    tables.extents().free_set()
}

/// Everything a refused placement must leave alone, in words: the escrow, the free and the claimable
/// units, the slot ledger's free and filling counts, the free runs and the arena's free bytes, read
/// under the gate, then the builder's remaining charge and its placed extents.
fn state(storage: &Storage<TestPlatform>, builder: &Builder<'_, TestPlatform>) -> String {
    let live = storage.live_pool().unwrap();
    let mut access = live.lock().unwrap();
    let mut tables = access.tables();
    let ledger = tables.state.ledger;
    let tables_read = (
        live.telemetry().escrow(),
        tables.free_units(),
        super::reserve::claimable_units(&mut tables, live),
        ledger.free,
        ledger.filling,
        tables.extents().free_set(),
        tables.blocks().free_bytes(),
    );
    format!(
        "{tables_read:?} remaining {:?} placed {:?}",
        builder.remaining(),
        builder.placed()
    )
}

/// What one `place` call returned and left behind.
#[derive(Debug)]
struct Placed {
    result: Result<bool, PromiseError>,
    state: String,
    waiting: bool,
}

/// What a test saw of the storage, read before its fixtures ended.
#[derive(Debug)]
struct Seen {
    /// The free runs once the two outer objects were cancelled.
    short_runs: Vec<(u64, u64)>,
    /// The free runs when the builder was promised.
    runs_at_promise: Vec<(u64, u64)>,
    /// The promise's error, if it refused.
    refused_promise: Option<PromiseError>,
    /// The state before the first `place`, and whether the fresh builder was waiting.
    before: Option<(String, bool)>,
    /// The `place` calls, in order.
    calls: Vec<Placed>,
}

#[unit_fixture]
/// Builds the two short runs, optionally returns the pinned unit, promises a two-extent object and
/// calls `place` on it `calls` times with a funded budget.
fn placing(storage: &Storage<TestPlatform>, return_pin: bool, calls: usize) -> Seen {
    let first = direct(storage, 40);
    let pin = direct(storage, 1);
    let second = direct(storage, 40);
    first.cancel().unwrap();
    second.cancel().unwrap();
    let mut seen = Seen {
        short_runs: free_runs(storage),
        runs_at_promise: Vec::new(),
        refused_promise: None,
        before: None,
        calls: Vec::new(),
    };
    let mut pin = Some(pin);
    if return_pin {
        pin.take().unwrap().cancel().unwrap();
    }
    seen.runs_at_promise = free_runs(storage);
    match storage.promise(Some(0), Some(TWO), &mut budget()) {
        Ok(mut builder) => {
            seen.before = Some((state(storage, &builder), builder.waiting()));
            for _ in 0..calls {
                let result = builder.place(&mut budget());
                seen.calls.push(Placed {
                    result,
                    state: state(storage, &builder),
                    waiting: builder.waiting(),
                });
            }
            drop(builder);
        }
        Err(refused) => seen.refused_promise = Some(refused),
    }
    if let Some(pin) = pin {
        pin.cancel().unwrap();
    }
    seen
}

#[unit_fixture]
/// Runs `placing` on a fresh storage and ends the storage before the test judges.
fn case(return_pin: bool, calls: usize) -> Seen {
    let storage = storage();
    let seen = placing(&storage, return_pin, calls);
    drop(storage);
    seen
}

#[unit_fixture]
/// The premises both tests share: the two short runs formed and the promise succeeded.
fn premises(seen: &Seen) -> &(String, bool) {
    assert_eq!(
        seen.short_runs, SHORT_RUNS,
        "premise not formed: the cancelled objects left runs of 40 and 41 units around the pin"
    );
    assert_eq!(
        seen.refused_promise, None,
        "premise not formed: the free units cover the promise of a two-extent object"
    );
    seen.before
        .as_ref()
        .expect("premise not formed: the promise returned a builder")
}

/// With 81 free units in runs of 40 and 41, the first pass finds no run for a full extent: `place`
/// returns `Reserve(PayloadFull)`, on the first call and on the repeated one, changes nothing and
/// leaves the builder waiting.
#[test]
fn a_first_pass_with_no_run_for_its_extent_returns_payload_full() {
    let seen = case(false, 2);
    let (before, waiting_before) = premises(&seen);
    assert_eq!(
        seen.runs_at_promise, SHORT_RUNS,
        "premise not formed: no free run holds a full extent at the promise"
    );
    assert!(
        !waiting_before,
        "premise not formed: a fresh builder is not waiting"
    );
    for (call, placed) in seen.calls.iter().enumerate() {
        assert_eq!(
            placed.result,
            Err(PromiseError::Reserve(ReserveError::PayloadFull)),
            "place call {call} whose first pass finds no free run for its extent returns \
             Reserve(PayloadFull)"
        );
        assert_eq!(
            (&placed.state, placed.waiting),
            (before, true),
            "the refused place call {call} changes no table, escrow or placement and \
             leaves the builder waiting"
        );
    }
    assert_eq!(seen.calls.len(), 2, "both place calls ran");
}

/// The same promise on the same storage once the pinned unit returned: one run holds every unit, and
/// the one funded `place` returns `Ok(true)` with both extents placed.
#[test]
fn the_same_promise_places_once_the_pinned_unit_returned() {
    let seen = case(true, 1);
    let (before, _) = premises(&seen);
    assert_eq!(
        seen.runs_at_promise,
        [(0, UNITS as u64)],
        "premise not formed: the returned pin joined the runs into one of every unit"
    );
    let first = seen.calls.first().expect("the place call ran");
    assert_eq!(
        first.result,
        Ok(true),
        "a funded first pass that finds a run for each extent places the object"
    );
    assert_ne!(
        &first.state, before,
        "the placement took its extents from the free run"
    );
    assert!(!first.waiting, "a builder that placed is not waiting");
}
