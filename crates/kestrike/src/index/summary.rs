//! The chain summary: one 64-bit word per base bucket that holds, for every
//! occupied pair of the bucket's chain, three bits selected by the pair's tag.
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
//! The three bits are three six-bit fields of one product: the tag with the
//! three bits the control lane holds set, times [`SPREAD`]. The lane's bits
//! never change the product, so the lane filter and the summary filter test
//! different bits of the same tag, and every one of the tag's bits 3..16
//! reaches every field. With three six-bit selectors over 64 bits, a chain of
//! `n` distinct tags admits an absent tag with probability about
//! `(1 - (1 - 1/64)^(3 n))^3`, under 0.07 for a chain of eleven tags.
//!
//! Three selectors set about half the word's bits at a chain of fourteen
//! tags, a full base bucket, the fill at which a word of superimposed
//! selections excludes the most (Mooers, *Zatocoding applied to mechanical
//! organization of knowledge*, American Documentation, 1951). A chain of up
//! to seventeen tags admits an absent tag less often than two selectors
//! would let it; a longer chain admits more often.

/// Bits of a summary word.
pub const SUMMARY_BITS: u32 = 64;

/// The odd multiplier whose product spreads a tag over the summary's
/// selectors: `2^64` divided by the golden ratio, rounded down.
const SPREAD: u64 = 0x9E37_79B9_7F4A_7C15;

/// The bits a pair carrying `tag` sets in its chain's summary: the three
/// six-bit fields at the top of the product of [`SPREAD`] and the tag with
/// its low three bits set, one bit apiece and fewer where fields are equal.
#[inline(always)]
pub(crate) const fn summary_bits(tag: u16) -> u64 {
    let spread = ((tag | 0b111) as u64).wrapping_mul(SPREAD);
    (1 << (spread >> 58))
        | (1 << ((spread >> 52) & 0b11_1111))
        | (1 << ((spread >> 46) & 0b11_1111))
}

/// Whether `summary` lacks one of `bits`, the [`summary_bits`] of a tag: the
/// word then proves that no occupied pair of its chain carries the tag.
#[inline(always)]
pub(crate) const fn lacks(summary: u64, bits: u64) -> bool {
    summary & bits != bits
}

/// [`lacks`] from the tag itself, for a case that holds no route.
#[cfg(test)]
pub(crate) const fn excludes(summary: u64, tag: u16) -> bool {
    lacks(summary, summary_bits(tag))
}

#[cfg(test)]
mod tests {
    use super::*;

    /// A tag's bits are at most three of the sixty-four, drawn from bits
    /// 3..16 of the tag only; a word with all of them set includes the tag
    /// and a word lacking any one excludes it.
    #[test]
    fn a_tag_selects_up_to_three_bits_and_a_word_lacking_one_excludes_it() {
        for tag in [
            0u16, 1, 7, 8, 0xFF, 0x100, 0x200, 0x1FF8, 0x7E07, 0x8007, 0xFFFF,
        ] {
            let bits = summary_bits(tag);
            assert!((1..=3).contains(&bits.count_ones()), "{tag:#x}");
            assert!(!excludes(bits, tag));
            assert!(!excludes(u64::MAX, tag));
            assert!(excludes(0, tag));
            // A word lacking any one of the tag's bits excludes it.
            for lacking in (0..SUMMARY_BITS).filter(|at| bits >> at & 1 != 0) {
                assert!(excludes(bits & !(1 << lacking), tag), "{tag:#x} {lacking}");
                assert!(excludes(!(1 << lacking), tag), "{tag:#x} {lacking}");
            }
            // The lane's three bits never change the bits.
            for other in [tag ^ 0b111, tag ^ 0b101, tag | 0b111] {
                assert_eq!(summary_bits(other), bits, "{tag:#x} {other:#x}");
            }
            // A change inside bits 3..16 changes the bits.
            assert_ne!(summary_bits(tag ^ 0b1000), bits);
            assert_ne!(summary_bits(tag ^ 0x100), bits);
            assert_ne!(summary_bits(tag ^ 0x4000), bits);
            assert_ne!(summary_bits(tag ^ 0x8000), bits);
        }
        // Seven times the multiplier is 0x5384_5412_7B09_6493, whose top
        // eighteen bits read as the fields 20, 56 and 17.
        assert_eq!(summary_bits(0), 1 << 20 | 1 << 56 | 1 << 17);
        // Fifteen times: 0x4540_21DE_755D_453B, the fields 17, 20 and 0.
        assert_eq!(summary_bits(0b1000), 1 << 17 | 1 << 20 | 1);
        // Twenty-three times: 0x36FB_EFAA_6FB1_25E3, the fields 13, 47 and 47.
        assert_eq!(summary_bits(0b1_0000), 1 << 13 | 1 << 47);
        // 0xFFFF times: 0xDB82_0590_FCCA_83EB, the fields 54, 56 and 8.
        assert_eq!(summary_bits(0xFFFF), 1 << 54 | 1 << 56 | 1 << 8);
        // A word summarizing several tags includes each and excludes a tag
        // one of whose bits is absent, also where others of its bits are
        // present: tag 0 shares bits 17 and 20 with tag 8 and lacks 56.
        let word = summary_bits(0x0010) | summary_bits(0x1E00);
        assert!(!excludes(word, 0x0010));
        assert!(!excludes(word, 0x1E00));
        assert!(excludes(word, 0x0020));
        assert!(excludes(summary_bits(0b1000), 0));
        assert!(!excludes(summary_bits(0b1000) | 1 << 56, 0));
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
