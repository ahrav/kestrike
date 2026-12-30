//! Each slot's position word and the words service shares without the pool gate: the durable prefix it judges a retired slot's position against, the retirement-epoch word, the applied feed position and the volume's halt.
//!
//! The words also carry what an attach publishes for the volume and for the storage's suffix opening on the lane's thread: the attached shard and session and the layout the attach bound, which is the layout of the volume record its restart, takeover or fresh activation validated, the layout a warm source reads under. The attach claims the words for their one publication, stores those relaxed and then stores the block-write verdict with release, and each reader acquires the verdict before it reads them; a second claim is refused, so no later store changes a word a reader read behind that verdict. [`JournalWords::admits`] is the one rule for the layout a checkpoint unit or a suffix block takes its address from: the bound layout, equal in every field, over the storage's metadata units, after a warm attach and a cold attach alike. Words whose attach bound no layout admit none.
//!
//! A slot has a position only while it is retired or parked, and no table of its own holds it. A retired slot's position is [`NO_RECORD`] where it waits on no block, or the position of the suffix block a retired resident waits for, and stands in the slot's word of the portable-deadline table: the deadline of a retired slot has no reader left, since the capture copies a member's pair in the hold that retires it, ahead of the position's store, and the extent's return clears the word. A parked retirement's epoch stands in the slot's mark byte, zero or one more than the epoch, which the parking thread stores without the gate; [`JournalHold::position`] reads a marked slot as [`PARKED_EPOCH`] until the service hold that retires the slot or converts the park ends that registration, and a retirement that loses the capture mutex leaves the mark for a later pass. Every other slot reads [`NO_RECORD`]. Every marker lies above every position [`reusable`](super::reusable) admits while admission is open, so a slot that reads one stays held.

use std::sync::atomic::{AtomicBool, AtomicU8, AtomicU64, Ordering};

use super::super::coverage::release;
use super::super::device::BlockWrite;
use super::durable::{LSN_LIMIT, LSN_READ_LIMIT, LSN_SHIFT, NO_RECORD, RESERVED};
use crate::failover::records::{Layout, delta_blocks};
use crate::net::ownership::Shard;

/// The position word a parking thread stores for a retirement registered under epoch 0 or 1 before its park's exchange, which service reads from a slot word carrying `ANCHORED` and `ABANDONED` without `RETIRED`.
pub(crate) const PARKED_EPOCH: [u64; 2] = [u64::MAX - 4, u64::MAX - 5];

// Every marker lies above every position, so `reusable` holds each as it holds a position past the durable prefix.
const _: () = assert!(
    PARKED_EPOCH[1] == RESERVED
        && PARKED_EPOCH[1] >> LSN_SHIFT > LSN_READ_LIMIT
        && LSN_LIMIT <= LSN_READ_LIMIT
);

/// The epoch a parked position word carries.
pub(crate) fn epoch_of(position: u64) -> Option<u64> {
    PARKED_EPOCH
        .iter()
        .position(|&mark| mark == position)
        .map(|epoch| epoch as u64)
}

/// What an attach published, as a reader behind the verdict reads it: the block-write verdict, and the attached
/// shard and session, which read `None` while either is zero.
pub(crate) type Attachment = (BlockWrite, Option<(Shard, u64)>);

