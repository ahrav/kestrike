//! AES-128 encryption of one 16-byte block (FIPS 197) under a key expanded once.
//!
//! Invariants owned by this module:
//!
//! - [`BlockKey::encrypt`] returns the FIPS 197 cipher of its block under the key the [`BlockKey`] was built from, the same value on every CPU, and allocates nothing.
//! - On aarch64 with `neon` and `aes` the ten rounds run in the `aese` and `aesmc` instructions, which index no table by a state or key byte. On every other CPU, and under Miri, the rounds run in [`portable`], whose source computes each S-box value as a field inversion and an affine map, with no table and no branch on a state or key bit.
//! - A key's round keys stay in the [`BlockKey`] and the computation; the type has no `Debug`, so diagnostics carry none of them.

/// Bytes of a block and of an AES-128 key.
pub(super) const BLOCK: usize = 16;

/// Round keys of AES-128: the key, then one for each of the ten rounds.
const ROUND_KEYS: usize = 11;

/// An AES-128 key as its round keys, with the implementation chosen once when the key is built.
pub(super) struct BlockKey {
    rounds: [[u8; BLOCK]; ROUND_KEYS],
    /// Whether [`encrypt`](Self::encrypt) runs the rounds in the CPU's AES instructions. A build with no kernel for its CPU holds no choice.
    #[cfg(all(target_arch = "aarch64", not(miri)))]
    instructions: bool,
}

impl BlockKey {
    /// The key's round keys, on the CPU's AES instructions where it has them.
    pub(super) fn new(key: [u8; BLOCK]) -> Self {
        Self {
            rounds: expand(key),
            #[cfg(all(target_arch = "aarch64", not(miri)))]
            instructions: aese::detected(),
        }
    }

    /// The key's round keys on the portable rounds, whatever the CPU.
    #[cfg(test)]
    pub(super) fn portable(key: [u8; BLOCK]) -> Self {
        Self {
            rounds: expand(key),
            #[cfg(all(target_arch = "aarch64", not(miri)))]
            instructions: false,
        }
    }

    /// The FIPS 197 cipher of `block` under the key.
    #[inline]
    pub(super) fn encrypt(&self, block: [u8; BLOCK]) -> [u8; BLOCK] {
        #[cfg(all(target_arch = "aarch64", not(miri)))]
        if self.instructions {
            // SAFETY: `instructions` is true only where `new` set it, after runtime detection reported `neon` and `aes`, every CPU feature `aese::rounds` enables.
            return unsafe { aese::rounds(&self.rounds, block) };
        }
        portable(&self.rounds, block)
    }
}

/// The product of `a` and `b` in GF(2^8) modulo x^8 + x^4 + x^3 + x + 1 (FIPS 197 section 4.2), computed with a mask for each bit of `b` and for each reduction, so no branch reads either factor.
const fn product(mut a: u8, b: u8) -> u8 {
    let mut sum = 0;
    let mut bit = 0;
    while bit < 8 {
        sum ^= a & 0u8.wrapping_sub((b >> bit) & 1);
        a = (a << 1) ^ (0x1b & 0u8.wrapping_sub(a >> 7));
        bit += 1;
    }
    sum
}

/// The S-box value of `byte` (FIPS 197 section 5.1.1): the multiplicative inverse, with zero mapped to zero, then the affine map. The inverse is the 254th power, the product of the byte's squarings from the second to the 128th power.
const fn substituted(byte: u8) -> u8 {
    let mut power = product(byte, byte);
    let mut inverse = power;
    let mut squaring = 2;
    while squaring < 8 {
        power = product(power, power);
        inverse = product(inverse, power);
        squaring += 1;
    }
    inverse
        ^ inverse.rotate_left(1)
        ^ inverse.rotate_left(2)
        ^ inverse.rotate_left(3)
        ^ inverse.rotate_left(4)
        ^ 0x63
}

