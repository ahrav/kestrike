//! "On an owner, the client nonce the last activation displaced; its frames are stale. [...] On
//! an owner, the new client nonce's floor becomes the active floor and a displaced nonce is remembered as stale."
//!
//! Each test delivers authenticated HELLOs and CONFIRMs to one owner `Sessions` table. A session activates
//! under client boot nonce A and then one under nonce B, which displaces A. `Model` keeps, apart from the code,
//! the displaced nonce, the highest bootstrap sequence each nonce passed, the epochs issued, and the pending and
//! active handshakes. Every verdict, the report's counters and the owner's state after every step are compared
//! with it, so a HELLO under the displaced nonce that is not `Stale`, and any frame under it that takes an epoch,
//! replaces the pending handshake or activates a session, is a disagreement. The owner matches a CONFIRM against
//! its active session and its pending handshake before the CONFIRM's sequence meets a floor, and neither is under
//! the displaced nonce: the activation that displaced it cleared the pending handshake, and a HELLO under it is
//! refused before it sets one. So a CONFIRM under the displaced nonce is refused `Mismatch`, never `Stale`.
//!
//! `Model` keeps a floor for every nonce. The owner keeps two, the active nonce's and the most recent other
//! nonce's: it holds no floor for a nonce that was displaced and is displaced no longer, nor for a nonce whose
//! other-nonce floor a HELLO under a third nonce replaced. No script sends a frame under such a nonce, so the
//! model's floors and the owner's agree on every frame of these scripts.

use std::collections::BTreeMap;

use crate::storage::EngineBudget;

use super::auth::{KeyEntry, KeyRing};
use super::auth_tests::{CAPS, CLIENT, KEY, OWNER_NONCE, authenticate, bootstrap_datagram, parsed};
use super::datagram::PeerId;
use super::frame::{Direction, Kind};
use super::session::{Bootstrap, Role, SessionReject, Sessions};

const NONCE_A: [u8; 16] = [0x0C; 16];
const NONCE_B: [u8; 16] = [0x0D; 16];
const NONCE_C: [u8; 16] = [0x0E; 16];
const PEER: PeerId = PeerId(0);

/// One bootstrap frame a client sends: a HELLO, or a CONFIRM naming the session of `epoch`.
#[derive(Debug, Clone, Copy)]
enum Sent {
    Hello {
        nonce: [u8; 16],
        sequence: u64,
    },
    Confirm {
        nonce: [u8; 16],
        epoch: u64,
        sequence: u64,
    },
}

impl Sent {
    fn step(self) -> Bootstrap {
        let (kind, owner_nonce, client_nonce, epoch, sequence) = match self {
            Sent::Hello { nonce, sequence } => (Kind::Hello, [0; 16], nonce, 0, sequence),
            Sent::Confirm {
                nonce,
                epoch,
                sequence,
            } => (Kind::Confirm, OWNER_NONCE, nonce, epoch, sequence),
        };
        Bootstrap {
            tenure: None,
            peer: PEER,
            kind,
            owner_nonce,
            client_nonce,
            epoch,
            caps: CAPS,
            sequence,
        }
    }
}

/// Delivers `sent` to the owner as an authenticated frame and returns the epoch and the echoed bootstrap sequence
/// of the CHALLENGE or READY it answers with, or its refusal.
fn deliver(owner: &mut Sessions, ring: &KeyRing, sent: Sent) -> Result<(u64, u64), SessionReject> {
    let bytes = bootstrap_datagram(ring, PEER, &sent.step(), Direction::ClientToOwner);
    let frame = parsed(&bytes);
    let Ok(frame) = authenticate(ring, &frame, PEER, Direction::ClientToOwner) else {
        panic!("premise: the frame authenticates as the client's")
    };
    match sent {
        Sent::Hello { .. } => owner
            .on_hello(&frame)
            .map(|reply| (reply.epoch, reply.sequence)),
        Sent::Confirm { .. } => owner
            .on_confirm(&frame)
            .map(|answer| (answer.ready.epoch, answer.ready.sequence)),
    }
}

/// What the property and the handshake rules predict, kept apart from the code under test.
#[derive(Default)]
struct Model {
    /// The highest bootstrap sequence each client boot nonce passed.
    highest: BTreeMap<[u8; 16], u64>,
    /// the client nonce the last activation displaced.
    displaced: Option<[u8; 16]>,
    /// Epochs issued: one for each HELLO that passed.
    issued: u64,
    pending: Option<(u64, [u8; 16])>,
    active: Option<(u64, [u8; 16])>,
    stale: u64,
    mismatched: u64,
    activations: u64,
    displacements: u64,
}

impl Model {
    /// Whether a bootstrap frame under `nonce` at `sequence` passes: the rule makes every frame under the displaced
    /// nonce stale, whatever its sequence; sequence 0 and a sequence at or below the highest its nonce passed
    /// are stale too.
    fn passes(&mut self, nonce: [u8; 16], sequence: u64) -> Result<(), SessionReject> {
        let stale = self.displaced == Some(nonce)
            || sequence == 0
            || self.highest.get(&nonce).is_some_and(|&top| sequence <= top);
        if stale {
            self.stale += 1;
            return Err(SessionReject::Stale);
        }
        self.highest.insert(nonce, sequence);
        Ok(())
    }

