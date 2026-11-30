//! A length at or above `2^24 - 1` units saturates in
//! the key; the exact length comes from the summaries.
//!
//! The scenario builds a fresh volume of `2^24 + 2^13` units, which is one free run longer than `SATURATED`
//! (`2^24 - 1`) units, and takes three reservations from it: 8 units, `2^20` units and 100 units. The first
//! leaves a remainder that is still longer than `SATURATED`, the second and third leave one below it. Then it
//! returns the 100 units and the `2^20` units, which join the remainder back into a run longer than
//! `SATURATED`. Before the first call and after each call it reads the index keys (`index_keys` through
//! `key_run`), the free runs of the bitmap (`free_set`), the root summary's longest run and the placeable
//! count, and runs the module's own `indexed_runs` and `check`. The property holds when, at every point, the
//! one key carries the run's start with the smaller of its length and `SATURATED`, and the bitmap, the longest
//! run and the placeable count show the run's exact length: the units the volume began with less the units
//! held. A reservation that took the run's length from a saturated key would leave a remainder entry
//! `SATURATED - 8` units long over a free run of `2^24 + 2^13 - 8` units.
//!
//! The sibling runs the same calls on a volume of exactly `SATURATED` units. Its run's key carries
//! `SATURATED` too, and there the key's length is already the exact length, so the same readings hold with
//! no length beyond the key to recover.
//!
//! Each test computes its readings into plain values, lets the allocator's view go, and then asserts once, so
//! a failed check unwinds through no view.

use std::panic::{AssertUnwindSafe, catch_unwind};

use super::super::budget::WorkBudget;
use super::allocator_tests::Tables;
use super::index::{SATURATED, key_run};
use super::{ExtentAllocator, ExtentLocator, HeldPhase};

/// The metadata units `Tables::init` gives the allocator, which `check` takes back.
const METADATA_UNITS: u64 = 3;
/// A volume that starts as one free run `2^13 + 1` units longer than a key's length can say.
const LONG: u64 = (1 << 24) + (1 << 13);
/// The units of the three reservations, in order.
const REQUESTS: [u32; 3] = [8, 1 << 20, 100];

/// The allocator's state at one point of the history.
#[derive(Debug, Clone, PartialEq, Eq)]
struct Reading {
    /// The index keys as `(start, key length)`.
    keys: Vec<(u64, u64)>,
    /// The maximal free runs of the bitmap as `(start, length)`.
    free: Vec<(u64, u64)>,
    /// The root summary's longest free run.
    longest: u64,
    placeable: u64,
    /// `indexed_runs` equals `free_set` and `check` passes.
    sound: bool,
}

fn read(allocator: &ExtentAllocator<'_>) -> Reading {
    Reading {
        keys: allocator.index_keys().into_iter().map(key_run).collect(),
        free: allocator.free_set(),
        longest: allocator.longest_free_run(),
        placeable: allocator.placeable(),
        sound: catch_unwind(AssertUnwindSafe(|| {
            let agree = allocator.indexed_runs() == allocator.free_set();
            allocator.check(METADATA_UNITS);
            agree
        }))
        .unwrap_or(false),
    }
}

/// The reading of a volume whose only free run is `start..start + len` under the full-extent charge `charge`.
fn one_run(start: u64, len: u64, charge: u64) -> Reading {
    Reading {
        keys: vec![(start, len.min(SATURATED))],
        free: vec![(start, len)],
        longest: len,
        placeable: len / charge * charge,
        sound: true,
    }
}

/// What the history showed on a volume of some units.
#[derive(Debug, PartialEq, Eq)]
struct Seen {
    /// The start and length of each reservation, in order.
    taken: Vec<(u64, u32)>,
    /// The readings: the fresh volume, after each reservation, then after each of the two returns.
    readings: Vec<Reading>,
}

/// Runs the history on a fresh volume of `units` units and returns what it showed beside what the property
/// asks for.
fn history(units: u64) -> (Seen, Seen) {
    let mut tables = Tables::new(units, 64);
    let mut allocator = tables.init();
    let charge = allocator.root.charge;
    let mut held: Vec<ExtentLocator> = Vec::new();
    let mut readings = vec![read(&allocator)];
    for units in REQUESTS {
        let limit = allocator.bound_for(u64::from(units));
        let mut budget = WorkBudget::new(limit);
        let locator = allocator
            .reserve(units, 0, limit, &mut budget)
            .expect("the free run holds the request");
        held.push(locator);
        readings.push(read(&allocator));
    }
    let taken = held
        .iter()
        .map(|locator| (locator.start_unit(), locator.len_units()))
        .collect();
    for locator in held.drain(1..).rev() {
        allocator
            .release(locator, HeldPhase::Reserved, 0)
            .expect("the extent is held");
        readings.push(read(&allocator));
    }
    drop(tables);

    // Each reservation takes the low units of the one free run, and each return gives its units back to it.
    let [first, second, third] = REQUESTS.map(u64::from);
    let starts = [0, first, first + second];
    let rests = [
        units,
        units - first,
        units - first - second,
        units - first - second - third,
    ];
    let mut expected: Vec<Reading> = (0..4)
        .map(|taken| {
            let start = units - rests[taken];
            one_run(start, rests[taken], charge)
        })
        .collect();
    // The 100 units come back first: the `2^20` units still part them from the 8 units. Then the `2^20` units.
    expected.push(one_run(first + second, units - first - second, charge));
    expected.push(one_run(first, units - first, charge));
    let asked = Seen {
        taken: starts.into_iter().zip(REQUESTS).collect(),
        readings: expected,
    };
    (Seen { taken, readings }, asked)
}

#[test]
fn a_run_longer_than_the_saturated_length_keeps_its_exact_length_through_reservations() {
    let (seen, asked) = history(LONG);
    // The premises: the fresh run and the first remainder are longer than a key can say, and the
    // later remainders are not.
    assert!(LONG - u64::from(REQUESTS[0]) > SATURATED);
    assert!(LONG - u64::from(REQUESTS[0]) - u64::from(REQUESTS[1]) < SATURATED);
    assert_eq!(asked.readings[0].keys, [(0, SATURATED)]);
    assert_eq!(asked.readings[1].keys, [(8, SATURATED)]);
    assert_eq!(seen, asked);
}

#[test]
fn a_run_of_exactly_the_saturated_length_has_its_exact_length_in_the_key() {
    let (seen, asked) = history(SATURATED);
    assert_eq!(asked.readings[0].keys, [(0, SATURATED)]);
    assert_eq!(asked.readings[1].keys, [(8, SATURATED - 8)]);
    assert_eq!(seen, asked);
}
