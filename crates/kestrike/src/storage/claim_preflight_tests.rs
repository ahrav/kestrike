//! The extent allocator reserves its units by preflighting the largest extent's work bound plus one
//! give-back step and debiting the visits it made, and only then is the next incarnation installed and the
//! identity issued.
//!
//! Every run uses a five-unit, four-slot volume whose `alloc_search_words` equals the largest extent's
//! work bound, and asks `Storage::reserve` for the largest record, two units. Two volumes:
//!
//! - fresh, where a two-unit run fits;
//! - fragmented: one-unit objects hold units 1 and 3 and units 0, 2 and 4 are free, so the layout clears
//!   the clean reserve and no run fits. The search stops at the root summary, one visit.
//!
//! - The scenario gives the reservation `Storage::reserve_minimum() - 1` steps on each volume. After the
//!   gate attempt, the update and the slot take, the budget holds the search's bound and lacks the
//!   give-back's step. The reservation must refuse `BudgetExhausted` with the budget spent and both ledgers
//!   as they were, and the next funded claim must take the same slot at the same incarnation.
//! - The sibling gives the same reservation the exact minimum. It reserves on the fresh volume and refuses
//!   `PayloadFull` on the fragmented one, with the take, the search's visits and the give-back paid.
//!
//! Each run collects what it saw into plain values and lets the storage go before the test asserts. Only the
//! premises of `fragmented` are asserted while the storage and its reservations are live.

use super::allocation::{AllocationId, ExtentReservation};
use super::budget::WorkBudget;
use super::config::StorageConfig;
use super::extent::RawPartition;
use super::layout::IO_UNIT;
use super::ledger::SlotPartition;
use super::owner::Storage;
use super::placement::PlacementConfig;
use super::reserve::ReserveError;
use super::test_platform::TestPlatform;

const PAGE: usize = 4096;
const SLOTS: usize = 4;
const UNITS: usize = 5;

/// The largest record's body: with 64 bytes of metadata, two units.
const BODY_CAP: usize = IO_UNIT + IO_UNIT / 2;

/// Visits the first search of a fresh volume makes: the root summary, the one indexed run and the bitmap word of the only chunk.
const FIRST_WORK: usize = 3;

/// What one run saw.
#[derive(Debug)]
struct Seen {
    /// `alloc_search_words` and the largest extent's work bound, from the pool report.
    bounds: (usize, usize),
    /// `Storage::reserve_minimum`.
    minimum: usize,
    /// Why the reservation was refused, or `None` when it reserved.
    refused: Option<ReserveError>,
    /// Steps the reservation's budget had left.
    remaining: usize,
    /// Visits the reservation's budget counted.
    visits: usize,
    /// Whether both ledgers read after the reservation as before it.
    ledgers_kept: bool,
    /// The slot and incarnation the volume's next claim is due: the fresh volume's first, or the slot the fragmenting freed first at its next incarnation.
    due: (usize, u32),
    /// The slot and incarnation of the reservation when it reserved, else of a funded one-unit claim made after the refusal.
    claimed: Option<(usize, u32)>,
}

fn storage() -> Storage<TestPlatform> {
    let config = StorageConfig {
        page_size: PAGE,
        engine_budget: 1 << 24,
        body_cap: BODY_CAP,
        metadata_cap: Some(64),
        lease_limit: 1024,
        object_rights: 64,
        reader_limit: 4,
        volume: crate::storage::test_volume(UNITS * IO_UNIT, SLOTS),
    };
    Storage::initialize(
        &config.validate().unwrap(),
        &PlacementConfig { control_home: 0 },
        TestPlatform::heap(PAGE),
    )
    .unwrap()
}

fn partition(storage: &Storage<TestPlatform>) -> (RawPartition, SlotPartition) {
    let ledger = storage.pool_report().unwrap().ledger.unwrap();
    (ledger.raw, ledger.slots)
}

fn funded(storage: &Storage<TestPlatform>) -> WorkBudget {
    WorkBudget::new(storage.reserve_minimum())
}

/// Holds one-unit objects at units 1 and 3 and frees units 0, 2 and 4. Returns the two holders and the identity of the slot the next claim takes.
fn fragmented(
    storage: &Storage<TestPlatform>,
) -> (
    ExtentReservation<'_, TestPlatform>,
    ExtentReservation<'_, TestPlatform>,
    AllocationId,
) {
    let mut held: Vec<_> = (0..4)
        .map(|_| {
            storage
                .reserve(Some(1), Some(1), &mut funded(storage))
                .unwrap()
        })
        .collect();
    let starts: Vec<_> = held.iter().map(|a| a.locator().start_unit()).collect();
    assert_eq!(
        starts,
        [0, 1, 2, 3],
        "premise: one-unit objects fill units 0 to 3"
    );
    let third = held.remove(2);
    let first = held.remove(0);
    let head = first.id();
    assert_eq!(first.cancel(), Ok(()));
    assert_eq!(third.cancel(), Ok(()));
    assert_eq!(
        partition(storage).0.free,
        3 * IO_UNIT,
        "premise: three free units in three runs"
    );
    let last = held.pop().unwrap();
    (held.pop().unwrap(), last, head)
}

