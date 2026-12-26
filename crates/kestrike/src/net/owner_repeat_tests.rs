//! The owner answers a wire INVALIDATE on receipt when an acknowledged coverage write from the same tenure covers
//! its entry. For a held INVALIDATE, the owner replies when it receives acknowledgment of a page write covering the
//! entry.

use super::frame::Kind;
use super::owner::INVALIDATIONS;
use super::owner_drain_tests::{
    Plant, commits, fenced, invalidated_toward, wire_invalidate_over, with_plant,
};
use super::owner_tests::{PRINCIPALS, key};
use super::put_tests::{request, scene, versions};
use crate::storage::WorkBudget;
use crate::storage::page_coverage::{page_len, page_of};
use crate::storage::store::sim::Arm;
use crate::storage::store_tests::record;

/// The owner replies on receipt using the repeat's request ID.
#[test]
fn a_repeat_of_an_acknowledged_invalidate_is_answered_with_no_page_write() {
    scene(&PRINCIPALS, |mut scene| {
        let (store, mut client) = fenced(&mut scene);
        let first = wire_invalidate_over(&mut scene, 1, 2, 1, (3, 5));
        assert!(invalidated_toward(&mut scene, 1).is_empty());
        let mut acknowledged = Vec::new();
        (scene.owner)
            .cover_pending(&mut client, &mut acknowledged, 0)
            .unwrap();
        scene.turns(4);
        assert_eq!(invalidated_toward(&mut scene, 1), [first.request]);
        let before = commits(&store, 1);
        let repeat = wire_invalidate_over(&mut scene, 1, 3, 1, (3, 5));
        assert_ne!(repeat.request, first.request);
        assert_eq!(invalidated_toward(&mut scene, 1), [repeat.request]);
        assert_eq!(scene.owner.held_invalidations(), 0);
        assert!(!scene.owner.cover_waits());
        let mut later = Vec::new();
        (scene.owner)
            .cover_pending(&mut client, &mut later, 0)
            .unwrap();
        assert_eq!((later, commits(&store, 1)), (Vec::new(), before));
    });
}

/// The owner holds a frame whose entry awaits an acknowledged commit, whether the timed-out write committed or not,
/// and answers both peers once a later page write is acknowledged.
fn a_frame_with_no_acknowledged_commit_waits() {
    for commit in [false, true] {
        scene(&PRINCIPALS, |mut scene| {
            let (store, mut client) = fenced(&mut scene);
            let before = commits(&store, 1);
            let first = wire_invalidate_over(&mut scene, 1, 2, 1, (3, 5));
            store.schedule(Arm::Timeout { commit });
            let mut acknowledged = Vec::new();
            (scene.owner)
                .cover_pending(&mut client, &mut acknowledged, 0)
                .unwrap();
            assert_eq!(commits(&store, 1), before + usize::from(commit));
            let other = wire_invalidate_over(&mut scene, 0, 2, 1, (3, 5));
            let sent = |scene: &mut _| (invalidated_toward(scene, 0), invalidated_toward(scene, 1));
            assert_eq!(
                (
                    acknowledged.len(),
                    scene.owner.held_invalidations(),
                    sent(&mut scene)
                ),
                (0, 2, (Vec::new(), Vec::new())),
                "no INVALIDATED ahead of an acknowledged commit, commit: {commit}"
            );
            for _ in 0..3 {
                (scene.owner)
                    .cover_pending(&mut client, &mut acknowledged, 0)
                    .unwrap();
            }
            scene.turns(4);
            assert_eq!(acknowledged, [(key(1), versions(3, 5))]);
            assert_eq!(
                sent(&mut scene),
                (vec![other.request], vec![first.request]),
                "commit: {commit}"
            );
        });
    }
}

#[test]
fn a_frame_of_an_entry_with_no_acknowledged_commit_waits_for_one() {
    a_frame_with_no_acknowledged_commit_waits();
}

#[test]
#[should_panic(
    expected = "no INVALIDATED ahead of an acknowledged commit, commit: false\n  left: (0, 1, ([562949953421313], []))\n right: (0, 2, ([], []))"
)]
fn control_an_owner_that_answers_from_its_coverage_answers_ahead_of_the_commit() {
    with_plant(
        Plant::RepeatFromCoverage,
        a_frame_with_no_acknowledged_commit_waits,
    );
}

