//! `Sessions::rekey` moves a table to its new boot nonce.
//!
//! The module documentation of `net::session` states this property as its re-key invariant.
//!
//! An owner table and a client table, each with its own ring of the one key the two ends share, run one
//! bootstrap under their first boot nonces. Each table is then re-keyed with a quiescent census to a new
//! key, key epoch 2 and a new nonzero boot nonce. After it `Sessions::nonce` returns the new nonce, the
//! client's next HELLO carries it as `client_nonce`, the owner's CHALLENGE to that HELLO carries its own
//! new nonce as `owner_nonce`, and the session the handshake activates reports both new nonces through
//! `Sessions::nonces` on both ends.
//!
//! `net::rekey_refusal_tests` holds the refused re-keys, which keep the old nonce.

use super::auth::{Authenticated, KeyEntry, KeyRing};
use super::auth_tests::{authenticate, bootstrap_header, parsed, sealed};
use super::datagram::PeerId;
use super::frame::Header;
use super::frame_tests::bootstrap_body;
use super::requests::RequestCensus;
use super::session::{Bootstrap, Caps, Role, Sessions};
use crate::storage::EngineBudget;

const PRINCIPAL: u32 = 0x0000_0D07;
const FIRST_KEY: [u8; 32] = [0x51; 32];
const NEXT_KEY: [u8; 32] = [0x52; 32];
const OWNER_BOOT: [u8; 16] = [0xA1; 16];
const CLIENT_BOOT: [u8; 16] = [0xC1; 16];
const OWNER_NEXT: [u8; 16] = [0xA2; 16];
const CLIENT_NEXT: [u8; 16] = [0xC2; 16];
/// Each end has one peer, the other end.
const PEER: PeerId = PeerId(0);
const CAPS: Caps = Caps {
    slots: 64,
    window: 32,
};
const QUIESCENT: RequestCensus = RequestCensus {
    active: 0,
    draining: 0,
    retired: 0,
};

#[unit_fixture]
fn entries(key: &[u8; 32]) -> [KeyEntry<'_>; 1] {
    [KeyEntry {
        principal: PRINCIPAL,
        key,
    }]
}

#[unit_fixture]
/// One end's ring: the first key for the one principal, the other end as peer 0, key epoch 1.
fn ring() -> KeyRing {
    KeyRing::load(
        &[PRINCIPAL],
        &entries(&FIRST_KEY),
        1,
        &mut EngineBudget::new(1 << 20),
    )
    .expect("one well-formed key loads")
}

fn table(role: Role, boot: [u8; 16]) -> Sessions {
    Sessions::new(role, boot, CAPS, 1, &mut EngineBudget::new(1 << 20)).expect("a one-peer table")
}

#[unit_fixture]
/// Sends bootstrap step `step` from the end that holds ring `from` to the end that holds ring `to`: seals it
/// with its control body under `from`'s key epoch, which is 2 after the re-key, parses and authenticates it
/// under `to`, and hands the authenticated frame to `take`.
fn deliver<T>(
    from: &KeyRing,
    to: &KeyRing,
    step: &Bootstrap,
    take: impl FnOnce(&Authenticated<'_, '_>) -> T,
) -> T {
    let body = bootstrap_body(step);
    let direction = step.kind.direction();
    let header = Header {
        key_epoch: from.epoch(),
        datagram_len: u32::try_from(body.len()).expect("a short control body"),
        ..bootstrap_header(step, PRINCIPAL)
    };
    let bytes = sealed(from, PEER, &header, &body, direction);
    let frame = parsed(&bytes);
    let frame = authenticate(to, &frame, PEER, direction)
        .expect("the receiver's ring authenticates the sender's frame");
    take(&frame)
}

/// One end: its session table and its ring.
struct End {
    table: Sessions,
    ring: KeyRing,
}

