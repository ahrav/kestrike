//! The data round's size order: the ready requests of a [`ServeCore`](super::serve::ServeCore) filed by how many fragments each still has to send, so a round serves the request nearest its end first.
//!
//! Serving the shortest remaining transfer first minimizes the mean completion time of a queue whose sizes are known (Schrage, 1968), and a request's manifest states its size. The index approximates that order: row 0 holds requests not yet ranked and requests with a START, a terminal frame or a hole to send, and row `r > 0` holds requests with `2^(r - 1)` to `2^r - 1` fragments left. A round takes the lowest row that files a request and cycles within the row from the row's cursor. The core ranks a request from its record when a round considers it, so a row is a claim the round checks before it acts on it.
//!
//! Invariants owned by this module:
//!
//! - Every filed slot has its bit set in exactly one row, the row [`Order::filed`] names, and each row's count is its population; the core files a slot exactly while its ready bit is set.
//! - A row's cursor moves only through [`Order::pass`] and [`Order::rest`], so the requests of one row take turns in cyclic slot order whatever the other rows do.
//! - Filing and moving a slot cost a constant number of word operations, and finding the next slot costs one scan of at most [`RANKS`] counts and one wrapping scan of a row's words from its cursor, the scan the ready set's own search makes, whatever the number of ready requests.

use super::serve::next_set_wrapping;

/// Rows of the index: row 0 and one row for each power of two of fragments left, the last holding every count from `2^(RANKS - 2)` up.
pub(super) const RANKS: usize = 18;

/// The ready set filed by rank.
#[derive(Debug, Clone)]
pub(super) struct Order {
    /// `RANKS` rows of `words` words, row `r` at `r * words`: one bit per table slot.
    rows: Box<[u64]>,
    words: usize,
    /// The row each filed slot's bit is in.
    filed: Box<[u8]>,
    /// The bits set in each row.
    counts: [u32; RANKS],
    /// The first slot each row's next visit considers.
    cursors: [u32; RANKS],
}

impl Order {
    /// An empty index over `slots` table slots in `words` words a row.
    pub(super) fn new(slots: u32, words: usize) -> Self {
        Self {
            rows: vec![0; RANKS * words].into_boxed_slice(),
            words,
            filed: vec![0; slots as usize].into_boxed_slice(),
            counts: [0; RANKS],
            cursors: [0; RANKS],
        }
    }

    /// Bytes an index over `slots` slots in `words` words a row allocates.
    pub(super) fn bytes(slots: u32, words: usize) -> usize {
        RANKS * words * size_of::<u64>() + slots as usize
    }

    /// The row of rank `rank`, its last row for a rank past it.
    fn row(rank: u8) -> usize {
        usize::from(rank).min(RANKS - 1)
    }

    /// Files unfiled `slot` under `rank`.
    #[inline]
    pub(super) fn file(&mut self, slot: u32, rank: u8) {
        let (row, at) = (Self::row(rank), slot as usize);
        let word = &mut self.rows[row * self.words + at / 64];
        debug_assert_eq!(*word & (1 << (at % 64)), 0, "a slot is filed once");
        *word |= 1 << (at % 64);
        self.filed[at] = row as u8;
        self.counts[row] += 1;
    }

    /// Takes filed `slot` out of its row.
    #[inline]
    pub(super) fn unfile(&mut self, slot: u32) {
        let at = slot as usize;
        let row = usize::from(self.filed[at]);
        let word = &mut self.rows[row * self.words + at / 64];
        debug_assert_ne!(*word & (1 << (at % 64)), 0, "only a filed slot leaves");
        *word &= !(1 << (at % 64));
        self.counts[row] -= 1;
    }

    /// The row filed `slot` is in.
    #[inline]
    pub(super) fn filed(&self, slot: u32) -> u8 {
        self.filed[slot as usize]
    }

