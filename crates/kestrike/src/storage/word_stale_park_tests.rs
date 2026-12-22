//! A park for a stale incarnation of a reused slot.
//!
//! `storage::word::parked`: "The word a park of `incarnation` leaves when it finds `word`:
//! `word` with [`ABANDONED`] and `marks` set, or `None` when the park changes nothing, because the low half
//! names another incarnation, a reserved bit is set, or every bit it would set already is."
//!
//! Each storage test builds its own storage of four slots, reserves a slot's first object and returns it,
//! points the claim cursor back at the slot and reserves it again, and makes that second object resident. The
//! slot's word then names a second incarnation and carries no flag, and the first incarnation is stale. Each
//! test reads what it judges into values, ends its fixtures and then asserts, so a failing test fails at its
//! assertion.
//!
//! - `a_park_for_the_prior_incarnation_of_a_reused_slot_changes_no_bit_of_its_word`: `release::park` is
//!   called with the first incarnation. It reports false and leaves the word bit for bit, the pending-mark
//!   count, the parked-slot bitmap and its summary as they were. The funded service call that follows services
//!   nothing and holds nothing, and the second object is still Resident at its own incarnation, a member of
//!   its domain, with its extent charged. Its own owner then retires it, and certification and service return
//!   it once: the slot is Free, off the domain, and the ledger reads as it did before the second object was
//!   reserved.
//! - `the_word_function_leaves_a_word_of_another_incarnation_as_it_is`: `word::parked` itself, over the word
//!   the reused slot holds: `None` for the first incarnation with and without marks, `None` for a reserved
//!   bit, `None` when every bit is already set, and the word with `ABANDONED` and the marks for the
//!   incarnation the word names.
//! - `a_park_for_the_current_incarnation_of_a_reused_slot_sets_abandoned_on_its_word`: the counterpart, the same
//!   steps without the fault. The second object's owner retires it while the pool gate is held, so the
//!   retirement parks for the incarnation the word carries: the word gains `ABANDONED` and the retirement's
//!   mark `ANCHORED` and nothing else, one pending mark stands, the slot's parked bit and summary bit are
//!   set, and certification and funded service return the slot to Free once.

use std::sync::atomic::Ordering;

use super::budget::WorkBudget;
use super::config::StorageConfig;
use super::extent::RawPartition;
use super::layout::IO_UNIT;
use super::ledger::SlotPartition;
use super::owner::Storage;
use super::placement::PlacementConfig;
use super::release::{self, ReturnOutcome};
use super::tables::{SlotIndex, SlotState};
use super::test_platform::TestPlatform;
use super::word::{self, ABANDONED, ANCHORED, RESERVED, VISITED};
use super::{AllocationId, Resident, RetireOutcome};

const PAGE: usize = 4096;
const SLOTS: usize = 4;

/// A storage of [`SLOTS`] slots, one unit per slot plus the one-unit clean reserve, as the tests of
/// `storage::release` build one.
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
    let placement = PlacementConfig { control_home: 0 };
    Storage::initialize(
        &config.validate().unwrap(),
        &placement,
        TestPlatform::heap(PAGE),
    )
    .unwrap()
}

#[unit_fixture]
fn budget() -> WorkBudget {
    WorkBudget::new(1 << 8)
}

/// What a park can write: the slot's word, the pending-mark count, and every word of the parked-slot bitmap
/// and of its summary.
#[derive(Debug, Clone, PartialEq, Eq)]
struct Marks {
    word: u64,
    pending: usize,
    parked: Vec<u64>,
    summary: Vec<u64>,
}

fn marks(storage: &Storage<TestPlatform>, slot: usize) -> Marks {
    let live = storage.live_pool().unwrap();
    let load = |words: &[std::sync::atomic::AtomicU64]| -> Vec<u64> {
        words
            .iter()
            .map(|word| word.load(Ordering::Acquire))
            .collect()
    };
    Marks {
        word: live.word(slot),
        pending: live.telemetry().pending_marks.load(Ordering::Acquire),
        parked: load(live.parked_slots()),
        summary: load(live.parked_summary()),
    }
}

