//! Relative byte ranges in the replicated member format. The map and payload reservations include the versions still reachable from an older root and from a cut in progress.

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
    /// `Bounds` for an empty volume, no calls, fewer than four entries per call or a map deeper than four directory levels. `Extent` if the image cannot fit in a device range with a signed 64-bit end offset. A size that fits does not admit a device, a roster or a protocol implementation.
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
        if starts[PARTS] > i64::MAX as u64 {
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

fn sizes(blocks: u64, calls: u64, log: u64, pages: u64, levels: u64) -> Option<[u64; PARTS]> {
    let width = blocks.min(32);
    let records = log.checked_mul(2)?;
    let payload = log.checked_mul(width)?;
    let changed = log.checked_mul(2 * levels + 1)?;
    // A refill stages a whole map beside the head. Two cuts can each retain the pages changed by one suffix.
    let map = 2 * (pages + pages.min(changed));
    let data = blocks + 2 * blocks.min(payload);
    let located = log
        .checked_add(payload)?
        .checked_mul(2)?
        .checked_add(data)?;
    Some([
        2,
        4,
        2,
        map,
        // Four images: the two selectable roots, the one being written and one pinned by a transfer.
        calls.div_ceil(168).checked_mul(4)?,
        blocks.div_ceil(32_256) * 4,
        records,
        payload,
        data,
        records.checked_add(payload)?.checked_add(width)?,
        located.div_ceil(31) + 3,
    ])
}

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
