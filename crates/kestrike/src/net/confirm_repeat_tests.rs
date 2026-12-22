//! A client repeats the CONFIRM of one pending handshake at most `CONFIRM_REPEATS` times. Past them `confirm`
//! refuses with `Mismatch` and spends no bootstrap sequence, so the client's next HELLO carries the sequence right
//! after the last repeat's. The repeats belong to the pending handshake: the CHALLENGE that installs the next one
//! gives it its own.
//!
//! The first scenario runs a client table against an owner table with every CONFIRM lost on the way. The client
//! spends the repeats of a first handshake, is refused, restarts with a HELLO, takes the owner's second CHALLENGE and
//! spends the repeats of the second handshake, each a CONFIRM naming the second epoch, and is refused again. The
//! second scenario runs the same handshake with nothing lost: the first CONFIRM's READY activates the client and no
//! repeat is counted. Each frame that crosses is sealed, parsed and authenticated by `net::auth_tests::delivered`.

use super::auth::KeyRing;
use super::auth_tests::{CLIENT_NONCE, OWNER_NONCE, delivered, rings, sessions};
use super::datagram::PeerId;
use super::frame::Kind;
use super::session::{Bootstrap, CONFIRM_REPEATS, Role, SessionReject, Sessions};

const PEER: PeerId = PeerId(0);

/// What a scenario found: `Err` names a premise that did not form, and `Ok` lists each way the client table
/// departed from the property, empty when it held.
type Verdict = Result<Vec<String>, String>;

#[unit_fixture]
/// The far end's answer to bootstrap `step`, whose refusal is a premise that did not form.
fn took<R>(step: &Bootstrap, answer: Result<R, SessionReject>) -> Result<R, String> {
    answer.map_err(|refused| {
        format!(
            "premise: the far end takes the {:?}: {refused:?}",
            step.kind
        )
    })
}

#[unit_fixture]
/// The client's HELLO, the owner's CHALLENGE to it and the CONFIRM the client's `on_challenge` returns.
fn challenged(
    owner: &mut Sessions,
    client: &mut Sessions,
    rings: &(KeyRing, KeyRing),
) -> Result<(Bootstrap, Bootstrap, Bootstrap), String> {
    let hello = client
        .hello(PEER)
        .map_err(|refused| format!("premise: the client sends a HELLO: {refused:?}"))?;
    let challenge = took(
        &hello,
        delivered(rings, &hello, |frame| owner.on_hello(frame)),
    )?;
    let confirm = took(
        &challenge,
        delivered(rings, &challenge, |frame| client.on_challenge(frame)),
    )?;
    if (confirm.kind, confirm.epoch) != (Kind::Confirm, challenge.epoch) {
        return Err(format!(
            "premise: the CHALLENGE of epoch {} is answered by a CONFIRM of its epoch: {confirm:?}",
            challenge.epoch
        ));
    }
    Ok((hello, challenge, confirm))
}

#[unit_fixture]
/// One pending handshake whose CONFIRMs are all lost: the client is challenged, repeats the CONFIRM while the
/// table allows it and asks once more. Returns the handshake's epoch and the sequence of the last bootstrap frame
/// the client sent. `after` is the last sequence an earlier handshake sent before its refusal.
fn spent_handshake(
    which: &str,
    after: Option<u64>,
    owner: &mut Sessions,
    client: &mut Sessions,
    rings: &(KeyRing, KeyRing),
    departures: &mut Vec<String>,
) -> Result<(u64, u64), String> {
    let (hello, challenge, first) = challenged(owner, client, rings)?;
    if let Some(after) = after
        && hello.sequence != after + 1
    {
        departures.push(format!(
            "the HELLO of the {which} handshake carries sequence {}, not {}: the refusal before it spent a sequence",
            hello.sequence,
            after + 1
        ));
    }
    let mut last = first.sequence;
    for repeat in 1..=CONFIRM_REPEATS {
        match client.confirm(PEER) {
            Ok(step) => {
                let expected = Bootstrap {
                    sequence: step.sequence,
                    ..first
                };
                if step != expected {
                    departures.push(format!(
                        "repeat {repeat} of the {which} handshake is {step:?}, not the CONFIRM of epoch {}",
                        challenge.epoch
                    ));
                }
                if step.sequence != last + 1 {
                    departures.push(format!(
                        "repeat {repeat} of the {which} handshake carries sequence {}, not one past {last}",
                        step.sequence
                    ));
                }
                last = step.sequence;
            }
            Err(refused) => departures.push(format!(
                "repeat {repeat} of {CONFIRM_REPEATS} of the {which} handshake is refused: {refused:?}"
            )),
        }
    }
    let sent = client.view(PEER).bootstrap_sent;
    let past = client.confirm(PEER);
    if past != Err(SessionReject::Mismatch) {
        departures.push(format!(
            "past the repeats of the {which} handshake confirm returns {past:?}, not Mismatch"
        ));
    }
    let sent_now = client.view(PEER).bootstrap_sent;
    if sent_now != sent {
        departures.push(format!(
            "the refusal past the repeats of the {which} handshake moves the bootstrap sequence from {sent} to {sent_now}"
        ));
    }
    Ok((challenge.epoch, last))
}

