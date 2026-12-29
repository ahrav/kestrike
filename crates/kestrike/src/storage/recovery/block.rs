//! Metadata block framing: each metadata block is `layout.unit` bytes, opens with a fixed header and is sealed by one crc32c over the whole block.
//!
//! The header holds, little-endian at the offsets the constants below name, the magic, the version, the role, the recorded layout (the block length `U` in bytes and the prefix `M` in units), the 128-bit format ID, the writer generation, the role sequence, the block's own index in the prefix and the crc32c, computed with its own four bytes read as zero.
//! The remaining header bytes are zero, and the encoder writes zero to every payload byte outside the role's fields; the crc covers those bytes and the decoder reads none of them, so a field placed there needs a new [`VERSION`]. The payload starts at [`PAYLOAD`].
//! A role's fields lie in the payload bytes before [`HEAD`] and in the block's last [`TRAILER`] bytes, which every block holds because [`tile`](super::layout::tile) admits only a block of at least one transfer unit, and [`seal`] writes zero to every byte between them.
//! The crc32c folds the block's first [`HEAD`] bytes, a zero run carries that crc past every byte after the head, and the bytes from an offset to the block's end fold from a zero register, where every byte between the head and that offset is zero: [`seal`] takes the trailer's start, and [`open`] takes the start of the first whole [`CHUNK`]-byte chunk after the head that holds a nonzero byte, or the end of the last whole chunk when each whole chunk is zero. Either way it equals the crc32c of the whole block with the crc field read as zero.
//! The issuance prefix, bytes 0..48 from the magic through the writer generation, keeps these offsets in every encoding version, so a reader of any version can read the generation a block carries.
//!
//! The crc field at bytes 64..68 and the crc's rule keep their offsets and meaning in every encoding version as well, so a reader of any version can tell a whole block of another version from a damaged one.
//!
//! WHOLE-OR-ABSENT: [`open`] admits a block only when its magic, version, recorded layout, crc, role, format ID, generation and self-index all match, checked in that order; a version other than [`VERSION`] reads `Foreign` when the block's role byte names the caller's role and its crc checks over the whole block, and `Unsupported` otherwise, whatever follows the version.
//! The version and layout fields are read before the crc, so a block whose version bytes 8..10 were damaged reads `Unsupported` and one whose layout bytes 12..24 were damaged reads `ForeignLayout`, each of which refuses a cold attach, where damage elsewhere reads `Invalid`. A damaged version field leaves the crc unmatched, so such a block reads `Unsupported` and never `Foreign`.

use super::super::device::BlockWrite;
use super::super::record::{Crc32c, RunningCrc};
use super::sector::{SECTOR, TAG, WriteId, stamp, stamped};
use super::{ROOT_AREA, UNIT_BYTES};
use crate::failover::records::MAX_ROOT_UNIT;

pub(crate) const MAGIC: [u8; 8] = *b"IMGCMETA";
/// The largest recorded unit, in bytes, that [`Fold::begin`] admits.
pub(crate) const WIDER_READ: u32 = 262_144;
/// The encoding version. A set high bit marks a provisional encoding, which only builds of the same version read; every version keeps the issuance prefix's offsets and the crc field. Both bootstraps probe the two root slots and decode it: a cold one before it decides the RESET, a warm one before its first slot read.
pub(crate) const VERSION: u16 = 0x8004;
/// [`seal_sectored`] writes [`SECTORED`] to identify roots whose sectors carry the header's write identity.
pub(crate) const SECTORED: u16 = 0x8005;
pub(crate) const PAYLOAD: usize = 72;
/// The end of a block's head: the header and the role's leading fields.
pub(crate) const HEAD: usize = 144;
/// The bytes at a block's end that hold the role's trailing field.
pub(crate) const TRAILER: usize = 8;
/// The granularity at which [`dirty`] locates the first nonzero byte after the head.
const CHUNK: usize = 128;

