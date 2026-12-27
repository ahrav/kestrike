//! An INVALIDATE removes the key's resident object if its version is at or below the interval's upper bound and
//! revokes the key's upload under the same condition.

use super::frame::{Header, Kind, Status};
use super::owner::INVALIDATIONS;
use super::owner_drain_tests::{commits, fenced, invalidated_toward};
use super::owner_tests::{PRINCIPALS, key, payload};
use super::put_tests::{Scene, error, finish_named, prepare, request, scene, versions};
use crate::storage::WorkBudget;
use crate::storage::page_coverage::{ENTRY_LEN, page_len, page_of};
use crate::storage::store::Client;
use crate::storage::store::sim::{MemLog, Shared};
use crate::storage::store_tests::record;

type Lane = Client<Shared, MemLog>;

const LEN: usize = 100;

fn object(version: u64) -> Vec<u8> {
    payload(LEN, 40 + version)
}

fn ready(scene: &mut Scene<'_, '_>, at: u64, name: u8, version: u64) -> u64 {
    let begin = scene.frame(1, Kind::PutBegin, at, name, |header| {
        header.remaining_ms = 10_000;
        header.offset = version;
    });
    let authority = scene.one(1, &begin);
    assert_eq!(
        (authority.kind, error(&authority)),
        (Kind::PutAuthority, None),
        "a BEGIN at version {version}"
    );
    let serial = authority.allocation;
    let header = scene.frame(
        1,
        Kind::PutPrepare,
        at,
        name,
        prepare(serial, LEN as u32, 60_000),
    );
    assert_eq!(scene.one(1, &header).kind, Kind::PutReady);
    serial
}

fn publish(scene: &mut Scene<'_, '_>, at: u64, name: u8, version: u64) {
    let serial = ready(scene, at, name, version);
    assert_eq!(
        finish_named(scene, at, serial, name, &object(version)),
        None,
        "version {version} publishes"
    );
}

fn cached(scene: &Scene<'_, '_>, name: u8) -> Option<u64> {
    let mut reader = scene.storage.register().unwrap();
    let lease = reader
        .lookup(&key(name), 4, &mut WorkBudget::new(1 << 16))
        .ok()?;
    let mut facts = Vec::new();
    scene.storage.slot_facts_into(&mut facts).unwrap();
    Some(facts[lease.id().slot_index()].version)
}

fn purge(scene: &mut Scene<'_, '_>, at: u64, name: u8, (low, high): (u64, u64)) -> Header {
    let frame = scene.frame(1, Kind::Invalidate, at, name, |header| {
        header.allocation = low;
        header.offset = high;
    });
    scene.inject(1, &frame);
    scene.turns(4);
    frame
}

fn hold(scene: &mut Scene<'_, '_>, name: u8, (low, high): (u64, u64)) {
    let mut budget = WorkBudget::new(1 << 12);
    (scene.owner)
        .invalidate_interval(&key(name), versions(low, high), 4, &mut budget)
        .unwrap();
}

fn acknowledge(scene: &mut Scene<'_, '_>, client: &mut Lane) -> Vec<u64> {
    let mut acknowledged = Vec::new();
    (scene.owner)
        .cover_pending(client, &mut acknowledged, 0)
        .unwrap();
    scene.turns(4);
    invalidated_toward(scene, 1)
}

#[test]
fn a_first_purge_leaves_a_resident_above_its_high_end_and_removes_one_at_or_below_it() {
    for (version, stays) in [
        (7, true),
        (6, true),
        (5, false),
        (4, false),
        (2, false),
        (0, false),
    ] {
        scene(&PRINCIPALS, |mut scene| {
            let (_store, mut client) = fenced(&mut scene);
            publish(&mut scene, request(0, 1), 5, version);
            assert_eq!(cached(&scene, 5), Some(version));
            let asked = purge(&mut scene, request(1, 1), 5, (3, 5));
            let mapped = stays.then_some(version);
            assert_eq!(
                (cached(&scene, 5), scene.owner.held_invalidations()),
                (mapped, 1),
                "held over a resident at version {version}"
            );
            assert!(invalidated_toward(&mut scene, 1).is_empty());
            assert_eq!(acknowledge(&mut scene, &mut client), [asked.request]);
            assert_eq!(
                cached(&scene, 5),
                mapped,
                "acknowledged over a resident at version {version}"
            );
            if stays {
                assert_eq!(scene.fetch(5), object(version));
            }
        });
    }
}

#[test]
fn a_first_purge_leaves_an_upload_above_its_high_end_and_ends_one_at_or_below_it() {
    for (version, stays) in [(7, true), (6, true), (5, false), (2, false), (0, false)] {
        scene(&PRINCIPALS, |mut scene| {
            let (_store, mut client) = fenced(&mut scene);
            let at = request(0, 1);
            let serial = ready(&mut scene, at, 5, version);
            let asked = purge(&mut scene, request(1, 1), 5, (3, 5));
            let outcome = finish_named(&mut scene, at, serial, 5, &object(version));
            let (ended, mapped) = if stays {
                (None, Some(version))
            } else {
                (Some(Status::Contended), None)
            };
            assert_eq!(
                (outcome, cached(&scene, 5), scene.owner.held_invalidations()),
                (ended, mapped, 1),
                "an upload at version {version} ends while the purge is held"
            );
            assert_eq!(acknowledge(&mut scene, &mut client), [asked.request]);
            assert_eq!(cached(&scene, 5), mapped, "version {version}");
        });
    }
}

