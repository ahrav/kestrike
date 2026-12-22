//! The clean-reserve bound of a claim, at equality and one unit short.
//!
//! A claim of C charged units is refused `CleanReserve` when C exceeds the volume's free
//! units less the clean reserve R and the units U promised to builders. The check runs under the pool gate
//! before any slot or extent mutation, with the gate attempt and the update already spent, so the refusal
//! changes no slot, free set, extent or ledger. A claim therefore needs free >= C + R + U, equality passing.
//!
//! Each test runs every case of `CASES`: a small indexed `Storage` with a clean reserve of one or two units
//! and a claim that charges one unit or two. No builder holds a promise, so U is zero; the domain report's
//! `claimable_units` (free less R less U) gives the boundary each case starts from. One-unit reservations
//! are held until the claimable units reach the wanted count.
//!
//! - `a_claim_at_the_bound_passes_on_both_paths_and_leaves_the_reserve`: with `claimable_units == C`, that
//!   is free == C + R, `Storage::reserve` and a fill attempt's `reserve_storage` both claim C units and
//!   leave exactly R free.
//! - `a_claim_one_unit_past_the_bound_refuses_clean_reserve_on_both_paths_and_changes_nothing`: with
//!   `claimable_units == C - 1`, both paths refuse `CleanReserve`; the pool state with its slot ledger, the
//!   raw ledger, the free runs of the extent bitmap, the free-slot set and every slot word read as before;
//!   the direct claim and the fill's claim each debited one gate attempt, one update and nothing else.
//!
//! Each case's observations are copied into plain values and the storage is dropped before any of them is
//! asserted, so a failed assertion unwinds through no fixture.

use super::attempt_tests::{begin, service};
use super::budget::WorkCounters;
use super::clean_reserve_tests::{TWO_UNIT_BODY, admitted, budget, snapshot, storage_reserving};
use super::owner::Storage;
use super::publish_tests::{TRIES, key};
use super::reserve::ReserveError;
use super::test_platform::TestPlatform;
use super::writable::FillReserveError;

/// Metadata bytes of every claim, the count `clean_reserve_tests::admitted` admits a body with.
const METADATA: usize = 4;

/// One case: the volume's units, its clean reserve `R`, and the claim's body with the units `C` it charges.
#[derive(Debug, Clone, Copy)]
struct Case {
    units: usize,
    reserve: u64,
    body: usize,
    charged: u64,
}

const CASES: [Case; 4] = [
    Case {
        units: 4,
        reserve: 1,
        body: 1,
        charged: 1,
    },
    Case {
        units: 4,
        reserve: 1,
        body: TWO_UNIT_BODY,
        charged: 2,
    },
    Case {
        units: 5,
        reserve: 2,
        body: 1,
        charged: 1,
    },
    Case {
        units: 5,
        reserve: 2,
        body: TWO_UNIT_BODY,
        charged: 2,
    },
];

#[unit_fixture]
/// The domain's free units and claimable units, with the reserve the report carries.
fn domain(storage: &Storage<TestPlatform>) -> (u64, u64, u64) {
    let report = storage.domain_report().unwrap();
    (
        report.free_units,
        report.claimable_units,
        report.reserve_units,
    )
}

#[unit_fixture]
/// Holds one-unit reservations until `claimable` units are claimable.
fn hold_until(
    storage: &Storage<TestPlatform>,
    claimable: u64,
) -> Vec<super::ExtentReservation<'_, TestPlatform>> {
    let mut held = Vec::new();
    while domain(storage).1 > claimable {
        held.push(storage.reserve(Some(1), Some(1), &mut budget()).unwrap());
    }
    held
}

/// What a claim at the bound left on one path: the domain before it, the units it claimed or its refusal,
/// and the free units after it.
#[derive(Debug)]
struct AtBound<E> {
    before: (u64, u64, u64),
    claimed: Result<u64, E>,
    free_after: u64,
}

#[unit_fixture]
fn direct_at_bound(case: Case) -> AtBound<ReserveError> {
    let storage = storage_reserving(case.units, case.reserve);
    let held = hold_until(&storage, case.charged);
    let before = domain(&storage);
    let claim = storage.reserve(Some(METADATA), Some(case.body), &mut budget());
    let free_after = domain(&storage).0;
    let claimed = claim
        .as_ref()
        .map(|claim| u64::from(claim.locator().len_units()))
        .map_err(|&error| error);
    drop((claim, held));
    AtBound {
        before,
        claimed,
        free_after,
    }
}

#[unit_fixture]
fn fill_at_bound(case: Case) -> AtBound<FillReserveError> {
    let storage = storage_reserving(case.units, case.reserve);
    let held = hold_until(&storage, case.charged);
    let before = domain(&storage);
    let fill = begin(&storage, &key(1)).unwrap().reserve_storage(
        admitted(&storage, case.body),
        Some(METADATA),
        Some(case.body),
        TRIES,
        &mut budget(),
    );
    let free_after = domain(&storage).0;
    let claimed = match fill {
        Ok(fill) => {
            fill.abort();
            Ok(before.0 - free_after)
        }
        Err(error) => Err(error),
    };
    drop(held);
    AtBound {
        before,
        claimed,
        free_after,
    }
}

