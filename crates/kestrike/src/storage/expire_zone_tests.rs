//! The expiry sweep's zones: a zone whose bound no sample has reached costs
//! the sweep one visit, a bind lowers the bound of the zone it lands in, and
//! the bound a zone's end publishes holds every deadline bound into the zone
//! while the cursor was inside it; and a table of one zone is walked as the
//! volume's bound alone has it walked.

use super::AllocationId;
use super::budget::WorkBudget;
use super::evict::{SELECT_MIN, SELECT_PER_VISIT};
use super::evict_tests::{drain, ready};
use super::expire_tests::{earliest_deadline, expire, in_flight_and_cursor, removed, roomy, ticks};
use super::lookup_tests::{body, publish, remove};
use super::owner::Storage;
use super::test_platform::TestPlatform;

const SECOND: u64 = 1_000_000_000;

/// Slots one zone covers, stated here apart from the sweep's own constant.
const ZONE: usize = 512;

/// Two whole zones and 100 slots of a third.
const SLOTS: usize = 2 * ZONE + 100;

fn key_of(n: usize) -> [u8; 32] {
    let mut key = [0u8; 32];
    key[..2].copy_from_slice(&(n as u16).to_le_bytes());
    key[2] = 1;
    key
}

/// A full table: slot `n` holds an object whose deadline is `deadline(n)`
/// seconds, the fixture's claims taking the slots in index order.
fn full(deadline: impl Fn(usize) -> u64) -> (Storage<TestPlatform>, Vec<AllocationId>) {
    let storage = roomy(SLOTS);
    let ids: Vec<AllocationId> = (0..SLOTS)
        .map(|n| publish(&storage, key_of(n), deadline(n) * SECOND, &body(1)))
        .collect();
    for (n, id) in ids.iter().enumerate() {
        assert_eq!(id.slot_index(), n, "the fixture's slots");
    }
    (storage, ids)
}

/// Expiry steps until one visits nothing: the slots removed and the visits
/// the steps were charged.
fn to_rest(storage: &Storage<TestPlatform>) -> (Vec<usize>, usize) {
    let (mut gone, mut visits) = (Vec::new(), 0);
    for _ in 0..8 {
        let report = expire(storage);
        gone.extend(removed(&report));
        visits += report.visited;
        if report.visited == 0 {
            return (gone, visits);
        }
    }
    panic!("the sweep did not come to rest within eight steps");
}

/// The one expired object of a full table, slot 40 of the second zone: the
/// sweep removes it and comes to rest having been charged 1,030 visits,
/// where a walk of every slot is charged 553 to reach the object and then
/// two passes of 1,124.
///
/// The first step passes the first zone in one visit and stops at the
/// object, 41 slots into the second: 42 visits. The second step walks the
/// second zone's other 471 slots, passes the third zone in one visit, wraps,
/// passes the first zone in one visit and walks 41 slots of the second,
/// whose bound still holds the removed deadline, which ends its one pass:
/// 514 visits. The third step walks the 471 slots again, which raises the
/// second zone's bound, and passes the third, the first and the second zone
/// in one visit each: 474 visits. The wrap of that step publishes the
/// volume's bound past the sample, so the fourth step visits nothing.
///
/// The first zone holds the next deadline, 60, which no walk has read: the
/// volume's bound comes to rest on it, taken from the zone's bound, and the
/// sample that reaches it removes its object. A pass that left a zone it
/// passed whole out of the volume's bound would publish 100 and never
/// sweep at sample 60.
#[test]
fn a_zone_no_sample_has_reached_costs_the_sweep_one_visit() {
    let (expired, next) = (ZONE + 40, 7);
    let (storage, _) = full(|n| match n {
        n if n == expired => 10,
        n if n == next => 60,
        _ => 100,
    });
    ticks(&storage, &[Some(50)]);
    let first = expire(&storage);
    assert_eq!((removed(&first), first.visited), (Some(expired), 42));
    assert_eq!(in_flight_and_cursor(&storage).1, expired + 1);
    let (gone, visits) = to_rest(&storage);
    assert_eq!((gone, first.visited + visits), (Vec::<usize>::new(), 1030));
    assert_eq!(earliest_deadline(&storage), 60);
    ticks(&storage, &[Some(60)]);
    assert_eq!(to_rest(&storage).0, [next]);
    drain(&storage);
}

