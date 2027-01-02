//! The owner's send turn over two peers on two links while a send takes no frame.
//!
//! A turn's two control classes, its ownership reply and its bootstrap replies, share the control credits, half the owner's batch, and the class that goes first alternates turn by turn. The data round takes what they left of the batch. A control reply whose send takes no frame does not end the batch: it stays where it waited, whole, and costs its visit as a sent reply does, so a turn's sends stay within the batch whatever the transport takes. One that the transport refuses as recovery due ends the batch there, with nothing offered behind it. A serving window that refuses the bootstrap round at its precheck ends the turn's bootstrap replies and its data, a control reply's own denied admission ends the batch, and a data round the window denies settles no frame behind the last datagram a failed call was charged to.
//!
//! The cases run over the scene of the PUT cases, whose two clients hold active sessions over one link each. A link's count of sends of which it took no frame counts the owner's transport calls toward its peer, since the owner's transport offers the link one datagram a call and stops a batch at the first datagram a link refuses.

use std::cell::Cell;
use std::rc::Rc;

use super::loss_grant_tests::Expiring;
use super::tests::{install_view, query_body, session_header, token};
use super::*;
use crate::net::link::Faults;
use crate::net::owner_tests::{Answered, Call, ONE_REPLY_RING, OWNER, PRINCIPALS, payload};
use crate::net::put_tests::{Scene, acknowledged_answers, keep_answers, request, scene_with};

/// The control replies the owner holds for its two peers: each peer's bootstrap reply slot with the count of waiting slots, and each peer's ownership reply with the count of queued ones.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
struct Slots {
    replies: [Option<Bootstrap>; 2],
    waiting: u32,
    ownership: [Option<OwnershipReply>; 2],
    queued: u32,
}

impl Slots {
    /// The kind, session epoch and sequence of each control reply held for `peer`, its bootstrap reply first.
    fn of(&self, peer: usize) -> Vec<(Kind, u64, u64)> {
        let reply = self.replies[peer].map(|reply| (reply.kind, reply.epoch, reply.sequence));
        let ownership =
            self.ownership[peer].map(|(header, _)| (header.kind, header.epoch, header.sequence));
        reply.into_iter().chain(ownership).collect()
    }

    /// The control replies held over both peers.
    fn held(&self) -> u32 {
        self.waiting + self.queued
    }
}

fn slots(scene: &Scene<'_, '_>) -> Slots {
    let owner = &scene.owner;
    Slots {
        replies: [owner.replies[0], owner.replies[1]],
        waiting: owner.waiting,
        ownership: [owner.ownership[0], owner.ownership[1]],
        queued: owner.ownership_waiting,
    }
}

/// Has each send toward `peer` take no frame while `refusing`, and each take its frame otherwise.
fn set_refusing(scene: &Scene<'_, '_>, peer: usize, refusing: bool) {
    let faults = Faults {
        would_block: if refusing { 100 } else { 0 },
        ..Faults::default()
    };
    scene.nets[peer].borrow_mut().set_faults(0, faults);
}

/// The sends toward `peer` of which its link took no frame.
fn refused(scene: &Scene<'_, '_>, peer: usize) -> u64 {
    scene.nets[peer].borrow().report(0).blocked
}

/// Every frame the owner sent toward `peer` since the last read of its link, with its body, in send order; the link keeps none.
fn left_toward(scene: &mut Scene<'_, '_>, peer: usize) -> Vec<(Header, Vec<u8>)> {
    let crc = scene.owner.crc;
    let mut frames = Vec::new();
    scene.nets[peer].borrow_mut().retain(0, |bytes| {
        let frame = parse(crc, bytes, false).expect("a frame of the owner");
        frames.push((frame.header(), frame.raw_body().to_vec()));
        false
    });
    frames
}

/// The kind, session epoch and sequence of each frame of `kind` among `frames`.
fn of_kind(frames: &[(Header, Vec<u8>)], kind: Kind) -> Vec<(Kind, u64, u64)> {
    let of_kind = frames.iter().filter(|(header, _)| header.kind == kind);
    of_kind
        .map(|(header, _)| (header.kind, header.epoch, header.sequence))
        .collect()
}

/// The request of each INVALIDATED among `frames`.
fn invalidated(frames: &[(Header, Vec<u8>)]) -> Vec<u64> {
    let answers = frames
        .iter()
        .filter(|(header, _)| header.kind == Kind::Invalidated);
    answers.map(|(header, _)| header.request).collect()
}

/// Client `peer` starts a new opening beside its active session, and its HELLO stands alone on the link toward the owner: a GET the client's poll sent again is taken off the link. Returns the HELLO's header.
fn hello(scene: &mut Scene<'_, '_>, peer: usize) -> Header {
    let (now, crc) = (scene.turn * 100, scene.owner.crc);
    scene.clients[peer].session(now);
    let _ = scene.clients[peer].poll(now);
    let mut hellos = Vec::new();
    scene.nets[peer].borrow_mut().retain(1, |bytes| {
        let header = parse(crc, bytes, false)
            .expect("a frame of the client")
            .header();
        if header.kind == Kind::Hello {
            hellos.push(header);
        }
        header.kind != Kind::Get
    });
    assert_eq!(hellos.len(), 1, "premise: the opening sends one HELLO");
    hellos[0]
}

/// Peer `peer` asks a question of `kind` about the owner's shard under its active session: WHO HOLDS, which the owner answers with a HOLDER bound to no tenure, or a PROBE, which it answers with a WRONG OWNER bound to the serving tenure. Returns the question's header, which its answer carries under the answer's kind.
fn asks(scene: &mut Scene<'_, '_>, peer: usize, kind: Kind) -> Header {
    let body = query_body(kind, token(scene).shard, None);
    let header = session_header(scene, peer, kind, body.len());
    scene.inject_edited(peer, &header, &body, |_| {});
    header
}

/// The control reply that waits for peer 0 in a row.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum Control {
    Challenge,
    Holder,
}

/// Two peers on two links, at reply rings of one. Peer 1 holds one INVALIDATED in its ring and two with the owner, and asks for the fixture's object. Peer 0's link takes no frame of a send while a control reply waits for peer 0: the CHALLENGE to its HELLO in one row, the HOLDER to its WHO HOLDS in the other. Each turn offers that reply once and leaves it whole where it waited, and in those same turns peer 1's work goes on: the first turn sends its first INVALIDATED and a kept answer takes the place in the ring, the turns behind it send the two others and the DATA of its GET with the object's bytes, and nothing leaves toward peer 0. The reply to peer 0 leaves whole at the first turn its link takes a frame.
#[test]
fn a_control_reply_whose_link_takes_no_frame_holds_back_no_other_peer_s_answers_or_data() {
    for control in [Control::Challenge, Control::Holder] {
        scene_with(ONE_REPLY_RING, &PRINCIPALS, |mut scene| {
            install_view(&mut scene);
            let (_covered, asked) = keep_answers(&mut scene, 3);
            let asked: Vec<u64> = asked.iter().map(|(_, frame)| frame.request).collect();
            let get = scene.get(1, request(0, 8), 1);
            scene.inject(1, &get);
            set_refusing(&scene, 0, true);
            // From the frame peer 0 sends: a CHALLENGE names the epoch behind the last one the owner issued its peer and echoes the HELLO's sequence, and a HOLDER carries its question's epoch and sequence.
            let issued = scene.owner.sessions.view(PeerId(0)).issued;
            let reply = match control {
                Control::Challenge => (Kind::Challenge, issued + 1, hello(&mut scene, 0).sequence),
                Control::Holder => {
                    let question = asks(&mut scene, 0, Kind::WhoHolds);
                    (Kind::Holder, question.epoch, question.sequence)
                }
            };
            let offered = refused(&scene, 0);
            scene.turns(1);
            let waited = slots(&scene);
            assert_eq!(
                (waited.of(0), waited.held(), refused(&scene, 0) - offered),
                (vec![reply], 1, 1),
                "{control:?}, premise: the reply to peer 0 waits behind one send of which its link took no frame"
            );
            let mut toward = left_toward(&mut scene, 1);
            assert_eq!(
                (invalidated(&toward), scene.owner.kept_invalidated().len()),
                (vec![asked[0]], 1),
                "{control:?}: the turn of the refused send sends peer 1's first INVALIDATED, and a kept answer takes its place in the ring"
            );
            for turn in 2..=4 {
                scene.turns(1);
                assert_eq!(
                    (slots(&scene), refused(&scene, 0) - offered),
                    (waited, turn),
                    "{control:?}, turn {turn}: each turn offers the reply once and leaves it whole where it waited"
                );
                toward.extend(left_toward(&mut scene, 1));
            }
            assert_eq!(
                (invalidated(&toward), scene.owner.kept_invalidated().len()),
                (asked, 0),
                "{control:?}: each INVALIDATED of peer 1 leaves while peer 0's link takes no frame"
            );
            let data = toward
                .iter()
                .filter(|(header, _)| (header.kind, header.request) == (Kind::Data, get.request));
            let data: Vec<&[u8]> = data.map(|(_, body)| &body[..]).collect();
            assert_eq!(
                data,
                [&payload(1000, 1)[..]],
                "{control:?}: the DATA of peer 1's GET leaves with the object's bytes"
            );
            assert_eq!(
                left_toward(&mut scene, 0),
                [],
                "{control:?}: nothing left toward peer 0"
            );
            set_refusing(&scene, 0, false);
            scene.turns(1);
            let left = left_toward(&mut scene, 0);
            assert_eq!(
                (of_kind(&left, reply.0), left.len(), slots(&scene).held()),
                (vec![reply], 1, 0),
                "{control:?}: the reply leaves whole, and alone, at the first turn its link takes a frame"
            );
        });
    }
}