#[unit_fixture]
/// An owner and a client under their first boot nonces and the first key.
fn ends() -> (End, End) {
    (
        End {
            table: table(Role::Owner, OWNER_BOOT),
            ring: ring(),
        },
        End {
            table: table(Role::Client, CLIENT_BOOT),
            ring: ring(),
        },
    )
}

#[unit_fixture]
/// Runs one whole bootstrap from the client's HELLO to its READY and returns the HELLO and the CHALLENGE.
fn bootstrap(owner: &mut End, client: &mut End) -> (Bootstrap, Bootstrap) {
    let hello = client.table.hello(PEER).expect("the client's HELLO");
    let challenge = deliver(&client.ring, &owner.ring, &hello, |frame| {
        owner.table.on_hello(frame)
    })
    .expect("the owner's CHALLENGE");
    let confirm = deliver(&owner.ring, &client.ring, &challenge, |frame| {
        client.table.on_challenge(frame)
    })
    .expect("the client's CONFIRM");
    let ready = deliver(&client.ring, &owner.ring, &confirm, |frame| {
        owner.table.on_confirm(frame)
    })
    .expect("the owner's READY")
    .ready;
    deliver(&owner.ring, &client.ring, &ready, |frame| {
        client.table.on_ready(frame).map(|_| ())
    })
    .expect("the client takes READY");
    (hello, challenge)
}

/// One end's boot nonce, its ring's key epoch and its active session's owner and client nonces.
type Reading = ([u8; 16], u32, Option<([u8; 16], [u8; 16])>);

/// What a test reads from one end.
fn read(end: &End) -> Reading {
    (end.table.nonce(), end.ring.epoch(), end.table.nonces(PEER))
}

/// A quiescent re-key moves a client table and an owner table to their new boot nonces: `nonce()` returns
/// them, the next HELLO and CHALLENGE carry them, and the session the next handshake activates reports them.
#[test]
fn a_quiescent_rekey_moves_each_table_to_its_new_boot_nonce() {
    let (mut owner, mut client) = ends();
    bootstrap(&mut owner, &mut client);
    let first = Some((OWNER_BOOT, CLIENT_BOOT));
    assert_eq!(
        (read(&owner), read(&client)),
        ((OWNER_BOOT, 1, first), (CLIENT_BOOT, 1, first)),
        "premise: the first bootstrap activated a session under the first boot nonces"
    );

    let client_rekey = client.table.rekey(
        &mut client.ring,
        &entries(&NEXT_KEY),
        2,
        CLIENT_NEXT,
        QUIESCENT,
    );
    let owner_rekey = owner.table.rekey(
        &mut owner.ring,
        &entries(&NEXT_KEY),
        2,
        OWNER_NEXT,
        QUIESCENT,
    );
    let after = (read(&owner), read(&client));
    assert_eq!(
        (owner_rekey, client_rekey),
        (Ok(()), Ok(())),
        "premise: a quiescent re-key to a new key epoch succeeds"
    );
    assert_eq!(
        after,
        ((OWNER_NEXT, 2, None), (CLIENT_NEXT, 2, None)),
        "each re-keyed table returns its new boot nonce, under key epoch 2 and with its session retired"
    );

    let (hello, challenge) = bootstrap(&mut owner, &mut client);
    assert_eq!(
        (hello.client_nonce, hello.owner_nonce),
        (CLIENT_NEXT, [0; 16]),
        "the client's HELLO after the re-key carries its new boot nonce"
    );
    assert_eq!(
        (challenge.owner_nonce, challenge.client_nonce),
        (OWNER_NEXT, CLIENT_NEXT),
        "the owner's CHALLENGE after the re-key carries its new boot nonce and echoes the client's"
    );
    let next = Some((OWNER_NEXT, CLIENT_NEXT));
    assert_eq!(
        (read(&owner), read(&client)),
        ((OWNER_NEXT, 2, next), (CLIENT_NEXT, 2, next)),
        "the session activated after the re-key reports both new boot nonces on both ends"
    );
}
