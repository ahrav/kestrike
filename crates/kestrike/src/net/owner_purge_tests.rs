//! An INVALIDATE removes the key's resident object if its version is at or below the interval's upper bound and
//! revokes the key's upload under the same condition.

use super::fetch::Outcome;
use super::frame::{Header, Kind, Status};
use super::owner::{DrainStage, DropReason, INVALIDATIONS};
use super::owner_drain_tests::{commits, fenced, invalidated_toward};
use super::owner_tests::{PRINCIPALS, key, payload};
use super::put_claim_wait_tests::open_log;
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
    crate::storage::store_tests::PAGE_CAP.with(|cap| cap.set(4_096));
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
                let batch = (fits - room - filled).min(64);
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
        let at = request(0, 2);
        let serial = ready(&mut scene, at, 5, 2);
        let beside = purge(&mut scene, request(1, 2), 5, (1, 1));
        assert_eq!(invalidated_toward(&mut scene, 1), [beside.request]);
        assert_eq!(
            finish_named(&mut scene, at, serial, 5, &object(2)),
            None,
            "the refill in flight beside the repeat publishes"
        );
        let behind = purge(&mut scene, request(0, 3), 5, (1, 1));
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
        let named = purge(&mut scene, request(1, 3), 5, (1, 2));
        assert_eq!(
            (cached(&scene, 5), scene.owner.held_invalidations()),
            (None, 1),
            "a purge whose high end is the object's version removes it"
        );
        assert_eq!(acknowledge(&mut scene, &mut client), [named.request]);
    });
}

fn require_log(scene: &Scene<'_, '_>) {
    (scene.storage.with_suffix(|log| log.hold(true))).expect("the capture mutex is free");
}

fn records(scene: &Scene<'_, '_>) -> u64 {
    (scene.storage.with_suffix(|log| log.next_seq())).expect("the capture mutex is free")
}

fn waits(scene: &Scene<'_, '_>) -> (usize, usize) {
    let owner = &scene.owner;
    (owner.unremoved_invalidations(), owner.held_invalidations())
}

