//! A dense form of a coverage page's entries. A key stands in it by a 64-bit fingerprint, a page's fingerprints
//! ascend and are coded as one Elias-Fano sequence (Elias, *Efficient Storage and Retrieval by Content and Address
//! of Static Files*, 1974), and an interval is two variable-length integers.
//!
//! Invariants owned by this module:
//!
//! - NEVER-NARROWER: [`merged`] of a page and `(fingerprint, interval)` blocks every version the page blocked and
//!   every version of `interval` under that fingerprint, by the rules [`super::merged`] keeps for a key: intervals
//!   that overlap or touch become their union, a fingerprint's intervals past `Limits::intervals` become their
//!   hull, and a page past `Limits::page_bytes` is written saturated. [`blocks`] answers for a key by its
//!   fingerprint alone, so two keys of one page with one fingerprint share their intervals: a dense page can block
//!   a version that no invalidation named, and it admits none that one named.
//! - CANONICAL: [`decode`] accepts exactly the byte strings [`encode`] returns, and `encode` returns one byte
//!   string for a set of entries. Entries ascend by fingerprint and then by `low`, and two intervals of one
//!   fingerprint neither overlap nor touch.
//!
//! The bytes of `n >= 1` entries, with `b` the least count of bits that numbers `n` buckets (`2^b >= n`) and
//! `l = 64 - b`:
//!
//! 1. `n` as a little-endian `u32`;
//! 2. the upper bits: `n + 2^b` bits, the least significant bit of a byte first, with bit `(f >> l) + i` set for
//!    the fingerprint `f` at place `i`, and zero bits up to a whole byte;
//! 3. the lower bits: the low `l` bits of each fingerprint in order, the least significant bit first, and zero
//!    bits up to a whole byte;
//! 4. for each entry its `low` and then its count of versions, `high - low + 1`, or 0 for a `high` of `u64::MAX`,
//!    each as a little-endian base-128 integer in the fewest bytes.
//!
//! No entries encode as no bytes. Each fingerprint takes `l + 1` bits and its share of the `2^b` bucket bits,
//! `l + 2` to `l + 3` bits in all, where a key takes 256.

use super::{Interval, Limits, joined, page_len};
use crate::failover::records::CoveragePage;
use crate::index::{KeyHasher, LANES};
use crate::storage::CacheVersion;

/// A key's fingerprint and an interval of the key's versions.
pub(crate) type Dense = (u64, Interval);

/// The bytes of the count that opens a page's dense entries.
const COUNT_LEN: usize = size_of::<u32>();

/// The fingerprint a dense page holds `key` by: the word `hasher` derives for the key. A page blocks a key only
/// under the key pair its entries were derived with, so every tenure of a shard derives with one pair.
pub(crate) fn fingerprint(hasher: &KeyHasher, key: &[u8; 32]) -> u64 {
    let mut words = [0; LANES];
    hasher.fingerprints(&[*key], &mut words);
    words[0]
}

/// The widths and lengths that a count of entries fixes.
struct Shape {
    /// The bits of a fingerprint that number its bucket, `b`.
    upper_width: u32,
    /// The bits of a fingerprint that the lower bits hold, `l`.
    lower_width: u32,
    upper_len: usize,
    lower_len: usize,
}

impl Shape {
    /// The shape of `count >= 1` entries, or `None` where a length passes `usize`.
    fn of(count: usize) -> Option<Self> {
        let upper_width = count.checked_next_power_of_two()?.trailing_zeros();
        let lower_width = u64::BITS.checked_sub(upper_width)?;
        let buckets = 1usize.checked_shl(upper_width)?;
        Some(Self {
            upper_width,
            lower_width,
            upper_len: count.checked_add(buckets)?.div_ceil(8),
            lower_len: count.checked_mul(lower_width as usize)?.div_ceil(8),
        })
    }

    /// The bucket of `fingerprint`: its bits above the lower ones.
    fn bucket(&self, fingerprint: u64) -> usize {
        fingerprint.checked_shr(self.lower_width).unwrap_or(0) as usize
    }

    /// The fingerprint of `bucket` whose lower bits are `lower`.
    fn fingerprint(&self, bucket: usize, lower: u64) -> u64 {
        (bucket as u64).checked_shl(self.lower_width).unwrap_or(0) | lower
    }
}

