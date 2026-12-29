//! These tests check the owner's turn order for fills.

use super::frame::{Header, Kind, Status};
use super::owner::{DropReason, HOLD_VERDICTS, OwnerConfig, Step, TURN_STEPS};
use super::owner_tests::{OWNER, PRINCIPALS, payload};
use super::put::{OFFERED_PIECES, PutConfig, take_fill_reads};
use super::put_tests::{
    Scene, cancel, lending_storage, prepare, request, scene_roomy, scene_roomy_over,
};
use super::serve::ServeConfig;

const PEER: usize = 1;
const OTHER: usize = 0;

#[derive(Clone, Copy)]
struct Upload {
    peer: usize,
    at: u64,
    serial: u64,
    name: u8,
    first: usize,
}

fn ready(
    scene: &mut Scene<'_, '_>,
    peer: usize,
    at: u64,
    name: u8,
    object: &[u8],
) -> (Upload, u32) {
    let serial = scene.begin(peer, at, name);
    let len = object.len() as u32;
    let header = scene.frame(
        peer,
        Kind::PutPrepare,
        at,
        name,
        prepare(serial, len, 60_000),
    );
    let ready = scene.one(peer, &header);
    assert_eq!(ready.kind, Kind::PutReady, "{ready:?}");
    let first = 8192 - ready.offset as usize;
    let upload = Upload {
        peer,
        at,
        serial,
        name,
        first,
    };
    (upload, ready.count)
}

fn piece(
    scene: &mut Scene<'_, '_>,
    upload: Upload,
    object: &[u8],
    index: u32,
) -> (Header, Vec<u8>) {
    let (total, first) = (object.len(), upload.first);
    let (start, len) = match index as usize {
        0 => (0, first.min(total)),
        later => {
            let start = first + (later - 1) * 8192;
            (start, 8192.min(total - start))
        }
    };
    let count = match total.checked_sub(first) {
        Some(rest) if rest > 0 => 1 + rest.div_ceil(8192),
        _ => 1,
    };
    let header = scene.frame(
        upload.peer,
        Kind::PutData,
        upload.at,
        upload.name,
        |header| {
            header.allocation = upload.serial;
            header.metadata_len = 0;
            header.body_len = total as u32;
            header.total = total as u64;
            header.count = count as u32;
            header.index = index;
            header.offset = start as u64 | (8192 - first as u64) << 48;
            header.datagram_len = len as u32;
        },
    );
    (header, object[start..start + len].to_vec())
}

fn upload_held(scene: &mut Scene<'_, '_>, upload: Upload, object: &[u8], count: u32) {
    for index in 0..count {
        let (header, body) = piece(scene, upload, object, index);
        scene.inject_edited(upload.peer, &header, &body, |_| {});
        scene.polls(2);
    }
}

fn writes_out(scene: &Scene<'_, '_>) -> u64 {
    let report = scene.owner.volume_report();
    report.writes_submitted - report.writes_done
}

fn results(replies: &[Header]) -> usize {
    let published = replies.iter().filter(|reply| reply.kind == Kind::PutResult);
    published.count()
}

fn record() {
    TURN_STEPS.with(|steps| *steps.borrow_mut() = Some(Vec::new()));
}

fn recorded() -> Vec<Step> {
    TURN_STEPS.with(|steps| steps.borrow_mut().take().unwrap_or_default())
}

#[test]
fn a_fill_whose_last_write_ended_publishes_ahead_of_the_receive_step_and_the_hits_check() {
    scene_roomy(OWNER, &PRINCIPALS, |mut scene| {
        let object = payload(45_000, 4201);
        let (upload, count) = ready(&mut scene, PEER, request(1, 1), 5, &object);
        upload_held(&mut scene, upload, &object, count);
        assert!(
            writes_out(&scene) > 0,
            "the fill's writes stay at the device"
        );
        assert_eq!(scene.owner.put_report().published, 0);
        assert_eq!(results(&scene.replies(PEER)), 0);
        record();
        scene.turns(1);
        let steps = recorded();
        assert_eq!(
            steps,
            [
                Step::Turn,
                Step::Published,
                Step::Received,
                Step::Answered,
                Step::Hits,
                Step::Progress
            ],
            "the turn that polls the last terminal publishes first and sends the result ahead of its batch"
        );
        assert_eq!(scene.owner.put_report().published, 1);
        assert_eq!(results(&scene.replies(PEER)), 1);
        scene.turns(4);
        assert_eq!(scene.fetch(5), object);
    });
}

