//! The outgoing owner's walk gives the digest of exactly the members on its saturated pages, and gives one only of a
//! membership that stood from the walk's first visit to the call that takes the digest.

use std::num::NonZeroU16;

use super::super::Storage;
use super::super::budget::WorkBudget;
use super::super::cache::coverage::page_of;
use super::super::cache::handed::Saturated;
use super::super::owner_fixture::{poison_pool, with_pool_held};
use super::super::recovery::capture_tests::{drain, finish};
use super::super::recovery::delta::{Identity, identity_of};
use super::super::test_platform::TestPlatform;
use super::super::volume_fixture::{Device, arena_with};
use super::Handing;
use super::next_start::{Counted, MEMBER_VISITS};
use super::warm_sim::{cold, fill_beside, object_key, storage};
use crate::failover::records::Handed;

const PAGES: NonZeroU16 = NonZeroU16::new(4).unwrap();

const WHOLE: Counted = Counted::Whole { current: true };

/// The page of object 1 is saturated and no other one.
fn saturated() -> Saturated {
    let page = page_of(&object_key(1), PAGES);
    Saturated::of((0..PAGES.get()).map(|at| at == page)).expect("one page is saturated")
}

fn publish<'s>(storage: &'s Storage<TestPlatform>, dev: &mut Device<'s, '_>, n: u8) {
    let (key, body) = (object_key(n), [n; 40]);
    let filled = fill_beside(storage, &mut dev.volume, &dev.control, &key, (&key, &body)).1;
    assert_eq!(filled, Ok(()), "premise: object {n} publishes");
}

fn remove(storage: &Storage<TestPlatform>, n: u8) {
    let mut budget = WorkBudget::new(1 << 20);
    let removal = storage.invalidate(&object_key(n), 4, &mut budget);
    let removed = removal.map(|removal| removal.removed.is_some());
    assert_eq!(removed, Ok(true), "premise: object {n} leaves");
}

/// The digest over what a capture pass reads of the members, by the definition of the handed digest.
fn captured(storage: &Storage<TestPlatform>, pages: &Saturated) -> (Handed, Vec<Identity>) {
    let pass = storage.start_capture(1024, true, 1024).expect("a pass");
    let members: Vec<Identity> = drain(storage).iter().map(identity_of).collect();
    finish(storage, pass).expect("the pass ends");
    let sum = (members.iter()).fold(0, |sum: u128, member| sum.wrapping_add(pages.term(member)));
    (pages.handed(sum), members)
}

/// Runs `walk` to its end and returns the calls it took.
fn walked(dev: &Device<'_, '_>, walk: &mut Handing) -> usize {
    let calls = (1..64).find(|_| dev.volume.hand_members(walk) == WHOLE);
    calls.expect("the walk ends")
}

#[test]
fn a_whole_walk_gives_the_digest_of_the_members_on_the_saturated_pages() {
    let storage = storage(1);
    let arena = arena_with(4, 9);
    let mut dev = cold(&storage, &arena);
    (1..=6).for_each(|n| publish(&storage, &mut dev, n));
    remove(&storage, 3);
    let pages = saturated();
    let (expected, members) = captured(&storage, &pages);
    let on = (members.iter()).filter(|member| pages.term(member) != 0);
    let (on, all) = (on.count(), members.len());
    assert!(0 < on && on < all && all == 5, "premise: {on} of {all}");

    let mut walk = Handing::over(pages.clone());
    assert_eq!(dev.volume.handed(&mut walk), None, "a walk of no slot");
    let calls = storage
        .pool()
        .descriptor()
        .slot_count
        .div_ceil(MEMBER_VISITS);
    assert!(calls > 1, "premise: one call visits a part of the slots");
    assert_eq!(walked(&dev, &mut walk), calls);
    assert_eq!(dev.volume.handed(&mut walk), Some(expected));
    assert_eq!(dev.volume.handed(&mut walk), Some(expected), "once more");
    assert_ne!(expected, pages.handed(0), "a walk that read no member");
}

/// Each change of the membership that one visit of the walk can miss: a member behind the cursor that leaves, one that
/// joins there, and both at once, which keep the count of members.
#[test]
fn a_walk_begins_again_where_a_member_joined_or_left() {
    let storage = storage(1);
    let arena = arena_with(4, 9);
    let mut dev = cold(&storage, &arena);
    (1..=4).for_each(|n| publish(&storage, &mut dev, n));
    let pages = saturated();
    for change in ["leaves", "joins", "both"] {
        let mut walk = Handing::over(pages.clone());
        assert_eq!(dev.volume.hand_members(&mut walk), Counted::More);
        match change {
            "leaves" => remove(&storage, 1),
            "joins" => publish(&storage, &mut dev, 1),
            _ => {
                remove(&storage, 2);
                publish(&storage, &mut dev, 5);
            }
        }
        let calls = storage
            .pool()
            .descriptor()
            .slot_count
            .div_ceil(MEMBER_VISITS);
        assert_eq!(walked(&dev, &mut walk), calls + 1, "{change}");
        let expected = captured(&storage, &pages).0;
        let mut again = Handing::over(pages.clone());
        walked(&dev, &mut again);
        assert_eq!(dev.volume.handed(&mut again), Some(expected), "{change}");
    }
}

#[test]
fn a_whole_walk_gives_no_digest_once_a_member_joined_or_left() {
    let storage = storage(1);
    let arena = arena_with(4, 9);
    let mut dev = cold(&storage, &arena);
    (1..=4).for_each(|n| publish(&storage, &mut dev, n));
    let pages = saturated();
    let whole = |dev: &Device<'_, '_>| {
        let mut walk = Handing::over(pages.clone());
        walked(dev, &mut walk);
        walk
    };
    let mut walk = whole(&dev);
    remove(&storage, 1);
    assert_eq!(dev.volume.handed(&mut walk), None, "object 1 left");
    let mut walk = whole(&dev);
    publish(&storage, &mut dev, 1);
    assert_eq!(dev.volume.handed(&mut walk), None, "object 1 joined");
    let mut walk = whole(&dev);
    remove(&storage, 2);
    publish(&storage, &mut dev, 5);
    assert_eq!(dev.volume.handed(&mut walk), None, "the count stands");
    assert_eq!(walked(&dev, &mut walk), 4, "the walk began again");
    let expected = captured(&storage, &pages).0;
    let mut walk = whole(&dev);
    assert_eq!(dev.volume.handed(&mut walk), Some(expected));
}

#[test]
fn a_walk_waits_for_a_busy_pool_and_ends_with_a_poisoned_one() {
    let storage = storage(1);
    let arena = arena_with(4, 9);
    let mut dev = cold(&storage, &arena);
    publish(&storage, &mut dev, 1);
    let pages = saturated();
    let mut walk = Handing::over(pages.clone());
    walked(&dev, &mut walk);
    with_pool_held(&storage, || {
        assert_eq!(dev.volume.hand_members(&mut walk), Counted::More);
        assert_eq!(dev.volume.handed(&mut walk), None, "the pool is held");
    });
    assert!(dev.volume.handed(&mut walk).is_some(), "the pool is free");
    poison_pool(&storage);
    assert_eq!(dev.volume.hand_members(&mut walk), Counted::Ended);
    assert_eq!(dev.volume.handed(&mut walk), None, "the pool is poisoned");
}