fn id_of(id: AllocationId) -> (usize, u32) {
    (id.slot_index(), id.incarnation())
}

/// Reserves the largest record on a fresh or a fragmented volume with the minimum less `short` steps.
fn run(fragment: bool, short: usize) -> Seen {
    let storage = storage();
    let holders = fragment.then(|| fragmented(&storage));
    let due = match &holders {
        Some((_, _, head)) => (head.slot_index(), head.incarnation() + 1),
        None => (0, 1),
    };
    let report = storage.pool_report().unwrap();
    let minimum = storage.reserve_minimum();
    let before = partition(&storage);
    let mut budget = WorkBudget::new(minimum - short);
    let outcome = storage.reserve(Some(64), Some(BODY_CAP), &mut budget);
    let ledgers_kept = partition(&storage) == before;
    let (refused, claimed) = match &outcome {
        Ok(reservation) => (None, Some(id_of(reservation.id()))),
        Err(refusal) => {
            let next = storage.reserve(Some(1), Some(1), &mut funded(&storage));
            (Some(*refusal), next.ok().map(|next| id_of(next.id())))
        }
    };
    drop(outcome);
    drop(holders);
    Seen {
        bounds: (report.alloc_search_words, report.extent_bound),
        minimum,
        refused,
        remaining: budget.remaining(),
        visits: budget.counters().visits,
        ledgers_kept,
        due,
        claimed,
    }
}

#[unit_fixture]
/// Asserts the premises both volumes share.
fn premises(seen: &Seen) {
    assert_eq!(
        seen.bounds.0, seen.bounds.1,
        "premise: alloc_search_words equals the largest extent's work bound: {seen:?}"
    );
    assert_eq!(
        seen.minimum,
        seen.bounds.0 + 4,
        "premise: the minimum is the gate attempt, the update, the take, the search bound and the give-back: {seen:?}"
    );
}

#[unit_fixture]
/// Asserts that a reservation one step short refused before its search ran and gave its slot back.
fn refused_unsearched(seen: &Seen, volume: &str) {
    premises(seen);
    assert_eq!(
        (seen.refused, seen.remaining),
        (Some(ReserveError::BudgetExhausted), 0),
        "on the {volume} volume a claim one step short of the search bound plus the give-back refuses BudgetExhausted with the budget spent: {seen:?}"
    );
    assert!(
        seen.ledgers_kept,
        "the refused claim on the {volume} volume leaves both ledgers unchanged: {seen:?}"
    );
    assert_eq!(
        seen.claimed,
        Some(seen.due),
        "the refused claim on the {volume} volume put its slot back with no incarnation installed: {seen:?}"
    );
}

#[test]
fn one_step_short_refuses_before_the_search_where_a_run_fits() {
    refused_unsearched(&run(false, 1), "fresh");
}

#[test]
fn one_step_short_refuses_before_the_search_where_no_run_fits() {
    refused_unsearched(&run(true, 1), "fragmented");
}

#[test]
fn the_exact_minimum_reserves_where_a_run_fits() {
    let seen = run(false, 0);
    premises(&seen);
    assert_eq!(
        (seen.refused, seen.claimed),
        (None, Some(seen.due)),
        "the exact minimum reserves and installs the slot's next incarnation: {seen:?}"
    );
    assert_eq!(
        (seen.visits, seen.remaining),
        (1 + FIRST_WORK, seen.minimum - 3 - FIRST_WORK),
        "the claim debits the take and the visits its search made and keeps the give-back's step: {seen:?}"
    );
}

#[test]
fn the_exact_minimum_refuses_payload_full_where_no_run_fits() {
    let seen = run(true, 0);
    premises(&seen);
    assert_eq!(
        seen.refused,
        Some(ReserveError::PayloadFull),
        "with the search and the give-back funded, no fit refuses PayloadFull: {seen:?}"
    );
    assert_eq!(
        (seen.visits, seen.remaining),
        (3, seen.minimum - 5),
        "the take, the root summary and the give-back are paid: {seen:?}"
    );
    assert!(
        seen.ledgers_kept && seen.claimed == Some(seen.due),
        "the refused claim leaves both ledgers unchanged and its slot free at the same incarnation: {seen:?}"
    );
}