/// The owner's receive step alone over what stands on both links, so no send stands between a frame's taking and the reading of its reply.
fn receive(scene: &mut Scene<'_, '_>) {
    for net in &scene.nets {
        net.borrow_mut().advance(scene.turn);
    }
    scene.owner.receive_batch(scene.turn * 100);
}

/// BOUNDED under a transport that takes no frame for either peer. At a batch of four a turn has two control credits and leaves the data round two sends. The control replies of `waits` wait for each peer, a CHALLENGE, a HOLDER or both, at least two over the two peers, and three INVALIDATED wait in peer 1's ring of eight. Each of two turns, in one of which the ownership reply leads and in the other the bootstrap replies, makes three transport calls: one for each control credit, each of one datagram, and one of the data round, which carries the two datagrams the control visits left of the batch. Behind each turn every control reply waits whole where it waited. Once the links take frames again each peer receives each of its control replies once, and peer 1 its three INVALIDATED in order.
fn under_a_transport_that_takes_no_frame(waits: [&[Kind]; 2]) {
    /// The owner's batch in this case.
    const BATCH: u32 = 4;
    // From the configuration: the control classes take half the batch, and the data round what they leave.
    let (credits, left) = (u64::from(BATCH / 2), (BATCH - BATCH / 2) as usize);
    let config = OwnerConfig {
        batch: BATCH,
        ..OWNER
    };
    scene_with(config, &PRINCIPALS, |mut scene| {
        install_view(&mut scene);
        let (_covered, asked) = acknowledged_answers(&mut scene, 3);
        let asked: Vec<u64> = asked.iter().map(|(_, frame)| frame.request).collect();
        // From the frames each peer sends: its CHALLENGE names the epoch behind the last one the owner issued it and echoes its HELLO's sequence, and its HOLDER carries its question's epoch and sequence.
        let replies = [0, 1].map(|peer| {
            let mut replies = Vec::new();
            if waits[peer].contains(&Kind::Challenge) {
                let issued = scene.owner.sessions.view(PeerId(peer as u16)).issued;
                let echo = hello(&mut scene, peer).sequence;
                replies.push((Kind::Challenge, issued + 1, echo));
            }
            if waits[peer].contains(&Kind::Holder) {
                let question = asks(&mut scene, peer, Kind::WhoHolds);
                replies.push((Kind::Holder, question.epoch, question.sequence));
            }
            replies
        });
        receive(&mut scene);
        let waited = slots(&scene);
        assert_eq!(
            (
                [0, 1].map(|peer| waited.of(peer)),
                waited.held() as usize,
                scene.owner.kept_invalidated().len()
            ),
            (replies.clone(), waits[0].len() + waits[1].len(), 0),
            "premise: each peer's control replies wait, and peer 1's ring holds its three INVALIDATED"
        );
        let refused_calls = |scene: &Scene<'_, '_>| refused(scene, 0) + refused(scene, 1);
        for peer in [0, 1] {
            set_refusing(&scene, peer, true);
        }
        for turn in 0..2 {
            let offered = refused_calls(&scene);
            scene.owner.transport.largest_batch = 0;
            scene.turns(1);
            assert_eq!(
                (
                    refused_calls(&scene) - offered,
                    scene.owner.transport.largest_batch
                ),
                (credits + 1, left),
                "turn {turn}: one call for each control credit and one of the data round, which carries what the control visits left of the batch"
            );
            assert_eq!(
                slots(&scene),
                waited,
                "turn {turn}: every control reply waits whole where it waited"
            );
        }
        for peer in [0, 1] {
            set_refusing(&scene, peer, false);
        }
        let mut toward = [Vec::new(), Vec::new()];
        for _ in 0..8 {
            scene.turns(1);
            for peer in [0, 1] {
                toward[peer].extend(left_toward(&mut scene, peer));
            }
        }
        for peer in [0, 1] {
            let control = [Kind::Challenge, Kind::Holder].map(|kind| of_kind(&toward[peer], kind));
            assert_eq!(
                control.concat(),
                replies[peer],
                "peer {peer} receives each of its control replies once"
            );
        }
        assert_eq!(
            (
                invalidated(&toward[0]),
                invalidated(&toward[1]),
                slots(&scene).held()
            ),
            (Vec::new(), asked, 0),
            "peer 1 receives its three INVALIDATED in order, and no control reply waits"
        );
    });
}

/// A CHALLENGE and a HOLDER wait for each peer: whichever class leads a turn spends both credits or leaves the other one.
#[test]
fn a_transport_that_takes_no_frame_is_offered_a_turn_s_budget_and_no_more() {
    let both: &[Kind] = &[Kind::Challenge, Kind::Holder];
    under_a_transport_that_takes_no_frame([both, both]);
}

/// One CHALLENGE and one HOLDER wait, so in the turn the bootstrap replies lead the CHALLENGE leaves a credit and the ownership reply spends it behind the bootstrap round: its refused send is charged to the batch as well, and the data round carries two of the three INVALIDATED.
#[test]
fn an_ownership_reply_refused_behind_the_bootstrap_round_is_charged_to_the_batch() {
    under_a_transport_that_takes_no_frame([&[Kind::Challenge], &[Kind::Holder]]);
}

/// What one batch offered its transport and left behind it.
#[derive(Debug, PartialEq, Eq)]
struct Offered {
    /// Each call of the transport's send inside the batch, logged at its entry, a refused one too.
    calls: Vec<Call>,
    /// The kind of each control reply that waits for each peer behind the batch, its bootstrap reply first.
    waits: [Vec<Kind>; 2],
    /// The sends the batch counted sent and failed.
    counted: (u64, u64),
    /// The peer at which the next bootstrap round starts.
    start: u16,
}

/// One batch at a batch of six, which gives a turn three control credits, over reply rings of eight. A CHALLENGE waits for each peer, P for peer 0 and Q for peer 1, with the bootstrap round's start at P; a HOLDER bound to no tenure waits for peer 1, and four INVALIDATED stand in peer 1's ring, so the data round has frames for whatever the control visits leave of the batch. The ownership reply leads the batch with `leads` and trails the bootstrap round without. With `passes` the transport takes that many calls and from then on refuses each call as recovery due; with `blocked` peer 0's link takes no frame of a send and reports no error. The transport logs each of its send calls at the call's entry.
fn a_batch_offered(leads: bool, passes: Option<usize>, blocked: bool) -> Offered {
    let mut left = None;
    let config = OwnerConfig { batch: 6, ..OWNER };
    scene_with(config, &PRINCIPALS, |mut scene| {
        install_view(&mut scene);
        let (_covered, asked) = acknowledged_answers(&mut scene, 4);
        hello(&mut scene, 0);
        hello(&mut scene, 1);
        asks(&mut scene, 1, Kind::WhoHolds);
        receive(&mut scene);
        let waited = slots(&scene);
        let kinds = |held: &Slots| -> [Vec<Kind>; 2] {
            [0, 1].map(|peer| held.of(peer).iter().map(|reply| reply.0).collect())
        };
        assert_eq!(
            (
                kinds(&waited),
                asked.len(),
                scene.owner.kept_invalidated().len()
            ),
            (
                [vec![Kind::Challenge], vec![Kind::Challenge, Kind::Holder]],
                4,
                0
            ),
            "premise: P waits for peer 0, Q and the HOLDER for peer 1, and peer 1's ring holds its four INVALIDATED"
        );
        scene.owner.reply_cursor = 0;
        // The batch gives the lead to the class that did not hold it.
        scene.owner.ownership_leads = !leads;
        set_refusing(&scene, 0, blocked);
        scene.owner.transport.calls = Some(Vec::new());
        scene.owner.transport.due_behind = passes;
        let before = scene.owner.report;
        scene.owner.send_batch(scene.turn * 100);
        let (after, report) = (slots(&scene), scene.owner.report);
        for peer in [0, 1] {
            let whole = |reply| waited.of(peer).contains(reply);
            assert!(
                after.of(peer).iter().all(whole),
                "peer {peer}: a reply that waits behind the batch waits whole, under its epoch and its sequence"
            );
        }
        left = Some(Offered {
            calls: scene.owner.transport.calls.take().unwrap_or_default(),
            waits: kinds(&after),
            counted: (report.sent - before.sent, report.failed - before.failed),
            start: scene.owner.reply_cursor,
        });
    });
    left.expect("the scene ran")
}

