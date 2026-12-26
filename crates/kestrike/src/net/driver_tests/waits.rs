//! The waits for local buffer capacity that no datagram brings back, held through the driver over the simulated link: what a turn returns while an INVALIDATE stays unsent and while a put waits for a source slot, the turn that offers each again, what a get that waits for receive room leaves as it was, and what bounds an offer taken behind a poll whose send took nothing.
//!
//! Every case turns one driver beside one owner, as the scenes of the parent module do, and asserts its premise ahead of its claim: that the transport took no frame, that a device reference holds every source slot, that no datagram stands toward the driver. The interval is the lesser of the client's fetch and upload retry intervals, which the fixtures set to 3,000 microseconds each and three cases set apart.

use crate::net::driver::{OperationId, Outcome, Request, SessionPolicy, Taken};
use crate::net::frame::Kind;
use crate::net::geometry::FRAGMENT_LEN;
use crate::net::link::{Faults, TxRelease};
use crate::net::owner_tests::{key, payload};
use crate::net::requests::RequestId;
use crate::net::rules::Message;

use super::sessions::put_of;
use super::{POLICY, ROUND_US, SIZES, Scene, Sizes, scene, scene_sized, slot_zero};

/// The interval of the fixtures' client: its fetch and its upload retry interval, 3,000 microseconds each.
const INTERVAL_US: u64 = 3_000;

/// The interval every invalidate of these cases asks for.
const ASKED: Request = Request::Invalidate { low: 0, high: 9 };

/// Faults under which every send call toward the owner takes nothing: it fails where `failing`, and would block otherwise.
fn no_send(failing: bool) -> Faults {
    let (error, would_block) = if failing { (100, 0) } else { (0, 100) };
    Faults {
        error,
        would_block,
        ..Faults::default()
    }
}

/// The request field of the INVALIDATE that stands newest on the link toward the owner.
fn invalidate_toward_owner(scene: &Scene<'_, '_>) -> Option<u64> {
    let newest = scene.net.borrow().peek(1)?;
    let header = Message::decode(0, 1, 0, &newest).header?;
    (header.kind == Kind::Invalidate).then_some(header.request)
}

/// An INVALIDATE the engine left unsent is offered again one interval of the engine's client on. The owner takes no turn, so no datagram reaches the driver, and every send call toward it takes nothing, once by blocking and once by failing. The turn that offers the INVALIDATE leaves it unsent and returns its own time plus the interval. The link then takes sends again, which no datagram tells the driver, and the turn at the returned time sends the INVALIDATE under the second request field: the refused offer spent the first. Two more invalidates then wait behind a link that takes nothing again: the turn returns the deadline of the one that is due inside the interval, and the turn at that deadline, which ends that one `Expired` and the other by its cancel, returns the deadline of the sent invalidate alone. A driver that asks for a turn at once behind each unsent INVALIDATE returns its own time in the first of these turns.
#[test]
fn an_unsent_invalidate_is_offered_again_one_interval_behind_the_turn_that_left_it_unsent() {
    for failing in [false, true] {
        scene(0x1D7, |mut scene| {
            scene.open(1);
            scene.silent = true;
            scene.round();
            assert_eq!(scene.round(), None, "premise: an idle driver names no turn");
            scene.net.borrow_mut().set_faults(1, no_send(failing));
            let id = scene.submit(key(1), ASKED, &[], 40_000);
            let (now, carried) = (scene.now(), scene.net.borrow().carried());
            let next = scene.round();
            assert_eq!(
                (scene.driver.admitted_us(id), scene.net.borrow().carried()),
                (None, carried),
                "premise: the transport took no frame, so the INVALIDATE waits unsent"
            );
            let hinted = now + INTERVAL_US;
            assert_eq!(
                next,
                Some(hinted),
                "the turn behind an unsent INVALIDATE, with sends that fail: {failing}"
            );
            // The room returns with no datagram: the owner takes no turn, and nothing stands toward the driver.
            scene.net.borrow_mut().set_faults(1, Faults::default());
            let toward_driver = scene.net.borrow().pending(0);
            assert_eq!(toward_driver, 0, "premise: no datagram tells the driver");
            scene.turn = hinted / ROUND_US;
            scene.round();
            assert_eq!(
                (
                    scene.driver.admitted_us(id),
                    invalidate_toward_owner(&scene)
                ),
                (Some(hinted), Some(2)),
                "the hinted turn sends the INVALIDATE, behind the request field the refused offer spent"
            );
            // AN EARLIER DEADLINE OR A CANCEL WINS.
            scene.net.borrow_mut().set_faults(1, no_send(failing));
            let short = scene.submit(key(2), ASKED, &[], 1_000);
            let cancelled = scene.submit(key(3), ASKED, &[], 30_000);
            let due = scene.now() + 1_000;
            assert_eq!(scene.round(), Some(due), "a deadline inside the interval");
            assert!(
                scene.cancel(cancelled),
                "an unsent invalidate takes its cancel"
            );
            scene.turn = due / ROUND_US;
            let next = scene.round();
            let ended = [short, cancelled].map(|id| match scene.take(id) {
                Taken::Done(terminal) => Some(terminal.outcome),
                _ => None,
            });
            assert_eq!(
                (ended, next),
                (
                    [Some(Outcome::Expired), Some(Outcome::Cancelled)],
                    Some(now + 40_000)
                ),
                "behind the deadline and the cancel no INVALIDATE waits, and the sent one's deadline is left"
            );
            scene.net.borrow_mut().set_faults(1, Faults::default());
            scene.silent = false;
            assert_eq!(scene.end(id, 100).outcome, Outcome::Acknowledged);
            scene.drain();
        });
    }
}

