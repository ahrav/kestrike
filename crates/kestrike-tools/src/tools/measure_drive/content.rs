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

/// Replaces `out` with the first `bytes` bytes of the stream of `key`. A buffer whose capacity is
/// short of those bytes' words of eight bytes is grown to exactly the words, and a buffer that
/// holds them is used as it stands.
pub(super) fn fill(out: &mut Vec<u8>, key: u64, bytes: usize) {
    let first = splitmix(key);
    out.clear();
    out.reserve_exact(bytes.next_multiple_of(8));
    let mut word = 0;
    while out.len() < bytes {
        out.extend_from_slice(&splitmix(first.wrapping_add(word)).to_le_bytes());
        word += 1;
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
