use crate::sim::round::Actor;
use crate::storage::device::sim::Fault;
use crate::storage::device::{CommandToken, DeviceStatus};
use crate::storage::owner_fixture::{last_read, read_tokens};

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

const RECORD: u64 = 49 * 512;
const SMALL_RECORD: u64 = 3 * 512;

fn held_at_the_device(scene: &mut Scene<'_, '_>, remaining_ms: u32) -> (Header, CommandToken) {
    let get = Header {
        remaining_ms,
        ..scene.get(0, request(0, GENERATION), LARGE)
    };
    scene.inject(0, &get);
    scene.polls(2);
    let token = last_read(&scene.control).expect("premise: the GET starts its read");
    scene.control.hold(token);
    assert_eq!(
        scene.owner.gets_out(),
        (1, RECORD, 2),
        "premise: one read, its record of 24,476 bytes of body in 49 sectors, and its two buffers"
    );
    (get, token)
}

fn taken(scene: &mut Scene<'_, '_>, turns: u64) {
    for _ in 0..turns {
        scene.turns(1);
        let _ = [scene.sent(0), scene.sent(1)];
    }
}

fn ended_by(road: impl FnOnce(&mut Scene<'_, '_>)) {
    scene_with(WIDER, &PRINCIPALS, |mut scene: Scene<'_, '_>| {
        let object = bounded(&mut scene, LIMIT);
        scene.refresh(0);
        road(&mut scene);
        assert_eq!(
            (scene.owner.gets_out(), scene.owner.live_gets()),
            ((0, 0, 0), 0),
            "the read gave back its place, its bytes and its buffers once"
        );
        assert_eq!(
            scene.read(1, LARGE, 0),
            (Some(Outcome::Complete), object),
            "the next GET of the object"
        );
    });
}

#[test]
fn a_hit_withdrawn_behind_the_device_s_last_byte_has_given_its_bytes_back_and_gives_its_place() {
    ended_by(|scene| {
        let (get, token) = held_at_the_device(scene, 30_000);
        scene.control.release(token);
        scene.turns(8);
        assert_eq!(
            scene.owner.gets_out(),
            (1, 0, 2),
            "the client answers nothing, so the read keeps its place and its buffers and no byte"
        );
        cancel(scene, 0, &get);
        taken(scene, 4);
    });
}

#[test]
fn a_hit_whose_read_the_device_fails_gives_its_bytes_back_once() {
    ended_by(|scene| {
        let (_, token) = held_at_the_device(scene, 30_000);
        let fault = Fault::Status(DeviceStatus::Kernel(-5));
        scene.control.fault(token, fault);
        scene.control.release(token);
        scene.turns(8);
    });
}

#[test]
fn a_hit_cut_off_or_past_its_deadline_keeps_its_bytes_until_the_device_ends_its_command() {
    for remaining_ms in [30_000, 3] {
        ended_by(|scene| {
            let (get, token) = held_at_the_device(scene, remaining_ms);
            if remaining_ms > 3 {
                cancel(scene, 0, &get);
            }
            scene.turns(60);
            assert_eq!(
                (
                    scene.owner.gets_out(),
                    scene.owner.volume_report().quarantines
                ),
                ((1, RECORD, 2), 1),
                "{remaining_ms} ms: the read has ended and the device holds its command, so bytes given back                  here would let the device read more than the limit"
            );
            scene.control.release(token);
            scene.turns(4);
        });
    }
}

