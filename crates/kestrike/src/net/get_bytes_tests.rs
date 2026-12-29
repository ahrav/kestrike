use crate::sim::round::Actor;
use crate::storage::owner_fixture::read_tokens;

use super::adapters::{FRAGMENT, upload};
use super::client::ClientConfig;
use super::fetch::Outcome;
use super::frame::{Header, Kind, Status};
use super::owner::OwnerConfig;
use super::owner_tests::{FOUR_SLOTS, OWNER, PRINCIPALS, client_config, key, payload};
use super::put_tests::{SOURCES, Scene, request, scene_four_slots, scene_with, scene_with_client};
use super::session::Caps;
use super::upload::UploadOutcome;

const WIDER: OwnerConfig = OwnerConfig {
    caps: Caps {
        slots: 3,
        ..OWNER.caps
    },
    request_slots: 6,
    peer_requests: 3,
    ..OWNER
};

const LARGE: u8 = 6;
const SMALL: u8 = 1;
const LEN: usize = 3 * FRAGMENT - 100;
const GENERATION: u64 = 64;
const LIMIT: u64 = 60_000;

fn drive(scene: &mut Scene<'_, '_>, turns: u64) {
    for _ in 0..turns {
        scene.turn_with(&mut [
            (Actor::Client(0), &mut |clients, _, now| {
                let _ = clients[0].poll(now);
            }),
            (Actor::Client(1), &mut |clients, _, now| {
                let _ = clients[1].poll(now);
            }),
        ]);
    }
}

fn bounded(scene: &mut Scene<'_, '_>, bytes: u64) -> Vec<u8> {
    let object = payload(LEN, 61);
    let id = upload(scene, LARGE, &object, 30_000_000);
    let mut next = 0;
    for _ in 0..4_000 {
        if scene.clients[0].put_outcome(id).is_some() {
            break;
        }
        let start = next as usize * FRAGMENT;
        let supplied = start < LEN
            && (scene.clients[0])
                .supply(id, next, &object[start..LEN.min(start + FRAGMENT)])
                .is_ok();
        if supplied {
            next += 1;
        } else {
            drive(scene, 1);
        }
    }
    assert_eq!(
        scene.clients[0].put_outcome(id),
        Some(UploadOutcome::Published),
        "premise: the large object of three fragments publishes"
    );
    assert!(scene.clients[0].retire(id), "premise: the upload retires");
    for _ in 0..4_000 {
        let census = scene.owner.census();
        if census.active + census.draining == 0 {
            break;
        }
        drive(scene, 1);
    }
    assert_eq!(scene.live(), 0, "premise: the owner holds no request");
    scene.owner.bound_gets(Some(bytes));
    object
}

fn accepted(scene: &Scene<'_, '_>) -> u64 {
    let volume = scene.owner.volume_report();
    volume.reads_submitted + volume.reads_waited
}

fn offer(scene: &mut Scene<'_, '_>, peer: usize, slot: u16, name: u8) -> Header {
    let get = scene.get(peer, request(slot, GENERATION), name);
    scene.inject(peer, &get);
    scene.polls(2);
    get
}

fn cancel(scene: &mut Scene<'_, '_>, peer: usize, get: &Header) {
    let next = scene.get(peer, get.request, 0);
    let cancel = Header {
        kind: Kind::Cancel,
        status: Status::Cancelled as u16,
        metadata_len: 0,
        body_len: 0,
        grant: 0,
        remaining_ms: 0,
        key: get.key,
        ..next
    };
    scene.inject(peer, &cancel);
    scene.polls(2);
}

fn answers(sent: &[Header], offered: &Header, kind: Kind) -> usize {
    (sent.iter())
        .filter(|header| header.kind == kind)
        .filter(|header| (header.request, header.key) == (offered.request, offered.key))
        .count()
}

fn pressures(scene: &Scene<'_, '_>) -> u64 {
    let serve = scene.owner.serve_report();
    [
        Status::LeasePressure,
        Status::ObjectPressure,
        Status::ReceivePressure,
        Status::RequestPressure,
        Status::RetransmissionPressure,
        Status::StoragePressure,
        Status::ReadOpsPressure,
    ]
    .into_iter()
    .map(|status| serve.refused_of(status) + serve.errors_of(status))
    .sum()
}

