//! PUT cases over [`scene_roomy`], whose owner's receive pool holds 32 data packets for each PUT of its cap, so
//! its fills take an upload's fragments as device references.
//!
//! The uploading peer builds its frames by hand. Each case states how its expected lengths, offsets and
//! counts were worked.

use super::datagram::PeerId;
use super::frame::{Direction, Header, Kind, Status, VERSION};
use super::owner::HELD_PLACES;
use super::owner_tests::{OWNER, PRINCIPALS, key, payload};
use super::packet::PacketUse;
use super::put::{RESEND_COMPARISONS, RESEND_DIGESTS};
use super::put_ebs_checks_tests::{check_on, checked};
use super::put_tests::{Scene, cancel, error, prepare, request, scene_roomy};
use super::put_turn_tests::Held;
use crate::storage::WorkBudget;
use crate::storage::owner_fixture::captured_writes_from;

const PEER: usize = 1;
const OTHER: usize = 0;
const NAME: u8 = 5;

/// The PUT DATA frame of fragment `index` of `object`. Fragment 0 carries the first `first` bytes, each later
/// fragment 8,192, and the last one the rest.
fn piece(
    scene: &mut Scene<'_, '_>,
    at: u64,
    serial: u64,
    (object, first): (&[u8], usize),
    index: u32,
) -> (Header, Vec<u8>) {
    piece_from(scene, PEER, at, serial, (object, first), index)
}

/// [`piece`] from `peer`.
fn piece_from(
    scene: &mut Scene<'_, '_>,
    peer: usize,
    at: u64,
    serial: u64,
    (object, first): (&[u8], usize),
    index: u32,
) -> (Header, Vec<u8>) {
    let total = object.len();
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
    let header = scene.frame(peer, Kind::PutData, at, NAME, |header| {
        header.allocation = serial;
        header.metadata_len = 0;
        header.body_len = total as u32;
        header.total = total as u64;
        header.count = count as u32;
        header.index = index;
        header.offset = start as u64 | (8192 - first as u64) << 48;
        header.datagram_len = len as u32;
    });
    (header, object[start..start + len].to_vec())
}

/// `ready` returns the request ID, fill serial, and owner's READY frame, in that order.
fn ready(scene: &mut Scene<'_, '_>, object: &[u8]) -> (u64, u64, Header) {
    ready_from(scene, PEER, request(1, 1), object)
}

fn ready_from(
    scene: &mut Scene<'_, '_>,
    peer: usize,
    at: u64,
    object: &[u8],
) -> (u64, u64, Header) {
    let serial = scene.begin(peer, at, NAME);
    let len = object.len() as u32;
    let header = scene.frame(
        peer,
        Kind::PutPrepare,
        at,
        NAME,
        prepare(serial, len, 60_000),
    );
    (at, serial, scene.one(peer, &header))
}

fn put(scene: &mut Scene<'_, '_>, frame: &(Header, Vec<u8>)) -> Vec<Header> {
    put_from(scene, PEER, frame)
}

fn put_from(
    scene: &mut Scene<'_, '_>,
    peer: usize,
    (header, body): &(Header, Vec<u8>),
) -> Vec<Header> {
    scene.inject_edited(peer, header, body, |_| {});
    scene.turns(4);
    scene.replies(peer)
}

/// The last PUT ACK's `index` gives the receipt base.
fn base(replies: &[Header]) -> Option<u32> {
    let mut acks = replies.iter().filter(|reply| reply.kind == Kind::PutAck);
    acks.next_back().map(|ack| ack.index)
}

fn leased(scene: &Scene<'_, '_>) -> u32 {
    scene.owner.receive_pool().report().data
}

/// The write commands that listed an upload's packets, and the runs of packets that a fill copied into a buffer of its own in their place.
fn lists(scene: &Scene<'_, '_>) -> (u64, u64) {
    let volume = scene.owner.volume_report();
    (volume.write_lists, volume.write_lists_copied)
}