const THREE: OwnerConfig = OwnerConfig {
    request_slots: 6,
    peer_requests: 3,
    serve: ServeConfig {
        slots: 6,
        ..OWNER.serve
    },
    put: PutConfig {
        puts: 4,
        peer_puts: 2,
        ..OWNER.put
    },
    ..OWNER
};

#[test]
fn two_fills_that_end_in_one_poll_take_a_look_for_offers_between_their_publishes() {
    scene_roomy_over(lending_storage(6, 4, 6), THREE, &PRINCIPALS, |mut scene| {
        let (first, second, third) = (
            payload(12_000, 4202),
            payload(12_000, 4203),
            payload(12_000, 4204),
        );
        let (late, _) = ready(&mut scene, PEER, request(0, 1), 7, &third);
        let (one, count) = ready(&mut scene, PEER, request(1, 1), 5, &first);
        let (two, _) = ready(&mut scene, OTHER, request(1, 1), 6, &second);
        upload_held(&mut scene, one, &first, count);
        upload_held(&mut scene, two, &second, count);
        assert_eq!(writes_out(&scene), 2, "one write of each fill stays out");
        scene.replies(PEER);
        scene.replies(OTHER);
        let get = scene.get(OTHER, request(0, 1), 9);
        scene.inject(OTHER, &get);
        let (header, body) = piece(&mut scene, late, &third, 0);
        scene.inject_edited(PEER, &header, &body, |_| {});
        let before = scene.owner.serve_report().requests;
        record();
        scene.turns(1);
        let steps = recorded();
        assert_eq!(
            steps,
            [
                Step::Turn,
                Step::Published,
                Step::Looked,
                Step::Offered,
                Step::Published,
                Step::Received,
                Step::Verdicts,
                Step::Hits,
                Step::Progress
            ],
            "the look between the two publishes takes the offer and leaves the GET to the receive step"
        );
        assert_eq!(scene.owner.put_report().published, 2);
        assert_eq!(
            scene.owner.serve_report().requests - before,
            1,
            "the receive step takes the GET the look left"
        );
        let (header, body) = piece(&mut scene, late, &third, 1);
        scene.inject_edited(PEER, &header, &body, |_| {});
        scene.turns(6);
        assert_eq!(scene.owner.put_report().published, 3);
        assert!(scene.visible(7), "the offer the look took publishes");
    });
}

#[test]
fn both_answers_of_lends_ahead_publish_the_same_object_with_the_same_writes() {
    let mut ends = Vec::new();
    for ahead in [false, true] {
        scene_roomy(OWNER, &PRINCIPALS, |mut scene| {
            scene.owner.lend_ahead(ahead);
            let object = payload(45_000, 4205);
            let (upload, count) = ready(&mut scene, PEER, request(1, 1), 5, &object);
            let before = scene.owner.volume_report().writes_submitted;
            let mut published = 0;
            for index in 0..count {
                let (header, body) = piece(&mut scene, upload, &object, index);
                scene.inject_edited(PEER, &header, &body, |_| {});
                scene.turns(4);
                published += results(&scene.replies(PEER));
            }
            scene.turns(10);
            published += results(&scene.replies(PEER));
            let writes = scene.owner.volume_report().writes_submitted - before;
            let put = scene.owner.put_report();
            let stored = scene.fetch(5);
            assert_eq!(stored, object, "lends ahead: {ahead}");
            ends.push((published, put.published, put.failed_other, writes, stored));
        });
    }
    assert_eq!(ends[0].0, 1, "the held road publishes once");
    assert_eq!(ends[0], ends[1], "both roads end alike");
}