const VERSION_AT: usize = 8;
const ROLE_AT: usize = 10;
const UNIT_AT: usize = 12;
const UNITS_AT: usize = 16;
const FORMAT_AT: usize = 24;
const GENERATION_AT: usize = 40;
const SEQUENCE_AT: usize = 48;
const INDEX_AT: usize = 56;
const CRC_AT: usize = 64;

/// A volume's 128-bit format ID: drawn once when the volume is formatted and carried by every metadata block of that formatting; always nonzero.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct FormatId(pub(crate) [u8; 16]);

impl FormatId {
    pub const fn bytes(self) -> [u8; 16] {
        self.0
    }
}

/// The metadata prefix's recorded layout: blocks of `unit` bytes tiling `metadata_units` units.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) struct Layout {
    pub(crate) unit: u32,
    pub(crate) metadata_units: u64,
}

/// A block's role byte. [`open`] refuses a block whose role byte differs from the role its caller names.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) enum Role {
    Root = 1,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) struct Header {
    pub(crate) role: Role,
    pub(crate) format: FormatId,
    pub(crate) generation: u64,
    pub(crate) sequence: u64,
    pub(crate) index: u64,
}

/// The reason [`open`] rejects a block.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) enum Undecodable {
    /// The block has another length, or a field failed its check: the magic, the crc, the role, a zero format ID or generation, or the self-index; for a root, also a payload field `root::decode` refuses.
    Invalid,
    /// Every byte of a root slot's area block is zero (`root::probe`).
    Blank,
    /// The magic matched and the version differs from [`VERSION`], in a block whose role byte or crc does not check.
    Unsupported { version: u16 },
    /// The magic matched, the version differs from [`VERSION`], and the role byte names the caller's role and the crc
    /// checks over the whole block: a whole block another encoding version wrote.
    Foreign { version: u16 },
    /// The magic and version matched and the recorded layout names another block length or prefix.
    ForeignLayout,
}

/// Writes `header` and `layout` into `block`, a whole block whose fields the caller already wrote between [`PAYLOAD`] and [`HEAD`] and in its last [`TRAILER`] bytes, zeroes the header's unused bytes and every byte between the head and the trailer, and seals the block with its crc32c.
///
/// # Panics
///
/// When `block.len()` differs from `layout.unit` or is shorter than the head and the trailer together.
pub(crate) fn seal(crc: Crc32c, layout: Layout, header: Header, block: &mut [u8]) {
    frame(VERSION, layout, header, block);
    let trailer = block.len() - TRAILER;
    block[HEAD..trailer].fill(0);
    let sum = checksum(crc, block, trailer);
    block[CRC_AT..CRC_AT + 4].copy_from_slice(&sum.to_le_bytes());
}

/// Seals `block` as a root of the [`SECTORED`] encoding: frames `header` and `layout`, zeroes the bytes between the
/// head and the trailer, stamps each sector with the header's write identity and seals the block with its crc32c.
///
/// # Panics
///
/// When `block.len()` differs from one checkpoint unit or from `layout.unit`.
pub(crate) fn seal_sectored(crc: Crc32c, layout: Layout, header: Header, block: &mut [u8]) {
    assert_eq!(
        block.len(),
        super::checkpoint::UNIT_LEN,
        "a sealed block is one unit"
    );
    frame(SECTORED, layout, header, block);
    let trailer = block.len() - TRAILER;
    block[HEAD..trailer].fill(0);
    stamp(block, identity(block));
    let sum = checksum(crc, block, dirty(block));
    block[CRC_AT..CRC_AT + 4].copy_from_slice(&sum.to_le_bytes());
}

fn identity(block: &[u8]) -> WriteId {
    WriteId {
        session: u64::from_le_bytes(field(block, GENERATION_AT)),
        sequence: u64::from_le_bytes(field(block, SEQUENCE_AT)),
    }
}

fn sectored(block: &[u8]) -> bool {
    block.len() == super::checkpoint::UNIT_LEN
        && block[..VERSION_AT] == MAGIC
        && u16::from_le_bytes(field(block, VERSION_AT)) == SECTORED
}

