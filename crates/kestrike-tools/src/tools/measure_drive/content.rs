//! An object's content. For key `k` it is the byte stream whose word `j`, eight bytes in little
//! endian, is `splitmix(splitmix(k) + j)` with wrapping addition: the metadata is the stream's first
//! bytes and the body the bytes behind them.

/// The first output of a SplitMix64 generator whose state starts at `state` (Steele, Lea and Flood,
/// *Fast Splittable Pseudorandom Number Generators*, OOPSLA 2014).
fn splitmix(state: u64) -> u64 {
    let mut z = state.wrapping_add(0x9E37_79B9_7F4A_7C15);
    z = (z ^ (z >> 30)).wrapping_mul(0xBF58_476D_1CE4_E5B9);
    z = (z ^ (z >> 27)).wrapping_mul(0x94D0_49BB_1331_11EB);
    z ^ (z >> 31)
}

/// The bytes the generator hands the buffer at once: 32 words of the stream.
const BLOCK_BYTES: usize = 256;

// A block is cut into words of eight bytes with no rest.
const _: () = assert!(BLOCK_BYTES.is_multiple_of(8));

/// Replaces `out` with the first `bytes` bytes of the stream of `key`. A buffer whose capacity is
/// short of those bytes' words of eight bytes is grown to exactly the words, and a buffer that
/// holds them is used as it stands.
///
/// The words are written into an array a block of 32 at a time and handed to the buffer block by
/// block, the last block cut at the last word the bytes reach: the buffer's length moves once a
/// block, and no capacity is checked between a block's words. The driver generates a fill's
/// content, and the content of a hit that its comparison buffer does not hold already, between
/// two client turns, so this loop stands inside every request in flight across it.
///
/// # Panics
///
/// Where `bytes`, rounded up to whole words of eight bytes, is above `isize::MAX`, the largest
/// signed size: the reservation then asks for more than a buffer holds and panics with
/// `capacity overflow`, in every build. A size above that bound whose rounding still fits the
/// address width dies there as one whose rounding passes it does, which is reserved as the
/// largest size the width holds. No plan the driver reads holds a class of either size.
pub(super) fn fill(out: &mut Vec<u8>, key: u64, bytes: usize) {
    let first = splitmix(key);
    let whole = bytes.checked_next_multiple_of(8).unwrap_or(usize::MAX);
    out.clear();
    out.reserve_exact(whole);
    let mut block = [0u8; BLOCK_BYTES];
    let mut word = 0u64;
    while out.len() < whole {
        for chunk in block.as_chunks_mut::<8>().0 {
            *chunk = splitmix(first.wrapping_add(word)).to_le_bytes();
            word += 1;
        }
        let taken = BLOCK_BYTES.min(whole - out.len());
        out.extend_from_slice(&block[..taken]);
    }
    out.truncate(bytes);
}

/// The first offset at which `metadata` followed by `body` differs from `content`, the stream's
/// bytes with the metadata's ending at `split`. A missing and a surplus byte of either part are a
/// difference at the end of the shorter of the two, and a body is compared only behind a metadata
/// of the content's bytes and length.
pub(super) fn difference(
    content: &[u8],
    split: usize,
    metadata: &[u8],
    body: &[u8],
) -> Option<u64> {
    let part = |content: &[u8], returned: &[u8]| {
        let same = || content.iter().zip(returned).take_while(|(a, b)| a == b);
        (content != returned).then(|| same().count())
    };
    let (head, tail) = content.split_at(split);
    let at = part(head, metadata).or_else(|| part(tail, body).map(|at| split + at));
    at.map(|at| at as u64)
}