fn results(replies: &[Header]) -> usize {
    let published = replies.iter().filter(|reply| reply.kind == Kind::PutResult);
    published.count()
}

/// The owner's READY for 45,000 bytes names a first fragment of 8,056 bytes. The record's header takes 108
/// bytes and 4 for each of the seven entries of its checksum table, one for each 8,192 bytes of payload begun
/// and one more, 136 in all, and the first chunk holds 8,192. So the READY's offset field holds 136 and its
/// count is six: 8,056 bytes, four fragments of 8,192 and one of 4,176. The grant is the window's four.
///
/// The fragments arrive in order. The lane keeps each packet leased as data once the fill took it: five after
/// fragment 4, where a ring of the window's four slots alone would hold four. The release of the upload's
/// record returns them all, the upload publishes once, and a GET returns the object. An owner that named
/// 8,192 would drop every frame of this cut.
#[test]
fn an_owner_with_room_names_the_fill_s_first_fragment_and_keeps_each_packet_it_lends() {
    /// The record of 136 and 45,000 bytes takes twelve units, and a command of this volume holds four.
    const LISTED: u64 = 3;
    scene_roomy(OWNER, &PRINCIPALS, |mut scene| {
        let object = payload(45_000, 4107);
        let (at, serial, ready) = ready(&mut scene, &object);
        assert_eq!(
            (ready.kind, ready.offset, ready.count, ready.grant),
            (Kind::PutReady, 136, 6, 4)
        );
        let mut published = 0;
        for index in 0..6 {
            let frame = piece(&mut scene, at, serial, (&object, 8056), index);
            let replies = put(&mut scene, &frame);
            published += results(&replies);
            if index < 5 {
                assert_eq!(base(&replies), Some(index + 1), "fragment {index}");
                assert_eq!(leased(&scene), index + 1, "fragment {index}");
            }
        }
        scene.turns(10);
        published += results(&scene.replies(PEER));
        assert_eq!(published, 1);
        assert_eq!(
            lists(&scene),
            (LISTED, 0),
            "each write command of the record lists its packets, and the fill copies no run of them"
        );
        assert_eq!(leased(&scene), 0, "the release returns every packet");
        assert_eq!(scene.fetch(NAME), object);
    });
}

/// The READY for 20,000 bytes names 8,068 bytes for the first fragment, a header of 108 bytes and 4 for each of
/// four table entries short of 8,192, and a count of three. The peer cuts at 8,192 all the same: 8,192, 8,192
/// and 3,616 bytes, three fragments as the READY counts, each frame canonical under its own cut. The owner
/// drops each one and answers none, so no PUT RESULT follows, the key stays unmapped and the pool holds no
/// data lease. The same upload then takes the READY's cut, 8,068, 8,192 and 3,740 bytes, and publishes the
/// object. A lane that held a frame to its own count and offset alone would hand the fill bytes 8,192 to
/// 16,383 as its second chunk, which holds bytes 8,068 to 16,259.
#[test]
fn a_peer_that_cuts_at_another_first_fragment_is_dropped_and_stores_nothing() {
    scene_roomy(OWNER, &PRINCIPALS, |mut scene| {
        let object = payload(20_000, 4108);
        let (at, serial, ready) = ready(&mut scene, &object);
        assert_eq!(
            (ready.kind, ready.offset, ready.count, ready.grant),
            (Kind::PutReady, 124, 3, 3)
        );
        let before = scene.owner.report();
        for index in 0..3 {
            let frame = piece(&mut scene, at, serial, (&object, 8192), index);
            assert_eq!(
                (frame.0.count, frame.1.len()),
                (3, [8192, 8192, 3616][index as usize])
            );
            assert_eq!(put(&mut scene, &frame), [], "fragment {index}");
        }
        scene.turns(10);
        let after = scene.owner.report();
        assert_eq!(after.dropped - before.dropped, 3);
        assert_eq!(scene.replies(PEER), []);
        assert!(!scene.visible(NAME), "nothing is stored");
        assert_eq!(leased(&scene), 0);
        let mut published = 0;
        for index in 0..3 {
            let frame = piece(&mut scene, at, serial, (&object, 8068), index);
            published += results(&put(&mut scene, &frame));
        }
        scene.turns(10);
        published += results(&scene.replies(PEER));
        assert_eq!(published, 1);
        assert_eq!(scene.fetch(NAME), object);
    });
}

