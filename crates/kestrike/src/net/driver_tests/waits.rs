//! The waits for local buffer capacity that no datagram brings back, held through the driver over the simulated link: what a turn returns while an INVALIDATE stays unsent and while a put waits for a source slot, the turn that offers each again, what the driver counts of a put that waits for a source slot, what a get that waits for receive room leaves as it was, and what bounds an offer taken behind a poll whose send took nothing.
//!
//! Every case turns one driver beside one owner, as the scenes of the parent module do, and asserts its premise ahead of its claim: that the transport took no frame, that a device reference holds every source slot, that no datagram stands toward the driver. The interval is the lesser of the client's fetch and upload retry intervals, which the fixtures set to 3,000 microseconds each and three cases set apart.

use crate::net::OwnerConfig;
use crate::net::driver::{OperationId, Outcome, Request, SessionPolicy, Taken, take_refused};
use crate::net::frame::{Header, Kind, Status};
use crate::net::geometry::FRAGMENT_LEN;
use crate::net::link::{Faults, TxRelease};
use crate::net::owner_tests::{FOUR_SLOTS, key, payload};
use crate::net::put::PutConfig;
use crate::net::requests::RequestId;
use crate::net::rules::Message;
use crate::net::session::Caps;
use crate::net::upload::SupplyRefused;
use crate::storage::owner_fixture::Shape;

use super::sessions::put_of;
use super::{
    POLICY, ROUND_US, SIZES, Scene, Sizes, TurnedDown, failed_polls, scene, scene_sized, slot_zero,
    turned_down,
};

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

/// The header of the datagram that stands newest on the link toward the owner.
fn toward_owner(scene: &Scene<'_, '_>) -> Option<Header> {
    let newest = scene.net.borrow().peek(1)?;
    Message::decode(0, 1, 0, &newest).header
}

