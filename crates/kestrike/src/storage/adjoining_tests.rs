//! The adjoining choice through the eviction step and the headroom stage, on volumes whose layout each case writes: objects of one unit published in address order, with reservations between them that are dropped to leave free runs of known lengths.
//!
//! Every volume has 20 units and a full-extent charge of 4, which each fixture's premise reads back from the placeable count of its free runs. Pieces 0 to 17 take units 0 to 17 in order and units 18 and 19 stay free, so the object at unit 17 has two free units beside it. The hand's candidate is the object at unit 0, the oldest member, whose neighbour at unit 1 is held in both layouts.
//!
//! The ranks are worked by hand from the rule: a return adds `f(before + 1 + after) - f(before) - f(after)` placeable units, `f` the largest multiple of 4 at most its length, and has `before + after` free units beside it.

use super::budget::WorkBudget;
use super::config::StorageConfig;
use super::evict::{Commit, EvictReport, SELECT_MIN};
use super::lookup_tests::{key, lookup, publish, remove};
use super::owner::Storage;
use super::placement::PlacementConfig;
use super::publish_tests::{PAGE, RETRIES, index_config, storage_config};
use super::test_platform::TestPlatform;
use super::volume::VolumeWatermarks;
use super::word::VISITED;
use super::{AllocationId, IO_UNIT, Maintained};
use crate::index::IndexConfig;

const UNITS: usize = 20;
const SLOTS: usize = 24;
const PIECES: u8 = 18;

fn generous() -> WorkBudget {
    WorkBudget::new(1 << 16)
}

/// A storage of [`UNITS`] units whose largest admitted object's first extent spans four units, short of placeable units below `low_units`, holding one-unit objects at every piece outside `holes` and free units at the pieces in `holes`; the identities are indexed by piece.
fn laid_out(holes: &[u8], low_units: u64) -> (Storage<TestPlatform>, Vec<Option<AllocationId>>) {
    laid_out_within(holes, low_units, u64::MAX)
}