    /// The answer the owner owes `sent`: the epoch and echoed sequence, or its refusal.
    fn answer(&mut self, sent: Sent) -> Result<(u64, u64), SessionReject> {
        match sent {
            Sent::Hello { nonce, sequence } => {
                self.passes(nonce, sequence)?;
                self.issued += 1;
                self.pending = Some((self.issued, nonce));
                Ok((self.issued, sequence))
            }
            Sent::Confirm {
                nonce,
                epoch,
                sequence,
            } => {
                // A CONFIRM names the active session or the pending handshake, or it matches nothing.
                let named = Some((epoch, nonce));
                if self.active != named && self.pending != named {
                    self.mismatched += 1;
                    return Err(SessionReject::Mismatch);
                }
                self.passes(nonce, sequence)?;
                if self.active != named {
                    // an activation under another client nonce displaces the old one.
                    if let Some((_, old)) = self.active.filter(|&(_, old)| old != nonce) {
                        self.displaced = Some(old);
                        self.displacements += 1;
                    }
                    self.active = self.pending.take();
                    self.activations += 1;
                }
                Ok((epoch, sequence))
            }
        }
    }
}

/// What a script ended with, by the model.
struct Outcome {
    found: Vec<String>,
    stale: u64,
    mismatched: u64,
    displaced: Option<[u8; 16]>,
    active: Option<(u64, [u8; 16])>,
}

/// Runs `script` against a fresh owner and returns every disagreement with the model, and what the model ends
/// with.
fn run(script: &[Sent]) -> Outcome {
    let mut budget = EngineBudget::new(1 << 20);
    let entry = KeyEntry {
        principal: CLIENT,
        key: &KEY,
    };
    let Ok(ring) = KeyRing::load(&[CLIENT], &[entry], 1, &mut budget) else {
        panic!("premise: the key ring loads")
    };
    let Ok(mut owner) = Sessions::new(Role::Owner, OWNER_NONCE, CAPS, 1, &mut budget) else {
        panic!("premise: the session table fits its budget")
    };
    let mut model = Model::default();
    let mut found = Vec::new();
    for (at, &sent) in script.iter().enumerate() {
        let expected = model.answer(sent);
        let got = deliver(&mut owner, &ring, sent);
        if got != expected {
            found.push(format!(
                "step {at} {sent:?}: answered {got:?}, the displaced-nonce and floor rules give {expected:?}"
            ));
        }
        let report = owner.report();
        let counted = (
            report.stale,
            report.mismatched,
            report.activations,
            report.displacements,
        );
        let counts = (
            model.stale,
            model.mismatched,
            model.activations,
            model.displacements,
        );
        if counted != counts {
            found.push(format!(
                "step {at} {sent:?}: stale, mismatched, activations, displacements are {counted:?}, expected \
                 {counts:?}"
            ));
        }
        // A refused frame leaves the pending handshake, the active session, the epoch counter and the displaced
        // nonce as they were; a passing one moves them as the model did.
        let view = owner.view(PEER);
        let state = (view.pending, view.active, view.issued, view.displaced);
        let predicted = (model.pending, model.active, model.issued, model.displaced);
        if state != predicted {
            found.push(format!(
                "step {at} {sent:?}: pending, active, issued, displaced are {state:?}, expected {predicted:?}"
            ));
        }
        let admitted = owner.active(PEER).map(|session| session.epoch);
        if admitted != model.active.map(|(epoch, _)| epoch) {
            found.push(format!(
                "step {at} {sent:?}: the active session is {admitted:?}"
            ));
        }
        let nonces = owner.nonces(PEER);
        if nonces != model.active.map(|(_, nonce)| (OWNER_NONCE, nonce)) {
            found.push(format!(
                "step {at} {sent:?}: the active session's nonces are {nonces:?}"
            ));
        }
    }
    drop((owner, ring));
    Outcome {
        found,
        stale: model.stale,
        mismatched: model.mismatched,
        displaced: model.displaced,
        active: model.active,
    }
}

#[unit_fixture]
fn hello(nonce: [u8; 16], sequence: u64) -> Sent {
    Sent::Hello { nonce, sequence }
}

#[unit_fixture]
fn confirm(nonce: [u8; 16], epoch: u64, sequence: u64) -> Sent {
    Sent::Confirm {
        nonce,
        epoch,
        sequence,
    }
}

