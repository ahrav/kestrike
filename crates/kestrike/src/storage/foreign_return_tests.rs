//! A `ReturnTransfer` is the domain's eligibility proof for one exact incarnation. It
//! exists only by consuming the unique owner, borrows the storage it came from, cannot be copied, and is
//! consumed by the return, so the same eligibility can be spent at most once by construction and never
//! against another storage; a transfer that no longer matches the slot record returns no credit and changes
//! nothing. These tests cover the half kept at run time: `Storage::return_allocation` compares the transfer's
//! storage with the receiver.
//!
//! Two storages of one configuration each reserve one object. Both owners sit in the same slot under the
//! same incarnation, so nothing but the storage a transfer borrows tells the two apart. The first
//! storage's owner is released into a transfer.
//!
//!   - `Receiver::Other`: the transfer is passed to the second storage. The call returns
//!     `Err(ReturnError::ForeignStorage)` and debits no coordination attempt; the second storage's ledger,
//!     its owner's slot and its owner's identity are unchanged; the first storage counts the obligation
//!     pending under one abandonment mark until its own `service` returns it.
//!   - `Receiver::Issuer`, the control: the same steps, but the transfer goes back to the storage that
//!     issued it. The call returns `Ok(ReturnOutcome::Returned)`, the first storage's ledger is as it was
//!     empty with nothing pending, and the second storage is untouched.
//!
//! In both tests the second storage's owner then ends through its own storage's return, which shows that
//! its eligibility was not spent by the first storage's transfer.
//!
//! Each test reads what the storages showed into a value, ends the scene, and asserts afterwards. A message
//! that starts `premise:` is about the scene the test built; every other message is a judgment of the refusal.

use std::sync::atomic::Ordering;

use super::allocation::AllocationId;
use super::budget::WorkBudget;
use super::config::StorageConfig;
use super::extent::RawPartition;
use super::layout::IO_UNIT;
use super::ledger::SlotPartition;
use super::owner::Storage;
use super::placement::PlacementConfig;
use super::release::{Outstanding, ReturnError, ReturnOutcome};
use super::tables::SlotState;
use super::test_platform::TestPlatform;
use super::word::ABANDONED;

const PAGE: usize = 4096;
const SLOTS: usize = 4;

/// The storage that receives the first storage's transfer.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum Receiver {
    /// The storage that issued the transfer.
    Issuer,
    /// The second storage, which did not issue it.
    Other,
}

/// A storage's ledger: the raw partition of its units and the partition of its slots.
type Ledger = (RawPartition, SlotPartition);

/// What `Storage::slot_state` reads of a slot: its state and its incarnation.
type SlotReading = Option<(SlotState, u32)>;

/// What the two storages showed at each step. In each pair the first storage, which issues the transfer,
/// comes first.
#[derive(Debug)]
struct Observed {
    ids: (AllocationId, AllocationId),
    /// Both storages before any reservation.
    empty: (Ledger, Ledger),
    /// Both storages with their owner alive.
    held: (Ledger, Ledger),
    /// The second storage's slot before and after the call.
    other_slot: (SlotReading, SlotReading),
    /// What `return_allocation` returned, and the coordination attempts it debited.
    result: Result<ReturnOutcome, ReturnError>,
    attempts: usize,
    /// Read after the call and before any service.
    after_call: (Ledger, Ledger),
    current_after_call: (bool, bool),
    outstanding_after_call: (Outstanding, Outstanding),
    /// The first storage's flags on the slot and its pending-mark counter.
    issuer_marks: (u64, usize),
    /// Slots the first storage's `service` returned, then its ledger, what it still counts outstanding
    /// and whether the first owner's identity is still current.
    serviced: usize,
    issuer_after_service: (Ledger, Outstanding, bool),
    /// The second owner's own transfer returned to the second storage, and that storage afterwards.
    own_return: Result<ReturnOutcome, ReturnError>,
    other_at_end: (Ledger, Outstanding),
}

/// A storage of `SLOTS` slots with one unit per slot plus the one-unit clean reserve.
fn storage() -> Storage<TestPlatform> {
    let config = StorageConfig {
        page_size: PAGE,
        engine_budget: 1 << 24,
        body_cap: 200,
        metadata_cap: Some(16),
        lease_limit: 1024,
        object_rights: 64,
        reader_limit: 4,
        volume: crate::storage::test_volume((SLOTS + 1) * IO_UNIT, SLOTS),
    };
    Storage::initialize(
        &config.validate().unwrap(),
        &PlacementConfig { control_home: 0 },
        TestPlatform::heap(PAGE),
    )
    .unwrap()
}

