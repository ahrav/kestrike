//! The blocked set of a tenure's fenced pages, read from the pages' known values through one index of positions a
//! page.
//!
//! Invariants owned by this module:
//!
//! - HELD-ONCE: an [`Indexed`] holds each entry in its page's known value alone, and shares that value with the
//!   [`Fencing`] it was taken from. Beside a value it holds the value's [`PageIndex`], whose slot holds a chunk's
//!   position in the place of the chunk: 24 bytes for each group of eight slots where the value holds at most
//!   65,536 chunks, so at most 7 bytes for each entry of a page that holds seven or more, and 40 bytes a group
//!   past that count.
//! - SAME-SET: [`Indexed::covers`] and [`Indexed::excludes`] answer for `(key, version)` what
//!   [`Coverage::covers`](super::Coverage::covers) and [`Coverage::excludes`](super::Coverage::excludes) answer on
//!   a coverage that holds the blocked sets of the same values and nothing else: a saturated page blocks every
//!   version of its keys, and any other page blocks the versions inside the interval of a chunk that holds the
//!   whole key.
//! - A [`PageIndex`] has the form of the [`Coverage`](super::Coverage) table: groups of eight slots under one
//!   control word, at most seven eighths full, a power of two of groups, and a key's probe that visits groups
//!   triangularly from its hash's group and ends at the first group that holds an empty byte. An index gains
//!   slots and loses none, so every chunk of a key lies in a group of that probe at or before its end. A group's
//!   positions stand beside its control word, so a probe reads both in one place. A lookup compares the key of
//!   the chunk a slot names before it takes the chunk's interval, so two keys that share a control byte never
//!   answer for each other.

use std::num::NonZeroU16;
use std::sync::Arc;

use super::super::super::store::Read;
use super::{
    ENTRY_LEN, Fencing, Interval, KeyHash, bounds, empty, entry_key, groups_for, matching, page_of,
};
use crate::failover::records::CoveragePage;
use crate::storage::CacheVersion;

#[cfg(test)]
mod tests;

/// The slots of one group.
const GROUP: usize = 8;

/// A chunk's position in its value, in a width that holds every position of the value.
trait Position: Copy + Default {
    /// `position` is below the chunk count the width was chosen for.
    fn of(position: usize) -> Self;

    fn at(self) -> usize;
}

impl Position for u16 {
    fn of(position: usize) -> Self {
        position as Self
    }

    fn at(self) -> usize {
        usize::from(self)
    }
}

impl Position for u32 {
    fn of(position: usize) -> Self {
        position as Self
    }

    fn at(self) -> usize {
        self as usize
    }
}

/// One group of an index: its control word, a byte a slot, and the positions of its slots. A full slot's byte is
/// the control byte of its key's hash. A free slot's byte is empty and its position reads 0.
#[derive(Clone, Copy, Default)]
struct Group<P> {
    control: u64,
    positions: [P; GROUP],
}

/// The groups that index `chunks`, the entries of one page value in order, hashed under `seeds`: each chunk in
/// one slot.
fn grouped<P: Position>(chunks: &[[u8; ENTRY_LEN]], seeds: &[u64; 5]) -> Vec<Group<P>> {
    let count = groups_for(chunks.len());
    let mut groups = vec![Group::<P>::default(); count];
    for (position, chunk) in chunks.iter().enumerate() {
        let hash = KeyHash::of(seeds, entry_key(chunk));
        let (mut at, mut step) = (hash.group(count), 0);
        // The groups are at most seven eighths full, so a group of the probe holds an empty byte.
        while empty(groups[at].control) == 0 {
            step += 1;
            at = (at + step) & (count - 1);
        }
        let group = &mut groups[at];
        let slot = (empty(group.control).trailing_zeros() / 8) as usize;
        group.control |= u64::from(hash.byte()) << (8 * slot);
        group.positions[slot] = P::of(position);
    }
    groups
}