    /// Moves filed `slot` to the row of `rank` and returns whether it changed rows.
    #[inline]
    pub(super) fn refile(&mut self, slot: u32, rank: u8) -> bool {
        let moves = usize::from(self.filed(slot)) != Self::row(rank);
        if moves {
            self.unfile(slot);
            self.file(slot, rank);
        }
        moves
    }

    /// The lowest row that files a slot, with the first slot it files at or after its cursor, wrapping.
    #[inline]
    pub(super) fn lowest(&self) -> Option<(u8, u32)> {
        let row = self.counts.iter().position(|&count| count != 0)?;
        let bits = &self.rows[row * self.words..(row + 1) * self.words];
        next_set_wrapping(bits, self.cursors[row]).map(|slot| (row as u8, slot))
    }

    /// Moves row `row`'s cursor past `slot`, of `slots` table slots, and returns where the cursor stood.
    #[inline]
    pub(super) fn pass(&mut self, row: u8, slot: u32, slots: u32) -> u32 {
        let next = if slot + 1 == slots { 0 } else { slot + 1 };
        std::mem::replace(&mut self.cursors[usize::from(row)], next)
    }

    /// Rests the cursor of rank `rank`'s row at `slot`, so the row's next visit considers that slot first.
    #[inline]
    pub(super) fn rest(&mut self, rank: u8, slot: u32) {
        self.cursors[Self::row(rank)] = slot;
    }

    /// Checks that the rows partition `ready`: each ready slot has its bit in the row it is filed under and in no other, no other bit is set, and each count is its row's population.
    #[cfg(test)]
    pub(super) fn check(&self, ready: &[u64]) {
        let mut union = vec![0u64; self.words];
        for row in 0..RANKS {
            let bits = &self.rows[row * self.words..(row + 1) * self.words];
            let population: u32 = bits.iter().map(|word| word.count_ones()).sum();
            assert_eq!(self.counts[row], population, "row {row}'s count");
            for (at, (all, word)) in union.iter_mut().zip(bits).enumerate() {
                assert_eq!(*all & word, 0, "a slot of word {at} is in two rows");
                *all |= word;
                for bit in (0..64).filter(|bit| word & (1 << bit) != 0) {
                    assert_eq!(usize::from(self.filed[at * 64 + bit]), row, "slot's row");
                }
            }
        }
        assert_eq!(union, ready, "the rows hold exactly the ready slots");
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    /// The lowest row with a slot is served first, a row cycles from its own cursor, and a refiled slot moves rows without changing the counts' sum.
    #[test]
    fn the_lowest_row_goes_first_and_a_row_cycles_from_its_cursor() {
        let mut order = Order::new(130, 3);
        assert_eq!(order.lowest(), None);
        for (slot, rank) in [(5, 3), (70, 3), (129, 3), (9, 7), (64, 40)] {
            order.file(slot, rank);
        }
        assert_eq!(order.filed(64), (RANKS - 1) as u8, "a rank past the rows");
        assert_eq!(order.lowest(), Some((3, 5)));
        assert_eq!(order.pass(3, 5, 130), 0);
        assert_eq!(order.lowest(), Some((3, 70)));
        order.pass(3, 70, 130);
        assert_eq!(order.lowest(), Some((3, 129)));
        assert_eq!(
            order.pass(3, 129, 130),
            71,
            "the cursor wraps past the last slot"
        );
        assert_eq!(order.lowest(), Some((3, 5)));
        order.rest(3, 70);
        assert_eq!(order.lowest(), Some((3, 70)));
        // A lower row takes the round whatever the cursors of the rows above it.
        assert!(order.refile(129, 1));
        assert!(!order.refile(129, 1), "a slot already in the row stays");
        assert_eq!(order.lowest(), Some((1, 129)));
        order.unfile(129);
        order.unfile(5);
        order.unfile(70);
        assert_eq!(order.lowest(), Some((7, 9)));
        order.unfile(9);
        assert_eq!(order.lowest(), Some(((RANKS - 1) as u8, 64)));
        let mut ready = [0u64; 3];
        ready[1] = 1;
        order.check(&ready);
    }
}
