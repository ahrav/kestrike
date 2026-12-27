//! Headroom on a volume of one-unit residents whose largest object charges
//! 63 units: the loose units keep the policy's victims one for one with the
//! claims while the whole charges stand, and a broken charge comes back from
//! neighbours within the wait and one charge.

use super::budget::WorkBudget;
use super::geometry::EXTENT_PAYLOAD;
use super::lookup_tests::{publish, remove};
use super::maintain::DomainReport;
use super::maintain_tests::storage_arena;
use super::owner::Storage;
use super::test_platform::TestPlatform;
use super::volume::VolumeWatermarks;
use super::{IO_UNIT, Maintained};
use crate::index::Key;

/// The body cap of a three-extent object, whose first extent charges 63
/// units.
const THREE: usize = 2 * EXTENT_PAYLOAD as usize + 1000;
/// Three charges of 63 units.
const LOW: u64 = 189;
/// The loose units beside the watermark: one less than the charge.
const LOOSE: u64 = 62;

fn storage(units: usize) -> Storage<TestPlatform> {
    let marks = VolumeWatermarks {
        low_units: LOW,
        min_free_slots: 1,
        retired_units: u64::MAX,
        apart_units: u64::MAX,
        read_units: 0,
        spare_rights: 0,
    };
    storage_arena(units, Some(marks), THREE, 1, 1, units + 64)
}

fn key(n: u32) -> Key {
    let mut key = [0x5a; 32];
    key[..4].copy_from_slice(&n.to_le_bytes());
    key
}

fn generous() -> WorkBudget {
    WorkBudget::new(1 << 16)
}

fn maintain(storage: &Storage<TestPlatform>) {
    assert!(matches!(
        storage.maintain(&mut generous()),
        Ok(Maintained::Open(_))
    ));
}

fn domain(storage: &Storage<TestPlatform>) -> DomainReport {
    storage.domain_report().unwrap()
}

/// Publishes one-unit residents under the keys from `next` on until the
/// free units stand at the watermark and its loose units, with no
/// maintenance call between them.
fn fill(storage: &Storage<TestPlatform>, next: &mut u32) -> Vec<(u32, super::AllocationId)> {
    let body = vec![7; IO_UNIT - 300];
    let mut residents = Vec::new();
    while domain(storage).free_units > LOW + LOOSE {
        residents.push((*next, publish(storage, key(*next), u64::MAX, &body)));
        *next += 1;
    }
    residents
}

/// A full volume of one-unit residents takes 2,000 further one-unit objects,
/// one maintenance call behind each. The free units and the units in flight
/// never pass the watermark, its 62 loose units and one victim, and the
/// placeable units never fall under the watermark: each claim takes a loose
/// unit, and headroom evicts one policy victim for it. A headroom that reads
/// the placeable units alone lets the first claim split a whole charge,
/// which fails the second bound, and then evicts residents by the hundred,
/// which fails the first.
#[test]
fn one_unit_claims_leave_the_whole_charges_and_cost_one_victim_each() {
    let storage = storage(2048);
    let mut next = 0;
    fill(&storage, &mut next);
    let body = vec![7; IO_UNIT - 300];
    for _ in 0..2000 {
        publish(&storage, key(next), u64::MAX, &body);
        next += 1;
        maintain(&storage);
        let read = domain(&storage);
        assert!(
            read.free_units + read.in_flight_units <= LOW + LOOSE + 1,
            "{read:?}"
        );
        assert!(read.placeable_units >= LOW, "{read:?}");
    }
}

/// The policy's victims lie apart: the volume fills in address order, then
/// every second resident is removed and returned and a later key fills its
/// hole, 32 holes at a time, so the hand meets the older half first, each
/// between two younger neighbours. Held claims of 63 units then split a
/// whole charge. Headroom brings the placeable units back to the watermark
/// with at most 1,134 units evicted, 18 charges of 63: 16 charges the policy
/// gives up while no placeable unit comes back, one charge of neighbours,
/// and one charge more of the policy's victims, which the stage evicts at
/// the run's end while the neighbours' units of earlier calls have returned
/// and count neither in flight nor as placeable until the last of them
/// does. A headroom that keeps to the policy's victims evicts the
/// older half, some 4,000 units, before two of its victims touch.
#[test]
fn a_split_charge_comes_back_from_neighbours_within_the_wait_and_one_charge() {
    let storage = storage(8192);
    let mut next = 0;
    let first = fill(&storage, &mut next);
    for batch in first.chunks(64) {
        let mut holes = 0;
        for (n, id) in batch.iter().skip(1).step_by(2) {
            remove(&storage, &key(*n), *id);
            holes += 1;
        }
        let _ = storage.certify(&mut generous()).unwrap();
        while domain(&storage).free_units < LOW + LOOSE + holes {
            storage.service(&mut generous()).unwrap();
        }
        fill(&storage, &mut next);
    }
    assert_eq!(domain(&storage).placeable_units, LOW);
    let held = [62 * IO_UNIT - 2048, IO_UNIT - 300].map(|body| {
        storage
            .reserve(Some(0), Some(body), &mut generous())
            .unwrap()
    });
    assert!(domain(&storage).placeable_units < LOW);
    let before = storage.maintain_totals().evicted_units;
    for _ in 0..4000 {
        let read = domain(&storage);
        if read.placeable_units >= LOW && read.in_flight == 0 {
            break;
        }
        maintain(&storage);
    }
    let read = domain(&storage);
    assert!(read.placeable_units >= LOW, "{read:?}");
    let evicted = storage.maintain_totals().evicted_units - before;
    assert!(evicted <= 18 * 63, "{evicted} units evicted");
    drop(held);
}
