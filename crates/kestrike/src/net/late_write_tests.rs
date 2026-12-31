//! `Net::write_late` changes one byte of the last delivered datagram in its receive buffer. An upload whose copy takes the changed byte ends with `IntegrityError`, publishes nothing and leaves its key's published version in place.

use super::datagram::{HEADER_LEN, HEADER_TAG_LEN, MAX_DATAGRAM};
use super::fetch::Outcome;
use super::frame::{Kind, Status};
use super::geometry::FRAGMENT_LEN;
use super::owner::OwnerConfig;
use super::owner_tests::{OWNER, PRINCIPALS, payload};
use super::put::PutConfig;
use super::put_ahead_tests::set_of;
use super::put_ebs_checks_tests::check_on;
use super::put_tests::{
    Scene, error, lending_storage, ready_upload_from, request, scene_roomy_over, scene_with,
};
use super::put_turn_tests::THREE;

const PEER: usize = 1;
const NAME: u8 = 5;
const FULL: usize = FRAGMENT_LEN as usize;

/// The first turn copies two whole fragments and this many bytes of the third.
const FIRST_PART: usize = 2 * MAX_DATAGRAM - 2 * FULL;

const TWO_FRAGMENTS_A_TURN: OwnerConfig = OwnerConfig {
    put: PutConfig {
        copy_bytes: 2 * MAX_DATAGRAM,
        ..OWNER.put
    },
    ..OWNER
};

fn send(scene: &mut Scene<'_, '_>, (at, serial): (u64, u64), object: &[u8]) {
    for index in 0..object.len().div_ceil(FULL) as u32 {
        let (header, body) = scene.fragment_from(PEER, at, serial, NAME, object, index);
        scene.inject_edited(PEER, &header, &body, |_| {});
    }
}

fn upload(object: &[u8], late: Option<usize>, replaces: bool) {
    scene_with(TWO_FRAGMENTS_A_TURN, &PRINCIPALS, |mut scene| {
        let before = payload(3_000, 7);
        if replaces {
            let at = request(0, 1);
            let serial = ready_upload_from(&mut scene, PEER, at, NAME, &before);
            send(&mut scene, (at, serial), &before);
            scene.turns(20);
            assert_eq!(scene.fetch(NAME), before, "premise: the version before");
            scene.replies(PEER);
        }
        let at = request(1, 1);
        let serial = ready_upload_from(&mut scene, PEER, at, NAME, object);
        let report = scene.owner.put_report();
        scene.replies(PEER);
        send(&mut scene, (at, serial), object);
        scene.polls(1);
        assert_eq!(
            scene.owner.put_turn_copy_bytes(),
            2 * MAX_DATAGRAM,
            "premise: the turn spent its budget ahead of the last fragment's end"
        );
        if let Some(byte) = late {
            let at = HEADER_LEN + HEADER_TAG_LEN + byte;
            // SAFETY: The lane's ring holds the packet, and the owner keeps no borrow of its bytes between polls.
            unsafe { scene.nets[PEER].borrow_mut().write_late(1, at) };
        }
        scene.turns(20);
        let changed = late.is_some_and(|byte| object.len() > 3 * FULL || byte >= FIRST_PART);
        let what = format!("{} bytes, late {late:?}, replaces {replaces}", object.len());
        let replies = scene.replies(PEER);
        let ended: Vec<_> = replies
            .iter()
            .filter(|reply| matches!(reply.kind, Kind::PutError | Kind::PutResult))
            .map(|reply| (reply.kind, reply.status))
            .collect();
        let after = scene.owner.put_report();
        let counted = (
            after.failed_receive - report.failed_receive,
            after.published - report.published,
        );
        if changed {
            let refused = (Kind::PutError, Status::IntegrityError as u16);
            assert_eq!(ended, [refused], "{what}");
            assert_eq!(counted, (1, 0), "{what}");
            let kept = match replaces {
                true => (Some(Outcome::Complete), before),
                false => (Some(Outcome::Missing), vec![]),
            };
            assert_eq!(scene.read(0, NAME, 0), kept, "{what}");
        } else {
            assert_eq!(counted, (0, 1), "{what}: {ended:?}");
            assert_eq!(scene.fetch(NAME), object, "{what}");
        }
        assert_eq!(scene.live(), 0, "{what}");
    });
}

/// A byte changed after its own part was copied leaves the upload publishing the bytes as sent.
#[test]
fn a_byte_that_changes_ahead_of_its_part_s_copy_ends_the_upload() {
    let object = payload(3 * FULL, 31);
    for replaces in [false, true] {
        for late in [
            None,
            Some(0),
            Some(FIRST_PART - 1),
            Some(FIRST_PART),
            Some(FULL - 1),
        ] {
            upload(&object, late, replaces);
        }
    }
}

#[test]
fn a_byte_of_a_small_fill_that_changes_between_its_check_and_its_copy_ends_that_fill_alone() {
    let narrow = OwnerConfig {
        put: PutConfig {
            ahead: 1,
            commands: 1,
            ..THREE.put
        },
        ..THREE
    };
    for (threads, late) in [(0, false), (0, true), (1, false), (1, true)] {
        let storage = lending_storage(6, 4, 6);
        scene_roomy_over(storage, narrow, &PRINCIPALS, |mut scene| {
            check_on(&mut scene, threads);
            let object = payload(1_000, 33);
            let fill = |scene: &mut Scene<'_, '_>, peer: usize, slot, name| {
                let (begin, lengths, data, body) =
                    set_of(scene, (peer, name), request(slot, 1), &object);
                scene.inject(peer, &begin);
                scene.inject(peer, &lengths);
                scene.inject_edited(peer, &data, &body, |_| {});
            };
            fill(&mut scene, 0, 0, 5);
            fill(&mut scene, PEER, 0, 6);
            scene.polls(1);
            let waits = scene.owner.put_report().command_waits;
            assert!(waits > 0, "premise: the second fill waits for a command");
            if late {
                let at = HEADER_LEN + HEADER_TAG_LEN + 10;
                // SAFETY: The lane's ring holds the packet, and the owner keeps no borrow of its bytes between polls.
                unsafe { scene.nets[PEER].borrow_mut().write_late(1, at) };
            }
            fill(&mut scene, 0, 1, 7);
            scene.turns(20);
            let what = format!("{threads} threads, late {late}");
            let shown = [5, 6, 7].map(|name| scene.visible(name));
            assert_eq!(shown, [true, !late, true], "{what}");
            let errors: Vec<_> = scene.replies(PEER).iter().filter_map(error).collect();
            let refused = [Status::IntegrityError];
            assert_eq!(errors, refused[..usize::from(late)], "{what}");
        });
    }
}

#[test]
fn a_byte_that_changes_ahead_of_a_short_fragment_s_copy_ends_the_upload() {
    for tail in [1, 1_000, 4_095] {
        let object = payload(3 * FULL + tail, 32);
        for late in [None, Some(0), Some(tail - 1)] {
            upload(&object, late, false);
        }
    }
}
