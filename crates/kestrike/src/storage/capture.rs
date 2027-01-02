//! Membership bookkeeping for checkpoint capture: the per-slot step words, the `eligible` count, the `insert_step` clock, and the `Storage` entry points a checkpoint writer drives.
//!
//! # Membership words
//!
//! Each slot's nonzero step records `insert_step` at insertion, where a warm load gives its members the steps it reserves by the ranks of their readings; `0` marks an ineligible slot. A capture includes members with `step <= t0`. `eligible` counts nonzero steps. Publication returns `Closed` when `insert_step == u64::MAX`, before calling `capture_insert`.
//!
//! # Locks
//!
//! The `capture` mutex serializes every membership change against capture progress and the tenure's suffix: insertion and removal paths hold it while they append the change's record (`capture_record`, while the suffix is open) and call `capture_insert`, `capture_remove` or `capture_unpublish`, and `begin_capture` reads `t0` and `eligible` under it. Every acquisition of the `capture` mutex is a nonblocking try, so the retire path (pool gate held, then the mutex) and `capture_visit` (the mutex, then the pool gate) coexist without deadlock. `capture_lock` returns `GateError::Contended` on a busy mutex; the `Storage` surface returns `CaptureError::Unavailable`. Deferred retirement leaves the object pending when capture serialization is busy. A try that finds the mutex held changes nothing but a count: a taker on the owner thread raises the pool's one count (`PoolReport::capture_lost`) through `capture_any_lock`, which the membership lock and the capture pass's visit take, through `capture_lock_counted`, which the capture pass's other calls, the warm install and the Headroom stage's read of the suffix queue take, or through `with_suffix_counted`, and a job of the store lane, which enters through `capture_lock`, carries its counts in its completion. The read of the suffix backlog for the host report's entry enters through `capture_lock` as well and raises nothing, since producing an entry changes no counter of the owner's report. A try that lands raises no count.
//!
//! Publication and removal try the pool gate under their shard gate when the in-flight pass needs the departing member's entry, so the entry is copied while the member still owns its units. A required suffix also needs that try for every FILL publication, to copy the record's entry, and for an invalidation, to copy its identity; a failed try refuses the change. An eviction and an expiry copied theirs under the hold that chose the victim.
//!
//! A `CaptureEntry` owns copies of its extent words, so later reuse of the slot leaves previously copied entries unchanged.
//!
//! # Attach words and the capture epoch
//!
//! An attach advances the capture epoch before publishing its layout words. `Storage::cut_intact` and capture start read the words before checking the epoch. If either reads an attach's layout, its epoch check sees that attach's epoch or a later one. An epoch change during capture start takes precedence over a layout error: the start returns `Unavailable` even when the layout would yield `NoFreeCheckpointSlot`.

use super::allocation::AllocationId;
use super::gate::{Backoff, GateError};
use super::held::Held;
use super::ledger::EngineBudget;
use super::os::Platform;
use super::owner::{Pool, Storage};
use super::recovery::checkpoint::{Cut, Lead, Singles};
use super::recovery::delta::{Cause, Change, Frame, Identity};
use super::recovery::suffix::{SuffixRefusal, SuffixShort};
use super::recovery::{
    Attachment, Capture, CaptureEntry, CaptureError, Captured, SideList, SideMark, Unvisited,
};
use super::reserve::ReserveError;
use super::tables::{SlotIndex, Tables};
use super::tail_page::{TailPlace, tail_len};
use super::word;
use super::writable::FillReserveError;
use std::cell::Cell;
use std::ops::Range;
use std::sync::atomic::{AtomicU64, Ordering};
use std::sync::{MutexGuard, TryLockError};

impl From<GateError> for CaptureError {
    fn from(error: GateError) -> Self {
        match error {
            GateError::Contended => Self::Unavailable,
            GateError::Poisoned => Self::Poisoned,
        }
    }
}

/// How long a suffix step's try of the `capture` mutex goes on behind a holder. The owner thread's longest hold
/// beside a step copies one unit command, at most 262,144 bytes.
const LANE_WAIT: std::time::Duration = std::time::Duration::from_micros(500);

/// For one [`Storage::visit_members`] batch, `stamp` pairs the capture epoch with the insert step, `end` is the exclusive scan bound, and `slots` is the pool's slot count.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) struct MembersVisited {
    pub(crate) stamp: (u64, u64),
    pub(crate) end: usize,
    pub(crate) slots: usize,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) enum MembersUnread {
    Busy,
    Ended,
}

#[cfg(test)]
thread_local! {
    /// A wholesale replacement lands between a capture start's epoch read and its readiness read.
    pub(super) static REPLACE_AFTER_EPOCH: std::cell::Cell<bool> = const { std::cell::Cell::new(false) };
    /// Tests use this one-shot hook to publish an attachment after the caller reads the attach words but before [`Storage::with_suffix_attached`] tries to lock `capture`.
    pub(super) static AHEAD_OF_SUFFIX_LOCK: std::cell::RefCell<Option<AheadOfSuffixLock>> = const { std::cell::RefCell::new(None) };
    /// Tests set `SUFFIX_BUSY` to simulate `capture` mutex contention. Each call to [`Storage::with_suffix_attached`] that reaches the lock check on this thread while the count is positive consumes one count and returns `CaptureError::Unavailable`.
    pub(crate) static SUFFIX_BUSY: std::cell::Cell<u32> = const { std::cell::Cell::new(0) };
    /// Planted: [`Storage::suffix_short`] answers that the log awaits no room.
    pub(crate) static ROOM_UNASKED: std::cell::Cell<bool> = const { std::cell::Cell::new(false) };
    /// Tests use this one-shot hook to act on the pool immediately before `Storage::cut_intact` or a capture start reads the attach words.
    pub(super) static AHEAD_OF_WORDS: std::cell::RefCell<Option<AheadOfWords>> = const { std::cell::RefCell::new(None) };
    /// A planted fault: the try that the membership lock and the capture pass's visit share raises the pool's count of
    /// lost tries on a try that lands as well.
    pub(super) static COUNT_EVERY_TRY: std::cell::Cell<bool> = const { std::cell::Cell::new(false) };
}

#[cfg(test)]
pub(super) type AheadOfSuffixLock = Box<dyn FnOnce(&super::recovery::JournalWords)>;

#[cfg(test)]
pub(super) type AheadOfWords = Box<dyn FnOnce(&Pool)>;

#[cfg(test)]
fn ahead_of_words(pool: &Pool) {
    if let Some(act) = AHEAD_OF_WORDS.with(std::cell::RefCell::take) {
        act(pool);
    }
}

/// Poisons capture serialization while the table walk or the membership change it guards unwinds, as [`Capture::poison`] does. A mutex guard taken by a thread that was already unwinding leaves its mutex unpoisoned on drop, so the retirement, the fill publication and the warm install's fold arm this over their capture guards and disarm it once the walk returns, the removal arms it ahead of its suffix record and its commit until its membership change returns, a publication arms it ahead of its suffix record and disarms it behind its commit, or where the record is refused, and the record of answered objects whose page landed arms it over its whole run of records; `capture_visit` catches its walk's panic and runs `Capture::poison` itself.
pub(in crate::storage) struct PoisonOnUnwind<'g, 'c>(
    pub(in crate::storage) &'g mut MutexGuard<'c, Capture>,
);

impl PoisonOnUnwind<'_, '_> {
    /// Disarms the guard once the guarded change or walk is complete.
    pub(in crate::storage) fn returned(self) {
        std::mem::forget(self);
    }
}

impl Drop for PoisonOnUnwind<'_, '_> {
    fn drop(&mut self) {
        self.0.poison();
    }
}

#[derive(Clone, Copy)]
pub(super) struct Framed {
    frame: Frame,
    place: Option<u64>,
}

pub(super) struct Unsettled<'a> {
    capture: MutexGuard<'a, Capture>,
    poisoned: bool,
}

impl<'a> Unsettled<'a> {
    pub(super) fn poisoned(&self) -> bool {
        self.poisoned
    }

    /// Runs `Capture::settle_poisoned` if the try observed poison, then yields the mutable guard.
    /// The mutex's poison flag stays set if a holder panicked.
    pub(super) fn settle(mut self) -> MutexGuard<'a, Capture> {
        if Self::poisoned(&self) {
            self.capture.settle_poisoned();
        }
        self.capture
    }
}

impl std::ops::Deref for Unsettled<'_> {
    type Target = Capture;

    fn deref(&self) -> &Capture {
        &self.capture
    }
}

/// Whether the member whose step word is `step` belongs to the snapshot at `t0`. The wrapping comparison accepts step
/// values in `1..=t0`.
#[inline(always)]
fn in_snapshot(step: &AtomicU64, t0: u64) -> bool {
    step.load(Ordering::Relaxed).wrapping_sub(1) < t0
}

/// What the walk copies of a member beside its entry: the read mark in its record word `ident`, and its tail unit.
/// `place` reads that unit, and only for a `tail` that says that the record has a row: the slot's line of the places'
/// table stays untouched for every other.
#[inline(always)]
fn beside(ident: u64, tail: u16, place: impl FnOnce() -> Option<TailPlace>) -> Captured {
    Captured {
        visited: ident & word::VISITED != 0,
        place: tail_len(tail).and_then(|_| place()),
    }
}

