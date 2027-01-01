//! The words that every page of a member's media is made of: a block, a step with its seal, the scalars, and the refusal that names a field.
//!
//! Offsets are relative to the range's first byte, and numbers are little-endian. A step, 4 KiB or 8 KiB, is the unit of metadata and of payload places.
//!
//! - A metadata step ends in four bytes of CRC-32C. [`close`] covers the preceding bytes. [`Region::page_of`] takes the check for the page's kind, which can also cover an ownership prefix.
//! - For a given place and seal context, a value has one image. Bytes that no field names are zero.
//! - A matching seal alone does not establish that the step is current or belongs at the requested place.

pub use super::layout::MAX_BLOCKS;
use super::layout::Step;
use crate::storage::{Crc32c, IO_UNIT};

/// Bytes in one logical block.
pub const BLOCK: usize = IO_UNIT;

pub(crate) const SEAL: usize = 4;

/// A page of a member behind its super pair.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Object {
    Hard,
    Record,
    Root,
    List,
    Results,
    Event,
}

/// Why a step is not the page that is asked for there.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Misfit {
    /// This field, by its name in the object's table, holds what no such page holds at this place and under this name. The seal is a field, and so are the length and the zeros between the fields.
    Field(Object, &'static str),
}

pub(crate) fn fit(fits: bool, object: Object, field: &'static str) -> Result<(), Misfit> {
    fits.then_some(()).ok_or(Misfit::Field(object, field))
}

/// Holds `page` against the one image of the value that was read from it, which `lay` puts into a step of zeros, and names the field of the first difference. So each value has one page, and a byte that no field names is a zero. `fields` has the first byte of each field that can differ here, and leaves out one that the value repeats as it was read.
pub fn one_image(
    object: Object,
    fields: &[(usize, &'static str)],
    page: &[u8],
    lay: impl FnOnce(&mut [u8]),
) -> Result<(), Misfit> {
    let mut image = [0; Step::EightKiB as usize];
    let image = &mut image[..page.len()];
    lay(image);
    let end = page.len() - SEAL;
    let Some(at) = (0..end).find(|at| image[*at] != page[*at]) else {
        return Ok(());
    };
    let behind = fields.partition_point(|(from, _)| *from <= at);
    Err(Misfit::Field(object, fields[behind - 1].1))
}

/// One of the two places of a pair.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Twin {
    First = 0,
    Second = 1,
}

/// The identity of one formatting of a range. The caller draws 16 fresh random bytes for each format.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct Lineage(pub [u8; 16]);

impl Lineage {
    /// Reads the identity field, not its authority. A caller relying on it must have checked the magic, seal and version.
    pub fn from_metadata(page: &[u8]) -> Option<Self> {
        Some(Self(*page.get(16..)?.first_chunk()?))
    }
}

/// The device range that a member owns: whole steps, from a multiple of the step.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct Region {
    start: u64,
    len: u64,
    step: Step,
}

impl Region {
    /// `None` when `start` or `len` is no multiple of the step, `len` is zero, or the end passes `i64::MAX`.
    pub fn new(start: u64, len: u64, step: Step) -> Option<Self> {
        let end = start.checked_add(len)?;
        let whole = (start | len).is_multiple_of(step as u64);
        (whole && len != 0 && end <= i64::MAX as u64).then_some(Self { start, len, step })
    }

    pub fn bytes(self) -> u64 {
        self.len
    }

    pub fn step(self) -> Step {
        self.step
    }

    /// The device offset of the range's byte `at`, which lies in the range or at its end.
    pub fn device(self, at: u64) -> u64 {
        self.start + at
    }

    /// Checks what each page that its place finds has alike. `sealed` holds a page of one step against the seal of its kind.
    pub fn page_of(
        self,
        object: Object,
        magic: &[u8; 8],
        page: &[u8],
        sealed: impl FnOnce(&[u8]) -> bool,
    ) -> Result<(), Misfit> {
        fit(page.len() == self.step as usize, object, "length")?;
        fit(sealed(page), object, "seal")?;
        fit(page[..8] == *magic, object, "magic")
    }
}

/// Writes the CRC-32C of the preceding bytes into the last four bytes of `step`.
pub fn close(crc: Crc32c, step: &mut [u8]) {
    let at = step.len() - SEAL;
    let sum = crc.checksum(&step[..at]);
    put32(step, at, sum);
}

/// The seal that `step` carries, whether or not its bytes fit it.
pub fn seal_of(step: &[u8]) -> u32 {
    get32(step, step.len() - SEAL)
}

pub fn sealed(crc: Crc32c, step: &[u8]) -> bool {
    seal_of(step) == crc.checksum(&step[..step.len() - SEAL])
}

/// Whether each byte of `step`, which has 8 KiB at most, is zero from `from` up to its seal. The slices are compared whole, because a lookup asks this of each directory on its path.
pub fn zero_until_seal(step: &[u8], from: usize) -> bool {
    let bytes = &step[from..step.len() - SEAL];
    *bytes == [0; Step::EightKiB as usize][..bytes.len()]
}

pub fn put64(bytes: &mut [u8], at: usize, value: u64) {
    bytes[at..at + 8].copy_from_slice(&value.to_le_bytes());
}

pub(crate) fn put32(bytes: &mut [u8], at: usize, value: u32) {
    bytes[at..at + 4].copy_from_slice(&value.to_le_bytes());
}

pub fn get64(bytes: &[u8], at: usize) -> u64 {
    u64::from_le_bytes(std::array::from_fn(|byte| bytes[at + byte]))
}

pub(crate) fn get32(bytes: &[u8], at: usize) -> u32 {
    u32::from_le_bytes(std::array::from_fn(|byte| bytes[at + byte]))
}
