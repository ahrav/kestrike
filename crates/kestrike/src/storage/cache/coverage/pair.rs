//! Two-choice page placement for coverage entries, as a model that its cases hold against [`merged`](super::merged).
//!
//! [`page_of`] gives a key one page, so the keys of a shard's coverage fall on its `B` pages as balls thrown into
//! bins: at a mean of `m` entries a page the fullest page leads the mean by about `sqrt(2 * m * ln B)` entries
//! (Raab and Steger, *"Balls into Bins": A Simple and Tight Analysis*, RANDOM 1998), and the first page is full
//! while the others have room.
//!
//! [`pages_of`] gives a key two pages, and a key that neither page holds takes the one with fewer entries
//! ([`emptier`]). The fullest page then leads the mean by `log2(ln B) + O(1)` entries whatever the mean
//! (Berenbrink, Czumaj, Steger and Vöcking, *Balanced Allocations: The Heavily Loaded Case*, SIAM Journal on
//! Computing 35(6), 2006), so the pages fill together.
//!
//! The module upholds:
//!
//! - FIRST-IS-PAGE-OF: the first page of a key's pair is [`page_of`] of the key, so a page whose keys each lie on
//!   their [`page_of`] page holds each key on a page of its pair ([`lies_on`]).
//! - EITHER-SATURATED-EXCLUDES: [`excluded`] answers `true` for a key where either page of its pair is saturated.
//!   A saturated page holds no entry, so it is no evidence of which of its keys it held.
//!
//! A caller keeps ONE-PAGE-A-KEY: it asks [`emptier`] only for a key that neither page of its pair holds, and
//! writes each later interval of the key to the page that holds the key. A page's own intervals of a key are then
//! all of the key's intervals, which a coverage write's merge reads from that one page.

use std::num::NonZeroU16;

use super::page_of;
use crate::storage::seeded::SplitMix64;

/// The two pages of `key` among `pages`: [`page_of`] first, then the page that [`mix`] picks among the other
/// `pages - 1`. With one page the two are equal.
pub(crate) fn pages_of(key: &[u8; 32], pages: NonZeroU16) -> [u16; 2] {
    let first = page_of(key, pages);
    let count = u64::from(pages.get());
    // The high word of the product is below `count - 1`, so `step` is at least 1 and at most `count - 1`: the
    // second page differs from the first where `count` is 2 or more, and with one page the product is 0 and
    // `first + 1` wraps onto the first.
    let step = 1 + ((u128::from(mix(key)) * u128::from(count - 1)) >> u64::BITS) as u64;
    [first, ((u64::from(first) + step) % count) as u16]
}

/// A 64-bit mix of the key's four little-endian words: each word is xored into the sum, and the sum's next value is
/// the output of [`SplitMix64`] from that state, a bijection of the 64-bit words. Two keys that differ in one word
/// alone therefore never share a mix. The mix takes no secret: a writer who chooses its keys chooses their second
/// pages as it chooses their first.
fn mix(key: &[u8; 32]) -> u64 {
    let (words, _) = key.as_chunks::<8>();
    words.iter().fold(0, |sum, word| {
        SplitMix64::new(sum ^ u64::from_le_bytes(*word)).next_u64()
    })
}

/// Whether `page` is a page of the pair of `key` among `pages`.
pub(crate) fn lies_on(key: &[u8; 32], page: u16, pages: NonZeroU16) -> bool {
    pages_of(key, pages).contains(&page)
}

/// The page of `pair` that takes a key neither page holds: the one with fewer entries by `entries`, which counts
/// each page's entries by page number, and the first where the two hold as many.
pub(crate) fn emptier(pair: [u16; 2], entries: &[usize]) -> u16 {
    let [first, second] = pair;
    if entries[usize::from(second)] < entries[usize::from(first)] {
        second
    } else {
        first
    }
}

/// Whether a saturated page excludes every version of a key with the pair `pair`, where `saturated` holds each
/// page's flag by page number.
pub(crate) fn excluded(pair: [u16; 2], saturated: &[bool]) -> bool {
    pair.iter().any(|&page| saturated[usize::from(page)])
}