/// The READY for 30,000 bytes names 8,064 bytes for the first fragment, a header of 108 bytes and 4 for each of
/// five table entries short of 8,192, and a count of four: 8,064, 8,192, 8,192 and 5,552 bytes. Fragment 1 is
/// lost: fragments 0, 2 and 3 arrive, and the owner's receipt base stays at 1 with fragments 2 and 3 in its
/// mask, bits 0 and 1. Fragment 0, which the fill took, is sent again: the lane compares it with the packet
/// it kept, one comparison and no digest, and answers the same receipt. Fragment 1 then arrives and the upload
/// publishes the object. A lane that dropped a taken packet would compare the repeat with a digest it never
/// took and end the upload `ConflictingData`.
#[test]
fn a_fragment_lost_and_sent_again_completes_the_upload_and_a_repeat_is_compared_by_its_kept_packet()
{
    scene_roomy(OWNER, &PRINCIPALS, |mut scene| {
        let object = payload(30_000, 4109);
        let (at, serial, ready) = ready(&mut scene, &object);
        assert_eq!(
            (ready.kind, ready.offset, ready.count, ready.grant),
            (Kind::PutReady, 128, 4, 4)
        );
        let receipt = |replies: &[Header]| {
            let mut acks = replies.iter().filter(|reply| reply.kind == Kind::PutAck);
            acks.next_back().map(|ack| (ack.index, ack.offset))
        };
        let frame = |scene: &mut Scene<'_, '_>, index| {
            let frame = piece(scene, at, serial, (&object, 8064), index);
            put(scene, &frame)
        };
        assert_eq!(receipt(&frame(&mut scene, 0)), Some((1, 0)));
        assert_eq!(receipt(&frame(&mut scene, 2)), Some((1, 0b1)));
        assert_eq!(receipt(&frame(&mut scene, 3)), Some((1, 0b11)));
        let counted = || (RESEND_COMPARISONS.get(), RESEND_DIGESTS.get());
        let (comparisons, digests) = counted();
        assert_eq!(receipt(&frame(&mut scene, 0)), Some((1, 0b11)));
        assert_eq!(counted(), (comparisons + 1, digests));
        let replies = frame(&mut scene, 1);
        scene.turns(10);
        let published = results(&replies) + results(&scene.replies(PEER));
        assert_eq!(published, 1);
        assert_eq!(scene.fetch(NAME), object);
    });
}

/// Fragment 0 of the 30,000-byte upload, which the fill took, is sent again with its last byte changed. The
/// lane compares the repeat with the packet it kept and ends the upload with PUT ERROR `ConflictingData`. The
/// key stays unmapped, and the lane's packets return once the ended upload's record is released.
#[test]
fn a_repeat_with_other_bytes_than_the_kept_packet_ends_the_upload_and_stores_nothing() {
    scene_roomy(OWNER, &PRINCIPALS, |mut scene| {
        let object = payload(30_000, 4110);
        let (at, serial, _) = ready(&mut scene, &object);
        let frame = piece(&mut scene, at, serial, (&object, 8064), 0);
        assert_eq!(base(&put(&mut scene, &frame)), Some(1));
        let mut other = object.clone();
        other[8063] ^= 1;
        let repeat = piece(&mut scene, at, serial, (&other, 8064), 0);
        let replies = put(&mut scene, &repeat);
        let errors: Vec<_> = replies
            .iter()
            .map(|reply| (reply.kind, reply.status))
            .collect();
        assert_eq!(errors, [(Kind::PutError, Status::ConflictingData as u16)]);
        scene.turns(10);
        assert!(!scene.visible(NAME), "nothing is stored");
        assert_eq!(leased(&scene), 0);
    });
}

