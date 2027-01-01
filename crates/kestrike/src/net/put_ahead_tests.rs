//! An owner whose `PutConfig::ahead` is 1 takes an upload's PREPARE and fragment 0 behind its BEGIN, ahead of PUT READY.
//!
//! Peer 1 uses allocation 0 on both `PUT_AHEAD` frames because it sends PREPARE and fragment 0 before learning the owner's allocation.

use std::collections::HashSet;

use crate::sim::round::Actor;
use crate::storage::owner_fixture::TestPlatform;
use crate::storage::{CacheVersion, CommandToken, Crc32c, ExtentReservation, PoolKind, WorkBudget};

use super::adapters::drive;
use super::datagram::HEADER_LEN;
use super::frame::{Header, Kind, PUT_AHEAD, Status, parse};
use super::frame_tests::reseal;
use super::geometry::{FRAGMENT_LEN, FragmentGeometry};
use super::owner::{DropReason, OwnerConfig};
use super::owner_tests::{OWNER, PRINCIPALS, client_config, key, payload};
use super::put::{PutConfig, PutReport};
use super::put_tests::{
    Feeding, LENDING_FRAGMENTS, Scene, error, fenced_coverage, fragmentable_storage,
    lending_storage, pin_holes, prepare, ready_upload_from, request, scene_over, scene_roomy_over,
    scene_with, scene_with_client, three_extents, versions, written_by,
};
use super::put_turn_tests::{THREE, piece, ready};
use super::serve::ServeConfig;
use super::upload::UploadOutcome;

pub(super) const PEER: usize = 1;
pub(super) const NAME: u8 = 5;
const DECLINED: usize = DropReason::Declined as usize;

pub(super) fn acting(run_wait_us: u64) -> OwnerConfig {
    OwnerConfig {
        put: PutConfig {
            ahead: 1,
            run_wait_us,
            ..OWNER.put
        },
        ..OWNER
    }
}

pub(super) fn set(
    scene: &mut Scene<'_, '_>,
    at: u64,
    object: &[u8],
) -> (Header, Header, Header, Vec<u8>) {
    set_of(scene, (PEER, NAME), at, object)
}

pub(super) fn set_of(
    scene: &mut Scene<'_, '_>,
    (peer, name): (usize, u8),
    at: u64,
    object: &[u8],
) -> (Header, Header, Header, Vec<u8>) {
    let begin = scene.frame(peer, Kind::PutBegin, at, name, |_| {});
    let lengths = scene.frame(peer, Kind::PutPrepare, at, name, |header| {
        prepare(0, object.len() as u32, 60_000)(header);
        header.flags = PUT_AHEAD;
        header.grant = 1;
    });
    let (data, body) = scene.fragment_from(peer, at, 0, name, object, 0);
    let data = Header {
        flags: PUT_AHEAD,
        ..data
    };
    (begin, lengths, data, body)
}

pub(super) fn kinds(replies: &[Header]) -> Vec<Kind> {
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
fn a_ready_states_one_more_than_the_session_s_upload_share_in_its_low_byte() {
    let stated = |ahead, ahead_large, slots| {
        let put = PutConfig {
            ahead,
            ahead_large,
            ..OWNER.put
        };
        put.stated_ahead(slots)
    };
    for (ahead, large, slots, word) in [
        (0, 0, 132, 0),
        (1, 0, 132, 1),
        (1, 1, 132, 0x0101),
        (129, 0, 132, 129),
        (129, 1, 132, 0x0181),
        (129, 0, 64, 65),
        (33, 0, 48, 33),
        (33, 0, 32, 33),
        (33, 0, 31, 32),
        (129, 0, 1, 2),
        (2, 0, 5, 2),
        (5, 0, 4, 5),
        (255, 0, 512, 255),
        (301, 0, 512, 255),
        (301, 1, 512, 0x01FF),
    ] {
        assert_eq!(
            stated(ahead, large, slots),
            word,
            "{ahead} and {large} at {slots} slots"
        );
    }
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
        assert_eq!(kinds(&replies), [Kind::PutResult], "{replies:?}");
        assert_ne!(replies[0].allocation, 0);
        assert_eq!(ahead(&scene.owner.put_report()), (0, 0, 0, 0));
        assert_eq!(scene.fetch(NAME), object);
    });
}

#[test]
fn a_lone_fragment_with_one_wrong_tag_writes_nothing_and_its_next_copy_publishes() {
    const HEADER_TAG: usize = HEADER_LEN + 5;
    let unauthenticated = DropReason::Unauthenticated as usize;
    for (byte, answered) in [(Some(HEADER_TAG), &[][..]), (None, &[Kind::PutReady][..])] {
        scene_with(acting(OWNER.put.run_wait_us), &PRINCIPALS, |mut scene| {
            let object = payload(1000, 67);
            let at = request(1, 1);
            let (begin, lengths, data, body) = set(&mut scene, at, &object);
            let (_, _, again, _) = set(&mut scene, at, &object);
            let mut datagram = scene.sealed(PEER, &data, &body, |_| {});
            let byte = byte.unwrap_or(datagram.len() - 1);
            datagram[byte] ^= 1;
            let before = scene.owner.report();
            let writes = scene.owner.volume_report().writes_submitted;
            scene.inject(PEER, &begin);
            scene.inject(PEER, &lengths);
            scene.nets[PEER].borrow_mut().inject(1, &datagram);
            scene.polls(1);
            let after = scene.owner.report();
            assert_eq!(
                (
                    after.dropped - before.dropped,
                    after.dropped_by[unauthenticated] - before.dropped_by[unauthenticated]
                ),
                (1, 1),
                "byte {byte}"
            );
            assert_eq!(kinds(&scene.replies(PEER)), answered, "byte {byte}");
            assert_eq!(scene.owner.receive_pool().report().data, 0, "byte {byte}");
            scene.polls(4);
            assert_eq!(
                scene.owner.volume_report().writes_submitted,
                writes,
                "byte {byte}"
            );
            assert_eq!(scene.live(), 1, "byte {byte}: the upload goes on");
            scene.inject_edited(PEER, &again, &body, |_| {});
            scene.turns(12);
            assert_eq!(scene.owner.put_report().published, 1, "byte {byte}");
            assert_eq!(scene.fetch(NAME), object, "byte {byte}");
        });
    }
}

#[test]
fn a_lone_fragment_twice_in_one_batch_is_taken_once_and_its_copy_is_dropped_at_the_session() {
    let session = DropReason::Session as usize;
    scene_with(acting(OWNER.put.run_wait_us), &PRINCIPALS, |mut scene| {
        let object = payload(1000, 68);
        let at = request(1, 1);
        let (begin, lengths, data, body) = set(&mut scene, at, &object);
        let (_, _, again, _) = set(&mut scene, at, &object);
        let datagram = scene.sealed(PEER, &data, &body, |_| {});
        let before = scene.owner.report();
        scene.inject(PEER, &begin);
        scene.inject(PEER, &lengths);
        scene.polls(1);
        for _ in 0..2 {
            scene.nets[PEER].borrow_mut().inject(1, &datagram);
        }
        scene.inject_edited(PEER, &again, &body, |_| {});
        scene.turns(12);
        let after = scene.owner.report();
        assert_eq!(
            (
                after.dropped - before.dropped,
                after.dropped_by[session] - before.dropped_by[session]
            ),
            (1, 1)
        );
        let replies = scene.replies(PEER);
        assert_eq!(kinds(&replies), [Kind::PutResult], "{replies:?}");
        assert_eq!(scene.fetch(NAME), object);
    });
}

