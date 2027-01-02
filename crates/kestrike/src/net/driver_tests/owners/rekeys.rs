//! The driver's rekey over three endpoints, a slot each, every one beside an owner of its own: each live request refuses it, a refusal at the last client leaves all three as they were, and behind a commit every session is the new key's. One case holds a slot of an owner and its standby, where a commit is a leaving of the serving endpoint.
//!
//! A client's key epoch is read by asking it for a rekey to that epoch, which it refuses as its own. What left for an owner is read from the link, frame by frame, apart from the driver.

use super::*;
use crate::entropy::EntropyError;
use crate::net::auth::{KeyEntry, KeyError};
use crate::net::client::SessionObserved;
use crate::net::driver::{Outcome, RekeyFailed, RekeyRefused};
use crate::net::requests::RequestCensus;
use crate::net::session::RekeyError;

const OLD_EPOCH: u32 = 1;
const NEW_EPOCH: u32 = 2;
const NEW_KEY: [u8; 32] = [0x5D; 32];

/// The shard of each slot, and the boot nonce of each client's rekey.
const THREE: [u32; 3] = [7, 9, 11];
const DRAWN: [u8; 3] = [0xD0, 0xD1, 0xD2];

/// The rounds in which an open session's quiet frames leave the links.
const QUIET: u64 = 50;

fn new_keys() -> [KeyEntry<'static>; 1] {
    [KeyEntry {
        principal: PRINCIPALS[0],
        key: &NEW_KEY,
    }]
}

/// A key of slot `at`.
fn key_of(at: usize) -> [u8; 32] {
    key(KEY_NUMBER_BASE + at as u8)
}

/// Fills one nonce of each byte of `bytes`, in order.
fn draws(bytes: [u8; 3]) -> impl FnMut(&mut [u8; 16]) -> Result<(), EntropyError> {
    let mut bytes = bytes.into_iter();
    move |nonce| {
        *nonce = [bytes.next().expect("one draw a client"); 16];
        Ok(())
    }
}

