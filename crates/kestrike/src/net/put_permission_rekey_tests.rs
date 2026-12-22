//! PUT permission of listed and unlisted peers across a re-key.
//!
//! PUT permission comes only from
//! configuration. `PutPermits::load` grants exactly the listed principals, nothing grants or revokes permission
//! afterwards, and a peer the configuration does not list holds no permission.
//!
//! Each test starts an owner of two principals with a PUT grant list, bootstraps one client per principal under the
//! first keys, and reads two things for each peer: `Owner::put_permission`, and what a client PUT does. A refused
//! PUT is one the client ends `Failed(PermissionDenied)` while the owner counts no begun upload and its request
//! census stays as it was; an admitted PUT is one the owner counts begun, holding one more active request, while
//! the client has no outcome yet. The owner is then re-keyed to new keys at key epoch 2, a second client per
//! principal bootstraps under the new keys on the same link, and the same readings are taken again.
//!
//! The first test lists only the first principal, the second lists nobody, and the sibling lists both.

use std::cell::RefCell;
use std::rc::Rc;

use super::auth::KeyEntry;
use super::client::{Client, ClientMemory};
use super::datagram::PeerId;
use super::fetch::Releases;
use super::frame::Status;
use super::link::{Faults, LinkEnd, Net, network};
use super::owner_tests::{
    OWNER, PRINCIPALS, TestOwner, client_config, configured_client, drive, key, open, pool,
};
use super::put_tests::start_owner;
use super::requests::{RequestCensus, RequestTable};
use super::upload::UploadOutcome;
use crate::storage::owner_fixture::{SimControl, arena, storage};
use crate::storage::{CacheVersion, EngineBudget};

/// The keys the owner is re-keyed to, one per principal.
const NEXT_KEYS: [[u8; 32]; 2] = [[0x7E; 32], [0x7F; 32]];
/// How long a PUT may wait, far past every turn a test drives.
const WAIT_US: u64 = 30_000_000;
/// Turns one PUT is driven for when no reply decides it: many resend intervals of the client's BEGIN.
const TURNS: u64 = 400;

/// What one client PUT did: the client's outcome, the uploads the owner counted begun during it, and the owner's
/// request census before and after it.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
struct Attempt {
    outcome: Option<UploadOutcome>,
    begun: u64,
    census: (RequestCensus, RequestCensus),
}

/// The attempt of a peer without permission, from the census `before` it: refused `PermissionDenied`, no upload
/// begun, the census unchanged.
fn refused(before: RequestCensus) -> Attempt {
    Attempt {
        outcome: Some(UploadOutcome::Failed(Status::PermissionDenied)),
        begun: 0,
        census: (before, before),
    }
}

/// The attempt of a peer with permission, from the census `before` it: no outcome yet, one upload begun, one more
/// active request.
fn admitted(before: RequestCensus) -> Attempt {
    Attempt {
        outcome: None,
        begun: 1,
        census: (
            before,
            RequestCensus {
                active: before.active + 1,
                ..before
            },
        ),
    }
}

/// The readings of one side of the re-key: each peer's `Owner::put_permission` and each peer's PUT attempt.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
struct Readings {
    permission: [Result<(), Status>; 2],
    attempts: [Attempt; 2],
}

#[unit_fixture]
/// One PUT of `name` from `client`, driven until the client has an outcome or holds the owner's fill serial, and
/// read. An admitted PUT is then cancelled and the owner driven until it holds no request, so the next reading
/// and the re-key start from a quiescent owner.
fn attempt<'m>(
    client: &mut Client<'m, LinkEnd<'m>>,
    owner: &mut TestOwner<'_, '_, '_>,
    control: &SimControl,
    nets: &[Rc<RefCell<Net<'_>>>],
    turn: &mut u64,
    name: u8,
) -> Attempt {
    let (before, begun) = (owner.census(), owner.put_report().begun);
    assert_eq!(
        before.live(),
        0,
        "premise: the owner holds no request before the PUT"
    );
    let id = client
        .put(key(name), CacheVersion(0), *turn * 100, WAIT_US)
        .expect("premise: a client with an active session starts a PUT");
    *turn = drive(
        &mut [&mut *client],
        owner,
        control,
        nets,
        *turn,
        TURNS,
        |clients| {
            clients[0].put_outcome(id).is_some()
                || clients[0]
                    .put_receipt(id)
                    .is_some_and(|(serial, _, _)| serial != 0)
        },
    );
    let read = Attempt {
        outcome: client.put_outcome(id),
        begun: owner.put_report().begun - begun,
        census: (before, owner.census()),
    };
    if read.outcome.is_none() {
        client.cancel(id);
    }
    let start = *turn;
    while owner.census().live() != 0 {
        assert!(
            *turn < start + 5_000,
            "premise: a cancelled PUT leaves the owner: {:?}",
            owner.census()
        );
        *turn = drive(&mut [&mut *client], owner, control, nets, *turn, 1, |_| {
            false
        });
    }
    read
}

#[unit_fixture]
/// Both peers' readings, the second peer's PUT first.
fn readings<'m>(
    clients: &mut [Client<'m, LinkEnd<'m>>; 2],
    owner: &mut TestOwner<'_, '_, '_>,
    control: &SimControl,
    nets: &[Rc<RefCell<Net<'_>>>],
    turn: &mut u64,
    names: [u8; 2],
) -> Readings {
    let permission = [
        owner.put_permission(PeerId(0)),
        owner.put_permission(PeerId(1)),
    ];
    let [first, second] = clients;
    let second = attempt(second, owner, control, nets, turn, names[1]);
    let first = attempt(first, owner, control, nets, turn, names[0]);
    Readings {
        permission,
        attempts: [first, second],
    }
}

