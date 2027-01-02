//! The hub: the driver's one transport and one receive view, shared by the engine clients of every endpoint.
//!
//! Invariants owned by this module:
//!
//! - ONE RECEIVE A TURN: [`Hub::receive`] makes the turn's one receive call on the transport, through the pool's one view, for at most the hub's batch, which is the least batch of the driver's clients. So the clients together post no second ring and no second batch against the pool's control reserve, and a client's own poll takes everything filed for it. The driver's call at a due silence deadline makes one receive more for each pass of its reading, each behind the finish of the one before, so one batch stands filed at a time there too.
//! - FILED BY PEER: a datagram reaches the [`Port`] of the endpoint whose index the transport attributed it to, and no other port. A datagram the transport attributed to no peer, or to a peer index at or above the endpoint count, is dropped at the receive and counted in the strangers.
//! - EACH CLIENT SEES ITS ENDPOINT AS PEER 0: a port hands its client each datagram as from peer 0 and sends each of the client's datagrams to its own endpoint, so the engine client runs unchanged, one for each endpoint.
//! - NO LEASE BEHIND A TURN: [`Hub::finish`] drops every lease a port did not take, so the hub holds no received lease between two turns, also for a client its turn did not poll, and none between two passes of a reading.
//! - Each client's poll calls the transport's reclaim, as a client over a transport of its own does: a port's reclaim is the transport's, one call a poll. What a call returns is the transport's to bound, so the hub gives the device's returns a call for each client's poll and no pace of its own.

use std::cell::RefCell;
use std::rc::Rc;

use crate::net::datagram::{DatagramError, Datagrams, Outgoing, PeerId, Received};
use crate::net::packet::{PacketLease, PacketPool};

#[cfg(test)]
use crate::net::driver_tests::{Plant, planted};

/// The peer every engine client names its owner by.
const OWNER: PeerId = PeerId(0);

/// Datagrams one send call of a port carries to the transport under its endpoint's index: as many as the engine client hands one call.
const SEND_CHUNK: usize = 8;

/// What [`Filing::take`] hands each item to, with whether its datagram was truncated. A closure is one. The port's own is [`Slots`], a type whose hand-over stands in line: a poll's receive and a pass's each hold the port's receive, and a closure there is built once and called from both.
pub(in crate::net) trait Taker<T> {
    fn hand(&mut self, item: T, truncated: bool);
}

impl<T, F: FnMut(T, bool)> Taker<T> for F {
    fn hand(&mut self, item: T, truncated: bool) {
        self(item, truncated);
    }
}

/// The slots of a port's receive call, filled in arrival order with each datagram as from the owner.
struct Slots<'s, 'p> {
    into: &'s mut [Option<PacketLease<'p>>],
    meta: &'s mut [Received],
    at: usize,
}

impl<'m: 'p, 'p> Taker<PacketLease<'m>> for Slots<'_, 'p> {
    #[inline(always)]
    fn hand(&mut self, lease: PacketLease<'m>, truncated: bool) {
        self.into[self.at] = Some(lease);
        self.meta[self.at] = Received {
            peer: Some(OWNER),
            truncated,
        };
        self.at += 1;
    }
}

/// One receive batch, each item under what the transport reported of its datagram.
pub(in crate::net) struct Filing<T> {
    items: Box<[Option<T>]>,
    meta: Box<[Received]>,
    /// The slots the last receive filled.
    got: usize,
    endpoints: u16,
    strangers: u64,
}

impl<T> Filing<T> {
    pub(in crate::net) fn new(batch: usize, endpoints: u16) -> Self {
        Self {
            items: std::iter::repeat_with(|| None).take(batch).collect(),
            meta: vec![Received::default(); batch].into_boxed_slice(),
            got: 0,
            endpoints,
            strangers: 0,
        }
    }

    /// The bytes a filing of `batch` slots holds.
    pub(super) fn bytes(batch: usize) -> usize {
        batch.saturating_mul(size_of::<Option<T>>() + size_of::<Received>())
    }

    /// Files the first `got` slots, which a receive just filled: an item whose datagram the transport attributed to an endpoint stays for that endpoint's [`take`](Self::take), and every other item is dropped here and counted as a stranger's.
    // IN LINE IN EACH CALLER: two callers hold this, the driver's turn and a pass of its reading, and with no mark it stands out of line in both.
    #[inline(always)]
    pub(in crate::net) fn file(&mut self, got: usize) {
        self.got = got.min(self.items.len());
        for at in 0..self.got {
            let filed = (self.meta[at].peer).is_some_and(|peer| peer.0 < self.endpoints);
            if !filed && self.items[at].take().is_some() {
                self.strangers += 1;
            }
        }
    }

