//! The named extents' places and the blocks that the recording disk writes there.

use super::form::{EXTENTS, NAMED_BYTES, UNIT};

/// The first bytes of the named extents: the [`EXTENTS`] units directly below the byte bound `bound`, or `None` where
/// that many do not lie below it.
pub(super) fn extents(bound: u64) -> Option<[u64; EXTENTS]> {
    let first = bound.checked_sub(NAMED_BYTES)?;
    Some(std::array::from_fn(|at| first + (at * UNIT) as u64))
}

/// What a block written to a named extent is for: a write of the stream.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(super) enum Tag {
    Pending,
}

impl Tag {
    fn bytes(self) -> [u8; 8] {
        match self {
            Self::Pending => *b"pending\0",
        }
    }
}

/// A block repeats one word of this many bytes: its tag, its session, its extent's index and its sequence
/// number, eight bytes each and each number little-endian.
const WORD: usize = 32;

/// The content of one named extent. `sequence` numbers the disk's writes of a tenure from 1, so two blocks of
/// one tenure are never equal.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(super) struct Block {
    pub(super) tag: Tag,
    pub(super) session: u64,
    pub(super) extent: u64,
    pub(super) sequence: u64,
}

impl Block {
    fn word(&self) -> [u8; WORD] {
        let mut word = [0; WORD];
        word[..8].copy_from_slice(&self.tag.bytes());
        word[8..16].copy_from_slice(&self.session.to_le_bytes());
        word[16..24].copy_from_slice(&self.extent.to_le_bytes());
        word[24..].copy_from_slice(&self.sequence.to_le_bytes());
        word
    }

    pub(super) fn fill(&self, unit: &mut [u8]) {
        let word = self.word();
        for (at, byte) in unit.iter_mut().enumerate() {
            *byte = word[at % WORD];
        }
    }

    pub(super) fn bytes(&self) -> Vec<u8> {
        let mut unit = vec![0; UNIT];
        self.fill(&mut unit);
        unit
    }
}
