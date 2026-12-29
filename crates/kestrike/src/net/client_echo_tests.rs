//! On a client, a CHALLENGE is taken only when the client's last bootstrap frame is a HELLO and the CHALLENGE
//! echoes that frame's sequence, and a READY that names the pending handshake activates it only when it
//! echoes a sequence from that handshake's first CONFIRM through the last bootstrap sequence sent: any CONFIRM
//! of the handshake, one the client has since repeated among them. A CHALLENGE to any HELLO but the last one
//! sent is `Stale`, and so is one to the last HELLO once a CONFIRM follows it, and one that echoes the
//! client's last bootstrap frame where that frame is a CONFIRM, ahead of the CONFIRM's READY and behind the
//! activation alike. A READY of the pending handshake is `Stale` where it echoes zero, a sequence below its
//! first CONFIRM's or one above the last sequence sent. A READY that names neither the pending handshake nor
//! the active session is a `Mismatch`, whatever it echoes, and so is a READY that names the pending handshake
//! with other caps: the handshake and the caps are matched ahead of the echo.
//!
//! Each test runs an owner table and a client table over authenticated bootstrap frames:
//! `net::auth_tests::delivered` seals each frame under its sender's ring and hands the receiver's
//! authenticated view of it to the far end. The client sends more frames than it has answers for: a second HELLO
//! after the first, and repeated CONFIRMs after the first. Each owner reply carries the bootstrap
//! sequence of the frame it answers, which the tests check first. A CHALLENGE that echoes a CONFIRM is a frame
//! no conforming owner sends: the tests make it from the owner's CHALLENGE, under the next epoch and with the
//! CONFIRM's sequence, and seal it as they seal the owner's frames. A reply that is `Stale` or a `Mismatch` is
//! counted in the client's report and leaves the client's pending handshake, its active session and its
//! bootstrap count as they were. A READY that names the already active session returns that session with
//! nothing replaced, whichever CONFIRM it echoes.
//!
//! The control delivers only the replies that echo the last frame and reaches the same session.

use super::auth::{KeyEntry, KeyRing};
use super::auth_tests::{CLIENT, CLIENT_NONCE, KEY, OWNER_NONCE, delivered, sessions};
use super::datagram::PeerId;
use super::frame::Kind;
use super::session::{
    Bootstrap, CONFIRM_REPEATS, Caps, Role, SessionReject, SessionReport, Sessions,
};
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

/// A CHALLENGE that echoes the client's last bootstrap frame is stale where that frame is a CONFIRM, ahead of
/// the CONFIRM's READY. The client holds a pending handshake and has repeated its CONFIRM once, so the repeat
/// is the last frame it drew. The CHALLENGE names the next epoch and echoes the repeat's sequence: it is
/// refused as `Stale`, counted, and leaves the pending handshake, the bootstrap count and the repeat as they
/// were, so the READY to the first CONFIRM then activates the handshake that stood.
#[test]
fn a_challenge_that_echoes_a_confirm_ahead_of_its_ready_is_stale_and_changes_nothing() {
    let pair = rings();
    let mut owner = sessions(Role::Owner, OWNER_NONCE, 1);
    let mut client = sessions(Role::Client, CLIENT_NONCE, 1);
    let hello = client.hello(PEER).unwrap();
    let challenge = delivered(&pair, &hello, |frame| owner.on_hello(frame)).unwrap();
    let first = delivered(&pair, &challenge, |frame| client.on_challenge(frame)).unwrap();
    let ready = delivered(&pair, &first, |frame| owner.on_confirm(frame))
        .unwrap()
        .ready;
    let repeated = client.confirm(PEER).unwrap();
    let held = client.view(PEER);
    assert_eq!(
        (
            held.pending.map(|(epoch, _)| epoch),
            held.active,
            held.bootstrap_sent,
            held.confirm_repeats
        ),
        (Some(challenge.epoch), None, repeated.sequence, 1),
        "premise: the handshake stands pending behind one repeat of its CONFIRM, the client's last \
         bootstrap frame"
    );
    let echoing = Bootstrap {
        epoch: challenge.epoch + 1,
        sequence: repeated.sequence,
        ..challenge
    };
    refused_as_stale(
        &pair,
        &mut client,
        &echoing,
        "that echoes the last CONFIRM of the pending handshake",
    );
    let activated = delivered(&pair, &ready, |frame| {
        client
            .on_ready(frame)
            .map(|(admitted, replaced, _)| (admitted.epoch, replaced.is_some()))
    });
    assert_eq!(
        (activated, client.report().activations),
        (Ok((challenge.epoch, false)), 1),
        "the READY to the first CONFIRM activates the handshake that stood"
    );
}

