//! MT19937 (Matsumoto and Nishimura, *Mersenne Twister*, ACM TOMACS 8(1), 1998), seeded from a text as
//! Python's `random.Random(text)` seeds it: the text's UTF-8 bytes followed by the 64 bytes of their
//! SHA-512, read as one big-endian integer and fed to the twister's array seeding as 32-bit words, least
//! significant first.

use sha2::{Digest, Sha512};

const N: usize = 624;
const M: usize = 397;
const MATRIX: u32 = 0x9908_b0df;
const UPPER: u32 = 0x8000_0000;
const LOWER: u32 = 0x7fff_ffff;

/// The state of one MT19937 generator and the index of the next word it tempers; an index of [`N`] makes
/// the next output regenerate the whole state first.
pub(super) struct Generator {
    state: [u32; N],
    index: usize,
}

/// `words` returns the shortest list of 32-bit words, least significant first, whose value is the
/// big-endian integer `bytes`; the value 0 gives the one word 0.
fn words(bytes: &[u8]) -> Vec<u32> {
    let start = bytes
        .iter()
        .position(|&byte| byte != 0)
        .unwrap_or(bytes.len());
    let mut words: Vec<u32> = bytes[start..]
        .rchunks(4)
        .map(|group| {
            group
                .iter()
                .fold(0, |word, &byte| word << 8 | u32::from(byte))
        })
        .collect();
    if words.is_empty() {
        words.push(0);
    }
    words
}

impl Generator {
    /// `keyed` seeds the generator with `text`'s UTF-8 bytes followed by their SHA-512 digest, read as one
    /// big-endian integer.
    pub(super) fn keyed(text: &str) -> Self {
        let mut bytes = text.as_bytes().to_vec();
        bytes.extend_from_slice(&Sha512::digest(text.as_bytes()));
        Self::seeded(&words(&bytes))
    }

    /// `seeded` initializes MT19937 from `key` by its array seeding.
    ///
    /// # Panics
    ///
    /// `seeded` panics if `key` is empty; [`words`] gives at least one word.
    fn seeded(key: &[u32]) -> Self {
        assert!(!key.is_empty(), "the key holds at least one word");
        let mut state = [0_u32; N];
        state[0] = 19_650_218;
        for i in 1..N {
            let previous = state[i - 1];
            state[i] = 1_812_433_253_u32
                .wrapping_mul(previous ^ previous >> 30)
                .wrapping_add(i as u32);
        }
        let (mut i, mut j) = (1, 0);
        for _ in 0..N.max(key.len()) {
            let previous = state[i - 1];
            state[i] = (state[i] ^ (previous ^ previous >> 30).wrapping_mul(1_664_525))
                .wrapping_add(key[j])
                .wrapping_add(j as u32);
            i += 1;
            j += 1;
            if i >= N {
                state[0] = state[N - 1];
                i = 1;
            }
            if j >= key.len() {
                j = 0;
            }
        }
        for _ in 1..N {
            let previous = state[i - 1];
            state[i] = (state[i] ^ (previous ^ previous >> 30).wrapping_mul(1_566_083_941))
                .wrapping_sub(i as u32);
            i += 1;
            if i >= N {
                state[0] = state[N - 1];
                i = 1;
            }
        }
        state[0] = UPPER;
        Self { state, index: N }
    }

    /// `next` returns one tempered 32-bit state word.
    fn next(&mut self) -> u32 {
        if self.index >= N {
            self.twist();
        }
        let mut y = self.state[self.index];
        self.index += 1;
        y ^= y >> 11;
        y ^= y << 7 & 0x9d2c_5680;
        y ^= y << 15 & 0xefc6_0000;
        y ^ y >> 18
    }

    /// `twist` regenerates the state in index order, so the reads of `state[(k + M) % N]` for `k >= N - M`
    /// and of `state[0]` at `k = N - 1` see words this pass already regenerated.
    fn twist(&mut self) {
        for k in 0..N {
            let y = self.state[k] & UPPER | self.state[(k + 1) % N] & LOWER;
            let odd = if y & 1 == 1 { MATRIX } else { 0 };
            self.state[k] = self.state[(k + M) % N] ^ y >> 1 ^ odd;
        }
        self.index = 0;
    }

    /// `bits` returns `count` random bits, 1 to 64: up to 32, the top bits of one output; above 32, one
    /// output for the low 32 bits and the top `count - 32` bits of the next for the rest.
    fn bits(&mut self, count: u32) -> u64 {
        if count <= 32 {
            return u64::from(self.next() >> (32 - count));
        }
        let low = u64::from(self.next());
        low | u64::from(self.next() >> (64 - count)) << 32
    }

    /// For a positive `bound`, `below` draws values of `bound`'s bit length until one is less than `bound`;
    /// a bound of 0 returns 0 and draws nothing.
    fn below(&mut self, bound: u64) -> u64 {
        if bound == 0 {
            return 0;
        }
        let count = u64::BITS - bound.leading_zeros();
        loop {
            let value = self.bits(count);
            if value < bound {
                return value;
            }
        }
    }

    /// `shuffle` preserves the generator state for slices of length 0 or 1.
    pub(super) fn shuffle<T>(&mut self, items: &mut [T]) {
        for i in (1..items.len()).rev() {
            let j = self.below(i as u64 + 1);
            items.swap(i, j as usize);
        }
    }
}

#[cfg(test)]
#[path = "generator_tests.rs"]
mod tests;