#[test]
fn a_get_whose_bytes_pass_the_limit_keeps_its_slot_and_waits_while_a_smaller_get_starts_its_read() {
    scene_with(WIDER, &PRINCIPALS, |mut scene: Scene<'_, '_>| {
        bounded(&mut scene, LIMIT);
        scene.refresh(0);
        scene.refresh(1);
        let before = accepted(&scene);
        let first = offer(&mut scene, 0, 0, LARGE);
        offer(&mut scene, 0, 1, LARGE);
        assert_eq!(
            accepted(&scene) - before,
            2,
            "two records of 24,476 bytes of body stand under 60,000 bytes on a device that no turn ticks"
        );
        let third = offer(&mut scene, 0, 2, LARGE);
        assert_eq!(
            (accepted(&scene) - before, scene.owner.live_gets()),
            (2, 3),
            "the third GET, whose record would pass the limit, holds a request slot and starts no read"
        );
        assert_eq!(
            scene.owner.get_waits(),
            [1, 0],
            "it waits in the list of the large records"
        );
        let beside = offer(&mut scene, 1, 0, SMALL);
        assert_eq!(
            (accepted(&scene) - before, scene.owner.live_gets()),
            (3, 4),
            "a GET of 1,000 bytes of body fits and starts its read beside the waiting one"
        );
        let sent = [scene.sent(0), scene.sent(1)];
        assert_eq!(
            (
                answers(&sent[0], &third, Kind::Error),
                answers(&sent[1], &beside, Kind::Error)
            ),
            (0, 0),
            "neither GET is answered with an ERROR"
        );
        scene.polls(1_100);
        let again = scene.get(0, third.request, LARGE);
        scene.inject(0, &again);
        scene.polls(2);
        assert_eq!(
            answers(&scene.sent(0), &third, Kind::Parked),
            1,
            "a repeat of the waiting GET behind 110 ms is answered PARKED, as a repeat of a GET whose read \
             waits is"
        );
        cancel(&mut scene, 0, &first);
        scene.turns(8);
        assert_eq!(
            scene.owner.get_waits(),
            [0, 0],
            "the waiting GET leaves the list behind the bytes the cancelled GET released"
        );
        let sent = scene.sent(0);
        assert_eq!(
            (
                answers(&sent, &third, Kind::Data) > 0,
                answers(&sent, &third, Kind::Error)
            ),
            (true, 0),
            "the waiting GET is answered with its object's fragments"
        );
        assert_eq!(pressures(&scene), 0, "no GET met a pressure status");
    });
}

#[test]
fn two_large_gets_start_their_reads_beside_two_small_gets_that_are_charged_their_record_bytes() {
    scene_with(WIDER, &PRINCIPALS, |mut scene: Scene<'_, '_>| {
        bounded(&mut scene, 70_000);
        scene.refresh(0);
        scene.refresh(1);
        let before = accepted(&scene);
        offer(&mut scene, 0, 0, SMALL);
        offer(&mut scene, 0, 1, SMALL);
        offer(&mut scene, 0, 2, LARGE);
        offer(&mut scene, 1, 0, LARGE);
        assert_eq!(
            (accepted(&scene) - before, scene.owner.get_waits()),
            (4, [0, 0]),
            "two records of 1,000 bytes of body and two of 24,476 stand under 70,000 bytes; an owner that \
             charged a small GET its buffer of 16,384 bytes would hold the second large GET back"
        );
        assert_eq!(pressures(&scene), 0, "no GET met a pressure status");
    });
}

/// A GET that found its session's places taken by a draining one gets that place when the drained read lets it go,
/// at the moment its bytes come free too. The GETs that wait for bytes came first, so the woken one goes behind
/// them; an owner that let it ask ahead of the list would give it the bytes the first of them waits for.
#[test]
fn a_get_woken_by_a_released_place_waits_for_its_bytes_behind_the_gets_that_waited_before_it() {
    scene_with(WIDER, &PRINCIPALS, |mut scene: Scene<'_, '_>| {
        bounded(&mut scene, LIMIT);
        scene.refresh(0);
        scene.refresh(1);
        let from = read_tokens(&scene.control).len();
        offer(&mut scene, 0, 0, LARGE);
        let standing = read_tokens(&scene.control)[from..].to_vec();
        for token in &standing {
            scene.control.hold(*token);
        }
        let draining = offer(&mut scene, 1, 0, LARGE);
        let first = offer(&mut scene, 0, 1, LARGE);
        let second = offer(&mut scene, 1, 1, LARGE);
        assert_eq!(
            scene.owner.get_waits(),
            [2, 0],
            "premise: two records stand under the limit and two GETs wait for bytes"
        );
        cancel(&mut scene, 1, &draining);
        let woken = scene.get(1, request(0, GENERATION + 1), LARGE);
        scene.inject(1, &woken);
        scene.polls(2);
        let served = scene.owner.serve_report();
        assert_eq!(
            (served.waited, served.woken, scene.owner.get_waits()),
            (1, 0, [2, 0]),
            "premise: the third GET of the session waits for the place its cancelled one drains"
        );
        let mut sent = [Vec::new(), Vec::new()];
        for _ in 0..40 {
            scene.turns(1);
            sent[0].extend(scene.sent(0));
            sent[1].extend(scene.sent(1));
            if answers(&sent[0], &first, Kind::Data) > 0 {
                break;
            }
        }
        assert_eq!(
            (scene.owner.serve_report().woken, scene.owner.get_waits()),
            (1, [2, 0]),
            "the drained read gave back its place and its bytes, and one GET left the list as the woken one came"
        );
        let data = |peer: usize, get: &Header| answers(&sent[peer], get, Kind::Data) > 0;
        assert_eq!(
            (data(0, &first), data(1, &second), data(1, &woken)),
            (true, false, false),
            "the GET that waited first reads first"
        );
        assert_eq!(pressures(&scene), 0, "no GET met a pressure status");
        for token in standing {
            scene.control.release(token);
        }
    });
}