/// The source slots that hold a fragment, and those of them a device reference holds.
fn held(scene: &Scene<'_, '_>) -> (usize, usize) {
    let sources = scene.driver.client().sources();
    let pieces = sources.iter().filter(|slot| slot.piece().is_some());
    let lent = sources.iter().filter(|slot| slot.device_held());
    (pieces.count(), lent.count())
}

/// A put of eight fragments under `sizes`, with a wait of `wait_us`, driven over a link that withholds the device's reference to each delivered PUT DATA until `body` finds each of the client's four source slots holding a fragment the owner's receipt has passed, under a device reference, with the owner still and no datagram toward the driver. `body` gets the put's deadline. Ahead of the owner's first answer the put stands ahead of its grant, and the turn then returns the engine's own time, which lies more than the client's interval out: NO ADDED WAKE. Behind `body` the link returns every reference and the put publishes.
fn with_a_put_that_waits_for_a_source_slot(
    sizes: Sizes,
    wait_us: u64,
    body: impl FnOnce(&mut Scene<'_, '_>, u64),
) {
    let (asked, bytes) = put_of(8 * FRAGMENT_LEN as usize, 7);
    scene_sized(0x1D8, slot_zero, &[], sizes, |mut scene| {
        scene.open(1);
        scene.net.borrow_mut().set_tx_release(TxRelease::Withheld);
        scene.silent = true;
        let deadline_us = scene.now() + wait_us;
        let id = scene.submit(key(2), asked, &bytes, wait_us);
        scene.round();
        let now = scene.now();
        let next = scene.round();
        let (own, interval) = {
            let client = scene.driver.client();
            (client.next_deadline_us(), client.capacity_interval_us())
        };
        assert!(
            next == own && next.is_some_and(|at| at > now + interval),
            "a put ahead of its grant returned {next:?} at {now}, beside the engine's own {own:?}"
        );
        scene.silent = false;
        // The owner takes its turns until it holds the first four fragments and its receipt of them reached the driver.
        let receipt = |scene: &Scene<'_, '_>| {
            let read = scene.driver.client().put_receipt(RequestId::from_wire(0));
            read.map(|(_, base, _)| base)
        };
        for _ in 0..400 {
            if receipt(&scene) == Some(4) {
                break;
            }
            scene.round();
        }
        scene.silent = true;
        scene.round();
        scene.round();
        let link = (scene.net.borrow().withheld(), scene.net.borrow().pending(0));
        assert_eq!(
            (receipt(&scene), held(&scene), link),
            (Some(4), (4, 4), (4, 0)),
            "premise: the receipt passed four fragments, a device reference holds the slot of each, the link withholds each reference, and no datagram stands toward the driver"
        );
        body(&mut scene, deadline_us);
        scene.net.borrow_mut().release_tx();
        (scene.net.borrow_mut()).set_tx_release(TxRelease::AtDelivery);
        scene.silent = false;
        assert_eq!(scene.end(id, 4_000).outcome, Outcome::Published);
        scene.drain();
    });
}

