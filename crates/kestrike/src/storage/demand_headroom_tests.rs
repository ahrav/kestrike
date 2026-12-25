//! The headroom stage under a demand window, through `Storage`: the stage evicts for whole extents of the largest size the traffic asked for lately, where with no window it evicts for whole charges of the largest extent the configuration admits.
//!
//! The fixture is a volume of 32 units whose largest admitted object charges 8 units, a clean reserve of one unit and a unit watermark of 9, the least the configuration admits: the reserve and the largest object. Thirty-one one-unit objects fill it beside the reserve; they lie in address order from unit 0, the order SIEVE's hand reaches them in, and unit 31 is free.
//! With no window the stage reads short until two whole charges of 8 units are free. With a window whose reservations all named one unit, every free unit counts, and the stage evicts eight objects. A claim of three units then prices the stock at three units, and the stage evicts until whole extents of three units cover the watermark.

use super::budget::WorkBudget;
use super::config::StorageConfig;
use super::lookup_tests::{key, publish};
use super::maintain::DomainReport;
use super::owner::Storage;
use super::placement::PlacementConfig;
use super::publish_tests::{PAGE, index_config, storage_config};
use super::test_platform::TestPlatform;
use super::volume::VolumeWatermarks;
use super::{IO_UNIT, Maintained};
use crate::index::IndexConfig;

/// Units of the volume.
const UNITS: usize = 32;
/// Slots: one for each unit and spare ones, so no slot watermark binds.
const SLOTS: usize = 40;
/// The unit watermark: the reserve and the largest object's charge.
const LOW: u64 = 9;
/// The full-extent charge the body cap gives: seven units of body behind the header.
const CHARGE: u64 = 8;

fn storage() -> Storage<TestPlatform> {
    storage_of(UNITS, LOW, 7 * IO_UNIT + 100, 0)
}

