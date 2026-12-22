//! A one-call reservation of an object of several extents whose placement is refused aborts the placement.
//!
//! `FillAttempt::reserve_storage` promises the object and places its extents in one call. A budget that funds
//! the promise and one extent's `place_steps` but not the next, or the promise and less than one extent's
//! placement, refuses `BudgetExhausted`. After the refusal the pool's escrow holds no unit of the object,
//! budgeted service returns the placed extents, the block and the slot, so the ledger's free units are what
//! they were before the call, and the key's attempt record has departed: service frees it and a new attempt
//! of the same key is granted. The control runs the same call with an ample budget.

use super::attempt_tests::{begin, records, service};
use super::fill::{FillSerial, Record};
use super::geometry::EXTENT_PAYLOAD;
use super::owner::Storage;
use super::publish_tests::{TRIES, budget};
use super::sequence_write_tests::storage_admitting;
use super::test_platform::TestPlatform;
use super::writable_tests::admit;
use super::{BeginError, FillReserveError, WorkBudget};
use crate::index::Key;

const METADATA: usize = 24;
const EXTENTS: usize = 5;
/// Four full extents and a last one of 3,000 bytes, `METADATA` bytes of it metadata.
const BODY: usize = (EXTENTS - 1) * EXTENT_PAYLOAD as usize + 3000 - METADATA;
const KEY: Key = [2; 32];

/// The storage of `sequence_write_tests`' placement tests: 1,008 units, eight slots, one sequence arena root,
/// two fill records, and a largest object of `EXTENTS` extents.
fn storage() -> Storage<TestPlatform> {
    storage_admitting(64 * 16 - 16, EXTENTS)
}

/// What a placement of the object costs, measured on a storage of its own with the placement spread over calls.
struct Costs {
    /// Work steps the promise debits.
    promise: usize,
    /// Work steps that fund one extent's placement.
    steps: usize,
    /// Free bytes the ledger loses to one placed extent.
    one_extent: usize,
}

#[unit_fixture]
/// Promises the object under `KEY` on a fresh storage, then places with `steps + 2`, the budget that funds one pass.
/// Premises of every test below: the promise alone takes no free byte of the ledger, and that budget places
/// exactly one extent and leaves the placement incomplete.
fn costs() -> Costs {
    let storage = storage();
    let admitted = admit(&storage, METADATA, BODY);
    let free = || storage.pool_report().unwrap().ledger.unwrap().raw.free;
    let before = free();
    let mut funds = budget();
    let mut placing = begin(&storage, &KEY)
        .unwrap()
        .promise_storage(admitted, Some(METADATA), Some(BODY), &mut funds)
        .unwrap();
    let promise = budget().remaining() - funds.remaining();
    let promised = free();
    let steps = placing.place_steps();
    let complete = placing.place(&mut WorkBudget::new(steps + 2)).unwrap();
    let placed = placing.placed();
    let one_extent = before - free();
    placing.abort();
    assert_eq!(
        admitted.extents() as usize,
        EXTENTS,
        "premise: the object has several extents"
    );
    assert_eq!(
        promised, before,
        "premise: a promise takes no free byte of the ledger"
    );
    assert_eq!(
        (complete, placed),
        (false, 1),
        "premise: steps + 2 funds exactly one extent's placement"
    );
    assert!(
        one_extent > 0,
        "premise: a placed extent takes free bytes of the ledger"
    );
    Costs {
        promise,
        steps,
        one_extent,
    }
}

/// What one `reserve_storage` call under `KEY` with `funds` left behind on a fresh storage.
#[derive(Debug)]
struct Outcome {
    refusal: Option<FillReserveError>,
    /// The key's record before the reservation call, while the attempt holds it.
    held: Record,
    /// Free bytes of the ledger that the call took, read right after it returned.
    taken: usize,
    /// Slots in the filling state right after the call.
    filling: usize,
    /// The escrow right after the call.
    escrow: u64,
    /// The key's record right after the call.
    record: Record,
    /// Records the fill service released over the service rounds.
    released: usize,
    /// Whether the ledger's raw bytes and slot counts after service equal those before the call.
    restored: bool,
    /// The escrow after service.
    escrow_after: u64,
    /// The key's record after service.
    record_after: Record,
    /// The refusal of a new attempt of the key after service, `None` when it was granted.
    again: Option<BeginError>,
}

#[unit_fixture]
/// Begins `KEY`, makes the one reservation call with `funds`, reads the pool report and the fill table, runs four
/// rounds of fill service and budgeted pool service, and reads them again. A granted fill is held across the
/// reads and dropped last.
fn one_call(funds: usize) -> Outcome {
    let storage = storage();
    let admitted = admit(&storage, METADATA, BODY);
    let before = storage.pool_report().unwrap().ledger.unwrap();
    let attempt = begin(&storage, &KEY).unwrap();
    let held = records(&storage)[0];
    let reserved = attempt.reserve_storage(
        admitted,
        Some(METADATA),
        Some(BODY),
        TRIES,
        &mut WorkBudget::new(funds),
    );
    let report = storage.pool_report().unwrap();
    let ledger = report.ledger.unwrap();
    let record = records(&storage)[0];
    let mut released = 0;
    for _ in 0..4 {
        released += service(&storage).released;
        let _ = storage.service(&mut budget());
    }
    let after = storage.pool_report().unwrap();
    let after_ledger = after.ledger.unwrap();
    let record_after = records(&storage)[0];
    let again = begin(&storage, &KEY).err();
    Outcome {
        refusal: reserved.as_ref().err().copied(),
        held,
        taken: before.raw.free - ledger.raw.free,
        filling: ledger.slots.filling,
        escrow: report.escrow_units,
        record,
        released,
        restored: (after_ledger.raw, after_ledger.slots) == (before.raw, before.slots),
        escrow_after: after.escrow_units,
        record_after,
        again,
    }
}

