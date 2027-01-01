//! The set of the driver table's occupied entries: one bit an entry, read in runs of adjacent entries from the lowest up.
//!
//! Invariants owned by this module:
//!
//! - ONE BIT AN ENTRY: an entry is a member from its [`set`](Occupied::set) to its [`clear`](Occupied::clear).
//! - LOW TO HIGH, BY RUNS: a [`Walk`] reads the members in entry order, each once. It takes them a run at a time: the lowest member above the run before it, with the members adjacent to it in its word, as they stand when the walk reaches them. So a walk reads a member cleared under it or behind it once, reads no member cleared ahead of the run it stands in, and still reads one cleared ahead of it inside that run. Inside a run the walk is a count from one entry to the next, so a set whose every entry is a member is read as a walk of every entry is, but for one run taken from the set in 64 entries.
//! - NO WORD ABOVE THE HIGHEST: a walk reads no word above the highest that ever held a member, so it reads no more words than the table's high-water mark spans, whatever the table's entries.
//! - Construction allocates nothing: the words stand in room that [`Occupied::room`] reserved for them, once, by a reservation that returns the allocator's refusal, and [`Occupied::new`] fills them into it. `set`, `clear` and a walk allocate nothing.

use std::collections::TryReserveError;
use std::ops::Range;

use crate::net::put::next_set;

/// The entries of a table that hold an operation.
pub(super) struct Occupied {
    /// Bit `entry % 64` of word `entry / 64` is set exactly while `entry` is a member.
    words: Box<[u64]>,
    /// One past the highest word that has held a member: every word from here on has always been zero.
    high: usize,
}

/// Where a walk of an [`Occupied`] set stands: the entries of the run it reads that it has yet to give. A new walk stands ahead of the lowest entry.
#[derive(Default)]
pub(super) struct Walk {
    run: Range<u32>,
}

/// The room of a set's words, reserved ahead of the set and holding none: what [`Occupied::room`] gives and [`Occupied::new`] fills.
pub(super) struct Room {
    words: Vec<u64>,
    /// The words the set holds.
    count: usize,
}

impl Room {
    /// The words the room holds room for.
    #[cfg(test)]
    pub(super) fn capacity(&self) -> usize {
        self.words.capacity()
    }

    /// The words the room holds: none, since the set's build writes them.
    #[cfg(test)]
    pub(super) fn len(&self) -> usize {
        self.words.len()
    }
}

impl Occupied {
    /// The bytes a set over `entries` entries allocates.
    pub(super) fn bytes(entries: u32) -> usize {
        entries.div_ceil(u64::BITS) as usize * size_of::<u64>()
    }

    /// Room for the set over `entries` entries: one reservation, of exactly the set's words.
    ///
    /// # Errors
    ///
    /// The allocator's refusal of the words, with nothing kept.
    pub(super) fn room(entries: u32) -> Result<Room, TryReserveError> {
        let count = entries.div_ceil(u64::BITS) as usize;
        let mut words = Vec::new();
        words.try_reserve_exact(count)?;
        Ok(Room { words, count })
    }

    /// The empty set, its words filled into `room`, where they become the set's boxed slice as they stand.
    pub(super) fn new(room: Room) -> Self {
        let Room { mut words, count } = room;
        words.resize(count, 0);
        Self {
            words: words.into_boxed_slice(),
            high: 0,
        }
    }

    /// Makes `entry` a member.
    ///
    /// # Panics
    ///
    /// Where `entry` stands in no word of the set.
    pub(super) fn set(&mut self, entry: u32) {
        let word = (entry / u64::BITS) as usize;
        self.words[word] |= 1 << (entry % u64::BITS);
        self.high = self.high.max(word + 1);
    }

    /// Takes `entry` out of the set; an entry that is no member stays none.
    ///
    /// # Panics
    ///
    /// Where `entry` stands in no word of the set.
    pub(super) fn clear(&mut self, entry: u32) {
        self.words[(entry / u64::BITS) as usize] &= !(1 << (entry % u64::BITS));
    }

    /// Copies membership from `other`. Both sets must use the same entry numbering.
    ///
    /// # Panics
    ///
    /// Panics if `self.words` and `other.words` have different lengths.
    pub(super) fn copy(&mut self, other: &Self) {
        self.words.copy_from_slice(&other.words);
        self.high = other.high;
    }

    /// For sets with the same entry numbering, `words` alone determines equality.
    pub(super) fn equals(&self, other: &Self) -> bool {
        self.words == other.words
    }

    pub(super) fn holds(&self, entry: u32) -> bool {
        (self.words.get((entry / u64::BITS) as usize))
            .is_some_and(|word| word & (1 << (entry % u64::BITS)) != 0)
    }

    /// The next member `walk` reads, or `None` once it has read the highest.
    #[inline]
    pub(super) fn next(&self, walk: &mut Walk) -> Option<u32> {
        if walk.run.is_empty() {
            walk.run = self.run_from(walk.run.end)?;
        }
        walk.run.next()
    }

    /// The run a walk reads next: the lowest member at or above `from`, through the members adjacent to it in its word.
    fn run_from(&self, from: u32) -> Option<Range<u32>> {
        let start = next_set(&self.words[..self.high], from)?;
        // The members from `start` up stand from bit 0 of `above`, and zeros behind the word's last entry, so the ones at its low end are the run.
        let above = self.words[(start / u64::BITS) as usize] >> (start % u64::BITS);
        Some(start..start + above.trailing_ones())
    }
}
