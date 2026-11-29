//! A service pass that cannot fund the member it found stops with its cursor on that member, which is left
//! untouched. A member is funded only with its `SERVICE_PER_SLOT` bundle and its return work, the largest
//! record's extent work bound, together (`PassCohort::member`, `Walk::work`).
//!
//! Each test builds its own storage of `3 * GROUP_SLOTS + 10` slots, as `storage::service_tests` builds
//! one, with one retired member (a filling owner dropped with the pool gate free) and one counted park at
//! slot 1 (a filling owner dropped while the gate is held). The park makes the retired pass hold back the
//! park pass's decision, two parked probes, a slot bundle and a visit bound, so an allowance at or above
//! `service_minimum` can still fall short at the retired member. The allowance is
//! `SERVICE_CONTROLS + probes * RETIRED_PROBE + held back + room`, where `probes` is the number of
//! summary and bitmap words the retired pass reads from slot 0 to the member, and `room` is what the pass
//! has left in front of the member.
//!
//! - `a_pass_one_step_short_of_bundle_and_work_bound_stops_in_front_of_the_member`: `room` is
//!   `SERVICE_PER_SLOT + extent_bound - 1`. `Storage::service` leaves the member's word and locator as
//!   they were, the slot retired, its extent's bytes not free, the retired cursor on the member, and
//!   reports `budget_exhausted` with `covered` equal to the member's position. The park pass still decides
//!   slot 1 from the steps held back. Two geometries: the member one summary word on (three probes, where
//!   the short allowance is exactly `service_minimum`) and two summary words on (four probes). A member in
//!   the cursor's own bitmap word cannot be underfunded by a call that passes the preflight.
//! - `the_same_history_with_one_more_step_visits_and_returns_the_member`: the same steps with the member
//!   funded. `room` is `SERVICE_PER_SLOT + extent_bound`; the pass visits the member, returns its extent
//!   and its slot, and covers positions past it.
//!
//! Each test reads what it checks into a value, drops the storage, then asserts.

use std::sync::atomic::Ordering;

use super::ExtentReservation;
use super::budget::WorkBudget;
use super::config::StorageConfig;
use super::layout::IO_UNIT;
use super::owner::Storage;
use super::pending::GROUP_SLOTS;
use super::placement::PlacementConfig;
use super::release::{PARKED_PROBE, RETIRED_PROBE, SERVICE_CONTROLS, SERVICE_PER_SLOT};
use super::tables::SlotState;
use super::test_platform::TestPlatform;
use super::word;

const PAGE: usize = 4096;
const SLOTS: usize = 3 * GROUP_SLOTS + 10;

/// The slot of the counted park, in the first bitmap word.
const PARK: usize = 1;

/// A retired member's slot and the summary and bitmap words the retired pass reads from slot 0 to it.
#[derive(Debug, Clone, Copy)]
struct Geometry {
    member: usize,
    probes: usize,
}

/// The member one summary word on: summary words 0 and 1, then the member's bitmap word. The allowance
/// one step short at it is exactly `service_minimum`.
const NEAR: Geometry = Geometry {
    member: GROUP_SLOTS + 5,
    probes: 3,
};

/// The member two summary words on: summary words 0, 1 and 2, then the member's bitmap word.
const FAR: Geometry = Geometry {
    member: 2 * GROUP_SLOTS + 5,
    probes: 4,
};