fn errors(replies: &[Header]) -> Vec<Status> {
    replies.iter().filter_map(error).collect()
}

/// A READY for 12,000 bytes names 8,072 bytes for the first fragment, a header of 108 bytes and 4 for each of
/// three table entries short of 8,192, and a count of two: 8,072 and 3,928 bytes.
const SMALL: usize = 12_000;

fn ready_small(scene: &mut Scene<'_, '_>, object: &[u8]) -> (u64, u64) {
    let (at, serial, ready) = ready(scene, object);
    assert_eq!(
        (ready.kind, ready.offset, ready.count, ready.grant),
        (Kind::PutReady, 120, 2, 2)
    );
    (at, serial)
}

/// Two peers upload to one key. The first peer's upload is live with its first fragment taken when the second
/// peer's BEGIN for the key arrives: the owner refuses it `InProgress` and the first upload's receipt stands.
/// The first upload completes under its READY's cut and a GET returns its 12,000 bytes. The second peer then
/// uploads 30,000 bytes to the key, under a READY that names 8,064 bytes and four fragments, and a GET returns
/// those. An owner that carried one upload's first fragment over to the next would drop the second upload's
/// frames, which are cut 8 bytes shorter.
#[test]
fn two_uploads_to_one_key_each_follow_their_own_ready() {
    scene_roomy(OWNER, &PRINCIPALS, |mut scene| {
        let first = payload(SMALL, 4111);
        let (at, serial) = ready_small(&mut scene, &first);
        let frame = piece(&mut scene, at, serial, (&first, 8072), 0);
        assert_eq!(base(&put(&mut scene, &frame)), Some(1));
        let begin = scene.frame(OTHER, Kind::PutBegin, request(0, 1), NAME, |_| {});
        assert_eq!(error(&scene.one(OTHER, &begin)), Some(Status::InProgress));
        let frame = piece(&mut scene, at, serial, (&first, 8072), 1);
        let mut published = results(&put(&mut scene, &frame));
        scene.turns(10);
        published += results(&scene.replies(PEER));
        assert_eq!(published, 1);
        assert_eq!(scene.fetch(NAME), first);
        // The fetch ran through peer 0's client, so the peer's hand-built frames take their sequence afresh.
        scene.refresh(OTHER);
        let second = payload(30_000, 4112);
        let (at, serial, ready) = ready_from(&mut scene, OTHER, request(0, 2), &second);
        assert_eq!(
            (ready.kind, ready.offset, ready.count, ready.grant),
            (Kind::PutReady, 128, 4, 4)
        );
        let mut published = 0;
        for index in 0..4 {
            let frame = piece_from(&mut scene, OTHER, at, serial, (&second, 8064), index);
            published += results(&put_from(&mut scene, OTHER, &frame));
        }
        scene.turns(10);
        published += results(&scene.replies(OTHER));
        assert_eq!(published, 1);
        assert_eq!(leased(&scene), 0);
        let template = scene.template_id(OTHER);
        scene.clients[OTHER].cancel(template);
        scene.read_round(OTHER);
        assert!(
            scene.clients[OTHER].retire(template),
            "the refreshed template leaves its wire slot to the fetch"
        );
        assert_eq!(scene.fetch(NAME), second);
    });
}

