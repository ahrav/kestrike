use super::frame::{Kind, Status};
use super::owner::{DrainStage, OwnerConfig};
use super::owner_tests::{PRINCIPALS, payload};
use super::put_tests::{Scene, cancel, error, fenced_coverage, prepare, request, scene_roomy_over};
use super::put_turn_tests::{THREE, Upload, piece, ready};
use crate::storage::IO_UNIT;
use crate::storage::owner_fixture::{Shape, sequence_storage_changed};

const PEER: usize = 0;
const OTHER: usize = 1;
const KEPT: u8 = 6;
const LONG_MS: u32 = 60_000;
const TURN_US: u64 = 100;

/// Begins an upload, runs `between` and prepares the upload, whose place then stands behind those that `between` took.
fn begun_for(
    scene: &mut Scene<'_, '_>,
    remaining_ms: u32,
    object: &[u8],
    between: impl FnOnce(&mut Scene<'_, '_>),
) -> (Upload, u64) {
    let (at, len) = (request(1, 1), object.len() as u32);
    let begin = scene.frame(PEER, Kind::PutBegin, at, KEPT, |header| {
        header.remaining_ms = remaining_ms;
    });
    let deadline_us = scene.turn * TURN_US + u64::from(remaining_ms) * 1_000;
    let serial = scene.one(PEER, &begin).allocation;
    between(scene);
    let asks = prepare(serial, len, 60_000);
    let asks = scene.frame(PEER, Kind::PutPrepare, at, KEPT, asks);
    let first = 8192 - scene.one(PEER, &asks).offset as usize;
    let upload = Upload {
        peer: PEER,
        at,
        serial,
        name: KEPT,
        first,
    };
    (upload, deadline_us)
}

fn send(scene: &mut Scene<'_, '_>, upload: Upload, object: &[u8]) {
    let (header, body) = piece(scene, upload, object, 0);
    scene.inject_edited(upload.peer, &header, &body, |_| {});
}

/// The writes that one poll with no device tick submitted, and the errors that peer [`PEER`] was sent in it.
fn polled(scene: &mut Scene<'_, '_>) -> (u64, Vec<Status>) {
    let writes = polled_writes(scene);
    let sent = scene.replies(PEER);
    (writes, sent.iter().filter_map(error).collect())
}

fn polled_writes(scene: &mut Scene<'_, '_>) -> u64 {
    let before = scene.owner.volume_report().writes_submitted;
    scene.polls(1);
    scene.owner.volume_report().writes_submitted - before
}

fn joining_scene(body: impl FnOnce(Scene<'_, '_>)) {
    let shape = Shape {
        units: 512,
        slots: 8,
    };
    let storage = sequence_storage_changed(20_000, shape, (6, 4, 6), (2, 1), |volume| {
        (volume.write_join, volume.hold_full) = (4 * IO_UNIT as u32, true);
    });
    scene_roomy_over(storage, THREE, &PRINCIPALS, body);
}

fn beside_an_upload_that_waits(
    waits: bool,
    remaining_ms: u32,
    early_us: u64,
    body: impl FnOnce(&mut Scene<'_, '_>, Upload, u64),
) {
    joining_scene(|mut scene| {
        let object = payload(1_000, 4_501);
        let (ahead, _) = ready(&mut scene, OTHER, request(0, 1), 5, &object);
        let (beside, _) = ready(&mut scene, OTHER, request(1, 1), 8, &object);
        let mut behind = None;
        let (kept, deadline_us) = begun_for(&mut scene, remaining_ms, &object, |scene| {
            behind = Some(ready(scene, PEER, request(0, 1), 7, &object).0);
        });
        scene.owner.bound_open_writes(2);
        for upload in [beside, ahead] {
            send(&mut scene, upload, &object);
            assert_eq!(polled(&mut scene).0, 1, "premise: the write is out");
        }
        while early_us > 0 && scene.turn * TURN_US + early_us < deadline_us {
            scene.polls(1);
        }
        send(&mut scene, kept, &object);
        if waits {
            send(&mut scene, behind.expect("a second upload"), &object);
        }
        assert_eq!(
            polled(&mut scene),
            (0, vec![]),
            "premise: no command is free"
        );
        scene.owner.bound_open_writes(3);
        body(&mut scene, kept, deadline_us);
    });
}

#[test]
fn a_run_that_adjoins_none_stays_open_for_a_millisecond_beside_an_upload_with_no_command() {
    for (waits, sent_in) in [(true, 10), (false, 0)] {
        beside_an_upload_that_waits(waits, LONG_MS, 0, |scene, _, _| {
            for turn in 0..=sent_in {
                let expected = (u64::from(turn == sent_in), vec![]);
                assert_eq!(polled(scene), expected, "{waits}, turn {turn}");
            }
        });
    }
}

