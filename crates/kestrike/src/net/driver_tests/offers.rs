//! The stops of a turn's offers and the driver's counts of refused gets, puts and invalidates, held through the driver over the simulated link: what a second turn asks of the engine behind gets that wait for its room, what the stops leave as it was, what each field of the driver's refusals counts, and what a put and an invalidate that an engine refuses leave in the counts of their own.
//!
//! Every case turns one driver beside one owner, as the scenes of the parent module do. Two readings stand side by side: the engine client's own count of refused get calls, which counts every refused offer, and the driver's [`Counters::refusals`](crate::net::driver::Counters::refusals), which counts a get once a cause. The fixtures' client holds 16 receive boxes and reserves four for a get's window, and it takes the owner's session slot cap of four as its request slots, so four gets in flight hold every box and the engine refuses a fifth for receive room, which it checks ahead of its request table. Under two request slots two gets in flight hold both slots and eight boxes, and the engine refuses a third for a request slot. The cases of several endpoints stand among the cases for several owners: one get that both endpoints of its slot refuse, a refusal for room at one endpoint beside an offer to another, and a signal at one endpoint that lifts the stop of another.

use crate::net::client::AdmissionRefusals;
use crate::net::datagram::PeerId;
use crate::net::driver::{
    Counters, InvalidateRefusals, OperationId, Outcome, PutRefusals, Request, Taken,
};
use crate::net::frame::Status;
use crate::net::link::TxRelease;
use crate::net::owner_tests::{key, payload};

use super::sessions::put_of;
use super::{
    Plant, ROUND_US, SIZES, Scene, Sizes, TurnedDown, WIDE, plant, scene_sized, slot_zero,
    turned_down,
};

/// The wait of every request of these cases, 4,000 rounds: no deadline comes inside a case.
const WAIT_US: u64 = 400_000;

/// The four counts of `refusals` in the order `no_session`, `receive_pressure`, `request_pressure`, `unrouted`.
fn fields(refusals: AdmissionRefusals) -> [u64; 4] {
    [
        refusals.no_session,
        refusals.receive_pressure,
        refusals.request_pressure,
        refusals.unrouted,
    ]
}

/// The engine client's own counts of refused get calls, a count for each refused offer.
fn offers_refused(scene: &Scene<'_, '_>) -> [u64; 4] {
    fields(scene.driver.client().refusals())
}

/// The driver's counts of refused gets.
fn gets_refused(scene: &Scene<'_, '_>) -> [u64; 4] {
    fields(scene.driver.counters().refusals)
}

/// What each count of `now` gained over `then`.
fn since(now: [u64; 4], then: [u64; 4]) -> [u64; 4] {
    std::array::from_fn(|at| now[at] - then[at])
}

/// Opens the session beside an owner that then takes no turn and admits `holders` gets, which hold the engine's room for the rest of the case. Their GETs have left when it returns.
fn hold_room(scene: &mut Scene<'_, '_>, holders: u32) -> Vec<OperationId> {
    scene.open(1);
    scene.silent = true;
    let held: Vec<_> = (0..holders)
        .map(|_| scene.submit(key(1), Request::Get, &[], WAIT_US))
        .collect();
    // The first round admits the holders, and the second's poll sends their GETs.
    scene.round();
    scene.round();
    assert!(
        (held.iter()).all(|id| scene.driver.admitted_us(*id).is_some()),
        "premise: the engine admitted each get that holds its room"
    );
    held
}

/// Cancels each of `pending`, operations with no terminal, takes their terminals behind the next turn and drains the scene beside an owner that takes its turns again.
fn finish(scene: &mut Scene<'_, '_>, pending: impl IntoIterator<Item = OperationId>) {
    let pending: Vec<_> = pending.into_iter().collect();
    for id in &pending {
        assert!(scene.cancel(*id), "a pending operation takes its cancel");
    }
    scene.silent = false;
    scene.round();
    for id in pending {
        assert!(
            matches!(scene.take(id), Taken::Done(_)),
            "the turn behind a cancel ends a get"
        );
    }
    scene.drain();
}

/// Sixty-four gets wait behind `holders` gets that hold the engine's room under `request_slots` request slots. One turn offers them, and a second turn is taken at that turn's instant, so nothing ended and no room returned between the two. Returns what the second turn added to the engine client's own counts of refused get calls.
fn a_second_turn_behind_64_waiting_gets(request_slots: Option<u32>, holders: u32) -> [u64; 4] {
    let sizes = Sizes {
        entries: 64 + holders,
        request_slots,
        ..SIZES
    };
    let mut added = None;
    scene_sized(0x0FF5, slot_zero, &[], sizes, |mut scene| {
        let held = hold_room(&mut scene, holders);
        let waiting: Vec<_> = (0..64)
            .map(|_| scene.submit(key(1), Request::Get, &[], WAIT_US))
            .collect();
        scene.round();
        let (now, before) = (scene.now() - ROUND_US, offers_refused(&scene));
        let _next = scene.counted(|driver| driver.turn(now));
        added = Some(since(offers_refused(&scene), before));
        assert!(
            (waiting.iter()).all(|id| scene.driver.admitted_us(*id).is_none()),
            "premise: each of the 64 gets still waits"
        );
        finish(&mut scene, held.into_iter().chain(waiting));
    });
    added.expect("the scene ran")
}

/// Behind 64 gets that wait for receive room, a second turn at the same instant has the engine refuse one offer: the first waiting get's, which every turn offers. A turn that offers every waiting get has the engine refuse 64.
#[test]
fn a_second_turn_behind_64_gets_that_wait_for_receive_room_has_the_engine_refuse_one_offer() {
    assert_eq!(
        a_second_turn_behind_64_waiting_gets(None, 4),
        [0, 1, 0, 0],
        "the engine's own refusals in a second turn behind 64 gets that wait for receive room"
    );
}