/// A bind into a zone whose bound a pass has raised lowers that bound: the
/// object bound into the freed slot of the second zone, with a deadline
/// below the raised bound, is removed once the sample reaches it, in a step
/// that passes the third and the first zone in one visit each and walks 41
/// slots, the cursor having come to rest at the third zone.
///
/// A bind that folded its deadline into the volume's bound alone would
/// start the sweep and leave the zone passed in one visit, its object never
/// removed.
#[test]
fn a_bind_lowers_the_bound_of_the_zone_it_lands_in() {
    let freed = ZONE + 40;
    let (storage, _) = full(|n| if n == freed { 10 } else { 100 });
    ticks(&storage, &[Some(50)]);
    assert_eq!(to_rest(&storage).0, [freed]);
    drain(&storage);
    let slot = publish(&storage, key_of(SLOTS), 60 * SECOND, &body(1)).slot_index();
    assert_eq!(slot, freed, "the bind takes the one free slot");
    ticks(&storage, &[Some(60)]);
    let report = expire(&storage);
    assert_eq!((removed(&report), report.visited), (Some(freed), 43));
    drain(&storage);
}

/// A bind behind the cursor in the cursor's own zone is in the bound the
/// zone's end publishes. The second zone's bound starts at the deadline of
/// an object that left by key, so the sweep walks the zone and finds no
/// deadline that low; its allowance ends 188 slots in. The bind then takes
/// the freed slot, behind the cursor, with a deadline between the sample
/// and the other residents'. The sweep comes to rest, and once the sample
/// reaches the bind's deadline the object is removed.
///
/// A zone's end that published only the deadlines its walk visited would
/// publish 100 for the second zone, and the sweep would pass the zone in
/// one visit at sample 70 and never remove the object.
#[test]
fn a_bind_behind_the_cursor_is_in_the_bound_its_zone_publishes() {
    let freed = ZONE + 88;
    let (storage, ids) = full(|n| if n == freed { 10 } else { 100 });
    remove(&storage, &key_of(freed), ids[freed]);
    drain(&storage);
    ticks(&storage, &[Some(50)]);
    // One visit for the first zone and 188 slots of the second.
    let allowance = SELECT_MIN + storage.commit_bundle() + 188 * SELECT_PER_VISIT;
    let report = storage
        .expire_step(&mut WorkBudget::new(allowance))
        .unwrap();
    assert_eq!((removed(&report), report.visited), (None, 189));
    assert!(report.budget_exhausted);
    assert_eq!(in_flight_and_cursor(&storage).1, ZONE + 188);
    let slot = publish(&storage, key_of(SLOTS), 70 * SECOND, &body(1)).slot_index();
    assert_eq!(slot, freed, "the bind lands behind the cursor in its zone");
    assert_eq!(
        to_rest(&storage).0,
        Vec::<usize>::new(),
        "nothing is expired at sample 50"
    );
    assert_eq!(earliest_deadline(&storage), 70);
    ticks(&storage, &[Some(70)]);
    assert_eq!(to_rest(&storage).0, [freed]);
    drain(&storage);
}

/// A table of one zone is walked slot by slot, as the volume's bound alone
/// has it walked. The third step passes the table's end, where the wrap
/// publishes 100 as the volume's bound and as the one zone's, and walks the
/// three slots before its start: eight visits for eight slots, the cursor
/// back where it began.
///
/// A sweep that passed the one zone whole behind that wrap would be charged
/// six visits and leave the cursor at slot 0.
#[test]
fn a_table_of_one_zone_is_walked_slot_by_slot() {
    let storage = ready(8);
    for (n, deadline) in [(0, 100), (1, 100), (2, 10)] {
        let id = publish(&storage, key_of(n), deadline * SECOND, &body(1));
        assert_eq!(id.slot_index(), n, "the fixture's slots");
    }
    ticks(&storage, &[Some(50)]);
    let first = expire(&storage);
    assert_eq!((removed(&first), first.visited), (Some(2), 3));
    // The wrap of the second step republishes the removed deadline.
    let second = expire(&storage);
    assert_eq!((removed(&second), second.visited), (None, 8));
    assert_eq!(earliest_deadline(&storage), 10);
    let third = expire(&storage);
    assert_eq!((removed(&third), third.visited), (None, 8));
    assert!(third.wrapped && !third.budget_exhausted);
    assert_eq!(in_flight_and_cursor(&storage).1, 3);
    assert_eq!(earliest_deadline(&storage), 100);
    assert_eq!(expire(&storage).visited, 0);
    drain(&storage);
}
