//! Each [`REGION_UNITS`]-unit region has a doubly linked list of slots whose direct extents start there.
//!
//! Below the `built` cursor, the lists index slots that hold direct extents.
//!
//! The lists' allocation, which the volume's attach makes, also holds one word for each group of slots of the
//! `deadline_groups` module. The words stand apart from the lists: a rebuild leaves them, and [`PlaceLists::bytes`]
//! does not count them.

use std::alloc::{Layout, alloc_zeroed};
use std::ptr::NonNull;
use std::sync::OnceLock;
use std::sync::atomic::{AtomicU32, AtomicUsize, Ordering};

use super::held::Held;
use super::slot::Record;
use super::tables::SlotState;
use super::word::STATE;

pub(super) const REGION_UNITS: u64 = 256;

/// `heads` and `links` encode slot indices as `slot + 1`; zero denotes an empty head or link. `links[2 * slot]`
/// names the slot before `slot` and `links[2 * slot + 1]` the slot behind it.
#[derive(Debug)]
struct Lists {
    heads: Box<[AtomicU32]>,
    links: Box<[AtomicU32]>,
    /// The group words, zero at the allocation.
    groups: Box<[AtomicU32]>,
}

#[derive(Debug)]
pub(super) struct PlaceLists {
    lists: OnceLock<Lists>,
    slots: usize,
    regions: usize,
    built: AtomicUsize,
}

/// `zeroed` returns `None` if `count` exceeds the array layout limit or allocation fails.
fn zeroed(count: usize) -> Option<Box<[AtomicU32]>> {
    #[cfg(test)]
    if REFUSED.with(std::cell::Cell::get) {
        return None;
    }
    if count == 0 {
        return Some(Box::default());
    }
    let layout = Layout::array::<AtomicU32>(count).ok()?;
    // SAFETY: `count != 0`, so `layout` has a nonzero size.
    let base = NonNull::new(unsafe { alloc_zeroed(layout) })?.cast::<AtomicU32>();
    let words = NonNull::slice_from_raw_parts(base, count);
    // SAFETY: `alloc_zeroed` returned `count` words under `layout`, the layout with which `Box<[AtomicU32]>` frees
    // a slice of `count` words, and an all-zero `AtomicU32` is `AtomicU32::new(0)`.
    Some(unsafe { Box::from_raw(words.as_ptr()) })
}

#[cfg(test)]
thread_local! {
    /// While `REFUSED` is set, `zeroed` returns `None` on this thread.
    pub(super) static REFUSED: std::cell::Cell<bool> = const { std::cell::Cell::new(false) };
}

impl Lists {
    fn zeroed(regions: usize, slots: usize) -> Option<Self> {
        Some(Self {
            heads: zeroed(regions)?,
            links: zeroed(slots.checked_mul(2)?)?,
            groups: zeroed(slots.div_ceil(super::deadline_groups::GROUP))?,
        })
    }

    fn before(&self, slot: usize) -> &AtomicU32 {
        &self.links[2 * slot]
    }

    fn behind(&self, slot: usize) -> &AtomicU32 {
        &self.links[2 * slot + 1]
    }

    fn push(&self, slot: usize, start_unit: u64) {
        let head = &self.heads[PlaceLists::region(start_unit)];
        let (named, first) = (slot as u32 + 1, head.load(Ordering::Relaxed));
        self.before(slot).store(0, Ordering::Relaxed);
        self.behind(slot).store(first, Ordering::Relaxed);
        if first != 0 {
            self.before(first as usize - 1)
                .store(named, Ordering::Relaxed);
        }
        head.store(named, Ordering::Relaxed);
    }

    fn holds(&self, slot: usize, region: usize) -> bool {
        self.before(slot).load(Ordering::Relaxed) != 0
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
        let head = &lists.heads[region];
        let before = lists.before(slot).load(Ordering::Relaxed);
        let behind = lists.behind(slot).load(Ordering::Relaxed);
        lists.before(slot).store(0, Ordering::Relaxed);
        lists.behind(slot).store(0, Ordering::Relaxed);
        if before == 0 {
            head.store(behind, Ordering::Relaxed);
        } else {
            lists
                .behind(before as usize - 1)
                .store(behind, Ordering::Relaxed);
        }
        if behind != 0 {
            lists
                .before(behind as usize - 1)
                .store(before, Ordering::Relaxed);
        }
    }

    /// The first call for which [`Lists::zeroed`] returns `Some` caches the lists for subsequent calls.
    fn allocated(&self) -> Option<&Lists> {
        match self.lists.get() {
            Some(lists) => Some(lists),
            None => {
                let lists = Lists::zeroed(self.regions, self.slots)?;
                Some(self.lists.get_or_init(|| lists))
            }
        }
    }

    pub(super) fn allocate(&self) -> bool {
        self.allocated().is_some()
    }

    /// The group words, `None` until the lists are allocated.
    #[inline(always)]
    pub(super) fn groups(&self) -> Option<&[AtomicU32]> {
        self.lists.get().map(|lists| &*lists.groups)
    }

    /// Lists the holders of a direct extent among the next `run` slots and returns the count of slots read.
    /// Returns `None` and leaves the cursor unchanged if [`Lists::zeroed`] returns `None`.
    pub(super) fn build(&self, records: &[Record], run: usize) -> Option<usize> {
        Some(Self::list(self.allocated()?, &self.built, records, run))
    }

    /// With allocated lists, `build_allocated` scans all remaining slots, records direct-extent holders whose
    /// state is neither `Free` nor `Quarantined`, and returns `true`.
    pub(super) fn build_allocated(&self, records: &[Record]) -> bool {
        let Some(lists) = self.lists.get() else {
            return false;
        };
        Self::list(lists, &self.built, records, usize::MAX);
        true
    }

    fn list(lists: &Lists, built: &AtomicUsize, records: &[Record], run: usize) -> usize {
        let from = built.load(Ordering::Relaxed);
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
        built.store(from + run, Ordering::Relaxed);
        run
    }

    /// Empties every list and resets the `built` cursor to zero, so the next [`PlaceLists::build`] call starts at
    /// slot 0.
    pub(super) fn rebuild(&self) {
        if self.built.swap(0, Ordering::Relaxed) == 0 {
            return;
        }
        if let Some(lists) = self.lists.get() {
            for word in lists.heads.iter().chain(lists.links.iter()) {
                word.store(0, Ordering::Relaxed);
            }
        }
    }

    pub(super) fn first(&self, region: usize) -> Option<usize> {
        let named = (self.lists.get()?.heads.get(region)?).load(Ordering::Relaxed);
        (named != 0).then(|| named as usize - 1)
    }

    pub(super) fn behind(&self, slot: usize) -> Option<usize> {
        let named = (self.lists.get()?.behind(slot)).load(Ordering::Relaxed);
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
                    (self.lists.get().unwrap().before(slot)).load(Ordering::Relaxed),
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

    pub(super) fn tie(&self, slot: usize, behind: usize) {
        let lists = self.lists.get().expect("the lists are built");
        (lists.behind(slot)).store(behind as u32 + 1, Ordering::Relaxed);
    }
}
