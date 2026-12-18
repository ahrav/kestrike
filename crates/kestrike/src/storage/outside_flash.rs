//! [`Flash`] models replay writes in 4,096-byte pages. Each write programs the next page in an open erase block and updates the logical page's mapping. The greedy cleaner moves the valid pages from a closed block with the fewest valid pages, then erases that block (Desnoyers, *Analytic Models of SSD Write Performance*, ACM TOS 2014).
//!
//! - `place` and `holds` are inverse mappings for mapped pages. `valid[block]` counts the mapped physical pages in `block`.
//! - Each closed block stands in the list of its valid count at the index `at[block]` names. Open and erased blocks have `at[block] == NONE`.
//! - [`Flash::new`] requires at least `RESERVE + 3` spare blocks after rounding logical capacity up to whole blocks.
//! - [`Flash`] models the payload writes the storage submits and the extents the storage releases.

use std::cell::{Cell, RefCell};
use std::sync::atomic::Ordering;

use super::held::Held;
use super::os::Platform;
use super::owner::Storage;
use super::tables::SlotState;
use super::word;

const NONE: u32 = u32::MAX;
const PAGE: u64 = 4096;
/// The cleaner restores the erased-block pool to `RESERVE` blocks before the host takes one.
const RESERVE: usize = 2;
const HOST: usize = 0;
const MOVED: usize = 1;

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) struct Geometry {
    pub block_pages: u32,
    pub spare_thousandths: u32,
    pub deallocates: bool,
    pub sorts_moved: bool,
}

/// `mapped` counts currently mapped pages. The other counters accumulate over the lifetime of [`Flash`]; `deallocated` counts pages that changed from mapped to unmapped on release.
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq)]
pub(crate) struct Programmed {
    pub host: u64,
    pub moved: u64,
    pub erased: u64,
    pub deallocated: u64,
    pub mapped: u64,
}

pub(crate) struct Flash {
    geometry: Geometry,
    place: Vec<u32>,
    holds: Vec<u32>,
    valid: Vec<u32>,
    lists: Vec<Vec<u32>>,
    at: Vec<u32>,
    erased: Vec<u32>,
    /// Each pair stores a block ID and its programmed-page count. `NONE` marks an empty open-block slot.
    open: [(u32, u32); 2],
    /// `least` bounds every closed block's valid-page count from below.
    least: usize,
    counts: Programmed,
}

impl Flash {
    pub(crate) fn new(logical_pages: u64, geometry: Geometry) -> Self {
        let per = u64::from(geometry.block_pages);
        let logical = logical_pages.div_ceil(per.max(1));
        let blocks = logical + (logical * u64::from(geometry.spare_thousandths)).div_ceil(1000);
        assert!(
            per > 0 && blocks >= logical + RESERVE as u64 + 3 && blocks * per < u64::from(NONE),
            "{geometry:?} over {logical_pages} pages"
        );
        Self {
            geometry,
            place: vec![NONE; logical_pages as usize],
            holds: vec![NONE; (blocks * per) as usize],
            valid: vec![0; blocks as usize],
            lists: vec![Vec::new(); per as usize + 1],
            at: vec![NONE; blocks as usize],
            erased: (0..blocks as u32).rev().collect(),
            open: [(NONE, 0); 2],
            least: per as usize,
            counts: Programmed::default(),
        }
    }

    pub(crate) fn geometry(&self) -> Geometry {
        self.geometry
    }

    pub(crate) fn programmed(&self) -> Programmed {
        self.counts
    }

    /// `over` measures the physical-to-logical capacity ratio, counting a partial logical block at its fractional size.
    pub(crate) fn over(&self) -> f64 {
        let per = f64::from(self.geometry.block_pages);
        self.valid.len() as f64 / (self.place.len() as f64 / per)
    }

    fn close(&mut self, block: u32) {
        let count = self.valid[block as usize] as usize;
        self.at[block as usize] = self.lists[count].len() as u32;
        self.lists[count].push(block);
        self.least = self.least.min(count);
    }

    fn unlist(&mut self, block: u32) {
        let count = self.valid[block as usize] as usize;
        let index = std::mem::replace(&mut self.at[block as usize], NONE) as usize;
        self.lists[count].swap_remove(index);
        if let Some(&swapped) = self.lists[count].get(index) {
            self.at[swapped as usize] = index as u32;
        }
    }

    fn unmap(&mut self, physical: u32) {
        let block = physical / self.geometry.block_pages;
        self.holds[physical as usize] = NONE;
        if self.at[block as usize] == NONE {
            self.valid[block as usize] -= 1;
        } else {
            self.unlist(block);
            self.valid[block as usize] -= 1;
            self.close(block);
        }
        self.counts.mapped -= 1;
    }

    fn full(&self, stream: usize) -> bool {
        self.open[stream].0 == NONE || self.open[stream].1 == self.geometry.block_pages
    }

