//! An `Admit` decision and the reservation that follows it.
//!
//! `Admit` claims no extent, slot or index entry and grants no publication authority or freshness; the
//! reservation that follows applies its own cutoff, gate, extent and slot checks and may still refuse.
//!
//! Every test runs over a volume of five units and four slots with a clean reserve of one unit, so four units are
//! claimable while nothing is held. A scene builds the storage, takes its steps, gathers what it saw into a value and
//! lets the storage go; the test asserts on that value afterwards. What
//! a scene compares is the pool report (the ledger and the escrow of promised units among its fields), every slot's
//! state and incarnation, and the engine ledger's used bytes.
//!
//! The first test judges the decision alone: one Admit, then four more of the same candidate, beside a held
//! allocation, leave all three as they were. The other three judge the reservation that follows an Admit, made by
//! `Storage::reserve` with the lengths the decision was made for: it is granted when exactly the admitted units are
//! claimable, refused `CleanReserve` when one unit fewer is, and refused `Closed` after a close. Each refusal has a
//! sibling in the same test that takes the same steps without the shortfall or the close and is granted.

use super::admission::{Admitted, Decision};
use super::budget::WorkBudget;
use super::config::StorageConfig;
use super::layout::IO_UNIT;
use super::owner::{PoolReport, Storage};
use super::placement::PlacementConfig;
use super::reserve::ReserveError;
use super::tables::{SlotIndex, SlotState};
use super::test_platform::TestPlatform;
use super::writable_tests::charge;

const PAGE: usize = 4096;
const SLOTS: usize = 4;
const UNITS: usize = 5;
/// The clean reserve of `crate::storage::test_volume`, in units.
const RESERVE: usize = 1;
const METADATA_CAP: usize = 64;
const BODY_CAP: usize = 2 * IO_UNIT;
/// The candidate every Admit is decided for, as metadata and body bytes: the largest object, which charges
/// [`LARGE_UNITS`].
const LARGE: (usize, usize) = (METADATA_CAP, BODY_CAP);
const LARGE_UNITS: usize = 3;
/// A candidate of one unit.
const SMALL: (usize, usize) = (1, 1);

fn storage() -> Storage<TestPlatform> {
    let config = StorageConfig {
        page_size: PAGE,
        engine_budget: 1 << 24,
        body_cap: BODY_CAP,
        metadata_cap: Some(METADATA_CAP),
        lease_limit: 1024,
        object_rights: 64,
        reader_limit: 4,
        volume: crate::storage::test_volume(UNITS * IO_UNIT, SLOTS),
    };
    Storage::initialize(
        &config.validate().unwrap(),
        &PlacementConfig { control_home: 0 },
        TestPlatform::heap(PAGE),
    )
    .unwrap()
}

#[unit_fixture]
/// Enough for one reservation: the gate try, the update, a slot take and the extent search.
fn budget() -> WorkBudget {
    WorkBudget::new(1 << 10)
}

/// What an Admit must leave alone.
#[derive(Debug, Clone, PartialEq, Eq)]
struct Snapshot {
    pool: PoolReport,
    slots: Vec<Option<(SlotState, u32)>>,
    engine_used: usize,
}

impl Snapshot {
    #[unit_fixture]
    /// The free payload bytes of the pool ledger, zero when the report holds no ledger.
    fn free(&self) -> usize {
        self.pool.ledger.map_or(0, |ledger| ledger.raw.free)
    }
}

fn snapshot(storage: &Storage<TestPlatform>) -> Snapshot {
    let pool = storage.pool_report().unwrap();
    Snapshot {
        pool,
        slots: (0..pool.descriptor.slot_count)
            .map(|slot| storage.slot_state(SlotIndex(slot)))
            .collect(),
        engine_used: storage.engine_used(),
    }
}

#[unit_fixture]
/// The decision for `candidate`, when it is an Admit.
fn admit(storage: &Storage<TestPlatform>, candidate: (usize, usize)) -> Option<Admitted> {
    match storage.decide_admission(Some(candidate.0), Some(candidate.1)) {
        Decision::Admit(admitted) => Some(admitted),
        _ => None,
    }
}