#[test]
fn a_turn_with_no_fill_at_work_runs_no_fill_step_and_reads_no_fill() {
    scene_roomy(OWNER, &PRINCIPALS, |mut scene| {
        let object = payload(4096, 4206);
        let (upload, count) = ready(&mut scene, PEER, request(1, 1), 5, &object);
        for index in 0..count {
            let (header, body) = piece(&mut scene, upload, &object, index);
            scene.inject_edited(PEER, &header, &body, |_| {});
            scene.turns(4);
        }
        scene.turns(10);
        assert_eq!(scene.owner.put_report().published, 1);
        assert_eq!(scene.live(), 0, "no upload is live");
        take_fill_reads();
        record();
        let stored = scene.fetch(5);
        let steps = recorded();
        assert_eq!(stored, object);
        assert!(steps.len() >= 4, "the hit took a turn: {steps:?}");
        assert!(
            steps.iter().all(|step| matches!(
                step,
                Step::Turn | Step::Received | Step::Hits | Step::Progress
            )),
            "{steps:?}"
        );
        assert_eq!(take_fill_reads(), 0, "a turn with no fill reads none");
    });
}

struct Held;

impl Held {
    fn hold() -> Self {
        HOLD_VERDICTS.set(true);
        Self
    }
}

impl Drop for Held {
    fn drop(&mut self) {
        HOLD_VERDICTS.set(false);
    }
}

fn free(scene: &Scene<'_, '_>) -> u32 {
    scene.owner.receive_pool().report().free
}

fn acks(replies: &[Header]) -> Vec<u32> {
    let acks = replies.iter().filter(|reply| reply.kind == Kind::PutAck);
    acks.map(|ack| ack.index).collect()
}

#[test]
fn a_piece_lent_ahead_of_its_verdict_is_settled_from_the_kept_packet() {
    scene_roomy(OWNER, &PRINCIPALS, |mut scene| {
        scene.owner.lend_ahead(true);
        let object = payload(45_000, 4207);
        let (upload, count) = ready(&mut scene, PEER, request(1, 1), 5, &object);
        let before = scene.owner.volume_report().writes_submitted;
        let held = Held::hold();
        for index in 0..4 {
            let (header, body) = piece(&mut scene, upload, &object, index);
            scene.inject_edited(PEER, &header, &body, |_| {});
            scene.turns(2);
        }
        let early = acks(&scene.replies(PEER));
        assert!(
            early.iter().all(|base| *base == 0),
            "no check passed yet: {early:?}"
        );
        drop(held);
        scene.turns(2);
        assert_eq!(
            acks(&scene.replies(PEER)).last(),
            Some(&4),
            "the four verdicts settle the four lent pieces"
        );
        for index in 4..count {
            let (header, body) = piece(&mut scene, upload, &object, index);
            scene.inject_edited(PEER, &header, &body, |_| {});
            scene.turns(2);
        }
        scene.turns(8);
        assert!(scene.owner.volume_report().writes_submitted > before);
        assert_eq!(scene.owner.put_report().published, 1);
        assert_eq!(scene.fetch(5), object);
    });
}

#[test]
fn an_ack_with_pieces_lent_past_the_receipt_base_names_the_base() {
    scene_roomy(OWNER, &PRINCIPALS, |mut scene| {
        scene.owner.lend_ahead(true);
        let object = payload(45_000, 4208);
        let (upload, _) = ready(&mut scene, PEER, request(1, 1), 5, &object);
        let first = piece(&mut scene, upload, &object, 0);
        scene.inject_edited(PEER, &first.0, &first.1, |_| {});
        scene.turns(2);
        assert_eq!(acks(&scene.replies(PEER)), [1]);
        let _held = Held::hold();
        for index in 1..3 {
            let (header, body) = piece(&mut scene, upload, &object, index);
            scene.inject_edited(PEER, &header, &body, |_| {});
            scene.turns(2);
        }
        let again = piece(&mut scene, upload, &object, 0);
        scene.inject_edited(PEER, &again.0, &again.1, |_| {});
        scene.turns(2);
        let bases = acks(&scene.replies(PEER));
        assert!(
            !bases.is_empty() && bases.iter().all(|base| *base == 1),
            "each ACK names the base below the two lent pieces: {bases:?}"
        );
        assert_eq!(scene.owner.put_report().failed_other, 0);
    });
}