/// The round keys of `key` (FIPS 197 section 5.2): each round key's first word is the previous key's first word, the previous key's last word rotated and substituted, and the round constant; each later word is the previous key's word at its place and the word before it.
fn expand(key: [u8; BLOCK]) -> [[u8; BLOCK]; ROUND_KEYS] {
    let mut rounds = [key; ROUND_KEYS];
    let mut constant = 1;
    for round in 1..ROUND_KEYS {
        let previous = rounds[round - 1];
        let mut next = previous;
        next[0] ^= substituted(previous[13]) ^ constant;
        next[1] ^= substituted(previous[14]);
        next[2] ^= substituted(previous[15]);
        next[3] ^= substituted(previous[12]);
        for at in 4..BLOCK {
            next[at] ^= next[at - 4];
        }
        rounds[round] = next;
        constant = product(constant, 2);
    }
    rounds
}

/// The cipher of `block` under `rounds` (FIPS 197 section 5.1), with the state's byte `4 c + r` its row `r` of column `c`.
fn portable(rounds: &[[u8; BLOCK]; ROUND_KEYS], block: [u8; BLOCK]) -> [u8; BLOCK] {
    let keyed = |state: [u8; BLOCK], key: &[u8; BLOCK]| -> [u8; BLOCK] {
        std::array::from_fn(|at| state[at] ^ key[at])
    };
    let mut state = keyed(block, &rounds[0]);
    for (round, key) in rounds.iter().enumerate().skip(1) {
        // SubBytes, then ShiftRows: row `r` moves `r` columns toward column zero.
        let shifted: [u8; BLOCK] =
            std::array::from_fn(|at| substituted(state[(at + 4 * (at % 4)) % BLOCK]));
        state = if round == ROUND_KEYS - 1 {
            shifted
        } else {
            mixed(shifted)
        };
        state = keyed(state, key);
    }
    state
}

/// MixColumns (FIPS 197 section 5.1.3): each column times the fixed polynomial with coefficients 2, 1, 1 and 3.
fn mixed(state: [u8; BLOCK]) -> [u8; BLOCK] {
    std::array::from_fn(|at| {
        let column = at - at % 4;
        let byte = |row: usize| state[column + (at + row) % 4];
        product(byte(0), 2) ^ product(byte(1), 3) ^ byte(2) ^ byte(3)
    })
}

/// The rounds in the `aese` and `aesmc` instructions.
#[cfg(all(target_arch = "aarch64", not(miri)))]
mod aese {
    use std::arch::aarch64::{vaeseq_u8, vaesmcq_u8, veorq_u8, vld1q_u8, vst1q_u8};

    use super::{BLOCK, ROUND_KEYS};

    /// Whether the CPU has the instructions [`rounds`] enables.
    pub(super) fn detected() -> bool {
        std::arch::is_aarch64_feature_detected!("neon")
            && std::arch::is_aarch64_feature_detected!("aes")
    }

    /// The cipher of `block` under `rounds`. `aese` adds its round key, substitutes and shifts rows, and `aesmc` mixes columns, so the first nine round keys each take one pair, the tenth takes the `aese` of the last round, and the eleventh is added at the end.
    #[inline]
    #[target_feature(enable = "neon,aes")]
    pub(super) fn rounds(rounds: &[[u8; BLOCK]; ROUND_KEYS], block: [u8; BLOCK]) -> [u8; BLOCK] {
        // SAFETY: each load reads the 16 bytes of one array.
        let key = |at: usize| unsafe { vld1q_u8(rounds[at].as_ptr()) };
        // SAFETY: the load reads the 16 bytes of `block`.
        let mut state = unsafe { vld1q_u8(block.as_ptr()) };
        for at in 0..ROUND_KEYS - 2 {
            state = vaesmcq_u8(vaeseq_u8(state, key(at)));
        }
        state = veorq_u8(vaeseq_u8(state, key(ROUND_KEYS - 2)), key(ROUND_KEYS - 1));
        let mut out = [0; BLOCK];
        // SAFETY: the store writes the 16 bytes of `out`.
        unsafe { vst1q_u8(out.as_mut_ptr(), state) };
        out
    }
}
