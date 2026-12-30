//! Refault marks: whether requests ask for the keys that eviction took last.
//!
//! The table is direct mapped. A fingerprint's high bits choose one mark and its low 32 bits are the mark's tag,
//! with zero standing for an empty mark and a tag of zero stored as one. An eviction stores its victim's tag over
//! whatever the mark held, so each mark holds the newest eviction that chose it, and a mark stands through `d`
//! later evictions with odds `(1 - 1 / marks)^d`. A request that finds no object under its key and finds the
//! key's tag in its mark is an ask: a request that the evicted object would have served. A mark stays where an
//! ask finds it, so each such request of a key counts until a later eviction takes the mark.
//!
//! The asks decide one thing, in [`Refaults::asked_for`]: whether a sweep of the eviction hand that has counted
//! its victims returns to the tail. A sweep that no request has answered with an ask for one in
//! [`VICTIMS_AN_ASK`] of its victims goes on in SIEVE's order, since nothing has shown that its victims left
//! ahead of a reader.
//!
//! A mark names no slot and no incarnation and grants no right. A tag that two keys share, a mark that a racing
//! eviction replaced and a table whose allocation failed each move a count by one request at the most, and the
//! count moves nothing but the place where the hand turns.
//!
//! The table is four bytes for each [`SLOTS_A_MARK`] slots of the volume, on the heap and outside the engine
//! budget. A volume's attach allocates it, and the first eviction of a storage that no attach reached.

use std::sync::OnceLock;
use std::sync::atomic::{AtomicU32, AtomicU64, Ordering};

/// Slots of the volume for each mark of the table.
const SLOTS_A_MARK: usize = 4;

/// The victims of a sweep for each ask that lets the sweep return to the tail: a sweep returns once requests
/// have asked for one in `VICTIMS_AN_ASK` of the victims it has counted.
pub(super) const VICTIMS_AN_ASK: u64 = 24;

#[derive(Debug)]
pub(super) struct Refaults {
    marks: OnceLock<Box<[AtomicU32]>>,
    /// The asks over the table's life.
    asks: AtomicU64,
    /// `asks` as the hand's last return to the tail read it.
    asks_at_return: AtomicU64,
}

impl Refaults {
    pub(super) const fn none() -> Self {
        Self {
            marks: OnceLock::new(),
            asks: AtomicU64::new(0),
            asks_at_return: AtomicU64::new(0),
        }
    }

    /// The marks of a volume of `slots` slots, which the first call allocates, or `None` where that allocation
    /// fails. A volume of fewer than [`SLOTS_A_MARK`] slots has a table of no marks.
    fn marks(&self, slots: usize) -> Option<&[AtomicU32]> {
        match self.marks.get() {
            Some(marks) => Some(marks),
            None => {
                let marks = super::place::zeroed(slots / SLOTS_A_MARK)?;
                Some(self.marks.get_or_init(|| marks))
            }
        }
    }

    /// Allocates the table of a volume of `slots` slots ahead of its first eviction.
    pub(super) fn allocate(&self, slots: usize) -> bool {
        self.marks(slots).is_some()
    }

    /// The mark `fingerprint` chooses and the tag it stores there, or `None` for a table of no marks.
    fn mark(marks: &[AtomicU32], fingerprint: u64) -> Option<(&AtomicU32, u32)> {
        let at = ((u128::from(fingerprint) * marks.len() as u128) >> 64) as usize;
        Some((marks.get(at)?, (fingerprint as u32).max(1)))
    }

    /// Marks the eviction of the resident whose key hashed to `fingerprint`, on a volume of `slots` slots.
    pub(super) fn evicted(&self, slots: usize, fingerprint: u64) {
        let marks = self.marks(slots);
        if let Some((mark, tag)) = marks.and_then(|marks| Self::mark(marks, fingerprint)) {
            mark.store(tag, Ordering::Relaxed);
        }
    }

    /// Counts an ask where the table holds the eviction of `fingerprint`'s key. The caller's request found no
    /// object under that key. The call allocates nothing and takes no gate.
    #[inline]
    pub(super) fn asked(&self, fingerprint: u64) {
        let marks = self.marks.get();
        if let Some((mark, tag)) = marks.and_then(|marks| Self::mark(marks, fingerprint))
            && mark.load(Ordering::Relaxed) == tag
        {
            self.asks.fetch_add(1, Ordering::Relaxed);
        }
    }

    /// The asks over the table's life, which a maintenance call's inputs hold.
    pub(super) fn asks(&self) -> u64 {
        self.asks.load(Ordering::Relaxed)
    }

    /// Whether the asks since the hand's last return to the tail are at least one in [`VICTIMS_AN_ASK`] of
    /// `victims`, the victims that its sweep has counted since.
    pub(super) fn asked_for(&self, victims: u64) -> bool {
        let asks = self.asks.load(Ordering::Relaxed);
        let since = asks.wrapping_sub(self.asks_at_return.load(Ordering::Relaxed));
        since.saturating_mul(VICTIMS_AN_ASK) >= victims
    }

    /// Records the hand's return to the tail: the asks ahead of it answer no later sweep.
    pub(super) fn returned(&self) {
        let asks = self.asks.load(Ordering::Relaxed);
        self.asks_at_return.store(asks, Ordering::Relaxed);
    }
}
