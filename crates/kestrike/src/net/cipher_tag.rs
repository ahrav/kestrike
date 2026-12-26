//! A frame tag as one block cipher call over a universal hash of the MAC input, beside the HMAC tag of `auth` (prototype).
//!
//! Invariants owned by this module:
//!
//! - [`CipherTags::tag`] is the AES-256 encryption (FIPS 197), under the cipher key, of one 16-byte block: the POLYVAL (RFC 8452), under the hash key, of the covered body zero-padded to whole 16-byte blocks, then 192 fixed bytes, then a length block. The fixed bytes are the bytes the HMAC tag's MAC input holds ahead of a covered body: the domain block, header bytes `[0, 112)` and either the 52-byte suffix `auth` assembles for a 180-byte input, which holds a DATA frame's body digest, followed by twelve zero bytes, or header bytes `[112, 176)` where the input covers a body. The length block holds the covered body's length and the fixed bytes' length, 180 or 192, each in bits as a little-endian `u64`. The two lengths fix where the body's blocks end and which layout the fixed bytes hold, so two inputs that differ in a covered byte, in a length or in the layout are different hash inputs. AES-GCM-SIV derives its tag the same way, from a POLYVAL that one AES call enciphers (RFC 8452, section 4); it adds a nonce to that POLYVAL first, and this tag has no nonce.
//! - Both keys come from the peer's key alone: the cipher key is the HMAC-SHA256 of [`CIPHER_LABEL`] under the peer's key, and the hash key the first 16 bytes of the HMAC-SHA256 of [`HASH_LABEL`]. A label is a 16-byte message, a length no frame's MAC input and no data key's derivation input has, so a derived key is the HMAC of a message that no tag of `auth` is the HMAC of.
//! - A tag is the same 16 bytes on every CPU. On aarch64 with `neon` and `aes` outside Miri the rounds are AES instructions; every other build runs the table rounds of [`Cipher::table_rounds`], whose time depends on the key and on the block.
//! - While both keys stay secret the tag is a pseudorandom function of the MAC input up to the chance that two inputs share a hash, the argument of AES-GCM-SIV's tag at one fixed nonce (Gueron and Lindell, *GCM-SIV: Full Nonce Misuse-Resistant Authenticated Encryption at Under One Cycle per Byte*, 2015): over `q` tags of one key, each over at most `b` blocks, that chance is at most `q^2 * b / 2^129`. HMAC's bound has no such term, so a ring that tags this way bounds the frames of one key epoch. A holder of the peer's key builds two inputs of one tag by solving one linear equation over the hash key's powers, where two inputs of one truncated HMAC tag cost it about `2^64` hashes: a place that reads tag equality as frame equality against the key's own holder needs a second, unsent key, as the owner's digest of a consumed PUT fragment has.
//! - Tagging allocates nothing and keeps nothing between calls: a tag's cost is the hash of thirteen blocks, one more hash over the covered body where there is one, and fourteen rounds.

use sha2::block_api::compress256;

use super::auth::{
    Keyed, SUFFIX_LEN, TAG_LEN, digest_bytes, keyed, last_block, outer_block, padded,
};
use super::data_hash::DataHash;
use super::frame::{AUTHENTICATED_LEN, MacInput};

/// Bytes of an AES block, of a POLYVAL block and of the hash key.
const BLOCK: usize = 16;

/// Bytes of the cipher key.
const CIPHER_KEY_LEN: usize = 32;

/// Round keys of AES-256: one ahead of the first round and one for each of the fourteen rounds.
const ROUND_KEYS: usize = 15;

/// Header bytes that follow the domain block in every layout of the fixed bytes.
const LEAD_LEN: usize = 112;

/// The fixed bytes of every hash input, zero-padded where the layout holds 180.
const FIXED_LEN: usize = BLOCK + AUTHENTICATED_LEN;

/// The fixed bytes of an input with no covered body: the domain block, the lead and the suffix.
const SHORT_LEN: usize = BLOCK + LEAD_LEN + SUFFIX_LEN;
const _: () = assert!(FIXED_LEN == 192 && SHORT_LEN == 180 && FIXED_LEN.is_multiple_of(BLOCK));

