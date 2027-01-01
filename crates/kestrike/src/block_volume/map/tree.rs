//! A map path is immutable once written. Replacing a range copies its changed leaves and their ancestors in child-first order.

use super::entry::{Error, Mapping, Op, Place, Refused, Stored};
use super::pages::{BODY, Codec, END, Page, PageId, Pages, id_word};
use crate::block_volume::format::{BLOCK, MAX_BLOCKS, get32, get64, put32, put64, zero_until_seal};
use crate::block_volume::layout::{BLOCK_BITS, LEAF, MAX_LEVEL, RADIX_BITS, map_pages};
use crate::storage::Crc32c;

const ENTRY: usize = 20;
const _: () = assert!(LEAF == (END - BODY) / ENTRY);
const MAP_KIND: u32 = 16;
// A bounded span touches at most two leaves. Their paths share the root.
const MAX_CHANGES: usize = 2 * MAX_LEVEL as usize + 1;
const _: () = assert!(MAX_BLOCKS <= LEAF + 1);
/// The bits of the view that follow the block in the first word. The view's bits above them stand above the birth.
const VIEW_LOW_BITS: u32 = 26;
/// The bits of a leaf entry's last word that hold the birth.
const BIRTH_BITS: u32 = 54;
/// Bits 62 and 63 of a place are its caller's marks. They stand in the first word of the entry as they do in the place.
const MARKS: u64 = 0b11 << 62;

/// A page gained, lost or replaced on one head path. An older selectable root may still name `old`.
#[derive(Clone, Copy, Debug, Default, Eq, PartialEq)]
pub struct PageChange {
    pub old: Option<PageId>,
    pub new: Option<PageId>,
}

#[derive(Debug, Default, Eq, PartialEq)]
pub struct ChangedPages {
    changes: [PageChange; MAX_CHANGES],
    len: usize,
}

impl ChangedPages {
    fn push(&mut self, old: Option<PageId>, new: Option<PageId>) {
        self.changes[self.len] = PageChange { old, new };
        self.len += 1;
    }

    pub fn as_slice(&self) -> &[PageChange] {
        &self.changes[..self.len]
    }
}

const fn span(level: u8) -> u64 {
    (LEAF as u64) << (RADIX_BITS * level)
}

/// The depth of every path is fixed by the booked block count, even when the current volume is smaller.
#[derive(Clone, Copy)]
pub struct Tree {
    codec: Codec,
    blocks: u64,
    level: u8,
}

impl Tree {
    /// Refuses an empty booking or one that needs more than four directory levels.
    pub fn new(blocks: u64) -> Result<Self, Refused> {
        let (_, level) = map_pages(blocks).ok_or(Refused::Limits)?;
        Ok(Self {
            codec: Codec(Crc32c::detect()),
            blocks,
            level: level as u8,
        })
    }

    fn check_run(&self, first: u64, len: usize) -> Result<(), Refused> {
        if (1..=LEAF).contains(&len)
            && first
                .checked_add(len as u64)
                .is_some_and(|end| end <= self.blocks)
        {
            Ok(())
        } else {
            Err(Refused::Span)
        }
    }

    fn page<P: Pages>(
        self,
        pages: &mut P,
        id: PageId,
        level: u8,
        base: u64,
    ) -> Result<Page, Error<P::Fault>> {
        let page = self
            .codec
            .read(pages, id, MAP_KIND + u32::from(level), base)?;
        // Behind the last child that the booking has below a directory only zeros stand; a byte there would be copied into each later version and keep an emptied directory in the map. `rewrite` looks at the rest of a leaf, which a read does not use.
        if level > 0 {
            let children = (self.blocks - base).div_ceil(span(level - 1));
            let children = children.min(1 << RADIX_BITS) as usize;
            if !zero_until_seal(&page, BODY + 8 * children) {
                return Err(Error::Corrupt);
            }
        }
        Ok(page)
    }

    /// Reads up to one leaf's count of entries from a root in this store and booking. Two leaves share one read of each common directory. A hole is `None`. On error, `out` can hold a prefix, not a completed read.
    pub fn read<P: Pages>(
        self,
        pages: &mut P,
        root: Option<PageId>,
        first: u64,
        out: &mut [Option<Mapping>],
    ) -> Result<(), Error<P::Fault>> {
        self.check_run(first, out.len())?;
        self.read_range(pages, root, self.level, first, out)
    }

    fn read_range<P: Pages>(
        self,
        pages: &mut P,
        mut id: Option<PageId>,
        level: u8,
        first: u64,
        out: &mut [Option<Mapping>],
    ) -> Result<(), Error<P::Fault>> {
        for level in (1..=level).rev() {
            let Some(parent) = id else { break };
            let base = first / span(level) * span(level);
            let page = self.page(pages, parent, level, base)?;
            let child_span = span(level - 1);
            let offset = first - base;
            let field = BODY + 8 * (offset / child_span) as usize;
            id = PageId::new(get64(&page, field));
            let remaining = child_span - offset % child_span;
            if remaining < out.len() as u64 {
                // The range touches at most two leaves, so neither half splits again.
                let next = PageId::new(get64(&page, field + 8));
                let (left, right) = out.split_at_mut(remaining as usize);
                self.read_range(pages, id, level - 1, first, left)?;
                return self.read_range(pages, next, level - 1, first + remaining, right);
            }
        }
        if let Some(id) = id {
            let slot = first % span(0);
            let leaf = self.codec.read(pages, id, MAP_KIND, first - slot)?;
            for (i, entry) in out.iter_mut().enumerate() {
                let at = BODY + ENTRY * (slot as usize + i);
                *entry = decode(&leaf[at..at + ENTRY]).map_err(|()| Error::Corrupt)?;
            }
        } else {
            out.fill(None);
        }
        Ok(())
    }