/// A put whose next fragment waits for a source slot is supplied within the lesser retry interval of its client. The client's fetch retry interval is 1,000 microseconds and its upload retry interval 3,000, so the engine's own upload timer names times up to 3,000 microseconds out. With every source slot under a device reference, each of 40 turns returns a time at most 1,000 microseconds behind its own. The link then returns one reference, with no datagram, behind a turn, and the turn at the time that turn returned supplies the put's next fragment into the returned slot. A driver that leaves such a put to the engine's timer and its deadline returns a later time in the first of the 40 turns that stands more than 1,000 microseconds ahead of the engine's next resend.
#[test]
fn a_put_without_a_source_slot_is_supplied_within_the_lesser_retry_interval_of_its_client() {
    let sizes = Sizes {
        retries: Some((1_000, 3_000)),
        ..SIZES
    };
    with_a_put_that_waits_for_a_source_slot(sizes, 400_000, |scene, _| {
        for _ in 0..40 {
            let now = scene.now();
            let next = scene.round();
            assert!(
                next.is_some_and(|at| at <= now + 1_000),
                "a put that waits for a source slot returned {next:?} at {now}"
            );
        }
        assert_eq!(held(scene), (4, 4), "premise: the put waited throughout");
        let hinted = scene.round().expect("a pending put names a turn");
        scene.net.borrow_mut().return_tx(0);
        scene.turn = scene.turn.max(hinted.div_ceil(ROUND_US));
        scene.round();
        assert_eq!(
            held(scene),
            (4, 3),
            "the hinted turn supplied the next fragment into the slot whose reference returned"
        );
    });
}

/// AN INTERVAL OF ZERO ARMS NOTHING: a put that waits for a source slot then keeps its deadline. The client's fetch retry interval is zero, which makes its interval zero, and its upload retry interval is a second, far behind the put's deadline, so the engine's own timer names the put's deadline too. With every source slot under a device reference the turn returns that deadline. A driver that arms an interval of zero for the put returns its own time.
#[test]
fn under_an_interval_of_zero_a_put_without_a_source_slot_keeps_its_deadline() {
    let policy = SessionPolicy {
        silence_floor_us: 1_000_000,
        ..POLICY
    };
    let sizes = Sizes {
        retries: Some((0, 1_000_000)),
        policy,
        ..SIZES
    };
    with_a_put_that_waits_for_a_source_slot(sizes, 40_000, |scene, deadline_us| {
        let interval = scene.driver.client().capacity_interval_us();
        assert_eq!(interval, 0, "premise: the client's interval is zero");
        assert!(scene.now() < deadline_us, "premise: the put is not due");
        assert_eq!(scene.round(), Some(deadline_us));
    });
}

