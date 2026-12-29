use std::num::NonZeroU16;

use super::adapters::drive;
use super::coverage_room_tests::{acknowledged, fenced, seeded};
use super::frame::{Kind, Status};
use super::owner::OwnerConfig;
use super::owner_tests::{OWNER, PRINCIPALS, key};
use super::put_tests::{Scene, attempts, error, named_begin, request, scene, scene_with, versions};
use super::upload::UploadOutcome;
use crate::failover::records::CoveragePage;
use crate::storage::page_coverage::{ENTRY_LEN, page_len};
use crate::storage::store::sim::{MemLog, Shared};
use crate::storage::store::{Client, Key};
use crate::storage::{CacheVersion, store_tests};

const PAGES: NonZeroU16 = NonZeroU16::new(2).unwrap();

fn stored(client: &mut Client<Shared, MemLog>, page: u16) -> CoveragePage {
    let read = client.read::<CoveragePage>(Key::Page(store_tests::shard(), page));
    read.unwrap().value().clone()
}

fn saturated(scene: &mut Scene<'_, '_>) -> Client<Shared, MemLog> {
    let (store, record) = seeded(scene, PAGES, page_len(2) as u32);
    let mut client = fenced(scene, &store, &record);
    for name in [1, 3, 5] {
        acknowledged(scene, &mut client, key(name), versions(4, 6));
    }
    let page = stored(&mut client, 1);
    assert!(
        page.saturated && page.entries.is_empty(),
        "the third key of page 1 saturates it: {page:?}"
    );
    assert!(!stored(&mut client, 0).saturated, "page 0 holds no entry");
    client
}

fn refusal(scene: &mut Scene<'_, '_>, at: u64, name: u8, version: u64) -> Option<Status> {
    let begin = named_begin(scene, at, name, version);
    error(&scene.one(1, &begin))
}

#[test]
fn a_saturated_page_refuses_a_begin_of_each_of_its_keys_at_every_version_with_attempt_exhausted() {
    scene(&PRINCIPALS, |mut scene| {
        let _client = saturated(&mut scene);
        let before = attempts(&scene);
        let begins = [(1, 5), (1, 9), (5, 0), (7, 0), (7, 9)];
        for (at, (name, version)) in (0..).zip(begins) {
            // A session holds two wire slots, and a refused BEGIN leaves its slot to the next generation.
            let id = request(at % 2, 1 + u64::from(at / 2));
            assert_eq!(
                refusal(&mut scene, id, name, version),
                Some(Status::AttemptExhausted),
                "key {name} at version {version}"
            );
        }
        assert_eq!(
            attempts(&scene),
            before,
            "no refused BEGIN starts an attempt"
        );
        let other = named_begin(&mut scene, request(1, 3), 2, 9);
        assert_eq!(
            scene.one(1, &other).kind,
            Kind::PutAuthority,
            "a key of the page that is not saturated"
        );
    });
}

/// Under the floor rule a full page grants a BEGIN above its floor and refuses each other one as covered. The page
/// has room for two chunks and its three keys are covered through version 6, so the third write leaves the floor 6
/// and no entry: key 1 is refused below its own interval, and key 7, which nobody invalidated, up to version 6.
#[test]
fn a_full_page_under_the_floor_rule_grants_a_begin_above_its_floor() {
    scene(&PRINCIPALS, |mut scene| {
        let (store, record) = seeded(&scene, PAGES, page_len(2) as u32);
        let mut client = fenced(&mut scene, &store, &record);
        scene.owner.coverage_mut().unwrap().set_floors();
        for name in [1, 3, 5] {
            acknowledged(&mut scene, &mut client, key(name), versions(4, 6));
        }
        let page = stored(&mut client, 1);
        assert_eq!((page.saturated, page.entries.len()), (false, ENTRY_LEN));
        for (at, (name, version)) in (0..).zip([(1, 3), (1, 6), (7, 0), (7, 6)]) {
            // A session holds two wire slots, and a refused BEGIN leaves its slot to the next generation.
            let id = request(at % 2, 1 + u64::from(at / 2));
            assert_eq!(
                refusal(&mut scene, id, name, version),
                Some(Status::Covered),
                "key {name} at version {version}"
            );
        }
        // A peer of the scene holds one PUT at once, so one BEGIN is granted.
        let above = named_begin(&mut scene, request(0, 3), 7, 7);
        assert_eq!(scene.one(1, &above).kind, Kind::PutAuthority);
    });
}