/// Whether `next` may stand directly behind `held` in a page: at a higher fingerprint, or at the same one with a
/// version between the two intervals that neither holds.
fn follows((held_print, held): Dense, (print, next): Dense) -> bool {
    let apart = |touching: u64| touching < next.low().0;
    held_print < print || (held_print == print && held.high().0.checked_add(1).is_some_and(apart))
}

/// The low `width` bits of `value`.
fn low_bits(value: u64, width: u32) -> u64 {
    value & 1u64.checked_shl(width).map_or(u64::MAX, |bit| bit - 1)
}

/// Writes the low `width` bits of `value` at bit `at` of `bits`, whose bits from `at` on are zero.
fn put_bits(bits: &mut [u8], at: usize, width: u32, value: u64) {
    let (mut byte, shift) = (at / 8, at % 8);
    let mut word = u128::from(low_bits(value, width)) << shift;
    let mut left = shift + width as usize;
    while left > 0 {
        bits[byte] |= word as u8;
        (word, byte, left) = (word >> 8, byte + 1, left.saturating_sub(8));
    }
}

/// The `width` bits at bit `at` of `bits`, which holds them whole.
fn bits_at(bits: &[u8], at: usize, width: u32) -> u64 {
    let (first, shift) = (at / 8, at % 8);
    let bytes = &bits[first..first + (shift + width as usize).div_ceil(8)];
    let word = (bytes.iter().rev()).fold(0u128, |word, &byte| word << 8 | u128::from(byte));
    low_bits((word >> shift) as u64, width)
}

/// Appends `value` in base 128, the least significant group first, with the high bit set on every byte but the
/// last.
fn put_integer(out: &mut Vec<u8>, mut value: u64) {
    while value >= 0x80 {
        out.push(value as u8 | 0x80);
        value >>= 7;
    }
    out.push(value as u8);
}

/// Takes the integer that opens `bytes`, or `None` where the bytes end inside it, it passes a `u64`, or another
/// byte string of fewer bytes states the same value.
fn take_integer(bytes: &mut &[u8]) -> Option<u64> {
    let mut value = 0;
    for shift in (0..u64::BITS).step_by(7) {
        let (&byte, rest) = bytes.split_first()?;
        *bytes = rest;
        let group = u64::from(byte & 0x7F);
        // The tenth group holds the one bit above the nine groups before it.
        if group << shift >> shift != group {
            return None;
        }
        value |= group << shift;
        if byte & 0x80 == 0 {
            return (shift == 0 || group != 0).then_some(value);
        }
    }
    None
}

/// An interval's second integer: its count of versions, or 0 where it ends at `u64::MAX`, since no `u64` holds
/// the count of every version.
fn span(interval: Interval) -> u64 {
    match interval.high().0 {
        u64::MAX => 0,
        high => high - interval.low().0 + 1,
    }
}

/// The dense bytes of `entries`, or `None` where they are not in the canonical order or pass the count a page
/// states.
pub(crate) fn encode(entries: &[Dense]) -> Option<Vec<u8>> {
    if entries.is_empty() {
        return Some(Vec::new());
    }
    let count = u32::try_from(entries.len()).ok()?;
    if !entries.is_sorted_by(|held, next| follows(*held, *next)) {
        return None;
    }
    let shape = Shape::of(entries.len())?;
    let mut out = vec![0; COUNT_LEN + shape.upper_len + shape.lower_len];
    out[..COUNT_LEN].copy_from_slice(&count.to_le_bytes());
    let (upper, lower) = out[COUNT_LEN..].split_at_mut(shape.upper_len);
    for (at, &(print, _)) in entries.iter().enumerate() {
        let bit = shape.bucket(print) + at;
        upper[bit / 8] |= 1 << (bit % 8);
        put_bits(
            lower,
            at * shape.lower_width as usize,
            shape.lower_width,
            print,
        );
    }
    for &(_, interval) in entries {
        put_integer(&mut out, interval.low().0);
        put_integer(&mut out, span(interval));
    }
    Some(out)
}