#[test]
fn a_lone_fragment_held_while_its_session_is_replaced_writes_nothing() {
    let session = DropReason::Session as usize;
    let config = four_uploads(OWNER.put.run_wait_us);
    scene_over(
        lending_storage(6, 4, 6),
        config,
        &PRINCIPALS,
        |mut scene| {
            let held = hold_each_write_command(&mut scene);
            let object = payload(1000, 69);
            let at = request(1, 1);
            let (begin, lengths, data, body) = set(&mut scene, at, &object);
            let (_, _, late, _) = set(&mut scene, at, &object);
            let late = scene.sealed(PEER, &late, &body, |_| {});
            let leases = scene.owner.receive_pool().report().data;
            scene.inject(PEER, &begin);
            scene.inject(PEER, &lengths);
            scene.inject_edited(PEER, &data, &body, |_| {});
            scene.polls(1);
            assert_eq!(ahead(&scene.owner.put_report()), (0, 1, 0, 0));
            assert_eq!(scene.owner.receive_pool().report().data, leases + 1);
            scene.reopen(PEER);
            assert_eq!(scene.live(), 1, "peer 0's upload alone");
            assert_eq!(scene.owner.receive_pool().report().data, leases);
            let before = scene.owner.report().dropped_by[session];
            scene.nets[PEER].borrow_mut().inject(1, &late);
            for command in held {
                scene.control.release(command);
            }
            scene.turns(12);
            assert_eq!(scene.owner.report().dropped_by[session] - before, 1);
            assert_eq!(scene.owner.put_report().published, 0);
            assert!(!scene.visible(NAME));
        },
    );
}

#[test]
fn a_prepare_that_comes_again_behind_a_fragment_taken_ahead_draws_ready_and_then_the_ack() {
    scene_with(acting(OWNER.put.run_wait_us), &PRINCIPALS, |mut scene| {
        let object = payload(1000, 74);
        let at = request(1, 1);
        let (begin, lengths, data, body) = set(&mut scene, at, &object);
        scene.inject(PEER, &begin);
        scene.inject(PEER, &lengths);
        scene.inject_edited(PEER, &data, &body, |_| {});
        scene.polls(16);
        let first = scene.replies(PEER);
        assert_eq!(
            kinds(&first),
            [Kind::PutReady, Kind::PutAck],
            "premise: the fragment is taken and acknowledged, and the upload is open: {first:?}"
        );
        let (_, again, _, _) = set(&mut scene, at, &object);
        scene.inject(PEER, &again);
        scene.polls(1);
        let replies = scene.replies(PEER);
        assert_eq!(
            kinds(&replies),
            [Kind::PutReady, Kind::PutAck],
            "a client that lost the READY reads the cut and then the receipt: {replies:?}"
        );
        let (ready, ack) = (replies[0], replies[1]);
        assert_eq!(
            (ready.flags, ready.allocation, ready.grant),
            (PUT_AHEAD, first[0].allocation, 1)
        );
        assert_eq!((ack.index, ack.allocation), (1, first[0].allocation));
        scene.turns(12);
        assert_eq!(scene.owner.put_report().published, 1);
        assert_eq!(scene.fetch(NAME), object);
    });
}

fn three_uploads_behind_a_long_fragment(named: [bool; 2]) {
    let config = OwnerConfig {
        batch: 16,
        put: PutConfig {
            ahead: 1,
            copy_bytes: 17 * FRAGMENT_LEN as usize,
            ..THREE.put
        },
        ..THREE
    };
    let storage = lending_storage(6, 4, 6);
    scene_roomy_over(storage, config, &PRINCIPALS, |mut scene| {
        let long = payload(45_000, 4320);
        let (upload, count) = ready(&mut scene, 0, request(0, 1), 5, &long);
        let uploads = [(0, 1, 6), (1, 0, 7), (1, 1, 8)];
        let serials = uploads.map(|(peer, slot, name)| match named[0] {
            true => scene.begin(peer, request(slot, 1), name),
            false => 0,
        });
        let dropped = scene.owner.report().dropped;
        let long_fragment = |scene: &mut Scene<'_, '_>, index| {
            let (header, body) = piece(scene, upload, &long, index);
            scene.inject_edited(0, &header, &body, |_| {});
        };
        long_fragment(&mut scene, 0);
        let object = |name: u8| payload(1000, u64::from(name));
        for ((peer, slot, name), serial) in uploads.into_iter().zip(serials) {
            let at = request(slot, 1);
            let (begin, lengths, data, body) = set_of(&mut scene, (peer, name), at, &object(name));
            let [lengths, data] = [(lengths, named[0]), (data, named[1])].map(|(header, named)| {
                let (flags, allocation) = if named { (0, serial) } else { (PUT_AHEAD, 0) };
                Header {
                    flags,
                    allocation,
                    ..header
                }
            });
            if !named[0] {
                scene.inject(peer, &begin);
            }
            scene.inject(peer, &lengths);
            if peer == 0 {
                long_fragment(&mut scene, 1);
            }
            scene.inject_edited(peer, &data, &body, |_| {});
        }
        scene.turns(4);
        for index in 2..count {
            long_fragment(&mut scene, index);
            scene.turns(2);
        }
        scene.turns(12);
        assert_eq!(scene.owner.report().dropped, dropped);
        assert_eq!(ahead(&scene.owner.put_report()), (0, 0, 0, 0));
        assert_eq!(scene.owner.put_report().published, 4);
        scene.reopen(0);
        assert_eq!(scene.fetch(5), long);
        for (_, _, name) in uploads {
            assert_eq!(scene.fetch(name), object(name));
        }
    });
}

#[test]
fn three_uploads_whose_three_frames_stand_behind_a_long_fragment_in_one_batch_drop_no_frame() {
    three_uploads_behind_a_long_fragment([false, false]);
}

#[test]
fn three_uploads_whose_prepare_and_fragment_name_the_serial_between_long_fragments_drop_no_frame() {
    three_uploads_behind_a_long_fragment([true, true]);
}

#[test]
fn three_uploads_whose_prepare_names_the_serial_ahead_of_a_flagged_fragment_drop_no_frame() {
    three_uploads_behind_a_long_fragment([true, false]);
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
        assert_eq!(kinds(&replies), [Kind::PutResult], "{replies:?}");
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
        assert_eq!(kinds(&replies), [Kind::PutResult], "{replies:?}");
        assert_eq!(scene.owner.report().dropped, after.dropped);
        assert_eq!(scene.owner.put_report().published, 1);
        drop(pins);
    });
}

