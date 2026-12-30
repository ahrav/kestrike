//! The Ethernet, IPv4 and UDP headers of every datagram on the device path:
//! encoding for transmit and validation before a received frame reaches frame
//! parsing.
//!
//! Invariants owned by this module:
//!
//! - A received frame reaches frame parsing only when it is one complete
//!   IPv4/UDP packet in one buffer: the device's masked packet-type fields
//!   name IPv4 without options and UDP with no tunnel, its masked IP and L4
//!   checksum fields are exactly GOOD, the Ethernet type is IPv4, the
//!   destination MAC and address are this host's and the destination port is
//!   its base port, the IPv4 version and
//!   header length are 4 and 5, the packet is not a fragment, the IPv4 and UDP
//!   lengths match the frame's length exactly, and the source address and
//!   port belong to a configured peer. Validation then exposes exactly the
//!   UDP payload.
//! - Every configured source port of a peer maps to that one peer; any other
//!   address or port carries no peer. [`Wire::new`] refuses peers whose
//!   address and port ranges overlap, an empty or overflowing port range, and
//!   more peers than a [`PeerId`] names.
//! - [`Wire::new`] charges its source table and header templates,
//!   [`Wire::charge`] bytes, to the engine budget before it allocates them
//!   and commits the charge only when it returns the addressing; each
//!   addressing is built once, by its own charged construction.
//! - A source's peer is one probe of an open-addressing table keyed by
//!   address. Peers on one address lie on that address's probe run, and their
//!   ranges are disjoint, so the first entry on the run whose range holds the
//!   port is the one peer that owns it.
//! - An encoded header leaves the IPv4 and UDP checksums to the device's
//!   offload, sets don't-fragment, and states the exact lengths. Each peer's
//!   headers from the local first port to the peer's first port are encoded
//!   once at construction; [`Wire::headers`] copies that template and writes
//!   the two length fields.
//! - The checks over a received frame split into those over its descriptor
//!   fields and length and those over its bytes; their composition keeps the
//!   documented refusal order.

use std::alloc::Layout;
use std::ops::Range;

use spdk_sys as sys;

use crate::net::FRAME_OVERHEAD;
use crate::net::MAX_PEERS;
use crate::net::PeerId;
use crate::net::linear_probe::{find, probe, spread, table_len};
use crate::storage::{EngineBudget, EngineBudgetExceeded};

/// Bytes of the Ethernet, IPv4 and UDP headers, which the transmit offload fields name.
pub(crate) const ETH_LEN: u64 = 14;
pub(crate) const IPV4_LEN: u64 = 20;
pub(crate) const UDP_LEN: u64 = 8;

const ETHERTYPE_IPV4: [u8; 2] = [0x08, 0x00];
const UDP: u8 = 17;

/// One end's link and network identity.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct Station {
    pub mac: [u8; 6],
    pub ip: [u8; 4],
    /// The first UDP port of the end's `ports` consecutive ports.
    pub port: u16,
    pub ports: u16,
}

/// A peer's slot in the source table; a zero range word marks a vacant slot.
#[derive(Debug, Clone, Copy, Default)]
struct Source {
    ip: u32,
    /// The first port, at most 65535; a probe compares it as loaded.
    port: u32,
    /// The number of ports in the high half, at least one in an occupied slot, and the [`PeerId`] this slot resolves to in the low half.
    range: u32,
}

impl Source {
    fn ports(self) -> u32 {
        self.range >> 16
    }

    fn peer(self) -> u16 {
        self.range as u16
    }

    fn vacant(self) -> bool {
        self.range == 0
    }

    /// Whether `port` is one of the slot's ports: a port below the first wraps past the length of every range.
    fn owns(self, port: u16) -> bool {
        u32::from(port).wrapping_sub(self.port) < self.ports()
    }

    fn overlaps(self, other: Self) -> bool {
        let end = |s: Self| s.port + s.ports();
        self.ip == other.ip && self.port < end(other) && other.port < end(self)
    }
}

/// The `N` bytes of `headers` from byte `at`, which a caller decodes as one word.
#[inline(always)]
fn field<const N: usize>(headers: &[u8; FRAME_OVERHEAD], at: usize) -> [u8; N] {
    let mut bytes = [0; N];
    bytes.copy_from_slice(&headers[at..at + N]);
    bytes
}

