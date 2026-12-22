//! A return of an extent that is empty, reaches past the volume or covers a free unit is refused, and the
//! bitmap, the summaries, the index, the placeable count and the ledger are unchanged.
//!
//! The scenario reserves four extents from an empty 32-unit volume, each with waste, and returns the second,
//! so units 2..5 and 10..32 are free and three extents stay held. Each test then calls
//! `ExtentAllocator::release` with locators of one kind: a zero-length locator, a locator that ends past the
//! payload's last unit, the extent already returned, and an extent that covers a held unit and a free one or
//! only free units. Every call must answer `Err(ExtentStateError::NotHeld)` and leave the root record (the
//! ledger, the placeable count, the index's root state), the space words (the bitmap and the summaries) and
//! the index nodes as they were; the scenario also compares the free set and the indexed runs as the test
//! helpers read them, and runs the module's `check`.
//!
//! For the second return and the extents over a free unit the scenario first shows, as a premise, that the
//! ledger's terms cover the call's phase, payload and waste, so the refusal is the held check's and not the
//! ledger's. The sibling returns each of the three held extents once: each call succeeds and the volume is
//! one free run again with a ledger whose payload is all free.

use super::super::budget::WorkBudget;
use super::super::device::IO_UNIT;
use super::allocator::ExtentStateError;
use super::allocator_tests::Tables;
use super::{
    ExtentAllocator, ExtentLocator, ExtentRoot, HeldPhase, LOCATOR_LEN_LIMIT, LOCATOR_START_LIMIT,
    RawPartition, RunNode,
};

/// Payload units of the volume.
const UNITS: u64 = 32;
const SLOTS: usize = 16;
/// The units and payload bytes of the four reservations, in order; each but the last leaves waste.
const EXTENTS: [(u32, usize); 4] = [(2, 5000), (3, 2 * IO_UNIT + 1), (4, 100), (1, IO_UNIT)];
/// Where the fit rule places them: each takes the low units of the one free run.
const PLACED: [(u64, u32); 4] = [(0, 2), (2, 3), (5, 4), (9, 1)];
/// The reservation the fixture returns before the refusals.
const RETURNED: usize = 1;
/// The free runs after that return.
const FREE: [(u64, u64); 2] = [(2, 3), (10, 22)];

/// Everything a refused return must leave unchanged.
#[derive(Debug, Clone, PartialEq, Eq)]
struct Snapshot {
    root: ExtentRoot,
    space: Vec<u64>,
    nodes: Vec<RunNode>,
    ledger: RawPartition,
    placeable: u64,
    drops: u64,
    free: Vec<(u64, u64)>,
    indexed: Vec<(u64, u64)>,
}

fn snapshot(allocator: &ExtentAllocator<'_>) -> Snapshot {
    Snapshot {
        root: *allocator.root,
        space: allocator.space.to_vec(),
        nodes: allocator.nodes.to_vec(),
        ledger: allocator.ledger(),
        placeable: allocator.placeable(),
        drops: allocator.drops(),
        free: allocator.free_set(),
        indexed: allocator.indexed_runs(),
    }
}

fn at(start: u64, len: u32) -> ExtentLocator {
    ExtentLocator::new(start, len).expect("inside the locator's limits")
}

/// The metadata units the fixture's tables were initialized with, read from the ledger.
fn metadata_units(allocator: &ExtentAllocator<'_>) -> u64 {
    (allocator.ledger().metadata / IO_UNIT) as u64
}

