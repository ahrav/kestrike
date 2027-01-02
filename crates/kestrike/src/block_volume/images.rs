//! Pages written by hand from the format's offsets, with a bit-at-a-time seal and check word. No encoder of the product makes a byte of them.

use super::format::Lineage;
use super::word::{CellKey, KEY_WORDS};

pub(super) const LINEAGE: Lineage = Lineage(*b"test-incarnation");

/// The public test key, whose words are draws of one shift register.
pub(super) static KEY: CellKey = CellKey(draws());

const fn draws() -> [u64; KEY_WORDS] {
    let mut words = [0; KEY_WORDS];
    let mut x = 0x6b65_7374_7269_6b65_u64;
    let mut at = 0;
    while at < KEY_WORDS {
        x ^= x << 13;
        x ^= x >> 7;
        x ^= x << 17;
        words[at] = x;
        at += 1;
    }
    words
}

pub(super) fn put<const N: usize>(page: &mut [u8], at: usize, bytes: [u8; N]) {
    page[at..at + N].copy_from_slice(&bytes);
}

pub(super) fn le32(page: &mut [u8], at: usize, value: u32) {
    put(page, at, value.to_le_bytes());
}

pub(super) fn crc(bytes: &[u8]) -> u32 {
    let mut value = !0u32;
    for &byte in bytes {
        value ^= u32::from(byte);
        for _ in 0..8 {
            value = (value >> 1) ^ if value & 1 == 0 { 0 } else { 0x82f6_3b78 };
        }
    }
    !value
}

pub(super) fn seal(page: &mut [u8]) {
    let end = page.len() - 4;
    let sum = crc(&page[..end]);
    le32(page, end, sum);
}

/// The check word under [`KEY`]: each of the 516 input words times its own key word in GF(2^64), by Horner's rule from the top bit with each doubling reduced at once, the constant added and the halves folded.
pub(super) fn word(lineage: Lineage, address: usize, index: u64, bytes: &[u8; 4096]) -> u32 {
    let context = [(address as u64).to_le_bytes(), index.to_le_bytes()].concat();
    let input = [&lineage.0[..], &context, bytes].concat();
    let mut sum = KEY.0[0];
    for (weight, word) in KEY.0[1..].iter().zip(input.as_chunks().0) {
        let word = u64::from_le_bytes(*word);
        let mut product = 0u64;
        for bit in (0..64).rev() {
            let carry = product >> 63;
            product = (product << 1) ^ (carry * 0x1b) ^ (weight * (word >> bit & 1));
        }
        sum ^= product;
    }
    (sum >> 32) as u32 ^ sum as u32
}