fn send(scene: &mut Scene<'_, '_>, upload: Upload, object: &[u8], pieces: std::ops::Range<u32>) {
    for index in pieces {
        let (header, body) = piece(scene, upload, object, index);
        scene.inject_edited(upload.peer, &header, &body, |_| {});
        scene.polls(2);
    }
}

fn written(scene: &Scene<'_, '_>) -> u64 {
    scene.owner.volume_report().writes_submitted
}

#[test]
fn a_held_tenure_sends_no_write_ahead_of_a_count_and_both_roads_publish_the_same_object() {
    let mut ends = Vec::new();
    for ahead in [false, true] {
        scene_roomy(OWNER, &PRINCIPALS, |mut scene| {
            scene.owner.lend_ahead(ahead);
            let object = payload(45_000, 4209);
            let (upload, count) = ready(&mut scene, PEER, request(1, 1), 5, &object);
            let before = written(&scene);
            let held = Held::hold();
            send(&mut scene, upload, &object, 0..4);
            assert_eq!(
                written(&scene) - before,
                u64::from(ahead),
                "lends ahead {ahead}: the first segment's four pieces are lent and none is counted"
            );
            drop(held);
            scene.turns(2);
            send(&mut scene, upload, &object, 4..count);
            scene.turns(8);
            let put = scene.owner.put_report();
            let writes = written(&scene) - before;
            let stored = scene.fetch(5);
            assert_eq!(stored, object, "lends ahead {ahead}");
            ends.push((put.published, put.failed_other, writes, stored));
        });
    }
    assert_eq!(ends[0].0, 1, "the held road publishes once");
    assert_eq!(ends[0], ends[1], "both roads end alike");
}

#[test]
fn a_fill_answers_its_client_behind_its_last_verdict_and_its_last_terminal() {
    for terminal_first in [true, false] {
        scene_roomy(OWNER, &PRINCIPALS, |mut scene| {
            scene.owner.lend_ahead(true);
            let object = payload(12_000, 4210);
            let (upload, count) = ready(&mut scene, PEER, request(1, 1), 5, &object);
            let before = written(&scene);
            let held = Held::hold();
            send(&mut scene, upload, &object, 0..count);
            assert_eq!(
                (written(&scene) - before, writes_out(&scene)),
                (1, 1),
                "terminal first {terminal_first}: the header's page leaves with the last piece"
            );
            if terminal_first {
                scene.turns(6);
                assert_eq!(writes_out(&scene), 0, "the terminal came");
                assert_eq!(results(&scene.replies(PEER)), 0, "a verdict is out");
                drop(held);
                scene.polls(3);
            } else {
                drop(held);
                scene.polls(3);
                assert_eq!(writes_out(&scene), 1, "the verdicts came");
                assert_eq!(results(&scene.replies(PEER)), 0, "the write is out");
                assert_eq!(scene.owner.put_report().published, 0);
                scene.turns(2);
            }
            assert_eq!(
                results(&scene.replies(PEER)),
                1,
                "terminal first {terminal_first}"
            );
            assert_eq!(written(&scene) - before, 1, "one command wrote the object");
            assert_eq!(scene.fetch(5), object);
        });
    }
}

#[derive(Debug, Clone, Copy)]
enum End {
    Cancel,
    Expiry,
    Close,
}

