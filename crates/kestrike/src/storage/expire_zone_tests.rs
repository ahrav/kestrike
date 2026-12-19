//! The expiry sweep's deadline zones: a zone whose bound lies above the
//! sample costs one visit, a bind lowers its zone's bound, the sweep raises
//! a bound only at the last slot of a zone it examined from the first, a
//! bind behind the cursor of that zone enters the bound the sweep stores,
//! and under generated histories every bound stays at or below its
//! residents' deadlines while a funded loop removes every expired resident.
//! The same cases stand for the regions of 64 zones, on a table of two
//! regions and a short one.

use std::sync::atomic::Ordering;

use super::budget::WorkBudget;
use super::evict::{SELECT_MIN, SELECT_PER_VISIT};
use super::evict_tests::{drain, generous};
use super::expire_tests::{SECOND, earliest_deadline, expire, publish, removed, roomy, ticks};
use super::lookup_tests::{key, lookup};
use super::owner::Storage;
use super::publish_tests::RETRIES;
use super::tables::{DEADLINE_REGION, DEADLINE_ZONE, SlotState};
use super::test_platform::TestPlatform;
use super::word;

/// Three whole zones and a short one.
const SLOTS: usize = 3 * DEADLINE_ZONE + 8;
const ZONES: usize = 4;
/// The deadline of every resident the cases do not single out.
const LATE: u64 = 100;

/// The bound of every zone, in zone order.
fn zone_bounds(storage: &Storage<TestPlatform>) -> Vec<u32> {
    let live = storage.live_pool().unwrap();
    let mut access = live.lock().unwrap();
    access.tables().deadline_zones.to_vec()
}

/// Slots of `zone`.
fn zone_len(zone: usize) -> usize {
    (SLOTS - zone * DEADLINE_ZONE).min(DEADLINE_ZONE)
}

/// Each resident's slot and deadline in whole seconds.
fn residents(storage: &Storage<TestPlatform>) -> Vec<(usize, u32)> {
    let live = storage.live_pool().unwrap();
    let _access = live.lock().unwrap();
    live.records()
        .iter()
        .enumerate()
        .filter(|(_, record)| {
            word::state(record.ident.load(Ordering::Relaxed)) == SlotState::Resident
        })
        .map(|(slot, record)| (slot, record.expires_at_s()))
        .collect()
}

/// The bound of every region, in region order.
fn region_bounds(storage: &Storage<TestPlatform>) -> Vec<u32> {
    let live = storage.live_pool().unwrap();
    let mut access = live.lock().unwrap();
    access.tables().deadline_regions.to_vec()
}

/// The bound invariant: the bounds of a resident's zone and region and the
/// volume's bound lie at or below the resident's deadline.
fn assert_bounds_hold(storage: &Storage<TestPlatform>, at: &str) {
    let bounds = zone_bounds(storage);
    let regions = region_bounds(storage);
    let volume = earliest_deadline(storage);
    for (slot, deadline) in residents(storage) {
        let zone = bounds[slot / DEADLINE_ZONE];
        assert!(
            zone <= deadline,
            "{at}: slot {slot} has deadline {deadline} under a zone bound of {zone}"
        );
        let region = regions[slot / DEADLINE_REGION];
        assert!(
            region <= deadline,
            "{at}: slot {slot} has deadline {deadline} under a region bound of {region}"
        );
        assert!(
            volume <= deadline,
            "{at}: slot {slot} has deadline {deadline} under a volume bound of {volume}"
        );
    }
}

/// One expiry step funded for `visits` visits beside its removal.
fn expire_funded(storage: &Storage<TestPlatform>, visits: usize) -> super::expire::ExpiryReport {
    let allowance = SELECT_MIN + storage.commit_bundle() + (visits - 1) * SELECT_PER_VISIT;
    storage
        .expire_step(&mut WorkBudget::new(allowance))
        .unwrap()
}

/// A full table whose one early resident sits at `at`.
fn full_but_for(at: usize) -> Storage<TestPlatform> {
    let storage = roomy(SLOTS);
    for n in 0..SLOTS {
        let deadline = if n == at { 10 } else { LATE };
        assert_eq!(
            publish(&storage, n as u8, deadline),
            n,
            "a fresh table binds its slots in order"
        );
    }
    storage
}