#[test]
fn an_owner_whose_clients_never_answer_holds_its_places_full_with_no_byte_at_the_device_and_refuses()
 {
    let fourth = OwnerConfig {
        caps: Caps {
            slots: 4,
            ..WIDER.caps
        },
        ..WIDER
    };
    scene_four_slots(fourth, &PRINCIPALS, |mut scene: Scene<'_, '_>| {
        bounded(&mut scene, LIMIT);
        scene.refresh(0);
        scene.refresh(1);
        let gets: Vec<_> = [0, 1]
            .into_iter()
            .flat_map(|peer| [0, 1, 2].map(|slot| (peer, slot)))
            .map(|(peer, slot)| (peer, offer(&mut scene, peer, slot, LARGE)))
            .collect();
        assert_eq!(
            (scene.owner.gets_out().1, scene.owner.get_waits()),
            (2 * RECORD, [4, 0]),
            "premise: two records stand under the limit and four GETs wait"
        );
        scene.turns(20);
        assert_eq!(
            (scene.owner.gets_out(), scene.owner.get_waits()),
            ((6, 0, 12), [0, 0]),
            "each of the six reads ended at the device and keeps its place and its buffers"
        );
        offer(&mut scene, 0, 3, LARGE);
        assert_eq!(scene.owner.serve_report().waited, 1);
        let seventh = offer(&mut scene, 0, 3, LARGE);
        let sent = [scene.sent(0), scene.sent(1)];
        assert!(
            (gets.iter()).all(|(peer, get)| answers(&sent[*peer], get, Kind::Data) >= 3),
            "each of the six was sent its three fragments"
        );
        assert_eq!(
            (
                answers(&sent[0], &seventh, Kind::Error),
                (scene.owner.serve_report()).refused_of(Status::RequestPressure)
            ),
            (1, 1),
            "the seventh GET finds no place"
        );
        for (peer, get) in &gets {
            cancel(&mut scene, *peer, get);
        }
        taken(&mut scene, 4);
        assert_eq!(scene.owner.gets_out(), (0, 0, 0));
    });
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

/// The turn's walk over the GETs that wait reads the list of the large records first, so the bytes a large read
/// gives back seat the large GET that waited for them. An owner that read the small list first would seat the
/// small GET in those bytes, and the large one would wait on behind every small GET that came.
#[test]
fn the_bytes_a_large_read_gives_back_seat_the_large_get_that_waits_ahead_of_the_small_one() {
    scene_with(WIDER, &PRINCIPALS, |mut scene: Scene<'_, '_>| {
        bounded(&mut scene, RECORD + 1_000);
        scene.refresh(0);
        scene.refresh(1);
        let (_, token) = held_at_the_device(&mut scene, 30_000);
        let small = offer(&mut scene, 1, 0, SMALL);
        let large = offer(&mut scene, 0, 1, LARGE);
        assert_eq!(
            scene.owner.get_waits(),
            [1, 1],
            "premise: beside a record of 25,088 bytes under 26,088, a large GET and a small one wait"
        );
        scene.control.release(token);
        let mut sent = [Vec::new(), Vec::new()];
        for _ in 0..40 {
            scene.turns(1);
            sent[0].extend(scene.sent(0));
            sent[1].extend(scene.sent(1));
            if scene.owner.get_waits() != [1, 1] {
                break;
            }
        }
        assert_eq!(
            (scene.owner.get_waits(), scene.owner.gets_out().1),
            ([0, 1], RECORD),
            "the large GET took the bytes, and the small one, whose 1,536 bytes pass the limit beside it, waits"
        );
        assert_eq!(
            answers(&sent[1], &small, Kind::Data),
            0,
            "the small GET has read nothing yet"
        );
        for _ in 0..40 {
            scene.turns(1);
            sent[0].extend(scene.sent(0));
            sent[1].extend(scene.sent(1));
        }
        assert_eq!(
            (
                answers(&sent[0], &large, Kind::Data) > 0,
                answers(&sent[1], &small, Kind::Data) > 0,
                scene.owner.get_waits()
            ),
            (true, true, [0, 0]),
            "both read in the end"
        );
        assert_eq!(pressures(&scene), 0, "no GET met a pressure status");
    });
}

/// A small GET waits in a list of its own: the bytes that fit it seat it in the turn that finds them free, while a
/// large GET that came before it still waits. An owner whose walk ended where the large list stopped would hold
/// every small GET behind the large one.
#[test]
fn a_small_get_that_waits_is_seated_in_the_bytes_that_fit_it_beside_a_large_get_that_still_waits() {
    scene_with(WIDER, &PRINCIPALS, |mut scene: Scene<'_, '_>| {
        bounded(&mut scene, RECORD + 2_000);
        scene.refresh(0);
        scene.refresh(1);
        let (_, token) = held_at_the_device(&mut scene, 30_000);
        offer(&mut scene, 1, 0, SMALL);
        assert_eq!(
            scene.owner.gets_out(),
            (2, RECORD + SMALL_RECORD, 3),
            "premise: the small record of 1,000 bytes of body in 3 sectors reads beside the large one, on one buffer"
        );
        let large = offer(&mut scene, 0, 1, LARGE);
        let small = offer(&mut scene, 1, 1, SMALL);
        assert_eq!(
            scene.owner.get_waits(),
            [1, 1],
            "premise: a second large record and a second small one pass 27,088 bytes"
        );
        let mut sent = [Vec::new(), Vec::new()];
        for _ in 0..40 {
            scene.turns(1);
            sent[0].extend(scene.sent(0));
            sent[1].extend(scene.sent(1));
            if scene.owner.get_waits() != [1, 1] {
                break;
            }
        }
        assert_eq!(
            scene.owner.get_waits(),
            [1, 0],
            "the first small read ended at the device and the second took its bytes"
        );
        scene.turns(8);
        sent[0].extend(scene.sent(0));
        sent[1].extend(scene.sent(1));
        assert_eq!(
            (
                answers(&sent[1], &small, Kind::Data) > 0,
                answers(&sent[0], &large, Kind::Data),
                answers(&sent[0], &large, Kind::Error),
                scene.owner.get_waits()
            ),
            (true, 0, 0, [1, 0]),
            "the small GET reads while the large one waits, unanswered"
        );
        scene.control.release(token);
    });
}

/// A GET that is cancelled while it waits for its bytes leaves its list at its release, wherever it stands in it.
/// An owner that left it there until the walk reached it would fill the list behind a GET that cannot be seated,
/// and would answer the next GET of that client with a pressure status.
#[test]
fn a_get_cancelled_while_it_waits_leaves_its_list_however_often_its_client_asks_again() {
    scene_with(WIDER, &PRINCIPALS, |mut scene: Scene<'_, '_>| {
        bounded(&mut scene, LIMIT);
        scene.refresh(0);
        scene.refresh(1);
        let (_, token) = held_at_the_device(&mut scene, 30_000);
        offer(&mut scene, 1, 0, LARGE);
        let other = last_read(&scene.control).expect("premise: the second GET starts its read");
        scene.control.hold(other);
        offer(&mut scene, 0, 1, LARGE);
        let mut asked = offer(&mut scene, 1, 1, LARGE);
        assert_eq!(
            scene.owner.get_waits(),
            [2, 0],
            "premise: two records stand at the device and two GETs wait"
        );
        let (mut most, before) = (0, accepted(&scene));
        for again in 1..=u64::from(WIDER.request_slots) + 1 {
            cancel(&mut scene, 1, &asked);
            asked = scene.get(1, request(1, GENERATION + again), LARGE);
            scene.inject(1, &asked);
            scene.polls(2);
            most = most.max(scene.owner.get_waits()[0]);
        }
        let sent = scene.sent(1);
        assert_eq!(
            (
                most,
                answers(&sent, &asked, Kind::Error),
                pressures(&scene),
                accepted(&scene) - before
            ),
            (2, 0, 0, 0),
            "the list held two GETs at each of the seven asks, and none was answered with an ERROR, met a \
             pressure status or started a read"
        );
        scene.control.release(token);
        scene.control.release(other);
    });
}
