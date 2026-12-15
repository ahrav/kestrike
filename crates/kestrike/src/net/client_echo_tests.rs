//! On a client, a reply is taken only when it echoes the last bootstrap sequence sent to
//! the peer. A CHALLENGE to any HELLO but the last one sent is `Stale`, and so is a READY to any CONFIRM
//! but the last one. A reply that echoes a sequence above the last one sent is `Stale` as well.
//!
//! Each test runs an owner table and a client table over authenticated bootstrap frames:
//! `net::auth_tests::delivered` seals each frame under its sender's ring and hands the receiver's
//! authenticated view of it to the far end. The client sends more frames than it has answers for: a second HELLO
//! after the first, and a repeated CONFIRM after the first. Each owner reply carries the bootstrap
//! sequence of the frame it answers, which the tests check first. The reply to the earlier frame must be
//! `Stale`, be counted in `report().stale`, and leave the client's pending handshake, its active session
//! and its bootstrap count as they were; so must the owner's reply to the last frame, sealed again with
//! the sequence after the last one the client sent. The reply to the last frame is then taken. A READY that
//! names the already active session returns that session with nothing replaced, whichever CONFIRM it echoes.
//!
//! The control delivers only the replies that echo the last frame and reaches the same session.

use super::auth::{KeyEntry, KeyRing};
use super::auth_tests::{CLIENT, CLIENT_NONCE, KEY, OWNER_NONCE, delivered, sessions};
use super::datagram::PeerId;
use super::frame::Kind;
use super::session::{Bootstrap, Role, SessionReject, Sessions};
use crate::storage::EngineBudget;

const PEER: PeerId = PeerId(0);

/// The owner's key ring and the client's, each holding the client principal's key under key epoch 1.
fn rings() -> (KeyRing, KeyRing) {
    let mut budget = EngineBudget::new(1 << 20);
    let mut ring = || {
        let entry = KeyEntry {
            principal: CLIENT,
            key: &KEY,
        };
        KeyRing::load(&[CLIENT], &[entry], 1, &mut budget).unwrap()
    };
    (ring(), ring())
}

/// The client's bootstrap state for the peer and its count of stale replies.
fn client_state(client: &Sessions) -> (super::session::PeerView, u64) {
    (client.view(PEER), client.report().stale)
}

/// A CHALLENGE that answers the first of two HELLOs is stale and changes nothing, and so is a CHALLENGE
/// that echoes the sequence after the second HELLO's; the CHALLENGE that answers the second is taken.
#[test]
fn a_challenge_to_an_earlier_hello_is_stale_and_changes_nothing() {
    let pair = rings();
    let mut owner = sessions(Role::Owner, OWNER_NONCE, 1);
    let mut client = sessions(Role::Client, CLIENT_NONCE, 1);
    let first = client.hello(PEER).unwrap();
    let early = delivered(&pair, &first, |frame| owner.on_hello(frame)).unwrap();
    let second = client.hello(PEER).unwrap();
    let late = delivered(&pair, &second, |frame| owner.on_hello(frame)).unwrap();
    assert!(
        first.sequence != 0 && first.sequence < second.sequence,
        "premise: the second HELLO has a later bootstrap sequence"
    );
    assert_eq!(
        (early.kind, early.sequence, late.kind, late.sequence),
        (
            Kind::Challenge,
            first.sequence,
            Kind::Challenge,
            second.sequence
        ),
        "premise: each CHALLENGE echoes the HELLO it answers"
    );
    let before = client_state(&client);
    let stale = delivered(&pair, &early, |frame| client.on_challenge(frame));
    let after = client_state(&client);
    assert_eq!(
        (stale.err(), after),
        (Some(SessionReject::Stale), (before.0, before.1 + 1)),
        "a CHALLENGE to an earlier HELLO is stale, is counted, and leaves the client as it was"
    );
    assert_eq!((before.0.pending, before.0.active), (None, None));
    let ahead = Bootstrap {
        sequence: second.sequence + 1,
        ..late
    };
    let before = client_state(&client);
    let unsent = delivered(&pair, &ahead, |frame| client.on_challenge(frame));
    let after = client_state(&client);
    assert_eq!(
        (unsent.err(), after),
        (Some(SessionReject::Stale), (before.0, before.1 + 1)),
        "a CHALLENGE that echoes a sequence above the last HELLO's is stale, is counted, and leaves the \
         client as it was"
    );
    let confirm = delivered(&pair, &late, |frame| client.on_challenge(frame)).unwrap();
    let taken = client.view(PEER);
    assert_eq!(
        (
            confirm.kind,
            confirm.epoch,
            taken.pending.map(|(epoch, _)| epoch)
        ),
        (Kind::Confirm, late.epoch, Some(late.epoch)),
        "the CHALLENGE that echoes the last HELLO is taken"
    );
}