/// A GET GAINS NO WAKE: one refused for receive room changes no time a turn returns, and is admitted in the turn in which a request that reserved the boxes ends. The client's upload retry interval is 1,000 microseconds and its fetch retry interval 3,000, so its interval lies inside the time the gets' own retries name. Four gets of one stored key in flight hold the client's 16 receive boxes beside an owner that takes no turn. The turn behind a fifth get, which the engine refuses for receive room, returns the time the turn before it returned, more than the interval out. The owner then answers. THE PREMISE holds behind every turn from there on, each of which may copy fragments: the engine's reserved boxes are the initial grants, four boxes each, of the gets the engine holds, so no lease outlives the step that took it. The fifth get is admitted in the turn that ends the first of the four by the owner's reply. A driver that arms its interval for the waiting get returns a time 1,000 microseconds out in its turn; one that keeps a lease past its step, or offers ahead of its step, breaks the premise or admits the fifth a turn late.
#[test]
fn a_get_refused_for_receive_room_adds_no_wake_and_is_admitted_in_the_turn_that_ends_a_holder() {
    let stored = payload(30_000, 7);
    let sizes = Sizes {
        retries: Some((3_000, 1_000)),
        ..SIZES
    };
    let published = [(key(1), 0, stored.as_slice())];
    scene_sized(0x1D9, slot_zero, &published, sizes, |mut scene| {
        scene.open(1);
        scene.silent = true;
        let get = |scene: &mut Scene<'_, '_>| scene.submit(key(1), Request::Get, &[], 400_000);
        let holders: Vec<OperationId> = (0..4).map(|_| get(&mut scene)).collect();
        // The first round admits the four, and the second's poll sends their GETs.
        scene.round();
        scene.round();
        let without = scene.round();
        let fifth = get(&mut scene);
        let (now, refused) = (scene.now(), scene.driver.counters().refusals);
        let with = scene.round();
        assert_eq!(
            (
                scene.driver.admitted_us(fifth),
                scene.driver.counters().refusals.receive_pressure
            ),
            (None, refused.receive_pressure + 1),
            "premise: the engine refused the fifth get for receive room"
        );
        assert!(
            without.is_some_and(|at| at > now + 1_000),
            "premise: the turn's next work lies more than the client's interval out: {without:?}"
        );
        assert_eq!(
            with, without,
            "the turn behind a get that waits for receive room"
        );
        scene.silent = false;
        let mut pending: Vec<OperationId> = holders.iter().copied().chain([fifth]).collect();
        let mut ended = Vec::new();
        for _ in 0..3_000 {
            if pending.is_empty() {
                break;
            }
            scene.round();
            let (reserved, live) = {
                let client = scene.driver.client();
                let (census, _) = client.admission_state();
                (client.reserved(), census.active + census.draining)
            };
            assert_eq!(
                reserved,
                4 * live,
                "the premise: the reserved boxes are the initial grants of the {live} gets the engine holds"
            );
            pending.retain(|&id| match scene.take(id) {
                Taken::Done(terminal) => {
                    ended.push((id, terminal));
                    false
                }
                _ => true,
            });
        }
        assert!(pending.is_empty(), "each get ends");
        let replied = |id: &OperationId| {
            let terminal = &ended
                .iter()
                .find(|(ended, _)| ended == id)
                .expect("ended")
                .1;
            terminal.endpoint.map(|_| terminal.decided_us)
        };
        let first = holders.iter().filter_map(replied).min();
        let admitted = ended.iter().find(|(id, _)| *id == fifth).expect("ended");
        assert!(
            first.is_some(),
            "premise: a reply of the owner ended a holder"
        );
        assert_eq!(
            admitted.1.admitted_us, first,
            "the fifth get is admitted in the turn that ends the first holder"
        );
        scene.drain();
    });
}

/// An offer taken behind a poll whose send took nothing is bounded by the engine's retry time. Every send call toward the owner would block. A turn admits a first get, whose GET the next turn's poll offers and the port refuses; that turn's offers admit a second get behind the refused send. No turn at once follows: the turn returns a later time, within the engine's retry interval of the refused send. The port then takes sends, and the turn at the returned time sends both GETs. A driver whose turn leaves out the engine's own deadline names the gets' deadline, 400 milliseconds out.
#[test]
fn an_offer_taken_behind_a_poll_whose_send_took_nothing_waits_within_the_engines_retry() {
    scene(0x1DA, |mut scene| {
        scene.open(1);
        scene.silent = true;
        scene.net.borrow_mut().set_faults(1, no_send(false));
        let taken = |scene: &Scene<'_, '_>| {
            let fetch = scene.driver.counters().fetch;
            fetch.first_sends.iter().sum::<u64>()
        };
        let before = taken(&scene);
        let first = scene.submit(key(1), Request::Get, &[], 400_000);
        scene.round();
        let second = scene.submit(key(2), Request::Get, &[], 400_000);
        let now = scene.now();
        let next = scene.round();
        assert_eq!(
            (scene.driver.admitted_us(second), taken(&scene) - before),
            (Some(now), 0),
            "premise: the turn admitted the second get behind a poll whose send took nothing"
        );
        assert!(
            next.is_some_and(|at| now < at && at <= now + INTERVAL_US),
            "the turn behind that offer returned {next:?} at {now}"
        );
        scene.net.borrow_mut().set_faults(1, Faults::default());
        scene.turn = next.expect("a time").div_ceil(ROUND_US);
        scene.round();
        assert_eq!(
            taken(&scene) - before,
            2,
            "the turn at that time sends both GETs"
        );
        scene.silent = false;
        for id in [first, second] {
            assert_eq!(scene.end(id, 2_000).outcome, Outcome::Missing);
        }
        scene.drain();
    });
}
