//! A fixed array of records addressed by `(slot, generation)` handles, shared by the device volume's operations and the network endpoints' requests.
//!
//! A slot's generation advances by one each time its record is removed, until it reaches the array's generation limit, so a handle to a removed record never names its successor.
//! A slot whose generation would pass the array's generation limit retires permanently; the array keeps its construction length.
//! Construction allocates the entries and the free list once; insert, lookup and removal allocate nothing.
//! The array has two constructors, one that aborts where the allocator refuses and one that returns the refusal; both read one definition of what a fresh array holds. The second comes in two steps, for a caller that reserves ahead of the place where it fills: [`Records::room`], which returns the refusal, and [`Records::filling`], which allocates nothing.
//! Every slot at or above the array's high-water mark has always been free, so a scan over every record stops there.

use std::collections::TryReserveError;
use std::iter::Rev;
use std::ops::Range;

pub(crate) struct Records<T> {
    entries: Box<[Entry<T>]>,
    /// Free slots, most recently freed last.
    free: Vec<u32>,
    /// A slot scan can stop after visiting `live` occupied slots.
    live: u32,
    /// One past the highest slot that has held a record.
    high_water: u32,
    /// The last generation a slot reaches before it retires.
    limit: u64,
}

#[cfg_attr(test, derive(Clone, Debug))]
struct Entry<T> {
    generation: u64,
    value: Option<T>,
}

/// The room of an array of records, reserved ahead of the array and holding none: its entries' and its free list's, each for exactly the array's slots. [`Records::room`] gives it and [`Records::filling`] makes the array in it.
pub(crate) struct Room<T> {
    entries: Vec<Entry<T>>,
    free: Vec<u32>,
    /// The slots of the array.
    count: u32,
}

impl<T> Room<T> {
    /// The entries and the free slots the room holds room for.
    #[cfg(test)]
    pub(crate) fn capacities(&self) -> [usize; 2] {
        [self.entries.capacity(), self.free.capacity()]
    }

    /// The entries and the free slots the room holds: none, since the fill writes them.
    #[cfg(test)]
    pub(crate) fn lens(&self) -> [usize; 2] {
        [self.entries.len(), self.free.len()]
    }
}

impl<T> Records<T> {
    /// Bytes an array of `count` records allocates.
    pub(crate) fn metadata_bytes(count: u32) -> usize {
        count as usize * Self::entry_bytes()
    }

    /// Bytes each slot allocates: its entry and its free-list place.
    pub(crate) fn entry_bytes() -> usize {
        size_of::<Entry<T>>() + size_of::<u32>()
    }

    /// An array of `count` free slots whose generations run to `u64::MAX`.
    pub(crate) fn new(count: u32) -> Self {
        Self::with_generation_limit(count, u64::MAX)
    }

    /// An array of `count` free slots, each retiring once its generation would pass `limit`.
    pub(crate) fn with_generation_limit(count: u32, limit: u64) -> Self {
        Self {
            entries: (0..count).map(|_| Self::fresh()).collect(),
            free: Self::free_order(count).collect(),
            live: 0,
            high_water: 0,
            limit,
        }
    }

    /// The array [`with_generation_limit`](Self::with_generation_limit) builds, or the allocator's refusal with nothing kept: [`room`](Self::room) for `count` slots, filled at once.
    ///
    /// # Errors
    ///
    /// The refusal of the entries' reservation or of the free list's.
    pub(crate) fn try_with_generation_limit(
        count: u32,
        limit: u64,
    ) -> Result<Self, TryReserveError> {
        Ok(Self::filling(Self::room(count)?, limit))
    }

    /// Room for an array of `count` slots. Each of the two reservations asks room for exactly `count`, the entries' and the free list's.
    ///
    /// # Errors
    ///
    /// The refusal of the entries' reservation or of the free list's, with nothing kept.
    pub(crate) fn room(count: u32) -> Result<Room<T>, TryReserveError> {
        let (mut entries, mut free) = (Vec::new(), Vec::new());
        entries.try_reserve_exact(count as usize)?;
        free.try_reserve_exact(count as usize)?;
        Ok(Room {
            entries,
            free,
            count,
        })
    }