impl Pool {
    /// Advances the capture epoch: the caller replaced the membership wholesale, by an attach, an install of restored
    /// slots or a load commit, so no pass started under an earlier epoch describes it. An attach advances it after
    /// its gate is visible in the readiness word, and a load commit before `LoadComplete`.
    pub(super) fn replaced(&self) {
        self.capture_epoch.fetch_add(1, Ordering::SeqCst);
    }
    fn epoch(&self) -> super::recovery::CaptureEpoch {
        super::recovery::CaptureEpoch(self.capture_epoch.load(Ordering::SeqCst))
    }
    /// One nonblocking try at the `capture` mutex, taken by [`with_suffix_attached`](Storage::with_suffix_attached),
    /// by [`capture_lock_counted`](Self::capture_lock_counted), by the read of the suffix backlog and, in a test
    /// build, by the read of a pass's overflow mark. It raises no count. Of the product's takers, a try that finds
    /// the mutex held is counted by `capture_lock_counted`, by
    /// [`with_suffix_counted`](Storage::with_suffix_counted) or by the store lane's job in its completion, and the
    /// read of the suffix backlog, which is the host report's own, is counted nowhere; a read that a case or a
    /// hardware case's rig makes through this lock or through [`with_suffix`](Storage::with_suffix) stands in
    /// neither count.
    ///
    /// # Errors
    ///
    /// - `GateError::Contended` if another holder has the mutex.
    /// - `GateError::Poisoned` if a holder panicked while holding it, or a table walk under it panicked and its holder ran `Capture::poison`.
    pub(super) fn capture_lock(&self) -> Result<MutexGuard<'_, Capture>, GateError> {
        let capture = self.capture.try_lock().map_err(|e| match e {
            TryLockError::WouldBlock => GateError::Contended,
            TryLockError::Poisoned(_) => GateError::Poisoned,
        })?;
        if capture.poisoned() {
            return Err(GateError::Poisoned);
        }
        Ok(capture)
    }
    /// [`capture_lock`](Self::capture_lock) again behind each busy try, until the pauses between the tries have slept
    /// [`LANE_WAIT`]. For the store lane's thread alone: the owner thread takes no wait.
    fn capture_lock_awaited(&self) -> Result<MutexGuard<'_, Capture>, GateError> {
        let (mut backoff, mut slept) = (Backoff::new(), std::time::Duration::ZERO);
        loop {
            match self.capture_lock() {
                Err(GateError::Contended) if slept < LANE_WAIT => slept += backoff.pause(),
                tried => return tried,
            }
        }
    }
    /// [`capture_lock`](Self::capture_lock) for a taker on the owner thread: the capture pass's calls other than its
    /// visit, the warm install and the Headroom stage's read of the suffix queue. A try that finds the mutex held
    /// raises the pool's count of lost tries by one; a try that lands and a poisoned mutex raise nothing.
    ///
    /// # Errors
    ///
    /// As [`capture_lock`](Self::capture_lock).
    pub(super) fn capture_lock_counted(&self) -> Result<MutexGuard<'_, Capture>, GateError> {
        self.capture_lock().map_err(|error| match error {
            GateError::Contended => self.count_lost_capture_try(),
            GateError::Poisoned => error,
        })
    }
    /// Raises the pool's count of the capture mutex's lost tries on the owner thread by one and returns
    /// `GateError::Contended`. One load and one `fetch_max` of the saturating sum, as a shard counts its failed gate
    /// tries: the count never decreases and `usize::MAX` stays put. Two raisers that load the same value raise it
    /// by one between them, so with takers on more than one thread the count is a lower bound. The count is a
    /// diagnostic and authorizes nothing.
    fn count_lost_capture_try(&self) -> GateError {
        let count = self.capture_lost.load(Ordering::Relaxed);
        (self.capture_lost).fetch_max(count.saturating_add(1), Ordering::Relaxed);
        GateError::Contended
    }
    /// One nonblocking try at the `capture` mutex for a membership change and for the delta writer's drain. It takes the guard of a poisoned mutex too and returns with it whether the mutex is poisoned: its holder panicked, or a holder called `Capture::poison`. A poisoned mutex stays poisoned, and its guard is returned as it stands inside an [`Unsettled`], which reads the capture and yields the mutable guard through [`Unsettled::settle`] alone; `settle` runs [`Capture::settle_poisoned`] on a poisoned mutex first. [`capture_membership_guard`](Self::capture_membership_guard) settles it at once for a membership change, and the delta writer settles it behind its test of the log's pair, so a log of another pair is left as the writer found it.
    /// The takers of the owner thread that share this entry are a fill's publication, a removal, a retirement and the delta writer's stage; in a test build the hardware cases' rigs take it as well, for a membership change and for their reads of the journal, and a try of theirs that finds the mutex held raises the same count. A fired `capture-busy` point of the simulation, which its taker reads as a lost try, raises the pool's count of lost tries by one; behind the point the entry takes [`capture_any_lock`](Self::capture_any_lock), which raises that count on a held mutex and raises nothing on a try that lands.
    ///
    /// # Errors
    ///
    /// `GateError::Contended` if another holder has the mutex.
    pub(super) fn capture_membership_lock(&self) -> Result<Unsettled<'_>, GateError> {
        if crate::sim::chaos::chaos!(CaptureBusy) {
            return Err(self.count_lost_capture_try());
        }
        self.capture_any_lock()
    }
    /// `capture_any_lock` tries `capture` once without blocking. On acquisition it returns the guard inside an [`Unsettled`] whose `poisoned` is `true` exactly when the mutex is poisoned.
    /// It is the owner thread's entry: [`capture_membership_lock`](Self::capture_membership_lock) and the capture pass's visit take it, and a job of the store lane must not, since a try here that finds the mutex held raises the pool's count of lost tries by one, and the lane's lost tries stand in its completions. A try that lands and a poisoned mutex raise nothing.
    ///
    /// # Errors
    ///
    /// `GateError::Contended` if another holder has the mutex.
    fn capture_any_lock(&self) -> Result<Unsettled<'_>, GateError> {
        match self.capture.try_lock() {
            Ok(capture) => {
                #[cfg(test)]
                if COUNT_EVERY_TRY.with(std::cell::Cell::get) {
                    self.count_lost_capture_try();
                }
                let poisoned = capture.poisoned();
                Ok(Unsettled { capture, poisoned })
            }
            Err(TryLockError::WouldBlock) => Err(self.count_lost_capture_try()),
            Err(TryLockError::Poisoned(poisoned)) => Ok(Unsettled {
                capture: poisoned.into_inner(),
                poisoned: true,
            }),
        }
    }
    /// [`capture_membership_lock`](Self::capture_membership_lock) for a membership change, with a poisoned mutex settled. A poisoned mutex yields its guard with the in-flight pass abandoned, that pass's [hold](super::recovery::suffix::SuffixLog::hold) of the suffix log ended and the log closed, its open block dropped and its sealed blocks still draining, and stays poisoned, so captures remain terminal while publication, removal and retirement continue; a log that a warm install, a proof or an open required stays required, so its FILLs and logical removals refuse `History` while an unrequired log's FILLs and removals proceed unrecorded, as they do with no suffix.
    ///
    /// # Errors
    ///
    /// `GateError::Contended` if another holder has the mutex.
    pub(super) fn capture_membership_guard(&self) -> Result<MutexGuard<'_, Capture>, GateError> {
        Ok(self.capture_membership_lock()?.settle())
    }
    /// Returns [`JournalWords::admits_none`](super::recovery::JournalWords::admits_none) for the pool's metadata units. A `true` result means the suffix log stays closed; a proof requires an open suffix. Unattached storage returns `false`.
    pub(super) fn admits_no_layout(&self) -> bool {
        let units = self.descriptor().geometry.metadata_units();
        self.journal_words().admits_none(units)
    }
    /// `slot`'s checkpoint entry, copied from the tables under the caller's pool hold.
    ///
    /// `allocation` is the record tag of the slot's current incarnation, and `extents` holds the slot's complete extent sequence: one word for a `Held::Direct` locator, the owned block prefix for a `Held::Sequence`.
    ///
    pub(super) fn capture_entry(
        &self,
        tables: &mut Tables<'_>,
        slot: usize,
    ) -> Result<(CaptureEntry, Captured), CaptureError> {
        let mut entry = CaptureEntry::default();
        let captured = self.capture_entry_into(tables, slot, &mut entry)?;
        Ok((entry, captured))
    }
    /// On success, `capture_entry_into` stores `capture_entry`'s result in `entry`, reusing `entry.extents`' allocation when its capacity suffices.
    ///
    /// # Panics
    ///
    /// The method panics before copying any entry field if [`word::state`] detects a reserved bit or a state encoding past `Quarantined` in the slot's word.
    #[inline(always)]
    pub(super) fn capture_entry_into(
        &self,
        tables: &mut Tables<'_>,
        slot: usize,
        entry: &mut CaptureEntry,
    ) -> Result<Captured, CaptureError> {
        let ident = self.records()[slot].ident.load(Ordering::Relaxed);
        word::state(ident);
        let id = AllocationId::new(SlotIndex(slot), word::incarnation(ident));
        let extents = &mut entry.extents;
        extents.clear();
        match tables.held(slot) {
            Held::Direct(locator) => {
                extents
                    .try_reserve_exact(1)
                    .map_err(|_| CaptureError::Allocation)?;
                extents.push(locator.bits());
            }
            Held::Sequence { block, count } => {
                let blocks = tables.blocks();
                let prefix = blocks.prefix(block, id, count).unwrap_or_else(|error| {
                    panic!("eligible slot {slot} must own its complete extent sequence: {error:?}")
                });
                extents
                    .try_reserve_exact(prefix.len())
                    .map_err(|_| CaptureError::Allocation)?;
                extents.extend_from_slice(prefix);
            }
        }
        let expiry = tables.expiry(slot);
        let Identity {
            key,
            allocation,
            session,
            version,
        } = self.capture_identity(tables, id);
        (entry.key, entry.allocation) = (key, allocation);
        (entry.session, entry.version) = (session, version);
        entry.deadline_ns = expiry.deadline_ns;
        entry.lifetime_ms = expiry.lifetime_ms;
        entry.tail = tables.tail(slot);
        Ok(beside(ident, entry.tail, || self.tail_places().get(slot)))
    }
    /// Appends the members of `slots` in the snapshot at `t0` to `singles`, each straight from the tables' columns,
    /// and returns the slot of the first one that it leaves: a member that holds a sequence, or one that the chunk
    /// has no room for. Each member appended has the words of its [`capture_entry_into`](Self::capture_entry_into).
    ///
    /// # Panics
    ///
    /// As `capture_entry_into`, ahead of the member's first word.
    #[inline(always)]
    fn capture_singles(
        &self,
        tables: &Tables<'_>,
        (t0, slots): (u64, Range<usize>),
        singles: &mut Singles<'_>,
    ) -> Option<usize> {
        let first = slots.start;
        // Each column is cut to the range once, so no slot's read is checked against a whole table.
        let columns = tables.members(slots, self.tail_places());
        for (at, step) in columns.steps.iter().enumerate() {
            if !in_snapshot(step, t0) {
                continue;
            }
            let slot = first + at;
            let record = &columns.records[at];
            let ident = record.ident.load(Ordering::Relaxed);
            word::state(ident);
            let Some(Held::Direct(extent)) = Held::decode(record.locator()) else {
                return Some(slot);
            };
            let id = AllocationId::new(SlotIndex(slot), word::incarnation(ident));
            let tail = columns.tail(at);
            let lead = Lead {
                key: &columns.keys[at],
                allocation: id.record_tag(),
                session: columns.generations[at].load(Ordering::Relaxed),
                version: columns.versions[at].load(Ordering::Relaxed),
                deadline_ns: columns.deadlines[at],
                lifetime_ms: columns.lifetimes[at],
                tail,
            };
            let captured = beside(ident, tail, || columns.places.get(at));
            if !singles.push(lead, captured, extent.bits()) {
                return Some(slot);
            }
        }
        None
    }
    /// The identity of `id`, a member, as its record header carries it, read under the caller's pool hold.
    #[inline(always)]
    pub(super) fn capture_identity(&self, tables: &Tables<'_>, id: AllocationId) -> Identity {
        let slot = id.slot_index();
        Identity {
            key: *tables.key(slot),
            allocation: id.record_tag(),
            session: tables.generation(slot),
            version: tables.version(slot),
        }
    }
    /// # Errors
    ///
    /// The suffix's refusal, which changes nothing.
    pub(super) fn capture_frame(
        &self,
        capture: &mut MutexGuard<'_, Capture>,
        removed: Option<(&Identity, Cause)>,
        captured: Captured,
    ) -> Result<Framed, SuffixRefusal> {
        let Capture {
            scratch, suffix, ..
        } = &mut **capture;
        let inserted = Some(&*scratch);
        let row = super::tail_page::tail_len(scratch.tail);
        let place = row.and(captured.place).map(|place| place.unit());
        let frame = suffix.frame(Change {
            removed,
            inserted,
            place,
        })?;
        Ok(Framed { frame, place })
    }
    /// Appends at `now` the record of one membership change to the open suffix under the caller's `capture` guard,
    /// before the change moves any word: `removed` is the identity the change excludes with its cause. `inserted` is
    /// the frame [`capture_frame`](Self::capture_frame) returned for the same `removed`, and with it the record
    /// installs the capture's scratch entry. `removed` paired with `inserted` is a REPLACE, `inserted` alone an
    /// INSERT and `removed` alone a REMOVE. A record
    /// that removes raises `suffix_tail` to one past
    /// its last block's position, zero meaning no recorded removal, so the retirement of the slot it removes, which
    /// subtracts one, waits for that block's durability.
    ///
    /// # Errors
    ///
    /// The suffix's refusal, which changes nothing.
    pub(super) fn capture_record(
        &self,
        capture: &mut MutexGuard<'_, Capture>,
        now: u64,
        removed: Option<(&Identity, Cause)>,
        inserted: Option<Framed>,
    ) -> Result<(), SuffixRefusal> {
        let Capture {
            scratch, suffix, ..
        } = &mut **capture;
        let change = Change {
            removed,
            inserted: inserted.map(|_| &*scratch),
            place: inserted.and_then(|framed| framed.place),
        };
        let frame = match inserted {
            Some(framed) => framed.frame,
            None => suffix.frame(change)?,
        };
        let before = suffix.published_state();
        let position = suffix.record(now, change, frame)?;
        if removed.is_some() {
            // The caller's capture guard serializes every writer of the word, so a load and a store raise it as
            // one step.
            let tail = self.suffix_tail.load(Ordering::Relaxed).max(position + 1);
            self.suffix_tail.store(tail, Ordering::Release);
        }
        if suffix.published_state() != before {
            self.suffix_wake(suffix);
        } else {
            debug_assert!(
                self.suffix_stands(suffix),
                "a record that changes a published word publishes it"
            );
        }
        Ok(())
    }
    pub(super) fn record_pending(
        &self,
        capture: &mut MutexGuard<'_, Capture>,
        access: &mut super::tables::PoolAccess<'_>,
        (id, now): (AllocationId, u64),
    ) -> Result<bool, SuffixRefusal> {
        let (slot, places) = (id.slot_index(), self.tail_places());
        let stands = access.tables().owner(slot) == id && places.pends(slot);
        if !stands {
            return Ok(false);
        }
        let recording = capture.suffix.required();
        if recording {
            let captured = self
                .capture_entry_into(&mut access.tables(), slot, &mut capture.scratch)
                .map_err(|_| SuffixRefusal::Body)?;
            let framed = self.capture_frame(capture, None, captured)?;
            self.capture_record(capture, now, None, Some(framed))?;
        }
        places.unpend(slot);
        self.capture_insert(capture, slot);
        capture.joined(recording);
        Ok(true)
    }
    /// Publishes when the delta writer must next look at `log`, which the caller's `capture` guard holds.
    pub(super) fn suffix_wake(&self, log: &super::recovery::suffix::SuffixLog) {
        let due = log.due().unwrap_or(u64::MAX);
        self.suffix_due.store(due, Ordering::Relaxed);
        self.suffix_stamp.store(log.ends_stamp(), Ordering::Relaxed);
        (self.journal_words().room).store(log.room_stamp(), Ordering::Relaxed);
    }
    /// Whether the words that [`suffix_wake`](Self::suffix_wake) publishes stand as `log` gives them.
    fn suffix_stands(&self, log: &super::recovery::suffix::SuffixLog) -> bool {
        self.suffix_due.load(Ordering::Relaxed) == log.due().unwrap_or(u64::MAX)
            && self.suffix_stamp.load(Ordering::Relaxed) == log.ends_stamp()
            && self.journal_words().room.load(Ordering::Relaxed) == log.room_stamp()
    }
    /// The extent rows `slot` holds, from its record's locator, which a slot keeps from its claim to its return.
    pub(super) fn capture_rows(&self, slot: usize) -> u64 {
        match Held::decode(self.records()[slot].locator()) {
            Some(held) => held.extents(),
            None => panic!("a member's locator names neither an extent nor a sequence"),
        }
    }
    /// `slot`'s step word: `0` outside the membership, otherwise its insertion step.
    pub(super) fn capture_step(&self, _held: &MutexGuard<'_, Capture>, slot: usize) -> u64 {
        self.steps()[slot].load(Ordering::Relaxed)
    }
    /// Admits `slot` to the membership: assigns it the next `insert_step` and raises `eligible` and `member_rows`. A slot whose step is already nonzero is left unchanged.
    ///
    /// `_held` must be the caller's `capture` guard.
    pub(super) fn capture_insert(&self, _held: &MutexGuard<'_, Capture>, slot: usize) {
        let step = &self.steps()[slot];
        if step.load(Ordering::Relaxed) == 0 {
            let next = self.insert_step.load(Ordering::Relaxed).checked_add(1);
            let Some(next) = next else {
                panic!("membership insertion preflight must exclude exhaustion")
            };
            self.insert_step.store(next, Ordering::Relaxed);
            step.store(next, Ordering::Relaxed);
            // The caller's `capture` guard excludes every other writer of `eligible` and `member_rows`, so a load and a store raise each as one step.
            let eligible = self.eligible.load(Ordering::Relaxed);
            self.eligible
                .store(eligible.wrapping_add(1), Ordering::Relaxed);
            let rows = self.member_rows.load(Ordering::Relaxed);
            self.member_rows.store(
                rows.wrapping_add(self.capture_rows(slot)),
                Ordering::Relaxed,
            );
        }
    }
    /// Removes `slot` from the membership without saving it: clears its step word and lowers `eligible` and `member_rows` when the word was nonzero.
    ///
    /// Use this when no capture needs the slot's entry (`Capture::needs_save` is false) or when the `capture` mutex is poisoned. Every membership removal ends here, so a member of the in-flight pass's snapshot leaving the membership unrecorded in the suffix (`recorded` false) marks the pass unpublishable (`Capture::left`).
    pub(super) fn capture_unpublish(
        &self,
        held: &mut MutexGuard<'_, Capture>,
        slot: usize,
        recorded: bool,
    ) {
        // `held` excludes every other writer of the step words, `eligible` and `member_rows`, so each changes by a load and a store.
        let word = &self.steps()[slot];
        let step = word.load(Ordering::Relaxed);
        if step != 0 {
            word.store(0, Ordering::Relaxed);
            let eligible = self.eligible.load(Ordering::Relaxed);
            self.eligible
                .store(eligible.wrapping_sub(1), Ordering::Relaxed);
            let rows = self.member_rows.load(Ordering::Relaxed);
            self.member_rows.store(
                rows.wrapping_sub(self.capture_rows(slot)),
                Ordering::Relaxed,
            );
            held.left(step, recorded);
        }
    }
    /// Removes `slot` from the membership, saving its entry into `capture`'s side list first when the in-flight pass still needs it (member at `t0` and not yet visited).
    ///
    /// Call before the slot's units are released: the entry is copied from `tables` while the slot still owns its extents.
    #[inline(always)]
    pub(super) fn capture_remove(
        &self,
        tables: &mut Tables<'_>,
        capture: &mut MutexGuard<'_, Capture>,
        slot: usize,
        recorded: bool,
    ) {
        let step = tables.step(slot);
        if capture.needs_save(step, slot) {
            self.capture_save(tables, capture, slot, step);
        }
        self.capture_unpublish(capture, slot, recorded);
    }
    /// `step` is the slot's insertion step. An extent-word reservation failure abandons the pass. When side-list limits are enabled, `Capture::removed` abandons the pass if the side list already contains `pass.cap` entries or saving the entry would exceed `pass.word_cap` extent words. `capture_remove` calls `capture_save` for a member the in-flight pass still needs.
    #[cold]
    #[inline(never)]
    fn capture_save(
        &self,
        tables: &mut Tables<'_>,
        capture: &mut MutexGuard<'_, Capture>,
        slot: usize,
        step: u64,
    ) {
        match self.capture_entry(tables, slot) {
            Ok((entry, captured)) => capture.removed(step, entry, captured.place),
            Err(_) => capture.abandon(),
        }
    }
}

