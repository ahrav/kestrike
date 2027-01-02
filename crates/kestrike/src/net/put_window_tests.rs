//! An owner whose `PutConfig::ahead_large` is 2 or more takes the first fragments of a larger body behind its PREPARE, ahead of PUT READY.

use std::collections::HashSet;
use std::ops::Range;

use crate::sim::round::Actor;
use crate::storage::{CacheVersion, Crc32c, EXTENT_PAYLOAD, RecordConfig};

use super::fetch::Outcome;
use super::frame::{Header, Kind, PUT_AHEAD, Status, parse};
use super::geometry::{FRAGMENT_LEN, FragmentGeometry};
use super::owner::{DropReason, OwnerConfig, Step, TURN_STEPS};
use super::owner_tests::{OWNER, PRINCIPALS, client_config, key, payload};
use super::parked::FollowConfig;
use super::put::{OFFERED_PIECES, OFFERS, Offers, PutConfig, offered_pieces};
use super::put_ahead_tests::{kinds, set_of};
use super::put_tests::{
    Scene, error, fenced_coverage, lending_storage, prepare, request, scene_roomy_over,
    scene_roomy_sourced, scene_with, scene_with_client, versions,
};
use super::put_turn_tests::{THREE, Upload, piece, ready};
use super::serve::ServeConfig;
use super::session::Caps;
use super::upload::UploadOutcome;

const PEER: usize = 1;
const NAME: u8 = 5;
const DECLINED: usize = DropReason::Declined as usize;
pub(super) const LENT: u16 = 4 << 13 | 112;
const BODY: usize = 20_000;
const FIRST: usize = 8_068;

fn windowed(ahead_large: u32) -> OwnerConfig {
    OwnerConfig {
        put: PutConfig {
            ahead: 1,
            ahead_large,
            ..THREE.put
        },
        ..THREE
    }
}

fn lending(config: OwnerConfig, body: impl FnOnce(Scene<'_, '_>)) {
    scene_roomy_over(lending_storage(6, 4, 6), config, &PRINCIPALS, body);
}

fn laid(lends: bool, body: impl FnOnce(Scene<'_, '_>)) {
    let copying = OwnerConfig {
        put: PutConfig {
            ahead: 1,
            ahead_large: 3,
            ..OWNER.put
        },
        ..OWNER
    };
    if lends {
        lending(windowed(3), body);
    } else {
        scene_with(copying, &PRINCIPALS, body);
    }
}

#[derive(Clone)]
struct Window {
    begin: Header,
    lengths: Header,
    data: Vec<(Header, Vec<u8>)>,
}

fn window(
    scene: &mut Scene<'_, '_>,
    (peer, at, name): (usize, u64, u8),
    object: &[u8],
    (first, ahead): (usize, u32),
) -> Window {
    let begin = scene.frame(peer, Kind::PutBegin, at, name, |_| {});
    let count = 1 + (object.len() - first).div_ceil(8_192) as u32;
    let lengths = scene.frame(peer, Kind::PutPrepare, at, name, |header| {
        prepare(0, object.len() as u32, 60_000)(header);
        (header.flags, header.grant) = (PUT_AHEAD, ahead);
        (header.count, header.offset) = (count, 8_192 - first as u64);
    });
    let upload = Upload {
        peer,
        at,
        serial: 0,
        name,
        first,
    };
    let data = (0..count).map(|index| {
        let (data, body) = piece(scene, upload, object, index);
        let data = Header {
            flags: PUT_AHEAD,
            ..data
        };
        (data, body)
    });
    Window {
        begin,
        lengths,
        data: data.collect(),
    }
}

fn send(scene: &mut Scene<'_, '_>, peer: usize, window: &Window, indexes: Range<usize>) {
    for (data, body) in &window.data[indexes] {
        scene.inject_edited(peer, data, body, |_| {});
    }
}

fn send_whole(scene: &mut Scene<'_, '_>, window: &Window) {
    scene.inject(PEER, &window.begin);
    scene.inject(PEER, &window.lengths);
    send(scene, PEER, window, 0..window.data.len());
}

fn named(scene: &mut Scene<'_, '_>, serial: u64, object: &[u8], first: usize) {
    let upload = Upload {
        peer: PEER,
        at: request(1, 1),
        serial,
        name: NAME,
        first,
    };
    let count = 1 + (object.len() - first).div_ceil(8_192) as u32;
    for index in 0..count {
        let (data, body) = piece(scene, upload, object, index);
        scene.inject_edited(PEER, &data, &body, |_| {});
    }
}

/// The counts of fragments held ahead, dropped ahead and given back.
fn counts(scene: &Scene<'_, '_>) -> (u64, u64, u64) {
    let put = scene.owner.put_report();
    (put.ahead_held, put.ahead_dropped, put.ahead_returned)
}

fn data(scene: &Scene<'_, '_>) -> u32 {
    scene.owner.receive_pool().report().data
}

fn steps(scene: &mut Scene<'_, '_>) -> Vec<Step> {
    TURN_STEPS.with(|steps| *steps.borrow_mut() = Some(Vec::new()));
    scene.polls(1);
    TURN_STEPS.with(|steps| steps.borrow_mut().take().unwrap_or_default())
}

#[test]
fn the_cut_that_both_ends_work_out_is_the_record_s_own_for_every_body_of_one_extent() {
    for (total, first) in [
        (8_193, 8_072),
        (16_384, 8_072),
        (16_385, FIRST as u32),
        (BODY as u64, FIRST as u32),
        (253_888, 7_956),
        (253_953, 8_192),
    ] {
        let cut = FragmentGeometry::ahead_first(LENT, total);
        assert_eq!(cut, Some(first), "{total} bytes");
        assert_eq!(FragmentGeometry::ahead_first(0, total), Some(8_192));
    }
    assert_eq!(FragmentGeometry::ahead_first(8_191, 1), Some(1));
    assert_eq!(FragmentGeometry::ahead_first(1 << 13 | 8_191, 1), None);
    let record = RecordConfig {
        chunk_len: FRAGMENT_LEN,
    };
    let record = record.validate().expect("a chunk of two units");
    for total in 1..=EXTENT_PAYLOAD {
        let chunk = record.layout(0, total as u32).chunk(0).expect("a payload");
        let first = FragmentGeometry::ahead_first(LENT, total).expect("a cut");
        assert_eq!(
            chunk.end - chunk.start,
            u64::from(first).min(total),
            "{total} bytes"
        );
    }
}

