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
//!   ledger, the capture membership count, the insertion clock at the last step a lane gave, the earliest
//!   deadline and, as the pool's kept run, the units of the longest `Held::Direct` extent a lane installed.
//!   A lane installs with the capture lock and the pool gate held by the caller, so a fold whose `turn` is `None`
//!   equals installing the same bindings one at a time in lane order.
//! - TAIL-BY-SESSION: at a load's last install tick, the fold receives the load's writer session and, once every
//!   lane is spliced, rotates the policy list so that its tail is the first linked slot at or above
//!   [`drawn_slot`] for that session, wrapping to slot zero. The rotation keeps the list's cyclic order, so the
//!   policy links equal the one-at-a-time install's rotated to the same tail. The search reads each slot's word at
//!   most once.
//! - ORDER-BY-PLACE: A warm load links a single-place volume's members in extent order. [`Tables::link_by_place`]
//!   finds the order in two passes over the records and one pass over the members: it writes each member's slot
//!   into the bucket of its extent's first unit, each bucket a power-of-two count of payload units, and then
//!   orders each bucket alone. One sort of every member reads two records at each compare, a cache miss each
//!   once the records pass the cache; the buckets read the records in slot order and leave each member a few
//!   compares from its place. Members whose slots already stand in extent order, as claims without a placement
//!   leave them, pay both passes, where that sort finds its input in order. The table takes four bytes a member,
//!   as that sort's would, beside four bytes a bucket, of at most 34 buckets or one for each [`BUCKET_MEMBERS`]
//!   members, and one word for each member of the fullest bucket.

use std::sync::MutexGuard;
use std::sync::atomic::{AtomicU64, Ordering};

use super::super::recovery::Capture;

use super::super::held::Held;
use super::super::owner::Pool;
use super::super::policy::{POLICY_NONE, PolicySlot};
use super::super::prefetch::{hint, hint_read};
use super::super::record::{RecordIdentity, admits};
use super::super::reserve::{RestoreRefusal, Restored};
use super::super::slot::Record;
use super::super::tables::SlotState;
use super::super::word::{self, INCARNATION, LINKED, MARKER, POLICY};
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
    /// The lane's insertion steps: the last it gave, or the clock it started from, and the last reserved for it.
    step: (u64, u64),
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
    /// The last insertion step the lane gave, or the clock it started from.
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

/// Members for each bucket of [`Tables::link_by_place`]: a bucket spans the least power-of-two count of payload
/// units that leaves at most one bucket for each `BUCKET_MEMBERS` members. Members whose extents fill the
/// payload evenly then stand 8 to 16 to a bucket, which a few compares order, and the buckets' ends take at most
/// half a byte a member.
const BUCKET_MEMBERS: u64 = 8;

/// The widest bucket, as a power of two of payload units: a first unit's place in such a bucket fits the upper
/// half of a word whose lower half holds the slot. A volume holds at most `2^37` payload units, so buckets of
/// that span are 34 at the most, the last among them.
const BUCKET_SPAN_BITS: u32 = 32;

/// Members ahead of a bucket's order whose records are hinted for the load of their locators.
const ORDER_AHEAD: usize = 64;

/// Members ahead of the one being linked whose record and `next` link are hinted for their stores.
const LINK_AHEAD: usize = 16;

/// The first unit of the extent `record`'s slot holds, or `u64::MAX` for a slot held as a sequence.
///
/// # Panics
///
/// When the locator names neither form, which only corruption of the control mapping produces; the caller holds
/// the gate, so the panic poisons it.
#[inline(always)]
fn first_unit(record: &Record) -> u64 {
    match Held::decode(record.locator()) {
        Some(Held::Direct(extent)) => extent.start_unit(),
        Some(Held::Sequence { .. }) => u64::MAX,
        None => panic!("a linked slot's locator names neither an extent nor a sequence"),
    }
}

/// The policy-linked slots with their first units, in slot order.
#[inline(always)]
fn placed(records: &[Record]) -> impl Iterator<Item = (u32, u64)> + '_ {
    (records.iter().enumerate())
        .filter(|(_, record)| word::checked(record.word()) & LINKED != 0)
        .map(|(slot, record)| (slot as u32, first_unit(record)))
}

/// Adds each member to the count of its bucket in `counts`. A bucket spans `2^shift` payload units, but for the
/// last, which takes each member whose first unit lies past the others, as a sequence's `u64::MAX` does.
fn count_by_bucket(records: &[Record], shift: u32, counts: &mut [u32]) {
    let last = counts.len() - 1;
    for (_, start) in placed(records) {
        counts[((start >> shift) as usize).min(last)] += 1;
    }
}

