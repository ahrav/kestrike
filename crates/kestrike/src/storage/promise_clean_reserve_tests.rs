//! A promise succeeds only when the free units less the
//! escrow cover the charge plus the clean reserve.
//!
//! Each test reads the free units F and the escrow U under the pool gate
//! and takes the clean reserve R from `RESERVE`, which the storage is
//! configured with. It fills the volume until a two-extent object charges
//! exactly F - R - U + 1 units, and requires both promise paths
//! (Storage::promise and FillAttempt::reserve_storage of the same lengths)
//! to refuse CleanReserve with nothing changed. One unit then returns, the
//! charge equals F - R - U, and the same promise succeeds with the escrow
//! raised by the charge. The clean reserve is three units, so a check that
//! forgets R admits the refused promises.

use super::admission::Decision;
use super::attempt_tests::begin;
use super::budget::WorkBudget;
use super::builder::{Builder, PromiseError};
use super::config::StorageConfig;
use super::geometry::EXTENT_PAYLOAD;
use super::owner::Storage;
use super::publish_tests::{PAGE, TRIES, index_config, key, storage_config, storage_from};
use super::reserve::ReserveError;
use super::test_platform::TestPlatform;
use super::writable::FillReserveError;
use crate::storage::IO_UNIT;

const SLOTS: usize = 8;
/// The clean reserve `R`, in units.
const RESERVE: u64 = 3;
/// The metadata bytes of the promised object.
const METADATA: usize = 4;
/// The body of a two-extent object.
const TWO: usize = EXTENT_PAYLOAD as usize + 1000;

/// An indexed storage of `units` units and eight slots with one sequence
/// arena root, a clean reserve of [`RESERVE`] units and two fill records,
/// whose largest object has two extents.
fn storage(units: usize) -> Storage<TestPlatform> {
    let mut volume = crate::storage::test_volume(units * IO_UNIT, SLOTS);
    volume.alloc_search_words = crate::storage::work_bound(units as u64, SLOTS, 64);
    volume.block_roots = 1;
    volume.reserve_units = RESERVE;
    let config = StorageConfig {
        engine_budget: 1 << 26,
        body_cap: TWO,
        volume,
        ..storage_config(SLOTS)
    };
    let limits = [SLOTS];
    let fills = [2usize];
    let index = crate::index::IndexConfig {
        fills: &fills,
        ..index_config(&limits, (1, 1), 1)
    };
    let storage = storage_from(&config, &index, TestPlatform::heap(PAGE));
    storage.platform.ticks(&[Some(1)]);
    storage
}

fn budget() -> WorkBudget {
    WorkBudget::new(1 << 20)
}

#[unit_fixture]
fn promise(storage: &Storage<TestPlatform>) -> Result<Builder<'_, TestPlatform>, PromiseError> {
    storage.promise(Some(METADATA), Some(TWO), &mut budget())
}

#[unit_fixture]
/// The fill path's promise of the same lengths: the refusal it returns, or
/// `None` when it reserved the object, which it then aborts.
fn fill_refusal(storage: &Storage<TestPlatform>, n: u8) -> Option<FillReserveError> {
    let admitted = match storage.decide_admission(Some(METADATA), Some(TWO)) {
        Decision::Admit(admitted) => admitted,
        other => panic!("premise: expected Admit, got {other:?}"),
    };
    assert_eq!(admitted.extents(), 2, "premise: the object has two extents");
    let attempt = begin(storage, &key(n)).expect("premise: a fill record is free");
    match attempt.reserve_storage(admitted, Some(METADATA), Some(TWO), TRIES, &mut budget()) {
        Ok(fill) => {
            fill.abort();
            None
        }
        Err(error) => Some(error),
    }
}

#[unit_fixture]
/// The charge `C` of the object, from a promise on a roomy storage.
fn charge() -> u64 {
    let storage = storage(1024);
    promise(&storage)
        .expect("premise: a roomy storage promises the object")
        .remaining()
}

/// A direct claim of exactly `units` units.
fn direct(
    storage: &Storage<TestPlatform>,
    units: usize,
) -> super::ExtentReservation<'_, TestPlatform> {
    let claim = storage
        .reserve(Some(0), Some(units * IO_UNIT - 2048), &mut budget())
        .expect("premise: the direct claim fits");
    assert_eq!(
        claim.locator().len_units() as usize,
        units,
        "premise: the direct claim charges the units asked"
    );
    claim
}

