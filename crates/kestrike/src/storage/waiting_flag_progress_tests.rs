//! The waiting flag of a builder whose placement makes progress.
//!
//! A placement that makes progress clears a waiting
//! builder's flag, and one whose later pass finds no free run leaves it clear; either cancel and the drop
//! of a waiting builder refund its remaining charge once.
//!
//! Each test builds its own storage: `units` I/O units, six slots, one arena root. A direct reservation of
//! one unit (a pin) splits the free units into runs, and its cancel is the return that joins them. A full
//! extent takes 63 units, which the premise FULL_EXTENT checks through the free set.
//!
//! - `progress_clears_the_flag_of_a_waiting_builder`: free runs of 40 and 41 units refuse a two-extent
//!   builder `PayloadFull` and `waiting()` reads true. The pin's cancel joins the runs. A `place` funded for
//!   one placement then places one extent, and a `retry` on a second storage places both; `waiting()`
//!   reads false after each.
//! - `a_later_pass_without_a_run_leaves_the_flag_clear`: free runs of 62, 62 and 11 units refuse a
//!   three-extent builder, which waits. The first pin's cancel joins the 62-unit runs into one of 125
//!   units, which holds one full extent and not two. The next `place` returns Ok(false) with one extent
//!   placed: its first pass placed and its later pass found no run. `waiting()` reads false. A second
//!   `place` then refuses `PayloadFull` and sets the flag again, which shows the later pass had no run.
//! - `a_placement_of_a_builder_that_never_waited_leaves_the_flag_clear`: the counterpart without the wait. The
//!   same 125-, 11-unit layout from the start: the first `place` returns Ok(false) with one extent placed
//!   and `waiting()` false before and after.
//! - `each_cut_of_a_waiting_builder_refunds_its_remaining_charge_once`: a waiting builder ends by a cancel
//!   with the gate free, a cancel with the gate held, and a drop. Before the cut the escrow equals the
//!   builder's remaining charge; after it the escrow is zero and stays zero through service.

use super::budget::WorkBudget;
use super::builder::{Builder, PromiseError};
use super::builder_tests::budget;
use super::config::StorageConfig;
use super::geometry::EXTENT_PAYLOAD;
use super::layout::IO_UNIT;
use super::owner::Storage;
use super::placement::PlacementConfig;
use super::reserve::ReserveError;
use super::test_platform::TestPlatform;

/// The rule these tests judge through.
const STILL_WAITING: &str = "a placement that made progress left the builder's waiting flag set";

/// The body of a two-extent object.
const TWO: usize = EXTENT_PAYLOAD as usize + 1000;
/// The body of a three-extent object.
const THREE: usize = 2 * EXTENT_PAYLOAD as usize + 1000;
const SLOTS: usize = 6;
/// The units of a full extent.
const FULL: u64 = 63;

type Pin<'s> = super::ExtentReservation<'s, TestPlatform>;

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
    storage
        .promise(Some(0), Some(body), &mut budget())
        .expect("premise: the free units hold the promise")
}

/// A direct object of `units` units.
fn direct(storage: &Storage<TestPlatform>, units: usize) -> Pin<'_> {
    storage
        .reserve(Some(0), Some(units * IO_UNIT - 2048), &mut budget())
        .expect("premise: the direct reservation is admitted")
}

#[unit_fixture]
/// The free runs as (first unit, units), read under the gate.
fn free_runs(storage: &Storage<TestPlatform>) -> Vec<(u64, u64)> {
    let live = storage.live_pool().unwrap();
    let mut access = live.lock().unwrap();
    let mut tables = access.tables();
    tables.extents().free_set()
}

#[unit_fixture]
fn escrow(storage: &Storage<TestPlatform>) -> u64 {
    storage.live_pool().unwrap().telemetry().escrow()
}