/// The same for a request slot, with both slots held while eight receive boxes are free.
#[test]
fn a_second_turn_behind_64_gets_that_wait_for_a_request_slot_has_the_engine_refuse_one_offer() {
    assert_eq!(
        a_second_turn_behind_64_waiting_gets(Some(2), 2),
        [0, 0, 1, 0],
        "the engine's own refusals in a second turn behind 64 gets that wait for a request slot"
    );
}

/// Gets are admitted in submit order as room returns, each in the turn that ends a request ahead of it. Twelve gets of one stored key meet an engine of four request slots, whose four gets in flight hold every receive box, and an owner that answers each: it completes the first four, whose records drain while the link withholds their transmit buffers and fill its share of four request records for one peer, and refuses the eight that waited under pressure. A reply of the owner ends a get and retires its engine request in one turn, which returns one slot and four boxes, the room of one get, ahead of that turn's offers. So the first get that waits is admitted in the turn of the first ending, the second in the turn of the second, and so on through the eight that wait, two in one turn where two requests end in it. A stop that outlived its pass, or that took the gets behind it out of the queue, admits none of them; one that let a later get pass an earlier one breaks the order.
#[test]
fn gets_are_admitted_in_submit_order_as_room_returns_each_in_the_turn_that_ends_a_request() {
    let stored = payload(30_000, 7);
    let sizes = Sizes {
        entries: 12,
        ..SIZES
    };
    let published = [(key(1), 0, stored.as_slice())];
    scene_sized(0x0D3, slot_zero, &published, sizes, |mut scene| {
        scene.open(1);
        scene.net.borrow_mut().set_tx_release(TxRelease::Withheld);
        let ids: Vec<_> = (0..12)
            .map(|_| scene.submit(key(1), Request::Get, &[], WAIT_US))
            .collect();
        let ended: Vec<_> = ids.iter().map(|id| scene.end(*id, 3_000)).collect();
        let outcomes: Vec<_> = ended.iter().map(|get| get.outcome).collect();
        assert!(
            outcomes[..4] == [Outcome::Complete; 4] && outcomes[4..] == [Outcome::Pressure; 8],
            "premise: the owner completed the first four and refused the eight that waited: {outcomes:?}"
        );
        let mut endings: Vec<_> = ended.iter().map(|get| get.decided_us).collect();
        endings.sort_unstable();
        let admitted: Vec<_> = ended.iter().map(|get| get.admitted_us).collect();
        assert!(
            admitted[..4].iter().all(|at| *at == admitted[0]),
            "premise: the first four are admitted at once: {admitted:?}"
        );
        let in_turn: Vec<_> = endings[..8].iter().copied().map(Some).collect();
        assert_eq!(
            admitted[4..],
            in_turn,
            "each get that waited is admitted in the turn of the ending that returned its room, in submit order"
        );
        scene.net.borrow_mut().release_tx();
        scene.net.borrow_mut().set_tx_release(TxRelease::AtDelivery);
        scene.drain();
    });
}

/// A put behind a get refused for receive room is offered in that turn and admitted: a put reserves no receive box. The client holds 40 request slots, and four gets in flight hold its 16 receive boxes. A fifth get, a put and a sixth get are submitted in that order: the turn behind them leaves both gets waiting and admits the put. A stop that held every request behind a refusal for receive room leaves the put waiting too.
#[test]
fn a_put_behind_a_get_refused_for_receive_room_is_admitted_in_that_turn() {
    let (asked, body) = put_of(300, 5);
    scene_sized(0x0D4, slot_zero, &[], WIDE, |mut scene| {
        let held = hold_room(&mut scene, 4);
        let fifth = scene.submit(key(1), Request::Get, &[], WAIT_US);
        let put = scene.submit(key(2), asked, &body, WAIT_US);
        let sixth = scene.submit(key(1), Request::Get, &[], WAIT_US);
        let now = scene.now();
        scene.round();
        assert_eq!(
            [fifth, put, sixth].map(|id| scene.driver.admitted_us(id)),
            [None, Some(now), None],
            "the turn behind a get, a put and a get that meet full receive boxes and free request slots"
        );
        scene.silent = false;
        assert_eq!(scene.end(put, 2_000).outcome, Outcome::Published);
        for get in held.into_iter().chain([fifth, sixth]) {
            assert_eq!(scene.end(get, 2_000).outcome, Outcome::Missing);
        }
        scene.drain();
    });
}

/// An operation of a slot the driver does not serve still ends in its turn behind a get refused for room: the stop skips the engine's call alone, and the walk that finds no endpoint for the slot runs as it does with no stop. Four gets hold the engine's room; a get of the served slot, a get whose key the key function routes to a slot the driver does not hold, and a second get of the served slot are submitted in that order. The turn behind them ends the middle one `OwnerUnavailable`, never admitted, and leaves the two others waiting. A stop that kept every later operation of the pass in the queue leaves the middle one pending.
#[test]
fn an_operation_of_an_unserved_slot_ends_in_its_turn_behind_a_get_refused_for_room() {
    let to_second_slot = |key: &[u8; 32], _slots: u32| u32::from(key[0] == 9);
    let sizes = Sizes {
        entries: 7,
        ..SIZES
    };
    scene_sized(0x0D5, to_second_slot, &[], sizes, |mut scene| {
        let held = hold_room(&mut scene, 4);
        let first = scene.submit(key(1), Request::Get, &[], WAIT_US);
        let unserved = scene.submit(key(9), Request::Get, &[], WAIT_US);
        let second = scene.submit(key(1), Request::Get, &[], WAIT_US);
        let now = scene.now();
        scene.round();
        let Taken::Done(ended) = scene.take(unserved) else {
            panic!("the get of the unserved slot has no terminal behind its turn");
        };
        assert_eq!(
            (ended.outcome, ended.admitted_us, ended.decided_us),
            (Outcome::OwnerUnavailable, None, now)
        );
        assert_eq!(
            [first, second].map(|id| scene.take(id)),
            [Taken::Pending, Taken::Pending],
            "the gets of the served slot wait for room"
        );
        finish(&mut scene, held.into_iter().chain([first, second]));
    });
}

