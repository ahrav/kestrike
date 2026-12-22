//! An extent run reservation whose budget holds fewer steps than its work limit refuses
//! `BudgetExhausted` with the budget, the tables and the ledger unchanged, and a request no free run
//! holds refuses `NoFit` with the free set unchanged.
//!
//! Each test builds an allocator over a 64-unit volume with two extents held and a gap between
//! them (`allocator_tests::fragment`), so the free set has two runs. A refusal must leave
//! `allocator_tests::snapshot` unchanged: the root record (ledger, placeable count, index heads), the
//! space words, which hold the free set, and the index nodes.
//!
//! `allocator_tests::a_budget_one_visit_short_refuses_and_changes_nothing` holds the single `reserve`
//! for two units with a budget one step below its limit, on this volume as its second case.
//!
//! - `an_unfunded_reserve_run_changes_nothing`: `reserve_run` for three extents of two units, and for two
//!   extents with a tail, each with a budget one step below its limit.
//! - `a_request_past_the_longest_free_run_refuses_no_fit`: a funded request one unit longer than the
//!   longest free run, and then the longest run itself, which fits.
//! - `a_funded_reserve_places_exactly_the_extent`: the sibling of that single `reserve`. The same call
//!   with the budget at the limit places the extent, and the free set and the ledger change by exactly
//!   that extent.

use std::collections::BTreeSet;

use super::super::budget::WorkBudget;
use super::super::device::IO_UNIT;
use super::allocator_tests::{Tables, fragment, snapshot};
use super::{ExtentRefusal, RawPartition};

/// The metadata units `Tables::init` gives the volume.
const METADATA_UNITS: u64 = 3;

/// Payload bytes of each extent the tests ask for: less than its units hold, so a placement moves both
/// the ledger's reserved term and its waste.
const PAYLOAD: usize = 100;

#[unit_fixture]
/// The free units of `runs`, one entry per unit.
fn units_of(runs: &[(u64, u64)]) -> BTreeSet<u64> {
    runs.iter()
        .flat_map(|&(start, len)| start..start + len)
        .collect()
}

#[test]
fn an_unfunded_reserve_run_changes_nothing() {
    let mut tables = Tables::new(64, 32);
    let mut allocator = tables.init();
    fragment(&mut allocator);
    let before = snapshot(&allocator);
    for (count, tail) in [(3, None), (2, Some((3, PAYLOAD)))] {
        let span = 2 * u64::from(count) + tail.map_or(0, |(units, _)| u64::from(units));
        let limit = allocator.bound_for(span)
            + tail.map_or(0, |(units, _)| allocator.bound_for(u64::from(units)));
        let mut budget = WorkBudget::new(limit - 1);
        let unspent = budget;
        let refused = allocator
            .reserve_run(2, count, PAYLOAD, tail, limit, &mut budget)
            .map(|run| (run.first, run.taken, run.tail));
        let after = snapshot(&allocator);
        assert_eq!(
            refused,
            Err(ExtentRefusal::BudgetExhausted),
            "{count} {tail:?}"
        );
        assert_eq!(budget, unspent, "the budget is unchanged: {count} {tail:?}");
        assert_eq!(budget.remaining(), limit - 1, "{count} {tail:?}");
        assert_eq!(budget.counters(), unspent.counters(), "{count} {tail:?}");
        assert_eq!(
            after, before,
            "the tables, the free set and the ledger are unchanged: {count} {tail:?}"
        );
        allocator.check(METADATA_UNITS);
    }
}

#[test]
fn a_request_past_the_longest_free_run_refuses_no_fit() {
    let mut tables = Tables::new(64, 32);
    let mut allocator = tables.init();
    fragment(&mut allocator);
    let before = snapshot(&allocator);
    let longest = allocator
        .free_set()
        .iter()
        .map(|run| run.1)
        .max()
        .expect("a free run");
    let units = u32::try_from(longest + 1).expect("a short volume");
    let limit = allocator.bound_for(u64::from(units));
    let mut budget = WorkBudget::new(limit);
    let refused = allocator.reserve(units, PAYLOAD, limit, &mut budget);
    let after = snapshot(&allocator);
    assert_eq!(refused, Err(ExtentRefusal::NoFit { units }));
    assert_eq!(
        after, before,
        "the tables, the free set and the ledger are unchanged"
    );
    allocator.check(METADATA_UNITS);
    // The longest run itself still fits, so the refusal was of the one unit more.
    let fits = u32::try_from(longest).expect("a short volume");
    let limit = allocator.bound_for(longest);
    let mut budget = WorkBudget::new(limit);
    assert!(allocator.reserve(fits, PAYLOAD, limit, &mut budget).is_ok());
    allocator.check(METADATA_UNITS);
}

#[test]
fn a_funded_reserve_places_exactly_the_extent() {
    let mut tables = Tables::new(64, 32);
    let mut allocator = tables.init();
    fragment(&mut allocator);
    let free_before = units_of(&allocator.free_set());
    let ledger_before = allocator.ledger();
    let limit = allocator.bound_for(2);
    let mut budget = WorkBudget::new(limit);
    let placed = allocator.reserve(2, PAYLOAD, limit, &mut budget);
    let free_after = units_of(&allocator.free_set());
    let ledger_after = allocator.ledger();
    let visits = allocator.visits();
    allocator.check(METADATA_UNITS);
    let locator = placed.expect("a funded request that fits");
    assert_eq!(locator.len_units(), 2);
    assert_eq!(
        budget.counters().visits,
        visits,
        "the debit is the counted visits"
    );
    let extent: BTreeSet<u64> = (locator.start_unit()..locator.start_unit() + 2).collect();
    assert!(
        extent.is_subset(&free_before),
        "the extent was free: {locator:?}"
    );
    assert_eq!(
        free_after,
        &free_before - &extent,
        "the free set lost exactly the extent"
    );
    assert_eq!(
        ledger_after,
        RawPartition {
            free: ledger_before.free - 2 * IO_UNIT,
            reserved: ledger_before.reserved + PAYLOAD,
            waste: ledger_before.waste + 2 * IO_UNIT - PAYLOAD,
            ..ledger_before
        },
        "the ledger moved exactly the extent from free to reserved and waste"
    );
}
