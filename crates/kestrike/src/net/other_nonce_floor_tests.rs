//! An owner keeps a floor of the highest bootstrap sequence for the
//! active session's client nonce and for the most recent other nonce. A HELLO under a nonce that is
//! neither replaces the other-nonce floor, so the replaced nonce's earlier bootstrap sequences pass again;
//! each such HELLO leaves the active session and its floor unchanged.
//!
//! The test's owner holds an active session with a client of nonce A. A client boot B, neither active
//! nor displaced, sends HELLOs at bootstrap sequences 1 and 2, so B holds the other-nonce floor at 2, and
//! a second delivery of the same datagram of B's sequence 1 is refused `Stale`. One HELLO under a third
//! nonce C is then taken. The same datagram of B's sequence 1 is delivered once more: the owner takes it
//! and answers a CHALLENGE at the next epoch. Through all of it the active session keeps its epoch and
//! its floor, and A's own sequence 1, below A's floor, stays `Stale`.
//! The control runs the same deliveries with no HELLO under C: B keeps the floor and the copy stays
//! `Stale`.
//!
//! The helpers of net/auth_tests.rs seal, parse and authenticate the frames. This file loads its own key
//! rings, keeps each datagram's bytes so that one datagram is delivered more than once, and runs its own
//! handshake over those bytes. Each run is decided into a value, and the expected value is written from the
//! test's own nonces, sequences and count of HELLOs taken.

use crate::storage::EngineBudget;

use super::auth::{KeyEntry, KeyRing};
use super::auth_tests::{
    CLIENT, KEY, OWNER_NONCE, authenticate, bootstrap_datagram, parsed, sessions,
};
use super::datagram::PeerId;
use super::frame::{Direction, Kind};
use super::session::{Bootstrap, Role, SessionReject, Sessions};

const PEER: PeerId = PeerId(0);

/// The client nonce of the active session.
const BOOT_A: [u8; 16] = [0x0C; 16];
/// A client boot that is neither the active nonce nor a displaced one.
const BOOT_B: [u8; 16] = [0x0B; 16];
/// A third client boot.
const BOOT_C: [u8; 16] = [0x0E; 16];

/// The owner's key ring and the client's, over the one principal.
fn rings() -> (KeyRing, KeyRing) {
    let mut budget = EngineBudget::new(1 << 20);
    let entries = [KeyEntry {
        principal: CLIENT,
        key: &KEY,
    }];
    let owner = KeyRing::load(&[CLIENT], &entries, 1, &mut budget).unwrap();
    let client = KeyRing::load(&[CLIENT], &entries, 1, &mut budget).unwrap();
    (owner, client)
}

/// The datagram of bootstrap step `step`, encoded and tagged as its sender's ring sends it.
fn datagram(pair: &(KeyRing, KeyRing), step: &Bootstrap) -> Vec<u8> {
    let direction = step.kind.direction();
    let ring = match direction {
        Direction::ClientToOwner => &pair.1,
        Direction::OwnerToClient => &pair.0,
    };
    bootstrap_datagram(ring, PEER, step, direction)
}

/// Parses and authenticates `bytes` as the receiver of `direction` does, and hands the frame to `handle`.
fn delivered<T>(
    pair: &(KeyRing, KeyRing),
    bytes: &[u8],
    direction: Direction,
    handle: impl FnOnce(&super::auth::Authenticated<'_, '_>) -> T,
) -> T {
    let ring = match direction {
        Direction::ClientToOwner => &pair.0,
        Direction::OwnerToClient => &pair.1,
    };
    let frame = parsed(bytes);
    let frame =
        authenticate(ring, &frame, PEER, direction).expect("premise: the datagram authenticates");
    handle(&frame)
}

/// How the owner answered one HELLO datagram: the CHALLENGE's epoch and the sequence it echoes, or the
/// refusal.
type Answer = Result<(u64, u64), SessionReject>;

