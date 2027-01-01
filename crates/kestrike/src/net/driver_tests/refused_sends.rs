//! The stop of a turn's INVALIDATE offers behind a send the transport refused, held through the driver over the simulated link: the order in which the invalidates behind a refused one leave, the request fields the refused offers spend, the engine's own refusal for a spent send sequence, the gets and puts of the refusing turn, what the stop leaves of the stops for the engine's room, what the driver counts of an invalidate that an engine refused, and one seeded history beside a link that refuses.
//!
//! Every case turns one driver beside one owner, as the scenes of the parent module do, over a link whose direction toward the owner carries 64 datagrams and takes nothing more until the owner receives. While the owner takes no turn, what the driver sent stands on the link, where a case reads each INVALIDATE's key and request field. The engine raises its request field ahead of each send, so an INVALIDATE the transport refuses spends one: the fields on the link show how many offers were refused. The case of two endpoints, one of whose links refuses, stands among the cases for several owners.

use crate::net::datagram::PeerId;
use crate::net::driver::{InvalidateRefusals, OperationId, Outcome, Request, Taken};
use crate::net::frame::Kind;
use crate::net::owner_tests::key;
use crate::net::rules::Message;
use crate::storage::seeded::SplitMix64;

use super::sessions::put_of;
use super::{
    Plant, ROUND_US, SIZES, Scene, Sizes, TurnedDown, plant, scene_sized, slot_zero, turned_down,
};

/// The interval of every invalidate that names no other.
const ASKED: Request = Request::Invalidate { low: 0, high: 9 };

/// The wait of a request no case ends by its deadline, 4,000 rounds.
const WAIT_US: u64 = 400_000;

/// The datagrams one direction of the scenes' link carries.
const LINK: usize = 64;

/// A scene of the parent module's sizes with a table of `entries` entries.
fn scene_of_entries(seed: u64, entries: u32, body: impl FnOnce(Scene<'_, '_>)) {
    let sizes = Sizes { entries, ..SIZES };
    scene_sized(seed, slot_zero, &[], sizes, body);
}

/// A scene with a table of 80 entries, so 70 invalidates stand at once against a link of 64.
fn wide_scene(seed: u64, body: impl FnOnce(Scene<'_, '_>)) {
    scene_of_entries(seed, 80, body);
}

/// The first byte of the key and the request field of each INVALIDATE that stands on the link toward the owner, in the order the transport took them.
fn standing(scene: &Scene<'_, '_>) -> Vec<(u8, u64)> {
    let mut frames = Vec::new();
    scene.net.borrow_mut().retain(1, |bytes| {
        let header = Message::decode(0, 1, 0, bytes).header;
        let invalidate = header.filter(|header| header.kind == Kind::Invalidate);
        frames.extend(invalidate.map(|header| (header.key[0], header.request)));
        true
    });
    frames
}

/// Opens the session and leaves the owner taking no turn, with nothing on the link toward it.
fn open_beside_a_silent_owner(scene: &mut Scene<'_, '_>) {
    scene.open(1);
    scene.round();
    scene.silent = true;
    assert_eq!(
        scene.net.borrow().pending(1),
        0,
        "premise: the link toward the owner is empty"
    );
}

/// One turn of the owner while the driver takes none: the owner receives from the full link, which leaves room on it.
fn the_owner_receives(scene: &mut Scene<'_, '_>) {
    (scene.silent, scene.held) = (false, true);
    scene.round();
    (scene.silent, scene.held) = (true, false);
}