#[test]
fn a_window_that_comes_with_its_begin_and_its_prepare_publishes_with_no_second_copy() {
    for (lends, first, lent) in [(true, FIRST, 2), (false, 8_192, 0)] {
        laid(lends, |mut scene| {
            let object = payload(BODY, 81);
            let at = (PEER, request(1, 1), NAME);
            let sent = window(&mut scene, at, &object, (first, 3));
            send_whole(&mut scene, &sent);
            OFFERED_PIECES.set(Some(Vec::new()));
            scene.polls(2);
            let replies = scene.replies(PEER);
            assert_eq!(
                kinds(&replies),
                [Kind::PutReady, Kind::PutAck, Kind::PutAck],
                "cut {first}: {replies:?}"
            );
            let ready = replies[0];
            assert_eq!(
                (ready.flags, ready.grant, ready.count, ready.offset),
                (PUT_AHEAD, 3, 3, 8_192 - first as u64)
            );
            assert_eq!((replies[1].index, replies[2].index), (2, 3));
            scene.turns(12);
            assert_eq!(kinds(&scene.replies(PEER)), [Kind::PutResult]);
            assert_eq!(offered_pieces(), lent, "the pieces behind the first");
            assert_eq!(counts(&scene), (0, 0, 0));
            assert_eq!(scene.fetch(NAME), object);
        });
    }
}

fn waiting(scene: &mut Scene<'_, '_>, object: &[u8]) -> (Window, u64, u32) {
    let room = scene.owner.volume_write_room() as u32;
    scene.owner.bound_open_writes(0);
    let sent = window(scene, (PEER, request(1, 1), NAME), object, (FIRST, 3));
    scene.inject(PEER, &sent.begin);
    scene.inject(PEER, &sent.lengths);
    scene.polls(4);
    let replies = scene.replies(PEER);
    assert_eq!(
        kinds(&replies),
        [Kind::PutAuthority],
        "premise: the PREPARE waits for a write command: {replies:?}"
    );
    (sent, replies[0].allocation, room)
}

fn taken_behind_its_prepare(named: bool) -> Vec<(u32, u32)> {
    const FIRST: usize = 8_072;
    let config = OwnerConfig {
        batch: 16,
        put: PutConfig {
            copy_bytes: 17 * FRAGMENT_LEN as usize,
            ..windowed(2).put
        },
        ..windowed(2)
    };
    let mut order = Vec::new();
    lending(config, |mut scene| {
        let (long, object) = (payload(45_000, 91), payload(12_000, 92));
        let (upload, count) = ready(&mut scene, PEER, request(0, 1), NAME + 1, &long);
        let at = request(1, 1);
        let serial = scene.begin(PEER, at, NAME);
        let sent = window(&mut scene, (PEER, at, NAME), &object, (FIRST, 2));
        assert_eq!(sent.data.len(), 2, "premise");
        let under = |header: &Header| match named {
            true => Header {
                flags: 0,
                allocation: serial,
                ..*header
            },
            false => *header,
        };
        let long_fragment = |scene: &mut Scene<'_, '_>, index| {
            let (header, body) = piece(scene, upload, &long, index);
            scene.inject_edited(PEER, &header, &body, |_| {});
        };
        let dropped = scene.owner.report().dropped;
        scene.owner.track_put_validation();
        long_fragment(&mut scene, 0);
        long_fragment(&mut scene, 1);
        scene.inject(PEER, &under(&sent.lengths));
        long_fragment(&mut scene, 2);
        for (data, body) in &sent.data {
            scene.inject_edited(PEER, &under(data), body, |_| {});
        }
        scene.polls(4);
        assert_eq!(scene.owner.report().dropped, dropped, "named {named}");
        let replies = scene.replies(PEER);
        let ready = replies
            .iter()
            .find(|it| it.request == at && it.kind == Kind::PutReady);
        let ready = ready.expect("the upload's READY");
        assert_eq!((ready.flags, ready.grant), (PUT_AHEAD, 2), "named {named}");
        let (validated, overflow) = scene.owner.put_validated();
        assert!(!overflow);
        let own = validated.iter().filter(|it| it.serial == serial);
        order = own.map(|it| (it.index, it.base)).collect();
        for index in 3..count {
            long_fragment(&mut scene, index);
            scene.turns(2);
        }
        scene.turns(12);
        assert_eq!(scene.owner.report().dropped, dropped, "named {named}");
        assert_eq!(counts(&scene), (0, 0, 0), "named {named}");
        assert_eq!(scene.owner.put_report().published, 2, "named {named}");
        assert_eq!(scene.fetch(NAME), object);
        scene.reopen(PEER);
        assert_eq!(scene.fetch(NAME + 1), long);
    });
    order
}

#[test]
fn two_fragments_that_name_their_serial_stay_behind_their_prepare_in_the_order_of_two_flagged_ones()
{
    let [flagged, named] = [false, true].map(taken_behind_its_prepare);
    let mut indexes: Vec<u32> = flagged.iter().map(|(index, _)| *index).collect();
    indexes.sort_unstable();
    assert_eq!(indexes, [0, 1], "premise: each fragment is taken once");
    assert_eq!(named, flagged);
}

#[test]
fn a_window_waits_for_its_grant_and_counts_and_is_written_at_it() {
    lending(windowed(3), |mut scene| {
        let object = payload(BODY, 82);
        let (sent, serial, room) = waiting(&mut scene, &object);
        let writes = scene.owner.volume_report().writes_submitted;
        send(&mut scene, PEER, &sent, 0..3);
        send(&mut scene, PEER, &sent, 1..2);
        scene.polls(6);
        assert_eq!(
            counts(&scene),
            (3, 1, 0),
            "a second copy finds its place taken"
        );
        assert_eq!(data(&scene), 3);
        assert_eq!(scene.replies(PEER), [], "no fragment is acknowledged");
        assert_eq!(scene.owner.volume_report().writes_submitted, writes);
        assert_eq!(scene.owner.put_report().published, 0);
        scene.owner.bound_open_writes(room);
        let steps = steps(&mut scene);
        let at = |step| steps.iter().position(|taken| *taken == step);
        assert!(
            at(Step::Handed) > at(Step::Progress) && at(Step::Offered) > at(Step::Progress),
            "the grant's turn offers the window and hands its checks over: {steps:?}"
        );
        scene.polls(1);
        let replies = scene.replies(PEER);
        assert_eq!(
            kinds(&replies),
            [Kind::PutReady, Kind::PutAck],
            "{replies:?}"
        );
        assert_eq!(
            (replies[0].allocation, replies[0].flags, replies[1].index),
            (serial, PUT_AHEAD, 3)
        );
        scene.turns(12);
        assert_eq!(kinds(&scene.replies(PEER)), [Kind::PutResult]);
        assert_eq!(counts(&scene), (3, 1, 0));
        assert_eq!(data(&scene), 0);
        assert_eq!(scene.fetch(NAME), object);
    });
}

