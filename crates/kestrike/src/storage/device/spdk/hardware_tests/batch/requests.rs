//! One batch, its rows and the digest of their work.
//!
//! The fills are the keys from 0 up, one each at version 1 in the class the cell's pattern gives the key for the seed. The hits are keys that `SplitMix64` on the seed draws below the count of fills. [`work`] folds what each request moved in the order of the rows, so the digest is the same for every order in which the requests ended. A hit adds its key, the count of its bytes and their checksum. A fill adds its key and the record length of its class, so a row of fills follows the seed through the class the pattern draws for each key.

use super::super::cell::ops::{Op, Request};
use super::super::cell::owner::Shape;
use super::super::cell::pattern::Pattern;
use super::super::cell::timed;
use super::sums::Slot;
use crate::storage::Crc32c;
use crate::storage::seeded::SplitMix64;

/// The row a run measures.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(super) enum Row {
    Fill,
    Hit,
}

impl Row {
    pub(super) fn word(self) -> &'static str {
        match self {
            Self::Fill => "fill",
            Self::Hit => "hit",
        }
    }

    pub(super) fn parse(word: &str) -> Option<Self> {
        [Self::Fill, Self::Hit]
            .into_iter()
            .find(|row| row.word() == word)
    }
}

/// One batch: the row, the pattern of the seed over the keys `0..fills`, the two counts, the shape of the tenure and the reading of the monotonic clock at which the run's limit passes.
///
/// A batch that a run sends holds `pattern` over `shape.classes`, in their order, and over `fills` keys, and counts one request or more: the pattern gives a request its class and the shape that class's lengths. The run refuses another batch ahead of its first act. Its caller bounds the two counts: the rows of a stretch stand in memory together.
#[derive(Debug, Clone)]
pub(super) struct Batch {
    pub(super) row: Row,
    pub(super) pattern: Pattern,
    pub(super) fills: u64,
    pub(super) hits: u64,
    pub(super) shape: Shape,
    pub(super) limit_us: u64,
}

impl Batch {
    /// The count of the requests the row counts: the fills of row `fill` and the hits of row `hit`.
    pub(super) fn count(&self) -> u64 {
        match self.row {
            Row::Fill => self.fills,
            Row::Hit => self.hits,
        }
    }
}

fn row(pattern: &Pattern, op: Op, key: u64) -> timed::Row {
    let request = Request {
        op,
        key,
        version: 1,
        class: pattern.class(key),
    };
    timed::Row {
        offset_us: None,
        request,
    }
}

/// The fills of the keys `0..count` in key order.
pub(super) fn fills(pattern: &Pattern, count: u64) -> Vec<timed::Row> {
    (0..count).map(|key| row(pattern, Op::Fill, key)).collect()
}

/// `count` gets in the order of the draws, each of a key below `filled`.
///
/// # Panics
///
/// If `filled` is zero and `count` is not.
pub(super) fn hits(pattern: &Pattern, filled: u64, count: u64) -> Vec<timed::Row> {
    let mut draws = SplitMix64::new(pattern.seed);
    let drawn = (0..count).map(|_| row(pattern, Op::Get, draws.below(filled)));
    drawn.collect()
}

/// The CRC-32C over `slots` in their order, or `None` where a slot is empty. Each slot adds its key and its bytes as little-endian 64-bit numbers, and a get its checksum behind them as a little-endian 32-bit number.
pub(super) fn work(slots: &[Option<Slot>]) -> Option<u32> {
    let mut digest = Crc32c::detect().start();
    for slot in slots {
        let slot = slot.as_ref()?;
        digest.update(&slot.key.to_le_bytes());
        digest.update(&slot.bytes.to_le_bytes());
        if let Some(sum) = slot.sum {
            digest.update(&sum.to_le_bytes());
        }
    }
    Some(digest.finish())
}