    /// The array [`with_generation_limit`](Self::with_generation_limit) builds for the slots of `room`, filled into that room: the free list holds every slot without growing and the entries become the array's boxed slice as they stand, so the fill allocates nothing.
    pub(crate) fn filling(room: Room<T>, limit: u64) -> Self {
        let Room {
            mut entries,
            mut free,
            count,
        } = room;
        entries.extend((0..count).map(|_| Self::fresh()));
        free.extend(Self::free_order(count));
        Self {
            entries: entries.into_boxed_slice(),
            free,
            live: 0,
            high_water: 0,
            limit,
        }
    }

    /// The entry of a slot of a fresh array, which both constructors fill with: free, at generation 0.
    fn fresh() -> Entry<T> {
        Entry {
            generation: 0,
            value: None,
        }
    }

    /// The free list of a fresh array of `count` slots, which both constructors fill with: every slot, the highest first, so the list's last is slot 0 and the first insertion takes it.
    fn free_order(count: u32) -> Rev<Range<u32>> {
        (0..count).rev()
    }

    /// Starts free slot `slot` at `generation`, at most the array's limit, so a test reaches the limit at its actual width.
    #[cfg(test)]
    pub(crate) fn start_slot_at(&mut self, slot: u32, generation: u64) {
        assert!(self.free.contains(&slot), "slot {slot} is not free");
        let entry = &mut self.entries[slot as usize];
        assert!(
            (entry.generation..=self.limit).contains(&generation),
            "generation {generation} rewinds the slot or passes the limit"
        );
        entry.generation = generation;
    }

    /// Whether [`insert`](Self::insert) would find a free slot.
    pub(crate) fn has_free(&self) -> bool {
        !self.free.is_empty()
    }

    /// Stores `value` in a free slot and returns its handle, or hands `value` back when every slot is live or retired.
    #[inline]
    pub(crate) fn insert(&mut self, value: T) -> Result<(u32, u64), T> {
        let Some(&slot) = self.free.last() else {
            return Err(value);
        };
        Ok(self.fill(slot, || value))
    }

    /// Builds a record in a free slot and returns its handle. When every slot is live or retired, it returns `None` and leaves `build` uncalled.
    #[inline]
    pub(crate) fn insert_with(&mut self, build: impl FnOnce() -> T) -> Option<(u32, u64)> {
        let &slot = self.free.last()?;
        Some(self.fill(slot, build))
    }

    #[inline]
    fn fill(&mut self, slot: u32, build: impl FnOnce() -> T) -> (u32, u64) {
        let entry = &mut self.entries[slot as usize];
        debug_assert!(entry.value.is_none(), "a free slot holds no record");
        entry.value = Some(build());
        self.free.pop();
        self.live += 1;
        self.high_water = self.high_water.max(slot + 1);
        (slot, entry.generation)
    }

    #[inline]
    pub(crate) fn get(&self, slot: u32, generation: u64) -> Option<&T> {
        let entry = self.entries.get(slot as usize)?;
        entry
            .value
            .as_ref()
            .filter(|_| entry.generation == generation)
    }

    #[inline]
    pub(crate) fn get_mut(&mut self, slot: u32, generation: u64) -> Option<&mut T> {
        let (current, value) = self.slot_mut(slot)?;
        (current == generation).then_some(value)
    }

    #[inline]
    pub(crate) fn slot(&self, slot: u32) -> Option<&T> {
        self.entries.get(slot as usize)?.value.as_ref()
    }

    /// The generation of the live record in `slot`, if one is there.
    #[inline]
    pub(crate) fn generation_of(&self, slot: u32) -> Option<u64> {
        let entry = self.entries.get(slot as usize)?;
        entry.value.as_ref().map(|_| entry.generation)
    }