fn strangers(
    scene: &mut Scene<'_, '_>,
    sent: &Window,
    object: &[u8],
) -> Vec<(&'static str, usize, Header, Vec<u8>)> {
    let (at, mut list) = (request(1, 1), Vec::new());
    let mut from = |scene: &mut Scene<'_, '_>, what, place: (usize, u64, u8), len: usize, first| {
        let other = window(scene, place, &object[..len], (first, 3));
        let (data, body) = other.data[1].clone();
        list.push((what, place.0, data, body));
    };
    from(scene, "another client", (0, at, NAME), BODY, FIRST);
    from(
        scene,
        "another slot",
        (PEER, request(0, 1), NAME),
        BODY,
        FIRST,
    );
    from(
        scene,
        "another generation",
        (PEER, request(1, 2), NAME),
        BODY,
        FIRST,
    );
    from(scene, "another key", (PEER, at, NAME + 1), BODY, FIRST);
    from(scene, "another length", (PEER, at, NAME), BODY - 1, FIRST);
    from(scene, "the whole cut", (PEER, at, NAME), BODY, 8_192);
    from(
        scene,
        "a cut one byte longer",
        (PEER, at, NAME),
        BODY,
        FIRST + 1,
    );
    let (data, body) = &sent.data[1];
    let split = Header {
        metadata_len: 1,
        body_len: data.body_len - 1,
        ..*data
    };
    list.push(("the same total split otherwise", PEER, split, body.clone()));
    for (_, peer, data, _) in &mut list {
        data.sequence = scene.frame(*peer, Kind::PutData, at, NAME, |_| {}).sequence;
    }
    list
}

#[test]
fn a_fragment_ahead_of_another_client_slot_generation_key_length_or_cut_is_dropped_at_its_header() {
    lending(windowed(3), |mut scene| {
        let object = payload(BODY, 83);
        let (sent, _, room) = waiting(&mut scene, &object);
        let refuse_all = |scene: &mut Scene<'_, '_>, held: u32| {
            for (what, peer, header, body) in strangers(scene, &sent, &object) {
                let before = scene.owner.report();
                scene.inject_edited(peer, &header, &body, |_| {});
                scene.polls(1);
                let after = scene.owner.report();
                assert_eq!(
                    (
                        after.dropped - before.dropped,
                        after.dropped_by[DECLINED] - before.dropped_by[DECLINED]
                    ),
                    (1, 1),
                    "{what}"
                );
                assert_eq!(data(scene), held, "{what}: the pool");
            }
        };
        refuse_all(&mut scene, 0);
        send(&mut scene, PEER, &sent, 0..1);
        scene.polls(1);
        assert_eq!(counts(&scene).0, 1, "premise: its own fragment is held");
        refuse_all(&mut scene, 1);
        scene.owner.bound_open_writes(room);
        scene.polls(2);
        let replies = scene.replies(PEER);
        assert_eq!(kinds(&replies)[0], Kind::PutReady, "{replies:?}");
        refuse_all(&mut scene, 1);
        send(&mut scene, PEER, &sent, 1..3);
        scene.turns(12);
        assert_eq!(scene.owner.put_report().published, 1);
        assert_eq!(scene.fetch(NAME), object);
    });
}

#[test]
fn a_fragment_past_the_owner_s_count_waits_for_no_grant_and_is_asked_for_behind_it() {
    lending(windowed(2), |mut scene| {
        let object = payload(BODY, 84);
        let (sent, serial, room) = waiting(&mut scene, &object);
        send(&mut scene, PEER, &sent, 0..3);
        scene.polls(1);
        assert_eq!(
            counts(&scene),
            (2, 1, 0),
            "the word is 2 and the PREPARE asks 3"
        );
        scene.owner.bound_open_writes(room);
        scene.turns(6);
        let replies = scene.replies(PEER);
        assert_eq!(
            kinds(&replies),
            [Kind::PutReady, Kind::PutAck],
            "{replies:?}"
        );
        assert_eq!((replies[1].index, replies[1].grant), (2, 3));
        let upload = Upload {
            peer: PEER,
            at: request(1, 1),
            serial,
            name: NAME,
            first: FIRST,
        };
        let (last, body) = piece(&mut scene, upload, &object, 2);
        scene.inject_edited(PEER, &last, &body, |_| {});
        scene.turns(12);
        assert_eq!(scene.fetch(NAME), object);
    });
}

#[test]
fn a_prepare_that_names_another_cut_than_the_owner_states_is_refused_ahead_of_its_storage() {
    for (lends, first) in [
        (true, 8_192),
        (true, FIRST + 1),
        (true, FIRST - 1),
        (false, FIRST),
    ] {
        laid(lends, |mut scene| {
            let object = payload(BODY, 85);
            let at = (PEER, request(1, 1), NAME);
            let sent = window(&mut scene, at, &object, (first, 3));
            let writes = scene.owner.volume_report().writes_submitted;
            send_whole(&mut scene, &sent);
            scene.turns(6);
            let replies = scene.replies(PEER);
            assert_eq!(
                kinds(&replies),
                [Kind::PutAuthority, Kind::PutError],
                "cut {first}: {replies:?}"
            );
            assert_eq!(error(&replies[1]), Some(Status::InvalidRequest));
            assert_eq!(counts(&scene), (0, 3, 0));
            assert_eq!((data(&scene), scene.live()), (0, 0));
            assert_eq!(scene.owner.volume_report().writes_submitted, writes);
        });
    }
}

#[test]
fn a_fragment_ahead_of_its_prepare_is_dropped_and_ready_then_asks_for_the_window_again() {
    lending(windowed(3), |mut scene| {
        let object = payload(BODY, 86);
        let at = (PEER, request(1, 1), NAME);
        let sent = window(&mut scene, at, &object, (FIRST, 3));
        send(&mut scene, PEER, &sent, 0..1);
        scene.polls(1);
        assert_eq!((counts(&scene), data(&scene)), ((0, 1, 0), 0), "no BEGIN");
        scene.inject(PEER, &sent.begin);
        send(&mut scene, PEER, &sent, 0..1);
        scene.polls(1);
        assert_eq!((counts(&scene), data(&scene)), ((0, 2, 0), 0), "no PREPARE");
        scene.inject(PEER, &sent.lengths);
        send(&mut scene, PEER, &sent, 1..3);
        scene.polls(2);
        assert_eq!((counts(&scene), data(&scene)), ((0, 4, 0), 0));
        let replies = scene.replies(PEER);
        assert_eq!(
            kinds(&replies),
            [Kind::PutAuthority, Kind::PutReady],
            "{replies:?}"
        );
        let ready = replies[1];
        assert_eq!((ready.flags, ready.grant, ready.offset), (0, 3, 124));
        named(&mut scene, ready.allocation, &object, FIRST);
        scene.turns(12);
        assert_eq!(scene.fetch(NAME), object);
    });
}

