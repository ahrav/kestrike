//! The errors of `Sessions::rekey`: `Busy` with the census while any request is active or
//! draining, else `Keys` when the ring refuses the entries; either leaves the ring and the sessions unchanged.
//!
//! The documentation of `Sessions::rekey` states these errors.
//!
//! Each run bootstraps a client table and an owner table of `net::auth_tests`' fixtures to an active session.
//! One fixture then starts a second handshake as far as the client's CONFIRM, so both tables hold an active
//! session and a pending handshake; the other holds the active session alone. The run then calls
//! `Sessions::rekey` itself on each table with one census, a replacement key, key epoch 2 and a new boot
//! nonce. The owner endpoint is not used: `Owner::rekey` refuses on its own census before it reaches the table.
//!
//! - A census with only active requests, only draining requests, or both must be refused `RekeyError::Busy`
//!   carrying that census, and the table's state must equal the state before the call: the ring's key epoch
//!   and its sealed probe frames, `nonce()`, the active session with its nonces, the pending handshake and the
//!   report.
//! - A quiescent census with entries the ring refuses must return `RekeyError::Keys` with the same state kept.
//! - After the refusals of a run the client's next HELLO and the owner's CHALLENGE to it carry the first boot
//!   nonces.
//! - The sibling runs the same steps with a census of retired slots only. The re-key must succeed: the ring
//!   moves to key epoch 2 and seals its probe frame differently, the table moves to the new boot nonce, and the
//!   active session and the pending handshake end.

use super::auth::{KeyEntry, KeyError, KeyRing};
use super::auth_tests::{
    CAPS, CLIENT, CLIENT_NONCE, OTHER, OTHER_KEY, OWNER_NONCE, bootstrap_datagram,
    delivered_between, rings, sessions,
};
use super::datagram::PeerId;
use super::frame::{Direction, Kind};
use super::requests::RequestCensus;
use super::session::{Admitted, Bootstrap, PeerView, RekeyError, Role, SessionReport, Sessions};

/// The key a re-key installs in place of the client principal's first key.
const FRESH_KEY: [u8; 32] = [0x33; 32];
/// The boot nonce a re-key moves a table to.
const NEXT_NONCE: [u8; 16] = [0x0B; 16];
/// The key epoch the rings load at, and the one a re-key moves them to.
const KEY_EPOCH: u32 = 1;
const NEXT_KEY_EPOCH: u32 = 2;
/// What a refused bootstrap step of the fixture says.
const TAKEN: &str = "premise: the bootstrap step is taken";

/// One end of the protocol: its session table and its key ring.
struct End {
    table: Sessions,
    ring: KeyRing,
    /// The ring's peers.
    peers: u16,
}

/// What a re-key may change at one end.
#[derive(Debug, Clone, PartialEq, Eq)]
struct State {
    key_epoch: u32,
    /// One fixed frame as the ring seals it for each of its peers, which differs exactly when the tag does.
    sealed: Vec<Vec<u8>>,
    nonce: [u8; 16],
    active: Option<Admitted>,
    nonces: Option<([u8; 16], [u8; 16])>,
    view: PeerView,
    report: SessionReport,
}

impl End {
    fn state(&self) -> State {
        let probe = Bootstrap {
            tenure: None,
            peer: PeerId(0),
            kind: Kind::Hello,
            owner_nonce: [0; 16],
            client_nonce: [0x5C; 16],
            epoch: 0,
            caps: CAPS,
            sequence: 9,
        };
        State {
            key_epoch: self.ring.epoch(),
            sealed: (0..self.peers)
                .map(|peer| {
                    bootstrap_datagram(&self.ring, PeerId(peer), &probe, Direction::ClientToOwner)
                })
                .collect(),
            nonce: self.table.nonce(),
            active: self.table.active(PeerId(0)),
            nonces: self.table.nonces(PeerId(0)),
            view: self.table.view(PeerId(0)),
            report: self.table.report(),
        }
    }