/// A session that ends inside the pass is read by the offers behind it: an INVALIDATE the engine leaves unsent lifts the stops. Four gets in flight hold the engine's room, and the session's send sequence stands at its end. A get, an invalidate and a second get are submitted in that order. The turn behind them has the engine refuse the first get for receive room; the invalidate's send finds no sequence, which ends the session inside the engine and leaves the invalidate unsent; and the second get, offered behind it, is refused for no session and ends `OwnerUnavailable` in that turn, as the four gets in flight end `Failed` in it, behind its offers, where their receive boxes return. That turn returns a time no later than the interval of the engine's client behind it, here at once, since the gets' ending opens a session: the assertion bounds the turn and does not show the interval's arm. The turn that follows offers the first get again: it and the invalidate end `OwnerUnavailable` there. A stop that outlived the unsent INVALIDATE keeps the second get from the engine, and it waits a turn longer.
#[test]
fn a_get_behind_an_unsent_invalidate_that_ended_the_session_is_refused_in_that_turn() {
    let sizes = Sizes {
        entries: 7,
        ..SIZES
    };
    scene_sized(0x0D6, slot_zero, &[], sizes, |mut scene| {
        let held = hold_room(&mut scene, 4);
        let sessions = scene.driver.client_mut().sessions_mut();
        sessions.set_send(PeerId(0), u64::MAX);
        let first = scene.submit(key(1), Request::Get, &[], WAIT_US);
        let asked = Request::Invalidate { low: 0, high: 9 };
        let invalidate = scene.submit(key(1), asked, &[], WAIT_US);
        let second = scene.submit(key(1), Request::Get, &[], WAIT_US);
        let (now, before) = (scene.now(), gets_refused(&scene));
        let next = scene.round();
        assert!(
            next.is_some_and(|at| at <= now + 3_000),
            "the turn that retired gets behind its offers named no turn within the client's interval: {next:?} at {now}"
        );
        let Taken::Done(ended) = scene.take(second) else {
            panic!("the get behind the unsent INVALIDATE has no terminal behind that turn");
        };
        assert_eq!(
            (ended.outcome, ended.admitted_us, ended.decided_us),
            (Outcome::OwnerUnavailable, None, now)
        );
        assert_eq!(
            since(gets_refused(&scene), before),
            [1, 1, 0, 0],
            "the first get counts for receive room and the second for no session"
        );
        for get in held {
            let Taken::Done(ended) = scene.take(get) else {
                panic!("a get in flight has no terminal behind the turn that ended its session");
            };
            assert_eq!(
                (ended.outcome, ended.status, ended.decided_us),
                (Outcome::Failed, Some(Status::SessionMismatch), now)
            );
        }
        assert_eq!(
            [first, invalidate].map(|id| scene.take(id)),
            [Taken::Pending, Taken::Pending],
            "the get refused for room and the unsent invalidate wait a turn"
        );
        for id in [first, invalidate] {
            let ended = scene.end(id, 1);
            assert_eq!(
                (ended.outcome, ended.decided_us),
                (Outcome::OwnerUnavailable, now + ROUND_US)
            );
        }
        assert_eq!(
            since(gets_refused(&scene), before),
            [2, 1, 0, 0],
            "the first get counts for no session as well, once"
        );
        scene.silent = false;
        scene.drain();
    });
}

/// Behind a put refused for a request slot a turn offers the engine no get. Two gets in flight hold both request slots and leave eight receive boxes free. A put and three gets are submitted in that order, and two turns pass: the put, the first that waits, is offered in each and stays unadmitted, and no get is offered behind it, so the engine's own counts of refused get calls stand as they stood and the driver counts no get. The caller then cancels the put: the next turn ends it and offers the first of the three gets, which the engine refuses for a slot, once in its own count and once in the driver's. A turn that offers each get behind the refused put has the engine refuse three get calls in each of the two turns.
#[test]
fn behind_a_put_refused_for_a_request_slot_a_turn_offers_the_engine_no_get() {
    let (asked, body) = put_of(300, 5);
    let sizes = Sizes {
        entries: 6,
        request_slots: Some(2),
        ..SIZES
    };
    scene_sized(0x0DA, slot_zero, &[], sizes, |mut scene| {
        let held = hold_room(&mut scene, 2);
        let before = [offers_refused(&scene), gets_refused(&scene)];
        let reading = |scene: &Scene<'_, '_>| {
            [
                since(offers_refused(scene), before[0]),
                since(gets_refused(scene), before[1]),
            ]
        };
        let put = scene.submit(key(2), asked, &body, WAIT_US);
        let gets: Vec<_> = (0..3)
            .map(|_| scene.submit(key(1), Request::Get, &[], WAIT_US))
            .collect();
        scene.round();
        scene.round();
        assert_eq!(
            scene.driver.admitted_us(put),
            None,
            "premise: the engine has no slot for the put, which waits"
        );
        assert_eq!(
            reading(&scene),
            [[0; 4]; 2],
            "the engine's refused get calls and the driver's refused gets behind the refused put"
        );
        assert!(scene.cancel(put));
        assert_eq!(scene.end(put, 1).outcome, Outcome::NotStarted);
        assert_eq!(
            reading(&scene),
            [[0, 0, 1, 0]; 2],
            "the first get, offered in the turn that ends the put and refused for a slot"
        );
        finish(&mut scene, held.into_iter().chain(gets));
    });
}

