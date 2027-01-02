//! A frame of the peer behind a whole batch that the transport refuses on its
//! bytes: which receive call takes which frames off the port, and which frame
//! the one lease is over.
//!
//! The case drives a `Burst` over the mock port and the mock pools through
//! `Datagrams::receive`. Behind each call, and ahead of the next, it reads the
//! port's queue, the caller's slots, the count of drawn frames and the report.

use spdk_sys as sys;

use super::burst::Burst;
use super::burst_tests::{LOCAL, PEERS};
use super::mempool::Role;
use super::mock::{self, COUNT, Forged, MockPort, iova};
use super::wire::{Refused, Wire};
use crate::net::{Datagrams, PacketLease, PacketPool, PeerId, Received};
use crate::storage::{EngineBudget, PoolKind};

/// A frame of the peer behind frames the transport refuses on their bytes is reached by the receive calls that draw the refused ones, one batch a call, whatever those calls return. Over a burst whose batch is two, three frames for another destination stand at the port ahead of one frame of the peer, and the refused frames carry a payload of the peer's length and other bytes. The first call takes the first two frames off the port and no more: behind it the port holds the third and the fourth, in order. It returns none, leaves every slot without a lease and every slot's metadata as the case set it, and the count of drawn frames rises by two. The second call takes the other two and leaves the port empty; it leases the peer's frame into slot 0, by that frame's own bytes and with the peer's metadata, and writes no other slot; the count stands at four and the refusals at three. So the rise of that count, and not the count a call returns, tells a caller that a call took frames off the port while a frame of the peer may stand behind them. A receive that drew the next batch into a store of its own ahead of its return leaves the port empty behind the first call; one that paired a batch's two results with the opposite frames leases the refused frame's bytes; one that counted the refused batch and then skipped its next read of the port leases nothing in the second call.
#[test]
fn refused_frames_ahead_of_the_peers_are_drawn_a_batch_a_call_and_counted_where_a_call_returns_none()
 {
    /// Metadata no receive of this scene writes: a peer it has none of, on a datagram cut short.
    const UNWRITTEN: Received = Received {
        peer: Some(PeerId(7)),
        truncated: true,
    };
    /// The metadata of a whole frame of the scene's one peer.
    const WHOLE: Received = Received {
        peer: Some(PeerId(0)),
        truncated: false,
    };
    /// The payload of the peer's frame.
    const PEERS_OWN: &[u8] = b"the peer's";
    /// The payload of each refused frame: as long as the peer's, and other bytes.
    const ELSEWHERE: &[u8] = b"elsewhere!";
    /// The payload under each slot's lease.
    fn leased<'l>(leases: &'l [Option<PacketLease<'_>>; 4]) -> [Option<&'l [u8]>; 4] {
        leases
            .each_ref()
            .map(|slot| slot.as_ref().map(PacketLease::bytes))
    }
    let arena = mock::arena();
    let header = mock::arena_pool(arena, PoolKind::PacketHeader, Role::Header);
    let payload = mock::payload_pool(arena, COUNT);
    let receive_ops = mock::arena_pool(arena, PoolKind::PacketReceive, Role::Receive);
    let receive = PacketPool::new(arena, PoolKind::PacketReceive, 2).unwrap();
    let port = MockPort {
        receive: Some(receive_ops.state),
        ..MockPort::open()
    };
    let registration = Box::leak(Box::new(Forged(iova, || true)));
    let wire = Wire::new(LOCAL, &PEERS, &mut EngineBudget::unlimited()).unwrap();
    let pools = [header.state, payload.state, receive_ops.state];
    let budget = &mut EngineBudget::unlimited();
    // A batch of two: one receive takes at most two frames off the port.
    let mut burst = Burst::new(port, wire, pools, registration, mock::watch(), 2, budget).unwrap();
    let (peers, rx) = mock::inbound(&LOCAL, &PEERS[0], PEERS_OWN);
    let (mut elsewhere, _) = mock::inbound(&LOCAL, &PEERS[0], ELSEWHERE);
    // Byte 37 is the low byte of the UDP destination port: the frame is for a port the station does not hold.
    elsewhere[37] ^= 1;
    let arrive = |frame: &[u8]| {
        let headroom = sys::RTE_PKTMBUF_HEADROOM as u16;
        mock::arrive_on(receive_ops.state, receive.layout(), frame, rx, headroom)
    };
    let arriving = [
        arrive(&elsewhere),
        arrive(&elsewhere),
        arrive(&elsewhere),
        arrive(&peers),
    ];
    burst.port_mut().arriving = arriving.to_vec();
    let mut leases: [Option<PacketLease<'_>>; 4] = std::array::from_fn(|_| None);
    let mut meta = [UNWRITTEN; 4];
    assert_eq!(
        burst.receive(&receive, &mut leases, &mut meta),
        Ok(0),
        "the first call refuses the batch it drew"
    );
    assert_eq!(
        burst.port().arriving,
        arriving[2..],
        "the third and the fourth frame stay with the port, in order"
    );
    assert_eq!(leased(&leases), [None; 4], "no lease behind the first call");
    assert_eq!(meta, [UNWRITTEN; 4], "no metadata behind the first call");
    assert_eq!(burst.rx_drawn(), 2, "one batch drawn, none handed over");
    assert_eq!(burst.report().dropped[Refused::Destination as usize], 2);
    assert_eq!(burst.receive(&receive, &mut leases, &mut meta), Ok(1));
    assert_eq!(
        burst.port().arriving,
        arriving[4..],
        "the second call takes the third and the fourth frame"
    );
    assert_eq!(
        leased(&leases),
        [Some(PEERS_OWN), None, None, None],
        "one lease, over the fourth frame's bytes"
    );
    assert_eq!(meta, [WHOLE, UNWRITTEN, UNWRITTEN, UNWRITTEN]);
    assert_eq!(burst.rx_drawn(), 4, "each frame the port returned");
    assert_eq!(burst.report().dropped[Refused::Destination as usize], 3);
    drop(leases);
    assert_eq!(arena.report(PoolKind::PacketReceive).free, COUNT);
}
