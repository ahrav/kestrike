//! A return charges the phase its slot was held in, never reserved whatever the phase.
//!
//! A return gives the extent a slot holds and the slot itself back to their free structures and moves the
//! slot's payload bytes, reserved, resident or retired as `phase` names, and its waste back to free.
//!
//! Each test builds the same volume: a holder slot that stays reserved (108 payload bytes), a bystander slot
//! that stays resident (24 payload bytes), and a victim slot of 68 payload bytes that the test brings to one
//! phase and then returns through a public operation of `Storage`. The three payloads differ, so a charge
//! taken from the wrong phase shows in the term it left and in the term it should have left. `returned` gives
//! the expected value: from the partition read before the return it derives the one partition a return
//! allows, by subtracting the victim's payload from the victim's phase only, its padding from waste, adding
//! its units to free, and moving one slot from the same phase to free. It reads nothing back from the code
//! that returns.
//!
//! The return paths: a reservation cancelled, and one released and returned by `return_allocation`, while
//! reserved; a completed owner released and returned by `return_allocation` while resident (no volume is
//! attached, so the return is direct); a completed owner dropped, and a reservation dropped unwritten and
//! written, which abandonment retires and `service` returns as retired. A dropped reservation never returns
//! from reserved: its drop is an abandonment, which the tests of the retired phase state as their premise.
//! The reserved returns run the same steps where the phase a return charges is reserved anyway.

use std::mem::ManuallyDrop;

use super::Completed;
use super::allocation::ExtentReservation;
use super::budget::WorkBudget;
use super::config::StorageConfig;
use super::extent::RawPartition;
use super::layout::IO_UNIT;
use super::ledger::SlotPartition;
use super::owner::Storage;
use super::placement::PlacementConfig;
use super::release::ReturnOutcome;
use super::tables::{SlotIndex, SlotState};
use super::test_platform::TestPlatform;
use super::word::{ABANDONED, RETIRED};

const PAGE: usize = 4096;
const SLOTS: usize = 6;
/// The holder's payload: 8 bytes of metadata and 100 of body, reserved for the whole test.
const HOLDER: usize = 108;
/// The bystander's payload: 4 bytes of metadata and 20 of body, resident for the whole test.
const BYSTANDER: usize = 24;
/// The victim's payload: 8 bytes of metadata and 60 of body.
const VICTIM: usize = 68;

/// The phase the victim is in when it returns.
#[derive(Clone, Copy, Debug, PartialEq)]
enum Phase {
    Reserved,
    Resident,
    Retired,
}

fn storage() -> Storage<TestPlatform> {
    let config = StorageConfig {
        page_size: PAGE,
        engine_budget: 1 << 24,
        body_cap: 200,
        metadata_cap: Some(16),
        lease_limit: 1024,
        object_rights: 64,
        reader_limit: 4,
        volume: crate::storage::test_volume(SLOTS * IO_UNIT, SLOTS),
    };
    Storage::initialize(
        &config.validate().unwrap(),
        &PlacementConfig { control_home: 0 },
        TestPlatform::heap(PAGE),
    )
    .unwrap()
}

fn budget() -> WorkBudget {
    WorkBudget::new(1 << 10)
}

fn partition(storage: &Storage<TestPlatform>) -> (RawPartition, SlotPartition) {
    let ledger = storage
        .pool_report()
        .expect("premise: the pool is live")
        .ledger
        .expect("premise: the pool gate is not poisoned");
    (ledger.raw, ledger.slots)
}

fn reserve(
    storage: &Storage<TestPlatform>,
    metadata: usize,
    body: usize,
) -> ExtentReservation<'_, TestPlatform> {
    let reservation = storage
        .reserve(Some(metadata), Some(body), &mut budget())
        .expect("premise: the volume has room for the reservation");
    assert_eq!(
        reservation.locator().len_units(),
        1,
        "premise: each extent of the scenario is one unit"
    );
    reservation
}

fn complete<'s>(
    reservation: ExtentReservation<'s, TestPlatform>,
    key: u8,
) -> Completed<'s, TestPlatform> {
    match reservation.complete([key; 32], u64::MAX, &mut budget()) {
        Ok(completed) => completed,
        Err((_, error)) => panic!("premise: the completion binds: {error:?}"),
    }
}

