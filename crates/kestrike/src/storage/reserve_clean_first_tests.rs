//! A claim one unit short of its charge and the clean reserve refuses `CleanReserve` before any slot or
//! extent is taken.
//!
//! A volume is filled until its free units equal `C + R - 1` for a layout of `C` charged units, and that
//! layout is reserved: the call refuses `CleanReserve` with the slot table, the free set, the extents and
//! both ledgers unchanged, on a volume with free slots and a fitting run (so neither `ObjectSlotsFull` nor
//! `PayloadFull` is the cause) and on one whose slots are all taken (still `CleanReserve`). With exactly
//! `C + R` free the same reservation succeeds and leaves `R` units free.
//!
//! The fixture follows `storage_arena` of `maintain_tests.rs`, whose own helpers are private.

use crate::index::IndexConfig;

use super::budget::WorkBudget;
use super::config::StorageConfig;
use super::owner::{PoolReport, Storage};
use super::placement::PlacementConfig;
use super::publish_tests::{PAGE, index_config, storage_config};
use super::reserve::ReserveError;
use super::tables::SlotIndex;
use super::test_platform::TestPlatform;
use super::word::SlotState;
use super::{ExtentReservation, IO_UNIT};

/// Payload units of every volume here.
const UNITS: u64 = 16;
/// The clean reserve `R` of every volume here, in units.
const RESERVE: u64 = 2;
/// A slot count that leaves slots free once the volume is full.
const ROOMY: usize = 40;
/// The body of a one-unit object.
const ONE: usize = 100;
/// The body of a two-unit object.
const TWO: usize = 2 * IO_UNIT - 2048;

/// An indexed storage of `UNITS` payload units and `slots` slots on one shard, with the clean reserve `RESERVE` and no promise outstanding, so the escrow `U` is zero.
fn storage(slots: usize) -> Storage<TestPlatform> {
    let (limits, fills) = ([slots], [2usize]);
    let index = IndexConfig {
        fills: &fills,
        ..index_config(&limits, (1, 1), 1)
    };
    let mut volume = super::test_volume(UNITS as usize * IO_UNIT, slots);
    volume.reserve_units = RESERVE;
    let config = StorageConfig {
        lease_limit: 64,
        body_cap: 2 * IO_UNIT,
        volume,
        ..storage_config(slots)
    };
    let validated = config.validate().unwrap();
    let index = index.validate(&validated).unwrap();
    let placement = PlacementConfig { control_home: 0 };
    let storage =
        Storage::initialize_indexed(&validated, index, &placement, TestPlatform::heap(PAGE))
            .unwrap();
    storage.platform.ticks(&[Some(1)]);
    storage
}

#[unit_fixture]
fn budget() -> WorkBudget {
    WorkBudget::new(1 << 20)
}

#[unit_fixture]
/// A direct reservation of a `body`-byte object.
fn reserve(
    storage: &Storage<TestPlatform>,
    body: usize,
) -> Result<ExtentReservation<'_, TestPlatform>, ReserveError> {
    storage.reserve(Some(0), Some(body), &mut budget())
}

/// What a claim may change: every slot's state and incarnation, the slot ledger's free and filling counts, the free set, the free units, and the pool's report with both ledgers and the escrow.
#[derive(Debug, PartialEq)]
struct Volume {
    slots: Vec<Option<(SlotState, u32)>>,
    free_slots: usize,
    filling_slots: usize,
    free_set: Vec<(u64, u64)>,
    free_units: u64,
    report: Option<PoolReport>,
}

fn volume(storage: &Storage<TestPlatform>, slots: usize) -> Volume {
    let live = storage.live_pool().unwrap();
    let (ledger, free_set, free_units) = {
        let mut access = live.lock().unwrap();
        let mut tables = access.tables();
        (
            tables.state.ledger,
            tables.extents().free_set(),
            tables.free_units(),
        )
    };
    Volume {
        slots: (0..slots)
            .map(|slot| storage.slot_state(SlotIndex(slot)))
            .collect(),
        free_slots: ledger.free,
        filling_slots: ledger.filling,
        free_set,
        free_units,
        report: storage.pool_report(),
    }
}

/// What one run decided, read after its storage was released.
#[derive(Debug)]
struct Outcome {
    /// The volume before the judged reservation.
    before: Volume,
    /// The judged reservation's refusal, `None` when it succeeded.
    refusal: Option<ReserveError>,
    /// The volume after the judged reservation, with a successful one still held.
    after: Volume,
}

