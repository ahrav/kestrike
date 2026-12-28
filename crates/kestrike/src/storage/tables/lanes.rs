//! Range-split installs of restored bindings: one pool-gate hold splits the slot tables into lanes of disjoint,
//! aligned slot ranges, each lane installs its bindings with no write outside its range, and the holder then folds
//! the lanes' shared effects into the tables before it releases the gate.
//!
//! Invariants owned by this module:
//!
//! - DISJOINT-LANES: lane boundaries are multiples of 64 slots, so each lane's tails, keys, portable pairs, policy
//!   links and level-0 free words are `&mut` slices no other lane holds; each lane also borrows only its own range of
//!   the records and the atomic per-slot words, and refuses a slot outside its range by panic before a write.
//! - CHECK-BEFORE-WRITE: a binding writes nothing unless the writer's session admits its record, its slot is free and
//!   its incarnation lies above the one the slot's `Free` word last issued, so a refusal leaves the tables as the
//!   lane found them.
//! - FOLD-ONCE: [`Tables::fold_lanes`] applies every effect a lane leaves pending exactly once: the summary bits of
//!   each level-0 word a lane emptied, the lane's policy sublist spliced at the domain head in lane order, the slot
//!   ledger, the capture membership count, the insertion clock at the greatest step a lane gave, the earliest
//!   deadline and, as the pool's kept run, the units of the longest `Held::Direct` extent a lane installed.
//!   A lane installs with the capture lock and the pool gate held by the caller, so a fold whose `turn` is `None`
//!   equals installing the same bindings one at a time in lane order, each at the step its age class takes.
//! - LOAD-ORDER: a binding of age class `c` takes the insertion step `base + 1 + c * width` of the load's [`Ages`].
//!   At a load's last install tick the fold links every member in ascending step, in ascending slot order among
//!   equal steps, puts the hand on the first linked slot at or above the turn's start slot, wrapping to slot zero,
//!   and raises the insertion clock to `base + 128 * width`.

use std::sync::MutexGuard;
use std::sync::atomic::{AtomicU64, Ordering};

use super::super::recovery::{AGE_CLASSES, Capture};

use super::super::held::Held;
use super::super::owner::Pool;
use super::super::policy::{POLICY_NONE, PolicySlot};
use super::super::record::{RecordIdentity, admits};
use super::super::reserve::{RestoreRefusal, Restored};
use super::super::slot::Record;
use super::super::tables::SlotState;
use super::super::word::{self, INCARNATION, LINKED, MARKER, POLICY, VISITED};
use super::Tables;

/// One lane's share of the slot tables for slots `[start, end)`.
pub(crate) struct Lane<'t> {
    start: usize,
    end: usize,
    records: &'t [Record],
    tails: &'t mut [u16],
    keys: &'t mut [[u8; 32]],
    deadlines: &'t mut [u64],
    lifetimes: &'t mut [u32],
    next: &'t mut [u32],
    free: &'t mut [u64],
    generations: &'t [AtomicU64],
    versions: &'t [AtomicU64],
    steps: &'t [AtomicU64],
    left: u64,
    ages: Ages,
    folded: Folded,
}

/// What a lane leaves for [`Tables::fold_lanes`].
#[derive(Debug)]
pub(crate) struct Folded {
    pub(crate) installed: usize,
    /// The extent rows of the installed bindings.
    rows: u64,
    /// The lane records the longest installed `Held::Direct` extent in units, or zero if none qualify.
    longest: u32,
    /// The level-0 free words the lane emptied, the first inline, so a lane of one binding allocates nothing.
    emptied: (Option<usize>, Vec<usize>),
    /// The lane's policy sublist, newest first.
    head: u32,
    tail: u32,
    earliest: u32,
    /// The greatest insertion step the lane gave, or zero.
    last: u64,
}

/// The slot index where [`Tables::fold_lanes`] starts its search for the list's tail: `slots` scaled by bits 32 to
/// 63 of `writer * floor(2^64 / φ)`, where φ is the golden ratio. For positive `slots`, the result lies in
/// `0..slots`.
fn drawn_slot(writer: u64, slots: usize) -> usize {
    let fraction = writer.wrapping_mul(0x9E37_79B9_7F4A_7C15) >> 32;
    ((fraction * slots as u64) >> 32) as usize
}