/// A storage of `units` units whose bodies hold up to `body_cap` bytes, with a unit watermark of `low` and `block_roots` sequence arena roots, which objects of several extents need.
fn storage_of(
    units: usize,
    low: u64,
    body_cap: usize,
    block_roots: usize,
) -> Storage<TestPlatform> {
    let limits = vec![SLOTS];
    let fills = vec![2usize];
    let index = IndexConfig {
        fills: &fills,
        ..index_config(&limits, (1, 1), 1)
    };
    let mut volume = crate::storage::test_volume(units * IO_UNIT, SLOTS);
    volume.maintenance = Some(VolumeWatermarks {
        low_units: low,
        min_free_slots: 1,
        retired_units: u64::MAX,
    });
    volume.block_roots = block_roots;
    if block_roots > 0 {
        volume.alloc_search_words = crate::storage::work_bound(units as u64, SLOTS, 64);
    }
    let config = StorageConfig {
        lease_limit: 64,
        body_cap,
        volume,
        ..storage_config(SLOTS)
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

/// Publishes one-unit objects under keys 1 to 31, which leaves the reserve's unit free.
fn fill(storage: &Storage<TestPlatform>) {
    for n in 1..UNITS as u8 {
        publish(storage, key(n), u64::MAX, &[n; 100]);
    }
    let domain = storage.domain_report().unwrap();
    assert_eq!(
        (domain.free_units, domain.placeable_units, domain.members),
        (1, 0, UNITS - 1),
        "premise: thirty-one one-unit objects leave one unit free"
    );
}

/// Calls `maintain` until a call reports no more work, and returns the domain it leaves.
fn settle(storage: &Storage<TestPlatform>) -> DomainReport {
    for _ in 0..400 {
        let report = match storage.maintain(&mut WorkBudget::new(1 << 16)) {
            Ok(Maintained::Open(report)) => report,
            other => panic!("expected an open report, got {other:?}"),
        };
        if !report.more_work {
            let domain = storage.domain_report().unwrap();
            assert_eq!(
                (domain.in_flight, domain.in_flight_units),
                (0, 0),
                "premise: a settled volume holds no eviction in flight"
            );
            return domain;
        }
    }
    panic!("maintenance reported more work for 400 calls");
}

/// The fixture's premise and the control: an empty volume holds four charges of 8 units, and with no window the stage evicts until two whole charges are free, sixteen objects or more for a watermark of 9.
#[test]
fn with_no_window_headroom_evicts_until_whole_charges_adjoin() {
    let storage = storage();
    let empty = storage.domain_report().unwrap();
    assert_eq!(
        (empty.placeable_units, empty.stock_units, empty.demand_units),
        (4 * CHARGE, 4 * CHARGE, CHARGE),
        "premise: the body cap gives a full-extent charge of 8 units"
    );
    fill(&storage);
    let settled = settle(&storage);
    let evicted = storage.maintain_totals().evicted;
    assert!(
        evicted >= 2 * CHARGE,
        "{evicted} evictions cannot free two charges of {CHARGE} units"
    );
    assert!(settled.placeable_units >= 2 * CHARGE);
    assert_eq!(
        (settled.stock_units, settled.demand_units),
        (settled.placeable_units, CHARGE),
        "with no window the stock is the placeable count at the full charge"
    );
}

/// Under a window whose reservations all named one unit the stage evicts eight objects, the units the watermark lacks, where the control evicts sixteen; a claim of three units then raises the demanded charge, and the stage evicts until three whole extents of three units are free.
#[test]
fn under_a_window_headroom_evicts_for_the_extent_the_traffic_asked_for() {
    let storage = storage();
    assert!(storage.set_demand_window(64));
    fill(&storage);
    let settled = settle(&storage);
    assert_eq!(storage.maintain_totals().evicted, 8);
    // Units 0 to 7 and unit 31 are free.
    assert_eq!(
        (
            settled.free_units,
            settled.placeable_units,
            settled.stock_units,
            settled.demand_units
        ),
        (LOW, CHARGE, LOW, 1),
        "every free unit counts at a demanded charge of one unit"
    );

    // The claim takes units 0 to 2 and leaves units 3 to 7 and unit 31 free.
    publish(&storage, key(100), u64::MAX, &[7; 2 * IO_UNIT + 100]);
    let raised = storage.domain_report().unwrap();
    assert_eq!(
        (raised.free_units, raised.stock_units, raised.demand_units),
        (6, 3, 3),
        "the claim of three units prices the stock at three units"
    );
    let settled = settle(&storage);
    // Units 8 to 11 return in the hand's order: units 3 to 11 hold three extents of three units and one charge of 8.
    assert_eq!(storage.maintain_totals().evicted, 8 + 4);
    assert_eq!(
        (
            settled.free_units,
            settled.placeable_units,
            settled.stock_units,
            settled.demand_units
        ),
        (10, CHARGE, 9, 3)
    );
}

/// With units in escrow the predicate reads the placeable units, since a builder places whole charges: a volume whose stock at four units covers the watermark beside the escrow, and whose whole charges do not, reads short once a builder holds a promise, and not before it.
#[test]
fn under_a_window_an_escrow_reads_the_placeable_units() {
    // A two-extent object, the largest the storage admits: 63 units and 1.
    let two = super::geometry::EXTENT_PAYLOAD as usize + 1000;
    // Four units of record behind the four metadata bytes `publish` adds.
    let four = 4 * IO_UNIT - 300;
    // The one-unit reserve plus the largest object's charge.
    let low = 65;
    let storage = storage_of(228, low, two, 1);
    assert!(storage.set_demand_window(64));
    for n in 1..=10 {
        publish(&storage, key(n), u64::MAX, &vec![n; four]);
    }
    // Ten objects of four units leave one free run of 188 units: two charges of 63, and 47 extents of four units.
    let settled = settle(&storage);
    assert_eq!(storage.maintain_totals().evicted, 0);
    assert_eq!(
        (
            settled.free_units,
            settled.placeable_units,
            settled.stock_units,
            settled.demand_units,
            settled.escrow_units
        ),
        (188, 126, 188, 4, 0)
    );

    let builder = storage
        .promise(Some(0), Some(two), &mut WorkBudget::new(1 << 16))
        .unwrap();
    let promised = storage.domain_report().unwrap();
    // The stock less the escrow, 124 units, covers the watermark; the placeable units less the escrow, 62, do not.
    assert_eq!(
        (
            promised.placeable_units,
            promised.stock_units,
            promised.demand_units,
            promised.escrow_units
        ),
        (126, 188, 4, 64)
    );
    let mut calls = 0;
    while storage.maintain_totals().evicted == 0 {
        match storage.maintain(&mut WorkBudget::new(1 << 16)) {
            Ok(Maintained::Open(_)) => {}
            other => panic!("expected an open report, got {other:?}"),
        }
        calls += 1;
        assert!(
            calls < 20,
            "no eviction while the placeable units less the escrow are below the watermark"
        );
    }
    drop(builder);
}