/// Opens `block` as [`open`] does; a block of one checkpoint unit that carries the root magic and [`SECTORED`] takes
/// the sealed checks.
///
/// # Errors
///
/// `Invalid` for a block shorter than [`HEAD`] plus [`TRAILER`] or of another length than `layout.unit`. For a sealed block:
/// `ForeignLayout` for another recorded layout, then `Invalid` for a failed crc, for a sector whose write identity
/// differs from the header's, and for a wrong role, zero format ID, zero generation or self-index. Every other block
/// returns the refusal of [`open`].
pub(crate) fn open_sectored(
    crc: Crc32c,
    layout: Layout,
    block: &[u8],
    role: Role,
    index: u64,
) -> Result<(FormatId, u64, u64), Undecodable> {
    if block.len() < HEAD + TRAILER || block.len() != layout.unit as usize {
        return Err(Undecodable::Invalid);
    }
    if !sectored(block) {
        return open(crc, layout, block, role, index);
    }
    if u32::from_le_bytes(field(block, UNIT_AT)) != layout.unit
        || u64::from_le_bytes(field(block, UNITS_AT)) != layout.metadata_units
    {
        return Err(Undecodable::ForeignLayout);
    }
    #[cfg(test)]
    let skips = planted(Plant::OpenSkipsCrc);
    #[cfg(not(test))]
    let skips = false;
    if !skips && !checks(crc, block) {
        return Err(Undecodable::Invalid);
    }
    if !stamped(block, identity(block)) {
        return Err(Undecodable::Invalid);
    }
    fields(block, role, index)
}

fn fields(block: &[u8], role: Role, index: u64) -> Result<(FormatId, u64, u64), Undecodable> {
    let format = FormatId(field(block, FORMAT_AT));
    let generation = u64::from_le_bytes(field(block, GENERATION_AT));
    if block[ROLE_AT] != role as u8
        || format.0 == [0; 16]
        || generation == 0
        || u64::from_le_bytes(field(block, INDEX_AT)) != index
    {
        return Err(Undecodable::Invalid);
    }
    Ok((
        format,
        generation,
        u64::from_le_bytes(field(block, SEQUENCE_AT)),
    ))
}

/// Writes `header` and `layout` into `block`'s header bytes, zeroing the unused ones and the crc field.
fn frame(version: u16, layout: Layout, header: Header, block: &mut [u8]) {
    assert_eq!(
        block.len(),
        layout.unit as usize,
        "a metadata block is one unit"
    );
    block[..PAYLOAD].fill(0);
    block[..VERSION_AT].copy_from_slice(&MAGIC);
    block[VERSION_AT..ROLE_AT].copy_from_slice(&version.to_le_bytes());
    block[ROLE_AT] = header.role as u8;
    block[UNIT_AT..UNITS_AT].copy_from_slice(&layout.unit.to_le_bytes());
    block[UNITS_AT..FORMAT_AT].copy_from_slice(&layout.metadata_units.to_le_bytes());
    block[FORMAT_AT..GENERATION_AT].copy_from_slice(&header.format.0);
    block[GENERATION_AT..SEQUENCE_AT].copy_from_slice(&header.generation.to_le_bytes());
    block[SEQUENCE_AT..INDEX_AT].copy_from_slice(&header.sequence.to_le_bytes());
    block[INDEX_AT..CRC_AT].copy_from_slice(&header.index.to_le_bytes());
}

