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
//!   serving turn behind the open ends the count. A pick of the driver's wrapper that unwinds beside an outstanding
//!   read of the journal, or beside an armed cut's ring, ends it too, with no figure ([`super::relay`]), and a
//!   restart that opens warm behind it ends with the fault `replayed records`. Every other read passes unseen. A
//!   restart begins the count whatever its vetted record names, since its load follows a later read of the record.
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
    pub(crate) fn begun(&self, layout: &Layout) {
        *self.0.borrow_mut() = Some(Journal {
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

    /// Ends the count and returns it over the suffixes of `loaded`, the record that the load took its cut and its
    /// suffixes from, in blocks of the encoding `seal`, the attach's own. The vetting step's record can be an earlier
    /// one. It returns `None` where no count stands, where `layout`, the load's, is another than the one the count was
    /// begun with, and where no read returned a block that the walk came to.
    pub(crate) fn counted(
        &self,
        (loaded, layout): (&ShardRecord, &Layout),
        seal: (Crc32c, BlockWrite),
    ) -> Option<u64> {
        let journal = self.0.take().filter(|journal| journal.layout == *layout)?;
        journal.records(loaded, seal)
    }

    /// Ends the count with no figure.
    pub(crate) fn ended(&self) {
        self.0.take();
    }
}

impl Journal {
    /// The first unit of the delta region.
    fn first(&self) -> u64 {
        self.layout.units - delta_blocks(&self.layout)
    }

    fn records(&self, loaded: &ShardRecord, seal: (Crc32c, BlockWrite)) -> Option<u64> {
        let ancestry = loaded.ancestry.as_slice();
        let ranges = replayed(ancestry, loaded.cut, &self.layout);
        let sessions = ancestry.iter().map(|suffix| suffix.session);
        let whole = |(session, lsns)| self.whole((loaded.shard, session), lsns, seal);
        sessions.zip(ranges).map(whole).sum()
    }

    /// The records of the suffix of `session` that decode whole in the blocks `lsns`, ahead of the first block
    /// or record that does not. `None` where no read returned a block ahead of that one.
    fn whole(
        &self,
        (shard, session): (Shard, u64),
        lsns: std::ops::Range<u64>,
        (crc, write): (Crc32c, BlockWrite),
    ) -> Option<u64> {
        let (first, region) = (self.first(), delta_blocks(&self.layout));
        let (mut assembler, mut count) = (Assembler::default(), 0);
        for lsn in lsns {
            let mut unit = self.blocks.get(&(first + lsn % region))?.clone();
            let expected = Block {
                shard,
                session,
                lsn,
            };
            let parts = delta::open(crc, write, expected, session, &mut unit, Vec::new())
                .ok()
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
