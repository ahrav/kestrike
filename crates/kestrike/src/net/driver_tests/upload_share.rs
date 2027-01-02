//! The driver admits a GET on its first turn even when three uploads fill the session's upload share, counts once the put that either arm of the share's gate turns away, and counts a put's wait for a source slot once, under a mark of its own, in the turn of the supply that fails, its admission's among them.

use crate::net::OwnerConfig;
use crate::net::datagram::PeerId;
use crate::net::driver::{OperationId, Outcome, PutRefusals, Request, Taken};
use crate::net::frame::Status;
use crate::net::geometry::FRAGMENT_LEN;
use crate::net::link::TxRelease;
use crate::net::owner_tests::{FOUR_SLOTS, key, payload};
use crate::net::put::PutConfig;
use crate::storage::owner_fixture::Shape;

use super::sessions::put_of;
use super::{SIZES, Scene, Sizes, TurnedDown, scene_of, scene_sized, slot_zero, turned_down};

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

fn puts(scene: &mut Scene<'_, '_>, count: u8) -> Vec<OperationId> {
    (0..count)
        .map(|at| {
            let (asked, bytes) = put_of(300, u64::from(at));
            scene.submit(key(2 + at), asked, &bytes, WAIT_US)
        })
        .collect()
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

/// A put that the session's upload share turns away counts once for request pressure, while a request slot stands free. Under a share of three uploads, five puts are submitted beside an owner that takes no turn. Two turns pass: the engine admits three puts, which leaves one of the client's four request slots free, and refuses the fourth in each turn because the live uploads hold their share. The pass offers the fifth in no turn behind that refusal. The driver counts one put, the fourth, and no other member moves: the engine gives the share's gate as request pressure, and the fifth was refused by no engine.
#[test]
fn a_put_the_upload_share_turns_away_counts_once_for_request_pressure_beside_a_free_request_slot() {
    beside(sharing(4), |scene| {
        scene.silent = true;
        let before = turned_down(scene);
        let puts = puts(scene, 5);
        scene.round();
        scene.round();
        let (census, _) = scene.driver.client().admission_state();
        assert_eq!(
            (admitted(scene, &puts), census.active, census.draining),
            (3, 3, 0),
            "premise: the share admits three puts, which hold three of the four request slots"
        );
        let once = TurnedDown {
            puts: PutRefusals {
                request_pressure: 1,
                ..before.puts
            },
            ..before
        };
        assert_eq!(
            turned_down(scene),
            once,
            "the fourth put, once behind two turns, and the fifth, which no turn offered, not at all"
        );
        scene.silent = false;
        all_published(scene, &puts);
    });
}

/// The source slots that a device reference holds at this call, and those that hold a fragment while none does. The reading is of who holds each slot now: it does not tell whether a send ever handed the fragment to the link.
fn sources(scene: &Scene<'_, '_>) -> (usize, usize) {
    let sources = scene.driver.client().sources();
    let lent = sources.iter().filter(|slot| slot.device_held());
    let copied = sources
        .iter()
        .filter(|slot| slot.piece().is_some() && !slot.device_held());
    (lent.count(), copied.count())
}

/// THE WAIT IS COUNTED AT THE SUPPLY THAT FAILS: a put of one fragment that finds no source slot at its admission counts its wait there, though the step of the next turn supplies it. The link withholds the device's reference to each delivered PUT DATA. A put of three fragments publishes, so device references hold three of the client's four source slots and the fourth is the last free one. The owner then takes no turn. A put of one fragment is admitted in its first turn, and that admission supplies its fragment ahead of the owner's READY: the engine keeps the last free slot for an upload that holds its READY and refuses the fragment, which is the put's wait for a source slot. The link then returns one reference, with no datagram, and the step of the next turn copies the fragment into a slot. The count reads one behind the admission's turn and one behind the step's. A count read from the wait that a turn's step leaves reads zero behind both turns: the first turn's step ran ahead of the admission, and the second's left no wait.
#[test]
fn a_put_of_one_fragment_that_finds_no_source_slot_at_its_admission_counts_its_wait_there() {
    beside(sharing(4), |scene| {
        scene.net.borrow_mut().set_tx_release(TxRelease::Withheld);
        let (asked, bytes) = put_of(3 * FRAGMENT_LEN as usize, 7);
        let first = scene.submit(key(2), asked, &bytes, WAIT_US);
        assert_eq!(scene.end(first, 4_000).outcome, Outcome::Published);
        scene.silent = true;
        scene.round();
        let before = turned_down(scene);
        assert_eq!(
            (
                sources(scene),
                scene.net.borrow().withheld(),
                before.source_waits
            ),
            ((3, 0), 3, 0),
            "premise: device references hold three of the four source slots, no other slot holds a fragment, and the put of three fragments waited for none"
        );
        let (asked, bytes) = put_of(300, 8);
        let second = scene.submit(key(3), asked, &bytes, WAIT_US);
        let offered = scene.now();
        scene.round();
        assert_eq!(
            (scene.driver.admitted_us(second), sources(scene)),
            (Some(offered), (3, 0)),
            "premise: the engine admitted the put in its first turn and took no fragment of it"
        );
        let once = TurnedDown {
            source_waits: 1,
            ..before
        };
        assert_eq!(
            turned_down(scene),
            once,
            "the supply at the put's admission found the last free slot kept"
        );
        scene.net.borrow_mut().return_tx(0);
        scene.round();
        assert_eq!(
            sources(scene),
            (2, 1),
            "premise: one reference returned, and the next turn's step copied the put's fragment into a slot"
        );
        assert_eq!(
            turned_down(scene),
            once,
            "the step that supplied the fragment counts nothing more"
        );
        scene.net.borrow_mut().release_tx();
        (scene.net.borrow_mut()).set_tx_release(TxRelease::AtDelivery);
        scene.silent = false;
        assert_eq!(scene.end(second, 4_000).outcome, Outcome::Published);
    });
}

/// A scene of [`beside`] in which device references hold each of the client's four source slots: the link withholds the device's reference to each delivered PUT DATA, and a put of four fragments publishes. The owner then takes no turn. `body` runs behind the premise; it has the link return the references and lets the owner take its turns again.
fn with_every_source_slot_held(body: impl FnOnce(&mut Scene<'_, '_>)) {
    beside(sharing(4), |scene| {
        scene.net.borrow_mut().set_tx_release(TxRelease::Withheld);
        let (asked, bytes) = put_of(4 * FRAGMENT_LEN as usize, 7);
        let first = scene.submit(key(2), asked, &bytes, WAIT_US);
        assert_eq!(scene.end(first, 4_000).outcome, Outcome::Published);
        scene.silent = true;
        scene.round();
        assert_eq!(
            (sources(scene), scene.net.borrow().withheld()),
            ((4, 0), 4),
            "premise: device references hold each of the four source slots"
        );
        body(scene);
    });
}

/// THE WAIT'S MARK IS NOT THE MARK OF REQUEST PRESSURE: a put that an engine refused for request pressure and that then finds no source slot counts once under each. Device references hold every source slot. Three gets in flight hold three of the engine's four request slots, and the fourth is held by the put that the fixture published, whose upload stays live while the device holds its fragments. A put of one fragment is offered and refused for a request slot: the driver counts it for request pressure. The owner then takes its turns, the gets end and leave their request slots, and the engine admits the put while the device references still hold every source slot: the supply at its admission finds none, and the driver counts the put's wait.
///
/// The case rejects a driver that keeps the wait's mark on the bit of request pressure: its put holds that mark at its first wait and counts no wait. A wait marked on the bit of another cause passes this case: the put meets no other cause here.
#[test]
fn a_put_refused_for_request_pressure_that_then_finds_no_source_slot_counts_once_under_each() {
    with_every_source_slot_held(|scene| {
        let held: Vec<_> = (0..3).map(|_| get(scene)).collect();
        scene.round();
        scene.round();
        let (census, _) = scene.driver.client().admission_state();
        assert_eq!(
            (
                admitted(scene, &held),
                scene.driver.client().live_uploads(),
                census.active + census.draining
            ),
            (3, 1, 4),
            "premise: three gets and the published put, whose upload stays live while the device holds its fragments, hold the four request slots"
        );
        let before = turned_down(scene);
        let (asked, bytes) = put_of(300, 8);
        let put = scene.submit(key(3), asked, &bytes, WAIT_US);
        scene.round();
        let refused = TurnedDown {
            puts: PutRefusals {
                request_pressure: 1,
                ..before.puts
            },
            ..before
        };
        assert_eq!(
            (turned_down(scene), scene.driver.admitted_us(put)),
            (refused, None),
            "the engine refused the put a request slot, and the driver counted it for request pressure"
        );
        scene.silent = false;
        for _ in 0..400 {
            if scene.driver.admitted_us(put).is_some() {
                break;
            }
            scene.round();
        }
        assert!(
            scene.driver.admitted_us(put).is_some() && sources(scene) == (4, 0),
            "premise: the engine admitted the put while device references hold every source slot"
        );
        let both = TurnedDown {
            source_waits: 1,
            ..refused
        };
        assert_eq!(
            turned_down(scene),
            both,
            "the put counts once for request pressure and once for its wait"
        );
        scene.net.borrow_mut().release_tx();
        (scene.net.borrow_mut()).set_tx_release(TxRelease::AtDelivery);
        assert_eq!(scene.end(put, 4_000).outcome, Outcome::Published);
        for id in held {
            let _ = scene.end(id, 4_000);
        }
        assert_eq!(
            turned_down(scene),
            both,
            "the put's later supplies and its ending add nothing"
        );
    });
}

/// EACH PUT COUNTS ITS OWN WAIT: two puts that each find no source slot count two. Device references hold every source slot. Two puts of one fragment are submitted and admitted in one turn, and the supply at each admission finds no slot.
///
/// The case rejects a driver that keeps one mark of a wait for all its puts, which counts one.
#[test]
fn two_puts_that_each_find_no_source_slot_count_two_waits() {
    with_every_source_slot_held(|scene| {
        let before = turned_down(scene);
        let puts: Vec<_> = (0..2u8)
            .map(|at| {
                let (asked, bytes) = put_of(300, 8 + u64::from(at));
                scene.submit(key(3 + at), asked, &bytes, WAIT_US)
            })
            .collect();
        scene.round();
        assert_eq!(
            (admitted(scene, &puts), sources(scene)),
            (2, (4, 0)),
            "premise: the engine admitted both puts and took no fragment of either"
        );
        let twice = TurnedDown {
            source_waits: 2,
            ..before
        };
        assert_eq!(turned_down(scene), twice, "one wait for each put");
        scene.round();
        assert_eq!(
            turned_down(scene),
            twice,
            "a second turn in which both wait adds nothing"
        );
        scene.net.borrow_mut().release_tx();
        (scene.net.borrow_mut()).set_tx_release(TxRelease::AtDelivery);
        scene.silent = false;
        all_published(scene, &puts);
    });
}

/// THE SECOND ARM OF THE SHARE'S GATE COUNTS AS THE FIRST: a put that the engine refuses to keep the one request slot left for a get counts once for request pressure, with room under both caps. Under a share of three uploads over four request slots, two puts and a get are admitted beside an owner that takes no turn: two live uploads stand below the share, and three of the four request slots are held. A third put is then refused in each of two turns: one slot is left, a get holds a slot, and the uploads hold half of the slots. The driver counts the third put once, and no other member moves.
///
/// The case rejects a driver that counts a put's request pressure only where the uploads hold their stated share or no request slot is free, which counts nothing here.
#[test]
fn a_put_refused_to_keep_the_last_request_slot_for_a_get_counts_once_with_room_under_both_caps() {
    beside(sharing(4), |scene| {
        scene.silent = true;
        let mut ids = puts(scene, 2);
        let get = get(scene);
        scene.round();
        scene.round();
        let (census, _) = scene.driver.client().admission_state();
        assert_eq!(
            (
                admitted(scene, &ids),
                admitted(scene, &[get]),
                scene.driver.client().live_uploads(),
                census.active,
                census.draining
            ),
            (2, 1, 2, 3, 0),
            "premise: two live uploads stand below the share of three, and they and the get hold three of the four request slots"
        );
        let before = turned_down(scene);
        let (asked, bytes) = put_of(300, 9);
        let third = scene.submit(key(9), asked, &bytes, WAIT_US);
        scene.round();
        scene.round();
        let (census, _) = scene.driver.client().admission_state();
        assert_eq!(
            (
                scene.driver.admitted_us(third),
                scene.driver.client().live_uploads(),
                census.active,
                census.draining
            ),
            (None, 2, 3, 0),
            "premise: the engine admitted the third put in neither turn, with a request slot free and the uploads below their share"
        );
        let once = TurnedDown {
            puts: PutRefusals {
                request_pressure: 1,
                ..before.puts
            },
            ..before
        };
        assert_eq!(
            turned_down(scene),
            once,
            "the third put, once behind two turns that each refused it"
        );
        scene.silent = false;
        assert_eq!(scene.end(get, 4_000).outcome, Outcome::Complete);
        ids.push(third);
        all_published(scene, &ids);
    });
}