/// The words readable without the gate; they start all zero.
#[derive(Debug, Default)]
pub(crate) struct JournalWords {
    /// The durable prefix, an exclusive LSN frontier that [`reusable`](super::reusable) judges a retired slot's position against: on an open volume the tenure's suffix blocks from its start up to `prefix` are persisted, and it certifies no predecessor LSN below that start. The volume's tick is its one writer and stores it with release; a service call that walks loads it with acquire once, which orders the call's returns after every write before a release store the load reads. The word starts at zero, and `reusable` admits a [`NO_RECORD`] position with no right left at any prefix.
    pub(crate) prefix: AtomicU64,
    /// The retirement-epoch word; see [`epochs`](super::super::coverage).
    pub(crate) epochs: AtomicU64,
    /// The highest feed position a caller advanced coverage to, `C_applied`: raised by `fetch_max` with release.
    pub(crate) applied: AtomicU64,
    /// Set once the open volume's metadata halts; service then counts no retired slot as awaiting.
    pub(crate) halted: AtomicBool,
    /// `returned` records that room came back to the pool.
    pub(crate) returned: AtomicBool,
    /// Set by the claim of the words' one publication ([`JournalWords::claim`]) and never cleared.
    claimed: AtomicBool,
    /// `strayed` stays true after the first metadata-area write whose terminal result differs from `Written`.
    strayed: AtomicBool,
    /// The block-write verdict word: `ATOMIC` and `SEALED` encode the `BlockWrite` variants, and readers read every other value, zero included, as `None`.
    block_write: std::sync::atomic::AtomicU8,
    /// The shard of the attached authority; zero reads as absent.
    attached_shard: std::sync::atomic::AtomicU32,
    /// The session of the attached authority; zero reads as absent.
    attached_session: AtomicU64,
    /// The metadata units `M` of the layout the attach bound; zero reads as absent, and a layout that passes `Layout::check_floor` holds the root area and its slots, so its units are nonzero.
    layout_units: AtomicU64,
    /// That layout's slot count `K`, slot units `S` and entry cap `N_max`.
    layout_shape: [std::sync::atomic::AtomicU32; 3],
    /// The suffix log's [`room_stamp`](super::suffix::SuffixLog::room_stamp), stored by `Pool::suffix_wake`.
    pub(crate) room: std::sync::atomic::AtomicU16,
}

/// The words of the return rule, read without the gate. They stand in the pool outside every mapping, so the
/// control mapping keeps its size, and they start all zero.
#[derive(Debug, Default)]
pub(crate) struct ReturnWords {
    /// One past the LSN of the highest recorded removal whose slot service returned, raised with `fetch_max`.
    pub(crate) freed: AtomicU64,
    /// The certified end of the tenure's suffix that the store acknowledged, raised with `fetch_max` and release
    /// from each adopted record. Service loads it with acquire and returns no slot whose removal's block lies at
    /// or above it while admission is open.
    pub(crate) certain: AtomicU64,
    /// Whether the storage asks the store for a certified end. Service sets and clears it under the pool gate, and a
    /// claim refused for room sets it there while a slot is retired.
    pub(crate) asks: AtomicBool,
    /// `presses` is true when the request reported by `asks` serves a claim.
    pub(crate) presses: AtomicBool,
    /// Whether a retired slot awaits its return: a retirement sets it under the pool gate, and service clears it
    /// there once no slot is retired.
    pub(crate) awaited: AtomicBool,
    /// `fills` records whether an owner fill waits for room.
    pub(crate) fills: AtomicBool,
    /// The calls of slot service in a row whose walk of the retired set covered no position. Service reads and writes
    /// it under the pool gate.
    pub(crate) unwalked: AtomicU8,
}

const ATOMIC: u8 = 1;
const SEALED: u8 = 2;

/// The one publication of a storage's attach words. [`JournalWords::claim`] issues at most one in the words' life and [`publish`](Self::publish) consumes it, so every word a reader reads behind a verdict was stored by one attach, ahead of that verdict.
#[derive(Debug)]
pub(crate) struct Publication<'w>(&'w JournalWords);

impl Publication<'_> {
    /// Publishes what an attach binds, in the order every reader relies on: the attached shard and session, then `layout` where the attach carries one, then the block-write verdict, whose release store orders the stores before it ahead of a reader's acquire load of that verdict. A reader that reads a verdict therefore reads the whole pair and the whole bound layout, and words published with no layout admit none.
    pub(crate) fn publish(self, attached: (Shard, u64), layout: Option<Layout>, write: BlockWrite) {
        let words = self.0;
        words.store_attached(attached);
        if let Some(layout) = layout {
            words.store_layout(layout);
        }
        words.store_block_write(write);
    }
}