/// A ledger reading: the raw and slot partitions.
type Partition = (RawPartition, SlotPartition);

fn partition(storage: &Storage<TestPlatform>) -> Partition {
    let ledger = storage.pool_report().unwrap().ledger.unwrap();
    (ledger.raw, ledger.slots)
}

/// Whether `slot` is on its domain's list.
fn is_member(storage: &Storage<TestPlatform>, slot: usize) -> bool {
    let live = storage.live_pool().unwrap();
    let mut access = live.lock().unwrap();
    let mut tables = access.tables();
    tables.queue().members().contains(&slot)
}

/// A slot whose first object was returned and that a second, resident object now occupies.
struct Reused<'s> {
    /// The first object's identity, stale from its return on.
    stale: AllocationId,
    /// The second object's owner.
    second: Resident<'s, TestPlatform>,
    slot: usize,
    /// The ledger after the first object's return, before the second object was reserved.
    empty: Partition,
}

#[unit_fixture]
/// Reserves a slot's first object, returns it, points the claim cursor back at the slot, reserves it again
/// and makes the second object resident with no lease left. Asserts the premises of a reused slot: the
/// second object holds the first object's slot at another incarnation, the word names that incarnation and
/// carries no flag, and no pending mark or parked bit stands.
fn reused(storage: &Storage<TestPlatform>) -> Reused<'_> {
    let first = storage.reserve(Some(8), Some(100), &mut budget()).unwrap();
    let stale = first.id();
    assert_eq!(
        storage.return_allocation(first.release(), &mut budget()),
        Ok(ReturnOutcome::Returned),
        "premise: the first object is returned"
    );
    assert!(
        !storage.identity_is_current(stale),
        "premise: the returned identity is stale"
    );
    let empty = partition(storage);
    let live = storage.live_pool().unwrap();
    live.claim_next(stale.slot_index());
    let completed = storage
        .reserve(Some(8), Some(100), &mut budget())
        .unwrap()
        .complete([0x5A; 32], 7, &mut budget())
        .ok()
        .unwrap();
    let (second, lease) = completed.handoff(&mut budget()).ok().unwrap();
    // The lease ends before the park, so no lease stands between a flagged slot and a service call.
    drop(lease);
    let id = second.id();
    let slot = stale.slot_index();
    assert_eq!(
        id.slot_index(),
        slot,
        "premise: the second object holds the first object's slot"
    );
    assert_ne!(
        id.incarnation(),
        stale.incarnation(),
        "premise: the slot was reused at another incarnation"
    );
    assert_eq!(
        live.incarnation(slot),
        id.incarnation(),
        "premise: the word names the second incarnation"
    );
    assert_eq!(
        live.flags(slot),
        0,
        "premise: the reused slot's word carries no flag"
    );
    assert_eq!(
        storage.slot_state(SlotIndex(slot)),
        Some((SlotState::Resident, id.incarnation())),
        "premise: the second object is resident"
    );
    assert!(
        is_member(storage, slot),
        "premise: the second object is a member of its domain"
    );
    let before = marks(storage, slot);
    assert_eq!(before.pending, 0, "premise: no pending mark stands");
    assert!(
        before
            .parked
            .iter()
            .chain(&before.summary)
            .all(|&word| word == 0),
        "premise: no parked bit is set"
    );
    Reused {
        stale,
        second,
        slot,
        empty,
    }
}

/// What stands after a funded service call.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
struct Served {
    /// `serviced`, `partial`, `held` and `skipped` of the call.
    pass: (usize, usize, usize, usize),
    /// Whether the second object's identity is current.
    second_is_current: bool,
    /// The slot's state and incarnation.
    slot: Option<(SlotState, u32)>,
    /// Whether the slot is on its domain's list.
    member: bool,
    /// The slot's flags and the pending-mark count.
    flags_and_pending: (u64, usize),
    /// The ledger's partition.
    partition: Partition,
}