/// The escrow `U`, the free units `F` and the units claimable, read under
/// the gate.
fn counts(storage: &Storage<TestPlatform>) -> (u64, u64, u64) {
    let live = storage.live_pool().unwrap();
    let mut access = live.lock().unwrap();
    let mut tables = access.tables();
    let escrow = live.telemetry().escrow();
    let free = tables.free_units();
    (
        escrow,
        free,
        super::reserve::claimable_units(&mut tables, live),
    )
}

/// What a promise could change, read under the gate: the slot ledger's
/// free and filling counts, the claim cursor, which slots the free-slot set
/// holds, the free set, the arena's free bytes, the escrow and every slot's
/// word.
#[derive(Debug, PartialEq, Clone)]
struct Snapshot {
    free_slots: usize,
    filling_slots: usize,
    cursor_claim: usize,
    slot_set: Vec<bool>,
    free_set: Vec<(u64, u64)>,
    arena_free: u64,
    escrow: u64,
    words: Vec<u64>,
}

fn snapshot(storage: &Storage<TestPlatform>) -> Snapshot {
    let live = storage.live_pool().unwrap();
    let mut access = live.lock().unwrap();
    let mut tables = access.tables();
    let ledger = tables.state.ledger;
    let cursor_claim = tables.state.cursor_claim;
    let slot_set = {
        let free = tables.free_slots();
        (0..SLOTS).map(|slot| free.contains(slot)).collect()
    };
    let free_set = tables.extents().free_set();
    let arena_free = tables.blocks().free_bytes();
    let escrow = live.telemetry().escrow();
    drop(access);
    Snapshot {
        free_slots: ledger.free,
        filling_slots: ledger.filling,
        cursor_claim,
        slot_set,
        free_set,
        arena_free,
        escrow,
        words: (0..SLOTS).map(|slot| live.word(slot)).collect(),
    }
}

/// With no escrow: at `C = F - R + 1` both paths refuse `CleanReserve` and
/// change nothing; after one unit returns, `C = F - R` and the promise
/// succeeds with the escrow raised by `C`.
#[test]
fn a_promise_one_unit_past_the_free_units_less_the_reserve_refuses_and_the_exact_one_passes() {
    let charge = charge();
    let reserve = RESERVE;
    let units = charge as usize + reserve as usize + 1;
    let storage = storage(units);
    let pin = direct(&storage, 1);
    let returned = direct(&storage, 1);

    let (escrow, free, claimable) = counts(&storage);
    // Premises: the volume is filled so that C = F - R - U + 1 with U = 0.
    assert_eq!(escrow, 0, "premise: no builder is live");
    assert_eq!(free, charge + reserve - 1, "premise: F = C + R - 1");
    assert_eq!(charge, free - reserve - escrow + 1, "premise: C = F-R-U+1");

    let before = snapshot(&storage);
    let direct_refusal = promise(&storage).err();
    let after_direct = snapshot(&storage);
    let fill = fill_refusal(&storage, 1);
    let after_fill = snapshot(&storage);

    returned.cancel().unwrap();
    let exact = counts(&storage);
    let builder = promise(&storage);
    let promised = builder.as_ref().map(|builder| builder.remaining()).ok();
    let after = counts(&storage);

    // Judgments.
    assert_eq!(
        direct_refusal,
        Some(PromiseError::Reserve(ReserveError::CleanReserve)),
        "a promise of F - R - U + 1 units must refuse CleanReserve"
    );
    assert_eq!(after_direct, before, "the refused promise changed the pool");
    assert_eq!(
        fill,
        Some(FillReserveError::CleanReserve),
        "the fill path's promise of F - R - U + 1 units must refuse CleanReserve"
    );
    assert_eq!(after_fill, before, "the refused fill changed the pool");
    assert_eq!(claimable, charge - 1, "the claimable units are F - R - U");
    assert_eq!(exact, (0, charge + reserve, charge), "C = F - R - U");
    assert_eq!(
        promised,
        Some(charge),
        "a promise of exactly F - R - U units passes"
    );
    assert_eq!(
        after,
        (charge, charge + reserve, 0),
        "the escrow rises by the charge and the free units stay"
    );
    drop((builder, pin));
}

