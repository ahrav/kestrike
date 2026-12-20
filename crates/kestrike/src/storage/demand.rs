//! The demand filter of fill admission: a table of sixteen-bit tags that
//! holds, in the slot a key's fingerprint selects, the tag of the last fill
//! the filter refused there. A fill whose tag stands in its slot is admitted
//! and leaves the slot as it is; any other fill writes its tag there and is
//! refused. A key's first fill is therefore refused, and a later fill of the
//! key is admitted while its tag still stands in its slot.
//!
//! The filter's caller owns it: a fill path builds one over its table and
//! asks it beside
//! [`Storage::decide_admission`](super::Storage::decide_admission), which
//! admits every eligible candidate.
//!
//! A refused fill costs its requester one more miss, and an admitted fill
//! costs the volume the object's write and a resident's eviction. Refusing a
//! key until it is demanded again is the break-even rule of the rent-or-buy
//! problem (Karlin, Manasse, Rudolph and Sleator, *Competitive Snoopy
//! Caching*, Algorithmica 3, 1988): a key demanded once is refused and
//! writes nothing, and a key whose second demand finds its tag pays one miss
//! more than under admission of every fill.
//!
//! Invariants owned by this module:
//!
//! - The table's length is a power of two of at most `2^32` slots, checked
//!   at construction and fixed for the filter's life. The filter borrows its
//!   caller's table for every tag it holds.
//! - A fingerprint's slot is its bits 16..48 under the table's mask and its
//!   tag is its bits 48..64, with a zero tag replaced by one. The two fields
//!   are disjoint, and every stored tag is nonzero, so a zeroed table is an
//!   empty filter. Two keys of one slot carry one tag, and the second is
//!   admitted on its first fill, with probability about `2^-16`.
//! - [`DemandFilter::admits`] makes one load and at most one store, both
//!   `Relaxed`. Its answer is advice to the fill path, and the reservation
//!   behind an admitted fill applies its own checks. Over a table that
//!   began zeroed, a fill is admitted only on a tag an earlier refusal
//!   stored, also where fills race in one slot; a race can lose one
//!   refusal's tag, and that key is refused once more.
//! - A slot remembers one key. A key's later fill is admitted while no
//!   refusal of another key has selected its slot, so a table of `n` slots
//!   keeps a key for about `n` refusals. A key whose object has left the
//!   volume, by eviction or at its deadline, is admitted on its next fill
//!   while its tag still stands and is refused once more otherwise.

use std::sync::atomic::{AtomicU16, Ordering};

/// The largest table: a slot is selected from 32 bits of the fingerprint.
const MAX_SLOTS: usize = 1 << 32;

/// The demand filter over its caller's table of tags; the module
/// documentation states its rule.
#[derive(Debug, Clone, Copy)]
pub struct DemandFilter<'a> {
    tags: &'a [AtomicU16],
}

impl<'a> DemandFilter<'a> {
    /// A filter over `tags` as the table stands, so a zeroed table is an
    /// empty filter. `None` unless the table's length is a power of two of
    /// at most `2^32` slots.
    pub fn new(tags: &'a [AtomicU16]) -> Option<Self> {
        (tags.len().is_power_of_two() && tags.len() <= MAX_SLOTS).then_some(Self { tags })
    }

    /// Whether the filter admits a fill of the key with this fingerprint:
    /// `true` when the key's tag stands in its slot. Any other fill stores
    /// its tag there and returns `false`, so the key's next fill is admitted
    /// while that tag still stands.
    #[inline]
    pub fn admits(&self, fingerprint: u64) -> bool {
        let slot = &self.tags[(fingerprint >> 16) as usize & (self.tags.len() - 1)];
        let tag = ((fingerprint >> 48) as u16).max(1);
        if slot.load(Ordering::Relaxed) == tag {
            return true;
        }
        slot.store(tag, Ordering::Relaxed);
        false
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn table(slots: usize) -> Vec<AtomicU16> {
        (0..slots).map(|_| AtomicU16::new(0)).collect()
    }

    /// A fingerprint from its tag, bits 48..64, and the bits its slot is
    /// selected from, bits 16..48; the low sixteen bits are `low`.
    const fn fingerprint(tag: u16, slot_bits: u32, low: u16) -> u64 {
        (tag as u64) << 48 | (slot_bits as u64) << 16 | low as u64
    }

    /// A filter that admitted every fill, or one that never stored a
    /// refused tag, fails here: the first fill is refused and each later
    /// one admitted.
    #[test]
    fn a_key_s_first_fill_is_refused_and_its_later_fills_are_admitted() {
        let tags = table(8);
        let filter = DemandFilter::new(&tags).unwrap();
        let key = fingerprint(0xBEEF, 5, 0x1234);
        assert!(!filter.admits(key));
        assert!(filter.admits(key));
        assert!(filter.admits(key));
        // The slot and the tag ignore the fingerprint's low sixteen bits.
        assert!(filter.admits(fingerprint(0xBEEF, 5, 0xFFFF)));
    }

    /// A slot holds the last refused key alone: a filter that kept the
    /// first tag of a slot would admit `first` on its second fill here.
    #[test]
    fn a_refusal_in_a_key_s_slot_makes_the_filter_forget_the_key() {
        let tags = table(8);
        let filter = DemandFilter::new(&tags).unwrap();
        // Slot bits 3 and 11 select slot 3 of eight.
        let (first, second) = (fingerprint(0x00A1, 3, 0), fingerprint(0x00B2, 11, 0));
        assert!(!filter.admits(first));
        assert!(!filter.admits(second));
        assert!(!filter.admits(first));
        assert!(filter.admits(first));
        assert!(!filter.admits(second));
    }

    /// Keys of different slots keep their own memory, whatever the order of
    /// their fills; a filter that selected the slot from the tag's bits
    /// would put the eight keys, which share a tag, in one slot.
    #[test]
    fn keys_of_other_slots_do_not_disturb_a_key() {
        let tags = table(8);
        let filter = DemandFilter::new(&tags).unwrap();
        for slot in 0..8 {
            assert!(!filter.admits(fingerprint(0x0777, slot, 0)), "{slot}");
        }
        for slot in (0..8).rev() {
            assert!(filter.admits(fingerprint(0x0777, slot, 0)), "{slot}");
        }
    }

    /// A zeroed table holds no key: the fingerprint whose tag bits are all
    /// zero is refused first as any other is, where a filter that compared
    /// the raw tag would admit it at once.
    #[test]
    fn a_zeroed_table_admits_no_first_fill() {
        let tags = table(4);
        let filter = DemandFilter::new(&tags).unwrap();
        let zero = fingerprint(0, 2, 0);
        assert!(!filter.admits(zero));
        assert!(filter.admits(zero));
    }

    #[test]
    fn a_table_that_is_no_power_of_two_is_refused() {
        for slots in [0usize, 3, 6, 12] {
            assert!(DemandFilter::new(&table(slots)).is_none(), "{slots}");
        }
        for slots in [1usize, 2, 64] {
            assert!(DemandFilter::new(&table(slots)).is_some(), "{slots}");
        }
        // A table of one slot remembers one key.
        let tags = table(1);
        let filter = DemandFilter::new(&tags).unwrap();
        assert!(!filter.admits(fingerprint(9, 0xFFFF_FFFF, 0)));
        assert!(filter.admits(fingerprint(9, 0, 0)));
    }
}
