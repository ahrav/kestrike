//! A delayed HELLO from a client's older boot.
//!
//! An owner takes a HELLO under any client boot nonce whose floor it
//! passes, because boot nonces are unordered and a rebooted client's HELLO looks like a stale one. A delayed
//! HELLO from the client's older boot can therefore replace the pending handshake after its CHALLENGE went
//! out, and every CONFIRM for that handshake then mismatches.
//!
//! One owner table and two client tables of the same principal stand for the owner, the client's current boot
//! and its older boot. Every frame a table sees is sealed, parsed and authenticated by
//! `net::auth_tests::delivered` first. The tests deliver the current boot's HELLO and CONFIRMs, the owner's
//! CHALLENGE to it, the READY of a whole bootstrap and the older boot's HELLO. The owner's READYs to the CONFIRM
//! and its repeats in `opening`, and its CHALLENGEs to the older boot, stay with the test as values. The first
//! test delivers the older boot's HELLO between the owner's CHALLENGE and the current boot's CONFIRM. Its
//! counterparts run the same handshake with no older HELLO, deliver the older HELLO to an owner whose session is
//! already active, and deliver an older HELLO that does not pass its floor.
//!
//! Each run returns what the tables answered and held; the tables are gone before a test compares that record
//! with the values it states.

use super::auth::KeyRing;
use super::auth_tests::{CAPS, OWNER_NONCE, delivered, rings, sessions};
use super::datagram::PeerId;
use super::frame::Kind;
use super::session::{Bootstrap, CONFIRM_REPEATS, Role, SessionReject, SessionReport, Sessions};

/// The boot nonce of the client's current boot.
const CURRENT: [u8; 16] = [0xC2; 16];
/// The boot nonce of the client's older boot. It is above `CURRENT` in no order the owner knows of.
const OLDER: [u8; 16] = [0xC1; 16];
/// The one peer of every table here, the peer `auth_tests::delivered` seals and authenticates for.
const PEER: PeerId = PeerId(0);

/// A table of one peer under boot nonce `nonce`.
fn table(role: Role, nonce: [u8; 16]) -> Sessions {
    sessions(role, nonce, 1)
}

/// What a CHALLENGE says of the handshake it opens: its epoch, its client nonce and the HELLO sequence it echoes.
type Challenged = (u64, [u8; 16], u64);

#[unit_fixture]
fn challenged(step: Bootstrap) -> (Kind, Challenged) {
    (step.kind, (step.epoch, step.client_nonce, step.sequence))
}

#[unit_fixture]
/// A whole bootstrap of `client` toward `owner` from a fresh HELLO: the owner's CHALLENGE epoch, its activation
/// epoch and the epoch the client admitted. A step that is refused leaves the rest `None`.
fn bootstrap(
    pair: &(KeyRing, KeyRing),
    owner: &mut Sessions,
    client: &mut Sessions,
) -> (Option<u64>, Option<u64>, Option<u64>) {
    let Ok(hello) = client.hello(PEER) else {
        return (None, None, None);
    };
    let Ok(challenge) = delivered(pair, &hello, |frame| owner.on_hello(frame)) else {
        return (None, None, None);
    };
    let Ok(confirm) = delivered(pair, &challenge, |frame| client.on_challenge(frame)) else {
        return (Some(challenge.epoch), None, None);
    };
    let Ok(activation) = delivered(pair, &confirm, |frame| owner.on_confirm(frame)) else {
        return (Some(challenge.epoch), None, None);
    };
    let admitted = delivered(pair, &activation.ready, |frame| client.on_ready(frame))
        .ok()
        .map(|(admitted, _, _)| admitted.epoch);
    (
        Some(challenge.epoch),
        Some(activation.ready.epoch),
        admitted,
    )
}

/// The record of one opening: a current boot's HELLO, CHALLENGE and CONFIRM with its repeats, every frame
/// delivered, and with `older` the older boot's HELLO delivered between the CHALLENGE and the CONFIRM.
#[derive(Debug, PartialEq, Eq)]
struct Opening {
    /// The owner's pending handshake once the current boot's HELLO is taken: its epoch and client nonce.
    pending_before: Option<(u64, [u8; 16])>,
    /// The older boot's HELLO as its table sent it: its sequence, when one was sent.
    older_sequence: Option<u64>,
    /// The owner's answer to the older boot's HELLO, when one was delivered.
    older: Option<Result<(Kind, Challenged), SessionReject>>,
    /// The owner's pending handshake after the older boot's HELLO, or at the same point without it.
    pending_after: Option<(u64, [u8; 16])>,
    /// The owner's answer to the current boot's CONFIRM and to each repeat the client's table allowed, cut off
    /// one repeat past `CONFIRM_REPEATS`: the activation epoch of its READY, or the refusal.
    confirms: Vec<Result<u64, SessionReject>>,
    /// The owner's report and its active epoch once the CONFIRM and its repeats are answered.
    report: SessionReport,
    active: Option<u64>,
    /// The refusal that ended the client's repeats, or `None` when that cut ended them.
    spent: Option<SessionReject>,
    /// The client's fresh HELLO from there: the owner's CHALLENGE epoch, its activation epoch, and the epoch
    /// the client admitted.
    fresh: (Option<u64>, Option<u64>, Option<u64>),
    /// The owner's report, active nonces and pending handshake at the end.
    last_report: SessionReport,
    nonces: Option<([u8; 16], [u8; 16])>,
    pending_last: Option<(u64, [u8; 16])>,
}

