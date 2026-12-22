//! `Sessions::rekey` retires every active session and every pending handshake, on an owner and on a client.
//!
//! Every test starts from the same scene: an owner table and a client table for one peer, each holding an
//! active session (epoch 1) and, beside it, a pending handshake (epoch 2) whose CHALLENGE the owner sent and
//! the client accepted, with no READY yet. The client has spent that handshake's CONFIRM repeats. Each test
//! records what it saw in a value and judges the value at its end.
//!
//! - The owner: after its re-key no peer has an active session. A CONFIRM tagged under the new keys that
//!   names the handshake pending before the re-key is refused `Mismatch` and activates nothing, and so is
//!   one that names the session active before it.
//! - The client: after its re-key no peer has an active session, the peer's state holds no pending handshake
//!   and no spent CONFIRM repeat, and `confirm` is refused `Mismatch`, because no handshake is pending.
//! - Both ends re-keyed: a whole HELLO to READY exchange under the new keys and the new boot nonces
//!   activates one session on each end, and the client's CONFIRM repeats for it count from zero: exactly
//!   `CONFIRM_REPEATS` repeats are granted before `Mismatch`.
//! - No re-key: from the same scene the owner activates the pending handshake on its CONFIRM, replacing the
//!   session of epoch 1, and refuses `Mismatch` a CONFIRM naming the replaced session. The owner's test would
//!   see the same activation if a re-key kept the pending handshake.

use crate::storage::{Crc32c, EngineBudget};

use super::auth::{Authenticated, KeyEntry, KeyRing};
use super::auth_tests::{CAPS, CLIENT_NONCE, ENDPOINT, OWNER_NONCE, sealed, sessions};
use super::datagram::PeerId;
use super::frame::{Header, parse};
use super::frame_tests::bootstrap_body;
use super::requests::RequestCensus;
use super::session::{
    Activation, Admitted, Bootstrap, CONFIRM_REPEATS, Replaced, Role, SessionReject, Sessions,
};

/// The client principal, peer 0 of the owner's ring.
const CLIENT: u32 = 0x0000_0C11;
/// The key before the re-key, under key epoch 1.
const KEY: [u8; 32] = [0x11; 32];
/// The key the re-key installs, under key epoch 2.
const FRESH_KEY: [u8; 32] = [0x33; 32];
/// The boot nonces the re-key moves each end to.
const NEXT_OWNER_NONCE: [u8; 16] = [0x0B; 16];
const NEXT_CLIENT_NONCE: [u8; 16] = [0x0D; 16];
/// Peers of each table; peer 1 never bootstraps.
const PEERS: u16 = 2;
const PEER: PeerId = PeerId(0);

#[unit_fixture]
/// One end's ring over the one principal, under [`KEY`] and key epoch 1.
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
    .expect("premise: the ring loads one key")
}

#[unit_fixture]
/// The datagram of bootstrap `step`, encoded with its body and tagged under `sender`'s current keys and key
/// epoch, as its kind's direction sends it.
fn datagram(sender: &KeyRing, step: &Bootstrap) -> Vec<u8> {
    let body = bootstrap_body(step);
    let header = Header {
        kind: step.kind,
        principal: CLIENT,
        key_epoch: sender.epoch(),
        owner_nonce: step.owner_nonce,
        client_nonce: step.client_nonce,
        request: 0,
        sequence: step.sequence,
        allocation: 0,
        total: 0,
        metadata_len: 0,
        body_len: 0,
        index: 0,
        count: 0,
        offset: 0,
        datagram_len: body.len() as u32,
        grant: 0,
        status: 0,
        remaining_ms: 0,
        key: [0; 32],
        epoch: step.epoch,
        tag: [0; 16],
    };
    sealed(sender, PEER, &header, &body, step.kind.direction())
}