/// The one expired resident of a full table is removed for one visit per
/// zone before its own and one per slot of its zone up to it, wherever it
/// sits: at a zone's first slot, inside a zone, at a zone's last slot and
/// in the short last zone. The pass after the removal examines that zone
/// alone, whose bound still holds the removed deadline; the call that
/// passes the zone's last slot after that raises the bound, every zone is
/// then passed on its bound, and the wrap raises the volume's bound, so the
/// sweep rests.
#[test]
fn a_zone_bounded_above_the_sample_costs_one_visit() {
    for at in [0, DEADLINE_ZONE + 5, 3 * DEADLINE_ZONE - 1, SLOTS - 1] {
        let storage = full_but_for(at);
        let (zone, offset) = (at / DEADLINE_ZONE, at % DEADLINE_ZONE);
        let mut expected = vec![LATE as u32; ZONES];
        expected[zone] = 10;
        assert_eq!(zone_bounds(&storage), expected, "binds bound their zones");
        ticks(&storage, &[Some(50)]);
        let report = expire(&storage);
        assert_eq!(removed(&report), Some(at), "expired at {at}");
        assert_eq!(report.visited, zone + offset + 1, "expired at {at}");
        assert_bounds_hold(&storage, "after the removal");
        // The rest of the zone, each other zone on its bound, and the zone's
        // slots up to the removed one again, which ends the call's one pass.
        let report = expire(&storage);
        assert_eq!(removed(&report), None);
        assert_eq!(
            (report.visited, report.wrapped),
            (zone_len(zone) + ZONES - 1, true),
            "the pass after the removal at {at}"
        );
        if at + 1 == SLOTS {
            // The removal's own run wrapped, so this call ended its pass at
            // the table's end with the zone examined whole and raised.
            assert_eq!(earliest_deadline(&storage), LATE as u32);
        } else {
            assert_eq!(earliest_deadline(&storage), 10, "the removed deadline");
            // The zone's remaining slots, whose last stores the zone's
            // bound, and every other zone on its bound; the pass then ends
            // inside the zone it began in, whose slots up to the removed
            // one it examines, or, where the removed slot was the zone's
            // last, passes that zone whole on its raised bound.
            let report = expire(&storage);
            let visits = match offset + 1 == zone_len(zone) {
                true => ZONES,
                false => zone_len(zone) + ZONES - 1,
            };
            assert_eq!(
                (report.visited, report.wrapped),
                (visits, true),
                "the pass that raises the bound at {at}"
            );
        }
        assert_eq!(zone_bounds(&storage), [LATE as u32; ZONES]);
        assert_eq!(earliest_deadline(&storage), LATE as u32);
        assert_eq!(expire(&storage).visited, 0, "the sweep rests");
        assert_bounds_hold(&storage, "at rest");
        drain(&storage);
    }
}

/// A bind with the volume's earliest deadline in a zone the sweep would pass
/// on its bound lowers that bound, so a sample at the deadline finds the
/// resident for one visit per earlier zone and one per slot up to it. With
/// `omit` the zone's bound goes back to its value before the bind: the
/// sweep runs, since the volume's bound fell, and passes the zone.
fn bind_in_a_passed_zone(omit: bool) {
    const CALLS: usize = 4;
    let residents = 2 * DEADLINE_ZONE + 22;
    let storage = roomy(SLOTS);
    for n in 0..residents {
        assert_eq!(publish(&storage, n as u8, LATE), n);
    }
    let before = zone_bounds(&storage);
    assert_eq!(before, [LATE as u32, LATE as u32, LATE as u32, u32::MAX]);
    let slot = publish(&storage, residents as u8, 20);
    assert_eq!(slot, residents, "the bind lands in the third zone");
    let zone = slot / DEADLINE_ZONE;
    assert_eq!(zone_bounds(&storage)[zone], 20);
    assert_eq!(earliest_deadline(&storage), 20);
    if omit {
        let live = storage.live_pool().unwrap();
        let mut access = live.lock().unwrap();
        access.tables().deadline_zones[zone] = before[zone];
    }
    ticks(&storage, &[Some(20)]);
    for call in 1..=CALLS {
        let report = expire(&storage);
        if removed(&report) == Some(slot) {
            assert_eq!(report.visited, zone + slot % DEADLINE_ZONE + 1);
            drain(&storage);
            return;
        }
        assert_eq!(removed(&report), None, "call {call}: {report:?}");
    }
    panic!("the resident bound in a passed zone was not the candidate within {CALLS} calls");
}

