//! The simulated link's premature return under the contract of its unsafe setter, in two cases small enough
//! for an interpreter of the library's test target: a source whose reference a send returned is read in
//! place, through the address the link kept, at each read of the queued entry, and a write the case makes
//! between two reads through a view that ends in its own statement shows at the next read.
//!
//! Each case keeps the duties the setter names: the source's buffer is taken under a borrow of the case's
//! own arena and kept to the case's end, every write of the source is a statement of its own on the link's
//! thread, every byte the link reads was written first, and the case submits no command over the buffer and
//! posts its receives from the arena's receive pool.

use crate::storage::PoolKind;

use super::datagram::{Datagrams, Outgoing, Payload, PeerId, Received};
use super::link::{Faults, TxRelease, network};
use super::packet::{PacketLease, PacketPool, test_arena};

/// A source changed behind a send under the premature return is delivered as it stands at the delivery:
/// the send returned the source's reference and queued its address, so the receive reads the byte the case
/// wrote behind the send. A link that copied the source at the send would deliver the bytes of the send.
#[test]
fn a_source_changed_behind_a_premature_send_is_delivered_as_it_stands_at_the_delivery() {
    let arena = test_arena(1, 16384);
    let mut buffer = arena.acquire(PoolKind::PacketHeader).unwrap();
    buffer.bytes_mut()[..4].copy_from_slice(b"abcd");
    let (mut near, mut far, net) = network(8, 8400, 0, [Faults::default(); 2]);
    // SAFETY: `buffer` is the one source sent under the mode, and its handle, taken under a borrow of `arena`, lives to the case's end, so its backing stays mapped. Each mutable view of it is a temporary that ends in its own statement, one ahead of the send and one between the send and the receive, the queued entry's one read; those views are the only writes of the source, copy initialized bytes and run on the link's thread. No device takes the buffer: the case submits no command over it, and its receive posts from `pool`, a view of the arena's receive pool.
    unsafe { net.borrow_mut().set_tx_release_premature() };
    {
        let datagram = Outgoing {
            peer: PeerId(0),
            header: b"h",
            payload: [
                Payload::Retained(buffer.source(0..4).unwrap()),
                Payload::EMPTY,
            ],
        };
        assert_eq!(near.send(&[datagram]), Ok(1));
    }
    buffer.bytes_mut()[0] = b'z';
    let pool = PacketPool::new(&arena, PoolKind::PacketReceive, 0).unwrap();
    let mut meta = [Received::default(); 1];
    let mut leases: [Option<PacketLease<'_>>; 1] = [None];
    assert_eq!(far.receive(&pool, &mut leases, &mut meta), Ok(1));
    assert_eq!(leases[0].as_ref().unwrap().bytes(), b"hzbcd");
}

/// An entry queued under the premature return is read in place at each of its reads, also behind a later
/// schedule: the case sets the schedule back behind the send and changes another byte of the source ahead
/// of the look at the queue's back, ahead of the filter over the queue and ahead of the receive, and each
/// read gives the source as it stands then. A link that read the entry by the mode that stands at the
/// read would give the bytes of the send at all three.
#[test]
fn an_entry_queued_under_the_premature_return_is_read_in_place_behind_a_later_schedule() {
    let arena = test_arena(1, 16384);
    let mut buffer = arena.acquire(PoolKind::PacketHeader).unwrap();
    buffer.bytes_mut()[..4].copy_from_slice(b"abcd");
    let (mut near, mut far, net) = network(8, 8400, 0, [Faults::default(); 2]);
    // SAFETY: `buffer` is the one source sent under the mode, and its handle, taken under a borrow of `arena`, lives to the case's end, so its backing stays mapped. Each mutable view of it is a temporary that ends in its own statement: one ahead of the send, and one ahead of each read of the queued entry, the `peek`, the `retain` and the receive. Those views are the only writes of the source, copy initialized bytes and run on the link's thread, so each is ordered before the read that follows it. No device takes the buffer: the case submits no command over it, and its receive posts from `pool`, a view of the arena's receive pool.
    unsafe { net.borrow_mut().set_tx_release_premature() };
    {
        let datagram = Outgoing {
            peer: PeerId(0),
            header: b"h",
            payload: [
                Payload::Retained(buffer.source(0..4).unwrap()),
                Payload::EMPTY,
            ],
        };
        assert_eq!(near.send(&[datagram]), Ok(1));
    }
    net.borrow_mut().set_tx_release(TxRelease::AtDelivery);
    buffer.bytes_mut()[0] = b'z';
    assert_eq!(net.borrow().peek(1).as_deref(), Some(&b"hzbcd"[..]));
    buffer.bytes_mut()[1] = b'y';
    let mut seen = Vec::new();
    net.borrow_mut().retain(1, |bytes| {
        seen.push(bytes.to_vec());
        true
    });
    assert_eq!(seen, [b"hzycd".to_vec()]);
    buffer.bytes_mut()[2] = b'x';
    let pool = PacketPool::new(&arena, PoolKind::PacketReceive, 0).unwrap();
    let mut meta = [Received::default(); 1];
    let mut leases: [Option<PacketLease<'_>>; 1] = [None];
    assert_eq!(far.receive(&pool, &mut leases, &mut meta), Ok(1));
    assert_eq!(leases[0].as_ref().unwrap().bytes(), b"hzyxd");
}