#[test]
fn an_upload_that_ends_with_pieces_at_the_drive_and_at_the_checker_gets_its_packets_back_behind_both()
 {
    for end in [End::Cancel, End::Expiry, End::Close] {
        scene_roomy(OWNER, &PRINCIPALS, |mut scene| {
            scene.owner.lend_ahead(true);
            let idle = free(&scene);
            let object = payload(45_000, 4211);
            let at = request(1, 1);
            let begin = scene.frame(PEER, Kind::PutBegin, at, 5, |header| {
                if matches!(end, End::Expiry) {
                    header.remaining_ms = 20;
                }
            });
            let serial = scene.one(PEER, &begin).allocation;
            let header = scene.frame(
                PEER,
                Kind::PutPrepare,
                at,
                5,
                prepare(serial, 45_000, 60_000),
            );
            let ready = scene.one(PEER, &header);
            assert_eq!(ready.kind, Kind::PutReady, "{end:?}: {ready:?}");
            let upload = Upload {
                peer: PEER,
                at,
                serial,
                name: 5,
                first: 8192 - ready.offset as usize,
            };
            let before = written(&scene);
            let held = Held::hold();
            send(&mut scene, upload, &object, 0..4);
            assert_eq!(written(&scene) - before, 1, "{end:?}: a command left ahead");
            assert_eq!(writes_out(&scene), 1, "{end:?}");
            match end {
                End::Cancel => {
                    let stop = scene.frame(PEER, Kind::PutCancel, at, 5, cancel(serial));
                    scene.inject(PEER, &stop);
                    scene.polls(2);
                }
                End::Expiry => {
                    while scene.owner.put_report().failed_timed_out == 0 {
                        scene.polls(1);
                        assert!(scene.turn < 10_000);
                    }
                }
                End::Close => {
                    scene.owner.close(scene.turn * 100);
                    scene.polls(2);
                }
            }
            assert_eq!(writes_out(&scene), 1, "{end:?}: the write is still out");
            assert!(free(&scene) < idle, "{end:?}: the packets stay out");
            scene.turns(3);
            assert_eq!(writes_out(&scene), 0, "{end:?}: the terminal came");
            assert!(
                free(&scene) < idle,
                "{end:?}: the checker still holds the packets behind the terminal"
            );
            drop(held);
            scene.turns(3);
            assert_eq!(free(&scene), idle, "{end:?}: every packet is back");
            assert_eq!(scene.owner.put_report().published, 0, "{end:?}");
            assert!(!scene.visible(5), "{end:?}: nothing is stored");
            assert_eq!(
                written(&scene) - before,
                1,
                "{end:?}: no command behind the end"
            );
        });
    }
}

#[test]
fn a_verdict_of_a_later_turn_is_settled_behind_that_turn_s_reading_of_the_authority() {
    scene_roomy(OWNER, &PRINCIPALS, |mut scene| {
        let time = std::rc::Rc::new(std::cell::Cell::new(0));
        scene
            .owner
            .set_serving_clock(Box::new(crate::storage::volume_fixture::ServingTime(
                std::rc::Rc::clone(&time),
            )));
        scene.owner.lend_ahead(true);
        let object = payload(12_000, 4212);
        let (upload, count) = ready(&mut scene, PEER, request(1, 1), 5, &object);
        let before = written(&scene);
        let failed = scene.owner.put_report().failed_other;
        let held = Held::hold();
        send(&mut scene, upload, &object, 0..count);
        assert_eq!(
            (written(&scene) - before, writes_out(&scene)),
            (1, 1),
            "the header's page leaves with the last piece"
        );
        scene.replies(PEER);
        time.set(u64::MAX);
        drop(held);
        record();
        scene.polls(1);
        assert_eq!(
            recorded(),
            [
                Step::Turn,
                Step::Received,
                Step::Verdicts,
                Step::Hits,
                Step::Progress
            ],
            "the verdicts are taken behind the turn's reading of the authority"
        );
        assert_eq!(
            written(&scene) - before,
            1,
            "the turn reads the authority ahead of the verdicts, so the counts cause no command"
        );
        scene.turns(4);
        let replies = scene.replies(PEER);
        assert_eq!(results(&replies), 0, "{replies:?}");
        assert_eq!(scene.owner.put_report().published, 0);
        assert_eq!(scene.owner.put_report().failed_other, failed + 1);
        assert!(!scene.visible(5));
    });
}

