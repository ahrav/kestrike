//! `storage::release` (`Storage::service`): while a park is counted, the retired pass
//! leaves the park pass's decision unspent, so the two passes are funded separately and neither starves
//! the other.
//!
//! Each test builds its own storage of 64 slots, so every slot is in bitmap word 0, the word both pass
//! cursors start in. Slots 2 to 41 are retired: a filling owner dropped with the pool gate free retires
//! its slot, and every such member returns when a pass visits it. One `Storage::service` call is then
//! funded with exactly `Storage::service_minimum` steps. Forty members are more than the whole of that
//! allowance could visit, which each test checks as a premise against the allowance left after the call
//! controls and the retired pass's two probes, at `SERVICE_PER_SLOT` steps a member.
//!
//! - `a_minimum_funded_call_decides_the_counted_park_while_retired_members_remain`: slot 1 is parked (a
//!   filling owner dropped while the pool gate is held), so one park is counted and the park pass reaches
//!   it with two probes from its cursor. The one call returns at least one retired member, leaves retired
//!   members behind with `budget_exhausted` set, and still decides the park: slot 1 is `Free`, its parked
//!   bit is clear and the pending-mark count is 0.
//! - `with_no_park_counted_the_call_returns_retired_members_and_decides_no_park`: the same steps without
//!   the park. No park is counted, so the park pass has nothing to decide: the call returns at least one
//!   retired member, leaves retired members behind with `budget_exhausted` set, and slot 1 stays `Free`
//!   with its bit clear and the pending-mark count at 0.
//!
//! Each test reads what it judges into a value, drops the storage, then asserts.

use super::ExtentReservation;
use super::budget::WorkBudget;
use super::owner::Storage;
use super::release::{RETIRED_PROBE, SERVICE_CONTROLS, SERVICE_PER_SLOT};
use super::service_tests::{parked_bit, pending_marks, state, storage_bodied};
use super::tables::SlotState;
use super::test_platform::TestPlatform;

const SLOTS: usize = 64;
/// The parked slot, in the bitmap word of the park pass's cursor.
const PARKED: usize = 1;
/// The first retired slot and the count of retired slots.
const FIRST_RETIRED: usize = 2;
const RETIRED: usize = 40;

/// A storage of [`SLOTS`] slots with a unit for every owner of the scene and the clean reserve.
fn storage() -> Storage<TestPlatform> {
    storage_bodied(SLOTS, SLOTS, 200)
}

/// A one-unit reservation claimed at `slot`.
fn reserve_at(storage: &Storage<TestPlatform>, slot: usize) -> ExtentReservation<'_, TestPlatform> {
    storage.live_pool().unwrap().claim_next(slot);
    let owner = storage
        .reserve(Some(8), Some(100), &mut WorkBudget::new(1 << 10))
        .unwrap();
    assert_eq!(
        owner.id().slot_index(),
        slot,
        "premise: the claim took the slot"
    );
    owner
}

/// The count of slots in the retired state.
fn retired_slots(storage: &Storage<TestPlatform>) -> usize {
    (0..SLOTS)
        .filter(|&slot| state(storage, slot) == SlotState::Retired)
        .count()
}

/// The retired and park pass cursors and the ledger's retired count, read under the pool gate.
fn cursors_and_retired(storage: &Storage<TestPlatform>) -> (usize, usize, usize) {
    let mut access = storage.live_pool().unwrap().lock().unwrap();
    let tables = access.tables();
    (
        tables.state.cursor_slot,
        tables.state.cursor_park,
        tables.state.ledger.retired,
    )
}

