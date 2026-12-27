//! An owner's frames behind an uncertain post, over the composed endpoint of `net::composed_tests` with a second
//! station on the owner's wire. The owner transmits through the burst logic on a mock port. One burst of that port
//! takes no chain and reports the chain it refused as one the device may hold: the transport counts that frame as
//! taken from the owner, sets it aside, and takes no further frame until its recovery ran, which the reclaim of the
//! owner's next poll runs.
//!
//! The frame the device may hold is a control reply. A frame the owner offers behind it in the same turn stays
//! where it waited: a second peer's control reply in its slot, the transfer core's frames staged. The owner counts
//! no failed send for it and keeps it, and it leaves in a later poll behind the recovery, while it is still
//! eligible. Each case reads the two polls behind the uncertain turn: the reclaim of the first runs the recovery and
//! that turn ends there, with nothing sent, and the second sends. Each case takes
//! what it expects
//! from the frames it staged itself: the HELLO each peer sent, and the frames of the one object the client reads,
//! as the mock port saw them offered while it took none.
//!
//! Each case holds what it saw in plain values, ends the fixture, and asserts last.

use std::cell::RefCell;
use std::rc::Rc;

use crate::native::Link;
use crate::native::mock::chain_bytes;
use crate::storage::owner_fixture::storage;
use crate::storage::{Crc32c, EngineBudget};

use super::FRAME_OVERHEAD;
use super::composed_tests::{Composed, PAIR, PEER, SECOND, composed_among};
use super::fetch::{Outcome, Releases};
use super::frame::{Header, Kind, parse};
use super::geometry::FRAGMENT_LEN;
use super::link::{Faults, network};
use super::owner_tests::{client, key, payload, pool};

/// The header of the frame `datagram` holds, which the codec reads.
fn header_of(datagram: &[u8]) -> Header {
    parse(Crc32c::detect(), datagram, false)
        .expect("a frame the codec reads")
        .header()
}

/// The IPv4 destination of `chain`, which stands behind the Ethernet header's 14 bytes and the IPv4 header's first
/// 16, and the header of the frame the chain carries.
pub(super) fn sent_to(chain: &[u8]) -> ([u8; 4], Header) {
    let station = [chain[30], chain[31], chain[32], chain[33]];
    (station, header_of(&chain[FRAME_OVERHEAD..]))
}

/// The HELLO a client of the second principal sends as it opens a session: the one datagram its first poll hands
/// its link. The client stands on a link of its own, which carries nothing further.
pub(super) fn second_hello() -> Vec<u8> {
    let pool = pool();
    let releases = Releases::new(4, &mut EngineBudget::new(1 << 20)).unwrap();
    let (end, _far, net) = network(8, 8384, 91, [Faults::default(); 2]);
    let mut second = client(1, &pool, &releases, end);
    second.session(0);
    let _ = second.poll(0);
    let hello = net.borrow().peek(1);
    hello.expect("the second client's first poll sends its HELLO")
}

/// Makes the port's next burst take no chain and report the one it refused as one the device may hold. The port
/// goes on taking none until [`open`].
pub(super) fn arm(c: &mut Composed<'_>) {
    let port = c.port();
    port.accept = 0;
    port.uncertain = true;
}

/// Lets the port take every chain again.
pub(super) fn open(c: &mut Composed<'_>) {
    c.port().accept = usize::MAX;
}

/// The chain the device kept of the uncertain post, the one chain the mock port holds behind a turn in which it
/// accepted none: the station it is addressed to and its frame's header.
pub(super) fn set_aside(c: &mut Composed<'_>) -> ([u8; 4], Header) {
    let held = &c.port().held;
    assert_eq!(held.len(), 1, "premise: the device kept one chain");
    sent_to(&chain_bytes(held[0]))
}

/// What a CHALLENGE to `station` carries of the HELLO it answers, read from either frame's header: the station,
/// the client's nonce and the bootstrap sequence.
fn echo(station: [u8; 4], frame: &Header) -> ([u8; 4], [u8; 16], u64) {
    (station, frame.client_nonce, frame.sequence)
}

/// The transport's recoveries begun and the ones that left the link up, with the link.
pub(super) fn recovered(c: &Composed<'_>) -> (u64, u64, Link) {
    let report = c.owner.transport().report();
    (report.resets, report.recoveries, c.owner.transport().link())
}

