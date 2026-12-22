//! A coverage page that folds its entries into version floors where [`merged`] saturates.
//!
//! A [`FloorPage`] holds exact entries, as a page under [`merged`] holds them, and cells. A cell `(index, high)`
//! blocks the versions `0..=high` of every key whose [`mark`] has `index` as its top [`FloorPage::bits`] bits. A
//! page holds exact entries alone while they fit `Limits::page_bytes`. A merge that passes the cap folds the
//! entries of lowest `high` first: each raises its key's cell to its `high` and leaves the page, at most
//! [`CELL_LEN`] bytes of cell for [`ENTRY_LEN`] of entry. Once no exact entry is left and the cells alone pass the
//! cap, the page drops the lowest bit of its indices, one bit at a time, and joins the cells that then share an
//! index under the larger `high`, as a sparse table of register maxima lowers its precision (Heule, Nunkesser and
//! Hall, *HyperLogLog in Practice*, 2013, on the sparse representation), down to one cell that floors the whole
//! page.
//!
//! Invariants owned by this module:
//!
//! - GROWS: the value [`folded`] returns blocks every `(key, version)` its page blocked and every version of the
//!   merged entry. A fold replaces `[low, high]` of a key by `[0, high]` of the key's cell, and a join replaces two
//!   cells by one of the larger `high`.
//! - EXACT-UNDER-CAP: while each merge's exact entries fit the cap, the page holds exact entries alone, and their
//!   bytes are the ones `merged` writes for the same merges.
//! - FITS: the value's [`FloorPage::len`] is at most `Limits::page_bytes` wherever that cap holds the empty page
//!   and one cell.
//! - OPEN-ABOVE: a cell's `high` is the highest `high` folded into it, so every version a page's cells block is at
//!   most the highest `high` the page folded.

use super::{
    ENTRY_LEN, Entry, Limits, bounds, decode_entries, encode_entries, entry_key, merged, page_len,
};
use crate::failover::records::CoveragePage;
use crate::storage::CacheVersion;

/// The encoded bytes of one cell: its index as a `u32`, then its `high` as a `u64`.
pub(super) const CELL_LEN: usize = 12;

/// The bits of a [`mark`], and the bits a cell's index holds on a page that never joined cells.
pub(super) const MARK_BITS: u32 = 32;

/// The word of `key` that selects its cell: bytes 8 to 11, little-endian, behind the 8 bytes
/// [`page_of`](super::page_of) reads, so the marks of one page's keys spread as the keys' bytes do.
pub(super) fn mark(key: &[u8; 32]) -> u32 {
    u32::from_le_bytes([key[8], key[9], key[10], key[11]])
}

/// One coverage page under the floor rule: exact entries, and cells in ascending index order, each index once.
#[derive(Debug, Clone, PartialEq, Eq)]
pub(super) struct FloorPage {
    /// The exact entries; the page's saturation flag stays clear.
    exact: CoveragePage,
    /// The top bits of a mark that a cell's index holds, at most [`MARK_BITS`].
    bits: u32,
    cells: Vec<(u32, CacheVersion)>,
}

impl Default for FloorPage {
    /// The empty page: no entry, no cell, and indices of [`MARK_BITS`] bits.
    fn default() -> Self {
        Self {
            exact: CoveragePage::default(),
            bits: MARK_BITS,
            cells: Vec::new(),
        }
    }
}

impl FloorPage {
    /// The entry bytes, in the layout [`ENTRY_LEN`] states.
    pub(super) fn entries(&self) -> &[u8] {
        &self.exact.entries
    }

    pub(super) fn bits(&self) -> u32 {
        self.bits
    }

    pub(super) fn cells(&self) -> &[(u32, CacheVersion)] {
        &self.cells
    }

    /// The bytes the cap bounds: the page of the exact entries, then [`CELL_LEN`] for each cell. The index width
    /// stands outside the count.
    pub(super) fn len(&self) -> usize {
        page_len(self.exact.entries.len() / ENTRY_LEN) + self.cells.len() * CELL_LEN
    }

    /// The index of `key`'s cell at the page's width.
    fn index(&self, key: &[u8; 32]) -> u32 {
        mark(key).checked_shr(MARK_BITS - self.bits).unwrap_or(0)
    }