/// An INVALIDATE the engine left unsent is offered again one interval of the engine's client on. The owner takes no turn, so no datagram reaches the driver, and every send call toward it takes nothing, once by blocking and once by failing. The turn that offers the INVALIDATE leaves it unsent and returns its own time plus the interval. The link then takes sends again, which no datagram tells the driver, and the turn at the returned time sends the INVALIDATE under the second request field: the refused offer spent the first. Two more invalidates then wait behind a link that takes nothing again: the turn returns the deadline of the one that is due inside the interval, and the turn at that deadline, which ends that one `Expired` and the other by its cancel, returns the time of the sent invalidate's first WHO HOLDS question alone. A driver that asks for a turn at once behind each unsent INVALIDATE returns its own time in the first of these turns. No turn through the deadline's counts a failed poll: the send the link refused or failed in the turn that first offered the INVALIDATE was the offer's and no call of a poll, and the polls behind it count none of it.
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
            scene.turn_at(hinted);
            scene.round();
            let sent = toward_owner(&scene).map(|header| (header.kind, header.request));
            assert_eq!(
                (scene.driver.admitted_us(id), sent),
                (Some(hinted), Some((Kind::Invalidate, 2))),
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
            scene.turn_at(due);
            let next = scene.round();
            let ended = [short, cancelled].map(|id| match scene.take(id) {
                Taken::Done(terminal) => Some(terminal.outcome),
                _ => None,
            });
            assert_eq!(
                (ended, next),
                (
                    [Some(Outcome::Expired), Some(Outcome::Cancelled)],
                    Some(hinted + 3 * INTERVAL_US)
                ),
                "behind the deadline and the cancel no INVALIDATE waits, and the sent one's first question is left"
            );
            assert_eq!(
                failed_polls(&scene),
                (0, None),
                "an INVALIDATE the transport refuses or fails at its offer is no poll's failure"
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

/// [`with_a_put_of`] for a put of five fragments: four stand in the client's four source slots and the fifth waits for one.
fn with_a_put_that_waits_for_a_source_slot(
    sizes: Sizes,
    wait_us: u64,
    body: impl FnOnce(&mut Scene<'_, '_>, u64),
) {
    with_a_put_of(5, sizes, wait_us, body);
}

/// A put of `fragments` fragments, five or more, under `sizes`, with a wait of `wait_us`, driven over a link that withholds the device's reference to each delivered PUT DATA until `body` finds each of the client's four source slots holding a fragment the owner's receipt has passed, under a device reference, with the owner still and no datagram toward the driver. `body` gets the put's deadline. On the way the owner answers the BEGIN and then takes no turn for one round: the engine holds the put's lengths and names no first fragment ahead of the owner's grant, so that turn's step offers the engine no fragment and the driver counts nothing, and that turn returns the engine's own time, which lies more than the client's interval out where that interval lies inside the put's wait: NO ADDED WAKE. Behind `body` the link returns every reference and the put publishes.
fn with_a_put_of(
    fragments: usize,
    sizes: Sizes,
    wait_us: u64,
    body: impl FnOnce(&mut Scene<'_, '_>, u64),
) {
    let (asked, bytes) = put_of(fragments * FRAGMENT_LEN as usize, 7);
    scene_sized(0x1D8, slot_zero, &[], sizes, |mut scene| {
        scene.open(1);
        scene.net.borrow_mut().set_tx_release(TxRelease::Withheld);
        let deadline_us = scene.now() + wait_us;
        let id = scene.submit(key(2), asked, &bytes, wait_us);
        for _ in 0..3 {
            scene.round();
        }
        scene.silent = true;
        let now = scene.now();
        let next = scene.round();
        let (own, interval) = {
            let client = scene.driver.client();
            (client.next_deadline_us(), client.capacity_interval_us())
        };
        let prepared = toward_owner(&scene).map(|header| header.kind);
        assert_eq!(
            prepared,
            Some(Kind::PutPrepare),
            "premise: the engine took the put's lengths, and the owner has granted nothing"
        );
        assert!(
            next == own && (interval >= wait_us || next.is_some_and(|at| at > now + interval)),
            "a put ahead of its grant returned {next:?} at {now}, beside the engine's own {own:?}"
        );
        assert_eq!(
            turned_down(&scene),
            TurnedDown::default(),
            "a put that the engine names no first fragment for, ahead of the owner's grant, counts nothing"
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

/// A put whose next fragment waits for a source slot is supplied within the lesser retry interval of its client. The client's fetch retry interval is 1,000 microseconds and its upload retry interval 3,000, so the engine's own upload timer names times up to 3,000 microseconds out. With every source slot under a device reference, each of 40 turns returns the earlier of the engine's own time and its time plus 1,000 microseconds. The link then returns one reference, with no datagram, behind a turn, and the turn at the time that turn returned supplies the put's last fragment into the returned slot. The put then waits for no slot, and each turn that the engine's own time stands more than the interval behind returns that time. A driver that leaves such a put to the engine's timer and its deadline returns a later time in each of the 40 turns that stands more than the interval ahead of the engine's own time, one that asks for each next turn at once an earlier time, and one that keeps the wait behind the supply an earlier time in the last turns.
#[test]
fn a_put_without_a_source_slot_is_supplied_within_the_lesser_retry_interval_of_its_client() {
    let sizes = Sizes {
        retries: Some((1_000, 3_000)),
        ..SIZES
    };
    with_a_put_that_waits_for_a_source_slot(sizes, 400_000, |scene, _| {
        // A turn's time, the time it returned and the engine's own time behind it.
        let turn = |scene: &mut Scene<'_, '_>| {
            let (now, next) = (scene.now(), scene.round());
            (now, next, scene.driver.client().next_deadline_us())
        };
        let mut far = 0;
        for _ in 0..40 {
            let (now, next, own) = turn(scene);
            let paced = own.into_iter().chain([now + 1_000]).min();
            assert_eq!(next, paced, "a put that waits for a source slot, at {now}");
            far += u32::from(paced != own);
        }
        assert!(
            far > 0,
            "premise: a turn stood more than the interval ahead of the engine's own time"
        );
        assert_eq!(held(scene), (4, 4), "premise: the put waited throughout");
        let hinted = scene.round().expect("a pending put names a turn");
        scene.net.borrow_mut().return_tx(0);
        scene.turn_at(hinted);
        scene.round();
        assert_eq!(
            held(scene),
            (4, 3),
            "the hinted turn supplied the last fragment into the slot whose reference returned"
        );
        let mut alone = 0;
        for _ in 0..40 {
            let (now, next, own) = turn(scene);
            if own.is_some_and(|at| at > now + 1_000) {
                assert_eq!(next, own, "a put that waits for no slot, at {now}");
                alone += 1;
            }
        }
        assert!(
            alone > 0,
            "premise: the engine's own time stood more than the interval out"
        );
    });
}

/// A put's wait for a source slot counts once, at the first supply the engine refuses for want of a slot, and a turn ahead of the owner's grant, in which the step offers the engine no fragment, counts nothing, which the fixture holds at that turn; a fragment that the engine refuses as not ready has a case of its own below. With every source slot under a device reference the put's fifth fragment has been refused a slot, and the count reads one. Each of 40 further turns has the engine refuse that fragment again, and the count stays at one: it tells neither how many turns a put waited nor how long. The word of the refusals reads true behind the supply that counted the wait and false behind the 40 turns, which rejects a wait that moves its count and leaves the word unset.
#[test]
fn a_put_that_waits_for_a_source_slot_counts_once_through_forty_turns_that_wait() {
    // The fixture's premise on the turn ahead of the grant asks a client interval inside the engine's own upload timer.
    let sizes = Sizes {
        retries: Some((1_000, 3_000)),
        ..SIZES
    };
    with_a_put_that_waits_for_a_source_slot(sizes, 400_000, |scene, _| {
        let once = TurnedDown {
            source_waits: 1,
            ..TurnedDown::default()
        };
        assert_eq!(
            turned_down(scene),
            once,
            "the put, once, at the first supply that found no source slot"
        );
        assert_eq!(
            scene.driver.counters().put_source_waits,
            1,
            "the driver's counters hold the wait that the polling turn's accessor gives"
        );
        assert!(
            scene.driver.refusals_changed(),
            "the word of the refusals, behind the supply that counted the wait"
        );
        for _ in 0..40 {
            scene.round();
        }
        assert_eq!(held(scene), (4, 4), "premise: the put waited throughout");
        assert_eq!(
            turned_down(scene),
            once,
            "40 turns that each refused the fragment a slot add nothing"
        );
        assert!(
            !scene.driver.refusals_changed(),
            "the word of the refusals, behind 40 turns that counted nothing"
        );
    });
}

/// THE DEADLINE WINS over an interval that reaches past it: a put that waits for a source slot then returns its deadline. The client's fetch retry interval is 100,000 microseconds and its upload retry interval a second, so its interval and the engine's own upload timer both lie behind the put's deadline, 40,000 microseconds out. With every source slot under a device reference the turn returns that deadline. A driver that returns its time plus the interval in the deadline's place returns a later time, and one that asks for each next turn at once returns its own.
#[test]
fn a_put_without_a_source_slot_returns_its_deadline_where_the_interval_reaches_past_it() {
    let policy = SessionPolicy {
        silence_floor_us: 1_000_000,
        ..POLICY
    };
    let sizes = Sizes {
        retries: Some((100_000, 1_000_000)),
        policy,
        ..SIZES
    };
    with_a_put_that_waits_for_a_source_slot(sizes, 40_000, |scene, deadline_us| {
        let (now, interval) = (scene.now(), scene.driver.client().capacity_interval_us());
        assert!(
            now < deadline_us && now + interval > deadline_us,
            "premise: the put is not due, and the interval reaches past its deadline"
        );
        assert_eq!(scene.round(), Some(deadline_us));
    });
}

/// A GET GAINS NO WAKE: one refused for receive room changes no time a turn returns, and is admitted in the turn in which a request that reserved the boxes ends. The client's upload retry interval is 1,000 microseconds and its fetch retry interval 3,000, so its interval lies inside the time the gets' own retries name. Four gets of one stored key in flight hold the client's 16 receive boxes beside an owner that takes no turn. The turn behind a fifth get, which the engine refuses for receive room, returns the time the turn before it returned, more than the interval out. The owner then answers. THE PREMISE holds behind every turn from there on, each of which may copy fragments: the engine's reserved boxes are the initial grants, four boxes each, of the gets the engine holds, so no lease of an ended get stands behind a turn. The fifth get is admitted in the turn that ends the first of the four by the owner's reply. A driver that arms its interval for the waiting get returns a time 1,000 microseconds out in its turn; one that keeps a lease past its step, or offers ahead of its step, breaks the premise or admits the fifth a turn late.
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

/// An offer taken behind a poll whose send took nothing is bounded by the engine's retry time. Every send call toward the owner would block. A turn admits a first get, whose GET the next turn's poll offers and the port refuses; that turn's offers admit a second get behind the refused send. No turn at once follows: the turn returns a later time, within the engine's retry interval of the refused send, and that time is the engine's own, read from the engine's client behind the turn. The port then takes sends, and the turn at the returned time sends both GETs. A driver whose turn leaves out the engine's own deadline names the gets' deadline, 400 milliseconds out.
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
        // The engine's own time is the earliest the turn knows: the gets' deadline lies 400 milliseconds out, the policy's record holds no deadline, and no wait armed the interval.
        assert_eq!(
            next,
            scene.driver.client().next_deadline_us(),
            "the turn returns the engine's own time"
        );
        scene.net.borrow_mut().set_faults(1, Faults::default());
        scene.turn_at(next.expect("a time"));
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

fn with_a_put_of_twenty_fragments(
    window: u32,
    body: impl FnOnce(&mut Scene<'_, '_>, OperationId, &[u8]),
) {
    with_twenty_fragments_under(taking_one(window), body);
}

/// An owner's PUTs, one at once under `window`.
fn taking_one(window: u32) -> PutConfig {
    PutConfig {
        puts: 1,
        run_waiters: 1,
        window,
        ..FOUR_SLOTS.put
    }
}

/// The owner takes its PUTs as `put` states.
fn with_twenty_fragments_under(
    put: PutConfig,
    body: impl FnOnce(&mut Scene<'_, '_>, OperationId, &[u8]),
) {
    let owner = OwnerConfig {
        caps: Caps {
            window: put.window,
            ..FOUR_SLOTS.caps
        },
        put,
        ..FOUR_SLOTS
    };
    let sizes = Sizes {
        batch: 32,
        sources: Some(32),
        owner,
        shape: Some(Shape {
            units: 512,
            slots: 16,
        }),
        ..SIZES
    };
    let (asked, bytes) = put_of(20 * FRAGMENT_LEN as usize - 200, 7);
    scene_sized(0x1D9, slot_zero, &[], sizes, |mut scene| {
        scene.open(1);
        let id = scene.submit(key(2), asked, &bytes, 1_000_000);
        body(&mut scene, id, &bytes);
    });
}

fn copied(scene: &Scene<'_, '_>) -> usize {
    let slots = scene.driver.client().sources().iter();
    slots.filter(|slot| slot.piece().is_some()).count()
}

fn standing_data(scene: &Scene<'_, '_>) -> Vec<u32> {
    let mut sent = Vec::new();
    scene.net.borrow_mut().retain(1, |bytes| {
        let header = Message::decode(0, 1, 0, bytes).header;
        let data = header.filter(|header| header.kind == Kind::PutData);
        sent.extend(data.map(|header| header.index));
        true
    });
    sent
}

/// The scene stands behind the turn that read the owner's READY and copied the first piece, and the owner takes no turn.
fn behind_the_first_piece(scene: &mut Scene<'_, '_>) -> Option<u64> {
    for _ in 0..1_000 {
        let next = scene.round();
        if copied(scene) > 0 {
            scene.silent = true;
            assert!(
                standing_data(scene).is_empty(),
                "premise: no fragment has left"
            );
            return next;
        }
    }
    panic!("the owner grants the put");
}

#[test]
fn a_put_of_twenty_fragments_copies_and_sends_eight_a_turn() {
    let rows = [
        (
            32,
            [(8, 0, true), (16, 8, true), (20, 16, true), (20, 20, false)],
        ),
        (
            4,
            [(8, 0, true), (16, 4, true), (20, 4, false), (20, 4, false)],
        ),
    ];
    for (window, expected) in rows {
        with_a_put_of_twenty_fragments(window, |scene, id, bytes| {
            let mut next = behind_the_first_piece(scene);
            let mut turns = Vec::new();
            for turn in 0..4 {
                if turn > 0 {
                    next = scene.round();
                }
                let now = scene.now() - ROUND_US;
                let sent = standing_data(scene);
                assert_eq!(sent, (0..sent.len() as u32).collect::<Vec<_>>());
                let at_once = next.is_some_and(|at| at <= now);
                turns.push((copied(scene), sent.len(), at_once));
            }
            assert_eq!(turns, expected, "a window of {window}");
            scene.silent = false;
            assert_eq!(scene.end(id, 4_000).outcome, Outcome::Published);
            let get = scene.submit(key(2), Request::Get, &[], 400_000);
            assert_eq!(scene.end(get, 4_000).bytes(), bytes);
            scene.drain();
        });
    }
}

#[test]
fn a_put_cancelled_between_two_pieces_copies_no_more_and_publishes_nothing() {
    with_a_put_of_twenty_fragments(32, |scene, id, _| {
        behind_the_first_piece(scene);
        assert!(scene.cancel(id));
        for _ in 0..4 {
            scene.round();
        }
        let sent = standing_data(scene);
        assert!(sent.len() <= 8, "{sent:?}");
        scene.silent = false;
        assert_ne!(scene.end(id, 4_000).outcome, Outcome::Published);
        let get = scene.submit(key(2), Request::Get, &[], 400_000);
        assert_eq!(scene.end(get, 4_000).outcome, Outcome::Missing);
        scene.drain();
    });
}

#[test]
fn a_byte_changed_in_the_first_piece_ahead_of_the_second_ends_the_put_and_publishes_nothing() {
    with_a_put_of_twenty_fragments(32, |scene, id, _| {
        behind_the_first_piece(scene);
        let mut slots = scene.driver.client().sources().iter();
        let slot = slots.position(|slot| slot.piece().is_some());
        let slot = slot.expect("the first piece's slot");
        scene.driver.client_mut().change_source(slot, 4_000);
        scene.round();
        assert_eq!(copied(scene), 16, "premise: the second piece came behind");
        scene.silent = false;
        let ended = scene.end(id, 8_000);
        assert_eq!(
            (ended.outcome, ended.status),
            (Outcome::Failed, Some(Status::IntegrityError))
        );
        let get = scene.submit(key(2), Request::Get, &[], 400_000);
        assert_eq!(scene.end(get, 4_000).outcome, Outcome::Missing);
        scene.drain();
    });
}

/// The owner is gone and the put copies ahead of a READY, so it has heard nothing since its admission. A turn that copies a piece of it asks WHO HOLDS where that turn comes three retry intervals behind the admission, and one that comes a round sooner does not.
#[test]
fn a_put_that_copies_ahead_of_its_ready_asks_for_the_holder_of_a_silent_owner() {
    let put = PutConfig {
        ahead: 1,
        ahead_large: 32,
        ..taking_one(32)
    };
    for (sooner_us, asks) in [(ROUND_US, 0), (0, 1)] {
        with_twenty_fragments_under(put, |scene, id, _| {
            scene.silent = true;
            while copied(scene) == 0 {
                scene.round();
            }
            let admitted_us = scene.driver.admitted_us(id).expect("the put is admitted");
            assert_eq!(copied(scene), 8, "premise: a second piece is owed");
            scene.turn_at(admitted_us + 3 * INTERVAL_US - sooner_us);
            scene.round();
            let mut asked = 0;
            scene.net.borrow_mut().retain(1, |bytes| {
                let header = Message::decode(0, 1, 0, bytes).header;
                asked += usize::from(header.is_some_and(|header| header.kind == Kind::WhoHolds));
                true
            });
            assert_eq!((copied(scene), asked), (16, asks));
        });
    }
}

/// ONE PUT COUNTS ONE WAIT, whichever of its fragments wait: a put of six fragments whose fifth and then whose sixth fragment find no source slot counts once. With every source slot under a device reference the engine refuses the put's fifth fragment a slot, and the count reads one. The link then returns one reference, with no datagram: the next turn's step copies the fifth fragment into the returned slot, and the engine refuses the sixth a slot. The count stays at one.
///
/// The case rejects a driver that takes the put's mark back where a supply succeeds, or that marks a fragment and not the put: each counts the sixth fragment's wait as a second.
#[test]
fn a_put_whose_fifth_and_then_sixth_fragment_find_no_source_slot_counts_one_wait() {
    let sizes = Sizes {
        retries: Some((1_000, 3_000)),
        ..SIZES
    };
    with_a_put_of(6, sizes, 400_000, |scene, _| {
        let once = TurnedDown {
            source_waits: 1,
            ..TurnedDown::default()
        };
        let _ = take_refused();
        scene.round();
        let fifth = take_refused();
        assert!(
            !fifth.is_empty()
                && fifth
                    .iter()
                    .all(|supply| *supply == (4, SupplyRefused::Slots)),
            "premise: each supply that the engine refused in the turn was the fifth fragment's, for want of a slot: {fifth:?}"
        );
        assert_eq!(
            turned_down(scene),
            once,
            "the put's wait for a slot for its fifth fragment is counted once"
        );
        let hinted = scene.round().expect("a pending put names a turn");
        scene.net.borrow_mut().return_tx(0);
        let _ = take_refused();
        scene.turn_at(hinted);
        scene.round();
        let sixth = take_refused();
        assert!(
            held(scene) == (4, 3)
                && !sixth.is_empty()
                && sixth
                    .iter()
                    .all(|supply| *supply == (5, SupplyRefused::Slots)),
            "premise: the step copied the fifth fragment into the returned slot, and each supply that the engine refused behind it was the sixth fragment's, for want of a slot: {sixth:?}"
        );
        assert_eq!(
            turned_down(scene),
            once,
            "the sixth fragment's wait adds nothing to the put's one"
        );
    });
}

/// A FRAGMENT REFUSED AS NOT READY ADDS NOTHING. The owner states that it takes two fragments of a larger upload ahead of its READY, and the client holds six source slots. A put of four fragments is admitted beside an owner that then takes no turn, so no READY comes. The next turn's step copies the two fragments of the allowance into source slots and offers the engine the third, which the engine refuses as not ready, with four source slots free. The driver counts no wait for a source slot and no other member.
///
/// The case rejects a driver that counts each refused supply as a wait for a source slot, which counts one here.
#[test]
fn a_fragment_the_engine_refuses_as_not_ready_with_source_slots_free_counts_no_wait() {
    let sizes = Sizes {
        owner: OwnerConfig {
            put: PutConfig {
                ahead: 1,
                ahead_large: 2,
                puts: 1,
                run_waiters: 1,
                window: 32,
                ..FOUR_SLOTS.put
            },
            ..FOUR_SLOTS
        },
        shape: Some(Shape {
            units: 512,
            slots: 16,
        }),
        sources: Some(6),
        ..SIZES
    };
    scene_sized(0x1D9, slot_zero, &[], sizes, |mut scene| {
        scene.open(1);
        let before = turned_down(&scene);
        let (asked, bytes) = put_of(4 * FRAGMENT_LEN as usize, 7);
        let id = scene.submit(key(2), asked, &bytes, 400_000);
        scene.silent = true;
        let _ = take_refused();
        let mut refused = Vec::new();
        for _ in 0..3 {
            scene.round();
            refused.extend(take_refused());
        }
        let free = (scene.driver.client().sources().iter())
            .filter(|slot| slot.piece().is_none() && !slot.device_held())
            .count();
        assert!(
            !refused.is_empty()
                && refused
                    .iter()
                    .all(|supply| *supply == (2, SupplyRefused::NotReady))
                && free == 4,
            "premise: the engine refused the third fragment as not ready, and no other, with four source slots free: {refused:?} with {free} free"
        );
        assert_eq!(
            turned_down(&scene),
            before,
            "a fragment refused as not ready is no wait for a source slot"
        );
        scene.silent = false;
        assert_eq!(scene.end(id, 4_000).outcome, Outcome::Published);
        scene.drain();
    });
}