#[unit_fixture]
/// The reservation with the lengths of `candidate`, which an Admit was decided for: the units it holds, cancelled
/// again before the return, or its refusal. `kept` receives the snapshot taken while a granted reservation is held,
/// and whether its cancel then succeeded.
fn reserve_as(
    storage: &Storage<TestPlatform>,
    candidate: (usize, usize),
    kept: &mut Option<(Snapshot, bool)>,
) -> Result<usize, ReserveError> {
    let allocation = storage.reserve(Some(candidate.0), Some(candidate.1), &mut budget())?;
    let units = allocation.locator().len_units() as usize;
    let held = snapshot(storage);
    *kept = Some((held, allocation.cancel().is_ok()));
    Ok(units)
}

/// One Admit and four more of the same candidate, decided beside one held allocation.
#[derive(Debug)]
struct Decided {
    /// The units the storage charges the candidate of each of the five decisions, `None` for a decision other than
    /// Admit.
    units: Vec<Option<u64>>,
    before: Snapshot,
    after_one: Snapshot,
    after_five: Snapshot,
}

/// The pool report with its escrow, the slots and the engine ledger read the same before an Admit, after it and
/// after four more Admits of the same candidate. A held allocation gives the snapshot a filling slot and reserved
/// bytes, so the comparison is over a pool that is not empty.
#[test]
fn an_admit_once_and_repeated_leaves_the_pool_report_the_slots_and_the_engine_ledger_unchanged() {
    let decided = {
        let storage = storage();
        let held = storage.reserve(Some(SMALL.0), Some(SMALL.1), &mut budget());
        let before = snapshot(&storage);
        let mut units = vec![admit(&storage, LARGE).map(|_| charge(&storage, LARGE.0, LARGE.1))];
        let after_one = snapshot(&storage);
        for _ in 0..4 {
            units.push(admit(&storage, LARGE).map(|_| charge(&storage, LARGE.0, LARGE.1)));
        }
        let after_five = snapshot(&storage);
        let held = held.is_ok();
        (
            held,
            Decided {
                units,
                before,
                after_one,
                after_five,
            },
        )
    };
    let (held, decided) = decided;
    assert!(
        held,
        "premise: an allocation is held while the Admits are decided"
    );
    assert_eq!(
        decided.units,
        [Some(LARGE_UNITS as u64); 5],
        "premise: every decision is an Admit of the candidate's units"
    );
    assert_eq!(
        decided.before.free(),
        (UNITS - 1) * IO_UNIT,
        "premise: the snapshot reads the held unit out of the free bytes"
    );
    assert_eq!(
        decided.before.pool.escrow_units, 0,
        "premise: nothing is promised before the Admit"
    );
    assert_eq!(decided.after_one, decided.before, "one Admit");
    assert_eq!(
        decided.after_five, decided.before,
        "five Admits of the same candidate"
    );
}

/// A reservation after an Admit, with `holding` one-unit allocations held before the decision.
#[derive(Debug)]
struct Followed {
    /// Whether every held allocation was granted.
    held: bool,
    admitted: Option<u64>,
    before: Snapshot,
    after_admit: Snapshot,
    /// The reservation with the candidate's lengths, when the decision was an Admit: its units, or its refusal.
    reserved: Option<Result<usize, ReserveError>>,
    /// The snapshot while the granted reservation was held, and whether its cancel succeeded.
    granted: Option<(Snapshot, bool)>,
    /// The snapshot after the reservation returned.
    after: Snapshot,
}

#[unit_fixture]
/// Holds `holding` one-unit allocations, decides [`LARGE`], closes the storage when `close` says so, then reserves
/// with the lengths the decision was made for.
fn followed(holding: usize, close: bool) -> Followed {
    let storage = storage();
    let held: Vec<_> = (0..holding)
        .map(|_| storage.reserve(Some(SMALL.0), Some(SMALL.1), &mut budget()))
        .collect();
    let before = snapshot(&storage);
    let admitted = admit(&storage, LARGE);
    let after_admit = snapshot(&storage);
    if close {
        storage.close();
    }
    let mut granted = None;
    let reserved = admitted
        .as_ref()
        .map(|_| reserve_as(&storage, LARGE, &mut granted));
    let after = snapshot(&storage);
    Followed {
        held: held.iter().all(Result::is_ok),
        admitted: admitted.map(|_| charge(&storage, LARGE.0, LARGE.1)),
        before,
        after_admit,
        reserved,
        granted,
        after,
    }
}