/// The lane length for `slots` slots over `lanes` lanes: a multiple of 64.
pub(crate) fn lane_len(slots: usize, lanes: usize) -> usize {
    slots.div_ceil(lanes.max(1)).div_ceil(64).max(1) * 64
}

/// At a load's last install tick, [`Tables::fold_lanes`] puts the hand on the first linked slot at or above
/// `min(hand, slots)` when the load's checkpoint supplies a hand, and at or above [`drawn_slot`] for `writer`
/// otherwise.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) struct Turn {
    pub(crate) writer: u64,
    pub(crate) hand: Option<u32>,
    pub(crate) ages: Ages,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) struct Ages {
    base: u64,
    width: u64,
}

impl Ages {
    pub(crate) fn over(base: u64, members: u64) -> Option<Self> {
        let width = members.div_ceil(AGE_CLASSES).max(1);
        let end = AGE_CLASSES.checked_mul(width)?;
        base.checked_add(end).map(|_| Self { base, width })
    }

    fn step(self, class: u8) -> u64 {
        self.base + 1 + u64::from(class).min(AGE_CLASSES - 1) * self.width
    }

    fn class(self, step: u64) -> usize {
        (step.saturating_sub(self.base + 1) / self.width).min(AGE_CLASSES - 1) as usize
    }

    pub(crate) fn end(self) -> u64 {
        self.base + AGE_CLASSES * self.width
    }
}

impl<'t> Tables<'t> {
    /// Splits the slot tables into lanes of `len` slots, a value of [`lane_len`] or, for one lane, the slot count, each with `reserve[k]` installs
    /// at the steps of `ages`. The lanes borrow the capture guard, which serializes the
    /// membership words the lanes and the fold write, so the lock stays held while any lane lives.
    ///
    /// # Panics
    ///
    /// When a lane other than the last ends off a multiple of 64 slots, or a lane past the
    /// slots has a nonzero reservation; the caller preflights the latter.
    pub(in crate::storage) fn lanes<'l>(
        &'l mut self,
        _live: &Pool,
        _capture: &'l MutexGuard<'_, Capture>,
        len: usize,
        (reserve, ages): (&'l [u64], Ages),
    ) -> impl Iterator<Item = Lane<'l>> + 'l {
        let slots = self.records.len();
        let leaves = slots.div_ceil(64).max(1);
        let (mut tails, mut keys, mut deadlines) =
            (&mut *self.tails, &mut *self.keys, &mut *self.deadlines);
        let (mut lifetimes, mut next) = (&mut *self.lifetimes, &mut *self.policy_next);
        let mut free = &mut self.free_slots[..leaves];
        let (records, generations, versions, steps_of) =
            (self.records, self.generations, self.versions, self.steps);
        reserve.iter().enumerate().map(move |(k, &steps)| {
            let (start, end) = (k * len, ((k + 1) * len).min(slots));
            assert!(
                start < end || steps == 0,
                "a lane past the slots: lane {k} at {start}..{end} of {slots} with {steps} steps"
            );
            let n = end.saturating_sub(start);
            let words = match end == slots {
                true => free.len(),
                false => {
                    assert!(
                        n.is_multiple_of(64),
                        "a lane boundary off the 64-slot alignment: {n} slots"
                    );
                    n / 64
                }
            };
            let shared = start.min(slots)..end;
            Lane {
                start,
                end,
                records: &records[shared.clone()],
                tails: cut(&mut tails, n),
                keys: cut(&mut keys, n),
                deadlines: cut(&mut deadlines, n),
                lifetimes: cut(&mut lifetimes, n),
                next: cut(&mut next, n),
                free: cut(&mut free, words),
                generations: &generations[shared.clone()],
                versions: &versions[shared.clone()],
                steps: &steps_of[shared],
                left: steps,
                ages,
                folded: Folded {
                    installed: 0,
                    rows: 0,
                    longest: 0,
                    emptied: (None, Vec::new()),
                    head: POLICY_NONE,
                    tail: POLICY_NONE,
                    earliest: u32::MAX,
                    last: 0,
                },
            }
        })
    }

