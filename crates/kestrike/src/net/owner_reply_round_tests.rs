//! The owner's send turn over two peers on two links while a send takes no frame.
//!
//! A turn sends in order: its ownership reply, its bootstrap replies, then its data round. The two control classes share half the owner's batch, and the data round takes what they left. A control reply whose send takes no frame stays where it waited, whole, and costs its visit as a sent reply does, so the turn goes on to its other replies and to its data round: a link that takes no frame holds back its own peer's frames alone, and a turn's sends stay within the batch whatever the transport takes. A serving window that refuses the round at its precheck, or a reply at its own admission, ends the round, and the turn sends no data.
//!
//! The cases run over the scene of the PUT cases, whose two clients hold active sessions over one link each. A link's count of sends of which it took no frame counts the owner's transport calls toward its peer, since the owner's transport offers the link one datagram a call and stops a batch at the first datagram a link refuses.

use super::tests::{install_view, query_body, session_header, token};
use super::*;
use crate::net::link::Faults;
use crate::net::owner_tests::{ONE_REPLY_RING, PRINCIPALS, payload};
use crate::net::put_tests::{Scene, keep_answers, request, scene_with};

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

/// Peer `peer` asks WHO HOLDS of the owner's shard under its active session. Returns the question's header, which its HOLDER carries under the kind `Holder`.
fn who_holds(scene: &mut Scene<'_, '_>, peer: usize) -> Header {
    let body = query_body(Kind::WhoHolds, token(scene).shard, None);
    let header = session_header(scene, peer, Kind::WhoHolds, body.len());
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
                    let question = who_holds(&mut scene, 0);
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
