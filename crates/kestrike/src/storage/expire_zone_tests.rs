//! The expiry sweep's zone and group bounds: a run passes a zone or a group
//! whose bound its sample lies below for one visit, ZONE-BOUND holds over
//! seeded publications, removals and runs of every allowance, and a funded
//! stage still removes every expired resident.
//!
//! The expected visits are counted by hand from the rule the `expire` module
//! states, and the stage's oracle reads the residents' own deadlines, never a
//! bound.

use std::sync::atomic::Ordering;

use super::AllocationId;
use super::budget::WorkBudget;
use super::evict::{SELECT_MIN, SELECT_PER_VISIT};
use super::evict_tests::{drain, generous};
use super::expire::{GROUP, ZONE};
use super::expire_tests::{SECOND, expire, removed, roomy, ticks};
use super::owner::Storage;
use super::publish_tests::TRIES;
use super::seeded::SplitMix64;
use super::tables::SlotState;
use super::test_platform::TestPlatform;
use super::word;
use crate::index::Key;

/// A key no other publication of a case carries.
fn wide_key(n: u32) -> Key {
    let mut key = [0; 32];
    key[..4].copy_from_slice(&n.to_le_bytes());
    key
}

/// Publishes a 24-byte object under `wide_key(n)` with a deadline of
/// `deadline` seconds.
fn publish(storage: &Storage<TestPlatform>, n: u32, deadline: u64) -> AllocationId {
    let mut allocation = storage.reserve(Some(4), Some(24), &mut generous()).unwrap();
    allocation.mark_written();
    allocation
        .complete(wide_key(n), deadline * SECOND, &mut generous())
        .ok()
        .unwrap()
        .publish(TRIES, &mut generous())
        .unwrap()
}

/// What a gate holder reads of the bounds and of the slots they cover.
struct Bounds {
    volume: u32,
    zones: Vec<u32>,
    groups: Vec<u32>,
    /// Each resident's slot and deadline seconds.
    residents: Vec<(usize, u32)>,
    free: usize,
    cursor: usize,
}

fn bounds(storage: &Storage<TestPlatform>) -> Bounds {
    let live = storage.live_pool().unwrap();
    let mut access = live.lock().unwrap();
    let tables = access.tables();
    let residents = (live.records().iter().enumerate())
        .filter(|(_, record)| {
            word::state(record.ident.load(Ordering::Relaxed)) == SlotState::Resident
        })
        .map(|(slot, record)| (slot, record.expires_at_s()))
        .collect();
    Bounds {
        volume: tables.state.earliest_deadline,
        zones: tables.expiry_zones.to_vec(),
        groups: tables.expiry_groups.to_vec(),
        residents,
        free: tables.state.ledger.free,
        cursor: tables.state.cursor_expiry,
    }
}

/// ZONE-BOUND, read from the tables: each group's bound is at or below the
/// bound of every zone in it, and the bounds of a resident's zone, of its
/// group and of the volume are at or below its deadline.
fn assert_zone_bound(storage: &Storage<TestPlatform>, at: &str) {
    let Bounds {
        volume,
        zones,
        groups,
        residents,
        ..
    } = bounds(storage);
    for (zone, &bound) in zones.iter().enumerate() {
        assert!(
            groups[zone / ZONE] <= bound,
            "{at}: group {} above zone {zone}",
            zone / ZONE
        );
    }
    for (slot, deadline) in residents {
        let held = [zones[slot / ZONE], groups[slot / GROUP], volume];
        assert!(
            held.iter().all(|&bound| bound <= deadline),
            "{at}: slot {slot} with deadline {deadline} under zone, group and volume bounds {held:?}"
        );
    }
}

/// Runs the stage until a call neither removes nor stops on its allowance,
/// then requires every resident's deadline to lie past `now`.
fn funded_stage_leaves_no_expired_resident(storage: &Storage<TestPlatform>, now: u64, at: &str) {
    loop {
        let report = expire(storage);
        if removed(&report).is_none() && !report.budget_exhausted {
            break;
        }
    }
    drain(storage);
    for (slot, deadline) in bounds(storage).residents {
        assert!(
            u64::from(deadline) > now,
            "{at}: a funded stage left an expired resident in slot {slot}, deadline {deadline} at {now}"
        );
    }
}

