//! A frame tag as HMAC-SHA256 of a universal hash of the tag's input and the frame's nonce: a tag costs two SHA-256 compressions whatever its covered body holds.
//!
//! A [`HashedTag`] covers what a [`MacInput`] names: the owner endpoint, the direction, the header's first 176 bytes and the covered body. It hashes them in two levels under two POLYVAL keys (RFC 8452) and takes HMAC-SHA256 (RFC 2104) of the 16 bytes they give and the frame's nonce. That is UMAC's tag, a keyed function of a universal hash of the message and a nonce (Black, Halevi, Krawczyk, Krovetz and Rogaway, *UMAC: Fast and Secure Message Authentication*, CRYPTO 1999).
//!
//! Invariants owned by this module:
//!
//! - TAG-VALUE: [`HashedTag::tag`] returns the leftmost 16 bytes of HMAC-SHA256 under the peer's key of the 33 bytes `F` and `N`. `D` is the POLYVAL under the body key of the covered body, its two slices read as one stream zero-padded to whole 16-byte blocks. `T` is one block: the endpoint big-endian, the direction byte, three zero bytes and the covered body's length in bytes big-endian. `F` is the POLYVAL under the frame key of thirteen blocks: the header's 176 bytes, `D` and `T`. `N`, the nonce, is the header's sequence field, its epoch field and the direction byte. The value is the same on every CPU, and the call allocates nothing. [`HashedTag::tags`] writes that value for each of its inputs.
//! - INPUT-SEPARATION: two inputs that differ in endpoint, direction, header or body length give `F` two different messages of thirteen blocks, and two different bodies of one length give `D` two different streams of one block count. For keys the inputs do not depend on, POLYVAL maps two different messages of one block count to one value with chance at most that count over `2^128`, so two different inputs whose bodies hold at most `n` blocks share `F` with chance at most `(n + 13) / 2^128`.
//! - NONCE: two inputs that differ in sequence, epoch or direction give HMAC two different messages whatever their `F`. Among frames of which no two share all three, each tag is the HMAC of a message of its own, and another input under the nonce of one of them has that frame's HMAC message only where the two share `F`. The frames of one session and direction that take the session's next send sequence are such frames among themselves. A frame that carries another count in the sequence field, as a bootstrap frame carries its bootstrap sequence, can share all three with one of them, and two inputs that share all three share a tag where they share `F`.
//! - TWO-KEYS: the body key and the frame key are the two halves of one HMAC-SHA256 output. Each level is a polynomial in its own key: `D` in the body key with the body's blocks as coefficients, `F` in the frame key with the header's blocks, `D` and `T` as coefficients. A body block and a header block therefore multiply powers of different keys, and a change of a body block reaches `F` only through the coefficient `D`, whatever the header's blocks hold.
//! - KEY-SEPARATION: the two POLYVAL keys come from HMAC-SHA256 under the peer's key of a 52-byte message: [`HASH_KEY_LABEL`], the owner endpoint big-endian and the session's owner and client boot nonces. A tag's HMAC message holds 33 bytes and a [`KeyRing`](super::KeyRing)'s messages hold 192 bytes or more, so no message of one use is a message of another.
//! - The peer's pad states and both POLYVAL keys stay in the value and the computation; the type has no `Debug`, so diagnostics carry none of them.

use super::auth::{KEY_LEN, Keyed, TAG_LEN, digest_bytes, keyed, outer_block, padded};
use super::data_hash::DataHash;
use super::frame::{EPOCH_AT, MacInput, SEQUENCE_AT};
use super::sha_lanes::{self, BLOCK_LEN, Block, LANES, Lanes};

/// Bytes of a POLYVAL block and key.
const BLOCK: usize = 16;

/// The label that opens the derivation message of a session's two POLYVAL keys.
const HASH_KEY_LABEL: &[u8; 16] = b"IMGNET01TAG HASH";

/// Bytes of the derivation message: the label, the endpoint and the two boot nonces.
const DERIVATION_LEN: usize = 16 + 4 + 16 + 16;

/// Bytes of a tag's HMAC message: `F`, the sequence, the epoch and the direction.
const MESSAGE_LEN: usize = BLOCK + 8 + 8 + 1;

/// The tag function of one session under one peer key.
pub struct HashedTag {
    keyed: Keyed,
    body: DataHash,
    frame: DataHash,
    lanes: Lanes,
}