#[unit_fixture]
/// Leaves free runs of 40 and 41 units around the returned pin, on a storage of 82 units.
fn two_short_runs(storage: &Storage<TestPlatform>) -> Pin<'_> {
    let first = direct(storage, 40);
    let pin = direct(storage, 1);
    let second = direct(storage, 40);
    first.cancel().unwrap();
    second.cancel().unwrap();
    assert_eq!(
        free_runs(storage),
        [(0, 40), (41, 41)],
        "premise: two runs, each below a full extent"
    );
    pin
}

#[unit_fixture]
/// On a storage of 137 units, leaves free runs of 62, 62 and 11 units around two pins, and returns the
/// pin between the 62-unit runs and the pin before the 11-unit run.
fn three_short_runs(storage: &Storage<TestPlatform>) -> (Pin<'_>, Pin<'_>) {
    let first = direct(storage, 62);
    let pin = direct(storage, 1);
    let second = direct(storage, 62);
    let wall = direct(storage, 1);
    // The last unit stays free as the clean reserve; the cancel joins it to the third run.
    let third = direct(storage, 10);
    for claimed in [first, second, third] {
        claimed.cancel().unwrap();
    }
    assert_eq!(
        free_runs(storage),
        [(0, 62), (63, 62), (126, 11)],
        "premise: three runs, each below a full extent"
    );
    (pin, wall)
}

#[unit_fixture]
/// The premise that the builder waits: a placement refused for no run and `waiting()` reads true.
fn refused_and_waiting(builder: &mut Builder<'_, TestPlatform>) {
    assert_eq!(
        builder.place(&mut budget()).err(),
        Some(PromiseError::Reserve(ReserveError::PayloadFull)),
        "premise: no free run holds the builder's next extent"
    );
    assert!(
        builder.waiting(),
        "premise: the no-run refusal set the waiting flag"
    );
}

#[test]
fn progress_clears_the_flag_of_a_waiting_builder() {
    // The next call is `place`, funded for one placement.
    let storage = storage(82, TWO);
    let pin = two_short_runs(&storage);
    let mut builder = promise(&storage, TWO);
    assert!(!builder.waiting(), "a fresh builder does not wait");
    refused_and_waiting(&mut builder);
    pin.cancel().unwrap();
    assert_eq!(
        free_runs(&storage),
        [(0, 82)],
        "premise: the return joined a run that holds the next extent"
    );
    let mut one = WorkBudget::new(builder.place_steps());
    let complete = builder
        .place(&mut one)
        .expect("premise: the placement finds a run");
    assert_eq!(
        (complete, builder.placed()),
        (false, 1),
        "premise: the placement placed one extent of two"
    );
    assert_eq!(
        free_runs(&storage),
        [(FULL, 82 - FULL)],
        "premise FULL_EXTENT: a full extent takes 63 units"
    );
    assert!(!builder.waiting(), "{STILL_WAITING} (place)");
    builder.cancel();

    // The next call is `retry`, funded for the whole object.
    let storage = self::storage(82, TWO);
    let pin = two_short_runs(&storage);
    let mut builder = promise(&storage, TWO);
    refused_and_waiting(&mut builder);
    pin.cancel().unwrap();
    let complete = builder
        .retry(&mut budget())
        .expect("premise: the retry finds a run");
    assert!(
        complete && builder.placed() == 2,
        "premise: the retry placed both extents"
    );
    assert!(!builder.waiting(), "{STILL_WAITING} (retry)");
    builder.cancel();
}