/// A control reply that the transport refuses as recovery due ends the batch there: the transport takes nothing until its recovery ran, so the batch offers it nothing more. Each row holds the batch's whole log of transport calls.
///
/// In the first row the HOLDER leads and its post is the one the transport takes; P is then refused as recovery due. The log ends at P: Q is not offered and the data round makes no call, though two control credits and five sends of the batch stood behind the HOLDER. P and Q wait whole in their slots, one send counts sent and none failed, and the round's start is left at P, so P stays eligible where the next round begins. In the second row the HOLDER leads and is itself refused: it waits in its queue again, and neither CHALLENGE nor a data frame is offered. In the third the bootstrap round leads and both CHALLENGEs leave; the HOLDER trails, is refused, and the data round makes no call with four sends of the batch left.
///
/// The rows reject an owner that reads the refusal as a send of which the transport took no frame and reported no error, charges the visit and goes on: behind the refused reply its log holds the offer of each control reply a credit is left for and the data round's call.
#[test]
fn a_control_reply_refused_as_recovery_due_ends_the_batch_with_nothing_offered_behind_it() {
    let (challenge, holder) = (Some(Kind::Challenge), Some(Kind::Holder));
    let rows = [(true, 1), (true, 0), (false, 2)]
        .map(|(leads, passes)| a_batch_offered(leads, Some(passes), false));
    let expected = [
        Offered {
            calls: vec![
                (1, holder, 1, Answered::Took(1)),
                (0, challenge, 1, Answered::Due),
            ],
            waits: [vec![Kind::Challenge], vec![Kind::Challenge]],
            counted: (1, 0),
            start: 0,
        },
        Offered {
            calls: vec![(1, holder, 1, Answered::Due)],
            waits: [vec![Kind::Challenge], vec![Kind::Challenge, Kind::Holder]],
            counted: (0, 0),
            start: 0,
        },
        Offered {
            calls: vec![
                (0, challenge, 1, Answered::Took(1)),
                (1, challenge, 1, Answered::Took(1)),
                (1, holder, 1, Answered::Due),
            ],
            waits: [Vec::new(), vec![Kind::Holder]],
            counted: (2, 0),
            start: 1,
        },
    ];
    assert_eq!(
        rows, expected,
        "the HOLDER leads and is taken and P is refused as recovery due; the HOLDER leads and is refused; the HOLDER trails the bootstrap round and is refused"
    );
}

/// The control of the case above: P's link takes no frame of P's send and reports no error, in the place of the refusal as recovery due. P waits whole in its slot and its visit is charged as a sent reply's, and the batch goes on: Q is offered and leaves, and the data round carries three INVALIDATED, the batch of six less the three control visits, P's among them. It rejects an owner that ends the batch at every send the transport did not take, and one that leaves P's visit uncharged, whose data round carries four.
#[test]
fn a_control_reply_whose_send_takes_no_frame_is_charged_and_the_batch_goes_on() {
    let (challenge, holder) = (Some(Kind::Challenge), Some(Kind::Holder));
    assert_eq!(
        a_batch_offered(true, None, true),
        Offered {
            calls: vec![
                (1, holder, 1, Answered::Took(1)),
                (0, challenge, 1, Answered::Took(0)),
                (1, challenge, 1, Answered::Took(1)),
                (1, Some(Kind::Invalidated), 3, Answered::Took(3)),
            ],
            waits: [vec![Kind::Challenge], Vec::new()],
            counted: (5, 0),
            start: 1,
        },
        "the HOLDER leads and is taken, and P's link takes no frame of P's send"
    );
}

/// The serving window expires between a send that took no frame and its retry. The turn of the refused send leaves the CHALLENGE to peer 0 in its slot and sends peer 1's first INVALIDATED. The window then closes and peer 0's link takes frames again, so the window alone stands before the retry: the next turn sends nothing toward either peer, the CHALLENGE waits whole in its slot, and the answers of peer 1 stay where they were, one in its ring and one with the owner.
#[test]
fn a_window_that_expires_behind_a_refused_send_refuses_the_retry_and_sends_no_data() {
    use crate::failover::serving::{Denial, Event, Operation};
    scene_with(ONE_REPLY_RING, &PRINCIPALS, |mut scene| {
        let (_covered, asked) = keep_answers(&mut scene, 3);
        set_refusing(&scene, 0, true);
        let issued = scene.owner.sessions.view(PeerId(0)).issued;
        let challenge = (Kind::Challenge, issued + 1, hello(&mut scene, 0).sequence);
        let offered = refused(&scene, 0);
        scene.turns(1);
        let waited = slots(&scene);
        assert_eq!(
            (waited.of(0), waited.held(), refused(&scene, 0) - offered),
            (vec![challenge], 1, 1),
            "premise: the CHALLENGE waits behind one send of which its link took no frame"
        );
        assert_eq!(
            (
                invalidated(&left_toward(&mut scene, 1)),
                scene.owner.kept_invalidated().len()
            ),
            (vec![asked[0].1.request], 1),
            "the turn of the refused send sends peer 1's first INVALIDATED, and a kept answer takes its place in the ring"
        );
        let token = scene.owner.volume.serving_token().expect("a token");
        let reply = Operation::Reply {
            lineage: token.lineage,
        };
        let closed = |scene: &Scene<'_, '_>| scene.owner.volume.admit_authority(reply, Some(token));
        let _ = scene.owner.volume.authority_event(Event::Expire { now: 0 });
        assert_eq!(
            closed(&scene),
            Err(Denial::WindowExpired),
            "premise: the window is closed ahead of the retry"
        );
        // The link takes frames again, so the window alone stands before the retry.
        set_refusing(&scene, 0, false);
        let sent = scene.owner.report.sent;
        scene.turns(1);
        assert_eq!(
            closed(&scene),
            Err(Denial::WindowExpired),
            "premise: the window stays closed through the turn"
        );
        assert_eq!(
            (
                slots(&scene),
                left_toward(&mut scene, 0),
                left_toward(&mut scene, 1),
                scene.owner.report.sent - sent,
                scene.owner.kept_invalidated().len()
            ),
            (waited, Vec::new(), Vec::new(), 0, 1),
            "the retry is refused: the CHALLENGE waits whole, no frame leaves toward either peer, and peer 1's answers stay in its ring and with the owner"
        );
    });
}

/// A reply's own admission is denied behind a precheck that passed, in a round whose first reply took no frame. A CHALLENGE waits for each peer, peer 0's on a link that takes no frame, and the round visits peer 0's first. While the window stands the round goes on behind the refused send: peer 1's CHALLENGE leaves, the data round sends peer 1's first INVALIDATED, and a kept answer takes its place in the ring. Where the window ends behind the first reply's admission, the admission of peer 1's CHALLENGE is denied and the batch ends there: both CHALLENGEs wait whole, no frame leaves toward peer 1, and its answers stay where they were, one in its ring and two with the owner.
#[test]
fn a_reply_s_denied_admission_behind_a_refused_send_ends_the_batch_with_no_data_sent() {
    for stands in [true, false] {
        scene_with(ONE_REPLY_RING, &PRINCIPALS, |mut scene| {
            let (_covered, asked) = keep_answers(&mut scene, 3);
            // From each peer's HELLO: its CHALLENGE names the epoch behind the last one the owner issued it and echoes the HELLO's sequence.
            let challenges = [0, 1].map(|peer| {
                let issued = scene.owner.sessions.view(PeerId(peer as u16)).issued;
                (
                    Kind::Challenge,
                    issued + 1,
                    hello(&mut scene, peer).sequence,
                )
            });
            receive(&mut scene);
            let waited = slots(&scene);
            assert_eq!(
                ([0, 1].map(|peer| waited.of(peer)), waited.held()),
                (challenges.map(|challenge| vec![challenge]), 2),
                "stands {stands}, premise: a CHALLENGE waits for each peer"
            );
            scene.owner.reply_cursor = 0;
            set_refusing(&scene, 0, true);
            // Each admission of a reply takes one reading of the serving clock, and the round's precheck takes none: the first reading admits peer 0's CHALLENGE, and the second is the admission of peer 1's.
            scene.owner.set_serving_clock(Box::new(Expiring {
                readings: Rc::new(Cell::new(0)),
                within: if stands { usize::MAX } else { 1 },
            }));
            let (offered, sent) = (refused(&scene, 0), scene.owner.report.sent);
            scene.owner.send_batch(scene.turn * 100);
            scene.owner.offer_kept();
            let toward = left_toward(&mut scene, 1);
            let left = (
                of_kind(&toward, Kind::Challenge),
                invalidated(&toward),
                scene.owner.report.sent - sent,
                scene.owner.kept_invalidated().len(),
            );
            assert_eq!(
                refused(&scene, 0) - offered,
                1,
                "stands {stands}: the round offers peer 0's CHALLENGE once, behind the precheck and its own admission"
            );
            if stands {
                let behind = Slots {
                    replies: [waited.replies[0], None],
                    waiting: 1,
                    ..waited
                };
                assert_eq!(
                    (slots(&scene), left),
                    (
                        behind,
                        (vec![challenges[1]], vec![asked[0].1.request], 2, 1)
                    ),
                    "the window stands: behind the refused send peer 1's CHALLENGE and its first INVALIDATED leave, and peer 0's CHALLENGE waits whole"
                );
            } else {
                assert_eq!(
                    (slots(&scene), left),
                    (waited, (Vec::new(), Vec::new(), 0, 2)),
                    "the window ends: both CHALLENGEs wait whole, no frame leaves, and peer 1's answers stay in its ring and with the owner"
                );
            }
        });
    }
}

/// A serving clock that reads 0 through its reading number `within` and fails from the next reading on, as a clock does that detected a suspend. An admission on a failed reading is refused as one past the window's end is.
struct Failing {
    readings: Rc<Cell<usize>>,
    within: Rc<Cell<usize>>,
}

impl crate::storage::ServingClock for Failing {
    fn now_us(&self) -> Option<u64> {
        let reading = self.readings.get() + 1;
        self.readings.set(reading);
        (reading <= self.within.get()).then_some(0)
    }
}

/// Installs a [`Failing`] clock whose every reading stands, and returns its count of readings and the number of the last reading that stands.
fn failing_clock(scene: &mut Scene<'_, '_>) -> (Rc<Cell<usize>>, Rc<Cell<usize>>) {
    let (readings, within) = (Rc::new(Cell::new(0)), Rc::new(Cell::new(usize::MAX)));
    scene.owner.set_serving_clock(Box::new(Failing {
        readings: Rc::clone(&readings),
        within: Rc::clone(&within),
    }));
    (readings, within)
}