impl HashedTag {
    /// The tag function of owner `endpoint`'s session named by `nonces`, its owner and client boot nonces, under the peer key `key`.
    pub fn new(key: &[u8; KEY_LEN], endpoint: u32, (owner, client): ([u8; 16], [u8; 16])) -> Self {
        let keyed = keyed(key);
        let mut message = [0; DERIVATION_LEN];
        message[..16].copy_from_slice(HASH_KEY_LABEL);
        message[16..20].copy_from_slice(&endpoint.to_be_bytes());
        message[20..36].copy_from_slice(&owner);
        message[36..].copy_from_slice(&client);
        let derived = hmac(&keyed, &message);
        let (body, frame) = derived.split_at(BLOCK);
        let key_of = |half: &[u8]| {
            let mut key = [0; BLOCK];
            key.copy_from_slice(half);
            DataHash::new(key)
        };
        Self {
            keyed,
            body: key_of(body),
            frame: key_of(frame),
            lanes: Lanes::detect(),
        }
    }

    /// The tag of `input`, as TAG-VALUE states it.
    pub fn tag(&self, input: &MacInput<'_>) -> [u8; TAG_LEN] {
        let mut tag = [0; TAG_LEN];
        tag.copy_from_slice(&hmac(&self.keyed, &self.message(input))[..TAG_LEN]);
        tag
    }

    /// The tag of each of `inputs`, written to the same position of `tags`, each equal to its [`tag`](Self::tag). The inputs go four at a time, and the HMAC chains of a group compress their inner blocks in one pass and their outer blocks in another.
    ///
    /// # Panics
    ///
    /// If `inputs` and `tags` differ in length.
    pub fn tags(&self, inputs: &[MacInput<'_>], tags: &mut [[u8; TAG_LEN]]) {
        assert_eq!(inputs.len(), tags.len(), "one tag for each input");
        for (inputs, tags) in inputs.chunks(LANES).zip(tags.chunks_mut(LANES)) {
            let chains = inputs.len();
            let mut blocks = [[padded(MESSAGE_LEN, MESSAGE_LEN)]; LANES];
            for (block, input) in blocks.iter_mut().zip(inputs) {
                block[0][..MESSAGE_LEN].copy_from_slice(&self.message(input));
            }
            let mut inner = [self.keyed.inner; LANES];
            let runs = blocks.each_ref().map(|block| &block[..]);
            self.lanes.each(&mut inner[..chains], &runs[..chains]);
            let blocks: [[Block; 1]; LANES] = inner.map(|state| [outer_block(&state)]);
            let mut outer = [self.keyed.outer; LANES];
            let runs = blocks.each_ref().map(|block| &block[..]);
            self.lanes.each(&mut outer[..chains], &runs[..chains]);
            for (tag, state) in tags.iter_mut().zip(&outer) {
                tag.copy_from_slice(&digest_bytes(state)[..TAG_LEN]);
            }
        }
    }

    /// The HMAC message of `input`'s tag: TAG-VALUE's `F` and `N`.
    fn message(&self, input: &MacInput<'_>) -> [u8; MESSAGE_LEN] {
        let mut tail = [0; 2 * BLOCK];
        tail[..BLOCK].copy_from_slice(&self.body.digest(input.body));
        tail[BLOCK..BLOCK + 4].copy_from_slice(&input.endpoint.to_be_bytes());
        tail[BLOCK + 4] = input.direction as u8;
        tail[BLOCK + 8..].copy_from_slice(&(input.body_len() as u64).to_be_bytes());
        let mut message = [0; MESSAGE_LEN];
        message[..BLOCK].copy_from_slice(&self.frame.digest([&input.header[..], &tail[..]]));
        message[BLOCK..BLOCK + 8].copy_from_slice(&input.header[SEQUENCE_AT..SEQUENCE_AT + 8]);
        message[BLOCK + 8..BLOCK + 16].copy_from_slice(&input.header[EPOCH_AT..EPOCH_AT + 8]);
        message[BLOCK + 16] = input.direction as u8;
        message
    }
}

/// HMAC-SHA256 under `keyed`'s key of a message that fits one block with its padding: one compression from each pad state.
fn hmac<const N: usize>(keyed: &Keyed, message: &[u8; N]) -> [u8; 32] {
    const {
        assert!(
            N + 9 <= BLOCK_LEN,
            "the message and its padding fit one block"
        )
    };
    let mut block = padded(N, N);
    block[..N].copy_from_slice(message);
    let mut inner = keyed.inner;
    sha_lanes::lone(&mut inner, &[block]);
    let mut outer = keyed.outer;
    sha_lanes::lone(&mut outer, &[outer_block(&inner)]);
    digest_bytes(&outer)
}
