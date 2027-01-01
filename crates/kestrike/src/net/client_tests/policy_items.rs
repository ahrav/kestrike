//! The two items of the engine's client that the request driver's session policy calls, each at the edges of its stated contract: `Client::first_taken`, which answers only for a GET that is decided and has not retired, and `Client::abandon_opening`, which ends a pending opening and leaves every other client as it is, so that no reply of the ended opening reopens or completes it.
//!
//! Each case runs a client against the test owner over the simulated link, 100 microseconds a turn. An owner that is `silent` takes no turn, so what the client sends waits at its address. The case of the refused HELLO runs no owner: the client's own end refuses its one send.

use super::*;
use crate::net::rules::{Chain, Effect, MANIFEST, Rule, Selector};

/// The first GET frames a send call took over the client's life.
fn first_sends<'m, D: Datagrams<'m>>(client: &Client<'m, D>) -> u64 {
    client.fetch_report().first_sends.iter().sum()
}

/// `first_taken` answers `None` for a GET that is not decided, whether or not a send call took its first frame, the request's own bit once the GET is decided, and `None` again once the GET retired. One GET is cancelled before any poll offered its frame: it reads `Some(false)`, and the client's count of first frames taken stands at zero. A second GET's first frame is taken by the transport, which the count shows, and it reads `None` until its cancel decides it and `Some(true)` from there. Both read `None` once retired.
#[test]
fn first_taken_answers_only_for_a_decided_get_that_has_not_retired() {
    let (pool, releases) = (receive_pool(), releases());
    let (client_end, mut owner_end, net) = network(64, 8400, 31, [Faults::default(); 2]);
    let mut owner = Owner::new(vec![]);
    let mut client = client(&pool, &releases, client_end);
    client.session(0);
    let mut turn = drive(
        &mut client,
        &mut owner,
        &mut owner_end,
        &net,
        0,
        1_000,
        active,
    );
    assert!(active(&mut client), "premise: the session is active");
    owner.silent = true;
    let now = turn * 100;
    let unsent = client.get([1; 32], 0, 1 << 20, now, 1_000_000).unwrap();
    let waiting = (client.first_taken(unsent), first_sends(&client));
    client.cancel(unsent);
    let cancelled_unsent = client.first_taken(unsent);
    let sent = client.get([2; 32], 0, 1 << 20, now, 1_000_000).unwrap();
    // One poll hands the second GET's first frame to the transport.
    turn = drive(
        &mut client,
        &mut owner,
        &mut owner_end,
        &net,
        turn,
        1,
        |_| false,
    );
    let flying = (client.first_taken(sent), first_sends(&client));
    let before_us = (client.first_taken_us(unsent), client.first_taken_us(sent));
    turn = drive(
        &mut client,
        &mut owner,
        &mut owner_end,
        &net,
        turn,
        40,
        |_| false,
    );
    let resent = client.fetch_report().gets_per_datagram[0];
    client.cancel(sent);
    let cancelled_sent = client.first_taken(sent);
    let taken_us = (client.first_taken_us(unsent), client.first_taken_us(sent));
    // The first GET is decided and not retired, so it still answers, and by its own bit.
    let unsent_behind = client.first_taken(unsent);
    assert_eq!(
        (waiting, cancelled_unsent),
        ((None, 0), Some(false)),
        "a GET no send call took a frame of: undecided, then cancelled"
    );
    assert_eq!(
        (flying, cancelled_sent, unsent_behind),
        ((None, 1), Some(true), Some(false)),
        "a GET whose first frame the transport took: undecided, then cancelled, beside the unsent GET's own bit"
    );
    assert_eq!(
        (before_us, resent, taken_us),
        ((None, None), 2, (None, Some(now))),
        "the time of the first take: undecided, then cancelled behind a resend 30 turns later"
    );
    // The second GET's CANCEL leaves, and both requests retire.
    drive(
        &mut client,
        &mut owner,
        &mut owner_end,
        &net,
        turn,
        2,
        |_| false,
    );
    assert!(
        client.retire(unsent) && client.retire(sent),
        "premise: both GETs retire"
    );
    assert_eq!(
        (client.first_taken(unsent), client.first_taken(sent)),
        (None, None),
        "a retired GET"
    );
    assert_eq!(client.first_taken_us(sent), None, "a retired GET's time");
}

