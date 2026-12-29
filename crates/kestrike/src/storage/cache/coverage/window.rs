//! A coverage page kept within its byte bound as a window over versions, where [`merged`] writes the page saturated.
//!
//! [`merged`] writes a page saturated when its entries would encode past `limits.page_bytes`, and a saturated page
//! blocks every version of every key on it. [`Window::merged`] instead drops, in that write, the entries with the
//! lowest high ends and raises the window's floor to the highest end it dropped. That is the rule by which a receiver
//! with a fixed window of sequence numbers rejects every number below the window's edge (Kent, *IP Encapsulating
//! Security Payload (ESP)*, RFC 4303, 2005, section 3.4.3).
//!
//! Invariants owned by this module:
//!
//! - FLOOR-BLOCKS: a window blocks every version at or below its floor of every key on its page and, of the versions
//!   above the floor, the ones its page's entries block.
//! - NO-ADMIT: the value a write returns blocks every version the window blocked and every version of the written
//!   entry's interval. The interval of an entry a write drops lies at or below the floor that write raises.
//! - LOWEST-ENDS: a write drops an entry only where [`merged`] would write the page saturated, and it raises the
//!   floor to the least version under which the entries above it encode within the bound. A write whose interval
//!   the floor blocks returns the window itself. Every other write for which [`merged`] writes no saturation
//!   returns the page [`merged`] writes under the window's floor.
//! - A floor at the highest version blocks every version, and the write that raises it returns the saturated page
//!   [`merged`] writes.
//! - SUCCESSOR: [`Window::succeeds`] accepts every value a write returns over its window, and refuses a value whose
//!   fence or floor fell, whose saturation cleared, or whose entries admit a version above its floor that an entry
//!   of the prior value blocks.

use super::{
    ENTRY_LEN, Entry, Limits, blocks_all, bounds, decode_entries, encode_entries, entry_key,
    merged, page_len,
};
use crate::failover::records::{CoveragePage, SuccessorRule};
use crate::storage::CacheVersion;

/// A coverage page and the floor its writes raised.
#[derive(Debug, Clone, PartialEq, Eq)]
pub(crate) struct Window {
    /// The highest high end of the entries that writes dropped from the page, or `None` while no write dropped one.
    pub(crate) floor: Option<CacheVersion>,
    pub(crate) page: CoveragePage,
}

impl Window {
    /// The value a coverage write of `entry` puts over the window: the window itself where its floor blocks the
    /// entry's interval, and otherwise the page [`merged`] writes, with the window's floor, unless that page would
    /// be newly saturated. Then the write keeps the entries of the merge whose high ends are above the least floor
    /// that leaves them within `limits.page_bytes`, in the merge's order, and returns that floor; a floor at the
    /// highest version leaves no entry, and the write returns the saturated page. `None` when the page's entries do
    /// not decode.
    pub(crate) fn merged(&self, entry: Entry, limits: Limits) -> Option<Self> {
        let next = merged(&self.page, entry, limits)?;
        let (_, interval) = entry;
        if self.floor.is_some_and(|floor| interval.high() <= floor) {
            return Some(self.clone());
        }
        if self.page.saturated || !next.saturated {
            return Some(Self {
                floor: self.floor,
                page: next,
            });
        }
        let unbounded = Limits {
            page_bytes: usize::MAX,
            ..limits
        };
        let whole = merged(&self.page, entry, unbounded)?;
        let mut entries = decode_entries(&whole.entries)?;
        let room = limits.page_bytes.saturating_sub(page_len(0)) / ENTRY_LEN;
        let mut ends: Vec<CacheVersion> = (entries.iter())
            .map(|(_, interval)| interval.high())
            .collect();
        // `merged` saturates only a page whose merge holds more entries than the bound admits, so at least one entry
        // stands past `room`.
        let past = ends.len() - room;
        let (_, &mut end, _) = ends.select_nth_unstable(past - 1);
        let floor = self.floor.map_or(end, |floor| floor.max(end));
        if floor == CacheVersion(u64::MAX) {
            return Some(Self {
                floor: Some(floor),
                page: next,
            });
        }
        entries.retain(|(_, interval)| interval.high() > floor);
        Some(Self {
            floor: Some(floor),
            page: CoveragePage {
                entries: encode_entries(&entries),
                ..whole
            },
        })
    }

    /// The successor rule of a coverage page, with the floor. `Fence` where the window's fence is below `prior`'s,
    /// `Saturation` where `prior` is saturated and the window is not, and `Blocked` where the window admits a
    /// version that `prior` blocks: its floor is below `prior`'s, or an entry of `prior` that ends above the
    /// window's floor holds a version that the window's entries do not block.
    pub(crate) fn succeeds(&self, prior: &Self) -> Result<(), SuccessorRule> {
        if self.page.fence < prior.page.fence {
            return Err(SuccessorRule::Fence);
        }
        if prior.page.saturated && !self.page.saturated {
            return Err(SuccessorRule::Saturation);
        }
        if self.page.saturated {
            return Ok(());
        }
        let (chunks, torn) = prior.page.entries.as_chunks::<ENTRY_LEN>();
        let mut above = Vec::with_capacity(prior.page.entries.len());
        for chunk in chunks {
            if self.floor.is_none_or(|floor| bounds(chunk).1 > floor) {
                above.extend_from_slice(chunk);
            }
        }
        above.extend_from_slice(torn);
        if self.floor >= prior.floor && blocks_all(&self.page.entries, &above) {
            Ok(())
        } else {
            Err(SuccessorRule::Blocked)
        }
    }

    /// Whether the window excludes `version` of `key`, a key of its page, from FILL admission and from warm
    /// recovery: every version of a saturated page, every version at or below the floor, a nonzero version that an
    /// interval of `key` contains, and version 0 while the page holds an interval of `key`.
    pub(crate) fn excludes(&self, key: &[u8; 32], version: CacheVersion) -> bool {
        if self.page.saturated || self.floor.is_some_and(|floor| version <= floor) {
            return true;
        }
        let (chunks, _) = self.page.entries.as_chunks::<ENTRY_LEN>();
        (chunks.iter().filter(|chunk| entry_key(chunk) == key)).any(|chunk| {
            let (low, high) = bounds(chunk);
            version == CacheVersion(0) || (low <= version && version <= high)
        })
    }
}