/// [`laid_out`] with a retired allowance of `retired_units` units.
fn laid_out_within(
    holes: &[u8],
    low_units: u64,
    retired_units: u64,
) -> (Storage<TestPlatform>, Vec<Option<AllocationId>>) {
    let limits = [SLOTS];
    let fills = [2usize];
    let index = IndexConfig {
        fills: &fills,
        ..index_config(&limits, (1, 1), 1)
    };
    let mut volume = crate::storage::test_volume(UNITS * IO_UNIT, SLOTS);
    volume.maintenance = Some(VolumeWatermarks {
        low_units,
        min_free_slots: 1,
        retired_units,
    });
    let config = StorageConfig {
        lease_limit: 64,
        body_cap: 3 * IO_UNIT,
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
    let mut ids = Vec::new();
    {
        let mut reserved = Vec::new();
        for piece in 0..PIECES {
            if holes.contains(&piece) {
                reserved.push(
                    storage
                        .reserve(Some(4), Some(100), &mut generous())
                        .unwrap(),
                );
                ids.push(None);
            } else {
                ids.push(Some(publish(&storage, key(piece), u64::MAX, &[piece; 100])));
            }
        }
    }
    // Service returns the dropped reservations' extents, one slot a visit.
    let free = (UNITS - usize::from(PIECES) + holes.len()) as u64;
    for _ in 0..4 * holes.len() {
        if storage.domain_report().unwrap().free_units == free {
            break;
        }
        let _ = storage.certify(&mut generous()).unwrap();
        storage.service(&mut generous()).unwrap();
    }
    assert_eq!(
        storage.domain_report().unwrap().free_units,
        free,
        "premise: the dropped reservations returned their units"
    );
    (storage, ids)
}

/// Pieces 3 to 5 free: the objects at units 2 and 6 each complete a charge, and no other return adds a placeable unit.
fn one_run(low_units: u64) -> (Storage<TestPlatform>, Vec<Option<AllocationId>>) {
    let (storage, ids) = laid_out(&[3, 4, 5], low_units);
    assert_eq!(
        storage.domain_report().unwrap().placeable_units,
        0,
        "premise: runs of 3 and 2 units hold no charge of 4"
    );
    (storage, ids)
}

/// Pieces 2 to 6 and 10 to 12 free: the objects at units 1 and 7 have five free units beside them and add no placeable unit, and the objects at units 9 and 13 have three and complete a charge.
fn two_runs() -> (Storage<TestPlatform>, Vec<Option<AllocationId>>) {
    let (storage, ids) = laid_out(&[2, 3, 4, 5, 6, 10, 11, 12], 8);
    assert_eq!(
        storage.domain_report().unwrap().placeable_units,
        4,
        "premise: runs of 5, 3 and 2 units hold one charge of 4"
    );
    (storage, ids)
}

fn step(storage: &Storage<TestPlatform>, budget: &mut WorkBudget) -> EvictReport {
    storage.evict_step(budget, |_, _| true).unwrap()
}

fn victim(report: &EvictReport) -> AllocationId {
    match report.commit {
        Some(Commit::Evicted { victim, .. }) => victim,
        other => panic!("expected an eviction, got {other:?}"),
    }
}

/// Sets the visited bit of the object at `piece` through a lookup that hits it.
fn visit(storage: &Storage<TestPlatform>, ids: &[Option<AllocationId>], piece: u8) {
    let mut reader = storage.register().unwrap();
    drop(lookup(&mut reader, &key(piece), RETRIES).unwrap());
    let slot = ids[usize::from(piece)].unwrap().slot_index();
    assert_ne!(
        storage.live_pool().unwrap().word(slot) & VISITED,
        0,
        "premise: a hit sets the visited bit"
    );
}

#[test]
fn a_storage_evicts_the_hand_s_candidate_until_its_owner_sets_a_window() {
    let (storage, ids) = one_run(8);
    let report = step(&storage, &mut generous());
    assert_eq!(victim(&report), ids[0].unwrap());
    assert!(!report.adjoined);
}

#[test]
fn a_window_takes_the_first_candidate_whose_return_completes_a_charge() {
    let (storage, ids) = one_run(8);
    storage.set_headroom_window(8);
    let report = step(&storage, &mut generous());
    // The hand's candidate at unit 0 ranks (0, 0); the object at unit 2 ranks
    // (4, 3), as the one at unit 6 does behind it.
    assert_eq!(victim(&report), ids[2].unwrap());
    assert!(report.adjoined);
    // The hand still names its own candidate: a step with no window takes it.
    storage.set_headroom_window(0);
    assert_eq!(victim(&step(&storage, &mut generous())), ids[0].unwrap());
}

#[test]
fn placeable_units_rank_ahead_of_the_free_units_beside_an_extent() {
    let (storage, ids) = two_runs();
    storage.set_headroom_window(8);
    // Units 1 and 7 rank (0, 5) and come first; unit 9 ranks (4, 3).
    assert_eq!(victim(&step(&storage, &mut generous())), ids[9].unwrap());
}

#[test]
fn a_visited_member_inside_the_window_is_passed_and_keeps_its_bit() {
    let (storage, ids) = two_runs();
    visit(&storage, &ids, 9);
    storage.set_headroom_window(8);
    // Unit 13 ranks (4, 3) as unit 9 does, and unit 9 is no candidate.
    assert_eq!(victim(&step(&storage, &mut generous())), ids[13].unwrap());
    let slot = ids[9].unwrap().slot_index();
    assert_ne!(storage.live_pool().unwrap().word(slot) & VISITED, 0);
}

#[test]
fn a_candidate_past_the_window_is_not_read() {
    let (storage, ids) = two_runs();
    storage.set_headroom_window(3);
    // The three members past the hand stand at units 1, 7 and 8: the best of
    // them ranks (0, 5), and the first such is the object at unit 1.
    assert_eq!(victim(&step(&storage, &mut generous())), ids[1].unwrap());
}

#[test]
fn a_step_funded_at_its_minimum_walks_no_member_and_takes_the_hand_s_candidate() {
    let (storage, ids) = one_run(8);
    storage.set_headroom_window(8);
    let mut budget = WorkBudget::new(SELECT_MIN + storage.commit_bundle());
    let report = step(&storage, &mut budget);
    assert_eq!(victim(&report), ids[0].unwrap());
    assert_eq!((report.visited, report.adjoined), (1, false));
}

fn removed(storage: &Storage<TestPlatform>) -> AllocationId {
    match storage.maintain(&mut generous()) {
        Ok(Maintained::Open(report)) => {
            assert_eq!(
                report.evicted, 1,
                "premise: the stage read the domain short"
            );
            report.removed[0].unwrap().allocation
        }
        other => panic!("expected an open report, got {other:?}"),
    }
}

#[test]
fn the_headroom_step_behind_a_passed_candidate_takes_the_hand_s() {
    let (storage, ids) = one_run(8);
    storage.set_headroom_window(8);
    assert_eq!(removed(&storage), ids[2].unwrap());
    assert_eq!(storage.adjoined_victims(), 1);
    // A second windowed step would take another member: the object at unit
    // 6 ranks (4, 3) while unit 2 is in flight, and once unit 2 has returned
    // the objects at units 1 and 6 rank (0, 4), above the hand's (0, 0).
    assert_eq!(removed(&storage), ids[0].unwrap());
    assert_eq!(storage.adjoined_victims(), 1);
}

/// The headroom stage's visits of one funded call.
fn headroom_visits(storage: &Storage<TestPlatform>) -> usize {
    match storage.maintain(&mut generous()) {
        Ok(Maintained::Open(report)) => {
            assert_eq!(report.evicted, 0, "premise: no victim fits the allowance");
            report.headroom.visited
        }
        other => panic!("expected an open report, got {other:?}"),
    }
}

#[test]
fn a_passed_candidate_is_the_next_step_s_also_where_the_choice_passed_the_retired_allowance() {
    let (storage, ids) = laid_out_within(&[3, 4, 5], 8, 4);
    // Four leased objects are removed and stay retired behind their leases,
    // which fills the retired allowance of four units: no victim's unit fits
    // beside them, and no step commits.
    let mut reader = storage.register().unwrap();
    let mut leases = Vec::new();
    for piece in 14..PIECES {
        leases.push(lookup(&mut reader, &key(piece), RETRIES).unwrap());
        remove(&storage, &key(piece), ids[usize::from(piece)].unwrap());
    }
    assert_eq!(
        storage.domain_report().unwrap().retired_units,
        4,
        "premise: the removed objects' units are retired"
    );
    storage.set_headroom_window(8);
    // The first step reads the hand's candidate and the eight members past
    // it and chooses the object at unit 2; the second reads the hand's alone.
    assert_eq!(headroom_visits(&storage), 9);
    assert_eq!(headroom_visits(&storage), 1);
    assert_eq!(storage.adjoined_victims(), 0);
    drop(leases);
}
