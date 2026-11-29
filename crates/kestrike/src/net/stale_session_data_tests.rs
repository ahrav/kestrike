//! DATA of a replaced session, redelivered to the client beside a successor GET.
//!
//! A redelivered old-session DATA ends at the session layer and a retired
//! request's DATA on a reused slot reaches no request.
//!
//! Both tests run one owner and one client over a clean simulated link (`owner_tests::start` and
//! `owner_tests::client`). The client opens a session, starts a GET of a five-fragment object and takes its
//! first fragment while the script copies one DATA datagram of that GET from the link. The client then replaces
//! its session under the same boot nonce (`Client::session`), which ends the GET, and retires the GET. Once the
//! frames of the replaced session that were in flight have arrived and the client's counts stand still, the
//! script takes its first reading of `SessionReport::mismatched` and `FetchReport::dropped`, and the client
//! starts a successor GET of the same key.
//!
//! - `a_redelivered_data_of_the_replaced_session_ends_at_the_session_layer`: the copied DATA datagram is
//!   delivered to the client again right after the successor GET started. The test asserts that, between the
//!   first reading and one taken after the successor completed, `mismatched` rose by exactly one and `dropped`
//!   did not change, and that the successor completed with the object's exact bytes.
//! - `without_the_redelivery_neither_count_moves`: the counterpart. The same steps with no redelivery: neither count
//!   changes and the successor completes with the object's exact bytes, so the one mismatch of the first test
//!   is the redelivered datagram's.
//!
//! A check whose message starts with "premise:" forms the scenario and asserts nothing about the two counts.

use crate::storage::owner_fixture::{arena, storage};
use crate::storage::{Crc32c, EngineBudget};

use super::client::{Client, SessionState};
use super::fetch::{Outcome, Releases};
use super::frame::{Kind, parse};
use super::link::{Faults, LinkEnd, network};
use super::owner_tests::{client, collect, drive, key, payload, pool, start};

/// The deadline of each GET, far past the scenario's last turn.
const WAIT_US: u64 = 30_000_000;

/// How far `mismatched` and `dropped` rose between the reading before the successor GET and the reading after
/// it completed, and what the successor returned.
struct Run {
    mismatched: u64,
    dropped: u64,
    outcome: Option<Outcome>,
    exact: bool,
}

/// The client's count of frames its session table refused as naming another session, and its count of
/// fragments its fetch core dropped.
fn reading<'m>(client: &Client<'m, LinkEnd<'m>>) -> (u64, u64) {
    (
        client.session_report().mismatched,
        client.fetch_report().dropped,
    )
}

