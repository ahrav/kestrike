//! The metadata area an attached volume writes, and `Persisted`, the evidence that one of its blocks reached the device.
//!
//! EVIDENCE-ORDER: a [`Persisted`] exists only for a successful write terminal of a mapped metadata command whose recorded range lies in the metadata prefix and is admitted by the area: under the `Atomic` verdict the range qualifies under the attach-time persistence profile, and under the `Sealed` verdict it is one whole 4096-byte block or unit of the prefix; every later metadata write that depends on a block is submitted only after that block's `Persisted`.
//! ONE-QUALIFIED-WRITE-PER-BLOCK: each metadata block is one `U`-byte write at a `U`-aligned device offset inside `[0, M * IO_UNIT)`, and attach admits only a layout whose every block qualifies whose two root blocks lie inside the root area of the first [`ROOT_UNITS`] units, and whose prefix holds the activation unit. The activation record, the checkpoint units and the delta blocks lie past the root area (`failover::records::Layout`), so no write of theirs reaches a root block.
//! A checkpoint-unit run writes consecutive units of one stage's reserved slot in one command. A first format's clear zeros consecutive units of the delta region in one command ([`Area::span`]) while both root slots decode invalid. [`Persisted::of`] requires a single-block range. Every unit a crash tears in the run lies inside that slot. Publish names the slot only after each unit's read-back matches its staged bytes after its last write (`VerifiedBeforePublish` in `storage::checkpoint`).
//! Under the `Sealed` verdict `U` is [`UNIT_BYTES`], and each aligned `U`-byte range inside the prefix qualifies by its range alone. Such a write can tear in 512-byte sectors, so every sector of a root slot, checkpoint unit and delta block carries its block's write identity (SECTOR-IDENTITY in `sector`). Before decoding fields beyond the header's version and layout, each reader checks the block's crc and each sector's identity and follows its corruption row on a mismatch of either (`recovery` module).

use super::super::device::{BlockWrite, DeviceRange, PersistenceProfile, Terminal};
use super::block::Layout;
use super::layout::{ROOT_BLOCKS, TileRefusal, UNIT_BYTES, tile};
use crate::failover::records::{ACTIVATION_UNIT, ROOT_UNITS};

/// The metadata prefix of an attached volume, tiled in blocks of the profile's unit under the `Atomic` verdict, or of
/// [`UNIT_BYTES`] bytes under the `Sealed` verdict, every block qualifying.
#[derive(Debug, Clone, PartialEq, Eq)]
pub(crate) struct Area {
    layout: Layout,
    profile: PersistenceProfile,
    block_write: BlockWrite,
}

/// The reason `Area::new` refuses a metadata prefix.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum AreaRefusal {
    /// The metadata prefix fails `tile`'s check at block length `unit` bytes.
    Layout { refusal: TileRefusal, unit: u64 },
    /// Block `block` fails the profile's `qualifies`.
    Unqualified { block: u64 },
    /// The two root blocks of the profile's `unit` bytes pass the root area of [`ROOT_UNITS`] units.
    RootArea { unit: u64 },
    /// The prefix of `units` units ends at or before [`ACTIVATION_UNIT`], so it holds less than the root area and the
    /// activation record.
    Prefix { units: u64 },
    /// The verdict is `Sealed` and the profile's unit of `unit` bytes is at least [`UNIT_BYTES`].
    SealedUnit { unit: u64 },
}