#[test]
fn a_bind_lowers_its_zone_s_bound_and_the_sweep_finds_it() {
    bind_in_a_passed_zone(false);
}

#[test]
#[should_panic(expected = "was not the candidate within 4 calls")]
fn negative_control_an_omitted_zone_minimum_keeps_the_bind_in_a_passed_zone() {
    bind_in_a_passed_zone(true);
}

/// The expiry cursor.
fn cursor(storage: &Storage<TestPlatform>) -> usize {
    let live = storage.live_pool().unwrap();
    let mut access = live.lock().unwrap();
    access.tables().state.cursor_expiry
}

/// A zone the sweep examines over many calls, three visits a call, takes
/// the deadline of a resident bound behind the cursor meanwhile. The second
/// zone's one early resident is removed, and the pass after it examines the
/// zone again; once the cursor is past the freed slot, a bind with deadline
/// 60 lands there, behind the cursor, below every resident the sweep passed
/// in the zone. The call that passes the zone's last slot stores 60, and a
/// sample of 60 finds the resident. With `omit` the least the sweep keeps
/// for the zone goes back to its value before the bind: the zone's bound
/// becomes the other residents' 100 and the sweep passes the zone.
fn bind_behind_the_cursor_of_a_tracked_zone(omit: bool) {
    const CALLS: usize = 4;
    let at = DEADLINE_ZONE + 6;
    let storage = full_but_for(at);
    ticks(&storage, &[Some(50)]);
    let found = (0..8).any(|_| removed(&expire_funded(&storage, 3)) == Some(at));
    assert!(found, "the early resident is removed within eight calls");
    let mut wrapped = false;
    let behind = (0..200).any(|_| {
        wrapped |= expire_funded(&storage, 3).wrapped;
        wrapped && (at + 1..2 * DEADLINE_ZONE).contains(&cursor(&storage))
    });
    assert!(
        behind,
        "the next pass examines the zone past the freed slot"
    );
    drain(&storage);
    let least = {
        let live = storage.live_pool().unwrap();
        let mut access = live.lock().unwrap();
        let tables = access.tables();
        assert_eq!(
            tables.state.zone_resume, tables.state.cursor_expiry,
            "the sweep tracks the zone"
        );
        tables.state.zone_earliest
    };
    assert_eq!(least, LATE as u32, "the residents the sweep passed");
    assert_eq!(
        publish(&storage, 250, 60),
        at,
        "the bind takes the freed slot"
    );
    if omit {
        let live = storage.live_pool().unwrap();
        let mut access = live.lock().unwrap();
        access.tables().state.zone_earliest = least;
    }
    let left = (0..200).any(|_| {
        expire_funded(&storage, 3);
        !(DEADLINE_ZONE..2 * DEADLINE_ZONE).contains(&cursor(&storage))
    });
    assert!(left, "the cursor leaves the zone");
    if !omit {
        assert_eq!(zone_bounds(&storage)[1], 60, "the stored bound");
        assert_bounds_hold(&storage, "after the zone's last slot");
    }
    ticks(&storage, &[Some(60)]);
    for call in 1..=CALLS {
        let report = expire(&storage);
        if removed(&report) == Some(at) {
            drain(&storage);
            return;
        }
        assert_eq!(removed(&report), None, "call {call}: {report:?}");
    }
    panic!("the resident bound behind the cursor was not the candidate within {CALLS} calls");
}

#[test]
fn a_bind_behind_the_cursor_enters_the_bound_its_tracked_zone_takes() {
    bind_behind_the_cursor_of_a_tracked_zone(false);
}

#[test]
#[should_panic(expected = "was not the candidate within 4 calls")]
fn negative_control_an_omitted_zone_least_raises_the_bound_above_a_bind_behind_the_cursor() {
    bind_behind_the_cursor_of_a_tracked_zone(true);
}

