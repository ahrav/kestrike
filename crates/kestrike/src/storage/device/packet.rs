//! Where a packet buffer's frame bytes lie inside its arena stride.
//!
//! A packet buffer is one DPDK mempool object: the mempool object header,
//! the mbuf, the private area of its pool, the mbuf headroom, then the data
//! room the device reads or writes. A transmit pool's private area is
//! [`PRIVATE`] bytes and the receive pool's is [`RECEIVE_PRIVATE`] bytes. The
//! header and trailer sizes come from DPDK's own object-size rule for this
//! build, so the layout matches what the native mempool lays out over the
//! same stride.

use spdk_sys as sys;

use super::config::PoolKind;

/// Bytes of a transmit mbuf's private area, which holds the mbuf's
/// device-reference token.
pub const PRIVATE: usize = 16;

/// Bytes of a receive mbuf's private area, which holds nothing. Its length
/// sets the data room's place: with the [`OBJECT_HEADER`], the mbuf and the
/// headroom ahead of it, the data room starts [`RECEIVE_DATA`] bytes into the
/// buffer. A PUT DATA frame starting at [`RECEIVE_DATA`] has 250 bytes of
/// headers before its body, so its body starts one I/O unit into the buffer.
/// The mbuf, the headroom and the object header each occupy a multiple of 8
/// bytes. The 250 bytes of PUT DATA headers are 2 modulo 8, so
/// [`RECEIVE_PRIVATE`] is 6 modulo 8.
pub const RECEIVE_PRIVATE: usize = 3526;

/// Bytes of the mempool object header ahead of each mbuf under
/// [`MEMPOOL_FLAGS`]: DPDK's object header rounded up to one cache line.
pub(crate) const OBJECT_HEADER: usize = size_of::<sys::rte_mempool_objhdr>().next_multiple_of(64);

/// Bytes from a receive buffer's start to its data room where the object
/// header is [`OBJECT_HEADER`] bytes, the offset [`PacketLayout::of`] gives
/// the receive pool on such a build.
pub const RECEIVE_DATA: usize = OBJECT_HEADER
    + size_of::<sys::rte_mbuf>()
    + RECEIVE_PRIVATE
    + sys::RTE_PKTMBUF_HEADROOM as usize;

/// The parts of a packet buffer of one stride.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct PacketLayout {
    /// Bytes from the buffer's start to its mbuf, the mempool object header's size.
    pub mbuf_offset: usize,
    /// Bytes from the buffer's start to its first data-room byte.
    pub data_offset: usize,
    /// Bytes of data room, the most one frame may hold.
    pub data_room: usize,
}

/// Mempool flags the packet pools use; spreading across memory channels is
/// off, so an object fills its stride with no padding.
pub(crate) const MEMPOOL_FLAGS: u32 = sys::RTE_MEMPOOL_F_NO_SPREAD;

/// The mempool object header and trailer sizes for this build; under Miri,
/// which runs no native code, the [`OBJECT_HEADER`] and empty trailer this
/// build's object-size rule gives.
#[cfg(miri)]
pub(crate) fn object_overhead() -> (usize, usize) {
    (OBJECT_HEADER, 0)
}

/// The mempool object header and trailer sizes for this build.
#[cfg(not(miri))]
pub(crate) fn object_overhead() -> (usize, usize) {
    let mut sizes = sys::rte_mempool_objsz::default();
    // SAFETY: a pure size computation that only writes `sizes`.
    unsafe { sys::rte_mempool_calc_obj_size(0, MEMPOOL_FLAGS, &mut sizes) };
    (sizes.header_size as usize, sizes.trailer_size as usize)
}

impl PacketLayout {
    /// The private area of each mbuf in the pool of packet `kind`:
    /// [`RECEIVE_PRIVATE`] bytes for the receive pool and [`PRIVATE`] for a
    /// transmit pool.
    pub const fn private(kind: PoolKind) -> usize {
        match kind {
            PoolKind::PacketReceive => RECEIVE_PRIVATE,
            _ => PRIVATE,
        }
    }

    /// The layout of a packet buffer of `stride` bytes in a pool whose mbufs
    /// have a private area of `private` bytes, or `None` when the stride
    /// cannot hold the object header, the mbuf, its private area, the
    /// headroom and a data room.
    pub fn of(stride: usize, private: usize) -> Option<Self> {
        let (header, trailer) = object_overhead();
        let element = stride.checked_sub(header + trailer)?;
        let before = size_of::<sys::rte_mbuf>()
            .checked_add(private)?
            .checked_add(sys::RTE_PKTMBUF_HEADROOM as usize)?;
        let data_room = element.checked_sub(before)?;
        (data_room > 0).then_some(Self {
            mbuf_offset: header,
            data_offset: header + before,
            data_room,
        })
    }
}