    /// Folds the lanes' pending effects into the tables, in lane order, consuming each, and returns whether the earliest deadline
    /// lowered, which the caller publishes. `turn` is `Some` at the load's last install tick and `None` at every
    /// earlier fold.
    pub(in crate::storage) fn fold_lanes(
        &mut self,
        live: &Pool,
        _capture: &MutexGuard<'_, Capture>,
        folds: impl IntoIterator<Item = Folded>,
        turn: Option<Turn>,
    ) -> bool {
        let slots = self.records.len();
        let mut free = super::super::free::FreeSlots::attach(self.free_slots, slots);
        let (mut installed, mut rows, mut earliest, mut clock) =
            (0, 0, u32::MAX, live.insert_step.load(Ordering::Relaxed));
        let mut longest = 0;
        for fold in folds {
            for &emptied in fold.emptied.0.iter().chain(&fold.emptied.1) {
                free.emptied(emptied);
            }
            if fold.installed > 0 {
                let head = self.domain.head;
                self.policy_next[fold.tail as usize] = head;
                if head == POLICY_NONE {
                    self.domain.tail = fold.tail;
                } else {
                    self.records[head as usize].set_prev(fold.tail);
                }
                self.domain.head = fold.head;
                self.domain.members += fold.installed as u32;
            }
            installed += fold.installed;
            rows += fold.rows;
            longest = longest.max(fold.longest);
            earliest = earliest.min(fold.earliest);
            clock = clock.max(fold.last);
        }
        self.state.ledger.free -= installed;
        self.state.ledger.resident += installed;
        if let Some(turn) = turn.filter(|_| self.domain.members > 0) {
            let from = match turn.hand {
                Some(hand) => (hand as usize).min(slots),
                None => drawn_slot(turn.writer, slots),
            };
            self.link_by_class(from, turn.ages);
            clock = clock.max(turn.ages.end());
        }
        live.insert_step.store(clock, Ordering::Relaxed);
        live.eligible.fetch_add(installed, Ordering::Relaxed);
        live.member_rows.fetch_add(rows, Ordering::Relaxed);
        live.telemetry().keep_run(self, u64::from(longest));
        installed > 0 && self.state.note_deadline(earliest)
    }

    fn link_by_class(&mut self, from: usize, ages: Ages) {
        let mut chains = [(POLICY_NONE, POLICY_NONE); AGE_CLASSES as usize];
        let (mut lowest, mut above) = (POLICY_NONE, POLICY_NONE);
        for slot in 0..self.records.len() {
            if word::checked(self.records[slot].word()) & LINKED == 0 {
                continue;
            }
            let (oldest, newest) =
                &mut chains[ages.class(self.steps[slot].load(Ordering::Relaxed))];
            self.policy_next[slot] = *newest;
            match *newest {
                POLICY_NONE => *oldest = slot as u32,
                older => self.records[older as usize].set_prev(slot as u32),
            }
            *newest = slot as u32;
            if lowest == POLICY_NONE {
                lowest = slot as u32;
            }
            if above == POLICY_NONE && slot >= from {
                above = slot as u32;
            }
        }
        let (mut tail, mut head) = (POLICY_NONE, POLICY_NONE);
        for (oldest, newest) in chains {
            if oldest == POLICY_NONE {
                continue;
            }
            self.policy_next[oldest as usize] = head;
            match head {
                POLICY_NONE => tail = oldest,
                older => self.records[older as usize].set_prev(oldest),
            }
            head = newest;
        }
        if head != POLICY_NONE {
            self.records[head as usize].set_prev(POLICY_NONE);
        }
        (self.domain.tail, self.domain.head) = (tail, head);
        let hand = match above {
            POLICY_NONE => lowest,
            slot => slot,
        };
        (self.domain.hand, self.domain.swept) = (hand, false);
    }
}

/// The first `n` elements of `rest`, which keeps the others.
fn cut<'s, T>(rest: &mut &'s mut [T], n: usize) -> &'s mut [T] {
    let (first, others) = std::mem::take(rest).split_at_mut(n);
    *rest = others;
    first
}

