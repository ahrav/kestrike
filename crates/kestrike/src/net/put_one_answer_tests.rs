use std::cell::RefCell;
use std::rc::Rc;

use crate::native::hosted::{UPLOAD_ATTEMPTS, UPLOAD_RETRY_US};
use crate::sim::round::Actor;
use crate::storage::owner_fixture::{Shape, sequence_storage_for_puts, set_clock};
use crate::storage::{CacheVersion, Crc32c};

use super::adapters::drive;
use super::frame::{Header, Kind, PUT_AHEAD, Status, parse};
use super::geometry::FRAGMENT_LEN;
use super::owner::{DropReason, OwnerConfig};
use super::owner_tests::{OWNER, PRINCIPALS, client_config, key, payload};
use super::put::PutConfig;
use super::put_ahead_tests::{NAME, PEER, acting, kinds, set};
use super::put_tests::{
    Drawn, SOURCES, Scene, error, prepare, request, scene_roomy_capped, scene_with,
    scene_with_client,
};
use super::put_turn_tests::Held;
use super::serve::ServeConfig;
use super::session::Caps;
use super::upload::{UploadConfig, UploadOutcome};

fn alone(body: impl FnOnce(Scene<'_, '_>)) {
    scene_with(acting(OWNER.put.run_wait_us), &PRINCIPALS, body);
}

fn answers(scene: &mut Scene<'_, '_>, polls: u64) -> Vec<(u64, Vec<Kind>)> {
    (0..polls)
        .filter_map(|poll| {
            scene.polls(1);
            let sent = kinds(&scene.replies(PEER));
            (!sent.is_empty()).then_some((poll, sent))
        })
        .collect()
}

fn send_set(scene: &mut Scene<'_, '_>, object: &[u8], whole: bool) {
    let (begin, lengths, data, body) = set(scene, request(1, 1), object);
    scene.inject(PEER, &begin);
    scene.inject(PEER, &lengths);
    if whole {
        scene.inject_edited(PEER, &data, &body, |_| {});
    }
}

#[test]
fn a_begin_alone_draws_the_authority_in_its_turn() {
    alone(|mut scene| {
        let begin = scene.frame(PEER, Kind::PutBegin, request(1, 1), NAME, |_| {});
        scene.inject(PEER, &begin);
        assert_eq!(answers(&mut scene, 20), [(0, vec![Kind::PutAuthority])]);
    });
}

#[test]
fn a_fragment_one_turn_behind_its_prepare_draws_the_result_alone() {
    alone(|mut scene| {
        let object = payload(1000, 81);
        send_set(&mut scene, &object, false);
        assert_eq!(answers(&mut scene, 1), []);
        let (_, _, data, body) = set(&mut scene, request(1, 1), &object);
        scene.inject_edited(PEER, &data, &body, |_| {});
        scene.turns(12);
        assert_eq!(kinds(&scene.replies(PEER)), [Kind::PutResult]);
        assert_eq!(scene.fetch(NAME), object);
    });
}

#[test]
fn a_prepare_that_names_the_serial_draws_ready_in_its_turn() {
    alone(|mut scene| {
        let begin = scene.frame(PEER, Kind::PutBegin, request(1, 1), NAME, |_| {});
        scene.inject(PEER, &begin);
        scene.polls(1);
        let serial = scene.replies(PEER)[0].allocation;
        let named = scene.frame(PEER, Kind::PutPrepare, request(1, 1), NAME, |header| {
            prepare(serial, 1000, 60_000)(header);
            header.grant = 1;
        });
        scene.inject(PEER, &named);
        scene.polls(1);
        let replies = scene.replies(PEER);
        assert_eq!(kinds(&replies), [Kind::PutReady], "{replies:?}");
        assert_eq!(
            (replies[0].flags, replies[0].allocation, replies[0].grant),
            (PUT_AHEAD, serial, 1)
        );
    });
}

struct Lost {
    answers: Vec<(u64, Vec<Kind>)>,
    ended: (u64, UploadOutcome),
    begun: u64,
}