/// The same CHALLENGE behind the activation. No handshake is pending there, and the client's last bootstrap
/// frame is still the CONFIRM whose READY activated the session, so the kind of that frame alone decides: the
/// CHALLENGE that echoes the CONFIRM's sequence under the next epoch is refused as `Stale`, counted, and
/// leaves the active session and the bootstrap count as they were. A second copy of the handshake's own
/// CHALLENGE, which echoes the last HELLO from behind the CONFIRM, is stale there as well. Once the session's
/// send sequence is spent the table holds neither a session nor a handshake, the client's last bootstrap
/// frame is still the CONFIRM, and the CHALLENGE that echoes it is refused again.
#[test]
fn a_challenge_that_echoes_a_confirm_behind_the_activation_is_stale_and_changes_nothing() {
    let pair = rings();
    let mut owner = sessions(Role::Owner, OWNER_NONCE, 1);
    let mut client = sessions(Role::Client, CLIENT_NONCE, 1);
    let hello = client.hello(PEER).unwrap();
    let challenge = delivered(&pair, &hello, |frame| owner.on_hello(frame)).unwrap();
    let confirm = delivered(&pair, &challenge, |frame| client.on_challenge(frame)).unwrap();
    let ready = delivered(&pair, &confirm, |frame| owner.on_confirm(frame))
        .unwrap()
        .ready;
    delivered(&pair, &ready, |frame| client.on_ready(frame)).unwrap();
    let held = client.view(PEER);
    assert_eq!(
        (
            held.pending,
            held.active.map(|(epoch, _)| epoch),
            held.bootstrap_sent
        ),
        (None, Some(challenge.epoch), confirm.sequence),
        "premise: the session is active, no handshake is pending, and the CONFIRM is the client's last \
         bootstrap frame"
    );
    refused_as_stale(
        &pair,
        &mut client,
        &challenge,
        "that echoes the last HELLO from behind the CONFIRM",
    );
    let echoing = Bootstrap {
        epoch: challenge.epoch + 1,
        sequence: confirm.sequence,
        ..challenge
    };
    refused_as_stale(
        &pair,
        &mut client,
        &echoing,
        "that echoes the CONFIRM of the active session",
    );
    client.set_send(PEER, u64::MAX);
    let spent = client.next_sequence(PEER);
    let ended = client.view(PEER);
    assert_eq!(
        (spent, ended.pending, ended.active, ended.bootstrap_sent),
        (Err(SessionReject::Exhausted), None, None, confirm.sequence),
        "premise: the spent send sequence ended the session, and the CONFIRM is still the client's last \
         bootstrap frame"
    );
    refused_as_stale(
        &pair,
        &mut client,
        &echoing,
        "that echoes the CONFIRM of a session whose send sequence was spent",
    );
}

/// Delivers `challenge` to `client` and requires that it is refused as `Stale`, counted as one, and leaves
/// the client's handshakes, its bootstrap count, its CONFIRM repeats and every other count of its report as
/// they were.
fn refused_as_stale(
    pair: &(KeyRing, KeyRing),
    client: &mut Sessions,
    challenge: &Bootstrap,
    of: &str,
) {
    let before = (client.view(PEER), client.report());
    let refused = delivered(pair, challenge, |frame| client.on_challenge(frame));
    let counted = SessionReport {
        stale: before.1.stale + 1,
        ..before.1
    };
    assert_eq!(
        (refused, client.view(PEER), client.report()),
        (Err(SessionReject::Stale), before.0, counted),
        "a CHALLENGE {of} is stale, is counted, and leaves the client as it was"
    );
}