/// With a live builder holding `U = C` units of escrow: the bound counts
/// the escrow, so at `C = F - R - U + 1` both paths refuse `CleanReserve`
/// and change nothing, and after one unit returns the second promise
/// succeeds and the escrow is `2C`.
#[test]
fn a_promise_beside_a_live_builder_counts_the_escrow_in_the_bound() {
    let charge = charge();
    let reserve = RESERVE;
    let units = 2 * charge as usize + reserve as usize + 1;
    let storage = storage(units);
    let pin = direct(&storage, 1);
    let returned = direct(&storage, 1);
    let first = promise(&storage).expect("premise: the first promise fits");

    let (escrow, free, claimable) = counts(&storage);
    // Premises: U = C is not zero and C = F - R - U + 1.
    assert_eq!(
        escrow, charge,
        "premise: the live builder's charge is escrowed"
    );
    assert_eq!(free, 2 * charge + reserve - 1, "premise: F = 2C + R - 1");
    assert_eq!(charge, free - reserve - escrow + 1, "premise: C = F-R-U+1");

    let before = snapshot(&storage);
    let direct_refusal = promise(&storage).err();
    let after_direct = snapshot(&storage);
    let fill = fill_refusal(&storage, 2);
    let after_fill = snapshot(&storage);

    returned.cancel().unwrap();
    let exact = counts(&storage);
    let second = promise(&storage);
    let promised = second.as_ref().map(|builder| builder.remaining()).ok();
    let after = counts(&storage);

    // Judgments.
    assert_eq!(
        direct_refusal,
        Some(PromiseError::Reserve(ReserveError::CleanReserve)),
        "beside U escrowed units a promise of F - R - U + 1 units must refuse CleanReserve"
    );
    assert_eq!(after_direct, before, "the refused promise changed the pool");
    assert_eq!(
        fill,
        Some(FillReserveError::CleanReserve),
        "beside U escrowed units the fill path's promise must refuse CleanReserve"
    );
    assert_eq!(after_fill, before, "the refused fill changed the pool");
    assert_eq!(claimable, charge - 1, "the claimable units are F - R - U");
    assert_eq!(
        exact,
        (charge, 2 * charge + reserve, charge),
        "C = F - R - U"
    );
    assert_eq!(
        promised,
        Some(charge),
        "a promise of exactly F - R - U units passes"
    );
    assert_eq!(
        after,
        (2 * charge, 2 * charge + reserve, 0),
        "the escrow rises by the charge and the free units stay"
    );
    assert_eq!(first.remaining(), charge);
    drop((second, first, pin));
}

/// The fill path at the exact bound: with `C = F - R - U` the fill's
/// promise passes and places both extents, leaving exactly `R` units free
/// and nothing escrowed.
#[test]
fn the_fill_path_passes_at_exactly_the_free_units_less_the_reserve() {
    let charge = charge();
    let reserve = RESERVE;
    let units = charge as usize + reserve as usize + 1;
    let storage = storage(units);
    let pin = direct(&storage, 1);
    let (escrow, free, claimable) = counts(&storage);
    assert_eq!(
        (escrow, free),
        (0, charge + reserve),
        "premise: C = F - R - U with U = 0"
    );

    let admitted = match storage.decide_admission(Some(METADATA), Some(TWO)) {
        Decision::Admit(admitted) => admitted,
        other => panic!("premise: expected Admit, got {other:?}"),
    };
    let reserved = begin(&storage, &key(3))
        .expect("premise: a fill record is free")
        .reserve_storage(admitted, Some(METADATA), Some(TWO), TRIES, &mut budget());
    let outcome = reserved.as_ref().map(|_| ()).map_err(|error| *error);
    let placed = counts(&storage);
    if let Ok(fill) = reserved {
        fill.abort();
    }

    assert_eq!(outcome, Ok(()), "a fill of exactly F - R - U units passes");
    assert_eq!(claimable, charge, "the claimable units are F - R - U");
    assert_eq!(
        placed,
        (0, reserve, 0),
        "the placed object leaves the clean reserve free"
    );
    drop(pin);
}