/// The funded service call after a park and what stands after it.
fn served(storage: &Storage<TestPlatform>, slot: usize, second: AllocationId) -> Served {
    let pass = storage.service(&mut WorkBudget::new(1 << 10)).unwrap();
    let live = storage.live_pool().unwrap();
    Served {
        pass: (pass.serviced, pass.partial, pass.held, pass.skipped),
        second_is_current: storage.identity_is_current(second),
        slot: storage.slot_state(SlotIndex(slot)),
        member: is_member(storage, slot),
        flags_and_pending: (
            live.flags(slot),
            live.telemetry().pending_marks.load(Ordering::Acquire),
        ),
        partition: partition(storage),
    }
}

/// What the second object's own release left: its owner retires it, and certification and funded service
/// passes then return its extent.
#[derive(Debug, Clone, PartialEq, Eq)]
struct Released {
    outcome: RetireOutcome,
    /// Slots the service calls after the retirement returned, in total.
    serviced: usize,
    second_is_current: bool,
    state: Option<SlotState>,
    member: bool,
    flags_and_pending: (u64, usize),
    partition: Partition,
}

#[test]
fn a_park_for_the_prior_incarnation_of_a_reused_slot_changes_no_bit_of_its_word() {
    let storage = storage();
    let Reused {
        stale,
        second,
        slot,
        empty,
    } = reused(&storage);
    let id = second.id();
    let charged = partition(&storage);
    let before = marks(&storage, slot);

    let recorded = release::park(storage.live_pool().unwrap(), slot, stale.incarnation());

    let after_park = marks(&storage, slot);
    let after_service = served(&storage, slot, id);
    // The second object's own release runs only while the object is still its owner's to return: a slot the
    // stale park handed to service has no owner left to release it.
    let own = after_park == before && after_service.second_is_current;
    let released = if own {
        let outcome = second.retire();
        // Two rounds: the first certifies the retirement's era and returns the extent, the second shows that
        // nothing is left to return.
        let mut serviced = 0;
        let mut ran = true;
        for _ in 0..2 {
            ran &= storage.certify(&mut WorkBudget::new(64)).is_ok();
            serviced += storage
                .service(&mut WorkBudget::new(1 << 10))
                .map_or(usize::MAX / 4, |pass| pass.serviced);
        }
        let live = storage.live_pool().unwrap();
        ran.then(|| Released {
            outcome,
            serviced,
            second_is_current: storage.identity_is_current(id),
            state: storage.slot_state(SlotIndex(slot)).map(|(state, _)| state),
            member: is_member(&storage, slot),
            flags_and_pending: (
                live.flags(slot),
                live.telemetry().pending_marks.load(Ordering::Acquire),
            ),
            partition: partition(&storage),
        })
    } else {
        // The owner's drop is not part of the scenario.
        std::mem::forget(second);
        None
    };
    drop(storage);

    assert_eq!(
        after_park, before,
        "the stale park leaves the word bit for bit, the pending-mark count and the parked set as they were"
    );
    assert!(
        !recorded,
        "a park that names the reused slot's prior incarnation reports false"
    );
    assert_eq!(
        after_service,
        Served {
            pass: (0, 0, 0, 0),
            second_is_current: true,
            slot: Some((SlotState::Resident, id.incarnation())),
            member: true,
            flags_and_pending: (0, 0),
            partition: charged,
        },
        "service finds nothing to do and the second object stays resident, a member, with its extent charged"
    );
    assert_eq!(
        released,
        Some(Released {
            outcome: RetireOutcome::Recorded,
            serviced: 1,
            second_is_current: false,
            state: Some(SlotState::Free),
            member: false,
            flags_and_pending: (0, 0),
            partition: empty,
        }),
        "the second object is returned once, by its own owner's release"
    );
}