/// Whether `chunks`, which `groups` index, hold a chunk of `key`, whose hash is `hash`, with an interval that
/// `matches`.
fn holds<P: Position>(
    groups: &[Group<P>],
    chunks: &[[u8; ENTRY_LEN]],
    key: &[u8; 32],
    hash: KeyHash,
    matches: &mut impl FnMut(Interval) -> bool,
) -> bool {
    let (mut at, mut step) = (hash.group(groups.len()), 0);
    loop {
        let group = &groups[at];
        let mut candidates = matching(group.control, hash.byte());
        while candidates != 0 {
            let slot = (candidates.trailing_zeros() / 8) as usize;
            candidates &= candidates - 1;
            // A candidate can be a free slot above a match, whose position reads 0: the key decides.
            let held = (chunks.get(group.positions[slot].at())).is_some_and(|chunk| {
                let (low, high) = bounds(chunk);
                entry_key(chunk) == key && matches(Interval { low, high })
            });
            if held {
                return true;
            }
        }
        if empty(group.control) != 0 {
            return false;
        }
        step += 1;
        at = (at + step) & (groups.len() - 1);
    }
}

/// The chunks of one page value by key, with positions in the narrowest width that holds the value's chunk
/// count.
enum PageIndex {
    /// The index of a value of at most 65,536 chunks.
    Short(Vec<Group<u16>>),
    Long(Vec<Group<u32>>),
}

impl PageIndex {
    /// The index of `chunks`, the entries of one page value in order, hashed under `seeds`.
    fn of(chunks: &[[u8; ENTRY_LEN]], seeds: &[u64; 5]) -> Self {
        match chunks.len() <= usize::from(u16::MAX) + 1 {
            true => Self::Short(grouped(chunks, seeds)),
            false => Self::Long(grouped(chunks, seeds)),
        }
    }

    fn heap_bytes(&self) -> usize {
        match self {
            Self::Short(groups) => size_of::<Group<u16>>() * groups.capacity(),
            Self::Long(groups) => size_of::<Group<u32>>() * groups.capacity(),
        }
    }
}

/// The known values of a tenure's `B` pages, each with the index of its chunks under `seeds`. Page `p`'s pair
/// stands at `p`.
pub(super) struct Indexed {
    pages: NonZeroU16,
    seeds: [u64; 5],
    held: Vec<(Arc<Read<CoveragePage>>, PageIndex)>,
}

impl Indexed {
    /// The blocked set of `fencing`'s known values, with each page's index built under the hash keys of the
    /// fencing's coverage. `None` before the tenure fenced every page and once it is withdrawn, as
    /// [`Fencing::coverage`] answers.
    pub(super) fn of(fencing: &Fencing) -> Option<Self> {
        let seeds = fencing.coverage()?.seeds;
        let held = (fencing.known.iter().flatten())
            .map(|read| {
                let (chunks, _) = read.value().entries.as_chunks::<ENTRY_LEN>();
                (Arc::clone(read), PageIndex::of(chunks, &seeds))
            })
            .collect();
        Some(Self {
            pages: fencing.pages(),
            seeds,
            held,
        })
    }

    /// Whether the page of `key` is saturated or holds a chunk of `key` whose interval `matches`.
    fn blocks(&self, key: &[u8; 32], mut matches: impl FnMut(Interval) -> bool) -> bool {
        let (read, index) = &self.held[usize::from(page_of(key, self.pages))];
        let value = read.value();
        if value.saturated {
            return true;
        }
        let (chunks, _) = value.entries.as_chunks::<ENTRY_LEN>();
        let hash = KeyHash::of(&self.seeds, key);
        match index {
            PageIndex::Short(groups) => holds(groups, chunks, key, hash, &mut matches),
            PageIndex::Long(groups) => holds(groups, chunks, key, hash, &mut matches),
        }
    }

    /// Whether a known value blocks `version` of `key`: [`Coverage::covers`](super::Coverage::covers) over the
    /// known values.
    pub(super) fn covers(&self, key: &[u8; 32], version: CacheVersion) -> bool {
        self.blocks(key, |interval| interval.contains(version))
    }

    /// Whether the known values exclude `version` of `key` from FILL admission and from warm recovery:
    /// [`Coverage::excludes`](super::Coverage::excludes) over the known values, which judges version 0 by its key.
    pub(super) fn excludes(&self, key: &[u8; 32], version: CacheVersion) -> bool {
        if version == CacheVersion(0) {
            self.blocks(key, |_| true)
        } else {
            self.covers(key, version)
        }
    }

    /// The heap bytes of the indexes, which the known values' own bytes stand beside.
    pub(super) fn index_bytes(&self) -> usize {
        self.held.iter().map(|(_, index)| index.heap_bytes()).sum()
    }
}