fn fragment_lost(retry_us: u64, attempts: u32) -> Lost {
    let mut client = client_config(0);
    client.upload = UploadConfig { retry_us, attempts };
    let config = acting(OWNER.put.run_wait_us);
    let mut lost = None;
    scene_with_client(config, client, SOURCES, &PRINCIPALS, |mut scene| {
        let object = payload(1000, 89);
        let start = scene.turn;
        let client = &mut scene.clients[0];
        let id = client
            .put(key(NAME), CacheVersion(0), start * 100, 30_000_000)
            .unwrap();
        client.prepare(id, 0, 1000, 60_000).unwrap();
        client.supply(id, 0, &object).unwrap();
        let crc = Crc32c::detect();
        let (mut answers, mut dropped) = (Vec::new(), 0);
        let ended = loop {
            let turn = scene.turn - start;
            assert!(turn < 200, "the upload ends");
            scene.turn_with(&mut [(Actor::Client(0), &mut |clients, nets, now| {
                let _ = clients[0].poll(now);
                nets[0].borrow_mut().retain(1, |bytes| {
                    let data = parse(crc, bytes, false)
                        .is_ok_and(|frame| frame.header().kind == Kind::PutData);
                    let drop = data && dropped == 0;
                    dropped += u32::from(drop);
                    !drop
                });
            })]);
            if let Some(outcome) = scene.clients[0].put_outcome(id) {
                break (turn, outcome);
            }
            let mut sent = Vec::new();
            scene.nets[0].borrow_mut().retain(0, |bytes| {
                let kind = parse(crc, bytes, false).map(|frame| frame.header().kind);
                sent.extend(kind.ok().filter(|kind| kind.is_put()));
                true
            });
            if !sent.is_empty() {
                answers.push((turn, sent));
            }
        };
        assert_eq!(dropped, 1, "the wire loses the fragment's first copy");
        let begun = scene.owner.put_report().begun;
        assert_eq!(scene.visible(NAME), ended.1 == UploadOutcome::Published);
        lost = Some(Lost {
            answers,
            ended,
            begun,
        });
    });
    lost.expect("the scene ran")
}

#[test]
fn a_lost_fragment_draws_ready_at_1500_us_and_the_client_s_retry_publishes_the_one_upload() {
    let told = |ready: u64, again: u64| {
        vec![
            (ready, vec![Kind::PutReady]),
            (again, vec![Kind::PutReady, Kind::PutAck]),
            (again + 1, vec![Kind::PutResult]),
        ]
    };
    for (retry_us, attempts, ready) in [
        (UPLOAD_RETRY_US, UPLOAD_ATTEMPTS, 15),
        (1_700, 0, 15),
        (1_000, 1, 10),
    ] {
        let lost = fragment_lost(retry_us, attempts);
        let again = ready + 1 + retry_us / 100;
        let of = (retry_us, attempts);
        assert_eq!(lost.answers, told(ready, again), "{of:?}");
        assert_eq!(lost.ended, (again + 2, UploadOutcome::Published), "{of:?}");
        assert_eq!(lost.begun, 1, "{of:?}");
    }
}

#[test]
fn a_client_of_no_resend_whose_interval_is_under_the_hold_ends_unknown() {
    let lost = fragment_lost(1_000, 0);
    assert_eq!(lost.answers, []);
    assert_eq!(lost.ended, (10, UploadOutcome::Unknown));
}

#[test]
fn a_silent_store_draws_ready_and_the_ack_1500_us_behind_the_prepare_and_the_upload_lives_to_its_deadline()
 {
    alone(|mut scene| {
        let object = payload(1000, 82);
        let (mut begin, lengths, data, body) = set(&mut scene, request(1, 1), &object);
        begin.remaining_ms = 10;
        scene.inject(PEER, &begin);
        scene.inject(PEER, &lengths);
        scene.inject_edited(PEER, &data, &body, |_| {});
        assert_eq!(
            answers(&mut scene, 110),
            [
                (15, vec![Kind::PutReady, Kind::PutAck]),
                (100, vec![Kind::PutError])
            ]
        );
        assert_eq!(scene.owner.put_report().failed_timed_out, 1);
    });
}

