//! A cancelled builder whose placed slot no longer describes it.
//!
//! The hold refunds the whole remaining charge and returns nothing; a slot in another
//! state takes one pending mark, the ABANDONED flag and its parked bit before any service, and with its
//! state restored service returns the placed extent, the block and the slot; a slot of another incarnation
//! is handed to the park once and takes no mark.
//!
//! Each test promises a three-extent builder on an empty storage of 1024 units, places one extent, and
//! cancels the builder on the storage's own thread, so the pool gate is free and the cancel takes it. The
//! tests differ in what the slot says when the cancel's hold reads it:
//!
//!   - `Fault::OtherState`: the pool's test-only setter moves the slot to `Resident` at the builder's
//!     incarnation. The hold refunds the charge and returns nothing, and the cancel parks the slot: one
//!     pending mark, the `ABANDONED` flag and the parked bit, before any service. With the state set back
//!     to `Filling`, service returns the placed extent, the block and the slot.
//!   - `Fault::OtherIncarnation`: the setter moves the slot to the builder's incarnation plus one. The hold
//!     refunds and returns nothing, the cancel hands the slot to the park once (one `Parked` probe event
//!     for the slot), and the park leaves the word unmarked.
//!   - `Fault::None`, the counterpart: the same steps with the slot left as the builder made it. The hold
//!     returns the placed extent, the block and the slot itself, and nothing reaches the park.
//!
//! Each test reads what the storage showed into a value, ends the scene, and asserts afterwards. A message
//! that starts `premise:` is about the scene the test built; every other message is a judgment of the cancel.

use std::sync::atomic::Ordering;

use super::budget::WorkBudget;
use super::builder::Builder;
use super::builder_tests::{budget, marks, snapshot};
use super::config::StorageConfig;
use super::geometry::EXTENT_PAYLOAD;
use super::layout::IO_UNIT;
use super::owner::Storage;
use super::placement::PlacementConfig;
use super::probe;
use super::tables::SlotState;
use super::test_platform::TestPlatform;
use super::word::ABANDONED;

/// The body of a three-extent object, the largest the storage admits.
const THREE: usize = 2 * EXTENT_PAYLOAD as usize + 1000;
const SLOTS: usize = 6;
const UNITS: usize = 1024;

/// What the slot says when the cancel's hold reads it.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum Fault {
    /// The slot still describes the builder: `Filling` at the builder's incarnation.
    None,
    /// The slot is `Resident` at the builder's incarnation.
    OtherState,
    /// The slot is `Filling` at the builder's incarnation plus one.
    OtherIncarnation,
}

/// The slot ledger's free and filling counts, the free set and the arena's free bytes.
type Snapshot = (usize, usize, Vec<(u64, u64)>, u64);

/// The pending-mark counter, the slot word's flags and the slot's bit in the parked set.
type Marks = (usize, u64, bool);

/// What the storage showed at each step.
#[derive(Debug)]
struct Observed {
    slot: usize,
    incarnation: u32,
    /// The empty storage.
    empty: Snapshot,
    /// After the first extent was placed.
    placed: Snapshot,
    /// Extents placed, the builder's remaining charge and the escrow, before the cancel.
    extents_placed: u32,
    promised: u64,
    remaining: u64,
    escrow_before: u64,
    marks_before: Marks,
    /// The slot's state and incarnation as the cancel found them.
    slot_at_cancel: Option<(SlotState, u32)>,
    /// What `Builder::cancel` returned.
    cancel: bool,
    /// The units refunded without the gate, after the cancel.
    refunded_without_gate: u64,
    escrow_after: u64,
    after_cancel: Snapshot,
    slot_after_cancel: (SlotState, u32),
    /// Read before any service call.
    marks_after: Marks,
    /// `Parked` probe events for the slot during the cancel, and whether the probe log overflowed.
    parked_events: usize,
    overflowed: bool,
    /// After the state was set back to `Filling` and service ran dry; `OtherState` only.
    served: Option<(Snapshot, Marks, u64)>,
}