/// Writes each member's slot to the next place of its bucket in `members`. `ends` names each bucket's first
/// place at the call and its end at the return.
fn write_by_bucket(records: &[Record], shift: u32, ends: &mut [u32], members: &mut [u32]) {
    let last = ends.len() - 1;
    for (slot, start) in placed(records) {
        let end = &mut ends[((start >> shift) as usize).min(last)];
        members[*end as usize] = slot;
        *end += 1;
    }
}

/// Orders each bucket of `members`, which end at `ends`, by its members' first units. The first units of a
/// bucket but the last lie in one span, so its members are ordered as words that hold a first unit's place in
/// the span above the slot: a member's record is read once, for its word, and hinted [`ORDER_AHEAD`] members
/// ahead. The last bucket is ordered by the whole first unit, so the members stand in the order of one sort by
/// first unit whatever their locators hold.
fn order_buckets(records: &[Record], shift: u32, ends: &[u32], members: &mut [u32]) {
    let place = (1u64 << shift) - 1;
    let word = |slot: u32| ((first_unit(&records[slot as usize]) & place) << 32) | u64::from(slot);
    let (mut from, mut hinted, mut words) = (0, 0, Vec::new());
    for &end in &ends[..ends.len() - 1] {
        let end = end as usize;
        let reach = (end + ORDER_AHEAD).min(members.len());
        for &slot in &members[hinted..reach] {
            hint_read((&raw const records[slot as usize]).cast());
        }
        hinted = reach;
        let bucket = &mut members[from..end];
        from = end;
        if bucket.len() > 1 {
            words.clear();
            words.extend(bucket.iter().map(|&slot| word(slot)));
            words.sort_unstable();
            for (member, &word) in bucket.iter_mut().zip(&words) {
                *member = word as u32;
            }
        }
    }
    members[from..].sort_unstable_by_key(|&slot| first_unit(&records[slot as usize]));
}

/// The `count` policy-linked slots of `records` in the order of their first units, as one sort by first unit
/// leaves them: the slots held as sequences stand last, in any order among themselves. `units`, the volume's
/// payload units, sizes the buckets alone: a first unit at or past it still takes its place in the order.
///
/// # Panics
///
/// When the policy-linked slots are not `count`, or [`first_unit`] panics.
fn by_place(records: &[Record], units: u64, count: u32) -> Vec<u32> {
    let mut shift = 0;
    while shift < BUCKET_SPAN_BITS && units >> shift >= u64::from(count) / BUCKET_MEMBERS {
        shift += 1;
    }
    let mut ends = vec![0u32; (units >> shift) as usize + 2];
    count_by_bucket(records, shift, &mut ends);
    let mut total = 0;
    for end in &mut ends {
        (*end, total) = (total, total + *end);
    }
    assert_eq!(total, count, "the linked slots are the domain's members");
    let mut members = vec![0u32; count as usize];
    write_by_bucket(records, shift, &mut ends, &mut members);
    order_buckets(records, shift, &ends, &mut members);
    members
}

