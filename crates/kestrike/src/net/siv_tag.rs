//! A frame tag as one AES-256 block over a POLYVAL of the frame's MAC input: the tag AES-256-GCM-SIV (RFC 8452) computes for the frame, with the header's covered bytes and the domain block as the additional authenticated data.
//!
//! Invariants owned by this module:
//!
//! - [`SivKey::tag`] returns, for every [`MacInput`], the tag of RFC 8452's AES-256-GCM-SIV under the key-generating key and the nonce the [`SivKey`] was built from, over exactly the bytes [`KeyRing::tag`](super::KeyRing::tag) covers for that input. For a 180-byte MAC input, the layout of a kind other than DATA and PUT DATA with no covered body and of a DATA or PUT DATA kind with a 16-byte covered body, the additional authenticated data is the MAC input with its domain block moved from the front to the end, and the plaintext is empty. For every other MAC input the additional authenticated data is header bytes `[0, 176)` and then the domain block, and the plaintext is the covered body. The tag is the same value on every CPU.
//! - The POLYVAL input is RFC 8452's: the additional authenticated data and the plaintext, each zero-padded to whole 16-byte blocks, then the length block, their bit lengths as 64 bits little-endian each. The length block separates covered bodies that differ only in trailing zero bytes, and the two layouts from each other.
//! - [`SivKey::new`] derives the message authentication key and the message encryption key once, as RFC 8452 section 4 derives them from the key-generating key and the nonce. A tag then costs one POLYVAL pass and one AES-256 block for a 180-byte MAC input, whose thirteen blocks, the length block among them, are gathered on the stack. A longer MAC input takes at most five passes, each starting from the sum before it: one over the header and the domain block, at most three over the covered body's runs, whose blocks are read in place but for each run's first, and one over the length block; then one AES-256 block.
//! - The tag is a function of the key, the nonce and the MAC input alone, so equal inputs under one [`SivKey`] have equal tags, and a caller that needs replay protection takes it from the fields the MAC input covers. A tag computation allocates nothing and branches on no key or sum byte.
//! - The derived keys stay in the [`SivKey`], which has no `Debug`, so diagnostics carry none of them.

use aes::Aes256;
use aes::cipher::{Block, BlockCipherEncrypt, KeyInit};

use super::auth::{KEY_LEN, SUFFIX_LEN, TAG_LEN, last_block};
use super::data_hash::{DataHash, stream};
use super::frame::{AUTHENTICATED_LEN, MacInput};

/// Bytes of a POLYVAL block, an AES block, the domain block and the message authentication key.
const BLOCK: usize = 16;

/// Bytes of the nonce a [`SivKey`] derives its keys from.
pub const SIV_NONCE_LEN: usize = 12;

/// Header bytes a 180-byte MAC input holds ahead of its suffix: seven whole blocks.
const SHORT_HEADER: usize = 112;

/// Bytes of a MAC input whose header layout ends in the 52-byte suffix: the domain block, header bytes `[0, 112)` and the suffix.
const SHORT_LEN: usize = BLOCK + SHORT_HEADER + SUFFIX_LEN;

/// Blocks of a 180-byte MAC input's POLYVAL input: the input zero-padded to twelve blocks, then the length block.
const SHORT_BLOCKS: usize = SHORT_LEN.div_ceil(BLOCK) + 1;

/// Bytes of every other MAC input's additional authenticated data: header bytes `[0, 176)` and the domain block, twelve whole blocks.
const LONG_HEAD: usize = AUTHENTICATED_LEN + BLOCK;
const _: () = assert!(SHORT_LEN == 180 && SHORT_BLOCKS == 13 && LONG_HEAD.is_multiple_of(BLOCK));

/// Every bit of a POLYVAL sum that enters the cipher block, the sum read as a little-endian integer: all but the top bit of its last byte.
const KEPT: u128 = !(1 << 127);

/// One key-generating key and nonce as the two keys AES-256-GCM-SIV derives from them.
pub struct SivKey {
    /// POLYVAL under the message authentication key.
    hash: DataHash,
    /// AES-256 under the message encryption key.
    cipher: Aes256,
    /// The nonce, then four zero bytes, as a little-endian integer.
    nonce: u128,
}

impl SivKey {
    /// The keys RFC 8452 section 4 derives from `key` and `nonce`: block `i` of six is AES-256 under `key` of the counter `i`, 32 bits little-endian, then the nonce; the first eight bytes of blocks 0 and 1 are the message authentication key and those of blocks 2 to 5 the message encryption key.
    pub fn new(key: &[u8; KEY_LEN], nonce: [u8; SIV_NONCE_LEN]) -> Self {
        let generating = Aes256::new(key.into());
        let mut derived = [0; BLOCK + KEY_LEN];
        for (counter, half) in (0u32..).zip(derived.as_chunks_mut::<8>().0) {
            let mut block = [0; BLOCK];
            block[..4].copy_from_slice(&counter.to_le_bytes());
            block[4..].copy_from_slice(&nonce);
            let mut block = block.into();
            generating.encrypt_block(&mut block);
            half.copy_from_slice(&block[..8]);
        }
        let (authentication, encryption) = derived.split_at(BLOCK);
        let authentication: [u8; BLOCK] = authentication
            .try_into()
            .expect("the first sixteen derived bytes");
        let encryption: &[u8; KEY_LEN] = encryption.try_into().expect("the last 32 derived bytes");
        let mut padded = [0; BLOCK];
        padded[..SIV_NONCE_LEN].copy_from_slice(&nonce);
        Self {
            hash: DataHash::new(authentication),
            cipher: Aes256::new(encryption.into()),
            nonce: u128::from_le_bytes(padded),
        }
    }