    /// The live record in `slot` with its generation, whatever handle named it.
    #[inline]
    pub(crate) fn slot_mut(&mut self, slot: u32) -> Option<(u64, &mut T)> {
        let entry = self.entries.get_mut(slot as usize)?;
        let generation = entry.generation;
        entry.value.as_mut().map(|value| (generation, value))
    }

    /// `remove` drops the record in `slot` in place, if present, and invalidates its handles.
    /// The slot returns to the free list if its generation can advance; otherwise, the slot retires.
    #[inline]
    pub(crate) fn remove(&mut self, slot: u32) {
        let entry = &mut self.entries[slot as usize];
        if entry.value.is_some() {
            entry.value = None;
            self.vacate(slot);
        }
    }

    /// Removes the record a `(slot, generation)` handle names, as [`remove`](Self::remove) does, and returns it; a stale handle removes nothing.
    #[inline]
    pub(crate) fn take(&mut self, slot: u32, generation: u64) -> Option<T> {
        let entry = self.entries.get_mut(slot as usize)?;
        if entry.generation != generation {
            return None;
        }
        let value = entry.value.take()?;
        self.vacate(slot);
        Some(value)
    }

    /// Reads the record a `(slot, generation)` handle names through `read`, then drops it in place as [`remove`](Self::remove) does; a stale handle reads and drops nothing.
    #[inline]
    pub(crate) fn drop_with<R>(
        &mut self,
        slot: u32,
        generation: u64,
        read: impl FnOnce(&T) -> R,
    ) -> Option<R> {
        let entry = self.entries.get_mut(slot as usize)?;
        if entry.generation != generation {
            return None;
        }
        let read = read(entry.value.as_ref()?);
        entry.value = None;
        self.vacate(slot);
        Some(read)
    }

    /// Advances an emptied slot's generation and frees it, or retires it at the limit.
    #[inline]
    fn vacate(&mut self, slot: u32) {
        self.live -= 1;
        let entry = &mut self.entries[slot as usize];
        if entry.generation < self.limit {
            entry.generation += 1;
            self.free.push(slot);
        }
    }

    pub(crate) fn len(&self) -> u32 {
        self.entries.len() as u32
    }

    /// Occupied slots.
    #[inline]
    pub(crate) fn live(&self) -> u32 {
        self.live
    }

    /// Slots whose generation is exhausted; they never hold a record again.
    pub(crate) fn retired(&self) -> u32 {
        self.len() - self.live - self.free.len() as u32
    }

    /// One past the highest slot that has held a record; every slot from here on has always been free.
    #[inline]
    pub(crate) fn high_water(&self) -> u32 {
        self.high_water
    }
}

/// A copy with the free list's order and capacity, so the copy's insert and
/// removal allocate nothing either; a copy whose allocator returned more
/// capacity panics.
#[cfg(test)]
impl<T: Clone> Clone for Records<T> {
    fn clone(&self) -> Self {
        let Self {
            entries,
            free,
            live,
            high_water,
            limit,
        } = self;
        let mut copy = Vec::with_capacity(free.capacity());
        copy.extend_from_slice(free);
        assert_eq!(copy.capacity(), free.capacity(), "the copy's free list");
        Self {
            entries: entries.clone(),
            free: copy,
            live: *live,
            high_water: *high_water,
            limit: *limit,
        }
    }
}

/// Every field, the free list's capacity included.
#[cfg(test)]
impl<T: std::fmt::Debug> std::fmt::Debug for Records<T> {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        let Self {
            entries,
            free,
            live,
            high_water,
            limit,
        } = self;
        f.debug_struct("Records")
            .field("entries", entries)
            .field("free", free)
            .field("free_capacity", &free.capacity())
            .field("live", live)
            .field("high_water", high_water)
            .field("limit", limit)
            .finish()
    }
}