/// A run that enters a zone behind its first slot leaves the zone's bound
/// as it is when it passes the zone's last slot, since it examined only
/// part of the zone. The second zone's first slot holds the one early
/// resident, the cursor is placed six slots past it, and a call funded for
/// exactly the zone's remaining slots passes them, every resident there
/// late. The bound stays at the early deadline, so the next call, which
/// passes every other zone on its bound, examines the zone and removes the
/// early resident.
#[test]
fn a_run_that_enters_a_zone_behind_its_first_slot_keeps_the_zone_s_bound() {
    let at = DEADLINE_ZONE;
    let storage = full_but_for(at);
    ticks(&storage, &[Some(50)]);
    {
        let live = storage.live_pool().unwrap();
        let mut access = live.lock().unwrap();
        access.tables().state.cursor_expiry = at + 6;
    }
    let report = expire_funded(&storage, DEADLINE_ZONE - 6);
    assert_eq!(
        (removed(&report), report.visited, cursor(&storage)),
        (None, DEADLINE_ZONE - 6, 2 * DEADLINE_ZONE),
        "the run ends at the zone's last slot"
    );
    assert_eq!(zone_bounds(&storage)[1], 10, "the bound the bind left");
    assert_bounds_hold(&storage, "after the partial zone");
    let report = expire(&storage);
    assert_eq!(removed(&report), Some(at));
    assert_eq!(report.visited, ZONES - 1 + 1, "three zones and one slot");
    drain(&storage);
}

/// An expired resident a lease holds keeps its zone's bound at its
/// deadline: every pass examines that zone, counts the resident held and
/// passes the other zones on their bounds, and the pass after the release
/// removes it.
#[test]
fn a_leased_expired_resident_keeps_its_zone_examined_until_its_release() {
    let at = DEADLINE_ZONE + 9;
    let storage = roomy(SLOTS);
    for n in 0..SLOTS {
        publish(&storage, n as u8, if n == at { 50 } else { LATE });
    }
    let mut reader = storage.register().unwrap();
    ticks(&storage, &[Some(1)]);
    let lease = lookup(&mut reader, &key(at as u8), RETRIES).unwrap();
    ticks(&storage, &[Some(50)]);
    for pass in 1..=3 {
        let report = expire(&storage);
        let counted = (report.commit, report.held, report.visited);
        assert_eq!(counted, (None, 1, DEADLINE_ZONE + ZONES - 1), "pass {pass}");
        assert_eq!(zone_bounds(&storage)[1], 50, "pass {pass}");
    }
    drop(lease);
    let report = expire(&storage);
    assert_eq!(removed(&report), Some(at));
    assert_eq!(report.visited, 1 + at % DEADLINE_ZONE + 1);
    drain(&storage);
}

/// A sequence of draws from a linear congruential generator.
struct Draws(u64);

impl Draws {
    fn below(&mut self, bound: u64) -> u64 {
        self.0 = self
            .0
            .wrapping_mul(6_364_136_223_846_793_005)
            .wrapping_add(1_442_695_040_888_963_407);
        (self.0 >> 33) % bound
    }
}

/// Slots in the free set.
fn free_slots(storage: &Storage<TestPlatform>) -> usize {
    let live = storage.live_pool().unwrap();
    let mut access = live.lock().unwrap();
    access.tables().state.ledger.free
}

/// Generated histories of binds with deadlines up to forty seconds ahead,
/// clock steps, evictions, slot service and expiry steps funded for one to
/// ninety visits: after every step each zone's bound and the volume's lie
/// at or below the deadlines of their residents, and at the end a funded
/// loop that runs until the sweep rests leaves no resident whose deadline
/// the sample has reached. The tables hold three zones and a short one, a
/// zone and one slot, two whole zones, and one zone.
#[test]
fn generated_histories_keep_the_bounds_below_their_residents_and_a_funded_loop_removes_the_expired()
{
    let tables = [SLOTS, DEADLINE_ZONE + 1, 2 * DEADLINE_ZONE, DEADLINE_ZONE];
    for (seed, slots) in (1..=64u64).flat_map(|seed| tables.map(|slots| (seed, slots))) {
        let storage = roomy(slots);
        let mut draws = Draws(seed);
        let (mut now, mut keys) = (10u64, 0u32);
        ticks(&storage, &[Some(now)]);
        for step in 0..600 {
            match draws.below(8) {
                0..=3 => {
                    if free_slots(&storage) > 0 {
                        let mut key = [0xA5; 32];
                        key[..4].copy_from_slice(&keys.to_le_bytes());
                        let deadline = now + 1 + draws.below(40);
                        super::lookup_tests::publish(&storage, key, deadline * SECOND, &[7; 20]);
                        keys += 1;
                    }
                }
                4 => {
                    now += draws.below(3);
                    ticks(&storage, &[Some(now)]);
                }
                5 => {
                    storage.evict_step(&mut generous(), |_, _| true).unwrap();
                }
                6 => drain(&storage),
                _ => {
                    expire_funded(&storage, 1 + draws.below(90) as usize);
                }
            }
            assert_bounds_hold(
                &storage,
                &format!("seed {seed}, {slots} slots, step {step}"),
            );
        }
        now += 5;
        ticks(&storage, &[Some(now)]);
        let mut calls = 0;
        loop {
            let report = expire(&storage);
            if report.visited == 0 && report.commit.is_none() {
                break;
            }
            calls += 1;
            assert!(
                calls < 4 * slots,
                "seed {seed}, {slots} slots: the sweep does not rest"
            );
            assert_bounds_hold(
                &storage,
                &format!("seed {seed}, {slots} slots, call {calls}"),
            );
        }
        let late: Vec<(usize, u32)> = residents(&storage)
            .into_iter()
            .filter(|&(_, deadline)| u64::from(deadline) <= now)
            .collect();
        assert_eq!(
            late,
            [],
            "seed {seed}, {slots} slots: residents the funded loop left"
        );
        drain(&storage);
    }
}