    /// The tag of `input`: the POLYVAL of its additional authenticated data, its plaintext and their length block, with the nonce added and the top bit cleared, encrypted as one AES-256 block.
    pub fn tag(&self, input: &MacInput<'_>) -> [u8; TAG_LEN] {
        self.close(self.sum(input))
    }

    /// The tag of each of `inputs`, written to the same position of `tags`, each equal to its [`tag`](Self::tag): the POLYVAL sums one input at a time, then the AES-256 blocks of all the sums in one call of the cipher, where no block waits on another. `None`, with `tags` unchanged, for slices of different lengths.
    pub fn tags(&self, inputs: &[MacInput<'_>], tags: &mut [[u8; TAG_LEN]]) -> Option<()> {
        if inputs.len() != tags.len() {
            return None;
        }
        for (input, tag) in inputs.iter().zip(tags.iter_mut()) {
            *tag = self.sealed(self.sum(input));
        }
        self.cipher
            .encrypt_blocks(Block::<Aes256>::cast_slice_from_core_mut(tags));
        Some(())
    }

    /// The POLYVAL sum of `input`. A 180-byte MAC input is hashed in one pass from thirteen blocks gathered on the stack: header bytes `[0, 112)`, the suffix, the domain block, twelve zero bytes and the length block.
    fn sum(&self, input: &MacInput<'_>) -> [u8; BLOCK] {
        let Some(last) = last_block(input) else {
            return self.long(input);
        };
        let (head, _) = input.header[..SHORT_HEADER].as_chunks::<BLOCK>();
        let (words, crc) = last[..SUFFIX_LEN].as_chunks::<BLOCK>();
        let domain = input.domain();
        let mut joint = [0; BLOCK];
        joint[..crc.len()].copy_from_slice(crc);
        joint[crc.len()..].copy_from_slice(&domain[..BLOCK - crc.len()]);
        let mut end = [0; BLOCK];
        end[..crc.len()].copy_from_slice(&domain[BLOCK - crc.len()..]);
        let blocks: [[u8; BLOCK]; SHORT_BLOCKS] = [
            head[0],
            head[1],
            head[2],
            head[3],
            head[4],
            head[5],
            head[6],
            words[0],
            words[1],
            words[2],
            joint,
            end,
            length_block(SHORT_LEN, 0),
        ];
        self.hash.digest([blocks.as_flattened(), &[]])
    }

    /// The POLYVAL sum of an input whose covered body follows the whole header. Each pass after the first starts from the sum before it: POLYVAL's sum after a block is the product of the key with the block added to the sum before it (RFC 8452, section 3), so adding that sum into a run's first block continues the hash over the run. The body's last run ends the plaintext, and the pass over it zero-pads its last block.
    fn long(&self, input: &MacInput<'_>) -> [u8; BLOCK] {
        let mut sum = self.hash.digest([&input.header[..], &input.domain()]);
        let mut absorb = |run: &[u8]| {
            let (first, rest) = run.split_at(run.len().min(BLOCK));
            let mut block = sum;
            for (byte, run_byte) in block.iter_mut().zip(first) {
                *byte ^= run_byte;
            }
            sum = self.hash.digest([&block, rest]);
        };
        stream(input.body, &mut absorb);
        absorb(&length_block(LONG_HEAD, input.body_len()));
        sum
    }

    /// The block RFC 8452 encrypts for a POLYVAL sum: the nonce added into the sum's first twelve bytes, and the top bit of its last byte cleared.
    #[inline(always)]
    fn sealed(&self, sum: [u8; BLOCK]) -> [u8; BLOCK] {
        ((u128::from_le_bytes(sum) ^ self.nonce) & KEPT).to_le_bytes()
    }

    /// RFC 8452's last steps on the POLYVAL sum: the tag is the AES-256 encryption, under the message encryption key, of the sum's [`sealed`](Self::sealed) block.
    fn close(&self, sum: [u8; BLOCK]) -> [u8; TAG_LEN] {
        let mut block = self.sealed(sum).into();
        self.cipher.encrypt_block(&mut block);
        block.into()
    }
}

/// The length block of `data` bytes of additional authenticated data and `text` bytes of plaintext: their bit lengths as 64 bits little-endian each.
fn length_block(data: usize, text: usize) -> [u8; BLOCK] {
    let mut block = [0; BLOCK];
    block[..8].copy_from_slice(&(data as u64 * 8).to_le_bytes());
    block[8..].copy_from_slice(&(text as u64 * 8).to_le_bytes());
    block
}

#[cfg(test)]
#[path = "siv_tag_tests.rs"]
mod tests;