/// Closes the serving window, then has a machine of the same session serve in the old one's place, under a token equal in every field and a window that stands. It is the cases' stand-in for a renewal, which a volume on the Report basis takes from its own judged Report alone.
fn renew(scene: &mut Scene<'_, '_>) {
    use crate::failover::serving::{Denial, Event, Operation};
    let token = scene.owner.volume.serving_token().expect("a token");
    let reply = Operation::Reply {
        lineage: token.lineage,
    };
    let _ = scene.owner.volume.authority_event(Event::Expire { now: 0 });
    assert_eq!(
        scene.owner.volume.admit_authority(reply, Some(token)),
        Err(Denial::WindowExpired),
        "premise: the window stands closed"
    );
    // An activated epoch is `2E + 2` for the attempt count `E` its session was bumped from.
    let attempts = token.epoch.get() / 2 - 1;
    let session = crate::storage::session_on(token.shard, token.generation.get(), attempts);
    scene.owner.volume.serve_tenure(session);
    assert_eq!(
        (
            scene.owner.volume.serving_token(),
            scene.owner.volume.admit_authority(reply, Some(token))
        ),
        (Some(token), Ok(token)),
        "premise: the window stands again under the same token"
    );
}

/// The data round's final clock reading denies the transport call. X (INVALIDATED) stays in peer 1's one-slot ring, and Y stays with the owner. When `blocked` is true, the entire refused CHALLENGE stays pending. After renewal under the same token, consecutive batches send X then Y before any client frame.
fn a_window_ends_inside_the_data_round(blocked: bool) {
    scene_with(ONE_REPLY_RING, &PRINCIPALS, |mut scene| {
        let row = format!("a blocked CHALLENGE {blocked}");
        let (_covered, asked) = keep_answers(&mut scene, 2);
        let asked: Vec<u64> = asked.iter().map(|(_, frame)| frame.request).collect();
        if blocked {
            hello(&mut scene, 0);
            receive(&mut scene);
            set_refusing(&scene, 0, true);
        }
        let waited = slots(&scene);
        assert_eq!(
            waited.held(),
            u32::from(blocked),
            "{row}, premise: the control replies that wait"
        );
        let (readings, within) = failing_clock(&mut scene);
        // When `blocked` is true, CHALLENGE admission uses one successful clock reading. In both cases, the clock fails on the data round's pre-transport recheck.
        let stand = usize::from(blocked);
        let before = readings.get();
        within.set(before + stand);
        let now = scene.turn * 100;
        let (offered, sent) = (refused(&scene, 0), scene.owner.report.sent);
        scene.owner.send_batch(now);
        scene.owner.offer_kept();
        assert_eq!(
            (readings.get() - before, refused(&scene, 0) - offered),
            (stand + 1, u64::from(blocked)),
            "{row}, premise: the batch's last reading is the denied one, behind the CHALLENGE's one refused send"
        );
        assert_eq!(
            (
                left_toward(&mut scene, 1),
                scene.owner.report.sent - sent,
                scene.owner.kept_invalidated().len(),
                slots(&scene)
            ),
            (Vec::new(), 0, 1, waited),
            "{row}: the denied round sends nothing and settles nothing: X stays in the ring and Y with the owner"
        );
        within.set(usize::MAX);
        renew(&mut scene);
        let mut toward = Vec::new();
        for _ in 0..2 {
            scene.owner.send_batch(now);
            scene.owner.offer_kept();
            toward.extend(left_toward(&mut scene, 1));
        }
        assert_eq!(
            (
                invalidated(&toward),
                scene.owner.kept_invalidated().len(),
                slots(&scene)
            ),
            (asked, 0, waited),
            "{row}: behind the renewal X leaves and then Y, and the CHALLENGE waits whole"
        );
    });
}

#[test]
fn a_window_that_ends_at_the_data_round_s_recheck_settles_no_unsent_frame() {
    a_window_ends_inside_the_data_round(false);
}

#[test]
fn a_window_that_ends_at_the_recheck_behind_a_refused_challenge_settles_no_unsent_frame() {
    a_window_ends_inside_the_data_round(true);
}

/// After renewal, the owner holds an INVALIDATE received during the closed serving window until the store acknowledges the entry's page write, then sends the matching INVALIDATED.
#[test]
fn an_invalidate_taken_outside_the_window_is_acknowledged_behind_its_page_write() {
    use crate::failover::serving::{Denial, Event, Operation};
    use crate::net::owner_drain_tests::wire_invalidate;
    use crate::net::put_tests::{fenced_coverage, versions};
    scene_with(OWNER, &PRINCIPALS, |mut scene| {
        let store = crate::storage::store_tests::seeded_under(scene.owner.tenure());
        let (fencing, mut client) = fenced_coverage(&store, scene.owner.tenure());
        scene.owner.install_coverage(fencing).unwrap();
        let token = scene.owner.volume.serving_token().expect("a token");
        let lineage = token.lineage;
        let admitted = |scene: &mut Scene<'_, '_>| {
            let reply = Operation::Reply { lineage };
            scene.owner.volume.admit_authority(reply, Some(token))
        };
        let _ = scene.owner.volume.authority_event(Event::Expire { now: 0 });
        assert_eq!(admitted(&mut scene), Err(Denial::WindowExpired), "premise");
        let asked = wire_invalidate(&mut scene, 1, 9);
        let held = scene.owner.held_invalidations();
        assert_eq!(held, 1, "premise: the entry is held");
        assert_eq!(admitted(&mut scene), Err(Denial::WindowExpired), "premise");
        let closed = invalidated(&left_toward(&mut scene, 1));
        assert_eq!(closed, Vec::<u64>::new(), "while the window is closed");
        renew(&mut scene);
        scene.turns(4);
        let renewed = invalidated(&left_toward(&mut scene, 1));
        assert_eq!(renewed, Vec::<u64>::new(), "ahead of the page write");
        let mut acknowledged = Vec::new();
        let covered = scene.owner.cover_pending(&mut client, &mut acknowledged, 0);
        assert_eq!(covered, Ok(()), "premise: the page write");
        assert_eq!(acknowledged, [(asked.key, versions(3, 5))], "premise");
        scene.turns(4);
        let written = invalidated(&left_toward(&mut scene, 1));
        assert_eq!(written, [asked.request], "behind the page write");
    });
}

/// A CHALLENGE for each peer, taken by the receive step alone, with the round's start at peer 0, whose link takes no frame. Returns what each CHALLENGE names, from its peer's HELLO, and the slots as they wait.
fn two_challenges_behind_a_refusing_link(
    scene: &mut Scene<'_, '_>,
) -> ([(Kind, u64, u64); 2], Slots) {
    let challenges = [0, 1].map(|peer| {
        let issued = scene.owner.sessions.view(PeerId(peer as u16)).issued;
        (Kind::Challenge, issued + 1, hello(scene, peer).sequence)
    });
    receive(scene);
    let waited = slots(scene);
    assert_eq!(
        ([0, 1].map(|peer| waited.of(peer)), waited.held()),
        (challenges.map(|challenge| vec![challenge]), 2),
        "premise: a CHALLENGE waits for each peer"
    );
    scene.owner.reply_cursor = 0;
    set_refusing(scene, 0, true);
    (challenges, waited)
}

/// The slots of [`two_challenges_behind_a_refusing_link`] once peer 1's CHALLENGE left: peer 0's waits whole.
fn first_alone(waited: Slots) -> Slots {
    Slots {
        replies: [waited.replies[0], None],
        waiting: 1,
        ..waited
    }
}

/// The round resumes at the reply whose own admission was denied. The window holds one admission: peer 0's CHALLENGE takes it and its link refuses the send, and peer 1's CHALLENGE is denied. The window closes, is renewed under the same token and again holds one admission. It goes to peer 1, whose CHALLENGE leaves, and peer 0's is not offered ahead of it.
#[test]
fn a_round_resumes_at_the_reply_whose_admission_was_denied() {
    scene_with(OWNER, &PRINCIPALS, |mut scene| {
        let (challenges, waited) = two_challenges_behind_a_refusing_link(&mut scene);
        let (readings, within) = failing_clock(&mut scene);
        let now = scene.turn * 100;
        within.set(readings.get() + 1);
        let offered = refused(&scene, 0);
        scene.owner.send_batch(now);
        assert_eq!(
            (
                refused(&scene, 0) - offered,
                left_toward(&mut scene, 1),
                slots(&scene)
            ),
            (1, Vec::new(), waited),
            "premise: the window's one admission goes to peer 0's CHALLENGE, which its link refuses, and peer 1's is denied"
        );
        within.set(usize::MAX);
        renew(&mut scene);
        within.set(readings.get() + 1);
        let offered = refused(&scene, 0);
        scene.owner.send_batch(now);
        let toward = left_toward(&mut scene, 1);
        assert_eq!(
            (
                of_kind(&toward, Kind::Challenge),
                toward.len(),
                refused(&scene, 0) - offered,
                slots(&scene)
            ),
            (vec![challenges[1]], 1, 0, first_alone(waited)),
            "behind the renewal the window's one admission goes to peer 1, whose CHALLENGE leaves"
        );
    });
}