#[test]
fn a_purge_judges_the_resident_and_the_upload_each_by_its_own_version() {
    scene(&PRINCIPALS, |mut scene| {
        let _lane = fenced(&mut scene);
        publish(&mut scene, request(0, 1), 5, 2);
        let at = request(1, 1);
        let serial = ready(&mut scene, at, 5, 8);
        purge(&mut scene, request(2, 1), 5, (3, 5));
        assert_eq!(cached(&scene, 5), None, "the resident at version 2");
        assert_eq!(finish_named(&mut scene, at, serial, 5, &object(8)), None);
        assert_eq!(cached(&scene, 5), Some(8));
    });
    scene(&PRINCIPALS, |mut scene| {
        let _lane = fenced(&mut scene);
        publish(&mut scene, request(0, 1), 5, 8);
        let at = request(1, 1);
        let serial = ready(&mut scene, at, 5, 2);
        purge(&mut scene, request(2, 1), 5, (3, 5));
        assert_eq!(cached(&scene, 5), Some(8), "the resident at version 8");
        assert_eq!(
            finish_named(&mut scene, at, serial, 5, &object(2)),
            Some(Status::Contended)
        );
        assert_eq!(scene.fetch(5), object(8));
    });
}

fn judged_above(scene: &mut Scene<'_, '_>, name: u8, version: u64, asked: (u64, u64)) -> [bool; 2] {
    let at = request(0, 1);
    let serial = ready(scene, at, name, version);
    let published = finish_named(scene, at, serial, name, &object(version));
    assert_eq!(published, None, "premise: version {version} publishes");
    let later = request(1, 1);
    let upload = ready(scene, later, name, version + 1);
    purge(scene, request(2, 1), name, asked);
    let resident = cached(scene, name) == Some(version);
    let ended = finish_named(scene, later, upload, name, &object(version + 1));
    assert!(
        ended.is_none() || ended == Some(Status::Contended),
        "{ended:?}"
    );
    [resident, ended.is_none()]
}

#[test]
fn a_purge_that_folds_the_key_s_intervals_into_one_hull_ends_what_the_hull_takes_in() {
    for (held, stays) in [(3, true), (4, false)] {
        scene(&PRINCIPALS, |mut scene| {
            let _lane = fenced(&mut scene);
            for low in [1, 3, 20, 22].into_iter().take(held) {
                hold(&mut scene, 5, (low, low));
            }
            assert_eq!(
                judged_above(&mut scene, 5, 10, (5, 5)),
                [stays; 2],
                "the resident at version 10 and the upload at version 11 beside {held} held intervals"
            );
        });
    }
}

#[test]
fn a_purge_that_saturates_its_page_ends_a_resident_and_an_upload_above_it() {
    for (room, stays) in [(1, true), (0, false)] {
        scene(&PRINCIPALS, |mut scene| {
            let (_store, mut client) = fenced(&mut scene);
            let pages = record().pages;
            let at = page_of(&key(1), pages);
            let mut names = (2..u8::MAX).filter(|name| page_of(&key(*name), pages) == at);
            let named = names.next().unwrap();
            let fits = (record().page_cap.get() as usize - page_len(0)) / ENTRY_LEN;
            let mut filled = 0;
            while filled < fits - room {
                let batch = (fits - room - filled).min(INVALIDATIONS);
                for name in names.by_ref().take(batch) {
                    hold(&mut scene, name, (3, 5));
                }
                let mut acknowledged = Vec::new();
                (scene.owner)
                    .cover_pending(&mut client, &mut acknowledged, 0)
                    .unwrap();
                assert_eq!(acknowledged.len(), batch);
                filled += batch;
            }
            assert_eq!(
                judged_above(&mut scene, named, 7, (3, 5)),
                [stays; 2],
                "the resident at version 7 and the upload at version 8 on a page with room for {room}"
            );
        });
    }
}

#[test]
fn a_repeat_of_an_acknowledged_purge_leaves_the_refill_in_flight_and_the_refill_cached() {
    scene(&PRINCIPALS, |mut scene| {
        let (store, mut client) = fenced(&mut scene);
        publish(&mut scene, request(0, 1), 5, 1);
        let first = purge(&mut scene, request(1, 1), 5, (1, 1));
        assert_eq!(cached(&scene, 5), None);
        assert_eq!(acknowledge(&mut scene, &mut client), [first.request]);
        let before = commits(&store, 5);
        let at = request(2, 1);
        let serial = ready(&mut scene, at, 5, 2);
        let beside = purge(&mut scene, request(3, 1), 5, (1, 1));
        assert_eq!(invalidated_toward(&mut scene, 1), [beside.request]);
        assert_eq!(
            finish_named(&mut scene, at, serial, 5, &object(2)),
            None,
            "the refill in flight beside the repeat publishes"
        );
        let behind = purge(&mut scene, request(1, 2), 5, (1, 1));
        assert_eq!(invalidated_toward(&mut scene, 1), [behind.request]);
        assert_eq!(
            (
                cached(&scene, 5),
                scene.owner.held_invalidations(),
                commits(&store, 5)
            ),
            (Some(2), 0, before),
            "the repeat behind the refill is answered with no page write and leaves version 2"
        );
        assert_eq!(scene.fetch(5), object(2));
        let named = purge(&mut scene, request(3, 2), 5, (1, 2));
        assert_eq!(
            (cached(&scene, 5), scene.owner.held_invalidations()),
            (None, 1),
            "a purge whose high end is the object's version removes it"
        );
        assert_eq!(acknowledge(&mut scene, &mut client), [named.request]);
    });
}