#[test]
fn a_stored_saturated_page_with_no_entry_refuses_a_begin_with_attempt_exhausted() {
    scene(&PRINCIPALS, |mut scene| {
        let (store, record) = seeded(&scene, PAGES, page_len(2) as u32);
        let mut writer = store_tests::client(&store);
        let read = writer
            .read::<CoveragePage>(Key::Page(store_tests::shard(), 1))
            .unwrap();
        let saturated = CoveragePage {
            saturated: true,
            ..read.value().clone()
        };
        assert!(saturated.entries.is_empty(), "the page holds no entry");
        writer.replace(&read, saturated).unwrap();
        let _client = fenced(&mut scene, &store, &record);
        let before = attempts(&scene);
        for (at, (name, version)) in (0..).zip([(1, 0), (1, 9), (3, 9)]) {
            // A session holds two wire slots, and a refused BEGIN leaves its slot to the next generation.
            let id = request(at % 2, 1 + u64::from(at / 2));
            assert_eq!(
                refusal(&mut scene, id, name, version),
                Some(Status::AttemptExhausted),
                "key {name} at version {version}"
            );
        }
        assert_eq!(
            attempts(&scene),
            before,
            "no refused BEGIN starts an attempt"
        );
    });
}

#[test]
fn an_interval_and_a_held_entry_refuse_a_begin_with_contended_beside_a_saturated_page() {
    scene(&PRINCIPALS, |mut scene| {
        let mut client = saturated(&mut scene);
        acknowledged(&mut scene, &mut client, key(2), versions(5, 9));
        (scene.owner.coverage_mut().unwrap()).hold((key(4), versions(5, 9)));
        let begins = [(2, 6), (2, 0), (4, 6), (4, 0)];
        for (at, (name, version)) in (0..).zip(begins) {
            // A session holds two wire slots, and a refused BEGIN leaves its slot to the next generation.
            let id = request(at % 2, 1 + u64::from(at / 2));
            assert_eq!(
                refusal(&mut scene, id, name, version),
                Some(Status::Covered),
                "key {name} at version {version}"
            );
        }
        let outside = named_begin(&mut scene, request(0, 3), 2, 4);
        assert_eq!(
            scene.one(1, &outside).kind,
            Kind::PutAuthority,
            "a version outside the interval"
        );
    });
}

#[test]
fn a_spent_grant_budget_refuses_a_begin_with_contended_beside_a_saturated_page() {
    let config = OwnerConfig {
        lookup_work: 0,
        follow: super::parked::FollowConfig::OFF,
        ..OWNER
    };
    scene_with(config, &PRINCIPALS, |mut scene| {
        let _client = saturated(&mut scene);
        assert_eq!(
            refusal(&mut scene, request(0, 1), 2, 9),
            Some(Status::Contended),
            "the coverage admits key 2, and its grant cannot be paid"
        );
        assert_eq!(
            refusal(&mut scene, request(1, 1), 1, 9),
            Some(Status::AttemptExhausted),
            "the coverage refuses key 1 ahead of the grant"
        );
    });
}

#[test]
fn a_client_s_put_to_a_saturated_page_ends_failed_attempt_exhausted_on_its_one_begin() {
    scene(&PRINCIPALS, |mut scene| {
        let _client = saturated(&mut scene);
        let now = scene.turn * 100;
        let id = scene.clients[0]
            .put(key(7), CacheVersion(9), now, 1_000_000)
            .unwrap();
        for _ in 0..400 {
            if scene.clients[0].put_outcome(id).is_some() {
                break;
            }
            drive(&mut scene, 1);
        }
        assert_eq!(
            scene.clients[0].put_outcome(id),
            Some(UploadOutcome::Failed(Status::AttemptExhausted))
        );
        drive(&mut scene, 64);
        let report = scene.owner.put_report();
        assert_eq!(
            (report.refused_other, report.begun),
            (1, 0),
            "the client sends one BEGIN and no other"
        );
    });
}
