//! Relative byte ranges in the replicated member format. The map and data reservations include the versions still reachable from an older root and from a cut in progress.

use std::ops::Range;

/// Every extent occupies whole steps, including its last page.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Step {
    FourKiB = 4096,
    EightKiB = 8192,
}

/// The extents in their order on the medium.
#[derive(Clone, Copy, Debug)]
pub enum Part {
    Super,
    Hard,
    Root,
    Map,
    Results,
    Owed,
    Records,
    Payload,
    Data,
    Scratch,
    Events,
}

const PARTS: usize = Part::Events as usize + 1;

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum LayoutError {
    Bounds,
    Extent,
}

/// The eleven extents, relative to the first byte reserved for the member. Space behind the last extent is not part of its image.
#[derive(Debug)]
pub struct MemberLayout([u64; PARTS + 1]);

impl MemberLayout {
    /// Sizes the image for the booked number of 4 KiB blocks, simultaneous client calls and log entries above a cut. The current logical size can be smaller than the booking. No kept snapshots are priced.
    ///
    /// # Errors
    ///
    /// `Bounds` for an empty volume, no calls, fewer than four entries per call or a map deeper than four directory levels. `Extent` if the image cannot fit in a device range with a signed 64-bit end offset, or if a leaf of the map cannot name each payload and data block, which it can below 256 TiB. A size that fits does not admit a device, a roster or a protocol implementation.
    pub fn new(blocks: u64, calls: u64, log: u64, step: Step) -> Result<Self, LayoutError> {
        if calls == 0 || calls > log / 4 {
            return Err(LayoutError::Bounds);
        }
        let (pages, levels) = map_pages(blocks).ok_or(LayoutError::Bounds)?;
        let sizes = sizes(blocks, calls, log, pages, levels).ok_or(LayoutError::Extent)?;
        let mut starts = [0_u64; PARTS + 1];
        for (part, count) in sizes.into_iter().enumerate() {
            let bytes = count.checked_mul(step as u64).ok_or(LayoutError::Extent)?;
            starts[part + 1] = starts[part].checked_add(bytes).ok_or(LayoutError::Extent)?;
        }
        let named = starts[Part::Data as usize + 1];
        if starts[PARTS] > i64::MAX as u64 || named > 4096 << BLOCK_BITS {
            return Err(LayoutError::Extent);
        }
        Ok(Self(starts))
    }

    pub fn extent(&self, part: Part) -> Range<u64> {
        let i = part as usize;
        self.0[i]..self.0[i + 1]
    }

    pub fn bytes(&self) -> u64 {
        self.0[PARTS]
    }
}

/// Blocks in the largest request, 128 KiB.
pub const MAX_BLOCKS: usize = 32;

/// Bytes of entries in one page of results, of owed blocks or of events. The other 64 of its 4,096 bytes are for a header of at most 32 and a seal of 4. A step of 8 KiB holds one such page too.
const ENTRIES: u64 = 4096 - 64;
/// 168 rows: the serial, the log index and the answer of a call, 8 bytes each.
const ROWS: u64 = ENTRIES / 24;
/// 32,256 blocks, one bit each.
const OWED: u64 = ENTRIES * 8;
/// 31 events of 128 bytes, each about one place.
const EVENTS: u64 = ENTRIES / 128;

fn sizes(blocks: u64, calls: u64, log: u64, pages: u64, levels: u64) -> Option<[u64; PARTS]> {
    let width = blocks.min(MAX_BLOCKS as u64);
    // The record of each entry has two places, so one bad place does not lose it.
    let records = log.checked_mul(2)?;
    let payload = log.checked_mul(width)?;
    // The blocks of one entry lie under at most two leaves, so it changes at most two paths below the map's root.
    let changed = log.checked_mul(2 * levels + 1)?;
    // A map page has a header of 12 bytes and a seal of 4: a leaf fills the 4,080 between them with 204 entries of 20, and a directory has 128 pointers of 8.
    // A refill stages a whole map beside the head. Two cuts can each retain the pages changed by one suffix. A root pinned by a transfer retains none: the donor keeps a copy in memory of the versions that the root names and reads no page of its map for the transfer, so a member can give one root while it stages another.
    let map = 2 * (pages + pages.min(changed));
    // The newest version of each block, and those that one log replaced under the older root and under the cut in progress. A root pinned by a transfer keeps no block: a donor serves only a version that its newest map or its log still names, and a chunk of a refill pays only the version that the receiver still owes.
    let data = blocks + 2 * blocks.min(payload);
    // An event for the record of each entry, whose two places share it, and for each payload place, in the log and again in the suffix staged beside it; and one for each data block.
    let located = log
        .checked_add(payload)?
        .checked_mul(2)?
        .checked_add(data)?;
    Some([
        // Two copies, which an open compares.
        2,
        // The newest good page, two places whose write failed and the place of the next page.
        4,
        // The two selectable roots.
        2,
        map,
        // Four images: the two selectable roots, the one being written and one pinned by a transfer.
        calls.div_ceil(ROWS).checked_mul(4)?,
        blocks.div_ceil(OWED) * 4,
        records,
        payload,
        data,
        // A suffix staged beside the log, and one chunk of a refill, which is one largest request.
        records.checked_add(payload)?.checked_add(width)?,
        // A page each for the places of the super pair, of the hard pages and of the root pair.
        located.div_ceil(EVENTS) + 3,
    ])
}

/// The low bits of a leaf entry's first word, which hold the place's offset in the member's range, in units of 4 KiB also where a step has 8.
pub(super) const BLOCK_BITS: u32 = 36;
pub(super) const LEAF: usize = 204;
pub(super) const RADIX_BITS: u8 = 7;
pub(super) const MAX_LEVEL: u8 = 4;

/// The page count and directory depth of the booked map, independent of the current volume size.
pub(super) fn map_pages(blocks: u64) -> Option<(u64, u64)> {
    let mut level = blocks.div_ceil(LEAF as u64);
    let (mut pages, mut directories) = (level, 0);
    while level > 1 {
        level = level.div_ceil(1 << RADIX_BITS);
        pages += level;
        directories += 1;
    }
    (blocks != 0 && directories <= u64::from(MAX_LEVEL)).then_some((pages, directories))
}