/// This host and its peers, with the MAC of the next hop toward each peer.
#[derive(Debug)]
pub struct Wire<'c> {
    local: Station,
    mac: u64,
    to: u64,
    /// Indexed by [`PeerId`]; each peer's MAC is its next hop's.
    peers: &'c [Station],
    /// Every peer, placed by the [`spread`] of its address.
    sources: Box<[Source]>,
    /// Indexed by [`PeerId`]: the headers of a zero-payload datagram to the peer from the local first port to the peer's first port; a send copies one and writes the two length fields for its payload.
    templates: Box<[[u8; FRAME_OVERHEAD]]>,
}

/// Why an addressing configuration was refused.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum WireError {
    /// A station's port range is empty or runs past port 65535.
    Ports,
    /// Two peers share an address with overlapping port ranges, so a frame could name either.
    Overlap,
    /// More peers than a [`PeerId`] names.
    Peers,
    /// The engine budget cannot hold the source table and header templates.
    /// The wire stage of the bring-up also returns this where the peers'
    /// station table does not fit, charged behind the wire's own state.
    Budget(EngineBudgetExceeded),
}

/// Whether `ports` consecutive UDP ports that start at `port` are port numbers: at least one port, and the last of them within `u16`. [`Wire::new`] refuses a station outside it as [`WireError::Ports`], and a caller that refuses a configuration ahead of the wire's stage asks this same question and copies no bound.
pub(crate) fn ports_in_range(port: u16, ports: u16) -> bool {
    ports > 0 && port.checked_add(ports - 1).is_some()
}

/// The bytes the boxed station table of `peers` peers holds: what the wire's stage of the bring-up charges for the table, behind the wire's own state. A count whose bytes pass `usize` reads `usize::MAX`, as the request driver's size function does for its own records, so no caller takes a wrapped product for a table that fits.
pub(crate) fn stations_charge(peers: usize) -> usize {
    peers.saturating_mul(size_of::<Station>())
}

/// Whether two of `peers`, each an address and the first of its `ports` consecutive UDP ports, share an address with overlapping port ranges, so that a frame could name either. [`Wire::new`] refuses such a pair as [`WireError::Overlap`], and this is the comparison of two slots of its source table, so a caller that refuses a configuration ahead of the wire's stage asks this same question and copies no comparison. The peers share one count of ports, so where two of them overlap, two that stand next to each other in the order of their addresses and first ports overlap as well: the check sorts a copy of the list and compares neighbours.
pub(crate) fn overlapping(peers: &[(std::net::Ipv4Addr, u16)], ports: u16) -> bool {
    let source = |&(ip, port): &(std::net::Ipv4Addr, u16)| Source {
        ip: u32::from(ip),
        port: u32::from(port),
        range: u32::from(ports) << 16,
    };
    let mut sources: Vec<Source> = peers.iter().map(source).collect();
    sources.sort_unstable_by_key(|source| (source.ip, source.port));
    sources.windows(2).any(|pair| pair[0].overlaps(pair[1]))
}

impl<'c> Wire<'c> {
    /// The addressing of `local` and its `peers`, indexed by [`PeerId`],
    /// charging its source table and header templates to `budget`.
    ///
    /// # Errors
    ///
    /// In this order, each with `budget` unchanged:
    ///
    /// - [`WireError::Ports`] if `local` or a peer has an empty port range or one that runs past port 65535.
    /// - [`WireError::Peers`] if `peers` holds more than [`MAX_PEERS`] stations.
    /// - [`WireError::Budget`] if `budget` cannot hold the charge, before anything is allocated.
    /// - [`WireError::Overlap`] if two peers share an address and their port ranges overlap; the table built to find it is freed.
    pub fn new(
        local: Station,
        peers: &'c [Station],
        budget: &mut EngineBudget,
    ) -> Result<Self, WireError> {
        let ranges = |station: &Station| ports_in_range(station.port, station.ports);
        if !ranges(&local) || !peers.iter().all(ranges) {
            return Err(WireError::Ports);
        }
        let Some(charge) = Self::charge(peers.len()) else {
            return Err(WireError::Peers);
        };
        let mut staged = *budget;
        staged.charge(charge).map_err(WireError::Budget)?;
        let mut sources = vec![Source::default(); table_len(peers.len())].into_boxed_slice();
        for (peer, station) in (0..=u16::MAX).zip(peers) {
            let source = Source {
                ip: u32::from_be_bytes(station.ip),
                port: u32::from(station.port),
                range: u32::from(station.ports) << 16 | u32::from(peer),
            };
            match probe(&sources, spread(source.ip), Source::vacant, |seen| {
                seen.overlaps(source)
            }) {
                Ok(_) => return Err(WireError::Overlap),
                Err(slot) => sources[slot] = source,
            }
        }
        let templates = peers
            .iter()
            .map(|peer| {
                let mut template = [0; FRAME_OVERHEAD];
                encode(&local, &mut template, peer, local.port, peer.port, 0);
                template
            })
            .collect();
        *budget = staged;
        let [m0, m1, m2, m3, m4, m5] = local.mac;
        let port = u64::from(local.port.swap_bytes()) << 48;
        Ok(Self {
            local,
            mac: u64::from_le_bytes([m0, m1, m2, m3, m4, m5, 0, 0]),
            to: u64::from(u32::from_le_bytes(local.ip)) | port,
            peers,
            sources,
            templates,
        })
    }