#[test]
fn a_ready_lost_behind_a_shut_window_comes_again_until_a_fragment_past_the_window_shows_it_read() {
    const LEN: usize = 32_000;
    let first = FragmentGeometry::ahead_first(LENT, LEN as u64).expect("a cut") as usize;
    for (ahead, window_of, flagged) in [
        (2, 4, true),
        (4, 4, true),
        (2, 4, false),
        (2, 2, false),
        (4, 4, false),
    ] {
        let base = windowed(ahead);
        let config = OwnerConfig {
            put: PutConfig {
                window: window_of,
                ..base.put
            },
            ..base
        };
        lending(config, |mut scene| {
            let (object, at) = (payload(LEN, 94), request(1, 1));
            let serial = scene.begin(PEER, at, NAME);
            let sent = |scene: &mut Scene<'_, '_>, index: Option<usize>, early: bool| {
                let window = window(scene, (PEER, at, NAME), &object, (first, ahead));
                assert_eq!(window.data.len(), 4, "premise");
                let (header, body) = match index {
                    Some(index) => window.data[index].clone(),
                    None => (window.lengths, Vec::new()),
                };
                let (flags, allocation) = match early && flagged && index.is_some() {
                    true => (PUT_AHEAD, 0),
                    false => (0, serial),
                };
                let header = Header {
                    flags,
                    allocation,
                    ..header
                };
                scene.inject_edited(PEER, &header, &body, |_| {});
                scene.polls(2);
                let replies = scene.replies(PEER);
                let told = |it: &Header| (it.kind, it.flags, it.index, it.grant);
                replies.iter().map(told).collect::<Vec<_>>()
            };
            let ready = (Kind::PutReady, 0, 0, window_of);
            let ack = |base: u32| (Kind::PutAck, 0, base, (base + window_of).min(4));
            let told = (ahead, window_of, flagged);
            assert_eq!(sent(&mut scene, Some(1), true), [], "{told:?}");
            assert_eq!(sent(&mut scene, None, true), [ready], "{told:?}");
            let (taken, again) = match flagged {
                false => (vec![ack(1)], vec![ready, ack(1)]),
                true => (vec![], vec![ready]),
            };
            assert_eq!(sent(&mut scene, Some(0), true), taken, "{told:?}");
            for lost in 1..3 {
                let answers = sent(&mut scene, None, true);
                assert_eq!(answers, again, "{told:?}, {lost} READY lost");
            }
            assert_eq!(sent(&mut scene, Some(0), false), [ack(1)], "{told:?}");
            assert_eq!(sent(&mut scene, Some(2), false), [ack(1)], "{told:?}");
            let answers = |base| match ahead {
                2 => vec![ack(base)],
                _ => vec![ready, ack(base)],
            };
            let hole = sent(&mut scene, None, false);
            assert_eq!(hole, answers(1), "{told:?}, a hole");
            for index in [1, 3] {
                sent(&mut scene, Some(index), false);
            }
            for again in 0..21 {
                let whole = sent(&mut scene, None, false);
                assert_eq!(whole, answers(4), "{told:?}, whole, {again} times");
            }
            scene.turns(12);
            assert_eq!(scene.owner.put_report().published, 1, "{told:?}");
            assert_eq!(scene.fetch(NAME), object);
        });
    }
}

#[test]
fn an_ack_that_finds_no_reply_place_behind_its_ready_leaves_in_the_next_turn() {
    let base = windowed(3);
    let config = OwnerConfig {
        follow: FollowConfig::OFF,
        serve: ServeConfig {
            replies: 2,
            ..base.serve
        },
        ..base
    };
    lending(config, |mut scene| {
        let (object, at) = (payload(BODY, 96), request(1, 1));
        let serial = scene.begin(PEER, at, NAME);
        let under = |header: &Header| Header {
            flags: 0,
            allocation: serial,
            ..*header
        };
        let mut answers = Vec::new();
        for asked in [Some(1), None, Some(0), None] {
            let sent = window(&mut scene, (PEER, at, NAME), &object, (FIRST, 3));
            let again = answers.len() == 3;
            if again {
                scene.inject(PEER, &sent.begin);
            }
            match asked.map(|index: usize| &sent.data[index]) {
                Some((data, body)) => scene.inject_edited(PEER, &under(data), body, |_| {}),
                None => scene.inject(PEER, &under(&sent.lengths)),
            }
            scene.polls(1);
            answers.push(kinds(&scene.replies(PEER)));
            scene.polls(1);
            if again {
                answers.push(kinds(&scene.replies(PEER)));
            }
            scene.replies(PEER);
        }
        assert_eq!(
            answers[3..],
            [vec![Kind::PutAuthority, Kind::PutReady], vec![Kind::PutAck]],
            "{answers:?}"
        );
        for last in [Kind::PutReady, Kind::PutAck, Kind::PutReady, Kind::PutAck] {
            let sent = window(&mut scene, (PEER, at, NAME), &object, (FIRST, 3));
            scene.inject(PEER, &sent.begin);
            scene.inject(PEER, &under(&sent.lengths));
            scene.polls(1);
            assert_eq!(kinds(&scene.replies(PEER)), [Kind::PutAuthority, last]);
        }
        assert_eq!(scene.owner.serve_report().dropped_replies, 0);
    });
}