/// Three zones of residents with deadline 1000 and one, in slot 150, with
/// deadline 10, swept at second 50 from slot 0.
///
/// The first run passes zones 0 and 1 by their bounds, one visit each, and
/// scans zone 2 from slot 128 to the candidate in slot 150, 23 visits. The
/// second scans slots 151 to 191, wraps, passes zones 0 and 1 and scans zone
/// 2 again up to its own start at slot 151, since the candidate's deadline
/// stayed in the zone's bound: 41 + 2 + 23 visits. The third scans slots 151
/// to 191, which stores 1000 in the zone, the group and the volume, and
/// passes the whole group at slot 0 for one visit. The volume's bound stops
/// the fourth before any visit.
#[test]
fn a_run_passes_each_zone_and_group_below_its_bound_for_one_visit() {
    let storage = roomy(3 * ZONE);
    for n in 0..3 * ZONE {
        let deadline = if n == 150 { 10 } else { 1000 };
        assert_eq!(publish(&storage, n as u32, deadline).slot_index(), n);
    }
    ticks(&storage, &[Some(50)]);
    let report = expire(&storage);
    assert_eq!((removed(&report), report.visited), (Some(150), 25));
    for visits in [66, 42, 0] {
        let report = expire(&storage);
        assert_eq!((removed(&report), report.visited), (None, visits));
    }
    let settled = bounds(&storage);
    assert_eq!(
        (settled.volume, settled.zones, settled.groups),
        (1000, vec![1000; 3], vec![1000])
    );
}

/// Three zones of residents with deadline 1000, but for slot 0 with deadline
/// 10 and slot 100 with deadline 60, swept at second 50.
///
/// The runs at second 50 remove slot 0 and settle: zone 0, scanned, stores
/// 1000; zone 1, passed inside the group the walk entered, keeps 60, and the
/// group and the volume take that 60 from it. At second 70 the volume's
/// bound starts the sweep and the group's and the zone's lead it to slot
/// 100. A group that took only the bounds of the zones it scanned would
/// store 1000 and leave slot 100 unvisited.
#[test]
fn a_zone_passed_inside_an_entered_group_keeps_its_bound_in_the_group_s_and_the_volume_s() {
    let storage = roomy(3 * ZONE);
    for n in 0..3 * ZONE {
        let deadline = match n {
            0 => 10,
            100 => 60,
            _ => 1000,
        };
        assert_eq!(publish(&storage, n as u32, deadline).slot_index(), n);
    }
    ticks(&storage, &[Some(50)]);
    assert_eq!(removed(&expire(&storage)), Some(0));
    while expire(&storage).visited > 0 {}
    let settled = bounds(&storage);
    assert_eq!(
        (settled.volume, settled.zones, settled.groups),
        (60, vec![1000, 60, 1000], vec![60])
    );
    ticks(&storage, &[Some(70)]);
    assert_eq!(removed(&expire(&storage)), Some(100));
}

/// A bind behind the cursor, in another zone of the cursor's group.
///
/// Slots 0 and 100 expire at second 10 among residents with deadline 1000.
/// Three runs at second 50 remove both and leave the cursor at slot 101,
/// inside zone 1, with zone 0 stored at 1000. A publication with deadline 60
/// then takes the freed slot 0. The cursor's exit from the group stores the
/// group's running least, which the bind lowered to 60, so at second 70 the
/// sweep enters the group and removes slot 0. A bind that lowered only the
/// stored bounds would see the exit store 1000 over them.
#[test]
fn a_bind_behind_the_cursor_in_another_zone_lowers_its_group_s_running_least() {
    let storage = roomy(3 * ZONE);
    for n in 0..3 * ZONE {
        let deadline = if n == 0 || n == 100 { 10 } else { 1000 };
        assert_eq!(publish(&storage, n as u32, deadline).slot_index(), n);
    }
    ticks(&storage, &[Some(50)]);
    assert_eq!(removed(&expire(&storage)), Some(0));
    assert_eq!(removed(&expire(&storage)), Some(100));
    assert_eq!(removed(&expire(&storage)), None);
    let resting = bounds(&storage);
    assert_eq!((resting.cursor, resting.zones[0]), (101, 1000));
    drain(&storage);
    assert_eq!(publish(&storage, 1000, 60).slot_index(), 0);
    while expire(&storage).visited > 0 {}
    assert_zone_bound(&storage, "after the cursor left the group");
    ticks(&storage, &[Some(70)]);
    assert_eq!(removed(&expire(&storage)), Some(0));
}