    /// The heap bytes the source table and header templates of `peers` peers keep, or `None` above
    /// [`MAX_PEERS`].
    pub(crate) fn charge(peers: usize) -> Option<usize> {
        if peers > MAX_PEERS {
            return None;
        }
        let sources = Layout::array::<Source>(table_len(peers)).ok()?;
        let templates = Layout::array::<[u8; FRAME_OVERHEAD]>(peers).ok()?;
        sources.size().checked_add(templates.size())
    }

    pub fn local(&self) -> &Station {
        &self.local
    }

    /// The number of peers, each named by a [`PeerId`] below it.
    pub fn peers(&self) -> usize {
        self.peers.len()
    }

    pub fn peer(&self, id: PeerId) -> Option<&Station> {
        self.peers.get(usize::from(id.0))
    }

    /// `headers` writes headers for `payload_len` UDP payload bytes from the local first port to `peer`'s first port. If `peer` is unknown or `payload_len` exceeds 65,507, `headers` returns `None` and preserves `out`.
    #[inline]
    pub fn headers(
        &self,
        out: &mut [u8; FRAME_OVERHEAD],
        peer: PeerId,
        payload_len: u16,
    ) -> Option<()> {
        let ip_len = (20 + 8u16).checked_add(payload_len)?;
        *out = *self.templates.get(usize::from(peer.0))?;
        out[16..18].copy_from_slice(&ip_len.to_be_bytes());
        out[38..40].copy_from_slice(&(8 + payload_len).to_be_bytes());
        Some(())
    }
}

/// What a received frame's device descriptor reported.
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq)]
pub struct RxMeta {
    pub ol_flags: u64,
    pub packet_type: u32,
    pub nb_segs: u16,
    pub pkt_len: u32,
    pub data_len: u16,
}

/// Why a received frame was dropped before frame parsing; `Source` stays the last reason, which [`Refused::COUNT`] counts from.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
pub enum Refused {
    /// The buffer is not one this receive pool posted to the device.
    Foreign,
    /// The frame's data does not start at the mbuf headroom.
    Headroom,
    /// The frame spans more than one buffer.
    Segments,
    /// The packet type is not IPv4 without options carrying UDP with no tunnel.
    PacketType,
    /// The IP checksum field is not exactly GOOD.
    IpChecksum,
    /// The L4 checksum field is not exactly GOOD.
    L4Checksum,
    /// Shorter than the headers, or a length field disagrees with the frame.
    Length,
    /// Not IPv4, or IPv4 with options, or not UDP.
    Header,
    /// A fragment: more fragments follow, or the offset is nonzero.
    Fragment,
    /// The destination MAC or address is not this host's, or the port is not its base port.
    Destination,
    /// The source address and port are no configured peer's.
    Source,
}

impl Refused {
    /// The number of reasons, for a counter per reason.
    pub const COUNT: usize = Self::Source as usize + 1;
}

