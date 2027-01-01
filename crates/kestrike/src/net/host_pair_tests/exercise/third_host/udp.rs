//! The client's end of the owner's wire over one nonblocking UDP socket of the kernel, for a client on a
//! host that has no network card bound for it.
//!
//! Invariants:
//!
//! - WHOLE-OR-REFUSED: a send copies the header and each payload piece into one buffer and hands it to the
//!   kernel as one UDP datagram to the asked owner's base port. The socket forbids fragmentation, so a
//!   datagram longer than the path's MTU leaves in no IP fragment: the kernel refuses it, the send fails
//!   with the kernel's error, and the datagram's length is kept under its owner ([`Carried::unsent`]).
//! - OWNER-BY-ADDRESS-AND-RANGE: a received datagram is an owner's where its source address is that owner's
//!   and its source port is one of the `flows` ports from the owner's base port, the ports an owner sends
//!   from. One owner is asked at a time. Its datagrams are handed on as peer 0, the one peer a client has.
//!   A datagram of another listed owner is dropped and counted under that owner, and a datagram of any
//!   other source is dropped and counted as a stranger's. Neither is an error.
//! - CUT-IS-MARKED: a datagram longer than the buffer it is handed on in keeps its first bytes and is
//!   marked truncated.
//! - BOUNDED-DRAW: a receive call draws at most as many datagrams as the batch it is given, the dropped
//!   ones among them.

use std::net::{SocketAddr, SocketAddrV4, UdpSocket};
use std::os::fd::AsRawFd;

use crate::net::{
    DatagramError, Datagrams, Outgoing, PacketLease, PacketPool, PacketUse, PeerId, Received,
};

/// What the socket counted for one owner.
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq)]
pub(super) struct Carried {
    /// The bytes of the longest datagram the kernel took toward the owner.
    pub(super) longest_out: usize,
    /// The bytes of the longest datagram of the owner that was handed on whole.
    pub(super) longest_home: usize,
    /// The owner's datagrams that were longer than their buffer and were handed on cut.
    pub(super) cut: u64,
    /// The owner's datagrams that came while another owner was asked, and were dropped.
    pub(super) aside: u64,
    /// The length of the first datagram toward the owner that the kernel refused as too long to leave
    /// unfragmented.
    pub(super) unsent: Option<usize>,
}

/// A nonblocking UDP socket toward the owners of a list, one of which is asked at a time.
pub(super) struct KernelUdp {
    socket: UdpSocket,
    /// Each owner's address and base port, with its counts.
    owners: Vec<(SocketAddrV4, Carried)>,
    asked: usize,
    flows: u16,
    /// Longer than any UDP datagram, so a receive takes each datagram whole and knows its length.
    taken: Vec<u8>,
    leaving: Vec<u8>,
    drawn: u64,
    strangers: u64,
}

impl KernelUdp {
    /// A socket bound to `listen` that asks the first of `owners`, each of which sends from `flows` ports
    /// from its base port.
    ///
    /// # Errors
    ///
    /// The refusal's line: a list that is empty, that names two owners whose address and ports overlap,
    /// which no source would tell apart, or whose ports pass 65,535; and the kernel's error for the bind,
    /// the mode or the option.
    pub(super) fn bound(
        listen: SocketAddrV4,
        owners: &[SocketAddrV4],
        flows: u16,
    ) -> Result<Self, String> {
        let end = |owner: &SocketAddrV4| u32::from(owner.port()) + u32::from(flows);
        if owners.is_empty() || flows == 0 {
            return Err("udp: no owner to ask".to_owned());
        }
        for (at, owner) in owners.iter().enumerate() {
            if end(owner) > 1 << 16 {
                return Err(format!("udp: the ports of {owner} pass 65535"));
            }
            let overlaps = |other: &&SocketAddrV4| {
                other.ip() == owner.ip()
                    && u32::from(other.port()) < end(owner)
                    && u32::from(owner.port()) < end(other)
            };
            if let Some(other) = owners[..at].iter().find(overlaps) {
                return Err(format!("udp: the ports of {other} and {owner} overlap"));
            }
        }
        let socket =
            UdpSocket::bind(listen).map_err(|error| format!("udp bind {listen}: {error}"))?;
        (socket.set_nonblocking(true)).map_err(|error| format!("udp mode: {error}"))?;
        unfragmented(&socket).map_err(|error| format!("udp don't-fragment: {error}"))?;
        Ok(Self {
            socket,
            owners: owners
                .iter()
                .map(|&owner| (owner, Carried::default()))
                .collect(),
            asked: 0,
            flows,
            taken: vec![0; 1 << 16],
            leaving: Vec::new(),
            drawn: 0,
            strangers: 0,
        })
    }

