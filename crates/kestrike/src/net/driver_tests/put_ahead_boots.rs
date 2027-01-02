//! Both owner boots use session epoch 1. After the client receives the first boot's READY again, the second boot's `put_ahead` still determines each upload's initial frames.

use crate::net::OwnerConfig;
use crate::net::datagram::PeerId;
use crate::net::driver::{Outcome, Request};
use crate::net::frame::Kind;
use crate::net::owner_tests::{FOUR_SLOTS, key};
use crate::net::put::PutConfig;
use crate::net::rules::Message;
use crate::storage::owner_fixture::Shape;

use super::sessions::put_of;
use super::{SIZES, Scene, Sizes, scene_of, slot_zero};

const LENGTHS: [usize; 8] = [1, 2, 513, 514, 4_096, 8_076, 8_077, 8_192];

const AHEAD: [Kind; 3] = [Kind::PutBegin, Kind::PutPrepare, Kind::PutData];

fn taking(ahead: u32) -> OwnerConfig {
    OwnerConfig {
        put: PutConfig {
            ahead,
            puts: 1,
            run_waiters: 1,
            window: 32,
            ..FOUR_SLOTS.put
        },
        ..FOUR_SLOTS
    }
}

fn standing(scene: &Scene<'_, '_>, side: usize, mut each: impl FnMut(Kind, &[u8])) {
    scene.net.borrow_mut().retain(side, |bytes| {
        if let Some(header) = Message::decode(0, side, 0, bytes).header {
            each(header.kind, bytes);
        }
        true
    });
}

fn opened(scene: &mut Scene<'_, '_>, generation: u64) -> Vec<u8> {
    let mut ready = Vec::new();
    for _ in 0..5_000 {
        if scene.driver.session_generation(0) == generation {
            let sessions = scene.driver.client_mut().sessions_mut();
            let session = sessions.active(PeerId(0)).expect("the session is active");
            assert_eq!(session.epoch, 1, "each boot numbers its first session 1");
            return ready;
        }
        scene.round();
        standing(scene, 0, |kind, bytes| {
            if kind == Kind::Ready {
                ready = bytes.to_vec();
            }
        });
    }
    panic!("session generation {generation} is reached");
}

fn publishes(scene: &mut Scene<'_, '_>, boot: u8, first_frames: &[Kind]) {
    for (at, len) in LENGTHS.into_iter().enumerate() {
        let (asked, bytes) = put_of(len, at as u64);
        let put = scene.submit(key(boot + at as u8), asked, &bytes, 400_000);
        scene.silent = true;
        for _ in 0..3 {
            scene.round();
        }
        let mut left = Vec::new();
        standing(scene, 1, |kind, _| left.push(kind));
        scene.silent = false;
        let ended = scene.end(put, 4_000);
        assert_eq!(
            (left.as_slice(), ended.outcome, ended.status),
            (first_frames, Outcome::Published, None),
            "an object of {len} bytes"
        );
        let get = scene.submit(key(boot + at as u8), Request::Get, &[], 400_000);
        let read = scene.end(get, 4_000);
        assert_eq!(
            (read.outcome, read.bytes()),
            (Outcome::Complete, &bytes[..]),
            "an object of {len} bytes reads back"
        );
    }
}

fn two_boots(first: u32, second: u32) {
    let frames = |ahead| match ahead {
        0 => &AHEAD[..1],
        _ => &AHEAD[..],
    };
    let sizes = Sizes {
        owner: taking(first),
        shape: Some(Shape {
            units: 512,
            slots: 16,
        }),
        ..SIZES
    };
    scene_of(0x852, slot_zero, &[], sizes, 1, |mut scene| {
        let earlier = opened(&mut scene, 1);
        publishes(&mut scene, 1, frames(first));
        scene.kill();
        scene.launch_under(taking(second));
        let now = scene.now();
        scene.counted(|driver| driver.lose_session(now));
        opened(&mut scene, 2);
        scene.net.borrow_mut().inject(0, &earlier);
        scene.round();
        publishes(&mut scene, 101, frames(second));
        scene.drain();
    });
}

#[test]
fn behind_a_boot_that_takes_fragments_ahead_a_boot_that_takes_none_publishes_each_small_upload() {
    two_boots(1, 0);
    two_boots(2, 0);
}

#[test]
fn behind_a_boot_that_takes_no_fragment_ahead_uploads_go_ahead_to_a_boot_that_takes_them() {
    two_boots(0, 1);
    two_boots(0, 2);
}