/// Decodes the header of `block`, read at block `index` under `layout`, checking its fields in the WHOLE-OR-ABSENT order and requiring `role`; returns its format ID, writer generation and role sequence.
///
/// # Errors
///
/// `open` returns `Invalid` if `block.len()` is below [`HEAD`] + [`TRAILER`] or differs from `layout.unit`, or the magic is wrong. For a version mismatch, `open` returns `Foreign` if the role byte matches `role` and the crc checks, and `Unsupported` otherwise. A recorded layout mismatch yields `ForeignLayout`. After those checks, a failed crc, a role mismatch, a zero format ID or generation, or a self-index different from `index` yields `Invalid`.
pub(crate) fn open(
    crc: Crc32c,
    layout: Layout,
    block: &[u8],
    role: Role,
    index: u64,
) -> Result<(FormatId, u64, u64), Undecodable> {
    if block.len() < HEAD + TRAILER
        || block.len() != layout.unit as usize
        || block[..VERSION_AT] != MAGIC
    {
        return Err(Undecodable::Invalid);
    }
    #[cfg(test)]
    if planted(Plant::MagicAlone) {
        return Ok((
            FormatId(field(block, FORMAT_AT)),
            u64::from_le_bytes(field(block, GENERATION_AT)),
            u64::from_le_bytes(field(block, SEQUENCE_AT)),
        ));
    }
    let version = u16::from_le_bytes(field(block, VERSION_AT));
    if version != VERSION {
        let sealed = block[ROLE_AT] == role as u8 && checks(crc, block);
        return Err(match sealed {
            true => Undecodable::Foreign { version },
            false => Undecodable::Unsupported { version },
        });
    }
    if u32::from_le_bytes(field(block, UNIT_AT)) != layout.unit
        || u64::from_le_bytes(field(block, UNITS_AT)) != layout.metadata_units
    {
        return Err(Undecodable::ForeignLayout);
    }
    #[cfg(test)]
    let skips = planted(Plant::OpenSkipsCrc);
    #[cfg(not(test))]
    let skips = false;
    if !skips && !checks(crc, block) {
        return Err(Undecodable::Invalid);
    }
    fields(block, role, index)
}

/// `verified` returns the format ID, writer generation and role sequence from the other layout's root header. The caller
/// reads slot `index` at that layout's offset and block length: the sealed layout when `write` is
/// `BlockWrite::Sealed`, otherwise the atomic layout of `block.len()` bytes. Any recorded prefix passes. `verified`
/// checks the header, the crc and, under `Sealed`, each sector's write identity; the caller applies the payload rule of
/// [`root::decode`](super::root::decode) to a block it admits.
///
/// # Errors
///
/// For a version other than [`VERSION`] and [`SECTORED`] whose crc checks, `Foreign` when the role byte names the root
/// and `Unsupported` otherwise. `Invalid` covers framing and root-field errors: a wrong magic, the other layout's
/// version, a recorded unit other than `block.len()`, a failed crc, a sealed sector without the header's write
/// identity, or a role, format ID, generation or self-index that `open` refuses.
///
/// A block shorter than [`HEAD`] + [`TRAILER`] is `Invalid`, since its trailer would overlap its head.
pub(crate) fn verified(
    crc: Crc32c,
    block: &[u8],
    write: BlockWrite,
    index: u64,
) -> Result<(FormatId, u64, u64), Undecodable> {
    if excluded(block, block.len(), write) {
        return Err(Undecodable::Invalid);
    }
    judged(crc, block, write, index)
}

/// `judged` reads the root header of `block`, the whole block at a root position, under any recorded unit and prefix,
/// and on success returns the same fields as [`verified`]. `write` selects the version: [`VERSION`] for `Atomic`,
/// [`SECTORED`] for `Sealed`.
///
/// # Errors
///
/// A block shorter than [`HEAD`] + [`TRAILER`] or with a wrong magic is `Invalid`. For any version other than the one
/// `write` selects, `judged` stops parsing at the role byte and returns `Invalid` if the crc fails, `Foreign` if the crc
/// checks and the role byte names the root, and `Unsupported` if the crc checks and the role byte names another role.
/// These rules also classify the other layout's version, for which `verified` returns `Invalid`. For the selected
/// version, a failed crc, under `Sealed` a length other than one checkpoint unit or a sector without the header's write
/// identity, a role other than the root, a zero format ID or generation, and a self-index other than `index` are
/// `Invalid`.
pub(crate) fn judged(
    crc: Crc32c,
    block: &[u8],
    write: BlockWrite,
    index: u64,
) -> Result<(FormatId, u64, u64), Undecodable> {
    if block.len() < HEAD + TRAILER || block[..VERSION_AT] != MAGIC {
        return Err(Undecodable::Invalid);
    }
    let (sealed, own) = match write {
        BlockWrite::Sealed => (true, SECTORED),
        BlockWrite::Atomic => (false, VERSION),
    };
    let version = u16::from_le_bytes(field(block, VERSION_AT));
    if version != own {
        return Err(
            match (checks(crc, block), block[ROLE_AT] == Role::Root as u8) {
                (false, _) => Undecodable::Invalid,
                (true, true) => Undecodable::Foreign { version },
                (true, false) => Undecodable::Unsupported { version },
            },
        );
    }
    let framed = checks(crc, block)
        && (!sealed
            || (block.len() == super::checkpoint::UNIT_LEN && stamped(block, identity(block))));
    if !framed {
        return Err(Undecodable::Invalid);
    }
    fields(block, Role::Root, index)
}

