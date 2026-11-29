//! `FetchCore::close` drops a request's untaken fragments before its slot serves another request.
//!
//! On a fetch core of one request slot, a four-fragment GET completes with one fragment taken and three
//! untaken and is closed: the packet pool's free count then shows the three untaken boxes returned while the
//! lease taken earlier still reads its own bytes. A second GET of another key and allocation on the same
//! wire slot receives DATA 0 and 2 and is handed its own fragment 0 and then nothing; after DATA 1 arrives
//! it is handed fragments 1 and 2, each with the second request's payload and manifest.
//!
//! The control closes the first GET with every fragment taken: the leases stay, and the slot serves the
//! second request the same way.

use crate::storage::{Crc32c, EngineBudget};

use super::datagram::{HEADER_LEN, PeerId};
use super::fetch::{FragmentLease, Outcome, Releases};
use super::fetch_tests::{Fetcher, client, lease_of};
use super::frame::{Header, Kind, encode};
use super::packet::{PacketPool, test_pool};
use super::requests::RequestId;
use super::serve::Manifest;
use super::session::{Admitted, Caps};

/// Fragments in each request's body, equal to the window.
const WINDOW: u32 = 4;
const FRAGMENT: usize = 8192;
const BOXES: u32 = 8;
/// The payload tags of the first and the second request.
const OLD: u8 = 0xA0;
const NEW: u8 = 0xB0;

const SESSION: Admitted = Admitted {
    peer: PeerId(0),
    epoch: 3,
    caps: Caps {
        slots: 1,
        window: WINDOW,
    },
};

/// Admits a GET for `key`, sends it, and binds a START naming a four-fragment body under `allocation`.
fn started(client: &mut Fetcher<'_>, key: [u8; 32], allocation: u64) -> (RequestId, Header) {
    let id = client
        .fetch(SESSION, key, 0, 1 << 20, 0, 1_000_000)
        .expect("premise: the one slot admits the GET");
    let mut get = None;
    client.poll(0, 4, |ask| {
        get = Some(ask.header);
        true
    });
    let total = u64::from(WINDOW) * FRAGMENT as u64;
    let start = Header {
        kind: Kind::Start,
        allocation,
        total,
        body_len: total as u32,
        metadata_len: 0,
        count: WINDOW,
        grant: 0,
        remaining_ms: 0,
        ..get.expect("premise: the poll sends the GET")
    };
    client.start(SESSION, &start, 0);
    (id, start)
}

/// The payload of fragment `index` of the request tagged `tag`: every byte is `tag | index`, so the high nibble names the request and the low one the fragment.
fn payload(tag: u8, index: u32) -> Vec<u8> {
    vec![tag | index as u8; FRAGMENT]
}

/// Delivers DATA fragment `index` of `start`'s manifest, carrying [`payload`]`(tag, index)`, in a box of `pool`.
fn deliver<'p>(
    client: &mut Fetcher<'p>,
    pool: &'p PacketPool,
    crc: Crc32c,
    start: &Header,
    tag: u8,
    index: u32,
) {
    let body = payload(tag, index);
    let mut header = Header {
        kind: Kind::Data,
        index,
        offset: u64::from(index) * FRAGMENT as u64,
        ..*start
    };
    header.principal = 1;
    header.key_epoch = 1;
    header.owner_nonce = [0x0A; 16];
    header.client_nonce = [0x0C; 16];
    header.epoch = SESSION.epoch;
    header.sequence = 1;
    header.datagram_len = body.len() as u32;
    let mut out = [0u8; HEADER_LEN];
    encode(crc, &header, [&body, &[]], &mut out).expect("premise: a canonical DATA frame");
    let mut bytes = out.to_vec();
    bytes.extend_from_slice(&body);
    client.data(SESSION, &header, lease_of(pool, &bytes), 0);
}

fn manifest(allocation: u64) -> Manifest {
    Manifest {
        allocation,
        metadata_len: 0,
        body_len: WINDOW * FRAGMENT as u32,
    }
}

/// Whether `lease` is fragment `index` of the request tagged `tag` under `allocation`, by its index, manifest and every payload byte.
fn is_fragment(lease: &FragmentLease<'_>, tag: u8, allocation: u64, index: u32) -> bool {
    lease.index() == index
        && lease.manifest() == manifest(allocation)
        && lease.bytes() == payload(tag, index).as_slice()
}

/// Returns `Err(what)` when `holds` is false, so a run stops at its first broken expectation and lets its fixtures go before the test asserts.
fn expect(holds: bool, what: &str) -> Result<(), String> {
    if holds { Ok(()) } else { Err(what.to_owned()) }
}

