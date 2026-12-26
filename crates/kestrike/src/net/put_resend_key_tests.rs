//! The owner compares a resend of a consumed PUT fragment by the fragment's digest under its resend key, the second draw of its start.
//!
//! RESEND-KEY: a resend whose body differs from the consumed fragment's ends the upload `ConflictingData`, also where the two bodies share their length, their crc32c and their digest under the session's data key, which a holder of the peer's key can build.
//!
//! Each second body here is built by `colliding`: the digest and the crc32c are linear in a body's bits at a fixed length, so a set of bit flips that keeps every word of a syndrome is a dependency among the syndrome changes of single flips, found by elimination. The syndromes come from `net::tag_reference` and the bitwise crc32c of `net::frame_reference`.

use crate::storage::device::sim::QuiesceMode;

use super::datagram::HEADER_LEN;
use super::fetch::Outcome;
use super::frame::{Header, Kind, Status};
use super::frame_reference::bitwise_crc32c;
use super::geometry::FRAGMENT_LEN;
use super::owner::DropReason;
use super::owner_tests::{OWNER, PRINCIPALS, entries, payload};
use super::put_tests::{Scene, error, ready_upload, scene};
use super::restart::{MANIFEST, Run, restart_scene};
use super::restart_tests::{kill, relaunch};
use super::tag_reference::{data_key, polyval};

/// The key name `ready_upload` writes.
const NAME: u8 = 5;
/// The peer that uploads.
const PEER: usize = 1;

fn comparisons() -> usize {
    super::put::RESEND_COMPARISONS.with(std::cell::Cell::get)
}

fn acks(replies: &[Header]) -> Vec<(u32, u64, u32)> {
    replies
        .iter()
        .filter(|reply| reply.kind == Kind::PutAck)
        .map(|reply| (reply.index, reply.offset, reply.grant))
        .collect()
}

fn errors(replies: &[Header]) -> Vec<Status> {
    replies.iter().filter_map(error).collect()
}

/// The digest of `body` under the data key of the session `header` names and the body's crc32c: the two words a PUT DATA frame's header and tag hold of its body.
fn session_words(header: &Header, body: &[u8]) -> Vec<u8> {
    let key = data_key(
        entries()[PEER].key,
        OWNER.endpoint,
        header.owner_nonce,
        header.client_nonce,
    );
    let mut words = polyval(key, body).to_vec();
    words.extend_from_slice(&bitwise_crc32c(body).to_be_bytes());
    words
}

/// `body` with a nonzero set of its leading bits flipped that leaves `syndrome` as it was.
fn colliding(body: &[u8], syndrome: &dyn Fn(&[u8]) -> Vec<u8>) -> Vec<u8> {
    let base = syndrome(body);
    let width = 8 * base.len();
    // Each row pairs a syndrome change with the flips that make it, and `pivots` holds one row a leading bit.
    let mut pivots: Vec<Option<(Vec<u8>, Vec<u8>)>> = vec![None; width];
    let free = width + 8;
    assert!(
        free <= 8 * body.len(),
        "premise: the body holds the free bits"
    );
    for bit in 0..free {
        let mut probe = body.to_vec();
        probe[bit / 8] ^= 1 << (bit % 8);
        let mut change: Vec<u8> = (syndrome(&probe).iter().zip(&base))
            .map(|(now, was)| now ^ was)
            .collect();
        let mut flips = vec![0u8; free.div_ceil(8)];
        flips[bit / 8] |= 1 << (bit % 8);
        loop {
            let Some(lead) = (0..width).find(|&at| change[at / 8] >> (at % 8) & 1 == 1) else {
                let mut second = body.to_vec();
                for (byte, flip) in second.iter_mut().zip(&flips) {
                    *byte ^= flip;
                }
                return second;
            };
            let Some((held, made)) = &pivots[lead] else {
                pivots[lead] = Some((change, flips));
                break;
            };
            for (byte, other) in change.iter_mut().zip(held) {
                *byte ^= other;
            }
            for (byte, other) in flips.iter_mut().zip(made) {
                *byte ^= other;
            }
        }
    }
    unreachable!("more flips than syndrome bits hold a dependency")
}

/// The owner has consumed the first `sent` fragments of `object`; a pending write or a fragment still to come keeps the upload live and unpublished.
fn consumed_upload(scene: &mut Scene<'_, '_>, object: &[u8], sent: u32) -> (u64, u64) {
    let (at, serial) = ready_upload(scene, object);
    let count = object.len().div_ceil(FRAGMENT_LEN as usize) as u32;
    for index in 0..sent {
        let (header, body) = scene.fragment(at, serial, object, index);
        scene.inject_edited(PEER, &header, &body, |_| {});
    }
    scene.polls(4);
    let replies = scene.replies(PEER);
    assert_eq!(errors(&replies), [], "premise: {replies:?}");
    assert_eq!(
        acks(&replies).last().copied(),
        Some((sent, 0, count)),
        "premise: the owner consumed {sent} fragments"
    );
    assert_eq!(scene.live(), 1, "premise: the upload lives");
    (at, serial)
}

