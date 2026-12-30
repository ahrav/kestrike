//! | Signature | Device offset | Bytes matched |
//! |---|---|---|
//! | Btrfs superblock magic | 65,536 + 64 | `_BHRfS_M` |
//! | ZFS label L0, packed name-value list | 16,384 | encoding byte 1 (XDR), endian byte 0 or 1, two zero bytes, then version 0 and flag 1 as big-endian words |
//! | ZFS label L0, uberblock magic | 131,072 + 1024 `k`, `k` in `0..128` | `0x00bab10c` as a 64-bit word in either byte order |
//!
//! Every place lies below offset [`SPAN`], the end of ZFS label L0.

use super::super::device::{AttachFacts, BlockWrite, PersistenceProfile};
use super::super::record::Crc32c;
use super::block::{BLOCK_BOUND, PATTERN_BLOCK, Pattern, SECTOR_BOUND, patterned};
use super::layout::UNIT_BYTES;
use super::persisted::Area;
use super::root::{self, Decision, HeadSlots, Labeled, Probe, Probed, StoreLabel};
use super::{MetadataOutcome, Session, Slot};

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
pub enum HeldBack {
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

pub(crate) fn armed(label: Labeled, store: StoreLabel, write: BlockWrite) -> bool {
    label != Labeled::Shared || store != StoreLabel::Unstated || write != BlockWrite::Sealed
}

/// A root-slot pattern takes precedence over a signature. `looked` remains `None` until a read covers the
/// signature places.
pub(crate) fn held(
    patterned: Option<(Slot, u32, Pattern)>,
    looked: Option<Looked>,
) -> Option<HeldBack> {
    match (patterned, looked) {
        (Some((slot, block, pattern)), _) => Some(HeldBack::Pattern {
            slot,
            block,
            pattern,
        }),
        (None, Some(Looked::Clear)) => None,
        (None, Some(Looked::Signature)) => Some(HeldBack::Signature),
        (None, Some(Looked::Unread) | None) => Some(HeldBack::Unread),
    }
}

/// `Unwritten` identifies what ends a fresh acquisition before its activation write.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Unwritten {
    /// The guard blocks the cold bootstrap's first format.
    Guard(HeldBack),
    /// The cold bootstrap refuses based on probes of both root slots.
    Roots(MetadataOutcome),
    Area,
}

fn area(facts: &AttachFacts, units: u64) -> Option<Area> {
    let profile = PersistenceProfile::derive(facts).ok()?;
    Area::new(profile, units, facts.block_write).ok()
}

/// `slot_bytes` calls `read` once per [`UNIT_BYTES`] unit of root slot `slot` in `area`.
fn slot_bytes<E>(
    area: &Area,
    slot: Slot,
    read: &mut impl FnMut(u64) -> Result<Vec<u8>, E>,
) -> Result<Vec<u8>, E> {
    let unit = area.layout().unit;
    let per = u64::from(unit) / UNIT_BYTES;
    let first = slot.block() * per;
    let mut bytes = Vec::with_capacity(unit as usize);
    for unit in first..first + per {
        bytes.extend_from_slice(&read(unit)?);
    }
    Ok(bytes)
}

fn probed(crc: Crc32c, area: &Area, slot: Slot, bytes: &[u8]) -> Probed {
    match root::probe(crc, area, bytes, slot, false) {
        Probe::Decoded(decoded) => Some(decoded),
        Probe::Read(_) => None,
    }
}

impl HeadSlots {
    /// Classifies both root slots in the split drive's first range under that range's metadata prefix of
    /// `units` units. `read` returns one [`UNIT_BYTES`] unit of drive data or an error.
    pub fn read<E>(
        facts: &AttachFacts,
        units: u64,
        mut read: impl FnMut(u64) -> Result<Vec<u8>, E>,
    ) -> Self {
        let Some(area) = area(facts, units) else {
            return Self::Other;
        };
        let crc = Crc32c::detect();
        let mut slot = |slot: Slot| -> Probed {
            let bytes = slot_bytes(&area, slot, &mut read).ok()?;
            probed(crc, &area, slot, &bytes)
        };
        let (a, b) = (slot(Slot::A), slot(Slot::B));
        Self::of(&a, &b)
    }
}

pub(crate) fn used<E>(
    crc: Crc32c,
    (facts, units): (&AttachFacts, u64),
    first: u64,
    mut read: impl FnMut(u64) -> Result<Vec<u8>, E>,
) -> Result<Option<Unwritten>, E> {
    let Some(area) = area(facts, units) else {
        return Ok(Some(Unwritten::Area));
    };
    let mut slot = |slot: Slot| -> Result<Probed, E> {
        let bytes = slot_bytes(&area, slot, &mut read)?;
        Ok(probed(crc, &area, slot, &bytes))
    };
    let (a, b) = (slot(Slot::A)?, slot(Slot::B)?);
    Ok(match root::decide_at(&a, &b, first) {
        Decision::Refused(outcome) => Some(Unwritten::Roots(outcome)),
        Decision::Reset { .. } | Decision::Unformatted => None,
    })
}

pub(crate) fn first<E>(
    crc: Crc32c,
    (facts, units): (Option<&AttachFacts>, u64),
    session: &Session,
    mut read: impl FnMut(u64) -> Result<Vec<u8>, E>,
) -> Result<Option<Unwritten>, E> {
    let Some(facts) = facts else {
        return Ok(None);
    };
    let Some(area) = area(facts, units) else {
        return Ok(Some(Unwritten::Area));
    };
    let write = area.block_write();
    let mut slot = |slot: Slot| Ok((slot, slot_bytes(&area, slot, &mut read)?));
    let slots = [slot(Slot::A)?, slot(Slot::B)?];
    let probed = |(slot, bytes): &(Slot, Vec<u8>)| probed(crc, &area, *slot, bytes);
    let (a, b) = (probed(&slots[0]), probed(&slots[1]));
    let decided = root::decide_under(&a, &b, session, Labeled::Shared);
    match root::decide_kept(decided, (&a, &b), session, StoreLabel::Unstated) {
        Decision::Reset { .. } => return Ok(None),
        Decision::Refused(outcome) => return Ok(Some(Unwritten::Roots(outcome))),
        Decision::Unformatted => {}
    }
    if !armed(Labeled::Shared, StoreLabel::Unstated, write) {
        return Ok(None);
    }
    let found = slots.iter().find_map(|(slot, bytes)| {
        patterned(bytes, write, false).map(|(block, pattern)| (*slot, block, pattern))
    });
    if found.is_some() {
        return Ok(held(found, None).map(Unwritten::Guard));
    }
    let mut after = None;
    let looked = loop {
        let Some(block) = next(UNIT_BYTES as u32, after) else {
            break Looked::Clear;
        };
        match read(block) {
            Ok(bytes) if matched(block, &bytes) => break Looked::Signature,
            Ok(_) => after = Some(block),
            Err(_) => break Looked::Unread,
        }
    };
    Ok(held(None, Some(looked)).map(Unwritten::Guard))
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