/// Runs the scenario's steps; `redeliver` delivers the copied DATA datagram of the replaced session to the
/// client again once the successor GET started.
fn run(redeliver: bool) -> Run {
    let storage = storage(8);
    let buffers = arena(8);
    let receive = pool();
    let client_pool = pool();
    let releases = Releases::new(4, &mut EngineBudget::new(1 << 20)).unwrap();
    let object = payload(40_000, 0x1418);
    let (client_end, owner_end, net) = network(64, 8384, 1, [Faults::default(); 2]);
    let (mut owner, control) = start(
        &storage,
        &buffers,
        &receive,
        &[(key(1), 0, &object)],
        vec![owner_end],
    );
    let mut client = client(0, &client_pool, &releases, client_end);
    let nets = [net];
    let crc = Crc32c::detect();

    client.session(0);
    let mut turn = drive(
        &mut [&mut client],
        &mut owner,
        &control,
        &nets,
        0,
        5_000,
        |clients| clients[0].state() == SessionState::Active,
    );
    assert_eq!(
        client.state(),
        SessionState::Active,
        "premise: the first session is active"
    );
    let first_epoch = client.session_epoch();
    let boot = client.boot_nonce();

    // The GET the replacement will end: the client takes its first fragment and the script copies one of its
    // DATA datagrams from the link toward the client.
    let replaced = client
        .get(key(1), 0, 1 << 20, turn * 100, WAIT_US)
        .expect("premise: the first GET is admitted");
    let wire = client
        .get_wire(replaced)
        .expect("premise: the first GET has a wire identity");
    let (mut stale, mut fragment) = (None::<Vec<u8>>, None);
    for _ in 0..2_000 {
        if stale.is_some() && fragment.is_some() {
            break;
        }
        turn = drive(
            &mut [&mut client],
            &mut owner,
            &control,
            &nets,
            turn,
            1,
            |_| true,
        );
        nets[0].borrow_mut().retain(0, |bytes| {
            if stale.is_none()
                && let Ok(frame) = parse(crc, bytes, false)
                && frame.header().kind == Kind::Data
                && frame.header().request == wire
            {
                stale = Some(bytes.to_vec());
            }
            true
        });
        if fragment.is_none() {
            fragment = client.take(replaced);
        }
    }
    let stale = stale.expect("premise: the link carried a DATA of the first GET");
    let fragment = fragment.expect("premise: the client took a fragment of the first GET");
    assert_eq!(
        fragment.bytes(),
        &object[..fragment.bytes().len()],
        "premise: the fragment taken is the object's first bytes"
    );
    assert_eq!(
        client.outcome(replaced),
        None,
        "premise: the first GET is undecided at the replacement"
    );

    // The replacement under the same boot nonce.
    client.session(turn * 100);
    turn = drive(
        &mut [&mut client],
        &mut owner,
        &control,
        &nets,
        turn,
        5_000,
        |clients| clients[0].state() == SessionState::Active,
    );
    assert_eq!(
        client.state(),
        SessionState::Active,
        "premise: the successor session is active"
    );
    assert_ne!(
        client.session_epoch(),
        first_epoch,
        "premise: the successor session has another epoch"
    );
    assert_eq!(
        client.boot_nonce(),
        boot,
        "premise: the replacement keeps the client's boot nonce"
    );
    assert!(
        matches!(client.outcome(replaced), Some(Outcome::Incomplete(_))),
        "premise: the replacement ended the first GET short, got {:?}",
        client.outcome(replaced)
    );
    drop(fragment);
    let mut retired = false;
    for _ in 0..200 {
        retired = client.retire(replaced);
        if retired {
            break;
        }
        turn = drive(
            &mut [&mut client],
            &mut owner,
            &control,
            &nets,
            turn,
            1,
            |_| true,
        );
    }
    assert!(retired, "premise: the first GET retires");

    // The replaced session's frames in flight arrive, and the counts stand still over twenty more turns.
    turn = drive(
        &mut [&mut client],
        &mut owner,
        &control,
        &nets,
        turn,
        50,
        |_| false,
    );
    let before = reading(&client);
    turn = drive(
        &mut [&mut client],
        &mut owner,
        &control,
        &nets,
        turn,
        20,
        |_| false,
    );
    assert_eq!(
        reading(&client),
        before,
        "premise: no frame of the replaced session is still arriving at the first reading"
    );
    assert_eq!(
        (nets[0].borrow().pending(0), nets[0].borrow().pending(1)),
        (0, 0),
        "premise: the link is empty at the first reading"
    );

    // The successor GET of the same key, and the redelivery.
    let successor = client
        .get(key(1), 0, 1 << 20, turn * 100, WAIT_US)
        .expect("premise: the successor GET is admitted");
    assert_eq!(
        successor.slot(),
        replaced.slot(),
        "premise: the successor GET reuses the retired GET's slot"
    );
    assert_ne!(
        client.get_wire(successor),
        Some(wire),
        "premise: the successor GET has another wire identity"
    );
    if redeliver {
        nets[0].borrow_mut().inject(0, &stale);
    }
    let mut bytes = Vec::new();
    drive(
        &mut [&mut client],
        &mut owner,
        &control,
        &nets,
        turn,
        50_000,
        |clients| {
            collect(clients[0], successor, &mut bytes);
            clients[0].outcome(successor).is_some()
        },
    );
    collect(&mut client, successor, &mut bytes);
    let after = reading(&client);
    Run {
        mismatched: after.0 - before.0,
        dropped: after.1 - before.1,
        outcome: client.outcome(successor),
        exact: bytes == object,
    }
}

#[test]
fn a_redelivered_data_of_the_replaced_session_ends_at_the_session_layer() {
    let run = run(true);
    assert_eq!(
        (run.mismatched, run.dropped),
        (1, 0),
        "the redelivered DATA of the replaced session counts one session mismatch and the fetch core drops nothing"
    );
    assert_eq!(
        run.outcome,
        Some(Outcome::Complete),
        "the successor GET completes beside the redelivery"
    );
    assert!(
        run.exact,
        "the successor GET returns the object's exact bytes"
    );
}

#[test]
fn without_the_redelivery_neither_count_moves() {
    let run = run(false);
    assert_eq!(
        (run.mismatched, run.dropped),
        (0, 0),
        "the successor's own frames count no session mismatch and no dropped fragment"
    );
    assert_eq!(
        run.outcome,
        Some(Outcome::Complete),
        "the successor GET completes"
    );
    assert!(
        run.exact,
        "the successor GET returns the object's exact bytes"
    );
}