#[test]
fn a_session_that_ended_between_a_claim_and_its_verdict_publishes_nothing() {
    for ends in [false, true] {
        scene_roomy(OWNER, &PRINCIPALS, |mut scene| {
            scene.owner.lend_ahead(true);
            let object = payload(12_000, 4214);
            let (upload, count) = ready(&mut scene, PEER, request(1, 1), 5, &object);
            let held = Held::hold();
            send(&mut scene, upload, &object, 0..count);
            if ends {
                scene.reopen(PEER);
            }
            drop(held);
            scene.turns(8);
            let published = scene.owner.put_report().published;
            assert_eq!(published, u64::from(!ends), "ends {ends}");
            assert_eq!(scene.visible(5), !ends, "ends {ends}");
        });
    }
}

#[test]
fn an_altered_header_tag_a_replay_and_a_repeat_of_an_owed_place_cause_no_command() {
    scene_roomy(OWNER, &PRINCIPALS, |mut scene| {
        scene.owner.lend_ahead(true);
        let object = payload(45_000, 4213);
        let (upload, _) = ready(&mut scene, PEER, request(1, 1), 5, &object);
        let before = written(&scene);
        let _held = Held::hold();
        let frames: Vec<_> = (0..4)
            .map(|index| {
                let (header, body) = piece(&mut scene, upload, &object, index);
                scene.sealed(PEER, &header, &body, |_| {})
            })
            .collect();
        let mut altered = frames[3].clone();
        altered[200] ^= 1;
        for frame in frames[..3].iter().chain([&altered]) {
            scene.nets[PEER].borrow_mut().inject(1, frame);
            scene.polls(2);
        }
        let dropped = scene.owner.report().dropped;
        assert_eq!(
            (written(&scene) - before, free(&scene)),
            (0, scene.owner.receive_pool().report().count - 3),
            "three pieces are lent and the frame with the altered header tag claims no place"
        );
        scene.nets[PEER].borrow_mut().inject(1, &frames[1]);
        let (header, body) = piece(&mut scene, upload, &object, 2);
        scene.inject_edited(PEER, &header, &body, |_| {});
        scene.polls(2);
        assert_eq!(
            scene.owner.report().dropped - dropped,
            2,
            "the replay and the repeat"
        );
        assert_eq!(written(&scene) - before, 0, "neither causes a command");
        scene.nets[PEER].borrow_mut().inject(1, &frames[3]);
        scene.polls(2);
        assert_eq!(
            written(&scene) - before,
            1,
            "the fourth piece under its true header tag fills the segment"
        );
    });
}

#[test]
fn the_fragments_of_one_burst_behind_the_first_are_lent_in_one_offer() {
    scene_roomy(OWNER, &PRINCIPALS, |mut scene| {
        scene.owner.lend_ahead(true);
        let object = payload(45_000, 4214);
        let (upload, _) = ready(&mut scene, PEER, request(1, 1), 5, &object);
        OFFERED_PIECES.set(0);
        for index in 0..4 {
            let (header, body) = piece(&mut scene, upload, &object, index);
            scene.inject_edited(PEER, &header, &body, |_| {});
        }
        scene.turns(2);
        assert_eq!(
            OFFERED_PIECES.get(),
            3,
            "the first fragment is lent alone and the three behind it in one offer"
        );
        assert_eq!(acks(&scene.replies(PEER)).last(), Some(&4));
    });
}

fn forged(frame: &[u8]) -> Vec<u8> {
    let mut copy = frame.to_vec();
    let last = copy.len() - 1;
    copy[last] ^= 1;
    copy
}

