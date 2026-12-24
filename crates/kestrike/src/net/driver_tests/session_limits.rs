//! The cases that pin what the session policy leaves as it stands: the limit of the abandonment, which its module states for a CONFIRM that the abandoning turn's own poll sends and which the cases hold for a CONFIRM sent a turn earlier as well; the module's statement that a put its session ended shows no lost session; and the rule that a request counts only under the generation of its admission. Each group is a pin beside a control of its own scene, over the simulated link.
//!
//! - The abandonment. The turn that abandons an opening polls first, and the abandonment leaves without its READY every CONFIRM of the opening whose READY that poll has not read. Two cases let such a CONFIRM through to the owner, one that the abandoning turn's own poll sends and one that the turn ahead of it sends: the owner activates the CONFIRM's session, which ends the one that served, the client refuses the READY and keeps the earlier session through the backoff, and the opening at the backoff's end brings both ends to one session, which serves. The control holds the CHALLENGE past the abandoning turn, so no CONFIRM leaves and both ends keep the session that served.
//! - The put's twin. The engine's outcome of a put names no decider, so a put its session ended shows the policy no lost session, and behind a datagram the client accepted since the put's admission it shows no silence either. The cases cover two ways in which a standing session stops serving a put in flight: its send sequence is spent, which ends the session, and its route is withdrawn, which ends the session's gets and puts and leaves its entry. Behind either the record stays up while nothing more is submitted, and the next request's refusal opens: at once behind a refusal for no session, one opening time later behind a refusal as unrouted. The control is the get of the same scene, whose ending shows the lost session and opens in its own turn. The put with no datagram accepted since its admission stands in [`a_put_its_session_ends_inside_a_turns_offers_sets_the_silence_deadline_in_that_turn`](super::sessions) for the spent sequence and in the endings table's row of a put under a withdrawn route.
//! - The standing generation. A get and a put that their session ends, each admitted under the generation before the standing one and each admitted at the generation's last value, show the policy nothing. The control takes the rows of the generation before and changes the generation of the admission alone, to the standing one: the get then shows the lost session and the put its silence. Each row and each control runs twice: behind a send sequence that an invalidate's offer finds spent, where the read behind the turn's offers writes the terminal, and behind a withdrawn route, where the turn's step does.
//!
//! The cases beside these that the groups rest on stand among the session cases: [`an_abandoned_opening_leaves_the_standing_session_and_no_late_reply_reopens_it`](super::sessions), [`a_get_its_session_ends_inside_a_turns_offers_opens_in_that_turn`](super::sessions), [`a_put_ended_not_started_shows_no_silence_and_the_refusal_behind_it_opens_at_once`](super::sessions) and [`a_request_admitted_at_the_generations_last_value_shows_the_policy_nothing`](super::sessions), and among the driver's own: [`the_session_generation_counts_each_activation_across_a_session_that_ends_and_a_new_one`](super) and [`the_session_generation_stands_at_its_last_value_and_invalidates_end_there_as_below_it`](super).

use crate::net::client::SessionState;
use crate::net::datagram::PeerId;
use crate::net::driver::{OperationId, Outcome, Record, Request, Standing, Taken, Terminal};
use crate::net::frame::{Kind, Status};
use crate::net::owner_tests::{key, payload};
use crate::net::rules::{Capture, Chain, Effect, MANIFEST, Message, Rule, Selector};

use super::sessions::{
    arrivals, decline_confirms, nothing_opens, owner_epoch, put_of, rounds_until,
};
use super::{OPEN_US, POLICY, ROUND_US, Scene, scene, scene_built, slot_zero};

/// The turn whose poll reads the owner's CHALLENGE to the last HELLO of an opening the policy abandons.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum Read {
    /// The turn ahead of the abandoning one: its poll sends the CONFIRM, and the abandoning turn's poll has not read the READY.
    Ahead,
    /// The abandoning turn, whose poll sends the CONFIRM ahead of the abandonment.
    Abandoning,
    /// The turn behind the abandoning one: the abandonment has drawn the next bootstrap sequence, so the CHALLENGE echoes no frame the client holds and brings no CONFIRM.
    Behind,
}

