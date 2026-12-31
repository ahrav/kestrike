//! The one datagram seam both endpoint roles drive: a bounded nonblocking
//! receive batch of packet leases and a bounded send batch of a header plus at
//! most two payload pieces.
//!
//! Invariants every implementation upholds:
//!
//! - One call handles at most the batch it is given and never blocks; no
//!   datagram ready is a successful empty batch.
//! - A receive posts buffers from the endpoint's receive pool, lets them be
//!   written, and hands datagram `i` back as a control lease in slot `i`,
//!   its length the bytes kept, with its peer and whether the datagram was
//!   longer than the buffer; a truncated datagram keeps only its first
//!   `capacity` bytes. Only a buffer the transport finished writing becomes
//!   a lease. A receive may keep buffers posted to its device ring between
//!   calls.
//! - A send takes datagrams in order and reports the prefix it took from its
//!   caller: datagrams before the returned count were taken whole, later
//!   ones were not taken and stay with the caller. Only a datagram the
//!   transport knows it did not take stands behind the count, so the last
//!   datagram of the prefix may be one the transport's device did not send.
//!   A taken datagram is in the transport's custody with its transmission
//!   and its delivery unconfirmed, and the caller covers one that never
//!   arrives as it covers a datagram lost on the link. A transport that
//!   must recover before it sends again, as one whose device may hold a
//!   datagram is, answers each send until then with
//!   [`DatagramError::RecoveryDue`]: it took nothing of that call, and
//!   every datagram of it stays with the caller, none of them failed.
//! - A send copies the header and every [`Payload::Inline`] piece before it
//!   returns. For a [`Payload::Retained`] piece it takes a device reference
//!   to the source buffer's incarnation before publishing the datagram, and
//!   that reference lasts until the device returns it or a proven stop of
//!   the device establishes that it can be released locally; a datagram the
//!   transport did not take holds no reference once the call returns. The
//!   caller may drop its own handle at once: the buffer stays off the free
//!   stack until the last reference returns.
//! - The count of drawn frames never falls, and only a receive call that
//!   drew a frame raises it, while its total stays within a `u64`
//!   ([`Datagrams::rx_drawn`]).
//!
//! Every transport implements this one contract; the in-memory test link is one implementation.

use std::task::Poll;

use super::geometry::FRAGMENT_LEN;
use super::packet::{PacketLease, PacketPool};
use crate::storage::device::RECEIVE_DATA;
use crate::storage::{IO_UNIT, SourceRange};

/// The most payload pieces one datagram carries after its header.
pub const MAX_PAYLOAD_SLICES: usize = 2;

/// Bytes of every frame's fixed header.
pub const HEADER_LEN: usize = 192;

/// Bytes of a PUT DATA frame's header tag, which lies between the frame's header and its body.
pub const HEADER_TAG_LEN: usize = 16;

/// The longest datagram either endpoint sends: a PUT DATA frame's header, its header tag and one whole fragment.
pub const MAX_DATAGRAM: usize = HEADER_LEN + HEADER_TAG_LEN + FRAGMENT_LEN as usize;

/// The most GET frames one packed datagram carries: 2 to `MAX_PACKED_GETS` canonical GET frames back to back, each a
/// 192-byte header with an empty body under its own session sequence and tag.
///
/// The value is part of the wire contract between builds: an owner accepts at least the largest pack any client
/// build sends. An owner handles a packed datagram of up to this many frames frame by frame and drops a longer one
/// whole, as malformed when it arrives untruncated from a configured peer.
pub const MAX_PACKED_GETS: usize = 8;

const _: () = assert!(MAX_PACKED_GETS >= 2 && MAX_PACKED_GETS * HEADER_LEN <= MAX_DATAGRAM);

/// Bytes of the Ethernet, IPv4 and UDP headers in front of every datagram.
pub const FRAME_OVERHEAD: usize = 14 + 20 + 8;

// A PUT DATA BODY STARTS ON A UNIT: a PUT DATA frame the card lays at the start of a receive buffer's data room takes
// its Ethernet, IPv4 and UDP headers, its frame header and its header tag ahead of its body, so the body starts one
// I/O unit into the buffer, where a drive's command can take it in place.
const _: () = assert!(RECEIVE_DATA + FRAME_OVERHEAD + HEADER_LEN + HEADER_TAG_LEN == IO_UNIT);

/// A configured peer, by its index in the endpoint's fixed peer list.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, PartialOrd, Ord)]
pub struct PeerId(pub u16);

/// The longest peer list an endpoint holds: a [`PeerId`] names each index below it.
pub const MAX_PEERS: usize = u16::MAX as usize;

