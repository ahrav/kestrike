//! PUT cases over [`scene_roomy`], whose owner's receive pool holds 32 data packets for each PUT of its cap, so
//! its fills take an upload's fragments as device references.
//!
//! The uploading peer builds its frames by hand. Each case states how its expected lengths, offsets and
//! counts were worked.

use super::frame::{Header, Kind, Status};
use super::owner_tests::{OWNER, PRINCIPALS, payload};
use super::put::{RESEND_COMPARISONS, RESEND_DIGESTS};
use super::put_tests::{Scene, prepare, request, scene_roomy};

const PEER: usize = 1;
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
    let header = scene.frame(PEER, Kind::PutData, at, NAME, |header| {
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
    let at = request(1, 1);
    let serial = scene.begin(PEER, at, NAME);
    let len = object.len() as u32;
    let header = scene.frame(
        PEER,
        Kind::PutPrepare,
        at,
        NAME,
        prepare(serial, len, 60_000),
    );
    (at, serial, scene.one(PEER, &header))
}

fn put(scene: &mut Scene<'_, '_>, (header, body): &(Header, Vec<u8>)) -> Vec<Header> {
    scene.inject_edited(PEER, header, body, |_| {});
    scene.turns(4);
    scene.replies(PEER)
}

/// The last PUT ACK's `index` gives the receipt base.
fn base(replies: &[Header]) -> Option<u32> {
    let mut acks = replies.iter().filter(|reply| reply.kind == Kind::PutAck);
    acks.next_back().map(|ack| ack.index)
}

fn leased(scene: &Scene<'_, '_>) -> u32 {
    scene.owner.receive_pool().report().data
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
