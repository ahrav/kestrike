//! The last bytes of a record, kept in memory beside its slot.

use std::sync::atomic::{AtomicU64, Ordering};

use super::allocation::AllocationId;
use super::layout::IO_UNIT;
use super::prefetch::hint_read;

/// The most bytes of a record's last unit that the storage keeps in memory.
pub(crate) const KEPT_MAX: usize = 128;
/// Each place contains one tag word followed by packed tail bytes.
pub(crate) const PLACE_WORDS: usize = 1 + KEPT_MAX / 8;
pub(crate) const PLACE_BYTES: usize = PLACE_WORDS * 8;

const LEN_SHIFT: u32 = 32;
const VALID: u64 = 1 << 62;
const BUSY: u64 = 1 << 63;
const REFUSED: u64 = VALID | BUSY;
const STATE: u64 = VALID | BUSY;

/// Whether a record in one extent of `units` units can have a kept tail: a hit on a single unit reads it whole.
pub(crate) fn keeps(units: u32) -> bool {
    units >= 2
}

/// `kept_len` returns the final unit's record byte count when the extent [`keeps`] a tail and the count is
/// in `1..=KEPT_MAX`.
pub(crate) fn kept_len(record_len: u64, units: u32) -> Option<u8> {
    let ahead = u64::from(units.checked_sub(1)?) * IO_UNIT as u64;
    let last = record_len.checked_sub(ahead)?;
    (keeps(units) && (1..=KEPT_MAX as u64).contains(&last)).then_some(last as u8)
}

/// The kept-bytes table of a pool. Readers and writers synchronize through each place's atomic tag independently
/// of the pool gate.
#[derive(Clone, Copy)]
pub(crate) struct Kept<'a>(pub(super) &'a [AtomicU64]);

impl Kept<'_> {
    #[inline(always)]
    fn place(&self, slot: usize) -> Option<&[AtomicU64]> {
        let start = slot.checked_mul(PLACE_WORDS)?;
        self.0.get(start..start.checked_add(PLACE_WORDS)?)
    }

    #[inline(always)]
    fn valid(id: AllocationId, len: u8) -> u64 {
        u64::from(id.incarnation()) | u64::from(len) << LEN_SHIFT | VALID
    }

    /// When `slot` has a place, `hint` issues read-prefetch hints at its first, middle, and last word addresses.
    #[inline(always)]
    pub(crate) fn hint(&self, slot: usize) {
        if let Some(place) = self.place(slot) {
            for word in [0, PLACE_WORDS / 2, PLACE_WORDS - 1] {
                hint_read(std::ptr::from_ref(&place[word]).cast());
            }
        }
    }

    /// `len` returns the kept byte count only for a valid tag matching `id`'s incarnation.
    #[inline(always)]
    pub(crate) fn len(&self, id: AllocationId) -> Option<u8> {
        let tag = self.place(id.slot().0)?[0].load(Ordering::Acquire);
        let len = (tag >> LEN_SHIFT) as u8;
        (tag == Self::valid(id, len) && len != 0).then_some(len)
    }

    /// `copy` fills `out` and returns `true` only when a valid tag matches `id` and `len` and
    /// `out.len() == usize::from(len)`.
    #[inline(always)]
    pub(crate) fn copy(&self, id: AllocationId, len: u8, out: &mut [u8]) -> bool {
        let Some(place) = self.place(id.slot().0) else {
            return false;
        };
        if len == 0 || out.len() != usize::from(len) || len as usize > KEPT_MAX {
            return false;
        }
        if place[0].load(Ordering::Acquire) != Self::valid(id, len) {
            return false;
        }
        let mut bytes = [0; KEPT_MAX];
        for (part, word) in bytes.as_chunks_mut::<8>().0.iter_mut().zip(&place[1..]) {
            *part = word.load(Ordering::Relaxed).to_le_bytes();
        }
        out.copy_from_slice(&bytes[..usize::from(len)]);
        true
    }

    pub(crate) fn store(&self, id: AllocationId, bytes: &[u8]) -> bool {
        let Some(place) = self.place(id.slot().0) else {
            return false;
        };
        if bytes.is_empty() || bytes.len() > KEPT_MAX {
            return false;
        }
        let claimed = u64::from(id.incarnation()) | BUSY;
        if place[0].load(Ordering::Relaxed) != 0
            || place[0]
                .compare_exchange(0, claimed, Ordering::Acquire, Ordering::Relaxed)
                .is_err()
        {
            return false;
        }
        let mut padded = [0; KEPT_MAX];
        padded[..bytes.len()].copy_from_slice(bytes);
        for (part, word) in padded.as_chunks::<8>().0.iter().zip(&place[1..]) {
            word.store(u64::from_le_bytes(*part), Ordering::Relaxed);
        }
        place[0].store(Self::valid(id, bytes.len() as u8), Ordering::Release);
        true
    }

    pub(crate) fn refuse(&self, id: AllocationId) {
        let Some(place) = self.place(id.slot().0) else {
            return;
        };
        let tag = place[0].load(Ordering::Acquire);
        if tag & STATE == VALID && tag as u32 == id.incarnation() {
            let refused = u64::from(id.incarnation()) | REFUSED;
            let _ = place[0].compare_exchange(tag, refused, Ordering::Release, Ordering::Relaxed);
        }
    }

    /// The caller holds the pool gate and has established that the slot's count is zero before clearing its
    /// place during extent return.
    #[inline(always)]
    pub(crate) fn clear(&self, slot: usize) {
        if let Some(place) = self.place(slot) {
            place[0].store(0, Ordering::Relaxed);
        }
    }
}

#[derive(Clone, Copy)]
pub(crate) struct KeptTail {
    /// The record offset of the first kept byte.
    start: u64,
    len: u8,
    /// `taken` tracks the length of the contiguous prefix that `take` has recorded from `start`.
    taken: u8,
    bytes: [u8; KEPT_MAX],
}

impl KeptTail {
    pub(crate) fn of(record_len: u64, units: u32) -> Self {
        let len = kept_len(record_len, units).unwrap_or(0);
        Self {
            start: record_len - u64::from(len),
            len,
            taken: 0,
            bytes: [0; KEPT_MAX],
        }
    }

    #[inline(always)]
    pub(crate) fn take(&mut self, at: u64, bytes: &[u8]) {
        let end = at + bytes.len() as u64;
        if self.len == 0 || end <= self.start {
            return;
        }
        let from = self.start.max(at);
        let part = &bytes[(from - at) as usize..];
        let to = (from - self.start) as usize;
        let Some(room) = usize::from(self.len).checked_sub(to) else {
            return;
        };
        let count = part.len().min(room);
        self.bytes[to..to + count].copy_from_slice(&part[..count]);
        if to <= usize::from(self.taken) {
            self.taken = self.taken.max((to + count) as u8);
        }
    }

    /// `bytes` returns the tail only after `take` has recorded all `len` bytes.
    pub(crate) fn bytes(&self) -> Option<&[u8]> {
        (self.len != 0 && self.taken == self.len).then(|| &self.bytes[..usize::from(self.len)])
    }
}