/// An invalidation of the key arrives while the upload's writes are out: both fragments were taken, the owner
/// polled with the disk untouched, and the lane holds the two packets. The upload ends `Contended` with no
/// PUT RESULT, the key stays unmapped, and the packets return once the fill's writes ended and its record
/// was released.
#[test]
fn an_invalidation_during_the_writes_ends_the_upload_unpublished_and_returns_its_packets() {
    scene_roomy(OWNER, &PRINCIPALS, |mut scene| {
        let object = payload(SMALL, 4113);
        let (at, serial) = ready_small(&mut scene, &object);
        for index in 0..2 {
            let (header, body) = piece(&mut scene, at, serial, (&object, 8072), index);
            scene.inject_edited(PEER, &header, &body, |_| {});
        }
        scene.polls(2);
        assert_eq!(leased(&scene), 2, "premise: the fill took both fragments");
        assert_eq!(
            lists(&scene),
            (1, 0),
            "premise: the write that is out lists the two packets"
        );
        let mut budget = WorkBudget::new(1 << 12);
        scene.owner.invalidate(&key(NAME), 4, &mut budget).unwrap();
        scene.turns(20);
        let replies = scene.replies(PEER);
        assert_eq!(errors(&replies), [Status::Contended], "{replies:?}");
        assert_eq!(results(&replies), 0);
        assert_eq!((scene.live(), leased(&scene)), (0, 0));
        assert!(!scene.visible(NAME), "nothing is stored");
    });
}

/// The peer cancels with the upload's writes out. The upload's record drains: the census counts it, and the
/// lane's two packets stay leased as data while the disk has not run. Once the writes end the record is
/// released, the packets return, the peer reads `Cancelled`, and the key stays unmapped. A lane that gave its
/// packets back at the cancel would read no lease while the drive may still read their memory.
#[test]
fn a_cancel_with_the_writes_out_keeps_the_packets_until_the_writes_end() {
    scene_roomy(OWNER, &PRINCIPALS, |mut scene| {
        let object = payload(SMALL, 4114);
        let (at, serial) = ready_small(&mut scene, &object);
        for index in 0..2 {
            let (header, body) = piece(&mut scene, at, serial, (&object, 8072), index);
            scene.inject_edited(PEER, &header, &body, |_| {});
        }
        scene.polls(2);
        assert_eq!(
            lists(&scene),
            (1, 0),
            "premise: the write that is out lists the two packets"
        );
        let stop = scene.frame(PEER, Kind::PutCancel, at, NAME, cancel(serial));
        scene.inject(PEER, &stop);
        scene.polls(2);
        let census = scene.owner.census();
        assert_eq!(
            (census.active, census.draining),
            (0, 1),
            "the fill drains its writes"
        );
        assert_eq!(leased(&scene), 2, "the draining record keeps its packets");
        scene.turns(20);
        assert_eq!((scene.live(), leased(&scene)), (0, 0));
        assert_eq!(errors(&scene.replies(PEER)), [Status::Cancelled]);
        assert!(!scene.visible(NAME), "nothing is stored");
    });
}

fn free(scene: &Scene<'_, '_>) -> u32 {
    scene.owner.receive_pool().report().free
}

/// Writes over every byte of each free packet, as datagrams that came in next would.
fn overwrite_free(scene: &Scene<'_, '_>) {
    let pool = scene.owner.receive_pool();
    let mut taken = Vec::new();
    while let Ok(mut packet) = pool.acquire(PacketUse::Control) {
        packet.buffer_mut().fill(0xEE);
        taken.push(packet);
    }
}