#[test]
fn a_run_that_adjoins_goes_out_in_its_turn_unless_an_upload_is_still_to_write_also_behind_idle_turns()
 {
    for (to_come, sent_in) in [(false, 0), (true, 1)] {
        joining_scene(|mut scene| {
            let object = payload(1_000, 4_502);
            for spell in 0..2 {
                let what = format!("{to_come}, spell {spell}");
                let (at, name) = (1 + u64::from(spell), 10 * (1 + spell));
                let (ahead, _) = ready(&mut scene, OTHER, request(0, at), name, &object);
                let (next, _) = ready(&mut scene, OTHER, request(1, at), name + 1, &object);
                let third =
                    to_come.then(|| ready(&mut scene, PEER, request(0, at), name + 2, &object).0);
                send(&mut scene, ahead, &object);
                assert_eq!(polled(&mut scene).0, 1, "premise: {what}: one write is out");
                send(&mut scene, next, &object);
                for turn in 0..=sent_in {
                    let expected = (u64::from(turn == sent_in), vec![]);
                    assert_eq!(polled(&mut scene), expected, "{what}, turn {turn}");
                }
                if let Some(third) = third {
                    send(&mut scene, third, &object);
                }
                scene.turns(30);
                assert_eq!(scene.live(), 0, "premise: {what}: each upload ended");
                assert!(scene.visible(name + 1), "premise: {what}");
                for peer in [PEER, OTHER] {
                    let _ = scene.replies(peer);
                }
            }
        });
    }
}

#[test]
fn an_invalidate_of_an_upload_in_a_kept_run_is_answered_in_the_turn_that_answers_it_with_none_kept()
{
    for waits in [true, false] {
        beside_an_upload_that_waits(waits, LONG_MS, 0, |scene, _, _| {
            let store = crate::storage::store_tests::seeded_under(scene.owner.tenure());
            let (fencing, mut client) = fenced_coverage(&store, scene.owner.tenure());
            scene.owner.install_coverage(fencing).unwrap();
            let sent = polled(scene).0 + polled(scene).0;
            assert_eq!(sent, u64::from(!waits), "premise");
            let header = scene.frame(PEER, Kind::Invalidate, request(0, 2), KEPT, |header| {
                (header.allocation, header.offset) = (9, 9);
            });
            scene.inject(PEER, &header);
            let mut turns = Vec::new();
            for _ in 0..4 {
                assert_eq!(polled_writes(scene), 0, "premise: the run stays as it was");
                let answers = scene.sent_of(PEER, Kind::Invalidated).len();
                let mut covered = Vec::new();
                let ended = scene.owner.cover_pending(&mut client, &mut covered, 0);
                ended.expect("the page is written");
                turns.push((answers, covered.len()));
            }
            assert_eq!(turns, [(0, 1), (1, 0), (0, 0), (0, 0)], "{waits}");
            scene.owner.bound_open_writes(u32::MAX);
            scene.turns(30);
            assert!(!scene.visible(KEPT), "{waits}");
            assert_eq!(scene.visible(7), waits);
        });
    }
}

#[test]
fn the_end_of_an_upload_in_a_kept_run_sends_or_ends_the_run_in_its_turn() {
    beside_an_upload_that_waits(true, 20, 5 * TURN_US, |scene, _, deadline_us| {
        while scene.turn * TURN_US < deadline_us {
            assert_eq!(polled(scene), (0, vec![]), "ahead of the deadline");
        }
        assert_eq!(polled(scene), (1, vec![Status::TimedOut]));
    });
    beside_an_upload_that_waits(true, LONG_MS, 0, |scene, kept, _| {
        assert_eq!(polled(scene), (0, vec![]), "premise");
        let ends = scene.frame(PEER, Kind::PutCancel, kept.at, KEPT, cancel(kept.serial));
        scene.inject(PEER, &ends);
        assert_eq!(polled(scene), (1, vec![Status::Cancelled]));
    });
    for (stage, writes) in [(DrainStage::Fills, 1), (DrainStage::Mutations, 0)] {
        beside_an_upload_that_waits(true, LONG_MS, 0, |scene, _, _| {
            assert_eq!(polled(scene), (0, vec![]), "premise");
            scene.owner.drain(stage, scene.turn * TURN_US);
            let (sent, errors) = polled(scene);
            assert_eq!((sent, errors.len()), (writes, 2), "{stage:?}");
            let live = 2 + u32::from(stage == DrainStage::Fills);
            assert_eq!(
                scene.live(),
                live,
                "{stage:?}: the write ahead is still out"
            );
        });
    }
    beside_an_upload_that_waits(true, LONG_MS, 0, |scene, _, _| {
        assert_eq!(polled(scene), (0, vec![]), "premise");
        let _ = scene.owner.close(scene.turn * TURN_US);
        assert_eq!(polled(scene).0, 0);
        assert_eq!(scene.live(), 2, "the writes ahead are still out");
    });
}