/// Seventy invalidates of distinct keys stand against a link that carries 64. The first turn sends 64 and the transport refuses the 65th; the owner takes no turn, so the next two turns meet the full link as well. Each of the three turns names a turn within the interval of its endpoint's client and leaves the six unsent. The owner then receives while the driver takes no turn, which leaves room for the six, and the next turn sends all six, in submit order. The request fields are worked by hand: the 64 sent carry 1 to 64, each of the three turns offers the 65th alone and spends one field on it, 65, 66 and 67, so the six leave under 68 to 73. A pass that offers every waiting INVALIDATE behind a refused one spends six fields in each of the three turns, eighteen, and the six leave under 83 to 88.
fn seventy_invalidates_against_a_link_of_64() {
    wide_scene(0x570, |mut scene| {
        open_beside_a_silent_owner(&mut scene);
        let ids: Vec<OperationId> = (1..=70)
            .map(|n| scene.submit(key(n), ASKED, &[], WAIT_US))
            .collect();
        for _ in 0..3 {
            let now = scene.now();
            let within = now + scene.driver.client().capacity_interval_us();
            let next = scene.round();
            assert!(
                next.is_some_and(|at| at <= within),
                "the turn that met the refusal names a turn within its client's interval: {next:?} at {now}"
            );
            let left = |id: &&OperationId| scene.driver.admitted_us(**id).is_some();
            assert_eq!(
                ids.iter().filter(left).count(),
                LINK,
                "the link takes 64 and each turn leaves the six unsent"
            );
        }
        let first: Vec<(u8, u64)> = (1..=64).map(|n| (n, u64::from(n))).collect();
        assert_eq!(
            standing(&scene),
            first,
            "the 64 the link took, in submit order under the fields 1 to 64"
        );
        the_owner_receives(&mut scene);
        let room = LINK - scene.net.borrow().pending(1);
        assert!(room >= 6, "premise: the owner's receive left room for six");
        let now = scene.now();
        scene.round();
        assert!(
            (ids[LINK..].iter()).all(|id| scene.driver.admitted_us(*id) == Some(now)),
            "the six leave in the first turn in which the link has room"
        );
        let frames = standing(&scene);
        let six = &frames[frames.len() - 6..];
        let spent = six[0].1 - 65;
        assert_eq!(
            spent, 3,
            "the three turns that met the full link spent {spent} request fields on refused INVALIDATEs"
        );
        let in_order: Vec<(u8, u64)> = (65..=70).map(|n| (n, u64::from(n) + 3)).collect();
        assert_eq!(six, in_order, "the six leave in submit order");
        scene.silent = false;
        for id in ids {
            assert_eq!(scene.end(id, 400).outcome, Outcome::Acknowledged);
        }
        scene.drain();
    });
}

/// The invalidates behind the first one the transport refuses are offered in submit order in the next turn, which the refusing turn names within the interval of its endpoint's client, and each turn that meets the full link spends one request field: [`seventy_invalidates_against_a_link_of_64`].
#[test]
fn the_invalidates_behind_a_refused_one_leave_in_submit_order_and_three_refusing_turns_spend_three_request_fields()
 {
    seventy_invalidates_against_a_link_of_64();
}

/// The control: with every waiting INVALIDATE offered behind a refused one, the three turns spend eighteen request fields.
#[test]
#[should_panic(
    expected = "the three turns that met the full link spent 18 request fields on refused INVALIDATEs"
)]
fn negative_control_a_pass_that_offers_each_invalidate_behind_a_refused_one_spends_eighteen_request_fields()
 {
    let _planted = plant(Plant::EveryInvalidateOffered);
    seventy_invalidates_against_a_link_of_64();
}