/// Seeded histories over two groups and part of a third: publications with
/// deadlines up to a minute ahead, or on odd seeds one in a hundred so and
/// the others up to an hour and a half ahead, so few zones hold an expired
/// resident; removals whose freed slots later
/// publications take, runs from the least allowance to 150 visits, so the
/// cursor rests inside zones and groups, and a clock that advances between
/// them. ZONE-BOUND holds after every act, and every fourth round a funded
/// stage leaves no resident whose deadline the clock has reached.
#[test]
fn zone_bound_holds_and_a_funded_stage_removes_every_expired_resident() {
    const SLOTS: usize = 2 * GROUP + 3 * ZONE + 5;
    for seed in 0..4 {
        let mut rng = SplitMix64::new(seed);
        let storage = roomy(SLOTS);
        let minimum = SELECT_MIN + storage.commit_bundle();
        let mut published: Vec<(u32, AllocationId)> = Vec::new();
        let (mut serial, mut now) = (0u32, 10u64);
        for round in 0..160 {
            let at = format!("seed {seed} round {round}");
            now += rng.below(3);
            ticks(&storage, &[Some(now)]);
            let room = bounds(&storage).free.saturating_sub(16);
            for _ in 0..rng.below(400).min(room as u64) {
                let near = seed % 2 == 0 || rng.below(100) == 0;
                let ahead = if near {
                    rng.below(60)
                } else {
                    500 + rng.below(5000)
                };
                let deadline = now + 1 + ahead;
                published.push((serial, publish(&storage, serial, deadline)));
                serial += 1;
            }
            assert_zone_bound(&storage, &at);
            for _ in 0..rng.below(40).min(published.len() as u64) {
                let (n, id) = published.swap_remove(rng.below(published.len() as u64) as usize);
                // The sweep may have removed the object already; either way the slot ends free.
                let _ = storage.remove(&wide_key(n), id, TRIES, &mut generous());
            }
            drain(&storage);
            for _ in 0..rng.below(6) {
                let allowance = minimum + rng.below(150) as usize * SELECT_PER_VISIT;
                storage
                    .expire_step(&mut WorkBudget::new(allowance))
                    .unwrap();
                assert_zone_bound(&storage, &at);
            }
            drain(&storage);
            if round % 4 == 3 {
                funded_stage_leaves_no_expired_resident(&storage, now, &at);
                assert_zone_bound(&storage, &at);
            }
        }
    }
}

/// Control: with the bound of slot 100's zone planted above the slot's
/// deadline, as a bind that skipped the zone's bound would leave it, the run
/// passes the zone and the stage's oracle reports the resident.
#[test]
#[should_panic(expected = "a funded stage left an expired resident in slot 100")]
fn negative_control_a_zone_bound_above_a_deadline_hides_its_resident() {
    let storage = roomy(2 * ZONE);
    for n in 0..2 * ZONE {
        let deadline = if n == 100 { 20 } else { 1000 };
        assert_eq!(publish(&storage, n as u32, deadline).slot_index(), n);
    }
    {
        let live = storage.live_pool().unwrap();
        let mut access = live.lock().unwrap();
        access.tables().expiry_zones[100 / ZONE] = 1000;
    }
    ticks(&storage, &[Some(50)]);
    funded_stage_leaves_no_expired_resident(&storage, 50, "the planted bound");
}