/// B's activation displaces A. Every later HELLO under A is `Stale` at sequences below, at and far above the ones
/// A used, takes no epoch and leaves B's session and the pending handshake as they were, and every CONFIRM under A
/// is refused `Mismatch` and activates no session. A HELLO under a third nonce C takes the next epoch and leaves A
/// displaced and B's floor in place: frames under B at or below it stay `Stale`.
#[test]
fn every_frame_under_the_displaced_nonce_is_stale_and_changes_nothing() {
    let (a, b, c) = (NONCE_A, NONCE_B, NONCE_C);
    let script = [
        hello(a, 1),        // epoch 1 pending under A
        confirm(a, 1, 2),   // activates epoch 1: A's floor is 2
        hello(b, 10),       // epoch 2 pending under B
        confirm(b, 2, 11),  // activates epoch 2 and displaces A
        hello(a, 1),        // below the sequences A used: stale
        hello(a, 2),        // at A's highest: stale
        hello(a, 3),        // one above: stale
        confirm(a, 1, 3),   // names A's displaced session: matches nothing
        confirm(a, 3, 4),   // names the epoch the next CHALLENGE takes: matches nothing
        hello(a, 1 << 40),  // far above: stale
        hello(a, u64::MAX), // the last sequence: stale
        hello(a, 0),        // zero: stale
        hello(c, 7), // a third nonce passes: epoch 3 pending, so no stale HELLO took an epoch
        hello(a, 4), // A stays displaced beside the third nonce's floor: stale
        confirm(a, 3, 5), // names the pending epoch under A, not under C: matches nothing
        hello(b, 11), // at B's floor, which the third nonce's HELLO did not reopen: stale
        hello(b, 4), // below it: stale
        confirm(b, 2, 11), // names the active session at its floor: stale
        confirm(b, 2, 9), // below it: stale
        confirm(b, 2, 12), // above it: READY repeats and the floor rises
        hello(b, 12), // at the raised floor: stale
        hello(b, 13), // rising: epoch 4 pending under B
        confirm(b, 4, 14), // activates epoch 4 under the same nonce: nothing is displaced
        hello(a, 15), // A is still the nonce the last displacement named: stale
        hello(a, u64::MAX), // stale
        confirm(a, 4, 16), // names the active epoch under A: matches nothing
    ];
    let outcome = run(&script);
    assert_eq!(
        (outcome.stale, outcome.mismatched),
        (14, 4),
        "premise: the script holds fourteen stale frames and four that match nothing"
    );
    assert_eq!(
        (outcome.displaced, outcome.active),
        (Some(a), Some((4, b))),
        "premise: the script ends with A displaced and B's second session active"
    );
    assert!(
        outcome.found.is_empty(),
        "displaced client nonce: {:#?}",
        outcome.found
    );
}

/// The displaced nonce is the one the last activation displaced: once C's activation displaces B, every HELLO
/// under B is `Stale`, above B's floor too, and no CONFIRM under B activates or repeats a session.
#[test]
fn a_second_displacement_makes_the_newly_displaced_nonce_stale() {
    let (a, b, c) = (NONCE_A, NONCE_B, NONCE_C);
    let script = [
        hello(a, 1),
        confirm(a, 1, 2), // activates epoch 1 under A
        hello(b, 10),
        confirm(b, 2, 11),  // activates epoch 2 and displaces A
        hello(c, 20),       // epoch 3 pending under C
        confirm(c, 3, 21),  // activates epoch 3 and displaces B
        hello(b, 5),        // below B's floor: stale
        hello(b, 12),       // above B's floor: stale, B is displaced
        hello(b, u64::MAX), // the last sequence: stale
        confirm(b, 2, 12),  // names B's displaced session: matches nothing
        hello(c, 21),       // at C's floor, now the active floor: stale
        hello(c, 22),       // rising under the active nonce: epoch 4 pending
        hello(b, 23),       // stale, and the pending handshake stays C's
    ];
    let outcome = run(&script);
    assert_eq!(
        (outcome.stale, outcome.mismatched),
        (5, 1),
        "premise: the script holds five stale frames and one that matches nothing"
    );
    assert_eq!(
        (outcome.displaced, outcome.active),
        (Some(b), Some((3, c))),
        "premise: the script ends with B displaced and C's session active"
    );
    assert!(
        outcome.found.is_empty(),
        "displaced client nonce: {:#?}",
        outcome.found
    );
}

/// The same frames under A without the displacement: B's handshake stays pending, A is not displaced, and every
/// HELLO under A above its floor passes and takes an epoch. The `Stale` verdicts above come from the displacement,
/// not from the frames.
#[test]
fn without_a_displacement_the_same_hellos_pass() {
    let (a, b) = (NONCE_A, NONCE_B);
    let script = [
        hello(a, 1),
        confirm(a, 1, 2),   // activates epoch 1 under A
        hello(b, 10),       // epoch 2 pending under B, which never activates
        hello(a, 3),        // one above A's floor: epoch 3 pending
        hello(a, 1 << 40),  // far above: epoch 4 pending
        hello(a, u64::MAX), // the last sequence: epoch 5 pending
    ];
    let outcome = run(&script);
    assert_eq!(
        (outcome.stale, outcome.mismatched),
        (0, 0),
        "premise: the script holds no refused frame"
    );
    assert_eq!(
        (outcome.displaced, outcome.active),
        (None, Some((1, a))),
        "premise: the script ends with no nonce displaced and A's session active"
    );
    assert!(
        outcome.found.is_empty(),
        "displaced client nonce: {:#?}",
        outcome.found
    );
}
