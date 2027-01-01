//! `Gets` maps each endpoint's request slots to the table entries of its engine's gets.
//!
//! [`file`](Gets::file) replaces the request and table entry at `endpoint * slots + slot`. [`entry`](Gets::entry) returns the entry and [`clear`](Gets::clear) empties the place only when the stored `RequestId` matches. All three operations reuse the storage allocated by `new`.

use crate::net::requests::RequestId;

/// An occupied place pairs a get's `RequestId` with its table entry.
type Place = Option<(RequestId, u32)>;

/// `Gets` holds `slots` places for each endpoint.
pub(super) struct Gets {
    slots: usize,
    /// `places[endpoint * slots + slot]` holds the most recently filed request and entry until `file` replaces them or `clear` matches the stored `RequestId`.
    places: Box<[Place]>,
}

impl Gets {
    /// `bytes` reports the place array's size in bytes, capped at `usize::MAX`.
    pub(super) fn bytes(endpoints: usize, slots: u32) -> usize {
        endpoints
            .saturating_mul(slots as usize)
            .saturating_mul(size_of::<Place>())
    }

    pub(super) fn new(endpoints: usize, slots: u32) -> Self {
        Self {
            slots: slots as usize,
            places: vec![None; endpoints * slots as usize].into(),
        }
    }

    /// `file` replaces any request and entry already stored in the same endpoint slot.
    ///
    /// # Panics
    ///
    /// `file` panics when `request.slot()` is at or above `slots`, or when the place lies outside the table.
    pub(super) fn file(&mut self, endpoint: usize, request: RequestId, entry: u32) {
        let place = self.place(endpoint, request).expect("a place");
        self.places[place] = Some((request, entry));
    }

    /// `clear` empties the place of `request` at `endpoint`; a place that holds another `RequestId` keeps it.
    pub(super) fn clear(&mut self, endpoint: usize, request: RequestId) {
        if self.entry(endpoint, request).is_some()
            && let Some(place) = self.place(endpoint, request)
        {
            self.places[place] = None;
        }
    }

    /// `entry` returns the table entry filed for `request` at `endpoint`, and `None` when the place holds another `RequestId` or none.
    #[inline]
    pub(super) fn entry(&self, endpoint: usize, request: RequestId) -> Option<u32> {
        let (held, entry) = (*self.places.get(self.place(endpoint, request)?)?)?;
        (held == request).then_some(entry)
    }

    #[inline]
    pub(super) fn entry_at(&self, endpoint: usize, slot: u16) -> Option<u32> {
        let slot = usize::from(slot);
        let place = (slot < self.slots).then(|| endpoint * self.slots + slot)?;
        Some((*self.places.get(place)?)?.1)
    }

    #[cfg(test)]
    pub(super) fn len(&self) -> usize {
        self.places.iter().flatten().count()
    }

    #[inline]
    fn place(&self, endpoint: usize, request: RequestId) -> Option<usize> {
        let slot = usize::from(request.slot());
        (slot < self.slots).then(|| endpoint * self.slots + slot)
    }
}