    /// Copies the paths for a nonempty span of at most one leaf's count. The changes are child-first. On error the old root still stands; the store owns any children already written.
    pub fn replace<P: Pages>(
        self,
        pages: &mut P,
        root: Option<PageId>,
        first: u64,
        entries: &[Option<Mapping>],
    ) -> Result<(Option<PageId>, ChangedPages), Error<P::Fault>> {
        self.check_run(first, entries.len())?;
        // Checked ahead of the first page write, so a refusal leaves the store as it was.
        if !entries.iter().flatten().all(fits) {
            return Err(Refused::Entry.into());
        }
        let mut changes = ChangedPages::default();
        let root = self.rewrite(pages, root, self.level, first, entries, &mut changes)?;
        Ok((root, changes))
    }

    fn rewrite<P: Pages>(
        self,
        pages: &mut P,
        id: Option<PageId>,
        level: u8,
        first: u64,
        entries: &[Option<Mapping>],
        changes: &mut ChangedPages,
    ) -> Result<Option<PageId>, Error<P::Fault>> {
        let base = first / span(level) * span(level);
        let mut page = match id {
            Some(id) => self.page(pages, id, level, base)?,
            None => Codec::blank(MAP_KIND + u32::from(level), base),
        };
        let mut changed = false;
        if level == 0 {
            let offset = BODY + (first - base) as usize * ENTRY;
            let slots = page[offset..].as_chunks_mut::<ENTRY>().0;
            for (slot, entry) in slots.iter_mut().zip(entries) {
                let bytes = encode(*entry);
                changed |= *slot != bytes;
                *slot = bytes;
            }
            // The rest of the leaf would get a new seal: each entry of the booking has to decode, and behind the booking only zeros stand.
            let end = BODY + (self.blocks - base).min(LEAF as u64) as usize * ENTRY;
            let booked = page[BODY..end].as_chunks::<ENTRY>().0;
            if booked.iter().any(|slot| decode(slot).is_err()) || !zero_until_seal(&page, end) {
                return Err(Error::Corrupt);
            }
        } else {
            let child_span = span(level - 1);
            let mut done = 0;
            while done < entries.len() {
                let at = first + done as u64 - base;
                let n = (child_span - at % child_span).min((entries.len() - done) as u64) as usize;
                let field = BODY + 8 * (at / child_span) as usize;
                let old = PageId::new(get64(&page, field));
                let new = self.rewrite(
                    pages,
                    old,
                    level - 1,
                    base + at,
                    &entries[done..done + n],
                    changes,
                )?;
                changed |= old != new;
                put64(&mut page, field, id_word(new));
                done += n;
            }
        }
        if !changed {
            return Ok(id);
        }
        let new = if zero_until_seal(&page, BODY) {
            None
        } else {
            Some(self.codec.write(pages, page)?)
        };
        changes.push(id, new);
        Ok(new)
    }
}

/// Whether a leaf entry has the bits for `entry`: a place on a block below 256 TiB, a view below 2^36 and a birth from 1 to below 2^54.
fn fits(entry: &Mapping) -> bool {
    let address = entry.stored.place.0 & !MARKS;
    address.is_multiple_of(BLOCK as u64)
        && (address / BLOCK as u64) >> BLOCK_BITS == 0
        && entry.view >> (VIEW_LOW_BITS + u64::BITS - BIRTH_BITS) == 0
        && entry.birth.0 != 0
        && entry.birth.0 >> BIRTH_BITS == 0
}

/// The 20 bytes of an entry that [`fits`], or of a hole, which is zeros. The packed words stay inside this file.
///
/// | Bytes | Bits | |
/// | --- | --- | --- |
/// | 0 to 7 | 0 to 35 | the place's block |
/// | | 36 to 61 | the low 26 bits of the view |
/// | | 62, 63 | the caller's marks of the place |
/// | 8 to 11 | | the check word |
/// | 12 to 19 | 0 to 53 | the birth |
/// | | 54 to 63 | the high 10 bits of the view |
fn encode(entry: Option<Mapping>) -> [u8; ENTRY] {
    let mut bytes = [0; ENTRY];
    if let Some(entry) = entry {
        let place = entry.stored.place.0;
        let low = entry.view & ((1 << VIEW_LOW_BITS) - 1);
        let first = ((place & !MARKS) / BLOCK as u64) | (low << BLOCK_BITS) | (place & MARKS);
        put64(&mut bytes, 0, first);
        put32(&mut bytes, 8, entry.stored.word);
        let high = entry.view >> VIEW_LOW_BITS;
        put64(&mut bytes, 12, entry.birth.0 | (high << BIRTH_BITS));
    }
    bytes
}

/// The entry of 20 bytes, or `None` for a hole. The birth is the low 54 bits of the last word, and a birth of 0 beside any other set bit is damage.
fn decode(bytes: &[u8]) -> Result<Option<Mapping>, ()> {
    let (first, last) = (get64(bytes, 0), get64(bytes, 12));
    let birth = Op(last & ((1 << BIRTH_BITS) - 1));
    if birth.0 == 0 {
        return if bytes.iter().all(|&byte| byte == 0) {
            Ok(None)
        } else {
            Err(())
        };
    }
    let block = first & ((1 << BLOCK_BITS) - 1);
    let low = (first >> BLOCK_BITS) & ((1 << VIEW_LOW_BITS) - 1);
    Ok(Some(Mapping {
        stored: Stored {
            place: Place((block * BLOCK as u64) | (first & MARKS)),
            word: get32(bytes, 8),
        },
        birth,
        view: low | ((last >> BIRTH_BITS) << VIEW_LOW_BITS),
    }))
}