/// The holder and the bystander of one test.
type Others<'s> = (
    ExtentReservation<'s, TestPlatform>,
    Completed<'s, TestPlatform>,
);

/// The holder, reserved, and the bystander, resident, which every test keeps to its end. A test whose check
/// fails unwinds past them without dropping them: their drops are abandonments, which would charge the phases
/// again on a partition the check has just refused and could end the test process instead of the test. A test
/// that passes drops them through `finish`.
fn others(storage: &Storage<TestPlatform>) -> ManuallyDrop<Others<'_>> {
    let holder = reserve(storage, 8, 100);
    let bystander = complete(reserve(storage, 4, 20), 2);
    ManuallyDrop::new((holder, bystander))
}

/// Drops the holder and the bystander of a test whose checks all held, and requires that the two abandonments
/// left reserved and resident empty.
fn finish(storage: &Storage<TestPlatform>, others: ManuallyDrop<Others<'_>>) {
    drop(ManuallyDrop::into_inner(others));
    let (raw, slots) = partition(storage);
    assert_eq!(
        (raw.reserved, raw.resident, raw.retired),
        (0, 0, HOLDER + BYSTANDER),
        "the holder and the bystander retire from their own phases"
    );
    assert_eq!((slots.filling, slots.resident, slots.retired), (0, 0, 2));
}

/// The partition the scenario's volume has with the holder reserved, the bystander resident and the victim in
/// `phase`, written out term by term: the premise of every return below.
fn held(storage: &Storage<TestPlatform>, phase: Phase) -> (RawPartition, SlotPartition) {
    let fresh = partition(&self::storage());
    let victim = |of: Phase| if phase == of { VICTIM } else { 0 };
    let slot = |of: Phase| usize::from(phase == of);
    let expected = (
        RawPartition {
            free: fresh.0.free - 3 * IO_UNIT,
            reserved: HOLDER + victim(Phase::Reserved),
            resident: BYSTANDER + victim(Phase::Resident),
            retired: victim(Phase::Retired),
            waste: 3 * IO_UNIT - HOLDER - BYSTANDER - VICTIM,
            ..fresh.0
        },
        SlotPartition {
            free: SLOTS - 3,
            filling: 1 + slot(Phase::Reserved),
            resident: 1 + slot(Phase::Resident),
            retired: slot(Phase::Retired),
            ..fresh.1
        },
    );
    let before = partition(storage);
    assert_eq!(
        before, expected,
        "premise: the victim is charged {VICTIM} bytes as {phase:?} beside the holder and the bystander"
    );
    before
}

/// The one partition a return allows after the victim, one unit of `VICTIM` payload bytes held in `phase`, returns
/// from `before`.
fn returned(before: (RawPartition, SlotPartition), phase: Phase) -> (RawPartition, SlotPartition) {
    let (mut raw, mut slots) = before;
    match phase {
        Phase::Reserved => {
            raw.reserved -= VICTIM;
            slots.filling -= 1;
        }
        Phase::Resident => {
            raw.resident -= VICTIM;
            slots.resident -= 1;
        }
        Phase::Retired => {
            raw.retired -= VICTIM;
            slots.retired -= 1;
        }
    }
    raw.waste -= IO_UNIT - VICTIM;
    raw.free += IO_UNIT;
    slots.free += 1;
    (raw, slots)
}

#[unit_fixture]
/// After the victim's return the raw partition and the slot ledger are exactly what
/// `returned` derives, the victim's slot is free, and the holder and the bystander are where they were.
fn check_return(
    storage: &Storage<TestPlatform>,
    before: (RawPartition, SlotPartition),
    phase: Phase,
    victim: usize,
    others: &Others<'_>,
) {
    let after = partition(storage);
    assert_eq!(
        after,
        returned(before, phase),
        "a return from {phase:?} moves the payload and the slot from {phase:?} only"
    );
    assert_eq!(
        (after.0.total(), after.1.total()),
        (before.0.total(), before.1.total()),
        "the return conserves the raw bytes and the slots"
    );
    assert_eq!(
        storage.slot_state(SlotIndex(victim)).map(|state| state.0),
        Some(SlotState::Free),
        "the returned slot is free"
    );
    assert_eq!(
        storage
            .slot_state(SlotIndex(others.0.id().slot_index()))
            .map(|state| state.0),
        Some(SlotState::Filling),
        "the holder stays reserved"
    );
    assert_eq!(
        storage
            .slot_state(SlotIndex(others.1.id().slot_index()))
            .map(|state| state.0),
        Some(SlotState::Resident),
        "the bystander stays resident"
    );
}