/// The kind and the session epoch of the datagram at the back of the queue toward the driver: the newest one in flight while the link reorders none, as in these scenes.
fn newest_toward_driver(scene: &Scene<'_, '_>) -> Option<(Kind, u64)> {
    let newest = scene.net.borrow().peek(0)?;
    let header = Message::decode(0, 0, 0, &newest).header?;
    Some((header.kind, header.epoch))
}

/// Frames of kind `kind` the link carried toward the owner since the scene's chain was set, as the chain's tap saw them. The tap sees each send, so a frame the client sends twice counts twice.
fn carried(scene: &Scene<'_, '_>, kind: Kind) -> usize {
    let net = scene.net.borrow();
    let chain = net.rules();
    assert_eq!(chain.overflow(), None, "premise: the tap saw every frame");
    let wanted = |seen: &&Capture| (seen.kind, seen.toward) == (Some(kind), 1);
    chain.captures().iter().filter(wanted).count()
}

/// CONFIRMs the link carried toward the owner since the scene's chain was set ([`carried`]).
fn confirms(scene: &Scene<'_, '_>) -> usize {
    carried(scene, Kind::Confirm)
}

/// Sets a chain of no rule and one tap on the scene's link: the link delivers as with no chain, and the tap's captures hold each frame it carries from here on.
fn tap(scene: &Scene<'_, '_>) {
    let chain = Chain::new(Vec::new(), &[0], &MANIFEST).expect("a chain within the manifest");
    scene.net.borrow_mut().set_rules(chain);
}

/// The epochs of the sessions the two ends hold active: the client's, read through the driver's view of its client, and the owner's.
fn ends(scene: &Scene<'_, '_>) -> (Option<u64>, Option<u64>) {
    (scene.driver.client().session_epoch(), owner_epoch(scene))
}

/// Rounds until operation `id` has its terminal, at most `rounds`, and returns it with the policy's record as the round that wrote it left it. The record is copied behind each round and ahead of the `take` that reads the terminal, which is a call of the driver of its own: what a driver showed its policy only at that `take` is not in the copy. `ended` says, behind each round, whether the engine has ended the request by then, and the first round for which it does must be the one whose `take` returns the terminal.
fn end_shown(
    scene: &mut Scene<'_, '_>,
    id: OperationId,
    rounds: u64,
    ended: impl Fn(&Scene<'_, '_>) -> bool,
) -> (Terminal, Record) {
    for _ in 0..rounds {
        scene.round();
        let shown = scene.driver.record();
        let ended = ended(scene);
        let taken = scene.take(id);
        assert_eq!(
            matches!(taken, Taken::Done(_)),
            ended,
            "the turn in which the engine ends the request, and no other, writes its terminal"
        );
        if let Taken::Done(terminal) = taken {
            return (terminal, shown);
        }
    }
    panic!("the operation ends within {rounds} rounds");
}