    /// Hands `hand` at most `room` of the items filed for `endpoint`, in arrival order, each with whether its datagram was truncated, and returns how many.
    // IN LINE IN EACH CALLER: two callers hold this, the driver's turn and a pass of its reading, and with no mark it stands out of line in both.
    #[inline(always)]
    pub(in crate::net) fn take(
        &mut self,
        endpoint: PeerId,
        room: usize,
        mut hand: impl Taker<T>,
    ) -> usize {
        let mut handed = 0;
        for at in 0..self.got {
            if handed == room {
                break;
            }
            if self.meta[at].peer != Some(endpoint) {
                continue;
            }
            if let Some(item) = self.items[at].take() {
                hand.hand(item, self.meta[at].truncated);
                handed += 1;
            }
        }
        handed
    }

    /// Drops every item no endpoint took.
    // IN LINE IN EACH CALLER: two callers hold this, the driver's turn and a pass of its reading, and with no mark it stands out of line in both.
    #[inline(always)]
    pub(in crate::net) fn clear(&mut self) {
        self.items[..self.got].fill_with(|| None);
        self.got = 0;
    }

    /// The items filed and not taken.
    #[cfg(any(test, kani))]
    pub(in crate::net) fn held(&self) -> usize {
        self.items.iter().flatten().count()
    }
}

/// The driver's transport `D` behind one receive a turn, which every endpoint's [`Port`] shares.
pub(in crate::net) struct Hub<'m, D> {
    transport: D,
    pool: &'m PacketPool<'m>,
    filing: Filing<PacketLease<'m>>,
    /// The failure of the turn's receive, which each port's receive of that turn returns.
    failed: Option<DatagramError>,
}

impl<'m, D: Datagrams<'m>> Hub<'m, D> {
    /// A hub over `transport` that receives at most `batch` datagrams a turn from `pool`'s buffers and files them for `endpoints` endpoints.
    pub(in crate::net) fn new(
        transport: D,
        pool: &'m PacketPool<'m>,
        batch: u32,
        endpoints: u16,
    ) -> Rc<RefCell<Self>> {
        Rc::new(RefCell::new(Self {
            transport,
            pool,
            filing: Filing::new(batch as usize, endpoints),
            failed: None,
        }))
    }

    /// The bytes a hub of `batch` receive slots holds on the heap: its shared cell with the transport and the two counts beside it, and its filing.
    pub(super) fn bytes(batch: u32) -> usize {
        (size_of::<RefCell<Self>>() + 2 * size_of::<usize>()).saturating_add(Filing::<
            PacketLease<'m>,
        >::bytes(
            batch as usize
        ))
    }

    /// The turn's one receive: at most one batch from the transport, filed by peer. Returns the datagrams the transport returned, strangers among them; a receive that failed returns none and is kept for the ports of this turn to report.
    // IN LINE IN EACH CALLER: two callers hold this, the driver's turn and a pass of its reading, and with no mark it stands out of line in both.
    #[inline(always)]
    pub(in crate::net) fn receive(&mut self) -> usize {
        let Filing { items, meta, .. } = &mut self.filing;
        match self.transport.receive(self.pool, items, meta) {
            Ok(got) => {
                self.failed = None;
                self.filing.file(got);
                got
            }
            Err(error) => {
                self.failed = Some(error);
                0
            }
        }
    }

    /// Ends the turn: drops every lease no port took.
    // IN LINE IN EACH CALLER: two callers hold this, the driver's turn and a pass of its reading, and with no mark it stands out of line in both.
    #[inline(always)]
    pub(in crate::net) fn finish(&mut self) {
        #[cfg(test)]
        let kept = planted(Plant::LeasesKept);
        #[cfg(not(test))]
        let kept = false;
        if !kept {
            self.filing.clear();
        }
    }

    /// Datagrams the transport handed over so far.
    pub(in crate::net) fn received(&self) -> u64 {
        self.transport.rx_drawn()
    }

    /// The transport's receive ring at this call, as [`Datagrams::rx_ring`] gives it.
    pub(in crate::net) fn ring(&self) -> u32 {
        self.transport.rx_ring()
    }

    /// Datagrams dropped at the receive as of no configured endpoint.
    pub(in crate::net) fn strangers(&self) -> u64 {
        self.filing.strangers
    }

    /// Takes `hub` apart and gives its transport back. The caller holds the hub's last share: a port of a driver lives only inside the engine client it was built into, one a client, since a build whose client is refused takes that client's port back, drops it and makes no driver; and the driver's close hands `hub` over once each client is gone with the port its own close returned.
    ///
    /// # Panics
    ///
    /// Where a port of `hub` still stands, which a driver that closed each of its clients cannot leave.
    pub(in crate::net) fn into_transport(hub: Rc<RefCell<Self>>) -> D {
        let Some(hub) = Rc::into_inner(hub) else {
            unreachable!("a port of the hub outlived its client")
        };
        hub.into_inner().transport
    }

    /// The leases filed and not taken.
    #[cfg(test)]
    pub(in crate::net) fn held(&self) -> usize {
        self.filing.held()
    }

    /// The transport, for a case that scripts it between two calls of its driver.
    #[cfg(test)]
    pub(in crate::net) fn transport_mut(&mut self) -> &mut D {
        &mut self.transport
    }
}

