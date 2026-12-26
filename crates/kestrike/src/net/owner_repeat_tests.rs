//! COMMITTED-REPEAT at the owner. Acknowledged coverage blocks an entry when one committed interval for the same
//! key contains the entry's interval.

use super::frame::Kind;
use super::owner::INVALIDATIONS;
use super::owner_drain_tests::{commits, fenced, invalidated_toward, wire_invalidate_over};
use super::owner_tests::{PRINCIPALS, key};
use super::put_tests::{request, scene, versions};
use crate::storage::WorkBudget;
use crate::storage::store::sim::Arm;

/// Committed coverage applies to the entry across request IDs.
#[test]
fn a_repeat_of_a_committed_invalidate_is_answered_with_no_page_commit() {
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

/// The page commit releases acknowledgments for all sessions holding the same entry.
#[test]
fn a_repeat_of_a_held_invalidate_waits_for_the_page_commit() {
    scene(&PRINCIPALS, |mut scene| {
        let (store, mut client) = fenced(&mut scene);
        let before = commits(&store, 1);
        let held = wire_invalidate_over(&mut scene, 1, 2, 1, (3, 5));
        let other = wire_invalidate_over(&mut scene, 0, 2, 1, (3, 5));
        assert_eq!(scene.owner.held_invalidations(), 2);
        let sent = |scene: &mut _| (invalidated_toward(scene, 0), invalidated_toward(scene, 1));
        assert_eq!(sent(&mut scene), (Vec::new(), Vec::new()));
        store.schedule(Arm::Timeout { commit: false });
        let mut acknowledged = Vec::new();
        (scene.owner)
            .cover_pending(&mut client, &mut acknowledged, 0)
            .unwrap();
        let again = wire_invalidate_over(&mut scene, 0, 3, 1, (3, 5));
        assert_eq!(
            (acknowledged.len(), commits(&store, 1), sent(&mut scene)),
            (0, before, (Vec::new(), Vec::new()))
        );
        let mut acknowledged = Vec::new();
        (scene.owner)
            .cover_pending(&mut client, &mut acknowledged, 0)
            .unwrap();
        scene.turns(4);
        assert_eq!(acknowledged, [(key(1), versions(3, 5))]);
        assert_eq!(commits(&store, 1), before + 1);
        let (to_other, to_held) = sent(&mut scene);
        assert_eq!(to_held, [held.request]);
        assert_eq!(to_other.len(), 1);
        assert!([other.request, again.request].contains(&to_other[0]));
    });
}

/// Interval containment determines whether committed coverage satisfies an INVALIDATE.
#[test]
fn a_repeat_inside_the_committed_interval_is_answered_and_a_wider_one_takes_a_commit() {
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

/// At the [`INVALIDATIONS`] limit, the owner drops frames for new entries and answers a frame of the committed
/// entry; the held count stays at the limit.
#[test]
fn a_repeat_of_a_committed_invalidate_is_answered_at_a_full_held_list() {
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
        let repeat = wire_invalidate_over(&mut scene, 1, 1, 1, (3, 5));
        assert_eq!(invalidated_toward(&mut scene, 1), [repeat.request]);
        assert_eq!(scene.owner.held_invalidations(), INVALIDATIONS);
    });
}
