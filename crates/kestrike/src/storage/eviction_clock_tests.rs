//! The admission clock of the headroom stage: "with `C` positive, a headroom stage whose read is short of units
//! alone selects a victim only on the clock's credit", the credit being the units claims took and the units of
//! the claims refused for space since the stage before, "at most `C`"; "a committed victim spends its units, so
//! the credit can stand below zero"; and a run of victims starts where "the credit holds `Q` units".
//!
//! Each test fills a small volume until it reads short of units, sets the clock, and then counts the victims that
//! runs of funded `Storage::maintain` calls evict behind claims the test makes. Every expected count is worked
//! from the units of the claims and of the victims: one-unit objects in the first, the second and the fifth
//! test, three-unit victims behind one-unit claims in the third. A stage that ignores the clock evicts down to
//! the watermark in the first run of calls of each test, four victims in the first, where the clock allows none;
//! one that leaves refused claims out evicts none behind the refused claim; one that forgets a victim's units
//! beyond its credit evicts behind every claim of the third test; one that holds a shortage of slots to the
//! credit evicts none in the fourth; and one that starts a run behind any credit, or ends it behind its first
//! victim, evicts where the fifth counts none, or one victim where it counts three.
//!
//! Every run of calls is longer than the members it could evict and the calls a victim's return takes, so a
//! count read after it is settled.

use super::budget::WorkBudget;
use super::config::StorageConfig;
use super::lookup_tests::{key, publish};
use super::maintain_tests::ready;
use super::owner::Storage;
use super::placement::PlacementConfig;
use super::publish_tests::{PAGE, index_config, storage_config};
use super::reserve::ReserveError;
use super::test_platform::TestPlatform;
use super::volume::VolumeWatermarks;
use super::{IO_UNIT, Maintained};
use crate::index::IndexConfig;

/// Calls of one run: more than the members of any fixture here and the calls a victim's return takes.
const RUN: usize = 60;

/// Runs [`RUN`] funded maintenance calls, every one of which must report open, and returns the victims evicted
/// since the storage began.
fn settle(storage: &Storage<TestPlatform>) -> u64 {
    for _ in 0..RUN {
        let result = storage.maintain(&mut WorkBudget::new(1 << 16));
        assert!(
            matches!(result, Ok(Maintained::Open(_))),
            "premise: a funded call on a live storage reports open, got {result:?}"
        );
    }
    storage.maintain_totals().evicted
}

/// A claim of one unit, dropped at once where it is admitted.
fn claim(storage: &Storage<TestPlatform>) -> Result<(), ReserveError> {
    storage
        .reserve(Some(4), Some(100), &mut WorkBudget::new(1 << 16))
        .map(drop)
}

/// The storage of `maintain_tests::ready(5)`, sixteen units of one-unit objects with a watermark of five units,
/// filled with fifteen objects beside its one-unit clean reserve: four units short, with slots to spare.
fn filled() -> Storage<TestPlatform> {
    let storage = ready(5);
    for n in 1..=15 {
        publish(&storage, key(n), u64::MAX, &[n; 100]);
    }
    let domain = storage.domain_report().unwrap();
    assert_eq!(
        (
            domain.members,
            domain.free_units,
            domain.placeable_units,
            domain.low_units
        ),
        (15, 1, 1, 5),
        "premise: fifteen members leave one free unit under a watermark of five"
    );
    assert!(
        domain.free_slots > domain.min_free_slots,
        "premise: slots stay free above their watermark"
    );
    storage
}

