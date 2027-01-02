//! The one port of a supervised host's agent: a UDP socket through which the agent's heartbeats and probe
//! messages leave for the other hosts of its zone and theirs arrive. The two codecs of `failover::detect`
//! seal each message for one receiver; the port carries bytes and judges none.
//!
//! Invariants owned by this module:
//!
//! - ONE-PORT: a supervision binds one socket, once, ahead of its first child, at the address the peers file
//!   states for its own host ([`Port::bind`]), and never waits on it: the socket does not block, a take
//!   returns what stands in it and a send returns whatever the kernel answered.
//! - BOUNDED-TAKE: one take reads [`TAKES`] datagrams at the most, whatever stands in the socket, each into
//!   one buffer of the longest heartbeat's length and one byte, so a turn's work on arrivals has a bound that
//!   no sender moves. A datagram longer than the longest heartbeat fills that buffer and is dropped unread. A
//!   datagram of a probe message's length, which no heartbeat has, is handed on as a probe message and every
//!   other as a heartbeat: each codec refuses what is not its own, ahead of any state (ADMIT-BEFORE-STATE of
//!   `failover::detect::host`, PROBE-AUTHENTICATED of `failover::detect::probe`). What a take leaves stands
//!   in the kernel's buffer for the next, and what that buffer does not hold is lost.
//! - NO-SEND-OF-ITS-OWN: the port sends the bytes a turn of the agent gave back and nothing else, so no
//!   datagram is answered by the port. The agent answers a probe request only behind its tag's verification
//!   and sends its heartbeats to the hosts of its own placement, so a datagram that does not verify draws no
//!   datagram back.
//! - LOSS-COSTS-THE-MESSAGE: a send the kernel refuses and a receive that fails lose that message and change
//!   nothing else: the detector reads a lost heartbeat as silence and a lost vote as none, which is what it
//!   reads of a network that drops them.

use std::io;
use std::net::{SocketAddr, SocketAddrV4, UdpSocket};

use crate::failover::detect::{beat, probe};

/// The most datagrams one take reads (BOUNDED-TAKE): one for each host a linked agent's detector tracks.
pub(super) const TAKES: usize = crate::host::zone_link::HOSTS;

// No heartbeat has a probe message's length, so the length tells the two apart.
const _: () = assert!(probe::LEN < beat::HEADER_LEN + 32);

/// What one take read (BOUNDED-TAKE): the datagrams of a probe message's length, and every other datagram
/// that is no longer than the longest heartbeat.
#[derive(Debug, Default)]
pub(super) struct Taken {
    pub(super) heartbeats: Vec<Vec<u8>>,
    pub(super) probes: Vec<[u8; probe::LEN]>,
}

impl Taken {
    /// Whether the take read no datagram that it hands on.
    pub(super) fn is_empty(&self) -> bool {
        self.heartbeats.is_empty() && self.probes.is_empty()
    }
}

/// The agent's socket (ONE-PORT).
#[derive(Debug)]
pub(super) struct Port {
    socket: UdpSocket,
    /// One byte longer than the longest heartbeat, so a longer datagram reads as one.
    buffer: Box<[u8; beat::MAX_LEN + 1]>,
}

impl Port {
    /// The port at `address` (ONE-PORT).
    ///
    /// # Errors
    ///
    /// The error of the bind, as for an address that is not this host's or a port another socket holds, and
    /// of the change to a socket that does not block.
    pub(super) fn bind(address: SocketAddrV4) -> io::Result<Self> {
        let socket = UdpSocket::bind(address)?;
        socket.set_nonblocking(true)?;
        Ok(Self {
            socket,
            buffer: Box::new([0; beat::MAX_LEN + 1]),
        })
    }

    /// The address the socket is bound to.
    pub(super) fn address(&self) -> io::Result<SocketAddr> {
        self.socket.local_addr()
    }

    /// Reads up to [`TAKES`] datagrams (BOUNDED-TAKE). A read that fails, a socket with nothing in it among
    /// them, ends the take (LOSS-COSTS-THE-MESSAGE).
    pub(super) fn take(&mut self) -> Taken {
        let socket = &self.socket;
        taken(|buffer| socket.recv(buffer), &mut self.buffer)
    }

    /// Sends `bytes` to `to` as one datagram and drops the kernel's answer (NO-SEND-OF-ITS-OWN,
    /// LOSS-COSTS-THE-MESSAGE).
    pub(super) fn send(&self, to: SocketAddrV4, bytes: &[u8]) {
        let _ = self.socket.send_to(bytes, to);
    }
}

/// What [`TAKES`] calls of `receive` at the most give (BOUNDED-TAKE): each call reads one datagram into
/// `buffer` and returns its length, and the first call that fails ends the take.
pub(super) fn taken(
    mut receive: impl FnMut(&mut [u8]) -> io::Result<usize>,
    buffer: &mut [u8; beat::MAX_LEN + 1],
) -> Taken {
    let mut taken = Taken::default();
    for _ in 0..TAKES {
        let Ok(len) = receive(&mut buffer[..]) else {
            break;
        };
        match len {
            probe::LEN => {
                let mut message = [0; probe::LEN];
                message.copy_from_slice(&buffer[..probe::LEN]);
                taken.probes.push(message);
            }
            len if len <= beat::MAX_LEN => taken.heartbeats.push(buffer[..len].to_vec()),
            _ => {}
        }
    }
    taken
}