/// An opening beside a session that serves, abandoned at twice the opening time, whose last HELLO the owner answers two rounds ahead of the abandoning turn with a CHALLENGE that the driver's poll reads in the turn `read` names. Under the session a get's silence opens against a peer that declines every CONFIRM, and the owner takes three more turns behind its third CHALLENGE and none from there until it answers the opening's fourth HELLO, which waits at its address, as in the session cases' abandonment. That answer comes two rounds ahead of the abandoning turn, and from it on the link lets every CONFIRM through, holds the CHALLENGE to the round `read` names, delivers each READY one round late, past the poll of the turn behind its CONFIRM's, and shows a tap each frame it carries.
///
/// Where the CHALLENGE is read in the abandoning turn or ahead of it, that turn's poll sends one CONFIRM and the owner activates the session the CHALLENGE named in the same round, which ends the one that served. The READY reaches the client behind the abandonment: the client refuses it as naming no handshake and holds its first session, with the engine's state `Failed`, through the one opening time the record backs off, while the owner holds the later one. Where the CHALLENGE is read behind the abandoning turn the client refuses it, no CONFIRM leaves, and both ends hold the first session through that backoff. In each case the record stands through that time as the abandonment left it, down under the first generation with one failed opening; the turn at the next-open time opens, which leaves the record with an opening begun there and the engine's state `Opening`, and its poll, which runs ahead of that opening, sends no CONFIRM; the opening's one HELLO leaves in the next round, and that opening brings both ends to one further session, under which a get returns the stored bytes.
fn an_abandoned_opening_whose_last_challenge_is_read(read: Read) {
    let stored = payload(100, 6);
    scene_built(0xABD, slot_zero, &[(key(1), 0, &stored)], 0, |mut scene| {
        scene.open(1);
        let first = scene.driver.client().session_epoch();
        assert_eq!(
            (owner_epoch(&scene), first.is_some()),
            (first, true),
            "premise: both ends hold the first session"
        );
        decline_confirms(&scene);
        scene.silent = true;
        let began_us = scene.now() + POLICY.silence_floor_us;
        let short = scene.submit(key(1), Request::Get, &[], 3 * ROUND_US);
        assert_eq!(scene.end(short, 4).outcome, Outcome::Expired);
        rounds_until(&mut scene, 40, |scene| scene.hellos.len() == 2);
        scene.silent = false;
        rounds_until(&mut scene, 400, |scene| scene.hellos.len() == 4);
        for _ in 0..3 {
            scene.round();
        }
        scene.silent = true;
        let abandon_us = began_us + 2 * OPEN_US;
        let answer_us = abandon_us - 2 * ROUND_US;
        while scene.now() < answer_us {
            scene.round();
        }
        let opening = Standing::Opening { began_us };
        assert_eq!(
            (scene.driver.record().standing, scene.hellos.len()),
            (opening, 5),
            "premise: the opening is in flight, and its fourth HELLO waits at the owner's address"
        );
        // A datagram the link holds `n` rounds is read `n` rounds behind the round that sent it, and one it does not hold in the next.
        let read_us = match read {
            Read::Ahead => abandon_us - ROUND_US,
            Read::Abandoning => abandon_us,
            Read::Behind => abandon_us + ROUND_US,
        };
        let held = Effect::Delay((read_us - answer_us) / ROUND_US);
        let rules = vec![
            Rule::new(Selector::Kind(Kind::Challenge), held),
            Rule::new(Selector::Kind(Kind::Ready), Effect::Delay(2)),
        ];
        // The tap behind both rules sees each frame as the link carries it.
        let chain = Chain::new(rules, &[2], &MANIFEST).expect("a chain within the manifest");
        scene.net.borrow_mut().set_rules(chain);
        scene.silent = false;
        scene.round();
        let Some((Kind::Challenge, challenged)) = newest_toward_driver(&scene) else {
            panic!("premise: the owner answered the opening's last HELLO with a CHALLENGE")
        };
        let challenged = Some(challenged);
        assert!(
            challenged > first,
            "premise: the CHALLENGE names a session behind the first"
        );
        scene.round();
        let ahead = read == Read::Ahead;
        assert_eq!(
            (owner_epoch(&scene), confirms(&scene)),
            (if ahead { challenged } else { first }, usize::from(ahead)),
            "ahead of the abandoning turn a CONFIRM leaves, and the owner activates the challenged session, only where the turn ahead read the CHALLENGE"
        );
        scene.round();
        let next_open_us = abandon_us + OPEN_US;
        let down = Standing::Down { next_open_us };
        assert_eq!(
            (scene.driver.record().standing, scene.now() - ROUND_US),
            (down, abandon_us),
            "premise: the turn at twice the opening time abandoned the opening, and the record backs off one opening time"
        );
        let sent = read != Read::Behind;
        let owner = owner_epoch(&scene);
        assert_eq!(
            (owner, scene.driver.client().state(), confirms(&scene)),
            (
                if sent { challenged } else { first },
                SessionState::Failed,
                usize::from(sent)
            ),
            "the owner holds the challenged session where one CONFIRM of the abandoned opening left, and the first where none did, and the abandonment leaves the engine's state `Failed`"
        );
        let held = if sent { Kind::Ready } else { Kind::Challenge };
        assert_eq!(
            newest_toward_driver(&scene),
            challenged.map(|epoch| (held, epoch)),
            "premise: the reply of the challenged session is in flight behind the abandoning turn's poll, the READY where a CONFIRM left and else the CHALLENGE"
        );
        let before = arrivals(&scene);
        let mismatches = scene.driver.client().session_report().mismatched;
        // The abandonment is the record's first failed opening, and nothing moves the record until the next-open time.
        let backed_off = Record {
            generation: 1,
            failed: 1,
            standing: down,
        };
        let stands = |scene: &Scene<'_, '_>| {
            assert_eq!(
                (
                    ends(scene),
                    scene.driver.record(),
                    scene.driver.client().state(),
                    confirms(scene)
                ),
                (
                    (first, owner),
                    backed_off,
                    SessionState::Failed,
                    usize::from(sent)
                ),
                "behind the abandoning turn and behind each round of the backoff each end holds its session, the record stands as the abandonment left it, down under generation 1 with one failed opening, the engine's state reads `Failed`, no further CONFIRM leaves, and no reply reopens the abandoned opening"
            );
        };
        stands(&scene);
        scene.round();
        stands(&scene);
        scene.round();
        stands(&scene);
        let since = arrivals(&scene);
        let mismatched = scene.driver.client().session_report().mismatched - mismatches;
        assert_eq!(
            (since.0 - before.0, since.1 - before.1, mismatched),
            (1, 1, u64::from(sent)),
            "the one reply the link held reaches the client behind the abandoning turn, and its session table refuses it: the READY as naming no handshake, the CHALLENGE as echoing no frame the client holds"
        );
        while scene.now() < next_open_us {
            scene.round();
            stands(&scene);
        }
        // The turn at the next-open time polls ahead of its decision to open, so a CONFIRM of the abandoned opening that its poll sent would leave here.
        scene.round();
        let reopened = Record {
            standing: Standing::Opening {
                began_us: next_open_us,
            },
            ..backed_off
        };
        assert_eq!(
            (
                scene.driver.record(),
                scene.driver.client().state(),
                carried(&scene, Kind::Hello),
                confirms(&scene)
            ),
            (reopened, SessionState::Opening, 0, usize::from(sent)),
            "the turn at the next-open time opens: the record reads an opening begun there and the engine's state `Opening`, no HELLO has left since the CHALLENGE, and the turn's poll, which runs ahead of the opening, sent no CONFIRM of the abandoned one"
        );
        rounds_until(&mut scene, OPEN_US / ROUND_US - 1, |scene| {
            scene.driver.session_generation(0) == 2
        });
        let (client, replaced) = ends(&scene);
        assert_eq!(
            (&scene.hellos[5..], carried(&scene, Kind::Hello)),
            (&[next_open_us + ROUND_US][..], 1),
            "the turn at the next-open time opened, and its one HELLO left in the next round, sent once"
        );
        assert!(
            client == replaced && replaced > challenged,
            "both ends hold one session behind the one the CHALLENGE named: {client:?} and {replaced:?} behind {challenged:?}"
        );
        let got = scene.submit(key(1), Request::Get, &[], 40_000);
        assert!(
            scene.end(got, 100).bytes() == stored.as_slice(),
            "the replacing session serves the stored bytes"
        );
        assert_eq!(
            (ends(&scene), scene.driver.session_generation(0)),
            ((replaced, replaced), 2),
            "both ends hold the replacing session, under generation 2, when the get returns"
        );
    });
}

