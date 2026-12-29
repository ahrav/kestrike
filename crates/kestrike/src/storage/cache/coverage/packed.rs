//! The packed form of a coverage page's entry bytes: each entry as a prefix of its key, then its interval's low
//! bound and span as base-128 words, in the page's order. No program writes a page in this form.
//!
//! - Layout: a packed entry is the key's first [`KeyLen`] bytes, the low bound, then the span `high - low`. A word
//!   holds seven bits a byte, the least significant group first, with the top bit set on every byte but its last,
//!   in the fewest bytes that hold its value: one byte below 128 and ten from `2^63`. The purge `1..=v` of a key
//!   therefore takes the key's bytes and two more while `v` is at most 128, and no entry takes more than the key's
//!   bytes and twenty.
//! - ONE-FORM: [`pack`] and [`unpack`] are inverse. `pack` takes entry bytes in the layout
//!   [`ENTRY_LEN`](super::ENTRY_LEN) states whose every key is [`named`] under the key length and whose every
//!   interval has `low <= high`, and refuses any other. `unpack` refuses an entry cut short, a word in more bytes
//!   than its value needs, a word above `u64::MAX` and a span that passes `u64::MAX`, so one packed string stands
//!   for one string of entries and equal pages pack to equal bytes.
//! - PREFIX-SUPERSET: [`named`] maps a key to the key that stands for every key of its prefix, and keeps the eight
//!   bytes that choose the key's page. Pages merged from the names of purged keys block each version that pages
//!   merged from the keys themselves block by an interval or a hull, and the same versions of every other key of
//!   that prefix beside them. The wider set refuses a put or reads a key missing, as a hull and a saturated page
//!   do; it admits no version that an INVALIDATE covered. Keys that are digests share a prefix of `n` bytes with a
//!   chance of `2^-8n` a pair.

use super::ENTRY_LEN;

/// The key bytes a packed entry keeps, from the 8 that choose the key's page to the whole 32.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) struct KeyLen(u8);

impl KeyLen {
    /// The eight bytes `page_of` reads: every key of one name lies on one page.
    pub(crate) const HEAD: Self = Self(8);
    /// The whole key: [`named`] changes no key, and the bounds alone pack shorter.
    pub(crate) const WHOLE: Self = Self(32);

    /// A key length of `bytes`, or `None` outside 8 to 32.
    pub(crate) const fn new(bytes: usize) -> Option<Self> {
        if 8 <= bytes && bytes <= 32 {
            Some(Self(bytes as u8))
        } else {
            None
        }
    }

    pub(crate) const fn get(self) -> usize {
        self.0 as usize
    }
}

/// The key that stands for every key of `key`'s first `key_len` bytes: those bytes, then zeros.
pub(crate) fn named(key: &[u8; 32], key_len: KeyLen) -> [u8; 32] {
    let mut name = [0; 32];
    name[..key_len.get()].copy_from_slice(&key[..key_len.get()]);
    name
}

/// The most bytes of one word: nine groups of seven bits and bit 63.
const WORD_MOST: usize = 10;

/// The bytes of `value`'s word.
fn word_len(value: u64) -> usize {
    (64 - (value | 1).leading_zeros() as usize).div_ceil(7)
}

fn put_word(out: &mut Vec<u8>, mut value: u64) {
    while value >= 0x80 {
        out.push(value as u8 | 0x80);
        value >>= 7;
    }
    out.push(value as u8);
}

/// The word at the front of `bytes` and the bytes behind it, or `None` for a word cut short, in more bytes than its
/// value needs or above `u64::MAX`.
fn take_word(bytes: &[u8]) -> Option<(u64, &[u8])> {
    let mut value = 0;
    for (at, &byte) in bytes.iter().take(WORD_MOST).enumerate() {
        let group = u64::from(byte & 0x7F);
        // The tenth byte holds bit 63 alone.
        if at == WORD_MOST - 1 && group > 1 {
            return None;
        }
        value |= group << (7 * at);
        if byte & 0x80 == 0 {
            // A zero last byte behind another byte states the value in more bytes than it needs.
            return (at == 0 || byte != 0).then_some((value, &bytes[at + 1..]));
        }
    }
    None
}

/// The kept key bytes and the bounds of one entry, or `None` where its key holds a nonzero byte past `key_len` or
/// its interval has `low > high`.
fn fields(chunk: &[u8; ENTRY_LEN], key_len: KeyLen) -> Option<(&[u8], u64, u64)> {
    let (key, bounds) = chunk.split_at(32);
    let (name, past) = key.split_at(key_len.get());
    let bound = |at: usize| {
        u64::from_le_bytes(
            bounds[at..at + 8]
                .try_into()
                .expect("an entry's bounds are 8 bytes each"),
        )
    };
    let (low, high) = (bound(0), bound(8));
    (past.iter().all(|&byte| byte == 0) && low <= high).then_some((name, low, high))
}

/// The bytes [`pack`] returns for `entries` under `key_len`, or `None` where it refuses them.
pub(crate) fn packed_len(entries: &[u8], key_len: KeyLen) -> Option<usize> {
    let (chunks, rest) = entries.as_chunks::<ENTRY_LEN>();
    if !rest.is_empty() {
        return None;
    }
    chunks.iter().try_fold(0, |len, chunk| {
        let (name, low, high) = fields(chunk, key_len)?;
        Some(len + name.len() + word_len(low) + word_len(high - low))
    })
}

/// The packed form of `entries` under `key_len`, or `None` where the bytes are no whole entries, a key is not
/// [`named`] under `key_len` or an interval has `low > high` (ONE-FORM).
pub(crate) fn pack(entries: &[u8], key_len: KeyLen) -> Option<Vec<u8>> {
    let (chunks, rest) = entries.as_chunks::<ENTRY_LEN>();
    if !rest.is_empty() {
        return None;
    }
    let mut out = Vec::with_capacity(chunks.len() * (key_len.get() + 2));
    for chunk in chunks {
        let (name, low, high) = fields(chunk, key_len)?;
        out.extend_from_slice(name);
        put_word(&mut out, low);
        put_word(&mut out, high - low);
    }
    Some(out)
}

/// The entry bytes `packed` stands for under `key_len`, in the layout [`ENTRY_LEN`] states, or `None` where `packed`
/// is not the packed form of any entries (ONE-FORM).
pub(crate) fn unpack(packed: &[u8], key_len: KeyLen) -> Option<Vec<u8>> {
    // An entry takes its key's bytes and two or more, which bounds the entries of `packed`.
    let mut out = Vec::with_capacity(packed.len() / (key_len.get() + 2) * ENTRY_LEN);
    let mut rest = packed;
    while !rest.is_empty() {
        let (name, behind) = rest.split_at_checked(key_len.get())?;
        let (low, behind) = take_word(behind)?;
        let (span, behind) = take_word(behind)?;
        let high = low.checked_add(span)?;
        out.extend_from_slice(name);
        out.resize(out.len() + 32 - name.len(), 0);
        out.extend_from_slice(&low.to_le_bytes());
        out.extend_from_slice(&high.to_le_bytes());
        rest = behind;
    }
    Some(out)
}
