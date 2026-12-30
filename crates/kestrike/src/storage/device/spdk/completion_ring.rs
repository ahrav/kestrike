//! [`Ring`] tracks the driver's position in a queue pair's completion ring.
//!
//! - NEXT-ENTRY: [`Ring::next`] points to the status word of the first entry the queue pair's next completion poll
//!   checks. The driver advances the position by the count of entries each poll returned.
//! - PHASE: bit 0 of a status word is the entry's phase tag. The controller writes 1 on its first pass over the
//!   ring and inverts the tag on each later pass, so an entry whose tag equals [`Ring::phase`] is posted.

use spdk_sys as sys;

const STATUS_AT: usize = std::mem::offset_of!(sys::spdk_nvme_cpl, __bindgen_anon_1);

pub(crate) fn ring_bytes(entries: u32) -> usize {
    entries as usize * size_of::<sys::spdk_nvme_cpl>()
}

#[derive(Debug, Clone, Copy)]
pub(crate) struct Ring {
    next: *const u16,
    end: *const u16,
    bytes: u32,
    phase: u16,
}

impl Ring {
    /// `new` takes a ring of `entries` zeroed entries at `base`.
    pub(crate) fn new(base: *const sys::spdk_nvme_cpl, entries: u32) -> Self {
        let next: *const u16 = base.wrapping_byte_add(STATUS_AT).cast();
        let bytes = ring_bytes(entries);
        Self {
            next,
            end: next.wrapping_byte_add(bytes),
            bytes: bytes as u32,
            phase: 1,
        }
    }

    #[inline(always)]
    pub(crate) fn next(&self) -> *const u16 {
        self.next
    }

    #[inline(always)]
    pub(crate) fn phase(&self) -> u16 {
        self.phase
    }

    #[inline(always)]
    pub(crate) fn advance(&mut self, taken: u32) {
        self.next = self.next.wrapping_byte_add(ring_bytes(taken));
        if self.next >= self.end {
            self.next = self.next.wrapping_byte_sub(self.bytes as usize);
            self.phase ^= 1;
        }
    }
}