/// One endpoint's side of the hub: the transport an engine client is built over.
pub(in crate::net) struct Port<'m, D> {
    hub: Rc<RefCell<Hub<'m, D>>>,
    endpoint: PeerId,
}

impl<'m, D> Port<'m, D> {
    /// The port of `endpoint` on `hub`.
    pub(in crate::net) fn new(hub: &Rc<RefCell<Hub<'m, D>>>, endpoint: PeerId) -> Self {
        Self {
            hub: Rc::clone(hub),
            endpoint,
        }
    }
}

impl<'m, D: Datagrams<'m>> Datagrams<'m> for Port<'m, D> {
    /// Hands over what the hub filed for this endpoint in the turn's receive, each datagram as from peer 0.
    // IN LINE IN EACH CALLER: two callers hold this, the driver's turn and a pass of its reading, and with no mark it stands out of line in both.
    #[inline(always)]
    fn receive<'p>(
        &mut self,
        _pool: &'p PacketPool<'m>,
        into: &mut [Option<PacketLease<'p>>],
        meta: &mut [Received],
    ) -> Result<usize, DatagramError> {
        let mut hub = self.hub.borrow_mut();
        if let Some(error) = hub.failed {
            return Err(error);
        }
        let room = into.len().min(meta.len());
        let slots = Slots { into, meta, at: 0 };
        Ok(hub.filing.take(self.endpoint, room, slots))
    }

    fn rx_ring(&self) -> u32 {
        self.hub.borrow().transport.rx_ring()
    }

    /// The count of the hub's transport, which the turn's one receive draws from. Every port of the hub reads this one count, whichever endpoint a frame was filed for, and a port's own receive hands over what the turn's receive filed for its endpoint.
    fn rx_drawn(&self) -> u64 {
        self.hub.borrow().transport.rx_drawn()
    }

    fn reclaim(&mut self) {
        self.hub.borrow_mut().transport.reclaim();
    }

    /// Sends `batch` to this endpoint: the client names its owner peer 0, and the transport is handed each datagram under the endpoint's own index. For an endpoint behind the first, one call takes at most [`SEND_CHUNK`] datagrams, the prefix the send contract lets a transport take, which is every datagram the engine client hands one call.
    fn send(&mut self, batch: &[Outgoing<'_, 'm>]) -> Result<usize, DatagramError> {
        self.send_counted(batch, &[])
    }

    fn send_counted(
        &mut self,
        batch: &[Outgoing<'_, 'm>],
        resends: &[u8],
    ) -> Result<usize, DatagramError> {
        let mut hub = self.hub.borrow_mut();
        // The first endpoint is the transport's peer 0 as it is its client's.
        if self.endpoint == OWNER || batch.is_empty() {
            return hub.transport.send_counted(batch, resends);
        }
        let chunk = &batch[..batch.len().min(SEND_CHUNK)];
        let mut named = [chunk[0]; SEND_CHUNK];
        for (named, datagram) in named.iter_mut().zip(chunk) {
            *named = Outgoing {
                peer: self.endpoint,
                ..*datagram
            };
        }
        let resends = &resends[..resends.len().min(chunk.len())];
        hub.transport.send_counted(&named[..chunk.len()], resends)
    }
}

/// Kani proofs of the hub's filing: one receive batch, filed and then taken by every endpoint.
///
/// Bounds: eight endpoints and a batch of four slots, of which the receive filled any prefix, each endpoint's take with room for the whole batch, as a client's poll has. Each datagram is attributed to any peer index of the 65,536 or to no peer, and truncated or not. An item is its slot's number, so a proof tells which datagram a port was handed. The proofs cover the filing alone: the transport's receive, the leases' return to their pool and the clients' polls are the cases' of `net::driver_tests::owners` to show.
#[cfg(kani)]
mod verification {
    use super::Filing;
    use crate::net::datagram::{PeerId, Received};