/// The upload's one write command lists both of its packets, and the checking thread has their bodies, when the peer
/// cancels. The device and the checks return the packets in either order. Until the second of the two does, no packet
/// is free, and the one that still reads finds the bodies as they came: the record's header is 120 bytes and the body
/// follows it on the device. A form that gives a packet back at the cancel, or at the first of the two returns, lets
/// the next datagram write over what the other reads.
#[test]
fn a_cancelled_upload_s_listed_packets_stay_as_they_came_until_the_device_and_the_checks_return_them()
 {
    for device_first in [true, false] {
        scene_roomy(OWNER, &PRINCIPALS, |mut scene| {
            check_on(&mut scene, 1);
            scene.owner.lend_ahead(true);
            let object = payload(SMALL, 4117);
            let (at, serial) = ready_small(&mut scene, &object);
            let (rest, lists) = (free(&scene), scene.owner.volume_report().write_lists);
            let mut verdicts = Some(Held::hold());
            scene.control.clear_capture();
            for index in 0..2 {
                let (header, body) = piece(&mut scene, at, serial, (&object, 8072), index);
                scene.inject_edited(PEER, &header, &body, |_| {});
            }
            scene.polls(2);
            let listed = scene.owner.volume_report().write_lists - lists;
            assert_eq!(
                (
                    listed,
                    scene.owner.held_by_checks().len(),
                    rest - free(&scene)
                ),
                (1, 2, 2),
                "premise: one command lists the packets that the checks hold"
            );
            let capture = scene.control.capture();
            let commands: Vec<_> = captured_writes_from(&capture, 0).collect();
            let [(_, range)] = commands[..] else {
                panic!("premise: one write command: {commands:?}")
            };
            let stop = scene.frame(PEER, Kind::PutCancel, at, NAME, cancel(serial));
            scene.inject(PEER, &stop);
            scene.polls(2);
            assert_eq!(errors(&scene.replies(PEER)), [Status::Cancelled]);
            overwrite_free(&scene);
            let on_device = |scene: &Scene<'_, '_>| {
                let written = scene.control.device(range.start() as usize + 120, SMALL);
                assert!(written == object, "device first {device_first}");
            };
            if device_first {
                scene.turns(4);
                on_device(&scene);
            } else {
                checked(&scene);
                verdicts = None;
                scene.polls(2);
                assert_eq!(scene.owner.held_by_checks().len(), 0, "the checks ended");
            }
            assert_eq!(
                rest - free(&scene),
                2,
                "device first {device_first}: the other still reads both packets"
            );
            overwrite_free(&scene);
            if device_first {
                let bodies = [&object[..8072], &object[8072..]];
                let held = scene.owner.held_by_checks();
                assert_eq!(held.len(), 2);
                assert!(
                    bodies
                        .iter()
                        .all(|body| held.iter().any(|hold| hold.bytes() == *body))
                );
                checked(&scene);
            }
            drop(verdicts);
            scene.turns(4);
            on_device(&scene);
            assert_eq!(
                (free(&scene), leased(&scene), scene.live()),
                (rest, 0, 0),
                "device first {device_first}"
            );
            assert!(!scene.visible(NAME), "nothing is stored");
        });
    }
}

/// The fifth accepted fragment takes the upload past its window before cancellation.
#[test]
fn an_upload_cancelled_past_its_window_leaves_no_packet_in_its_lane_and_the_next_one_publishes() {
    fn body(mut scene: Scene<'_, '_>) {
        let object = payload(45_000, 4115);
        let (at, serial, answer) = ready(&mut scene, &object);
        let first = 8192 - answer.offset as usize;
        for index in 0..5 {
            let frame = piece(&mut scene, at, serial, (&object, first), index);
            let taken = base(&put(&mut scene, &frame));
            assert_eq!(taken, Some(index + 1), "fragment {index}");
        }
        assert!(leased(&scene) > 0, "premise: the lane holds packets");
        let stop = scene.frame(PEER, Kind::PutCancel, at, NAME, cancel(serial));
        scene.inject(PEER, &stop);
        scene.turns(20);
        assert_eq!((scene.live(), leased(&scene)), (0, 0));
        assert_eq!(errors(&scene.replies(PEER)), [Status::Cancelled]);
        let next = payload(SMALL, 4116);
        let (at, serial, answer) = ready_from(&mut scene, PEER, request(1, 2), &next);
        let first = 8192 - answer.offset as usize;
        let mut published = 0;
        for index in 0..2 {
            let frame = piece(&mut scene, at, serial, (&next, first), index);
            published += results(&put(&mut scene, &frame));
        }
        scene.turns(10);
        published += results(&scene.replies(PEER));
        assert_eq!((published, leased(&scene)), (1, 0));
        assert_eq!(scene.fetch(NAME), next);
    }
    scene_roomy(OWNER, &PRINCIPALS, body);
    super::put_tests::scene_with(OWNER, &PRINCIPALS, body);
}