/// The abandonment's limit, for a CONFIRM the abandoning turn's own poll sends: a CHALLENGE that echoes the opening's last HELLO is read in the turn that abandons the opening, its CONFIRM passes, and the ends hold different sessions through the backoff ([`an_abandoned_opening_whose_last_challenge_is_read`]).
#[test]
fn a_confirm_the_abandoning_turn_sends_leaves_the_ends_on_different_sessions_through_the_backoff() {
    an_abandoned_opening_whose_last_challenge_is_read(Read::Abandoning);
}

/// The same limit for a CONFIRM sent a turn earlier: the turn ahead of the abandoning one reads the CHALLENGE and sends the CONFIRM, the READY is still in flight when the abandoning turn polls, and the ends hold different sessions through the backoff as behind a CONFIRM of the abandoning turn itself.
#[test]
fn a_confirm_sent_a_turn_ahead_of_the_abandonment_leaves_the_same_split_behind_its_late_ready() {
    an_abandoned_opening_whose_last_challenge_is_read(Read::Ahead);
}

/// The control of both: the same scene with the CHALLENGE held one round past the abandoning turn. The client refuses it, the link carries no CONFIRM toward the owner, and the owner keeps the session that served, which the client holds too, until the opening at the backoff's end replaces it at both ends.
#[test]
fn a_challenge_read_behind_the_abandoning_turn_brings_no_confirm_and_both_ends_keep_the_session() {
    an_abandoned_opening_whose_last_challenge_is_read(Read::Behind);
}

