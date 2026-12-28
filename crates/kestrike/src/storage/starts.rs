//! The start index: every slot that holds one direct extent, listed under the bin of the extent's first unit, so a
//! holder of the pool gate finds the holders of a span of units from the span alone.
//!
//! A bin is [`BIN_UNITS`] consecutive units, the units of one word of the free-unit bitmap. Each bin has a head
//! in one `u32` table, and each slot has a `[next, prev]` pair in a second, so a bin's slots form one doubly
//! linked list and a link or an unlink costs a bounded number of writes whatever the list holds. `next` is a slot
//! or [`NONE`] behind the list's last slot. `prev` is a slot, or [`HEAD`] with the bin's index in the low 31 bits
//! on the list's first slot, so a listed slot names its bin without its record. Both halves of the pair of a
//! slot on no list are [`UNLISTED`]. A slot's index lies below `2^31 - 1`, so `next` tells a listed slot from an
//! unlisted one and the top bit of `prev` tells a bin from a slot; an extent begins below `2^37` units, so a
//! bin's index fits the 31 bits. Both tables are gate-owned: only a holder of the pool gate reads or writes them.
//!
//! Invariants owned by this module, which hold at every release of the pool gate:
//!
//! - MEMBERS: a slot whose state is `Filling`, `Resident` or `Retired` and whose record's locator is a direct
//!   extent is on the list of bin `start_unit / BIN_UNITS`. The claim links the slot in the hold that stores the
//!   locator, a restore's fold links each slot its lanes installed, and the extent's return unlinks the slot in
//!   the hold that frees it, so a `Free` or `Quarantined` slot is on no list.
//! - BOUNDED-LISTS: the direct extents of the slots on one list are pairwise disjoint and each begins at its own
//!   unit of the bin, so a list holds at most [`BIN_UNITS`] slots. [`Starts::in_bin`] panics past that count,
//!   which only a corrupt table produces.
//!
//! A direct extent spans at most `DIRECT_UNITS` units, so every direct extent with a unit in `start..end` begins
//! at or above `start - (DIRECT_UNITS - 1)` and below `end`, in the bins [`bins_over`] names. The method is the
//! binning scheme by which a genome browser finds the features that overlap a region (Kent et al., *The Human
//! Genome Browser at UCSC*, Genome Research, 2002), at one level, since the extents are disjoint and bounded in
//! length.

use super::held::DIRECT_UNITS;

/// Units of one bin.
pub(crate) const BIN_UNITS: u64 = 64;

/// `next` of a list's last slot, and the head of a bin that lists no slot.
pub(crate) const NONE: u32 = u32::MAX;

/// Both halves of the pair of a slot on no list.
pub(crate) const UNLISTED: u32 = u32::MAX - 1;

/// The bit that marks `prev` of a list's first slot, whose low bits hold the bin.
const HEAD: u32 = 1 << 31;

/// The bins of a volume of `payload_units` units.
pub(crate) fn bins(payload_units: u64) -> usize {
    payload_units.div_ceil(BIN_UNITS) as usize
}

/// The bins that hold the first unit of every direct extent with a unit in `start..end`, for `start < end`.
pub(crate) fn bins_over(start: u64, end: u64) -> std::ops::RangeInclusive<usize> {
    let lowest = start.saturating_sub(u64::from(DIRECT_UNITS) - 1);
    (lowest / BIN_UNITS) as usize..=((end - 1) / BIN_UNITS) as usize
}

/// The start index over its two tables, for one hold of the pool gate.
pub(crate) struct Starts<'a> {
    heads: &'a mut [u32],
    links: &'a mut [[u32; 2]],
}

impl<'a> Starts<'a> {
    pub(crate) fn attach(heads: &'a mut [u32], links: &'a mut [[u32; 2]]) -> Self {
        Self { heads, links }
    }

    /// Puts `slot`, whose direct extent begins at `start`, at the head of its bin's list.
    ///
    /// # Panics
    ///
    /// If `slot` is already on a list, which only corruption produces; the caller holds the gate, so the panic
    /// poisons it.
    #[inline(always)]
    pub(crate) fn link(&mut self, slot: usize, start: u64) {
        assert_eq!(
            self.links[slot],
            [UNLISTED, UNLISTED],
            "a slot linked twice in the start index"
        );
        let bin = (start / BIN_UNITS) as usize;
        let head = self.heads[bin];
        self.links[slot] = [head, HEAD | bin as u32];
        if head != NONE {
            self.links[head as usize][1] = slot as u32;
        }
        self.heads[bin] = slot as u32;
    }

    /// Takes `slot` off the list it is on, and does nothing for a slot on none.
    ///
    /// # Panics
    ///
    /// If `slot` names a bin as its list's first slot and that bin's head is another slot, which only corruption
    /// produces; the caller holds the gate, so the panic poisons it.
    #[inline(always)]
    pub(crate) fn unlink(&mut self, slot: usize) {
        let [next, prev] = std::mem::replace(&mut self.links[slot], [UNLISTED, UNLISTED]);
        if next == UNLISTED {
            return;
        }
        if prev & HEAD != 0 {
            let head = &mut self.heads[(prev & !HEAD) as usize];
            assert_eq!(
                *head, slot as u32,
                "a first slot of the start index that its bin does not head"
            );
            *head = next;
        } else {
            self.links[prev as usize][0] = next;
        }
        if next != NONE {
            self.links[next as usize][1] = prev;
        }
    }