/// Runs `body` over three slots of one endpoint each, every owner launched and its session admitted.
fn three_serving(seed: u64, body: impl FnOnce(Owners<'_>)) {
    let slots = [0, 1, 2].map(|at| Slot {
        shard: shard(THREE[at]),
        endpoints: [&[0], &[1], &[2]][at],
    });
    owners(seed, &slots, 3, 3, |mut scene| {
        for (at, number) in THREE.into_iter().enumerate() {
            scene.launch(at, (number, 1, 0));
        }
        scene.until(1_000, "every endpoint serves", |scene| {
            (0..3).all(|at| scene.serves(at))
        });
        idle(&mut scene, QUIET);
        body(scene);
    });
}

fn idle(scene: &mut Owners<'_>, rounds: u64) {
    for _ in 0..rounds {
        scene.round();
    }
}

/// Each client's session as its observer reads it, the session's epoch and the client's boot nonce.
fn stands(scene: &Owners<'_>) -> Vec<(SessionObserved, Option<u64>, [u8; 16])> {
    (0..3)
        .map(|at| {
            let client = scene.driver.client_of(at);
            (
                client.observe(),
                client.session_epoch(),
                client.boot_nonce(),
            )
        })
        .collect()
}

/// Holds every client's key epoch to `epoch`.
fn at_epoch(scene: &Owners<'_>, epoch: u32, what: &str) {
    at_epochs(scene, [Some(epoch); 3], what);
}

/// Holds the key epoch of each client that `epochs` names one for to that number; a client it names none for is not read.
fn at_epochs(scene: &Owners<'_>, epochs: [Option<u32>; 3], what: &str) {
    for (at, epoch) in epochs.into_iter().enumerate() {
        let Some(epoch) = epoch else { continue };
        let own = Err(RekeyError::Keys(KeyError::SameEpoch { epoch }));
        let read = (scene.driver.client_of(at)).can_rekey(&new_keys(), epoch);
        assert_eq!(read, own, "{what}: the key epoch of client {at}");
    }
}

/// Drives a new opening at each endpoint that `epochs` names a key epoch for, and holds its HELLO's nonce to the one the client held and its key epoch to that number.
fn next_hellos(
    scene: &mut Owners<'_>,
    held: &[(SessionObserved, Option<u64>, [u8; 16])],
    epochs: [Option<u32>; 3],
) {
    for cell in &mut scene.cells {
        cell.hello_nonces.clear();
        cell.key_epochs.clear();
    }
    let now = scene.now();
    for at in (0..3).filter(|&at| epochs[at].is_some()) {
        scene.driver.client_of_mut(at).session(now);
    }
    // The openings above are this fixture's own calls of the engine and none of the driver's, so they set no word: the scene keeps the rows anew.
    scene.rows = scene.rows();
    scene.round();
    for (at, (cell, held)) in scene.cells.iter().zip(held).enumerate() {
        let Some(epoch) = epochs[at] else { continue };
        let sent = (&cell.hello_nonces, &cell.key_epochs);
        let same = (&BTreeSet::from([held.2]), &BTreeSet::from([epoch]));
        assert_eq!(sent, same, "the next HELLO of client {at}");
    }
}

fn refused(cause: RekeyRefused) -> Result<(), RekeyFailed> {
    Err(RekeyFailed::Refused(cause))
}

/// The driver's rekey to [`NEW_KEY`] at [`NEW_EPOCH`], with the heap allocations of the calling thread read around it: the call allocates nothing, whatever it answers.
fn rekey(
    scene: &mut Owners<'_>,
    nonce: impl FnMut(&mut [u8; 16]) -> Result<(), EntropyError>,
) -> Result<(), RekeyFailed> {
    let before = crate::instrument::allocations();
    let answered = scene.driver.rekey(&new_keys(), NEW_EPOCH, nonce);
    let allocated = crate::instrument::allocations() - before;
    assert_eq!(allocated, 0, "the rekey allocated: {answered:?}");
    answered
}

/// Moves the owner at `endpoint` to [`NEW_KEY`] at [`NEW_EPOCH`] by its own rekey.
fn rekey_owner(scene: &mut Owners<'_>, endpoint: usize) {
    let now = scene.now();
    let owner = scene.cells[endpoint].owner.as_mut();
    let owner = owner.expect("an owner stands");
    let moved = owner.rekey_with_nonce(&new_keys(), NEW_EPOCH, now, fixed(0xAF));
    assert_eq!(moved, Ok(()), "the quiescent owner's own rekey");
}

/// The live requests at slot 2, the last client's, and what each case shows of its request ahead of the rekey.
#[derive(Debug, Clone, Copy)]
enum Live {
    Unoffered,
    GetInFlight,
    PutInFlight,
    PurgeUnacknowledged,
    WaitsForRoom,
    CancelledUnretired,
    EndedUntaken,
    /// The get's terminal was taken, and the engine's request has not retired.
    TakenUnretired,
}

/// Puts `live` on the scene under an owner that takes no turn, and returns its operations.
fn put_live(scene: &mut Owners<'_>, live: Live) -> Vec<OperationId> {
    let wait_us = 1_000_000;
    let submit = |scene: &mut Owners<'_>, request, bytes: &[u8]| {
        scene.submit(key_of(2), request, bytes, wait_us)
    };
    let mut ids = Vec::new();
    match live {
        Live::Unoffered => ids.push(submit(scene, Request::Get, &[])),
        Live::GetInFlight
        | Live::CancelledUnretired
        | Live::EndedUntaken
        | Live::TakenUnretired => {
            ids.push(submit(scene, Request::Get, &[]));
            idle(scene, 2);
            assert_eq!(scene.cells[2].gets.len(), 1, "premise: the GET left");
        }
        Live::PutInFlight => {
            ids.push(submit(scene, put_of(2, &[7; 9]), &[7; 9]));
            idle(scene, 2);
            assert_eq!(scene.cells[2].begins.len(), 1, "premise: the BEGIN left");
        }
        Live::PurgeUnacknowledged => {
            ids.push(submit(scene, Request::Invalidate { low: 1, high: 1 }, &[]));
            idle(scene, 2);
            let sent = scene.cells[2].invalidates.len();
            assert_eq!(sent, 1, "premise: the INVALIDATE left");
        }
        Live::WaitsForRoom => {
            // The session's four request slots hold gets, and the fifth request waits in its entry.
            for _ in 0..=FOUR_SLOTS.caps.slots {
                ids.push(submit(scene, Request::Get, &[]));
            }
            idle(scene, 2);
            let waits = scene.driver.admitted_us(*ids.last().expect("a get"));
            assert_eq!(waits, None, "premise: the engine has no room for the last");
        }
    }
    if matches!(live, Live::CancelledUnretired | Live::TakenUnretired) {
        assert!(scene.driver.cancel(ids[0]));
    }
    if matches!(live, Live::TakenUnretired) {
        // The next turn ends the cancelled get, and the engine's request drains on under the silent owner.
        idle(scene, 1);
        let taken = scene.driver.take(ids[0]);
        let done = matches!(taken, Taken::Done(_));
        assert!(done, "premise: the cancelled get's terminal: {taken:?}");
        let retired = scene.driver.retired(ids[0]);
        assert!(!retired, "premise: the engine's request has not retired");
    }
    if matches!(live, Live::EndedUntaken) {
        scene.cells[2].silent = false;
        idle(scene, 20);
        let stands = scene.driver.ended(ids[0]);
        assert!(stands, "premise: the get's terminal stands untaken");
    }
    ids
}

