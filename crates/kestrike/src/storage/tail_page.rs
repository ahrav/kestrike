//! A tail page is one payload unit whose rows hold the last 1 to [`KEPT_MAX`] bytes of records. Each row carries its
//! record's allocation word, and a record's [`TailPlace`] names the page's unit.

use std::sync::atomic::{AtomicU64, Ordering};

#[cfg(test)]
use super::allocation::AllocationId;
use super::device::AttachShape;
use super::extent::LOCATOR_START_LIMIT;
use super::kept::KEPT_MAX;
use super::layout::IO_UNIT;
use super::owner::Pool;
use super::record::{
    Crc32c, ExpectedHeader, ExtentPosition, HeaderMismatch, RecordConfig, RecordIdentity,
    verify_header,
};
use crate::bind::DeviceKind;

pub(crate) const TAIL_ROWS: u16 = 64;
pub(crate) const MEMBER_UNITS: u32 = 15;

const _: () = {
    let end = MEMBER_UNITS * IO_UNIT as u32 + KEPT_MAX as u32;
    let kinds = [DeviceKind::Ebs, DeviceKind::Nvme, DeviceKind::Hdd];
    let mut at = 0;
    while at < kinds.len() {
        let facts = AttachShape::facts(kinds[at]);
        assert!(end <= facts.transfer / facts.read_parts);
        at += 1;
    }
};
const SET: u64 = LOCATOR_START_LIMIT;

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) struct TailPlace(u64);

impl TailPlace {
    pub(crate) fn new(unit: u64) -> Option<Self> {
        (unit < LOCATOR_START_LIMIT).then_some(Self(unit))
    }

    pub(crate) fn unit(self) -> u64 {
        self.0
    }
}

#[derive(Clone, Copy)]
pub(crate) struct TailPlaces<'a>(&'a [AtomicU64]);

impl TailPlaces<'_> {
    pub(crate) fn is_empty(&self) -> bool {
        self.0.is_empty()
    }

    #[inline]
    pub(crate) fn get(&self, slot: usize) -> Option<TailPlace> {
        let word = self.0.get(slot)?.load(Ordering::Acquire);
        (word & SET != 0).then_some(TailPlace(word & !SET))
    }

    #[cfg(test)]
    pub(crate) fn join(&self, id: AllocationId, place: TailPlace) -> bool {
        let word = self.0.get(id.slot_index());
        word.map(|word| word.store(place.unit() | SET, Ordering::Release))
            .is_some()
    }

    #[cfg(test)]
    pub(crate) fn take(&self, slot: usize) -> Option<TailPlace> {
        let word = self.0.get(slot)?.swap(0, Ordering::AcqRel);
        (word & SET != 0).then_some(TailPlace(word & !SET))
    }
}

#[cfg(test)]
thread_local! {
    pub(crate) static PLACES: std::cell::Cell<&'static [AtomicU64]> = const { std::cell::Cell::new(&[]) };
}

impl Pool {
    #[inline(always)]
    pub(super) fn tail_places(&self) -> TailPlaces<'_> {
        #[cfg(test)]
        return TailPlaces(PLACES.get());
        #[cfg(not(test))]
        TailPlaces(&[])
    }
}

pub(crate) fn page_identity(unit: u64, session: u64) -> RecordIdentity {
    let mut key = [0; 32];
    key[..8].copy_from_slice(b"IMGCKTP1");
    RecordIdentity {
        key,
        allocation: unit,
        session,
        version: unit,
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) enum RowMismatch {
    Header(HeaderMismatch),
    Chunk,
    Rows,
    Member,
}

pub(crate) fn open_row(
    crc: Crc32c,
    page: &[u8],
    place: TailPlace,
    word: u64,
    session: u64,
    len: u8,
) -> Result<&[u8], RowMismatch> {
    let config = RecordConfig {
        chunk_len: IO_UNIT as u32,
    };
    let config = (config.validate()).unwrap_or_else(|_| unreachable!("one unit is a window"));
    let expected = ExpectedHeader {
        identity: page_identity(place.unit(), session),
        reader: session,
        position: ExtentPosition::FIRST,
        len_units: 1,
        lengths: None,
    };
    let header = verify_header(crc, &config, page, &expected).map_err(RowMismatch::Header)?;
    let layout = (config.claimed_layout(page, 0, 1, None)).map_err(RowMismatch::Header)?;
    let start = layout.header_bytes();
    let payload = (page.get(start..start + layout.payload_len() as usize))
        .filter(|_| layout.chunk_count() == 1)
        .ok_or(RowMismatch::Rows)?;
    if crc.checksum(payload) != header.chunk_crc(0) {
        return Err(RowMismatch::Chunk);
    }
    row_of(payload, word, usize::from(len))
}

fn row_of(payload: &[u8], word: u64, len: usize) -> Result<&[u8], RowMismatch> {
    let (count, mut rows) = payload.split_first_chunk::<2>().ok_or(RowMismatch::Rows)?;
    let count = u16::from_le_bytes(*count);
    if count > TAIL_ROWS {
        return Err(RowMismatch::Rows);
    }
    let mut found = None;
    for _ in 0..count {
        let (named, rest) = rows.split_first_chunk::<8>().ok_or(RowMismatch::Rows)?;
        let (held, rest) = rest.split_first_chunk::<2>().ok_or(RowMismatch::Rows)?;
        let held = usize::from(u16::from_le_bytes(*held));
        let (tail, rest) = (rest.split_at_checked(held))
            .filter(|_| (1..=KEPT_MAX).contains(&held))
            .ok_or(RowMismatch::Rows)?;
        if u64::from_le_bytes(*named) == word && held == len {
            found = Some(tail);
        }
        rows = rest;
    }
    match rows {
        [] => found.ok_or(RowMismatch::Member),
        _ => Err(RowMismatch::Rows),
    }
}