#[test]
fn a_client_that_asks_again_draws_ready_and_the_ack_in_that_turn() {
    for named in [false, true] {
        for asked in [5, 30] {
            alone(|mut scene| {
                let told = (named, asked);
                let object = payload(1000, 83);
                let (begin, lengths, data, body) = set(&mut scene, request(1, 1), &object);
                scene.inject(PEER, &begin);
                scene.polls(1);
                let serial = scene.replies(PEER)[0].allocation;
                scene.inject(PEER, &lengths);
                scene.inject_edited(PEER, &data, &body, |_| {});
                let before = answers(&mut scene, asked);
                assert_eq!(before.len(), usize::from(asked > 15), "{told:?}");
                if named {
                    let again =
                        scene.frame(PEER, Kind::PutPrepare, request(1, 1), NAME, |header| {
                            prepare(serial, 1000, 60_000)(header);
                            header.grant = 1;
                        });
                    scene.inject(PEER, &again);
                } else {
                    send_set(&mut scene, &object, false);
                }
                let again = answers(&mut scene, 40);
                assert_eq!(again, [(0, vec![Kind::PutReady, Kind::PutAck])], "{told:?}");
                scene.turns(4);
                assert_eq!(kinds(&scene.replies(PEER)), [Kind::PutResult], "{told:?}");
                assert_eq!(scene.owner.put_report().begun, 1, "{told:?}");
                assert_eq!(scene.fetch(NAME), object, "{told:?}");
            });
        }
    }
}

#[test]
fn a_fragment_whose_tag_fails_behind_the_hold_draws_ready_in_that_turn() {
    alone(|mut scene| {
        let unauthenticated = DropReason::Unauthenticated as usize;
        let object = payload(1000, 84);
        let (begin, lengths, data, body) = set(&mut scene, request(1, 1), &object);
        let mut changed = scene.sealed(PEER, &data, &body, |_| {});
        let last = changed.len() - 1;
        changed[last] ^= 1;
        let verdicts = Held::hold();
        scene.inject(PEER, &begin);
        scene.inject(PEER, &lengths);
        scene.nets[PEER].borrow_mut().inject(1, &changed);
        assert_eq!(answers(&mut scene, 6), [], "the fragment's check is out");
        assert_eq!(scene.owner.report().dropped_by[unauthenticated], 0);
        drop(verdicts);
        assert_eq!(answers(&mut scene, 20), [(0, vec![Kind::PutReady])]);
        assert_eq!(scene.owner.report().dropped_by[unauthenticated], 1);
        let (_, _, data, body) = set(&mut scene, request(1, 1), &object);
        scene.inject_edited(PEER, &data, &body, |_| {});
        scene.turns(6);
        assert_eq!(
            kinds(&scene.replies(PEER)),
            [Kind::PutAck, Kind::PutResult],
            "the refusal ended the hold"
        );
        assert_eq!(scene.owner.put_report().begun, 1);
        assert_eq!(scene.fetch(NAME), object);
    });
}

#[test]
fn a_prepare_refused_in_its_begin_s_turn_draws_the_error_alone() {
    alone(|mut scene| {
        let object = payload(1000, 85);
        let (begin, mut lengths, _, _) = set(&mut scene, request(1, 1), &object);
        lengths.remaining_ms = 400;
        set_clock(scene.storage, &[Some(2_200_000_000)]);
        scene.inject(PEER, &begin);
        scene.inject(PEER, &lengths);
        scene.polls(1);
        let replies = scene.replies(PEER);
        assert_eq!(kinds(&replies), [Kind::PutError], "{replies:?}");
        assert_eq!(error(&replies[0]), Some(Status::Expired));
        assert_eq!(scene.live(), 0);
    });
}