#[unit_fixture]
fn opening(older: bool) -> Opening {
    let pair = rings();
    let mut owner = table(Role::Owner, OWNER_NONCE);
    let mut client = table(Role::Client, CURRENT);
    let mut old_boot = table(Role::Client, OLDER);

    let hello = client.hello(PEER).unwrap();
    let challenge = delivered(&pair, &hello, |frame| owner.on_hello(frame)).unwrap();
    let confirm = delivered(&pair, &challenge, |frame| client.on_challenge(frame)).unwrap();
    let pending_before = owner.view(PEER).pending;

    let stale = older.then(|| old_boot.hello(PEER).unwrap());
    let older_sequence = stale.map(|hello| hello.sequence);
    let older =
        stale.map(|hello| delivered(&pair, &hello, |frame| owner.on_hello(frame)).map(challenged));
    let pending_after = owner.view(PEER).pending;

    let mut confirms = Vec::new();
    let mut step = Ok(confirm);
    // One answer past the allowed repeats is enough to fail the `confirms` comparison.
    while let Ok(confirm) = step {
        if confirms.len() > 1 + CONFIRM_REPEATS as usize {
            break;
        }
        let answer = delivered(&pair, &confirm, |frame| owner.on_confirm(frame));
        confirms.push(answer.map(|activation| activation.ready.epoch));
        step = client.confirm(PEER);
    }
    let report = owner.report();
    let active = owner.active(PEER).map(|admitted| admitted.epoch);
    let spent = step.err();

    let fresh = bootstrap(&pair, &mut owner, &mut client);
    Opening {
        pending_before,
        older_sequence,
        older,
        pending_after,
        confirms,
        report,
        active,
        spent,
        fresh,
        last_report: owner.report(),
        nonces: owner.nonces(PEER),
        pending_last: owner.view(PEER).pending,
    }
}

#[test]
fn an_older_boots_hello_replaces_the_pending_handshake_and_every_confirm_for_it_mismatches() {
    let seen = opening(true);
    assert_eq!(
        seen.pending_before,
        Some((1, CURRENT)),
        "the owner holds the current boot's handshake at epoch 1"
    );
    assert_eq!(
        seen.older_sequence,
        Some(1),
        "the older boot's first HELLO: a nonce the owner holds no floor for"
    );
    assert_eq!(
        seen.older,
        Some(Ok((Kind::Challenge, (2, OLDER, 1)))),
        "the owner takes a HELLO under any client boot nonce whose floor it passes, and answers the older boot's HELLO with a CHALLENGE at the next epoch"
    );
    assert_eq!(
        seen.pending_after,
        Some((2, OLDER)),
        "the older boot's HELLO replaces the pending handshake"
    );
    assert_eq!(
        seen.confirms,
        vec![Err(SessionReject::Mismatch); 1 + CONFIRM_REPEATS as usize],
        "every CONFIRM for the replaced handshake mismatches, the first and each repeat"
    );
    assert_eq!(
        (
            seen.report.mismatched,
            seen.report.activations,
            seen.report.stale,
            seen.active
        ),
        (u64::from(1 + CONFIRM_REPEATS), 0, 0, None),
        "the owner counts each mismatch, refuses nothing as stale and activates nothing"
    );
    assert_eq!(
        seen.spent,
        Some(SessionReject::Mismatch),
        "the client's repeats are spent"
    );
    assert_eq!(
        seen.fresh,
        (Some(3), Some(3), Some(3)),
        "the client's fresh HELLO is taken at the third epoch and its CONFIRM activates"
    );
    assert_eq!(
        seen.nonces,
        Some((OWNER_NONCE, CURRENT)),
        "the session is the current boot's"
    );
    assert_eq!(
        (
            seen.last_report.activations,
            seen.last_report.displacements,
            seen.last_report.mismatched,
            seen.last_report.stale,
            seen.pending_last
        ),
        (1, 0, u64::from(1 + CONFIRM_REPEATS), 0, None)
    );
}