#[unit_fixture]
/// Fills a volume of `slots` slots with `held` one-unit reservations and then reserves a `body`-byte object.
fn claim_after(slots: usize, held: u64, body: usize) -> Outcome {
    let storage = storage(slots);
    let fill: Vec<_> = (0..held)
        .map(|n| {
            reserve(&storage, ONE).unwrap_or_else(|refusal| {
                panic!("premise: fill reservation {n} was refused {refusal:?}")
            })
        })
        .collect();
    let before = volume(&storage, slots);
    let judged = reserve(&storage, body);
    let after = volume(&storage, slots);
    let refusal = judged.as_ref().err().copied();
    drop((judged, fill));
    drop(storage);
    Outcome {
        before,
        refusal,
        after,
    }
}

#[unit_fixture]
/// For a layout of `charge` units whose body is `body` bytes, on a volume of `slots` slots: with `charge + RESERVE - 1` units free the reservation refuses `CleanReserve` and changes nothing.
fn one_unit_short_refuses(slots: usize, charge: u64, body: usize) -> Outcome {
    let outcome = claim_after(slots, UNITS - (charge + RESERVE - 1), body);
    assert_eq!(
        outcome.before.free_units,
        charge + RESERVE - 1,
        "premise: the fill leaves C + R - 1 units free"
    );
    assert_eq!(
        outcome.before.report.map(|report| report.escrow_units),
        Some(0),
        "premise: no promise is outstanding"
    );
    assert_eq!(
        outcome.refusal,
        Some(ReserveError::CleanReserve),
        "a claim of {charge} units with {} free and a reserve of {RESERVE} refuses CleanReserve",
        outcome.before.free_units
    );
    assert_eq!(
        outcome.after, outcome.before,
        "the refusal precedes every mutation"
    );
    outcome
}

/// One unit short with slots free and a free run that fits the layout, so neither `ObjectSlotsFull` nor `PayloadFull` could be the cause: the claim of one unit refuses `CleanReserve` and the slot table, the free set, the free units and both ledgers read as before.
#[test]
fn a_one_unit_claim_one_unit_short_refuses_clean_reserve_before_any_slot_or_extent() {
    let outcome = one_unit_short_refuses(ROOMY, 1, ONE);
    assert!(outcome.before.free_slots > 0, "premise: a slot is free");
    assert!(
        outcome.before.free_set.iter().any(|&(_, len)| len >= 1),
        "premise: a free run fits the layout"
    );
}

/// The same for a layout of two charged units: three units are free, the layout fits them, and the claim still refuses for the reserve of two.
#[test]
fn a_two_unit_claim_one_unit_short_refuses_clean_reserve_before_any_slot_or_extent() {
    let outcome = one_unit_short_refuses(ROOMY, 2, TWO);
    assert!(outcome.before.free_slots > 0, "premise: a slot is free");
    assert!(
        outcome.before.free_set.iter().any(|&(_, len)| len >= 2),
        "premise: a free run fits the layout"
    );
}

/// One unit short on a volume whose slots are all taken: the reserve check comes first, so the refusal is `CleanReserve` and not `ObjectSlotsFull`.
#[test]
fn a_claim_one_unit_short_with_every_slot_taken_still_refuses_clean_reserve() {
    let slots = (UNITS - RESERVE) as usize;
    let outcome = one_unit_short_refuses(slots, 1, ONE);
    assert_eq!(outcome.before.free_slots, 0, "premise: every slot is taken");
}

/// The control with exactly `C + R` units free: the same reservation succeeds, takes one slot and `C` units, and leaves `R` units free.
#[test]
fn a_claim_with_exactly_the_charge_and_the_reserve_free_succeeds_and_leaves_the_reserve() {
    for (charge, body) in [(1, ONE), (2, TWO)] {
        let outcome = claim_after(ROOMY, UNITS - (charge + RESERVE), body);
        assert_eq!(
            outcome.before.free_units,
            charge + RESERVE,
            "premise: the fill leaves C + R units free"
        );
        assert_eq!(outcome.refusal, None, "a claim of {charge} units succeeds");
        assert_eq!(
            outcome.after.free_units, RESERVE,
            "the claim of {charge} units leaves R units free"
        );
        assert_eq!(
            outcome.after.filling_slots,
            outcome.before.filling_slots + 1,
            "the claim takes one slot"
        );
    }
}