/// Whether `head`, the first bytes of a root position, rules out a root of the layout of `len`-byte blocks written with
/// `write`. The first 24 bytes suffice to decide whether to exclude the position. If the version is unfamiliar,
/// matching magic and unit length keep the position eligible for further checks.
///
/// When `head` contains fewer than 16 bytes, `excluded` returns `false`, so `verified` calls `judged`.
pub(crate) fn excluded(head: &[u8], len: usize, write: BlockWrite) -> bool {
    if head.len() < UNITS_AT {
        return false;
    }
    if head[..VERSION_AT] != MAGIC {
        return true;
    }
    let other = match write {
        BlockWrite::Sealed => VERSION,
        BlockWrite::Atomic => SECTORED,
    };
    let recorded = u32::from_le_bytes(field(head, UNIT_AT));
    !usize::try_from(recorded).is_ok_and(|unit| unit == len)
        || u16::from_le_bytes(field(head, VERSION_AT)) == other
}

/// `Fold` processes a root wider than the reader's `layout.unit` in `layout.unit`-byte pieces and compares the whole-root crc32c with the stored crc.
#[derive(Debug)]
pub(crate) struct Fold {
    running: RunningCrc,
    stored: u32,
    unit: u32,
    piece: u32,
    pieces: u32,
    whole: Undecodable,
}

/// What [`Fold::piece`] returns: the fold with pieces still to read, or the root's verdict.
#[derive(Debug)]
pub(crate) enum Folded {
    More(Fold),
    Whole(Undecodable),
}

impl Fold {
    /// `begin` returns a fold when `first` has exactly `layout.unit` bytes and at least [`HEAD`] + [`TRAILER`] bytes, starts with the root magic, and records a unit divisible by `layout.unit` in the range `layout.unit < recorded unit <= WIDER_READ`. A supplied `unit` must match the recorded unit. If any check fails, `begin` returns `None`.
    pub(crate) fn begin(
        crc: Crc32c,
        layout: Layout,
        first: &[u8],
        role: Role,
        unit: Option<u32>,
    ) -> Option<Self> {
        if first.len() != layout.unit as usize
            || first.len() < HEAD + TRAILER
            || first[..VERSION_AT] != MAGIC
        {
            return None;
        }
        #[cfg(test)]
        let bound = match planted(Plant::FoldCapped) {
            true => MAX_ROOT_UNIT as u32,
            false => WIDER_READ,
        };
        #[cfg(not(test))]
        let bound = WIDER_READ;
        let recorded = u32::from_le_bytes(field(first, UNIT_AT));
        let admitted = recorded > layout.unit
            && recorded.is_multiple_of(layout.unit)
            && recorded <= bound
            && unit.is_none_or(|unit| unit == recorded);
        if !admitted {
            return None;
        }
        let version = u16::from_le_bytes(field(first, VERSION_AT));
        let whole = match (version == VERSION, first[ROLE_AT] == role as u8) {
            (true, _) => Undecodable::ForeignLayout,
            (false, true) => Undecodable::Foreign { version },
            (false, false) => Undecodable::Unsupported { version },
        };
        let mut running = crc.start();
        running.update(&first[..CRC_AT]);
        running.update(&[0; 4]);
        running.update(&first[CRC_AT + 4..]);
        Some(Self {
            running,
            stored: u32::from_le_bytes(field(first, CRC_AT)),
            unit: recorded,
            piece: layout.unit,
            pieces: recorded / layout.unit - 1,
            whole,
        })
    }