/// Delivers a HELLO datagram to the owner.
fn hello(owner: &mut Sessions, pair: &(KeyRing, KeyRing), bytes: &[u8]) -> Answer {
    delivered(pair, bytes, Direction::ClientToOwner, |frame| {
        owner.on_hello(frame)
    })
    .map(|challenge| {
        assert_eq!(
            challenge.kind,
            Kind::Challenge,
            "premise: a taken HELLO is answered by a CHALLENGE"
        );
        (challenge.epoch, challenge.sequence)
    })
}

/// Runs the client's whole bootstrap with the owner and returns the epoch the owner activated.
fn handshake(owner: &mut Sessions, client: &mut Sessions, pair: &(KeyRing, KeyRing)) -> u64 {
    let (to_owner, to_client) = (Direction::ClientToOwner, Direction::OwnerToClient);
    let step = client.hello(PEER).unwrap();
    let step = delivered(pair, &datagram(pair, &step), to_owner, |frame| {
        owner.on_hello(frame)
    })
    .unwrap();
    let step = delivered(pair, &datagram(pair, &step), to_client, |frame| {
        client.on_challenge(frame)
    })
    .unwrap();
    let activation = delivered(pair, &datagram(pair, &step), to_owner, |frame| {
        owner.on_confirm(frame)
    })
    .unwrap();
    let (admitted, _, _) = delivered(
        pair,
        &datagram(pair, &activation.ready),
        to_client,
        |frame| client.on_ready(frame),
    )
    .unwrap();
    assert_eq!(
        admitted.epoch, activation.ready.epoch,
        "premise: both ends activate one epoch"
    );
    admitted.epoch
}

/// A floor as `Sessions::view` gives it: the nonce and its highest bootstrap sequence.
type Floor = Option<([u8; 16], u64)>;

/// What one run showed.
#[derive(Debug, PartialEq, Eq)]
struct Shown {
    /// The owner's answers to B's HELLOs at sequences 1 and 2, with the epochs counted from the active
    /// session's.
    first: [Answer; 2],
    /// The other-nonce floor once both were taken.
    floor_of_b: Floor,
    /// The answer to a second delivery of B's sequence 1 while B holds the floor.
    copy_under_floor: Answer,
    /// The answer to the HELLO under C, when the run sends one.
    third: Option<Answer>,
    /// The other-nonce floor after it.
    floor_after_third: Floor,
    /// The answer to the next delivery of the same datagram of B's sequence 1.
    copy_again: Answer,
    /// The other-nonce floor at the end.
    floor_at_end: Floor,
    /// The answer to the active nonce's own sequence 1 at the end.
    active_nonce_early: Answer,
    /// The active session and its floor after the handshake and at the end, when the two are equal.
    active_kept: Option<(Option<[u8; 16]>, Floor)>,
    /// The owner's active epoch at the end equals the one its handshake activated.
    epoch_kept: bool,
    /// The nonce the owner holds as displaced.
    displaced: Option<[u8; 16]>,
}