/// An indexed storage of `units` units and `slots` slots that admits bodies of up to `body_cap` bytes under
/// `marks`.
fn storage(
    units: usize,
    slots: usize,
    body_cap: usize,
    marks: VolumeWatermarks,
) -> Storage<TestPlatform> {
    let limits = [slots];
    let fills = [2usize];
    let index = IndexConfig {
        fills: &fills,
        ..index_config(&limits, (1, 1), 1)
    };
    let mut volume = crate::storage::test_volume(units * IO_UNIT, slots);
    volume.maintenance = Some(marks);
    let config = StorageConfig {
        lease_limit: 64,
        body_cap,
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

/// A volume four units short evicts nothing while no claim came since the clock began. A refused claim of one
/// unit then buys one victim of one unit and an admitted one buys the next, and with the clock ended the stage
/// evicts down to its watermark: three victims more, which leave eleven members and five free units.
#[test]
fn a_shortage_of_units_evicts_what_claims_took_or_were_refused_and_no_more() {
    let storage = filled();
    storage.set_eviction_clock(8, 0);
    let idle = settle(&storage);
    // The one free unit is the clean reserve, so a claim of one unit is refused for space.
    let refusal = claim(&storage);
    let refused = settle(&storage);
    // The victim's unit returned, and two free units admit a claim of one beside the reserve.
    publish(&storage, key(16), u64::MAX, &[16; 100]);
    let admitted = settle(&storage);
    let credit = storage.eviction_credit();
    storage.set_eviction_clock(0, 0);
    let ended = settle(&storage);
    let domain = storage.domain_report().unwrap();
    assert_eq!(
        refusal.err(),
        Some(ReserveError::CleanReserve),
        "premise: a claim of the clean reserve's unit is refused for space"
    );
    assert_eq!(
        (idle, refused, admitted, credit),
        (0, 1, 2, 0),
        "victims after no claim, after a refused claim and after an admitted one, and the credit left"
    );
    assert_eq!(
        (ended, domain.members, domain.free_units),
        (5, 11, 5),
        "with the clock ended the stage evicts to its watermark"
    );
}

/// Five refused claims of one unit behind a cap of three units buy three victims.
#[test]
fn the_credit_holds_at_most_the_cap() {
    let storage = filled();
    storage.set_eviction_clock(3, 0);
    let idle = settle(&storage);
    let refusals = [(); 5].map(|()| claim(&storage).err());
    let evicted = settle(&storage);
    assert_eq!(
        refusals,
        [Some(ReserveError::CleanReserve); 5],
        "premise: every claim of the clean reserve's unit is refused for space"
    );
    assert_eq!(
        (idle, evicted, storage.eviction_credit()),
        (0, 3, 0),
        "victims before the claims and behind them, and the credit left"
    );
}

/// A victim of three units behind a claim of one leaves the clock two units below zero, and the next victim
/// waits for three more units of claims: none behind the first and the second, one behind the third.
#[test]
fn a_victim_beyond_its_credit_is_paid_back_before_the_next() {
    let marks = VolumeWatermarks {
        low_units: 5,
        min_free_slots: 1,
        retired_units: u64::MAX,
    };
    // Bodies of up to three units, whose records take four, and twenty-one records of three units: one free unit.
    let storage = storage(64, 40, 3 * IO_UNIT, marks);
    for n in 1..=21 {
        publish(&storage, key(n), u64::MAX, &vec![n; 3 * IO_UNIT - 512]);
    }
    let filled = storage.domain_report().unwrap();
    storage.set_eviction_clock(8, 0);
    let idle = settle(&storage);
    let refusal = claim(&storage);
    let mut read = Vec::new();
    read.push((settle(&storage), storage.eviction_credit()));
    for n in 101..=103 {
        publish(&storage, key(n), u64::MAX, &[n; 100]);
        read.push((settle(&storage), storage.eviction_credit()));
    }
    assert_eq!(
        (filled.members, filled.free_units, filled.placeable_units),
        (21, 1, 0),
        "premise: twenty-one records of three units leave one free unit and no whole charge"
    );
    assert_eq!(
        (idle, refusal.err()),
        (0, Some(ReserveError::CleanReserve)),
        "premise: no victim before a claim, and a claim of the clean reserve's unit is refused for space"
    );
    assert_eq!(
        read,
        [(1, -2), (1, -1), (1, 0), (2, -2)],
        "victims and credit behind the refused claim and behind each of three admitted claims of one unit"
    );
}

/// A shortage of slots selects its victim with no credit, and the victim's unit leaves the clock one below zero.
#[test]
fn a_shortage_of_slots_evicts_whatever_the_credit() {
    let marks = VolumeWatermarks {
        low_units: 2,
        min_free_slots: 2,
        retired_units: u64::MAX,
    };
    let storage = storage(64, 8, 200, marks);
    for n in 1..=7 {
        publish(&storage, key(n), u64::MAX, &[n; 100]);
    }
    let filled = storage.domain_report().unwrap();
    storage.set_eviction_clock(4, 0);
    let evicted = settle(&storage);
    assert_eq!(
        (filled.free_slots, filled.min_free_slots),
        (1, 2),
        "premise: seven members of eight slots leave one slot free under a watermark of two"
    );
    assert!(
        filled.placeable_units >= filled.low_units,
        "premise: the units stand above their watermark: {filled:?}"
    );
    assert_eq!(
        (evicted, storage.eviction_credit()),
        (1, -1),
        "the victim of the slots' shortage and the credit it left"
    );
}

/// Behind a run of three units, two units of refused claims evict nothing and the third starts a run of three
/// victims of one unit; two admitted claims of one unit then evict nothing and the third starts the next run.
#[test]
fn a_run_of_victims_waits_for_its_units_of_credit_and_lasts_while_credit_is_left() {
    let storage = filled();
    storage.set_eviction_clock(8, 3);
    let mut read = Vec::new();
    let mut refusals = Vec::new();
    for _ in 0..3 {
        refusals.push(claim(&storage).err());
        read.push(settle(&storage));
    }
    // The run's three units returned: four free units admit three claims of one beside the reserve.
    for n in 16..=18 {
        publish(&storage, key(n), u64::MAX, &[n; 100]);
        read.push(settle(&storage));
    }
    assert_eq!(
        refusals,
        [Some(ReserveError::CleanReserve); 3],
        "premise: every claim of the clean reserve's unit is refused for space"
    );
    assert_eq!(
        (read, storage.eviction_credit()),
        (vec![0, 0, 3, 3, 3, 6], 0),
        "victims behind each of three refused and three admitted claims of one unit, and the credit left"
    );
}
