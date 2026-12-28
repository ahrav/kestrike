//! Each [`REGION_UNITS`]-unit region has a doubly linked list of slots whose direct extents start there.
//!
//! Below the `built` cursor, the lists index slots that hold direct extents.

use std::sync::OnceLock;
use std::sync::atomic::{AtomicU32, AtomicUsize, Ordering};

use super::held::Held;
use super::slot::Record;
use super::tables::SlotState;
use super::word::STATE;

pub(super) const REGION_UNITS: u64 = 256;

/// `heads` and `links` encode slot indices as `slot + 1`; zero denotes an empty head or link.
#[derive(Debug)]
struct Lists {
    heads: Box<[AtomicU32]>,
    links: Box<[[AtomicU32; 2]]>,
}

#[derive(Debug)]
pub(super) struct PlaceLists {
    lists: OnceLock<Lists>,
    slots: usize,
    regions: usize,
    built: AtomicUsize,
}

fn words<T>(count: usize, zero: impl Fn() -> T) -> Box<[T]> {
    (0..count).map(|_| zero()).collect()
}

impl Lists {
    fn push(&self, slot: usize, start_unit: u64) {
        let head = &self.heads[PlaceLists::region(start_unit)];
        let (named, first) = (slot as u32 + 1, head.load(Ordering::Relaxed));
        self.links[slot][0].store(0, Ordering::Relaxed);
        self.links[slot][1].store(first, Ordering::Relaxed);
        if first != 0 {
            self.links[first as usize - 1][0].store(named, Ordering::Relaxed);
        }
        head.store(named, Ordering::Relaxed);
    }

    fn holds(&self, slot: usize, region: usize) -> bool {
        self.links[slot][0].load(Ordering::Relaxed) != 0
            || self.heads[region].load(Ordering::Relaxed) == slot as u32 + 1
    }
}

impl PlaceLists {
    pub(super) const fn new(slots: usize, payload_units: u64) -> Self {
        Self {
            lists: OnceLock::new(),
            slots,
            regions: payload_units.div_ceil(REGION_UNITS) as usize,
            built: AtomicUsize::new(0),
        }
    }

    pub(super) const HANDLE: usize = size_of::<Self>();

    pub(super) const fn bytes(slots: usize, payload_units: u64) -> usize {
        Self::HANDLE
            + slots * size_of::<[AtomicU32; 2]>()
            + payload_units.div_ceil(REGION_UNITS) as usize * size_of::<AtomicU32>()
    }

    pub(super) fn built(&self) -> bool {
        self.built.load(Ordering::Relaxed) == self.slots
    }

    pub(super) fn region(start_unit: u64) -> usize {
        (start_unit / REGION_UNITS) as usize
    }

    pub(super) fn link(&self, slot: usize, start_unit: u64) {
        if slot < self.built.load(Ordering::Relaxed)
            && let Some(lists) = self.lists.get()
        {
            lists.push(slot, start_unit);
        }
    }

    pub(super) fn holds(&self, slot: usize, region: usize) -> bool {
        (self.lists.get()).is_some_and(|lists| lists.holds(slot, region))
    }

    /// `unlink` leaves the lists unchanged for a slot that no list holds: its predecessor link is zero and the
    /// region head differs from `slot + 1`.
    pub(super) fn unlink(&self, slot: usize, start_unit: u64) {
        if slot >= self.built.load(Ordering::Relaxed) {
            return;
        }
        let region = Self::region(start_unit);
        let Some(lists) = self.lists.get().filter(|lists| lists.holds(slot, region)) else {
            return;
        };
        let (head, links) = (&lists.heads[region], &lists.links);
        let before = links[slot][0].load(Ordering::Relaxed);
        let behind = links[slot][1].load(Ordering::Relaxed);
        links[slot][0].store(0, Ordering::Relaxed);
        links[slot][1].store(0, Ordering::Relaxed);
        if before == 0 {
            head.store(behind, Ordering::Relaxed);
        } else {
            links[before as usize - 1][1].store(behind, Ordering::Relaxed);
        }
        if behind != 0 {
            links[behind as usize - 1][0].store(before, Ordering::Relaxed);
        }
    }

    /// Lists the holders of a direct extent among the next `run` slots and returns the count of slots read.
    pub(super) fn build(&self, records: &[Record], run: usize) -> usize {
        let lists = self.lists.get_or_init(|| Lists {
            heads: words(self.regions, || AtomicU32::new(0)),
            links: words(self.slots, || [AtomicU32::new(0), AtomicU32::new(0)]),
        });
        let from = self.built.load(Ordering::Relaxed);
        let run = run.min(records.len() - from);
        for (slot, record) in records.iter().enumerate().skip(from).take(run) {
            let state = record.ident.load(Ordering::Relaxed) & STATE;
            if state == SlotState::Free.bits() || state == SlotState::Quarantined.bits() {
                continue;
            }
            if let Some(Held::Direct(extent)) = Held::decode(record.locator()) {
                lists.push(slot, extent.start_unit());
            }
        }
        self.built.store(from + run, Ordering::Relaxed);
        run
    }

    pub(super) fn first(&self, region: usize) -> Option<usize> {
        let named = (self.lists.get()?.heads.get(region)?).load(Ordering::Relaxed);
        (named != 0).then(|| named as usize - 1)
    }

    pub(super) fn behind(&self, slot: usize) -> Option<usize> {
        let named = self.lists.get()?.links[slot][1].load(Ordering::Relaxed);
        (named != 0).then(|| named as usize - 1)
    }
}

#[cfg(test)]
impl PlaceLists {
    pub(super) fn listed(&self) -> Vec<(usize, Vec<usize>)> {
        let mut lists = Vec::new();
        for region in 0..self.regions {
            let (mut slots, mut before, mut at) = (Vec::new(), 0, self.first(region));
            while let Some(slot) = at {
                assert_eq!(
                    self.lists.get().unwrap().links[slot][0].load(Ordering::Relaxed),
                    before,
                    "slot {slot} of region {region} names another slot before it"
                );
                before = slot as u32 + 1;
                slots.push(slot);
                at = self.behind(slot);
            }
            if !slots.is_empty() {
                slots.sort_unstable();
                lists.push((region, slots));
            }
        }
        lists
    }

    pub(super) fn scanned(records: &[Record], below: usize) -> Vec<(usize, Vec<usize>)> {
        let mut lists = std::collections::BTreeMap::<usize, Vec<usize>>::new();
        for (slot, record) in records.iter().enumerate().take(below) {
            let state = record.ident.load(Ordering::Relaxed) & STATE;
            if state == SlotState::Free.bits() || state == SlotState::Quarantined.bits() {
                continue;
            }
            if let Some(Held::Direct(extent)) = Held::decode(record.locator()) {
                let region = Self::region(extent.start_unit());
                lists.entry(region).or_default().push(slot);
            }
        }
        lists.into_iter().collect()
    }

    pub(super) fn cursor(&self) -> usize {
        self.built.load(Ordering::Relaxed)
    }
}