/// Two peers' HELLOs reach the owner in one turn, so two CHALLENGEs wait, one in each peer's slot. The first the
/// reply round offers meets the uncertain post and is the transport's. The other stays in its slot behind that
/// turn with no failed send counted, is kept, and leaves in a later poll behind the recovery: one CHALLENGE,
/// to the other peer, under the client nonce and the bootstrap sequence of that peer's HELLO. The case rejects an
/// owner that reads the transport's answer to the second offer as a failed send, which frees the slot unsent.
#[test]
fn a_reply_offered_behind_an_uncertain_post_waits_in_its_slot_and_leaves_behind_the_recovery() {
    let storage = storage(8);
    let mut c = composed_among(&storage, &[], |_| {}, &PAIR);
    // The client opens a fresh session beside its active one, and its HELLO stands on the link toward the owner.
    let now = c.turn * 100;
    c.client.session(now);
    let _ = c.client.poll(now);
    let first = c.net.borrow().peek(1);
    let first = header_of(&first.expect("premise: the client's poll sent a datagram"));
    let second = second_hello();
    let hellos = [first.kind, header_of(&second).kind];
    let staged = [echo(PEER.ip, &first), echo(SECOND.ip, &header_of(&second))];
    let before = c.owner.report();
    c.arrive_from(&SECOND, &second);
    arm(&mut c);
    c.turn();
    let (station, kept) = set_aside(&mut c);
    let transport = c.owner.transport();
    let quarantined = (transport.report().quarantined, transport.poisoned());
    let waits = (
        c.owner.waiting_replies(),
        c.owner.report().failed - before.failed,
    );
    open(&mut c);
    c.tap();
    c.turn();
    c.turn();
    let left: Vec<_> = (c.tapped_chains().iter().map(|chain| sent_to(chain)))
        .filter(|(_, frame)| frame.kind == Kind::Challenge)
        .map(|(station, frame)| echo(station, &frame))
        .collect();
    let after = (
        recovered(&c),
        c.owner.waiting_replies(),
        c.owner.report().failed - before.failed,
        c.owner.report().sent - before.sent,
    );
    drop(c);
    drop(storage);

    assert_eq!(
        hellos,
        [Kind::Hello; 2],
        "premise: each peer staged a HELLO"
    );
    assert_eq!(
        (quarantined, kept.kind),
        ((1, true), Kind::Challenge),
        "premise: the uncertain post set one CHALLENGE aside"
    );
    let kept = echo(station, &kept);
    assert!(
        staged.contains(&kept),
        "premise: the CHALLENGE set aside answers one peer's HELLO: {kept:?} of {staged:?}"
    );
    assert_eq!(
        waits,
        (1, 0),
        "behind the turn the other CHALLENGE waits in its slot, and no send counts failed"
    );
    let waiting: Vec<_> = staged.into_iter().filter(|hello| *hello != kept).collect();
    assert_eq!(
        left, waiting,
        "a later poll behind the recovery sends the CHALLENGE that waited, as its peer's HELLO staged it"
    );
    assert_eq!(
        after,
        ((1, 1, Link::Up), 0, 0, 2),
        "one recovery left the link up, no reply waits, none failed, and both CHALLENGEs count sent"
    );
}

/// What the mock port saw offered: for each prepare, the kind, request and fragment index of each chain's frame.
pub(super) type Offers = Rc<RefCell<Vec<Vec<(Kind, u64, u32)>>>>;

/// The kind, request and fragment index of the frame `chain` carries.
fn offered(chain: &[u8]) -> (Kind, u64, u32) {
    let frame = header_of(&chain[FRAME_OVERHEAD..]);
    (frame.kind, frame.request, frame.index)
}

/// Records every prepare of the port from here on.
pub(super) fn watch_offers(c: &mut Composed<'_>) -> Offers {
    let offers = Offers::default();
    let seen = Rc::clone(&offers);
    c.port().probe = Some(Box::new(move |packets| {
        let frames = packets.iter().map(|head| offered(&chain_bytes(*head)));
        seen.borrow_mut().push(frames.collect());
    }));
    offers
}

