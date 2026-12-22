//! A client's HELLO toward `peer` replaces any pending handshake and the active session
//! stays; an owner's answer to a HELLO is a new pending handshake at the next epoch, replacing any older one,
//! and its CHALLENGE, which echoes the HELLO's bootstrap sequence.
//!
//! Both tests bootstrap one client against an owner `Sessions` table as net/auth_tests.rs does.
//!
//! - `an_accepted_hello_leaves_the_owners_active_session_as_it_is`: the owner's active session has admitted
//!   one session frame and taken send sequences 1 and 2. The owner then takes three HELLOs: one under the
//!   active client boot nonce, one under a second nonce and one under a third. Each is answered with a
//!   CHALLENGE at the next epoch that echoes the HELLO's sequence. After each, `active(peer)` and
//!   `nonces(peer)` are as before, a new frame of the session is admitted, the frame admitted first is
//!   `Duplicate`, `next_sequence` continues, and the activating CONFIRM, at or below its nonce's floor, is
//!   `Stale`. At the end the CONFIRMs of the first two CHALLENGEs are `Mismatch`, and the CONFIRM of the
//!   third activates its handshake and names the session it replaced.
//! - `a_clients_hello_keeps_its_active_session_and_drops_the_pending_handshake`: a client with an active
//!   session holds a second, pending handshake (its `confirm` repeats the CONFIRM). After `hello`,
//!   `active(peer)` and `nonces(peer)` are as before, `next_sequence` continues, and `confirm` answers
//!   `Mismatch`.

use crate::storage::EngineBudget;

use super::auth::{Authenticated, KeyEntry, KeyRing};
use super::auth_tests::{
    CLIENT, KEY, OWNER_NONCE, authenticate, bootstrap_datagram, get, parsed, sealed, sessions,
};
use super::datagram::PeerId;
use super::frame::{Direction, Kind};
use super::session::{Admitted, Bootstrap, Replaced, Role, SessionReject, Sessions};

/// The client boot nonce of the active session, and the nonces of two other boots of the same client.
const FIRST_NONCE: [u8; 16] = [0x0C; 16];
const SECOND_NONCE: [u8; 16] = [0x0D; 16];
const THIRD_NONCE: [u8; 16] = [0x0E; 16];
const PEER: PeerId = PeerId(0);

#[unit_fixture]
/// One ring per end over the one client principal, under key epoch 1.
fn ring() -> KeyRing {
    KeyRing::load(
        &[CLIENT],
        &[KeyEntry {
            principal: CLIENT,
            key: &KEY,
        }],
        1,
        &mut EngineBudget::new(1 << 20),
    )
    .expect("a ring of one principal")
}

/// Parses and authenticates `datagram` as `direction` sent it and hands the frame to `take`.
fn delivered<R>(
    ring: &KeyRing,
    datagram: &[u8],
    direction: Direction,
    take: impl FnOnce(&Authenticated<'_, '_>) -> R,
) -> R {
    let frame = parsed(datagram);
    let frame = authenticate(ring, &frame, PEER, direction).expect("an authentic frame");
    take(&frame)
}

#[unit_fixture]
/// The owner's answer to the client's HELLO `step`.
fn challenged(
    owner: &mut Sessions,
    ring: &KeyRing,
    step: &Bootstrap,
) -> Result<Bootstrap, SessionReject> {
    let datagram = bootstrap_datagram(ring, PEER, step, Direction::ClientToOwner);
    delivered(ring, &datagram, Direction::ClientToOwner, |frame| {
        owner.on_hello(frame)
    })
}

#[unit_fixture]
/// The client's CONFIRM for the owner's CHALLENGE `step`.
fn answered(client: &mut Sessions, ring: &KeyRing, step: &Bootstrap) -> Bootstrap {
    let datagram = bootstrap_datagram(ring, PEER, step, Direction::OwnerToClient);
    delivered(ring, &datagram, Direction::OwnerToClient, |frame| {
        client.on_challenge(frame)
    })
    .expect("a CONFIRM")
}

/// The owner's answer to the client's CONFIRM `step`: the READY and the session the activation replaced.
fn confirmed(
    owner: &mut Sessions,
    ring: &KeyRing,
    step: &Bootstrap,
) -> Result<(Bootstrap, Option<Replaced>), SessionReject> {
    let datagram = bootstrap_datagram(ring, PEER, step, Direction::ClientToOwner);
    delivered(ring, &datagram, Direction::ClientToOwner, |frame| {
        owner.on_confirm(frame)
    })
    .map(|activation| (activation.ready, activation.replaced))
}