/// Runs the steps on a fetch core of one request slot and returns the first expectation it breaks.
///
/// The first GET (key 7, allocation 9) receives its four fragments and completes; the application takes `taken` of them, at least one, in order, and the request is closed. The pool's free count after the close must show every untaken fragment's box returned and each taken lease still holding its own. The application then keeps its lease of fragment 0 and releases the others, which leaves the pool, whose data share is six of its eight boxes, room for the second request. A second GET (key 8, allocation 10) on the same wire slot then receives DATA 0 and 2: it must be handed its own fragment 0 and then nothing, and after DATA 1 arrives its own fragments 1 and 2, and nothing for fragment 3, which is never sent. The lease kept from the first request must still read its own fragment at the end.
fn close_then_reuse(taken: u32) -> Result<(), String> {
    let crc = Crc32c::detect();
    let pool = test_pool(BOXES, 2).expect("premise: a pool of eight boxes");
    let releases =
        Releases::new(1, &mut EngineBudget::new(1 << 20)).expect("premise: a release ring");
    let mut client = client(&releases, 1, WINDOW, BOXES);

    let (old, start) = started(&mut client, [7; 32], 9);
    for index in 0..WINDOW {
        deliver(&mut client, &pool, crc, &start, OLD, index);
    }
    let mut issued = Vec::new();
    for index in 0..taken {
        let lease = client.take(old).ok_or(format!(
            "premise: the first request hands out its fragment {index}"
        ))?;
        issued.push(lease);
    }
    client.complete(
        SESSION,
        &Header {
            kind: Kind::Complete,
            ..start
        },
    );
    expect(
        client.outcome(old) == Some(Outcome::Complete),
        "premise: the first request completes",
    )?;
    expect(
        pool.report().free == BOXES - WINDOW,
        "premise: before the close the four received fragments hold four boxes",
    )?;

    expect(client.close(old), "premise: a decided request retires")?;
    let free = pool.report().free;
    expect(
        free == BOXES - taken,
        &format!(
            "after the close the untaken fragments' boxes are back in the pool: {free} boxes free, expected {} with {taken} leases taken",
            BOXES - taken
        ),
    )?;
    for (index, lease) in (0..).zip(&issued) {
        expect(
            is_fragment(lease, OLD, 9, index),
            &format!(
                "the lease taken before the close keeps its own fragment {index} of the first request"
            ),
        )?;
    }
    issued.truncate(1);

    let (new, start) = started(&mut client, [8; 32], 10);
    expect(
        new.slot() == old.slot() && new != old,
        "premise: the one slot serves the second request under a new ID",
    )?;
    deliver(&mut client, &pool, crc, &start, NEW, 0);
    deliver(&mut client, &pool, crc, &start, NEW, 2);
    let first = client
        .take(new)
        .ok_or("the second request is handed its own fragment 0")?;
    expect(
        is_fragment(&first, NEW, 10, 0),
        "the second request's first fragment is its own fragment 0",
    )?;
    expect(
        client.take(new).is_none(),
        "the second request is handed nothing while its fragment 1 is missing",
    )?;
    deliver(&mut client, &pool, crc, &start, NEW, 1);
    for index in 1..3 {
        let lease = client.take(new).ok_or(format!(
            "the second request is handed its own fragment {index}"
        ))?;
        expect(
            is_fragment(&lease, NEW, 10, index),
            &format!("the second request's fragment {index} carries its own payload and manifest"),
        )?;
    }
    expect(
        client.take(new).is_none(),
        "fragment 3 of the second request was never sent, so nothing is handed for it",
    )?;
    let kept = issued
        .first()
        .ok_or("premise: the application took at least one fragment of the first request")?;
    expect(
        is_fragment(kept, OLD, 9, 0),
        "the lease kept from the first request still reads its own fragment 0 after the slot served the second request",
    )
}

/// a GET that completes with one fragment taken and three untaken is closed; the three boxes return to the pool, the taken lease keeps its own bytes, and the second request on the slot is handed only its own fragments, in order, and nothing while fragment 1 is missing.
#[test]
fn close_returns_three_untaken_fragments_before_the_slot_serves_the_second_request() {
    let verdict = close_then_reuse(1);
    assert_eq!(verdict, Ok(()));
}

/// The same history with every fragment taken before the close: the close has nothing to drop, each of the four leases keeps its own box and bytes, and the second request is served the same way.
#[test]
fn close_with_every_fragment_taken_leaves_the_leases_and_the_slot_to_the_second_request() {
    let verdict = close_then_reuse(WINDOW);
    assert_eq!(verdict, Ok(()));
}
