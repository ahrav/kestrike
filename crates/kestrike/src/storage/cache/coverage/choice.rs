//! Two-choice page placement for a shard's coverage: a key names two home pages, and a key that neither home holds
//! takes the home with fewer entries.
//!
//! Balanced allocation (Azar, Broder, Karlin and Upfal, *Balanced Allocations*, STOC 1994; for more items than bins,
//! Berenbrink, Czumaj, Steger and Vöcking, *Balanced Allocations: The Heavily Loaded Case*, STOC 2000): `n` items
//! placed one by one into `B` bins, each into the emptier of two bins drawn for it, leave the fullest bin
//! `ln ln B / ln 2 + O(1)` items above the mean `n / B` with high probability, whatever `n` is, where one drawn bin
//! an item leaves it `Θ(sqrt(n ln B / B))` above when `n / (B ln B)` grows. A page is a bin of a fixed number of
//! entries, so a shard's first full page arrives that much later.
//!
//! The module upholds:
//!
//! - TWO-HOMES: [`pages_of`] is a function of the key and the page count alone. Its first page is the key's first 8
//!   bytes as a little-endian `u64`, mod the page count, and its second page lies `1 + (b mod (pages - 1))` pages
//!   past the first, wrapping, where `b` is the key's second 8 bytes as a little-endian `u64`: with two pages or
//!   more the homes differ, and with one page both are page 0.
//! - ONE-PAGE-A-KEY: [`home_for`] names a home that holds an entry of the key wherever one does, the first home
//!   ahead of the second, so a key whose entries stand on one page keeps them on that page.
//! - LESS-FULL: for a key that neither home holds, [`home_for`] names the home with fewer entries, and the first
//!   home where the two hold as many.

use std::num::NonZeroU16;

/// The two home pages of `key` among `pages`, as TWO-HOMES states them.
pub fn pages_of(key: &[u8; 32], pages: NonZeroU16) -> [u16; 2] {
    let (words, _) = key.as_chunks::<8>();
    let pages = u64::from(pages.get());
    let first = u64::from_le_bytes(words[0]) % pages;
    let second = match pages - 1 {
        0 => first,
        others => (first + 1 + u64::from_le_bytes(words[1]) % others) % pages,
    };
    [first as u16, second as u16]
}

/// The index, 0 or 1, of the home that takes a key's next entry: `holds[i]` says whether home `i` holds an entry of
/// the key and `entries[i]` counts the entries that home `i` holds, of every key.
pub fn home_for(holds: [bool; 2], entries: [usize; 2]) -> usize {
    match holds {
        [true, _] => 0,
        [false, true] => 1,
        [false, false] => usize::from(entries[1] < entries[0]),
    }
}