    /// Asks owner `owner` of the list from here on: sends go to it, and its datagrams alone are handed on.
    /// A caller turns the socket between two clients, never under one.
    pub(super) fn ask(&mut self, owner: usize) {
        assert!(owner < self.owners.len(), "an owner of the list");
        self.asked = owner;
    }

    /// The address and base port of owner `owner` of the list.
    pub(super) fn owner(&self, owner: usize) -> SocketAddrV4 {
        self.owners[owner].0
    }

    /// What the socket counted for owner `owner` of the list.
    pub(super) fn carried(&self, owner: usize) -> Carried {
        self.owners[owner].1
    }

    /// The datagrams dropped as from no owner of the list: another address, or a port outside an owner's.
    pub(super) fn strangers(&self) -> u64 {
        self.strangers
    }

    /// The address the socket is bound to, with the port the kernel chose where `listen` named port 0.
    pub(super) fn local(&self) -> std::io::Result<SocketAddr> {
        self.socket.local_addr()
    }

    /// The owner of the list that sends from `from`.
    fn owner_of(&self, from: SocketAddr) -> Option<usize> {
        let SocketAddr::V4(from) = from else {
            return None;
        };
        self.owners.iter().position(|(owner, _)| {
            owner.ip() == from.ip() && from.port().wrapping_sub(owner.port()) < self.flows
        })
    }

    fn failed(error: &std::io::Error) -> DatagramError {
        DatagramError::Failed {
            code: error.raw_os_error(),
        }
    }
}

/// Forbids fragmentation on `socket`: the kernel sets don't-fragment on each datagram, fragments none
/// itself, and refuses a send longer than the path's MTU with `EMSGSIZE`.
fn unfragmented(socket: &UdpSocket) -> std::io::Result<()> {
    let mode: libc::c_int = libc::IP_PMTUDISC_DO;
    // SAFETY: the descriptor is the live socket's, and the option's value is one `c_int` that outlives
    // the call, whose length is given as its size.
    let set = unsafe {
        libc::setsockopt(
            socket.as_raw_fd(),
            libc::IPPROTO_IP,
            libc::IP_MTU_DISCOVER,
            (&raw const mode).cast(),
            size_of::<libc::c_int>() as libc::socklen_t,
        )
    };
    match set {
        0 => Ok(()),
        _ => Err(std::io::Error::last_os_error()),
    }
}