#[unit_fixture]
/// Reserves `EXTENTS` in order from an empty volume, returns the one at `RETURNED`, checks the premises and
/// hands the allocator and the four locators to `scenario`.
fn with_held(scenario: impl FnOnce(&mut ExtentAllocator<'_>, [ExtentLocator; 4])) {
    let mut tables = Tables::new(UNITS, SLOTS);
    let mut allocator = tables.init();
    let locators = EXTENTS.map(|(units, payload)| {
        let limit = allocator.bound_for(u64::from(units));
        let mut budget = WorkBudget::new(limit);
        allocator
            .reserve(units, payload, limit, &mut budget)
            .expect("premise: the reservation fits")
    });
    assert_eq!(
        locators.map(|locator| (locator.start_unit(), locator.len_units())),
        PLACED,
        "premise: the reservations lie one after the other from unit 0"
    );
    let (_, payload) = EXTENTS[RETURNED];
    assert_eq!(
        allocator.release(locators[RETURNED], HeldPhase::Reserved, payload),
        Ok(()),
        "premise: the first return of a held extent succeeds"
    );
    assert_eq!(
        allocator.free_set(),
        FREE,
        "premise: the returned extent and the volume's rest are free"
    );
    assert_eq!(allocator.drops(), 0, "premise: the index dropped no run");
    allocator.check(metadata_units(&allocator));
    scenario(&mut allocator, locators);
}

/// Calls `release` and asserts it answered `NotHeld` and changed nothing.
fn refused(
    allocator: &mut ExtentAllocator<'_>,
    locator: ExtentLocator,
    payload: usize,
    what: &str,
) {
    let before = snapshot(allocator);
    let answer = allocator.release(locator, HeldPhase::Reserved, payload);
    let after = snapshot(allocator);
    let named = (locator.start_unit(), locator.len_units(), payload);
    assert_eq!(
        answer,
        Err(ExtentStateError::NotHeld),
        "{what}: the return of {named:?} is refused NotHeld"
    );
    assert_eq!(
        after, before,
        "{what}: the refused return of {named:?} changed nothing"
    );
    allocator.check(metadata_units(allocator));
}

#[unit_fixture]
/// Premise of the held-check cases: the ledger's terms cover a return of `locator` with `payload` reserved
/// bytes, so the ledger would not refuse the call.
fn ledger_covers(allocator: &ExtentAllocator<'_>, locator: ExtentLocator, payload: usize) {
    let extent = locator.len_units() as usize * IO_UNIT;
    assert!(
        allocator
            .ledger()
            .release(HeldPhase::Reserved, extent, payload)
            .is_ok(),
        "premise: the ledger covers {payload} reserved bytes and the waste of {extent} bytes: {:?}",
        allocator.ledger()
    );
}

/// A zero-length locator is refused wherever it starts: on a held unit, on a free unit and at the volume's end.
#[test]
fn a_return_of_an_empty_extent_is_refused_and_changes_nothing() {
    with_held(|allocator, _| {
        for start in [0, 2, 5, 10, UNITS - 1, UNITS] {
            refused(allocator, at(start, 0), 0, "an empty extent");
        }
    });
}

/// A locator whose end lies past the payload's last unit is refused, whether it starts on a held unit, on a
/// free unit, at the volume's end or at the locator's limits.
#[test]
fn a_return_past_the_volume_is_refused_and_changes_nothing() {
    with_held(|allocator, _| {
        for (start, len) in [
            (9, UNITS as u32 - 8),
            (UNITS - 1, 2),
            (UNITS, 1),
            (0, UNITS as u32 + 1),
            (LOCATOR_START_LIMIT - 1, LOCATOR_LEN_LIMIT - 1),
        ] {
            refused(allocator, at(start, len), 0, "an extent past the volume");
        }
    });
}

/// The extent already returned is refused a second time, with the terms of its first return and with no
/// payload, both of which the ledger's terms cover.
#[test]
fn a_second_return_is_refused_and_changes_nothing() {
    with_held(|allocator, locators| {
        let again = locators[RETURNED];
        for payload in [EXTENTS[RETURNED].1, 0] {
            ledger_covers(allocator, again, payload);
            refused(allocator, again, payload, "an extent already returned");
        }
    });
}

/// An extent that covers a free unit is refused: one that starts on a held unit and reaches into free units,
/// one that starts on a free unit and ends on a held one, one with a free run in its middle, and one that
/// lies in free units only.
#[test]
fn a_return_that_covers_a_free_unit_is_refused_and_changes_nothing() {
    with_held(|allocator, locators| {
        for (start, len, payload) in [
            // The first held extent and the free unit after it, with that extent's payload.
            (0, 3, EXTENTS[0].1),
            (1, 2, 0),
            // The last free unit of the returned extent and the first unit of the held one after it.
            (4, 2, 0),
            // The last held extent and the free unit after it, with that extent's payload.
            (9, 2, EXTENTS[3].1),
            // Held units on both sides of the returned extent.
            (1, 5, EXTENTS[0].1 + EXTENTS[2].1),
            // Free units only: inside the returned extent, and never reserved.
            (3, 1, 0),
            (12, 4, 0),
            (UNITS - 1, 1, 0),
        ] {
            let locator = at(start, len);
            ledger_covers(allocator, locator, payload);
            refused(allocator, locator, payload, "an extent over a free unit");
        }
        // A held extent is still returned after the refusals.
        assert_eq!(
            allocator.release(locators[0], HeldPhase::Reserved, EXTENTS[0].1),
            Ok(()),
            "the first held extent returns once"
        );
        assert_eq!(allocator.free_set(), [(0, 5), (10, 22)]);
        allocator.check(metadata_units(allocator));
    });
}

/// The sibling: each held extent returns once and succeeds, and the volume is one free run again.
#[test]
fn each_held_extent_returns_once() {
    with_held(|allocator, locators| {
        let metadata = allocator.ledger().metadata;
        for index in [3, 0, 2] {
            let before = snapshot(allocator);
            assert_eq!(
                allocator.release(locators[index], HeldPhase::Reserved, EXTENTS[index].1),
                Ok(()),
                "the return of held extent {index} succeeds"
            );
            let after = snapshot(allocator);
            assert_eq!(
                after.ledger.free,
                before.ledger.free + EXTENTS[index].0 as usize * IO_UNIT,
                "the return of held extent {index} frees its units"
            );
            assert_ne!(after.space, before.space, "the return marks its units free");
            allocator.check(metadata_units(allocator));
        }
        assert_eq!(allocator.free_set(), [(0, UNITS)]);
        assert_eq!(allocator.indexed_runs(), [(0, UNITS)]);
        assert_eq!(
            allocator.ledger(),
            RawPartition::new(metadata, UNITS as usize * IO_UNIT),
            "the ledger's payload is all free"
        );
    });
}