/// A READY that answers the first of two CONFIRMs is stale and changes nothing, and so is a READY that
/// echoes the sequence after the repeated CONFIRM's; the READY that answers the repeated CONFIRM activates
/// the session; and a READY naming the active session returns it with nothing replaced, whichever CONFIRM
/// it echoes.
#[test]
fn a_ready_to_an_earlier_confirm_is_stale_and_changes_nothing() {
    let pair = rings();
    let mut owner = sessions(Role::Owner, OWNER_NONCE, 1);
    let mut client = sessions(Role::Client, CLIENT_NONCE, 1);
    let hello = client.hello(PEER).unwrap();
    let challenge = delivered(&pair, &hello, |frame| owner.on_hello(frame)).unwrap();
    let first = delivered(&pair, &challenge, |frame| client.on_challenge(frame)).unwrap();
    let early = delivered(&pair, &first, |frame| owner.on_confirm(frame))
        .unwrap()
        .ready;
    let repeated = client.confirm(PEER).unwrap();
    let late = delivered(&pair, &repeated, |frame| owner.on_confirm(frame))
        .unwrap()
        .ready;
    assert!(
        first.sequence != 0 && first.sequence < repeated.sequence,
        "premise: the repeated CONFIRM has a later bootstrap sequence"
    );
    assert_eq!(
        (early.kind, early.sequence, late.kind, late.sequence),
        (Kind::Ready, first.sequence, Kind::Ready, repeated.sequence),
        "premise: each READY echoes the CONFIRM it answers"
    );
    let before = client_state(&client);
    let stale = delivered(&pair, &early, |frame| {
        client
            .on_ready(frame)
            .map(|(admitted, replaced, _)| (admitted.epoch, replaced.is_some()))
    });
    let after = client_state(&client);
    assert_eq!(
        (stale, after),
        (Err(SessionReject::Stale), (before.0, before.1 + 1)),
        "a READY to an earlier CONFIRM is stale, is counted, and leaves the client as it was"
    );
    assert_eq!(
        (before.0.pending.map(|(epoch, _)| epoch), before.0.active),
        (Some(challenge.epoch), None)
    );
    let ahead = Bootstrap {
        sequence: repeated.sequence + 1,
        ..late
    };
    let before = client_state(&client);
    let unsent = delivered(&pair, &ahead, |frame| {
        client
            .on_ready(frame)
            .map(|(admitted, replaced, _)| (admitted.epoch, replaced.is_some()))
    });
    let after = client_state(&client);
    assert_eq!(
        (unsent, after),
        (Err(SessionReject::Stale), (before.0, before.1 + 1)),
        "a READY that echoes a sequence above the last CONFIRM's is stale, is counted, and leaves the \
         client as it was"
    );
    let activated = delivered(&pair, &late, |frame| {
        client
            .on_ready(frame)
            .map(|(admitted, replaced, _)| (admitted.epoch, replaced.is_some()))
    });
    assert_eq!(
        (activated, client.view(PEER).active.map(|(epoch, _)| epoch)),
        (Ok((challenge.epoch, false)), Some(challenge.epoch)),
        "the READY that echoes the last CONFIRM activates the session"
    );
    let active = client_state(&client);
    for ready in [&early, &late] {
        let again = delivered(&pair, ready, |frame| {
            client
                .on_ready(frame)
                .map(|(admitted, replaced, _)| (admitted.epoch, replaced.is_some()))
        });
        assert_eq!(
            (again, client_state(&client)),
            (Ok((challenge.epoch, false)), active),
            "a READY naming the active session returns it with nothing replaced, whatever it echoes"
        );
    }
}

/// The control: the same exchange with only the replies that echo the last frame delivered. The client
/// counts no stale reply and holds the session the owner activated.
#[test]
fn the_replies_that_echo_the_last_frames_reach_the_session() {
    let pair = rings();
    let mut owner = sessions(Role::Owner, OWNER_NONCE, 1);
    let mut client = sessions(Role::Client, CLIENT_NONCE, 1);
    let _first = client.hello(PEER).unwrap();
    let second = client.hello(PEER).unwrap();
    let challenge = delivered(&pair, &second, |frame| owner.on_hello(frame)).unwrap();
    let _confirm = delivered(&pair, &challenge, |frame| client.on_challenge(frame)).unwrap();
    let repeated = client.confirm(PEER).unwrap();
    let ready = delivered(&pair, &repeated, |frame| owner.on_confirm(frame))
        .unwrap()
        .ready;
    let activated = delivered(&pair, &ready, |frame| {
        client
            .on_ready(frame)
            .map(|(admitted, replaced, _)| (admitted.epoch, replaced.is_some()))
    });
    assert_eq!(
        (
            activated,
            client.view(PEER).active.map(|(epoch, _)| epoch),
            client.report().stale
        ),
        (Ok((challenge.epoch, false)), Some(challenge.epoch), 0)
    );
}