/// How a standing session stops serving a request in flight.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum Ended {
    /// The session's send sequence stands at its end, and the next frame staged under the session finds none: the engine ends the session there, and its state still reads `Active`.
    SpentSequence,
    /// The shard's route rises above the session's tenure, and the next poll ends the session's gets and puts. The session's entry stands.
    WithdrawnRoute,
}

/// One request under a standing session that `ending` ends behind a datagram of the owner that the client accepted: a put of 200,000 bytes where `put`, and else a get of a stored object of that size. The put is in flight when the first datagram since its admission reaches the client, and its ending comes behind that one datagram. The get is in flight once the link has carried an ACK of it, which the engine sends only behind the owner's START. The turn in which the engine ends the request writes its terminal. Hands `behind` the scene behind the turn that wrote the request's terminal, that terminal, and the policy's record as that turn left it ([`end_shown`]).
fn a_request_its_session_ends_behind_an_accepted_datagram(
    put: bool,
    ending: Ended,
    behind: impl FnOnce(Scene<'_, '_>, Terminal, Record),
) {
    let stored = payload(200_000, 3);
    let (asked, sent) = if put {
        put_of(200_000, 5)
    } else {
        (Request::Get, Vec::new())
    };
    scene_built(0x7B1, slot_zero, &[(key(1), 0, &stored)], 0, |mut scene| {
        scene.open(1);
        tap(&scene);
        let name = if put { 2 } else { 1 };
        let admitted_us = scene.now();
        let flying = scene.submit(key(name), asked, &sent, 400_000);
        // This round's turn admits the request, behind its poll.
        scene.round();
        let before = arrivals(&scene);
        // The put's ending comes behind the first datagram that reaches the client since its admission, and the put's own result shows that the client accepted that datagram, since a put with none accepted holds a silence deadline. A get's result shows no such thing, so the get waits for its ACK toward the owner, which the engine sends only behind the owner's START: a reply that the client's fetch core took.
        let reached = |scene: &Scene<'_, '_>| {
            if put {
                arrivals(scene).0 > before.0
            } else {
                carried(scene, Kind::Ack) > 0
            }
        };
        for _ in 0..20 {
            if reached(&scene) {
                break;
            }
            scene.round();
        }
        assert_eq!(
            (
                reached(&scene),
                arrivals(&scene).1 - before.1,
                scene.take(flying)
            ),
            (true, 0, Taken::Pending),
            "premise: a datagram of the owner reached the client since the admission, for the get a reply its fetch core took, which an ACK of the get toward the owner shows, the client's session table refused none of the datagrams that reached it, and the request is in flight"
        );
        let exhausted = scene.driver.client().session_report().exhausted_sessions;
        match ending {
            Ended::SpentSequence => {
                (scene.driver.client_mut().sessions_mut()).set_send(PeerId(0), u64::MAX);
            }
            Ended::WithdrawnRoute => scene.withdraw_route(),
        }
        // The engine ends the request in the first poll behind a withdrawal, and behind a spent send sequence in the poll in which the session table counts the session as exhausted.
        let (ended, shown) = end_shown(&mut scene, flying, 3, |scene| match ending {
            Ended::SpentSequence => {
                scene.driver.client().session_report().exhausted_sessions > exhausted
            }
            Ended::WithdrawnRoute => true,
        });
        assert_eq!(
            ended.admitted_us,
            Some(admitted_us),
            "premise: the turn behind the submit admitted the request"
        );
        behind(scene, ended, shown);
    });
}