/// EACH LIVE CASE REFUSES: a request that the turn finds submitted and not retired refuses the rekey `Busy` with the count of the live ones, and leaves every client's session, nonce and key epoch as they were. Behind the request's end the same sessions serve.
#[test]
fn a_rekey_is_refused_busy_in_each_live_case_and_changes_nothing() {
    for live in [
        Live::Unoffered,
        Live::GetInFlight,
        Live::PutInFlight,
        Live::PurgeUnacknowledged,
        Live::WaitsForRoom,
        Live::CancelledUnretired,
        Live::EndedUntaken,
        Live::TakenUnretired,
    ] {
        three_serving(0x3148, |mut scene| {
            let held = stands(&scene);
            scene.cells[2].silent = true;
            let ids = put_live(&mut scene, live);
            let asked = rekey(&mut scene, |_| {
                panic!("{live:?}: a refusal for a live request draws no nonce")
            });
            let count = ids.len() as u32;
            let busy = refused(RekeyRefused::Busy { live: count });
            assert_eq!(asked, busy, "{live:?}");
            assert_eq!(stands(&scene), held, "{live:?}");
            scene.cells[2].silent = false;
            for id in ids {
                if let Taken::Pending = scene.driver.take(id) {
                    let _ended = scene.end(id, 4_000);
                }
            }
            scene.until(100, "every request retired", |scene| {
                scene.driver.counters().entries_in_use == 0
            });
            at_epoch(&scene, OLD_EPOCH, "behind the refusal");
            // A version above the purged one, which the owner's coverage refuses from here on.
            let bytes = payload(3_000, 1);
            let put = scene.put(key_of(2), 5, &bytes);
            let get = scene.submit(key_of(2), Request::Get, &[], 400_000);
            let get = scene.end(get, 4_000);
            assert_eq!(put.outcome, Outcome::Published, "{live:?}");
            assert_eq!(get.outcome, Outcome::Complete, "{live:?}");
            assert_eq!(stands(&scene), held, "{live:?}: the same sessions serve");
        });
    }
}

/// How the last of three clients refuses.
#[derive(Debug, Clone, Copy)]
enum Last {
    EqualDraw,
    ZeroDraw,
    FailedDraw,
    LiveRequest,
    SameEpoch,
}