/// Retires [`RETIRED`] slots from [`FIRST_RETIRED`]: each filling owner is dropped with the pool gate
/// free. Checks that the scene holds more retired members than one minimum-funded call could visit and
/// that both pass cursors rest at slot 0.
fn retire_members(storage: &Storage<TestPlatform>) {
    for slot in FIRST_RETIRED..FIRST_RETIRED + RETIRED {
        drop(reserve_at(storage, slot));
        assert_eq!(
            state(storage, slot),
            SlotState::Retired,
            "premise: the dropped owner's slot is retired"
        );
    }
    assert_eq!(
        cursors_and_retired(storage),
        (0, 0, RETIRED),
        "premise: both cursors rest at slot 0 and the ledger counts every retired member"
    );
    let after_probes = storage.service_minimum() - SERVICE_CONTROLS - 2 * RETIRED_PROBE;
    assert!(
        RETIRED > after_probes / SERVICE_PER_SLOT,
        "premise: more retired members than the whole minimum allowance could visit"
    );
}

/// What one call funded with exactly the minimum showed.
#[derive(Debug, PartialEq, Eq)]
struct Observed {
    /// The retired members the call returned.
    retired_returned: usize,
    /// The retired members left after the call.
    retired_left: usize,
    /// The call's `budget_exhausted`.
    budget_exhausted: bool,
    /// The state of slot [`PARKED`], its parked bit and the pending-mark count after the call.
    park: (SlotState, bool, usize),
}

/// One `Storage::service` call with exactly `service_minimum()` steps.
fn minimum_funded_call(storage: &Storage<TestPlatform>) -> Observed {
    let before = retired_slots(storage);
    let report = storage
        .service(&mut WorkBudget::new(storage.service_minimum()))
        .unwrap();
    let retired_left = retired_slots(storage);
    Observed {
        retired_returned: before - retired_left,
        retired_left,
        budget_exhausted: report.budget_exhausted,
        park: (
            state(storage, PARKED),
            parked_bit(storage, PARKED),
            pending_marks(storage),
        ),
    }
}

/// The scene with the counted park: slot [`PARKED`] parked, then the retired members, then one call.
fn with_the_park_counted() -> Observed {
    let storage = storage();
    // A filling owner dropped while the pool gate is held parks its obligation.
    let owner = reserve_at(&storage, PARKED);
    let held = storage.live_pool().unwrap().lock().unwrap();
    drop(owner);
    drop(held);
    retire_members(&storage);
    assert_eq!(
        (
            state(&storage, PARKED),
            parked_bit(&storage, PARKED),
            pending_marks(&storage)
        ),
        (SlotState::Filling, true, 1),
        "premise: one park is counted, its slot still filling and its bit set"
    );
    minimum_funded_call(&storage)
}

/// The same scene with no park: the retired members, then one call.
fn with_no_park_counted() -> Observed {
    let storage = storage();
    retire_members(&storage);
    assert_eq!(
        (
            state(&storage, PARKED),
            parked_bit(&storage, PARKED),
            pending_marks(&storage)
        ),
        (SlotState::Free, false, 0),
        "premise: no park is counted"
    );
    minimum_funded_call(&storage)
}

#[test]
fn a_minimum_funded_call_decides_the_counted_park_while_retired_members_remain() {
    let observed = with_the_park_counted();
    assert_eq!(
        observed.park,
        (SlotState::Free, false, 0),
        "the retired pass left the park pass short of its decision: {observed:?}"
    );
    assert!(
        observed.retired_returned >= 1,
        "the hold-back starved the retired pass of its own decision: {observed:?}"
    );
    assert!(
        observed.retired_left >= 1 && observed.budget_exhausted,
        "retired members remain behind an exhausted allowance: {observed:?}"
    );
}

#[test]
fn with_no_park_counted_the_call_returns_retired_members_and_decides_no_park() {
    let observed = with_no_park_counted();
    assert_eq!(
        observed.park,
        (SlotState::Free, false, 0),
        "no park was counted and none is decided: {observed:?}"
    );
    assert!(
        observed.retired_returned >= 1,
        "the retired pass decided no member: {observed:?}"
    );
    assert!(
        observed.retired_left >= 1 && observed.budget_exhausted,
        "retired members remain behind an exhausted allowance: {observed:?}"
    );
}