#[test]
fn a_second_body_of_one_session_digest_and_crc_ends_the_upload_and_the_key_reads_missing() {
    let full = FRAGMENT_LEN as usize;
    for (len, index) in [(3 * full, 1), (2 * full + 100, 2)] {
        scene(&PRINCIPALS, |mut scene| {
            let object = payload(len, 31);
            let (at, serial) = consumed_upload(&mut scene, &object, 3);
            let (header, first) = scene.fragment(at, serial, &object, index);
            let second = colliding(&first, &|body| session_words(&header, body));
            assert_eq!(second.len(), first.len());
            assert_ne!(second, first, "the second body differs");
            assert_eq!(
                scene.sealed(PEER, &header, &second, |_| {}),
                [
                    &scene.sealed(PEER, &header, &first, |_| {})[..HEADER_LEN],
                    &second[..]
                ]
                .concat(),
                "one header and one tag seal the two bodies of fragment {index}"
            );
            let compared = comparisons();
            scene.inject_edited(PEER, &header, &second, |_| {});
            scene.polls(4);
            let replies = scene.replies(PEER);
            assert_eq!(
                errors(&replies),
                [Status::ConflictingData],
                "fragment {index} of {len} bytes: {replies:?}"
            );
            assert_eq!(acks(&replies), [], "the second body is not acknowledged");
            assert_eq!(comparisons(), compared + 1, "one comparison");
            scene.turns(20);
            assert_eq!(scene.live(), 0, "the drain ended");
            assert!(!scene.visible(NAME), "the attempt never published");
            let (outcome, bytes) = scene.read(0, NAME, 0);
            assert_eq!((outcome, bytes), (Some(Outcome::Missing), Vec::new()));
        });
    }
}

#[test]
fn an_equal_resend_is_acknowledged_and_a_body_changed_behind_its_seal_is_dropped() {
    scene(&PRINCIPALS, |mut scene| {
        let object = payload(3 * FRAGMENT_LEN as usize, 32);
        let (at, serial) = consumed_upload(&mut scene, &object, 3);
        let compared = comparisons();
        let (again, body) = scene.fragment(at, serial, &object, 1);
        scene.inject_edited(PEER, &again, &body, |_| {});
        scene.polls(4);
        let replies = scene.replies(PEER);
        assert_eq!(errors(&replies), [], "{replies:?}");
        assert_eq!(
            acks(&replies),
            [(3, 0, 3)],
            "the equal resend repeats the ACK"
        );
        assert_eq!(comparisons(), compared + 1, "one comparison");
        let (changed, body) = scene.fragment(at, serial, &object, 1);
        let mut datagram = scene.sealed(PEER, &changed, &body, |_| {});
        super::auth_tests::crc_preserving_flip(&mut datagram[HEADER_LEN..], 40);
        let crc = crate::storage::Crc32c::detect();
        assert_eq!(
            crc.checksum(&datagram[HEADER_LEN..]),
            crc.checksum(&body),
            "premise: the changed body passes the frame's crc"
        );
        let dropped = scene.owner.report().dropped;
        scene.nets[PEER].borrow_mut().inject(1, &datagram);
        scene.polls(4);
        assert_eq!(
            scene.replies(PEER),
            [],
            "the changed frame is answered nothing"
        );
        assert_eq!(scene.owner.report().dropped, dropped + 1, "and dropped");
        assert_eq!(comparisons(), compared + 1, "ahead of any comparison");
        assert_eq!(scene.live(), 1, "the upload lives");
        scene.turns(20);
        assert_eq!(scene.live(), 0, "the writes ended");
        assert_eq!(scene.fetch(NAME), object);
    });
}

/// `resends` returns fragment 1 of `object` and a copy with one bit flipped.
fn resends(object: &[u8]) -> [Vec<u8>; 2] {
    let full = FRAGMENT_LEN as usize;
    let equal = object[full..2 * full].to_vec();
    let mut changed = equal.clone();
    changed[7] ^= 1;
    [equal, changed]
}

/// Under the peer's current session, the PUT core declines each body from [`resends`] sent as fragment 1 of upload `(at, serial)`, and the owner makes zero comparisons and sends zero acknowledgments.
fn finds_no_attempt(scene: &mut Scene<'_, '_>, (at, serial): (u64, u64), object: &[u8]) {
    let declined =
        |scene: &Scene<'_, '_>| scene.owner.report().dropped_by[DropReason::Declined as usize];
    let compared = comparisons();
    for body in resends(object) {
        let before = declined(scene);
        let (header, _) = scene.fragment(at, serial, object, 1);
        scene.inject_edited(PEER, &header, &body, |_| {});
        scene.polls(4);
        assert_eq!(
            declined(scene),
            before + 1,
            "the frame reached the PUT core, which declined it"
        );
        let replies = scene.replies(PEER);
        assert_eq!(acks(&replies), [], "{replies:?}");
        assert!(
            !errors(&replies).contains(&Status::ConflictingData),
            "{replies:?}"
        );
    }
    assert_eq!(comparisons(), compared, "no resend was compared");
}

#[test]
fn a_replaced_session_s_resends_meet_no_fragment_of_the_attempt_it_ended() {
    scene(&PRINCIPALS, |mut scene| {
        let object = payload(3 * FRAGMENT_LEN as usize, 33);
        let upload = consumed_upload(&mut scene, &object, 2);
        scene.reopen(PEER);
        finds_no_attempt(&mut scene, upload, &object);
        scene.turns(20);
        assert_eq!(scene.live(), 0, "the replaced session's upload ended");
        assert!(!scene.visible(NAME), "and published nothing");
    });
}

#[test]
fn a_relaunched_owner_s_resends_meet_no_fragment_of_the_dead_owner_s_attempt() {
    restart_scene(
        MANIFEST,
        |Run {
             mut scene,
             mut life,
             mut fresh,
             ..
         }| {
            let object = payload(3 * FRAGMENT_LEN as usize, 34);
            let upload = consumed_upload(&mut scene, &object, 2);
            kill(&mut life, scene);
            life.dead_mut(0).dispose(QuiesceMode::AllReturned).unwrap();
            let mut scene = relaunch(&mut life, fresh.remove(0));
            finds_no_attempt(&mut scene, upload, &object);
            assert_eq!(scene.live(), 0, "the new owner holds no upload");
            assert!(!scene.visible(NAME), "and the key is unpublished");
        },
    );
}