    /// The unit the root records, in bytes.
    pub(crate) fn unit(&self) -> u32 {
        self.unit
    }

    /// Folds the root's next piece; the piece that ends the root yields `Whole` with the refusal of a whole root of its layout or version when the folded crc equals the stored one, and with `Invalid` otherwise.
    ///
    /// # Panics
    ///
    /// When `bytes` is other than one piece of the reader's unit.
    pub(crate) fn piece(mut self, bytes: &[u8]) -> Folded {
        assert_eq!(bytes.len(), self.piece as usize, "a piece is one unit");
        self.running.update(bytes);
        self.pieces -= 1;
        if self.pieces > 0 {
            return Folded::More(self);
        }
        Folded::Whole(match self.running.finish() == self.stored {
            true => self.whole,
            false => Undecodable::Invalid,
        })
    }
}

/// A planted defect of a metadata block's reader or of the area, for the negative controls of the torn-landing tests.
#[cfg(test)]
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) enum Plant {
    OpenSkipsCrc,
    DeltaSkipsChunk,
    AtomicAdmitsSealed,
    /// [`Fold::begin`] admits a recorded unit of at most [`MAX_ROOT_UNIT`] bytes in place of [`WIDER_READ`].
    FoldCapped,
    SkipsIdentity,
    /// A matching magic suffices for [`open`] and `delta::decode` to admit a block.
    MagicAlone,
    AnyGeneration,
}

#[cfg(test)]
thread_local! {
    pub(crate) static PLANT: std::cell::Cell<Option<Plant>> = const { std::cell::Cell::new(None) };
}

#[cfg(test)]
pub(crate) fn planted(plant: Plant) -> bool {
    PLANT.with(std::cell::Cell::get) == Some(plant)
}

/// `block` holds a whole block of at least [`HEAD`] bytes; `checks` compares its stored crc32c with the crc32c computed over `block` with the four crc bytes read as zero.
pub(crate) fn checks(crc: Crc32c, block: &[u8]) -> bool {
    u32::from_le_bytes(field(block, CRC_AT)) == checksum(crc, block, dirty(block))
}

/// The offset from which `block`'s bytes after [`HEAD`] may be nonzero: the start of the first [`CHUNK`]-byte chunk after the head that holds a nonzero byte, or the end of the last whole chunk.
fn dirty(block: &[u8]) -> usize {
    let (chunks, _) = block[HEAD..].as_chunks::<CHUNK>();
    let zeros = chunks.iter().take_while(|chunk| zero(*chunk)).count();
    HEAD + CHUNK * zeros
}

/// The crc32c of the whole `block` with the crc field read as zero, for a block whose bytes from [`HEAD`] to `dirty` are zero: the head folds, a zero run carries its crc past the bytes after it, and of those bytes only the ones from `dirty` on fold.
fn checksum(crc: Crc32c, block: &[u8], dirty: usize) -> u32 {
    debug_assert!(zero(&block[HEAD..dirty]));
    let mut running = crc.start();
    running.update(&block[..CRC_AT]);
    running.update(&[0; 4]);
    running.update(&block[CRC_AT + 4..HEAD]);
    let rest = crc.zero_run((block.len() - HEAD) as u64);
    let tail = crc.checksum_of(crc.fold_from_zero(&block[dirty..]), &rest);
    crc.combine(running.finish(), &rest, tail)
}

/// Whether every byte of `bytes` is zero.
pub(crate) fn zero(bytes: &[u8]) -> bool {
    let (words, rest) = bytes.as_chunks::<8>();
    words
        .iter()
        .fold(0, |any, word| any | u64::from_ne_bytes(*word))
        == 0
        && rest.iter().all(|&byte| byte == 0)
}