    /// Whether the cell of `key` blocks `version`.
    fn floors(&self, key: &[u8; 32], version: CacheVersion) -> bool {
        let index = self.index(key);
        (self.cells.binary_search_by_key(&index, |cell| cell.0))
            .is_ok_and(|at| version <= self.cells[at].1)
    }

    /// Whether the page excludes `version` of `key` from FILL admission and from warm recovery, by the rule of
    /// [`Coverage::excludes`](super::Coverage::excludes) with the key's cell in the saturation's place: a version
    /// the cell blocks, a nonzero version an interval of `key` contains, and version 0 while the page holds any
    /// interval of `key`. Every cell blocks version 0, so version 0 of each key of a cell is excluded.
    pub(super) fn excludes(&self, key: &[u8; 32], version: CacheVersion) -> bool {
        let (chunks, _) = self.exact.entries.as_chunks::<ENTRY_LEN>();
        self.floors(key, version)
            || (chunks.iter().filter(|chunk| entry_key(chunk) == key)).any(|chunk| {
                let (low, high) = bounds(chunk);
                version == CacheVersion(0) || (low <= version && version <= high)
            })
    }

    /// Raises the cell of `key` to block every version up to `high`.
    fn raise(&mut self, key: &[u8; 32], high: CacheVersion) {
        let index = self.index(key);
        match self.cells.binary_search_by_key(&index, |cell| cell.0) {
            Ok(at) => self.cells[at].1 = self.cells[at].1.max(high),
            Err(at) => self.cells.insert(at, (index, high)),
        }
    }

    /// Drops the lowest bit of every index and joins the cells that then share one under the larger `high`.
    fn narrow(&mut self) {
        self.bits -= 1;
        let mut joined: Vec<(u32, CacheVersion)> = Vec::with_capacity(self.cells.len());
        for &(index, high) in &self.cells {
            match joined.last_mut() {
                Some(last) if last.0 == index >> 1 => last.1 = last.1.max(high),
                _ => joined.push((index >> 1, high)),
            }
        }
        self.cells = joined;
    }

    /// Brings the page within `page_bytes`: folds exact entries, lowest `high` first, while it is over, then
    /// narrows while the cells alone are over and an index still holds a bit. `entries` are the page's exact
    /// entries in page order, and the entries left keep that order.
    fn fit(&mut self, entries: Vec<Entry>, page_bytes: usize) {
        let mut order: Vec<usize> = (0..entries.len()).collect();
        order
            .sort_unstable_by_key(|&at| (entries[at].1.high(), entries[at].1.low(), entries[at].0));
        let mut folded = vec![false; entries.len()];
        for (done, &at) in order.iter().enumerate() {
            if page_len(entries.len() - done) + self.cells.len() * CELL_LEN <= page_bytes {
                break;
            }
            self.raise(&entries[at].0, entries[at].1.high());
            folded[at] = true;
        }
        let kept =
            (entries.into_iter().zip(&folded)).filter_map(|(entry, gone)| (!gone).then_some(entry));
        self.exact.entries = encode_entries(&kept.collect::<Vec<Entry>>());
        while self.len() > page_bytes && self.bits > 0 {
            self.narrow();
        }
    }
}

/// The value a coverage write of `entry` puts over `page` under the floor rule: `page` itself when the cell of the
/// entry's key blocks the entry's whole interval; otherwise the exact entries [`merged`] gives with no byte cap,
/// folded and narrowed as the module states once they pass `limits.page_bytes`. `None` when `page`'s entries do not
/// decode.
pub(super) fn folded(page: &FloorPage, entry: Entry, limits: Limits) -> Option<FloorPage> {
    let (key, interval) = entry;
    if page.floors(&key, interval.high()) {
        return Some(page.clone());
    }
    let uncapped = Limits {
        intervals: limits.intervals,
        page_bytes: usize::MAX,
    };
    let mut next = FloorPage {
        exact: merged(&page.exact, entry, uncapped)?,
        bits: page.bits,
        cells: page.cells.clone(),
    };
    if next.len() > limits.page_bytes {
        let entries = decode_entries(&next.exact.entries)?;
        next.fit(entries, limits.page_bytes);
    }
    Some(next)
}