/// A refusal at the last client leaves all three as they were: the session, its epoch and the boot nonce of each, and, of each client that can be read there, the key epoch and the nonce and key epoch of the next HELLO. A client whose own table holds the live request is read for neither of the last two.
fn refused_at_the_last(last: Last) {
    three_serving(0x3149, |mut scene| {
        let now = scene.now();
        match last {
            // A request of the last client's own table, which the driver's table does not hold.
            Last::LiveRequest => {
                let client = scene.driver.client_of_mut(2);
                assert!(client.get(key_of(2), 0, 1 << 10, now, 1_000_000).is_ok());
            }
            Last::SameEpoch => {
                let client = scene.driver.client_of_mut(2);
                let moved = client.rekey(&new_keys(), NEW_EPOCH, [0xDF; 16]);
                assert_eq!(moved, Ok(()), "premise: the last client's epoch");
                // The fixture's own call of the engine sets no word of the driver's.
                scene.rows = scene.rows();
            }
            Last::EqualDraw | Last::ZeroDraw | Last::FailedDraw => {}
        }
        let held = stands(&scene);
        let [first, second, third] = DRAWN;
        let unread = EntropyError::Unavailable { code: 5 };
        let (bytes, cause) = match last {
            Last::EqualDraw => (
                [first, second, second],
                RekeyRefused::Draw(EntropyError::Repeated),
            ),
            Last::ZeroDraw => ([first, second, 0], RekeyRefused::Draw(EntropyError::Zero)),
            Last::FailedDraw => ([first, second, third], RekeyRefused::Draw(unread)),
            Last::LiveRequest => {
                let census = RequestCensus {
                    active: 1,
                    ..RequestCensus::default()
                };
                let error = RekeyError::Busy { census };
                let endpoint = 2;
                (DRAWN, RekeyRefused::Client { endpoint, error })
            }
            Last::SameEpoch => {
                let error = RekeyError::Keys(KeyError::SameEpoch { epoch: NEW_EPOCH });
                let endpoint = 2;
                (DRAWN, RekeyRefused::Client { endpoint, error })
            }
        };
        let (mut fill, mut drawn) = (draws(bytes), 0);
        let nonce = |nonce: &mut [u8; 16]| {
            drawn += 1;
            match (last, drawn) {
                (Last::FailedDraw, 3) => Err(unread),
                _ => fill(nonce),
            }
        };
        let asked = rekey(&mut scene, nonce);
        assert_eq!(asked, refused(cause), "{last:?}");
        let behind = stands(&scene);
        assert_eq!(behind, held, "{last:?}: a refusal changed a client");
        let epochs = match last {
            // The last client's own table holds a request: its check answers that ahead of its key epoch, and no opening is asked of it.
            Last::LiveRequest => [Some(OLD_EPOCH), Some(OLD_EPOCH), None],
            Last::SameEpoch => [Some(OLD_EPOCH), Some(OLD_EPOCH), Some(NEW_EPOCH)],
            Last::EqualDraw | Last::ZeroDraw | Last::FailedDraw => [Some(OLD_EPOCH); 3],
        };
        at_epochs(&scene, epochs, "behind the refusal");
        next_hellos(&mut scene, &held, epochs);
    });
}

#[test]
fn a_refusal_at_the_last_of_three_clients_leaves_every_client_as_it_was() {
    for last in [
        Last::EqualDraw,
        Last::ZeroDraw,
        Last::FailedDraw,
        Last::LiveRequest,
        Last::SameEpoch,
    ] {
        refused_at_the_last(last);
    }
}

/// The control: a rekey that commits each client ahead of the next one's check has moved two clients when the last refuses.
#[test]
#[should_panic(expected = "a refusal changed a client")]
fn negative_control_a_rekey_committed_client_by_client_leaves_two_clients_moved() {
    let _planted = plant(Plant::ClientByClient);
    refused_at_the_last(Last::LiveRequest);
}