/// The entries `bytes` encode, or `None` for bytes that no entries encode to: a count of zero, a section cut
/// short, a set padding bit, a count of set upper bits other than the stated one, a bucket past the last, an
/// integer in more bytes than it needs, an interval past `u64::MAX`, entries out of the canonical order, or bytes
/// behind the last entry.
pub(crate) fn decode(bytes: &[u8]) -> Option<Vec<Dense>> {
    if bytes.is_empty() {
        return Some(Vec::new());
    }
    let (count, rest) = bytes.split_first_chunk::<COUNT_LEN>()?;
    let count = usize::try_from(u32::from_le_bytes(*count)).ok()?;
    let shape = Shape::of(count).filter(|_| count != 0)?;
    let (upper, rest) = rest.split_at_checked(shape.upper_len)?;
    let (lower, mut rest) = rest.split_at_checked(shape.lower_len)?;
    let width = shape.lower_width as usize;
    // The lower bits end `used` bits into their last byte, or at its end.
    let used = count * width % 8;
    if used != 0 && lower.last().is_some_and(|&last| last >> used != 0) {
        return None;
    }
    // The sections above hold more than a byte for each entry, so `count` is below the length of `bytes`.
    let mut entries: Vec<Dense> = Vec::with_capacity(count);
    for (place, &byte) in upper.iter().enumerate() {
        let mut set = byte;
        while set != 0 {
            let at = entries.len();
            // The set bit at place `at` stands `at` bits behind its bucket's number, so a bit past the stated
            // ones or in the padding gives a bucket past the last.
            let bucket = (place * 8 + set.trailing_zeros() as usize).checked_sub(at)?;
            if at == count || bucket >> shape.upper_width != 0 {
                return None;
            }
            set &= set - 1;
            let print = shape.fingerprint(bucket, bits_at(lower, at * width, shape.lower_width));
            let low = take_integer(&mut rest)?;
            let high = match take_integer(&mut rest)? {
                0 => u64::MAX,
                span => low.checked_add(span - 1).filter(|&high| high != u64::MAX)?,
            };
            let entry = (print, Interval::new(CacheVersion(low), CacheVersion(high))?);
            if entries.last().is_some_and(|&held| !follows(held, entry)) {
                return None;
            }
            entries.push(entry);
        }
    }
    (entries.len() == count && rest.is_empty()).then_some(entries)
}

/// Whether `entries`, in the canonical order, block `version` of the keys whose fingerprint is `print`.
pub(crate) fn blocks(entries: &[Dense], print: u64, version: CacheVersion) -> bool {
    let from = entries.partition_point(|&(held, _)| held < print);
    let mut held = (entries[from..].iter()).take_while(|&&(held, _)| held == print);
    held.any(|(_, interval)| interval.contains(version))
}

/// Whether `next` blocks every version of every fingerprint that `prior` blocks. Both stand in the canonical
/// order, where one interval of `next` holds each interval of `prior` that `next` blocks whole.
pub(crate) fn blocks_all(next: &[Dense], prior: &[Dense]) -> bool {
    let mut next = next.iter().peekable();
    prior.iter().all(|&(print, interval)| {
        let before = |&&(held_print, held): &&Dense| {
            held_print < print || (held_print == print && held.high() < interval.low())
        };
        while next.next_if(before).is_some() {}
        (next.peek())
            .is_some_and(|&&(held_print, held)| held_print == print && interval.within(held))
    })
}

/// The value a coverage write of `entry` puts over `page`, whose entry bytes are dense: `page` itself when it is
/// saturated or already blocks `entry`; otherwise `entry` merged with its fingerprint's intervals as
/// [`super::merged`] merges a key's, and the whole page saturated when its encoding would exceed
/// `limits.page_bytes`. The result keeps `page`'s fence. `None` when `page`'s entries do not decode, or hold the
/// most entries a page's count states and take one more.
pub(crate) fn merged(page: &CoveragePage, entry: Dense, limits: Limits) -> Option<CoveragePage> {
    let mut entries = decode(&page.entries)?;
    let (print, interval) = entry;
    let from = entries.partition_point(|&(held, _)| held < print);
    let to = from + entries[from..].partition_point(|&(held, _)| held == print);
    let held = || entries[from..to].iter().map(|&(_, held)| held);
    if page.saturated || held().any(|held| interval.within(held)) {
        return Some(page.clone());
    }
    let (union, kept) = joined(interval, held());
    let added = if kept + 1 > limits.intervals {
        held().fold(interval, Interval::hull)
    } else {
        union
    };
    let mut stay: Vec<Dense> = (entries[from..to].iter().copied())
        .filter(|(_, held)| !held.within(added))
        .collect();
    stay.insert(
        stay.partition_point(|(_, held)| held.low() < added.low()),
        (print, added),
    );
    entries.splice(from..to, stay);
    let bytes = encode(&entries)?;
    let saturated = page_len(0) + bytes.len() > limits.page_bytes;
    Some(CoveragePage {
        fence: page.fence,
        saturated,
        entries: if saturated { Vec::new() } else { bytes },
    })
}
