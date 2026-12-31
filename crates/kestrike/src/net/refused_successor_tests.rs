//! A finished hit behind a later get on its wire slot, seen from the owner: the owner ends the hit on the client's kept final ACK where the later get reached no owner, whether no poll offered its GET, the transport refused it, or the client's close found it so.
//!
//! Each case finishes one hit over the simulated link, retires it while its final ACK waits, and places a get on its wire slot. The transport's refusal is the link's own bound on copied bytes, set to zero for one poll. The expected readings are counted by hand: one datagram reaches the owner, the hit's final ACK, and the owner completes the hit on it.

use crate::storage::EngineBudget;
use crate::storage::owner_fixture::{arena, storage};

use super::fetch::{Outcome, Releases};
use super::link::{Faults, LinkLimits, UNBOUNDED, network};
use super::owner_tests::{RECEIPT_TURNS, client, drive, key, open, payload, pool, start};
use super::requests::RequestId;

/// How the later get stands when it ends.
#[derive(Debug, Clone, Copy, PartialEq)]
enum Later {
    /// One poll offered its GET, the link refused the datagram, and the application cancelled it.
    RefusedThenCancelled,
    /// One poll offered its GET, the link refused the datagram, and the client closed.
    RefusedThenClosed,
    /// No poll offered its GET, and the client closed.
    Closed,
}

/// What the owner read behind the later get's end: its live requests, the datagrams it received, the hits it completed, and the requests a later request superseded.
fn behind_the_hit(later: Later) -> (u32, u64, u64, u64) {
    let object = payload(900, 31);
    let storage = storage(8);
    let buffers = arena(8);
    let receive = pool();
    let client_pool = pool();
    let releases = Releases::new(4, &mut EngineBudget::new(1 << 20)).unwrap();
    let (client_end, owner_end, net) = network(64, 8400, 31, [Faults::default(); 2]);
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
    let first = client
        .get(key(1), 0, 1 << 20, turn * 100, 30_000_000)
        .unwrap();
    let slot = RequestId::from_wire(client.get_wire(first).unwrap()).slot();
    let turn = drive(
        &mut [&mut client],
        &mut owner,
        &control,
        &nets,
        turn,
        5_000,
        |clients| clients[0].outcome(first).is_some(),
    );
    assert_eq!(client.outcome(first), Some(Outcome::Complete));
    assert_eq!(
        owner.census().active,
        1,
        "premise: the final ACK waits in the kept record"
    );
    assert!(client.retire(first));
    let next = client
        .get(key(2), 0, 1 << 20, turn * 100, 30_000_000)
        .unwrap();
    assert_eq!(
        RequestId::from_wire(client.get_wire(next).unwrap()).slot(),
        slot,
        "premise: the later get takes the finished hit's wire slot"
    );
    let before = (owner.report(), owner.serve_report());
    if later != Later::Closed {
        nets[0].borrow_mut().set_limits(LinkLimits {
            copy_bytes: 0,
            ..UNBOUNDED
        });
        let report = client.poll(turn * 100);
        nets[0].borrow_mut().set_limits(UNBOUNDED);
        assert_eq!(
            (report.sent, report.blocked),
            (0, true),
            "premise: the poll offered the later GET, and the link refused it"
        );
    }
    if later == Later::RefusedThenCancelled {
        client.cancel(next);
        drive(
            &mut [&mut client],
            &mut owner,
            &control,
            &nets,
            turn,
            RECEIPT_TURNS,
            |_| false,
        );
    } else {
        let (closed, _) = client.close(turn * 100);
        assert_eq!(
            (closed.sent, closed.blocked),
            (1, false),
            "the close sends the hit's final ACK, and no CANCEL"
        );
        drive(
            &mut [],
            &mut owner,
            &control,
            &nets,
            turn,
            RECEIPT_TURNS,
            |_| false,
        );
    }
    let (after, serve) = (owner.report(), owner.serve_report());
    (
        owner.census().active,
        after.received - before.0.received,
        serve.completed - before.1.completed,
        serve.superseded - before.1.superseded,
    )
}

/// A get whose first GET the transport refused, and that the application then cancelled, reached no owner: it sends no CANCEL, and the finished hit ahead of it on the wire slot keeps its final ACK, which is the one datagram the owner receives and on which the owner completes the hit.
///
/// The case rejects a client that drops the hit's kept receipt where it hands the later GET to a send: the owner then receives neither frame and keeps the finished hit.
#[test]
fn a_successor_whose_first_get_the_transport_refused_leaves_the_finished_hit_its_final_ack() {
    assert_eq!(behind_the_hit(Later::RefusedThenCancelled), (0, 1, 1, 0));
}

/// The client's close behind a get that reached no owner, whether its GET was offered and refused or never offered, sends the finished hit's final ACK and no CANCEL, and the owner completes the hit on it.
///
/// The case rejects a close that leaves the owner of such a wire slot neither frame, and one that sends a CANCEL for a get no owner saw.
#[test]
fn a_close_behind_a_get_that_reached_no_owner_sends_the_finished_hit_s_final_ack_alone() {
    for later in [Later::RefusedThenClosed, Later::Closed] {
        assert_eq!(behind_the_hit(later), (0, 1, 1, 0), "{later:?}");
    }
}