/// The commit's history, with the owners rekeyed ahead of the client or behind its outage.
fn committed(owners_first: bool) {
    three_serving(0x3150, |mut scene| {
        let bytes = payload(3_000, 2);
        let mut late = Vec::new();
        for at in 0..3 {
            assert_eq!(scene.put(key_of(at), 1, &bytes).outcome, Outcome::Published);
            // A get's replies under the old key, each kept as it stood on the link, to arrive once more behind the commit.
            let id = scene.submit(key_of(at), Request::Get, &[], 400_000);
            let mut rounds = 0;
            while matches!(scene.driver.take(id), Taken::Pending) {
                rounds += 1;
                assert!(rounds <= 4_000, "the get of slot {at} ends");
                scene.round();
                let mut net = scene.cells[at].net.borrow_mut();
                net.retain(0, |datagram| {
                    late.push((at, datagram.to_vec()));
                    true
                });
            }
        }
        let from: BTreeSet<usize> = late.iter().map(|(at, _)| *at).collect();
        assert_eq!(from.len(), 3, "premise: a reply of every endpoint");
        // The old key's HOLDER is taken ahead of the commit, by the route it names.
        let named = scene.holder(1, 21);
        scene.until(8, "the client takes the HOLDER", |scene| {
            scene.routes.route(shard(21)) == Some(HighWater::Candidate(named))
        });
        idle(&mut scene, QUIET);
        let rekey_owners = |scene: &mut Owners<'_>| {
            for at in 0..3 {
                rekey_owner(scene, at);
            }
        };
        if owners_first {
            rekey_owners(&mut scene);
        }
        let activations = |scene: &Owners<'_>| -> Vec<u64> {
            let rows = scene.rows();
            rows.iter().map(|row| row.session.activations).collect()
        };
        let before = activations(&scene);
        let moved = rekey(&mut scene, draws(DRAWN));
        assert_eq!(moved, Ok(()));
        at_epoch(&scene, NEW_EPOCH, "behind the commit");
        for (at, row) in scene.rows().iter().enumerate() {
            let read = (row.session.state, row.session.active);
            assert_eq!(read, (SessionState::Idle, None), "client {at}");
        }
        // A place is its shard's for the table's life and no session's: the commit ended every session, and the route that the HOLDER named ahead of it stands as it stood.
        assert_eq!(
            scene.routes.route(shard(21)),
            Some(HighWater::Candidate(named)),
            "the route of the HOLDER taken ahead of the commit"
        );
        // THE ROWS' WORD: the commit wrote what each client's observer reads.
        let word = scene.driver.peers_changed();
        assert!(word, "a commit that sets no word");
        scene.rows = scene.rows();
        for cell in &mut scene.cells {
            cell.hello_nonces.clear();
            cell.key_epochs.clear();
            cell.keys.clear();
        }
        if !owners_first {
            // Behind the commit the old key authenticates nothing: the HOLDER of shard 23 is dropped ahead of the shard routes, so no poll of the gap counts an unrouted frame, as a poll counts one that the full table refuses, and the table holds no route of the shard.
            let unrouted = scene.driver.unrouted();
            for (at, datagram) in &late {
                scene.cells[*at].net.borrow_mut().inject(0, datagram);
            }
            let _named = scene.holder(1, 23);
            let gap = scene.submit(key_of(0), Request::Get, &[], 400_000);
            assert_eq!(scene.end(gap, 4).outcome, Outcome::OwnerUnavailable);
            idle(&mut scene, 2 * OPEN_US / ROUND_US);
            assert_eq!(
                (
                    scene.driver.unrouted() - unrouted,
                    scene.routes.route(shard(23))
                ),
                (0, None),
                "the old key's HOLDER"
            );
            assert_eq!(activations(&scene), before, "no session opens in the gap");
            assert!(scene.cells[0].keys.is_empty(), "the gap's get left unsent");
            for (at, cell) in scene.cells.iter().enumerate() {
                assert!(!cell.hello_nonces.is_empty(), "endpoint {at} opens");
            }
            rekey_owners(&mut scene);
        }
        scene.until(4_000, "a session under the new key", |scene| {
            (0..3).all(|at| scene.serves(at))
        });
        for at in 0..3 {
            let id = scene.submit(key_of(at), Request::Get, &[], 400_000);
            let get = scene.end(id, 4_000);
            assert_eq!((get.outcome, get.bytes()), (Outcome::Complete, &bytes[..]));
            let put = scene.put(key_of(at), 2, &bytes);
            assert_eq!(put.outcome, Outcome::Published);
        }
        for (at, cell) in scene.cells.iter().enumerate() {
            let sent = (&cell.hello_nonces, &cell.key_epochs);
            let new = (
                &BTreeSet::from([[DRAWN[at]; 16]]),
                &BTreeSet::from([NEW_EPOCH]),
            );
            assert_eq!(sent, new, "every frame toward owner {at} since the commit");
        }
    });
}