#[test]
fn a_purge_of_a_cached_key_waits_for_the_log_s_open_and_is_answered_behind_its_removal() {
    scene(&PRINCIPALS, |mut scene| {
        let (store, mut client) = fenced(&mut scene);
        publish(&mut scene, request(0, 1), 5, 2);
        let page = page_of(&key(5), record().pages);
        let beside = (6..u8::MAX)
            .find(|name| page_of(&key(*name), record().pages) == page)
            .expect("a second key of the page");
        require_log(&scene);
        purge(&mut scene, request(1, 1), 5, (1, 3));
        let absent = purge(&mut scene, request(2, 1), beside, (1, 3));
        assert_eq!(
            (waits(&scene), cached(&scene, 5)),
            ((1, 1), Some(2)),
            "the purge of the cached key waits for its removal beside the held purge of an absent key"
        );
        assert_eq!(
            scene.fetch(5),
            object(2),
            "ahead of the removal a GET reads the object"
        );
        let begin = scene.frame(1, Kind::PutBegin, request(0, 2), 5, |header| {
            header.remaining_ms = 10_000;
            header.offset = 3;
        });
        assert_eq!(
            error(&scene.one(1, &begin)),
            Some(Status::Covered),
            "from the purge's arrival no upload inside its interval is admitted"
        );
        let before = commits(&store, 5);
        assert_eq!(acknowledge(&mut scene, &mut client), [absent.request]);
        assert_eq!(
            (waits(&scene), commits(&store, 5), cached(&scene, 5)),
            ((1, 0), before + 1, Some(2)),
            "a write of the page neither carries nor answers the waiting purge"
        );
        let again = purge(&mut scene, request(1, 2), 5, (1, 3));
        assert_eq!(waits(&scene), (1, 0), "a resend joins the waiting purge");
        open_log(&scene, 16);
        scene.polls(1);
        assert_eq!(
            (waits(&scene), cached(&scene, 5), records(&scene)),
            ((0, 1), None, 1),
            "the turn behind the open records and runs the removal"
        );
        assert!(
            invalidated_toward(&mut scene, 1).is_empty(),
            "the answer waits for the page write"
        );
        assert_eq!(scene.read(0, 5, 0).0, Some(Outcome::Missing));
        assert_eq!(acknowledge(&mut scene, &mut client), [again.request]);
        assert_eq!(scene.read(0, 5, 0).0, Some(Outcome::Missing));
    });
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum End {
    Room,
    Busy,
    HoldEnds,
    FillsDrain,
    OpenedAndClosed,
    MutationsDrain,
    StorageCloses,
    OwnerCloses,
}

#[test]
fn a_waiting_purge_ends_removed_or_unanswered_by_what_became_of_the_log_and_the_owner() {
    use End::*;
    for (end, removed, unrecorded) in [
        (Room, true, 0),
        (Busy, true, 0),
        (HoldEnds, true, 0),
        (FillsDrain, true, 0),
        (OpenedAndClosed, false, 1),
        (MutationsDrain, false, 0),
        (StorageCloses, false, 0),
        (OwnerCloses, false, 0),
    ] {
        scene(&PRINCIPALS, |mut scene| {
            let (_store, mut client) = fenced(&mut scene);
            publish(&mut scene, request(0, 1), 5, 2);
            require_log(&scene);
            let asked = purge(&mut scene, request(1, 1), 5, (1, 3));
            assert_eq!(waits(&scene), (1, 0));
            let now = scene.turn * 100;
            match end {
                Room => {
                    open_log(&scene, 0);
                    scene.polls(3);
                    assert_eq!(
                        (waits(&scene), cached(&scene, 5)),
                        ((1, 0), Some(2)),
                        "an open log with no room keeps the purge waiting"
                    );
                    (scene.storage.with_suffix(|log| log.extend(16))).unwrap();
                }
                Busy => {
                    open_log(&scene, 16);
                    let storage = scene.storage;
                    (storage.with_suffix(|_| scene.polls(3))).expect("a free capture mutex");
                    assert_eq!(
                        (waits(&scene), cached(&scene, 5)),
                        ((1, 0), Some(2)),
                        "a capture mutex that another holder has keeps the purge waiting"
                    );
                }
                HoldEnds => (scene.storage.with_suffix(|log| log.hold(false))).unwrap(),
                FillsDrain => {
                    scene.owner.drain(DrainStage::Fills, now);
                    open_log(&scene, 16);
                }
                OpenedAndClosed => {
                    open_log(&scene, 16);
                    (scene.storage.with_suffix(|log| log.close())).unwrap();
                }
                MutationsDrain => scene.owner.drain(DrainStage::Mutations, now),
                StorageCloses => scene.storage.close(),
                OwnerCloses => {
                    scene.owner.close(now);
                }
            }
            scene.polls(1);
            assert_eq!(
                (waits(&scene), scene.owner.report().invalidations_unrecorded),
                ((0, usize::from(removed)), unrecorded),
                "{end:?}"
            );
            if end != StorageCloses && end != OwnerCloses {
                assert_eq!(cached(&scene, 5), (!removed).then_some(2), "{end:?}");
            }
            if removed {
                assert_eq!(records(&scene), u64::from(end != HoldEnds), "{end:?}");
                assert_eq!(acknowledge(&mut scene, &mut client), [asked.request]);
            } else {
                scene.turns(4);
                assert!(invalidated_toward(&mut scene, 1).is_empty(), "{end:?}");
            }
        });
    }
}

#[test]
fn a_log_that_closed_behind_its_open_declines_a_purge_of_a_cached_key_at_once() {
    scene(&PRINCIPALS, |mut scene| {
        let _lane = fenced(&mut scene);
        publish(&mut scene, request(0, 1), 5, 2);
        open_log(&scene, 16);
        (scene.storage.with_suffix(|log| log.close())).unwrap();
        purge(&mut scene, request(1, 1), 5, (1, 3));
        assert_eq!(
            (
                waits(&scene),
                scene.owner.report().invalidations_unrecorded,
                cached(&scene, 5)
            ),
            ((0, 0), 1, Some(2))
        );
    });
}

fn fill_with_waiting(scene: &mut Scene<'_, '_>) -> Vec<u64> {
    let asked = (0..INVALIDATIONS as u64)
        .map(|high| {
            let at = request(2, 1 + high);
            let frame = scene.frame(1, Kind::Invalidate, at, 5, |header| {
                header.allocation = 1;
                header.offset = 2 + high;
            });
            scene.inject(1, &frame);
            scene.polls(1);
            frame.request
        })
        .collect();
    scene.turns(4);
    assert_eq!(waits(scene), (INVALIDATIONS, 0));
    asked
}

#[test]
fn waiting_purges_fill_the_held_list_s_places_and_a_turn_runs_256_of_their_removals() {
    scene(&PRINCIPALS, |mut scene| {
        let (_store, mut client) = fenced(&mut scene);
        publish(&mut scene, request(0, 1), 5, 2);
        require_log(&scene);
        let asked = fill_with_waiting(&mut scene);
        let declined = |scene: &Scene<'_, '_>| {
            let report = scene.owner.report();
            (
                report.invalidations_full,
                report.dropped_by[DropReason::Declined as usize],
            )
        };
        let (full, dropped) = declined(&scene);
        purge(&mut scene, request(1, 1), 6, (1, 1));
        assert_eq!(declined(&scene), (full + 1, dropped + 1));
        assert_eq!(waits(&scene), (INVALIDATIONS, 0));
        assert!(invalidated_toward(&mut scene, 1).is_empty());
        open_log(&scene, 16);
        for turn in 1..=INVALIDATIONS / 256 {
            scene.polls(1);
            assert_eq!(waits(&scene), (INVALIDATIONS - 256 * turn, 256 * turn));
        }
        assert_eq!((cached(&scene, 5), records(&scene)), (None, 1));
        let mut answered = Vec::new();
        while answered.len() < INVALIDATIONS {
            let before = answered.len();
            (scene.owner)
                .cover_pending(&mut client, &mut Vec::new(), 0)
                .unwrap();
            scene.turns(20);
            answered.extend(invalidated_toward(&mut scene, 1));
            assert!(answered.len() > before, "{before} answers");
        }
        answered.sort_unstable();
        assert_eq!(answered, asked);
    });
}

#[test]
fn a_full_list_declines_a_repeat_whose_removal_would_wait() {
    let one = u32::try_from(page_len(0) + ENTRY_LEN).unwrap();
    crate::storage::store_tests::PAGE_CAP.with(|cap| cap.set(one));
    scene(&PRINCIPALS, |mut scene| {
        let (_store, mut client) = fenced(&mut scene);
        publish(&mut scene, request(0, 1), 5, 2);
        require_log(&scene);
        let page = page_of(&key(5), record().pages);
        for name in (6..u8::MAX)
            .filter(|name| page_of(&key(*name), record().pages) == page)
            .take(2)
        {
            hold(&mut scene, name, (1, 1));
        }
        acknowledge(&mut scene, &mut client);
        let fencing = scene.owner.coverage_mut().unwrap();
        assert!(
            fencing.known_saturated(&key(5)),
            "premise: the page's commit already blocks each version of the key"
        );
        fill_with_waiting(&mut scene);
        purge(&mut scene, request(1, 1), 5, (1, 1 << 20));
        assert_eq!(
            (
                waits(&scene),
                scene.owner.report().invalidations_unrecorded,
                cached(&scene, 5)
            ),
            ((INVALIDATIONS, 0), 1, Some(2))
        );
    });
}

#[test]
fn a_waiting_purge_ends_an_upload_of_its_key_that_waits_for_the_same_open() {
    for written in [true, false] {
        scene(&PRINCIPALS, |mut scene| {
            let (_store, mut client) = fenced(&mut scene);
            publish(&mut scene, request(0, 1), 5, 2);
            let at = request(1, 1);
            if written {
                let serial = ready(&mut scene, at, 5, 3);
                require_log(&scene);
                let (data, body) = scene.fragment_from(1, at, serial, 5, &object(3), 0);
                scene.inject_edited(1, &data, &body, |_| {});
            } else {
                require_log(&scene);
                let begin = scene.frame(1, Kind::PutBegin, at, 5, |header| {
                    header.remaining_ms = 10_000;
                    header.offset = 3;
                });
                let serial = scene.one(1, &begin).allocation;
                let shape = prepare(serial, LEN as u32, 60_000);
                let header = scene.frame(1, Kind::PutPrepare, at, 5, shape);
                scene.inject(1, &header);
            }
            scene.turns(10);
            let report = scene.owner.put_report();
            assert_eq!(
                (report.record_waiters, report.journal_waits, scene.live()),
                (u32::from(written), u64::from(!written), 1),
                "premise: the upload waits for the open, its body written: {written}"
            );
            let _ = scene.replies(1);
            let frame = scene.frame(1, Kind::Invalidate, request(2, 1), 5, |header| {
                header.allocation = 1;
                header.offset = 5;
            });
            scene.inject(1, &frame);
            scene.turns(3);
            let ends: Vec<_> = (scene.replies(1).iter())
                .filter(|reply| reply.kind == Kind::PutError)
                .map(error)
                .collect();
            assert_eq!(
                (ends, scene.live(), waits(&scene), cached(&scene, 5)),
                (vec![Some(Status::Contended)], 0, (1, 0), Some(2)),
                "the purge ends the upload ahead of the open, its body written: {written}"
            );
            open_log(&scene, 16);
            scene.polls(1);
            assert_eq!((waits(&scene), cached(&scene, 5)), ((0, 1), None));
            assert_eq!(acknowledge(&mut scene, &mut client), [frame.request]);
            assert_eq!(scene.owner.put_report().published, 1);
        });
    }
}