/// The cause a FILL's reservation ends under for the suffix log's verdict on the FILL's widest record: an unready
/// history for a required log that never opened and for an end a store step raises, a full one for the tenure's
/// bound and the capacity, and no cause for a record the log takes and for each refusal the publication keeps.
fn history(verdict: Result<(), SuffixRefusal>) -> Result<(), FillReserveError> {
    match verdict {
        Err(SuffixRefusal::Closed | SuffixRefusal::Reserved | SuffixRefusal::Uncertified) => {
            Err(FillReserveError::HistoryUnready)
        }
        Err(SuffixRefusal::Exhausted | SuffixRefusal::Capacity) => {
            Err(FillReserveError::HistoryFull)
        }
        Ok(()) | Err(SuffixRefusal::Body | SuffixRefusal::Queue | SuffixRefusal::Stalled) => Ok(()),
    }
}

/// The journal's room for the records of `puts` PUTs as `log` stands
/// ([`SuffixLog::admits_puts`](super::recovery::suffix::SuffixLog::admits_puts)): short as `Unopened` under a
/// required log that never opened, which holds no layout, and as `Room` otherwise
/// ([`SuffixLog::shortage`](super::recovery::suffix::SuffixLog::shortage)).
/// [`Storage::suffix_admits`] and [`Storage::admits_prepare`] give this one answer.
fn room(log: &mut super::recovery::suffix::SuffixLog, puts: u32) -> Result<(), SuffixShort> {
    if log.admits_puts(u64::from(puts)) {
        Ok(())
    } else {
        Err(log.shortage())
    }
}

