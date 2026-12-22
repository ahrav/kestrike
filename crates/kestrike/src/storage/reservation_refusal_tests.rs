//! A refused admission, at the clean reserve before the return and for fragmentation
//! after it, moves no ledger term, the census of slots and owned extents holds at every step, and the
//! retired class, refused at the clean reserve before the return, reuses returned addresses after it.
//!
//! Both tests use a five-unit volume of eight slots with a clean reserve of one unit, holding one-unit
//! objects at units 0 to 3, so unit 4 is the only free unit and it is the reserve. Two of the four objects
//! are retired by dropping their filling owners; `certify` and one `service` call return their units.
//!
//! - `refusals_before_and_after_the_return_move_no_ledger_term_and_the_class_reuses_a_returned_address`
//!   retires the objects at units 0 and 2. Before the return a two-unit and a one-unit admission are each
//!   refused `CleanReserve`. After it the volume has three free units in three runs: the two-unit admission
//!   passes the reserve check and is refused `PayloadFull`, two one-unit admissions succeed and one of them
//!   starts at unit 0 or 2, and the next is refused `CleanReserve`. Each refusal leaves the pool ledger,
//!   slot and raw partitions, and the free runs as they were.
//! - `with_the_returned_units_in_one_run_the_two_unit_admission_is_admitted` is the control: the same
//!   steps with the objects at units 2 and 3 retired. The refusals before the return are the same; after
//!   it the three free units are one run, so the same two-unit admission is placed at unit 2 and the ledger
//!   moves by exactly that claim. The `PayloadFull` of the first test therefore comes from fragmentation.
//!
//! After every step `census` counts the slot states and the owned extents from the records under the pool
//! gate and compares them with the ledger. A history returns its first violation as a value, so the
//! reservations and the storage are dropped by an ordinary return before the test asserts.

use std::sync::atomic::Ordering;

use super::ExtentReservation;
use super::budget::WorkBudget;
use super::ledger::{PoolLedger, SlotPartition};
use super::owner::Storage;
use super::reserve::ReserveError;
use super::service_tests::storage_bodied;
use super::tables::SlotState;
use super::test_platform::TestPlatform;
use super::word;
use crate::storage::IO_UNIT;

const UNITS: usize = 5;
const SLOTS: usize = 8;

type Owner<'s> = ExtentReservation<'s, TestPlatform>;

/// Returns the violation `$($why)+` from the history when `$holds` is false.
macro_rules! ensure {
    ($holds:expr, $($why:tt)+) => {
        if !$holds {
            return Err(format!($($why)+));
        }
    };
}

/// A five-unit volume of eight slots whose objects carry up to two units of body.
fn storage() -> Storage<TestPlatform> {
    storage_bodied(UNITS, SLOTS, 2 * IO_UNIT)
}

fn budget() -> WorkBudget {
    WorkBudget::new(1 << 10)
}

#[unit_fixture]
/// The one-unit admission, the class of the retired objects.
fn narrow(storage: &Storage<TestPlatform>) -> Result<Owner<'_>, ReserveError> {
    storage.reserve(Some(8), Some(100), &mut budget())
}

/// The two-unit admission.
fn wide(storage: &Storage<TestPlatform>) -> Result<Owner<'_>, ReserveError> {
    storage.reserve(Some(16), Some(2 * IO_UNIT - 200), &mut budget())
}

#[unit_fixture]
/// The refusal of an admission, or the unit it was placed at.
fn refusal(claim: Result<Owner<'_>, ReserveError>) -> Result<ReserveError, String> {
    match claim {
        Err(error) => Ok(error),
        Ok(owner) => Err(format!("admitted at unit {}", owner.locator().start_unit())),
    }
}

/// The pool ledger and the free runs of the extent bitmap, both read under the pool gate.
#[derive(Debug, Clone, PartialEq)]
struct Terms {
    ledger: PoolLedger,
    free_runs: Vec<(u64, u64)>,
}

fn terms(storage: &Storage<TestPlatform>) -> Result<Terms, String> {
    let ledger = storage
        .pool_report()
        .and_then(|report| report.ledger)
        .ok_or("the pool reports no ledger")?;
    let live = storage.live_pool().ok_or("the pool is not live")?;
    let mut access = live.lock().ok_or("the pool gate is poisoned")?;
    let free_runs = access.tables().extents().free_set();
    Ok(Terms { ledger, free_runs })
}