impl<'a> Datagrams<'a> for KernelUdp {
    fn receive<'p>(
        &mut self,
        pool: &'p PacketPool<'a>,
        into: &mut [Option<PacketLease<'p>>],
        meta: &mut [Received],
    ) -> Result<usize, DatagramError> {
        let room = into.len().min(meta.len());
        let (mut count, mut spare) = (0, None);
        for _ in 0..room {
            // A lease stands ahead of each draw, so no datagram is drawn that no buffer can take; the lease
            // of a dropped datagram serves the next draw.
            let mut lease = match spare.take() {
                Some(lease) => lease,
                None => match pool.acquire(PacketUse::Control) {
                    Ok(lease) => lease,
                    Err(_) => break,
                },
            };
            let (len, from) = match self.socket.recv_from(&mut self.taken) {
                Ok(drawn) => drawn,
                Err(error) if error.kind() == std::io::ErrorKind::WouldBlock => break,
                Err(error) if count == 0 => return Err(Self::failed(&error)),
                Err(_) => break,
            };
            self.drawn += 1;
            let Some(owner) = self.owner_of(from) else {
                self.strangers += 1;
                spare = Some(lease);
                continue;
            };
            let carried = &mut self.owners[owner].1;
            if owner != self.asked {
                carried.aside += 1;
                spare = Some(lease);
                continue;
            }
            let kept = len.min(lease.capacity());
            lease.buffer_mut()[..kept].copy_from_slice(&self.taken[..kept]);
            lease.set_len(kept);
            let truncated = len > kept;
            match truncated {
                true => carried.cut += 1,
                false => carried.longest_home = carried.longest_home.max(len),
            }
            let peer = Some(PeerId(0));
            (into[count], meta[count]) = (Some(lease), Received { peer, truncated });
            count += 1;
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
        let (to, _) = self.owners[self.asked];
        for (taken, datagram) in batch.iter().enumerate() {
            let unsent = |error: DatagramError| match taken {
                0 => Err(error),
                taken => Ok(taken),
            };
            if datagram.peer != PeerId(0) {
                return unsent(DatagramError::Failed { code: None });
            }
            self.leaving.clear();
            self.leaving.extend_from_slice(datagram.header);
            for piece in &datagram.payload {
                self.leaving.extend_from_slice(piece.bytes());
            }
            let carried = &mut self.owners[self.asked].1;
            match self.socket.send_to(&self.leaving, to) {
                Ok(_) => carried.longest_out = carried.longest_out.max(self.leaving.len()),
                Err(error) if error.kind() == std::io::ErrorKind::WouldBlock => return Ok(taken),
                Err(error) => {
                    if error.raw_os_error() == Some(libc::EMSGSIZE) {
                        carried.unsent.get_or_insert(self.leaving.len());
                    }
                    return unsent(Self::failed(&error));
                }
            }
        }
        Ok(batch.len())
    }
}

/// The loopback address the cases bind, and a second address of the loopback network, which is another
/// host to a rule by address.
pub(super) const LOOPBACK: std::net::Ipv4Addr = std::net::Ipv4Addr::LOCALHOST;
pub(super) const ELSEWHERE: std::net::Ipv4Addr = std::net::Ipv4Addr::new(127, 0, 0, 2);

/// The address and port `socket` is bound to.
pub(super) fn at(socket: &UdpSocket) -> SocketAddrV4 {
    match socket.local_addr().expect("a bound socket's address") {
        SocketAddr::V4(at) => at,
        SocketAddr::V6(at) => panic!("{at} is no IPv4 address"),
    }
}

/// `count` sockets on consecutive ports of `address`, from a port the kernel chose, each with a read
/// timeout so that a case that waits for a datagram fails and does not hang.
pub(super) fn consecutive(address: std::net::Ipv4Addr, count: u16) -> Vec<UdpSocket> {
    for _ in 0..64 {
        let Ok(first) = UdpSocket::bind((address, 0)) else {
            continue;
        };
        let base = at(&first).port();
        if u32::from(base) + u32::from(count) > 1 << 16 {
            continue;
        }
        let rest: Option<Vec<UdpSocket>> = (1..count)
            .map(|behind| UdpSocket::bind((address, base + behind)).ok())
            .collect();
        let Some(rest) = rest else {
            continue;
        };
        let run: Vec<UdpSocket> = std::iter::once(first).chain(rest).collect();
        for socket in &run {
            let patience = Some(std::time::Duration::from_secs(5));
            socket.set_read_timeout(patience).expect("a read timeout");
        }
        return run;
    }
    panic!("no run of {count} free ports on {address}");
}

/// A socket on the loopback address, at a port the kernel chose, toward `owners`, with its address.
fn toward(owners: &[SocketAddrV4], flows: u16) -> (KernelUdp, SocketAddr) {
    let udp = KernelUdp::bound(SocketAddrV4::new(LOOPBACK, 0), owners, flows).expect("a socket");
    let local = udp.local().expect("the socket's address");
    (udp, local)
}

/// What one receive call of `udp` hands on: each datagram's kept bytes and what the call said of it.
fn received(udp: &mut KernelUdp, pool: &PacketPool<'static>) -> Vec<(Vec<u8>, Received)> {
    let mut into: [Option<PacketLease<'_>>; 16] = std::array::from_fn(|_| None);
    let mut meta = [Received::default(); 16];
    let count = (udp.receive(pool, &mut into, &mut meta)).expect("a receive with no error");
    (into[..count].iter().zip(meta))
        .map(|(lease, meta)| (lease.as_ref().expect("a lease").bytes().to_vec(), meta))
        .collect()
}

/// One datagram to the asked owner: `header` and then `body`.
fn datagram<'b>(header: &'b [u8], body: &'b [u8]) -> Outgoing<'b, 'static> {
    Outgoing {
        peer: PeerId(0),
        header,
        payload: [
            crate::net::Payload::Inline(body),
            crate::net::Payload::EMPTY,
        ],
    }
}

const WHOLE: Received = Received {
    peer: Some(PeerId(0)),
    truncated: false,
};

/// An owner sends from eight ports, and the socket hands on a datagram from each of them as the owner's,
/// whole and in order. A datagram from the port behind the eighth, and one from the owner's base port at
/// another address, is dropped with no error and counted as a stranger's, and each draw is counted. The
/// control is a socket that is told of one port, as one that compared the source's port with the base
/// port alone would be: it hands on the base port's datagram and drops the seven others.
#[test]
fn a_datagram_from_each_of_an_owner_s_eight_ports_is_the_owner_s_and_no_other_source_s_is() {
    let flows = crate::net::FLOWS as u16;
    let pool = crate::net::packet::test_pool(32, 8).unwrap();
    let ports = consecutive(LOOPBACK, flows + 1);
    let owner = at(&ports[0]);
    let (mut udp, client) = toward(&[owner], flows);
    for (n, port) in ports[..usize::from(flows)].iter().enumerate() {
        port.send_to(&[n as u8; 40], client).unwrap();
    }
    let handed = received(&mut udp, &pool);
    let sent: Vec<_> = (0..flows).map(|n| (vec![n as u8; 40], WHOLE)).collect();
    assert_eq!(handed, sent);
    assert_eq!((udp.strangers(), udp.carried(0).longest_home), (0, 40));
    let other = UdpSocket::bind((ELSEWHERE, 0)).unwrap();
    ports[usize::from(flows)]
        .send_to(b"a ninth port", client)
        .unwrap();
    other.send_to(b"another address", client).unwrap();
    assert_eq!(received(&mut udp, &pool), []);
    assert_eq!((udp.strangers(), udp.rx_drawn()), (2, 10));
    let (mut exact, client) = toward(&[owner], 1);
    for port in &ports[..usize::from(flows)] {
        port.send_to(b"one of eight", client).unwrap();
    }
    assert_eq!(
        received(&mut exact, &pool),
        [(b"one of eight".to_vec(), WHOLE)]
    );
    assert_eq!(exact.strangers(), 7);
}

/// Two owners are told apart by their addresses. The socket sends to the owner it asks and hands on that
/// owner's datagrams alone: one of the other owner is dropped and counted under that owner, with no
/// error, and is no stranger's. Turned to the second owner, the socket sends there and the counts
/// change sides. A datagram for a peer other than the client's one is not taken. A list whose two
/// owners share an address and ports is refused, since no source would tell the two apart.
#[test]
fn two_owners_are_told_apart_and_the_asked_one_alone_is_sent_to_and_heard() {
    let flows = crate::net::FLOWS as u16;
    let pool = crate::net::packet::test_pool(32, 8).unwrap();
    let (first, second) = (consecutive(LOOPBACK, flows), consecutive(ELSEWHERE, flows));
    let owners = [at(&first[0]), at(&second[0])];
    let (mut udp, client) = toward(&owners, flows);
    let mut heard = [0u8; 64];
    for (asked, other) in [(0, 1), (1, 0)] {
        let (base, far) = ([&first[0], &second[0]][asked], [&first, &second][other]);
        udp.ask(asked);
        assert_eq!(udp.send(&[datagram(b"to the asked", b" owner")]), Ok(1));
        let (len, from) = base
            .recv_from(&mut heard)
            .expect("the asked owner hears the send");
        assert_eq!((&heard[..len], from), (&b"to the asked owner"[..], client));
        far[3].send_to(b"from the other owner", client).unwrap();
        [&first, &second][asked][5]
            .send_to(b"from the asked owner", client)
            .unwrap();
        let handed = received(&mut udp, &pool);
        assert_eq!(handed, [(b"from the asked owner".to_vec(), WHOLE)]);
        assert_eq!(udp.carried(other).aside, 1, "asked {asked}");
    }
    assert_eq!((udp.carried(0).aside, udp.carried(1).aside), (1, 1));
    assert_eq!(udp.strangers(), 0);
    let stray = Outgoing {
        peer: PeerId(1),
        ..datagram(b"to a second", b" peer")
    };
    assert_eq!(
        udp.send(&[stray]),
        Err(DatagramError::Failed { code: None })
    );
    let shared = [
        owners[0],
        SocketAddrV4::new(LOOPBACK, owners[0].port() + flows - 1),
    ];
    let listen = SocketAddrV4::new(LOOPBACK, 0);
    let refused = KernelUdp::bound(listen, &shared, flows).map(|_| ());
    let line = format!("udp: the ports of {} and {} overlap", shared[0], shared[1]);
    assert_eq!(refused, Err(line));
}

/// A datagram longer than the buffer it is handed on in keeps the buffer's length of its first bytes and
/// is marked truncated, and is counted as cut under its owner. One of exactly the buffer's length is
/// whole: a socket that took the length the buffer holds for the datagram's own would mark neither.
#[test]
fn a_datagram_longer_than_its_buffer_is_handed_on_cut_and_marked() {
    let pool = crate::net::packet::test_pool_with(8, 4, 4096).unwrap();
    let room = pool.acquire(PacketUse::Control).unwrap().capacity();
    let ports = consecutive(LOOPBACK, 1);
    let (mut udp, client) = toward(&[at(&ports[0])], 1);
    let long: Vec<u8> = (0..room + 1).map(|n| n as u8).collect();
    ports[0].send_to(&long, client).unwrap();
    ports[0].send_to(&long[..room], client).unwrap();
    let cut = Received {
        truncated: true,
        ..WHOLE
    };
    let handed = received(&mut udp, &pool);
    assert_eq!(
        handed,
        [(long[..room].to_vec(), cut), (long[..room].to_vec(), WHOLE)]
    );
    let carried = udp.carried(0);
    assert_eq!((carried.cut, carried.longest_home), (1, room));
}

/// The path-MTU mode of `socket`, as the kernel holds it.
fn discovery(socket: &UdpSocket) -> libc::c_int {
    let mut mode: libc::c_int = -1;
    let mut len = size_of::<libc::c_int>() as libc::socklen_t;
    // SAFETY: the descriptor is the live socket's, and the value and its length are one `c_int` and one
    // `socklen_t` that outlive the call.
    let read = unsafe {
        libc::getsockopt(
            socket.as_raw_fd(),
            libc::IPPROTO_IP,
            libc::IP_MTU_DISCOVER,
            (&raw mut mode).cast(),
            &raw mut len,
        )
    };
    assert_eq!(read, 0, "the option reads");
    mode
}

/// A frame of the wire's greatest length, a PUT DATA frame's header, its header tag and a whole fragment,
/// leaves as one datagram of 8,400 bytes, the header first and the pieces in order, and is the longest the
/// socket counts toward its owner. The socket forbids fragmentation: its path-MTU mode is the one under
/// which the kernel fragments nothing and refuses a datagram longer than the path's MTU, where a socket
/// as the kernel makes it is in another mode. No path on the loopback address is shorter than a frame,
/// so the refusal is shown on a datagram longer than any IPv4 datagram, which the kernel refuses with
/// the same error: the send fails with it, nothing reaches the owner, and the first such datagram's
/// length stands under the owner. Behind a datagram that was taken, such a datagram ends the prefix.
#[test]
fn a_whole_frame_leaves_as_one_datagram_and_one_the_path_does_not_carry_is_refused_with_its_length()
{
    use crate::net::{HEADER_LEN, HEADER_TAG_LEN, MAX_DATAGRAM};
    let ports = consecutive(LOOPBACK, 1);
    let (mut udp, client) = toward(&[at(&ports[0])], 1);
    assert_eq!(discovery(&udp.socket), libc::IP_PMTUDISC_DO);
    assert_ne!(
        discovery(&ports[0]),
        libc::IP_PMTUDISC_DO,
        "a socket's own mode"
    );
    let (header, tag) = ([7u8; HEADER_LEN], [8u8; HEADER_TAG_LEN]);
    let fragment = vec![9u8; crate::net::FRAGMENT_LEN as usize];
    let frame = Outgoing {
        peer: PeerId(0),
        header: &header,
        payload: [
            crate::net::Payload::Inline(&tag),
            crate::net::Payload::Inline(&fragment),
        ],
    };
    assert_eq!(udp.send(&[frame]), Ok(1));
    let mut heard = vec![0u8; 1 << 16];
    let (len, from) = ports[0]
        .recv_from(&mut heard)
        .expect("the owner hears the frame");
    assert_eq!((len, from), (MAX_DATAGRAM, client));
    assert_eq!(len, 8_400);
    assert_eq!(
        heard[..len],
        [&header[..], &tag[..], &fragment[..]].concat()[..]
    );
    let whole = Carried {
        longest_out: MAX_DATAGRAM,
        ..Carried::default()
    };
    assert_eq!(udp.carried(0), whole);
    let long = vec![1u8; 66_000 - HEADER_LEN];
    let too_long = DatagramError::Failed {
        code: Some(libc::EMSGSIZE),
    };
    assert_eq!(udp.send(&[datagram(&header, &long)]), Err(too_long));
    let refused = Carried {
        unsent: Some(66_000),
        ..whole
    };
    assert_eq!(udp.carried(0), refused);
    assert_eq!(
        udp.send(&[datagram(&header, b"taken"), datagram(&header, &long)]),
        Ok(1)
    );
    assert_eq!(udp.carried(0), refused, "the first refused length stands");
    let (len, _) = ports[0]
        .recv_from(&mut heard)
        .expect("the owner hears the taken datagram");
    assert_eq!(len, HEADER_LEN + 5);
    ports[0].set_nonblocking(true).unwrap();
    let none = ports[0].recv_from(&mut heard).map_err(|error| error.kind());
    assert_eq!(none, Err(std::io::ErrorKind::WouldBlock));
}