impl<P: Platform> Storage<P> {
    /// Starts a capture pass when `policy` says one is due, returning its counter and `t0`; `Ok(None)` when the policy is not due. The start seals the suffix's open block under the `capture` mutex, so the pass's cut lies between the records before and after it.
    ///
    /// # Errors
    ///
    /// - `SlotBoundExceeded` when the pool has more slots than `policy.slot_bound()`, checked before the mutex with `policy` unchanged.
    /// - `Unavailable` for contention on the `capture` mutex or while an attached volume's gate runs or its load is unfinished, `Poisoned` for a poisoned `capture` mutex, or `Closed` during finalization.
    /// - `NoFreeCheckpointSlot`, behind those and with `policy` unchanged, no pass started and the suffix log as it stood, when the storage's attached volume bound no layout over the storage's metadata units: its attach carried none, or one over other units. That volume stages no checkpoint unit and opens no suffix, so the pass could publish nothing. The same refusal covers a bound layout that fails its floor or holds zero delta blocks: its suffix log stays closed, and a proof requires an open suffix. A storage with no attached volume starts its pass.
    /// - Every `Capture::start` error: `Drained` once the close's drain ended a mapping, `InFlight`, `NoFreeCheckpointSlot`, `TooManyEntries` (`eligible > policy.n_max()`), `InvalidConfig`, `CounterExhausted`, `Allocation`.
    pub fn try_start_capture(
        &self,
        policy: &mut super::recovery::CapturePolicy,
        now: u64,
        planned_restart: bool,
        fill_stopped: bool,
        checkpoint_slot_free: bool,
    ) -> Result<Option<super::recovery::CaptureStarted>, CaptureError> {
        if !policy.due(now, planned_restart, fill_stopped) {
            return Ok(None);
        }
        let slots = self
            .live_pool()
            .ok_or(CaptureError::Closed)?
            .records()
            .len();
        if slots > policy.slot_bound() {
            return Err(CaptureError::SlotBoundExceeded);
        }
        let counter =
            self.begin_capture(policy.n_max(), checkpoint_slot_free, policy.side_cap())?;
        policy.started(now)?;
        Ok(Some(counter))
    }
    #[cfg(any(test, feature = "measure"))]
    pub(crate) fn start_capture(
        &self,
        n_max: usize,
        checkpoint_slot_free: bool,
        q_cap: usize,
    ) -> Result<u32, CaptureError> {
        let cap = super::recovery::SideCap {
            entries: q_cap,
            words: usize::MAX,
        };
        self.begin_capture(n_max, checkpoint_slot_free, cap)
            .map(|started| started.counter)
    }
    // Reads `t0` (the current `insert_step`) and `eligible` under the `capture` mutex, the same mutex every membership change holds, so the pass starts from one consistent membership. The epoch is read before the readiness word: an attach advances it after raising its gate, so a start that reads the advanced epoch also reads the gate and refuses. A load commit advances it before `LoadComplete`, so the second read refuses a start whose readiness read follows the commit and whose first epoch read precedes it.
    fn begin_capture(
        &self,
        n_max: usize,
        checkpoint_slot_free: bool,
        cap: super::recovery::SideCap,
    ) -> Result<super::recovery::CaptureStarted, CaptureError> {
        let pool = self.live_pool().ok_or(CaptureError::Closed)?;
        let mut capture = pool.capture_lock_counted()?;
        let epoch = pool.epoch();
        #[cfg(test)]
        if REPLACE_AFTER_EPOCH.with(std::cell::Cell::get) {
            pool.replaced();
        }
        // An attached volume's unfinished bootstrap can still install restored slots at steps above any `t0` read now.
        let (state, gate) = self.readiness.state_and_attach_gate();
        #[cfg(test)]
        ahead_of_words(pool);
        // If the start reads an attach's layout words, its second epoch read sees that attach's epoch or a later one.
        let unopenable = pool.admits_no_layout();
        if gate || state == super::readiness::State::Loading || pool.epoch() != epoch {
            return Err(CaptureError::Unavailable);
        }
        // A pass here could publish no checkpoint, and its proof would require a log that never opens.
        if unopenable {
            return Err(CaptureError::NoFreeCheckpointSlot);
        }
        // `begin_capture` reads `t0` and seals the suffix's cut while holding the `capture` mutex, so an INSERT at or
        // above the cut has a step above `t0`.
        let t0 = pool.insert_step.load(Ordering::Relaxed);
        let members = pool.eligible.load(Ordering::Relaxed);
        let counter = capture.start(
            (t0, epoch),
            pool.records().len(),
            members,
            n_max,
            checkpoint_slot_free,
            cap,
        )?;
        // The start sealed the open block, which now waits for its write.
        pool.suffix_wake(&capture.suffix);
        let cut = capture.cut().ok_or(CaptureError::Idle)?;
        Ok(super::recovery::CaptureStarted {
            counter,
            t0,
            cut,
            members,
        })
    }
    #[cfg(test)]
    pub(crate) fn step_read_again(&self) {
        let pool = self.live_pool().expect("a live pool");
        let mut capture = pool.capture_lock().expect("the capture mutex is free");
        capture.step_at(pool.insert_step.load(Ordering::Relaxed));
    }
    #[cfg(any(test, feature = "measure"))]
    pub fn capture_next(&self, counter: u32) -> Result<Option<CaptureEntry>, CaptureError> {
        let mut found = None;
        self.capture_visit(counter, 1, |entry| found = Some(entry.clone()))?;
        Ok(found)
    }
    pub fn capture_visit(
        &self,
        counter: u32,
        max: usize,
        sink: impl FnMut(&CaptureEntry),
    ) -> Result<usize, CaptureError> {
        self.capture_visit_marked(counter, max, sink)
            .map_err(|unvisited| unvisited.error)
    }
    /// `sink` runs under the `capture` mutex and pool gate, so membership changes it attempts fail their nonblocking lock acquisition.
    ///
    /// # Errors
    ///
    /// As [`capture_walk`](Self::capture_walk).
    pub fn capture_visit_marked(
        &self,
        counter: u32,
        max: usize,
        mut sink: impl FnMut(&CaptureEntry),
    ) -> Result<usize, Unvisited> {
        self.capture_walk(counter, max, |entry, _| sink(entry))
    }
    /// `capture_walk` holds the `capture` mutex and pool gate so entry copying and cursor advancement share one membership state.
    ///
    /// `sink` runs under the `capture` mutex and pool gate, so membership changes it attempts fail their nonblocking lock acquisition.
    ///
    /// Returns the length of the walked slot range, empty slots included; `0` once the cursor has reached the slot count.
    ///
    /// # Errors
    ///
    /// `Closed` and `Unavailable` from `capture` contention carry [`SideMark::Unread`]. After acquiring `capture`, `capture_walk` reads `side_mark(counter)` under the guard and includes it in subsequent refusals, even when the mutex is poisoned.
    ///
    /// `capture_walk` returns `Closed` when `live_pool()` yields `None`. A poisoned `capture` mutex takes precedence over errors from `check_counter(counter)` and `batch(max)`; both checks precede pool gate acquisition. An entry-copy error abandons the pass.
    pub fn capture_walk(
        &self,
        counter: u32,
        max: usize,
        mut sink: impl FnMut(&CaptureEntry, Captured),
    ) -> Result<usize, Unvisited> {
        self.capture_batch(
            counter,
            max,
            |pool, tables, (t0, slots), (entry, in_sink)| {
                for (slot, step) in slots.clone().zip(&pool.steps()[slots]) {
                    if in_snapshot(step, t0) {
                        let captured = pool.capture_entry_into(tables, slot, entry)?;
                        in_sink.set(true);
                        sink(entry, captured);
                        in_sink.set(false);
                    }
                }
                Ok(())
            },
        )
    }
    /// [`capture_walk`](Self::capture_walk) with `cut` as its receiver: `cut` takes what
    /// [`Cut::push_captured`] would copy of each entry, and a member of one extent goes from the tables into the
    /// chunk in use with no entry between them.
    ///
    /// # Errors
    ///
    /// As [`capture_walk`](Self::capture_walk), and `Allocation` where `budget` or the allocator refuses a chunk. The
    /// copy ends at the member that needed it: the pass is abandoned with its cursor where the batch began, and `cut`
    /// keeps the members it held.
    pub(crate) fn capture_pack(
        &self,
        counter: u32,
        max: usize,
        cut: &mut Cut,
        budget: &EngineBudget,
    ) -> Result<usize, Unvisited> {
        self.capture_batch(
            counter,
            max,
            |pool, tables, (t0, slots), (entry, in_sink)| {
                let mut rest = slots;
                while let Some(slot) =
                    cut.singles(|singles| pool.capture_singles(tables, (t0, rest.clone()), singles))
                {
                    let captured = pool.capture_entry_into(tables, slot, entry)?;
                    in_sink.set(true);
                    let pushed = cut.push_captured(entry, captured, budget);
                    in_sink.set(false);
                    pushed.map_err(|_| CaptureError::Allocation)?;
                    rest.start = slot + 1;
                }
                Ok(())
            },
        )
    }
    /// The locks, the cursor and the ends of one batch of a walk, whose copying is `copy`'s. `copy` gets the
    /// snapshot's step with the batch's slots, and the scratch entry with the mark that it sets while a receiver
    /// runs: a panic under the mark is the receiver's, and every other one the tables'.
    #[inline(always)]
    fn capture_batch(
        &self,
        counter: u32,
        max: usize,
        copy: impl FnOnce(
            &Pool,
            &mut Tables<'_>,
            (u64, Range<usize>),
            (&mut CaptureEntry, &Cell<bool>),
        ) -> Result<(), CaptureError>,
    ) -> Result<usize, Unvisited> {
        let unread = |error| Unvisited {
            error,
            side_list: SideMark::Unread,
        };
        let pool = self.live_pool().ok_or(unread(CaptureError::Closed))?;
        let unsettled = pool
            .capture_any_lock()
            .map_err(|held| unread(held.into()))?;
        let side_list = unsettled.side_mark(counter);
        let refused = |error| Unvisited { error, side_list };
        if unsettled.poisoned() {
            return Err(refused(CaptureError::Poisoned));
        }
        let mut capture = unsettled.settle();
        capture.check_counter(counter).map_err(refused)?;
        let (t0, slots) = capture.batch(max).map_err(refused)?;
        let mut access = pool.try_lock_quiet().map_err(|gate| refused(gate.into()))?;
        let (end, visited) = (slots.end, slots.len());
        let mut tables = access.tables();
        let mut entry = std::mem::take(&mut capture.scratch);
        let in_sink = Cell::new(false);
        let walked = std::panic::catch_unwind(std::panic::AssertUnwindSafe(|| {
            copy(pool, &mut tables, (t0, slots), (&mut entry, &in_sink))
        }));
        match walked {
            Ok(Ok(())) => {
                capture.scratch = entry;
                capture.advance(end).map_err(refused)?;
                Ok(visited)
            }
            Ok(Err(error)) => {
                // The entry keeps its room for an extent, which the next journalled fill copies into under these locks.
                capture.scratch = entry;
                capture.abandon();
                Err(refused(error))
            }
            // A table-walk panic poisons both locks here before it resumes, because a guard taken by a thread that was already unwinding releases unpoisoned on drop.
            Err(payload) if !in_sink.get() => {
                capture.poison();
                access.poison();
                std::panic::resume_unwind(payload)
            }
            Err(payload) => {
                // Dropping `access` and `capture` before resuming the `sink` panic preserves both locks' unpoisoned state.
                capture.abandon();
                drop((access, capture));
                std::panic::resume_unwind(payload)
            }
        }
    }
    /// `visit_members` scans at most `max` slots starting at `from`. It tries the `capture` mutex and then the pool gate once each. While holding both, it calls `sink` with the direct extent and record tail of each slot with a nonzero step word. The returned `stamp` pairs the capture epoch with the insert step read under both locks.
    ///
    /// # Errors
    ///
    /// `visit_members` returns `Busy` on contention at either lock. It returns `Ended` if `live_pool()` returns `None`, either lock reports poisoning, or a scanned slot has a nonzero step word and its locator fails to decode as `Held::Direct`.
    pub(crate) fn visit_members(
        &self,
        from: usize,
        max: usize,
        mut sink: impl FnMut(super::extent::ExtentLocator, u16),
    ) -> Result<MembersVisited, MembersUnread> {
        let held = |gate| match gate {
            GateError::Contended => MembersUnread::Busy,
            GateError::Poisoned => MembersUnread::Ended,
        };
        let pool = self.live_pool().ok_or(MembersUnread::Ended)?;
        let _capture = pool.capture_lock_counted().map_err(held)?;
        let mut access = pool.try_lock_quiet().map_err(held)?;
        let tables = access.tables();
        let slots = pool.steps().len();
        let end = from.saturating_add(max).min(slots);
        for slot in from.min(end)..end {
            if pool.steps()[slot].load(Ordering::Relaxed) == 0 {
                continue;
            }
            let Some(Held::Direct(locator)) = Held::decode(tables.held_locator(slot)) else {
                return Err(MembersUnread::Ended);
            };
            sink(locator, tables.tail(slot));
        }
        Ok(MembersVisited {
            stamp: (pool.epoch().0, pool.insert_step.load(Ordering::Relaxed)),
            end,
            slots,
        })
    }
    /// `capture_side_len` returns the side-list length observed under capture serialization for pass `counter`.
    ///
    /// # Errors
    ///
    /// Contention is retryable (`Unavailable`); a poisoned mutex and finalization are terminal (`Poisoned`, `Closed`). A stale handle reports `Superseded`, an ended pass `Idle`, and an abandoned pass `Abandoned`.
    pub fn capture_side_len(&self, counter: u32) -> Result<usize, CaptureError> {
        let pool = self.live_pool().ok_or(CaptureError::Closed)?;
        let capture = pool.capture_lock_counted()?;
        capture.check_counter(counter)?;
        capture.side_len()
    }
    #[cfg(test)]
    pub(crate) fn capture_side_overflowed(&self, counter: u32) -> Result<bool, CaptureError> {
        let pool = self.live_pool().ok_or(CaptureError::Closed)?;
        let capture = pool.capture_lock()?;
        capture.check_counter(counter)?;
        capture.side_overflowed()
    }
    /// `capture_saved` takes the side list: members at `t0` removed before the cursor reached them. A second call returns an empty list.
    ///
    /// # Errors
    ///
    /// Access can report `Unavailable`, `Poisoned` or `Closed`; pass validation can report `Superseded`, `Idle`, `Abandoned` or `Incomplete`.
    pub fn capture_saved(&self, counter: u32) -> Result<SideList, CaptureError> {
        let pool = self.live_pool().ok_or(CaptureError::Closed)?;
        let mut capture = pool.capture_lock_counted()?;
        capture.check_counter(counter)?;
        let places = (self.tail_payload(), pool.tail_units().writes());
        Ok(capture.take_saved()?.stating_places(places))
    }
    /// Runs `submit` for pass `counter` while holding the `capture` mutex, so a membership change attempted during `submit` fails its nonblocking try and the unit's contents stay consistent with the pass.
    ///
    /// The callback performs a bounded, nonblocking handoff of one prepared run of units. Storage reentry observes the held capture mutex.
    ///
    /// # Errors
    ///
    /// Access reports `Unavailable`, `Poisoned` or `Closed`; pass checks report `Superseded`, `Idle` or `Abandoned`.
    /// A released pass reports `Released` before `submit` runs.
    pub fn submit_capture_unit<T>(
        &self,
        counter: u32,
        submit: impl FnOnce() -> T,
    ) -> Result<T, CaptureError> {
        let pool = self.live_pool().ok_or(CaptureError::Closed)?;
        let mut capture = pool.capture_lock_counted()?;
        capture.check_counter(counter)?;
        capture.submission_allowed()?;
        match std::panic::catch_unwind(std::panic::AssertUnwindSafe(submit)) {
            Ok(value) => Ok(value),
            Err(payload) => {
                capture.abandon();
                drop(capture);
                std::panic::resume_unwind(payload)
            }
        }
    }
    pub fn hold_capture(&self, counter: u32) -> Result<(), CaptureError> {
        let pool = self.live_pool().ok_or(CaptureError::Closed)?;
        let mut capture = pool.capture_lock_counted()?;
        capture.check_counter(counter)?;
        capture.submission_allowed()?;
        capture.suffix.hold(true);
        pool.suffix_wake(&capture.suffix);
        Ok(())
    }
    /// The proof that pass `counter`'s cut may publish as a checkpoint of `tenure`, taken under the `capture` mutex and returned with the mutex released, so the Publish's store round trip holds no membership change. `tenure` is the shard and session of the tenure this storage serves, as the caller holds them: the proof carries them, and a Publish takes the proof only for a stage of that shard and session. A returned proof requires the tenure's suffix, so every later logical membership change is recorded once the log opens and refused until then; the caller mints the proof directly before its Publish.
    ///
    /// # Errors
    ///
    /// Access reports `Unavailable`, `Poisoned` or `Closed`; pass checks report `Superseded`, then the refusals of `Capture::intact` under the current capture epoch; then `NoFreeCheckpointSlot` until an attach bound a layout over the storage's metadata units, which covers a storage with no attached volume and an attach that carried no layout, one over other units, one that fails its floor or one with zero delta blocks; that refusal returns no proof and leaves the suffix log's requirement as it stood, since a suffix opens behind such an attach alone.
    pub fn cut_intact(
        &self,
        tenure: (crate::net::ownership::Shard, u64),
        counter: u32,
    ) -> Result<super::recovery::CutIntact, CaptureError> {
        let pool = self.live_pool().ok_or(CaptureError::Closed)?;
        let mut capture = pool.capture_lock_counted()?;
        capture.check_counter(counter)?;
        #[cfg(test)]
        ahead_of_words(pool);
        // If the proof reads an attach's layout words, its epoch read sees that attach's epoch or a later one.
        let unopenable = pool.journal_words().block_write().is_none() || pool.admits_no_layout();
        let proof = capture.intact(tenure, pool.epoch())?;
        // The proof requires the tenure's suffix, and a suffix opens only over a bound layout that spans the
        // storage's metadata units, passes its floor and holds at least one delta block.
        if unopenable {
            return Err(CaptureError::NoFreeCheckpointSlot);
        }
        // A published proof makes the membership recoverable from its checkpoint, so every later change to it is
        // recorded in the tenure's suffix or refused.
        capture.suffix.require();
        pool.suffix_wake(&capture.suffix);
        Ok(proof)
    }
    /// The storage's capture epoch at this read, the value a Publish's caller passes for comparison with its proof's epoch.
    pub fn capture_epoch(&self) -> super::recovery::CaptureEpoch {
        self.pool.epoch()
    }
    /// Requires the tenure's suffix before its membership is exposed, as a warm install and a minted proof do: from
    /// this call until [`open_suffix`](super::checkpoint::open_suffix) opens the log, and after a close, every logical
    /// membership change refuses `History`, so none is acknowledged unrecorded.
    ///
    /// # Errors
    ///
    /// `Unavailable` for a busy mutex, which the caller retries, `Poisoned` for a poisoned one, `Closed` during
    /// finalization.
    #[cfg(test)]
    pub(crate) fn require_suffix(&self) -> Result<(), CaptureError> {
        self.with_suffix(super::recovery::suffix::SuffixLog::require)
    }

