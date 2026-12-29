//! Tail pair: a delta block that seals short of its room is written again with the changes that came since, by
//! turns at its own unit and at the next one, so a block takes records until it is full while each seal still
//! writes one whole block.
//!
//! The module holds the placement of a block's copies and the read of a pair alone. The suffix log, the volume's
//! delta writer and the warm load write and read each block once, at its own unit, through `delta`.
//!
//! Invariants owned by this module:
//!
//! - GROWS: a copy of a block holds the parts of the copy before it, in their order, and behind them the parts
//!   that came since, so of two copies of one block the one with more parts holds every record of the other.
//! - ALTERNATE: a block's first copy goes to the unit of its own LSN, its home, and each later copy to the other
//!   unit of the pair than the copy before it: the unit of the next LSN, its spare, and its home by turns. A
//!   writer that sends a copy only behind the persisted write of the copy before it therefore sends each copy to
//!   a unit that holds no part the pair's other unit lacks, and a landing that tears, whatever it leaves of that
//!   unit, costs no record that a persisted copy held (Lampson and Sturgis, *Crash Recovery in a Distributed Data
//!   Storage System*, 1979, stable storage: a page kept as two copies that are never written at once).
//! - HOME-LAST: a block closes with a copy of all its parts at home. The next block's first copy goes to this
//!   block's spare, and [`TailPair::flush`] queues it behind that home copy: a block whose last copy stands at
//!   its spare when it closes is queued home once more first.
//! - NO-SPLIT: a record that does not fit the open block whole closes it and starts in the next, so only a record
//!   wider than a block spans blocks, and a copy of a block that is not yet full ends at a record's end and
//!   reads as `delta` reads a block sealed once.
//! - LONGEST: [`resolve`] reads a block as the copy with the most parts among the two units of its pair that
//!   read as that block, and refuses a pair whose copies break GROWS.
//!
//! ALTERNATE rests on a premise of the device that the module does not hold: a write whose success the device
//! posted changes its unit no later (COMPLETED-LANDS-NO-LATER of `docs/storage-assumptions.md`, which the duties
//! take for a shard that only its own host reaches and for no shard of shared reach). Under it the copy that a
//! unit held two writes ago cannot land again over the copy it holds. A write that ends with no posted success
//! may still land (STOPPED-ENDS-LANDING of the same record), and where it lands behind a later copy at its unit
//! the pair reads without the parts that the later copy added. No rule of the module ends a block's copies at
//! such a write, as `SuffixLog::failed` ends a ring's second use of a unit.
//!
//! A copy is a delta block as `delta` encodes it under the log's block write: the block's header, identity and
//! chunk checksum over the open payload's parts and the zeros behind them. No byte tells a copy from a block
//! sealed once. Under `BlockWrite::Sealed` every copy of a block carries the block's one write identity in its
//! sectors, so a landing that tears can leave a unit whose sectors are of two copies and all pass the identity
//! check; the chunk checksum covers every sector behind the header, so such a unit reads as the block only where
//! its bytes are one copy's. The last unit of a region is no block's home, since it has no unit behind it for a
//! spare.

use std::collections::VecDeque;

use super::delta::{Block, BlockHole, Decoded, Packer, open, room_under};
use crate::storage::device::BlockWrite;
use crate::storage::record::Crc32c;

/// One write of the log: the payload of block `lsn` as it stood at a flush, for the unit of LSN `place`.
#[derive(Debug, Clone, PartialEq, Eq)]
pub(crate) struct BlockCopy {
    pub(crate) lsn: u64,
    pub(crate) place: u64,
    pub(crate) payload: Vec<u8>,
}