#[unit_fixture]
/// Tags `step` under `sender`'s keys and hands the frame, authenticated under `receiver`'s, to `handle`.
fn delivered<T>(
    sender: &KeyRing,
    receiver: &KeyRing,
    step: &Bootstrap,
    handle: impl FnOnce(&Authenticated<'_, '_>) -> T,
) -> T {
    let bytes = datagram(sender, step);
    let frame = parse(Crc32c::detect(), &bytes, false).expect("premise: the datagram is canonical");
    let frame = receiver
        .authenticate(&frame, PEER, ENDPOINT, step.kind.direction())
        .expect("premise: the receiver's ring authenticates the sender's tag");
    handle(&frame)
}

/// Both ends, each with an active session and a pending handshake beside it.
struct Scene {
    owner: Sessions,
    client: Sessions,
    owner_ring: KeyRing,
    client_ring: KeyRing,
    /// The CONFIRM that activated the session of epoch 1.
    active_confirm: Bootstrap,
    /// The client's CONFIRM for the pending handshake of epoch 2, never delivered.
    pending_confirm: Bootstrap,
}

#[unit_fixture]
/// The scene: a whole bootstrap to an active session of epoch 1, then a second HELLO and its CHALLENGE, which
/// leave a pending handshake of epoch 2 on both ends, then the client's CONFIRM repeats for it, all spent
/// and none delivered.
fn scene() -> Scene {
    let (owner_ring, client_ring) = (ring(), ring());
    let mut owner = sessions(Role::Owner, OWNER_NONCE, PEERS);
    let mut client = sessions(Role::Client, CLIENT_NONCE, PEERS);

    let hello = client.hello(PEER).expect("premise: the first HELLO");
    let challenge = delivered(&client_ring, &owner_ring, &hello, |frame| {
        owner.on_hello(frame)
    })
    .expect("premise: the owner answers the first HELLO");
    let active_confirm = delivered(&owner_ring, &client_ring, &challenge, |frame| {
        client.on_challenge(frame)
    })
    .expect("premise: the client answers the first CHALLENGE");
    let activation = delivered(&client_ring, &owner_ring, &active_confirm, |frame| {
        owner.on_confirm(frame)
    })
    .expect("premise: the owner activates the first handshake");
    delivered(&owner_ring, &client_ring, &activation.ready, |frame| {
        client.on_ready(frame)
    })
    .expect("premise: the client activates on the first READY");

    let hello = client.hello(PEER).expect("premise: the second HELLO");
    let challenge = delivered(&client_ring, &owner_ring, &hello, |frame| {
        owner.on_hello(frame)
    })
    .expect("premise: the owner answers the second HELLO");
    let mut pending_confirm = delivered(&owner_ring, &client_ring, &challenge, |frame| {
        client.on_challenge(frame)
    })
    .expect("premise: the client accepts the second CHALLENGE");
    for _ in 0..CONFIRM_REPEATS {
        pending_confirm = client
            .confirm(PEER)
            .expect("premise: the pending handshake grants its CONFIRM repeats");
    }

    let session = Some(Admitted {
        peer: PEER,
        epoch: 1,
        caps: CAPS,
    });
    assert_eq!(
        (owner.active(PEER), client.active(PEER)),
        (session, session),
        "premise: both ends hold the session of epoch 1"
    );
    assert_eq!(
        (active_confirm.epoch, pending_confirm.epoch),
        (1, 2),
        "premise: the pending handshake is the owner's second epoch"
    );
    assert_eq!(
        client.confirm(PEER),
        Err(SessionReject::Mismatch),
        "premise: the pending handshake's CONFIRM repeats are spent"
    );
    Scene {
        owner,
        client,
        owner_ring,
        client_ring,
        active_confirm,
        pending_confirm,
    }
}

#[unit_fixture]
/// Re-keys the quiescent `table` and its `ring` to [`FRESH_KEY`] under key epoch 2 and boot `nonce`.
fn rekey(table: &mut Sessions, ring: &mut KeyRing, nonce: [u8; 16]) {
    let entries = [KeyEntry {
        principal: CLIENT,
        key: &FRESH_KEY,
    }];
    assert_eq!(
        table.rekey(ring, &entries, 2, nonce, RequestCensus::default()),
        Ok(()),
        "premise: a quiescent re-key runs"
    );
    assert_eq!(
        (ring.epoch(), table.nonce()),
        (2, nonce),
        "premise: the re-key moved the key epoch and the boot nonce"
    );
}