/// The census at `step`: the slot states counted from the records equal the ledger's slot partition, the
/// raw partition sums to the volume, the owned extents are pairwise disjoint, and their units equal the
/// payload bytes the ledger does not count free.
fn census(storage: &Storage<TestPlatform>, step: &str) -> Result<(), String> {
    let report = storage.pool_report().ok_or("the pool gives no report")?;
    let ledger = report.ledger.ok_or("the pool reports no ledger")?;
    let raw_bytes = report.descriptor.raw_bytes;
    ensure!(
        ledger.raw.total() == Ok(raw_bytes),
        "{step}: the raw partition does not sum to {raw_bytes}: {ledger:?}"
    );
    ensure!(
        ledger.raw.metadata == crate::storage::TEST_METADATA_UNITS as usize * IO_UNIT,
        "{step}: metadata bytes moved: {ledger:?}"
    );
    let payload_bytes = raw_bytes - ledger.raw.metadata;
    let live = storage.live_pool().ok_or("the pool is not live")?;
    let access = live.lock().ok_or("the pool gate is poisoned")?;
    let mut slots = SlotPartition::default();
    let mut owned = Vec::new();
    for record in live.records() {
        let state = word::state(record.ident.load(Ordering::Relaxed));
        match state {
            SlotState::Free => slots.free += 1,
            SlotState::Quarantined => slots.quarantined += 1,
            held => {
                match held {
                    SlotState::Filling => slots.filling += 1,
                    SlotState::Resident => slots.resident += 1,
                    _ => slots.retired += 1,
                }
                let locator = record.locator();
                owned.push((locator.start_unit(), u64::from(locator.len_units())));
            }
        }
    }
    drop(access);
    ensure!(
        slots == ledger.slots,
        "{step}: the records count {slots:?} and the ledger holds {:?}",
        ledger.slots
    );
    owned.sort_unstable();
    for pair in owned.windows(2) {
        ensure!(
            pair[0].0 + pair[0].1 <= pair[1].0,
            "{step}: owned extents overlap: {pair:?}"
        );
    }
    let held: u64 = owned.iter().map(|(_, units)| units).sum();
    ensure!(
        held as usize * IO_UNIT == payload_bytes - ledger.raw.free,
        "{step}: {held} owned units against {} payload bytes not free",
        payload_bytes - ledger.raw.free
    );
    Ok(())
}

#[unit_fixture]
/// One-unit filling objects at units 0 to 3, each claimed at the slot of its unit.
fn four_objects(storage: &Storage<TestPlatform>) -> Result<[Option<Owner<'_>>; 4], String> {
    let mut owners = [None, None, None, None];
    for (slot, place) in owners.iter_mut().enumerate() {
        storage
            .live_pool()
            .ok_or("the pool is not live")?
            .claim_next(slot);
        let owner = narrow(storage).map_err(|error| format!("fixture claim {slot}: {error:?}"))?;
        ensure!(
            owner.id().slot_index() == slot && owner.locator().start_unit() == slot as u64,
            "fixture claim {slot} landed at slot {} unit {}",
            owner.id().slot_index(),
            owner.locator().start_unit()
        );
        *place = Some(owner);
    }
    census(storage, "four objects held")?;
    Ok(owners)
}