#[test]
fn a_second_flagged_prepare_of_other_lengths_is_refused_and_the_first_one_s_grant_takes_the_held_fragment()
 {
    let config = acting(OWNER.put.run_wait_us);
    scene_over(fragmentable_storage(), config, &PRINCIPALS, |mut scene| {
        let pins = queued(&mut scene);
        let object = payload(1000, 75);
        let at = request(1, 1);
        let (begin, lengths, data, body) = set(&mut scene, at, &object);
        scene.inject(PEER, &begin);
        scene.inject(PEER, &lengths);
        scene.inject_edited(PEER, &data, &body, |_| {});
        scene.polls(1);
        let replies = scene.replies(PEER);
        assert_eq!(kinds(&replies), [Kind::PutAuthority], "{replies:?}");
        assert_eq!(
            ahead(&scene.owner.put_report()),
            (0, 1, 0, 0),
            "premise: the fragment is held behind the first PREPARE"
        );
        let other = scene.frame(PEER, Kind::PutPrepare, at, NAME, |header| {
            prepare(0, object.len() as u32 + 1, 60_000)(header);
            header.flags = PUT_AHEAD;
            header.grant = 1;
        });
        scene.inject(PEER, &other);
        scene.turns(12);
        let replies = scene.replies(PEER);
        assert_eq!(
            replies.first().and_then(error),
            Some(Status::ConflictingRequest),
            "the PREPARE of other lengths is refused by name: {replies:?}"
        );
        assert_eq!(
            kinds(&replies[1..]),
            [Kind::PutResult],
            "the upload that the first PREPARE's grant carries draws its result alone: {replies:?}"
        );
        let put = scene.owner.put_report();
        assert_eq!(
            (ahead(&put), put.published),
            ((0, 1, 0, 0), 1),
            "the fragment held behind the first PREPARE is the one taken"
        );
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

/// Resealing the header CRC lets the owner classify each mutation with the original authentication tag. The tuple counts `Malformed` drops first and `Unauthenticated` drops second.
fn altered(
    scene: &mut Scene<'_, '_>,
    datagram: &[u8],
    places: impl Iterator<Item = usize>,
) -> (u64, u64) {
    let [malformed, unauthenticated] =
        [DropReason::Malformed, DropReason::Unauthenticated].map(|reason| reason as usize);
    let before = scene.owner.report();
    let (mut sent, mut taken) = (0, Vec::new());
    for at in places {
        for bit in 0..8 {
            let mut changed = datagram.to_vec();
            changed[at] ^= 1 << bit;
            reseal(&mut changed[..HEADER_LEN]);
            let handled = scene.owner.report().handled;
            scene.nets[PEER].borrow_mut().inject(1, &changed);
            scene.polls(1);
            sent += 1;
            if scene.owner.report().handled != handled {
                taken.push((at, bit));
            }
        }
    }
    let after = scene.owner.report();
    assert_eq!(taken, [], "no altered frame is taken");
    assert_eq!(after.dropped - before.dropped, sent);
    (
        after.dropped_by[malformed] - before.dropped_by[malformed],
        after.dropped_by[unauthenticated] - before.dropped_by[unauthenticated],
    )
}

#[test]
fn each_altered_bit_of_a_prepare_s_places_and_of_a_fragment_s_header_is_refused() {
    scene_with(acting(OWNER.put.run_wait_us), &PRINCIPALS, |mut scene| {
        let object = payload(1000, 66);
        let at = request(1, 1);
        let (begin, lengths, data, body) = set(&mut scene, at, &object);
        scene.inject(PEER, &begin);
        scene.turns(4);
        assert_eq!(kinds(&scene.replies(PEER)), [Kind::PutAuthority]);
        let prepare = scene.sealed(PEER, &lengths, &[], |_| {});
        assert_eq!(
            altered(&mut scene, &prepare, 11..12),
            (8, 0),
            "flags: a cleared flag leaves an empty allocation, and each other bit is no flag"
        );
        assert_eq!(
            altered(&mut scene, &prepare, 72..80),
            (64, 0),
            "allocation: each bit stands beside the flag"
        );
        assert_eq!(
            altered(&mut scene, &prepare, 104..112),
            (51, 13),
            "offset: a cut of 1 to 4,096 bytes leaves 1,000 bytes in one fragment"
        );
        assert_eq!(
            altered(&mut scene, &prepare, 116..120),
            (31, 1),
            "grant: zero is canonical, and each other value is above the count of one"
        );
        assert_eq!(scene.replies(PEER), [], "no altered PREPARE is answered");
        scene.nets[PEER].borrow_mut().inject(1, &prepare);
        scene.turns(16);
        let replies = scene.replies(PEER);
        assert_eq!(kinds(&replies), [Kind::PutReady], "{replies:?}");
        assert_eq!(replies[0].flags, PUT_AHEAD);
        let fragment = scene.sealed(PEER, &data, &body, |_| {});
        let places = (0..128).chain(164..176);
        let (malformed, unauthenticated) = altered(&mut scene, &fragment, places);
        assert_eq!(
            malformed + unauthenticated,
            140 * 8 - 16,
            "each bit outside the key, the version and the header crc: {malformed} malformed"
        );
        assert_eq!(ahead(&scene.owner.put_report()), (0, 0, 0, 0));
        assert_eq!(
            altered(&mut scene, &fragment, 128..160),
            (0, 0),
            "the key lies under the frame's tag alone"
        );
        assert_eq!(
            ahead(&scene.owner.put_report()),
            (0, 0, 256, 0),
            "the claim compares the key and drops each altered one"
        );
        assert_eq!(scene.owner.receive_pool().report().data, 0);
        assert_eq!(
            scene.replies(PEER),
            [],
            "no altered fragment is acknowledged"
        );
        scene.nets[PEER].borrow_mut().inject(1, &fragment);
        scene.turns(12);
        let replies = scene.replies(PEER);
        assert_eq!(
            kinds(&replies),
            [Kind::PutAck, Kind::PutResult],
            "{replies:?}"
        );
        assert_eq!(scene.fetch(NAME), object);
    });
}

#[derive(Debug, PartialEq, Eq)]
struct Fill {
    turns: u64,
    received: u64,
    sent: u64,
}

fn fill(ahead: u32) -> Fill {
    fill_of(PutConfig { ahead, ..OWNER.put }, 1000)
}

fn fill_of(put: PutConfig, len: usize) -> Fill {
    let config = OwnerConfig { put, ..OWNER };
    let mut shown = None;
    scene_with(config, &PRINCIPALS, |mut scene| {
        let object = payload(len, 67);
        let (before, start) = (scene.owner.report(), scene.turn);
        let client = &mut scene.clients[0];
        let id = client
            .put(key(NAME), CacheVersion(0), start * 100, 30_000_000)
            .unwrap();
        let (total, mut supplied) = (len as u64, 0);
        while scene.clients[0].put_outcome(id).is_none() {
            assert!(scene.turn - start < 400, "the upload ends");
            let client = &mut scene.clients[0];
            let prepared = client.prepare(id, 0, len as u32, 60_000).is_ok();
            if let Some(first) = client.put_first(id).filter(|_| prepared) {
                while u64::from(supplied) < FragmentGeometry::cut_fragments(first, total) {
                    let range = FragmentGeometry::cut_fragment(first, supplied, total);
                    let piece = &object[range.start as usize..range.end as usize];
                    if client.supply(id, supplied, piece).is_err() {
                        break;
                    }
                    supplied += 1;
                }
            }
            drive(&mut scene, 1);
        }
        let outcome = scene.clients[0].put_outcome(id);
        assert_eq!(outcome, Some(UploadOutcome::Published));
        let after = scene.owner.report();
        shown = Some(Fill {
            turns: scene.turn - start,
            received: after.received - before.received,
            sent: after.sent - before.sent,
        });
        assert_eq!(scene.owner.put_report().ahead_dropped, 0);
        drive(&mut scene, 2);
        assert!(scene.clients[0].retire(id));
        assert_eq!(scene.fetch(NAME), object);
    });
    shown.expect("the scene ran")
}

#[test]
fn a_fill_of_1000_bytes_whose_begin_was_lost_publishes_from_its_first_repeat() {
    let config = acting(OWNER.put.run_wait_us);
    scene_with_client(config, client_config(0), 8, &PRINCIPALS, |mut scene| {
        let (object, crc) = (payload(1000, 67), Crc32c::detect());
        let start = scene.turn;
        let client = &mut scene.clients[0];
        let id = client.put(key(NAME), CacheVersion(0), start * 100, 1_000_000);
        let id = id.expect("an active session");
        assert_eq!(client.prepare(id, 0, 1000, 60_000), Ok(()));
        assert_eq!(client.supply(id, 0, &object), Ok(1000));
        let (mut left, mut seen) = (Vec::new(), HashSet::new());
        let outcome = loop {
            assert!(scene.turn < start + 200, "the upload ends: {left:?}");
            scene.turn_with(&mut [(Actor::Client(0), &mut |clients, nets, now| {
                let _ = clients[0].poll(now);
                nets[0].borrow_mut().retain(1, |bytes| {
                    let frame = parse(crc, bytes, false).expect("the client's frame");
                    let header = frame.header();
                    if !header.kind.is_put() || !seen.insert(header.sequence) {
                        return true;
                    }
                    left.push((header.kind, header.flags));
                    left.len() > 1
                });
            })]);
            if let Some(outcome) = scene.clients[0].put_outcome(id) {
                break outcome;
            }
        };
        assert_eq!(outcome, UploadOutcome::Published, "{left:?}");
        let flight = [
            (Kind::PutBegin, 0),
            (Kind::PutPrepare, PUT_AHEAD),
            (Kind::PutData, PUT_AHEAD),
        ];
        assert_eq!(left, [flight, flight].concat());
        assert!(scene.clients[0].retire(id));
        assert_eq!(scene.fetch(NAME), object);
    });
}

#[test]
fn a_fill_of_1000_bytes_draws_one_datagram_and_takes_fewer_turns_with_its_bytes_ahead() {
    let (ahead, today) = (fill(1), fill(0));
    assert_eq!((ahead.received, ahead.sent), (3, 1), "{ahead:?}");
    assert_eq!((today.received, today.sent), (3, 4), "{today:?}");
    assert_eq!((ahead.turns, today.turns), (3, 7));
}

#[test]
fn a_cancel_returns_the_held_fragment_and_a_fragment_behind_it_finds_no_upload() {
    let config = acting(OWNER.put.run_wait_us);
    scene_over(fragmentable_storage(), config, &PRINCIPALS, |mut scene| {
        let pins = queued(&mut scene);
        let object = payload(1000, 68);
        let at = request(1, 1);
        let (begin, lengths, data, body) = set(&mut scene, at, &object);
        let cancelled = scene.frame(PEER, Kind::PutCancel, at, NAME, |header| {
            header.allocation = 0;
        });
        let (_, _, again, _) = set(&mut scene, at, &object);
        scene.inject(PEER, &begin);
        scene.inject(PEER, &lengths);
        scene.inject_edited(PEER, &data, &body, |_| {});
        scene.polls(1);
        assert_eq!(ahead(&scene.owner.put_report()), (0, 1, 0, 0));
        assert_eq!(scene.owner.receive_pool().report().data, 1);
        scene.inject(PEER, &cancelled);
        scene.polls(1);
        let replies = scene.replies(PEER);
        assert_eq!(
            kinds(&replies),
            [Kind::PutAuthority, Kind::PutError],
            "{replies:?}"
        );
        assert_eq!(error(&replies[1]), Some(Status::Cancelled));
        assert_eq!(ahead(&scene.owner.put_report()), (0, 1, 0, 0));
        assert_eq!(scene.owner.receive_pool().report().data, 0);
        let before = scene.owner.report();
        scene.inject_edited(PEER, &again, &body, |_| {});
        scene.turns(4);
        let after = scene.owner.report();
        assert_eq!(
            after.dropped_by[DECLINED] - before.dropped_by[DECLINED],
            1,
            "the fragment behind the CANCEL names no live upload"
        );
        assert_eq!(ahead(&scene.owner.put_report()), (0, 1, 1, 0));
        assert_eq!(scene.owner.receive_pool().report().data, 0);
        assert_eq!(scene.owner.put_report().published, 0);
        drop(pins);
    });
}

#[test]
fn a_prepare_of_two_fragments_opens_no_hold_at_a_grant_of_one_or_of_two() {
    for grant in [1, 2] {
        let config = acting(OWNER.put.run_wait_us);
        scene_over(fragmentable_storage(), config, &PRINCIPALS, |mut scene| {
            let pins = queued(&mut scene);
            let object = payload(FRAGMENT_LEN as usize + 1000, 69);
            let at = request(1, 1);
            let begin = scene.frame(PEER, Kind::PutBegin, at, NAME, |_| {});
            let lengths = scene.frame(PEER, Kind::PutPrepare, at, NAME, |header| {
                prepare(0, object.len() as u32, 60_000)(header);
                header.flags = PUT_AHEAD;
                header.grant = grant;
            });
            scene.inject(PEER, &begin);
            scene.inject(PEER, &lengths);
            for index in 0..2 {
                let (data, body) = scene.fragment(at, 0, &object, index);
                let flagged = Header {
                    flags: PUT_AHEAD,
                    ..data
                };
                scene.inject_edited(PEER, &flagged, &body, |_| {});
            }
            scene.polls(1);
            assert_eq!(
                ahead(&scene.owner.put_report()),
                (0, 0, 2, 0),
                "grant {grant}: neither fragment waits"
            );
            assert_eq!(scene.owner.receive_pool().report().data, 0);
            scene.turns(6);
            let replies = scene.replies(PEER);
            assert_eq!(
                kinds(&replies),
                [Kind::PutAuthority, Kind::PutReady],
                "{replies:?}"
            );
            assert_eq!((replies[1].flags, replies[1].grant), (0, 2));
            let serial = replies[0].allocation;
            for index in 0..2 {
                let (data, body) = scene.fragment(at, serial, &object, index);
                scene.inject_edited(PEER, &data, &body, |_| {});
            }
            scene.turns(12);
            let last = scene.replies(PEER).last().map(|reply| reply.kind);
            assert_eq!(last, Some(Kind::PutResult));
            drop(pins);
        });
    }
}

#[test]
fn the_hold_ends_at_run_wait_us_and_ready_then_leaves_without_the_flag() {
    const WAIT_US: u64 = 2_000;
    scene_with(acting(WAIT_US), &PRINCIPALS, |mut scene| {
        let buffers = scene.buffers.expect("the owner's buffer arena");
        let all = buffers.report(PoolKind::ReceiveWrite).count;
        let kept: Vec<_> = (0..all)
            .map(|_| buffers.acquire(PoolKind::ReceiveWrite).expect("a buffer"))
            .collect();
        let object = payload(1000, 70);
        let at = request(1, 1);
        let (begin, lengths, data, body) = set(&mut scene, at, &object);
        scene.inject(PEER, &begin);
        scene.inject(PEER, &lengths);
        scene.inject_edited(PEER, &data, &body, |_| {});
        scene.turns(4);
        let replies = scene.replies(PEER);
        assert_eq!(kinds(&replies), [Kind::PutAuthority], "{replies:?}");
        let serial = replies[0].allocation;
        assert_eq!(ahead(&scene.owner.put_report()), (0, 1, 0, 0));
        assert_eq!(scene.owner.receive_pool().report().data, 1);
        let (received, begun) = (
            scene.owner.report().received,
            scene.owner.put_report().begun,
        );
        assert_eq!(scene.fetch(1), payload(1000, 1), "another session's GET");
        let now = scene.turn * 100;
        let other = scene.clients[0]
            .put(key(6), CacheVersion(0), now, 30_000_000)
            .unwrap();
        drive(&mut scene, 4);
        assert_eq!(scene.owner.put_report().begun, begun + 1);
        assert!(scene.owner.report().received > received);
        scene.clients[0].cancel(other);
        drive(&mut scene, WAIT_US / 100);
        assert_eq!(
            ahead(&scene.owner.put_report()),
            (0, 1, 0, 1),
            "the bound returns the fragment"
        );
        assert_eq!(scene.owner.receive_pool().report().data, 0);
        assert_eq!(scene.replies(PEER), [], "the upload stands");
        drop(kept);
        scene.turns(6);
        let replies = scene.replies(PEER);
        assert_eq!(kinds(&replies), [Kind::PutReady], "{replies:?}");
        assert_eq!((replies[0].flags, replies[0].offset), (0, 0));
        let (_, _, late, _) = set(&mut scene, at, &object);
        scene.inject_edited(PEER, &late, &body, |_| {});
        scene.turns(4);
        assert_eq!(ahead(&scene.owner.put_report()), (0, 1, 1, 1));
        assert_eq!(
            scene.replies(PEER),
            [],
            "a flagged fragment behind READY is dropped"
        );
        let (named, body) = scene.fragment(at, serial, &object, 0);
        scene.inject_edited(PEER, &named, &body, |_| {});
        scene.turns(12);
        let replies = scene.replies(PEER);
        assert_eq!(
            kinds(&replies),
            [Kind::PutAck, Kind::PutResult],
            "{replies:?}"
        );
        assert!(scene.visible(NAME));
    });
}

#[test]
fn each_of_three_holds_ends_in_the_turn_that_its_own_wait_ends() {
    const WAIT_US: u64 = 2_000;
    let config = OwnerConfig {
        put: PutConfig {
            ahead: 1,
            run_wait_us: WAIT_US,
            ..THREE.put
        },
        ..THREE
    };
    let storage = lending_storage(6, 4, 6);
    scene_roomy_over(storage, config, &PRINCIPALS, |mut scene| {
        let buffers = scene.buffers.expect("the owner's buffer arena");
        let all = buffers.report(PoolKind::ReceiveWrite).count;
        let kept: Vec<_> = (0..all)
            .map(|_| buffers.acquire(PoolKind::ReceiveWrite).expect("a buffer"))
            .collect();
        let sets = [(0, 1, 6), (1, 0, 7), (1, 1, 8)].map(|(peer, slot, name)| {
            let object = payload(1000, u64::from(name));
            let frames = set_of(&mut scene, (peer, name), request(slot, 1), &object);
            scene.inject(peer, &frames.0);
            (peer, frames)
        });
        scene.turns(2);
        assert_eq!(scene.owner.put_report().begun, 3, "premise");
        let mut ends = Vec::new();
        for (held, uploads) in [(1, 2..3), (3, 0..2)] {
            for (peer, (_, lengths, data, body)) in &sets[uploads] {
                scene.inject(*peer, lengths);
                scene.inject_edited(*peer, data, body, |_| {});
            }
            while scene.owner.put_report().ahead_held < held {
                scene.turns(1);
            }
            ends.resize(held as usize, scene.turn + WAIT_US / 100);
            scene.turns(3);
        }
        assert!(ends[0] < ends[1] && ends[1] == ends[2], "premise: {ends:?}");
        while scene.turn < ends[2] + 2 {
            scene.turns(1);
            let ended = ends.iter().filter(|end| **end <= scene.turn).count() as u64;
            assert_eq!(
                scene.owner.put_report().ahead_returned,
                ended,
                "turn {} of {ends:?}",
                scene.turn
            );
        }
        drop(kept);
    });
}

fn four_uploads(run_wait_us: u64) -> OwnerConfig {
    let base = acting(run_wait_us);
    OwnerConfig {
        request_slots: 6,
        peer_requests: 3,
        serve: ServeConfig {
            slots: 6,
            ..base.serve
        },
        put: PutConfig {
            puts: 4,
            peer_puts: 2,
            ..base.put
        },
        ..base
    }
}

/// Peer 0's upload fills the available volume write slots. The device defers each command's response until the caller releases the corresponding token.
fn hold_each_write_command(scene: &mut Scene<'_, '_>) -> Vec<CommandToken> {
    let room = scene.owner.volume_write_room();
    let large = payload(LENDING_FRAGMENTS * FRAGMENT_LEN as usize, 31);
    let busy = request(1, 1);
    let lender = ready_upload_from(scene, 0, busy, 10, &large);
    let mut lending = Feeding::new(0, busy, (lender, 10), &large);
    lending.fill_to(scene, room);
    lending.feed(scene, 4);
    let held: Vec<_> = (written_by(scene, lender).iter())
        .map(|command| CommandToken::from_raw(command.token))
        .collect();
    assert_eq!(
        (held.len(), scene.owner.volume_write_room()),
        (room, 0),
        "premise: peer 0's upload holds each write command the volume admits"
    );
    for command in &held {
        scene.control.hold(*command);
    }
    held
}

#[test]
fn a_hold_behind_write_commands_no_device_answers_ends_at_run_wait_us_and_the_upload_publishes_behind_them()
 {
    const WAIT_US: u64 = 2_000;
    scene_over(
        lending_storage(6, 4, 6),
        four_uploads(WAIT_US),
        &PRINCIPALS,
        |mut scene| {
            let held = hold_each_write_command(&mut scene);
            let object = payload(1000, 72);
            let at = request(1, 1);
            let (begin, lengths, data, body) = set(&mut scene, at, &object);
            let _ = scene.replies(PEER);
            scene.inject(PEER, &begin);
            scene.inject(PEER, &lengths);
            scene.inject_edited(PEER, &data, &body, |_| {});
            scene.polls(4);
            let replies = scene.replies(PEER);
            assert_eq!(kinds(&replies), [Kind::PutAuthority], "{replies:?}");
            let serial = replies[0].allocation;
            assert_eq!(ahead(&scene.owner.put_report()), (0, 1, 0, 0));
            assert_eq!(scene.owner.put_report().run_waiters, 0);
            scene.polls(WAIT_US / 100);
            assert_eq!(
                ahead(&scene.owner.put_report()),
                (0, 1, 0, 1),
                "the bound returns the fragment"
            );
            assert_eq!(scene.replies(PEER), [], "the upload stands");
            for command in held {
                scene.control.release(command);
            }
            scene.turns(6);
            let replies = scene.replies(PEER);
            assert_eq!(kinds(&replies), [Kind::PutReady], "{replies:?}");
            assert_eq!((replies[0].flags, replies[0].offset), (0, 0));
            let (named, body) = scene.fragment(at, serial, &object, 0);
            scene.inject_edited(PEER, &named, &body, |_| {});
            scene.turns(12);
            let last = scene.replies(PEER).last().map(|reply| reply.kind);
            assert_eq!(last, Some(Kind::PutResult));
            assert!(scene.visible(NAME));
        },
    );
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum Way {
    Admitted,
    Refused,
    Cancelled,
    Expired,
    FalseTag,
    Published,
}

fn orders(count: usize) -> Vec<Vec<usize>> {
    if count == 0 {
        return vec![Vec::new()];
    }
    let mut all = Vec::new();
    for shorter in orders(count - 1) {
        for at in 0..count {
            let mut order = shorter.clone();
            order.insert(at, count - 1);
            all.push(order);
        }
    }
    all
}

fn recorded(scene: &mut Scene<'_, '_>, way: Way) -> [(Header, Vec<u8>); 3] {
    let at = request(1, 1);
    let object = payload(1000, 72);
    let other = (way == Way::Refused).then(|| scene.begin(PEER, request(0, 1), NAME));
    let begin = scene.frame(PEER, Kind::PutBegin, at, NAME, |header| {
        header.remaining_ms = 10;
    });
    let (_, lengths, data, body) = set(scene, at, &object);
    scene.inject(PEER, &begin);
    if matches!(
        way,
        Way::Cancelled | Way::Expired | Way::FalseTag | Way::Published
    ) {
        scene.inject(PEER, &lengths);
    }
    if way == Way::Published {
        scene.inject_edited(PEER, &data, &body, |_| {});
    }
    let unauthenticated = DropReason::Unauthenticated as usize;
    let refused = scene.owner.report().dropped_by[unauthenticated];
    if way == Way::FalseTag {
        let mut datagram = scene.sealed(PEER, &data, &body, |_| {});
        let last = datagram.len() - 1;
        datagram[last] ^= 1;
        scene.nets[PEER].borrow_mut().inject(1, &datagram);
    }
    scene.turns(16);
    let replies = scene.replies(PEER);
    let last = replies.last().expect("the BEGIN's answer");
    match way {
        Way::Admitted => assert_eq!(kinds(&replies), [Kind::PutAuthority]),
        Way::Refused => {
            assert!(error(last).is_some(), "{replies:?}");
            let serial = other.expect("the upload that holds the key");
            let ended = scene.frame(PEER, Kind::PutCancel, request(0, 1), NAME, |header| {
                header.allocation = serial;
            });
            assert_eq!(error(&scene.one(PEER, &ended)), Some(Status::Cancelled));
        }
        Way::Cancelled => {
            assert_eq!((last.kind, last.flags), (Kind::PutReady, PUT_AHEAD));
            let ended = scene.frame(PEER, Kind::PutCancel, at, NAME, |header| {
                header.allocation = last.allocation;
            });
            assert_eq!(error(&scene.one(PEER, &ended)), Some(Status::Cancelled));
        }
        Way::Expired | Way::FalseTag => {
            assert_eq!((last.kind, last.flags), (Kind::PutReady, PUT_AHEAD));
            assert_eq!(
                scene.owner.report().dropped_by[unauthenticated] - refused,
                u64::from(way == Way::FalseTag),
                "{way:?}: the fragment whose body changed is refused under its tag"
            );
            scene.turns(120);
            let replies = scene.replies(PEER);
            assert_eq!(replies.last().and_then(error), Some(Status::TimedOut));
        }
        Way::Published => {
            assert_eq!(last.kind, Kind::PutResult, "{replies:?}");
            assert!(scene.visible(NAME));
        }
    }
    let live = u32::from(way == Way::Admitted);
    assert_eq!(scene.live(), live, "{way:?}");
    [(begin, Vec::new()), (lengths, Vec::new()), (data, body)]
}

#[test]
fn a_flagged_set_replayed_in_every_order_behind_each_end_begins_nothing_and_lists_nothing() {
    let ways = [Way::Refused, Way::Cancelled, Way::Expired, Way::Published];
    let forgotten_after = (OWNER.serve.linger_us + 10_000) / 100 + 1;
    for way in ways {
        for order in orders(3) {
            for (resealed, forgotten) in
                [(false, false), (true, false), (false, true), (true, true)]
            {
                scene_with(acting(OWNER.put.run_wait_us), &PRINCIPALS, |mut scene| {
                    let recorded = recorded(&mut scene, way);
                    let datagrams = recorded
                        .each_ref()
                        .map(|(header, body)| scene.sealed(PEER, header, body, |_| {}));
                    if forgotten {
                        scene.turns(forgotten_after);
                    }
                    let mut budget = WorkBudget::new(1 << 12);
                    let _ = scene.owner.invalidate(&key(NAME), 4, &mut budget);
                    assert!(!scene.visible(NAME), "{way:?}: the key is invalidated");
                    let begun = scene.owner.put_report().begun;
                    for &at in &order {
                        let (header, body) = &recorded[at];
                        if resealed {
                            let fresh =
                                scene.frame(PEER, header.kind, header.request, NAME, |fresh| {
                                    *fresh = Header {
                                        sequence: fresh.sequence,
                                        ..*header
                                    };
                                });
                            scene.inject_edited(PEER, &fresh, body, |_| {});
                        } else {
                            scene.nets[PEER].borrow_mut().inject(1, &datagrams[at]);
                        }
                        scene.polls(1);
                    }
                    scene.turns(40);
                    let told = (way, &order, resealed, forgotten);
                    assert_eq!(
                        (scene.owner.put_report().begun, scene.live()),
                        (begun, 0),
                        "{told:?}: the replay begins no upload"
                    );
                    assert_eq!(scene.owner.receive_pool().report().data, 0, "{told:?}");
                    assert!(!scene.visible(NAME), "{told:?}: nothing is listed");
                    assert_eq!(
                        scene.read(0, NAME, 0).0,
                        Some(super::fetch::Outcome::Missing),
                        "{told:?}: a GET misses"
                    );
                });
            }
        }
    }
}

#[derive(Debug, Clone, Copy)]
struct Replay<'o> {
    way: Way,
    order: &'o [usize],
    resealed: bool,
    forgotten: bool,
}

type Recorded = Vec<(Header, Vec<u8>)>;

fn replay_behind_an_acknowledged_invalidate(
    config: OwnerConfig,
    told: Replay<'_>,
    record: fn(&mut Scene<'_, '_>, Way) -> Recorded,
    false_tag: usize,
) {
    let forgotten_after = (OWNER.serve.linger_us + 10_000) / 100 + 1;
    scene_with(config, &PRINCIPALS, |mut scene| {
        let store = crate::storage::store_tests::seeded_under(scene.owner.tenure());
        let (fencing, mut client) = fenced_coverage(&store, scene.owner.tenure());
        scene.owner.install_coverage(fencing).unwrap();
        let recorded = record(&mut scene, told.way);
        let mut datagrams: Vec<Vec<u8>> = recorded
            .iter()
            .map(|(header, body)| scene.sealed(PEER, header, body, |_| {}))
            .collect();
        if told.way == Way::FalseTag {
            let last = datagrams[false_tag].len() - 1;
            datagrams[false_tag][last] ^= 1;
        }
        if told.forgotten {
            scene.turns(forgotten_after);
        }
        let wire = scene.frame(PEER, Kind::Invalidate, request(1, 2), NAME, |header| {
            header.allocation = 0;
            header.offset = 0;
        });
        scene.inject(PEER, &wire);
        scene.turns(4);
        let mut acknowledged = Vec::new();
        scene
            .owner
            .cover_pending(&mut client, &mut acknowledged, 0)
            .unwrap();
        assert_eq!(acknowledged, [(key(NAME), versions(0, 0))], "{told:?}");
        scene.turns(4);
        assert_eq!(
            scene.sent_of(PEER, Kind::Invalidated).len(),
            1,
            "{told:?}: the INVALIDATE is acknowledged"
        );
        assert!(!scene.visible(NAME), "{told:?}: the key is invalidated");
        let begun = scene.owner.put_report().begun;
        for &at in told.order {
            let (header, body) = &recorded[at];
            if told.resealed {
                let fresh = scene.frame(PEER, header.kind, header.request, NAME, |fresh| {
                    *fresh = Header {
                        sequence: fresh.sequence,
                        ..*header
                    };
                });
                scene.inject_edited(PEER, &fresh, body, |_| {});
            } else {
                scene.nets[PEER].borrow_mut().inject(1, &datagrams[at]);
            }
            scene.polls(1);
        }
        scene.turns(40);
        assert_eq!(
            (scene.owner.put_report().begun, scene.live()),
            (begun, 0),
            "{told:?}: the replay begins no upload"
        );
        assert_eq!(scene.owner.receive_pool().report().data, 0, "{told:?}");
        assert!(!scene.visible(NAME), "{told:?}: nothing is listed");
        assert_eq!(
            scene.read(0, NAME, 0).0,
            Some(super::fetch::Outcome::Missing),
            "{told:?}: a GET misses"
        );
    });
}

const EACH: [(bool, bool); 4] = [(false, false), (true, false), (false, true), (true, true)];

#[test]
fn a_flagged_set_replayed_in_every_order_behind_each_end_and_an_acknowledged_invalidate_begins_nothing()
 {
    let ways = [
        Way::Refused,
        Way::Cancelled,
        Way::Expired,
        Way::FalseTag,
        Way::Published,
    ];
    let record = |scene: &mut Scene<'_, '_>, way| recorded(scene, way).to_vec();
    for way in ways {
        for order in orders(3) {
            for (resealed, forgotten) in EACH {
                let told = Replay {
                    way,
                    order: &order,
                    resealed,
                    forgotten,
                };
                let config = acting(OWNER.put.run_wait_us);
                replay_behind_an_acknowledged_invalidate(config, told, record, 2);
            }
        }
    }
}

#[test]
fn a_flagged_set_replayed_in_every_order_at_a_live_upload_begins_no_second_one() {
    for order in orders(3) {
        for resealed in [false, true] {
            scene_with(acting(OWNER.put.run_wait_us), &PRINCIPALS, |mut scene| {
                let recorded = recorded(&mut scene, Way::Admitted);
                let begun = scene.owner.put_report().begun;
                for &at in &order {
                    let (header, body) = &recorded[at];
                    let fresh = scene.frame(PEER, header.kind, header.request, NAME, |fresh| {
                        *fresh = Header {
                            sequence: fresh.sequence,
                            ..*header
                        };
                    });
                    let sent = if resealed { &fresh } else { header };
                    scene.inject_edited(PEER, sent, body, |_| {});
                    scene.polls(1);
                }
                scene.turns(40);
                let told = (&order, resealed);
                let report = scene.owner.put_report();
                assert_eq!(report.begun, begun, "{told:?}: one upload");
                let place = |frame: usize| order.iter().position(|&at| at == frame);
                let prepared = u64::from(place(1) < place(2));
                assert_eq!(
                    (report.published, report.ahead_dropped, report.ahead_held),
                    (prepared, 1 - prepared, 0),
                    "{told:?}: the fragment is taken behind its PREPARE alone"
                );
                if report.published == 1 {
                    assert_eq!(scene.fetch(NAME), payload(1000, 72), "{told:?}");
                }
            });
        }
    }
}

/// Both clients name the same key, the same request number and allocation 0, so the sending client alone tells their
/// frames apart. Each client's frames stand in a queue of its own, so with no turn between two frames every order fills
/// the two queues alike, and one order stands for all.
#[test]
fn two_clients_that_send_ahead_for_one_key_store_the_bytes_of_the_one_told_it_published() {
    let object = |peer: usize| payload(1000, 74 + peer as u64);
    let orders = (0..1_u32 << 6).filter(|places| places.count_ones() == 3);
    for (nth, places) in orders.enumerate() {
        for turns in [0, 1, 6].into_iter().skip(usize::from(nth > 0)) {
            scene_with(acting(OWNER.put.run_wait_us), &PRINCIPALS, |mut scene| {
                let at = request(1, 1);
                let mut sets = [0, PEER].map(|peer| {
                    let (begin, lengths, data, body) =
                        set_of(&mut scene, (peer, NAME), at, &object(peer));
                    [(begin, Vec::new()), (lengths, Vec::new()), (data, body)].into_iter()
                });
                let mut published = Vec::new();
                let mut told = |scene: &mut Scene<'_, '_>| {
                    for peer in [0, PEER] {
                        let replies = scene.replies(peer);
                        let results = kinds(&replies)
                            .into_iter()
                            .filter(|kind| *kind == Kind::PutResult);
                        published.extend(results.map(|_| peer));
                    }
                };
                for place in 0..6 {
                    let peer = (places >> place & 1) as usize;
                    let (header, body) = sets[peer].next().expect("three frames of each client");
                    scene.inject_edited(peer, &header, &body, |_| {});
                    for _ in 0..turns {
                        scene.turns(1);
                        told(&mut scene);
                    }
                }
                for _ in 0..40 {
                    scene.turns(1);
                    told(&mut scene);
                }
                let case = format!("order {places:06b}, {turns} turns between two frames");
                assert_eq!(
                    scene.owner.put_report().published,
                    published.len() as u64,
                    "{case}: each published upload is told to its client"
                );
                let last = *published.last().expect("one of the two uploads publishes");
                scene.reopen(0);
                assert_eq!(scene.fetch(NAME), object(last), "{case}: {published:?}");
            });
        }
    }
}

#[test]
fn a_whole_upload_sent_ahead_whose_write_waits_for_a_later_turn_draws_no_ready_and_no_ack() {
    let narrow = OwnerConfig {
        put: PutConfig {
            ahead: 1,
            commands: 1,
            ..THREE.put
        },
        ..THREE
    };
    scene_roomy_over(
        lending_storage(6, 4, 6),
        narrow,
        &PRINCIPALS,
        |mut scene| {
            let object = payload(FRAGMENT_LEN as usize, 72);
            let sets = [(0, 0, 5), (0, 1, 6), (1, 0, 7), (1, 1, 8)];
            for (peer, slot, name) in sets {
                let at = request(slot, 1);
                let begin = scene.frame(peer, Kind::PutBegin, at, name, |_| {});
                let lengths = scene.frame(peer, Kind::PutPrepare, at, name, |header| {
                    prepare(0, FRAGMENT_LEN, 60_000)(header);
                    header.flags = PUT_AHEAD;
                    header.grant = 1;
                });
                let (data, body) = scene.fragment_from(peer, at, 0, name, &object, 0);
                let data = Header {
                    flags: PUT_AHEAD,
                    ..data
                };
                scene.inject(peer, &begin);
                scene.inject(peer, &lengths);
                scene.inject_edited(peer, &data, &body, |_| {});
            }
            let mut order = Vec::new();
            for _ in 0..20 {
                scene.turns(1);
                let shown = sets.map(|(.., name)| name);
                let shown = shown.into_iter().filter(|name| scene.visible(*name));
                let new: Vec<_> = shown.filter(|name| !order.contains(name)).collect();
                order.extend(new);
            }
            assert_eq!(
                order,
                [5, 6, 7, 8],
                "one command a turn, in the order of the BEGINs"
            );
            let put = scene.owner.put_report();
            assert_eq!(put.published, 4);
            assert!(
                put.command_waits > 0,
                "a checked fragment waited for a command"
            );
            for peer in [0, 1] {
                let mut told = kinds(&scene.replies(peer));
                told.retain(|&kind| kind != Kind::PutAuthority);
                assert_eq!(
                    told,
                    [Kind::PutResult; 2],
                    "a wait for room draws AUTHORITY"
                );
            }
        },
    );
}

fn larger() -> OwnerConfig {
    OwnerConfig {
        put: PutConfig {
            ahead_large: 1,
            ..acting(OWNER.put.run_wait_us).put
        },
        ..OWNER
    }
}

const TWO: usize = FRAGMENT_LEN as usize + 1000;

#[test]
fn a_fill_of_two_fragments_takes_one_ask_fewer_with_its_prepare_behind_its_begin() {
    let (single, both) = (acting(OWNER.put.run_wait_us).put, larger().put);
    let (one_ahead, one_today) = (fill(1), fill(0));
    let (early, today) = (fill_of(both, TWO), fill_of(single, TWO));
    assert_eq!(today, fill_of(OWNER.put, TWO), "the word for one fragment");
    assert_eq!((early.received, today.received), (4, 4), "{early:?}");
    assert_eq!(early.sent, today.sent, "{early:?} {today:?}");
    // A one-fragment fill sent ahead saves both asks. A two-fragment fill saves the first.
    let ask = (one_today.turns - one_ahead.turns) / 2;
    assert_eq!(
        (ask, today.turns - early.turns),
        (2, ask),
        "{early:?} {today:?}"
    );
    assert_eq!(fill_of(both, 1000), one_ahead, "one fragment goes ahead");
}

#[test]
fn a_fitted_owner_states_a_nonzero_word_exactly_where_it_holds_one_fragment_ahead() {
    for (ahead, ahead_large, stated) in [(0, 0, 0), (1, 0, 1), (1, 1, 1 << 8 | 1)] {
        let put = PutConfig {
            ahead,
            ahead_large,
            ..OWNER.put
        };
        assert_eq!(put.stated_ahead(4), stated);
        assert_eq!(stated != 0, ahead == 1, "read whole as a count");
    }
}

/// The two-fragment recording starts with BEGIN and the flagged PREPARE. If the owner answers READY, both fragments follow under READY's serial.
fn recorded_larger(scene: &mut Scene<'_, '_>, way: Way) -> Recorded {
    let at = request(1, 1);
    let object = payload(TWO, 76);
    let other = (way == Way::Refused).then(|| scene.begin(PEER, request(0, 1), NAME));
    let begin = scene.frame(PEER, Kind::PutBegin, at, NAME, |header| {
        header.remaining_ms = 10;
    });
    let lengths = scene.frame(PEER, Kind::PutPrepare, at, NAME, |header| {
        prepare(0, object.len() as u32, 60_000)(header);
        header.flags = PUT_AHEAD;
    });
    scene.inject(PEER, &begin);
    scene.inject(PEER, &lengths);
    scene.polls(1);
    let replies = scene.replies(PEER);
    let mut set = vec![(begin, Vec::new()), (lengths, Vec::new())];
    if let Some(serial) = other {
        assert!(replies.last().and_then(error).is_some(), "{replies:?}");
        let ended = scene.frame(PEER, Kind::PutCancel, request(0, 1), NAME, |header| {
            header.allocation = serial;
        });
        assert_eq!(error(&scene.one(PEER, &ended)), Some(Status::Cancelled));
        assert_eq!(scene.live(), 0, "{way:?}");
        return set;
    }
    assert_eq!(
        kinds(&replies),
        [Kind::PutAuthority, Kind::PutReady],
        "{way:?}: both answers leave in the turn of the two frames"
    );
    let ready = replies[1];
    assert_eq!((ready.flags, ready.grant, ready.offset), (0, 2, 0));
    for index in 0..2 {
        set.push(scene.fragment(at, ready.allocation, &object, index));
    }
    let unauthenticated = DropReason::Unauthenticated as usize;
    let refused = scene.owner.report().dropped_by[unauthenticated];
    match way {
        Way::Published => {
            for (data, body) in &set[2..] {
                scene.inject_edited(PEER, data, body, |_| {});
            }
            scene.turns(16);
            let last = scene.replies(PEER).last().map(|reply| reply.kind);
            assert_eq!(last, Some(Kind::PutResult));
            assert!(scene.visible(NAME));
        }
        Way::Cancelled => {
            let ended = scene.frame(PEER, Kind::PutCancel, at, NAME, |header| {
                header.allocation = ready.allocation;
            });
            assert_eq!(error(&scene.one(PEER, &ended)), Some(Status::Cancelled));
        }
        _ => {
            if way == Way::FalseTag {
                let (data, body) = &set[2];
                let mut datagram = scene.sealed(PEER, data, body, |_| {});
                let last = datagram.len() - 1;
                datagram[last] ^= 1;
                scene.nets[PEER].borrow_mut().inject(1, &datagram);
                scene.turns(4);
            }
            assert_eq!(
                scene.owner.report().dropped_by[unauthenticated] - refused,
                u64::from(way == Way::FalseTag),
                "{way:?}: the fragment whose body changed is refused under its tag"
            );
            scene.turns(136);
            let replies = scene.replies(PEER);
            assert_eq!(replies.last().and_then(error), Some(Status::TimedOut));
        }
    }
    assert_eq!(scene.live(), 0, "{way:?}");
    set
}

#[test]
fn a_larger_body_s_set_replayed_in_every_order_behind_each_end_and_an_acknowledged_invalidate_begins_nothing()
 {
    let ways = [
        Way::Refused,
        Way::Cancelled,
        Way::Expired,
        Way::FalseTag,
        Way::Published,
    ];
    for way in ways {
        let frames = if way == Way::Refused { 2 } else { 4 };
        for order in orders(frames) {
            for (resealed, forgotten) in EACH {
                let told = Replay {
                    way,
                    order: &order,
                    resealed,
                    forgotten,
                };
                replay_behind_an_acknowledged_invalidate(larger(), told, recorded_larger, 2);
            }
        }
    }
}

#[test]
fn a_larger_body_s_flagged_fragments_are_dropped_ahead_of_its_grant_and_behind_its_ready() {
    scene_over(
        fragmentable_storage(),
        larger(),
        &PRINCIPALS,
        |mut scene| {
            let pins = queued(&mut scene);
            let object = payload(TWO, 77);
            let at = request(1, 1);
            let begin = scene.frame(PEER, Kind::PutBegin, at, NAME, |_| {});
            let lengths = scene.frame(PEER, Kind::PutPrepare, at, NAME, |header| {
                prepare(0, object.len() as u32, 60_000)(header);
                header.flags = PUT_AHEAD;
            });
            let flagged = |scene: &mut Scene<'_, '_>| {
                for index in 0..2 {
                    let (data, body) = scene.fragment(at, 0, &object, index);
                    let data = Header {
                        flags: PUT_AHEAD,
                        ..data
                    };
                    scene.inject_edited(PEER, &data, &body, |_| {});
                }
            };
            scene.inject(PEER, &begin);
            scene.inject(PEER, &lengths);
            flagged(&mut scene);
            scene.polls(1);
            let replies = scene.replies(PEER);
            assert_eq!(
                kinds(&replies),
                [Kind::PutAuthority],
                "premise: the upload waits for its run: {replies:?}"
            );
            assert_eq!(ahead(&scene.owner.put_report()), (0, 0, 2, 0));
            assert_eq!(scene.owner.receive_pool().report().data, 0);
            drop(pins);
            scene.turns(6);
            let replies = scene.replies(PEER);
            assert_eq!(kinds(&replies), [Kind::PutReady], "{replies:?}");
            assert_eq!((replies[0].flags, replies[0].grant), (0, 2));
            let again = scene.frame(PEER, Kind::PutPrepare, at, NAME, |header| {
                prepare(0, object.len() as u32, 60_000)(header);
                header.flags = PUT_AHEAD;
                header.grant = 2;
            });
            let other = scene.frame(PEER, Kind::PutPrepare, at, NAME, |header| {
                prepare(0, object.len() as u32 + 1, 60_000)(header);
                header.flags = PUT_AHEAD;
            });
            scene.inject(PEER, &again);
            scene.inject(PEER, &other);
            flagged(&mut scene);
            scene.turns(6);
            let told = scene.replies(PEER);
            assert_eq!(
                (kinds(&told), scene.owner.put_report().write_commands),
                (vec![Kind::PutReady, Kind::PutError], 0),
                "behind the READY a flagged fragment draws no ACK and no write command: {told:?}"
            );
            assert_eq!(
                (told[0].flags, told[0].grant, told[0].offset),
                (0, 2, 0),
                "a second PREPARE that asks a grant of two draws the first one's READY"
            );
            assert_eq!(error(&told[1]), Some(Status::ConflictingRequest));
            assert_eq!(ahead(&scene.owner.put_report()), (0, 0, 4, 0));
            assert_eq!(scene.owner.receive_pool().report().data, 0);
            for index in 0..2 {
                let (data, body) = scene.fragment(at, replies[0].allocation, &object, index);
                scene.inject_edited(PEER, &data, &body, |_| {});
            }
            scene.turns(12);
            let last = scene.replies(PEER).last().map(|reply| reply.kind);
            assert_eq!(last, Some(Kind::PutResult));
            assert_eq!(scene.owner.put_report().published, 1);
        },
    );
}

fn windowed() -> OwnerConfig {
    let base = acting(OWNER.put.run_wait_us);
    OwnerConfig {
        put: PutConfig {
            ahead_large: 2,
            ..base.put
        },
        ..base
    }
}

/// BEGIN, the flagged PREPARE that asks for a window of two, and both flagged fragments, behind the upload's end by `way`.
fn recorded_window(scene: &mut Scene<'_, '_>, way: Way) -> Recorded {
    let at = request(1, 1);
    let object = payload(TWO, 78);
    let other = (way == Way::Refused).then(|| scene.begin(PEER, request(0, 1), NAME));
    let begin = scene.frame(PEER, Kind::PutBegin, at, NAME, |header| {
        header.remaining_ms = 10;
    });
    let lengths = scene.frame(PEER, Kind::PutPrepare, at, NAME, |header| {
        prepare(0, object.len() as u32, 60_000)(header);
        (header.flags, header.grant) = (PUT_AHEAD, 2);
    });
    let mut set = vec![(begin, Vec::new()), (lengths, Vec::new())];
    for index in 0..2 {
        let (data, body) = scene.fragment(at, 0, &object, index);
        let data = Header {
            flags: PUT_AHEAD,
            ..data
        };
        set.push((data, body));
    }
    scene.inject(PEER, &begin);
    scene.inject(PEER, &lengths);
    let mut datagrams: Vec<Vec<u8>> = (set[2..].iter())
        .map(|(data, body)| scene.sealed(PEER, data, body, |_| {}))
        .collect();
    match way {
        Way::Cancelled | Way::Expired => datagrams.clear(),
        Way::FalseTag => {
            let last = datagrams[0].len() - 1;
            datagrams[0][last] ^= 1;
        }
        _ => {}
    }
    for datagram in &datagrams {
        scene.nets[PEER].borrow_mut().inject(1, datagram);
    }
    scene.polls(2);
    let ready = scene.replies(PEER).last().copied();
    let ended = match way {
        Way::Refused => scene.frame(PEER, Kind::PutCancel, request(0, 1), NAME, |header| {
            header.allocation = other.expect("the upload that holds the key");
        }),
        _ => scene.frame(PEER, Kind::PutCancel, at, NAME, |header| {
            header.allocation = ready.map_or(0, |ready| ready.allocation);
        }),
    };
    if matches!(way, Way::Refused | Way::Cancelled) {
        assert_eq!(error(&scene.one(PEER, &ended)), Some(Status::Cancelled));
    }
    scene.turns(136);
    let last = scene.replies(PEER).last().copied();
    match way {
        Way::Published => assert_eq!(last.map(|last| last.kind), Some(Kind::PutResult)),
        Way::Expired | Way::FalseTag => {
            assert_eq!(
                last.as_ref().and_then(error),
                Some(Status::TimedOut),
                "{way:?}"
            );
        }
        _ => {}
    }
    assert_eq!(scene.visible(NAME), way == Way::Published, "{way:?}");
    assert_eq!(scene.live(), 0, "{way:?}");
    set
}

#[test]
fn a_window_s_set_replayed_in_every_order_behind_each_end_and_an_acknowledged_invalidate_begins_nothing()
 {
    let ways = [
        Way::Refused,
        Way::Cancelled,
        Way::Expired,
        Way::FalseTag,
        Way::Published,
    ];
    for way in ways {
        for order in orders(4) {
            for (resealed, forgotten) in EACH {
                let told = Replay {
                    way,
                    order: &order,
                    resealed,
                    forgotten,
                };
                replay_behind_an_acknowledged_invalidate(windowed(), told, recorded_window, 2);
            }
        }
    }
}