#[test]
fn a_copy_with_a_changed_body_ahead_of_the_genuine_frame_leaves_the_upload_to_end_well() {
    scene_roomy(OWNER, &PRINCIPALS, |mut scene| {
        scene.owner.lend_ahead(true);
        let object = payload(45_000, 4215);
        let (upload, count) = ready(&mut scene, PEER, request(1, 1), 5, &object);
        let frames: Vec<_> = (0..count)
            .map(|index| {
                let (header, body) = piece(&mut scene, upload, &object, index);
                scene.sealed(PEER, &header, &body, |_| {})
            })
            .collect();
        let inject = |scene: &mut Scene<'_, '_>, frame: &[u8]| {
            scene.nets[PEER].borrow_mut().inject(1, frame);
        };
        inject(&mut scene, &frames[0]);
        scene.turns(2);
        // The copy of fragment 2 arrives a turn ahead of its frame, and the copy of fragment 3 in its frame's batch.
        inject(&mut scene, &forged(&frames[2]));
        scene.turns(2);
        inject(&mut scene, &frames[2]);
        inject(&mut scene, &forged(&frames[3]));
        inject(&mut scene, &frames[3]);
        scene.turns(2);
        for frame in frames[1..2].iter().chain(&frames[4..]) {
            inject(&mut scene, frame);
            scene.turns(2);
        }
        scene.turns(8);
        let replies = scene.replies(PEER);
        assert_eq!(results(&replies), 1, "{replies:?}");
        assert!(
            replies.iter().all(|reply| reply.kind != Kind::PutError),
            "{replies:?}"
        );
        assert_eq!(
            acks(&replies).last(),
            Some(&count),
            "each frame was sent once and the receipt base covers the upload"
        );
        assert_eq!(scene.owner.put_report().published, 1);
        assert_eq!(scene.fetch(5), object);
    });
}

fn errors(replies: &[Header]) -> Vec<u16> {
    let errors = replies.iter().filter(|reply| reply.kind == Kind::PutError);
    errors.map(|reply| reply.status).collect()
}

fn unauthenticated(scene: &Scene<'_, '_>) -> u64 {
    scene.owner.report().dropped_by[DropReason::Unauthenticated as usize]
}

#[test]
fn a_changed_body_under_a_true_header_ends_the_upload_whose_fill_took_it() {
    scene_roomy(OWNER, &PRINCIPALS, |mut scene| {
        scene.owner.lend_ahead(true);
        let object = payload(45_000, 4216);
        let (upload, _) = ready(&mut scene, PEER, request(1, 1), 5, &object);
        let (header, body) = piece(&mut scene, upload, &object, 0);
        scene.inject_edited(PEER, &header, &body, |_| {});
        scene.turns(2);
        assert_eq!(acks(&scene.replies(PEER)), [1], "premise: fragment 0");
        let (before, refused) = (written(&scene), unauthenticated(&scene));
        let (header, body) = piece(&mut scene, upload, &object, 1);
        let changed = forged(&scene.sealed(PEER, &header, &body, |_| {}));
        scene.nets[PEER].borrow_mut().inject(1, &changed);
        scene.turns(20);
        let replies = scene.replies(PEER);
        assert_eq!(
            errors(&replies),
            [Status::IntegrityError as u16],
            "{replies:?}"
        );
        assert_eq!(replies.len(), 1, "no ACK and no RESULT: {replies:?}");
        assert_eq!(unauthenticated(&scene) - refused, 1);
        assert_eq!(written(&scene), before, "no command for the changed body");
        assert_eq!(scene.live(), 0, "the upload ended");
        assert!(!scene.visible(5), "nothing is published");
        let (again, count) = ready(&mut scene, PEER, request(0, 1), 5, &object);
        send(&mut scene, again, &object, 0..count);
        scene.turns(20);
        assert_eq!(scene.owner.put_report().published, 1);
        assert_eq!(scene.fetch(5), object);
    });
}