    const ENDPOINTS: u16 = 8;
    const BATCH: usize = 4;

    /// A filing whose receive filled the first `got` of its slots, with the peer each slot's datagram is attributed to.
    fn received() -> (Filing<u8>, [Option<PeerId>; BATCH], usize) {
        let mut filing = Filing::new(BATCH, ENDPOINTS);
        let got: usize = kani::any();
        kani::assume(got <= BATCH);
        let mut peers = [None; BATCH];
        for at in 0..BATCH {
            let peer = kani::any::<bool>().then(|| PeerId(kani::any()));
            peers[at] = peer;
            filing.meta[at] = Received {
                peer,
                truncated: kani::any(),
            };
            filing.items[at] = (at < got).then_some(at as u8);
        }
        (filing, peers, got)
    }

    /// Over every such batch: an endpoint's take hands it only datagrams the transport attributed to its own index, in arrival order, and returns their count, which is what a port's receive reports to its client; each datagram attributed to an endpoint is handed over exactly once, to that endpoint, with its truncation flag; each datagram attributed to no peer, or to an index at or above the endpoint count, is handed to no endpoint and counted once as a stranger's; and behind the takes the filing holds nothing.
    #[kani::proof]
    #[kani::unwind(9)]
    fn a_datagram_reaches_the_client_of_its_own_peer_alone_and_a_strangers_reaches_none() {
        let (mut filing, peers, got) = received();
        let truncated: [bool; BATCH] = std::array::from_fn(|at| filing.meta[at].truncated);
        filing.file(got);
        let mut handed = [0u8; BATCH];
        let mut endpoint = 0;
        while endpoint < ENDPOINTS {
            let own = Some(PeerId(endpoint));
            // The slot this take handed last and the datagrams it handed so far.
            let (mut last, mut calls) = (None, 0);
            let count = filing.take(PeerId(endpoint), BATCH, |item, cut| {
                let at = usize::from(item);
                assert!(peers[at] == own, "a datagram reached another peer's client");
                assert!(cut == truncated[at]);
                assert!(last.is_none_or(|last| last < at), "out of arrival order");
                last = Some(at);
                calls += 1;
                handed[at] += 1;
            });
            assert!(
                count == calls,
                "a take returned another count than it handed"
            );
            endpoint += 1;
        }
        let mut strangers = 0;
        for at in 0..BATCH {
            let known = peers[at].is_some_and(|peer| peer.0 < ENDPOINTS);
            let filled = at < got;
            assert!(handed[at] == u8::from(filled && known));
            strangers += u64::from(filled && !known);
        }
        assert!(filing.strangers == strangers);
        assert!(filing.held() == 0);
        kani::cover!(got == BATCH && strangers == 0);
        kani::cover!(got == BATCH && strangers == 2);
        kani::cover!(peers[0] == Some(PeerId(7)) && peers[1] == Some(PeerId(8)) && got == 2);
        // Two datagrams of one endpoint with another's between them.
        let (one, other) = (Some(PeerId(3)), Some(PeerId(5)));
        kani::cover!(peers[0] == one && peers[1] == other && peers[2] == one && got == 3);
    }

    /// The control: a planted filing by arrival order, which hands the datagram in slot `at` to endpoint `at` whatever peer the transport attributed it to. Its cover is satisfied by a batch in which the rule hands that datagram to another endpoint or to none, and its assertion shows that the two agree exactly where the transport attributed the datagram to peer `at`.
    #[kani::proof]
    #[kani::unwind(9)]
    fn a_planted_filing_by_arrival_order_hands_a_datagram_to_another_peers_client() {
        let (mut filing, peers, got) = received();
        let at: usize = kani::any();
        kani::assume(at < got);
        let by_arrival = PeerId(at as u16);
        filing.file(got);
        let mut by_rule = None;
        let mut endpoint = 0;
        while endpoint < ENDPOINTS {
            filing.take(PeerId(endpoint), BATCH, |item, _| {
                if usize::from(item) == at {
                    by_rule = Some(PeerId(endpoint));
                }
            });
            endpoint += 1;
        }
        kani::cover!(by_rule != Some(by_arrival));
        assert!((by_rule == Some(by_arrival)) == (peers[at] == Some(by_arrival)));
    }
}