/// Each pressure field counts a get once, at its first refusal, while the engine counts every refused offer. Three gets wait behind `holders` gets that hold the engine's room under `request_slots` request slots, over five turns. The engine refuses the first of the three once a turn, five offers, and the driver counts that get once; the two behind it are offered in no turn, so no field counts them. The caller then cancels the first: the next turn ends it and offers the second, which the engine refuses, and the driver counts the second get there; a further turn has the engine refuse it again and adds nothing to the driver's count. Returns the engine's counts and the driver's behind the five turns, behind the turn that ends the first get, and behind the further turn.
fn three_gets_wait_over_seven_turns(
    request_slots: Option<u32>,
    holders: u32,
) -> [[[u64; 4]; 2]; 3] {
    let sizes = Sizes {
        entries: 3 + holders,
        request_slots,
        ..SIZES
    };
    let mut read = None;
    scene_sized(0x0D7, slot_zero, &[], sizes, |mut scene| {
        let held = hold_room(&mut scene, holders);
        let before = [offers_refused(&scene), gets_refused(&scene)];
        let reading = |scene: &Scene<'_, '_>| {
            [
                since(offers_refused(scene), before[0]),
                since(gets_refused(scene), before[1]),
            ]
        };
        let waiting: Vec<_> = (0..3)
            .map(|_| scene.submit(key(1), Request::Get, &[], WAIT_US))
            .collect();
        for _ in 0..5 {
            scene.round();
        }
        let five_turns = reading(&scene);
        assert!(scene.cancel(waiting[0]));
        assert_eq!(scene.end(waiting[0], 1).outcome, Outcome::Cancelled);
        let second_offered = reading(&scene);
        scene.round();
        read = Some([five_turns, second_offered, reading(&scene)]);
        finish(
            &mut scene,
            held.into_iter().chain(waiting.into_iter().skip(1)),
        );
    });
    read.expect("the scene ran")
}

/// [`three_gets_wait_over_seven_turns`] for receive room: the engine's five, six and seven refused offers beside the driver's one, two and two gets.
#[test]
fn receive_pressure_counts_a_get_once_while_the_engine_counts_each_refused_offer() {
    assert_eq!(
        three_gets_wait_over_seven_turns(None, 4),
        [
            [[0, 5, 0, 0], [0, 1, 0, 0]],
            [[0, 6, 0, 0], [0, 2, 0, 0]],
            [[0, 7, 0, 0], [0, 2, 0, 0]],
        ]
    );
}

/// [`three_gets_wait_over_seven_turns`] for a request slot, the second cause: both slots are held while eight receive boxes are free.
#[test]
fn request_pressure_counts_a_get_once_while_the_engine_counts_each_refused_offer() {
    assert_eq!(
        three_gets_wait_over_seven_turns(Some(2), 2),
        [
            [[0, 0, 5, 0], [0, 0, 1, 0]],
            [[0, 0, 6, 0], [0, 0, 2, 0]],
            [[0, 0, 7, 0], [0, 0, 2, 0]],
        ]
    );
}

/// One get counts once under each cause it meets. Four gets in flight hold the engine's room and a fifth waits, refused for receive room in each of three turns. The shard's route is then raised above the session's tenure: the next turn's poll ends the four gets by their session, and the fifth get, offered behind them, is refused for no route and ends `OwnerUnavailable`. The driver counts that one get once for receive room and once for no route, and counts none of the four, which no engine refused.
#[test]
fn one_get_counts_once_under_each_cause_it_meets() {
    scene_sized(0x0D8, slot_zero, &[], SIZES, |mut scene| {
        let held = hold_room(&mut scene, 4);
        let before = gets_refused(&scene);
        let fifth = scene.submit(key(1), Request::Get, &[], WAIT_US);
        for _ in 0..3 {
            scene.round();
        }
        assert_eq!(since(gets_refused(&scene), before), [0, 1, 0, 0]);
        scene.withdraw_route();
        let ended = scene.end(fifth, 1);
        assert_eq!(
            (ended.outcome, ended.admitted_us),
            (Outcome::OwnerUnavailable, None)
        );
        assert_eq!(
            since(gets_refused(&scene), before),
            [0, 1, 0, 1],
            "the one get, once for receive room and once for no route"
        );
        for get in held {
            let ended = scene.end(get, 2);
            assert_eq!(
                (ended.outcome, ended.status),
                (Outcome::Failed, Some(Status::SessionMismatch)),
                "the route's withdrawal ended each get in flight by its session"
            );
        }
        scene.silent = false;
        scene.drain();
    });
}

/// A new operation starts uncounted, in the entry and under the key of one the driver counted. The table holds five entries, and four gets in flight hold four of them and the engine's room. A fifth get waits a turn and is counted; the caller cancels it and takes its terminal, which frees the table's one entry. A get of the same key then takes that entry, the only free one, waits a turn and is counted as well: two gets, each once. A mark kept with the entry, or with the key, counts the second get as the first and leaves the count at one.
#[test]
fn a_new_operation_in_a_counted_operation_s_entry_is_counted_anew() {
    let sizes = Sizes {
        entries: 5,
        ..SIZES
    };
    scene_sized(0x0D9, slot_zero, &[], sizes, |mut scene| {
        let held = hold_room(&mut scene, 4);
        let before = gets_refused(&scene);
        let first = scene.submit(key(1), Request::Get, &[], WAIT_US);
        scene.round();
        assert_eq!(since(gets_refused(&scene), before), [0, 1, 0, 0]);
        assert!(scene.cancel(first));
        assert_eq!(scene.end(first, 1).outcome, Outcome::Cancelled);
        let second = scene.submit(key(1), Request::Get, &[], WAIT_US);
        assert_eq!(
            scene.driver.counters().entries_in_use,
            5,
            "premise: the second get took the table's one free entry, the first get's"
        );
        scene.round();
        assert_eq!(
            since(gets_refused(&scene), before),
            [0, 2, 0, 0],
            "each of the two gets, once"
        );
        finish(&mut scene, held.into_iter().chain([second]));
    });
}

