//! The check word against products worked by hand, a published fixture and a bit-at-a-time reference. Each is asked of the word as the member calls it and of the word with the CPU's kernel taken away.

use super::format::{BLOCK, Lineage};
use super::images::{self, KEY};
use super::word::{CellKey, KEY_WORDS, plain};
use crate::carryless;

/// The draws of one shift register from `x` on.
fn draws(mut x: u64) -> impl FnMut() -> u64 {
    move || {
        x ^= x << 13;
        x ^= x >> 7;
        x ^= x << 17;
        x
    }
}

/// The word that the member gets, which every way to it must give: with the detected kernel, and with the detection forced off.
fn agreed(key: &CellKey, lineage: Lineage, address: u64, index: u64, block: &[u8; BLOCK]) -> u32 {
    let word = key.word(lineage, address, index, block);
    let without = key.word_by(|_, _| None, lineage, address, index, block);
    assert_eq!(word, without, "the kernel and the plain sums differ");
    word
}

fn block(mut words: impl FnMut(usize) -> u64) -> [u8; BLOCK] {
    let mut block = [0; BLOCK];
    for (at, word) in block.as_chunks_mut().0.iter_mut().enumerate() {
        *word = words(at).to_le_bytes();
    }
    block
}

/// The word of `block` under a key whose words are zero but for `weights`.
fn word(weights: &[(usize, u64)], block: &[u8; BLOCK]) -> u32 {
    let mut key = CellKey([0; KEY_WORDS]);
    for (at, weight) in weights {
        key.0[*at] = *weight;
    }
    let lineage = [1, 0, 0, 0, 0, 0, 0, 0x10, 2, 0, 0, 0, 0, 0, 0, 0x20];
    let (address, index) = (0x30_0000_0003, 0x40_0000_0004);
    agreed(&key, Lineage(lineage), address, index, block)
}

/// A weight of 1 picks one input word, whose halves the fold adds.
/// Swapped halves of the lineage, the index ahead of the address, big-endian words, a last word left out and a low half stored without the fold each give another value.
#[test]
fn each_input_word_has_its_own_key_word() {
    let zero = [0; BLOCK];
    assert_eq!(word(&[(0, 0x0500_0000_0000_0006)], &zero), 0x0500_0006);
    assert_eq!(word(&[(1, 1)], &zero), 0x1000_0001, "lineage, first half");
    assert_eq!(word(&[(2, 1)], &zero), 0x2000_0002, "lineage, second half");
    assert_eq!(word(&[(3, 1)], &zero), 0x33, "address");
    assert_eq!(word(&[(4, 1)], &zero), 0x44, "index");
    let numbered = block(|at| (at as u64 + 1) << 32);
    assert_eq!(word(&[(5, 1)], &numbered), 1);
    assert_eq!(word(&[(516, 1)], &numbered), 512);
}

/// x^63 times x is x^64, which is x^4 + x^3 + x + 1. A second pass is due where that product reaches past x^63 again.
/// A product that drops the bits above x^63, or that folds them once, gives another value.
#[test]
fn a_product_is_reduced_by_the_field_s_polynomial() {
    let top = block(|at| if at == 0 { 1 << 63 } else { 0 });
    assert_eq!(word(&[(5, 2)], &top), 0x1b);
    // x^126 = x^62 (x^4 + x^3 + x + 1) = x^66 + x^65 + x^63 + x^62.
    // x^66 + x^65 = (x^2 + x)(x^4 + x^3 + x + 1) = x^6 + x^4 + x^3 + x.
    // The high half is 0xc0000000 and the low half 0x5a.
    assert_eq!(word(&[(5, 1 << 63)], &top), 0xc000_005a);
}

/// The published value for one block and context under the public test key, which are both draws of one shift register.
/// A CRC-32C of the same input is 0x95fd04e1.
#[test]
fn a_block_has_the_published_word() {
    let mut key = CellKey([0; KEY_WORDS]);
    key.0.fill_with(draws(0x6b65_7374_7269_6b65));
    let mut next = draws(0x626f_7468_2063_7263);
    let bytes = block(|_| next());
    assert_eq!(
        agreed(&key, Lineage(*b"test-incarnation"), 0, 2, &bytes),
        0x8f04_c11c
    );
}

/// One bit at each end of the block and of the first and the last group of eight words. A weight of x^k moves bit `b` to `b + k`, and the fold adds the halves, so the word is that one bit modulo 32; past x^63 it is x^4 + x^3 + x + 1 moved up by the excess.
#[test]
fn one_bit_at_each_boundary_of_the_block_lands_where_its_weight_moves_it() {
    for at in [0, 1, 7, 8, 9, 503, 504, 505, 510, 511] {
        for (bit, shift, expected) in [
            (0, 0, 1),
            (0, 63, 1 << 31),
            (31, 1, 1),
            (32, 0, 1),
            (63, 0, 1 << 31),
            (63, 1, 0x1b),
            (63, 2, 0x36),
        ] {
            let block = block(|word| u64::from(word == at) << bit);
            let found = word(&[(5 + at, 1 << shift)], &block);
            assert_eq!(found, expected, "word {at}, bit {bit}, weight x^{shift}");
        }
    }
}

/// Whole drawn inputs under the drawn key, against the reference that the hand-made media carry: one product at a time, reduced at each doubling.
#[test]
fn drawn_blocks_have_the_words_of_the_bitwise_reference() {
    let mut next = draws(0x626c_6f63_6b73_2121);
    for _ in 0..64 {
        let bytes = block(|_| next());
        let lineage: [u64; 2] = std::array::from_fn(|_| next());
        let lineage = Lineage(
            *lineage
                .map(u64::to_le_bytes)
                .as_flattened()
                .as_array()
                .unwrap(),
        );
        let (address, index) = (next(), next());
        assert_eq!(
            agreed(&KEY, lineage, address, index, &bytes),
            images::word(lineage, address as usize, index, &bytes)
        );
    }
}

/// The plain sums are held against the kernel's at each count of pairs left behind its groups of eight, from each start of the words and of the weights modulo 16 bytes.
/// Check the features available to this process, not the flags printed for a host CPU.
#[test]
fn the_kernel_is_taken_where_the_cpu_has_it_and_gives_the_plain_sums() {
    #[cfg(target_arch = "aarch64")]
    let capable = std::arch::is_aarch64_feature_detected!("pmull")
        && std::arch::is_aarch64_feature_detected!("aes")
        && std::arch::is_aarch64_feature_detected!("neon");
    #[cfg(target_arch = "x86_64")]
    let capable = std::arch::is_x86_feature_detected!("pclmulqdq");
    #[cfg(not(any(target_arch = "aarch64", target_arch = "x86_64")))]
    let capable = false;
    let mut next = draws(0x6b65_7374_7269_6b65);
    for pairs in (0..=17).chain([BLOCK / 8]) {
        let weights: Vec<_> = (0..=pairs).map(|_| next()).collect();
        let bytes: Vec<_> = (0..8 * pairs + 16).map(|_| next() as u8).collect();
        for start in 0..16 {
            let weights = &weights[start % 2..][..pairs];
            let words = &bytes[start..].as_chunks().0[..pairs];
            let sum = capable.then(|| plain(weights, words));
            let found = carryless::sum(weights, words);
            assert_eq!(found, sum, "{pairs} pairs from byte {start}");
        }
    }
}