/// `abandon_opening` ends a pending opening and leaves a client with none pending as it is. A client that never opened stays `Idle`. An opening whose HELLO waits at a silent owner's address ends `Failed` at the call, a second call changes nothing, and the owner's CHALLENGE to that HELLO reopens nothing. The next `session` starts a handshake of its own, which completes. On the active client the call changes neither the state nor the session, and a GET under that session completes.
#[test]
fn abandon_opening_ends_a_pending_opening_and_leaves_every_other_client_as_it_is() {
    let (pool, releases) = (receive_pool(), releases());
    let (client_end, mut owner_end, net) = network(64, 8400, 32, [Faults::default(); 2]);
    let mut owner = Owner::new(vec![([1; 32], object(5_000, 8))]);
    let mut client = client(&pool, &releases, client_end);
    client.abandon_opening();
    assert_eq!(
        client.state(),
        SessionState::Idle,
        "a client that never opened is left idle"
    );
    owner.silent = true;
    client.session(0);
    let mut turn = drive(&mut client, &mut owner, &mut owner_end, &net, 0, 3, |_| {
        false
    });
    assert_eq!(
        (client.state(), net.borrow().pending(1)),
        (SessionState::Opening, 1),
        "premise: an opening is pending, its HELLO at the owner's address"
    );
    client.abandon_opening();
    let ended = client.state();
    let before = client.sessions_mut().view(PeerId(0));
    client.abandon_opening();
    assert_eq!(
        (ended, client.state()),
        (SessionState::Failed, SessionState::Failed),
        "a pending opening ends failed, and a failed client is left as it is"
    );
    assert_eq!(
        client.sessions_mut().view(PeerId(0)),
        before,
        "a call on a failed client draws no bootstrap sequence and leaves the session table as it was"
    );
    owner.silent = false;
    turn = drive(
        &mut client,
        &mut owner,
        &mut owner_end,
        &net,
        turn,
        20,
        |_| false,
    );
    assert_eq!(
        client.state(),
        SessionState::Failed,
        "no reply to a frame of the abandoned opening reopens it"
    );
    client.session(turn * 100);
    turn = drive(
        &mut client,
        &mut owner,
        &mut owner_end,
        &net,
        turn,
        1_000,
        active,
    );
    assert!(active(&mut client), "the next opening completes");
    let epoch = client.session_epoch();
    client.abandon_opening();
    assert_eq!(
        (client.state(), client.session_epoch()),
        (SessionState::Active, epoch),
        "an active client with no opening pending is left as it is"
    );
    let id = (client.get([1; 32], 0, 1 << 20, turn * 100, 1_000_000)).expect("the session admits");
    drive(
        &mut client,
        &mut owner,
        &mut owner_end,
        &net,
        turn,
        1_000,
        |client| client.outcome(id).is_some(),
    );
    assert_eq!(
        client.outcome(id),
        Some(Outcome::Complete),
        "the session serves behind the call"
    );
}

/// A READY of an abandoned opening completes nothing. The opening reaches its CONFIRM phase: the owner activates on the first CONFIRM, and the link holds each READY 200 turns, so the client repeats the CONFIRM once. `abandon_opening` then ends the opening, which drops the pending handshake. The READY to the first CONFIRM and the READY to its repeat are read behind the call, and each names a handshake the client no longer holds: the state stays `Failed`, no session stands, each READY is a counted mismatch, and neither the stale count nor the activations move.
#[test]
fn a_ready_of_an_abandoned_opening_is_a_counted_mismatch_and_completes_nothing() {
    const HELD: u64 = 200;
    let (pool, releases) = (receive_pool(), releases());
    let (client_end, mut owner_end, net) = network(64, 8400, 33, [Faults::default(); 2]);
    let held = Rule::new(Selector::Kind(Kind::Ready), Effect::Delay(HELD));
    let chain = Chain::new(vec![held], &[], &MANIFEST).expect("a chain within the manifest");
    net.borrow_mut().set_rules(chain);
    let mut owner = Owner::new(vec![]);
    let mut client = client(&pool, &releases, client_end);
    client.session(0);
    let turn = drive(
        &mut client,
        &mut owner,
        &mut owner_end,
        &net,
        0,
        HELD,
        |client| client.sessions_mut().view(PeerId(0)).confirm_repeats == 1,
    );
    let pending = client.sessions_mut().view(PeerId(0));
    assert_eq!(
        (
            client.state(),
            pending.pending.is_some(),
            pending.confirm_repeats,
            owner.sessions.report().activations
        ),
        (SessionState::Opening, true, 1, 1),
        "premise: the opening stands in its CONFIRM phase behind one repeat, and the owner activated on the first CONFIRM"
    );
    client.abandon_opening();
    let before = client.session_report();
    assert_eq!(
        (
            client.state(),
            client.sessions_mut().view(PeerId(0)).pending
        ),
        (SessionState::Failed, None),
        "the call ends the opening and drops its pending handshake"
    );
    drive(
        &mut client,
        &mut owner,
        &mut owner_end,
        &net,
        turn,
        2 * HELD,
        |_| false,
    );
    let counted = crate::net::session::SessionReport {
        mismatched: before.mismatched + 2,
        ..before
    };
    assert_eq!(
        (
            client.state(),
            client.session_epoch(),
            client.session_report()
        ),
        (SessionState::Failed, None, counted),
        "each READY of the abandoned opening is a counted mismatch, and no session stands"
    );
}

/// A client with nothing due names no wake for a send that the transport refused. The client's end refuses the opening's HELLO as recovery due: the HELLO stays pending, and the client names the time at which the refused frame is retried at the latest, one bootstrap retry out. `abandon_opening` then discards the HELLO. No frame is due and no timer stands, so `next_deadline_us` answers `None`: only a call of its caller can give the client work.
///
/// The case rejects a client that keeps the refusal's retry time behind the frame it was set for: it names a wake one bootstrap retry out, at which it has nothing to send.
#[test]
fn an_abandoned_opening_whose_hello_was_refused_as_recovery_due_names_no_wake() {
    let (pool, releases) = (receive_pool(), releases());
    let (client_end, _owner_end, net) = network(64, 8400, 34, [Faults::default(); 2]);
    let (transport, limits) = Throttled::new(client_end);
    let mut client = client(&pool, &releases, transport);
    client.session(0);
    limits.due_after.set(Some(0));
    let report = client.poll(0);
    assert_eq!(
        (
            report.sent,
            report.blocked,
            report.failed,
            client.next_deadline_us()
        ),
        (0, true, None, Some(CONFIG.bootstrap_retry_us)),
        "premise: the transport refused the HELLO, which waits one bootstrap retry at the latest"
    );
    client.abandon_opening();
    assert_eq!(
        (client.state(), net.borrow().pending(1)),
        (SessionState::Failed, 0),
        "premise: the opening ended with its HELLO unsent"
    );
    assert_eq!(
        client.next_deadline_us(),
        None,
        "the refused HELLO is gone and nothing is due, so no wake stands"
    );
}