#[unit_fixture]
/// The readings before and after a re-key of an owner started with PUT granted to the principals of `put`.
fn across_a_rekey(put: &[u32]) -> [Readings; 2] {
    let storage = storage(8);
    let buffers = arena(8);
    let receive = pool();
    let pools = [pool(), pool(), pool(), pool()];
    let releases =
        [0; 4].map(|_| Releases::new(4, &mut EngineBudget::new(1 << 20)).expect("a release set"));
    let sourcing = [arena(4), arena(4), arena(4), arena(4)];
    let sources = |n: usize| {
        super::memory::sources(&sourcing[n], 4, &mut EngineBudget::new(1 << 20))
            .expect("four source slots")
    };
    let clean = [Faults::default(); 2];
    let (end0, owner0, net0) = network(64, 8384, 41, clean);
    let (end1, owner1, net1) = network(64, 8384, 42, clean);
    // A second end on each client's side of its link, for the client that bootstraps under the new keys.
    let later = [end0.rejoin(), end1.rejoin()];
    let (mut owner, control) = start_owner(
        &storage,
        &buffers,
        &receive,
        vec![owner0, owner1],
        OWNER,
        put,
        super::auth::os_entropy,
    )
    .map_err(|(error, _)| error)
    .expect("premise: the owner starts with the grant list");
    let nets = [net0, net1];
    let routes = super::client_tests::routes();
    let mut first = [
        configured_client(
            0,
            client_config(0),
            &pools[0],
            &releases[0],
            end0,
            sources(0),
            super::auth::os_entropy,
            routes.clone(),
        ),
        configured_client(
            1,
            client_config(1),
            &pools[1],
            &releases[1],
            end1,
            sources(1),
            super::auth::os_entropy,
            routes.clone(),
        ),
    ];
    let mut turn = 0;
    for client in &mut first {
        turn = open(client, &mut owner, &control, &nets, turn);
    }
    let before = readings(&mut first, &mut owner, &control, &nets, &mut turn, [11, 12]);

    let entries = [0, 1].map(|peer| KeyEntry {
        principal: PRINCIPALS[peer],
        key: &NEXT_KEYS[peer],
    });
    let nonce = owner.boot_nonce();
    assert_eq!(
        owner.rekey(&entries, 2, turn * 100),
        Ok(()),
        "premise: a quiescent owner re-keys to new keys at key epoch 2"
    );
    assert_ne!(
        owner.boot_nonce(),
        nonce,
        "premise: the re-key ran and drew a fresh boot nonce"
    );
    // The clients of the first keys are polled no more; each new client takes what arrives on its link.
    let [later0, later1] = later;
    let mut next = [(0, later0), (1, later1)].map(|(peer, end)| {
        let memory = ClientMemory {
            receive: &pools[2 + peer],
            releases: &releases[2 + peer],
            requests: RequestTable::new(4, 1, 4),
            sources: sources(2 + peer),
            routes: routes.clone(),
        };
        Client::initialize(
            client_config(peer),
            memory,
            end,
            &[entries[peer]],
            2,
            &mut EngineBudget::new(1 << 24),
        )
        .expect("premise: a client initializes under the new key")
    });
    for client in &mut next {
        turn = open(client, &mut owner, &control, &nets, turn);
    }
    let after = readings(&mut next, &mut owner, &control, &nets, &mut turn, [21, 22]);
    [before, after]
}

/// A reading in which the peers of `granted` hold permission and are admitted and the others are refused.
fn expected(read: &Readings, granted: [bool; 2]) -> Readings {
    let side = |peer: usize| {
        let before = read.attempts[peer].census.0;
        match granted[peer] {
            true => (Ok(()), admitted(before)),
            false => (Err(Status::PermissionDenied), refused(before)),
        }
    };
    let (first, second) = (side(0), side(1));
    Readings {
        permission: [first.0, second.0],
        attempts: [first.1, second.1],
    }
}

#[test]
fn a_peer_the_configuration_did_not_grant_is_refused_before_and_after_a_rekey() {
    let [before, after] = across_a_rekey(&PRINCIPALS[..1]);
    assert_eq!(
        before,
        expected(&before, [true, false]),
        "before the re-key the listed principal holds PUT and the unlisted one is refused \
         PermissionDenied, with no upload begun and the request census unchanged"
    );
    assert_eq!(
        after,
        expected(&after, [true, false]),
        "after the re-key, under the new keys, the unlisted principal is still refused and the listed \
         one still admitted: nothing grants or revokes permission afterwards"
    );
}

#[test]
fn an_empty_grant_list_refuses_both_peers_before_and_after_a_rekey() {
    let [before, after] = across_a_rekey(&[]);
    assert_eq!(
        before,
        expected(&before, [false, false]),
        "a peer the configuration does not list holds no permission"
    );
    assert_eq!(
        after,
        expected(&after, [false, false]),
        "a re-key grants nothing"
    );
}

/// The sibling: the same steps with both principals listed. Both are admitted on both sides of the re-key.
#[test]
fn sibling_both_listed_principals_are_admitted_before_and_after_a_rekey() {
    let [before, after] = across_a_rekey(&PRINCIPALS);
    assert_eq!(
        before,
        expected(&before, [true, true]),
        "both listed principals hold PUT before the re-key"
    );
    assert_eq!(
        after,
        expected(&after, [true, true]),
        "both listed principals hold PUT after the re-key"
    );
}