/// A storage of eight units and [`SLOTS`] slots, as `storage::service_tests` builds one.
fn storage() -> Storage<TestPlatform> {
    let config = StorageConfig {
        page_size: PAGE,
        engine_budget: 1 << 27,
        body_cap: 200,
        metadata_cap: Some(16),
        lease_limit: 1024,
        object_rights: 64,
        reader_limit: 4,
        volume: crate::storage::test_volume(8 * IO_UNIT, SLOTS),
    };
    let placement = PlacementConfig { control_home: 0 };
    Storage::initialize(
        &config.validate().unwrap(),
        &placement,
        TestPlatform::heap(PAGE),
    )
    .unwrap()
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

/// `slot`'s lifetime word.
fn slot_word(storage: &Storage<TestPlatform>, slot: usize) -> u64 {
    let live = storage.live_pool().unwrap();
    live.records()[slot].ident.load(Ordering::Relaxed)
}

fn state(storage: &Storage<TestPlatform>, slot: usize) -> SlotState {
    word::state(slot_word(storage, slot))
}

/// The first unit and the length in units of the extent `slot`'s record names.
fn extent(storage: &Storage<TestPlatform>, slot: usize) -> (u64, u32) {
    let locator = storage.live_pool().unwrap().records()[slot].locator();
    (locator.start_unit(), locator.len_units())
}

/// The retired pass's cursor.
fn retired_cursor(storage: &Storage<TestPlatform>) -> usize {
    let mut access = storage.live_pool().unwrap().lock().unwrap();
    access.tables().state.cursor_slot
}

/// The ledger's free raw bytes and its count of retired slots.
fn free_and_retired(storage: &Storage<TestPlatform>) -> (usize, usize) {
    let ledger = storage.pool_report().unwrap().ledger.unwrap();
    (ledger.raw.free, ledger.slots.retired)
}

/// What one service call left of the member and reported.
#[derive(Debug, PartialEq, Eq)]
struct Outcome {
    /// The member's slot state after the call.
    member: SlotState,
    /// Whether the member's word and locator are the ones read before the call.
    untouched: bool,
    /// Retired slots the ledger counts after the call.
    retired: usize,
    /// Extent units the call returned to the allocator, from the ledger's free bytes.
    freed_units: usize,
    /// The retired pass's cursor after the call.
    cursor: usize,
    /// `ServiceReport::covered`.
    covered: usize,
    /// `ServiceReport::budget_exhausted`.
    budget_exhausted: bool,
    /// `ServiceReport::visited` and `ServiceReport::serviced`.
    visited: (usize, usize),
    /// The parked slot's state after the call.
    park: SlotState,
}

/// Retires `geometry.member`, parks [`PARK`], then makes one service call whose retired pass reaches the
/// member with the bundle and work bound less `short_by` steps of room. Returns the call's outcome with
/// the extent units of the member and of the park.
fn history(geometry: Geometry, short_by: usize) -> (Outcome, usize, usize) {
    let Geometry { member, probes } = geometry;
    let storage = storage();
    // A filling owner dropped with the pool gate free retires its slot with no anchor.
    drop(reserve_at(&storage, member));
    assert_eq!(
        state(&storage, member),
        SlotState::Retired,
        "premise: the dropped owner's slot is retired"
    );
    // A filling owner dropped while the gate is held parks its obligation, which the call counts.
    let owner = reserve_at(&storage, PARK);
    let held = storage.live_pool().unwrap().lock().unwrap();
    drop(owner);
    drop(held);
    assert_eq!(
        state(&storage, PARK),
        SlotState::Filling,
        "premise: the parked slot is still filling"
    );
    let report = storage.pool_report().unwrap();
    assert_eq!(report.pending_marks, 1, "premise: one park is counted");
    assert_eq!(
        retired_cursor(&storage),
        0,
        "premise: the retired pass starts at slot 0"
    );
    let bound = report.extent_bound;
    assert_eq!(
        storage.live_pool().unwrap().visit_bound(),
        bound,
        "premise: no sequence arena, so a visit's return work is the extent work bound"
    );
    // What the retired pass leaves for the park pass while a park is counted.
    let held_back = 2 * PARKED_PROBE + SERVICE_PER_SLOT + bound;
    let room = SERVICE_PER_SLOT + bound - short_by;
    let allowance = SERVICE_CONTROLS + probes * RETIRED_PROBE + held_back + room;
    assert!(
        allowance >= storage.service_minimum(),
        "premise: the allowance passes the call's preflight"
    );
    assert!(
        room >= SERVICE_PER_SLOT,
        "premise: the room in front of the member funds its bundle"
    );

    let before = (slot_word(&storage, member), extent(&storage, member));
    let units = (
        extent(&storage, member).1 as usize,
        extent(&storage, PARK).1 as usize,
    );
    let (free_before, retired_before) = free_and_retired(&storage);
    assert_eq!(
        retired_before, 1,
        "premise: the member is the one retired slot"
    );
    let served = storage.service(&mut WorkBudget::new(allowance));
    let after = (slot_word(&storage, member), extent(&storage, member));
    let (free_after, retired) = free_and_retired(&storage);
    let outcome = served.map(|report| Outcome {
        member: state(&storage, member),
        untouched: before == after,
        retired,
        freed_units: (free_after - free_before) / IO_UNIT,
        cursor: retired_cursor(&storage),
        covered: report.covered,
        budget_exhausted: report.budget_exhausted,
        visited: (report.visited, report.serviced),
        park: state(&storage, PARK),
    });
    drop(storage);
    (
        outcome.expect("premise: the funded service call returns its report"),
        units.0,
        units.1,
    )
}

/// What a call one step short at `geometry.member` must leave: the member retired and untouched with its
/// extent held, the cursor on it, and only the park decided.
fn stopped_in_front(geometry: Geometry, park_units: usize) -> Outcome {
    Outcome {
        member: SlotState::Retired,
        untouched: true,
        retired: 1,
        freed_units: park_units,
        cursor: geometry.member,
        covered: geometry.member,
        budget_exhausted: true,
        visited: (1, 1),
        park: SlotState::Free,
    }
}

#[test]
fn a_pass_one_step_short_of_bundle_and_work_bound_stops_in_front_of_the_member() {
    let near = history(NEAR, 1);
    let far = history(FAR, 1);
    assert_eq!(near.0, stopped_in_front(NEAR, near.2), "{NEAR:?}");
    assert_eq!(far.0, stopped_in_front(FAR, far.2), "{FAR:?}");
}

#[test]
fn the_same_history_with_one_more_step_visits_and_returns_the_member() {
    for geometry in [NEAR, FAR] {
        let (outcome, member_units, park_units) = history(geometry, 0);
        assert!(member_units > 0, "premise: the member holds an extent");
        assert_eq!(
            (
                outcome.member,
                outcome.untouched,
                outcome.retired,
                outcome.freed_units,
                outcome.visited,
                outcome.park,
            ),
            (
                SlotState::Free,
                false,
                0,
                member_units + park_units,
                (2, 2),
                SlotState::Free,
            ),
            "{geometry:?}: {outcome:?}"
        );
        assert!(
            outcome.covered > geometry.member,
            "{geometry:?}: {outcome:?}"
        );
    }
}