/// The owner answers an interval inside the acknowledged interval of its key on receipt. It holds a wider interval
/// until the owner receives acknowledgment of a page write covering the wider interval.
#[test]
fn a_repeat_inside_the_acknowledged_interval_is_answered_and_a_wider_one_takes_a_commit() {
    scene(&PRINCIPALS, |mut scene| {
        let (store, mut client) = fenced(&mut scene);
        wire_invalidate_over(&mut scene, 1, 2, 1, (3, 5));
        let mut acknowledged = Vec::new();
        (scene.owner)
            .cover_pending(&mut client, &mut acknowledged, 0)
            .unwrap();
        scene.turns(4);
        let _ = invalidated_toward(&mut scene, 1);
        let before = commits(&store, 1);
        let inside = wire_invalidate_over(&mut scene, 1, 3, 1, (4, 4));
        assert_eq!(invalidated_toward(&mut scene, 1), [inside.request]);
        assert_eq!(commits(&store, 1), before);
        let wider = wire_invalidate_over(&mut scene, 1, 1, 1, (3, 6));
        assert_eq!(scene.owner.held_invalidations(), 1);
        assert!(invalidated_toward(&mut scene, 1).is_empty());
        let mut acknowledged = Vec::new();
        (scene.owner)
            .cover_pending(&mut client, &mut acknowledged, 0)
            .unwrap();
        scene.turns(4);
        assert_eq!(acknowledged, [(key(1), versions(3, 6))]);
        assert_eq!(commits(&store, 1), before + 1);
        assert_eq!(invalidated_toward(&mut scene, 1), [wider.request]);
    });
}

#[test]
fn a_repeat_is_answered_at_a_full_held_list_where_a_new_entry_is_declined() {
    scene(&PRINCIPALS, |mut scene| {
        let (_store, mut client) = fenced(&mut scene);
        wire_invalidate_over(&mut scene, 1, 2, 1, (3, 5));
        let mut acknowledged = Vec::new();
        (scene.owner)
            .cover_pending(&mut client, &mut acknowledged, 0)
            .unwrap();
        scene.turns(4);
        let _ = invalidated_toward(&mut scene, 1);
        for name in 100..100 + INVALIDATIONS as u8 {
            let mut budget = WorkBudget::new(1 << 12);
            (scene.owner)
                .invalidate_interval(&key(name), versions(3, 5), 4, &mut budget)
                .unwrap();
        }
        assert_eq!(scene.owner.held_invalidations(), INVALIDATIONS);
        let fresh = scene.frame(1, Kind::Invalidate, request(3, 1), 9, |header| {
            header.allocation = 3;
            header.offset = 5;
        });
        scene.inject(1, &fresh);
        scene.turns(4);
        assert!(invalidated_toward(&mut scene, 1).is_empty());
        assert_eq!(scene.owner.report().invalidations_full, 1);
        let repeat = wire_invalidate_over(&mut scene, 1, 1, 1, (3, 5));
        assert_eq!(invalidated_toward(&mut scene, 1), [repeat.request]);
        assert_eq!(scene.owner.held_invalidations(), INVALIDATIONS);
        assert_eq!(scene.owner.report().invalidations_full, 1);
    });
}

/// The store's size limit makes the tenure write key 1's page saturated. The owner then answers an INVALIDATE of
/// another key of that page on receipt, and holds an INVALIDATE of a key of another page.
#[test]
fn an_invalidate_on_a_page_the_tenure_wrote_saturated_is_answered_with_no_page_write() {
    scene(&PRINCIPALS, |mut scene| {
        let (store, mut client) = fenced(&mut scene);
        store.0.borrow_mut().limit = page_len(0);
        let pages = record().pages;
        let on = |name: &u8| page_of(&key(*name), pages) == page_of(&key(1), pages);
        let same = (2..u8::MAX).find(|name| on(name)).unwrap();
        let other = (2..u8::MAX).find(|name| !on(name)).unwrap();
        let first = wire_invalidate_over(&mut scene, 1, 2, 1, (3, 5));
        let mut acknowledged = Vec::new();
        (scene.owner)
            .cover_pending(&mut client, &mut acknowledged, 0)
            .unwrap();
        scene.turns(4);
        assert_eq!(invalidated_toward(&mut scene, 1), [first.request]);
        let known = scene
            .owner
            .coverage_mut()
            .unwrap()
            .known(page_of(&key(1), pages));
        assert!(known.unwrap().value().saturated);
        let before = commits(&store, 1);
        let unasked = wire_invalidate_over(&mut scene, 1, 3, same, (7, 9));
        assert_eq!(invalidated_toward(&mut scene, 1), [unasked.request]);
        assert_eq!(
            (scene.owner.held_invalidations(), commits(&store, 1)),
            (0, before)
        );
        wire_invalidate_over(&mut scene, 1, 1, other, (7, 9));
        assert!(invalidated_toward(&mut scene, 1).is_empty());
        assert_eq!(scene.owner.held_invalidations(), 1);
    });
}
