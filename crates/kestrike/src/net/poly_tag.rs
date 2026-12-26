//! A frame tag as a polynomial MAC: the POLYVAL (RFC 8452) of a frame's MAC input under a hash key, encrypted as one AES-128 block (FIPS 197) under a block key.
//!
//! The construction is the universal-hash MAC of Wegman and Carter (*New Hash Functions and Their Use in Authentication and Set Equality*, 1981) with a block cipher in the place of the one-time pad, the form AES-GCM-SIV (RFC 8452) gives its tag: two inputs take one tag only where their POLYVALs collide, and the cipher hides each POLYVAL from a peer without the key. A tag costs one pass of carry-less multiplies over fourteen blocks and ten cipher rounds, and no step of one tag waits on another tag's.
//!
//! Invariants owned by this module:
//!
//! - INPUT-FIXES-THE-FRAME: [`PolyKey::tag`] hashes fourteen 16-byte blocks: the input's domain block, the 176 authenticated header bytes, the covered body's 16-byte stand-in and the covered body's length as a little-endian `u64` with eight zero bytes. The stand-in is zeros for an empty covered body, the body digest itself where the input's suffix is a digest, and for every other body the POLYVAL of its two slices, read as one stream zero-padded to whole blocks, under a second hash key. Two inputs with one block string have the same endpoint, direction, session epoch, header bytes, covered length and stand-in.
//! - THREE-SUBKEYS: the two hash keys and the block key are the leftmost 16 bytes of HMAC-SHA256 (RFC 2104) under the caller's key over three distinct 16-byte labels, so each subkey is a separate output of the keyed hash.
//! - Tagging allocates nothing and returns the same tag on every CPU.
//! - A key's subkeys stay in the [`PolyKey`] and the computation; the type has no `Debug`, so diagnostics carry none of them.
//!
//! What the construction does not give: a holder of the key can build two inputs with one tag, since the hash is linear in its blocks, where HMAC-SHA256 leaves a holder a birthday search over the tag. Two given inputs share a frame hash with chance at most 14 in 2^128, and two given bodies of at most `n` blocks share a body hash with chance at most `n` in 2^128, so `q` tags under one key hold a colliding pair with chance at most `q^2 (14 + n) / 2^129`.

use sha2::block_api::compress256;

use super::auth::{Keyed, TAG_LEN, digest_bytes, keyed, outer_block};
use super::block_cipher::{BLOCK, BlockKey};
use super::data_hash::DataHash;
use super::frame::{AUTHENTICATED_LEN, MacInput, Suffix};

/// Bytes [`PolyKey::tag`] hashes: the domain block, the authenticated header, the covered body's stand-in and its length block.
const INPUT_LEN: usize = BLOCK + AUTHENTICATED_LEN + BLOCK + BLOCK;

/// The label of the key that hashes a frame's fourteen blocks.
const FRAMES_LABEL: [u8; BLOCK] = *b"poly-tag frames\0";
/// The label of the key that hashes a covered body.
const BODIES_LABEL: [u8; BLOCK] = *b"poly-tag bodies\0";
/// The label of the block key.
const BLOCK_LABEL: [u8; BLOCK] = *b"poly-tag block\0\0";

const _: () = assert!(INPUT_LEN == 14 * BLOCK && TAG_LEN == BLOCK);

/// A peer key's three subkeys: the hash of a frame's blocks, the hash of a covered body and the block cipher.
pub struct PolyKey {
    frames: DataHash,
    bodies: DataHash,
    block: BlockKey,
}

impl PolyKey {
    /// The subkeys of `key`.
    ///
    /// # Panics
    ///
    /// If `key` is longer than one SHA-256 block, 64 bytes.
    pub fn derive(key: &[u8]) -> Self {
        let keyed = keyed(key);
        Self {
            frames: DataHash::new(subkey(&keyed, &FRAMES_LABEL)),
            bodies: DataHash::new(subkey(&keyed, &BODIES_LABEL)),
            block: BlockKey::new(subkey(&keyed, &BLOCK_LABEL)),
        }
    }

    /// The subkeys of `key` on the portable hash and cipher, whatever the CPU.
    #[cfg(test)]
    pub(super) fn portable(key: &[u8]) -> Self {
        let keyed = keyed(key);
        Self {
            frames: DataHash::portable(subkey(&keyed, &FRAMES_LABEL)),
            bodies: DataHash::portable(subkey(&keyed, &BODIES_LABEL)),
            block: BlockKey::portable(subkey(&keyed, &BLOCK_LABEL)),
        }
    }

    /// The tag of `input`: the block cipher of the POLYVAL of its fourteen blocks (INPUT-FIXES-THE-FRAME).
    #[inline]
    pub fn tag(&self, input: &MacInput<'_>) -> [u8; TAG_LEN] {
        let covered = input.body_len();
        let stand_in = match input.suffix() {
            Suffix::Header => [0; BLOCK],
            Suffix::Digest(digest) => digest,
            Suffix::Body => self.bodies.digest(input.body),
        };
        let mut blocks = [0; INPUT_LEN];
        let (domain, rest) = blocks.split_at_mut(BLOCK);
        let (header, rest) = rest.split_at_mut(AUTHENTICATED_LEN);
        let (body, length) = rest.split_at_mut(BLOCK);
        domain.copy_from_slice(&input.domain());
        header.copy_from_slice(input.header);
        body.copy_from_slice(&stand_in);
        length[..8].copy_from_slice(&(covered as u64).to_le_bytes());
        self.block.encrypt(self.frames.digest([&blocks, &[]]))
    }
}

/// The leftmost 16 bytes of HMAC-SHA256 over `label` under the key whose pad states are `keyed`: the inner hash ends in one block, the label with its padding and the bit length of the pad block and the label.
fn subkey(keyed: &Keyed, label: &[u8; BLOCK]) -> [u8; BLOCK] {
    let mut block = [0; 64];
    block[..BLOCK].copy_from_slice(label);
    block[BLOCK] = 0x80;
    block[56..].copy_from_slice(&(8 * (64 + BLOCK as u64)).to_be_bytes());
    let mut inner = keyed.inner;
    compress256(&mut inner, &[block]);
    let mut outer = keyed.outer;
    compress256(&mut outer, &[outer_block(&inner)]);
    let mut subkey = [0; BLOCK];
    subkey.copy_from_slice(&digest_bytes(&outer)[..BLOCK]);
    subkey
}