/// A storage of `UNITS` units and `SLOTS` slots with one arena root, whose largest object has three
/// extents.
fn storage() -> Storage<TestPlatform> {
    let mut volume = crate::storage::test_volume(UNITS * IO_UNIT, SLOTS);
    volume.alloc_search_words = crate::storage::work_bound(UNITS as u64, SLOTS, 64);
    volume.block_roots = 1;
    let config = StorageConfig {
        page_size: 4096,
        engine_budget: 1 << 26,
        body_cap: THREE,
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
/// Service calls until one returns nothing. Each visit returns one extent, so a three-extent object
/// takes at most three; `false` when a fourth call still returned something.
fn serve_out(storage: &Storage<TestPlatform>) -> bool {
    for _ in 0..4 {
        let report = storage.service(&mut budget()).unwrap();
        if report.partial == 0 && report.serviced == 0 {
            return true;
        }
    }
    false
}

#[unit_fixture]
/// Promises a three-extent builder, places one extent, plants `fault` on the slot, cancels with the gate
/// free, and reads what the storage shows.
fn scene(fault: Fault) -> Observed {
    let storage = storage();
    let live = storage.live_pool().unwrap();
    let empty = snapshot(&storage);

    let mut builder: Builder<'_, TestPlatform> = storage
        .promise(Some(0), Some(THREE), &mut budget())
        .unwrap();
    let promised = builder.remaining();
    let complete = builder
        .place(&mut WorkBudget::new(builder.place_steps()))
        .unwrap();
    assert!(
        !complete,
        "premise: one funded placement leaves extents to place"
    );
    let (slot, incarnation) = (builder.id().slot_index(), builder.id().incarnation());
    let slot_index = builder.id().slot();
    let extents_placed = builder.placed();
    let remaining = builder.remaining();
    let escrow_before = live.telemetry().escrow();
    let placed = snapshot(&storage);
    let marks_before = marks(&storage, slot);

    match fault {
        Fault::None => {}
        Fault::OtherState => live.set_state(slot, SlotState::Resident),
        Fault::OtherIncarnation => live.set_incarnation(slot, incarnation + 1),
    }
    let slot_at_cancel = storage.slot_state(slot_index);

    probe::arm();
    let cancel = builder.cancel();
    probe::disarm();
    let log = probe::events();

    let refunded_without_gate = live.telemetry().refunded.load(Ordering::Acquire);
    let escrow_after = live.telemetry().escrow();
    let after_cancel = snapshot(&storage);
    let slot_after_cancel = live.gate_state(slot);
    let marks_after = marks(&storage, slot);

    let served = (fault == Fault::OtherState).then(|| {
        live.set_state(slot, SlotState::Filling);
        assert!(
            serve_out(&storage),
            "premise: service runs dry within four calls"
        );
        (
            snapshot(&storage),
            marks(&storage, slot),
            live.telemetry().escrow(),
        )
    });

    Observed {
        slot,
        incarnation,
        empty,
        placed,
        extents_placed,
        promised,
        remaining,
        escrow_before,
        marks_before,
        slot_at_cancel,
        cancel,
        refunded_without_gate,
        escrow_after,
        after_cancel,
        slot_after_cancel,
        marks_after,
        parked_events: log
            .events
            .iter()
            .filter(|event| **event == probe::Event::Parked { slot })
            .count(),
        overflowed: log.overflowed,
        served,
    }
}

#[unit_fixture]
/// The premise of every test: an empty storage, a three-extent builder with one extent placed and charge
/// remaining in the escrow, an unmarked slot, and a cancel that took the free gate.
fn premise(observed: &Observed) {
    assert_eq!(
        observed.empty,
        (SLOTS, 0, vec![(0, UNITS as u64)], observed.empty.3),
        "premise: the storage starts empty: {observed:?}"
    );
    assert_eq!(
        observed.extents_placed, 1,
        "premise: one extent is placed: {observed:?}"
    );
    assert!(
        0 < observed.remaining && observed.remaining < observed.promised,
        "premise: the builder keeps a part of its charge: {observed:?}"
    );
    assert_eq!(
        observed.escrow_before, observed.remaining,
        "premise: the escrow holds the builder's remaining charge: {observed:?}"
    );
    assert_ne!(
        observed.placed, observed.empty,
        "premise: the placement took a slot, a block and units: {observed:?}"
    );
    assert_eq!(
        (observed.placed.0, observed.placed.1),
        (SLOTS - 1, 1),
        "premise: the builder's slot is the one filling slot: {observed:?}"
    );
    assert_eq!(
        observed.marks_before,
        (0, 0, false),
        "premise: nothing is parked before the cancel: {observed:?}"
    );
    assert!(
        !observed.overflowed,
        "premise: the probe log holds every event of the cancel: {observed:?}"
    );
    assert_eq!(
        observed.refunded_without_gate, 0,
        "premise: the cancel took the gate, so nothing was refunded without it: {observed:?}"
    );
}

#[unit_fixture]
/// The hold's part, for a slot that no longer describes the builder: the whole remaining charge
/// is refunded and nothing is returned.
fn the_hold_refunds_and_returns_nothing(observed: &Observed) {
    assert_eq!(
        observed.escrow_after, 0,
        "the hold refunds the whole remaining charge: {observed:?}"
    );
    assert_eq!(
        observed.after_cancel, observed.placed,
        "the hold returns nothing: the ledger, the free set and the arena stay as the placement left \
         them: {observed:?}"
    );
}

#[test]
fn a_gate_held_cancel_over_a_slot_in_another_state_refunds_returns_nothing_and_parks_it_for_service()
 {
    let observed = scene(Fault::OtherState);
    premise(&observed);
    assert_eq!(
        observed.slot_at_cancel,
        Some((SlotState::Resident, observed.incarnation)),
        "premise: the cancel finds the slot Resident at the builder's incarnation: {observed:?}"
    );

    the_hold_refunds_and_returns_nothing(&observed);
    assert_eq!(
        observed.slot_after_cancel,
        (SlotState::Resident, observed.incarnation),
        "the cancel leaves the slot's state and incarnation alone: {observed:?}"
    );
    assert_eq!(
        observed.marks_after,
        (1, ABANDONED, true),
        "before any service the slot has one pending mark, the ABANDONED flag and its parked bit: \
         {observed:?}"
    );
    assert_eq!(
        observed.parked_events, 1,
        "the cancel hands the slot to the park once: {observed:?}"
    );
    assert!(
        observed.cancel,
        "the park recorded the builder's incarnation, so the cancel returns true: {observed:?}"
    );

    let Some((snapshot, marks, escrow)) = &observed.served else {
        panic!("premise: the scene served the parked slot: {observed:?}");
    };
    assert_eq!(
        *snapshot, observed.empty,
        "with the state restored, service returns the placed extent, the block and the slot: \
         {observed:?}"
    );
    assert_eq!(
        *marks,
        (0, 0, false),
        "service clears the mark, the flag and the parked bit: {observed:?}"
    );
    assert_eq!(*escrow, 0, "service leaves the escrow empty: {observed:?}");
}

#[test]
fn a_gate_held_cancel_over_a_slot_of_another_incarnation_refunds_and_parks_once_without_a_mark() {
    let observed = scene(Fault::OtherIncarnation);
    premise(&observed);
    assert_eq!(
        observed.slot_at_cancel,
        Some((SlotState::Filling, observed.incarnation + 1)),
        "premise: the cancel finds the slot Filling at the next incarnation: {observed:?}"
    );

    the_hold_refunds_and_returns_nothing(&observed);
    assert_eq!(
        observed.parked_events, 1,
        "the cancel hands slot {} to the park once: {observed:?}",
        observed.slot
    );
    assert_eq!(
        observed.slot_after_cancel,
        (SlotState::Filling, observed.incarnation + 1),
        "the park leaves a word of another incarnation as it was: {observed:?}"
    );
    assert_eq!(
        observed.marks_after,
        (0, 0, false),
        "a slot of another incarnation takes no mark: {observed:?}"
    );
    assert!(
        !observed.cancel,
        "the park found another incarnation, so the cancel returns false: {observed:?}"
    );
}

/// The counterpart: the same steps with no fault. The slot describes the builder, so the hold itself returns
/// the placed extent, the block and the slot, and nothing is handed to the park.
#[test]
fn a_gate_held_cancel_over_a_slot_that_describes_the_builder_returns_it_in_the_hold() {
    let observed = scene(Fault::None);
    premise(&observed);
    assert_eq!(
        observed.slot_at_cancel,
        Some((SlotState::Filling, observed.incarnation)),
        "premise: the cancel finds the slot Filling at the builder's incarnation: {observed:?}"
    );

    assert_eq!(
        observed.escrow_after, 0,
        "the hold refunds the whole remaining charge: {observed:?}"
    );
    assert_eq!(
        observed.after_cancel, observed.empty,
        "the hold returns the placed extent, the block and the slot: {observed:?}"
    );
    assert_eq!(
        observed.parked_events, 0,
        "a slot the hold returned is not handed to the park: {observed:?}"
    );
    assert_eq!(
        observed.marks_after,
        (0, 0, false),
        "a slot the hold returned takes no mark: {observed:?}"
    );
    assert!(
        observed.cancel,
        "a cancel that returned the slot returns true: {observed:?}"
    );
}