#[test]
fn an_ack_owed_to_an_upload_that_ended_is_not_sent_to_the_next_one_in_its_place() {
    const OTHER: usize = 0;
    let base = windowed(3);
    let config = OwnerConfig {
        follow: FollowConfig::OFF,
        serve: ServeConfig {
            replies: 2,
            ..base.serve
        },
        ..base
    };
    lending(config, |mut scene| {
        let (object, at) = (payload(BODY, 98), request(1, 1));
        let serial = scene.begin(PEER, at, NAME);
        let under = |header: &Header| Header {
            flags: 0,
            allocation: serial,
            ..*header
        };
        for asked in [Some(1), None, Some(0), Some(1), Some(2)] {
            let sent = window(&mut scene, (PEER, at, NAME), &object, (FIRST, 3));
            match asked.map(|index: usize| &sent.data[index]) {
                Some((data, body)) => scene.inject_edited(PEER, &under(data), body, |_| {}),
                None => scene.inject(PEER, &under(&sent.lengths)),
            }
            scene.polls(2);
            scene.replies(PEER);
        }
        let sent = window(&mut scene, (PEER, at, NAME), &object, (FIRST, 3));
        scene.inject(PEER, &sent.begin);
        scene.inject(PEER, &under(&sent.lengths));
        scene.polls(1);
        assert_eq!(
            kinds(&scene.replies(PEER)),
            [Kind::PutAuthority, Kind::PutReady],
            "premise: the ACK found no place"
        );
        scene.control.tick(64);
        let next = window(&mut scene, (OTHER, at, NAME + 1), &object, (8_192, 0));
        scene.inject(OTHER, &next.begin);
        scene.inject(OTHER, &next.lengths);
        scene.polls(1);
        assert_eq!(kinds(&scene.replies(PEER)), [Kind::PutResult]);
        let answers = kinds(&scene.replies(OTHER));
        assert_eq!(answers, [Kind::PutAuthority, Kind::PutReady]);
        scene.polls(2);
        assert_eq!(kinds(&scene.replies(OTHER)), []);
    });
}

#[test]
fn a_ready_lost_ahead_of_a_body_s_one_fragment_comes_again_while_its_write_is_out() {
    lending(windowed(1), |mut scene| {
        let (object, at) = (payload(4_000, 95), request(1, 1));
        let serial = scene.begin(PEER, at, NAME);
        let sent = |scene: &mut Scene<'_, '_>, data: bool| {
            let (_, lengths, fragment, body) = set_of(scene, (PEER, NAME), at, &object);
            let (header, body) = match data {
                true => (fragment, body),
                false => (lengths, Vec::new()),
            };
            let header = Header {
                flags: 0,
                allocation: serial,
                ..header
            };
            scene.inject_edited(PEER, &header, &body, |_| {});
            scene.polls(2);
            let replies = scene.replies(PEER);
            let told = |it: &Header| (it.kind, it.flags, it.index, it.grant);
            replies.iter().map(told).collect::<Vec<_>>()
        };
        let (ready, ack) = ((Kind::PutReady, 0, 0, 1), (Kind::PutAck, 0, 1, 1));
        assert_eq!(sent(&mut scene, true), [], "ahead of its PREPARE");
        assert_eq!(sent(&mut scene, false), [ready], "the READY that is lost");
        assert_eq!(sent(&mut scene, true), [ack]);
        for again in 0..21 {
            assert_eq!(sent(&mut scene, false), [ready, ack], "{again} times");
        }
        scene.turns(12);
        assert_eq!(scene.owner.put_report().published, 1);
        assert_eq!(scene.fetch(NAME), object);
    });
}

#[test]
fn a_window_s_hold_ends_at_run_wait_us_and_its_upload_publishes_from_a_second_copy_in_its_cut() {
    const WAIT_US: u64 = 2_000;
    let base = windowed(3);
    let config = OwnerConfig {
        put: PutConfig {
            run_wait_us: WAIT_US,
            ..base.put
        },
        ..base
    };
    lending(config, |mut scene| {
        let object = payload(BODY, 87);
        let (sent, serial, room) = waiting(&mut scene, &object);
        send(&mut scene, PEER, &sent, 0..3);
        scene.polls(WAIT_US / 100 - 6);
        assert_eq!((counts(&scene), data(&scene)), ((3, 0, 0), 3));
        scene.polls(6);
        assert_eq!((counts(&scene), data(&scene)), ((3, 0, 3), 0));
        send(&mut scene, PEER, &sent, 0..3);
        scene.polls(1);
        assert_eq!((counts(&scene), data(&scene)), ((3, 3, 3), 0));
        assert_eq!(scene.replies(PEER), [], "the upload stands");
        scene.owner.bound_open_writes(room);
        scene.polls(2);
        let replies = scene.replies(PEER);
        assert_eq!(kinds(&replies), [Kind::PutReady], "{replies:?}");
        assert_eq!((replies[0].flags, replies[0].offset), (0, 124));
        named(&mut scene, serial, &object, FIRST);
        scene.turns(12);
        assert_eq!(scene.fetch(NAME), object);
    });
}

/// A PUT frame's kind, flags, whether it names the fill's serial, and its fragment index.
type Left = (Kind, u8, bool, u32);

/// The trace records the first client PUT frame for each sequence number. The client supplies fragments after AUTHORITY names the fill serial.
fn left_behind_authority(shut: bool, lost: bool, mut unread: u32) -> Vec<Left> {
    let config = OwnerConfig {
        put: PutConfig {
            ahead: 1,
            ahead_large: 3,
            run_wait_us: 2_000,
            ..OWNER.put
        },
        ..OWNER
    };
    let mut left: Vec<Left> = Vec::new();
    scene_with_client(config, client_config(0), 8, &PRINCIPALS, |mut scene| {
        let (object, crc) = (payload(BODY, 93), Crc32c::detect());
        let room = scene.owner.volume_write_room() as u32;
        if shut {
            scene.owner.bound_open_writes(0);
        }
        let start = scene.turn;
        let client = &mut scene.clients[0];
        let id = client.put(key(NAME), CacheVersion(0), start * 100, 1_000_000);
        let id = id.expect("an active session");
        let (mut prepared, mut supplied, mut seen) = (false, false, HashSet::new());
        let outcome = loop {
            assert!(scene.turn < start + 200, "the upload ends: {left:?}");
            if scene.owner.put_report().ahead_returned == 3 {
                scene.owner.bound_open_writes(room);
            }
            let client = &mut scene.clients[0];
            let named = client
                .put_receipt(id)
                .is_some_and(|(serial, ..)| serial != 0);
            if !prepared && (lost || named) {
                prepared = client.prepare(id, 0, BODY as u32, 60_000).is_ok();
            }
            let due = !lost || scene.turn >= start + client_config(0).upload.retry_us / 100;
            if named && prepared && due && !supplied {
                for (index, piece) in (0..).zip(object.chunks(8_192)) {
                    let taken = client.supply(id, index, piece);
                    assert_eq!(taken, Ok(piece.len()), "fragment {index}");
                }
                supplied = true;
            }
            scene.turn_with(&mut [(Actor::Client(0), &mut |clients, nets, now| {
                nets[0].borrow_mut().retain(0, |bytes| {
                    let ready = parse(crc, bytes, false)
                        .is_ok_and(|frame| frame.header().kind == Kind::PutReady);
                    let drop = ready && unread > 0;
                    unread -= u32::from(drop);
                    !drop
                });
                let _ = clients[0].poll(now);
                nets[0].borrow_mut().retain(1, |bytes| {
                    let frame = parse(crc, bytes, false).expect("the client's frame");
                    let header = frame.header();
                    if !header.kind.is_put() || !seen.insert(header.sequence) {
                        return true;
                    }
                    let named = header.allocation != 0;
                    left.push((header.kind, header.flags, named, header.index));
                    let prepares = left.iter().filter(|frame| frame.0 == Kind::PutPrepare);
                    !(lost && header.kind == Kind::PutPrepare && prepares.count() == 1)
                });
            })]);
            if let Some(outcome) = scene.clients[0].put_outcome(id) {
                break outcome;
            }
        };
        assert_eq!((outcome, unread), (UploadOutcome::Published, 0), "{left:?}");
        assert!(scene.clients[0].retire(id), "a published upload retires");
        let (held, dropped, returned) = counts(&scene);
        assert_eq!(dropped, 0, "{left:?}");
        assert_eq!(
            (held, returned),
            if shut { (3, 3) } else { (0, 0) },
            "{left:?}"
        );
        assert_eq!(scene.fetch(NAME), object);
    });
    left
}