/// Two whole regions and a short one of a zone and six slots.
const WIDE: usize = 2 * DEADLINE_REGION + DEADLINE_ZONE + 6;

/// Binds an object of a key made from `n` with a deadline of `deadline`
/// seconds and returns its slot.
fn bind(storage: &Storage<TestPlatform>, n: u32, deadline: u64) -> usize {
    let mut key = [0x5A; 32];
    key[..4].copy_from_slice(&n.to_le_bytes());
    super::lookup_tests::publish(storage, key, deadline * SECOND, &[7; 20]).slot_index()
}

/// A table of [`WIDE`] slots whose first `residents` slots hold late
/// residents, but for an early one at `early`.
fn wide(residents: usize, early: Option<usize>) -> Storage<TestPlatform> {
    let storage = roomy(WIDE);
    for n in 0..residents {
        let deadline = if Some(n) == early { 10 } else { LATE };
        assert_eq!(bind(&storage, n as u32, deadline), n);
    }
    storage
}

/// The one expired resident of a full table of three regions is removed for
/// one visit for the region before its own, one for each zone of its region
/// before its own and one for each slot of its zone up to it. The two
/// passes after the removal pass the other regions on their bounds and end
/// with every bound raised, so the sweep rests.
#[test]
fn a_region_bounded_above_the_sample_costs_one_visit() {
    let at = DEADLINE_REGION + 3 * DEADLINE_ZONE + 5;
    let storage = wide(WIDE, Some(at));
    assert_eq!(region_bounds(&storage), [LATE as u32, 10, LATE as u32]);
    ticks(&storage, &[Some(50)]);
    let report = expire(&storage);
    assert_eq!(removed(&report), Some(at));
    assert_eq!(
        report.visited,
        1 + 3 + 6,
        "a region, three zones, six slots"
    );
    // The rest of the zone and of the region's zones, the short region and
    // the first on their bounds, and the removed slot's region again up to
    // the slot: three zones and six slots.
    let again = (DEADLINE_ZONE - 6) + (64 - 4) + 1 + 1 + 3 + 6;
    let report = expire(&storage);
    assert_eq!((removed(&report), report.visited), (None, again));
    assert_eq!(region_bounds(&storage)[1], 10, "the removed deadline");
    let report = expire(&storage);
    assert_eq!((removed(&report), report.visited), (None, again));
    assert_eq!(region_bounds(&storage), [LATE as u32; 3]);
    assert_eq!(earliest_deadline(&storage), LATE as u32);
    assert_eq!(expire(&storage).visited, 0, "the sweep rests");
    assert_bounds_hold(&storage, "at rest");
    drain(&storage);
}

/// A bind with the volume's earliest deadline in a region the sweep would
/// pass on its bound lowers that bound, so a sample at the deadline finds
/// the resident for one visit per earlier region and one per slot of its
/// zone up to it. With `omit` the region's bound goes back to its value
/// before the bind, and the sweep passes the region.
fn bind_in_a_passed_region(omit: bool) {
    const CALLS: usize = 4;
    let residents = 2 * DEADLINE_REGION + 10;
    let storage = wide(residents, None);
    let before = region_bounds(&storage);
    assert_eq!(before, [LATE as u32; 3]);
    let slot = bind(&storage, residents as u32, 20);
    assert_eq!(slot, residents, "the bind lands in the third region");
    assert_eq!(region_bounds(&storage)[2], 20);
    if omit {
        let live = storage.live_pool().unwrap();
        let mut access = live.lock().unwrap();
        access.tables().deadline_regions[2] = before[2];
    }
    ticks(&storage, &[Some(20)]);
    for call in 1..=CALLS {
        let report = expire(&storage);
        if removed(&report) == Some(slot) {
            assert_eq!(report.visited, 2 + slot % DEADLINE_ZONE + 1);
            drain(&storage);
            return;
        }
        assert_eq!(removed(&report), None, "call {call}: {report:?}");
    }
    panic!("the resident bound in a passed region was not the candidate within {CALLS} calls");
}

