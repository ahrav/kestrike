//! How far a leased object stands ahead of an address-ordered volume's cursor.
//!
//! A volume that joins its writes places at one cursor in address order and evicts in the queue's order, where a
//! read mark spares no member. [`ExtentLease::units_ahead`] counts the units the cursor passes before it reaches
//! the leased object. Members published in the order of their placement stand in the queue in the order of their
//! counts, so the member with the least count is the queue's tail, the hand's next victim.
//!
//! A reader that holds the object's bytes behind a hit can fill the key again while the count is small. The
//! replacement places the new copy at the cursor, where it joins the stretch being written and enters the queue
//! at its head, and it retires the copy that stood ahead of the hand. The object then outlives the lap for one
//! more placement of its units and no read of the device. This is the read barrier of an incremental copying
//! collector (Baker, *List Processing in Real Time on a Serial Computer*, CACM 1978): a reader that touches an
//! object in the space about to be reclaimed moves it to the space being filled.
//!
//! The retired copy's extent returns ahead of the cursor, behind members the hand has still to take, so it counts
//! among the free units before it adjoins the free run at the cursor.

use super::ExtentLease;
use super::held::Held;
use super::os::Platform;

impl<P: Platform> ExtentLease<'_, P> {
    /// On a volume that places in address order, the units from the allocator's cursor up to the first unit of
    /// the leased object's extent, in ring order over the payload: the free run at the cursor and the extents
    /// that stand between it and the object.
    ///
    /// `None` on a volume that places by best fit, for an object held as a sequence of extents, once the storage
    /// is drained, and when the one try of the pool gate fails, which the pool counts as a failed try.
    ///
    /// The lease's right keeps the slot's incarnation and its locator in place, so the units are the leased
    /// object's. The count is a sample: a placement or a return moves the cursor once the gate is released.
    pub fn units_ahead(&self) -> Option<u64> {
        let pool = self.storage().live_pool()?;
        let mut access = pool.try_lock().ok()?;
        let mut tables = access.tables();
        let ahead = match tables.cursor() {
            Some(cursor) => match tables.held(self.id().slot_index()) {
                Held::Direct(extent) => {
                    let (payload, _) = tables.payload_and_charge();
                    let start = extent.start_unit();
                    // The cursor is at most the payload's units, and an extent starts below them.
                    Some(if start >= cursor {
                        start - cursor
                    } else {
                        payload - cursor + start
                    })
                }
                Held::Sequence { .. } => None,
            },
            None => None,
        };
        access.release();
        ahead
    }
}