#[test]
fn the_same_opening_without_an_older_hello_activates_at_its_first_confirm() {
    let seen = opening(false);
    assert_eq!(seen.pending_before, Some((1, CURRENT)));
    assert_eq!((seen.older_sequence, seen.older), (None, None));
    assert_eq!(
        seen.pending_after,
        Some((1, CURRENT)),
        "nothing replaced the pending handshake"
    );
    assert_eq!(
        seen.confirms,
        vec![Ok(1); 1 + CONFIRM_REPEATS as usize],
        "the CONFIRM activates the handshake at epoch 1 and each repeat gets that session's READY again"
    );
    assert_eq!(
        (
            seen.report.mismatched,
            seen.report.activations,
            seen.report.stale,
            seen.active
        ),
        (0, 1, 0, Some(1))
    );
    assert_eq!(seen.spent, Some(SessionReject::Mismatch));
    assert_eq!(
        seen.fresh,
        (Some(2), Some(2), Some(2)),
        "a later HELLO of the same boot opens the next epoch"
    );
    assert_eq!(seen.nonces, Some((OWNER_NONCE, CURRENT)));
    assert_eq!(
        (
            seen.last_report.activations,
            seen.last_report.displacements,
            seen.last_report.mismatched,
            seen.last_report.stale,
            seen.pending_last
        ),
        (2, 0, 0, 0, None)
    );
}

#[test]
fn an_older_boots_hello_leaves_an_active_session_active_at_its_epoch() {
    let pair = rings();
    let mut owner = table(Role::Owner, OWNER_NONCE);
    let mut client = table(Role::Client, CURRENT);
    let mut old_boot = table(Role::Client, OLDER);
    let opened = bootstrap(&pair, &mut owner, &mut client);
    let before = (
        owner.active(PEER),
        owner.nonces(PEER),
        owner.view(PEER).pending,
    );

    let stale = old_boot.hello(PEER).unwrap();
    let older = delivered(&pair, &stale, |frame| owner.on_hello(frame)).map(challenged);
    let after = (
        owner.active(PEER),
        owner.nonces(PEER),
        owner.view(PEER).pending,
    );
    let report = owner.report();
    drop((owner, client, old_boot, pair));

    assert_eq!(opened, (Some(1), Some(1), Some(1)));
    assert_eq!(
        before.0.map(|admitted| (admitted.epoch, admitted.caps)),
        Some((1, CAPS))
    );
    assert_eq!((before.1, before.2), (Some((OWNER_NONCE, CURRENT)), None));
    assert_eq!(
        older,
        Ok((Kind::Challenge, (2, OLDER, 1))),
        "the owner takes the older boot's HELLO beside an active session too"
    );
    assert_eq!(
        (after.0, after.1),
        (before.0, before.1),
        "the session stays active at its epoch under the current boot's nonces"
    );
    assert_eq!(
        after.2,
        Some((2, OLDER)),
        "the older boot's handshake is pending beside it"
    );
    assert_eq!(
        (
            report.activations,
            report.displacements,
            report.mismatched,
            report.stale
        ),
        (1, 0, 0, 0)
    );
}

#[test]
fn a_second_copy_of_the_older_boots_hello_is_at_its_floor_and_is_refused_stale() {
    let pair = rings();
    let mut owner = table(Role::Owner, OWNER_NONCE);
    let mut client = table(Role::Client, CURRENT);
    let mut old_boot = table(Role::Client, OLDER);
    let hello = client.hello(PEER).unwrap();
    let challenge = delivered(&pair, &hello, |frame| owner.on_hello(frame)).unwrap();
    let confirm = delivered(&pair, &challenge, |frame| client.on_challenge(frame)).unwrap();

    // The network duplicated the older boot's HELLO: the first copy starts its nonce's floor at sequence 1.
    let stale = old_boot.hello(PEER).unwrap();
    let first = delivered(&pair, &stale, |frame| owner.on_hello(frame)).map(challenged);
    let second = delivered(&pair, &stale, |frame| owner.on_hello(frame)).map(challenged);
    let view = owner.view(PEER);
    let refused = owner.report().stale;
    let answer = delivered(&pair, &confirm, |frame| owner.on_confirm(frame))
        .map(|activation| activation.ready.epoch);
    let report = owner.report();
    drop((owner, client, old_boot, pair));

    assert_eq!(
        first,
        Ok((Kind::Challenge, (2, OLDER, 1))),
        "the owner takes the older boot's HELLO, whose nonce has no floor yet"
    );
    assert_eq!(
        second,
        Err(SessionReject::Stale),
        "the copy does not pass the floor the first one set"
    );
    assert_eq!(
        (view.pending, view.issued, refused),
        (Some((2, OLDER)), 2, 1),
        "the refused copy opens no epoch and counts as stale"
    );
    assert_eq!(answer, Err(SessionReject::Mismatch));
    assert_eq!(
        (report.activations, report.mismatched, report.stale),
        (0, 1, 1)
    );
}