impl<'t> Tables<'t> {
    /// Splits the slot tables into lanes of `len` slots, a value of [`lane_len`] or, for one lane, the slot count, each with `reserve[k]` insertion
    /// steps from the pool's clock reserved in lane order. The lanes borrow the capture guard, which serializes the
    /// membership words the lanes and the fold write, so the lock stays held while any lane lives.
    ///
    /// # Panics
    ///
    /// When a lane other than the last ends off a multiple of 64 slots, a lane past the
    /// slots has a nonzero reservation, or the steps pass `u64::MAX`; the caller preflights the last two.
    pub(in crate::storage) fn lanes<'l>(
        &'l mut self,
        live: &Pool,
        _capture: &'l MutexGuard<'_, Capture>,
        len: usize,
        reserve: &'l [u64],
    ) -> impl Iterator<Item = Lane<'l>> + 'l {
        let slots = self.records.len();
        let mut step = live.insert_step.load(Ordering::Relaxed);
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
            let last = step
                .checked_add(steps)
                .expect("the caller preflights the insertion clock");
            let shared = start.min(slots)..end;
            let lane = Lane {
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
                step: (step, last),
                folded: Folded {
                    installed: 0,
                    rows: 0,
                    longest: 0,
                    emptied: (None, Vec::new()),
                    head: POLICY_NONE,
                    tail: POLICY_NONE,
                    earliest: u32::MAX,
                    last: step,
                },
            };
            step = last;
            lane
        })
    }

    /// Folds the lanes' pending effects into the tables, in lane order, consuming each, and returns whether the earliest deadline
    /// lowered, which the caller publishes. `turn` holds the writer session at a load's last install tick and `None`
    /// at every earlier fold (TAIL-BY-SESSION).
    pub(in crate::storage) fn fold_lanes(
        &mut self,
        live: &Pool,
        _capture: &MutexGuard<'_, Capture>,
        folds: impl IntoIterator<Item = Folded>,
        turn: Option<u64>,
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
        if let Some(writer) = turn.filter(|_| self.domain.head != self.domain.tail) {
            if self.places() != 0 {
                self.link_by_place();
            } else {
                let drawn = drawn_slot(writer, slots);
                let linked = |&slot: &usize| word::checked(self.records[slot].word()) & LINKED != 0;
                if let Some(member) = (drawn..slots).chain(0..drawn).find(linked) {
                    self.cut_at(member as u32);
                }
            }
        }
        live.insert_step.store(clock, Ordering::Relaxed);
        live.eligible.fetch_add(installed, Ordering::Relaxed);
        live.member_rows.fetch_add(rows, Ordering::Relaxed);
        live.telemetry().keep_run(self, u64::from(longest));
        if installed > 0 {
            live.place.rebuild();
        }
        installed > 0 && self.state.note_deadline(earliest)
    }

    /// Links the domain's members in the order of their extents' first units, the tail at the first member at or
    /// after the allocator's cursor and the members held as sequences behind every extent (ORDER-BY-PLACE).
    ///
    /// # Panics
    ///
    /// As [`by_place`] over the domain's members.
    fn link_by_place(&mut self) {
        let units = self.extents().payload_units();
        let records = self.records;
        let members = by_place(records, units, self.domain.members);
        let start = |slot: u32| first_unit(&records[slot as usize]);
        let cursor = self.extent_root.cursor();
        let oldest = members.partition_point(|&slot| start(slot) < cursor) % members.len();
        let (low, high) = members.split_at(oldest);
        let from_tail = || high.iter().chain(low).copied();
        let (mut order, mut ahead) = (from_tail().peekable(), from_tail().skip(LINK_AHEAD));
        let mut older = POLICY_NONE;
        while let Some(slot) = order.next() {
            if let Some(ahead) = ahead.next() {
                hint((&raw const records[ahead as usize]).cast());
                hint((&raw const self.policy_next[ahead as usize]).cast());
            }
            let newer = order.peek().copied().unwrap_or(POLICY_NONE);
            self.policy_next[slot as usize] = older;
            records[slot as usize].set_prev(newer);
            older = slot;
        }
        (self.domain.tail, self.domain.head) = (high[0], older);
        self.domain.hand = POLICY_NONE;
    }

    /// Rotates the domain's list so that `member` is its tail and `member`'s tail-side neighbour its head, which
    /// joins the old head and the old tail. A `member` that is the tail stays.
    fn cut_at(&mut self, member: u32) {
        let (head, tail) = (self.domain.head, self.domain.tail);
        let below = self.policy_next[member as usize];
        if below == POLICY_NONE {
            return;
        }
        self.records[head as usize].set_prev(tail);
        self.policy_next[tail as usize] = head;
        self.policy_next[member as usize] = POLICY_NONE;
        self.records[below as usize].set_prev(POLICY_NONE);
        (self.domain.tail, self.domain.head) = (member, below);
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
    /// facts and the lane's next insertion step, joins the lane's policy sublist and becomes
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
    /// lane's steps are spent, the slot is policy-linked, its insertion step is nonzero, or its word changes under the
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
            self.step.0 < self.step.1,
            "a lane installs within its reserved steps: step {} of last {}",
            self.step.0,
            self.step.1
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
        self.step.0 += 1;
        self.steps[local].store(self.step.0, Ordering::Relaxed);
        let folded = &mut self.folded;
        folded.earliest = folded.earliest.min(restored.expires_at_s);
        if folded.head == POLICY_NONE {
            folded.tail = slot as u32;
        } else {
            self.records[folded.head as usize - self.start].set_prev(slot as u32);
        }
        self.next[local] = folded.head;
        folded.head = slot as u32;
        let installed =
            u64::from(id.incarnation()) | SlotState::Resident.bits() | MARKER | word::REF | LINKED;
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
    pub(crate) fn done(mut self) -> Folded {
        self.folded.last = self.step.0;
        self.folded
    }
}

#[cfg(test)]
#[path = "lanes_tests.rs"]
mod tests;
