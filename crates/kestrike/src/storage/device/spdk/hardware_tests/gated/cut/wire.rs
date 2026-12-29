//! The owner's endpoint uses both UDP and its in-memory link.
//!
//! Invariants:
//!
//! - WHOLE-DATAGRAM: a send copies the header and each payload piece into one buffer and sends it as one UDP
//!   datagram, so the caller can reuse the source buffers when `send` returns.
//! - PEER-BY-ADDRESS: `Udp::receive` names its one peer by that peer's source address.
//! - LINK-FIRST: `Carrier` keeps peer 0 on the in-memory link and numbers the UDP peers from 1.
//! - SPLIT-BY-PEER: a `Carrier` with a socket routes datagrams in batch order through each peer's transport,
//!   and one with no socket hands the link each batch whole.

use std::net::{SocketAddr, UdpSocket};

use crate::net::link::LinkEnd;
use crate::net::{
    DatagramError, Datagrams, Outgoing, PacketLease, PacketPool, PacketUse, PeerId, Received,
};

/// A nonblocking UDP socket with one peer, the address `peer.0` as `peer.1`.
pub(crate) struct Udp {
    socket: UdpSocket,
    peer: (SocketAddr, PeerId),
    /// Longer than any UDP datagram, so a receive takes each datagram whole.
    taken: Vec<u8>,
    drawn: u64,
}

impl Udp {
    pub(crate) fn bound(listen: SocketAddr, to: SocketAddr, id: PeerId) -> Result<Self, String> {
        let socket =
            UdpSocket::bind(listen).map_err(|error| format!("udp bind {listen}: {error}"))?;
        Self::over(socket, to, id)
    }

    pub(crate) fn over(socket: UdpSocket, to: SocketAddr, id: PeerId) -> Result<Self, String> {
        (socket.set_nonblocking(true)).map_err(|error| format!("udp mode: {error}"))?;
        Ok(Self {
            socket,
            peer: (to, id),
            taken: vec![0; 1 << 16],
            drawn: 0,
        })
    }

    fn failed(error: &std::io::Error) -> DatagramError {
        DatagramError::Failed {
            code: error.raw_os_error(),
        }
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
            match self.socket.recv_from(&mut self.taken) {
                Ok((len, from)) => {
                    self.drawn += 1;
                    let kept = len.min(lease.capacity());
                    lease.buffer_mut()[..kept].copy_from_slice(&self.taken[..kept]);
                    lease.set_len(kept);
                    let truncated = len > kept;
                    let peer = (from == self.peer.0).then_some(self.peer.1);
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
            if datagram.peer != self.peer.1 {
                return match taken {
                    0 => Err(DatagramError::Failed { code: None }),
                    taken => Ok(taken),
                };
            }
            let mut bytes = Vec::with_capacity(datagram.len());
            bytes.extend_from_slice(datagram.header);
            (datagram.payload.iter()).for_each(|piece| bytes.extend_from_slice(piece.bytes()));
            match self.socket.send_to(&bytes, self.peer.0) {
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
        // The receive contract counts every lease handed back, so a socket error behind a link's datagram
        // returns the link's count.
        match udp.receive(pool, &mut into[linked..], &mut meta[linked..]) {
            Ok(more) => Ok(linked + more),
            Err(error) if linked == 0 => Err(error),
            Err(_) => Ok(linked),
        }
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
        let Some(udp) = self.udp.as_mut() else {
            return self.link.send(batch);
        };
        for (taken, datagram) in batch.iter().enumerate() {
            let one = std::slice::from_ref(datagram);
            let sent = match datagram.peer.0 {
                0 => self.link.send(one),
                _ => udp.send(one),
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