impl Area {
    /// The area of `metadata_units` units under `profile` and the S2 verdict `block_write`, every block of which qualifies. Under `Atomic` the blocks are the profile's unit; under `Sealed`, for a unit below [`UNIT_BYTES`] bytes, they are [`UNIT_BYTES`] bytes.
    ///
    /// # Errors
    ///
    /// `SealedUnit` for `Sealed` over a unit of at least [`UNIT_BYTES`] bytes, then `Layout` with [`tile`]'s refusal, then `RootArea` for a unit whose two root blocks pass the root area, then `Prefix` for a prefix that ends at or before the activation unit, then `Unqualified` naming the first block whose range fails `qualifies`.
    pub(crate) fn new(
        profile: PersistenceProfile,
        metadata_units: u64,
        block_write: BlockWrite,
    ) -> Result<Self, AreaRefusal> {
        let unit = profile.unit() * u64::from(profile.sector_size());
        #[cfg(test)]
        let block_write = match block_write {
            BlockWrite::Atomic
                if unit < UNIT_BYTES
                    && super::block::planted(super::block::Plant::AtomicAdmitsSealed) =>
            {
                BlockWrite::Sealed
            }
            other => other,
        };
        let unit = match block_write {
            BlockWrite::Atomic => unit,
            BlockWrite::Sealed if unit < UNIT_BYTES => UNIT_BYTES,
            BlockWrite::Sealed => return Err(AreaRefusal::SealedUnit { unit }),
        };
        let blocks =
            tile(metadata_units, unit).map_err(|refusal| AreaRefusal::Layout { refusal, unit })?;
        if unit.saturating_mul(ROOT_BLOCKS) > ROOT_UNITS * UNIT_BYTES {
            return Err(AreaRefusal::RootArea { unit });
        }
        if metadata_units <= ACTIVATION_UNIT {
            return Err(AreaRefusal::Prefix {
                units: metadata_units,
            });
        }
        let Ok(unit) = u32::try_from(unit) else {
            unreachable!("derive bounds the unit by the driver's 32-bit command limit")
        };
        let area = Self {
            layout: Layout {
                unit,
                metadata_units,
            },
            profile,
            block_write,
        };
        if let Some(block) = (0..blocks).find(|&block| area.range(block).is_none()) {
            return Err(AreaRefusal::Unqualified { block });
        }
        Ok(area)
    }

    pub(crate) fn layout(&self) -> Layout {
        self.layout
    }

    pub(crate) fn block_write(&self) -> BlockWrite {
        self.block_write
    }

    /// The device range of prefix unit `unit`, one [`UNIT_BYTES`] unit at `unit * UNIT_BYTES`, when it lies inside the
    /// metadata area and, under `Atomic`, the profile qualifies it.
    pub(crate) fn unit_range(&self, unit: u64) -> Option<DeviceRange> {
        self.ranged(unit, UNIT_BYTES as u32)
    }

    /// Block `block`'s device range: `U` bytes at `block * U`, when the range lies in `[0, M * IO_UNIT)` and, under `Atomic`, qualifies under the profile.
    pub(crate) fn range(&self, block: u64) -> Option<DeviceRange> {
        self.ranged(block, self.layout.unit)
    }

    /// The `len` bytes at `index * len`, when they lie in `[0, M * IO_UNIT)` and, under `Atomic`, qualify under the profile.
    fn ranged(&self, index: u64, len: u32) -> Option<DeviceRange> {
        let start = index.checked_mul(u64::from(len))?;
        let range = DeviceRange::new(start, len).ok()?;
        let admitted = match self.block_write {
            BlockWrite::Atomic => self.profile.qualifies(range),
            BlockWrite::Sealed => true,
        };
        (range.end() <= self.layout.metadata_units * UNIT_BYTES && admitted).then_some(range)
    }

    /// `usable` bounds the piece's end, so the piece may extend past the metadata prefix.
    pub(crate) fn piece(&self, block: u64, usable: u64) -> Option<DeviceRange> {
        let start = block.checked_mul(u64::from(self.layout.unit))?;
        let range = DeviceRange::new(start, self.layout.unit).ok()?;
        (range.end() <= usable).then_some(range)
    }

    /// A valid span lies entirely within the metadata prefix and may cross block boundaries.
    pub(crate) fn span(&self, start: u64, len: u32) -> Option<DeviceRange> {
        let range = DeviceRange::new(start, len).ok()?;
        (range.end() <= self.layout.metadata_units * UNIT_BYTES).then_some(range)
    }
}

/// A submitted metadata command as the volume recorded it: the block, the generation its bytes carry, and its device range. A checkpoint-unit command records its prefix unit as the block, with generation zero.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) struct Recorded {
    pub(crate) block: u64,
    pub(crate) generation: u64,
    pub(crate) range: DeviceRange,
}

/// Evidence that the metadata command `recorded` names landed: its block holds the bytes of its generation on the device, under the profile's completion assumption.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) struct Persisted(Recorded);

impl Persisted {
    /// The evidence `terminal` gives for `recorded`, the metadata command its token mapped to: present for a `Written` terminal of a range [`Area::range`] gives for the recorded block.
    pub(crate) fn of(terminal: &Terminal<'_>, recorded: &Recorded, area: &Area) -> Option<Self> {
        (matches!(terminal, Terminal::Written { .. })
            && area.range(recorded.block) == Some(recorded.range))
        .then_some(Self(*recorded))
    }

    pub(crate) fn recorded(&self) -> &Recorded {
        &self.0
    }
}