/// The put's twin of a get its session ended, behind an accepted datagram, over a spent send sequence and over a withdrawn route. The put ends `Unknown` with no endpoint, which names no decider: it shows the policy no lost session, and no silence, since the client accepted a datagram since its admission. In the turn of the ending, and through the silence floor and two opening times behind it, the record stays up with no silence deadline, the generation stays 1 and no HELLO leaves, with no get in flight and nothing more submitted. The HELLOs of that stretch are counted twice: by the scene's list, which holds each HELLO of a new bootstrap sequence, and by a tap that sees each send from behind the first session's opening on, so a HELLO sent again under the sequence it bore counts as well. The next put then ends `OwnerUnavailable` with no admission, and its refusal opens: in its own turn behind the refusal for no session that a spent send sequence leaves, and one opening time later behind the refusal as unrouted that a withdrawn route leaves; neither refusal counts a failed opening. Behind the withdrawn route the record stands down through that opening time and the turn at the next-open time opens. The turn that opens leaves the engine's state `Opening` with no HELLO sent, and the opening's one HELLO leaves in the round behind it. From the refused put's submit through the turn that takes the replacing READY, which starts the second generation, and four rounds behind that turn, the link carries no BEGIN and no CANCEL of a put toward the owner, counted by a tap that sees each send, so a frame that the link carried ahead of the window counts when it is sent again: the refused put ended with no send call that took a frame of it, and the session its refusal opens sends none.
#[test]
fn a_put_its_session_ended_behind_an_accepted_datagram_shows_nothing_and_the_next_refusal_opens() {
    for ending in [Ended::SpentSequence, Ended::WithdrawnRoute] {
        a_request_its_session_ends_behind_an_accepted_datagram(
            true,
            ending,
            |mut scene, ended, shown| {
                assert_eq!(
                    (ended.outcome, ended.endpoint),
                    (Outcome::Unknown, None),
                    "premise: its session ended the put under {ending:?}"
                );
                let claim = format!(
                    "a put its session ended behind an accepted datagram showed the policy an ending under {ending:?}"
                );
                let up = Record {
                    generation: 1,
                    failed: 0,
                    standing: Standing::Up { silence_us: None },
                };
                assert_eq!(shown, up, "{claim}");
                nothing_opens(&mut scene, &claim);
                // The tap set behind the first session's opening sees each send, a repeat under an old bootstrap sequence among them, which the scene's list of HELLOs leaves out. It is read here, ahead of the window's own chain, which replaces it.
                assert_eq!(
                    carried(&scene, Kind::Hello),
                    0,
                    "a HELLO left between the first session's opening and the end of the stretch in which nothing opens under {ending:?}"
                );
                assert_eq!(
                    scene.begins.len(),
                    1,
                    "premise: the link carried the BEGIN of one put, the one its session ended"
                );
                // A chain of its own for the window: its tap counts each HELLO, BEGIN and CANCEL the link carries from the refused put's submit on.
                tap(&scene);
                let (next, bytes) = put_of(20_000, 6);
                let refused = scene.submit(key(3), next, &bytes, 40_000);
                let (refusal, shown) = end_shown(&mut scene, refused, 1, |_| true);
                assert_eq!(
                    (refusal.outcome, refusal.admitted_us),
                    (Outcome::OwnerUnavailable, None),
                    "the engine admits no request behind {ending:?}"
                );
                let (opens_us, opened) = match ending {
                    Ended::SpentSequence => (refusal.decided_us, shown),
                    Ended::WithdrawnRoute => {
                        let next_open_us = refusal.decided_us + OPEN_US;
                        let down = Record {
                            standing: Standing::Down { next_open_us },
                            ..up
                        };
                        assert_eq!(
                            shown, down,
                            "a refusal as unrouted backs the record off one opening time and counts no failed opening"
                        );
                        while scene.now() < next_open_us {
                            scene.round();
                        }
                        assert_eq!(
                            (scene.driver.record(), carried(&scene, Kind::Hello)),
                            (down, 0),
                            "the record stands down through the backoff, and no HELLO leaves in it"
                        );
                        // The turn at the next-open time, by itself.
                        scene.round();
                        (next_open_us, scene.driver.record())
                    }
                };
                let opening = Record {
                    standing: Standing::Opening { began_us: opens_us },
                    ..up
                };
                assert_eq!(
                    (
                        opened,
                        scene.driver.client().state(),
                        carried(&scene, Kind::Hello)
                    ),
                    (opening, SessionState::Opening, 0),
                    "the refusal's opening under {ending:?}, begun in the refusal's own turn behind a spent send sequence and in the turn at the next-open time behind a withdrawn route, with the engine's state `Opening`, no failed opening counted and no HELLO of it sent yet"
                );
                scene.round();
                assert_eq!(
                    scene.hellos[1..],
                    [opens_us + ROUND_US],
                    "the opening's one HELLO leaves in the round behind it under {ending:?}"
                );
                assert_eq!(
                    [Kind::Hello, Kind::PutBegin, Kind::PutCancel]
                        .map(|kind| carried(&scene, kind)),
                    [1, 0, 0],
                    "from the refused put's submit to the round behind the opening the link carries one HELLO, sent once, and no BEGIN and no CANCEL of a put toward the owner under {ending:?}"
                );
                // A client that kept the refused put would send its BEGIN once the opening's session is active: admitted in the offers of the turn that takes the READY, it leaves in the next turn's poll, and admitted one turn later, in the poll behind that.
                rounds_until(&mut scene, OPEN_US / ROUND_US, |scene| {
                    scene.driver.session_generation(0) == 2
                });
                for _ in 0..4 {
                    scene.round();
                }
                assert_eq!(
                    [Kind::PutBegin, Kind::PutCancel].map(|kind| carried(&scene, kind)),
                    [0, 0],
                    "a put that ended `OwnerUnavailable` left a frame under the session its refusal opened: from its submit through the turn that takes the replacing READY and four rounds behind it the link carries no BEGIN and no CANCEL of a put toward the owner under {ending:?}"
                );
            },
        );
    }
}