    pub(crate) fn block_write(&self) -> Option<super::device::BlockWrite> {
        self.live_pool()?.journal_words().block_write()
    }

    #[cfg(test)]
    pub(crate) fn set_block_write(
        &self,
        write: super::device::BlockWrite,
    ) -> Result<(), CaptureError> {
        let pool = self.live_pool().ok_or(CaptureError::Closed)?;
        pool.journal_words().set_block_write(write);
        Ok(())
    }

    pub(crate) fn attached_pair(&self) -> Option<(crate::net::ownership::Shard, u64)> {
        self.live_pool()?.journal_words().attachment()?.1
    }

    pub(crate) fn strayed(&self) -> bool {
        self.live_pool()
            .is_none_or(|pool| pool.journal_words().strayed())
    }

    pub(crate) fn kept_units(&self) -> u64 {
        self.live_pool()
            .map_or(0, |pool| pool.kept_units.load(Ordering::Relaxed))
    }

    /// A storage with no live pool reads `false`, where [`Storage::strayed`] reads `true`.
    pub(crate) fn write_failed(&self) -> bool {
        self.live_pool()
            .is_some_and(|pool| pool.journal_words().strayed())
    }

    #[cfg(test)]
    pub(crate) fn stray(&self) {
        if let Some(pool) = self.live_pool() {
            pool.journal_words().stray();
        }
    }

