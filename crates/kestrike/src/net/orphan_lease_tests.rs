//! Release and destruction close the request's slot on the board. Leases the application still
//! holds from that request count as orphans until dropped.
//!
//! The test runs two GETs of four fragments over one release board. The first core hands all four fragments
//! of request A to the application, which drops two; the owner's COMPLETE decides the request and the application
//! retires it, then drops the two leases it kept. The same core hands out the four fragments of request B, the
//! application drops one, and the core and its namespace are dropped with B live; a successor core is built over
//! the same board, and the application drops the three leases it kept. After each step the test reads
//! `reserved()` of the core then attached. It ends every fixture and then compares the readings with its own
//! count: the initial grant of each live request plus one for each lease it holds from a closed request.

use super::datagram::{HEADER_LEN, PeerId};
use super::fetch::{FragmentLease, Outcome, Releases};
use super::fetch_tests::{Fetcher, client, lease_of};
use super::frame::{Header, Kind, encode};
use super::packet::{PacketPool, test_pool};
use super::requests::RequestId;
use super::session::{Admitted, Caps};
use crate::storage::{Crc32c, EngineBudget};

/// The fragments of each request's body.
const FRAGMENTS: u32 = 4;
/// The payload bytes of one fragment.
const FRAGMENT: usize = 8192;
/// Each core's window, so a request's initial grant covers its four fragments.
const WINDOW: u32 = 4;
/// Each core's receive boxes, enough that no fetch of the test is refused for receive pressure.
const BOXES: u32 = 16;

const SESSION: Admitted = Admitted {
    peer: PeerId(0),
    epoch: 3,
    caps: Caps {
        slots: 8,
        window: 8,
    },
};

/// The steps after which the test reads `reserved()`, each with the test's own count for it: `WINDOW`
/// for a live request, and one for each lease the application holds from a retired or destroyed request.
const STEPS: [(&str, u32); 9] = [
    ("request A live with two of its four leases dropped", WINDOW),
    ("request A retired with two leases held", 2),
    ("one of A's two leases dropped", 1),
    ("A's last lease dropped", 0),
    ("request B live with one of its four leases dropped", WINDOW),
    (
        "the first core dropped with B live and three leases held, a successor core attached",
        3,
    ),
    ("one of B's three leases dropped", 2),
    ("another of B's leases dropped", 1),
    ("B's last lease dropped", 0),
];

/// Starts a GET on `client`, answers it with a START of four fragments and the four DATA frames, each in a lease
/// of `pool`, and takes the four fragments as the application does. Returns the request, its START and the four
/// leases in fragment order, or the premise that failed.
fn handed_out<'p>(
    client: &mut Fetcher<'p>,
    pool: &'p PacketPool<'_>,
    crc: Crc32c,
) -> Result<(RequestId, Header, Vec<FragmentLease<'p>>), String> {
    let id = client
        .fetch(SESSION, [7; 32], 0, 1 << 20, 0, 1_000_000)
        .map_err(|refused| format!("the fetch is admitted: {refused:?}"))?;
    let wire = client.wire(id).ok_or("the request has a wire id")?;
    let mut get = None;
    client.poll(0, 4, |ask| {
        get = get.or((ask.header.request == wire).then_some(ask.header));
        true
    });
    let total = u64::from(FRAGMENTS) * FRAGMENT as u64;
    let start = Header {
        kind: Kind::Start,
        allocation: 9,
        total,
        body_len: total as u32,
        metadata_len: 0,
        count: FRAGMENTS,
        grant: 0,
        remaining_ms: 0,
        ..get.ok_or("the core sends the GET")?
    };
    client.start(SESSION, &start, 0);
    for index in 0..FRAGMENTS {
        let body = vec![index as u8; FRAGMENT];
        let header = Header {
            kind: Kind::Data,
            index,
            offset: u64::from(index) * FRAGMENT as u64,
            ..start
        };
        let sealed = Header {
            principal: 1,
            key_epoch: 1,
            owner_nonce: [0x0A; 16],
            client_nonce: [0x0C; 16],
            epoch: SESSION.epoch,
            sequence: 1,
            datagram_len: FRAGMENT as u32,
            ..header
        };
        let mut bytes = vec![0; HEADER_LEN + FRAGMENT];
        let (head, payload) = bytes.split_at_mut(HEADER_LEN);
        payload.copy_from_slice(&body);
        encode(
            crc,
            &sealed,
            [&body, &[]],
            head.try_into().expect("a header's length"),
        )
        .map_err(|error| format!("DATA fragment {index} encodes: {error:?}"))?;
        client.data(SESSION, &header, lease_of(pool, &bytes), 0);
    }
    let leases: Vec<_> = (0..FRAGMENTS).map_while(|_| client.take(id)).collect();
    if leases.len() != FRAGMENTS as usize {
        return Err(format!(
            "the application takes four fragments, it took {}",
            leases.len()
        ));
    }
    Ok((id, start, leases))
}

