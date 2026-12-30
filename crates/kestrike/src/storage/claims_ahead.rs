//! Claims of one page that an owner takes ahead of the uploads that will use them.
//!
//! An owner whose claim found no free slot in its key's window takes [`AHEAD`] claims in that one hold of the pool gate
//! ([`Storage::reserve_layout`](super::Storage)): the first is its upload's, and the rest wait here for its next uploads of one page, across turns.
//!
//! - Each waiting claim is an [`ExtentReservation`]: its slot is filling, its page is charged, and dropping it gives both back.
//! - The tables hold it as a record that fills its page, since no length is known yet. The bind of its upload stores the
//!   record's own end and tail and moves the payload that the record does not hold to the ledger's waste, under the hold it takes anyway.
//! - A claim taken before a withdrawal belongs to an earlier lineage: [`take`](ClaimsAhead::take) gives every waiting claim back in place of handing one over.
//!   The caller reads the cutoff and the readiness again under the shard gate.

use super::allocation::ExtentReservation;
use super::layout::AllocationLayout;
use super::os::Platform;
use super::owner::{Pool, Storage};

/// The claims that one hold takes: one for the upload that asks and [`WAITING`] ahead.
pub(crate) const AHEAD: usize = 8;

/// The most claims that wait at once, each with one slot and one page.
pub(crate) const WAITING: usize = AHEAD - 1;

pub(crate) struct ClaimsAhead<'s, P: Platform> {
    waiting: [Option<ExtentReservation<'s, P>>; WAITING],
    /// The waiting claims are `waiting[..len]`, the one to hand over next at the end.
    len: usize,
}

impl<'s, P: Platform> ClaimsAhead<'s, P> {
    pub(crate) const fn new() -> Self {
        Self {
            waiting: [const { None }; WAITING],
            len: 0,
        }
    }

    pub(crate) fn is_empty(&self) -> bool {
        self.len == 0
    }

    /// Whether the storage would still admit an upload to the waiting claims: its readiness refuses no fill, its lineage is the one that took them, and its writes go on.
    #[inline]
    pub(super) fn serves(&self, storage: &Storage<P>) -> bool {
        let taken = (self.len.checked_sub(1))
            .and_then(|last| self.waiting[last].as_ref())
            .map(|claim| claim.lineage);
        taken == Some(storage.readiness.lineage())
            && storage.readiness.fill_refusal().is_none()
            && !storage.live_pool().is_none_or(Pool::fills_stopped)
    }

    /// The claim for an upload of `layout`, where one waits for a record of that size.
    #[inline(always)]
    pub(super) fn take(
        &mut self,
        storage: &'s Storage<P>,
        layout: AllocationLayout,
    ) -> Option<ExtentReservation<'s, P>> {
        if self.len == 0 || layout.units() != 1 || layout.is_member() {
            return None;
        }
        if !self.serves(storage) {
            self.give_back();
            return None;
        }
        self.len -= 1;
        self.waiting[self.len]
            .take()
            .map(|claim| claim.for_record(layout))
    }

    /// Stores the claims of `more`, the first of them to be handed over first.
    #[inline(always)]
    pub(super) fn store(
        &mut self,
        more: impl DoubleEndedIterator<Item = ExtentReservation<'s, P>>,
    ) {
        debug_assert!(self.is_empty(), "claims are taken ahead when none waits");
        for (place, claim) in self.waiting.iter_mut().zip(more.rev()) {
            *place = Some(claim);
            self.len += 1;
        }
    }

    /// Gives every waiting claim back, and returns whether one waited.
    #[cold]
    #[inline(never)]
    pub(crate) fn give_back(&mut self) -> bool {
        let waited = self.len != 0;
        self.len = 0;
        for claim in self.waiting.iter_mut().filter_map(Option::take) {
            // A gate that another thread holds leaves the claim to the service of parked slots.
            let _ = claim.dispose();
        }
        waited
    }
}