/// Two turns in an open window at a batch of two, which gives a turn one control credit. The first turn's credit goes to peer 0's CHALLENGE, whose link refuses the send, and nothing leaves. The round's start advances by one peer, so the second turn's credit goes to peer 1, whose CHALLENGE leaves, and peer 0's is not offered in that turn.
#[test]
fn a_refused_reply_at_the_round_s_start_yields_the_next_turn_to_the_next_peer() {
    let config = OwnerConfig { batch: 2, ..OWNER };
    scene_with(config, &PRINCIPALS, |mut scene| {
        let (challenges, waited) = two_challenges_behind_a_refusing_link(&mut scene);
        let offered = refused(&scene, 0);
        scene.turns(1);
        assert_eq!(
            (
                refused(&scene, 0) - offered,
                left_toward(&mut scene, 1),
                slots(&scene)
            ),
            (1, Vec::new(), waited),
            "the first turn's one credit goes to peer 0's refused send"
        );
        scene.turns(1);
        let toward = left_toward(&mut scene, 1);
        assert_eq!(
            (
                of_kind(&toward, Kind::Challenge),
                toward.len(),
                refused(&scene, 0) - offered,
                slots(&scene)
            ),
            (vec![challenges[1]], 1, 1, first_alone(waited)),
            "the second turn's one credit goes to peer 1, whose CHALLENGE leaves"
        );
    });
}

/// What a batch left whose ownership reply met a failed clock: the clock's readings inside the batch, the sends peer 0's link refused, the kinds of the frames sent toward peer 1, the answers the owner keeps, whether peer 0's CHALLENGE waits whole, whether peer 1's ownership reply waits whole, and the peer at which the next bootstrap round starts.
#[derive(Debug, PartialEq, Eq)]
struct BehindOwnership {
    readings: usize,
    refused: u64,
    toward: Vec<Kind>,
    kept: usize,
    challenge: bool,
    answer: bool,
    start: u16,
}

/// At a batch of four, whose turn has two control credits, peer 0's CHALLENGE waits behind a link that takes no frame, and peer 1, whose link is open, holds the INVALIDATED X in its ring of one, Y with the owner, and the answer to its `question`: a WRONG OWNER bound to the serving tenure for a PROBE, a HOLDER bound to no tenure for WHO HOLDS. One batch runs, led by the ownership reply with `leads` and by the CHALLENGE without, under a clock whose first `stand` readings of the batch stand and that fails from the next.
fn behind_an_ownership_reply(question: Kind, leads: bool, stand: usize) -> BehindOwnership {
    behind_an_ownership_reply_at(question, leads, stand, false)
}

/// [`behind_an_ownership_reply`], with `closed` behind a serving window that the owner's deadline sample already reads as ended, so the bootstrap round is refused at its precheck.
fn behind_an_ownership_reply_at(
    question: Kind,
    leads: bool,
    stand: usize,
    closed: bool,
) -> BehindOwnership {
    let mut left = None;
    let config = OwnerConfig {
        batch: 4,
        ..ONE_REPLY_RING
    };
    scene_with(config, &PRINCIPALS, |mut scene| {
        install_view(&mut scene);
        let _covered = keep_answers(&mut scene, 2);
        let asked = asks(&mut scene, 1, question);
        hello(&mut scene, 0);
        receive(&mut scene);
        set_refusing(&scene, 0, true);
        let waited = slots(&scene);
        let answer = waited.ownership[1].map(|(header, bound)| (header.sequence, bound.is_some()));
        assert_eq!(
            (
                waited.replies[0].map(|reply| reply.kind),
                answer,
                waited.held()
            ),
            (
                Some(Kind::Challenge),
                Some((asked.sequence, question == Kind::Probe)),
                2
            ),
            "premise: the CHALLENGE waits for peer 0 and the answer for peer 1, bound for a PROBE alone"
        );
        scene.owner.reply_cursor = 0;
        // The batch gives the lead to the class that did not hold it.
        scene.owner.ownership_leads = !leads;
        if closed {
            use crate::failover::serving::Event;
            let _ = scene.owner.volume.authority_event(Event::Expire { now: 0 });
        }
        let (readings, within) = failing_clock(&mut scene);
        let before = readings.get();
        within.set(before + stand);
        let offered = refused(&scene, 0);
        scene.owner.send_batch(scene.turn * 100);
        scene.owner.offer_kept();
        let after = slots(&scene);
        let toward = left_toward(&mut scene, 1);
        left = Some(BehindOwnership {
            readings: readings.get() - before,
            refused: refused(&scene, 0) - offered,
            toward: toward.iter().map(|(header, _)| header.kind).collect(),
            kept: scene.owner.kept_invalidated().len(),
            challenge: (after.replies, after.waiting) == (waited.replies, waited.waiting),
            answer: (after.ownership, after.queued) == (waited.ownership, waited.queued),
            start: scene.owner.reply_cursor,
        });
    });
    left.expect("the scene ran")
}

/// A bound ownership reply's denied admission behind a CHALLENGE whose send took no frame ends the batch. The CHALLENGE's own admission takes one reading, and a bound reply takes four: its admission, the two of its claim, and its admission again behind the claim. The clock fails at the first or at the last of the reply's four. The batch's last reading is the denied one, so the data round's grant is never read, and X stays in its ring, Y with the owner and the CHALLENGE in its slot. The denied reply leaves its queue, and the bootstrap round, which ran whole, starts the next batch one peer on.
#[test]
fn a_bound_ownership_reply_s_denied_admission_behind_a_refused_challenge_ends_the_batch() {
    for stand in [0, 3] {
        assert_eq!(
            behind_an_ownership_reply(Kind::Probe, false, 1 + stand),
            BehindOwnership {
                readings: 1 + stand + 1,
                refused: 1,
                toward: Vec::new(),
                kept: 1,
                challenge: true,
                answer: false,
                start: 1,
            },
            "the clock fails behind {stand} readings of the WRONG OWNER"
        );
    }
}

/// A bound ownership reply's denied admission ends the batch it leads: no bootstrap reply is offered behind it and the data round's grant is never read.
#[test]
fn a_bound_ownership_reply_s_denied_admission_ends_the_batch_it_leads() {
    for stand in [0, 3] {
        assert_eq!(
            behind_an_ownership_reply(Kind::Probe, true, stand),
            BehindOwnership {
                readings: stand + 1,
                refused: 0,
                toward: Vec::new(),
                kept: 1,
                challenge: true,
                answer: false,
                start: 0,
            },
            "the clock fails behind {stand} readings of the WRONG OWNER"
        );
    }
}

/// A CHALLENGE whose own admission is denied ends the batch it leads: no ownership reply is visited behind it. The clock fails at the batch's first reading, the CHALLENGE's, which is the batch's only one. The WRONG OWNER bound to the tenure waits whole in its queue, the CHALLENGE in its slot, and the next bootstrap round starts at the denied CHALLENGE.
#[test]
fn a_bootstrap_reply_s_denied_admission_ends_the_batch_ahead_of_the_ownership_reply() {
    assert_eq!(
        behind_an_ownership_reply(Kind::Probe, false, 0),
        BehindOwnership {
            readings: 1,
            refused: 0,
            toward: Vec::new(),
            kept: 1,
            challenge: true,
            answer: true,
            start: 0,
        }
    );
}

/// The control of the cases above: a HOLDER bound to no tenure takes no admission of its own, so it leaves under a clock that fails at its first reading, in either order. Its claim takes two readings. Behind it the batch goes on to its next admission, which is denied and ends it: the data round's recheck ahead of its transport call where the CHALLENGE led, and the CHALLENGE's own where the HOLDER led, ahead of any send toward peer 0.
#[test]
fn an_unbound_ownership_reply_leaves_under_a_failed_clock() {
    for (leads, stand, readings, refused) in [(false, 1, 1 + 2 + 1, 1), (true, 0, 2 + 1, 0)] {
        assert_eq!(
            behind_an_ownership_reply(Kind::WhoHolds, leads, stand),
            BehindOwnership {
                readings,
                refused,
                toward: vec![Kind::Holder],
                kept: 1,
                challenge: true,
                answer: false,
                start: u16::from(!leads),
            },
            "the HOLDER leads: {leads}"
        );
    }
}

/// The control of the denied CHALLENGE's case: a bootstrap round that the window refuses at its precheck, ahead of any visit, still lets the turn's ownership reply be visited, so a HOLDER bound to no tenure answers where the owner does not serve. The window has ended at the owner's deadline sample and the clock stands. The batch takes three readings, the one by which it asks whether the owner serves and the two of the HOLDER's claim; the HOLDER leaves, the CHALLENGE is not visited, and the bootstrap round's start stands.
#[test]
fn an_unbound_ownership_reply_leaves_behind_a_bootstrap_round_refused_at_its_precheck() {
    assert_eq!(
        behind_an_ownership_reply_at(Kind::WhoHolds, false, 8, true),
        BehindOwnership {
            readings: 1 + 2,
            refused: 0,
            toward: vec![Kind::Holder],
            kept: 1,
            challenge: true,
            answer: false,
            start: 0,
        }
    );
}

/// What the batch that ended peer 1's active session at a spent send sequence left for the peer, and what the owner sent it once its link took frames again.
#[derive(Debug, PartialEq, Eq)]
struct BehindASpentSequence {
    /// Whether the peer's session is active and whether it has a handshake pending, behind the batch.
    sessions: (bool, bool),
    /// The control replies that wait for the peer behind the batch.
    waits: Vec<(Kind, u64, u64)>,
    /// The ownership replies the owner counts queued behind the batch, and the bits its queue's map holds set.
    queued: [u32; 2],
    /// The INVALIDATED answers the owner keeps behind the batch.
    kept: usize,
    /// Every frame the owner sent the peer in the two turns behind its link's recovery.
    recovered: Vec<(Kind, u64, u64)>,
}