/// The control of the twin: the get of the same scene. Its session ends it `Failed` with the status of a session that no longer matches and no endpoint, and that ending shows the policy the lost session: the record reads an opening begun in the turn that wrote the terminal, under the first generation and with no failed opening, behind a spent send sequence as behind a withdrawn route, and the HELLO leaves in the next round with nothing more submitted.
#[test]
fn a_get_its_session_ended_behind_an_accepted_datagram_opens_in_the_turn_of_its_ending() {
    for ending in [Ended::SpentSequence, Ended::WithdrawnRoute] {
        a_request_its_session_ends_behind_an_accepted_datagram(
            false,
            ending,
            |mut scene, ended, shown| {
                assert_eq!(
                    (ended.outcome, ended.status, ended.endpoint),
                    (Outcome::Failed, Some(Status::SessionMismatch), None),
                    "premise: its session ended the get under {ending:?}"
                );
                let opening = Record {
                    generation: 1,
                    failed: 0,
                    standing: Standing::Opening {
                        began_us: ended.decided_us,
                    },
                };
                assert_eq!(
                    shown, opening,
                    "a get its session ended shows the lost session in that turn under {ending:?}"
                );
                scene.round();
                assert_eq!(
                    scene.hellos[1..],
                    [ended.decided_us + ROUND_US],
                    "the opening's HELLO under {ending:?}"
                );
            },
        );
    }
}

/// A generation two below the last value: the rows of the generation before admit under it and end under the one above it, the last value under which a request counts, and the control admits and ends under that one.
const GENERATION: u64 = u64::MAX - 2;

