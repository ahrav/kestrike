//! The named extents' places and the blocks that the recording disk writes there.

use serde::{Deserialize, Serialize};

use super::form::{EXTENTS, NAMED_BYTES, UNIT};

/// The first bytes of the named extents: the [`EXTENTS`] units directly below the byte bound `bound`, or `None` where
/// that many do not lie below it.
pub(super) fn extents(bound: u64) -> Option<[u64; EXTENTS]> {
    let first = bound.checked_sub(NAMED_BYTES)?;
    Some(std::array::from_fn(|at| first + (at * UNIT) as u64))
}

/// The named extents as `[start, end)` in bytes of the device, in their order.
pub(super) type Ranges = [[u64; 2]; EXTENTS];

/// The ranges of [`extents`] below `bound`.
pub(super) fn ranges(bound: u64) -> Option<Ranges> {
    extents(bound).map(|starts| starts.map(|start| [start, start + UNIT as u64]))
}

/// What a block written to a named extent is for: a write of the stream, the bytes an overwrite verifies, or the write of
/// an owner that lost its registration.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "lowercase")]
pub(super) enum Tag {
    Pending,
    Verified,
    Late,
}

impl Tag {
    const ALL: [Self; 3] = [Self::Pending, Self::Verified, Self::Late];

    fn bytes(self) -> [u8; 8] {
        match self {
            Self::Pending => *b"pending\0",
            Self::Verified => *b"verified",
            Self::Late => *b"late\0\0\0\0",
        }
    }
}

/// A block repeats one word of this many bytes: its tag, its session, its extent's index and its sequence
/// number, eight bytes each and each number little-endian, and then the name of its start.
const WORD: usize = 64;

/// The first digits of the digest of a start's record: that record holds the start's readings of its clocks, so two runs
/// on one volume differ in it where their sessions and their sequence numbers repeat.
pub(super) type Start = [u8; 32];

/// `start_of` names in a block the start whose record has the SHA-256 `started`.
pub(super) fn start_of(started: &str) -> Start {
    started
        .as_bytes()
        .first_chunk()
        .copied()
        .unwrap_or_default()
}

/// The content of one named extent. `sequence` numbers the disk's writes of a tenure from 1, so two blocks of
/// one tenure are never equal, and `start` names the tenure's start, so a block that an earlier run left on the volume is
/// none of this one's.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(super) struct Block {
    pub(super) tag: Tag,
    pub(super) session: u64,
    pub(super) extent: u64,
    pub(super) sequence: u64,
    pub(super) start: Start,
}

impl Block {
    fn word(&self) -> [u8; WORD] {
        let mut word = [0; WORD];
        word[..8].copy_from_slice(&self.tag.bytes());
        word[8..16].copy_from_slice(&self.session.to_le_bytes());
        word[16..24].copy_from_slice(&self.extent.to_le_bytes());
        word[24..32].copy_from_slice(&self.sequence.to_le_bytes());
        word[32..].copy_from_slice(&self.start);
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

    /// The block whose word `word` is, or `None` where it starts with no tag of [`Tag`].
    fn of(word: &[u8; WORD]) -> Option<Self> {
        let member = |at: usize| std::array::from_fn(|byte| word[at + byte]);
        let number = |at| u64::from_le_bytes(member(at));
        let tag = Tag::ALL.into_iter().find(|tag| tag.bytes() == member(0))?;
        Some(Self {
            tag,
            session: number(8),
            extent: number(16),
            sequence: number(24),
            start: std::array::from_fn(|byte| word[32 + byte]),
        })
    }

    /// `differs` is the first byte at which `unit` is not this block, or `None` where every byte is equal.
    pub(super) fn differs(&self, unit: &[u8; UNIT]) -> Option<Differs> {
        let word = self.word();
        let offset = (0..UNIT).find(|&at| unit[at] != word[at % WORD])?;
        let start = offset - offset % WORD;
        let carried = Self::of(&std::array::from_fn(|byte| unit[start + byte]));
        Some(Differs {
            offset: offset as u64,
            tag: carried.map(|block| block.tag),
            session: carried.map(|block| block.session),
            sequence: carried.map(|block| block.sequence),
        })
    }
}

/// Where a named extent differs from its verified block: the first differing byte, and the tag, the session and the
/// sequence number that the word that holds it reads as. A whole word of a block names one write of the cycle, and the
/// fields do not show that the word is whole. Where all three are the expected block's own, they leave open which start
/// wrote the word: that of an earlier run on the volume has another start in it, and a damaged byte elsewhere leaves the
/// three as they are. All three are null where it starts with no tag of [`Tag`].
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
pub(super) struct Differs {
    pub(super) offset: u64,
    pub(super) tag: Option<Tag>,
    pub(super) session: Option<u64>,
    pub(super) sequence: Option<u64>,
}
