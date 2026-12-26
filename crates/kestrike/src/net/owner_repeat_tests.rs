//! COMMITTED-REPEAT at the owner. Acknowledged coverage blocks an entry when one committed interval for the same
//! key contains the entry's interval.

use super::frame::{Kind, Status};
use super::owner::INVALIDATIONS;
use super::owner_drain_tests::{
    Plant, commits, fenced, invalidated_toward, wire_invalidate_over, with_plant,
};
use super::owner_tests::{PRINCIPALS, key, payload};
use super::put_tests::{Scene, error, finish_named, prepare, request, scene, versions};
use crate::storage::page_coverage::{Entry as CoverageEntry, page_of};
use crate::storage::store::Client;
use crate::storage::store::sim::{Arm, MemLog, Shared};
use crate::storage::store_tests::record;
use crate::storage::{CacheVersion, WorkBudget};

type Lane = Client<Shared, MemLog>;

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

/// Publishes `object` under key `name` at cache version `version` through client 1, or returns the refusal's status.
fn put_at(
    scene: &mut Scene<'_, '_>,
    at: u64,
    name: u8,
    version: u64,
    object: &[u8],
) -> Option<Status> {
    let begin = scene.frame(1, Kind::PutBegin, at, name, |header| {
        header.remaining_ms = 10_000;
        header.offset = version;
    });
    let authority = scene.one(1, &begin);
    if authority.kind != Kind::PutAuthority {
        return Some(error(&authority).expect("a PUT ERROR"));
    }
    let serial = authority.allocation;
    let header = scene.frame(
        1,
        Kind::PutPrepare,
        at,
        name,
        prepare(serial, object.len() as u32, 60_000),
    );
    assert_eq!(scene.one(1, &header).kind, Kind::PutReady);
    finish_named(scene, at, serial, name, object)
}

/// Acknowledges every held entry through one synchronous cover pass.
fn cover(scene: &mut Scene<'_, '_>, client: &mut Lane) -> Vec<CoverageEntry> {
    let mut acknowledged = Vec::new();
    (scene.owner)
        .cover_pending(client, &mut acknowledged, 0)
        .unwrap();
    scene.turns(4);
    acknowledged
}

/// What breaks in a history of key 7: version 4 is published, INVALIDATE(7, [3, 5]) is acknowledged, version 6 is
/// published, and three further INVALIDATEs arrive. A repeat of [3, 5] and a narrower [4, 4] must leave version 6
/// served. A wider [3, 6] must remove it.
fn removal_once_failures() -> Vec<String> {
    let mut broken = Vec::new();
    scene(&PRINCIPALS, |mut scene| {
        let (store, mut client) = fenced(&mut scene);
        let (old, new) = (payload(100, 4), payload(100, 6));
        assert_eq!(put_at(&mut scene, request(0, 1), 7, 4, &old), None);
        wire_invalidate_over(&mut scene, 1, 2, 7, (3, 5));
        if scene.visible(7) {
            broken.push("the first hold left version 4 cached".into());
        }
        assert_eq!(cover(&mut scene, &mut client), [(key(7), versions(3, 5))]);
        let _ = invalidated_toward(&mut scene, 1);
        assert_eq!(put_at(&mut scene, request(0, 2), 7, 6, &new), None);
        let before = commits(&store, 7);
        let repeat = wire_invalidate_over(&mut scene, 1, 3, 7, (3, 5));
        if invalidated_toward(&mut scene, 1) != [repeat.request] || commits(&store, 7) != before {
            broken
                .push("the repeat of the committed entry was not answered without a commit".into());
        }
        if !scene.visible(7) || scene.fetch(7) != new {
            broken.push("a repeat of the committed entry removed version 6".into());
        }
        wire_invalidate_over(&mut scene, 1, 1, 7, (4, 4));
        if !scene.visible(7) || scene.fetch(7) != new {
            broken.push("an INVALIDATE inside the committed interval removed version 6".into());
        }
        let wider = scene.frame(1, Kind::Invalidate, request(2, 2), 7, |header| {
            header.allocation = 3;
            header.offset = 6;
        });
        scene.inject(1, &wider);
        scene.turns(4);
        if scene.visible(7) {
            broken.push(
                "an INVALIDATE that widens the interval over version 6 left it cached".into(),
            );
        }
        let _ = cover(&mut scene, &mut client);
        if scene.visible(7)
            || put_at(&mut scene, request(0, 3), 7, 6, &new) != Some(Status::Contended)
        {
            broken
                .push("version 6 is cached or admitted behind its acknowledged INVALIDATE".into());
        }
    });
    broken
}

/// REMOVAL-ONCE keeps a newer object through an INVALIDATE that the coverage already holds, and removes it under an
/// INVALIDATE that newly covers its version.
#[test]
fn a_held_interval_removes_nothing_again_and_a_wider_one_removes() {
    assert_eq!(removal_once_failures(), Vec::<String>::new());
}

#[test]
fn control_a_removal_skipped_for_any_interval_of_the_key_fails_the_removal_test() {
    let broken = with_plant(Plant::RemovalSkippedForKey, removal_once_failures);
    assert!(
        broken.contains(
            &"an INVALIDATE that widens the interval over version 6 left it cached".to_string()
        ),
        "{broken:?}"
    );
}

/// What breaks when key 7's page saturates in the tenure's coverage while version 4 is cached and no interval of key
/// 7 is held: INVALIDATE(7, [3, 5]) must remove version 4.
fn saturated_page_failures() -> Vec<String> {
    let mut broken = Vec::new();
    scene(&PRINCIPALS, |mut scene| {
        let (_store, _client) = fenced(&mut scene);
        assert_eq!(
            put_at(&mut scene, request(0, 1), 7, 4, &payload(100, 4)),
            None
        );
        let pages = record().pages;
        let page = page_of(&key(7), pages);
        let fencing = scene.owner.coverage_mut().unwrap();
        for name in (8..=u8::MAX).filter(|&name| page_of(&key(name), pages) == page) {
            fencing.hold((key(name), versions(3, 5)));
        }
        let excluded = !fencing.admits(&key(7), CacheVersion(9));
        assert!(
            excluded,
            "the fixture's page holds fewer entries than the keys held on it"
        );
        assert!(scene.visible(7));
        wire_invalidate_over(&mut scene, 1, 2, 7, (3, 5));
        if scene.visible(7) {
            broken
                .push("an INVALIDATE on a saturated page left the version it names cached".into());
        }
    });
    broken
}

/// A saturated page holds no interval of the key, so an INVALIDATE on it removes the key's object.
#[test]
fn an_invalidate_on_a_saturated_page_removes_the_object() {
    assert_eq!(saturated_page_failures(), Vec::<String>::new());
}

#[test]
fn control_a_removal_skipped_on_a_saturated_page_fails_the_saturated_test() {
    let broken = with_plant(Plant::RemovalSkippedForKey, saturated_page_failures);
    assert_eq!(
        broken,
        ["an INVALIDATE on a saturated page left the version it names cached"]
    );
}