/// The engine's own refusal sets no stop. The session's send sequence stands at its end, and three invalidates of distinct keys are submitted. The turn behind them offers the first, whose send finds no sequence: the engine ends the session and leaves the INVALIDATE unsent. The second and the third are offered behind it, each is refused for no session and ends `OwnerUnavailable` in that turn, and the first, which waited, ends so in the next. A stop that took the engine's refusal for the transport's keeps the second and the third from the engine, and each waits a turn longer.
#[test]
fn each_invalidate_behind_one_the_engine_left_unsent_for_a_spent_send_sequence_is_offered_and_ends_in_that_turn()
 {
    wide_scene(0x571, |mut scene| {
        open_beside_a_silent_owner(&mut scene);
        let sessions = scene.driver.client_mut().sessions_mut();
        sessions.set_send(PeerId(0), u64::MAX);
        let [unsent, second, third] = [1, 2, 3].map(|n| scene.submit(key(n), ASKED, &[], WAIT_US));
        let now = scene.now();
        scene.round();
        assert_eq!(
            scene.take(unsent),
            Taken::Pending,
            "the invalidate whose send ended the session waits a turn"
        );
        for id in [second, third] {
            let Taken::Done(ended) = scene.take(id) else {
                panic!(
                    "an invalidate behind the one that ended the session has no terminal behind that turn"
                );
            };
            assert_eq!(
                (ended.outcome, ended.admitted_us, ended.decided_us),
                (Outcome::OwnerUnavailable, None, now)
            );
        }
        let ended = scene.end(unsent, 1);
        assert_eq!(
            (ended.outcome, ended.decided_us),
            (Outcome::OwnerUnavailable, now + ROUND_US)
        );
        scene.silent = false;
        scene.drain();
    });
}

/// Fills the link toward the owner, which takes no turn: as many invalidates of distinct keys, counted from key 1, as the link has room for, each of which leaves in the next turn. Returns them.
fn fill_the_link(scene: &mut Scene<'_, '_>) -> Vec<OperationId> {
    let room = LINK - scene.net.borrow().pending(1);
    let filling: Vec<OperationId> = (1..=room as u8)
        .map(|n| scene.submit(key(n), ASKED, &[], WAIT_US))
        .collect();
    scene.round();
    assert!(
        (filling.iter()).all(|id| scene.driver.admitted_us(*id).is_some()),
        "premise: the link took each INVALIDATE that fills it"
    );
    assert_eq!(scene.net.borrow().pending(1), LINK, "premise: a full link");
    filling
}

/// Ends each of `ids` beside an owner that takes its turns again and drains the scene.
fn finish(scene: &mut Scene<'_, '_>, ids: impl IntoIterator<Item = OperationId>) {
    scene.silent = false;
    for id in ids {
        scene.end(id, 400);
    }
    scene.drain();
}

/// A get and a put that no stop holds are admitted in the turn of a refused INVALIDATE. The link toward the owner is full. An invalidate, a get, a put and a second invalidate are submitted in that order. The turn behind them leaves the first INVALIDATE unsent, which the transport refuses, admits the get and the put, whose engine holds room for both, and leaves the second invalidate waiting. A stop that held every request behind a refused INVALIDATE leaves the get and the put unadmitted.
#[test]
fn a_get_and_a_put_behind_an_invalidate_the_transport_refused_are_admitted_in_that_turn() {
    wide_scene(0x572, |mut scene| {
        open_beside_a_silent_owner(&mut scene);
        let filling = fill_the_link(&mut scene);
        let refused = scene.submit(key(101), ASKED, &[], WAIT_US);
        let get = scene.submit(key(102), Request::Get, &[], WAIT_US);
        let (put, body) = put_of(100, 3);
        let put = scene.submit(key(103), put, &body, WAIT_US);
        let behind = scene.submit(key(104), ASKED, &[], WAIT_US);
        let now = scene.now();
        scene.round();
        assert_eq!(
            [refused, get, put, behind].map(|id| scene.driver.admitted_us(id)),
            [None, Some(now), Some(now), None],
            "the turn of the refused INVALIDATE admits the get and the put and sends neither invalidate"
        );
        let waiting = [refused, get, put, behind];
        finish(&mut scene, filling.into_iter().chain(waiting));
    });
}