/// Runs the steps and returns `reserved()` after each step of `STEPS`, or the premise that failed. Every
/// fixture has ended when it returns.
fn readings() -> Result<Vec<u32>, String> {
    let crc = Crc32c::detect();
    let pool = test_pool(8, 2).map_err(|error| format!("a packet pool: {error:?}"))?;
    let releases = Releases::new(2, &mut EngineBudget::new(1 << 20))
        .map_err(|error| format!("a release board: {error:?}"))?;
    let mut seen = Vec::new();
    let mut first = client(&releases, 2, WINDOW, BOXES);

    let (a, start, mut held) = handed_out(&mut first, &pool, crc)?;
    drop(held.pop());
    drop(held.pop());
    seen.push(first.reserved());
    first.complete(
        SESSION,
        &Header {
            kind: Kind::Complete,
            index: FRAGMENTS,
            ..start
        },
    );
    if first.outcome(a) != Some(Outcome::Complete) {
        return Err(format!(
            "the COMPLETE decides request A: {:?}",
            first.outcome(a)
        ));
    }
    if !first.close(a) {
        return Err("the decided request A retires".into());
    }
    seen.push(first.reserved());
    drop(held.pop());
    seen.push(first.reserved());
    drop(held.pop());
    seen.push(first.reserved());

    let (b, _, mut held) = handed_out(&mut first, &pool, crc)?;
    drop(held.pop());
    seen.push(first.reserved());
    if first.outcome(b).is_some() {
        return Err(format!(
            "request B is live when its core is dropped: {:?}",
            first.outcome(b)
        ));
    }
    drop(first);
    let second = client(&releases, 2, WINDOW, BOXES);
    seen.push(second.reserved());
    while let Some(lease) = held.pop() {
        drop(lease);
        seen.push(second.reserved());
    }
    Ok(seen)
}

/// a request that is retired, or destroyed with its core, leaves one reserved box for each fragment lease
/// the application still holds from it, and each such lease frees its box when dropped. A lease the application
/// dropped while the request was live leaves nothing reserved.
#[test]
fn a_closed_request_leaves_one_reserved_box_for_each_lease_still_held() {
    let seen = match readings() {
        Ok(seen) => seen,
        Err(premise) => panic!("premise: {premise}"),
    };
    assert_eq!(
        seen.len(),
        STEPS.len(),
        "premise: the test reads reserved() once after each step: {seen:?}"
    );
    let wrong: Vec<String> = STEPS
        .iter()
        .zip(&seen)
        .filter(|((_, want), got)| want != *got)
        .map(|((step, want), got)| {
            format!("after {step}: reserved() is {got}, the count is {want}")
        })
        .collect();
    assert!(
        wrong.is_empty(),
        "reserved boxes differ from one for each lease still held from a closed request: {}",
        wrong.join("; ")
    );
}
