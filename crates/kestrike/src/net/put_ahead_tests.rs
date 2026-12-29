//! An owner whose `PutConfig::ahead` is 1 takes an upload's PREPARE and fragment 0 behind its BEGIN, ahead of PUT READY.
//!
//! Peer 1 uses allocation 0 on both `PUT_AHEAD` frames because it sends PREPARE and fragment 0 before learning the owner's allocation.

use crate::storage::ExtentReservation;
use crate::storage::owner_fixture::TestPlatform;

use super::frame::{Header, Kind, PUT_AHEAD};
use super::owner::{DropReason, OwnerConfig};
use super::owner_tests::{OWNER, PRINCIPALS, payload};
use super::put::{PutConfig, PutReport};
use super::put_tests::{
    Scene, fragmentable_storage, pin_holes, prepare, request, scene_over, scene_with, three_extents,
};

const PEER: usize = 1;
const NAME: u8 = 5;
const DECLINED: usize = DropReason::Declined as usize;

fn acting(run_wait_us: u64) -> OwnerConfig {
    OwnerConfig {
        put: PutConfig {
            ahead: 1,
            run_wait_us,
            ..OWNER.put
        },
        ..OWNER
    }
}

fn set(scene: &mut Scene<'_, '_>, at: u64, object: &[u8]) -> (Header, Header, Header, Vec<u8>) {
    let begin = scene.frame(PEER, Kind::PutBegin, at, NAME, |_| {});
    let lengths = scene.frame(PEER, Kind::PutPrepare, at, NAME, |header| {
        prepare(0, object.len() as u32, 60_000)(header);
        header.flags = PUT_AHEAD;
        header.grant = 1;
    });
    let (data, body) = scene.fragment(at, 0, object, 0);
    let data = Header {
        flags: PUT_AHEAD,
        ..data
    };
    (begin, lengths, data, body)
}

fn kinds(replies: &[Header]) -> Vec<Kind> {
    replies.iter().map(|reply| reply.kind).collect()
}

fn ahead(report: &PutReport) -> (u64, u64, u64, u64) {
    (
        report.ahead_unbegun,
        report.ahead_held,
        report.ahead_dropped,
        report.ahead_returned,
    )
}

#[test]
fn the_three_frames_of_one_batch_publish_the_object() {
    scene_with(acting(OWNER.put.run_wait_us), &PRINCIPALS, |mut scene| {
        let object = payload(1000, 61);
        let at = request(1, 1);
        let (begin, lengths, data, body) = set(&mut scene, at, &object);
        scene.inject(PEER, &begin);
        scene.inject(PEER, &lengths);
        scene.inject_edited(PEER, &data, &body, |_| {});
        scene.turns(12);
        let replies = scene.replies(PEER);
        assert_eq!(
            kinds(&replies),
            [
                Kind::PutAuthority,
                Kind::PutReady,
                Kind::PutAck,
                Kind::PutResult
            ],
            "{replies:?}"
        );
        let (authority, ready, ack) = (replies[0], replies[1], replies[2]);
        assert_ne!(authority.allocation, 0);
        assert_eq!(
            (ready.flags, ready.allocation, ready.offset, ready.grant),
            (PUT_AHEAD, authority.allocation, 0, 1)
        );
        assert_eq!((ack.index, ack.allocation), (1, authority.allocation));
        assert_eq!(ahead(&scene.owner.put_report()), (0, 0, 0, 0));
        assert_eq!(scene.fetch(NAME), object);
    });
}

#[test]
fn a_prepare_ahead_of_its_begin_settles_nothing_and_the_begin_then_begins() {
    scene_with(acting(OWNER.put.run_wait_us), &PRINCIPALS, |mut scene| {
        let object = payload(1000, 62);
        let at = request(1, 1);
        let (begin, lengths, data, body) = set(&mut scene, at, &object);
        let before = scene.owner.report();
        scene.inject(PEER, &lengths);
        scene.inject_edited(PEER, &data, &body, |_| {});
        scene.turns(4);
        let after = scene.owner.report();
        assert_eq!(
            (
                after.dropped - before.dropped,
                after.dropped_by[DECLINED] - before.dropped_by[DECLINED]
            ),
            (2, 2)
        );
        assert_eq!(scene.replies(PEER), [], "no reply");
        assert_eq!(ahead(&scene.owner.put_report()), (1, 0, 1, 0));
        assert_eq!(scene.live(), 0);
        scene.inject(PEER, &begin);
        scene.turns(4);
        let replies = scene.replies(PEER);
        assert_eq!(kinds(&replies), [Kind::PutAuthority], "{replies:?}");
        let (_, lengths, data, body) = set(&mut scene, at, &object);
        scene.inject(PEER, &lengths);
        scene.inject_edited(PEER, &data, &body, |_| {});
        scene.turns(12);
        let replies = scene.replies(PEER);
        assert_eq!(
            kinds(&replies),
            [Kind::PutReady, Kind::PutAck, Kind::PutResult],
            "{replies:?}"
        );
        assert_eq!(scene.fetch(NAME), object);
    });
}