/// What the stop leaves of the stops for the engine's room. Four gets in flight hold the engine's receive boxes, and the link toward the owner is full. A get, an invalidate, a second get, a second invalidate and a third get are submitted in that order. The turn behind them has the engine refuse the first get for receive room, which sets the stop for that room. The first INVALIDATE is offered and the transport refuses it: its send ran the caller's transport, so it lifts that stop, and the second get is offered and refused as the first was. The second INVALIDATE is held back and no call runs for it, so it lifts nothing, and the third get stays held. The engine's own count reads two refused get calls in that turn and the driver's two gets. A pass that offers the second INVALIDATE, or one in which a held INVALIDATE lifts the stops, reads three and three; one in which the refused INVALIDATE lifts nothing reads one and one.
#[test]
fn an_invalidate_the_transport_refused_lifts_the_stops_for_the_engine_s_room_and_one_held_back_lifts_none()
 {
    wide_scene(0x573, |mut scene| {
        open_beside_a_silent_owner(&mut scene);
        let holders: Vec<OperationId> = (0..4)
            .map(|_| scene.submit(key(200), Request::Get, &[], WAIT_US))
            .collect();
        // The first round admits the four gets, and the second's poll sends their GETs.
        scene.round();
        scene.round();
        let filling = fill_the_link(&mut scene);
        let refused = |scene: &Scene<'_, '_>| {
            let (engine, driver) = (scene.driver.client().refusals(), scene.driver.counters());
            [engine.receive_pressure, driver.refusals.receive_pressure]
        };
        let before = refused(&scene);
        let waiting: Vec<OperationId> = (0..5)
            .map(|at| {
                let request = if at % 2 == 0 { Request::Get } else { ASKED };
                scene.submit(key(201 + at), request, &[], WAIT_US)
            })
            .collect();
        scene.round();
        assert!(
            (waiting.iter()).all(|id| scene.driver.admitted_us(*id).is_none()),
            "premise: the engine admitted no get and the transport took no INVALIDATE"
        );
        let after = refused(&scene);
        assert_eq!(
            [after[0] - before[0], after[1] - before[1]],
            [2, 2],
            "the engine's refused get calls and the driver's refused gets in the turn of the refused INVALIDATE"
        );
        let all = holders.into_iter().chain(filling).chain(waiting);
        finish(&mut scene, all);
    });
}

/// An invalidate that the transport refuses counts once for request pressure, and one that the pass holds back behind it is refused by no engine and counts nothing. The link toward the owner is full, and two invalidates are submitted. Each of three turns offers the first, whose frame the transport refuses, and holds the second back. The driver counts the first invalidate once. The owner then receives, and the next turn sends both: the link filled under the request fields 1 to 64, each refused offer spent one field, so the two leave under 68 and 69, which shows the three calls that the engine refused. A count of refused offers reads three, and one that counted the invalidate held back reads two. The word of the refusals reads true behind the three turns and false behind the turn that sent both, which rejects an invalidate that moves its count and leaves the word unset.
#[test]
fn an_invalidate_the_transport_refuses_in_three_turns_counts_once_and_the_one_held_back_counts_nothing()
 {
    wide_scene(0x575, |mut scene| {
        open_beside_a_silent_owner(&mut scene);
        let filling = fill_the_link(&mut scene);
        assert_eq!(filling.len(), LINK, "premise: the link was empty");
        let before = turned_down(&scene);
        let [refused, behind] = [101, 102].map(|n| scene.submit(key(n), ASKED, &[], WAIT_US));
        for _ in 0..3 {
            scene.round();
        }
        assert_eq!(
            [refused, behind].map(|id| scene.driver.admitted_us(id)),
            [None, None],
            "premise: the full link took neither INVALIDATE"
        );
        let once = TurnedDown {
            invalidates: InvalidateRefusals {
                request_pressure: 1,
                ..before.invalidates
            },
            ..before
        };
        assert_eq!(
            turned_down(&scene),
            once,
            "the refused invalidate, once behind three refused offers"
        );
        assert!(
            scene.driver.refusals_changed(),
            "the word of the refusals, behind the turns that counted the invalidate"
        );
        the_owner_receives(&mut scene);
        scene.round();
        let frames = standing(&scene);
        assert_eq!(
            frames[frames.len() - 2..],
            [(101, 68), (102, 69)],
            "the three refused offers spent the fields 65 to 67, and the turn with room sent both"
        );
        assert_eq!(
            turned_down(&scene),
            once,
            "the invalidate held back was refused by no engine"
        );
        assert!(
            !scene.driver.refusals_changed(),
            "the word of the refusals, behind the turn that sent both"
        );
        finish(&mut scene, filling.into_iter().chain([refused, behind]));
    });
}