/// A PUT DATA frame of the version before this build's, authentic under the peer's key and cut as the READY
/// names, is refused at the version check: the owner counts it dropped for its version, answers nothing and
/// takes no packet. The same fragments under this build's version then publish the object.
#[test]
fn a_fragment_of_the_version_before_is_dropped_at_the_version_check_and_stores_nothing() {
    let version = super::DropReason::Version as usize;
    scene_roomy(OWNER, &PRINCIPALS, |mut scene| {
        let object = payload(SMALL, 4115);
        let (at, serial) = ready_small(&mut scene, &object);
        let (header, body) = piece(&mut scene, at, serial, (&object, 8072), 0);
        let datagram = scene.sealed(PEER, &header, &body, |_| {});
        let before = super::frame_tests::recast_to_version(
            &scene.rings[PEER],
            PeerId(0),
            OWNER.endpoint,
            &datagram,
            Direction::ClientToOwner,
            VERSION - 1,
        );
        let counted = scene.owner.report();
        scene.nets[PEER].borrow_mut().inject(1, &before);
        scene.turns(4);
        let after = scene.owner.report();
        assert_eq!(after.dropped_by[version], counted.dropped_by[version] + 1);
        assert_eq!(scene.replies(PEER), []);
        assert_eq!(leased(&scene), 0);
        assert!(!scene.visible(NAME), "nothing is stored");
        scene.nets[PEER].borrow_mut().inject(1, &datagram);
        scene.turns(4);
        assert_eq!(base(&scene.replies(PEER)), Some(1));
        let frame = piece(&mut scene, at, serial, (&object, 8072), 1);
        let mut published = results(&put(&mut scene, &frame));
        scene.turns(10);
        published += results(&scene.replies(PEER));
        assert_eq!(published, 1);
        assert_eq!(scene.fetch(NAME), object);
    });
}

#[test]
fn verdicts_of_one_upload_that_come_back_crossed_publish_its_object_once() {
    scene_roomy(OWNER, &PRINCIPALS, |mut scene| {
        let object = payload(45_000, 4111);
        let (at, serial, _) = ready(&mut scene, &object);
        HELD_PLACES.with(|held| *held.borrow_mut() = Some(Vec::new()));
        let (mut published, mut bases) = (0, Vec::new());
        for window in [0..4u32, 4..6] {
            let (count, checked) = (window.len(), window.start);
            for index in window {
                let frame = piece(&mut scene, at, serial, (&object, 8056), index);
                let replies = put(&mut scene, &frame);
                let ahead = base(&replies).unwrap_or(checked);
                assert_eq!(
                    ahead, checked,
                    "fragment {index}: the base waits for its check"
                );
                assert_eq!(results(&replies), 0, "fragment {index}");
            }
            HELD_PLACES.with(|held| held.borrow_mut().as_mut().expect("the hold").reverse());
            let settled = scene.owner.settle_held(scene.turn * 100);
            assert_eq!(settled, vec![Some(Ok(())); count]);
            scene.turns(10);
            let replies = scene.replies(PEER);
            assert_eq!(errors(&replies), [], "no fragment ends the upload");
            published += results(&replies);
            bases.push(base(&replies));
        }
        HELD_PLACES.with(|held| *held.borrow_mut() = None);
        assert_eq!(bases[0], Some(4), "the first window's base");
        assert_eq!(published, 1);
        assert_eq!(scene.fetch(NAME), object);
    });
}