#[unit_fixture]
/// Two pending handshakes in turn, each with every CONFIRM lost, then one more HELLO.
fn two_spent_handshakes() -> Verdict {
    let pair = rings();
    let mut owner = sessions(Role::Owner, OWNER_NONCE, 1);
    let mut client = sessions(Role::Client, CLIENT_NONCE, 1);
    let mut departures = Vec::new();
    let (first_epoch, last) = spent_handshake(
        "first",
        None,
        &mut owner,
        &mut client,
        &pair,
        &mut departures,
    )?;
    let (second_epoch, last) = spent_handshake(
        "second",
        Some(last),
        &mut owner,
        &mut client,
        &pair,
        &mut departures,
    )?;
    if second_epoch == first_epoch {
        return Err(format!(
            "premise: the second CHALLENGE names a new epoch, not {first_epoch} again"
        ));
    }
    let hello = client
        .hello(PEER)
        .map_err(|refused| format!("premise: the client sends a third HELLO: {refused:?}"))?;
    if hello.sequence != last + 1 {
        departures.push(format!(
            "the HELLO after the second handshake carries sequence {}, not {}: the refusal before it spent a sequence",
            hello.sequence,
            last + 1
        ));
    }
    Ok(departures)
}

#[unit_fixture]
/// The same handshake with nothing lost: the owner takes the first CONFIRM and the client takes its READY.
fn handshake_with_nothing_lost() -> Verdict {
    let pair = rings();
    let mut owner = sessions(Role::Owner, OWNER_NONCE, 1);
    let mut client = sessions(Role::Client, CLIENT_NONCE, 1);
    let (_, challenge, confirm) = challenged(&mut owner, &mut client, &pair)?;
    let answer = delivered(&pair, &confirm, |frame| owner.on_confirm(frame));
    let ready = took(&confirm, answer)?.ready;
    let answer = delivered(&pair, &ready, |frame| client.on_ready(frame));
    let (admitted, _, _) = took(&ready, answer)?;
    let mut departures = Vec::new();
    if admitted.epoch != challenge.epoch {
        departures.push(format!(
            "the client activates epoch {}, not the challenged epoch {}",
            admitted.epoch, challenge.epoch
        ));
    }
    let view = client.view(PEER);
    if view.confirm_repeats != 0 {
        departures.push(format!(
            "a handshake that needed no repeat counts {}",
            view.confirm_repeats
        ));
    }
    if view.bootstrap_sent != confirm.sequence {
        departures.push(format!(
            "the client's bootstrap sequence is {}, not its CONFIRM's {}",
            view.bootstrap_sent, confirm.sequence
        ));
    }
    Ok(departures)
}

/// Each pending handshake a CHALLENGE installs gets exactly `CONFIRM_REPEATS` repeats of its own CONFIRM; past
/// them `confirm` refuses with `Mismatch` and spends no bootstrap sequence, after the first handshake and after
/// the second.
#[test]
fn each_challenged_handshake_gets_its_own_confirm_repeats_and_a_free_refusal_past_them() {
    let departures = two_spent_handshakes().unwrap_or_else(|premise| panic!("{premise}"));
    assert!(
        departures.is_empty(),
        "the client's CONFIRM repeats departed from one bounded set per pending handshake: {departures:#?}"
    );
}

/// With no frame lost the first CONFIRM activates the challenged handshake and the client counts no repeat.
#[test]
fn a_handshake_with_nothing_lost_activates_on_its_first_confirm_and_counts_no_repeat() {
    let departures = handshake_with_nothing_lost().unwrap_or_else(|premise| panic!("{premise}"));
    assert!(
        departures.is_empty(),
        "a handshake with nothing lost departed from its plain course: {departures:#?}"
    );
}