#[test]
fn a_changed_frame_in_a_batch_of_three_or_four_ends_the_upload_whose_fill_took_it() {
    for frames in [3_u32, 4] {
        scene_roomy(OWNER, &PRINCIPALS, |mut scene| {
            scene.owner.lend_ahead(true);
            let object = payload(45_000, 4218);
            let (upload, _) = ready(&mut scene, PEER, request(1, 1), 5, &object);
            let (dropped, refused) = (scene.owner.report().dropped, unauthenticated(&scene));
            for index in 0..frames {
                let (header, body) = piece(&mut scene, upload, &object, index);
                let frame = scene.sealed(PEER, &header, &body, |_| {});
                let frame = if index == 1 { forged(&frame) } else { frame };
                scene.nets[PEER].borrow_mut().inject(1, &frame);
            }
            scene.turns(14);
            assert_eq!(
                scene.owner.report().dropped - dropped,
                u64::from(frames - 1),
                "a batch of {frames}: the changed frame and each fragment behind it, which finds its upload ended"
            );
            assert_eq!(unauthenticated(&scene) - refused, 1, "a batch of {frames}");
            let replies = scene.replies(PEER);
            assert_eq!(
                errors(&replies),
                [Status::IntegrityError as u16],
                "a batch of {frames}: {replies:?}"
            );
            assert_eq!(results(&replies), 0, "a batch of {frames}");
            assert_eq!(scene.live(), 0, "a batch of {frames}");
            assert!(!scene.visible(5), "a batch of {frames}");
        });
    }
}

fn authorities(scene: &mut Scene<'_, '_>) -> usize {
    let (peer, other) = (scene.replies(PEER), scene.replies(OTHER));
    let authorities = peer.iter().chain(&other);
    authorities
        .filter(|reply| reply.kind == Kind::PutAuthority)
        .count()
}

#[test]
fn a_turn_that_publishes_sends_the_result_ahead_of_the_begin_its_batch_holds() {
    scene_roomy(OWNER, &PRINCIPALS, |mut scene| {
        let object = payload(45_000, 4221);
        let (upload, count) = ready(&mut scene, PEER, request(1, 1), 5, &object);
        upload_held(&mut scene, upload, &object, count);
        assert!(
            writes_out(&scene) > 0,
            "the fill's writes stay at the device"
        );
        scene.replies(PEER);
        let begin = scene.frame(OTHER, Kind::PutBegin, request(1, 1), 6, |_| {});
        scene.inject(OTHER, &begin);
        let sent = scene.owner.report().sent;
        record();
        scene.turns(1);
        let steps = recorded();
        assert_eq!(
            steps,
            [
                Step::Turn,
                Step::Published,
                Step::Received,
                Step::Answered,
                Step::Hits,
                Step::Progress
            ],
            "the reply round stands between the batch's receive and its handling"
        );
        assert_eq!(
            scene.owner.report().sent - sent,
            2,
            "the result ahead of the batch and the BEGIN's answer in the turn's last round"
        );
        assert_eq!(results(&scene.replies(PEER)), 1);
        assert_eq!(authorities(&mut scene), 1);
    });
}

#[test]
fn a_turn_whose_batch_holds_a_get_sends_the_result_in_its_last_round() {
    scene_roomy(OWNER, &PRINCIPALS, |mut scene| {
        let object = payload(45_000, 4222);
        let (upload, count) = ready(&mut scene, PEER, request(1, 1), 5, &object);
        upload_held(&mut scene, upload, &object, count);
        assert!(
            writes_out(&scene) > 0,
            "the fill's writes stay at the device"
        );
        scene.replies(PEER);
        let get = scene.get(OTHER, request(0, 1), 9);
        scene.inject(OTHER, &get);
        record();
        scene.turns(1);
        let steps = recorded();
        let ahead = steps.iter().position(|step| *step == Step::Hits);
        assert_eq!(
            steps[..ahead.expect("the turn's storage step")],
            [Step::Turn, Step::Published, Step::Received],
            "a hit's read has the parts ahead of it that it has without the reply round"
        );
        assert_eq!(scene.owner.put_report().published, 1);
        assert_eq!(results(&scene.replies(PEER)), 1);
    });
}
