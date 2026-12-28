//! The owner's endpoint uses both UDP and its in-memory link.
//!
//! Invariants:
//!
//! - WHOLE-DATAGRAM: a send copies the header and each payload piece into one buffer and sends it as one UDP
//!   datagram, so the caller can reuse the source buffers when `send` returns.
//! - PEER-BY-ADDRESS: `Udp::receive` identifies each peer by its configured source address.
//! - LINK-FIRST: `Carrier` keeps peer 0 on the in-memory link and numbers the UDP peers from 1.
//! - SPLIT-BY-PEER: `Carrier::send` routes datagrams in batch order through each peer's transport.

use std::net::{SocketAddr, UdpSocket};

use crate::net::link::LinkEnd;
use crate::net::{
    DatagramError, Datagrams, Outgoing, PacketLease, PacketPool, PacketUse, PeerId, Received,
};

/// A nonblocking UDP socket whose `peers` are numbered from `first`.
pub(crate) struct Udp {
    socket: UdpSocket,
    peers: Vec<SocketAddr>,
    first: u16,
    drawn: u64,
}

impl Udp {
    pub(crate) fn bound(
        listen: SocketAddr,
        peers: &[SocketAddr],
        first: u16,
    ) -> Result<Self, String> {
        let socket =
            UdpSocket::bind(listen).map_err(|error| format!("udp bind {listen}: {error}"))?;
        Self::over(socket, peers, first)
    }

    pub(crate) fn over(
        socket: UdpSocket,
        peers: &[SocketAddr],
        first: u16,
    ) -> Result<Self, String> {
        (socket.set_nonblocking(true)).map_err(|error| format!("udp mode: {error}"))?;
        Ok(Self {
            socket,
            peers: peers.to_vec(),
            first,
            drawn: 0,
        })
    }

    fn failed(error: &std::io::Error) -> DatagramError {
        DatagramError::Failed {
            code: error.raw_os_error(),
        }
    }

    fn peer_of(&self, from: SocketAddr) -> Option<PeerId> {
        let at = self.peers.iter().position(|peer| *peer == from)?;
        Some(PeerId(self.first.checked_add(u16::try_from(at).ok()?)?))
    }
}

impl<'a> Datagrams<'a> for Udp {
    fn receive<'p>(
        &mut self,
        pool: &'p PacketPool<'a>,
        into: &mut [Option<PacketLease<'p>>],
        meta: &mut [Received],
    ) -> Result<usize, DatagramError> {
        let mut count = 0;
        for (slot, meta) in into.iter_mut().zip(meta.iter_mut()) {
            let Ok(mut lease) = pool.acquire(PacketUse::Control) else {
                break;
            };
            match self.socket.recv_from(lease.buffer_mut()) {
                Ok((len, from)) => {
                    self.drawn += 1;
                    // The socket cuts a datagram at the buffer's capacity, so a full buffer reads as truncated.
                    let truncated = len >= lease.capacity();
                    lease.set_len(len);
                    let peer = self.peer_of(from);
                    (*slot, *meta) = (Some(lease), Received { peer, truncated });
                    count += 1;
                }
                Err(error) if error.kind() == std::io::ErrorKind::WouldBlock => break,
                Err(error) if count == 0 => return Err(Self::failed(&error)),
                Err(_) => break,
            }
        }
        Ok(count)
    }

    fn rx_ring(&self) -> u32 {
        0
    }

    fn rx_drawn(&self) -> u64 {
        self.drawn
    }

    fn reclaim(&mut self) {}

    fn send(&mut self, batch: &[Outgoing<'_, 'a>]) -> Result<usize, DatagramError> {
        for (taken, datagram) in batch.iter().enumerate() {
            let at = datagram.peer.0.checked_sub(self.first);
            let Some(to) = at.and_then(|at| self.peers.get(usize::from(at))) else {
                return Err(DatagramError::Failed { code: None });
            };
            let mut bytes = Vec::with_capacity(datagram.len());
            bytes.extend_from_slice(datagram.header);
            (datagram.payload.iter()).for_each(|piece| bytes.extend_from_slice(piece.bytes()));
            match self.socket.send_to(&bytes, to) {
                Ok(_) => {}
                Err(error) if error.kind() == std::io::ErrorKind::WouldBlock => return Ok(taken),
                Err(error) if taken == 0 => return Err(Self::failed(&error)),
                Err(_) => return Ok(taken),
            }
        }
        Ok(batch.len())
    }
}

/// `Carrier` exposes the owner's in-memory link and optional UDP socket as one datagram endpoint.
pub(crate) struct Carrier<'a> {
    link: LinkEnd<'a>,
    udp: Option<Udp>,
}

impl<'a> Carrier<'a> {
    pub(crate) fn over(link: LinkEnd<'a>, udp: Option<Udp>) -> Self {
        Self { link, udp }
    }

    pub(crate) fn peers(&self) -> usize {
        1 + self.udp.as_ref().map_or(0, |udp| udp.peers.len())
    }
}

impl<'a> Datagrams<'a> for Carrier<'a> {
    fn receive<'p>(
        &mut self,
        pool: &'p PacketPool<'a>,
        into: &mut [Option<PacketLease<'p>>],
        meta: &mut [Received],
    ) -> Result<usize, DatagramError> {
        let linked = self.link.receive(pool, into, meta)?;
        let room = into.len().min(meta.len());
        let Some(udp) = self.udp.as_mut().filter(|_| linked < room) else {
            return Ok(linked);
        };
        // The receive contract counts every lease handed back, so a socket error returns the link's count.
        let more = udp.receive(pool, &mut into[linked..], &mut meta[linked..]);
        Ok(linked + more.unwrap_or(0))
    }

    fn rx_ring(&self) -> u32 {
        self.link.rx_ring()
    }

    fn rx_drawn(&self) -> u64 {
        let drawn = self.udp.as_ref().map_or(0, |udp| udp.drawn);
        self.link.rx_drawn().saturating_add(drawn)
    }

    fn reclaim(&mut self) {
        self.link.reclaim();
    }

    fn send(&mut self, batch: &[Outgoing<'_, 'a>]) -> Result<usize, DatagramError> {
        for (taken, datagram) in batch.iter().enumerate() {
            let one = std::slice::from_ref(datagram);
            let sent = match (datagram.peer.0, self.udp.as_mut()) {
                (0, _) => self.link.send(one),
                (_, Some(udp)) => udp.send(one),
                (_, None) => Err(DatagramError::Failed { code: None }),
            };
            match sent {
                Ok(1) => {}
                Ok(_) => return Ok(taken),
                Err(error) if taken == 0 => return Err(error),
                Err(_) => return Ok(taken),
            }
        }
        Ok(batch.len())
    }
}
