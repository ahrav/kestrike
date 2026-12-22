//! A request is admitted only when its peer and the table both have room; a
//! refusal names the share that turned it away, the peer's or the table's, and returns the state it
//! was given. Draining requests keep their slot and their share until released, so a peer cannot
//! free share by ending its work logically while custody is still held.
//!
//! Each test drives a `RequestTable` whose state is an owned label, so a refusal is seen to
//! return the very state it was given. The expected censuses are the test's own counts of the
//! calls it made. A step that fails to set a test up panics with "premise:".

use super::datagram::PeerId;
use super::requests::{PeerCensus, RequestCensus, RequestId, RequestPressure, RequestTable};

const PEERS: u16 = 2;
const FULL: PeerId = PeerId(0);
const OTHER: PeerId = PeerId(1);

#[unit_fixture]
/// Asserts that each peer's active and draining requests fit its share, and that the table's census is the sum of its peers'.
fn assert_shares(table: &RequestTable<String>, at: &str) {
    let mut sum = (0, 0);
    for peer in 0..PEERS {
        let census = table.peer_census(PeerId(peer));
        assert!(
            census.active + census.draining <= table.peer_cap(),
            "{at}: peer {peer} holds {census:?} over a share of {}",
            table.peer_cap()
        );
        sum = (sum.0 + census.active, sum.1 + census.draining);
    }
    let census = table.census();
    assert_eq!(
        (census.active, census.draining),
        sum,
        "{at}: the table's census"
    );
}

#[unit_fixture]
/// Asserts that `peer`'s next request is refused for the peer's share: `room` and `admit` both say `Peer`, `admit` returns the label it was given, and neither changes a census.
fn assert_peer_share_refuses(table: &mut RequestTable<String>, peer: PeerId, at: &str) {
    let before = (table.peer_census(peer), table.census(), table.high_water());
    assert_eq!(table.room(peer), Err(RequestPressure::Peer), "{at}: room");
    let label = format!("refused {at}");
    assert_eq!(
        table.admit(peer, label.clone()),
        Err((RequestPressure::Peer, label)),
        "{at}: admit"
    );
    assert_eq!(
        (table.peer_census(peer), table.census(), table.high_water()),
        before,
        "{at}: a refusal changes nothing"
    );
    assert_shares(table, at);
}

#[unit_fixture]
fn admit(table: &mut RequestTable<String>, peer: PeerId, label: &str) -> RequestId {
    let id = table
        .admit(peer, label.to_owned())
        .unwrap_or_else(|refused| panic!("premise: {label} is admitted: {refused:?}"));
    assert_shares(table, label);
    id
}

/// A peer fills its share of 3 in a table of 8 slots. As one, two and then all three of its requests drain, its next request is refused for the peer's share each time while the other peer is admitted; after each release of a draining request the same admit succeeds, and the share is full again.
#[test]
fn a_draining_request_holds_its_peers_share_until_it_is_released() {
    const CAP: u32 = 3;
    let mut table = RequestTable::<String>::new(8, PEERS, CAP);
    let held: Vec<RequestId> = (0..CAP)
        .map(|n| admit(&mut table, FULL, &format!("request {n}")))
        .collect();
    assert_peer_share_refuses(&mut table, FULL, "the share is full of active requests");

    for (drained, id) in (1..=CAP).zip(&held) {
        let at = format!("{drained} of {CAP} requests draining");
        assert!(table.begin_drain(*id), "premise: an active request drains");
        assert!(table.draining(*id), "{at}");
        assert_eq!(
            table.peer_census(FULL),
            PeerCensus {
                active: CAP - drained,
                draining: drained
            },
            "{at}"
        );
        assert_peer_share_refuses(&mut table, FULL, &at);
        let other = table
            .admit(OTHER, format!("the other peer, {at}"))
            .unwrap_or_else(|refused| panic!("{at}: the other peer has room: {refused:?}"));
        assert_shares(&table, &at);
        assert_eq!(
            table.release(other),
            Some(format!("the other peer, {at}")),
            "premise: the other peer's request releases"
        );
        assert_peer_share_refuses(&mut table, FULL, &at);
    }

    let mut draining = CAP;
    for (n, id) in held.iter().enumerate() {
        let at = format!("after the release of draining request {n}");
        assert_eq!(table.release(*id), Some(format!("request {n}")), "{at}");
        draining -= 1;
        assert_shares(&table, &at);
        assert_eq!(table.room(FULL), Ok(()), "{at}: the released share is free");
        let again = table
            .admit(FULL, format!("successor {n}"))
            .unwrap_or_else(|refused| panic!("{at}: the same admit succeeds: {refused:?}"));
        assert_eq!(
            table.get(again).map(String::as_str),
            Some(&*format!("successor {n}"))
        );
        assert_eq!(
            table.peer_census(FULL),
            PeerCensus {
                active: n as u32 + 1,
                draining
            },
            "{at}"
        );
        assert_peer_share_refuses(&mut table, FULL, &at);
    }
    assert_eq!(
        table.census(),
        RequestCensus {
            active: CAP,
            draining: 0,
            retired: 0
        }
    );
}

/// A refusal names the peer's share before the table's: with every slot live, a peer whose share is full of draining requests is refused `Peer`, and the other peer, below its share, is refused `Table`. One release of a draining request then lets either peer in.
#[test]
fn a_full_share_of_draining_requests_is_named_before_a_full_table() {
    let mut table = RequestTable::<String>::new(3, PEERS, 2);
    let first = admit(&mut table, FULL, "first");
    let second = admit(&mut table, FULL, "second");
    let _other = admit(&mut table, OTHER, "other");
    assert!(
        table.begin_drain(first) && table.begin_drain(second),
        "premise: both drain"
    );
    assert_peer_share_refuses(&mut table, FULL, "share and table both full");
    assert_eq!(table.room(OTHER), Err(RequestPressure::Table));
    assert_eq!(
        table.admit(OTHER, "turned away".to_owned()),
        Err((RequestPressure::Table, "turned away".to_owned()))
    );
    assert_shares(&table, "after the table's refusal");

    assert_eq!(table.release(first).as_deref(), Some("first"));
    assert_eq!(table.room(FULL), Ok(()));
    assert_eq!(table.room(OTHER), Ok(()));
    admit(&mut table, FULL, "successor");
    assert_peer_share_refuses(&mut table, FULL, "the share is full again");
}

/// The control: a peer whose draining requests leave it below its share is admitted, so the refusals above come from the full share and not from draining as such.
#[test]
fn draining_requests_below_the_share_do_not_refuse_the_peer() {
    let mut table = RequestTable::<String>::new(8, PEERS, 3);
    let first = admit(&mut table, FULL, "first");
    let second = admit(&mut table, FULL, "second");
    assert!(
        table.begin_drain(first) && table.begin_drain(second),
        "premise: both drain"
    );
    assert_eq!(table.room(FULL), Ok(()));
    admit(&mut table, FULL, "third");
    assert_eq!(
        table.peer_census(FULL),
        PeerCensus {
            active: 1,
            draining: 2
        }
    );
    assert_peer_share_refuses(
        &mut table,
        FULL,
        "two draining and one active fill a share of 3",
    );
}