    /// The slots on `bin`'s list, newest link first.
    ///
    /// # Panics
    ///
    /// The iterator panics past [`BIN_UNITS`] slots (BOUNDED-LISTS).
    pub(crate) fn in_bin(&self, bin: usize) -> impl Iterator<Item = usize> + '_ {
        let mut next = self.heads[bin];
        let mut left = BIN_UNITS;
        std::iter::from_fn(move || {
            if next == NONE {
                return None;
            }
            assert!(
                left > 0,
                "a bin of the start index lists more slots than it has units"
            );
            left -= 1;
            let slot = next as usize;
            next = self.links[slot][0];
            Some(slot)
        })
    }

    /// Whether `slot` is on the list of the bin that holds `start`.
    #[cfg(test)]
    pub(crate) fn lists(&self, slot: usize, start: u64) -> bool {
        self.in_bin((start / BIN_UNITS) as usize)
            .any(|listed| listed == slot)
    }
}

#[cfg(test)]
mod tests {
    use super::{BIN_UNITS, NONE, Starts, UNLISTED, bins, bins_over};

    fn tables(slots: usize, units: u64) -> (Vec<u32>, Vec<[u32; 2]>) {
        (vec![NONE; bins(units)], vec![[UNLISTED, UNLISTED]; slots])
    }

    fn listed(starts: &Starts<'_>, bin: usize) -> Vec<usize> {
        starts.in_bin(bin).collect()
    }

    /// A direct extent spans at most 64 units, so an extent over unit 64 begins at unit 1 or above.
    #[test]
    fn the_bins_over_a_span_reach_63_units_below_its_start() {
        assert_eq!(BIN_UNITS, 64);
        assert_eq!(bins(1), 1);
        assert_eq!(bins(64), 1);
        assert_eq!(bins(65), 2);
        assert_eq!(bins_over(0, 1), 0..=0);
        assert_eq!(bins_over(0, 64), 0..=0);
        assert_eq!(bins_over(0, 65), 0..=1);
        assert_eq!(bins_over(64, 70), 0..=1);
        assert_eq!(bins_over(126, 127), 0..=1);
        assert_eq!(bins_over(127, 128), 1..=1);
        assert_eq!(bins_over(200, 328), 2..=5);
    }

    #[test]
    fn a_bin_lists_its_linked_slots_newest_first_and_an_unlink_keeps_the_others() {
        let (mut heads, mut links) = tables(8, 192);
        let mut starts = Starts::attach(&mut heads, &mut links);
        for (slot, start) in [(5, 64), (2, 127), (7, 100), (0, 63), (3, 128)] {
            starts.link(slot, start);
        }
        assert_eq!(listed(&starts, 0), [0]);
        assert_eq!(listed(&starts, 1), [7, 2, 5]);
        assert_eq!(listed(&starts, 2), [3]);
        assert!(starts.lists(2, 127) && !starts.lists(2, 63));
        // The middle of a list, then its head, then its last slot.
        starts.unlink(2);
        assert_eq!(listed(&starts, 1), [7, 5]);
        starts.unlink(7);
        assert_eq!(listed(&starts, 1), [5]);
        starts.unlink(5);
        assert_eq!(listed(&starts, 1), [0usize; 0]);
        // A slot on no list stays on none, and the other lists stand.
        starts.unlink(5);
        starts.unlink(6);
        assert_eq!(listed(&starts, 0), [0]);
        assert_eq!(listed(&starts, 2), [3]);
        // An unlinked slot links again, under another bin.
        starts.link(5, 0);
        assert_eq!(listed(&starts, 0), [5, 0]);
        starts.unlink(0);
        assert_eq!(listed(&starts, 0), [5]);
    }

    #[test]
    #[should_panic(expected = "a slot linked twice in the start index")]
    fn a_second_link_of_a_listed_slot_panics() {
        let (mut heads, mut links) = tables(2, 64);
        let mut starts = Starts::attach(&mut heads, &mut links);
        starts.link(0, 3);
        starts.link(1, 4);
        starts.link(0, 5);
    }

    #[test]
    #[should_panic(expected = "a first slot of the start index that its bin does not head")]
    fn an_unlink_of_a_first_slot_that_its_bin_does_not_head_panics() {
        let (mut heads, mut links) = tables(2, 128);
        let mut starts = Starts::attach(&mut heads, &mut links);
        starts.link(0, 3);
        starts.heads[0] = 1;
        starts.unlink(0);
    }

    #[test]
    #[should_panic(expected = "a bin of the start index lists more slots than it has units")]
    fn a_list_that_runs_back_into_itself_panics_past_the_bin_s_units() {
        let (mut heads, mut links) = tables(2, 64);
        heads[0] = 0;
        links[0] = [1, NONE];
        links[1] = [0, 0];
        let starts = Starts::attach(&mut heads, &mut links);
        let _ = starts.in_bin(0).count();
    }
}