/// The label whose HMAC under a peer's key is the cipher key: the frame magic, then `TC` at the version offset, which reads as version `0x5443`.
pub(super) const CIPHER_LABEL: &[u8; BLOCK] = b"IMGNET01TCIPHER ";

/// The label whose HMAC under a peer's key opens with the hash key: the frame magic, then `TH` at the version offset, which reads as version `0x5448`.
pub(super) const HASH_LABEL: &[u8; BLOCK] = b"IMGNET01THASH   ";

/// The AES S-box (FIPS 197, figure 7), computed from its definition: the multiplicative inverse in GF(2^8) modulo x^8 + x^4 + x^3 + x + 1, then the affine map.
const SBOX: [u8; 256] = {
    let mut table = [0; 256];
    // `p` walks the nonzero field elements as powers of 3, and `q` is its inverse, the same power of 3's inverse.
    let (mut p, mut q) = (1u8, 1u8);
    loop {
        p = p ^ (p << 1) ^ (if p & 0x80 != 0 { 0x1B } else { 0 });
        q ^= q << 1;
        q ^= q << 2;
        q ^= q << 4;
        if q & 0x80 != 0 {
            q ^= 0x09;
        }
        let mapped = q ^ q.rotate_left(1) ^ q.rotate_left(2) ^ q.rotate_left(3) ^ q.rotate_left(4);
        table[p as usize] = mapped ^ 0x63;
        if p == 1 {
            break;
        }
    }
    table[0] = 0x63;
    table
};

/// AES-256 encryption of single blocks under one key, as its fifteen round keys.
pub(super) struct Cipher {
    round_keys: [[u8; BLOCK]; ROUND_KEYS],
    /// Whether the rounds run as AES instructions: runtime detection reported every CPU feature the instruction rounds enable. A build without the instruction rounds holds no such field and runs the table rounds.
    #[cfg(all(target_arch = "aarch64", target_endian = "little", not(miri)))]
    pub(super) instructions: bool,
}

impl Cipher {
    /// The key expansion of FIPS 197, section 5.2, for a 256-bit key: eight key words, then each later word from the word before it, substituted and rotated at each eighth word and substituted at each fourth between, and the word eight before.
    pub(super) fn new(key: &[u8; CIPHER_KEY_LEN]) -> Self {
        let mut words = [[0u8; 4]; 4 * ROUND_KEYS];
        for (word, bytes) in words.iter_mut().zip(key.as_chunks::<4>().0) {
            *word = *bytes;
        }
        let mut constant = 1u8;
        for at in 8..words.len() {
            let mut next = words[at - 1];
            if at % 8 == 0 {
                next = [next[1], next[2], next[3], next[0]].map(|byte| SBOX[usize::from(byte)]);
                next[0] ^= constant;
                constant = (constant << 1) ^ (if constant & 0x80 != 0 { 0x1B } else { 0 });
            } else if at % 8 == 4 {
                next = next.map(|byte| SBOX[usize::from(byte)]);
            }
            for (byte, before) in next.iter_mut().zip(words[at - 8]) {
                *byte ^= before;
            }
            words[at] = next;
        }
        let mut round_keys = [[0; BLOCK]; ROUND_KEYS];
        for (round, four) in round_keys.iter_mut().zip(words.as_chunks::<4>().0) {
            for (column, word) in round.as_chunks_mut::<4>().0.iter_mut().zip(four) {
                *column = *word;
            }
        }
        Self {
            round_keys,
            #[cfg(all(target_arch = "aarch64", target_endian = "little", not(miri)))]
            instructions: instructions::detected(),
        }
    }