fn four_large_gets_of_one_client_under(limit: u64) -> usize {
    let mut waited = 0;
    scene_four_slots(FOUR_SLOTS, &PRINCIPALS, |mut scene: Scene<'_, '_>| {
        let object = bounded(&mut scene, limit);
        let own = scene.template_id(0);
        for _ in 0..4_000 {
            if scene.clients[0].outcome(own).is_some() {
                break;
            }
            drive(&mut scene, 1);
        }
        assert!(
            scene.clients[0].retire(own),
            "premise: the scene's own GET ended and leaves the session's four slots free"
        );
        let now = scene.turn * 100;
        let ids: Vec<_> = (0..4)
            .map(|_| {
                let asked = scene.clients[0].get(key(LARGE), 0, 1 << 20, now, 30_000_000);
                asked.expect("premise: the session holds four slots")
            })
            .collect();
        let mut bytes = vec![Vec::new(); ids.len()];
        for _ in 0..4_000 {
            drive(&mut scene, 1);
            waited = waited.max(scene.owner.get_waits()[0]);
            for (id, bytes) in ids.iter().zip(&mut bytes) {
                while let Some(fragment) = scene.clients[0].take(*id) {
                    bytes.extend_from_slice(fragment.bytes());
                }
            }
            if ids.iter().all(|id| scene.clients[0].outcome(*id).is_some()) {
                break;
            }
        }
        let outcomes: Vec<_> = (ids.iter())
            .map(|id| scene.clients[0].outcome(*id))
            .collect();
        assert_eq!(
            outcomes,
            [Some(Outcome::Complete); 4],
            "each of the four GETs ends complete; an owner that answered a GET past the limit with a \
             pressure status would end some of them with it"
        );
        assert!(
            bytes.iter().all(|bytes| *bytes == object),
            "each GET's bytes"
        );
        assert_eq!(pressures(&scene), 0, "no GET met a pressure status");
    });
    waited
}

#[test]
fn a_client_that_asks_more_large_objects_than_the_byte_limit_holds_is_served_each_of_them() {
    assert_eq!(
        four_large_gets_of_one_client_under(LIMIT),
        2,
        "two of the four GETs waited while two records stood under the limit"
    );
}

#[test]
fn a_get_whose_record_passes_the_whole_limit_reads_while_no_other_read_is_out() {
    assert_eq!(
        four_large_gets_of_one_client_under(1),
        3,
        "under a limit of one byte the four GETs read one behind another"
    );
}

#[test]
fn a_client_of_two_places_reads_a_small_and_a_large_object_from_an_owner_that_grants_three() {
    let base = client_config(0);
    let earlier = ClientConfig {
        caps: Caps {
            slots: 2,
            ..base.caps
        },
        ..base
    };
    assert!(earlier.caps.slots < WIDER.caps.slots);
    scene_with_client(WIDER, earlier, SOURCES, &PRINCIPALS, |mut scene| {
        let object = bounded(&mut scene, LIMIT);
        let (small, bytes) = scene.read(0, SMALL, 0);
        assert_eq!(
            (small, bytes),
            (Some(Outcome::Complete), payload(1000, 1)),
            "the small object"
        );
        let (large, bytes) = scene.read(0, LARGE, 0);
        assert_eq!(
            (large, bytes),
            (Some(Outcome::Complete), object),
            "the large object"
        );
        assert_eq!(pressures(&scene), 0, "no GET met a pressure status");
    });
}