const BEGIN_LEFT: Left = (Kind::PutBegin, 0, false, 0);
const NAMED_LEFT: Left = (Kind::PutPrepare, 0, true, 0);
const AHEAD_LEFT: [Left; 3] = [
    (Kind::PutData, PUT_AHEAD, false, 0),
    (Kind::PutData, PUT_AHEAD, false, 1),
    (Kind::PutData, PUT_AHEAD, false, 2),
];

#[test]
fn fragments_behind_the_authority_go_ahead_of_ready_with_the_flag_and_no_serial_and_are_taken_once()
{
    let left = left_behind_authority(false, false, 0);
    let expected = [[BEGIN_LEFT, NAMED_LEFT].as_slice(), &AHEAD_LEFT].concat();
    assert_eq!(left, expected);
}

#[test]
fn an_owner_whose_hold_ended_takes_the_body_from_the_second_sending_under_the_serial() {
    let left = left_behind_authority(true, false, 0);
    let again = AHEAD_LEFT.map(|(kind, _, _, index)| (kind, 0, true, index));
    let expected = [[BEGIN_LEFT, NAMED_LEFT].as_slice(), &AHEAD_LEFT, &again].concat();
    assert_eq!(left, expected);
}

#[test]
fn two_readies_lost_behind_a_hold_that_ended_cost_one_prepare_each() {
    let left = left_behind_authority(true, false, 2);
    let again = AHEAD_LEFT.map(|(kind, _, _, index)| (kind, 0, true, index));
    let asked = [NAMED_LEFT, NAMED_LEFT];
    let expected = [
        [BEGIN_LEFT, NAMED_LEFT].as_slice(),
        &AHEAD_LEFT,
        &asked,
        &again,
    ]
    .concat();
    assert_eq!(left, expected);
}

#[test]
fn a_prepare_that_names_the_serial_behind_a_lost_one_opens_the_hold_for_flagged_fragments() {
    let left = left_behind_authority(false, true, 0);
    let lost = (Kind::PutPrepare, PUT_AHEAD, false, 0);
    let expected = [[BEGIN_LEFT, lost, NAMED_LEFT].as_slice(), &AHEAD_LEFT].concat();
    assert_eq!(left, expected);
}

/// A client that read no answer to its first frames sends its BEGIN again, and here the link loses the PREPARE behind it. The owner answers that BEGIN with the READY and the receipt of what it holds, so the client goes on with the one fragment that is left.
#[test]
fn a_begin_alone_behind_fragments_taken_ahead_draws_ready_and_their_receipt() {
    const LEN: usize = 32_000;
    let first = FragmentGeometry::ahead_first(LENT, LEN as u64).expect("a cut") as usize;
    lending(windowed(3), |mut scene| {
        let (object, at) = (payload(LEN, 99), (PEER, request(1, 1), NAME));
        OFFERS.set(Some(Offers::default()));
        let sent = window(&mut scene, at, &object, (first, 3));
        assert_eq!(sent.data.len(), 4, "premise: one fragment stays behind");
        scene.inject(PEER, &sent.begin);
        scene.inject(PEER, &sent.lengths);
        send(&mut scene, PEER, &sent, 0..3);
        scene.polls(4);
        let lost = scene.replies(PEER);
        assert!(!lost.is_empty(), "premise: the answers that are lost");
        let again = scene.frame(PEER, Kind::PutBegin, at.1, NAME, |_| {});
        scene.inject(PEER, &again);
        scene.polls(2);
        let replies = scene.replies(PEER);
        assert_eq!(
            kinds(&replies),
            [Kind::PutReady, Kind::PutAck],
            "{replies:?}"
        );
        let (ready, ack) = (replies[0], replies[1]);
        assert_eq!((ready.flags, ready.count), (PUT_AHEAD, 4));
        assert_eq!((ack.index, ack.allocation), (3, ready.allocation));
        let upload = Upload {
            peer: PEER,
            at: at.1,
            serial: ready.allocation,
            name: NAME,
            first,
        };
        let (data, body) = piece(&mut scene, upload, &object, 3);
        scene.inject_edited(PEER, &data, &body, |_| {});
        scene.turns(12);
        let offers = OFFERS.take().expect("the record of the claims").offered;
        assert_eq!(offers.last().map(|&(_, claimed)| claimed), Some(4));
        assert_eq!(scene.owner.put_report().published, 1);
        assert_eq!(scene.fetch(NAME), object);
    });
}