/// The sessions `table` holds for every peer of the table, in peer order.
fn active(table: &Sessions) -> Vec<Option<Admitted>> {
    (0..PEERS).map(|peer| table.active(PeerId(peer))).collect()
}

/// `confirm` at bootstrap sequence `sequence`, a sequence above every one the scene used.
fn at(confirm: &Bootstrap, sequence: u64) -> Bootstrap {
    Bootstrap {
        sequence,
        ..*confirm
    }
}

/// What an owner showed after the scene: its sessions, then its answer to a CONFIRM naming the handshake
/// that was pending, its sessions after it, its answer to a CONFIRM naming the session that was active, and
/// its sessions after that.
#[derive(Debug, PartialEq)]
struct OwnerRecord {
    before: Vec<Option<Admitted>>,
    pending: Result<Activation, SessionReject>,
    after_pending: Vec<Option<Admitted>>,
    active: Result<Activation, SessionReject>,
    after_active: Vec<Option<Admitted>>,
}

#[unit_fixture]
/// Sends the owner the two CONFIRMs of the scene, tagged under the client ring's current keys, and records
/// its answers.
fn confirm_both(scene: &mut Scene) -> OwnerRecord {
    let before = active(&scene.owner);
    let step = at(&scene.pending_confirm, 100);
    let pending = delivered(&scene.client_ring, &scene.owner_ring, &step, |frame| {
        scene.owner.on_confirm(frame)
    });
    let after_pending = active(&scene.owner);
    let step = at(&scene.active_confirm, 101);
    let active_answer = delivered(&scene.client_ring, &scene.owner_ring, &step, |frame| {
        scene.owner.on_confirm(frame)
    });
    OwnerRecord {
        before,
        pending,
        after_pending,
        active: active_answer,
        after_active: active(&scene.owner),
    }
}

#[test]
fn an_owner_rekey_retires_the_session_and_the_pending_handshake() {
    let mut scene = scene();
    rekey(&mut scene.owner, &mut scene.owner_ring, NEXT_OWNER_NONCE);
    // The client ring moves to the same keys so that its tags authenticate; the client table is not used.
    rekey(&mut scene.client, &mut scene.client_ring, NEXT_CLIENT_NONCE);
    let mismatched = scene.owner.report().mismatched;
    let record = confirm_both(&mut scene);
    let counted = scene.owner.report().mismatched - mismatched;
    drop(scene);

    let none = vec![None; usize::from(PEERS)];
    assert_eq!(
        record,
        OwnerRecord {
            before: none.clone(),
            pending: Err(SessionReject::Mismatch),
            after_pending: none.clone(),
            active: Err(SessionReject::Mismatch),
            after_active: none,
        },
        "an owner's re-key retires every session and every pending handshake, so a CONFIRM under \
         the new keys that names either is a mismatch and activates nothing"
    );
    assert_eq!(
        counted, 2,
        "each CONFIRM that names a retired handshake counts as mismatched"
    );
}

#[test]
fn a_client_rekey_retires_the_session_and_the_pending_handshake() {
    let mut scene = scene();
    let held = scene.client.view(PEER);
    rekey(&mut scene.client, &mut scene.client_ring, NEXT_CLIENT_NONCE);
    let view = scene.client.view(PEER);
    let sessions = active(&scene.client);
    let confirm = scene.client.confirm(PEER);
    let after = active(&scene.client);
    drop(scene);

    assert_eq!(
        (held.pending.map(|(epoch, _)| epoch), held.confirm_repeats),
        (Some(2), CONFIRM_REPEATS),
        "premise: before the re-key the client holds the pending handshake of epoch 2 with its \
         CONFIRM repeats spent, so `confirm` is refused whether or not the handshake is kept"
    );
    assert_eq!(
        (view.pending, view.confirm_repeats),
        (None, 0),
        "a client's re-key leaves no pending handshake and no spent CONFIRM repeat"
    );
    let none = vec![None; usize::from(PEERS)];
    assert_eq!(
        (sessions, confirm, after),
        (none.clone(), Err(SessionReject::Mismatch), none),
        "a client's re-key retires every session and every pending handshake, so no CONFIRM \
         repeat is left to send"
    );
}