#[test]
fn a_bind_lowers_its_region_s_bound_and_the_sweep_finds_it() {
    bind_in_a_passed_region(false);
}

#[test]
#[should_panic(expected = "was not the candidate within 4 calls")]
fn negative_control_an_omitted_region_minimum_keeps_the_bind_in_a_passed_region() {
    bind_in_a_passed_region(true);
}

/// A run that enters a region behind its first slot leaves the region's
/// bound as it is when it passes the region's last slot, since it passed
/// only part of the region. The second region's first slot holds the one
/// early resident, the cursor is placed at the region's second zone, and a
/// call funded for exactly the region's other 63 zones passes each on its
/// bound. The region's bound stays at the early deadline, so the next call,
/// which passes the other regions on their bounds, enters the region and
/// removes the early resident.
#[test]
fn a_run_that_enters_a_region_behind_its_first_slot_keeps_the_region_s_bound() {
    let at = DEADLINE_REGION;
    let storage = wide(WIDE, Some(at));
    ticks(&storage, &[Some(50)]);
    {
        let live = storage.live_pool().unwrap();
        let mut access = live.lock().unwrap();
        access.tables().state.cursor_expiry = at + DEADLINE_ZONE;
    }
    let report = expire_funded(&storage, 63);
    assert_eq!(
        (removed(&report), report.visited, cursor(&storage)),
        (None, 63, 2 * DEADLINE_REGION),
        "the run ends at the region's last slot"
    );
    assert_eq!(region_bounds(&storage)[1], 10, "the bound the bind left");
    assert_bounds_hold(&storage, "after the partial region");
    let report = expire(&storage);
    assert_eq!(removed(&report), Some(at));
    assert_eq!(report.visited, 2 + 1, "two regions and one slot");
    drain(&storage);
}

/// A region the sweep passes over many calls, forty visits a call, takes
/// the deadline of a resident bound behind the cursor meanwhile. The second
/// region's one early resident, in its first zone, is removed, and the pass
/// after it examines that zone again and stores its bound; once the cursor
/// is two zones into the region, a bind with deadline 60 lands in the freed
/// slot, behind the cursor, below every bound the sweep passed in the
/// region. The call that passes the region's last slot stores 60, and a
/// sample of 60 finds the resident. With `omit` the least the sweep keeps
/// for the region goes back to its value before the bind: the region's
/// bound becomes 100, the sweep passes the region whole, and the wrap
/// after it publishes 100.
fn bind_behind_the_cursor_of_a_tracked_region(omit: bool) {
    const CALLS: usize = 4;
    let at = DEADLINE_REGION + 5;
    let storage = wide(WIDE, Some(at));
    ticks(&storage, &[Some(50)]);
    assert_eq!(removed(&expire_funded(&storage, 40)), Some(at));
    let mut wrapped = false;
    let inside = DEADLINE_REGION + 2 * DEADLINE_ZONE..2 * DEADLINE_REGION;
    let behind = (0..400).any(|_| {
        wrapped |= expire_funded(&storage, 40).wrapped;
        wrapped && inside.contains(&cursor(&storage))
    });
    assert!(behind, "the next pass is two zones into the region");
    drain(&storage);
    let least = {
        let live = storage.live_pool().unwrap();
        let mut access = live.lock().unwrap();
        let tables = access.tables();
        assert_eq!(
            tables.state.region_resume, tables.state.cursor_expiry,
            "the sweep tracks the region"
        );
        tables.state.region_earliest
    };
    assert_eq!(least, LATE as u32, "the bounds the sweep passed");
    assert_eq!(
        bind(&storage, WIDE as u32, 60),
        at,
        "the bind takes the freed slot"
    );
    if omit {
        let live = storage.live_pool().unwrap();
        let mut access = live.lock().unwrap();
        access.tables().state.region_earliest = least;
    }
    // One visit for each zone left of the region, each passed on its bound:
    // the call ends at the region's last slot, where the bound is stored.
    let rest = 2 * DEADLINE_REGION - cursor(&storage);
    assert!(
        rest.is_multiple_of(DEADLINE_ZONE),
        "the cursor rests at a zone"
    );
    expire_funded(&storage, rest / DEADLINE_ZONE);
    assert_eq!(cursor(&storage), 2 * DEADLINE_REGION, "the region's end");
    if !omit {
        assert_eq!(region_bounds(&storage)[1], 60, "the stored bound");
        assert_bounds_hold(&storage, "after the region's last slot");
    }
    ticks(&storage, &[Some(60)]);
    for call in 1..=CALLS {
        let report = expire(&storage);
        if removed(&report) == Some(at) {
            drain(&storage);
            return;
        }
        assert_eq!(removed(&report), None, "call {call}: {report:?}");
    }
    panic!("the resident bound behind the cursor was not the candidate within {CALLS} calls");
}