/// The fragment indices of the DATA frames among `frames`, in their order.
fn data_of(frames: &[(Kind, u64, u32)]) -> Vec<u32> {
    let data = frames.iter().filter(|frame| frame.0 == Kind::Data);
    data.map(|frame| frame.2).collect()
}

/// The client reads an object of three fragments while the port takes no chain, so the read's frames stand staged
/// and the owner offers them at each poll: the last such offer holds a DATA frame of each fragment. A second
/// peer's HELLO then reaches the owner, and its CHALLENGE, which a turn sends ahead of its data round, meets the
/// uncertain post. The data round of that turn settles no frame, counts none failed and none sent: the frames are
/// kept and leave in a later poll behind the recovery, exactly the staged frames in their order, where they count
/// sent, and the client reads the object
/// whole with one GET and no frame resent. The case rejects an owner whose data round counts each frame the
/// transport did not take as failed and steps past it, which settles the staged frames as sent, and one that
/// counts the frames it keeps as sent.
#[test]
fn data_due_behind_an_uncertain_post_stays_staged_and_leaves_behind_the_recovery() {
    let storage = storage(8);
    let fragments: u32 = 3;
    let object = payload(fragments as usize * FRAGMENT_LEN as usize, 41);
    let mut c = composed_among(&storage, &[(key(1), 0, &object)], |_| {}, &PAIR);
    c.port().accept = 0;
    let offers = watch_offers(&mut c);
    let get = c
        .client
        .get(key(1), 0, 1 << 20, c.turn * 100, 30_000_000)
        .expect("premise: the active session admits a GET");
    let whole = |offers: &Offers| {
        let offers = offers.borrow();
        offers
            .last()
            .is_some_and(|last| data_of(last).len() == fragments as usize)
    };
    c.turns_until(40, |_| whole(&offers));
    let staged = offers.borrow().last().cloned().unwrap_or_default();
    let second = second_hello();
    let before = (c.owner.report(), c.owner.serve_report());
    c.arrive_from(&SECOND, &second);
    arm(&mut c);
    c.turn();
    let (station, kept) = set_aside(&mut c);
    let quarantined = c.owner.transport().report().quarantined;
    let behind = c.owner.report();
    let counted_behind = (behind.failed - before.0.failed, behind.sent - before.0.sent);
    open(&mut c);
    c.tap();
    c.turn();
    c.turn();
    let left: Vec<_> = (c.tapped_chains().iter())
        .filter(|chain| chain[30..34] == PEER.ip)
        .map(|chain| offered(chain))
        .collect();
    let sent_with = c.owner.report().sent - behind.sent;
    let recovered = recovered(&c);
    let mut bytes = Vec::new();
    for _ in 0..400 {
        c.turn();
        while let Some(fragment) = c.client.take(get) {
            bytes.extend_from_slice(fragment.bytes());
        }
        if c.client.outcome(get).is_some() {
            break;
        }
    }
    let outcome = c.client.outcome(get);
    let failed = c.owner.report().failed - before.0.failed;
    let serve = c.owner.serve_report();
    let again = (
        serve.duplicates - before.1.duplicates,
        serve.retries - before.1.retries,
        serve.hole_resends - before.1.hole_resends,
    );
    drop(c);
    drop(storage);

    assert_eq!(
        data_of(&staged),
        (0..fragments).collect::<Vec<_>>(),
        "premise: the owner staged a DATA frame of each fragment: {staged:?}"
    );
    assert_eq!(
        (quarantined, station, kept.kind),
        (1, SECOND.ip, Kind::Challenge),
        "premise: the uncertain post set the second peer's CHALLENGE aside"
    );
    assert_eq!(
        counted_behind,
        (0, 1),
        "the turn's data round counts no failed send, and the uncertain CHALLENGE alone counts sent in it"
    );
    let kept_frames = staged.len() as u64;
    assert_eq!(
        (left, sent_with, recovered),
        (staged, kept_frames, (1, 1, Link::Up)),
        "a later poll behind the recovery sends the staged frames, each once and in order, and they count sent \
         there"
    );
    assert_eq!(
        (outcome, bytes == object, failed, again),
        (Some(Outcome::Complete), true, 0, (0, 0, 0)),
        "the client reads the object whole: no send failed, the GET came once and no frame was resent"
    );
}