/// What the owner's admission of the first boot's session frame at `sequence` in session `epoch` returns.
fn admitted(
    owner: &mut Sessions,
    ring: &KeyRing,
    epoch: u64,
    sequence: u64,
) -> Result<u64, SessionReject> {
    let header = get(epoch, sequence, FIRST_NONCE);
    let datagram = sealed(ring, PEER, &header, &[], Direction::ClientToOwner);
    delivered(ring, &datagram, Direction::ClientToOwner, |frame| {
        owner.admit(frame).map(|session| session.epoch)
    })
}

/// An owner and a client of the first boot nonce after one whole handshake up to the owner's READY, which
/// the client has not taken: the owner's session is active.
struct Scene {
    owner: Sessions,
    client: Sessions,
    ring: KeyRing,
    /// The CONFIRM that activated the owner's session.
    confirm: Bootstrap,
    /// The owner's READY for it.
    ready: Bootstrap,
}

#[unit_fixture]
fn scene() -> Scene {
    let ring = ring();
    let mut owner = sessions(Role::Owner, OWNER_NONCE, 1);
    let mut client = sessions(Role::Client, FIRST_NONCE, 1);
    let hello = client.hello(PEER).expect("a HELLO");
    let challenge = challenged(&mut owner, &ring, &hello).expect("a CHALLENGE");
    let confirm = answered(&mut client, &ring, &challenge);
    let (ready, replaced) = confirmed(&mut owner, &ring, &confirm).expect("an activation");
    assert_eq!(replaced, None, "the first activation replaces no session");
    Scene {
        owner,
        client,
        ring,
        confirm,
        ready,
    }
}

/// What the owner's session shows after a HELLO: the active session and its nonces, the admission of a new
/// session frame at `fresh`, a second delivery of the frame admitted at sequence 1, the next send sequence,
/// and the answer to the activating CONFIRM, which lies at or below its nonce's floor.
type Observed = (
    Option<Admitted>,
    Option<([u8; 16], [u8; 16])>,
    Result<u64, SessionReject>,
    Result<u64, SessionReject>,
    Result<u64, SessionReject>,
    Result<u64, SessionReject>,
);

fn observed(scene: &mut Scene, fresh: u64) -> Observed {
    let epoch = scene.ready.epoch;
    (
        scene.owner.active(PEER),
        scene.owner.nonces(PEER),
        admitted(&mut scene.owner, &scene.ring, epoch, fresh),
        admitted(&mut scene.owner, &scene.ring, epoch, 1),
        scene.owner.next_sequence(PEER),
        confirmed(&mut scene.owner, &scene.ring, &scene.confirm).map(|(ready, _)| ready.epoch),
    )
}

#[test]
fn an_accepted_hello_leaves_the_owners_active_session_as_it_is() {
    let mut scene = scene();
    let epoch = scene.ready.epoch;
    let session = scene.owner.active(PEER);
    let nonces = scene.owner.nonces(PEER);
    let first = admitted(&mut scene.owner, &scene.ring, epoch, 1);
    let sent = (
        scene.owner.next_sequence(PEER),
        scene.owner.next_sequence(PEER),
    );
    let mut second = sessions(Role::Client, SECOND_NONCE, 1);
    let mut third = sessions(Role::Client, THIRD_NONCE, 1);

    // Three accepted HELLOs: under the active boot nonce, under a second nonce and under a third. Each is
    // followed by the same observation of the active session, with a new session frame and send sequence.
    let hellos = [
        scene
            .client
            .hello(PEER)
            .expect("a HELLO of the active boot"),
        second.hello(PEER).expect("a HELLO of a second boot"),
        third.hello(PEER).expect("a HELLO of a third boot"),
    ];
    let mut challenges = Vec::new();
    let mut after = Vec::new();
    for (at, hello) in hellos.iter().enumerate() {
        challenges.push(challenged(&mut scene.owner, &scene.ring, hello));
        after.push(observed(&mut scene, 2 + at as u64));
    }

    // Only the latest CHALLENGE's CONFIRM activates: the earlier pending handshakes were replaced.
    let challenge_of = |at: usize| challenges[at].expect("a CHALLENGE");
    let confirms = [
        answered(&mut scene.client, &scene.ring, &challenge_of(0)),
        answered(&mut second, &scene.ring, &challenge_of(1)),
        answered(&mut third, &scene.ring, &challenge_of(2)),
    ];
    let answers = confirms.map(|confirm| {
        confirmed(&mut scene.owner, &scene.ring, &confirm)
            .map(|(ready, replaced)| (ready.kind, ready.epoch, replaced))
    });
    let last = (
        scene.owner.active(PEER).map(|session| session.epoch),
        scene.owner.nonces(PEER),
    );

    assert_eq!(
        (session.map(|session| session.epoch), nonces),
        (Some(epoch), Some((OWNER_NONCE, FIRST_NONCE))),
        "the owner's session of the first boot is active"
    );
    assert_eq!(
        first,
        Ok(epoch),
        "the session frame at sequence 1 is admitted"
    );
    assert_eq!(
        sent,
        (Ok(1), Ok(2)),
        "the owner took send sequences 1 and 2"
    );
    let echoed: Vec<_> = challenges
        .iter()
        .map(|challenge| {
            challenge.map(|step| (step.kind, step.epoch, step.sequence, step.client_nonce))
        })
        .collect();
    assert_eq!(
        echoed,
        [
            Ok((Kind::Challenge, epoch + 1, hellos[0].sequence, FIRST_NONCE)),
            Ok((Kind::Challenge, epoch + 2, hellos[1].sequence, SECOND_NONCE)),
            Ok((Kind::Challenge, epoch + 3, hellos[2].sequence, THIRD_NONCE)),
        ],
        "each HELLO is answered with a CHALLENGE at the next epoch that echoes its sequence"
    );
    for (at, seen) in after.iter().enumerate() {
        let sequence = 2 + at as u64;
        assert_eq!(
            *seen,
            (
                session,
                nonces,
                Ok(epoch),
                Err(SessionReject::Duplicate),
                Ok(sequence + 1),
                Err(SessionReject::Stale),
            ),
            "after accepted HELLO {at} the active session stays, with its sequences and replay window"
        );
    }
    assert_eq!(
        answers,
        [
            Err(SessionReject::Mismatch),
            Err(SessionReject::Mismatch),
            Ok((
                Kind::Ready,
                epoch + 3,
                Some(Replaced {
                    epoch,
                    displaced: true,
                }),
            )),
        ],
        "a HELLO replaces any older pending handshake, so only the latest CHALLENGE's CONFIRM activates"
    );
    assert_eq!(
        last,
        (Some(epoch + 3), Some((OWNER_NONCE, THIRD_NONCE))),
        "the third boot's session is active after its CONFIRM"
    );
}

