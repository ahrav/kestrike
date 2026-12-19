//! The sent invalidates of a request driver's table, in the order of their key and interval: the entries whose INVALIDATE the engine sent and whose operation has no terminal. A turn finds through it the invalidate an INVALIDATED names and whether a waiting invalidate has a sent one of its key and interval ahead of it, by a search of the index in place of a pass over the table.
//!
//! Invariants owned by this module:
//!
//! - EXACT: at every read of the index, and between two calls of the driver, the index holds each entry whose operation is a pending sent invalidate, once, and no other entry. The driver adds an entry behind the offer that sent its INVALIDATE and takes it out behind the step that wrote its terminal, ahead of the entry's release and of the turn's next read of the index, so every entry the index holds names an operation of the table.
//! - ORDERED: the entries stand in the order of what their operations ask, the key and then the interval, and entries that ask the same in the order of their numbers. An operation's key and interval never change, so an entry keeps its place while it stands.
//! - BOUNDED: the index is allocated at construction for every entry of the table. An entry stands in it at most once, so an insert moves entries inside that allocation and no call allocates.

use crate::records::Records;

use super::operation::Operation;

/// What an invalidate asks: its key and its interval's two ends.
pub(super) type Asked = ([u8; 32], u64, u64);

/// The entries of a table's pending sent invalidates.
pub(super) struct Sent {
    entries: Vec<u32>,
}

/// What the invalidate in `entry` asks. EXACT keeps every entry the index holds at a live invalidate, so an entry with none is a defect of the driver.
fn asked_at(operations: &Records<Operation>, entry: u32) -> Asked {
    let operation =
        (operations.generation_of(entry)).and_then(|generation| operations.get(entry, generation));
    (operation.and_then(Operation::asked)).expect("an indexed entry holds an invalidate")
}

impl Sent {
    /// Bytes an index over a table of `entries` entries allocates.
    pub(super) fn bytes(entries: usize) -> usize {
        entries.saturating_mul(size_of::<u32>())
    }

    /// An empty index with room for every entry of a table of `entries` entries.
    pub(super) fn new(entries: usize) -> Self {
        Self {
            entries: Vec::with_capacity(entries),
        }
    }

    /// Whether the index holds no entry: no sent invalidate is pending.
    pub(super) fn is_empty(&self) -> bool {
        self.entries.is_empty()
    }

    /// The entries whose sent invalidate asks `asked`, in the order of their numbers.
    pub(super) fn asking<'a>(
        &'a self,
        operations: &'a Records<Operation>,
        asked: Asked,
    ) -> impl Iterator<Item = u32> + 'a {
        let first = (self.entries).partition_point(|&held| asked_at(operations, held) < asked);
        (self.entries[first..].iter().copied())
            .take_while(move |&held| asked_at(operations, held) == asked)
    }

    /// Adds `entry`, whose operation became a pending sent invalidate; an entry the index holds already keeps its one place.
    pub(super) fn insert(&mut self, operations: &Records<Operation>, entry: u32) {
        let place = (asked_at(operations, entry), entry);
        let at = (self.entries).partition_point(|&held| (asked_at(operations, held), held) < place);
        if self.entries.get(at) != Some(&entry) {
            self.entries.insert(at, entry);
        }
    }

    /// Takes out `entry`, whose invalidate ended and whose operation still stands in the table; an entry the index does not hold changes nothing.
    pub(super) fn remove(&mut self, operations: &Records<Operation>, entry: u32) {
        let place = (asked_at(operations, entry), entry);
        let found =
            (self.entries).binary_search_by(|&held| (asked_at(operations, held), held).cmp(&place));
        if let Ok(at) = found {
            self.entries.remove(at);
        }
    }

    /// Empties the index and gives each entry it held, for the turn that ends every sent invalidate.
    pub(super) fn drain(&mut self) -> impl Iterator<Item = u32> + '_ {
        self.entries.drain(..)
    }

    /// The entries the index holds, in its order.
    #[cfg(test)]
    pub(super) fn entries(&self) -> &[u32] {
        &self.entries
    }
}
