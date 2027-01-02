//! The driver admits a GET on its first turn even when three uploads fill the session's upload share.

use crate::net::OwnerConfig;
use crate::net::datagram::PeerId;
use crate::net::driver::{OperationId, Outcome, Request, Taken};
use crate::net::frame::Status;
use crate::net::owner_tests::{FOUR_SLOTS, key, payload};
use crate::net::put::PutConfig;
use crate::storage::owner_fixture::Shape;

use super::sessions::put_of;
use super::{SIZES, Scene, Sizes, scene_of, scene_sized, slot_zero};

const WAIT_US: u64 = 400_000;

fn sharing(ahead: u32) -> Sizes {
    Sizes {
        entries: 12,
        owner: OwnerConfig {
            put: PutConfig {
                puts: 3,
                peer_puts: 3,
                run_waiters: 3,
                ahead,
                ..FOUR_SLOTS.put
            },
            ..FOUR_SLOTS
        },
        shape: Some(Shape {
            units: 512,
            slots: 16,
        }),
        ..SIZES
    }
}

fn beside(sizes: Sizes, body: impl FnOnce(&mut Scene<'_, '_>)) {
    let object = payload(3_000, 9);
    let published = [(key(1), 0, &object[..])];
    scene_sized(0x695, slot_zero, &published, sizes, |mut scene| {
        scene.open(1);
        body(&mut scene);
        scene.drain();
    });
}

fn put(scene: &mut Scene<'_, '_>, at: u8) -> OperationId {
    let (asked, bytes) = put_of(300, u64::from(at));
    scene.submit(key(2 + at), asked, &bytes, WAIT_US)
}

fn puts(scene: &mut Scene<'_, '_>, count: u8) -> Vec<OperationId> {
    (0..count).map(|at| put(scene, at)).collect()
}

fn get(scene: &mut Scene<'_, '_>) -> OperationId {
    scene.submit(key(1), Request::Get, &[], WAIT_US)
}

fn admitted(scene: &Scene<'_, '_>, ids: &[OperationId]) -> usize {
    (ids.iter())
        .filter(|id| scene.driver.admitted_us(**id).is_some())
        .count()
}

fn all_published(scene: &mut Scene<'_, '_>, ids: &[OperationId]) {
    for id in ids {
        let ended = scene.end(*id, 4_000);
        assert_eq!((ended.outcome, ended.status), (Outcome::Published, None));
    }
}

#[test]
fn a_get_submitted_behind_eight_puts_is_answered_ahead_of_the_five_that_wait() {
    beside(sharing(4), |scene| {
        let puts = puts(scene, 8);
        let get = get(scene);
        let offered = scene.now();
        let hit = scene.end(get, 4_000);
        assert_eq!(
            (hit.outcome, hit.admitted_us),
            (Outcome::Complete, Some(offered))
        );
        assert_eq!(hit.bytes(), payload(3_000, 9));
        assert!(
            (puts[3..].iter()).all(|id| scene.driver.admitted_us(*id) != Some(offered)),
            "a put past the share is admitted in a later turn"
        );
        all_published(scene, &puts);
    });
}

#[test]
fn a_get_that_comes_while_uploads_hold_their_whole_share_is_admitted_in_its_first_turn() {
    beside(sharing(4), |scene| {
        scene.silent = true;
        let puts = puts(scene, 5);
        scene.round();
        scene.round();
        assert_eq!(admitted(scene, &puts), 3, "the share of a session");
        let get = get(scene);
        let offered = scene.now();
        scene.round();
        assert_eq!(scene.driver.admitted_us(get), Some(offered));
        assert_eq!(admitted(scene, &puts), 3);
        scene.silent = false;
        assert_eq!(scene.end(get, 4_000).outcome, Outcome::Complete);
        all_published(scene, &puts);
    });
}

#[test]
fn a_client_of_puts_alone_fills_its_share_and_the_owner_refuses_none() {
    beside(sharing(4), |scene| {
        let puts = puts(scene, 9);
        scene.round();
        assert_eq!(scene.driver.client().live_uploads(), 3);
        all_published(scene, &puts);
    });
}

#[test]
fn a_put_cancelled_in_the_queue_leaves_the_get_behind_it_and_the_next_put_their_slots() {
    beside(sharing(4), |scene| {
        scene.silent = true;
        let puts = puts(scene, 5);
        let get = get(scene);
        assert!(scene.cancel(puts[3]));
        let offered = scene.now();
        scene.round();
        let Taken::Done(ended) = scene.take(puts[3]) else {
            panic!("the turn behind a cancel ends a waiting put");
        };
        assert_eq!(
            (ended.outcome, ended.admitted_us),
            (Outcome::NotStarted, None)
        );
        assert_eq!(scene.driver.admitted_us(get), Some(offered));
        assert_eq!(scene.driver.admitted_us(puts[4]), None);
        scene.silent = false;
        assert_eq!(scene.end(get, 4_000).outcome, Outcome::Complete);
        all_published(scene, &[puts[0], puts[1], puts[2], puts[4]]);
    });
}

#[test]
fn a_put_ahead_of_waiting_gets_takes_the_first_slot_that_a_get_leaves() {
    beside(sharing(4), |scene| {
        scene.silent = true;
        let held: Vec<_> = (0..4).map(|_| get(scene)).collect();
        scene.round();
        assert_eq!(admitted(scene, &held), 4, "gets hold every slot");
        let puts = puts(scene, 1);
        let later = [get(scene), get(scene)];
        assert!(scene.cancel(held[0]));
        scene.silent = false;
        while admitted(scene, &[puts[0], later[0]]) == 0 {
            scene.round();
        }
        assert_eq!(admitted(scene, &puts), 1);
        for id in held.into_iter().chain(later).chain(puts) {
            let _ = scene.end(id, 4_000);
        }
    });
}