/// Packs records into block payloads as `delta::Packer` packs them, and queues at each
/// [`flush`](Self::flush) the copies that carry the blocks to their units.
#[derive(Debug)]
pub(crate) struct TailPair {
    packer: Packer,
    /// The LSN of the oldest block with a copy to come: the packer's first sealed payload, or its open one.
    lsn: u64,
    /// The copies of block `lsn` queued so far.
    copies: u32,
    /// The payload of the last copy queued, read only while `copies` is above zero.
    last: Vec<u8>,
    seq: u64,
    /// The copies no write has taken, oldest first. A writer sends one at a time, each behind the persisted
    /// write of the one before it.
    pub(crate) queue: VecDeque<BlockCopy>,
}

impl TailPair {
    /// A log of blocks under `write` whose first block takes LSN `lsn` and whose first record takes sequence 0.
    pub(crate) fn under(write: BlockWrite, lsn: u64) -> Self {
        Self {
            packer: Packer::under(write),
            lsn,
            copies: 0,
            last: Vec::new(),
            seq: 0,
            queue: VecDeque::new(),
        }
    }

    /// Appends the record of kind byte `kind` and body `body` under the next sequence.
    pub(crate) fn push(&mut self, kind: u8, body: &[u8]) {
        // NO-SPLIT: a record that would continue in the next block starts there.
        let held = self.packer.open.len();
        let split = |(_, parts): (usize, u16)| parts > 1;
        if held > 0 && Packer::plan(self.packer.write(), held, body.len()).is_some_and(split) {
            self.packer.seal();
        }
        let fill = |out: &mut Vec<u8>| out.extend_from_slice(body);
        self.packer.push(self.seq, (kind, body.len()), fill);
        self.seq += 1;
    }

    /// Queues a copy of each block that holds a part no queued copy of it holds, the closed blocks first.
    pub(crate) fn flush(&mut self) {
        while let Some(closed) = self.packer.sealed.pop_front() {
            if self.copies == 0 || closed != self.last {
                self.copy(closed.clone());
            }
            // HOME-LAST: an even count of copies leaves the last one at the spare.
            if self.copies.is_multiple_of(2) {
                self.copy(closed);
            }
            (self.lsn, self.copies) = (self.lsn + 1, 0);
        }
        if !self.packer.open.is_empty() {
            let mut tail = self.packer.open.clone();
            tail.resize(room_under(self.packer.write()), 0);
            if self.copies == 0 || tail != self.last {
                self.copy(tail);
            }
        }
    }

    fn copy(&mut self, payload: Vec<u8>) {
        // ALTERNATE: the first, third and fifth copies go home, the second and fourth to the spare.
        let place = self.lsn + u64::from(self.copies % 2);
        self.copies += 1;
        self.last.clone_from(&payload);
        let lsn = self.lsn;
        self.queue.push_back(BlockCopy {
            lsn,
            place,
            payload,
        });
    }
}

/// Reads block `expected` under `write` for a reader of session `reader` from its pair: `home`, the unit of its
/// LSN, and `spare`, the unit of the next LSN. A unit that reads as the block holds its gathered payload
/// afterwards, as [`open`] leaves it.
///
/// # Errors
///
/// What [`open`] reports of `home` where neither unit reads as the block, and `Content` where both do and the
/// copy with fewer parts is not the first parts of the other (GROWS).
pub(crate) fn resolve<'a>(
    crc: Crc32c,
    write: BlockWrite,
    expected: Block,
    reader: u64,
    home: &'a mut [u8],
    spare: &'a mut [u8],
) -> Result<Decoded<'a>, BlockHole> {
    let at_home = open(crc, write, expected, reader, home, Vec::new());
    let Ok(at_spare) = open(crc, write, expected, reader, spare, Vec::new()) else {
        return at_home;
    };
    let Ok(at_home) = at_home else {
        return Ok(at_spare);
    };
    let (less, more) = if at_home.len() < at_spare.len() {
        (at_home, at_spare)
    } else {
        (at_spare, at_home)
    };
    if more[..less.len()] == less[..] {
        Ok(more)
    } else {
        Err(BlockHole::Content)
    }
}

#[cfg(test)]
#[path = "tail_pair_tests.rs"]
mod tests;