/// With one unit held, the free units are the admitted object's three and the clean reserve's one, so exactly the
/// admitted units are claimable. The Admit changes nothing and the reservation that follows is granted all three,
/// leaving the reserve free and nothing promised.
#[test]
fn the_reservation_after_an_admit_is_granted_when_exactly_its_units_are_claimable() {
    let scene = followed(UNITS - RESERVE - LARGE_UNITS, false);
    assert!(scene.held, "premise: the held allocation is granted");
    assert_eq!(
        scene.admitted,
        Some(LARGE_UNITS as u64),
        "premise: the candidate is admitted"
    );
    assert_eq!(
        scene.before.free(),
        (LARGE_UNITS + RESERVE) * IO_UNIT,
        "premise: the free units are the candidate's and the clean reserve"
    );
    assert_eq!(
        scene.before.pool.escrow_units, 0,
        "premise: nothing is promised before the Admit"
    );
    assert_eq!(scene.after_admit, scene.before, "the Admit");
    assert_eq!(
        scene.reserved,
        Some(Ok(LARGE_UNITS)),
        "the reservation after the Admit"
    );
    let (granted, cancelled) = scene
        .granted
        .expect("a granted reservation leaves its snapshot");
    assert_eq!(
        granted.free(),
        RESERVE * IO_UNIT,
        "the grant leaves the clean reserve free"
    );
    assert_eq!(granted.pool.escrow_units, 0, "the grant promises nothing");
    assert!(cancelled, "the granted reservation cancels");
}

/// With two units held, one unit fewer than the admitted object's is claimable. The Admit is still given and changes
/// nothing, and the reservation that follows is refused for capacity with the pool report, the slots and the engine
/// ledger as they were. The sibling holds one unit fewer and is granted.
#[test]
fn the_reservation_after_an_admit_one_unit_short_is_refused_for_capacity_and_changes_nothing() {
    let short = followed(UNITS - RESERVE - LARGE_UNITS + 1, false);
    let sibling = followed(UNITS - RESERVE - LARGE_UNITS, false);
    assert!(short.held, "premise: the held allocations are granted");
    assert_eq!(
        short.admitted,
        Some(LARGE_UNITS as u64),
        "premise: the candidate is admitted"
    );
    assert_eq!(
        short.before.free(),
        (LARGE_UNITS + RESERVE - 1) * IO_UNIT,
        "premise: the free units are one fewer than the candidate's and the clean reserve"
    );
    assert_eq!(short.after_admit, short.before, "the Admit");
    assert_eq!(
        short.reserved,
        Some(Err(ReserveError::CleanReserve)),
        "the reservation after the Admit"
    );
    assert_eq!(short.after, short.before, "the refused reservation");
    assert_eq!(
        sibling.reserved,
        Some(Ok(LARGE_UNITS)),
        "sibling: one more claimable unit is granted"
    );
}

/// An Admit followed by a close: the reservation reads the cutoff itself and is refused `Closed`, with the pool
/// report, the slots and the engine ledger as they were before the Admit. The sibling takes the same steps without
/// the close and is granted.
#[test]
fn the_reservation_after_an_admit_and_a_close_is_refused_closed_and_changes_nothing() {
    let closed = followed(0, true);
    let sibling = followed(0, false);
    assert_eq!(
        closed.admitted,
        Some(LARGE_UNITS as u64),
        "premise: the candidate is admitted"
    );
    assert_eq!(closed.after_admit, closed.before, "the Admit");
    assert_eq!(
        closed.reserved,
        Some(Err(ReserveError::Closed)),
        "the reservation after the close"
    );
    assert_eq!(closed.after, closed.before, "the refused reservation");
    assert_eq!(
        sibling.reserved,
        Some(Ok(LARGE_UNITS)),
        "sibling: without the close the reservation is granted"
    );
}
