//! The block cipher against the two example ciphers FIPS 197 prints, on the CPU's instructions and on the portable rounds, and the two against each other on drawn keys and blocks.

use crate::storage::seeded::SplitMix64;

use super::block_cipher::{BLOCK, BlockKey};

/// The block of 32 hexadecimal digits.
fn block(text: &str) -> [u8; BLOCK] {
    std::array::from_fn(|at| u8::from_str_radix(&text[2 * at..2 * at + 2], 16).unwrap())
}

/// FIPS 197 appendix B's cipher example and appendix C.1's example vector, each as key, input and output. A key schedule that leaves out the rotation or a round constant, a ShiftRows toward the wrong side and a MixColumns in the last round each change both outputs.
const EXAMPLES: [[&str; 3]; 2] = [
    [
        "2b7e151628aed2a6abf7158809cf4f3c",
        "3243f6a8885a308d313198a2e0370734",
        "3925841d02dc09fbdc118597196a0b32",
    ],
    [
        "000102030405060708090a0b0c0d0e0f",
        "00112233445566778899aabbccddeeff",
        "69c4e0d86a7b0430d8cdb78070b4c55a",
    ],
];

#[test]
fn the_portable_rounds_give_the_ciphers_fips_197_prints() {
    for [key, input, output] in EXAMPLES {
        let cipher = BlockKey::portable(block(key)).encrypt(block(input));
        assert_eq!(cipher, block(output), "key {key}");
    }
}

#[test]
fn the_detected_rounds_give_the_ciphers_fips_197_prints() {
    for [key, input, output] in EXAMPLES {
        let cipher = BlockKey::new(block(key)).encrypt(block(input));
        assert_eq!(cipher, block(output), "key {key}");
    }
}

/// On a CPU with the AES instructions the first key runs them, so a kernel that reads a round key from the wrong place or swaps `aese` and `aesmc` differs from the portable rounds on a drawn block.
#[test]
fn the_detected_rounds_match_the_portable_rounds_on_drawn_keys_and_blocks() {
    let mut rng = SplitMix64::new(0x0B10_C4C1);
    let mut draw = || -> [u8; BLOCK] { std::array::from_fn(|_| rng.next_u64() as u8) };
    for _ in 0..512 {
        let (key, input) = (draw(), draw());
        assert_eq!(
            BlockKey::new(key).encrypt(input),
            BlockKey::portable(key).encrypt(input),
            "key {key:02x?} block {input:02x?}"
        );
    }
}