/// Runs the deliveries, with the HELLO under C when `third` is set.
fn run(third: bool) -> Shown {
    let pair = rings();
    let mut owner = sessions(Role::Owner, OWNER_NONCE, 1);
    let mut client = sessions(Role::Client, BOOT_A, 1);
    // The active nonce's sequence 1, never delivered before the handshake.
    let early = datagram(&pair, &client.hello(PEER).unwrap());
    let epoch = handshake(&mut owner, &mut client, &pair);
    let active = |owner: &Sessions| {
        let view = owner.view(PEER);
        (view.active, view.active_floor)
    };
    let before = active(&owner);
    // Epochs are reported as their distance from the active session's.
    let relative =
        |answer: Answer| answer.map(|(issued, sequence)| (issued.wrapping_sub(epoch), sequence));

    let mut boot_b = sessions(Role::Client, BOOT_B, 1);
    let b1 = datagram(&pair, &boot_b.hello(PEER).unwrap());
    let b2 = datagram(&pair, &boot_b.hello(PEER).unwrap());
    let first = [
        relative(hello(&mut owner, &pair, &b1)),
        relative(hello(&mut owner, &pair, &b2)),
    ];
    let floor_of_b = owner.view(PEER).other_floor;
    let copy_under_floor = relative(hello(&mut owner, &pair, &b1));

    let third = third.then(|| {
        let c1 = datagram(
            &pair,
            &sessions(Role::Client, BOOT_C, 1).hello(PEER).unwrap(),
        );
        relative(hello(&mut owner, &pair, &c1))
    });
    let floor_after_third = owner.view(PEER).other_floor;

    let copy_again = relative(hello(&mut owner, &pair, &b1));
    let floor_at_end = owner.view(PEER).other_floor;
    let active_nonce_early = relative(hello(&mut owner, &pair, &early));
    let after = active(&owner);
    Shown {
        first,
        floor_of_b,
        copy_under_floor,
        third,
        floor_after_third,
        copy_again,
        floor_at_end,
        active_nonce_early,
        active_kept: (before == after).then_some((after.0.map(|(_, nonce)| nonce), after.1)),
        epoch_kept: after.0.map(|(active, _)| active) == Some(epoch)
            && owner.active(PEER).map(|admitted| admitted.epoch) == Some(epoch),
        displaced: owner.view(PEER).displaced,
    }
}

/// The active session's nonce and its floor: the client sent its unsent sequence 1, then the handshake's
/// HELLO at 2 and CONFIRM at 3.
const ACTIVE_KEPT: Option<(Option<[u8; 16]>, Floor)> = Some((Some(BOOT_A), Some((BOOT_A, 3))));

/// A HELLO under a third nonce replaces B's floor: the same datagram of B's sequence 1 that was `Stale`
/// is taken again at the next epoch, and the active session and its floor are as they were.
#[test]
fn a_hello_under_a_third_nonce_lets_the_replaced_nonce_s_earlier_sequence_pass_again() {
    let shown = run(true);
    let expected = Shown {
        // Each taken HELLO opens the next epoch and its CHALLENGE echoes the HELLO's sequence.
        first: [Ok((1, 1)), Ok((2, 2))],
        floor_of_b: Some((BOOT_B, 2)),
        copy_under_floor: Err(SessionReject::Stale),
        third: Some(Ok((3, 1))),
        // a HELLO under such a nonce replaces the other-nonce floor.
        floor_after_third: Some((BOOT_C, 1)),
        // the replaced nonce's earlier bootstrap sequences pass again.
        copy_again: Ok((4, 1)),
        floor_at_end: Some((BOOT_B, 1)),
        // each such HELLO leaves the active session and its floor unchanged.
        active_nonce_early: Err(SessionReject::Stale),
        active_kept: ACTIVE_KEPT,
        epoch_kept: true,
        displaced: None,
    };
    assert_eq!(
        shown, expected,
        "a HELLO under a third nonce replaces the other-nonce floor"
    );
}

/// The control: with no HELLO under a third nonce, B keeps the other-nonce floor and the same datagram
/// of B's sequence 1 stays `Stale`.
#[test]
fn without_the_third_nonce_the_earlier_sequence_stays_stale() {
    let shown = run(false);
    let expected = Shown {
        first: [Ok((1, 1)), Ok((2, 2))],
        floor_of_b: Some((BOOT_B, 2)),
        copy_under_floor: Err(SessionReject::Stale),
        third: None,
        floor_after_third: Some((BOOT_B, 2)),
        copy_again: Err(SessionReject::Stale),
        floor_at_end: Some((BOOT_B, 2)),
        active_nonce_early: Err(SessionReject::Stale),
        active_kept: ACTIVE_KEPT,
        epoch_kept: true,
        displaced: None,
    };
    assert_eq!(
        shown, expected,
        "a frame at or below its nonce's floor is dropped"
    );
}
