//! The session floor of the root pair: the one root a warm tenure writes, and the proof the pair gives a later start
//! that the shard record went back.
//!
//! - RECORD-ABOVE-ROOTS: a root carries its writer's session as its generation, and in a store that only goes forward
//!   the record a warm start reads names that session or a later one. A cold tenure writes its RESET roots under a
//!   record that names no checkpoint, and the first checkpoint named after it carries that tenure's session or a later
//!   one. A warm tenure writes its root once its suffix log holds a record, and the log opens behind the committed write
//!   of the record that names its suffix. A Publish drops a suffix only for a checkpoint of an equal or later session.
//!   So where both slots were read, a valid root above every session the record names shows that the record went back:
//!   another tenure can have written the volume under the session a next start takes (NO-REISSUE), and the coverage
//!   pages went back with the record. The warm bootstrap then ends [`RecordBehind`](MetadataOutcome::RecordBehind)
//!   ahead of its first slot read and writes nothing. The proof lies in the pair and the record alone, so each later
//!   start and each other host ends the same way, whatever its own session, while both stand. A root names no shard:
//!   where another shard's root or another volume's stands in the pair, the pair reads as a record that went back.
//! - READ-TWICE: a slot whose read returned no valid root is read a second time ahead of that proof and of this tenure's
//!   root, and two reads that differ end the start as over an unread device. So one read whose wrong bytes show no valid
//!   root neither hides a whole one nor has the tenure write over it. A read that returns an earlier root of its slot,
//!   whole and in its place, is taken for what the slot holds.
//! - FLOOR-BEFORE-JOURNAL: a warm tenure stages no suffix block before its root persisted, spent its tries or kept the
//!   first block waiting for [`WAIT_NS`]. So each session under which a volume holds a suffix block stands at or below
//!   the highest root, where the device took that root in time. The root goes out at the log's first record, while that
//!   record's block gathers or rests for room, so a tenure that records no change writes no root.
//! - A root ends no tenure and holds no journal: behind either bound the blocks go out with no root of this tenure. A
//!   write that outlasts the wait keeps its buffer and the root cell to its end, which then changes nothing. Such a
//!   root, sent or only staged, goes on beside the blocks: a late root still shows a record from ahead of its tenure.
//! - The root is a continuation root: it carries the highest valid root's history generation and content incarnation,
//!   and the empty range. It goes to the slot without that root, so a write that tears leaves the highest root whole.
//!
//! The pair shows nothing of a record that went back within the last tenure that wrote a root, of a tenure that wrote
//! none, or of a volume that went back with its record. A tenure writes none under an earlier build, where it records
//! no change, where its device takes no root in time, where its arena holds no buffer to spare for one, and where
//! [`continued`] finds no place for one. A slot whose read failed, or returned an earlier root of that slot, hides its
//! root behind a lower one in the other slot: the start can open behind a record that went back, and behind a read of an
//! earlier root this tenure's own can go over the hidden one. A pair of two format IDs that no committed label settles
//! shows none. A root write of an ended tenure that lands over its successor's root lowers the floor to the ended
//! tenure's session.

use super::super::device::{Disk, PoolKind};
use super::super::os::Platform;
use super::super::recovery::{
    FormatId, MetadataOutcome, Probed, Root, Slot, continued, encode_in, highest,
};
use super::attach::Volume;
use super::metadata::{Command, Metadata, ROOT, Target};
use crate::failover::serving::MetadataKind;

/// The LSN under which the root's write stands among the delta writes. Every block's LSN lies below it, at or below
/// `LSN_LIMIT`.
pub(super) const FLOOR: u64 = u64::MAX;

/// How long the first suffix block waits for the root, in nanoseconds from the root's first try.
const WAIT_NS: u64 = 1_000_000_000;

/// The root a warm tenure owes, with its slot and the volume's format ID.
#[derive(Debug)]
pub(super) struct Floor {
    slot: Slot,
    format: FormatId,
    root: Root,
    /// The refused tries of the root's write.
    pub(super) failed: u32,
    /// When the first suffix block stops waiting for the root.
    pub(super) until: u64,
}

