//! The chain summary: one 64-bit word per base bucket that holds, for every
//! occupied pair of the bucket's chain, four bits selected by the pair's tag.
//! A reader whose tag selects a bit the word lacks has proved, under the
//! sequence it reads the word under, that no pair of the chain carries the
//! tag, and copies nothing without loading a bucket; a tag whose bits are
//! all present scans the chain as before and the pairs decide. The word
//! never excludes a present tag: an insert stores the exact union over the
//! chain's occupied pairs, inside the same bracket as the pair, and a
//! removal leaves the word unchanged, a superset of the remaining tags until
//! the next insert into the chain stores the exact union again.
//!
//! The summaries of a shard form one dense array beside its buckets, eight
//! bytes per base bucket, so the words of a shard's most recently touched
//! chains stay in a reader's private cache while its buckets do not: a
//! lookup of an absent key then costs the summary line and no bucket line.
//!
//! The four bits come from the tag's bits 3..16, above the three the control
//! lane holds, so the lane filter and the summary filter test different bits
//! of the same tag. The word is four groups of sixteen bits and a tag sets
//! one bit in each. The three nibbles of the tag's bits 3..15 select the bits
//! of the first three groups, and the check nibble selects the fourth's: the
//! XOR of the three, with the tag's bit 15 added to its high bit. The three
//! nibbles and their XOR are a codeword of the single-parity code over
//! sixteen symbols, so two tags that agree in bit 15 and differ below it share
//! at most two of their four bits, two that differ in bit 15 share at most
//! three, and every tag sets exactly four. The words are a superimposed code in the
//! construction of (Kautz and Singleton, *Nonrandom binary superimposed
//! codes*, 1964).
//!
//! With one bit in each of four sixteen-bit groups, a chain of `n` distinct
//! tags admits an absent tag with probability about `(1 - (1 - 1/16)^n)^4`,
//! under 0.07 for a chain of eleven tags and under 0.02 for a chain of seven,
//! the mean chain of a base load of one half. The rate of a word of 64 bits
//! is lowest where a chain sets about half of them, which four bits a tag do
//! at eleven tags. A chain of more than fourteen tags would admit less often
//! with fewer bits a tag, 0.22 at eighteen tags against 0.19 with two, so a
//! base load that fills chains that far calls for a lower weight.

/// Bits of a summary word.
pub const SUMMARY_BITS: u32 = 64;

/// Bits of one group of a summary word: a tag sets one bit in each of the
/// word's four groups.
const GROUP_BITS: u32 = 16;

/// The bits a pair carrying `tag` sets in its chain's summary, one in each
/// sixteen-bit group: the nibbles of `tag`'s bits 3..7, 7..11 and 11..15
/// select the first three, and their XOR, with `tag`'s bit 15 added to its
/// high bit, selects the fourth.
#[inline(always)]
pub(crate) const fn summary_bits(tag: u16) -> u64 {
    let first = (tag >> 3) & 0xF;
    let second = (tag >> 7) & 0xF;
    let third = (tag >> 11) & 0xF;
    let check = first ^ second ^ third ^ ((tag >> 15) << 3);
    (1 << first)
        | (1 << (GROUP_BITS + second as u32))
        | (1 << (2 * GROUP_BITS + third as u32))
        | (1 << (3 * GROUP_BITS + check as u32))
}

/// Whether `summary` proves that no occupied pair of its chain carries
/// `tag`: a tag's bit is absent.
#[inline(always)]
pub(crate) const fn excludes(summary: u64, tag: u16) -> bool {
    let bits = summary_bits(tag);
    summary & bits != bits
}

#[cfg(test)]
mod tests {
    use super::*;

    /// The bits of `word` that lie in group `group`.
    fn group(word: u64, group: u32) -> u64 {
        (word >> (group * GROUP_BITS)) & 0xFFFF
    }