#[test]
fn a_lost_result_is_answered_again_at_the_client_s_retry_and_one_upload_begins() {
    alone(|mut scene| {
        let object = payload(1000, 86);
        let (sent, start) = (scene.owner.report().sent, scene.turn);
        let client = &mut scene.clients[0];
        let id = client
            .put(key(NAME), CacheVersion(0), start * 100, 30_000_000)
            .unwrap();
        client.prepare(id, 0, 1000, 60_000).unwrap();
        client.supply(id, 0, &object).unwrap();
        let mut lost = Vec::new();
        while lost.is_empty() {
            assert!(scene.turn - start < 15, "the RESULT leaves inside the hold");
            drive(&mut scene, 1);
            lost = scene.sent_of(0, Kind::PutResult);
        }
        assert_eq!(
            (lost.len() as u64, scene.owner.report().sent - sent),
            (1, 1)
        );
        while scene.clients[0].put_outcome(id).is_none() {
            assert!(scene.turn - start < 60, "the upload ends");
            drive(&mut scene, 1);
        }
        assert_eq!(
            scene.clients[0].put_outcome(id),
            Some(UploadOutcome::Published)
        );
        assert!(scene.turn - start >= 30, "the client's retry asked again");
        let put = scene.owner.put_report();
        assert_eq!((put.begun, put.published), (1, 1));
        drive(&mut scene, 2);
        assert!(scene.clients[0].retire(id));
        assert_eq!(scene.fetch(NAME), object);
    });
}

const UPLOADS: u16 = 11;

fn wide(ahead: u32) -> OwnerConfig {
    OwnerConfig {
        caps: Caps {
            slots: u32::from(UPLOADS) + 1,
            ..OWNER.caps
        },
        serve: ServeConfig {
            slots: 24,
            replies: 32,
            ..OWNER.serve
        },
        batch: 40,
        request_slots: 24,
        peer_requests: 12,
        put: PutConfig {
            puts: 22,
            peer_puts: u32::from(UPLOADS),
            run_waiters: 22,
            copy_bytes: 41 * FRAGMENT_LEN as usize,
            ahead,
            ..OWNER.put
        },
        ..OWNER
    }
}

fn scene_wide(ahead: u32, body: impl FnOnce(Scene<'_, '_>)) {
    let shape = Shape {
        units: 512,
        slots: 32,
    };
    let storage = sequence_storage_for_puts(3 * FRAGMENT_LEN as usize, shape, (24, 22, 22));
    let draws = Rc::new(RefCell::new(crate::sim::choice::Chooser::record(1, &[])));
    let drawn = Drawn {
        nonces: [1, 2, 3].map(|actor| [16 + actor; 16]),
        draws: &draws,
        links: [5, 6],
    };
    scene_roomy_capped(storage, wide(ahead), Some(drawn), &PRINCIPALS, body);
}

fn name(slot: u16) -> u8 {
    20 + slot as u8
}

fn told_of(slot: u16, replies: &[Header]) -> Vec<Kind> {
    let named = replies
        .iter()
        .filter(|reply| reply.request == request(slot, 1));
    named.map(|reply| reply.kind).collect()
}