pub(crate) fn field<const N: usize>(block: &[u8], at: usize) -> [u8; N] {
    let mut bytes = [0; N];
    bytes.copy_from_slice(&block[at..at + N]);
    bytes
}

/// [`patterned`] tests each root slot in 4,096-byte blocks.
pub(crate) const PATTERN_BLOCK: usize = 4096;
/// A block holds a pattern when any byte value occurs more than `BLOCK_BOUND` times across the sectors that
/// [`patterned`] counts. A block of independent uniform bytes holds one with a chance of about 6.4e-18.
pub(crate) const BLOCK_BOUND: usize = 64;
/// A 512-byte sector that [`patterned`] counts holds a pattern when any byte value occurs more than
/// `SECTOR_BOUND` times in it. A sector of independent uniform bytes holds one with a chance of about 4.9e-17.
pub(crate) const SECTOR_BOUND: usize = 24;

/// `Pattern` identifies which threshold [`patterned`] reports. The block threshold takes precedence; otherwise,
/// [`patterned`] reports the first sector that exceeds the sector threshold.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Pattern {
    /// A byte value occurs more than [`BLOCK_BOUND`] times in the block.
    Block,
    /// A byte value occurs more than [`SECTOR_BOUND`] times in the block's sector of this index.
    Sector(u8),
}

/// `slot` contains the bytes of one root slot. `patterned` returns the index of the first [`PATTERN_BLOCK`]-byte
/// block that holds a pattern, and the threshold that found it.
///
/// The RESET-sector check tests the first sector's header and zero tail in both encodings. The check accepts a
/// later sector only in `BlockWrite::Sealed` mode, when the sector has at least `TAG` bytes and every byte from
/// `TAG / 2` onward is zero. `patterned` skips blocks whose sectors all pass the zero-sector or the RESET-sector
/// check, even when their byte counts exceed a threshold. In every other block, `patterned` counts the sectors
/// that hold a nonzero byte. When `torn` is true, it counts only those that also fail the RESET-sector check.
pub(crate) fn patterned(slot: &[u8], write: BlockWrite, torn: bool) -> Option<(u32, Pattern)> {
    let (sealed, own) = match write {
        BlockWrite::Sealed => (true, SECTORED),
        BlockWrite::Atomic => (false, VERSION),
    };
    let reset = |at: usize, bytes: &[u8]| match at {
        0 => {
            bytes.len() >= HEAD
                && bytes[..VERSION_AT] == MAGIC
                && u16::from_le_bytes(field(bytes, VERSION_AT)) == own
                && bytes[ROLE_AT] == Role::Root as u8
                && u64::from_le_bytes(field(bytes, SEQUENCE_AT)) == 0
                && zero(&bytes[HEAD..])
        }
        _ => sealed && bytes.len() >= TAG && zero(&bytes[TAG / 2..]),
    };
    let sectors = PATTERN_BLOCK / SECTOR;
    for (index, block) in slot.chunks(PATTERN_BLOCK).enumerate() {
        let mut whole = [0_u16; 256];
        let (mut foreign, mut sector) = (false, None);
        for (at, bytes) in block.chunks(SECTOR).enumerate() {
            let zeros = zero(bytes);
            let ours = zeros || reset(index * sectors + at, bytes);
            foreign |= !ours;
            if zeros || ours && torn {
                continue;
            }
            let mut counts = [0_u16; 256];
            for &byte in bytes {
                counts[usize::from(byte)] += 1;
            }
            if sector.is_none()
                && counts
                    .iter()
                    .any(|&count| usize::from(count) > SECTOR_BOUND)
            {
                sector = Some(at as u8);
            }
            for (sum, count) in whole.iter_mut().zip(counts) {
                *sum += count;
            }
        }
        let found = match whole.iter().any(|&count| usize::from(count) > BLOCK_BOUND) {
            true => Some(Pattern::Block),
            false => sector.map(Pattern::Sector),
        };
        if let (true, Some(pattern)) = (foreign, found) {
            return Some((index as u32, pattern));
        }
    }
    None
}