/// The driver's counters behind six turns beside four gets that hold the engine's four request slots under an owner that takes no turn. Where `put`, a put is submitted ahead of the six turns, waits through five of them and is cancelled, and the sixth ends it `NotStarted` and its terminal is taken; otherwise the six turns pass with no fifth operation. Both runs share one seed and the instant of every turn, so the put is their one difference.
fn counters_behind_six_turns(put: bool) -> Counters {
    let mut read = None;
    scene_sized(0x0DE, slot_zero, &[], SIZES, |mut scene| {
        let held = hold_room(&mut scene, 4);
        let waiting = put.then(|| {
            let (asked, body) = put_of(300, 5);
            scene.submit(key(2), asked, &body, WAIT_US)
        });
        for _ in 0..5 {
            scene.round();
        }
        match waiting {
            Some(id) => {
                assert_eq!(
                    scene.driver.admitted_us(id),
                    None,
                    "premise: the engine admitted the put in none of the five turns"
                );
                assert!(scene.cancel(id));
                assert_eq!(scene.end(id, 1).outcome, Outcome::NotStarted);
            }
            None => {
                scene.round();
            }
        }
        read = Some(scene.driver.counters());
        finish(&mut scene, held);
    });
    read.expect("the scene ran")
}

/// A put that an engine turned down shows in the driver's counters. Four gets in flight hold the engine's four request slots, and a put waits five turns, in each of which the engine refuses it a slot, and is cancelled unadmitted. The counters behind that run differ from those of the run that holds no put: counters that read alike under both tell a service nothing of a put that never started for want of the engine's room.
#[test]
fn a_put_refused_a_request_slot_in_five_turns_reads_otherwise_than_a_run_with_no_put() {
    assert_ne!(
        counters_behind_six_turns(true),
        counters_behind_six_turns(false),
        "the driver's counters behind a put the engine refused in five turns, beside those of the run with no put"
    );
}

/// The check of the put that waits five turns: the run with the put reads the counters of the run without it, with one put more under request pressure and no other member moved. The put was admitted by no engine, so behind its terminal's take it left no frame, no entry and no count of the engine's.
fn the_put_refused_in_five_turns_counts_once() {
    let (with, without) = (
        counters_behind_six_turns(true),
        counters_behind_six_turns(false),
    );
    assert_eq!(
        without.put_refusals,
        PutRefusals::default(),
        "a run with no put counts none"
    );
    let counted = with.put_refusals.request_pressure;
    assert_eq!(
        counted, 1,
        "the engine refused the put in five turns, and the driver counted the put {counted} times for request pressure"
    );
    let once = Counters {
        put_refusals: PutRefusals {
            request_pressure: 1,
            ..without.put_refusals
        },
        ..without
    };
    assert_eq!(
        with, once,
        "the two runs differ in the put's one count for request pressure alone"
    );
}

/// A put that waits for a request slot counts once for request pressure, though the engine refused its offer in each of five turns: [`the_put_refused_in_five_turns_counts_once`]. The count is the number of puts an engine refused at least once for that cause, and no count of refused offers.
#[test]
fn a_put_the_engine_refuses_in_five_turns_counts_once_for_request_pressure_and_moves_no_other_member()
 {
    the_put_refused_in_five_turns_counts_once();
}

/// The control: a driver that counts a put at each refused offer reads five behind the five turns, one for each call of the engine that the engine refused.
#[test]
#[should_panic(
    expected = "the engine refused the put in five turns, and the driver counted the put 5 times for request pressure"
)]
fn negative_control_a_put_counted_at_each_refused_offer_reads_five_behind_five_turns() {
    let _planted = plant(Plant::EveryRefusalCounted);
    the_put_refused_in_five_turns_counts_once();
}

/// THE REFUSALS' WORD follows the counts. Four gets in flight hold the engine's four request slots, and the word is taken. A turn that offers no operation leaves the word false. A put is then submitted: the turn whose offer the engine refuses counts the put and sets the word, and the asking takes it; the next turn, in which the engine refuses the put again and the driver counts nothing, leaves it false. The put is cancelled and a get submitted, which the engine refuses for receive pressure: that turn counts the get and sets the word again.
///
/// The case rejects a word that a count does not set, which reads false behind the turn that counted the put or the get; a word that each refused offer sets, which reads true behind the put's second refusal; and an asking that leaves the word standing.
#[test]
fn the_refusals_word_reads_true_behind_a_turn_that_counted_an_operation_and_false_behind_one_that_counted_none()
 {
    scene_sized(0x0E1, slot_zero, &[], SIZES, |mut scene| {
        let held = hold_room(&mut scene, 4);
        let _ = scene.driver.refusals_changed();
        scene.round();
        assert!(
            !scene.driver.refusals_changed(),
            "a turn that offered no operation"
        );
        let before = turned_down(&scene);
        let (asked, body) = put_of(300, 5);
        let put = scene.submit(key(2), asked, &body, WAIT_US);
        scene.round();
        let counted = TurnedDown {
            puts: PutRefusals {
                request_pressure: 1,
                ..before.puts
            },
            ..before
        };
        assert_eq!(
            turned_down(&scene),
            counted,
            "premise: the turn counted the put"
        );
        assert!(
            scene.driver.refusals_changed(),
            "the turn that counted the put"
        );
        assert!(!scene.driver.refusals_changed(), "the asking took the word");
        scene.round();
        assert_eq!(
            (turned_down(&scene), scene.driver.admitted_us(put)),
            (counted, None),
            "premise: the engine refused the put again, and the driver counted nothing"
        );
        assert!(
            !scene.driver.refusals_changed(),
            "a turn that refused the put for its counted cause"
        );
        assert!(scene.cancel(put));
        assert_eq!(scene.end(put, 1).outcome, Outcome::NotStarted);
        assert!(
            !scene.driver.refusals_changed(),
            "the turn that ended the put"
        );
        let refused = gets_refused(&scene);
        let get = scene.submit(key(1), Request::Get, &[], WAIT_US);
        scene.round();
        assert_eq!(
            since(gets_refused(&scene), refused),
            [0, 1, 0, 0],
            "premise: the turn counted the get for receive pressure"
        );
        assert!(
            scene.driver.refusals_changed(),
            "the turn that counted the get"
        );
        finish(&mut scene, held.into_iter().chain([get]));
    });
}