#[test]
fn a_clients_hello_keeps_its_active_session_and_drops_the_pending_handshake() {
    let mut scene = scene();
    let datagram = bootstrap_datagram(&scene.ring, PEER, &scene.ready, Direction::OwnerToClient);
    let activated = delivered(&scene.ring, &datagram, Direction::OwnerToClient, |frame| {
        scene
            .client
            .on_ready(frame)
            .map(|(session, replaced, _)| (session, replaced))
    });
    let session = scene.client.active(PEER);
    let nonces = scene.client.nonces(PEER);
    let sent = scene.client.next_sequence(PEER);

    // A second handshake of the same client reaches its pending state: the client repeats its CONFIRM.
    let hello = scene.client.hello(PEER).expect("a second HELLO");
    let challenge = challenged(&mut scene.owner, &scene.ring, &hello).expect("a second CHALLENGE");
    let confirm = answered(&mut scene.client, &scene.ring, &challenge);
    let pending = scene
        .client
        .confirm(PEER)
        .map(|repeat| (repeat.kind, repeat.epoch));
    let before = (scene.client.active(PEER), scene.client.nonces(PEER));

    let again = scene
        .client
        .hello(PEER)
        .map(|hello| (hello.kind, hello.epoch, hello.client_nonce));
    let after = (scene.client.active(PEER), scene.client.nonces(PEER));
    let dropped = scene.client.confirm(PEER).map(|repeat| repeat.epoch);
    let next = scene.client.next_sequence(PEER);

    assert_eq!(
        activated.map(|(session, replaced)| (session.epoch, replaced)),
        Ok((scene.ready.epoch, None)),
        "the client's session is active"
    );
    assert_eq!(
        (session.map(|session| session.epoch), nonces, sent),
        (
            Some(scene.ready.epoch),
            Some((OWNER_NONCE, FIRST_NONCE)),
            Ok(1)
        ),
        "the client's active session took send sequence 1"
    );
    assert_eq!(
        pending,
        Ok((Kind::Confirm, confirm.epoch)),
        "the client holds the second handshake pending"
    );
    assert_eq!(
        before,
        (session, nonces),
        "a pending handshake leaves the active session"
    );
    assert_eq!(
        again,
        Ok((Kind::Hello, 0, FIRST_NONCE)),
        "the client sends another HELLO"
    );
    assert_eq!(
        after,
        (session, nonces),
        "a client's HELLO leaves the active session"
    );
    assert_eq!(
        dropped,
        Err(SessionReject::Mismatch),
        "a client's HELLO replaces the pending handshake, so no CONFIRM is left to repeat"
    );
    assert_eq!(next, Ok(2), "the active session's send sequence continues");
}
