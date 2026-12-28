//! A page's floor: the coverage write that keeps a full page's entries above a version bound where [`merged`]
//! writes the page saturated.
//!
//! A floor `F` of a page excludes every version from 0 through `F` of every key on the page, and `CacheVersion(0)`
//! is no floor. The floor [`EVERY_VERSION`] excludes every version, which is the saturated page. The floor stands
//! to the page's entries as a receiver's cumulative acknowledgment stands to its selective blocks (Mathis et al.,
//! *TCP Selective Acknowledgment Options*, RFC 2018): what lies at or below it needs no entry, and the entries
//! are the intervals above it.
//!
//! Invariant owned here: the value and floor that [`floored`] returns exclude every version that the page and
//! floor it was given exclude, and every version of the entry's interval. An entry leaves the page only when its
//! interval's high end is at or below the returned floor, and that floor is at least 1, so version 0 of the
//! entry's key stays excluded.

use super::{ENTRY_LEN, Entry, Limits, bounds, merged, page_len, saturated};
use crate::failover::records::CoveragePage;
use crate::storage::CacheVersion;

/// The floor of a saturated page.
pub(crate) const EVERY_VERSION: CacheVersion = CacheVersion(u64::MAX);

/// The value and floor a coverage write of `entry` puts over `page` under `floor`.
///
/// Where [`merged`] keeps the page within `limits.page_bytes`, the value is [`merged`]'s and the floor is
/// `floor`. Where it would write the page saturated, the floor rises to the least version at which the entries
/// whose high end lies above it encode within `limits.page_bytes`, and those entries are the value. An entry
/// whose high end is at or below `floor` changes nothing. The page is written saturated only where the floor
/// would reach [`EVERY_VERSION`]: the entries that end at `u64::MAX` alone pass the bound. `None` when `page`'s
/// entries do not decode.
pub(crate) fn floored(
    page: &CoveragePage,
    floor: CacheVersion,
    entry: Entry,
    limits: Limits,
) -> Option<(CoveragePage, CacheVersion)> {
    let unbounded = Limits {
        page_bytes: usize::MAX,
        ..limits
    };
    let whole = merged(page, entry, unbounded)?;
    if page.saturated {
        return Some((whole, EVERY_VERSION));
    }
    if floor != CacheVersion(0) && entry.1.high() <= floor {
        return Some((page.clone(), floor));
    }
    let room = limits.page_bytes.saturating_sub(page_len(0)) / ENTRY_LEN;
    let (chunks, _) = whole.entries.as_chunks::<ENTRY_LEN>();
    let Some(over) = chunks.len().checked_sub(room + 1) else {
        return Some((whole, floor));
    };
    let mut highs: Vec<u64> = chunks.iter().map(|chunk| bounds(chunk).1.0).collect();
    let (_, least, _) = highs.select_nth_unstable(over);
    // A floor of 0 excludes nothing, so the entry that leaves at a high end of 0 leaves under a floor of 1.
    let raised = CacheVersion((*least).max(floor.0).max(1));
    if raised == EVERY_VERSION {
        return Some((saturated(page.fence), EVERY_VERSION));
    }
    let mut entries = Vec::with_capacity(room * ENTRY_LEN);
    for chunk in chunks.iter().filter(|chunk| bounds(chunk).1 > raised) {
        entries.extend_from_slice(chunk);
    }
    Some((CoveragePage { entries, ..whole }, raised))
}