/// One put counts once under each cause it meets. Four gets in flight hold the engine's four request slots and a put waits, refused for a request slot in each of three turns. The shard's route is then raised above the session's tenure: the next turn's poll ends the four gets by their session, and the put, offered behind them, is refused for no route and ends `OwnerUnavailable`. The driver counts that one put once for request pressure and once for no route, and counts no get, no invalidate and no wait for a source slot.
#[test]
fn one_put_counts_once_under_each_cause_it_meets() {
    scene_sized(0x0DF, slot_zero, &[], SIZES, |mut scene| {
        let held = hold_room(&mut scene, 4);
        let before = turned_down(&scene);
        let (asked, body) = put_of(300, 5);
        let put = scene.submit(key(2), asked, &body, WAIT_US);
        for _ in 0..3 {
            scene.round();
        }
        let waited = TurnedDown {
            puts: PutRefusals {
                request_pressure: 1,
                ..before.puts
            },
            ..before
        };
        assert_eq!(
            turned_down(&scene),
            waited,
            "the put, once for request pressure behind three turns that refused it a slot"
        );
        scene.withdraw_route();
        let ended = scene.end(put, 1);
        assert_eq!(
            (ended.outcome, ended.admitted_us),
            (Outcome::OwnerUnavailable, None)
        );
        let unrouted = TurnedDown {
            puts: PutRefusals {
                unrouted: 1,
                ..waited.puts
            },
            ..waited
        };
        assert_eq!(
            turned_down(&scene),
            unrouted,
            "the one put, once for request pressure and once for no route"
        );
        for get in held {
            let ended = scene.end(get, 2);
            assert_eq!(
                (ended.outcome, ended.status),
                (Outcome::Failed, Some(Status::SessionMismatch)),
                "the route's withdrawal ended each get in flight by its session"
            );
        }
        scene.silent = false;
        scene.drain();
    });
}

/// A put and an invalidate ahead of any session each count once for no session, each under its own member. The scene's first turn finds no session at the slot's one endpoint: the engine refuses the put and the invalidate for no session, with nothing sent, and each ends `OwnerUnavailable` in that turn. A count that held an invalidate under the put's member, or either under the gets', reads otherwise.
#[test]
fn a_put_and_an_invalidate_ahead_of_any_session_each_count_once_for_no_session() {
    scene_sized(0x0E1, slot_zero, &[], SIZES, |mut scene| {
        let (asked, body) = put_of(300, 5);
        let put = scene.submit(key(2), asked, &body, WAIT_US);
        let asked = Request::Invalidate { low: 0, high: 9 };
        let invalidate = scene.submit(key(3), asked, &[], WAIT_US);
        scene.round();
        for id in [put, invalidate] {
            let Taken::Done(ended) = scene.take(id) else {
                panic!("premise: a request offered ahead of any session ends in that turn");
            };
            assert_eq!(
                (ended.outcome, ended.admitted_us),
                (Outcome::OwnerUnavailable, None)
            );
        }
        let counted = TurnedDown {
            puts: PutRefusals {
                no_session: 1,
                ..PutRefusals::default()
            },
            invalidates: InvalidateRefusals {
                no_session: 1,
                ..InvalidateRefusals::default()
            },
            ..TurnedDown::default()
        };
        assert_eq!(turned_down(&scene), counted);
        scene.drain();
    });
}

/// An invalidate behind a withdrawn route counts once for no route. The session stands and the shard's route is raised above its tenure. The turn behind that offers an invalidate, which the engine refuses for no route with nothing sent, and the invalidate ends `OwnerUnavailable` there.
#[test]
fn an_invalidate_behind_a_withdrawn_route_counts_once_for_no_route() {
    scene_sized(0x0E2, slot_zero, &[], SIZES, |mut scene| {
        scene.open(1);
        scene.round();
        let before = turned_down(&scene);
        scene.withdraw_route();
        let asked = Request::Invalidate { low: 0, high: 9 };
        let invalidate = scene.submit(key(3), asked, &[], WAIT_US);
        let ended = scene.end(invalidate, 1);
        assert_eq!(
            (ended.outcome, ended.admitted_us),
            (Outcome::OwnerUnavailable, None)
        );
        let unrouted = TurnedDown {
            invalidates: InvalidateRefusals {
                unrouted: 1,
                ..before.invalidates
            },
            ..before
        };
        assert_eq!(turned_down(&scene), unrouted);
        scene.drain();
    });
}

/// The entry of `id` in the driver's table, read from the handle's `Debug` text, which names it.
fn entry_of(id: OperationId) -> u32 {
    let text = format!("{id:?}");
    let named = text
        .split("entry: ")
        .nth(1)
        .and_then(|rest| rest.split(',').next());
    named
        .and_then(|entry| entry.parse().ok())
        .expect("the handle's text names its entry")
}