    /// The encryption of each of `blocks`, in place.
    #[inline]
    pub(super) fn encrypt<const N: usize>(&self, blocks: &mut [[u8; BLOCK]; N]) {
        #[cfg(all(target_arch = "aarch64", target_endian = "little", not(miri)))]
        if self.instructions {
            // SAFETY: `instructions` is true only where runtime detection reported every CPU feature `encrypt` enables.
            unsafe { instructions::encrypt(&self.round_keys, blocks) };
            return;
        }
        for block in blocks {
            *block = self.table_rounds(*block);
        }
    }

    /// The cipher of FIPS 197, section 5.1, over the S-box table: the first round key, thirteen rounds of substitution, row shift, column mix and round key, and a last round without the column mix. A table read's address is a byte of the state, so the time of a call depends on the key and on `block`.
    pub(super) fn table_rounds(&self, block: [u8; BLOCK]) -> [u8; BLOCK] {
        let mut state = block;
        add(&mut state, &self.round_keys[0]);
        for round in 1..ROUND_KEYS {
            let mut shifted = [0; BLOCK];
            // Byte `4 c + r` is row `r` of column `c`; row `r` moves `r` columns to the left.
            for (at, byte) in shifted.iter_mut().enumerate() {
                *byte = SBOX[usize::from(state[(at + 4 * (at % 4)) % BLOCK])];
            }
            if round < ROUND_KEYS - 1 {
                for column in shifted.as_chunks_mut::<4>().0 {
                    let [a, b, c, d] = *column;
                    let all = a ^ b ^ c ^ d;
                    *column = [
                        a ^ all ^ doubled(a ^ b),
                        b ^ all ^ doubled(b ^ c),
                        c ^ all ^ doubled(c ^ d),
                        d ^ all ^ doubled(d ^ a),
                    ];
                }
            }
            state = shifted;
            add(&mut state, &self.round_keys[round]);
        }
        state
    }
}

/// `state` with `key` added in GF(2).
#[inline(always)]
fn add(state: &mut [u8; BLOCK], key: &[u8; BLOCK]) {
    *state = (u128::from_ne_bytes(*state) ^ u128::from_ne_bytes(*key)).to_ne_bytes();
}

/// `byte` times x in GF(2^8) modulo x^8 + x^4 + x^3 + x + 1.
#[inline(always)]
const fn doubled(byte: u8) -> u8 {
    (byte << 1) ^ (if byte & 0x80 != 0 { 0x1B } else { 0 })
}

/// The rounds as aarch64 AES instructions.
#[cfg(all(target_arch = "aarch64", target_endian = "little", not(miri)))]
mod instructions {
    use std::arch::aarch64::{uint8x16_t, vaeseq_u8, vaesmcq_u8, veorq_u8, vld1q_u8, vst1q_u8};

    use super::{BLOCK, ROUND_KEYS};

    /// Whether the CPU reports every feature [`encrypt`] enables.
    pub(super) fn detected() -> bool {
        std::arch::is_aarch64_feature_detected!("neon")
            && std::arch::is_aarch64_feature_detected!("aes")
    }

    /// The AES-256 encryption of each of `blocks` under `round_keys`, in place, the blocks' rounds side by side: `AESE` adds a round key, shifts the rows and substitutes, `AESMC` mixes the columns of every round but the last, and the last round key is added alone.
    #[target_feature(enable = "neon,aes")]
    pub(super) fn encrypt<const N: usize>(
        round_keys: &[[u8; BLOCK]; ROUND_KEYS],
        blocks: &mut [[u8; BLOCK]; N],
    ) {
        // SAFETY: each load reads the 16 bytes of one array.
        let key = |at: usize| -> uint8x16_t { unsafe { vld1q_u8(round_keys[at].as_ptr()) } };
        // SAFETY: each load reads the 16 bytes of one block.
        let mut states = blocks
            .each_ref()
            .map(|block| unsafe { vld1q_u8(block.as_ptr()) });
        for round in 0..ROUND_KEYS - 2 {
            let round_key = key(round);
            states = states.map(|state| vaesmcq_u8(vaeseq_u8(state, round_key)));
        }
        let (before_last, last) = (key(ROUND_KEYS - 2), key(ROUND_KEYS - 1));
        for (block, state) in blocks.iter_mut().zip(states) {
            let sealed = veorq_u8(vaeseq_u8(state, before_last), last);
            // SAFETY: the store writes the 16 bytes of one block.
            unsafe { vst1q_u8(block.as_mut_ptr(), sealed) };
        }
    }
}

