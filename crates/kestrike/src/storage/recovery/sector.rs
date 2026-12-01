//! One write identity binds the eight 512-byte sectors of a sealed metadata block.
//!
//! A block of a sealed area is one 4096-byte write over eight sectors, and a torn landing can leave each sector with the bytes of this write, of an earlier write to the same location, or of neither.
//!
//! SECTOR-IDENTITY: every sector of a sealed root slot, checkpoint unit and delta block carries the [`WriteId`] of the write that produced it. Sector 0 carries it in the block's header, in the two fields the table names, and each later sector carries it in its first [`TAG`] bytes. A reader admits the block only when the identity of every later sector equals the one its header carries, so a landing that holds whole sectors of two writes with different identities is refused whatever its crc reads.
//!
//! | Block | Session word | Sequence word |
//! |---|---|---|
//! | Root slot | the root's generation | the root sequence |
//! | Checkpoint unit | the capturing session | the allocation word `c·2^32 + j` |
//! | Delta block | the writing session | the LSN |
//!
//! One identity names one content at a location. A session belongs to one tenure (NO-REISSUE in the recovery module). A tenure writes one RESET root to each slot, encodes each checkpoint unit identity once (`UniqueCapture`) and seals each LSN once (UNIQUE-BLOCK), and every further attempt of such a write carries the same bytes.
//!
//! The block crc covers the sector identities. Readers accept a block containing a corrupt sector after sector 0 only if that sector's first [`TAG`] bytes match the header identity and the block crc matches.
//!
//! A checkpoint unit and a delta block hold their payload in the bytes the header and the identities leave: [`spread`] moves a payload that lies contiguous after the header into those bytes, and [`gather`] moves it back.

use super::checkpoint::UNIT_LEN;

pub(crate) const SECTOR: usize = 512;
pub(crate) const TAG: usize = 16;
const SECTORS: usize = UNIT_LEN / SECTOR;
const TAGS: usize = (SECTORS - 1) * TAG;

/// The identity of one write of a sealed block. The block's role determines the meaning of `session` and `sequence`.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) struct WriteId {
    pub(crate) session: u64,
    pub(crate) sequence: u64,
}

impl WriteId {
    fn bytes(self) -> [u8; TAG] {
        let mut bytes = [0; TAG];
        bytes[..8].copy_from_slice(&self.session.to_le_bytes());
        bytes[8..].copy_from_slice(&self.sequence.to_le_bytes());
        bytes
    }
}

pub(crate) fn stamp(block: &mut [u8], id: WriteId) {
    let tag = id.bytes();
    for sector in block.as_chunks_mut::<SECTOR>().0.iter_mut().skip(1) {
        sector[..TAG].copy_from_slice(&tag);
    }
}

/// The caller supplies the [`WriteId`] from sector 0's header.
pub(crate) fn stamped(block: &[u8], id: WriteId) -> bool {
    #[cfg(test)]
    if super::block::planted(super::block::Plant::SkipsIdentity) {
        return true;
    }
    let tag = id.bytes();
    block
        .as_chunks::<SECTOR>()
        .0
        .iter()
        .skip(1)
        .all(|sector| sector[..TAG] == tag)
}

pub(crate) const fn room(header: usize) -> usize {
    UNIT_LEN - header - TAGS
}

/// Moves the payload of `unit`, which lies contiguous in the [`room`] bytes after the `header`-byte record header, into the bytes the sector identities leave. The call leaves the identity bytes for [`stamp`].
///
/// # Panics
///
/// `spread` panics when `header >= SECTOR`.
pub(crate) fn spread(unit: &mut [u8; UNIT_LEN], header: usize) {
    assert!(
        header < SECTOR,
        "the record header lies in the first sector"
    );
    for sector in (1..SECTORS).rev() {
        let from = SECTOR * sector - (sector - 1) * TAG;
        let len = SECTOR - TAG;
        unit.copy_within(from..from + len, SECTOR * sector + TAG);
    }
}

/// [`gather`] restores the contiguous [`room`] payload bytes after the header and zeroes the final `TAGS` bytes of the unit.
///
/// # Panics
///
/// `gather` panics when `header >= SECTOR`.
pub(crate) fn gather(unit: &mut [u8; UNIT_LEN], header: usize) {
    assert!(
        header < SECTOR,
        "the record header lies in the first sector"
    );
    for sector in 1..SECTORS {
        let from = SECTOR * sector + TAG;
        let len = SECTOR - TAG;
        unit.copy_within(from..from + len, SECTOR * sector - (sector - 1) * TAG);
    }
    unit[UNIT_LEN - TAGS..].fill(0);
}