    #[cfg(test)]
    pub(crate) fn set_attached_pair(
        &self,
        pair: (crate::net::ownership::Shard, u64),
    ) -> Result<(), CaptureError> {
        let pool = self.live_pool().ok_or(CaptureError::Closed)?;
        pool.journal_words().set_attached(pair);
        Ok(())
    }

    /// Whether `layout` is the layout this storage's attached volume writes its checkpoint units and suffix blocks
    /// under, as the volume's `admits_layout`: the layout the attach bound, equal in every field, over the
    /// storage's metadata prefix. `false` during finalization, until an attach stored its block-write verdict, and
    /// after an attach that bound no layout.
    pub(crate) fn admits_layout(&self, layout: &crate::failover::records::Layout) -> bool {
        self.live_pool().is_some_and(|pool| {
            let units = pool.descriptor().geometry.metadata_units();
            pool.journal_words().admits(layout, units)
        })
    }

    /// Records `layout` as the layout an attach bound, for a case whose storage has no attached volume or whose
    /// fixture authority carries no layout. The attach stores its layout ahead of its verdict; a case that calls
    /// this behind a verdict runs on one thread.
    #[cfg(test)]
    pub(crate) fn set_attached_layout(
        &self,
        layout: crate::failover::records::Layout,
    ) -> Result<(), CaptureError> {
        let pool = self.live_pool().ok_or(CaptureError::Closed)?;
        pool.journal_words().set_layout(layout);
        Ok(())
    }

    /// Runs `f` over the tenure's suffix log under one try of the `capture` mutex, so no membership change or capture
    /// start interleaves with it, then publishes the log's next due time to the delta writer; `f` makes no store call.
    /// The store lane's jobs call it, and a try of theirs that finds the mutex held is counted in the job's
    /// completion and raises nothing of the pool's count; a caller on the owner thread takes
    /// [`with_suffix_counted`](Self::with_suffix_counted). A read that a hardware case's rig makes through this
    /// entry is counted nowhere.
    /// Where the storage holds a block-write verdict, an unused log packs under it before `f` runs
    /// ([`seals`](super::recovery::suffix::SuffixLog::seals)), which changes only a log that never opened. A caller
    /// whose closure can refuse such a log for the storage's attached pair takes
    /// [`with_suffix_attached`](Self::with_suffix_attached), which leaves the packer to it. A closure that compares
    /// an opened log's pair alone runs here: a log that opened keeps its packer.
    ///
    /// # Errors
    ///
    /// `Unavailable` for a busy mutex, `Poisoned` for a poisoned one, `Closed` during finalization.
    pub(crate) fn with_suffix<T>(
        &self,
        f: impl FnOnce(&mut super::recovery::suffix::SuffixLog) -> T,
    ) -> Result<T, CaptureError> {
        self.with_suffix_attached(|log, attachment| {
            if let Some((write, _)) = attachment {
                log.seals(write);
            }
            f(log)
        })
    }