impl Wire<'_> {
    /// The peer a received frame came from and the range of its UDP payload, when every check passes.
    ///
    /// # Errors
    ///
    /// The first failing check. Checks run in [`Refused`]'s order from `Segments` on, except that the IPv4 and UDP length fields are checked after `Header`; the short-frame `Length` check runs before `Header`.
    pub fn accept(&self, meta: &RxMeta, frame: &[u8]) -> Result<(PeerId, Range<usize>), Refused> {
        Self::accept_descriptor(meta, frame.len())?;
        self.accept_frame(frame)
    }

    /// The checks over a received frame's descriptor fields alone, for a frame of `frame_len` bytes, which run before the frame's bytes are leased.
    ///
    /// # Errors
    ///
    /// `Segments`, `PacketType`, `IpChecksum`, `L4Checksum`, then `Length` for a frame shorter than its headers, in that order.
    #[inline(always)]
    pub fn accept_descriptor(meta: &RxMeta, frame_len: usize) -> Result<(), Refused> {
        let whole = frame_len == usize::from(meta.data_len) && frame_len >= FRAME_OVERHEAD;
        if whole && Self::descriptor_differs(meta) == 0 {
            Ok(())
        } else {
            Err(Self::refused_descriptor(meta, frame_len))
        }
    }

    #[inline(always)]
    pub(super) fn descriptor_differs(meta: &RxMeta) -> u64 {
        const TYPE: u32 =
            sys::RTE_PTYPE_L3_MASK | sys::RTE_PTYPE_L4_MASK | sys::RTE_PTYPE_TUNNEL_MASK;
        const PLAIN: u32 = sys::RTE_PTYPE_L3_IPV4 | sys::RTE_PTYPE_L4_UDP;
        const SUMS: u64 =
            (sys::RTE_MBUF_F_RX_IP_CKSUM_MASK | sys::RTE_MBUF_F_RX_L4_CKSUM_MASK) as u64;
        const GOOD: u64 =
            (sys::RTE_MBUF_F_RX_IP_CKSUM_GOOD | sys::RTE_MBUF_F_RX_L4_CKSUM_GOOD) as u64;
        let kind = (meta.packet_type & TYPE) ^ PLAIN;
        let len = meta.pkt_len ^ u32::from(meta.data_len);
        u64::from(kind | len | u32::from(meta.nb_segs ^ 1)) | ((meta.ol_flags & SUMS) ^ GOOD)
    }

    #[cold]
    #[inline(never)]
    pub(super) fn refused_descriptor(meta: &RxMeta, frame_len: usize) -> Refused {
        if meta.nb_segs != 1
            || meta.pkt_len != u32::from(meta.data_len)
            || frame_len != usize::from(meta.data_len)
        {
            return Refused::Segments;
        }
        let l3 = meta.packet_type & sys::RTE_PTYPE_L3_MASK;
        let l4 = meta.packet_type & sys::RTE_PTYPE_L4_MASK;
        if l3 != sys::RTE_PTYPE_L3_IPV4
            || l4 != sys::RTE_PTYPE_L4_UDP
            || meta.packet_type & sys::RTE_PTYPE_TUNNEL_MASK != 0
        {
            return Refused::PacketType;
        }
        if meta.ol_flags & u64::from(sys::RTE_MBUF_F_RX_IP_CKSUM_MASK)
            != u64::from(sys::RTE_MBUF_F_RX_IP_CKSUM_GOOD)
        {
            return Refused::IpChecksum;
        }
        if meta.ol_flags & u64::from(sys::RTE_MBUF_F_RX_L4_CKSUM_MASK)
            != u64::from(sys::RTE_MBUF_F_RX_L4_CKSUM_GOOD)
        {
            return Refused::L4Checksum;
        }
        Refused::Length
    }

    /// The checks over a received frame's bytes, after [`accept_descriptor`](Self::accept_descriptor) passed for its length: the peer the frame came from and the range of its UDP payload.
    ///
    /// # Errors
    ///
    /// `Length` for a frame shorter than its headers, then `Header`, `Length` for a length field that disagrees with the frame, `Fragment`, `Destination` and `Source`, in that order.
    #[inline(always)]
    pub fn accept_frame(&self, frame: &[u8]) -> Result<(PeerId, Range<usize>), Refused> {
        self.gate().accept(frame)
    }

    #[inline(always)]
    pub(super) fn gate(&self) -> Gate<'_> {
        Gate {
            mac: self.mac,
            to: self.to,
            sources: &self.sources,
        }
    }

    /// Writes the headers of a datagram of `payload_len` UDP payload bytes to `peer` from source port `src_port` and to the peer's port `dst_port`; tests build inbound frames with it.
    #[cfg(test)]
    pub(crate) fn encode(
        &self,
        out: &mut [u8; FRAME_OVERHEAD],
        peer: &Station,
        src_port: u16,
        dst_port: u16,
        payload_len: u16,
    ) {
        encode(&self.local, out, peer, src_port, dst_port, payload_len);
    }
}