#[test]
fn the_word_function_leaves_a_word_of_another_incarnation_as_it_is() {
    let storage = storage();
    let Reused {
        stale,
        second,
        slot,
        ..
    } = reused(&storage);
    let current = second.id().incarnation();
    let found = storage.live_pool().unwrap().word(slot);
    // The owner's drop is not part of the scenario.
    std::mem::forget(second);
    drop(storage);

    let prior = stale.incarnation();
    assert_eq!(
        (found as u32, word::well_formed(found), found & ABANDONED),
        (current, true, 0),
        "premise: the word names the second incarnation, is well formed and is not abandoned"
    );
    assert_ne!(prior, current, "premise: the prior incarnation is another");
    assert_eq!(
        word::parked(found, prior, 0),
        None,
        "a park of the prior incarnation changes nothing"
    );
    assert_eq!(
        word::parked(found, prior, VISITED),
        None,
        "a park of the prior incarnation sets no mark either"
    );
    assert_eq!(
        word::parked(found, current, 0),
        Some(found | ABANDONED),
        "a park of the incarnation the word names leaves the word with ABANDONED set"
    );
    assert_eq!(
        word::parked(found & !VISITED, current, VISITED),
        Some((found & !VISITED) | ABANDONED | VISITED),
        "a park of the incarnation the word names sets its marks"
    );
    assert_eq!(
        word::parked(found | ABANDONED, current, 0),
        None,
        "a park that would set only bits already set changes nothing"
    );
    let reserved = found | (RESERVED & RESERVED.wrapping_neg());
    assert_eq!(
        word::parked(reserved, current, 0),
        None,
        "a park over a word with a reserved bit set changes nothing"
    );
}

#[test]
fn a_park_for_the_current_incarnation_of_a_reused_slot_sets_abandoned_on_its_word() {
    let storage = storage();
    let Reused {
        second,
        slot,
        empty,
        ..
    } = reused(&storage);
    let id = second.id();
    let before = marks(&storage, slot);

    // The owner's retirement misses the held gate and parks for its own incarnation, the one the word
    // names, with the mark a retirement carries.
    let live = storage.live_pool().unwrap();
    let held = live.lock().unwrap();
    let outcome = second.retire();
    drop(held);

    let after_park = marks(&storage, slot);
    let mut serviced = 0;
    let mut ran = true;
    for _ in 0..2 {
        ran &= storage.certify(&mut WorkBudget::new(64)).is_ok();
        serviced += storage
            .service(&mut WorkBudget::new(1 << 10))
            .map_or(usize::MAX / 4, |pass| pass.serviced);
    }
    let after_service = served(&storage, slot, id);
    drop(storage);

    let bit = |words: &[u64], at: usize| words[at / 64] & (1 << (at % 64)) != 0;
    assert_eq!(
        outcome,
        RetireOutcome::Parked,
        "premise: the retirement missed the gate and parked"
    );
    assert!(ran, "premise: the certification passes ran");
    assert_eq!(
        (after_park.word, after_park.pending),
        (before.word | ABANDONED | ANCHORED, 1),
        "the park sets ABANDONED and its mark on the same word and keeps one pending mark"
    );
    assert!(
        bit(&after_park.parked, slot) && bit(&after_park.summary, slot / 64),
        "the park sets the slot's parked bit and its summary bit"
    );
    assert_eq!(serviced, 1, "service returns the parked slot once");
    assert_eq!(
        (
            after_service.pass,
            after_service.second_is_current,
            after_service.slot.map(|(state, _)| state),
            after_service.member,
            after_service.flags_and_pending,
            after_service.partition,
        ),
        (
            (0, 0, 0, 0),
            false,
            Some(SlotState::Free),
            false,
            (0, 0),
            empty,
        ),
        "the slot is returned: free, off its domain, no flag, no pending mark, its extent free again"
    );
}