    /// [`with_suffix`](Self::with_suffix) for a caller on the owner thread: a try that finds the capture mutex held
    /// raises the pool's count of lost tries by one, and the call returns what `with_suffix` returns.
    ///
    /// # Errors
    ///
    /// As [`with_suffix`](Self::with_suffix).
    pub(crate) fn with_suffix_counted<T>(
        &self,
        f: impl FnOnce(&mut super::recovery::suffix::SuffixLog) -> T,
    ) -> Result<T, CaptureError> {
        let tried = self.with_suffix(f);
        if matches!(tried, Err(CaptureError::Unavailable)) {
            self.pool.count_lost_capture_try();
        }
        tried
    }

    /// The running walk's slots ([`Capture::walked`](super::recovery::capture::Capture::walked)) and `f` of the
    /// suffix log, read under one counted try of the capture mutex.
    ///
    /// # Errors
    ///
    /// As [`with_suffix`](Self::with_suffix).
    pub(crate) fn walk_beside<T>(
        &self,
        f: impl FnOnce(&super::recovery::suffix::SuffixLog) -> T,
    ) -> Result<((usize, usize), T), CaptureError> {
        let pool = self.live_pool().ok_or(CaptureError::Closed)?;
        let capture = pool.capture_lock_counted()?;
        Ok((capture.walked(), f(&capture.suffix)))
    }

    /// [`with_suffix`](Self::with_suffix) for a suffix step on the store lane: where the mutex is held it tries again
    /// for [`LANE_WAIT`] ahead of `Unavailable`.
    ///
    /// # Errors
    ///
    /// As [`with_suffix`](Self::with_suffix).
    pub(crate) fn await_suffix<T>(
        &self,
        f: impl FnOnce(&mut super::recovery::suffix::SuffixLog) -> T,
    ) -> Result<T, CaptureError> {
        self.await_suffix_attached(|log, attachment| {
            if let Some((write, _)) = attachment {
                log.seals(write);
            }
            f(log)
        })
    }

    /// [`with_suffix_attached`](Self::with_suffix_attached) by the wait of [`await_suffix`](Self::await_suffix).
    ///
    /// # Errors
    ///
    /// As [`with_suffix_attached`](Self::with_suffix_attached).
    pub(crate) fn await_suffix_attached<T>(
        &self,
        f: impl FnOnce(&mut super::recovery::suffix::SuffixLog, Option<Attachment>) -> T,
    ) -> Result<T, CaptureError> {
        self.suffix_under(Pool::capture_lock_awaited, f, |_| true)
    }

    /// Whether the tenure's suffix log can take the widest record of a FILL of `extents` extents, a REPLACE, as
    /// the log stands. A placement of several extents asks ahead of its shard hold, so a FILL that a required and
    /// unopened log or the plan of that record refuses there writes no payload; a PUT's first PREPARE asks
    /// [`admits_prepare`](Self::admits_prepare), which holds one of these refusals, the tenure's bound. The call is
    /// the owner thread's:
    /// one counted try of the `capture` mutex reads the log's requirement, its opening, its head and open block,
    /// its reserved and certified ends, the tenure's bound and the capacity under one hold
    /// ([`SuffixLog::admits_fill`](super::recovery::suffix::SuffixLog::admits_fill)), so the answer is of one
    /// state of one tenure's log. The answer reserves nothing: the log can move before the publication, whose
    /// append stays the guard (REFUSE-BEFORE-ACK). The record asked about is the widest for the count of
    /// extents, so a FILL whose narrower record would fit can be refused here.
    ///
    /// A storage that is closed, or whose readiness refuses fills, reads no log and answers `Ok`: the claim or
    /// the hold behind this call refuses the FILL, ahead of any payload write, under the volume's own cause
    /// (`Closed`, `Withdrawn` or `Bootstrapping`). Those three causes outrank the log's. A pressure cause does
    /// not: the claim alone reads the pool's pressure, and the claim runs behind this call, so under a log that
    /// refuses, a FILL the claim would refuse for pressure ends under the log's cause.
    ///
    /// A try that finds the mutex held or poisoned, and a storage in finalization, read no log and answer `Ok`
    /// as well. A held mutex shows nothing of the log's ends, and a log that a poisoned capture closed refuses at
    /// the publication alone. The publication alone also refuses a record whose body the log refuses, a full
    /// queue, a stalled block and a membership whose projected replay bound exceeds the log's entry cap, also
    /// where one of them stands as the reservation asks: the question reads none of them, and such a FILL
    /// writes its payload first.
    ///
    /// The call debits no work budget: its one try of the mutex and the plan's comparisons are a fixed allowance
    /// beside the work a caller's reservation is funded with.
    ///
    /// # Errors
    ///
    /// - `HistoryUnready` for a required log that never opened, and where the widest record for `extents`
    ///   extents would end at or past the reserved end, or the certified end plus the uncertified allowance,
    ///   below the capacity.
    /// - `HistoryFull` where that record would end at or past the tenure's bound or the capacity the log holds.
    pub(crate) fn admits_fill_record(&self, extents: u32) -> Result<(), FillReserveError> {
        if self.is_closed() || self.readiness.fill_refusal().is_some() {
            return Ok(());
        }
        self.with_suffix_counted(|log| log.admits_fill(extents as usize))
            .map_or(Ok(()), history)
    }

    /// After [`close`](Self::close), `closed_to_fills` returns `Closed` regardless of readiness. A `Bootstrapping`
    /// readiness refusal lets `admits_prepare` proceed to the suffix check.
    pub(crate) fn closed_to_fills(&self) -> Option<FillReserveError> {
        if self.is_closed() {
            return Some(FillReserveError::Closed);
        }
        match self.readiness.fill_refusal() {
            Some(closed @ (ReserveError::Closed | ReserveError::Withdrawn)) => Some(closed.into()),
            _ => None,
        }
    }

    /// What a PUT's first PREPARE reads of the tenure's suffix log, ahead of any claim of the storage and under
    /// one counted try of the `capture` mutex, in this order. First the one verdict of
    /// [`admits_fill_record`](Self::admits_fill_record) that no store step and no wait of the tenure clears: a
    /// widest record for `extents` extents that would end at or past the tenure's bound. A storage that is closed,
    /// or whose readiness refuses fills, is not asked for it, as there. The other verdicts refuse nothing here: a
    /// required log that never opened passes with its open, and the capacity the log holds and a reserved or
    /// certified end below it pass with a store step, so the room read next waits for each of them. Then the room
    /// for the records of `puts` PUTs, as [`suffix_admits`](Self::suffix_admits) reads it, which is the value
    /// returned: short as [`SuffixShort::Unopened`] under a required log that never opened and as
    /// [`SuffixShort::Room`] otherwise.
    /// A try that finds the mutex held or poisoned, and a storage in finalization, read no log: they refuse
    /// nothing and return `Ok(Ok(()))`. The answer reserves nothing, so the publication's append stays the guard.
    ///
    /// # Errors
    ///
    /// - `Closed` or `Withdrawn` from [`closed_to_fills`](Self::closed_to_fills), returned before the log is read.
    /// - `HistoryFull` where the widest record for `extents` extents would end at or past the tenure's bound.
    pub(crate) fn admits_prepare(
        &self,
        extents: u32,
        puts: u32,
    ) -> Result<Result<(), SuffixShort>, FillReserveError> {
        if let Some(closed) = self.closed_to_fills() {
            return Err(closed);
        }
        let asked = !self.is_closed() && self.readiness.fill_refusal().is_none();
        let ask = |log: &mut super::recovery::suffix::SuffixLog, attachment: Option<Attachment>| {
            if let Some((write, _)) = attachment {
                log.seals(write);
            }
            if asked {
                match log.admits_fill(extents as usize) {
                    Err(
                        SuffixRefusal::Closed
                        | SuffixRefusal::Capacity
                        | SuffixRefusal::Reserved
                        | SuffixRefusal::Uncertified,
                    ) => {}
                    verdict => history(verdict)?,
                }
            }
            Ok(room(log, puts))
        };
        // Only a shortage writes the log: the blocks it asks a step for.
        let read = self.suffix_under(Pool::capture_lock, ask, |answer| *answer != Ok(Ok(())));
        if matches!(read, Err(CaptureError::Unavailable)) {
            self.pool.count_lost_capture_try();
        }
        read.unwrap_or(Ok(Ok(())))
    }