impl Lane<'_> {
    /// Installs `restored` for writer session `writer` within this lane: the slot leaves the free set, takes the restored
    /// facts and the insertion step of its age class, joins the lane's policy sublist and becomes
    /// `incarnation | Resident | LINKED | MARKER | 1 REF`.
    ///
    /// # Errors
    ///
    /// `Session` when [`admits`] refuses the record and `NotFree` for a slot outside the free set or an incarnation at
    /// or below the last issued; each leaves the lane unchanged.
    ///
    /// # Panics
    ///
    /// When the slot lies outside the lane, a free slot's word carries a flag, a state, a count or a reserved bit, the
    /// lane's reservation is spent, the slot is policy-linked, its insertion step is nonzero, or its word changes under the
    /// gate: each is an invariant violation, and the caller's hold fails closed.
    #[inline(always)]
    pub(crate) fn install(
        &mut self,
        restored: &Restored,
        writer: u64,
    ) -> Result<(), RestoreRefusal> {
        let named = RecordIdentity {
            key: restored.key,
            allocation: restored.id.record_tag(),
            session: restored.session,
            version: restored.version,
        };
        if !admits(&named, &named, writer) {
            return Err(RestoreRefusal::Session);
        }
        let id = restored.id;
        let slot = id.slot_index();
        assert!(
            (self.start..self.end).contains(&slot),
            "a restored binding outside its lane: slot {slot}, lane {}..{}",
            self.start,
            self.end
        );
        let local = slot - self.start;
        if self.free[local / 64] >> (local % 64) & 1 == 0 {
            return Err(RestoreRefusal::NotFree);
        }
        let record = &self.records[local];
        let free = record.ident.load(Ordering::Relaxed);
        assert!(
            free & !INCARNATION == 0,
            "a free slot's word carries a flag, a state, a count or a reserved bit"
        );
        if id.incarnation() <= word::incarnation(free) {
            return Err(RestoreRefusal::NotFree);
        }
        assert!(
            self.left > 0,
            "a lane installs within its reservation: slot {slot}"
        );
        assert!(
            word::checked(record.word()) & POLICY == 0
                && record.prev() == POLICY_NONE
                && self.next[local] == POLICY_NONE,
            "a resident slot linked twice or linked with stale state"
        );
        let word = &mut self.free[local / 64];
        *word &= !(1 << (local % 64));
        if *word == 0 {
            let (first, rest) = &mut self.folded.emptied;
            let emptied = self.start / 64 + local / 64;
            match first {
                None => *first = Some(emptied),
                Some(_) => rest.push(emptied),
            }
        }
        record.set_locator(restored.locator);
        record.set_fingerprint(restored.fingerprint);
        record.set_expires_at_s(restored.expires_at_s);
        self.tails[local] = restored.tail;
        self.generations[local].store(restored.session, Ordering::Relaxed);
        self.versions[local].store(restored.version, Ordering::Relaxed);
        assert_eq!(
            self.steps[local].load(Ordering::Relaxed),
            0,
            "binding requires an ineligible slot"
        );
        self.keys[local] = restored.key;
        self.deadlines[local] = restored.expiry.deadline_ns;
        self.lifetimes[local] = restored.expiry.lifetime_ms;
        self.left -= 1;
        let step = self.ages.step(restored.class);
        self.steps[local].store(step, Ordering::Relaxed);
        let folded = &mut self.folded;
        folded.last = folded.last.max(step);
        folded.earliest = folded.earliest.min(restored.expires_at_s);
        if folded.head == POLICY_NONE {
            folded.tail = slot as u32;
        } else {
            self.records[folded.head as usize - self.start].set_prev(slot as u32);
        }
        self.next[local] = folded.head;
        folded.head = slot as u32;
        let mark = if restored.visited { VISITED } else { 0 };
        let resident = SlotState::Resident.bits() | MARKER | word::REF | LINKED;
        let installed = u64::from(id.incarnation()) | resident | mark;
        // The exchange is the release a reader's acquire validation of the slot pairs with, so every fact written above
        // is visible to a reader holding this incarnation's right.
        let exchanged =
            record
                .ident
                .compare_exchange(free, installed, Ordering::Release, Ordering::Relaxed);
        assert!(
            exchanged.is_ok(),
            "a free slot's word changed under the pool gate"
        );
        folded.installed += 1;
        let held = match Held::decode(restored.locator) {
            Some(held) => held,
            None => panic!("a restored binding's locator names neither an extent nor a sequence"),
        };
        folded.rows += held.extents();
        if let Held::Direct(extent) = held {
            folded.longest = folded.longest.max(extent.len_units());
        }
        Ok(())
    }

    /// The lane's pending effects, for [`Tables::fold_lanes`].
    pub(crate) fn done(self) -> Folded {
        self.folded
    }
}

#[cfg(test)]
#[path = "lanes_tests.rs"]
mod tests;