/// The serial of the first attempt a fresh storage grants.
const FIRST: FillSerial = match FillSerial::new(1) {
    Some(serial) => serial,
    None => panic!("1 is an issuable serial"),
};
const HELD: Record = Record::Occupied {
    serial: FIRST,
    departed: false,
    revoked: false,
};
const DEPARTED: Record = Record::Occupied {
    serial: FIRST,
    departed: true,
    revoked: false,
};

/// A one-call reservation refused after the promise and one placed extent aborts the placement. The
/// unplaced charge is refunded at once, the record departs, and service returns the placed extent, the block and
/// the slot and frees the record, so the key begins again.
#[test]
fn a_reservation_refused_after_one_placed_extent_aborts_the_placement() {
    let costs = costs();
    let outcome = one_call(costs.promise + costs.steps + 2);
    assert_eq!(
        outcome.held, HELD,
        "premise: the attempt holds the key's record: {outcome:?}"
    );
    assert_eq!(
        outcome.refusal,
        Some(FillReserveError::BudgetExhausted),
        "premise: the budget refuses the placement: {outcome:?}"
    );
    assert_eq!(
        (outcome.taken, outcome.filling),
        (costs.one_extent, 1),
        "premise: the call placed exactly one extent in one filling slot before the refusal: {outcome:?}"
    );
    assert_eq!(
        outcome.escrow, 0,
        "the refusal refunds the unplaced charge: {outcome:?}"
    );
    assert_eq!(
        outcome.record, DEPARTED,
        "the refusal departs the attempt's record: {outcome:?}"
    );
    assert!(
        outcome.restored && outcome.escrow_after == 0,
        "service returns the placed extent, the block and the slot: {outcome:?}"
    );
    assert_eq!(
        (outcome.released, outcome.record_after, outcome.again),
        (1, Record::Free, None),
        "service frees the departed record and the key begins again: {outcome:?}"
    );
}

/// With nothing placed: a budget that funds the promise and one step less than an extent's placement
/// refuses before any extent is placed. The whole charge is refunded, the record departs, and service returns
/// the block and the slot.
#[test]
fn a_reservation_refused_before_any_placed_extent_aborts_the_placement() {
    let costs = costs();
    let outcome = one_call(costs.promise + costs.steps - 1);
    assert_eq!(
        outcome.held, HELD,
        "premise: the attempt holds the key's record: {outcome:?}"
    );
    assert_eq!(
        outcome.refusal,
        Some(FillReserveError::BudgetExhausted),
        "premise: the budget refuses the placement: {outcome:?}"
    );
    assert_eq!(
        outcome.taken, 0,
        "premise: the call placed no extent before the refusal: {outcome:?}"
    );
    assert_eq!(
        outcome.escrow, 0,
        "the refusal refunds the whole charge: {outcome:?}"
    );
    assert_eq!(
        outcome.record, DEPARTED,
        "the refusal departs the attempt's record: {outcome:?}"
    );
    assert!(
        outcome.restored && outcome.escrow_after == 0,
        "service returns the block and the slot: {outcome:?}"
    );
    assert_eq!(
        (outcome.released, outcome.record_after, outcome.again),
        (1, Record::Free, None),
        "service frees the departed record and the key begins again: {outcome:?}"
    );
}

/// The same steps without the refusal: an ample budget places every extent and reserves the fill. The record
/// stays held and undeparted, the extents stay placed through service, and the key admits no second attempt,
/// so the refund, the return and the departure above follow from the refusal.
#[test]
fn a_funded_one_call_reservation_keeps_its_extents_and_its_record() {
    let costs = costs();
    let outcome = one_call(1024);
    assert_eq!(
        outcome.held, HELD,
        "premise: the attempt holds the key's record: {outcome:?}"
    );
    assert_eq!(
        outcome.refusal, None,
        "premise: the ample budget reserves the fill: {outcome:?}"
    );
    assert!(
        outcome.taken > (EXTENTS - 1) * costs.one_extent && outcome.filling == 1,
        "the fill holds every extent in one filling slot: {outcome:?}"
    );
    assert_eq!(
        outcome.escrow, 0,
        "a complete placement leaves no unit in the escrow: {outcome:?}"
    );
    assert_eq!(
        (outcome.record, outcome.released, outcome.record_after),
        (HELD, 0, HELD),
        "the fill's record stays held through service: {outcome:?}"
    );
    assert!(
        !outcome.restored,
        "service returns nothing of a held fill: {outcome:?}"
    );
    assert_eq!(
        outcome.again,
        Some(BeginError::InProgress),
        "the key admits no second attempt while the fill is held: {outcome:?}"
    );
}