#[test]
fn a_bind_behind_the_cursor_enters_the_bound_its_tracked_region_takes() {
    bind_behind_the_cursor_of_a_tracked_region(false);
}

#[test]
#[should_panic(expected = "was not the candidate within 4 calls")]
fn negative_control_an_omitted_region_least_raises_the_bound_above_a_bind_behind_the_cursor() {
    bind_behind_the_cursor_of_a_tracked_region(true);
}

/// Generated histories on a full table of three regions, most deadlines
/// hours ahead and one in 64 within a minute: binds into freed slots, clock
/// steps, evictions, slot service and expiry steps funded for one to 300
/// visits. Every sixteenth step each zone's bound, each region's and the
/// volume's lie at or below the deadlines of their residents; some run
/// passes a region on its bound; and at the end a funded loop that runs
/// until the sweep rests leaves no resident whose deadline the sample has
/// reached.
#[test]
fn generated_histories_over_regions_keep_the_bounds_below_their_residents() {
    let mut passed_regions = 0usize;
    for seed in 1..=8u64 {
        let storage = roomy(WIDE);
        let mut draws = Draws(seed);
        let (mut now, mut keys) = (10u64, 0u32);
        ticks(&storage, &[Some(now)]);
        let mut fill = |draws: &mut Draws, now: u64| {
            let horizon = if draws.below(64) == 0 { 60 } else { 20_000 };
            bind(&storage, keys, now + 1 + draws.below(horizon));
            keys += 1;
        };
        for _ in 0..WIDE {
            fill(&mut draws, now);
        }
        for step in 0..3000 {
            match draws.below(8) {
                0..=2 => {
                    for _ in 0..free_slots(&storage).min(4) {
                        fill(&mut draws, now);
                    }
                }
                3 => {
                    now += draws.below(3);
                    ticks(&storage, &[Some(now)]);
                }
                4 => {
                    storage.evict_step(&mut generous(), |_, _| true).unwrap();
                }
                5 => drain(&storage),
                _ => {
                    let before = cursor(&storage);
                    let report = expire_funded(&storage, 1 + draws.below(300) as usize);
                    let moved = (cursor(&storage) + WIDE - before) % WIDE;
                    // Zones alone pass at most a zone's slots a visit.
                    passed_regions += usize::from(moved > report.visited * DEADLINE_ZONE);
                }
            }
            if step % 16 == 0 {
                assert_bounds_hold(&storage, &format!("seed {seed} step {step}"));
            }
        }
        now += 5;
        ticks(&storage, &[Some(now)]);
        let mut calls = 0;
        loop {
            let report = storage.expire_step(&mut WorkBudget::new(1 << 20)).unwrap();
            if report.visited == 0 && report.commit.is_none() {
                break;
            }
            calls += 1;
            if calls % 64 == 0 {
                drain(&storage);
            }
            assert!(calls < 4 * WIDE, "seed {seed}: the sweep does not rest");
        }
        assert_bounds_hold(&storage, &format!("seed {seed} at rest"));
        let late: Vec<(usize, u32)> = residents(&storage)
            .into_iter()
            .filter(|&(_, deadline)| u64::from(deadline) <= now)
            .collect();
        assert_eq!(late, [], "seed {seed}: residents the funded loop left");
        drain(&storage);
    }
    assert!(passed_regions > 0, "no run passed a region on its bound");
}