/// `Ok` contains the format ID, writer generation, and role sequence, in that order.
pub(crate) type RootRead = Result<(FormatId, u64, u64), Undecodable>;

/// Slot B's candidate block lengths are the positive multiples of [`UNIT_BYTES`] up to [`MAX_ROOT_UNIT`].
const ROOT_LENGTHS: usize = (MAX_ROOT_UNIT / UNIT_BYTES) as usize;

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) struct Roots {
    /// Slot A, the block at byte 0.
    pub(crate) a: RootRead,
    /// `len` counts the bytes examined for slot A. A head with the [`MAGIC`] prefix supplies the length when its
    /// recorded unit is a positive multiple of [`UNIT_BYTES`] up to [`ROOT_AREA`]; otherwise `len` is [`UNIT_BYTES`].
    pub(crate) len: usize,
    pub(crate) b: [Option<RootRead>; ROOT_LENGTHS],
}

impl Roots {
    pub(crate) fn whole(&self) -> bool {
        self.a.is_ok() || self.b.iter().flatten().any(Result::is_ok)
    }
}

pub(crate) fn roots(crc: Crc32c, area: &[u8; ROOT_AREA]) -> Roots {
    let unit = UNIT_BYTES as usize;
    let recorded = |at: usize| {
        let head = &area[at..at + UNITS_AT];
        let len = u32::from_le_bytes(field(head, UNIT_AT)) as usize;
        let admitted =
            head[..VERSION_AT] == MAGIC && len != 0 && len.is_multiple_of(unit) && len <= ROOT_AREA;
        admitted.then_some(len)
    };
    let judge = |at: usize, len: usize, index: u64| {
        let block = &area[at..at + len];
        let write = match u16::from_le_bytes(field(block, VERSION_AT)) {
            SECTORED => BlockWrite::Sealed,
            _ => BlockWrite::Atomic,
        };
        verified(crc, block, write, index)
            .and_then(|opened| super::root::fields(block, opened).map(|_| opened))
    };
    let len = recorded(0).unwrap_or(unit);
    let a = judge(0, len, 0);
    let b = std::array::from_fn(|n| {
        let at = (n + 1) * unit;
        let stands = match a {
            Ok(_) if len <= MAX_ROOT_UNIT as usize => at == len,
            _ => recorded(at) == Some(at),
        };
        stands.then(|| judge(at, at, 1))
    });
    Roots { a, len, b }
}

impl std::fmt::Display for Roots {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        let slot = |f: &mut std::fmt::Formatter<'_>, name: &str, at: u64, read: &RootRead| {
            write!(f, "slot {name} at {at} ")?;
            match *read {
                Ok((format, generation, sequence)) => {
                    f.write_str("whole block format ")?;
                    for byte in format.0 {
                        write!(f, "{byte:02x}")?;
                    }
                    write!(f, " generation {generation} sequence {sequence}")
                }
                Err(Undecodable::Invalid | Undecodable::Blank) => {
                    f.write_str("not whole (invalid)")
                }
                Err(Undecodable::Unsupported { version }) => write!(
                    f,
                    "version {version:#06x} of another encoding, crc holds, another role"
                ),
                Err(Undecodable::Foreign { version }) => {
                    write!(f, "version {version:#06x} of another encoding, crc holds")
                }
                Err(Undecodable::ForeignLayout) => f.write_str("not whole (foreign layout)"),
            }
        };
        slot(f, "A", 0, &self.a)?;
        if self.len > MAX_ROOT_UNIT as usize {
            match self.a {
                Ok(_) => write!(f, " unit {}", self.len)?,
                Err(_) => write!(f, " over {} bytes", self.len)?,
            }
        }
        let mut found = false;
        for (n, read) in (1..).zip(&self.b) {
            if let Some(read) = read {
                f.write_str("; ")?;
                slot(f, "B", n * UNIT_BYTES, read)?;
                found = true;
            }
        }
        if found {
            return Ok(());
        }
        write!(
            f,
            "; no slot B: no block from {UNIT_BYTES} to {MAX_ROOT_UNIT} records its offset as its unit"
        )
    }
}