#[unit_fixture]
fn budget() -> WorkBudget {
    WorkBudget::new(1 << 8)
}

#[unit_fixture]
/// Enough for one whole service pass over the pool.
fn maintenance() -> WorkBudget {
    WorkBudget::new(1 << 10)
}

#[unit_fixture]
fn ledger(storage: &Storage<TestPlatform>) -> Ledger {
    let ledger = storage.pool_report().unwrap().ledger.unwrap();
    (ledger.raw, ledger.slots)
}

#[unit_fixture]
/// Reserves one object on each of two storages, releases the first storage's owner into a transfer, hands
/// the transfer to `receiver`, and reads what both storages show.
fn scene(receiver: Receiver) -> Observed {
    let issuer = storage();
    let other = storage();
    let empty = (ledger(&issuer), ledger(&other));

    let first = issuer.reserve(Some(8), Some(100), &mut budget()).unwrap();
    let second = other.reserve(Some(8), Some(100), &mut budget()).unwrap();
    let ids = (first.id(), second.id());
    let held = (ledger(&issuer), ledger(&other));
    let other_slot_before = other.slot_state(ids.1.slot());

    let transfer = first.release();
    let mut spent = budget();
    let result = match receiver {
        Receiver::Issuer => issuer.return_allocation(transfer, &mut spent),
        Receiver::Other => other.return_allocation(transfer, &mut spent),
    };
    let attempts = spent.counters().coordination_attempts;

    let after_call = (ledger(&issuer), ledger(&other));
    let current_after_call = (
        issuer.identity_is_current(ids.0),
        other.identity_is_current(ids.1),
    );
    let other_slot = (other_slot_before, other.slot_state(ids.1.slot()));
    let outstanding_after_call = (issuer.outstanding(), other.outstanding());
    let issuer_marks = {
        let live = issuer.live_pool().unwrap();
        (
            live.flags(ids.0.slot_index()),
            live.telemetry().pending_marks.load(Ordering::Acquire),
        )
    };

    let serviced = issuer.service(&mut maintenance()).unwrap().serviced;
    let issuer_after_service = (
        ledger(&issuer),
        issuer.outstanding(),
        issuer.identity_is_current(ids.0),
    );

    // The second owner ends through its own storage, so no owner is dropped and every obligation the
    // scene made is settled by a call whose result the test reads.
    let own_return = other.return_allocation(second.release(), &mut budget());
    let other_at_end = (ledger(&other), other.outstanding());

    Observed {
        ids,
        empty,
        held,
        other_slot,
        result,
        attempts,
        after_call,
        current_after_call,
        outstanding_after_call,
        issuer_marks,
        serviced,
        issuer_after_service,
        own_return,
        other_at_end,
    }
}

#[unit_fixture]
/// The premise of both tests: two storages of one configuration, each with one live owner, in the same
/// slot under the same incarnation.
fn premise(observed: &Observed) {
    assert_eq!(
        observed.empty.0, observed.empty.1,
        "premise: the two storages start with the same ledger: {observed:?}"
    );
    assert_eq!(
        observed.ids.0.slot_index(),
        observed.ids.1.slot_index(),
        "premise: both owners hold the same slot: {observed:?}"
    );
    assert_eq!(
        observed.ids.0.incarnation(),
        observed.ids.1.incarnation(),
        "premise: both owners carry the same incarnation: {observed:?}"
    );
    assert_eq!(
        observed.held.0, observed.held.1,
        "premise: both reservations charged their storage alike: {observed:?}"
    );
    assert_ne!(
        observed.held.0, observed.empty.0,
        "premise: a reservation changes the ledger: {observed:?}"
    );
    assert_eq!(
        observed.other_slot.0.map(|(_, incarnation)| incarnation),
        Some(observed.ids.1.incarnation()),
        "premise: the second storage's slot names its owner's incarnation: {observed:?}"
    );
}