    #[unit_fixture]
    /// Calls `Sessions::rekey` with `entries`, key epoch [`NEXT_KEY_EPOCH`], boot [`NEXT_NONCE`] and `census`.
    fn rekey(&mut self, entries: &[KeyEntry<'_>], census: RequestCensus) -> Result<(), RekeyError> {
        self.table
            .rekey(&mut self.ring, entries, NEXT_KEY_EPOCH, NEXT_NONCE, census)
    }
}

#[unit_fixture]
/// An owner end and a client end, each holding an active session for its peer 0 and, with `pending`, a
/// pending handshake beside it.
fn ends(pending: bool) -> (End, End) {
    let (owner_ring, client_ring) = rings();
    let mut owner = End {
        table: sessions(Role::Owner, OWNER_NONCE, 2),
        ring: owner_ring,
        peers: 2,
    };
    let mut client = End {
        table: sessions(Role::Client, CLIENT_NONCE, 1),
        ring: client_ring,
        peers: 1,
    };

    let hello = client
        .table
        .hello(PeerId(0))
        .expect("premise: the client sends its HELLO");
    let challenge = delivered_between(&owner.ring, &client.ring, &hello, |frame| {
        owner.table.on_hello(frame)
    })
    .expect(TAKEN);
    let confirm = delivered_between(&owner.ring, &client.ring, &challenge, |frame| {
        client.table.on_challenge(frame)
    })
    .expect(TAKEN);
    let activation = delivered_between(&owner.ring, &client.ring, &confirm, |frame| {
        owner.table.on_confirm(frame)
    })
    .expect(TAKEN);
    delivered_between(&owner.ring, &client.ring, &activation.ready, |frame| {
        client.table.on_ready(frame).map(|_| ())
    })
    .expect(TAKEN);

    if pending {
        let hello = client
            .table
            .hello(PeerId(0))
            .expect("premise: the client sends a second HELLO");
        let challenge = delivered_between(&owner.ring, &client.ring, &hello, |frame| {
            owner.table.on_hello(frame)
        })
        .expect(TAKEN);
        delivered_between(&owner.ring, &client.ring, &challenge, |frame| {
            client.table.on_challenge(frame)
        })
        .expect(TAKEN);
    }

    for (name, end) in [("owner", &owner), ("client", &client)] {
        let state = end.state();
        assert!(
            state.active.is_some() && state.view.active.is_some(),
            "premise: the {name} table holds an active session"
        );
        assert_eq!(
            state.view.pending.is_some(),
            pending,
            "premise: the {name} table holds a pending handshake exactly in the fixture that starts one"
        );
        assert_eq!(
            (state.key_epoch, state.nonce != NEXT_NONCE),
            (KEY_EPOCH, true),
            "premise: the {name} end starts at the first key epoch and its own boot nonce"
        );
    }
    (owner, client)
}

#[unit_fixture]
/// After the refused re-keys the client's next HELLO carries its first boot nonce and the owner's CHALLENGE
/// to it carries the owner's.
fn next_handshake_carries_the_first_nonces(owner: &mut End, client: &mut End) {
    let hello = client
        .table
        .hello(PeerId(0))
        .expect("the client sends a HELLO after the refused re-keys");
    let challenge = delivered_between(&owner.ring, &client.ring, &hello, |frame| {
        owner.table.on_hello(frame)
    })
    .expect("the owner answers the HELLO after the refused re-keys");
    assert_eq!(
        (hello.client_nonce, challenge.owner_nonce),
        (CLIENT_NONCE, OWNER_NONCE),
        "after the refused re-keys the next HELLO and CHALLENGE carry the first boot nonces"
    );
}

#[unit_fixture]
/// The replacement keys each end's ring accepts: [`FRESH_KEY`] for the client principal, and on the owner the
/// other principal's key as it was.
fn fresh(peers: u16) -> Vec<KeyEntry<'static>> {
    let mut entries = vec![KeyEntry {
        principal: CLIENT,
        key: &FRESH_KEY,
    }];
    if peers == 2 {
        entries.push(KeyEntry {
            principal: OTHER,
            key: &OTHER_KEY,
        });
    }
    entries
}

#[unit_fixture]
/// Re-keys both ends under `census`, with and without a pending handshake, and requires `Busy` with that
/// census, every end's state as it was, and the first boot nonces in the next HELLO and CHALLENGE.
fn refused_busy(census: RequestCensus) {
    assert!(
        census.live() > 0,
        "premise: the census holds a live request"
    );
    for pending in [true, false] {
        let (mut owner, mut client) = ends(pending);
        for (name, end) in [("owner", &mut owner), ("client", &mut client)] {
            let before = end.state();
            let entries = fresh(end.peers);
            assert_eq!(
                end.rekey(&entries, census),
                Err(RekeyError::Busy { census }),
                "the {name} table refuses a re-key `Busy` with the census while {} requests are active and {} draining",
                census.active,
                census.draining
            );
            assert_eq!(
                end.state(),
                before,
                "a re-key refused `Busy` leaves the {name} end's ring and sessions unchanged"
            );
        }
        next_handshake_carries_the_first_nonces(&mut owner, &mut client);
    }
}

/// A census of active requests only is refused `Busy`, with and without retired slots, and changes nothing.
#[test]
fn a_rekey_is_refused_busy_while_a_request_is_active() {
    for retired in [0, 5] {
        refused_busy(RequestCensus {
            active: 1,
            draining: 0,
            retired,
        });
    }
}

/// A census of draining requests only is refused `Busy`, with and without retired slots, and changes nothing.
#[test]
fn a_rekey_is_refused_busy_while_a_request_drains() {
    for (draining, retired) in [(1, 0), (1, 5), (3, 0)] {
        refused_busy(RequestCensus {
            active: 0,
            draining,
            retired,
        });
    }
}

