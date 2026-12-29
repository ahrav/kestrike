//! The count of the suffix records that a restart's recovery replayed, for the start's record.
//!
//! The cache's recovery report states no such count. The gated owner takes it from the recovery's own reads: its
//! driver wrapper hands over the bytes of each journal block that such a read returned, and the count walks them
//! by the shard record that the restart read, with the cache's own range of each suffix and its own decoder.
//!
//! Invariants:
//!
//! - NO-COMMAND: The count submits no device command and holds none back. A read's bytes are copied at the read's
//!   completion, ahead of that completion's hand-over to the cache.
//! - RESTART-ALONE: Reads are taken from [`Replayed::begun`], which a restart's vetting step calls, until
//!   [`Replayed::counted`], which the first serving turn behind the open calls. Every other read passes unseen.
//! - AHEAD-OF-A-HOLE: The count holds each record that decodes whole ahead of its suffix's first hole. Behind an
//!   open that installed the load, those are the records whose removals and inserts the replay applied.

use std::cell::RefCell;
use std::collections::BTreeMap;

use crate::failover::records::{Layout, ShardRecord, delta_blocks};
use crate::storage::device::BlockWrite;
use crate::storage::record::Crc32c;
use crate::storage::recovery::delta::{self, Assembler, Block, Record};
use crate::storage::recovery::delta_replay::replayed;
use crate::storage::{DeviceRange, IO_UNIT};

const UNIT: u64 = IO_UNIT as u64;

/// One tenure's count, which its vetting step, its driver's wrapper and its serving turn share.
#[derive(Default)]
pub(crate) struct Replayed(RefCell<Option<Journal>>);

struct Journal {
    record: ShardRecord,
    layout: Layout,
    /// The bytes of each unit of the delta region that a read of the recovery returned, the latest read's.
    blocks: BTreeMap<u64, Vec<u8>>,
}

impl Replayed {
    pub(crate) fn begun(&self, record: &ShardRecord, layout: &Layout) {
        *self.0.borrow_mut() = Some(Journal {
            record: *record,
            layout: *layout,
            blocks: BTreeMap::new(),
        });
    }

    /// Whether the count takes the bytes of a read of `device`: a read inside the delta region of a begun count.
    pub(crate) fn takes(&self, device: DeviceRange) -> bool {
        (self.0.borrow().as_ref()).is_some_and(|journal| {
            let end = journal.layout.units * UNIT;
            device.start() >= journal.first() * UNIT && device.end() <= end
        })
    }

    pub(crate) fn read(&self, device: DeviceRange, bytes: &[u8]) {
        if let Some(journal) = self.0.borrow_mut().as_mut() {
            let (blocks, _) = bytes.as_chunks::<IO_UNIT>();
            let units = (device.start() / UNIT..).zip(blocks);
            (journal.blocks).extend(units.map(|(unit, block)| (unit, block.to_vec())));
        }
    }

    /// Ends the count and returns it, `None` where none was begun.
    pub(crate) fn counted(&self) -> Option<u64> {
        self.0.take().map(|journal| journal.records())
    }
}

impl Journal {
    /// The first unit of the delta region.
    fn first(&self) -> u64 {
        self.layout.units - delta_blocks(&self.layout)
    }

    fn records(&self) -> u64 {
        let ancestry = self.record.ancestry.as_slice();
        let ranges = replayed(ancestry, self.record.cut, &self.layout);
        let sessions = ancestry.iter().map(|suffix| suffix.session);
        (sessions.zip(ranges)).fold(0, |count, (session, lsns)| {
            count + self.whole(session, lsns)
        })
    }

    /// The records of the suffix of `session` that decode whole in the blocks `lsns`, ahead of the first block
    /// or record that does not.
    fn whole(&self, session: u64, lsns: std::ops::Range<u64>) -> u64 {
        let (crc, shard) = (Crc32c::detect(), self.record.shard);
        let (first, region) = (self.first(), delta_blocks(&self.layout));
        let (mut assembler, mut count) = (Assembler::default(), 0);
        for lsn in lsns {
            let Some(block) = self.blocks.get(&(first + lsn % region)) else {
                return count;
            };
            let expected = Block {
                shard,
                session,
                lsn,
            };
            let verified =
                |write: &BlockWrite| delta::verifies(crc, *write, expected, session, block);
            let mut unit = block.clone();
            let parts = ([BlockWrite::Atomic, BlockWrite::Sealed]
                .into_iter()
                .find(verified))
            .and_then(|write| {
                delta::open(crc, write, expected, session, &mut unit, Vec::new()).ok()
            })
            .filter(|parts| assembler.admit(parts).is_ok());
            let Some(parts) = parts else {
                return count;
            };
            for part in parts {
                match assembler.feed(part) {
                    Ok(Some(body)) if Record::decode(part.0.kind, &body).is_some() => count += 1,
                    Ok(None) => {}
                    Ok(Some(_)) | Err(_) => return count,
                }
            }
        }
        count
    }
}