    fn program(&mut self, logical: u32, stream: usize) {
        if self.full(stream) {
            if self.open[stream].0 != NONE {
                self.close(self.open[stream].0);
            }
            let block = self.erased.pop().expect("an erased block");
            self.open[stream] = (block, 0);
        }
        let (block, next) = self.open[stream];
        let physical = block * self.geometry.block_pages + next;
        self.open[stream].1 += 1;
        self.holds[physical as usize] = logical;
        self.place[logical as usize] = physical;
        self.valid[block as usize] += 1;
        self.counts.mapped += 1;
    }

    fn clean(&mut self) {
        let per = self.geometry.block_pages;
        let stream = if self.geometry.sorts_moved {
            MOVED
        } else {
            HOST
        };
        while self.erased.len() < RESERVE {
            while self.least < per as usize && self.lists[self.least].is_empty() {
                self.least += 1;
            }
            assert!(self.least < per as usize, "every closed block is full");
            let victim = *(self.lists[self.least].last()).expect("a closed block");
            self.unlist(victim);
            for physical in victim * per..(victim + 1) * per {
                let logical = self.holds[physical as usize];
                if logical != NONE {
                    self.holds[physical as usize] = NONE;
                    self.valid[victim as usize] -= 1;
                    self.counts.mapped -= 1;
                    self.program(logical, stream);
                    self.counts.moved += 1;
                }
            }
            self.erased.push(victim);
            self.counts.erased += 1;
        }
    }

    /// A full host block closes ahead of the cleaner's pass, so the pass can take it.
    pub(crate) fn write(&mut self, logical: u32) {
        let old = self.place[logical as usize];
        if old != NONE {
            self.unmap(old);
        }
        if self.full(HOST) {
            if self.open[HOST].0 != NONE {
                self.close(self.open[HOST].0);
                self.open[HOST] = (NONE, 0);
            }
            self.clean();
        }
        self.program(logical, HOST);
        self.counts.host += 1;
    }

    pub(crate) fn deallocate(&mut self, logical: u32) {
        let old = std::mem::replace(&mut self.place[logical as usize], NONE);
        if old != NONE {
            self.unmap(old);
            self.counts.deallocated += 1;
        }
    }

    /// Panics where the maps, the valid counts or the lists disagree.
    pub(crate) fn check(&self) {
        let per = self.geometry.block_pages as usize;
        let mut mapped = 0u64;
        for (logical, &physical) in self.place.iter().enumerate() {
            if physical != NONE {
                assert_eq!(self.holds[physical as usize] as usize, logical);
                mapped += 1;
            }
        }
        assert_eq!(mapped, self.counts.mapped);
        let valid: u64 = self.valid.iter().map(|&count| u64::from(count)).sum();
        assert_eq!(valid, mapped);
        for (block, &count) in self.valid.iter().enumerate() {
            let pages = &self.holds[block * per..(block + 1) * per];
            let held = pages.iter().filter(|&&logical| logical != NONE).count();
            assert_eq!(held, count as usize, "block {block}");
            if self.at[block] != NONE {
                let listed = self.lists[count as usize][self.at[block] as usize];
                assert_eq!(listed as usize, block);
            }
        }
        let listed: usize = self.lists.iter().map(Vec::len).sum();
        let open = self.open.iter().filter(|open| open.0 != NONE).count();
        assert_eq!(listed + open + self.erased.len(), self.valid.len());
    }
}

const _: () = assert!(super::IO_UNIT as u64 == PAGE);

thread_local! {
    static MODELS: RefCell<Vec<Flash>> = const { RefCell::new(Vec::new()) };
    static RELEASED: RefCell<Vec<(u64, u64)>> = const { RefCell::new(Vec::new()) };
    static PREFIX: Cell<u64> = const { Cell::new(0) };
    static METADATA: Cell<u64> = const { Cell::new(0) };
    static ASKED: RefCell<String> = const { RefCell::new(String::new()) };
    static LINKED: RefCell<Vec<usize>> = const { RefCell::new(Vec::new()) };
    static UNLINKED: RefCell<Vec<usize>> = const { RefCell::new(Vec::new()) };
    static EXTENTS: RefCell<Vec<Member>> = const { RefCell::new(Vec::new()) };
}

/// The extent a linked slot held when [`settle`] last read it; `units == 0` marks an empty entry.
#[derive(Clone, Copy, Default)]
struct Member {
    start: u64,
    units: u32,
    incarnation: u32,
}

/// The next [`start`] on this thread creates one model per nonempty comma-separated entry in `spec`. Each entry has the form `block_pages/spare_thousandths/deallocates/sorts_moved`.
pub(crate) fn ask(spec: &str) {
    ASKED.set(spec.to_owned());
}

