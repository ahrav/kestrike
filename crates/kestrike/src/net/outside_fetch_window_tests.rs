use crate::storage::Operation;

use super::adapters::{FRAGMENT, drive, upload};
use super::fetch::Outcome;
use super::frame::{Kind, Status};
use super::owner_tests::{PRINCIPALS, payload};
use super::put_tests::{Scene, error, request, scene};
use super::requests::RequestId;
use super::upload::UploadOutcome;

const NAME: u8 = 6;

fn piece(object: &[u8], index: u32) -> &[u8] {
    let start = index as usize * FRAGMENT;
    &object[start..object.len().min(start + FRAGMENT)]
}

fn supplied(scene: &mut Scene<'_, '_>, id: RequestId, object: &[u8], index: u32) {
    let taken = (0..400).any(|_| {
        let taken = (scene.clients[0].supply(id, index, piece(object, index))).is_ok();
        if !taken {
            drive(scene, 1);
        }
        taken
    });
    assert!(taken, "the upload took fragment {index}");
}

fn decided(scene: &mut Scene<'_, '_>, id: RequestId) -> Option<UploadOutcome> {
    for _ in 0..2_000 {
        if scene.clients[0].put_outcome(id).is_some() {
            break;
        }
        drive(scene, 1);
    }
    let outcome = scene.clients[0].put_outcome(id);
    let retired = (0..400).any(|_| {
        let retired = scene.clients[0].retire(id);
        if !retired {
            drive(scene, 1);
        }
        retired
    });
    assert!(retired, "the decided upload retired");
    outcome
}

fn whole(scene: &mut Scene<'_, '_>, object: &[u8]) -> Option<UploadOutcome> {
    let id = upload(scene, NAME, object, 30_000_000);
    for index in 0..object.len().div_ceil(FRAGMENT) as u32 {
        supplied(scene, id, object, index);
    }
    decided(scene, id)
}

fn writes(scene: &Scene<'_, '_>) -> usize {
    scene.control.delivered(Operation::Write)
}

#[test]
fn each_reader_of_an_absent_key_ends_missing_while_no_put_has_begun() {
    scene(&PRINCIPALS, |mut scene| {
        let before = writes(&scene);
        for reader in [0, 1, 0, 1] {
            let (outcome, bytes) = scene.read(reader, NAME, 0);
            assert_eq!(outcome, Some(Outcome::Missing), "reader {reader}");
            assert!(bytes.is_empty());
        }
        let parked = scene.owner.report().parked;
        assert_eq!((parked.joined, parked.high_water), (0, 0));
        assert_eq!(writes(&scene), before, "a miss writes nothing");
    });
}

#[test]
fn a_begin_beside_an_open_fill_ends_in_progress() {
    scene(&PRINCIPALS, |mut scene| {
        let object = payload(2 * FRAGMENT, 61);
        let id = upload(&mut scene, NAME, &object, 30_000_000);
        supplied(&mut scene, id, &object, 0);
        drive(&mut scene, 10);
        assert_eq!(scene.clients[0].put_outcome(id), None, "the fill is open");
        let other = scene.frame(1, Kind::PutBegin, request(2, 1), NAME, |_| {});
        assert_eq!(error(&scene.one(1, &other)), Some(Status::InProgress));
        supplied(&mut scene, id, &object, 1);
        assert_eq!(decided(&mut scene, id), Some(UploadOutcome::Published));
    });
}

#[test]
fn a_second_put_behind_the_publication_publishes_and_writes_the_device_again() {
    scene(&PRINCIPALS, |mut scene| {
        let object = payload(2 * FRAGMENT, 61);
        let before = writes(&scene);
        assert_eq!(whole(&mut scene, &object), Some(UploadOutcome::Published));
        let first = writes(&scene) - before;
        assert!(first > 0, "the first fill wrote the device");
        assert_eq!(scene.fetch(NAME), object);
        assert_eq!(whole(&mut scene, &object), Some(UploadOutcome::Published));
        let second = writes(&scene) - before - first;
        println!("FETCHWINDOW first_writes={first} second_writes={second}");
        assert_eq!(second, first, "the second fill wrote the object again");
        assert_eq!(scene.fetch(NAME), object);
    });
}

#[test]
fn a_begin_past_the_peers_share_ends_request_pressure_and_its_key_stays_missing() {
    scene(&PRINCIPALS, |mut scene| {
        let before = writes(&scene);
        let first = scene.frame(1, Kind::PutBegin, request(1, 1), 5, |_| {});
        assert_eq!(error(&scene.one(1, &first)), None);
        let second = scene.frame(1, Kind::PutBegin, request(2, 1), NAME, |_| {});
        assert_eq!(error(&scene.one(1, &second)), Some(Status::RequestPressure));
        assert_eq!(scene.owner.put_report().refused_peer_share, 1);
        let (outcome, bytes) = scene.read(0, NAME, 0);
        assert_eq!(outcome, Some(Outcome::Missing));
        assert!(bytes.is_empty());
        assert_eq!(writes(&scene), before, "a refused BEGIN writes nothing");
    });
}