impl<'s, 'a, P: Platform, D: Disk> Volume<'s, 'a, P, D> {
    /// How the pair ends a warm start whose record names no session as late as the highest root (RECORD-ABOVE-ROOTS).
    /// A slot that was not read can hold a root of another format ID, beside which the highest one proves nothing, so
    /// the start then ends as over an unread device and the next one reads both slots again.
    pub(super) fn record_behind(&self, a: &Probed, b: &Probed) -> Option<MetadataOutcome> {
        let source = self.metadata.warm_source.as_deref()?;
        let (_, _, root) = highest(a, b, self.authority.label)?;
        let outcome = match (a, b) {
            (None, _) => MetadataOutcome::SlotUnreadable { slot: Slot::A },
            (_, None) => MetadataOutcome::SlotUnreadable { slot: Slot::B },
            _ => MetadataOutcome::RecordBehind,
        };
        (root.generation > source.0.last_session()).then_some(outcome)
    }

    /// The root this tenure owes over the pair its warm bootstrap passed. `None` where [`continued`] gives none, where
    /// slot A records a longer unit, which can be a root of another layout, and where the arena holds fewer than four
    /// maintenance buffers: a root with no end keeps one for good, beside a block's and both of a paired pass.
    pub(super) fn floor_over(&self, a: &Probed, b: &Probed) -> Option<Box<Floor>> {
        let buffers = self.arena.config().pool(PoolKind::Maintenance).count;
        if self.metadata.wide_gate || buffers < 4 {
            return None;
        }
        let contracts = (self.storage.clock.encode(), self.storage.feed.encode());
        let session = self.authority.session().get();
        let (slot, format, root) = continued(a, b, self.authority.label, session, contracts)?;
        Some(Box::new(Floor {
            slot,
            format,
            root,
            failed: 0,
            until: u64::MAX,
        }))
    }

    /// Stages the owed root at `now`, under the admission of a suffix block and in its buffer, and returns whether it did.
    pub(super) fn stage_floor(&mut self, now: u64) -> bool {
        let Some(floor) = self.metadata.floor.as_deref() else {
            return false;
        };
        let area = &self.metadata.area;
        let buffer = (self.metadata_authorized(MetadataKind::CheckpointUnit))
            .then(|| self.arena.acquire(PoolKind::Maintenance).ok());
        let Some(mut buffer) = buffer.flatten() else {
            return false;
        };
        let block = &mut buffer.bytes_mut()[..area.layout().unit as usize];
        encode_in(self.crc, area, floor.format, &floor.root, floor.slot, block);
        let at = (floor.slot.block(), floor.root.generation);
        let command = Command::staged(area, Target::Delta(FLOOR), at, buffer);
        if let Some(floor) = self.metadata.floor.as_deref_mut() {
            floor.until = floor.until.min(now.saturating_add(WAIT_NS));
        }
        self.metadata.stage(ROOT, command);
        true
    }
}

impl Metadata<'_> {
    /// Takes the end of the delta write under `lsn`. A block's waits in `delta` for the next delta stage. The root is
    /// owed no more once it persisted, or behind `metadata_retries + 1` refused tries of its own.
    pub(super) fn delta_ended(&mut self, lsn: u64, persisted: bool) {
        if lsn != FLOOR {
            self.delta = Some((lsn, persisted));
            return;
        }
        let retries = self.retries;
        self.floor.take_if(|floor| {
            let spent = persisted || floor.failed == retries;
            floor.failed += u32::from(!spent);
            spent
        });
    }

    /// When the owed root next needs the delta writer: now for a try, and at the end of the wait while one is out.
    pub(super) fn floor_due(&self) -> Option<u64> {
        let out = self.commands[ROOT].is_some();
        (self.floor.as_deref()).map(|floor| if out { floor.until } else { 0 })
    }
}