/// One request that its session ends with no datagram accepted since its admission, admitted while the record holds generation `admitted` and ended while it holds `standing`: a put where `put`, and else a get, over an empty volume. No reply but the handshake's reaches the driver. The request is submitted under the first generation, and the record's generation is set to `admitted` ahead of the turn that admits it and to `standing` behind that turn, so that, where the two differ, the admitting turn alone runs under the generation of the admission. The request's first frame leaves in the next turn, under the standing generation, and the session then stops serving it as `ending` names, which also sets where the turn reads the ending. Behind a spent send sequence the offer of an invalidate finds no sequence: the engine ends the session there and the request with it, and the turn's second read, behind its offers, writes the terminal, while the invalidate stays unsent and its refusal for no session has not come. Behind a withdrawn route the turn's poll ends the session's gets and puts, and the turn's step writes the terminal. A READY that starts a generation is itself a datagram the client accepts, behind which a put shows no silence whatever its generation, so the rows move the record's generation by the driver's own setter and end the request with no READY. Returns the terminal and the policy's record as the turn that wrote the terminal left it ([`end_shown`]).
fn a_request_its_session_ends_across_generations(
    put: bool,
    ending: Ended,
    admitted: u64,
    standing: u64,
) -> (Terminal, Record) {
    let (asked, sent) = if put {
        put_of(20_000, 5)
    } else {
        (Request::Get, Vec::new())
    };
    let mut left = None;
    scene(0x6E7, |mut scene| {
        scene.open(1);
        scene.cut_replies();
        let name = if put { 2 } else { 1 };
        let admitted_us = scene.now();
        let flying = scene.submit(key(name), asked, &sent, 40_000);
        scene.driver.start_generation_at(admitted);
        scene.round();
        scene.driver.start_generation_at(standing);
        scene.round();
        let unsent = match ending {
            Ended::SpentSequence => {
                (scene.driver.client_mut().sessions_mut()).set_send(PeerId(0), u64::MAX);
                let invalidate = Request::Invalidate { low: 0, high: 1 };
                Some(scene.submit(key(3), invalidate, &[], 40_000))
            }
            Ended::WithdrawnRoute => {
                scene.withdraw_route();
                None
            }
        };
        let now = scene.now();
        let (ended, shown) = end_shown(&mut scene, flying, 1, |_| true);
        let outcome = if put {
            Outcome::Unknown
        } else {
            Outcome::Failed
        };
        assert_eq!(
            (ended.outcome, ended.admitted_us, ended.decided_us),
            (outcome, Some(admitted_us), now),
            "premise: the turn behind the submit admitted the request, and its session ended it in this turn under {ending:?}"
        );
        if let Some(unsent) = unsent {
            assert_eq!(
                scene.take(unsent),
                Taken::Pending,
                "premise: the invalidate's refusal for no session has not come"
            );
        }
        left = Some((ended, shown));
    });
    left.expect("the scene ran")
}

/// A request counts only under the generation of its admission, and never at the last value, a put as a get, where the read behind the turn's offers writes its terminal as where the turn's step does. A request admitted under the generation before the standing one, and one admitted at the generation's last value, which the standing session reads too, is ended by its session with no datagram accepted since its admission, behind a spent send sequence and behind a withdrawn route: the record stands as it stood, at the standing generation, up with no silence deadline and with no failed opening.
#[test]
fn a_request_of_the_generation_before_or_at_the_last_value_shows_the_policy_nothing_put_or_get() {
    let before = (GENERATION, GENERATION + 1);
    let last = (u64::MAX, u64::MAX);
    let rows = [(false, before), (false, last), (true, before), (true, last)];
    for ending in [Ended::SpentSequence, Ended::WithdrawnRoute] {
        let shown = rows.map(|(put, (admitted, standing))| {
            a_request_its_session_ends_across_generations(put, ending, admitted, standing).1
        });
        let unchanged = rows.map(|(_, (_, generation))| Record {
            generation,
            failed: 0,
            standing: Standing::Up { silence_us: None },
        });
        assert_eq!(
            shown, unchanged,
            "an ending of another generation than the standing one, or at the last value, showed the policy a signal under {ending:?}: a get and a put, each admitted under the generation before and at the last value"
        );
    }
}

/// The control of the standing generation: the rows of the generation before, with the generation of the admission changed alone, to the standing one, the last value under which a request counts, behind either ending. The get's ending then shows the lost session, and the record reads an opening begun in that turn; the put's shows its silence, and the record holds a silence deadline one floor past the put's admission. Either record stands under the standing generation with no failed opening.
#[test]
fn the_same_ending_under_the_generation_of_its_admission_shows_the_lost_session_or_the_silence() {
    let generation = GENERATION + 1;
    let record = |standing| Record {
        generation,
        failed: 0,
        standing,
    };
    for ending in [Ended::SpentSequence, Ended::WithdrawnRoute] {
        let (get, shown) =
            a_request_its_session_ends_across_generations(false, ending, generation, generation);
        let opening = Standing::Opening {
            began_us: get.decided_us,
        };
        assert_eq!(
            shown,
            record(opening),
            "a get of the standing generation under {ending:?}"
        );
        let (put, shown) =
            a_request_its_session_ends_across_generations(true, ending, generation, generation);
        let admitted_us = put.admitted_us.expect("the engine admitted the put");
        let silent = Standing::Up {
            silence_us: Some(admitted_us + POLICY.silence_floor_us),
        };
        assert_eq!(
            shown,
            record(silent),
            "a put of the standing generation under {ending:?}"
        );
    }
}