#[test]
fn an_exchange_under_the_new_keys_activates_with_confirm_repeats_from_zero() {
    let mut scene = scene();
    rekey(&mut scene.owner, &mut scene.owner_ring, NEXT_OWNER_NONCE);
    rekey(&mut scene.client, &mut scene.client_ring, NEXT_CLIENT_NONCE);
    let Scene {
        mut owner,
        mut client,
        owner_ring,
        client_ring,
        ..
    } = scene;

    let hello = client
        .hello(PEER)
        .expect("premise: a HELLO after the re-key");
    let challenge = delivered(&client_ring, &owner_ring, &hello, |frame| {
        owner.on_hello(frame)
    })
    .expect("premise: the owner answers a HELLO under the new keys");
    let mut confirm = delivered(&owner_ring, &client_ring, &challenge, |frame| {
        client.on_challenge(frame)
    })
    .expect("premise: the client answers a CHALLENGE under the new keys");
    let mut repeats = 0;
    let refused = loop {
        match client.confirm(PEER) {
            Ok(repeat) => {
                confirm = repeat;
                repeats += 1;
            }
            Err(refused) => break refused,
        }
        assert!(
            repeats <= CONFIRM_REPEATS,
            "premise: the repeats are bounded"
        );
    };
    let activation = delivered(&client_ring, &owner_ring, &confirm, |frame| {
        owner.on_confirm(frame)
    });
    let ready = activation.map(|activation| {
        delivered(&owner_ring, &client_ring, &activation.ready, |frame| {
            client
                .on_ready(frame)
                .map(|(admitted, replaced, _)| (admitted, replaced))
        })
    });
    let nonces = (
        (challenge.owner_nonce, challenge.client_nonce),
        (confirm.owner_nonce, confirm.client_nonce),
    );
    let held = (active(&owner), active(&client));
    drop((owner, client));

    let both = (NEXT_OWNER_NONCE, NEXT_CLIENT_NONCE);
    assert_eq!(
        nonces,
        (both, both),
        "the exchange after the re-key runs under each end's new boot nonce"
    );
    assert_eq!(
        (repeats, refused),
        (CONFIRM_REPEATS, SessionReject::Mismatch),
        "the CONFIRM repeats of a handshake after the re-key count from zero"
    );
    let session = Admitted {
        peer: PEER,
        epoch: challenge.epoch,
        caps: CAPS,
    };
    assert_eq!(
        ready,
        Ok(Ok((session, None))),
        "the exchange activates the client's session and replaces none, the re-key having \
         retired the session before it"
    );
    let one = vec![Some(session), None];
    assert_eq!(
        held,
        (one.clone(), one),
        "each end holds the one session the exchange under the new keys activated"
    );
}

#[test]
fn without_a_rekey_the_pending_handshake_confirms_and_replaces_the_session() {
    let mut scene = scene();
    let record = confirm_both(&mut scene);
    let client = active(&scene.client);
    drop(scene);

    let was = Admitted {
        peer: PEER,
        epoch: 1,
        caps: CAPS,
    };
    let now = Admitted { epoch: 2, ..was };
    assert_eq!(
        (&record.before, &client),
        (&vec![Some(was), None], &vec![Some(was), None]),
        "with no re-key both ends keep the session of epoch 1"
    );
    assert_eq!(
        (
            record
                .pending
                .map(|activation| (activation.ready.epoch, activation.replaced)),
            &record.after_pending,
        ),
        (
            Ok((
                2,
                Some(Replaced {
                    epoch: 1,
                    displaced: false,
                })
            )),
            &vec![Some(now), None],
        ),
        "with no re-key the CONFIRM naming the pending handshake activates it over the session of epoch 1"
    );
    assert_eq!(
        (record.active.map(|_| ()), &record.after_active),
        (Err(SessionReject::Mismatch), &vec![Some(now), None]),
        "with no re-key the CONFIRM naming the replaced session matches nothing and changes nothing"
    );
}