/// A census of active and draining requests is refused `Busy` and changes nothing.
#[test]
fn a_rekey_is_refused_busy_while_requests_are_active_and_draining() {
    refused_busy(RequestCensus {
        active: 2,
        draining: 3,
        retired: 1,
    });
}

/// With no live request, entries the ring refuses return `Keys` and change nothing: a key for an unconfigured principal, and the ring's own key epoch.
#[test]
fn a_quiescent_rekey_with_refused_keys_changes_nothing() {
    let census = RequestCensus {
        active: 0,
        draining: 0,
        retired: 7,
    };
    for pending in [true, false] {
        let (mut owner, mut client) = ends(pending);
        for (name, end) in [("owner", &mut owner), ("client", &mut client)] {
            let before = end.state();
            let mut unknown = fresh(end.peers);
            unknown[0].principal = 0x0000_0C33;
            let refusal = end.rekey(&unknown, census);
            assert!(
                matches!(refusal, Err(RekeyError::Keys(_))),
                "the {name} table returns `Keys` when the ring refuses the entries, got {refusal:?}"
            );
            assert_eq!(
                end.state(),
                before,
                "a re-key refused `Keys` leaves the {name} end's ring and sessions unchanged"
            );
            let entries = fresh(end.peers);
            assert_eq!(
                end.table
                    .rekey(&mut end.ring, &entries, KEY_EPOCH, NEXT_NONCE, census),
                Err(RekeyError::Keys(KeyError::SameEpoch { epoch: KEY_EPOCH })),
                "the {name} table returns the ring's refusal of its own key epoch"
            );
            assert_eq!(
                end.state(),
                before,
                "a re-key refused for its key epoch leaves the {name} end's ring and sessions unchanged"
            );
        }
        next_handshake_carries_the_first_nonces(&mut owner, &mut client);
    }
}

/// The sibling: the same steps under a census of retired slots only re-key both ends.
#[test]
fn a_rekey_with_only_retired_slots_succeeds() {
    let census = RequestCensus {
        active: 0,
        draining: 0,
        retired: 7,
    };
    assert_eq!(
        census.live(),
        0,
        "premise: the census holds no live request"
    );
    let (owner, client) = ends(true);
    for (name, mut end) in [("owner", owner), ("client", client)] {
        let before = end.state();
        let entries = fresh(end.peers);
        assert_eq!(
            end.rekey(&entries, census),
            Ok(()),
            "the {name} table re-keys when the census holds only retired slots"
        );
        let after = end.state();
        assert_eq!(
            (after.key_epoch, after.nonce),
            (NEXT_KEY_EPOCH, NEXT_NONCE),
            "the {name} end moved to the new key epoch and boot nonce"
        );
        assert_ne!(
            after.sealed[0], before.sealed[0],
            "the {name} ring tags under the replacement key"
        );
        assert_eq!(
            (
                after.active,
                after.nonces,
                after.view.active,
                after.view.pending
            ),
            (None, None, None, None),
            "the {name} table's active session and pending handshake ended"
        );
    }
}

/// A refused re-key keeps the CONFIRM repeat a client spent on its pending handshake. The client repeats its
/// CONFIRM once and then re-keys twice toward the ring's own key epoch, which the ring refuses: under a census
/// with a live request the refusal is `Busy`, since the census is checked ahead of the ring, and under a
/// quiescent census it is `Keys`. Each refusal leaves the client's state as it was, the spent repeat included.
#[test]
fn a_refused_rekey_keeps_the_confirm_repeat_a_client_spent() {
    let (_, mut client) = ends(true);
    client.table.confirm(PeerId(0)).expect(TAKEN);
    let before = client.state();
    assert_eq!(
        before.view.confirm_repeats, 1,
        "premise: the client's pending handshake has spent one CONFIRM repeat"
    );
    let entries = fresh(client.peers);
    let live = RequestCensus {
        active: 1,
        draining: 0,
        retired: 0,
    };
    assert_eq!(
        client
            .table
            .rekey(&mut client.ring, &entries, KEY_EPOCH, NEXT_NONCE, live),
        Err(RekeyError::Busy { census: live }),
        "a live request refuses the re-key `Busy` ahead of the ring's refusal of its own key epoch"
    );
    assert_eq!(
        client.state(),
        before,
        "a re-key refused `Busy` leaves the spent CONFIRM repeat counted"
    );
    assert_eq!(
        client.table.rekey(
            &mut client.ring,
            &entries,
            KEY_EPOCH,
            NEXT_NONCE,
            RequestCensus::default()
        ),
        Err(RekeyError::Keys(KeyError::SameEpoch { epoch: KEY_EPOCH })),
        "premise: with no live request the same re-key is refused `Keys` for the ring's own key epoch"
    );
    assert_eq!(
        client.state(),
        before,
        "a re-key refused `Keys` leaves the spent CONFIRM repeat counted"
    );
}