    /// `with_suffix_attached` holds the `capture` mutex while it reads the storage's attachment and runs `f` over
    /// the suffix log and that attachment: the block-write verdict and the attached pair. The verdict is loaded
    /// once, with acquire, ahead of the pair's loads; the attachment reads `None` while the verdict does, and its
    /// pair reads `None` as in [`attached_pair`](Self::attached_pair).
    /// `with_suffix_attached` changes nothing of the log ahead of `f`. A closure that goes on to use an unused log
    /// sets its packer to the verdict ([`seals`](super::recovery::suffix::SuffixLog::seals)) behind its own test of
    /// the pair, so a closure that refuses for the pair leaves the log as it found it.
    /// When the closure receives a `Some` attachment, its reads of other attach words, such as
    /// [`admits_layout`](Self::admits_layout)'s read of the bound layout, observe values from the same publication.
    ///
    /// # Errors
    ///
    /// `with_suffix_attached` returns `CaptureError::Closed` when `live_pool()` returns `None` and propagates errors
    /// from `capture_lock()`.
    pub(crate) fn with_suffix_attached<T>(
        &self,
        f: impl FnOnce(&mut super::recovery::suffix::SuffixLog, Option<Attachment>) -> T,
    ) -> Result<T, CaptureError> {
        self.suffix_under(Pool::capture_lock, f, |_| true)
    }

    /// `changed` says of `f`'s result whether `f` can have moved a word that [`Pool::suffix_wake`] publishes. A log that never opened publishes behind each call, since no change of it has published yet.
    fn suffix_under<T>(
        &self,
        lock: impl FnOnce(&Pool) -> Result<MutexGuard<'_, Capture>, GateError>,
        f: impl FnOnce(&mut super::recovery::suffix::SuffixLog, Option<Attachment>) -> T,
        changed: impl FnOnce(&T) -> bool,
    ) -> Result<T, CaptureError> {
        let pool = self.live_pool().ok_or(CaptureError::Closed)?;
        #[cfg(test)]
        if let Some(act) = AHEAD_OF_SUFFIX_LOCK.with(std::cell::RefCell::take) {
            act(pool.journal_words());
        }
        #[cfg(test)]
        if let Some(left) = SUFFIX_BUSY.get().checked_sub(1) {
            SUFFIX_BUSY.set(left);
            return Err(CaptureError::Unavailable);
        }
        let mut capture = lock(pool)?;
        let attachment = pool.journal_words().attachment();
        let unopened = capture.suffix.layout().is_none();
        let result = f(&mut capture.suffix, attachment);
        if unopened && capture.suffix.layout().is_some() {
            self.readiness.opened();
        }
        if unopened || changed(&result) {
            pool.suffix_wake(&capture.suffix);
        } else {
            debug_assert!(
                pool.suffix_stands(&capture.suffix),
                "each change of the log publishes its words"
            );
        }
        Ok(result)
    }

    /// The tenure's suffix backlog under one try of the `capture` mutex, with the oldest pending block aged at a
    /// platform clock sample taken under that guard only while a block is pending; `None` during finalization, when
    /// the try finds the mutex held or poisoned, or while the suffix log's own admission is closed, before the log
    /// opens and after it closes. The storage's admission flag, which [`close`](Self::close) sets, is a separate
    /// cutoff: an open log keeps reporting after it. The try holds the mutex for the read, so a concurrent taker's own
    /// single try can find it held and retry on its next call. The read is the host report's own and takes the
    /// uncounted lock: producing a report's entry changes no counter of the owner's report, so a try here that finds
    /// the mutex held raises nothing of the pool's count of lost tries.
    pub(crate) fn suffix_backlog(&self) -> Option<super::recovery::suffix::SuffixBacklog> {
        let pool = self.live_pool()?;
        let capture = pool.capture_lock().ok()?;
        capture.suffix.backlog(|| self.platform.now_ticks())
    }

    /// `suffix_stamp` reads the published `log.ends_stamp()` with a relaxed atomic load and returns `0` during
    /// finalization.
    pub(crate) fn suffix_stamp(&self) -> u64 {
        self.live_pool().map_or(0, |pool| {
            let asks = u64::from(self.returns.asks.load(Ordering::Relaxed));
            pool.suffix_stamp.load(Ordering::Relaxed) ^ (asks << 63)
        })
    }

    pub(crate) fn asks_certified(&self) -> bool {
        self.is_live() && self.returns.asks.load(Ordering::Relaxed)
    }

    /// Returns `true` when the request reported by [`asks_certified`](Self::asks_certified) serves a claim.
    pub(crate) fn presses_certified(&self) -> bool {
        self.is_live() && self.returns.presses.load(Ordering::Relaxed)
    }

    /// Whether a retired slot awaits its return, so a claim refused for room may find that room behind the next
    /// certified end.
    pub fn awaits_certified(&self) -> bool {
        self.is_live() && self.returns.awaited.load(Ordering::Relaxed)
    }

    /// Stores whether a fill of the owner waits for room.
    pub(crate) fn fills_wait(&self, wait: bool) {
        self.returns.fills.store(wait, Ordering::Relaxed);
    }

    /// The last value [`fills_wait`](Self::fills_wait) stored.
    #[cfg(test)]
    pub(crate) fn told_fills_wait(&self) -> bool {
        self.returns.fills.load(Ordering::Relaxed)
    }

    /// Whether room came back to the pool since the last call that returned true; that call clears the word.
    pub(crate) fn take_room(&self) -> bool {
        self.live_pool().is_some_and(|pool| {
            let word = &pool.journal_words().returned;
            word.load(Ordering::Relaxed) && word.swap(false, Ordering::AcqRel)
        })
    }

    pub(crate) fn suffix_room(&self) -> u64 {
        self.live_pool().map_or(0, |pool| {
            u64::from(pool.journal_words().room.load(Ordering::Relaxed))
        })
    }

    pub(crate) fn room_spent(&self) -> bool {
        self.suffix_room() & 4 != 0
    }

    pub(crate) fn awaits_open(&self) -> bool {
        let stamp = self.suffix_room();
        let short = (stamp & 1 != 0).then(|| SuffixShort::of_stamp(stamp));
        short == Some(SuffixShort::Unopened) && !self.is_closed()
    }

    /// `None` denotes `CaptureError::Unavailable`. `Some(None)` covers both other capture errors and a log that
    /// returns `false` from `awaits_room()`. `Some(Some(stamp))` gives the room stamp when the log awaits room.
    pub(crate) fn suffix_short(&self) -> Option<Option<u64>> {
        if self.is_closed() {
            return Some(None);
        }
        #[cfg(test)]
        if ROOM_UNASKED.get() {
            return Some(None);
        }
        if self.suffix_room() & 1 == 0 {
            return Some(None);
        }
        match self.with_suffix_counted(|log| log.awaits_room().then(|| u64::from(log.room_stamp())))
        {
            Err(CaptureError::Unavailable) => None,
            short => Some(short.ok().flatten()),
        }
    }

    /// Whether the tenure's suffix log has room for the records of `puts` PUTs
    /// ([`SuffixLog::admits_puts`](super::recovery::suffix::SuffixLog::admits_puts)), read under one counted try of
    /// the capture mutex; `None` where the try finds the mutex held or poisoned and during finalization, when the
    /// room is unknown. A later change of the log can take the room behind this read, so a caller that admits by it
    /// still takes the log's own refusal at its record.
    pub(crate) fn suffix_admits(&self, puts: u32) -> Option<Result<(), SuffixShort>> {
        self.with_suffix_counted(|log| room(log, puts)).ok()
    }

    pub(crate) fn members(&self) -> usize {
        self.live_pool()
            .map_or(0, |pool| pool.eligible.load(Ordering::Relaxed))
    }
    pub(crate) fn most_members(&self, n_max: usize) -> usize {
        self.live_pool()
            .map_or(0, |pool| pool.records().len().min(n_max))
    }
    pub(crate) fn keep_side_list(&self, side: &mut SideList) -> Result<(), CaptureError> {
        let pool = self.live_pool().ok_or(CaptureError::Closed)?;
        pool.capture_lock_counted()?.keep_side(side);
        Ok(())
    }
    /// Ends pass `counter`, abandoned or complete, then calls `policy.finished()` so its triggers can start the next pass.
    ///
    /// # Errors
    ///
    /// Access reports `Unavailable`, `Poisoned` or `Closed`; pass checks report `Superseded` or `Idle`. On every error `policy` is unchanged.
    pub fn finish_capture(
        &self,
        policy: &mut super::recovery::CapturePolicy,
        counter: u32,
    ) -> Result<(), CaptureError> {
        self.end_capture(policy, counter).map(|_| ())
    }
    /// As [`finish_capture`](Self::finish_capture). Returns the suffix log's head at that end, and its `exit_reach`.
    pub(crate) fn end_capture(
        &self,
        policy: &mut super::recovery::CapturePolicy,
        counter: u32,
    ) -> Result<(u64, u64), CaptureError> {
        let pool = self.live_pool().ok_or(CaptureError::Closed)?;
        let mut capture = pool.capture_lock_counted()?;
        capture.check_counter(counter)?;
        capture.finish();
        pool.suffix_wake(&capture.suffix);
        let log = (capture.suffix.head(), capture.suffix.exit_reach());
        drop(capture);
        policy.finished();
        Ok(log)
    }
}