impl JournalWords {
    /// Claims the words for their one publication. `None` where a publication already claimed them, with every word as it stood: a later attach changes neither the pair, the layout nor the verdict a reader holds. The relaxed swap elects the one claim through the bit's modification order, and a reader reads no verdict until [`Publication::publish`] stores one.
    pub(crate) fn claim(&self) -> Option<Publication<'_>> {
        (!self.claimed.swap(true, Ordering::Relaxed)).then_some(Publication(self))
    }

    fn store_block_write(&self, write: BlockWrite) {
        let word = match write {
            BlockWrite::Atomic => ATOMIC,
            BlockWrite::Sealed => SEALED,
        };
        self.block_write.store(word, Ordering::Release);
    }

    /// Stores a verdict with no claim, for a case whose storage has no attached volume. A case that stores one behind a verdict a reader may hold runs on one thread.
    #[cfg(test)]
    pub(crate) fn set_block_write(&self, write: BlockWrite) {
        self.store_block_write(write);
    }

    pub(crate) fn stray(&self) {
        self.strayed.store(true, Ordering::Relaxed);
    }

    pub(crate) fn strayed(&self) -> bool {
        self.strayed.load(Ordering::Relaxed)
    }

    pub(crate) fn block_write(&self) -> Option<BlockWrite> {
        match self.block_write.load(Ordering::Acquire) {
            ATOMIC => Some(BlockWrite::Atomic),
            SEALED => Some(BlockWrite::Sealed),
            _ => None,
        }
    }

    /// The probe leaves synchronization with verdict publication to the reader under test.
    #[cfg(test)]
    pub(crate) fn verdict_stored_relaxed(&self) -> bool {
        matches!(self.block_write.load(Ordering::Relaxed), ATOMIC | SEALED)
    }

    fn store_attached(&self, (shard, session): (Shard, u64)) {
        self.attached_shard.store(shard.get(), Ordering::Relaxed);
        self.attached_session.store(session, Ordering::Relaxed);
    }

    /// Stores a pair with no claim, under the rule of [`set_block_write`](Self::set_block_write).
    #[cfg(test)]
    pub(crate) fn set_attached(&self, pair: (Shard, u64)) {
        self.store_attached(pair);
    }

    /// `attached` returns `None` if either `attached_shard` or `attached_session` is zero.
    fn attached(&self) -> Option<(Shard, u64)> {
        let shard = Shard::new(self.attached_shard.load(Ordering::Relaxed))?;
        let session = self.attached_session.load(Ordering::Relaxed);
        (session != 0).then_some((shard, session))
    }

    /// A write verdict remains available when the shard or session is unset.
    /// [`Publication::publish`] stores the pair and the bound layout ahead of the verdict.
    /// `attachment` returns `None` until a verdict is stored.
    pub(crate) fn attachment(&self) -> Option<Attachment> {
        let write = self.block_write()?;
        Some((write, self.attached()))
    }

    /// Records `layout` as the layout the attach bound: the one layout the attached volume writes its checkpoint units and suffix blocks under, and the layout a warm source reads the named slot and the suffix blocks under. [`Publication::publish`] calls it ahead of the verdict's store.
    fn store_layout(&self, layout: Layout) {
        let shape = [layout.slots, layout.slot_units, layout.entries];
        for (word, field) in self.layout_shape.iter().zip(shape) {
            word.store(field, Ordering::Relaxed);
        }
        self.layout_units.store(layout.units, Ordering::Relaxed);
    }

    /// Stores a layout with no claim, under the rule of [`set_block_write`](Self::set_block_write).
    #[cfg(test)]
    pub(crate) fn set_layout(&self, layout: Layout) {
        self.store_layout(layout);
    }

    /// The layout the attach bound, as a reader behind the verdict reads it: `None` until the publication stores its verdict, whose acquire load orders the layout's loads after the attach's stores, and where the attach recorded no layout.
    fn bound(&self) -> Option<Layout> {
        self.block_write()?;
        let [slots, slot_units, entries] =
            (self.layout_shape.each_ref()).map(|word| word.load(Ordering::Relaxed));
        let units = self.layout_units.load(Ordering::Relaxed);
        (units != 0).then_some(Layout {
            units,
            slots,
            slot_units,
            entries,
        })
    }

    /// Whether `layout` is the layout the attached volume writes its checkpoint units and suffix blocks under: the layout the attach's publication recorded, equal in every field, where it spans `units` metadata units, the storage's own. `false` where the attach recorded no layout, and until the publication stores its verdict.
    pub(crate) fn admits(&self, layout: &Layout, units: u64) -> bool {
        (self.bound()).is_some_and(|bound| bound.units == units && bound == *layout)
    }

    /// Returns `true` when an attach has published a block-write verdict and layout admission fails for a mutation suffix on a storage of `units` metadata units. Admission requires a bound layout that spans `units`, passes [`Layout::check_floor`] and holds at least one delta block. A pending verdict returns `false`.
    pub(crate) fn admits_none(&self, units: u64) -> bool {
        let opens = |bound: Layout| {
            bound.units == units && bound.check_floor().is_ok() && delta_blocks(&bound) > 0
        };
        self.block_write().is_some() && !self.bound().is_some_and(opens)
    }

    /// The bound layout reserves its trailing `delta_blocks` units for delta blocks.
    pub(crate) fn delta_region(&self, units: u64) -> Option<std::ops::Range<u64>> {
        let bound = self.bound().filter(|bound| bound.units == units)?;
        let blocks = delta_blocks(&bound);
        (blocks > 0).then(|| units - blocks..units)
    }
}

