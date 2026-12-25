//! The expiry sweep's zone bounds: a zone the sample has not reached costs one visit, a bind behind the cursor
//! in the cursor's zone lowers the bound the zone takes, and under seeded binds, removals and runs of every
//! allowance no zone's bound lies above a resident's deadline and a sweep at rest leaves no expired resident.
//!
//! Every expected value comes from the deadlines the test itself gave: the visit counts are counted by hand
//! from the rule the `expire` module states, one visit per zone passed whole and one per slot walked, and the
//! seeded history is judged against the test's own record of which slot holds which deadline.

use super::budget::WorkBudget;
use super::evict::{SELECT_MIN, SELECT_PER_VISIT};
use super::evict_tests::drain;
use super::expire_tests::{expire, publish, removed, roomy, ticks};
use super::owner::Storage;
use super::seeded::SplitMix64;
use super::tables::EXPIRY_ZONE;
use super::test_platform::TestPlatform;

/// The expiry cursor, the running least of its zone and every zone's bound.
fn zones(storage: &Storage<TestPlatform>) -> (usize, u32, Vec<u32>) {
    let live = storage.live_pool().unwrap();
    let mut access = live.lock().unwrap();
    let tables = access.tables();
    (
        tables.state.cursor_expiry,
        tables.state.zone_earliest,
        tables.expiry_zones.to_vec(),
    )
}

/// Three full zones of residents with deadline 100 and one resident, the third slot of the last zone, with
/// deadline 10. At sample 10 the first run passes two zones for one visit each and walks three slots to its
/// candidate: five visits, where a walk of every slot makes 131. The second run walks the 61 slots left of the
/// last zone, whose bound takes the removed deadline, passes two zones and walks the three slots of the last
/// zone that close its pass: 66 visits. The third run walks the same 61 slots, after which the last zone's
/// bound is 100, and passes three zones: 64 visits. The fourth visits nothing, the volume's bound being 100.
#[test]
fn a_zone_the_sample_has_not_reached_costs_one_visit() {
    let storage = roomy(3 * EXPIRY_ZONE);
    let early = 2 * EXPIRY_ZONE + 2;
    for slot in 0..3 * EXPIRY_ZONE {
        let deadline = if slot == early { 10 } else { 100 };
        assert_eq!(publish(&storage, slot as u8 + 1, deadline), slot);
    }
    assert_eq!(zones(&storage).2, [100, 100, 10]);
    ticks(&storage, &[Some(10)]);
    let report = expire(&storage);
    assert_eq!((removed(&report), report.visited), (Some(early), 5));
    assert!(!report.wrapped && !report.budget_exhausted);
    let report = expire(&storage);
    assert_eq!((removed(&report), report.visited), (None, 66));
    assert!(report.wrapped && !report.budget_exhausted);
    assert_eq!(zones(&storage), (early + 1, 100, vec![100, 100, 10]));
    let report = expire(&storage);
    assert_eq!((removed(&report), report.visited), (None, 64));
    assert_eq!(zones(&storage).2, [100, 100, 100]);
    assert_eq!(expire(&storage).visited, 0);
    drain(&storage);
}

/// How the test plants a bind that skips the running least of the cursor's zone.
#[derive(Clone, Copy, PartialEq, Eq)]
enum Omit {
    /// The bind as the pool makes it.
    Nothing,
    /// The running least of the cursor's zone goes back to its value before the bind.
    ZoneMinimum,
}

/// A bind behind the expiry cursor in the cursor's zone, with a deadline below every deadline the walk of that
/// zone folded: the bound the zone takes at its last slot covers the bind, so the run at the bind's deadline
/// walks the zone and removes the resident.
///
/// Two zones of residents with deadline 100 and one, in slot 3, with deadline 10. At sample 10 the first run
/// removes slot 3 and the second closes the pass with the cursor at slot 4, the removed deadline behind it
/// folded into no running least: 60 slots to the end of zone 0, zone 1 for one visit and the four slots that
/// close the pass, 65 visits. The service returns slot 3, and the next bind, with deadline 20, takes it. The
/// third run walks the 60 slots left of zone 0, whose bound then is 20, and passes both zones: 62 visits. The
/// run at sample 20 passes zone 1 and stops at slot 3 on its fourth slot of zone 0: five visits.
///
/// `Omit::ZoneMinimum` takes the bind's deadline out of the running least of the cursor's zone. Zone 0 then
/// takes the bound 100, the run at sample 20 passes both zones, and its wrap publishes 100 as the volume's
/// bound, so no later run at that sample visits anything.
fn bind_behind_the_cursor_in_its_zone(omit: Omit) {
    let storage = roomy(2 * EXPIRY_ZONE);
    for slot in 0..2 * EXPIRY_ZONE {
        let deadline = if slot == 3 { 10 } else { 100 };
        assert_eq!(publish(&storage, slot as u8 + 1, deadline), slot);
    }
    ticks(&storage, &[Some(10)]);
    assert_eq!(removed(&expire(&storage)), Some(3));
    drain(&storage);
    let report = expire(&storage);
    assert_eq!((removed(&report), report.visited), (None, 65));
    let before = zones(&storage);
    assert_eq!(before, (4, 100, vec![10, 100]));
    assert_eq!(
        publish(&storage, 200, 20),
        3,
        "the bind lands behind the cursor"
    );
    assert_eq!(zones(&storage), (4, 20, vec![10, 100]));
    if omit == Omit::ZoneMinimum {
        let live = storage.live_pool().unwrap();
        let mut access = live.lock().unwrap();
        access.tables().state.zone_earliest = before.1;
    }
    let report = expire(&storage);
    assert_eq!((removed(&report), report.visited), (None, 62));
    assert!(
        zones(&storage).2[0] <= 20,
        "zone 0 took a bound above the bind's deadline"
    );
    assert_eq!(
        expire(&storage).visited,
        0,
        "the volume's bound is the bind's deadline"
    );
    ticks(&storage, &[Some(20)]);
    let report = expire(&storage);
    assert_eq!((removed(&report), report.visited), (Some(3), 5));
    drain(&storage);
}