/// The client sends its first BEGIN, its PREPARE and the fragments ahead of READY, and sends them again where it reads no answer: the link loses the first BEGIN in one row, and every answer ahead of the second BEGIN in the other. Its window and half of its source slots hold 32 fragments, so the count that the owner states is what stops it.
#[test]
fn an_upload_whose_begin_leaves_twice_sends_at_most_16_ahead_and_has_each_fragment_claimed_once() {
    const LEN: usize = 150_000;
    let config = OwnerConfig {
        batch: 32,
        caps: Caps {
            window: 32,
            ..THREE.caps
        },
        put: PutConfig {
            ahead: 1,
            ahead_large: 16,
            window: 32,
            copy_bytes: 33 * FRAGMENT_LEN as usize,
            ..THREE.put
        },
        ..THREE
    };
    for lost in [true, false] {
        let storage = lending_storage(6, 4, 6);
        scene_roomy_sourced(storage, config, None, 64, &PRINCIPALS, |mut scene| {
            let (object, crc) = (payload(LEN, 97), Crc32c::detect());
            let start = scene.turn;
            let id = scene.clients[0].put(key(NAME), CacheVersion(0), start * 100, 1_000_000);
            let id = id.expect("an active session");
            let (mut count, mut supplied) = (0, 0);
            let (mut flights, mut seen) = (Vec::<Vec<u32>>::new(), HashSet::new());
            OFFERS.set(Some(Offers::default()));
            let outcome = loop {
                assert!(scene.turn < start + 400, "the upload ends: {flights:?}");
                let client = &mut scene.clients[0];
                let _ = client.prepare(id, 0, LEN as u32, 60_000);
                if let Some(first) = client.put_first(id) {
                    count = FragmentGeometry::cut_fragments(first, LEN as u64) as u32;
                    while supplied < count {
                        let range = FragmentGeometry::cut_fragment(first, supplied, LEN as u64);
                        let piece = &object[range.start as usize..range.end as usize];
                        if client.supply(id, supplied, piece).is_err() {
                            break;
                        }
                        supplied += 1;
                    }
                }
                scene.turn_with(&mut [(Actor::Client(0), &mut |clients, nets, now| {
                    if !lost && flights.len() < 2 {
                        nets[0].borrow_mut().clear(0);
                    }
                    let _ = clients[0].poll(now);
                    nets[0].borrow_mut().retain(1, |bytes| {
                        let frame = parse(crc, bytes, false).expect("the client's frame");
                        let header = frame.header();
                        if !seen.insert(header.sequence) {
                            return true;
                        }
                        let begins = header.kind == Kind::PutBegin;
                        if begins {
                            flights.push(Vec::new());
                        } else if header.kind == Kind::PutData && header.flags == PUT_AHEAD {
                            flights.last_mut().expect("a BEGIN").push(header.index);
                        }
                        !(lost && begins && flights.len() == 1)
                    });
                })]);
                if let Some(outcome) = scene.clients[0].put_outcome(id) {
                    break outcome;
                }
            };
            let offers = OFFERS.take().expect("the record of the claims").offered;
            assert_eq!(
                outcome,
                UploadOutcome::Published,
                "lost {lost}: {flights:?}"
            );
            assert_eq!(count, 19, "premise: the fragments of the body");
            let ahead: Vec<u32> = (0..16).collect();
            assert_eq!(flights.len(), 2, "lost {lost}: a BEGIN leaves twice");
            assert_eq!(flights[0], ahead, "lost {lost}");
            assert!(ahead.starts_with(&flights[1]), "lost {lost}: {flights:?}");
            let claimed = offers.last().map(|&(_, claimed)| claimed);
            assert_eq!(claimed, Some(u64::from(count)), "lost {lost}: {offers:?}");
            assert!(scene.clients[0].retire(id));
            assert_eq!(scene.fetch(NAME), object, "lost {lost}");
        });
    }
}

#[test]
fn a_cancel_and_the_session_s_end_give_a_waiting_window_back() {
    for reopened in [false, true] {
        lending(windowed(3), |mut scene| {
            let object = payload(BODY, 88);
            let (sent, _, room) = waiting(&mut scene, &object);
            send(&mut scene, PEER, &sent, 0..2);
            scene.polls(1);
            assert_eq!(data(&scene), 2, "premise");
            if reopened {
                scene.reopen(PEER);
            } else {
                let cancel = scene.frame(PEER, Kind::PutCancel, request(1, 1), NAME, |header| {
                    header.allocation = 0;
                });
                scene.inject(PEER, &cancel);
                scene.polls(2);
            }
            assert_eq!((data(&scene), scene.live()), (0, 0), "reopened {reopened}");
            let dropped = scene.owner.report().dropped;
            send(&mut scene, PEER, &sent, 2..3);
            scene.owner.bound_open_writes(room);
            scene.turns(6);
            assert_eq!(scene.owner.report().dropped - dropped, 1);
            assert_eq!(data(&scene), 0, "reopened {reopened}");
            assert_eq!(scene.owner.put_report().published, 0);
        });
    }
}

#[test]
fn an_invalidate_acknowledged_behind_a_waiting_window_meets_its_upload_as_one_with_no_byte_sent() {
    let ends = |version: u64, high: u64, ahead: bool| {
        let mut end = None;
        lending(windowed(3), |mut scene| {
            let store = crate::storage::store_tests::seeded_under(scene.owner.tenure());
            let (fencing, mut client) = fenced_coverage(&store, scene.owner.tenure());
            scene.owner.install_coverage(fencing).unwrap();
            let object = payload(BODY, 89);
            let room = scene.owner.volume_write_room() as u32;
            scene.owner.bound_open_writes(0);
            let at = (PEER, request(1, 1), NAME);
            let sent = window(&mut scene, at, &object, (FIRST, 3));
            let begin = Header {
                offset: version,
                ..sent.begin
            };
            scene.inject(PEER, &begin);
            scene.inject(PEER, &sent.lengths);
            if ahead {
                send(&mut scene, PEER, &sent, 0..3);
            }
            scene.polls(4);
            let serial = scene.replies(PEER)[0].allocation;
            assert_eq!(data(&scene), if ahead { 3 } else { 0 }, "premise");
            let wire = scene.frame(PEER, Kind::Invalidate, request(0, 1), NAME, |header| {
                (header.allocation, header.offset) = (0, high);
            });
            scene.inject(PEER, &wire);
            scene.polls(4);
            let mut acknowledged = Vec::new();
            let covered = scene.owner.cover_pending(&mut client, &mut acknowledged, 0);
            assert_eq!(covered, Ok(()));
            assert_eq!(acknowledged, [(key(NAME), versions(0, high))]);
            scene.polls(4);
            assert_eq!(scene.sent_of(PEER, Kind::Invalidated).len(), 1);
            scene.owner.bound_open_writes(room);
            scene.polls(2);
            if !ahead {
                named(&mut scene, serial, &object, FIRST);
            }
            scene.turns(20);
            let replies = scene.replies(PEER);
            let last = replies.last().expect("the upload's end");
            let read = scene.read(0, NAME, 0).0;
            assert_eq!(data(&scene), 0);
            end = Some((last.kind, error(last), scene.visible(NAME), read));
        });
        end.expect("the scene ran")
    };
    for (version, high, published) in [(0, 0, false), (3, 3, false), (3, 2, true)] {
        let (behind, ahead) = (ends(version, high, false), ends(version, high, true));
        let told = format!("version {version} behind an INVALIDATE up to {high}");
        assert_eq!(ahead, behind, "{told}");
        assert_eq!(ahead.0 == Kind::PutResult, published, "{told}: {ahead:?}");
        assert_eq!(ahead.2, published, "{told}");
        assert_eq!(ahead.3 == Some(Outcome::Missing), !published, "{told}");
    }
}