/// One invalidate counts under two causes where its send finds the session's send sequence spent: once for request pressure there, and once for no session at its next offer. The send sequence stands at its end, and three invalidates of distinct keys are submitted. The first turn offers the first, whose send finds no sequence: the engine ends the session and leaves the INVALIDATE unsent, which it reports as request pressure. The second and the third are offered behind it and are refused for no session. The next turn offers the first again, which meets no session as well. The driver counts one invalidate for request pressure and three for no session.
#[test]
fn an_invalidate_whose_send_finds_the_sequence_spent_counts_for_request_pressure_and_then_for_no_session()
 {
    wide_scene(0x576, |mut scene| {
        open_beside_a_silent_owner(&mut scene);
        let before = turned_down(&scene);
        let sessions = scene.driver.client_mut().sessions_mut();
        sessions.set_send(PeerId(0), u64::MAX);
        let [unsent, second, third] = [1, 2, 3].map(|n| scene.submit(key(n), ASKED, &[], WAIT_US));
        scene.round();
        assert_eq!(
            [unsent, second, third].map(|id| scene.driver.ended(id)),
            [false, true, true],
            "premise: the first invalidate waits, and the two behind it ended in that turn"
        );
        let first_turn = TurnedDown {
            invalidates: InvalidateRefusals {
                request_pressure: 1,
                no_session: 2,
                ..before.invalidates
            },
            ..before
        };
        assert_eq!(
            turned_down(&scene),
            first_turn,
            "the first for the spent sequence, the two behind it for no session"
        );
        assert_eq!(scene.end(unsent, 1).outcome, Outcome::OwnerUnavailable);
        let both_causes = TurnedDown {
            invalidates: InvalidateRefusals {
                no_session: 3,
                ..first_turn.invalidates
            },
            ..first_turn
        };
        assert_eq!(
            turned_down(&scene),
            both_causes,
            "the first invalidate's next offer meets no session, its second cause"
        );
        for id in [second, third] {
            assert!(matches!(scene.take(id), Taken::Done(_)));
        }
        scene.silent = false;
        scene.drain();
    });
}

/// An invalidate whose client has spent its request numbers counts once for them. The client's count of invalidate request fields stands at its last value beside a session that stands. The turn behind an invalidate's submit has the engine refuse it unsent for the spent numbers, and it ends `OwnerUnavailable` there, the slot listing one endpoint.
#[test]
fn an_invalidate_whose_client_spent_its_request_numbers_counts_once_for_them() {
    wide_scene(0x577, |mut scene| {
        open_beside_a_silent_owner(&mut scene);
        scene.driver.client_mut().seed_invalidate_request(u64::MAX);
        let before = turned_down(&scene);
        let invalidate = scene.submit(key(1), ASKED, &[], WAIT_US);
        let ended = scene.end(invalidate, 1);
        assert_eq!(
            (ended.outcome, ended.admitted_us),
            (Outcome::OwnerUnavailable, None)
        );
        let spent = TurnedDown {
            invalidates: InvalidateRefusals {
                request_numbers_spent: 1,
                ..before.invalidates
            },
            ..before
        };
        assert_eq!(turned_down(&scene), spent);
        scene.silent = false;
        scene.drain();
    });
}

/// What a history keeps of one operation: its outcome, the time of the turn that admitted it, and the time of its terminal.
type Ended = (Outcome, Option<u64>, u64);