/// What a receive learned about one datagram besides its bytes.
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq)]
pub struct Received {
    pub peer: Option<PeerId>,
    /// The datagram was longer than the buffer; the buffer keeps its first `capacity` bytes.
    pub truncated: bool,
}

/// One payload piece of a datagram.
#[derive(Debug, Clone, Copy)]
pub enum Payload<'b, 'a> {
    /// Bytes the transport copies before the send returns, such as a control frame's body.
    Inline(&'b [u8]),
    /// A range of a retained arena buffer the device reads in place; the frame encodes the same bytes.
    Retained(SourceRange<'b, 'a>),
}

impl Payload<'_, '_> {
    pub const EMPTY: Self = Self::Inline(&[]);

    pub fn len(&self) -> usize {
        self.bytes().len()
    }

    /// The piece's bytes, as the frame encodes them and the device sends them.
    pub fn bytes(&self) -> &[u8] {
        match self {
            Self::Inline(bytes) => bytes,
            Self::Retained(source) => source.bytes(),
        }
    }

    pub fn is_empty(&self) -> bool {
        self.len() == 0
    }
}

/// One datagram to send: a header and up to [`MAX_PAYLOAD_SLICES`] payload pieces, concatenated on the wire in that order.
#[derive(Debug, Clone, Copy)]
pub struct Outgoing<'b, 'a> {
    pub peer: PeerId,
    pub header: &'b [u8],
    pub payload: [Payload<'b, 'a>; MAX_PAYLOAD_SLICES],
}

impl Outgoing<'_, '_> {
    /// The datagram's length on the wire.
    pub fn len(&self) -> usize {
        self.header.len() + self.payload.iter().map(Payload::len).sum::<usize>()
    }

    pub fn is_empty(&self) -> bool {
        self.len() == 0
    }
}

/// What a transport holds for the datagrams of sends made now.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct SendRoom {
    pub datagrams: usize,
    /// The retained payload pieces over all of those datagrams.
    pub pieces: usize,
}

impl SendRoom {
    pub const UNBOUNDED: Self = Self {
        datagrams: usize::MAX,
        pieces: usize::MAX,
    };

    /// Whether a datagram of any payload fits.
    #[inline]
    pub(super) fn fits_any(&self) -> bool {
        self.datagrams > 0 && self.pieces >= MAX_PAYLOAD_SLICES
    }

    /// Takes the room of one datagram of `payload`, or returns false and takes nothing where it does not fit.
    #[inline]
    pub(super) fn take(&mut self, payload: &[Payload<'_, '_>; MAX_PAYLOAD_SLICES]) -> bool {
        let retained = |piece: &&Payload<'_, '_>| matches!(piece, Payload::Retained(_));
        let pieces = payload.iter().filter(retained).count();
        if self.datagrams == 0 || self.pieces < pieces {
            return false;
        }
        self.datagrams -= 1;
        self.pieces -= pieces;
        true
    }
}

/// A call that failed with nothing taken or received.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum DatagramError {
    /// The transport is closed. A transport that returned this from a
    /// receive carries no datagram again, and an owner ends its tenure on
    /// it (`Owner::transport_closed`).
    Closed,
    /// The transport reported an error; `code` is its platform error number when it has one.
    Failed { code: Option<i32> },
    /// A send met a transport whose recovery is due. The transport took none of this call's datagrams and posted
    /// none, and it takes nothing of a later call until its recovery ran, which a later
    /// [`reclaim`](Datagrams::reclaim) runs. The caller keeps every datagram it offered, none of which failed,
    /// and can offer them again behind that reclaim: the answer states custody and promises no later send. An
    /// owner keeps the work that is still eligible for a retry it admits. The engine's client offers none again:
    /// it records the answer as an input-output error and goes on. Only a send returns it.
    RecoveryDue,
}

