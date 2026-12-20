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
//! A tag's bits are a pattern and a rotation: the tag's bits 3..10 select
//! one of [`PATTERNS`] fixed words of [`WEIGHT`] set bits and its bits
//! 10..16 rotate that word. Both fields lie above the three bits the control
//! lane holds, so the lane filter and the summary filter test different bits
//! of the same tag. No pattern is a rotation of another or of itself, so the
//! 8,192 values of a tag's bits 3..16 select 8,192 different words, and one
//! table load and one rotate select a word of any weight.
//!
//! The weight is four because a word of superimposed codes excludes most
//! when about half its bits are set (Roberts, *Partial-Match Retrieval via
//! the Method of Superimposed Codes*, Proceedings of the IEEE, 1979): with
//! `n` tags of weight `w` in the chain that is at `w = 64 ln 2 / n`, four
//! for a chain of eleven tags, and the chains of a base load below one
//! average fewer than fourteen. For a chain of `n` tags whose words are
//! independent draws among the words of four bits, an absent tag's four
//! bits are all present with probability
//! `sum over j in 0..=4 of (-1)^j C(4, j) (C(64 - j, 4) / C(64, 4))^n`:
//! 0.015 for a chain of seven tags, 0.062 for a chain of eleven and 0.120
//! for a chain of fourteen. A tag that shares its bits 3..16 with a tag of
//! the chain is admitted with it, which adds about `7 n / 65536`.

/// Bits of a summary word.
pub const SUMMARY_BITS: u32 = 64;

/// Bits a tag sets in a summary word.
const WEIGHT: u32 = 4;

/// Patterns a tag's bits 3..10 select among.
const PATTERN_COUNT: usize = 128;

/// The patterns: words of [`WEIGHT`] set bits with bit 0 set and the run of
/// clear bits above the highest set bit longer than each run between two
/// set bits. A word has one longest run and it stands in one place, so no
/// pattern is a rotation of itself by less than the whole word, and two
/// patterns that differ are rotations of no common word.
const PATTERNS: [u64; PATTERN_COUNT] = patterns();

/// Draws the patterns from one SplitMix64 sequence (Steele, Lea and Flood,
/// *Fast Splittable Pseudorandom Number Generators*, OOPSLA 2014): a draw's
/// top eighteen bits are the three distances between a pattern's set bits,
/// and a draw whose fourth distance, from the highest set bit around to bit
/// 0, is not the longest, or that repeats a pattern, is passed over.
const fn patterns() -> [u64; PATTERN_COUNT] {
    let mut table = [0u64; PATTERN_COUNT];
    let mut state = 0x6B65_7374_7269_6B65u64;
    let mut drawn = 0;
    while drawn < PATTERN_COUNT {
        state = state.wrapping_add(0x9E37_79B9_7F4A_7C15);
        let mut z = state;
        z = (z ^ (z >> 30)).wrapping_mul(0xBF58_476D_1CE4_E5B9);
        z = (z ^ (z >> 27)).wrapping_mul(0x94D0_49BB_1331_11EB);
        z ^= z >> 31;
        // The set bits stand at 0, `a`, `a + b` and `a + b + c`; `d` is the
        // distance from the highest around to bit 0.
        let (a, b, c) = (z >> 58, (z >> 52) & 63, (z >> 46) & 63);
        if a == 0 || b == 0 || c == 0 || a + b + c >= SUMMARY_BITS as u64 {
            continue;
        }
        let d = SUMMARY_BITS as u64 - a - b - c;
        if d <= a || d <= b || d <= c {
            continue;
        }
        let pattern = 1 | 1 << a | 1 << (a + b) | 1 << (a + b + c);
        let mut repeated = false;
        let mut at = 0;
        while at < drawn {
            repeated |= table[at] == pattern;
            at += 1;
        }
        if repeated {
            continue;
        }
        table[drawn] = pattern;
        drawn += 1;
    }
    table
}

const _: () = assert!(WEIGHT == 4 && PATTERN_COUNT == 1 << 7 && SUMMARY_BITS == 1 << 6);

/// The bits a pair carrying `tag` sets in its chain's summary: the pattern
/// `tag`'s bits 3..10 select, rotated left by `tag`'s bits 10..16.
#[inline(always)]
pub(crate) const fn summary_bits(tag: u16) -> u64 {
    PATTERNS[(tag >> 3) as usize & (PATTERN_COUNT - 1)].rotate_left((tag >> 10) as u32)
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

    /// A tag's bits are four of the sixty-four, decided by bits 3..16 of the
    /// tag only: a word with all four set includes the tag, a word lacking
    /// any one of them excludes it, and the tag's bits 10..16 rotate the
    /// word its bits 3..10 select.
    #[test]
    fn a_tag_selects_four_bits_from_its_upper_thirteen_and_a_word_lacking_one_excludes_it() {
        for tag in [
            0u16, 1, 7, 8, 0xFF, 0x100, 0x200, 0x1FF8, 0x7E07, 0x8007, 0xFFFF,
        ] {
            let bits = summary_bits(tag);
            assert_eq!(bits.count_ones(), 4, "{tag:#x}");
            assert!(!excludes(bits, tag));
            assert!(!excludes(u64::MAX, tag));
            assert!(excludes(0, tag));
            for bit in 0..u64::BITS {
                if bits & (1 << bit) != 0 {
                    assert!(excludes(!(1 << bit), tag), "{tag:#x} {bit}");
                }
            }
            // The lane's three bits never change the bits.
            for other in [tag ^ 0b001, tag ^ 0b110, tag ^ 0b111] {
                assert_eq!(summary_bits(other), bits, "{tag:#x} {other:#x}");
            }
            // A change inside bits 3..16 changes the bits.
            for other in [tag ^ 0b1000, tag ^ 0x100, tag ^ 0x4000, tag ^ 0x8000] {
                assert_ne!(summary_bits(other), bits, "{tag:#x} {other:#x}");
            }
            // One step of bits 10..16 rotates the word by one bit.
            assert_eq!(
                summary_bits(tag.wrapping_add(1 << 10)),
                bits.rotate_left(1),
                "{tag:#x}"
            );
        }
        // A word summarizing several tags includes each and excludes a tag
        // one of whose bits it lacks.
        let word = summary_bits(0x0010) | summary_bits(0x1E00);
        assert!(!excludes(word, 0x0010));
        assert!(!excludes(word, 0x1E00));
        assert!(excludes(word, 0x0020));
    }

    /// The 8,192 values of a tag's bits 3..16 select 8,192 different words:
    /// no pattern is a rotation of another or of itself, so no two of them
    /// share a word under any pair of rotations.
    #[test]
    fn distinct_values_of_a_tags_bits_3_to_16_select_distinct_words() {
        let mut words: Vec<u64> = (0..1u32 << 13)
            .map(|upper| summary_bits((upper << 3) as u16))
            .collect();
        words.sort_unstable();
        words.dedup();
        assert_eq!(words.len(), 1 << 13);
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
