//! The request field of the engine client's INVALIDATEs at its last value: the client uses `u64::MAX` once and refuses every later invalidate with a result of its own, which sends nothing and takes nothing of the session.
//!
//! Each case runs a client over a [`Throttled`] end, whose send calls the case limits and counts. It reads the refusal of a client with no session first, at the field's last value, and then, under an active session, sets the request field that the client's last invalidate call took one below `u64::MAX`, so the next offer is the final one.

use super::*;
use crate::net::client::PutRefused;

/// The key every invalidate of these cases names.
const NAMED: [u8; 32] = [7; 32];

/// The final offer and the calls behind it. The offer that takes `u64::MAX` is one send call and returns that number where the transport takes its frame, and `RequestPressure` where the transport takes none, `taken` saying which. Either way the number is used: the next call, with the transport ready, is refused `RequestNumbersSpent` and reaches no send call. The one INVALIDATE on the link is the frame the transport took, with `u64::MAX` as its request field under the final offer's send sequence. The refusals that stand come ahead of the count, the first and the last of them read here: a client at the count's last value with no session reads `NoSession`, and a call whose interval is reversed reads `Interval`. The session's send sequence stands one draw behind the final offer's, so no refused call took one. A later session leaves the count where it stood: the first invalidate under it is refused alike, with no send call.
fn the_last_request_number_is_used_once(taken: bool) {
    let (pool, releases) = (receive_pool(), releases());
    let (client_end, mut owner_end, net) = network(64, 8384, 41, [Faults::default(); 2]);
    let mut owner = Owner::new(vec![]);
    let (transport, limits) = Throttled::new(client_end);
    let mut client = client(&pool, &releases, transport);
    client.seed_invalidate_request(u64::MAX);
    assert_eq!(
        client.invalidate(NAMED, 3, 5),
        Err(PutRefused::NoSession),
        "a client with no session reads so whatever its count"
    );
    client.session(0);
    let turn = drive(
        &mut client,
        &mut owner,
        &mut owner_end,
        &net,
        0,
        1_000,
        active,
    );
    assert!(active(&mut client), "premise: the session is active");
    let calls = || limits.offered.borrow().len();
    client.seed_invalidate_request(u64::MAX - 1);
    // The final offer takes the send sequence behind this draw.
    let drawn = client.sessions_mut().take_sequence(PeerId(0)).unwrap();
    let offered = calls();
    limits.per_call.set(if taken { usize::MAX } else { 0 });
    let last = client.invalidate(NAMED, 3, 5);
    limits.per_call.set(usize::MAX);
    let used = if taken {
        Ok(u64::MAX)
    } else {
        Err(PutRefused::RequestPressure)
    };
    assert_eq!(last, used, "the final offer's result");
    assert_eq!(calls(), offered + 1, "the final offer is one send call");

    let spent = Err(PutRefused::RequestNumbersSpent);
    let again = client.invalidate(NAMED, 3, 5);
    assert_eq!(again, spent, "the last number is used once");
    assert_eq!(
        client.invalidate(NAMED, 5, 3),
        Err(PutRefused::Interval),
        "the refusals that stand come ahead of the count"
    );
    assert_eq!(calls(), offered + 1, "a refused call reaches no send call");
    // What stands on the link toward the owner: the frame the transport took, and none where it took none.
    let mut in_flight = sent_frames(&net);
    in_flight.retain(|frame| frame.0 == Kind::Invalidate);
    let carried = [(Kind::Invalidate, u64::MAX, drawn + 1)];
    assert_eq!(
        in_flight,
        carried[..usize::from(taken)],
        "the one INVALIDATE carries the last number under the final offer's send sequence"
    );
    assert_eq!(
        client.sessions_mut().take_sequence(PeerId(0)),
        Ok(drawn + 2),
        "the final offer took one send sequence and the refused calls none"
    );

    let earlier = client.session_epoch();
    client.session(turn * 100);
    drive(
        &mut client,
        &mut owner,
        &mut owner_end,
        &net,
        turn,
        1_000,
        active,
    );
    assert!(
        active(&mut client) && client.session_epoch() != earlier,
        "premise: a later session is active"
    );
    let offered = calls();
    let later = client.invalidate(NAMED, 3, 5);
    assert_eq!(later, spent, "no session restores the count");
    assert_eq!(calls(), offered, "the later session's call sends nothing");
}

/// The transport refuses the frame of the final offer with a count of zero: the offer reads `RequestPressure` behind its one send call, and the number it carried is used all the same.
#[test]
fn a_final_offer_the_transport_refused_uses_the_last_request_number() {
    the_last_request_number_is_used_once(false);
}

/// The transport takes the frame of the final offer: the call returns `u64::MAX`, and the next one is refused with nothing sent.
#[test]
fn a_final_offer_the_transport_took_returns_the_last_request_number() {
    the_last_request_number_is_used_once(true);
}