/// Retires the objects at `units` by dropping their filling owners with the gate free. Returns the terms
/// with both retired and not yet returned: one free unit, unit 4.
fn retire(
    storage: &Storage<TestPlatform>,
    owners: &mut [Option<Owner<'_>>; 4],
    units: [usize; 2],
) -> Result<Terms, String> {
    for unit in units {
        drop(owners[unit].take());
    }
    census(storage, "two objects retired")?;
    let retired = terms(storage)?;
    ensure!(
        retired.ledger.slots.retired == 2 && retired.ledger.slots.filling == 2,
        "fixture: two retired and two filling slots expected: {retired:?}"
    );
    ensure!(
        retired.free_runs == [(4, 1)],
        "fixture: unit 4 alone is free before the return: {retired:?}"
    );
    Ok(retired)
}

#[unit_fixture]
/// Before the return the one free unit is the clean reserve: the two-unit and the one-unit admission are
/// each refused `CleanReserve` and move no term.
fn refused_before_the_return(
    storage: &Storage<TestPlatform>,
    retired: &Terms,
) -> Result<(), String> {
    let two = refusal(wide(storage));
    ensure!(
        two == Ok(ReserveError::CleanReserve),
        "before the return the two-unit admission: {two:?}, expected the CleanReserve refusal"
    );
    let after = terms(storage)?;
    ensure!(
        after == *retired,
        "the two-unit refusal before the return moved a term: {retired:?} became {after:?}"
    );
    census(storage, "two-unit refusal before the return")?;
    let one = refusal(narrow(storage));
    ensure!(
        one == Ok(ReserveError::CleanReserve),
        "before the return the one-unit admission: {one:?}, expected the CleanReserve refusal"
    );
    let after = terms(storage)?;
    ensure!(
        after == *retired,
        "the one-unit refusal before the return moved a term: {retired:?} became {after:?}"
    );
    census(storage, "one-unit refusal before the return")
}

#[unit_fixture]
/// `certify` and one service call return both retired units. Returns the terms after the return.
fn return_both(storage: &Storage<TestPlatform>, retired: &Terms) -> Result<Terms, String> {
    let certified = storage
        .certify(&mut WorkBudget::new(400))
        .map_err(|error| format!("certify: {error:?}"))?;
    ensure!(
        certified.certified.is_some(),
        "certify completed no pass: {certified:?}"
    );
    let report = storage
        .service(&mut WorkBudget::new(1 << 12))
        .map_err(|error| format!("service: {error:?}"))?;
    ensure!(
        report.serviced == 2,
        "one service call returns both objects: {report:?}"
    );
    census(storage, "both units returned")?;
    let returned = terms(storage)?;
    ensure!(
        returned.ledger.slots.retired == 0
            && returned.ledger.raw.free == retired.ledger.raw.free + 2 * IO_UNIT,
        "the return frees two units and leaves no retired slot: {returned:?}"
    );
    Ok(returned)
}

#[unit_fixture]
/// Units 0 and 2 retired: the refusals before the return, the fragmentation refusal after it, the reuse
/// of a returned address by the one-unit class, and the reserve refusal that ends it.
fn fragmented_history() -> Result<(), String> {
    let storage = storage();
    let mut owners = four_objects(&storage)?;
    let retired = retire(&storage, &mut owners, [0, 2])?;
    refused_before_the_return(&storage, &retired)?;
    let returned = return_both(&storage, &retired)?;
    ensure!(
        returned.free_runs == [(0, 1), (2, 1), (4, 1)],
        "three free units in three runs expected: {returned:?}"
    );

    let two = refusal(wide(&storage));
    ensure!(
        two == Ok(ReserveError::PayloadFull),
        "after the return the two-unit admission: {two:?}, expected the PayloadFull refusal"
    );
    let after = terms(&storage)?;
    ensure!(
        after == returned,
        "the fragmentation refusal moved a term: {returned:?} became {after:?}"
    );
    census(&storage, "two-unit refusal after the return")?;

    let mut reused = Vec::new();
    for nth in 0..2 {
        let owner = narrow(&storage)
            .map_err(|error| format!("one-unit admission {nth} after the return: {error:?}"))?;
        census(&storage, "one-unit admission after the return")?;
        reused.push(owner);
    }
    let at: Vec<u64> = reused
        .iter()
        .map(|owner| owner.locator().start_unit())
        .collect();
    ensure!(
        at.iter().any(|unit| [0, 2].contains(unit)),
        "the one-unit class reuses no returned address: placed at {at:?}"
    );
    let full = terms(&storage)?;
    ensure!(
        full.ledger.raw.free == IO_UNIT && full.ledger.slots.filling == 4,
        "two admissions leave one free unit and four filling slots: {full:?}"
    );

    let one = refusal(narrow(&storage));
    ensure!(
        one == Ok(ReserveError::CleanReserve),
        "with the reserve alone free the one-unit admission: {one:?}, expected CleanReserve"
    );
    let after = terms(&storage)?;
    ensure!(
        after == full,
        "the last reserve refusal moved a term: {full:?} became {after:?}"
    );
    census(&storage, "last reserve refusal")?;
    drop((reused, owners));
    Ok(())
}

#[unit_fixture]
/// Units 2 and 3 retired: the same steps, and after the return units 2 to 4 are one free run, so the
/// two-unit admission is placed at unit 2 and the ledger moves by that claim alone.
fn contiguous_history() -> Result<(), String> {
    let storage = storage();
    let mut owners = four_objects(&storage)?;
    let retired = retire(&storage, &mut owners, [2, 3])?;
    refused_before_the_return(&storage, &retired)?;
    let returned = return_both(&storage, &retired)?;
    ensure!(
        returned.free_runs == [(2, 3)],
        "three free units in one run expected: {returned:?}"
    );

    let placed =
        wide(&storage).map_err(|error| format!("the two-unit admission in one run: {error:?}"))?;
    let extent = (placed.locator().start_unit(), placed.locator().len_units());
    ensure!(
        extent == (2, 2),
        "the two-unit admission takes units 2 and 3: {extent:?}"
    );
    census(&storage, "two-unit admission in one run")?;
    let claimed = terms(&storage)?;
    // The claim's two units leave the free term for the reserved term and its waste; every other term
    // of the ledger stays.
    let mut expected = returned.ledger;
    expected.raw.free -= 2 * IO_UNIT;
    expected.raw.reserved = claimed.ledger.raw.reserved;
    expected.raw.waste = claimed.ledger.raw.waste;
    expected.slots.free -= 1;
    expected.slots.filling += 1;
    let moved = (claimed.ledger.raw.reserved + claimed.ledger.raw.waste)
        .checked_sub(returned.ledger.raw.reserved + returned.ledger.raw.waste);
    ensure!(
        claimed.ledger == expected && moved == Some(2 * IO_UNIT) && claimed.free_runs == [(4, 1)],
        "the admission moves two units and one slot: {returned:?} became {claimed:?}"
    );

    let one = refusal(narrow(&storage));
    ensure!(
        one == Ok(ReserveError::CleanReserve),
        "with the reserve alone free the one-unit admission: {one:?}, expected CleanReserve"
    );
    let after = terms(&storage)?;
    ensure!(
        after == claimed,
        "the last reserve refusal moved a term: {claimed:?} became {after:?}"
    );
    census(&storage, "last reserve refusal")?;
    drop((placed, owners));
    Ok(())
}

#[test]
fn refusals_before_and_after_the_return_move_no_ledger_term_and_the_class_reuses_a_returned_address()
 {
    assert_eq!(fragmented_history(), Ok(()));
}

#[test]
fn with_the_returned_units_in_one_run_the_two_unit_admission_is_admitted() {
    assert_eq!(contiguous_history(), Ok(()));
}