/// `start` takes the asked `spec` and replaces the thread's models. Each model's logical pages are the payload units from `prefix_bytes` to `device_bytes`.
pub(crate) fn start(device_bytes: u64, prefix_bytes: u64) {
    let spec = ASKED.take();
    let models = (spec.split(',').filter(|entry| !entry.is_empty()))
        .map(|entry| {
            let fields: Vec<u32> = (entry.split('/'))
                .map(|field| field.parse().expect("a number"))
                .collect();
            let [block_pages, spare_thousandths, deallocates, sorts_moved] = fields[..] else {
                panic!("{entry}: four fields");
            };
            Flash::new(
                (device_bytes - prefix_bytes) / PAGE,
                Geometry {
                    block_pages,
                    spare_thousandths,
                    deallocates: deallocates != 0,
                    sorts_moved: sorts_moved != 0,
                },
            )
        })
        .collect();
    MODELS.set(models);
    RELEASED.take();
    PREFIX.set(prefix_bytes);
    METADATA.set(0);
    LINKED.take();
    UNLINKED.take();
    EXTENTS.take();
}

fn modeled() -> bool {
    MODELS.with_borrow(|models| !models.is_empty())
}

pub(crate) fn released(start: u64, units: u64) {
    if modeled() {
        RELEASED.with_borrow_mut(|released| released.push((start, units)));
    }
}

pub(crate) fn linked(slot: usize) {
    if modeled() {
        LINKED.with_borrow_mut(|linked| linked.push(slot));
    }
}

pub(crate) fn unlinked(slot: usize) {
    if modeled() {
        UNLINKED.with_borrow_mut(|unlinked| unlinked.push(slot));
    }
}

/// `settle` keeps an unlinked slot's recorded extent while the same incarnation remains resident; otherwise, it passes the extent to [`released`]. It then records direct extents for linked resident slots.
pub(crate) fn settle<P: Platform>(storage: &Storage<P>) {
    let (unlinked, linked) = (UNLINKED.take(), LINKED.take());
    if unlinked.is_empty() && linked.is_empty() {
        return;
    }
    let Some(live) = storage.live_pool() else {
        return;
    };
    let records = live.records();
    let read = |slot: usize| {
        let current = records[slot].ident.load(Ordering::Relaxed);
        let resident = word::state(current) == SlotState::Resident;
        (resident, word::incarnation(current))
    };
    EXTENTS.with_borrow_mut(|extents| {
        if extents.len() < records.len() {
            extents.resize(records.len(), Member::default());
        }
        for slot in unlinked {
            let member = std::mem::take(&mut extents[slot]);
            if member.units == 0 {
                continue;
            }
            if read(slot) == (true, member.incarnation) {
                extents[slot] = member;
            } else {
                released(member.start, u64::from(member.units));
            }
        }
        for slot in linked {
            let (resident, incarnation) = read(slot);
            if let (true, Some(Held::Direct(locator))) =
                (resident, Held::decode(records[slot].locator()))
            {
                extents[slot] = Member {
                    start: locator.start_unit(),
                    units: locator.len_units(),
                    incarnation,
                };
            }
        }
    });
}

/// A device write starting below the payload adds the page count for `start..end` to [`metadata_pages`] and leaves released extents pending. On a payload write, models with `geometry.deallocates` unmap all pending extents before writing the payload pages.
pub(crate) fn wrote(start: u64, end: u64) {
    let prefix = PREFIX.get();
    if start < prefix {
        METADATA.set(METADATA.get() + end.div_ceil(PAGE) - start / PAGE);
        return;
    }
    let released = RELEASED.take();
    MODELS.with_borrow_mut(|models| {
        for model in models.iter_mut() {
            if model.geometry.deallocates {
                for &(unit, units) in &released {
                    for page in unit..unit + units {
                        model.deallocate(page as u32);
                    }
                }
            }
            for page in (start - prefix) / PAGE..(end - prefix).div_ceil(PAGE) {
                model.write(page as u32);
            }
        }
    });
}

pub(crate) fn metadata_pages() -> u64 {
    METADATA.get()
}

pub(crate) fn read() -> Vec<(Geometry, f64, Programmed)> {
    MODELS.with_borrow(|models| {
        (models.iter())
            .map(|model| {
                model.check();
                (model.geometry(), model.over(), model.programmed())
            })
            .collect()
    })
}

pub(crate) fn print(name: &str, at: usize) {
    let models = MODELS.with_borrow(|models| {
        (models.iter())
            .map(|model| (model.geometry(), model.over(), model.programmed()))
            .collect::<Vec<_>>()
    });
    let metadata = metadata_pages();
    for (geometry, over, counts) in models {
        println!(
            "RS {name} flash at={at} block_pages={} spare={} deallocates={} sorts={} over={over:.4} host={} moved={} erased={} deallocated={} mapped={} metadata={metadata}",
            geometry.block_pages,
            geometry.spare_thousandths,
            u8::from(geometry.deallocates),
            u8::from(geometry.sorts_moved),
            counts.host,
            counts.moved,
            counts.erased,
            counts.deallocated,
            counts.mapped,
        );
    }
}