/// With free == C + R, both claim paths claim C units and leave exactly the reserve free.
#[test]
fn a_claim_at_the_bound_passes_on_both_paths_and_leaves_the_reserve() {
    for case in CASES {
        let Case {
            reserve, charged, ..
        } = case;
        let direct = direct_at_bound(case);
        assert_eq!(
            direct.before,
            (charged + reserve, charged, reserve),
            "premise: free == C + R and the report's claimable units are C: {case:?}"
        );
        assert_eq!(direct.claimed, Ok(charged), "equality passes: {case:?}");
        assert_eq!(
            direct.free_after, reserve,
            "the claim leaves R free: {case:?}"
        );

        let fill = fill_at_bound(case);
        assert_eq!(
            fill.before,
            (charged + reserve, charged, reserve),
            "premise: {case:?}"
        );
        assert_eq!(
            fill.claimed,
            Ok(charged),
            "equality passes for a fill: {case:?}"
        );
        assert_eq!(
            fill.free_after, reserve,
            "the fill's claim leaves R free: {case:?}"
        );
    }
}

/// What a claim one unit past the bound left: the domain before it, each path's answer, whether the
/// snapshot read equal after each, every counter of the budget each path's claim debited, and the fill
/// records the service released afterwards.
#[derive(Debug)]
struct PastBound {
    before: (u64, u64, u64),
    direct: Result<u64, ReserveError>,
    direct_unchanged: bool,
    direct_spent: WorkCounters,
    fill: Result<(), FillReserveError>,
    fill_unchanged: bool,
    fill_spent: WorkCounters,
    departed: usize,
}

#[unit_fixture]
fn past_bound(case: Case) -> PastBound {
    let storage = storage_reserving(case.units, case.reserve);
    let held = hold_until(&storage, case.charged - 1);
    let before = domain(&storage);

    let words = snapshot(&storage);
    let mut spent = budget();
    let claim = storage.reserve(Some(METADATA), Some(case.body), &mut spent);
    let direct_unchanged = snapshot(&storage) == words;
    let direct = claim
        .as_ref()
        .map(|claim| u64::from(claim.locator().len_units()))
        .map_err(|&error| error);
    drop(claim);
    let direct_spent = spent.counters();

    let attempt = begin(&storage, &key(2)).unwrap();
    let words = snapshot(&storage);
    let mut spent = budget();
    let fill = attempt.reserve_storage(
        admitted(&storage, case.body),
        Some(METADATA),
        Some(case.body),
        TRIES,
        &mut spent,
    );
    let fill_unchanged = snapshot(&storage) == words;
    let fill = fill.map(|fill| fill.abort());
    let fill_spent = spent.counters();
    let departed = service(&storage).released;
    drop(held);
    PastBound {
        before,
        direct,
        direct_unchanged,
        direct_spent,
        fill,
        fill_unchanged,
        fill_spent,
        departed,
    }
}

/// With free == C + R - 1, both claim paths refuse `CleanReserve` and nothing a claim could mutate
/// changed; on each path the refusal spent one gate attempt, one update and nothing else.
#[test]
fn a_claim_one_unit_past_the_bound_refuses_clean_reserve_on_both_paths_and_changes_nothing() {
    for case in CASES {
        let Case {
            reserve, charged, ..
        } = case;
        let seen = past_bound(case);
        // The gate attempt and the update that precede the check under the gate, and no visit, comparison
        // or hash.
        let refusal = WorkCounters {
            coordination_attempts: 1,
            updates: 1,
            ..WorkCounters::default()
        };
        assert_eq!(
            seen.before,
            (charged + reserve - 1, charged - 1, reserve),
            "premise: free == C + R - 1 and the report's claimable units are C - 1: {case:?}"
        );
        assert_eq!(
            seen.direct,
            Err(ReserveError::CleanReserve),
            "a direct claim past the bound refuses CleanReserve: {case:?}"
        );
        assert!(
            seen.direct_unchanged,
            "the refusal changes no slot, free set, extent or ledger: {case:?}"
        );
        assert_eq!(
            seen.direct_spent, refusal,
            "the refusal spent one gate attempt, one update and nothing else: {case:?}"
        );
        assert_eq!(
            seen.fill,
            Err(FillReserveError::CleanReserve),
            "a fill's claim past the bound refuses CleanReserve: {case:?}"
        );
        assert!(
            seen.fill_unchanged,
            "the fill's refusal changes no slot, free set, extent or ledger: {case:?}"
        );
        assert_eq!(
            seen.fill_spent, refusal,
            "the fill's refusal spent one gate attempt, one update and nothing else: {case:?}"
        );
        assert_eq!(
            seen.departed, 1,
            "the refused attempt's record departed: {case:?}"
        );
    }
}