#[test]
fn puts_fill_a_table_no_wider_than_their_share_and_a_get_takes_the_first_slot_one_leaves() {
    let sizes = Sizes {
        request_slots: Some(2),
        ..sharing(4)
    };
    beside(sizes, |scene| {
        scene.silent = true;
        let puts = puts(scene, 6);
        let get = get(scene);
        scene.round();
        assert_eq!((admitted(scene, &puts), admitted(scene, &[get])), (2, 0));
        scene.silent = false;
        while admitted(scene, &[puts[2], get]) == 0 {
            scene.round();
        }
        assert_eq!(
            admitted(scene, &[get]),
            1,
            "the turn that has a slot again serves the get, with {} of six puts admitted",
            admitted(scene, &puts)
        );
        assert_eq!(scene.end(get, 4_000).outcome, Outcome::Complete);
        all_published(scene, &puts);
    });
}

/// Two puts hold both slots of the table while a get waits for one and ends: by a cancel, and by its deadline. The third row has no get. Each row then offers two puts to the empty table in one turn.
#[test]
fn a_get_that_left_the_queue_keeps_no_slot_from_the_puts_behind_it() {
    let sizes = Sizes {
        request_slots: Some(2),
        ..sharing(4)
    };
    let rows = [Some(Outcome::Cancelled), Some(Outcome::Expired), None];
    let held = rows.map(|row| {
        let mut held = 0;
        beside(sizes, |scene| {
            scene.silent = true;
            let first = puts(scene, 2);
            let get = row.map(|left| {
                let wait_us = if left == Outcome::Expired {
                    1_000
                } else {
                    WAIT_US
                };
                (scene.submit(key(1), Request::Get, &[], wait_us), left)
            });
            scene.round();
            assert_eq!(admitted(scene, &first), 2, "premise: puts hold both slots");
            if let Some((get, left)) = get {
                if left == Outcome::Cancelled {
                    assert!(scene.cancel(get));
                }
                let ended = scene.end(get, 20);
                assert_eq!((ended.outcome, ended.admitted_us), (left, None));
            }
            scene.silent = false;
            all_published(scene, &first);
            while scene.driver.client().admission_state().0.live() > 0 {
                scene.round();
            }
            let fresh = [put(scene, 2), put(scene, 3)];
            scene.round();
            held = admitted(scene, &fresh);
            all_published(scene, &fresh);
        });
        held
    });
    assert_eq!(held, [2, 2, 2], "the slots that two fresh puts hold");
}

#[test]
fn a_later_boot_s_ready_replaces_the_share_that_the_boot_before_it_stated() {
    for (first, second, held) in [(4, 1, (4, 0)), (1, 4, (3, 1))] {
        let sizes = sharing(first);
        scene_of(0x695, slot_zero, &[], sizes, 1, |mut scene| {
            scene.open(1);
            scene.kill();
            scene.launch_under(sharing(second).owner);
            let now = scene.now();
            scene.counted(|driver| driver.lose_session(now));
            scene.open(2);
            let sessions = scene.driver.client_mut().sessions_mut();
            let session = sessions.active(PeerId(0)).expect("the session is active");
            assert_eq!(session.epoch, 1, "each boot numbers its first session 1");
            scene.silent = true;
            let puts = puts(&mut scene, 4);
            let get = get(&mut scene);
            scene.round();
            assert_eq!((admitted(&scene, &puts), admitted(&scene, &[get])), held);
            scene.silent = false;
            assert_eq!(scene.end(get, 4_000).outcome, Outcome::Missing);
            for put in puts {
                let _ = scene.end(put, 4_000);
            }
            scene.drain();
        });
    }
}

fn as_zero_or_not(word: u16) -> u16 {
    word.min(1)
}

fn as_no_word_above_one(word: u16) -> u16 {
    if word & 0xFF <= 1 { word } else { 0 }
}

fn pair_of_builds(
    ahead: u32,
    older_client: Option<fn(u16) -> u16>,
) -> (usize, usize, Vec<Option<Status>>) {
    let mut read = None;
    beside(sharing(ahead), |scene| {
        if let Some(read) = older_client {
            scene.driver.client_mut().reread(read);
        }
        scene.silent = true;
        let puts = puts(scene, 4);
        let get = get(scene);
        scene.round();
        let held = (admitted(scene, &puts), admitted(scene, &[get]));
        scene.silent = false;
        let ends: Vec<_> = (puts.iter())
            .map(|id| scene.end(*id, 4_000).status)
            .collect();
        assert_eq!(scene.end(get, 4_000).outcome, Outcome::Complete);
        read = Some((held.0, held.1, ends));
    });
    read.expect("the scene ran")
}

#[test]
fn an_owner_that_states_a_share_holds_the_newer_client_to_it_and_leaves_the_older_one_as_it_is() {
    let shared = (3, 1, vec![None; 4]);
    let filled = (4, 0, vec![None, None, None, Some(Status::RequestPressure)]);
    assert_eq!(pair_of_builds(4, None), shared, "both ends newer");
    assert_eq!(pair_of_builds(1, None), filled, "a newer client alone");
    for older in [as_zero_or_not, as_no_word_above_one] {
        assert_eq!(
            pair_of_builds(4, Some(older)),
            filled,
            "a newer owner alone"
        );
        assert_eq!(pair_of_builds(1, Some(older)), filled, "both ends older");
    }
}
