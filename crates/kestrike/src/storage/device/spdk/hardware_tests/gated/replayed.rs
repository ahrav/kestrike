//! The count of the suffix records that a restart's recovery read whole, for the start's record.
//!
//! The cache's recovery report states no such count. The gated owner takes it from the recovery's own reads: its
//! driver wrapper hands over the bytes of each journal block that such a read returned, and the count walks them
//! by the shard record that the restart's load took its cut and its suffixes from, with the cache's own range of each
//! suffix and its own decoder. It takes nothing from the cache's replay, so it does not show that the replay applied
//! a record.
//!
//! Invariants:
//!
//! - NO-COMMAND: The count submits no device command and holds none back. A read's bytes are copied at the read's
//!   completion, ahead of that completion's hand-over to the cache.
//! - RESTART-ALONE: Reads are taken from [`Replayed::begun`], which a restart's vetting step calls, until the first
//!   serving turn behind the open ends the count. Every other read passes unseen, and so does each read of a restart
//!   whose record names no checkpoint, which opens cold and replays nothing.
//! - AHEAD-OF-A-HOLE: The count holds each record that decodes whole ahead of its suffix's first hole. Behind an
//!   open that installed the load, those are the records that the replay had to apply.

use std::cell::RefCell;
use std::collections::BTreeMap;

use crate::failover::records::{Layout, ShardRecord, delta_blocks};
use crate::net::ownership::Shard;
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
    layout: Layout,
    /// The bytes of each unit of the delta region that a read of the recovery returned, the latest read's.
    blocks: BTreeMap<u64, Vec<u8>>,
}

impl Replayed {
    pub(crate) fn begun(&self, record: &ShardRecord, layout: &Layout) {
        let journal = record.checkpoint.map(|_| Journal {
            layout: *layout,
            blocks: BTreeMap::new(),
        });
        *self.0.borrow_mut() = journal;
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

    /// Ends the count and returns it over the suffixes of `loaded`, the record that the load took its cut and its
    /// suffixes from. The vetting step's record can be an earlier one. It returns `None` where no count was begun and
    /// where no read returned a block of those suffixes that the walk came to.
    pub(crate) fn counted(&self, loaded: &ShardRecord) -> Option<u64> {
        self.0.take()?.records(loaded)
    }

    pub(crate) fn ended(&self) {
        self.0.take();
    }
}

impl Journal {
    /// The first unit of the delta region.
    fn first(&self) -> u64 {
        self.layout.units - delta_blocks(&self.layout)
    }

    fn records(&self, loaded: &ShardRecord) -> Option<u64> {
        let ancestry = loaded.ancestry.as_slice();
        let ranges = replayed(ancestry, loaded.cut, &self.layout);
        let sessions = ancestry.iter().map(|suffix| suffix.session);
        let whole = |(session, lsns)| self.whole((loaded.shard, session), lsns);
        sessions.zip(ranges).map(whole).sum()
    }

    /// The records of the suffix of `session` that decode whole in the blocks `lsns`, ahead of the first block
    /// or record that does not. `None` where no read returned a block ahead of that one.
    fn whole(&self, (shard, session): (Shard, u64), lsns: std::ops::Range<u64>) -> Option<u64> {
        let crc = Crc32c::detect();
        let (first, region) = (self.first(), delta_blocks(&self.layout));
        let (mut assembler, mut count) = (Assembler::default(), 0);
        for lsn in lsns {
            let block = self.blocks.get(&(first + lsn % region))?;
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
                return Some(count);
            };
            for part in parts {
                match assembler.feed(part) {
                    Ok(Some(body)) if Record::decode(part.0.kind, &body).is_some() => count += 1,
                    Ok(None) => {}
                    Ok(Some(_)) | Err(_) => return Some(count),
                }
            }
        }
        Some(count)
    }
}