/// At reply rings of one and a batch of `batch`, peer 1 holds the INVALIDATED X in its ring and Y with the owner, and its active session has spent its last send sequence. With `ready` a READY of that session waits for it. Otherwise its client opens anew, and the CHALLENGE to its HELLO waits. With `question` the answer to its WHO HOLDS or its PROBE waits as well. The peer's link takes no frame through one batch the bootstrap reply leads, in which a frame of the session finds no sequence, and takes frames again from the two turns behind it. Returns what was left, with what the CHALLENGE names and the question's header.
fn behind_a_spent_send_sequence(
    batch: u32,
    ready: bool,
    question: Option<Kind>,
) -> (
    BehindASpentSequence,
    Option<(Kind, u64, u64)>,
    Option<Header>,
) {
    let mut left = None;
    let config = OwnerConfig {
        batch,
        ..ONE_REPLY_RING
    };
    scene_with(config, &PRINCIPALS, |mut scene| {
        let peer = PeerId(1);
        install_view(&mut scene);
        let _covered = keep_answers(&mut scene, 2);
        let asked = question.map(|kind| asks(&mut scene, 1, kind));
        let opened = if ready {
            let active = scene.owner.sessions.active(peer).expect("a session");
            let (owner_nonce, client_nonce) = scene.owner.sessions.nonces(peer).expect("nonces");
            scene.owner.replies[1] = Some(Bootstrap {
                tenure: Some(crate::net::owner_view::tenure_of(token(&scene))),
                peer,
                kind: Kind::Ready,
                owner_nonce,
                client_nonce,
                epoch: active.epoch,
                caps: active.caps,
                sequence: 1,
            });
            scene.owner.waiting += 1;
            None
        } else {
            // From the frame the peer sends: a CHALLENGE names the epoch behind the last one the owner issued its peer and echoes the HELLO's sequence.
            let issued = scene.owner.sessions.view(peer).issued;
            Some((Kind::Challenge, issued + 1, hello(&mut scene, 1).sequence))
        };
        // At a batch of two a receive step takes one datagram a link, so two steps take the question and the HELLO.
        for _ in 0..2 {
            receive(&mut scene);
        }
        let waited = slots(&scene);
        assert_eq!(
            (
                waited.replies[1].map(|reply| reply.kind),
                waited.ownership[1].map(|(header, bound)| (header.kind, bound.is_some())),
                scene.owner.kept_invalidated().len()
            ),
            (
                Some(if ready { Kind::Ready } else { Kind::Challenge }),
                question.map(|kind| match kind {
                    Kind::Probe => (Kind::WrongOwner, true),
                    _ => (Kind::Holder, false),
                }),
                1
            ),
            "premise: the bootstrap reply and the question's answer wait for peer 1, and the owner keeps Y"
        );
        scene.owner.exhaust_sends(peer);
        set_refusing(&scene, 1, true);
        // The batch gives the lead to the class that did not hold it.
        scene.owner.ownership_leads = true;
        scene.owner.send_batch(scene.turn * 100);
        scene.owner.offer_kept();
        let sessions = (
            scene.owner.sessions.active(peer).is_some(),
            scene.owner.sessions.pending(peer).is_some(),
        );
        let waits = slots(&scene).of(1);
        let bits = scene.owner.ownership_queued.iter();
        let queued = [
            scene.owner.ownership_waiting,
            bits.map(|word| word.count_ones()).sum(),
        ];
        let kept = scene.owner.kept_invalidated().len();
        assert_eq!(
            left_toward(&mut scene, 1),
            Vec::new(),
            "premise: the link took no frame"
        );
        set_refusing(&scene, 1, false);
        scene.turns(2);
        let recovered = left_toward(&mut scene, 1)
            .iter()
            .map(|(header, _)| (header.kind, header.epoch, header.sequence))
            .collect();
        left = Some((
            BehindASpentSequence {
                sessions,
                waits,
                queued,
                kept,
                recovered,
            },
            opened,
            asked,
        ));
    });
    left.expect("the scene ran")
}

/// The end of a session at a spent send sequence leaves the peer's pending handshake, so the CHALLENGE that names it outlives the retirement. The data round finds no sequence for X behind the CHALLENGE's refused send: the session ends, X and Y leave with it, and the CHALLENGE waits. It leaves with the HELLO's echo once the link takes frames, alone.
#[test]
fn a_challenge_of_the_pending_handshake_outlives_a_session_the_data_round_found_spent() {
    let (left, challenge, _) = behind_a_spent_send_sequence(8, false, None);
    let challenge = challenge.expect("a CHALLENGE");
    assert_eq!(
        left,
        BehindASpentSequence {
            sessions: (false, true),
            waits: vec![challenge],
            queued: [0, 0],
            kept: 0,
            recovered: vec![challenge],
        }
    );
}

/// A HOLDER bound to no tenure answers under no session, so it outlives the retirement beside the CHALLENGE. The ownership reply leads the first turn behind the recovery.
#[test]
fn an_unbound_ownership_reply_outlives_a_session_the_data_round_found_spent() {
    let (left, challenge, asked) = behind_a_spent_send_sequence(8, false, Some(Kind::WhoHolds));
    let challenge = challenge.expect("a CHALLENGE");
    let asked = asked.expect("a question");
    let holder = (Kind::Holder, asked.epoch, asked.sequence);
    assert_eq!(
        left,
        BehindASpentSequence {
            sessions: (false, true),
            waits: vec![challenge, holder],
            queued: [1, 1],
            kept: 0,
            recovered: vec![holder, challenge],
        }
    );
}

/// A WRONG OWNER bound to the tenure finds the session's sequence spent at its own send, behind the CHALLENGE's refused one. It leaves with the session and the CHALLENGE waits.
#[test]
fn a_challenge_of_the_pending_handshake_outlives_a_session_an_ownership_reply_found_spent() {
    let (left, challenge, _) = behind_a_spent_send_sequence(8, false, Some(Kind::Probe));
    let challenge = challenge.expect("a CHALLENGE");
    assert_eq!(
        left,
        BehindASpentSequence {
            sessions: (false, true),
            waits: vec![challenge],
            queued: [0, 0],
            kept: 0,
            recovered: vec![challenge],
        }
    );
}

/// A WRONG OWNER bound to the tenure still waits in its queue where the data round finds the session's sequence spent: at a batch of two the CHALLENGE's refused send spends the turn's one control credit, so no ownership reply is visited ahead of the data round. The bound reply leaves with the session: its slot is empty, the owner counts none queued and the queue's map holds no bit, and the CHALLENGE waits and leaves alone behind the recovery.
#[test]
fn a_bound_ownership_reply_leaves_with_a_session_the_data_round_found_spent() {
    let (left, challenge, _) = behind_a_spent_send_sequence(2, false, Some(Kind::Probe));
    let challenge = challenge.expect("a CHALLENGE");
    assert_eq!(
        left,
        BehindASpentSequence {
            sessions: (false, true),
            waits: vec![challenge],
            queued: [0, 0],
            kept: 0,
            recovered: vec![challenge],
        }
    );
}

/// The control of the cases above: a READY of the ended session leaves with it, whichever send found the sequence spent, and nothing is sent the peer behind the recovery.
#[test]
fn a_ready_of_a_session_that_ended_at_a_spent_sequence_leaves_with_it() {
    for question in [None, Some(Kind::Probe)] {
        let (left, _, _) = behind_a_spent_send_sequence(8, true, question);
        assert_eq!(
            left,
            BehindASpentSequence {
                sessions: (false, false),
                waits: Vec::new(),
                queued: [0, 0],
                kept: 0,
                recovered: Vec::new(),
            },
            "the question {question:?}"
        );
    }
}

/// Client `peer` reopens and sends HELLO to the owner. `challenge_to` returns `(CHALLENGE, epoch, echo)`, where `epoch` is one more than the last epoch the owner issued to `peer` and `echo` is the HELLO sequence.
fn challenge_to(scene: &mut Scene<'_, '_>, peer: usize) -> (Kind, u64, u64) {
    let issued = scene.owner.sessions.view(PeerId(peer as u16)).issued;
    (Kind::Challenge, issued + 1, hello(scene, peer).sequence)
}

/// `calls_of_a_batch` runs one send batch at the scene's time and returns the transport's log of the batch's send calls.
fn calls_of_a_batch(scene: &mut Scene<'_, '_>) -> Vec<Call> {
    scene.owner.transport.calls = Some(Vec::new());
    scene.owner.send_batch(scene.turn * 100);
    scene.owner.transport.calls.take().unwrap_or_default()
}

/// When the transport refuses peer 1's CHALLENGE as recovery due, the next bootstrap round retries that reply in full before offering peer 0's new CHALLENGE.
#[test]
fn a_bootstrap_reply_refused_as_recovery_due_starts_the_next_bootstrap_round() {
    let challenge = Some(Kind::Challenge);
    let config = OwnerConfig { batch: 4, ..OWNER };
    scene_with(config, &PRINCIPALS, |mut scene| {
        let _p = challenge_to(&mut scene, 0);
        let q = challenge_to(&mut scene, 1);
        receive(&mut scene);
        scene.owner.reply_cursor = 0;
        scene.owner.transport.due_behind = Some(1);
        assert_eq!(
            calls_of_a_batch(&mut scene),
            [
                (0, challenge, 1, Answered::Took(1)),
                (1, challenge, 1, Answered::Due)
            ],
            "premise: the first batch sends P, and Q is refused as recovery due"
        );
        let _ = left_toward(&mut scene, 0);
        let again = challenge_to(&mut scene, 0);
        receive(&mut scene);
        assert_eq!(
            [0, 1].map(|peer| slots(&scene).of(peer)),
            [vec![again], vec![q]],
            "premise: P' waits for peer 0 beside Q"
        );
        scene.owner.transport.due_behind = Some(1);
        let calls = calls_of_a_batch(&mut scene);
        assert_eq!(
            (
                calls,
                of_kind(&left_toward(&mut scene, 1), Kind::Challenge),
                slots(&scene).of(0)
            ),
            (
                vec![
                    (1, challenge, 1, Answered::Took(1)),
                    (0, challenge, 1, Answered::Due)
                ],
                vec![q],
                vec![again]
            ),
            "the second batch starts at Q, which leaves whole, and P' is the reply refused"
        );
    });
}

