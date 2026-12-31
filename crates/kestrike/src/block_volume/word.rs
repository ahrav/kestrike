//! The check word of a payload block: GF MULTILINEAR over 64-bit words, folded to 32 bits (Lemire and Kaser, *Strongly universal string hashing is fast*, arXiv:1202.4961, sections 2 and 4).
//!
//! The words are the lineage's two, the address, the writing index and the block's 512, each little-endian.
//! Each is multiplied by its own key word in GF(2^64) modulo x^64 + x^4 + x^3 + x + 1; the sum and the key's constant are added, and the high half is added to the low half.
//!
//! For two different inputs chosen without knowledge of the key, exactly 2^-32 of the keys give equal words.
//! The bound is over the draw of the key: a difference that the key misses is missed at each address and each retry.
//! A matching word is no evidence that the block is the newest one, and a key or a word that leaves the engine ends the bound.

use super::format::{BLOCK, Lineage};
use super::map::Op;
use crate::carryless;

/// Words of the lineage, the address and the writing index.
const HEAD_WORDS: usize = 4;
/// The constant, then one word for each word of input: 4,136 bytes.
pub(crate) const KEY_WORDS: usize = 1 + HEAD_WORDS + BLOCK / 8;

/// The key of one cell: independent uniform words, the constant first.
///
/// The caller must check the words against the cell's expected digest. Computing a block's word does not check the key.
/// The type has no `Debug`, so no report prints it.
pub struct CellKey(pub(crate) [u64; KEY_WORDS]);

impl CellKey {
    /// The word of `block` as the log entry `index` of `lineage` wrote it at logical block `address`.
    pub fn word(&self, lineage: Lineage, address: u64, index: Op, block: &[u8; BLOCK]) -> u32 {
        self.word_by(carryless::sum, lineage, address, index, block)
    }

    /// [`word`](Self::word) on the sums of `kernel`, and on the plain ones where it answers `None`.
    pub(super) fn word_by(
        &self,
        kernel: impl Fn(&[u64], &[[u8; 8]]) -> Option<u128>,
        lineage: Lineage,
        address: u64,
        index: Op,
        block: &[u8; BLOCK],
    ) -> u32 {
        let [constant, weights @ ..] = &self.0;
        let context = [address.to_le_bytes(), index.0.to_le_bytes()];
        let mut weights = &weights[..];
        let input = [lineage.0.as_chunks().0, &context, block.as_chunks().0];
        let sum = input.into_iter().fold(0, |sum, words| {
            let (own, behind) = weights.split_at(words.len());
            weights = behind;
            sum ^ kernel(own, words).unwrap_or_else(|| plain(own, words))
        });
        let element = constant ^ reduce(sum);
        (element ^ (element >> 32)) as u32
    }
}

/// The sum of the products of `weights` and the little-endian `words`, pair by pair and unreduced: the reference of [`carryless::sum`], and what a CPU without its kernel runs.
pub(super) fn plain(weights: &[u64], words: &[[u8; 8]]) -> u128 {
    weights.iter().zip(words).fold(0, |sum, (weight, word)| {
        sum ^ product(*weight, u64::from_le_bytes(*word))
    })
}

/// The product of two polynomials over GF(2).
fn product(a: u64, b: u64) -> u128 {
    (0..64).fold(0, |sum, bit| {
        sum ^ ((u128::from(a) << bit) * u128::from((b >> bit) & 1))
    })
}

/// `sum` modulo x^64 + x^4 + x^3 + x + 1. The first pass leaves at most four bits above the low 64, and the second none.
fn reduce(mut sum: u128) -> u64 {
    for _ in 0..2 {
        let high = sum >> 64;
        sum = u128::from(sum as u64) ^ high ^ (high << 1) ^ (high << 3) ^ (high << 4);
    }
    sum as u64
}