/// The entries of a history's table: twice the link's datagrams, so the link fills while gets and deferred invalidates hold entries beside the sent ones.
const HISTORY_ENTRIES: u32 = 128;

/// One seeded history beside a link that refuses. For 240 rounds the owner takes its turns for twelve rounds and none for the next twelve, so the link toward it fills and then takes nothing more until the owner receives again. Each round the seed draws up to sixteen submits into the table's free entries: a get of one of four keys, an invalidate of one of them under the cases' interval, which waits behind a sent one of its key and interval, or an invalidate under an interval of its own; one in four has a deadline three to twenty rounds away. One round in six a cancel names a drawn operation. Behind the 240 rounds the owner takes its turns until every operation has ended. Returns what each operation ended as, in submit order, and the datagrams the link refused toward the owner.
fn history(seed: u64) -> (Vec<Ended>, u64) {
    let mut kept = (Vec::new(), 0);
    scene_of_entries(seed, HISTORY_ENTRIES, |mut scene| {
        scene.open(1);
        let mut draw = SplitMix64::new(seed);
        let mut ids: Vec<OperationId> = Vec::new();
        let mut ended: Vec<Option<Ended>> = Vec::new();
        let mut round = 0u64;
        while round < 240 || ended.iter().any(Option::is_none) {
            assert!(round < 4_240, "every operation ends");
            let submitting = round < 240;
            scene.silent = submitting && (round / 12) % 2 == 1;
            let submits = if submitting { draw.below(17) } else { 0 };
            for _ in 0..submits {
                if scene.driver.counters().entries_in_use == HISTORY_ENTRIES {
                    break;
                }
                let own = ids.len() as u64 + 10;
                let request = match draw.below(8) {
                    0 => Request::Get,
                    1 => ASKED,
                    _ => Request::Invalidate {
                        low: own,
                        high: own,
                    },
                };
                let wait_us = match draw.below(4) {
                    0 => ROUND_US * (3 + draw.below(18)),
                    _ => WAIT_US,
                };
                let named = key(1 + draw.below(4) as u8);
                ids.push(scene.submit(named, request, &[], wait_us));
                ended.push(None);
            }
            if submitting && !ids.is_empty() && draw.below(6) == 0 {
                let at = draw.below(ids.len() as u64) as usize;
                let _cancelled = scene.cancel(ids[at]);
            }
            scene.round();
            for (id, slot) in ids.iter().zip(&mut ended) {
                if slot.is_none()
                    && let Taken::Done(terminal) = scene.take(*id)
                {
                    *slot = Some((terminal.outcome, terminal.admitted_us, terminal.decided_us));
                }
            }
            round += 1;
        }
        let refused = scene.net.borrow().report(1).full;
        scene.drain();
        kept = (ended.into_iter().flatten().collect(), refused);
    });
    kept
}

/// No outcome changes. Each of two seeded histories runs twice over a link that takes nothing behind its first refusal in a turn: once as the driver stands, and once with every waiting INVALIDATE offered behind a refused one, as a pass with no stop offers them. Every operation ends in the same outcome, admitted in the same turn and ended in the same turn, in both runs. The premise holds the history to a link that refused sends in the first run and more of them in the second, which the offers behind each refusal are.
#[test]
fn a_seeded_history_beside_a_refusing_link_ends_each_operation_as_a_pass_with_no_stop_ends_it() {
    for seed in [0x5EED_0E01, 0x5EED_0E02] {
        let (stopped, refused) = history(seed);
        let (unstopped, refused_unstopped) = {
            let _planted = plant(Plant::EveryInvalidateOffered);
            history(seed)
        };
        assert!(
            0 < refused && refused < refused_unstopped,
            "premise: the link refused sends, and more of them where each waiting INVALIDATE is offered: {refused} and {refused_unstopped}"
        );
        assert_eq!(
            stopped, unstopped,
            "an operation's outcome, its admission or its ending moved under the stop"
        );
    }
}
