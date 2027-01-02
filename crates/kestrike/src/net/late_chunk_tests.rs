//! A GET whose first device read outlasts the owner's retry interval is served with every frame sent once and no retry counted, where the reader's acknowledgements return inside the interval.
//!
//! The case runs `Client` and an owner over the simulated link and device, with the fixtures of `net::owner_tests`. The device holds the GET's first read for [`HELD_TURNS`] turns of 100 µs: longer than the owner's retry interval, far below the 100 ms after which the owner answers a resent GET of a request that waits on its read, and returned between the reader's first resend of the GET and its second, so no resent GET arrives behind the first fragment and stages it again. The reader polls again [`UNREAD_TURNS`] turns behind the read's return, so its acknowledgements reach the owner behind the owner's next tick and inside one retry interval of the frames they acknowledge. The link loses, delays and repeats nothing.
//!
//! The case reads the reader's outcome and the owner's counts in the turn in which the outcome stands, where the owner has completed no request: the reader decides its outcome at the last fragment and leaves its last receipt due one gap wait later, and the owner completes the request on that receipt. [`RECEIPT_TURNS`] turns behind the outcome the case reads the owner's counts again, the completed request among them: the reader's delay and those turns together are shorter than the owner's retry interval, so the receipt arrives inside the interval of the frames it acknowledges.

use crate::storage::EngineBudget;
use crate::storage::owner_fixture::{arena, storage};

use super::adapters::FRAGMENT;
use super::fetch::{Outcome, Releases};
use super::link::{Faults, network};
use super::owner_tests::{
    OWNER, RECEIPT_TURNS, client, client_config, collect, drive, hold_next_read, key, open,
    payload, pool, start,
};

/// Fragments of the object, within the reader's window, so the owner needs no further grant to send them all.
const FRAGMENTS: u64 = 3;

/// Turns the device holds the GET's first read: 5 ms.
const HELD_TURNS: u64 = 50;

/// Turns the owner takes behind the read's return before the reader polls again: 1 ms.
const UNREAD_TURNS: u64 = 10;

/// What the owner and the reader counted over the one GET.
#[derive(Debug, PartialEq, Eq)]
struct Served {
    outcome: Option<Outcome>,
    exact: bool,
    /// GETs the reader sent again, and duplicate GETs the owner took.
    resent_gets: (u64, u64),
    /// Datagrams the owner sent.
    sent: u64,
    /// Retries the owner counted.
    retries: u64,
    /// GETs the owner completed, each on the receipt that names every fragment.
    completed: u64,
}

#[test]
fn a_chunk_whose_read_outlasts_the_retry_interval_is_sent_once_and_counts_no_retry() {
    let object = payload(FRAGMENTS as usize * FRAGMENT - 100, 7);
    let storage = storage(8);
    let buffers = arena(8);
    let receive = pool();
    let client_pool = pool();
    let releases = Releases::new(4, &mut EngineBudget::new(1 << 20)).unwrap();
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
    let turn = open(&mut client, &mut owner, &control, &nets, 0);
    let before = (
        owner.report().sent,
        owner.serve_report(),
        client.fetch_report().get_retries,
    );
    let id = client
        .get(key(1), 0, 1 << 20, turn * 100, 30_000_000)
        .expect("the reader admits the GET");
    let (read, turn) = hold_next_read(&mut client, &mut owner, &control, &nets[0], turn);
    let turn = drive(
        &mut [&mut client],
        &mut owner,
        &control,
        &nets,
        turn,
        HELD_TURNS,
        |_| false,
    );
    let held = (
        owner.report().sent - before.0,
        client.fetch_report().get_retries - before.2,
    );
    control.release(read);
    let turn = drive(
        &mut [],
        &mut owner,
        &control,
        &nets,
        turn,
        UNREAD_TURNS,
        |_| false,
    );
    let mut bytes = Vec::new();
    let turn = drive(
        &mut [&mut client],
        &mut owner,
        &control,
        &nets,
        turn,
        2_000,
        |clients| {
            collect(clients[0], id, &mut bytes);
            clients[0].outcome(id).is_some()
        },
    );
    let serve = owner.serve_report();
    let served = Served {
        outcome: client.outcome(id),
        exact: bytes == object,
        resent_gets: (
            client.fetch_report().get_retries - before.2,
            serve.duplicates - before.1.duplicates,
        ),
        sent: owner.report().sent - before.0,
        retries: serve.retries - before.1.retries,
        completed: serve.completed - before.1.completed,
    };
    let (held_us, unread_us, retry_us, resend_us) = (
        HELD_TURNS * 100,
        UNREAD_TURNS * 100,
        OWNER.serve.retry_us,
        client_config(0).fetch.retry_us,
    );
    eprintln!(
        "one GET of {FRAGMENTS} fragments, its first read held {held_us} us under a retry interval of {retry_us} us: the owner sent {} datagrams and counted {} retries",
        served.sent, served.retries
    );
    assert!(
        retry_us < held_us && resend_us < held_us && held_us < 3 * resend_us && held_us < 100_000,
        "premise: the read is held for {held_us} us, past the owner's retry interval of {retry_us} us and the reader's first resend at {resend_us} us, and returns ahead of the reader's second resend and of the owner's first answer"
    );
    assert!(
        100 < unread_us && unread_us < retry_us,
        "premise: the reader acknowledges {unread_us} us behind the read's return, behind the owner's next turn and inside its retry interval of {retry_us} us"
    );
    assert_eq!(
        held,
        (0, 1),
        "premise: while the read is held the owner sends nothing and the reader sends its GET again once"
    );
    assert_eq!(
        served,
        Served {
            outcome: Some(Outcome::Complete),
            exact: true,
            resent_gets: (1, 1),
            sent: FRAGMENTS,
            retries: 0,
            completed: 0,
        },
        "a chunk whose read took {held_us} us under a retry interval of {retry_us} us goes out once: the owner sends {FRAGMENTS} fragments and counts no retry"
    );
    // The reader leaves its last receipt due one gap wait behind its outcome, and the owner completes the request on that receipt.
    drive(
        &mut [&mut client],
        &mut owner,
        &control,
        &nets,
        turn,
        RECEIPT_TURNS,
        |_| false,
    );
    let serve = owner.serve_report();
    let receipt_us = RECEIPT_TURNS * 100;
    assert!(
        unread_us + receipt_us < retry_us,
        "premise: the reader's delay of {unread_us} us behind the read's return and the {receipt_us} us the owner is given for the last receipt together stay inside its retry interval of {retry_us} us"
    );
    assert_eq!(
        (
            owner.report().sent - before.0,
            serve.retries - before.1.retries,
            serve.completed - before.1.completed,
        ),
        (FRAGMENTS, 0, 1),
        "{receipt_us} us behind the reader's outcome the owner has sent no further datagram, counted no retry and completed the request on the reader's last receipt"
    );
}
