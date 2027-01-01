//! Page storage makes each child readable before the map writes the root that names it.

use std::num::NonZeroU64;

use super::entry::Error;
use crate::block_volume::format::{BLOCK, SEAL, close, get32, get64, put32, put64, sealed};
use crate::storage::Crc32c;

pub type Page = [u8; BLOCK];
pub(super) const BODY: usize = 12;
pub(super) const END: usize = BLOCK - SEAL;

#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub struct PageId(NonZeroU64);

impl PageId {
    pub fn new(id: u64) -> Option<Self> {
        NonZeroU64::new(id).map(Self)
    }

    pub fn get(self) -> u64 {
        self.0.get()
    }
}

/// A successful write returns a new immutable page, readable from the store when the call returns, and durable before a root that names it is published.
/// The store owns page IDs, including reclamation after the caller ends its root and replay pins.
/// A read returns the complete page for the requested ID or an error. Of a page's identity the map checks the kind and the first block alone: an older page at the same address and a page of another volume can pass, each under a valid seal of its own.
pub trait Pages {
    type Fault;

    fn write_page(&mut self, page: &Page) -> Result<PageId, Self::Fault>;
    fn read_page(&mut self, id: PageId, page: &mut Page) -> Result<(), Self::Fault>;
}

#[derive(Clone, Copy)]
pub(super) struct Codec(pub(super) Crc32c);

impl Codec {
    pub(super) fn blank(kind: u32, key: u64) -> Page {
        let mut page = [0; BLOCK];
        put32(&mut page, 0, kind);
        put64(&mut page, 4, key);
        page
    }

    pub(super) fn read<P: Pages>(
        self,
        pages: &mut P,
        id: PageId,
        kind: u32,
        key: u64,
    ) -> Result<Page, Error<P::Fault>> {
        let mut page = [0; BLOCK];
        pages.read_page(id, &mut page).map_err(Error::Io)?;
        if get32(&page, 0) != kind || get64(&page, 4) != key || !sealed(self.0, &page) {
            return Err(Error::Corrupt);
        }
        Ok(page)
    }

    pub(super) fn write<P: Pages>(
        self,
        pages: &mut P,
        mut page: Page,
    ) -> Result<PageId, Error<P::Fault>> {
        close(self.0, &mut page);
        pages.write_page(&page).map_err(Error::Io)
    }
}

pub(super) fn id_word(id: Option<PageId>) -> u64 {
    id.map_or(0, PageId::get)
}