/// A pool-gate holder's view of every slot's position and the shared words.
pub(crate) struct JournalHold<'a> {
    /// One bit per slot, set exactly while the slot's state is `Retired`: the bit says that the slot's word of `held` is a position.
    pub(crate) retired: &'a [u64],
    /// One word per slot, the table of portable deadlines: a retired slot's word holds the position of its retirement, from the hold that retires it to the return of its extents.
    pub(crate) held: &'a mut [u64],
    /// One byte per slot: zero, or one more than the epoch of a parked retirement, which the parking thread stores without the gate.
    pub(crate) marks: &'a [AtomicU8],
    pub(crate) words: &'a JournalWords,
}

impl JournalHold<'_> {
    fn is_retired(&self, slot: usize) -> bool {
        self.retired[slot / 64] & (1 << (slot % 64)) != 0
    }

    /// Records the retirement of `slot` in the hold that retires it, behind the retired bit's set and behind every read of the slot's portable pair: its position becomes `held`, the position of a suffix block the slot waits for, or [`NO_RECORD`], and a retirement `counted` under an epoch ends that registration in this hold. It ends a registration only through `counted` and clears the slot's mark unread, so a caller retiring a slot whose mark holds a parked epoch passes that epoch.
    #[inline]
    pub(crate) fn retire(&mut self, slot: usize, held: Option<u64>, counted: Option<u64>) {
        debug_assert!(
            self.is_retired(slot),
            "a position stored in the word of a slot whose portable deadline still has a reader"
        );
        if let Some(epoch) = counted {
            release(&self.words.epochs, epoch);
        }
        self.held[slot] = held.unwrap_or(NO_RECORD);
        self.marks[slot].store(0, Ordering::Relaxed);
    }

    /// Ends the coverage registration a parked retirement's mark carries, once, leaving no mark.
    pub(crate) fn end_parked(&mut self, slot: usize) {
        let marked = self.marks[slot].load(Ordering::Relaxed);
        if let Some(epoch) = marked.checked_sub(1) {
            release(&self.words.epochs, u64::from(epoch));
            self.marks[slot].store(0, Ordering::Relaxed);
        }
    }

    /// The position of `slot`: a parked retirement's [`PARKED_EPOCH`] marker, a retired slot's word, and [`NO_RECORD`] for every other slot.
    pub(crate) fn position(&self, slot: usize) -> u64 {
        match self.marks[slot].load(Ordering::Relaxed).checked_sub(1) {
            Some(epoch) => PARKED_EPOCH[usize::from(epoch)],
            None if self.is_retired(slot) => self.held[slot],
            None => NO_RECORD,
        }
    }

    /// `release` clears a retired `slot`'s position to [`NO_RECORD`] as its extents return, and leaves the word of a slot that returns from another state to the return's own clearing of the pair. Service ends a parked coverage registration through `end_parked` or `retire` before calling `release`.
    pub(crate) fn release(&mut self, slot: usize) {
        if self.is_retired(slot) {
            self.held[slot] = NO_RECORD;
        }
        self.marks[slot].store(0, Ordering::Relaxed);
    }
}