#[test]
fn each_upload_of_a_session_of_one_or_eleven_draws_its_result_alone() {
    for uploads in [1, UPLOADS] {
        scene_wide(1, |mut scene| {
            let object = payload(1000, 87);
            let before = scene.owner.report();
            for slot in 0..uploads {
                let at = request(slot, 1);
                let begin = scene.frame(0, Kind::PutBegin, at, name(slot), |_| {});
                let lengths = scene.frame(0, Kind::PutPrepare, at, name(slot), |header| {
                    prepare(0, 1000, 60_000)(header);
                    header.flags = PUT_AHEAD;
                    header.grant = 1;
                });
                let (data, body) = scene.fragment_from(0, at, 0, name(slot), &object, 0);
                let data = Header {
                    flags: PUT_AHEAD,
                    ..data
                };
                scene.inject(0, &begin);
                scene.inject(0, &lengths);
                scene.inject_edited(0, &data, &body, |_| {});
                if slot % 5 == 4 {
                    scene.turns(1);
                    let queued = scene.owner.serve_report().reply_high_water;
                    assert!(
                        slot != 4 || queued == 1,
                        "each grant takes its AUTHORITY off the ring: {queued}"
                    );
                    assert_eq!(scene.live(), 5, "the batch's uploads are in flight");
                }
            }
            scene.turns(6);
            let after = scene.owner.report();
            let replies = scene.replies(0);
            let told: Vec<_> = (0..uploads).map(|slot| told_of(slot, &replies)).collect();
            assert_eq!(told, vec![vec![Kind::PutResult]; usize::from(uploads)]);
            assert_eq!(
                (after.received - before.received, after.sent - before.sent),
                (3 * u64::from(uploads), u64::from(uploads))
            );
            assert!((0..uploads).all(|slot| scene.visible(name(slot))));
        });
    }
}

fn taken(scene: &mut Scene<'_, '_>, sent: &mut Vec<Vec<u8>>) -> Vec<Header> {
    let from = sent.len();
    scene.nets[0].borrow_mut().retain(0, |bytes| {
        sent.push(bytes.to_vec());
        false
    });
    let crc = Crc32c::detect();
    (sent[from..].iter())
        .map(|bytes| parse(crc, bytes, false).expect("an owner's frame").header())
        .collect()
}

fn unflagged(ahead: u32, uploads: u16) -> Vec<Vec<u8>> {
    let mut sent = Vec::new();
    scene_wide(ahead, |mut scene| {
        let object = payload(1000, 88);
        taken(&mut scene, &mut sent);
        sent.clear();
        for slot in 0..uploads {
            let begin = scene.frame(0, Kind::PutBegin, request(slot, 1), name(slot), |_| {});
            scene.inject(0, &begin);
        }
        let held = scene.frame(0, Kind::PutBegin, request(UPLOADS, 1), name(0), |_| {});
        scene.inject(0, &held);
        scene.polls(1);
        let begun = taken(&mut scene, &mut sent);
        assert_eq!(told_of(UPLOADS, &begun), [Kind::PutError]);
        let mut replies = begun.clone();
        for again in [false, true] {
            for slot in 0..uploads {
                let serial = begun[usize::from(slot)].allocation;
                let lengths = scene.frame(
                    0,
                    Kind::PutPrepare,
                    request(slot, 1),
                    name(slot),
                    prepare(serial, 1000, 60_000),
                );
                scene.inject(0, &lengths);
            }
            scene.polls(1);
            let ready = taken(&mut scene, &mut sent);
            replies.extend(&ready);
            if again {
                break;
            }
            for slot in 0..uploads {
                let serial = begun[usize::from(slot)].allocation;
                let at = request(slot, 1);
                let (data, body) = scene.fragment_from(0, at, serial, name(slot), &object, 0);
                let data = Header {
                    offset: ready[usize::from(slot)].offset << 48,
                    ..data
                };
                scene.inject_edited(0, &data, &body, |_| {});
            }
            scene.polls(1);
            replies.extend(taken(&mut scene, &mut sent));
        }
        scene.turns(20);
        replies.extend(taken(&mut scene, &mut sent));
        for slot in 0..uploads {
            assert_eq!(
                told_of(slot, &replies),
                [
                    Kind::PutAuthority,
                    Kind::PutReady,
                    Kind::PutAck,
                    Kind::PutAck,
                    Kind::PutResult
                ],
                "ahead {ahead}, slot {slot}"
            );
        }
    });
    sent
}

#[test]
fn a_client_that_sends_nothing_ahead_draws_the_same_datagrams_byte_for_byte() {
    for uploads in [1, UPLOADS] {
        let (acting, today) = (unflagged(1, uploads), unflagged(0, uploads));
        assert_eq!(acting.len(), 5 * usize::from(uploads) + 1);
        assert_eq!(acting, today, "{uploads} uploads");
    }
}