#[test]
fn a_body_whose_part_changed_on_the_wire_is_never_published_from_its_window() {
    for waits in [false, true] {
        lending(windowed(3), |mut scene| {
            let object = payload(BODY, 90);
            let room = scene.owner.volume_write_room() as u32;
            if waits {
                scene.owner.bound_open_writes(0);
            }
            let at = (PEER, request(1, 1), NAME);
            let sent = window(&mut scene, at, &object, (FIRST, 3));
            scene.inject(PEER, &sent.begin);
            scene.inject(PEER, &sent.lengths);
            for (index, (data, body)) in sent.data.iter().enumerate() {
                let mut datagram = scene.sealed(PEER, data, body, |_| {});
                let last = datagram.len() - 1;
                datagram[last] ^= u8::from(index == 1);
                scene.nets[PEER].borrow_mut().inject(1, &datagram);
            }
            scene.polls(2);
            scene.owner.bound_open_writes(room);
            scene.turns(12);
            assert_eq!(scene.owner.put_report().published, 0, "waits {waits}");
            assert!(!scene.visible(NAME), "waits {waits}");
            assert_eq!(scene.read(0, NAME, 0).0, Some(Outcome::Missing));
        });
    }
}

#[test]
fn a_batch_with_a_get_takes_a_long_body_s_window_behind_its_tick() {
    let config = OwnerConfig {
        batch: 8,
        ..windowed(4)
    };
    lending(config, |mut scene| {
        let object = payload(28_000, 91);
        let at = (PEER, request(1, 1), NAME);
        let sent = window(&mut scene, at, &object, (8_064, 4));
        assert_eq!(sent.data.len(), 4, "premise: a long body");
        let get = scene.get(PEER, request(0, 1), 9);
        scene.inject(PEER, &get);
        send_whole(&mut scene, &sent);
        let steps = steps(&mut scene);
        let at = |step| steps.iter().position(|taken| *taken == step);
        assert!(at(Step::Offered).is_some(), "{steps:?}");
        assert!(at(Step::Offered) > at(Step::Hits), "{steps:?}");
        scene.turns(12);
        assert_eq!(counts(&scene), (0, 0, 0));
        assert_eq!(scene.fetch(NAME), object);
    });
}

#[test]
fn a_client_of_an_earlier_build_is_served_as_an_owner_with_no_window_serves_it() {
    let replies = |ahead_large: u32, early: bool| {
        let mut all = Vec::new();
        lending(windowed(ahead_large), |mut scene| {
            let object = payload(BODY, 92);
            let begin = scene.frame(PEER, Kind::PutBegin, request(1, 1), NAME, |_| {});
            let lengths = scene.frame(PEER, Kind::PutPrepare, request(1, 1), NAME, |header| {
                prepare(0, object.len() as u32, 60_000)(header);
                header.flags = PUT_AHEAD;
            });
            if early {
                scene.inject(PEER, &begin);
                scene.inject(PEER, &lengths);
                scene.polls(2);
                all.extend(scene.replies(PEER));
            } else {
                let authority = scene.one(PEER, &begin);
                let lengths = Header {
                    flags: 0,
                    allocation: authority.allocation,
                    ..lengths
                };
                all.extend([authority, scene.one(PEER, &lengths)]);
            }
            let ready = *all.last().expect("the READY");
            assert_eq!(ready.kind, Kind::PutReady);
            named(&mut scene, ready.allocation, &object, FIRST);
            scene.turns(12);
            all.extend(scene.replies(PEER));
            assert_eq!(scene.fetch(NAME), object);
        });
        let told = |reply: &Header| (reply.kind, reply.flags, reply.grant, reply.offset);
        all.iter().map(told).collect::<Vec<_>>()
    };
    for early in [false, true] {
        assert_eq!(
            replies(3, early),
            replies(1, early),
            "PREPARE beside BEGIN: {early}"
        );
    }
}

#[test]
fn windows_that_wait_for_their_grants_leave_a_get_its_room_and_publish_behind_them() {
    const PLACES: [(u16, u8); 2] = [(0, 7), (1, 8)];
    lending(windowed(3), |mut scene| {
        let object = payload(BODY, 93);
        let room = scene.owner.volume_write_room() as u32;
        let free = scene.owner.receive_pool().report();
        scene.owner.bound_open_writes(0);
        for (slot, name) in PLACES {
            let at = (PEER, request(slot, 1), name);
            let sent = window(&mut scene, at, &object, (FIRST, 3));
            send_whole(&mut scene, &sent);
            scene.polls(4);
        }
        assert_eq!((counts(&scene), scene.live()), ((6, 0, 0), 2));
        assert_eq!(data(&scene) - free.data, 6, "three buffers a place");
        let dropped = scene.owner.report().dropped;
        assert_eq!(scene.fetch(1), payload(1_000, 1), "a GET beside them");
        assert_eq!(scene.owner.report().dropped, dropped);
        assert_eq!(counts(&scene), (6, 0, 0), "and it took none of them");
        scene.owner.bound_open_writes(room);
        scene.turns(24);
        assert_eq!(scene.owner.put_report().published, 2);
        assert_eq!((data(&scene), counts(&scene)), (free.data, (6, 0, 0)));
        for (_, name) in PLACES {
            assert_eq!(scene.fetch(name), object, "key {name}");
        }
    });
}

#[test]
fn a_window_that_lost_its_first_fragment_names_the_hole_in_the_turn_of_its_ready() {
    lending(windowed(3), |mut scene| {
        let object = payload(BODY, 94);
        let at = (PEER, request(1, 1), NAME);
        let sent = window(&mut scene, at, &object, (FIRST, 3));
        scene.inject(PEER, &sent.begin);
        scene.inject(PEER, &sent.lengths);
        send(&mut scene, PEER, &sent, 1..3);
        scene.polls(1);
        let replies = scene.replies(PEER);
        assert_eq!(
            kinds(&replies),
            [Kind::PutReady, Kind::PutAck],
            "{replies:?}"
        );
        assert_eq!((replies[0].flags, replies[0].grant), (PUT_AHEAD, 3));
        assert_eq!((replies[1].index, replies[1].offset), (0, 0b11));
        send(&mut scene, PEER, &sent, 0..1);
        scene.turns(12);
        assert_eq!(counts(&scene), (0, 0, 0));
        assert_eq!(scene.fetch(NAME), object);
    });
}