/// Submit order stands where it differs from the order of the table's entries. Four gets in flight hold the engine's room in a table of six entries. A placeholder get and then the older get wait. The caller cancels the placeholder and takes its terminal, and the newer get takes the entry that freed, the table's only free one, below the older get's. The caller then cancels one get in flight, and the turn that retires its engine request returns the room of one get. In the first turn that admits either waiting get the older one is admitted and the newer still waits. A pass that offered the waiting requests in the order of their entries admits the newer.
#[test]
fn the_older_get_is_admitted_first_where_a_newer_one_stands_in_a_lower_entry() {
    scene_sized(0x0DC, slot_zero, &[], SIZES, |mut scene| {
        let mut held = hold_room(&mut scene, 4);
        let placeholder = scene.submit(key(1), Request::Get, &[], WAIT_US);
        let older = scene.submit(key(1), Request::Get, &[], WAIT_US);
        scene.round();
        assert!(scene.cancel(placeholder));
        assert_eq!(scene.end(placeholder, 1).outcome, Outcome::Cancelled);
        let newer = scene.submit(key(1), Request::Get, &[], WAIT_US);
        assert!(
            entry_of(newer) < entry_of(older),
            "premise: the newer get stands in a lower entry than the older: {newer:?} and {older:?}"
        );
        let freed = held.remove(0);
        assert!(scene.cancel(freed));
        assert_eq!(scene.end(freed, 1).outcome, Outcome::Cancelled);
        let admitted =
            |scene: &Scene<'_, '_>| [older, newer].map(|id| scene.driver.admitted_us(id).is_some());
        for _ in 0..8 {
            if admitted(&scene) != [false, false] {
                break;
            }
            scene.round();
        }
        assert_eq!(
            admitted(&scene),
            [true, false],
            "the first turn that admits a waiting get admits the older one and leaves the newer waiting"
        );
        finish(&mut scene, held.into_iter().chain([older, newer]));
    });
}

/// A get behind an INVALIDATE that the transport took is offered in that turn: an offered INVALIDATE lifts the stops, since its send runs the caller's transport. Four gets in flight hold the engine's room. A get, an invalidate of another key and a second get are submitted in that order. The turn behind them has the engine refuse the first get for receive room, which sets the stop; the INVALIDATE leaves; and the second get, offered behind it, is refused for receive room as the first was. The engine's own count reads two refused offers in that turn and the driver's two gets. A pass that lifts nothing behind a taken INVALIDATE keeps the second get from the engine, and each count reads one.
#[test]
fn a_get_behind_an_invalidate_the_transport_took_is_offered_in_that_turn() {
    let sizes = Sizes {
        entries: 7,
        ..SIZES
    };
    scene_sized(0x0DB, slot_zero, &[], sizes, |mut scene| {
        let held = hold_room(&mut scene, 4);
        let before = [offers_refused(&scene), gets_refused(&scene)];
        let first = scene.submit(key(1), Request::Get, &[], WAIT_US);
        let asked = Request::Invalidate { low: 0, high: 9 };
        let invalidate = scene.submit(key(3), asked, &[], WAIT_US);
        let second = scene.submit(key(1), Request::Get, &[], WAIT_US);
        let now = scene.now();
        scene.round();
        assert_eq!(
            [first, invalidate, second].map(|id| scene.driver.admitted_us(id)),
            [None, Some(now), None],
            "premise: the transport took the INVALIDATE in that turn, and both gets wait"
        );
        assert_eq!(
            [
                since(offers_refused(&scene), before[0]),
                since(gets_refused(&scene), before[1]),
            ],
            [[0, 2, 0, 0]; 2],
            "the engine's refused get calls and the driver's refused gets in the turn of the taken INVALIDATE"
        );
        finish(
            &mut scene,
            held.into_iter().chain([first, invalidate, second]),
        );
    });
}

/// A get behind an invalidate that the engine refused for its client's spent request numbers is offered in that turn: every offered INVALIDATE lifts the stops, also one whose refusal changed no client and ran no transport. Two gets in flight hold both request slots, and the client's count of invalidate request fields stands at its last value. A get, an invalidate of another key and a second get are submitted in that order. The turn behind them has the engine refuse the first get for a request slot, which sets the stop; the invalidate is refused unsent and ends `OwnerUnavailable` in that turn; and the second get, offered behind it, is refused for a slot as the first was. The engine's own count reads two refused offers in that turn and the driver's two gets. A pass that lifts nothing behind the spent request numbers keeps the second get from the engine, and each count reads one.
#[test]
fn a_get_behind_an_invalidate_refused_for_spent_request_numbers_is_offered_in_that_turn() {
    let sizes = Sizes {
        entries: 5,
        request_slots: Some(2),
        ..SIZES
    };
    scene_sized(0x0DD, slot_zero, &[], sizes, |mut scene| {
        let held = hold_room(&mut scene, 2);
        scene.driver.client_mut().seed_invalidate_request(u64::MAX);
        let before = [offers_refused(&scene), gets_refused(&scene)];
        let first = scene.submit(key(1), Request::Get, &[], WAIT_US);
        let asked = Request::Invalidate { low: 0, high: 9 };
        let invalidate = scene.submit(key(3), asked, &[], WAIT_US);
        let second = scene.submit(key(1), Request::Get, &[], WAIT_US);
        let now = scene.now();
        scene.round();
        let Taken::Done(ended) = scene.take(invalidate) else {
            panic!(
                "premise: the spent request numbers end the invalidate in the turn that offers it"
            );
        };
        assert_eq!(
            (ended.outcome, ended.admitted_us, ended.decided_us),
            (Outcome::OwnerUnavailable, None, now),
            "premise: the invalidate was refused unsent"
        );
        assert_eq!(
            [first, second].map(|id| scene.driver.admitted_us(id)),
            [None, None],
            "premise: both gets wait"
        );
        assert_eq!(
            [
                since(offers_refused(&scene), before[0]),
                since(gets_refused(&scene), before[1]),
            ],
            [[0, 0, 2, 0]; 2],
            "the engine's refused get calls and the driver's refused gets in the turn of the refused invalidate"
        );
        finish(&mut scene, held.into_iter().chain([first, second]));
    });
}