/// BEHIND A COMMIT THE OLD EPOCH IS GONE: every session ended, each frame toward an owner names the new key epoch and each HELLO its client's drawn nonce, and what arrives under the old one is rejected: a HOLDER of the kind the client took ahead of the commit names no route behind it, and the replies of an ended session open nothing. While the owners hold the old key a request ends `OwnerUnavailable` unsent; once they hold the new one each endpoint serves the object put under the old key and takes another. The route that the HOLDER taken ahead of the commit named stands behind the commit as it stood, beside clients that read no session, and no poll behind the commit counts the old key's HOLDER as unrouted.
#[test]
fn behind_a_commit_no_frame_leaves_at_the_old_epoch_and_each_session_serves_under_the_new_key() {
    committed(false);
    committed(true);
}

/// A COMMIT IS A LEAVING OF THE SERVING ENDPOINT, in a slot of an owner and its standby. Slot 0 lists endpoints 0 and 1. Endpoint 1's owner serves first, under the slot's first tenure; an owner then starts at endpoint 0 under a second tenure and takes the slot, so endpoint 1 reads up over a deposed session and the slot recovers nothing. Both owners take the new key, the rekey commits, and the owner at endpoint 0 takes no further turn. The deposed owner answers the one opening behind the commit at its first tenure, which the route refuses: its READY is shown the unrouted refusal, so its record reads down for one opening time, with no request offered. An owner of a third tenure that starts at that address inside the opening time is opened one opening time behind that READY and serves the first request behind it.
#[test]
fn behind_a_commit_a_slot_of_an_owner_and_its_standby_recovers_its_standby_with_no_request() {
    owners(0x3151, &a_pair_and_one()[..1], 2, 3, |mut scene| {
        scene.launch(1, (SHARDS[0], 1, 0));
        scene.until(400, "the first owner serves", |scene| scene.serves(1));
        let first = scene.put(key(100), 1, b"under the first tenure");
        assert_eq!(
            (first.outcome, first.endpoint),
            (Outcome::Published, Some(1))
        );
        scene.launch(0, (SHARDS[0], 2, 0));
        scene.until(2_000, "the second owner's READY", |scene| scene.serves(0));
        let second = scene.put(key(102), 1, b"under the second tenure");
        assert_eq!(
            (second.outcome, second.endpoint),
            (Outcome::Published, Some(0))
        );
        idle(&mut scene, QUIET);
        let seen = |scene: &Owners<'_>| (readies(scene, 1), tenure_of(scene, 1), bound(scene));
        let up = Standing::Up { silence_us: None };
        let records = (
            scene.driver.record_of(0).up(),
            scene.driver.record_of(1).standing,
        );
        assert_eq!(
            (records, seen(&scene)),
            ((true, up), (1, Some(1), Some(2))),
            "premise: both records read up, the standby over its deposed session"
        );
        rekey_owner(&mut scene, 0);
        rekey_owner(&mut scene, 1);
        assert_eq!(rekey(&mut scene, draws(DRAWN)), Ok(()));
        scene.cells[0].silent = true;
        let window = (OPEN_US + OPEN_US / 2) / ROUND_US;
        scene.until(window, "the deposed owner's READY", |scene| {
            readies(scene, 1) == 2
        });
        let answered_us = scene.now() - ROUND_US;
        assert_eq!(
            seen(&scene),
            (2, Some(1), Some(2)),
            "the deposed owner's READY bound the route or named another tenure"
        );
        the_standby_answered_low_and_is_replaced(&mut scene, answered_us, 2, key(104), |scene| {
            rekey_owner(scene, 1);
        });
    });
}