#[unit_fixture]
/// The second storage's owner kept its eligibility: its own transfer returned the slot to its storage.
fn the_second_owner_returns_to_its_own_storage(observed: &Observed) {
    assert_eq!(
        observed.own_return,
        Ok(ReturnOutcome::Returned),
        "the second owner's own transfer is still good for its slot: {observed:?}"
    );
    assert_eq!(
        observed.other_at_end,
        (observed.empty.1, Outstanding::default()),
        "after its own return the second storage is as it was empty: {observed:?}"
    );
}

#[test]
fn a_transfer_handed_to_another_storage_is_refused_and_stays_its_issuer_s_obligation() {
    let observed = scene(Receiver::Other);
    premise(&observed);

    assert_eq!(
        observed.result,
        Err(ReturnError::ForeignStorage),
        "a storage that did not issue the transfer refuses it as ForeignStorage: {observed:?}"
    );
    assert_eq!(
        observed.attempts, 0,
        "the refusal debits no coordination attempt: {observed:?}"
    );
    assert_eq!(
        observed.after_call.1, observed.held.1,
        "the refusal leaves the second storage's ledger unchanged: {observed:?}"
    );
    assert_eq!(
        observed.other_slot.1, observed.other_slot.0,
        "the refusal leaves the second storage's slot unchanged: {observed:?}"
    );
    assert!(
        observed.current_after_call.1,
        "the second storage's owner keeps a current identity: {observed:?}"
    );
    assert_eq!(
        observed.outstanding_after_call.1,
        Outstanding {
            live: 1,
            ..Outstanding::default()
        },
        "the second storage still counts its one live owner and nothing else: {observed:?}"
    );

    assert_eq!(
        observed.after_call.0, observed.held.0,
        "the first storage's units and slot stay charged until its service: {observed:?}"
    );
    assert!(
        observed.current_after_call.0,
        "the first owner's identity stays current until its storage's service: {observed:?}"
    );
    assert_eq!(
        observed.outstanding_after_call.0,
        Outstanding {
            pending: 1,
            ..Outstanding::default()
        },
        "the first storage counts the refused transfer as one pending obligation: {observed:?}"
    );
    assert_eq!(
        observed.issuer_marks,
        (ABANDONED, 1),
        "the refused transfer parked its slot on the first storage: {observed:?}"
    );
    assert_eq!(
        observed.serviced, 1,
        "the first storage's service returns the parked slot: {observed:?}"
    );
    assert_eq!(
        observed.issuer_after_service,
        (observed.empty.0, Outstanding::default(), false),
        "after its service the first storage is as it was empty and the identity is spent: \
         {observed:?}"
    );

    the_second_owner_returns_to_its_own_storage(&observed);
}

/// The control: the same steps, with the transfer returned to the storage that issued it.
#[test]
fn a_transfer_handed_to_its_issuer_returns_and_leaves_the_other_storage_alone() {
    let observed = scene(Receiver::Issuer);
    premise(&observed);

    assert_eq!(
        observed.result,
        Ok(ReturnOutcome::Returned),
        "the issuing storage accepts its own transfer: {observed:?}"
    );
    assert_eq!(
        observed.attempts, 1,
        "the return debits its one coordination attempt: {observed:?}"
    );
    assert_eq!(
        observed.after_call,
        (observed.empty.0, observed.held.1),
        "the return frees the first storage's units and slot and touches nothing of the second: \
         {observed:?}"
    );
    assert_eq!(
        observed.current_after_call,
        (false, true),
        "the return spends the first identity and leaves the second current: {observed:?}"
    );
    assert_eq!(
        observed.other_slot.1, observed.other_slot.0,
        "the second storage's slot is unchanged: {observed:?}"
    );
    assert_eq!(
        observed.outstanding_after_call,
        (
            Outstanding::default(),
            Outstanding {
                live: 1,
                ..Outstanding::default()
            }
        ),
        "the first storage owes nothing and the second counts its one live owner: {observed:?}"
    );
    assert_eq!(
        observed.issuer_marks,
        (0, 0),
        "a returned transfer parks nothing: {observed:?}"
    );
    assert_eq!(
        observed.serviced, 0,
        "service finds nothing to return on the first storage: {observed:?}"
    );
    assert_eq!(
        observed.issuer_after_service,
        (observed.empty.0, Outstanding::default(), false),
        "the first storage stays as it was empty: {observed:?}"
    );

    the_second_owner_returns_to_its_own_storage(&observed);
}
