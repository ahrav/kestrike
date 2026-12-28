//! Two-choice placement over the fourteen-pair buckets: a key has one bucket
//! in each half of a shard's base buckets and its pair goes to the bucket
//! that holds fewer pairs, the left one when they hold as many (Vöcking,
//! *How Asymmetry Helps Load Balancing*, JACM 2003, the always-go-left
//! scheme with two groups; Broder and Mitzenmacher, *Using Multiple Hash
//! Functions to Improve IP Lookups*, INFOCOM 2001, which sizes fixed
//! buckets that nothing moves between by it).
//!
//! A key that lands in one bucket of `B` meets a bucket of `Bin(N, 1 / B)`
//! keys, so a shard that holds seven pairs a bucket still fills some bucket
//! past fourteen and keeps overflow buckets and links for it. A key that
//! takes the emptier of two buckets meets a far narrower spread: at nine
//! pairs a bucket, with residents leaving at random and new keys arriving,
//! the share of arrivals that find both buckets full is about `1e-29`, by
//! the fluid limit a case of this module holds to a seeded count. A shard
//! placed this way needs no overflow bucket and follows no link. Its
//! geometry is an `IndexConfig` of load `9 / 14`, overflow `0 / 1` and depth
//! zero: 136 bytes a bucket with its summary, which is `136 / 9` bytes a
//! visible key at that load and more where the power-of-two rounding leaves
//! the buckets emptier.
//!
//! Invariants owned by this module:
//!
//! - A key's two buckets and its tag are disjoint fields of its fingerprint
//!   word ([`Choices::of`]): the left bucket is the low `h` bits, the tag
//!   the 16 bits above them and the right bucket the `h` bits above the
//!   tag, offset by the half's `2^h` buckets. Equal fingerprints share both
//!   buckets and the tag, and a removal routes from a copied fingerprint
//!   with no hash pass, as it does to one bucket.
//! - [`place`] names a bucket with a free lane whenever either of the two
//!   has one, and the left bucket unless the right one holds strictly fewer
//!   pairs. A pending pair counts as held: it keeps its lane.
//! - A pair of a key stands in one of the key's two buckets and in no other
//!   bucket, so [`scan_choices`] copies every identity that can carry the
//!   key: it scans each of the two buckets whose summary does not exclude
//!   the tag, at depth zero, and a tag both summaries exclude is absent
//!   from the shard with no bucket loaded.
//!
//! The summary stays one word a base bucket, the union of
//! [`summary_bits`](super::summary_bits) over the bucket's occupied pairs;
//! a reader loads two summary words where it loaded one.

use super::bucket::{Identity, PAIRS, first_free, held_pairs};
use super::scan::{BucketView, Corrupt, ScanWork, scan_chain};
use super::summary::excludes;

/// The most bits a half's bucket number takes: two bucket fields and the
/// 16-bit tag fit the 64-bit fingerprint.
pub(crate) const HALF_BITS_MAX: u32 = 24;

/// Identities one scan of a key's two buckets can copy.
pub(crate) const CHOICE_SCRATCH: usize = 2 * PAIRS;

/// Which of a key's two buckets.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) enum Side {
    Left,
    Right,
}

/// A key's two buckets, as indices into the shard's base buckets, and the
/// tag its pair carries in either.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) struct Choices {
    /// A bucket of the left half, `0 .. 2^h`.
    pub left: usize,
    /// A bucket of the right half, `2^h .. 2^(h + 1)`.
    pub right: usize,
    pub tag: u16,
}

impl Choices {
    /// The choices of the key with `fingerprint` in a shard whose halves
    /// hold `2^half_bits` buckets each.
    ///
    /// # Panics
    ///
    /// When `half_bits` exceeds [`HALF_BITS_MAX`]: the three fields would
    /// overlap, which no validated geometry asks.
    #[inline(always)]
    pub(crate) const fn of(fingerprint: u64, half_bits: u32) -> Self {
        assert!(half_bits <= HALF_BITS_MAX);
        let half = 1usize << half_bits;
        Self {
            left: fingerprint as usize & (half - 1),
            right: half + ((fingerprint >> (half_bits + u16::BITS)) as usize & (half - 1)),
            tag: (fingerprint >> half_bits) as u16,
        }
    }

    /// The bucket on `side`.
    #[inline(always)]
    pub(crate) const fn bucket(&self, side: Side) -> usize {
        match side {
            Side::Left => self.left,
            Side::Right => self.right,
        }
    }
}

/// The bucket a new pair goes to, from the control words of the key's left
/// and right buckets: the one that holds fewer pairs, the left one when they
/// hold as many. `None` when both hold fourteen, the one state in which the
/// key is refused.
#[inline(always)]
pub(crate) fn place(left: u64, right: u64) -> Option<Side> {
    let side = if held_pairs(left) <= held_pairs(right) {
        Side::Left
    } else {
        Side::Right
    };
    let control = match side {
        Side::Left => left,
        Side::Right => right,
    };
    // The bucket holding fewer pairs has a free lane unless both hold
    // fourteen.
    first_free(control).map(|_| side)
}

/// Copies the identities of every occupied pair that carries `choices.tag`
/// in the key's two buckets to the front of `scratch`, the left bucket's
/// first, and returns their count. `summaries` are the two buckets' summary
/// words, left then right, loaded under the same sequence as the scan; a
/// bucket whose summary excludes the tag is not loaded. The work done is
/// added to `work`.
///
/// # Errors
///
/// `Corrupt` as [`scan_chain`] returns it at depth zero: a reserved control
/// bit, a linked bucket, a bucket out of range or a copy past `scratch`'s end,
/// which a scratch of [`CHOICE_SCRATCH`] identities never meets.
#[inline(always)]
pub(crate) fn scan_choices<B: BucketView>(
    buckets: &[B],
    choices: &Choices,
    summaries: [u64; 2],
    scratch: &mut [Identity],
    work: &mut ScanWork,
) -> Result<usize, Corrupt> {
    let mut copied = 0;
    for (bucket, summary) in [choices.left, choices.right].into_iter().zip(summaries) {
        if excludes(summary, choices.tag) {
            continue;
        }
        let rest = scratch.get_mut(copied..).ok_or(Corrupt)?;
        copied += scan_chain(buckets, buckets.len(), bucket, 0, choices.tag, rest, work)?;
    }
    Ok(copied)
}