/// EACH SUM STANDS AT ITS LARGEST VALUE ONCE IT HAS REACHED IT. Four gets in flight hold the engine's four request slots, and the count of the puts refused for request pressure is set one below the largest value a count holds. A put is refused a request slot: the count reaches its largest value, and the driver's word reads true. The next turn refuses that put again, under its mark: it adds nothing and the word reads false. The put is cancelled, and two further puts are each refused a request slot in turn. Each is a put the driver has not counted: the count stands where it is, and the word reads true behind the turn that refused it, which is what shows that an engine was offered that put and that the driver counted it there.
///
/// The case rejects a count that a wrapping sum carries past its largest value, which reads zero behind the second put; the third put is then not reached. A sum that is checked ends the turn of the second put by its panic. The case also rejects a driver that counts nothing once the count stands at its largest value, and one that offers no further put there: the word reads false behind the second put.
#[test]
fn a_count_at_its_largest_value_stands_there_behind_further_puts_an_engine_refuses() {
    scene_sized(0x0E2, slot_zero, &[], SIZES, |mut scene| {
        let held = hold_room(&mut scene, 4);
        scene.driver.seed_put_pressure(u64::MAX - 1);
        let _ = scene.driver.refusals_changed();
        // The count of the puts refused for request pressure, and the driver's word, which the read takes.
        let counted = |scene: &mut Scene<'_, '_>| {
            let count = turned_down(scene).puts.request_pressure;
            (count, scene.driver.refusals_changed())
        };
        let refused = |scene: &mut Scene<'_, '_>, at: u8| {
            let (asked, body) = put_of(300, u64::from(at));
            let put = scene.submit(key(2 + at), asked, &body, WAIT_US);
            scene.round();
            assert_eq!(
                scene.driver.admitted_us(put),
                None,
                "premise: the engine refused the put a request slot"
            );
            put
        };
        let first = refused(&mut scene, 0);
        assert_eq!(
            counted(&mut scene),
            (u64::MAX, true),
            "the first put brings the count to its largest value, under a true word"
        );
        scene.round();
        assert_eq!(
            (counted(&mut scene), scene.driver.admitted_us(first)),
            ((u64::MAX, false), None),
            "the first put refused again, under its mark: nothing is counted and the word reads false"
        );
        let mut waiting = first;
        for at in 1..3 {
            assert!(scene.cancel(waiting));
            assert_eq!(scene.end(waiting, 1).outcome, Outcome::NotStarted);
            assert!(
                !scene.driver.refusals_changed(),
                "the turn that ended the put before counted nothing"
            );
            waiting = refused(&mut scene, at);
            assert_eq!(
                counted(&mut scene),
                (u64::MAX, true),
                "a further put, which the driver had not counted, leaves the count at its largest value and sets the word"
            );
        }
        assert!(scene.cancel(waiting));
        assert_eq!(scene.end(waiting, 1).outcome, Outcome::NotStarted);
        finish(&mut scene, held);
    });
}

/// A PUT BEHIND A STOP COUNTS NOTHING, AND ONE BEHIND A LIFTED STOP COUNTS IN THE TURN THAT REFUSED IT. Four gets in flight hold the engine's four request slots, under an owner that takes no turn. In the first run two puts are submitted. Each of five turns has the engine refuse the first put a request slot, which sets the stop of that turn's pass, and offers the engine no second put: the driver counts the first put once for request pressure, and the second, which no engine was offered, counts nothing. In the second run a put, an invalidate of another key and a second put are submitted in that order. The one turn behind them has the engine refuse the first put, which sets the stop; the transport takes the INVALIDATE, which lifts it; and the second put, offered behind it, is refused a request slot as the first was: the driver counts two puts in that one turn.
///
/// The case rejects a pass that offers the engine a put behind a stop, whose first run counts two, and a pass that lifts no stop behind an INVALIDATE the transport took, whose second run counts one.
#[test]
fn a_put_behind_a_stop_counts_nothing_and_one_behind_a_lifted_stop_counts_in_that_turn() {
    let sizes = Sizes {
        entries: 7,
        ..SIZES
    };
    let counted = |lifted: bool| {
        let mut read = None;
        scene_sized(0x0E3, slot_zero, &[], sizes, |mut scene| {
            let held = hold_room(&mut scene, 4);
            let before = turned_down(&scene);
            let put = |scene: &mut Scene<'_, '_>, at: u8| {
                let (asked, body) = put_of(300, u64::from(at));
                scene.submit(key(2 + at), asked, &body, WAIT_US)
            };
            let first = put(&mut scene, 0);
            let invalidate = lifted.then(|| {
                let asked = Request::Invalidate { low: 0, high: 9 };
                scene.submit(key(9), asked, &[], WAIT_US)
            });
            let second = put(&mut scene, 1);
            let now = scene.now();
            for _ in 0..if lifted { 1 } else { 5 } {
                scene.round();
            }
            assert_eq!(
                (
                    [first, second].map(|id| scene.driver.admitted_us(id)),
                    invalidate.map(|id| scene.driver.admitted_us(id))
                ),
                ([None; 2], lifted.then_some(Some(now))),
                "premise: the engine admitted neither put, and the transport took the INVALIDATE in its turn"
            );
            let after = turned_down(&scene);
            let puts = after.puts.request_pressure - before.puts.request_pressure;
            let moved = TurnedDown {
                puts: PutRefusals {
                    request_pressure: after.puts.request_pressure,
                    ..before.puts
                },
                ..before
            };
            assert_eq!(after, moved, "no other count moved");
            read = Some(puts);
            let pending = [first, second].into_iter().chain(invalidate);
            finish(&mut scene, held.into_iter().chain(pending));
        });
        read.expect("the scene ran")
    };
    assert_eq!(
        (counted(false), counted(true)),
        (1, 2),
        "the puts counted for request pressure: two that wait through five turns, and two in the one turn whose INVALIDATE the transport took between them"
    );
}
