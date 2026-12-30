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
/// content between two client turns, so this loop stands inside every request in flight across
/// it. `#[inline(never)]` keeps the loop in this function: the driver's loops call it and hold
/// no copy of it.
///
/// # Panics
///
/// Where `bytes`, rounded up to whole words of eight bytes, is above `isize::MAX`, the largest
/// signed size: the reservation then asks for more than a buffer holds and panics with
/// `capacity overflow`, in every build. A size above that bound whose rounding still fits the
/// address width dies there as one whose rounding passes it does, which is reserved as the
/// largest size the width holds. No plan the driver reads holds a class of either size.
#[inline(never)]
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

/// The words whose differences [`unlike`] gathers between two tests: 64 bytes of a returned
/// object.
const GROUP_WORDS: usize = 8;

/// The first offset at which `metadata` followed by `body` differs from the content of `key`:
/// the first `split` bytes of the key's stream as its metadata and the `rest` bytes behind them
/// as its body. A missing and a surplus byte of either part are a difference at the end of the
/// shorter of the two, and a body is compared only behind a metadata of the content's bytes and
/// length.
///
/// Each word of the stream is computed and compared with the returned bytes in one pass over
/// them, so a returned object that is the content is read once. The driver compares a hit
/// between two client turns, so this pass stands inside every request in flight across it.
pub(super) fn difference(
    key: u64,
    split: usize,
    rest: usize,
    metadata: &[u8],
    body: &[u8],
) -> Option<u64> {
    let first = splitmix(key);
    // The part of `len` bytes that begins at byte `from` of the stream, against what came back
    // for it.
    let part = |from: usize, len: usize, returned: &[u8]| {
        let shared = len.min(returned.len());
        let at = unlike(first, from, &returned[..shared]);
        at.or_else(|| (returned.len() != len).then_some(shared))
    };
    let at = part(0, split, metadata).or_else(|| part(split, rest, body).map(|at| split + at));
    at.map(|at| at as u64)
}

/// The first index at which `returned` differs from the bytes that begin at byte `from` of the
/// stream whose word `j` is `splitmix(first + j)`.
///
/// The bytes ahead of the stream's next whole word are compared with the last bytes of the word
/// they stand in. The whole words behind them are compared in groups of [`GROUP_WORDS`]: the
/// differences of a group's words are gathered into one word, so a group that is the content's
/// takes one test, and no word of it waits for another. From the first group that differs, and
/// behind the last whole group, [`one_by_one`] names the byte.
fn unlike(first: u64, from: usize, returned: &[u8]) -> Option<usize> {
    let word = |index: usize| splitmix(first.wrapping_add(index as u64));
    let (index, inside) = (from / 8, from % 8);
    let ahead = ((8 - inside) % 8).min(returned.len());
    let (head, whole) = returned.split_at(ahead);
    if let Some(at) = first_unlike(head, &word(index).to_le_bytes()[inside..]) {
        return Some(at);
    }
    let index = index + usize::from(inside != 0);
    let (groups, _) = whole.as_chunks::<8>().0.as_chunks::<GROUP_WORDS>();
    let mut same = 0;
    for group in groups {
        let mut gathered = 0;
        for (place, returned) in group.iter().enumerate() {
            gathered |= word(index + same + place) ^ u64::from_le_bytes(*returned);
        }
        if gathered != 0 {
            break;
        }
        same += GROUP_WORDS;
    }
    let at = one_by_one(first, index + same, &whole[same * 8..]);
    at.map(|at| ahead + same * 8 + at)
}

/// The first index at which `returned` differs from the bytes that begin at word `index` of the
/// stream of `first`, one word at a time. A word's lowest byte that differs is the first of its
/// bytes in little endian, and the bytes behind the last whole word are the next word's first.
fn one_by_one(first: u64, index: usize, returned: &[u8]) -> Option<usize> {
    let word = |place: usize| splitmix(first.wrapping_add((index + place) as u64));
    let (words, rest) = returned.as_chunks::<8>();
    for (place, returned) in words.iter().enumerate() {
        let differs = word(place) ^ u64::from_le_bytes(*returned);
        if differs != 0 {
            return Some(place * 8 + differs.trailing_zeros() as usize / 8);
        }
    }
    let at = first_unlike(rest, &word(words.len()).to_le_bytes());
    at.map(|at| words.len() * 8 + at)
}

/// The first index at which `returned` differs from the byte of `content` at that index, among
/// the indexes both hold.
fn first_unlike(returned: &[u8], content: &[u8]) -> Option<usize> {
    let differs = |(returned, content): (&u8, &u8)| returned != content;
    returned.iter().zip(content).position(differs)
}