#[test]
fn a_bind_behind_the_cursor_in_its_zone_lowers_the_bound_the_zone_takes() {
    bind_behind_the_cursor_in_its_zone(Omit::Nothing);
}

#[test]
#[should_panic(expected = "zone 0 took a bound above the bind's deadline")]
fn negative_control_an_omitted_zone_minimum_raises_the_zone_bound_above_the_bind() {
    bind_behind_the_cursor_in_its_zone(Omit::ZoneMinimum);
}

/// A seeded history over four zones: each round returns what the last removals left, binds a few keys with
/// deadlines one to forty seconds ahead into the free slots, moves the clock by up to three seconds and runs
/// the sweep, to rest or for a few calls, at an allowance of one to three hundred visits. The test keeps its
/// own record of the deadline it gave each slot. After every bind and every run, each zone's bound is at or
/// below the recorded deadline of each resident slot of the zone; every removal names a slot whose recorded
/// deadline the sample has reached; and a sweep at rest, a call that visits nothing, leaves no recorded
/// deadline at or below the sample.
#[test]
fn no_zone_bound_lies_above_a_resident_deadline_and_a_sweep_at_rest_leaves_no_expired_resident() {
    const SLOTS: usize = 4 * EXPIRY_ZONE;
    let storage = roomy(SLOTS);
    let mut rng = SplitMix64::new(0x00C0_FFEE);
    // The deadline the test gave the resident of each slot, and the key of each slot's last resident.
    let mut deadlines: [Option<u64>; SLOTS] = [None; SLOTS];
    let mut resident_keys = [false; 256];
    let mut key_of_slot = [0u8; SLOTS];
    let mut now = 1u64;
    let (mut binds, mut removals, mut rests) = (0u32, 0u32, 0u32);
    let check = |deadlines: &[Option<u64>; SLOTS]| {
        let bounds = zones(&storage).2;
        for (slot, deadline) in deadlines.iter().enumerate() {
            if let Some(deadline) = *deadline {
                assert!(
                    u64::from(bounds[slot / EXPIRY_ZONE]) <= deadline,
                    "slot {slot} with deadline {deadline} under the bound {bounds:?}"
                );
            }
        }
    };
    for _ in 0..400 {
        drain(&storage);
        for _ in 0..rng.below(24) {
            let free = deadlines.iter().filter(|held| held.is_none()).count();
            let key = rng.below(256) as u8;
            if free == 0 || resident_keys[usize::from(key)] {
                continue;
            }
            let deadline = now + 1 + rng.below(40);
            let slot = publish(&storage, key, deadline);
            assert_eq!(
                deadlines[slot].replace(deadline),
                None,
                "a bind into a held slot"
            );
            (resident_keys[usize::from(key)], key_of_slot[slot]) = (true, key);
            binds += 1;
            check(&deadlines);
        }
        now += rng.below(4);
        ticks(&storage, &[Some(now)]);
        let visits = [1, 3, 7, 64, 300][rng.below(5) as usize];
        let allowance = SELECT_MIN + storage.commit_bundle() + (visits - 1) * SELECT_PER_VISIT;
        let to_rest = rng.below(2) == 0;
        let calls = if to_rest {
            usize::MAX
        } else {
            rng.below(6) as usize
        };
        for _ in 0..calls {
            let report = storage
                .expire_step(&mut WorkBudget::new(allowance))
                .unwrap();
            if let Some(slot) = removed(&report) {
                let deadline = deadlines[slot]
                    .take()
                    .expect("a removal of a slot with no resident");
                assert!(
                    deadline <= now,
                    "slot {slot} removed at {now} ahead of {deadline}"
                );
                resident_keys[usize::from(key_of_slot[slot])] = false;
                removals += 1;
            } else {
                assert_eq!(report.commit, None);
            }
            check(&deadlines);
            if report.commit.is_none() && report.visited == 0 {
                assert!(
                    deadlines.iter().flatten().all(|&deadline| deadline > now),
                    "a sweep at rest at {now} over {deadlines:?}"
                );
                rests += 1;
                break;
            }
        }
    }
    // The history exercised what it judges.
    assert!(
        binds > 1_000 && removals > 500 && rests > 100,
        "{binds} {removals} {rests}"
    );
}