/// Peer 0's three-extent PREPARE waits for a free run on the fragmented volume, so the next one-extent PREPARE queues behind it.
fn queued<'s>(scene: &mut Scene<'s, '_>) -> Vec<ExtentReservation<'s, TestPlatform>> {
    let pins = pin_holes(scene.storage, 8);
    let at = request(1, 1);
    let serial = scene.begin(0, at, 10);
    let waiting = scene.frame(0, Kind::PutPrepare, at, 10, three_extents(serial));
    scene.inject(0, &waiting);
    scene.polls(1);
    assert_eq!(scene.owner.put_report().run_waiters, 1);
    pins
}

#[test]
fn a_fragment_ahead_waits_for_the_grant_and_is_taken_at_it() {
    let config = acting(OWNER.put.run_wait_us);
    scene_over(fragmentable_storage(), config, &PRINCIPALS, |mut scene| {
        let pins = queued(&mut scene);
        let object = payload(1000, 63);
        let at = request(1, 1);
        let (begin, lengths, data, body) = set(&mut scene, at, &object);
        let (_, _, again, _) = set(&mut scene, at, &object);
        let before = scene.owner.report();
        scene.inject(PEER, &begin);
        scene.inject(PEER, &lengths);
        scene.inject_edited(PEER, &data, &body, |_| {});
        scene.inject_edited(PEER, &again, &body, |_| {});
        scene.polls(1);
        let replies = scene.replies(PEER);
        assert_eq!(kinds(&replies), [Kind::PutAuthority], "{replies:?}");
        assert_eq!(scene.owner.put_report().run_waiters, 2, "the PREPARE waits");
        assert_eq!(ahead(&scene.owner.put_report()), (0, 1, 1, 0));
        let after = scene.owner.report();
        assert_eq!(
            (
                after.dropped - before.dropped,
                after.dropped_by[DECLINED] - before.dropped_by[DECLINED]
            ),
            (1, 1),
            "the second copy finds its place taken"
        );
        assert_eq!(scene.owner.receive_pool().report().data, 1);
        scene.turns(12);
        let replies = scene.replies(PEER);
        assert_eq!(
            kinds(&replies),
            [Kind::PutReady, Kind::PutAck, Kind::PutResult],
            "{replies:?}"
        );
        assert_eq!((replies[0].flags, replies[0].offset), (PUT_AHEAD, 0));
        assert_eq!(scene.owner.report().dropped, after.dropped);
        assert_eq!(scene.owner.put_report().published, 1);
        drop(pins);
    });
}

#[test]
fn a_changed_fragment_ahead_is_refused_at_the_grant_and_not_before() {
    let unauthenticated = DropReason::Unauthenticated as usize;
    let config = acting(OWNER.put.run_wait_us);
    scene_over(fragmentable_storage(), config, &PRINCIPALS, |mut scene| {
        let pins = queued(&mut scene);
        let object = payload(1000, 64);
        let at = request(1, 1);
        let (begin, lengths, data, body) = set(&mut scene, at, &object);
        scene.inject(PEER, &begin);
        scene.inject(PEER, &lengths);
        let mut datagram = scene.sealed(PEER, &data, &body, |_| {});
        let last = datagram.len() - 1;
        datagram[last] ^= 1;
        scene.nets[PEER].borrow_mut().inject(1, &datagram);
        let before = scene.owner.report();
        scene.polls(1);
        assert_eq!(ahead(&scene.owner.put_report()), (0, 1, 0, 0));
        assert_eq!(
            scene.owner.report().dropped,
            before.dropped,
            "the changed fragment waits"
        );
        scene.turns(6);
        let after = scene.owner.report();
        assert_eq!(
            (
                after.dropped - before.dropped,
                after.dropped_by[unauthenticated] - before.dropped_by[unauthenticated]
            ),
            (1, 1)
        );
        let replies = scene.replies(PEER);
        assert_eq!(
            kinds(&replies),
            [Kind::PutAuthority, Kind::PutReady],
            "{replies:?}"
        );
        assert_eq!(scene.owner.receive_pool().report().data, 0);
        let serial = replies[0].allocation;
        let (named, body) = scene.fragment(at, serial, &object, 0);
        scene.inject_edited(PEER, &named, &body, |_| {});
        scene.turns(12);
        let replies = scene.replies(PEER);
        assert_eq!(
            kinds(&replies),
            [Kind::PutAck, Kind::PutResult],
            "{replies:?}"
        );
        assert_eq!(scene.owner.put_report().published, 1);
        drop(pins);
    });
}
