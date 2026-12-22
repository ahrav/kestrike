//! The pattern's byte stream. Every byte of the stream is the complement of the exclusive or of the bytes 248 and 224 places ahead of it, so each bit lane of the stream's eight-byte words is the complement of a sequence of the thirty-one stage shift register with the trinomial `x^31 + x^28 + 1`, the register of the `2^31 - 1` test sequence of ITU-T O.150. A lane whose thirty-one seed bits are not all one repeats after `2^31 - 1` words and no sooner, which is 16 GiB of stream less eight bytes, and no stream is all zeros.
//!
//! The 248 bytes ahead of the stream's first byte are thirty-one seed words, which are no part of the stream: word `k` is the pattern's draw times `x^k` in GF(2^64), taken modulo `x^64 + x^4 + x^3 + x + 1`. Every word of the stream is then the exclusive or of two terms: the draw times a polynomial in `x` of degree 30 or less, which the rule's place alone gives and which is never zero, and a word that the place alone gives. A product by an element other than zero is one-to-one, so two streams of different draws differ at every word.
//!
//! [`Stream::matches`] holds a piece to that rule from the piece's own bytes and the 248 bytes of the stream ahead of it, which the stream keeps whatever earlier pieces held, and generates nothing where the piece matches. A piece that keeps the rule at each of its bytes is the stream's next bytes, and no other piece keeps it: the first byte at which a piece differs from the stream has only the stream's bytes ahead of it, so it breaks the rule there.

/// The count of bytes ahead of a byte that the byte is a function of: thirty-one words.
const REACH: usize = 248;
/// The distance to the nearer of a byte's two terms: twenty-eight words.
const TAP: usize = 224;

pub(crate) struct Stream {
    /// The `REACH` bytes ahead of the stream's next byte, which at its start are the seed's words.
    behind: [u8; REACH],
}

impl Stream {
    /// The stream of the pattern whose draw is `draw`.
    pub(crate) fn new(draw: u64) -> Self {
        let mut behind = [0; REACH];
        let mut word = draw;
        for seed in behind.as_chunks_mut::<8>().0 {
            *seed = word.to_le_bytes();
            // The word times `x`: a shift, less the modulus where the shift passes bit 63.
            word = (word << 1) ^ (0x1b * (word >> 63));
        }
        Self { behind }
    }

    /// `matches` reports whether `bytes` are the stream's next bytes, without allocating, and passes exactly `bytes.len()` stream bytes on either result.
    pub(crate) fn matches(&mut self, bytes: &[u8]) -> bool {
        let head = bytes.len().min(REACH);
        let mut joint = [0; 2 * REACH];
        joint[..REACH].copy_from_slice(&self.behind);
        joint[REACH..REACH + head].copy_from_slice(&bytes[..head]);
        let joint = &joint[..REACH + head];
        let equal = follows(joint) && follows(bytes);
        if !equal {
            // The stream goes on from its own bytes, which `make` passes here, and not from the refused piece's.
            let mut passed = [0; 4 * REACH];
            let mut left = bytes.len();
            while left > 0 {
                let count = left.min(passed.len());
                self.make(&mut passed[..count]);
                left -= count;
            }
        } else if let Some(last) = bytes.last_chunk::<REACH>() {
            self.behind = *last;
        } else {
            self.behind.copy_from_slice(&joint[head..]);
        }
        equal
    }

    /// `make` writes the stream's next `bytes.len()` bytes into `bytes`.
    pub(crate) fn make(&mut self, bytes: &mut [u8]) {
        let head = bytes.len().min(REACH);
        let mut joint = [0; 2 * REACH];
        joint[..REACH].copy_from_slice(&self.behind);
        let joint = &mut joint[..REACH + head];
        extend(joint, REACH);
        bytes[..head].copy_from_slice(&joint[REACH..]);
        extend(bytes, head);
        match bytes.last_chunk::<REACH>() {
            Some(last) => self.behind = *last,
            None => self.behind.copy_from_slice(&joint[head..]),
        }
    }
}

/// `extend` writes `bytes[from..]` from the bytes ahead of each. `from` is `REACH` or more, or `bytes.len()`. A step writes at most `TAP` bytes, so it reads no byte it writes.
fn extend(bytes: &mut [u8], from: usize) {
    let mut at = from;
    while at < bytes.len() {
        let (made, rest) = bytes.split_at_mut(at);
        let count = rest.len().min(TAP);
        let (far, near) = (&made[at - REACH..], &made[at - TAP..]);
        for ((byte, far), near) in rest[..count].iter_mut().zip(far).zip(near) {
            *byte = !(far ^ near);
        }
        at += count;
    }
}

/// Whether each byte of `bytes` behind its first `REACH` is the complement of the exclusive or of the bytes `REACH` and `TAP` places ahead of it.
fn follows(bytes: &[u8]) -> bool {
    let Some(count) = bytes.len().checked_sub(REACH) else {
        return true;
    };
    let (far, far_rest) = bytes[..count].as_chunks::<8>();
    let (near, near_rest) = bytes[REACH - TAP..][..count].as_chunks::<8>();
    let (now, now_rest) = bytes[REACH..].as_chunks::<8>();
    let mut different = 0;
    for ((far, near), now) in far.iter().zip(near).zip(now) {
        different |=
            !(u64::from_le_bytes(*far) ^ u64::from_le_bytes(*near) ^ u64::from_le_bytes(*now));
    }
    let mut rest = 0;
    for ((far, near), now) in far_rest.iter().zip(near_rest).zip(now_rest) {
        rest |= !(far ^ near ^ now);
    }
    different == 0 && rest == 0
}