/// A READY that answers the first CONFIRM of the pending handshake activates the session behind one repeat of
/// that CONFIRM and behind two, and activates it once: the READY that answers the last repeat then names the
/// active session and returns it with nothing replaced, as each copy after it does, whichever CONFIRM it
/// echoes. While the handshake stands pending, a READY that names it and echoes a sequence outside its
/// CONFIRMs is stale, is counted and changes nothing: the sequence after the last CONFIRM's, the HELLO's
/// sequence, which stands one below the first CONFIRM's, and zero.
#[test]
fn a_ready_to_an_earlier_confirm_of_the_pending_handshake_activates_it_once() {
    for repeats in 1..=CONFIRM_REPEATS {
        a_ready_to_the_first_confirm_behind(repeats);
    }
}

/// The exchange of [`a_ready_to_an_earlier_confirm_of_the_pending_handshake_activates_it_once`] for a first
/// CONFIRM that the client repeated `repeats` times before it read a READY.
fn a_ready_to_the_first_confirm_behind(repeats: u32) {
    let pair = rings();
    let mut owner = sessions(Role::Owner, OWNER_NONCE, 1);
    let mut client = sessions(Role::Client, CLIENT_NONCE, 1);
    let hello = client.hello(PEER).unwrap();
    let challenge = delivered(&pair, &hello, |frame| owner.on_hello(frame)).unwrap();
    let first = delivered(&pair, &challenge, |frame| client.on_challenge(frame)).unwrap();
    let early = delivered(&pair, &first, |frame| owner.on_confirm(frame))
        .unwrap()
        .ready;
    let (mut repeated, mut late) = (first, early);
    for _ in 0..repeats {
        repeated = client.confirm(PEER).unwrap();
        late = delivered(&pair, &repeated, |frame| owner.on_confirm(frame))
            .unwrap()
            .ready;
    }
    assert!(
        first.sequence != 0 && first.sequence < repeated.sequence,
        "premise: the repeated CONFIRM has a later bootstrap sequence"
    );
    assert_eq!(
        (early.kind, early.sequence, late.kind, late.sequence),
        (Kind::Ready, first.sequence, Kind::Ready, repeated.sequence),
        "premise: each READY echoes the CONFIRM it answers"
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
    assert_eq!(
        (before.0.pending.map(|(epoch, _)| epoch), before.0.active),
        (Some(challenge.epoch), None)
    );
    assert_eq!(
        hello.sequence + 1,
        first.sequence,
        "premise: the HELLO's sequence stands one below the first CONFIRM's"
    );
    for below in [hello.sequence, 0] {
        let under = Bootstrap {
            sequence: below,
            ..late
        };
        let before = client_state(&client);
        let refused = delivered(&pair, &under, |frame| {
            client
                .on_ready(frame)
                .map(|(admitted, replaced, _)| (admitted.epoch, replaced.is_some()))
        });
        assert_eq!(
            (refused, client_state(&client)),
            (Err(SessionReject::Stale), (before.0, before.1 + 1)),
            "a READY that echoes sequence {below}, below the first CONFIRM's, is stale, is counted, and \
             leaves the client as it was"
        );
    }
    let before = client_state(&client);
    let taken = delivered(&pair, &early, |frame| {
        client
            .on_ready(frame)
            .map(|(admitted, replaced, _)| (admitted.epoch, replaced.is_some()))
    });
    let after = client_state(&client);
    assert_eq!(
        (
            taken,
            after.0.active.map(|(epoch, _)| epoch),
            after.0.pending,
            after.1
        ),
        (
            Ok((challenge.epoch, false)),
            Some(challenge.epoch),
            None,
            before.1
        ),
        "a READY to the first CONFIRM activates the session behind {repeats} repeats of it and counts no \
         stale reply"
    );
    let activated = delivered(&pair, &late, |frame| {
        client
            .on_ready(frame)
            .map(|(admitted, replaced, _)| (admitted.epoch, replaced.is_some()))
    });
    assert_eq!(
        (activated, client.view(PEER).active.map(|(epoch, _)| epoch)),
        (Ok((challenge.epoch, false)), Some(challenge.epoch)),
        "the READY to the last CONFIRM, read behind the READY that activated the session, returns the \
         standing session"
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
    assert_eq!(
        client.report().activations,
        1,
        "the client activated the session once, behind {repeats} repeats of its first CONFIRM"
    );
}

/// A READY to each CONFIRM of the pending handshake activates it, whichever CONFIRM it answers. Behind one
/// repeat and behind two, the READY to the first CONFIRM, the READY to the last repeat and, behind two, the
/// READY to the repeat between them is each delivered as the first READY the client reads: it activates the
/// session once and counts no stale reply.
#[test]
fn a_ready_to_each_confirm_of_the_pending_handshake_activates_it() {
    for repeats in 1..=CONFIRM_REPEATS {
        for answered in 0..=repeats {
            let pair = rings();
            let mut owner = sessions(Role::Owner, OWNER_NONCE, 1);
            let mut client = sessions(Role::Client, CLIENT_NONCE, 1);
            let hello = client.hello(PEER).unwrap();
            let challenge = delivered(&pair, &hello, |frame| owner.on_hello(frame)).unwrap();
            let first = delivered(&pair, &challenge, |frame| client.on_challenge(frame)).unwrap();
            let mut confirms = vec![first];
            for _ in 0..repeats {
                confirms.push(client.confirm(PEER).unwrap());
            }
            let confirm = confirms[answered as usize];
            let ready = delivered(&pair, &confirm, |frame| owner.on_confirm(frame))
                .unwrap()
                .ready;
            let before = client_state(&client);
            let taken = delivered(&pair, &ready, |frame| {
                client
                    .on_ready(frame)
                    .map(|(admitted, replaced, _)| (admitted.epoch, replaced.is_some()))
            });
            let after = client_state(&client);
            assert_eq!(
                (
                    ready.sequence,
                    taken,
                    after.0.active.map(|(epoch, _)| epoch),
                    after.0.pending,
                    after.1,
                    client.report().activations
                ),
                (
                    first.sequence + u64::from(answered),
                    Ok((challenge.epoch, false)),
                    Some(challenge.epoch),
                    None,
                    before.1,
                    1
                ),
                "behind {repeats} repeats the READY to CONFIRM {answered} of the handshake activates it"
            );
        }
    }
}

/// A READY of a handshake the client no longer holds pending revives nothing, whichever CONFIRM it echoes.
/// The HELLO a client sends behind a handshake's spent CONFIRM repeats drops the pending handshake, as the
/// draw that abandons an opening does. The READYs that answer the dropped handshake's first CONFIRM and its
/// last repeat then name neither a pending handshake nor an active session: each is a `Mismatch`, is counted
/// and leaves the client as it was. Behind the CHALLENGE to that HELLO the same READYs name another handshake
/// than the pending one and are refused alike, also with their echo set to the pending handshake's CONFIRM,
/// and so is a READY of the pending handshake's CONFIRM under another epoch, another owner boot or another
/// client boot, each with the echo of a CONFIRM the client has since repeated. A READY of the pending
/// handshake that echoes the HELLO behind it, one below its one CONFIRM where that CONFIRM's sequence is
/// above 2, is stale. The READY that answers the pending handshake's first CONFIRM then activates it behind
/// the repeat.
#[test]
fn a_ready_of_a_dropped_or_another_handshake_is_a_mismatch_whatever_it_echoes() {
    let pair = rings();
    let mut owner = sessions(Role::Owner, OWNER_NONCE, 1);
    let mut client = sessions(Role::Client, CLIENT_NONCE, 1);
    let hello = client.hello(PEER).unwrap();
    let challenge = delivered(&pair, &hello, |frame| owner.on_hello(frame)).unwrap();
    let first = delivered(&pair, &challenge, |frame| client.on_challenge(frame)).unwrap();
    let early = delivered(&pair, &first, |frame| owner.on_confirm(frame))
        .unwrap()
        .ready;
    let mut late = early;
    for _ in 0..CONFIRM_REPEATS {
        let repeated = client.confirm(PEER).unwrap();
        late = delivered(&pair, &repeated, |frame| owner.on_confirm(frame))
            .unwrap()
            .ready;
    }
    assert_eq!(
        client.confirm(PEER).err(),
        Some(SessionReject::Mismatch),
        "premise: the handshake's CONFIRM repeats are spent"
    );
    let restart = client.hello(PEER).unwrap();
    assert_eq!(
        (early.epoch, late.epoch, client.view(PEER).pending),
        (challenge.epoch, challenge.epoch, None),
        "premise: both READYs name the handshake that the HELLO behind its spent repeats dropped"
    );
    let mismatch = |client: &mut Sessions, ready: &Bootstrap, of: &str| {
        refused_as_a_mismatch(&pair, client, ready, of);
    };
    for ready in [&early, &late] {
        mismatch(&mut client, ready, "a handshake that a later HELLO dropped");
    }
    let second = delivered(&pair, &restart, |frame| owner.on_hello(frame)).unwrap();
    let confirm = delivered(&pair, &second, |frame| client.on_challenge(frame)).unwrap();
    let answer = delivered(&pair, &confirm, |frame| owner.on_confirm(frame))
        .unwrap()
        .ready;
    assert!(
        second.epoch != challenge.epoch && answer.sequence == confirm.sequence,
        "premise: the second handshake has an epoch of its own, and its READY echoes its CONFIRM"
    );
    for ready in [&early, &late] {
        mismatch(&mut client, ready, "an earlier opening's handshake");
        let echoing = Bootstrap {
            sequence: confirm.sequence,
            ..*ready
        };
        mismatch(
            &mut client,
            &echoing,
            "an earlier opening's handshake that echoes the pending handshake's CONFIRM",
        );
    }
    let below = Bootstrap {
        sequence: restart.sequence,
        ..answer
    };
    let before = client_state(&client);
    let refused = delivered(&pair, &below, |frame| {
        client
            .on_ready(frame)
            .map(|(admitted, replaced, _)| (admitted.epoch, replaced.is_some()))
    });
    assert!(
        restart.sequence > 1 && restart.sequence + 1 == confirm.sequence,
        "premise: the HELLO behind the pending handshake bears a sequence above 1, one below its CONFIRM's"
    );
    assert_eq!(
        (refused, client_state(&client)),
        (Err(SessionReject::Stale), (before.0, before.1 + 1)),
        "a READY of the pending handshake that echoes the HELLO behind it is stale, is counted, and \
         leaves the client as it was"
    );
    let repeated = client.confirm(PEER).unwrap();
    assert_eq!(
        repeated.sequence,
        answer.sequence + 1,
        "premise: the READY in hand echoes a CONFIRM the client has since repeated"
    );
    let other_epoch = Bootstrap {
        epoch: answer.epoch + 1,
        ..answer
    };
    mismatch(
        &mut client,
        &other_epoch,
        "the pending handshake's CONFIRM under another epoch",
    );
    let other_boot = Bootstrap {
        owner_nonce: [0x0B; 16],
        ..answer
    };
    mismatch(
        &mut client,
        &other_boot,
        "the pending handshake's CONFIRM under another owner boot",
    );
    let other_client = Bootstrap {
        client_nonce: [0x0D; 16],
        ..answer
    };
    mismatch(
        &mut client,
        &other_client,
        "the pending handshake's CONFIRM under another client boot",
    );
    let activated = delivered(&pair, &answer, |frame| {
        client
            .on_ready(frame)
            .map(|(admitted, replaced, _)| (admitted.epoch, replaced.is_some()))
    });
    assert_eq!(
        (activated, client.view(PEER).active.map(|(epoch, _)| epoch)),
        (Ok((second.epoch, false)), Some(second.epoch)),
        "the READY that answers the pending handshake's first CONFIRM activates it behind the repeat"
    );
}

/// Delivers `ready` to `client` and requires that it is refused as a `Mismatch`, counted as one, and leaves
/// the client's handshakes, its bootstrap count and every other count of its report as they were.
fn refused_as_a_mismatch(
    pair: &(KeyRing, KeyRing),
    client: &mut Sessions,
    ready: &Bootstrap,
    of: &str,
) {
    let before = (client.view(PEER), client.report());
    let refused = delivered(pair, ready, |frame| {
        client
            .on_ready(frame)
            .map(|(admitted, replaced, _)| (admitted.epoch, replaced.is_some()))
    });
    let counted = SessionReport {
        mismatched: before.1.mismatched + 1,
        ..before.1
    };
    assert_eq!(
        (refused, client.view(PEER), client.report()),
        (Err(SessionReject::Mismatch), before.0, counted),
        "a READY of {of} is a mismatch, is counted, and leaves the client as it was"
    );
}

/// A READY of the pending handshake with other caps is a `Mismatch`, whatever it echoes: the caps are matched
/// ahead of the echo. The READY names the pending handshake by its epoch and both nonces and carries one slot
/// fewer than the handshake's caps. With the echo of the handshake's first CONFIRM, which the client has
/// since repeated, with the echo of that repeat, both inside the sequences a READY may echo, and with the
/// sequence above them, it is refused as a `Mismatch` and counted as one, and the stale count does not move.
/// The READY to the first CONFIRM with the handshake's caps then activates it.
#[test]
fn a_ready_of_the_pending_handshake_with_other_caps_is_a_mismatch_whatever_it_echoes() {
    let pair = rings();
    let mut owner = sessions(Role::Owner, OWNER_NONCE, 1);
    let mut client = sessions(Role::Client, CLIENT_NONCE, 1);
    let hello = client.hello(PEER).unwrap();
    let challenge = delivered(&pair, &hello, |frame| owner.on_hello(frame)).unwrap();
    let confirm = delivered(&pair, &challenge, |frame| client.on_challenge(frame)).unwrap();
    let answer = delivered(&pair, &confirm, |frame| owner.on_confirm(frame))
        .unwrap()
        .ready;
    let repeated = client.confirm(PEER).unwrap();
    assert_eq!(
        (
            answer.sequence,
            repeated.sequence,
            client.view(PEER).confirm_repeats
        ),
        (confirm.sequence, confirm.sequence + 1, 1),
        "premise: the handshake's CONFIRMs bear two sequences, and the READY in hand echoes the earlier one"
    );
    let other_caps = Caps {
        slots: answer.caps.slots - 1,
        ..answer.caps
    };
    for (sequence, of) in [
        (
            confirm.sequence,
            "the pending handshake with other caps and the echo of its first CONFIRM",
        ),
        (
            repeated.sequence,
            "the pending handshake with other caps and the echo of its last CONFIRM",
        ),
        (
            repeated.sequence + 1,
            "the pending handshake with other caps and an echo above its CONFIRMs",
        ),
    ] {
        let conflicting = Bootstrap {
            caps: other_caps,
            sequence,
            ..answer
        };
        refused_as_a_mismatch(&pair, &mut client, &conflicting, of);
    }
    let activated = delivered(&pair, &answer, |frame| {
        client
            .on_ready(frame)
            .map(|(admitted, replaced, _)| (admitted.epoch, replaced.is_some()))
    });
    assert_eq!(
        (activated, client.view(PEER).active.map(|(epoch, _)| epoch)),
        (Ok((challenge.epoch, false)), Some(challenge.epoch)),
        "the READY to the first CONFIRM with the handshake's caps activates it"
    );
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