/// When the transport refuses the HOLDER to peer 0 as recovery due, the next batch's ownership reply is that HOLDER again, ahead of peer 1's.
#[test]
fn an_ownership_reply_refused_as_recovery_due_is_the_next_its_queue_sends() {
    let holder = Some(Kind::Holder);
    scene_with(OWNER, &PRINCIPALS, |mut scene| {
        install_view(&mut scene);
        asks(&mut scene, 0, Kind::WhoHolds);
        let other = asks(&mut scene, 1, Kind::WhoHolds);
        receive(&mut scene);
        let waited = slots(&scene);
        assert_eq!(waited.queued, 2, "premise: a HOLDER waits for each peer");
        scene.owner.ownership_cursor = 0;
        scene.owner.ownership_leads = false;
        scene.owner.transport.due_behind = Some(0);
        assert_eq!(
            (calls_of_a_batch(&mut scene), slots(&scene)),
            (vec![(0, holder, 1, Answered::Due)], waited),
            "premise: the HOLDER to peer 0 leads, is refused as recovery due and waits whole"
        );
        scene.owner.ownership_leads = false;
        scene.owner.transport.due_behind = None;
        assert_eq!(
            (calls_of_a_batch(&mut scene), slots(&scene).of(1)),
            (
                vec![(0, holder, 1, Answered::Took(1))],
                vec![(Kind::Holder, other.epoch, other.sequence)]
            ),
            "the second batch's ownership reply is the HOLDER to peer 0, and peer 1's waits"
        );
    });
}

/// With room for one datagram a batch, each bootstrap round starts one peer past the last round's start. The second batch sends peer 1's waiting CHALLENGE first although peer 0 sent another HELLO, and across six batches the transport sends the two peers' CHALLENGEs by turns.
#[test]
fn two_peers_that_open_in_turn_share_a_transport_that_takes_one_datagram_a_batch() {
    let challenge = Some(Kind::Challenge);
    let config = OwnerConfig { batch: 4, ..OWNER };
    scene_with(config, &PRINCIPALS, |mut scene| {
        let mut waits = [challenge_to(&mut scene, 0), challenge_to(&mut scene, 1)];
        receive(&mut scene);
        scene.owner.reply_cursor = 0;
        for batch in 0..6 {
            let (leaves, stays) = (batch % 2, 1 - batch % 2);
            scene.owner.transport.room = Some(1);
            let calls = calls_of_a_batch(&mut scene);
            let left = [0, 1].map(|peer| of_kind(&left_toward(&mut scene, peer), Kind::Challenge));
            let mut sent = [Vec::new(), Vec::new()];
            sent[leaves] = vec![waits[leaves]];
            assert_eq!(
                (calls, left, slots(&scene).of(stays)),
                (
                    vec![
                        (leaves as u16, challenge, 1, Answered::Took(1)),
                        (stays as u16, challenge, 1, Answered::Took(0))
                    ],
                    sent,
                    vec![waits[stays]]
                ),
                "batch {batch} starts at peer {leaves}, whose CHALLENGE leaves, and peer {stays}'s waits for the next batch"
            );
            waits[leaves] = challenge_to(&mut scene, leaves);
            receive(&mut scene);
        }
    });
}

#[test]
fn control_replies_and_the_data_round_share_a_transport_that_takes_one_datagram_a_turn() {
    scene_with(OWNER, &PRINCIPALS, |mut scene| {
        install_view(&mut scene);
        let (_covered, asked) = acknowledged_answers(&mut scene, 4);
        let asked: Vec<u64> = asked.iter().map(|(_, frame)| frame.request).collect();
        let mut toward = [Vec::new(), Vec::new()];
        for _ in 0..8 {
            asks(&mut scene, 0, Kind::WhoHolds);
            hello(&mut scene, 1);
            scene.owner.transport.room = Some(1);
            scene.turns(1);
            for peer in [0, 1] {
                toward[peer].extend(left_toward(&mut scene, peer));
            }
        }
        assert_eq!(
            (
                of_kind(&toward[0], Kind::Holder).len(),
                of_kind(&toward[1], Kind::Challenge).len(),
                invalidated(&toward[1])
            ),
            (2, 2, asked),
            "eight turns of one datagram each send two HOLDERs, two CHALLENGEs and the four INVALIDATED in order"
        );
    });
}

/// At one datagram per turn, the transport sends DATA on turn 3, between the second and third INVALIDATEDs. It sends the last INVALIDATED on turn 13.
#[test]
fn kept_answers_and_another_peer_s_data_share_a_transport_that_takes_one_datagram_a_turn() {
    scene_with(ONE_REPLY_RING, &PRINCIPALS, |mut scene| {
        install_view(&mut scene);
        let (_covered, asked) = keep_answers(&mut scene, 12);
        let get = scene.get(0, request(0, 8), 1);
        scene.inject(0, &get);
        let (mut answers, mut data_left, mut answered) = (0, None, None);
        for turn in 1..=16 {
            scene.owner.transport.room = Some(1);
            scene.turns(1);
            answers += invalidated(&left_toward(&mut scene, 1)).len();
            let toward = left_toward(&mut scene, 0);
            let data = toward
                .iter()
                .any(|(header, _)| (header.kind, header.request) == (Kind::Data, get.request));
            if data && data_left.is_none() {
                data_left = Some((turn, answers));
            }
            if answers == asked.len() && answered.is_none() {
                answered = Some(turn);
            }
        }
        assert_eq!(
            (data_left, answered),
            (Some((3, 2)), Some(13)),
            "the turn and the INVALIDATEDs sent when the DATA leaves, and the turn of the last INVALIDATED"
        );
    });
}

#[test]
fn an_invalidate_whose_session_was_replaced_takes_no_place_in_its_peer_s_reply_ring() {
    use crate::net::owner_drain_tests::wire_invalidate;
    use crate::net::owner_tests::key;
    use crate::net::put_tests::fenced_coverage;
    use crate::storage::page_coverage::page_of;
    use crate::storage::store_tests::record;
    scene_with(ONE_REPLY_RING, &PRINCIPALS, |mut scene| {
        let store = crate::storage::store_tests::seeded_under(scene.owner.tenure());
        let (fencing, mut client) = fenced_coverage(&store, scene.owner.tenure());
        scene.owner.install_coverage(fencing).unwrap();
        let pages = record().pages;
        let name = (1..=u8::MAX).find(|&n| page_of(&key(n), pages) == 0);
        wire_invalidate(&mut scene, 1, name.expect("a key of page 0"));
        assert_eq!(
            scene.owner.held_invalidations(),
            1,
            "premise: the owner holds peer 1's INVALIDATE"
        );
        scene.reopen(1);
        let mut acknowledged = Vec::new();
        scene
            .owner
            .cover_pending(&mut client, &mut acknowledged, 0)
            .unwrap();
        assert_eq!(
            (
                acknowledged.len(),
                scene.owner.serve.replies_full(PeerId(1)),
                scene.owner.kept_invalidated().len()
            ),
            (1, false, 0),
            "the page write acknowledges the entry, and the ring of one stays free for the new session"
        );
    });
}

/// [`ONE_REPLY_RING`] under a pacer that holds one token of a peer and gains one in each turn of 100 us.
fn one_token_a_turn() -> OwnerConfig {
    let serve = ServeConfig {
        rate_per_sec: 10_000,
        burst: 1,
        ..ONE_REPLY_RING.serve
    };
    OwnerConfig {
        serve,
        ..ONE_REPLY_RING
    }
}

/// One peer on a link that takes each frame it is offered, at a reply ring of one, under a pacer that holds one token and gains one a turn, in batches of eight. The peer holds one INVALIDATED in its ring and the other answers with the owner, and sends a GET of the fixture's object that gives the owner 2 ms, twenty turns. The DATA of that GET is looked for on the link in the turns ahead of its deadline. With one answer the DATA leaves on the token behind the answer's, so the read is served well inside the deadline. With thirty-two, a kept answer takes the ring's place behind each send, and kept answers still wait when the DATA leaves. It rejects an owner whose request frame is owed nothing where an INVALIDATED took its peer's one token, so that each new token goes to the ring's next INVALIDATED until the GET's deadline ends the request.
#[test]
fn a_get_s_data_leaves_ahead_of_its_deadline_while_its_peer_s_kept_invalidated_refill_the_ring() {
    for answers in [1, 32] {
        scene_with(one_token_a_turn(), &PRINCIPALS, |mut scene| {
            let (_covered, asked) = keep_answers(&mut scene, answers);
            let get = Header {
                remaining_ms: 2,
                ..scene.get(1, request(0, 8), 1)
            };
            scene.inject(1, &get);
            let of_get = |(header, _): &(Header, Vec<u8>)| {
                (header.kind, header.request) == (Kind::Data, get.request)
            };
            let mut toward = Vec::new();
            for _ in 0..u64::from(get.remaining_ms) * 10 {
                scene.turns(1);
                toward.extend(left_toward(&mut scene, 1));
                if toward.iter().any(of_get) {
                    break;
                }
            }
            let object = payload(1000, 1);
            let data = toward.iter().filter(|frame| of_get(frame));
            let whole: Vec<bool> = data.map(|(_, body)| *body == object).collect();
            assert_eq!(
                (whole, scene.owner.kept_invalidated().is_empty()),
                (vec![true], answers == 1),
                "{answers} answers: the DATA of the GET leaves whole ahead of its deadline, beside kept answers where the owner kept any; {} of {} INVALIDATED left in those turns",
                invalidated(&toward).len(),
                asked.len()
            );
        });
    }
}

