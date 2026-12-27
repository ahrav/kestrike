//! | Signature | Device offset | Bytes matched |
//! |---|---|---|
//! | Btrfs superblock magic | 65,536 + 64 | `_BHRfS_M` |
//! | ZFS label L0, packed name-value list | 16,384 | encoding byte 1 (XDR), endian byte 0 or 1, two zero bytes, then version 0 and flag 1 as big-endian words |
//! | ZFS label L0, uberblock magic | 131,072 + 1024 `k`, `k` in `0..128` | `0x00bab10c` as a 64-bit word in either byte order |
//!
//! Every place lies below offset [`SPAN`], the end of ZFS label L0.

use super::Slot;
use super::block::{BLOCK_BOUND, PATTERN_BLOCK, Pattern, SECTOR_BOUND};

pub(crate) const SPAN: u64 = 262_144;

const BTRFS: (u64, &[u8]) = (65_536 + 64, b"_BHRfS_M");
const ZFS_LIST: u64 = 16_384;
const ZFS_UBERBLOCKS: u64 = 131_072;
const UBERBLOCK: u64 = 1024;
const UBERBLOCK_MAGIC: u64 = 0x00ba_b10c;

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) enum Looked {
    Clear,
    Signature,
    Unread,
}

/// `HeldBack` identifies the check that blocked the first format.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) enum HeldBack {
    Pattern {
        slot: Slot,
        block: u32,
        pattern: Pattern,
    },
    Signature,
    Unread,
}

impl std::fmt::Display for HeldBack {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        match *self {
            Self::Pattern {
                slot,
                block,
                pattern,
            } => {
                let slot = match slot {
                    Slot::A => 'A',
                    Slot::B => 'B',
                };
                write!(
                    f,
                    "root slot {slot}, its {PATTERN_BLOCK}-byte block {block}: one byte value stands more than "
                )?;
                match pattern {
                    Pattern::Block => write!(f, "{BLOCK_BOUND} times in the block"),
                    Pattern::Sector(sector) => write!(
                        f,
                        "{SECTOR_BOUND} times in the block's 512-byte sector {sector}"
                    ),
                }
            }
            Self::Signature => write!(
                f,
                "a Btrfs or ZFS signature stands at its place in the volume's first {SPAN} bytes"
            ),
            Self::Unread => f.write_str("a read of a signature place did not complete"),
        }
    }
}

fn places() -> impl Iterator<Item = u64> {
    let uberblocks = (ZFS_UBERBLOCKS..SPAN).step_by(UBERBLOCK as usize);
    [ZFS_LIST, BTRFS.0].into_iter().chain(uberblocks)
}

pub(crate) fn next(unit: u32, after: Option<u64>) -> Option<u64> {
    places()
        .map(|at| at / u64::from(unit))
        .find(|&block| after.is_none_or(|after| block > after))
}

pub(crate) fn run(unit: u32, first: u64, most: u64) -> u64 {
    let mut blocks = places().map(|at| at / u64::from(unit));
    let mut count = 0;
    while count < most && blocks.any(|block| block == first + count) {
        count += 1;
    }
    count
}

pub(crate) fn matched(block: u64, bytes: &[u8]) -> bool {
    let unit = bytes.len() as u64;
    places()
        .filter(|at| at / unit == block)
        .any(|at| holds(at, &bytes[(at % unit) as usize..]))
}

fn holds(at: u64, bytes: &[u8]) -> bool {
    match at {
        ZFS_LIST => matches!(bytes, [1, 0 | 1, 0, 0, 0, 0, 0, 0, 0, 0, 0, 1, ..]),
        at if at == BTRFS.0 => bytes.starts_with(BTRFS.1),
        _ => bytes.first_chunk().is_some_and(|word| {
            u64::from_le_bytes(*word) == UBERBLOCK_MAGIC
                || u64::from_be_bytes(*word) == UBERBLOCK_MAGIC
        }),
    }
}