    /// A tag's bits are four of the sixty-four, one in each sixteen-bit
    /// group, drawn from bits 3..16 of the tag only; a word with all four set
    /// includes the tag and a word lacking one excludes it.
    #[test]
    fn a_tag_sets_one_bit_in_each_group_from_its_bits_3_to_16_and_a_word_lacking_one_excludes_it() {
        for tag in [
            0u16, 1, 7, 8, 0xFF, 0x100, 0x200, 0x1FF8, 0x7E07, 0x8007, 0xFFFF,
        ] {
            let bits = summary_bits(tag);
            for at in 0..4 {
                assert_eq!(group(bits, at).count_ones(), 1, "{tag:#x} group {at}");
            }
            assert!(!excludes(bits, tag));
            assert!(!excludes(u64::MAX, tag));
            assert!(excludes(0, tag));
            for at in 0..4 {
                let lacking = bits & !(0xFFFF << (at * GROUP_BITS));
                assert!(excludes(lacking, tag), "{tag:#x} without group {at}");
            }
            // The lane's three bits never change the bits.
            assert_eq!(summary_bits(tag ^ 0b111), bits, "{tag:#x}");
            // A change of any bit of 3..16 changes the bits.
            for bit in 3..16 {
                assert_ne!(summary_bits(tag ^ (1 << bit)), bits, "{tag:#x} bit {bit}");
            }
        }
        assert_eq!(summary_bits(0), 0x0001_0001_0001_0001);
        // Each nibble moves its own group's bit and the check group's.
        assert_eq!(summary_bits(1 << 3), 1 << 49 | 1 << 32 | 1 << 16 | 1 << 1);
        assert_eq!(summary_bits(1 << 7), 1 << 49 | 1 << 32 | 1 << 17 | 1);
        assert_eq!(summary_bits(1 << 11), 1 << 49 | 1 << 33 | 1 << 16 | 1);
        // Equal nibbles cancel in the check group, and bit 15 moves that
        // group's bit alone.
        assert_eq!(
            summary_bits(1 << 3 | 1 << 7),
            1 << 48 | 1 << 32 | 1 << 17 | 1 << 1
        );
        assert_eq!(summary_bits(1 << 15), 1 << 56 | 1 << 32 | 1 << 16 | 1);
        assert_eq!(summary_bits(0x7FF8), 1 << 63 | 1 << 47 | 1 << 31 | 1 << 15);
        // A word summarizing several tags includes each and excludes a tag
        // one of whose bits is absent.
        let word = summary_bits(0x0010) | summary_bits(0x1E00);
        assert!(!excludes(word, 0x0010));
        assert!(!excludes(word, 0x1E00));
        assert!(excludes(word, 0x0020));
    }

    /// Two tags that agree in bit 15 and differ below it share at most two of
    /// their four bits, two that differ in bit 15 share at most three, and no
    /// two tags that differ in bits 3..16 select the same four: every
    /// difference over those thirteen bits, from several tags. Whether two
    /// tags share a group's bit depends on their difference alone.
    #[test]
    fn two_tags_share_at_most_two_bits_under_one_top_bit_and_at_most_three_across_it() {
        for from in [0u16, 0x0008, 0x5A50, 0x7FF8, 0x8000, 0xA5A8, 0xFFF8] {
            let bits = summary_bits(from);
            for difference in 1u16..1 << 13 {
                let other = from ^ (difference << 3);
                let shared = (bits & summary_bits(other)).count_ones();
                let most = if difference >> 12 == 0 { 2 } else { 3 };
                assert!(
                    shared <= most,
                    "{from:#x} and {other:#x} share {shared} bits"
                );
            }
        }
    }

    /// A chain's union admits every member tag whatever the other members
    /// are.
    #[test]
    fn a_union_admits_every_member_tag() {
        let mut state = 0x9E37_79B9_7F4A_7C15u64;
        let mut next = || {
            state ^= state << 13;
            state ^= state >> 7;
            state ^= state << 17;
            state as u16
        };
        let mut admitted_absent = 0u32;
        let mut absent = 0u32;
        for _ in 0..2_000 {
            let members: Vec<u16> = (0..11).map(|_| next()).collect();
            let word = members
                .iter()
                .fold(0, |word, &tag| word | summary_bits(tag));
            for &tag in &members {
                assert!(!excludes(word, tag), "{word:#x} {tag:#x}");
            }
            let other = next();
            if !members
                .iter()
                .any(|&tag| summary_bits(tag) == summary_bits(other))
            {
                absent += 1;
                admitted_absent += u32::from(!excludes(word, other));
            }
        }
        let rate = f64::from(admitted_absent) / f64::from(absent);
        assert!((0.03..0.20).contains(&rate), "{rate}");
    }
}