/// An INVALIDATED that stands aside for a ready request frame is not lost: in this history it leaves on the token behind that frame. One peer on a link that takes each frame it is offered, at a reply ring of one, under a pacer that holds one token and gains one a turn. The peer holds three INVALIDATED, one in its ring and two with the owner, and sends a GET of the fixture's object. The first turn sends the ring's INVALIDATED while the GET's read starts. The second finds the DATA ready: the INVALIDATED that took the ring's place takes the token, the DATA finds none and is owed the next, and the owner still keeps one INVALIDATED. In the third turn that last INVALIDATED reaches the owed token, stands aside, and the DATA takes it; the fourth turn sends the INVALIDATED. Nothing leaves in the two turns behind, each INVALIDATED left once under its own request, and no reply counts as dropped. It rejects an owner that drops the reply it sets aside, whose fourth turn sends nothing, and one whose INVALIDATED stands aside for no frame, whose third turn sends the last INVALIDATED and whose fourth the DATA.
#[test]
fn an_invalidated_that_stands_aside_for_a_ready_get_leaves_on_the_token_behind_its_data() {
    scene_with(one_token_a_turn(), &PRINCIPALS, |mut scene| {
        let (_covered, asked) = keep_answers(&mut scene, 3);
        let get = scene.get(1, request(0, 8), 1);
        scene.inject(1, &get);
        let turns: Vec<Vec<(Kind, u64)>> = (0..6)
            .map(|_| {
                scene.turns(1);
                let left = left_toward(&mut scene, 1);
                let left = left.iter().map(|(header, _)| (header.kind, header.request));
                left.collect()
            })
            .collect();
        let answer = |at: usize| vec![(Kind::Invalidated, asked[at].1.request)];
        let data = vec![(Kind::Data, get.request)];
        assert_eq!(
            (
                turns,
                scene.owner.kept_invalidated().len(),
                scene.owner.serve_report().dropped_replies
            ),
            (
                vec![answer(0), answer(1), data, answer(2), vec![], vec![]],
                0,
                0
            ),
            "the last INVALIDATED stands aside once for the DATA and leaves in the turn behind it, and no reply is lost"
        );
    });
}

/// Two peers at reply rings of one each hold one INVALIDATED in the ring and one with the owner, and the transport takes one datagram of the first poll, none of the second and one of the third, for a cause that names no peer. The case asserts that the first poll sends peer 0's first INVALIDATED, that the second poll's one offer holds an INVALIDATED of peer 1 at its head and the transport takes none of it, and that the third poll sends peer 1's first INVALIDATED. It turns down an owner whose reply cursor yields behind the send that took nothing, whose third poll sends peer 0's second INVALIDATED, and, by the premise on the second poll's offer, an owner that offers nothing in that poll.
#[test]
fn a_reply_that_led_a_send_that_took_nothing_keeps_the_first_place() {
    use crate::net::owner_drain_tests::wire_invalidate_over;
    use crate::net::owner_tests::key;
    use crate::net::put_tests::fenced_coverage;
    use crate::storage::store_tests::record;
    scene_with(ONE_REPLY_RING, &PRINCIPALS, |mut scene| {
        let store = crate::storage::store_tests::seeded_under(scene.owner.tenure());
        let (fencing, mut client) = fenced_coverage(&store, scene.owner.tenure());
        scene.owner.install_coverage(fencing).unwrap();
        let pages = record().pages;
        let mut names = (2..=u8::MAX).filter(|&n| page_of(&key(n), pages) == 0);
        let mut asked = [Vec::new(), Vec::new()];
        for peer in [0, 1] {
            for (slot, name) in (1..=2).zip(names.by_ref()) {
                let frame = wire_invalidate_over(&mut scene, peer, slot, name, (3, 5));
                asked[peer].push(frame.request);
            }
        }
        let mut acknowledged = Vec::new();
        (scene.owner)
            .cover_pending(&mut client, &mut acknowledged, 0)
            .unwrap();
        let mut offers = Vec::new();
        let polls = [1, 0, 1].map(|room| {
            scene.owner.transport.room = Some(room);
            scene.owner.transport.calls = Some(Vec::new());
            scene.turns(1);
            offers.push(scene.owner.transport.calls.take().unwrap_or_default());
            [0, 1].map(|peer| invalidated(&left_toward(&mut scene, peer)))
        });
        assert_eq!(
            offers[1],
            [(1, Some(Kind::Invalidated), 2, Answered::Took(0))],
            "premise: the second poll's one offer holds peer 1's INVALIDATED at its head, and the transport takes none of it"
        );
        assert_eq!(
            polls,
            [
                [vec![asked[0][0]], vec![]],
                [vec![], vec![]],
                [vec![], vec![asked[1][0]]]
            ],
            "the INVALIDATED each poll sends, by peer: peer 1's first leaves in the third poll, behind the send that took nothing"
        );
    });
}

/// The request of peer 1's INVALIDATED and the frames that each of three polls sends, one datagram a poll, behind one batch that an ERROR leads. Peer 1's GET has its DATA ready and unsent, behind two sends that took nothing, when one page write queues its INVALIDATED and peer 0's GET, whose grant lies one above the session's window, draws an ERROR reply. With `beside`, a second GET of peer 0 has its DATA ready and unsent as well.
fn polls_behind_an_error_taken_alone(beside: bool) -> (u64, [Vec<(Kind, u64)>; 3]) {
    use crate::net::owner_drain_tests::wire_invalidate_over;
    use crate::net::owner_tests::key;
    use crate::net::put_tests::fenced_coverage;
    use crate::storage::store_tests::record;
    let mut sent = None;
    scene_with(ONE_REPLY_RING, &PRINCIPALS, |mut scene| {
        let store = crate::storage::store_tests::seeded_under(scene.owner.tenure());
        let (fencing, mut client) = fenced_coverage(&store, scene.owner.tenure());
        scene.owner.install_coverage(fencing).unwrap();
        let name = (2..=u8::MAX).find(|&n| page_of(&key(n), record().pages) == 0);
        let asked = wire_invalidate_over(&mut scene, 1, 1, name.unwrap(), (3, 5)).request;
        if beside {
            let ready = scene.get(0, request(1, 8), 1);
            scene.inject(0, &ready);
        }
        let get = scene.get(1, request(0, 8), 1);
        scene.inject(1, &get);
        for _ in 0..2 {
            scene.owner.transport.room = Some(0);
            scene.turns(1);
        }
        let refused = Header {
            grant: ONE_REPLY_RING.caps.window + 1,
            ..scene.get(0, request(0, 8), 1)
        };
        scene.inject(0, &refused);
        let mut acknowledged = Vec::new();
        (scene.owner)
            .cover_pending(&mut client, &mut acknowledged, 0)
            .unwrap();
        let polls = [(); 3].map(|()| {
            scene.owner.transport.room = Some(1);
            scene.turns(1);
            let left = [0, 1].map(|peer| left_toward(&mut scene, peer));
            let left = left.iter().flatten();
            left.map(|(header, _)| (header.kind, header.request))
                .collect::<Vec<_>>()
        });
        sent = Some((asked, polls));
    });
    sent.expect("the scene ran")
}

/// A request frame that the send leaves behind its peer's INVALIDATED, which the send left as well, does not lead the next poll on its own account. The first batch holds the ERROR, the INVALIDATED and the DATA, and the send takes the ERROR alone; the second poll sends the INVALIDATED and the third the DATA. It rejects an owner that stages requests first behind a prefix of replies alone for any request frame that the send left: its second poll sends the DATA ahead of the INVALIDATED that stood ahead of it.
#[test]
fn a_request_frame_the_send_leaves_behind_an_invalidated_it_left_too_does_not_lead_the_next_poll() {
    let (asked, polls) = polls_behind_an_error_taken_alone(false);
    assert_eq!(
        polls,
        [
            vec![(Kind::Error, request(0, 8))],
            vec![(Kind::Invalidated, asked)],
            vec![(Kind::Data, request(0, 8))]
        ],
        "the frame each poll sends: the INVALIDATED that the first send left leaves ahead of the DATA that stood behind it"
    );
}

/// The rule behind a prefix of replies alone reads by peer. With a DATA of peer 0 ready beside the scene, the send that takes the ERROR alone leaves peer 1's INVALIDATED and both DATA, and peer 0's DATA leads the second poll, since the send left no INVALIDATED of peer 0. The INVALIDATED waits that one poll and leads the third. It rejects an owner for which an INVALIDATED of any peer among the frames left keeps replies first: its second poll sends peer 1's INVALIDATED.
#[test]
fn a_request_frame_of_a_peer_none_of_whose_invalidated_the_send_left_leads_the_next_poll() {
    let (asked, polls) = polls_behind_an_error_taken_alone(true);
    assert_eq!(
        polls[..2].concat(),
        [(Kind::Error, request(0, 8)), (Kind::Data, request(1, 8))],
        "the frames the first two polls send: peer 0's DATA leaves past peer 1's INVALIDATED that the first send left"
    );
    assert_eq!(polls[2], [(Kind::Invalidated, asked)], "the third poll");
}