#[test]
fn a_put_s_begin_and_prepare_leave_in_one_turn_and_a_lone_fragment_with_them() {
    use Kind::{PutBegin, PutData, PutPrepare};
    let rows: [(u32, usize, &[Kind], &[Kind]); 4] = [
        (0, 1_000, &[PutBegin, PutPrepare, PutData], &[]),
        (1, 24_000, &[PutBegin, PutPrepare], &[]),
        (
            16,
            24_000,
            &[PutBegin, PutPrepare],
            &[PutData, PutData, PutData],
        ),
        (0, 24_000, &[PutBegin], &[]),
    ];
    for (ahead_large, len, first, second) in rows {
        let mut owner = taking(1);
        owner.put.ahead_large = ahead_large;
        let sizes = Sizes {
            owner,
            shape: Some(Shape {
                units: 512,
                slots: 16,
            }),
            // Fragments ahead of READY take at most half of the client's source slots, so six let all three go.
            sources: Some(6),
            ..SIZES
        };
        scene_of(0x852, slot_zero, &[], sizes, 1, |mut scene| {
            opened(&mut scene, 1);
            let (asked, bytes) = put_of(len, 3);
            let put = scene.submit(key(9), asked, &bytes, 400_000);
            scene.silent = true;
            let mut seen = 0;
            let turns = [(); 3].map(|()| {
                scene.round();
                let mut kinds = Vec::new();
                standing(&scene, 1, |kind, _| kinds.push(kind));
                kinds.split_off(std::mem::replace(&mut seen, kinds.len()))
            });
            assert_eq!(turns, [&[][..], first, second], "{ahead_large} {len}");
            scene.silent = false;
            assert_eq!(scene.end(put, 4_000).outcome, Outcome::Published);
            let get = scene.submit(key(9), Request::Get, &[], 400_000);
            assert_eq!(scene.end(get, 4_000).bytes(), &bytes[..]);
            scene.drain();
        });
    }
}

/// A put whose BEGIN the link lost, behind a full link that left its PREPARE with the engine, publishes: the engine sends the BEGIN again ahead of the PREPARE. The owner takes a PREPARE with the BEGIN of an object of three fragments and takes no turn, and invalidates fill the link toward it. A put of three fragments is submitted, and the turn that sends it offers its BEGIN and its PREPARE.
///
/// - The control, with room for two datagrams on the link: both stand on the link, so the turn offers the two together, and the put publishes.
/// - With room for one: the link takes the BEGIN alone and the PREPARE stays with the engine. The link then loses that BEGIN. Once the owner takes its turns again, the engine's next send carries the BEGIN ahead of the PREPARE, and the put publishes.
///
/// The owner drops a frame that was sent ahead and that reaches it with no BEGIN, and counts it. In both rows it counts none: each PREPARE reached it behind its BEGIN.
///
/// The case rejects an engine that sends the PREPARE alone behind a BEGIN that the transport took: the owner, which no BEGIN reached, drops that PREPARE and counts it, and the put waits for the upload's retry.
#[test]
fn a_put_whose_begin_the_link_lost_behind_a_full_link_publishes_at_its_repeated_begin() {
    const LINK: usize = 64;
    let mut owner = taking(1);
    owner.put.ahead_large = 1;
    let sizes = Sizes {
        entries: 80,
        owner,
        shape: Some(Shape {
            units: 512,
            slots: 16,
        }),
        ..SIZES
    };
    for spare in [2, 1] {
        scene_of(0x853, slot_zero, &[], sizes, 1, |mut scene| {
            opened(&mut scene, 1);
            scene.round();
            scene.silent = true;
            let room = LINK - scene.net.borrow().pending(1) - spare;
            let interval = Request::Invalidate { low: 0, high: 9 };
            let filling: Vec<_> = (1..=room as u8)
                .map(|n| scene.submit(key(n), interval, &[], 400_000))
                .collect();
            scene.round();
            assert_eq!(
                scene.net.borrow().pending(1),
                LINK - spare,
                "premise: the room that the link toward the owner has left"
            );
            let (asked, bytes) = put_of(24_000, 7);
            let put = scene.submit(key(200), asked, &bytes, 400_000);
            for _ in 0..3 {
                scene.round();
            }
            let mut left = Vec::new();
            standing(&scene, 1, |kind, _| left.push(kind));
            left.retain(|kind| *kind != Kind::Invalidate);
            if spare == 2 {
                assert_eq!(
                    left,
                    [Kind::PutBegin, Kind::PutPrepare],
                    "the control: the turn offers the BEGIN and the PREPARE together"
                );
            } else {
                assert_eq!(
                    left,
                    [Kind::PutBegin],
                    "premise: the full link took the BEGIN and left the PREPARE"
                );
                // The link loses the BEGIN.
                scene.net.borrow_mut().retain(1, |bytes| {
                    let header = Message::decode(0, 1, 0, bytes).header;
                    header.is_none_or(|header| header.kind != Kind::PutBegin)
                });
            }
            scene.silent = false;
            let ended = scene.end(put, 4_000);
            let owner = scene.owner.as_ref().expect("an owner stands");
            assert_eq!(
                (
                    ended.outcome,
                    ended.status,
                    owner.put_report().ahead_unbegun
                ),
                (Outcome::Published, None, 0),
                "room for {spare}: the put publishes, and no PREPARE reached the owner ahead of its BEGIN"
            );
            for id in filling {
                scene.end(id, 400);
            }
            scene.drain();
        });
    }
}