/// A bounded, nonblocking datagram transport over a fixed peer set, whose
/// retained payload sources and receive buffers live in arena `'a`, so it
/// may keep receive buffers posted across calls.
pub trait Datagrams<'a> {
    /// Receives at most `min(into.len(), meta.len())` datagrams from `pool`'s
    /// buffers without blocking, filling `into` and `meta` in step, and
    /// returns how many arrived. Slots past the count are left as they were.
    /// Every call passes the same pool, which owns the buffers the transport
    /// keeps posted.
    ///
    /// # Errors
    ///
    /// `DatagramError` when the transport fails before any datagram arrived; nothing is filled.
    fn receive<'p>(
        &mut self,
        pool: &'p PacketPool<'a>,
        into: &mut [Option<PacketLease<'p>>],
        meta: &mut [Received],
    ) -> Result<usize, DatagramError>;

    /// Receive buffers the transport keeps posted to its device ring between
    /// calls: the effective descriptor count after the device's own
    /// adjustment, every one of which the device may refill at once.
    fn rx_ring(&self) -> u32;

    /// The frames drawn so far from this transport's receive source: every
    /// frame a receive call removed from the device or the link, counted at
    /// the draw and ahead of any check of the frame, the ones the call refused
    /// or handed to no slot among them. Transports that share one source, as
    /// the ends of one side of a link and the ports of one hub do, give that
    /// source's one count, so a handle can read above zero ahead of its own
    /// first receive. The count never falls. A receive call that drew none
    /// leaves it as it was, and so do a send and a reclaim, so its rise across
    /// a turn's receive call is what that call drew, whatever the call handed
    /// in, where no other receive draws from the source between the two reads.
    /// A transport that wraps another gives the count of the one under it,
    /// also for a lease it does not hand on. All of this holds while the total
    /// a reader sees, a sum over several sources among them, stays at most
    /// `u64::MAX`. No code checks that bound: at one frame a nanosecond it
    /// takes over five hundred years to reach.
    fn rx_drawn(&self) -> u64;

    /// Returns the device references of transmits the device finished
    /// reading, within a bounded budget and without sending. The endpoint
    /// calls it every turn, sending or not, so a device's returns reach the
    /// pool even while the endpoint is closed or idle. A transport whose
    /// reclaim recovers its device, which that budget does not bound, and a
    /// wrapper whose reclaim calls such a transport's, answers for it in
    /// [`recovered`](Self::recovered).
    fn reclaim(&mut self);

    /// Whether the latest [`reclaim`](Self::reclaim) recovered the transport's device: ran a recovery of it that left the transport open. True behind every such reclaim, whatever caused the recovery, and false from the head of the next reclaim; on the burst transport that is exactly where the latest service added one to the `recoveries` of its report. A recovery is the exception to the bounded budget of `reclaim`: it holds the caller for the device's stop and restart, and the restarted device receives before the call returns. A time the caller read ahead of that call is then older than what the transport receives next, so an endpoint that judges its turn's work at such a time ends the turn there. The owner's turn does, unless the turn before it ended so: the second such turn in a row goes on at that time, so a device that is recovered at every reclaim leaves the owner every second turn for its work. Behind a recovery that closed the transport the answer is false: the receive and the sends of that turn return [`DatagramError::Closed`], so the turn takes and sends nothing at the time read before the pause. The owner's turn is the member's one reader, so the default is wrong only under an owner: a wrapper that an owner is built over answers as its inner transport does where that transport's answer can be true, and a transport whose own reclaim runs no recovery inside its caller's call keeps the default.
    fn recovered(&self) -> bool {
        false
    }

    /// The count of outbound datagrams the host's bandwidth allowance has queued or dropped so far, where the transport's device reports it; the endpoint asks for it at a bounded interval to shape its egress below the allowance. `Pending` where the call asked for a read that another thread makes, or where such a read has not ended: a later call returns its answer, and the call never waits for it. `Ready(None)` where the device reports no count or the read gave none. An answer of the device ahead of a recovery is never given behind it.
    fn egress_exceeded(&mut self) -> Poll<Option<u64>> {
        Poll::Ready(None)
    }

    /// The room for sends made now, an upper bound: a send within it can still take a shorter prefix. The owner's data round stages no frame past it, so the default is wrong only under an owner whose transport runs out of room.
    fn send_room(&self) -> SendRoom {
        SendRoom::UNBOUNDED
    }

    /// Sends `batch` in order without blocking and returns the length of the prefix the transport took whole from its caller. It posts no datagram behind that prefix to its device. The count states custody and leaves transmission unconfirmed: the last datagram of the prefix may be one the transport's device did not send.
    ///
    /// # Errors
    ///
    /// `DatagramError` when the transport fails before taking the first datagram, and [`DatagramError::RecoveryDue`] when it takes none because its recovery is due.
    fn send(&mut self, batch: &[Outgoing<'_, 'a>]) -> Result<usize, DatagramError>;

    /// Uses the [`send`](Self::send) contract. Each `resends[i]` counts the sender's earlier sends of the frame in `batch[i]`.
    ///
    /// # Errors
    ///
    /// As [`send`](Self::send).
    fn send_counted(
        &mut self,
        batch: &[Outgoing<'_, 'a>],
        resends: &[u8],
    ) -> Result<usize, DatagramError> {
        let _ = resends;
        self.send(batch)
    }
}