/// A reservation cancelled, and one released and returned, leave reserved.
#[test]
fn a_reserved_return_takes_its_payload_from_reserved() {
    let storage = storage();
    let others = others(&storage);

    let victim = reserve(&storage, 8, 60);
    let slot = victim.id().slot_index();
    let before = held(&storage, Phase::Reserved);
    assert_eq!(
        victim.cancel(),
        Ok(()),
        "premise: an unwritten reservation cancels"
    );
    check_return(&storage, before, Phase::Reserved, slot, &others);

    let victim = reserve(&storage, 8, 60);
    let slot = victim.id().slot_index();
    let before = held(&storage, Phase::Reserved);
    assert_eq!(
        storage.return_allocation(victim.release(), &mut budget()),
        Ok(ReturnOutcome::Returned),
        "premise: a released reservation returns directly"
    );
    check_return(&storage, before, Phase::Reserved, slot, &others);
    finish(&storage, others);
}

/// A completed owner released and returned directly leaves resident; the holder's reserved bytes stay.
#[test]
fn a_resident_return_takes_its_payload_from_resident() {
    let storage = storage();
    let others = others(&storage);

    let victim = complete(reserve(&storage, 8, 60), 1);
    let slot = victim.id().slot_index();
    let before = held(&storage, Phase::Resident);
    assert_eq!(
        storage.return_allocation(victim.release(), &mut budget()),
        Ok(ReturnOutcome::Returned),
        "premise: with no volume attached a resident slot returns directly"
    );
    check_return(&storage, before, Phase::Resident, slot, &others);
    finish(&storage, others);
}

/// A completed owner dropped retires, and service returns it from retired; the holder's reserved bytes stay.
#[test]
fn a_retired_return_of_a_dropped_owner_takes_its_payload_from_retired() {
    let storage = storage();
    let others = others(&storage);

    let victim = complete(reserve(&storage, 8, 60), 1);
    let slot = victim.id().slot_index();
    drop(victim);
    let before = held(&storage, Phase::Retired);
    let report = storage
        .service(&mut budget())
        .expect("premise: service runs under a free gate");
    assert_eq!(
        report.serviced, 1,
        "premise: service returns the one retired slot"
    );
    check_return(&storage, before, Phase::Retired, slot, &others);
    finish(&storage, others);
}

/// A reservation dropped, unwritten and then written, retires, and service returns it from retired; the holder's
/// reserved bytes stay.
#[test]
fn a_retired_return_of_a_dropped_reservation_takes_its_payload_from_retired() {
    let storage = storage();
    let others = others(&storage);

    for written in [false, true] {
        let mut victim = reserve(&storage, 8, 60);
        let slot = victim.id().slot_index();
        let incarnation = victim.id().incarnation();
        if written {
            victim.mark_written();
        }
        drop(victim);
        // The drop took the gate: it records the abandonment and the retirement on the slot and parks
        // nothing.
        assert_eq!(
            storage
                .live_pool()
                .expect("premise: the pool is live")
                .flags(slot),
            ABANDONED | RETIRED,
            "a drop with the gate free flags the slot abandoned and retired"
        );
        assert_eq!(
            storage
                .pool_report()
                .expect("premise: the pool is live")
                .pending_marks,
            0,
            "a drop with the gate free leaves no pending mark"
        );
        assert_eq!(
            storage.slot_state(SlotIndex(slot)),
            Some((SlotState::Retired, incarnation)),
            "the dropped reservation's slot is retired under its incarnation"
        );
        let before = held(&storage, Phase::Retired);
        let report = storage
            .service(&mut budget())
            .expect("premise: service runs under a free gate");
        assert_eq!(
            report.serviced, 1,
            "premise: service returns the one retired slot"
        );
        check_return(&storage, before, Phase::Retired, slot, &others);
    }
    finish(&storage, others);
}