#[test]
fn a_later_pass_without_a_run_leaves_the_flag_clear() {
    let storage = storage(137, THREE);
    let (pin, wall) = three_short_runs(&storage);
    let mut builder = promise(&storage, THREE);
    let charge = builder.remaining();
    refused_and_waiting(&mut builder);
    assert_eq!(
        (builder.placed(), builder.remaining()),
        (0, charge),
        "premise: the refusal placed nothing"
    );
    pin.cancel().unwrap();
    assert_eq!(
        free_runs(&storage),
        [(0, 125), (126, 11)],
        "premise: the return joined a run that holds one full extent and not two"
    );

    let complete = builder
        .place(&mut budget())
        .expect("a placement whose first pass places returns Ok");
    assert_eq!(
        (complete, builder.placed(), builder.remaining()),
        (false, 1, charge - FULL),
        "the first pass placed one extent and the later pass found no run"
    );
    assert_eq!(free_runs(&storage), [(FULL, 125 - FULL), (126, 11)]);
    assert!(
        !builder.waiting(),
        "{STILL_WAITING} (later pass without a run)"
    );
    assert_eq!(
        escrow(&storage),
        builder.remaining(),
        "the escrow is the builder's remaining charge"
    );

    // The later pass had no run: the next placement refuses and the builder waits again.
    refused_and_waiting(&mut builder);
    wall.cancel().unwrap();
    assert!(
        builder.place(&mut budget()).unwrap(),
        "the second return opens a run for the rest"
    );
    assert_eq!((builder.placed(), builder.remaining()), (3, 0));
    assert!(!builder.waiting(), "{STILL_WAITING} (completion)");
    builder.cancel();
}

#[test]
fn a_placement_of_a_builder_that_never_waited_leaves_the_flag_clear() {
    let storage = storage(137, THREE);
    let (pin, _wall) = three_short_runs(&storage);
    pin.cancel().unwrap();
    assert_eq!(free_runs(&storage), [(0, 125), (126, 11)]);
    let mut builder = promise(&storage, THREE);
    let charge = builder.remaining();
    assert!(!builder.waiting());
    let complete = builder
        .place(&mut budget())
        .expect("a placement whose first pass places returns Ok");
    assert_eq!(
        (complete, builder.placed(), builder.remaining()),
        (false, 1, charge - FULL),
        "the first pass placed one extent and the later pass found no run"
    );
    assert!(
        !builder.waiting(),
        "a later pass that finds no run leaves the flag clear"
    );
    builder.cancel();
}

#[derive(Clone, Copy, Debug)]
enum Cut {
    Cancel,
    CancelBusy,
    Drop,
}

#[test]
fn each_cut_of_a_waiting_builder_refunds_its_remaining_charge_once() {
    for cut in [Cut::Cancel, Cut::CancelBusy, Cut::Drop] {
        let storage = storage(82, TWO);
        let pin = two_short_runs(&storage);
        let mut builder = promise(&storage, TWO);
        refused_and_waiting(&mut builder);
        let charge = builder.remaining();
        assert!(charge > 0, "{cut:?}: premise: the builder holds a charge");
        assert_eq!(
            escrow(&storage),
            charge,
            "{cut:?}: premise: the escrow is the waiting builder's remaining charge"
        );
        match cut {
            Cut::Cancel => {
                builder.cancel();
            }
            Cut::CancelBusy => {
                let live = storage.live_pool().unwrap();
                let held = live.lock().unwrap();
                builder.cancel();
                assert_eq!(
                    escrow(&storage),
                    0,
                    "{cut:?}: the charge refunds without the gate"
                );
                drop(held);
            }
            Cut::Drop => drop(builder),
        }
        assert_eq!(
            escrow(&storage),
            0,
            "{cut:?}: the cut lowers the escrow by the remaining charge"
        );
        for _ in 0..4 {
            let report = storage.service(&mut budget()).unwrap();
            if report.partial == 0 && report.serviced == 0 {
                break;
            }
        }
        assert_eq!(
            escrow(&storage),
            0,
            "{cut:?}: service refunds nothing a second time"
        );
        assert_eq!(
            free_runs(&storage),
            [(0, 40), (41, 41)],
            "{cut:?}: the cut returned no unit the builder never placed"
        );
        pin.cancel().unwrap();
        assert_eq!(free_runs(&storage), [(0, 82)], "{cut:?}");
    }
}