/// Writes the headers of a datagram of `payload_len` UDP payload bytes from `local`'s `src_port` to `peer`'s `dst_port`.
fn encode(
    local: &Station,
    out: &mut [u8; FRAME_OVERHEAD],
    peer: &Station,
    src_port: u16,
    dst_port: u16,
    payload_len: u16,
) {
    let ip_len = (20 + 8 + payload_len).to_be_bytes();
    let udp_len = (8 + payload_len).to_be_bytes();
    out[0..6].copy_from_slice(&peer.mac);
    out[6..12].copy_from_slice(&local.mac);
    out[12..14].copy_from_slice(&ETHERTYPE_IPV4);
    out[14..20].copy_from_slice(&[0x45, 0, ip_len[0], ip_len[1], 0, 0]);
    // Don't fragment, TTL 64, UDP, checksum left to the device.
    out[20..26].copy_from_slice(&[0x40, 0, 64, UDP, 0, 0]);
    out[26..30].copy_from_slice(&local.ip);
    out[30..34].copy_from_slice(&peer.ip);
    out[34..36].copy_from_slice(&src_port.to_be_bytes());
    out[36..38].copy_from_slice(&dst_port.to_be_bytes());
    out[38..40].copy_from_slice(&udp_len);
    out[40..42].copy_from_slice(&[0, 0]);
}

#[derive(Clone, Copy)]
pub(super) struct Gate<'w> {
    mac: u64,
    to: u64,
    sources: &'w [Source],
}

impl Gate<'_> {
    #[inline(always)]
    pub(super) fn accept(self, frame: &[u8]) -> Result<(PeerId, Range<usize>), Refused> {
        let Some(headers) = frame.first_chunk::<FRAME_OVERHEAD>() else {
            return Err(Refused::Length);
        };
        const KIND: u64 = {
            let [e0, e1] = ETHERTYPE_IPV4;
            u64::from_le_bytes([e0, e1, 0x45, 0, 0, 0, 0, 0])
        };
        let word = |at: usize| u64::from_le_bytes(field(headers, at));
        let be = |value: usize| u64::from((value as u16).swap_bytes());
        let ends = u64::from(u16::from_le_bytes(field(headers, 38)));
        let differs = ((word(0) ^ self.mac) & 0xffff_ffff_ffff)
            | ((word(12) ^ KIND ^ (be(frame.len() - 14) << 32)) & 0xffff_00ff_ffff)
            | ((word(20) ^ (u64::from(UDP) << 24)) & 0xff00_ff3f)
            | ((word(30) ^ self.to) & 0xffff_0000_ffff_ffff)
            | (ends ^ be(frame.len() - 34))
            | (frame.len() as u64 >> 16);
        if differs != 0 {
            return Err(refused_frame(headers, frame.len()));
        }
        let src_ip = u32::from_be_bytes(field(headers, 26));
        let src_port = u16::from_be_bytes(field(headers, 34));
        let slot = find(self.sources, spread(src_ip), Source::vacant, |seen| {
            seen.ip == src_ip && seen.owns(src_port)
        })
        .ok_or(Refused::Source)?;
        Ok((PeerId(slot.peer()), FRAME_OVERHEAD..frame.len()))
    }
}

#[cold]
#[inline(never)]
fn refused_frame(headers: &[u8; FRAME_OVERHEAD], frame_len: usize) -> Refused {
    let be = |at: usize| u16::from_be_bytes(field(headers, at));
    if headers[12..14] != ETHERTYPE_IPV4 || headers[14] != 0x45 || headers[23] != UDP {
        return Refused::Header;
    }
    if be(16) as usize != frame_len - 14 || be(38) as usize != frame_len - 34 {
        return Refused::Length;
    }
    // More fragments, or a nonzero fragment offset; don't-fragment is allowed.
    if be(20) & 0x3fff != 0 {
        return Refused::Fragment;
    }
    Refused::Destination
}