/// The HMAC-SHA256 (RFC 2104) of the 16-byte `label` under the key whose pad states `keyed` holds: one inner block of the label and its padding, then the outer block.
pub(super) fn derived(keyed: &Keyed, label: &[u8; BLOCK]) -> [u8; 32] {
    let mut block = padded(BLOCK, BLOCK);
    block[..BLOCK].copy_from_slice(label);
    let mut inner = keyed.inner;
    compress256(&mut inner, &[block]);
    let mut outer = keyed.outer;
    compress256(&mut outer, &[outer_block(&inner)]);
    digest_bytes(&outer)
}

/// One peer key's frame tags: the hash key as a keyed POLYVAL and the cipher key as its round keys.
///
/// The type has no `Debug`, so diagnostics carry neither key.
pub struct CipherTags {
    hash: DataHash,
    cipher: Cipher,
}

impl CipherTags {
    /// The tags of the peer key `key`, a key of at most one SHA-256 block.
    ///
    /// # Panics
    ///
    /// If `key` is longer than 64 bytes.
    pub fn new(key: &[u8]) -> Self {
        let keyed = keyed(key);
        let hash_key = derived(&keyed, HASH_LABEL);
        let (hash_key, _) = hash_key.split_first_chunk().expect("32 bytes hold 16");
        Self {
            hash: DataHash::new(*hash_key),
            cipher: Cipher::new(&derived(&keyed, CIPHER_LABEL)),
        }
    }

    /// The tag of `input`.
    #[inline]
    pub fn tag(&self, input: &MacInput<'_>) -> [u8; TAG_LEN] {
        let [tag] = self.tags([input]);
        tag
    }

    /// The tag of each of `inputs`, each equal to its [`tag`](Self::tag): every input's hash first, then the cipher over the hashes together, so the inputs' rounds overlap.
    #[inline]
    pub fn tags<const N: usize>(&self, inputs: [&MacInput<'_>; N]) -> [[u8; TAG_LEN]; N] {
        let mut blocks = inputs.map(|input| self.hashed(input));
        self.cipher.encrypt(&mut blocks);
        blocks
    }

    /// The POLYVAL of `input`'s covered body, fixed bytes and length block.
    ///
    /// The fixed bytes and the length block are one run of thirteen blocks. A covered body is hashed ahead of them from a zero accumulator, and its sum joins the run's first block: POLYVAL adds the accumulator to each block before it multiplies, so the run with that sum added to its first block ends where the body followed by the run ends.
    #[inline]
    fn hashed(&self, input: &MacInput<'_>) -> [u8; BLOCK] {
        let mut run = [0; FIXED_LEN + BLOCK];
        run[..BLOCK].copy_from_slice(&input.domain());
        run[BLOCK..BLOCK + LEAD_LEN].copy_from_slice(&input.header[..LEAD_LEN]);
        let (fixed, body) = match last_block(input) {
            Some(last) => {
                run[BLOCK + LEAD_LEN..SHORT_LEN].copy_from_slice(&last[..SUFFIX_LEN]);
                (SHORT_LEN, 0)
            }
            None => {
                run[BLOCK + LEAD_LEN..FIXED_LEN].copy_from_slice(&input.header[LEAD_LEN..]);
                (FIXED_LEN, input.body_len())
            }
        };
        run[FIXED_LEN..FIXED_LEN + 8].copy_from_slice(&(8 * body as u64).to_le_bytes());
        run[FIXED_LEN + 8..].copy_from_slice(&(8 * fixed as u64).to_le_bytes());
        if body > 0 {
            let sum = self.hash.digest(input.body);
            for (byte, sum) in run.iter_mut().zip(sum) {
                *byte ^= sum;
            }
        }
        self.hash.digest([&run, &[]])
    }
}
