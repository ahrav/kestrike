use std::sync::atomic::{AtomicU64, Ordering};
use std::sync::{Mutex, MutexGuard, OnceLock, PoisonError};

use super::allocation::AllocationId;
use super::budget::{WorkBudget, WorkKind};
use super::extent::{ExtentLocator, ExtentRefusal, HeldPhase, LOCATOR_START_LIMIT};
use super::kept::{KEPT_MAX, KeptBytes, kept_len};
use super::layout::IO_UNIT;
use super::os::Platform;
use super::owner::{Pool, Storage};
use super::record::{
    Crc32c, ExpectedHeader, ExtentPosition, HeaderMismatch, RecordConfig, RecordIdentity,
    RecordLayout, ValidRecordConfig, put_chunk_crc, seal_header, verify_header,
};
use super::recovery::delta::Identity;
use super::recovery::held::Live;
use super::reserve::{ReserveError, RestoreRefusal, claim_refusal, give_back, take_failed};
use super::tables::{Tables, release_extent};
use super::word::WRITE_FAILED;

pub(crate) const TAIL_ROWS: u8 = 64;

/// A member's extent holds up to 15 full record units; its row on the shared tail page holds the remaining bytes.
pub(crate) const MEMBER_UNITS: u32 = 15;

pub(crate) const ROW_BYTES: KeptBytes = KeptBytes::of(KEPT_MAX);

/// Returns the compact layout and the whole units of a record of these lengths that can stand as a member of a shared tail page.
pub(crate) fn shares_tail(
    record: &ValidRecordConfig,
    (metadata_len, body_len): (u32, u32),
) -> Option<(RecordLayout, u32)> {
    let layout = record.compact_layout(metadata_len, body_len)?;
    let units = u32::try_from(layout.record_units()).ok()?;
    kept_len(layout.record_len(), units, ROW_BYTES)?;
    let chunk_units = layout.chunk_len() / IO_UNIT as u32;
    let fits = units - 1 <= MEMBER_UNITS && chunk_units <= u32::from(u16::MAX);
    fits.then_some((layout, units - 1))
}

/// A member's tail field is [`IO_UNIT`] above the `len` bytes its row holds.
pub(crate) fn member_tail(len: u8) -> u16 {
    IO_UNIT as u16 + u16::from(len)
}

/// Returns `None` for the tail field of a record that has no row.
pub(crate) fn tail_len(tail: u16) -> Option<u8> {
    let len = usize::from(tail).checked_sub(IO_UNIT)?;
    (1..=KEPT_MAX).contains(&len).then_some(len as u8)
}

/// The payload unit of a tail page.
#[derive(Debug, Clone, Copy, PartialEq, Eq, PartialOrd, Ord)]
pub(crate) struct TailPlace(u64);

impl TailPlace {
    pub(crate) fn new(unit: u64) -> Option<Self> {
        (1..LOCATOR_START_LIMIT)
            .contains(&unit)
            .then_some(Self(unit))
    }

    pub(crate) fn unit(self) -> u64 {
        self.0
    }

    pub(super) fn locator(self) -> ExtentLocator {
        ExtentLocator::new(self.0, 1).expect("a tail unit lies below the locator's start limit")
    }
}

const SET: u64 = 1 << 40;
const MEMBER: u64 = 1 << 41;
const PENDING: u64 = 1 << 42;
const ANSWERS: u64 = 1 << 43;
const LOST: u64 = 1 << 44;
const LISTED: u64 = 1 << 45;
const _: () = assert!(LOCATOR_START_LIMIT <= SET);

/// One word a slot, which names the tail unit the slot's object joined.
#[derive(Clone, Copy)]
pub(crate) struct TailPlaces<'a>(pub(super) &'a [AtomicU64]);

impl TailPlaces<'_> {
    pub(crate) fn is_empty(&self) -> bool {
        self.0.is_empty()
    }

    /// The caller holds a right on the slot's object or the pool gate.
    #[inline(always)]
    pub(crate) fn get(&self, slot: usize) -> Option<TailPlace> {
        place(self.0.get(slot)?.load(Ordering::Relaxed))
    }

    #[inline(always)]
    pub(super) fn ends_apart(&self, slot: usize) -> bool {
        let word = self.0.get(slot);
        word.is_some_and(|word| word.load(Ordering::Relaxed) & MEMBER != 0)
    }

    pub(super) fn begin(&self, slot: usize) {
        self.0[slot].store(MEMBER, Ordering::Relaxed);
    }

    /// The caller owns `id`'s filling slot, or installs the slot under the pool gate.
    ///
    /// # Panics
    ///
    /// When the slot has a tail unit already or lies past the table.
    pub(crate) fn join(&self, id: AllocationId, place: TailPlace) {
        let word = &self.0[id.slot().0];
        let begun = word.load(Ordering::Relaxed);
        assert_eq!(begun & !MEMBER, 0, "a slot joins one tail page");
        word.store(begun | SET | place.0, Ordering::Relaxed);
    }

    pub(super) fn answer(&self, slot: usize) {
        self.0[slot].fetch_or(ANSWERS | LISTED, Ordering::Relaxed);
    }

    pub(super) fn is_listed(&self, slot: usize) -> bool {
        (self.0.get(slot)).is_some_and(|word| word.load(Ordering::Relaxed) & LISTED != 0)
    }

    pub(super) fn unlist(&self, slot: usize) {
        self.0[slot].fetch_and(!LISTED, Ordering::Relaxed);
    }

    pub(super) fn end_row(&self, slot: usize, place: TailPlace, landed: bool) {
        let word = self.0[slot].load(Ordering::Relaxed);
        if word & !(MEMBER | LISTED) == SET | ANSWERS | place.0 {
            let lost = if landed { 0 } else { LOST };
            self.0[slot].store(word & !(ANSWERS | LISTED) | lost, Ordering::Relaxed);
        }
    }

    pub(super) fn is_lost(&self, slot: usize) -> bool {
        (self.0.get(slot)).is_some_and(|word| word.load(Ordering::Relaxed) & LOST != 0)
    }

    pub(super) fn is_answering(&self, slot: usize) -> bool {
        (self.0.get(slot)).is_some_and(|word| word.load(Ordering::Relaxed) & ANSWERS != 0)
    }

    pub(super) fn pend(&self, slot: usize) {
        let word = self.0[slot].load(Ordering::Relaxed);
        self.0[slot].store(word & !ANSWERS | PENDING, Ordering::Relaxed);
    }

    pub(super) fn pends(&self, slot: usize) -> bool {
        (self.0.get(slot)).is_some_and(|word| word.load(Ordering::Relaxed) & PENDING != 0)
    }

    pub(super) fn unpend(&self, slot: usize) -> bool {
        self.pends(slot) && self.0[slot].fetch_and(!PENDING, Ordering::Relaxed) != 0
    }

    /// The caller holds the pool gate and returns the slot's extent in the same hold.
    #[inline(always)]
    pub(super) fn take(&self, slot: usize) -> Option<TailPlace> {
        let word = self.0.get(slot)?;
        let held = word.load(Ordering::Relaxed);
        if held != 0 {
            word.store(0, Ordering::Relaxed);
        }
        place(held)
    }
}

#[inline(always)]
fn place(word: u64) -> Option<TailPlace> {
    (word & SET != 0).then_some(TailPlace(word & (SET - 1)))
}

const HOLDS: u64 = 0x7F;
/// Each unit's byte stores the `OMITTED` flag in its high bit.
const OMITTED: u64 = 0x80;
const EACH_OMITTED: u64 = OMITTED * (u64::MAX / 0xFF);
const HEAD: usize = 2;
const CONFIRMED: u64 = 1 << 63;
const FORMED: u64 = 1 << 62;
const WRITES: u64 = 1 << 61;
const UNITS: u64 = size_of::<u64>() as u64;
const LINE_WORDS: usize = 8;
const _: () = assert!((TAIL_ROWS as u64) < HOLDS);

/// The returned size includes [`HEAD`] header words and enough whole words for one byte per unit up to
/// `min(payload_units, 64 * slots)`.
pub(super) fn unit_words(payload_units: u64, slots: usize) -> Option<usize> {
    let bound = payload_units.min((slots as u64).checked_mul(64)?);
    usize::try_from(bound.div_ceil(UNITS))
        .ok()?
        .checked_add(HEAD)
}

#[derive(Clone, Copy)]
pub(crate) struct TailUnits<'a>(pub(super) &'a [AtomicU64]);

impl TailUnits<'_> {
    #[inline(always)]
    fn shared(&self) -> bool {
        !self.0.is_empty()
    }

    pub(crate) fn bound(&self) -> u64 {
        self.0.len().saturating_sub(HEAD) as u64 * UNITS
    }

    fn word(&self, place: TailPlace) -> (&AtomicU64, u64) {
        let word = &self.0[HEAD + (place.0 / UNITS) as usize];
        (word, place.0 % UNITS * 8)
    }

    fn byte(&self, place: TailPlace) -> u64 {
        let (word, shift) = self.word(place);
        word.load(Ordering::Relaxed) >> shift & 0xFF
    }

    fn put(&self, place: TailPlace, byte: u64) {
        let (word, shift) = self.word(place);
        let others = word.load(Ordering::Relaxed) & !(0xFF << shift);
        word.store(others | byte << shift, Ordering::Relaxed);
    }

    fn marked(&self) -> u64 {
        self.0[0].load(Ordering::Relaxed)
    }

    fn cursor(&self) -> u64 {
        self.0[1].load(Ordering::Relaxed)
    }

    fn confirmed(&self) -> bool {
        self.cursor() & CONFIRMED != 0
    }

    /// Whether the shard record names a checkpoint in the form that states places: the loaded one, or one that this
    /// tenure published. A build that reads no such form refuses that checkpoint and holds. Over an earlier form it
    /// takes a journal record with a place for damage and can drop the checkpoint.
    #[inline(always)]
    pub(super) fn joins(&self) -> bool {
        self.writes() && self.cursor() & (CONFIRMED | FORMED) != 0
    }

    #[inline(always)]
    pub(super) fn writes(&self) -> bool {
        self.shared() && self.cursor() & WRITES != 0
    }

    pub(super) fn permit(&self) {
        if self.shared() {
            self.0[1].fetch_or(WRITES, Ordering::Relaxed);
        }
    }

    pub(crate) fn formed(&self) {
        if self.shared() {
            self.0[1].fetch_or(FORMED, Ordering::Relaxed);
        }
    }

    #[inline(always)]
    pub(super) fn owed(&self) -> u64 {
        match self.shared() && self.confirmed() {
            true => self.marked(),
            false => 0,
        }
    }

    fn open(&self, place: TailPlace, holds: u8) {
        assert_eq!(self.byte(place), 0, "a free unit with a tail page's holds");
        self.put(place, u64::from(holds));
    }

    fn leave(&self, place: TailPlace, holds: u8) -> bool {
        let byte = self.byte(place);
        let left = (byte & HOLDS)
            .checked_sub(u64::from(holds))
            .expect("a tail unit counts every hold that leaves it");
        let marked = byte & OMITTED != 0;
        let returns = left == 0 && (!marked || self.confirmed());
        self.put(place, left | byte & OMITTED);
        if returns && marked {
            self.unmark(place);
        }
        returns
    }

    pub(super) fn adopt(&self, place: TailPlace) -> bool {
        let (word, shift) = self.word(place);
        let counted = |held: u64| {
            let room = held >> shift & HOLDS < u64::from(TAIL_ROWS);
            room.then(|| held + (1 << shift))
        };
        word.try_update(Ordering::Relaxed, Ordering::Relaxed, counted)
            .is_ok()
    }

    pub(super) fn omit(&self, unit: u64) {
        let place = TailPlace(unit);
        let byte = self.byte(place);
        if byte & OMITTED == 0 {
            self.put(place, byte | OMITTED);
            self.0[0].store(self.marked() + 1, Ordering::Relaxed);
        }
    }

    fn unmark(&self, place: TailPlace) {
        self.put(place, self.byte(place) & HOLDS);
        self.0[0].store(self.marked() - 1, Ordering::Relaxed);
    }

    pub(super) fn confirm(&self) {
        if self.shared() && !self.confirmed() {
            let writes = self.cursor() & WRITES;
            self.0[1].store(CONFIRMED | writes, Ordering::Relaxed);
        }
    }

    pub(super) fn can_hold_rows(&self) -> bool {
        let mut words = self.0.iter().skip(HEAD);
        self.joins() || words.any(|word| word.load(Ordering::Relaxed) != 0)
    }

    /// Calls `each` with every taken tail unit, in address order, and its holds.
    pub(super) fn for_each(&self, mut each: impl FnMut(u64, u8)) {
        for (at, word) in self.0.iter().skip(HEAD).enumerate() {
            let mut left = word.load(Ordering::Relaxed);
            while left != 0 {
                let byte = u64::from(left.trailing_zeros() / 8);
                let count = left >> (8 * byte) & 0xFF;
                each(at as u64 * UNITS + byte, (count & HOLDS) as u8);
                left &= !(0xFF << (8 * byte));
            }
        }
    }

    #[cfg(test)]
    pub(crate) fn read(&self, place: TailPlace) -> (u8, bool) {
        let byte = self.byte(place);
        ((byte & HOLDS) as u8, byte & OMITTED != 0)
    }
}

pub(super) fn adopt_tail_unit(
    (units, places): (TailUnits<'_>, TailPlaces<'_>),
    id: AllocationId,
    place: TailPlace,
) -> Result<(), RestoreRefusal> {
    if !units.adopt(place) {
        return Err(RestoreRefusal::TailRows);
    }
    places.begin(id.slot_index());
    places.join(id, place);
    Ok(())
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, PartialOrd, Ord)]
pub(crate) struct Member {
    pub(crate) allocation: u64,
    pub(crate) session: u64,
    pub(crate) unit: u64,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) struct Shift {
    pub(crate) identity: Identity,
    pub(crate) to: u64,
}

impl Shift {
    fn named(&self) -> (u64, u64) {
        (self.identity.allocation, self.identity.session)
    }
}

/// `ReadPlaces` indexes decoded tail units by allocation slot.
#[derive(Debug)]
pub(crate) struct ReadPlaces {
    words: Box<[AtomicU64]>,
    others: Mutex<Vec<u64>>,
    suffix: OnceLock<Vec<Member>>,
    shifts: OnceLock<Vec<Shift>>,
    left: OnceLock<Vec<u64>>,
}

const NAMED: u64 = 1 << 63;
const INSTALLS: u64 = 1 << 62;
const REPLAYED: u64 = 1 << 61;
const UNIT: u64 = LOCATOR_START_LIMIT - 1;
const _: () = assert!(UNIT < REPLAYED);

impl ReadPlaces {
    pub(crate) fn new(slots: usize) -> Self {
        // SAFETY: zeroed bytes are the valid value 0 of an `AtomicU64`.
        let words = unsafe { Box::<[AtomicU64]>::new_zeroed_slice(slots).assume_init() };
        Self {
            words,
            others: Mutex::new(Vec::new()),
            suffix: OnceLock::new(),
            shifts: OnceLock::new(),
            left: OnceLock::new(),
        }
    }

    fn word(&self, allocation: u64) -> Option<&AtomicU64> {
        let slot = AllocationId::of_record_tag(allocation).slot_index();
        self.words.get(slot)
    }

    fn others(&self) -> MutexGuard<'_, Vec<u64>> {
        self.others.lock().unwrap_or_else(PoisonError::into_inner)
    }

    pub(crate) fn row(&self, allocation: u64, place: TailPlace) {
        let Some(word) = self.word(allocation) else {
            return;
        };
        let first = |held: u64| (held & NAMED == 0).then_some(held | NAMED | place.0);
        let first = word.try_update(Ordering::Relaxed, Ordering::Relaxed, first);
        if first.is_err_and(|held| held & UNIT != place.0) {
            self.others().push(place.0);
        }
    }

    pub(crate) fn excluded(&self, allocation: u64) {
        if let Some(word) = self.word(allocation) {
            word.fetch_and(REPLAYED, Ordering::Relaxed);
        }
    }

    pub(super) fn replayed(&self, live: &Live) {
        let member = |(named, unit): (Identity, u64)| Member {
            allocation: named.allocation,
            session: named.session,
            unit,
        };
        self.others().extend(live.left());
        self.took(live.members().map(member).collect(), live.moved().to_vec());
    }

    pub(super) fn took(&self, mut members: Vec<Member>, mut shifts: Vec<Shift>) {
        shifts.sort_unstable_by_key(Shift::named);
        let _ = self.shifts.set(shifts);
        members.sort_unstable();
        for member in &members {
            if let Some(word) = self.word(member.allocation) {
                word.fetch_or(REPLAYED, Ordering::Relaxed);
            }
        }
        let first = self.suffix.set(members).is_ok();
        debug_assert!(first, "a load replays its suffixes once");
    }

    fn suffix(&self) -> &[Member] {
        self.suffix.get().map_or(&[], Vec::as_slice)
    }

    pub(crate) fn of(&self, identity: &Identity) -> Option<TailPlace> {
        let (read, inserted) = self.read(identity.allocation, identity.session)?;
        let shifts = self.shifts();
        if inserted || shifts.is_empty() {
            return Some(read);
        }
        let named = (identity.allocation, identity.session);
        let from = shifts.partition_point(|shift| shift.named() < named);
        let mut run = shifts[from..]
            .iter()
            .take_while(|shift| shift.named() == named);
        let shift = run.find(|shift| shift.identity == *identity);
        Some(shift.map_or(read, |shift| TailPlace(shift.to)))
    }

    fn shifts(&self) -> &[Shift] {
        self.shifts.get().map_or(&[], Vec::as_slice)
    }

    fn read(&self, allocation: u64, session: u64) -> Option<(TailPlace, bool)> {
        let word = self.word(allocation)?.load(Ordering::Relaxed);
        if word & REPLAYED != 0 {
            let named = |member: &Member| (member.allocation, member.session);
            let suffix = self.suffix();
            if let Ok(at) = suffix.binary_search_by_key(&(allocation, session), named) {
                return TailPlace::new(suffix[at].unit).map(|place| (place, true));
            }
        }
        (word & NAMED != 0).then_some((TailPlace(word & UNIT), false))
    }

    pub(super) fn installs(&self, allocation: u64, place: TailPlace) {
        let Some(word) = self.word(allocation) else {
            return;
        };
        let held = word.swap(NAMED | INSTALLS | place.0, Ordering::Relaxed);
        if held & NAMED != 0 && held & UNIT != place.0 {
            self.others().push(held & UNIT);
        }
    }

    pub(super) fn installed(&self, allocation: u64) -> Option<TailPlace> {
        let word = self.word(allocation)?.load(Ordering::Relaxed);
        (word & INSTALLS != 0).then_some(TailPlace(word & UNIT))
    }

    pub(super) fn rest(&self, slots: std::ops::Range<usize>) -> Vec<u64> {
        let end = slots.end.min(self.words.len());
        let held = self.words[slots.start.min(end)..end].iter();
        let held = held.map(|word| word.load(Ordering::Relaxed));
        held.filter(|word| word & (NAMED | INSTALLS) == NAMED)
            .map(|word| word & UNIT)
            .collect()
    }

    pub(super) fn leave(&self, rest: impl Iterator<Item = u64>) {
        let others = self.others();
        let installs = |member: &Member| {
            let place = self.installed(member.allocation);
            place.is_some_and(|place| place.0 == member.unit)
        };
        let suffix = self.suffix().iter().filter(|&member| !installs(member));
        let suffix = suffix.map(|member| member.unit);
        let shifted = self.shifts().iter().filter(|shift| {
            let place = self.installed(shift.identity.allocation);
            place.is_none_or(|place| place.0 != shift.to)
        });
        let shifted = shifted.map(|shift| shift.to);
        let read = rest.chain(others.iter().copied());
        let left = read.chain(suffix).chain(shifted).collect();
        let _ = self.left.set(left);
    }

    pub(super) fn left(&self) -> &[u64] {
        self.left.get().map_or(&[], Vec::as_slice)
    }
}

pub(super) fn leave_tail_unit(
    tables: &mut Tables<'_>,
    pool: &Pool,
    place: TailPlace,
    holds: u8,
) -> usize {
    match pool.tail_units().leave(place, holds) {
        true => free(tables, pool, place),
        false => 0,
    }
}

fn free(tables: &mut Tables<'_>, pool: &Pool, place: TailPlace) -> usize {
    let unit = place.locator();
    let failed = take_failed(pool, WRITE_FAILED, unit);
    let extents = &mut tables.extents();
    let (_, visits) = give_back(extents, pool, unit, (HeldPhase::Reserved, 0), failed);
    tables.bound_runs();
    pool.note_room();
    visits
}

pub(crate) fn settle_tail_unit(
    tables: &mut Tables<'_>,
    pool: &Pool,
    place: TailPlace,
    unjoined: u8,
    failed: bool,
) {
    let kept = failed && !pool.failed_writes.record(place.locator());
    leave_tail_unit(tables, pool, place, unjoined + u8::from(!kept));
}

pub(super) fn sweep_tail_units(tables: &mut Tables<'_>, pool: &Pool, room: usize) -> usize {
    let units = pool.tail_units();
    let counts = &units.0[HEAD..];
    let bound = pool.image.extent_bound;
    let mut at = (units.cursor() & !(CONFIRMED | FORMED | WRITES)) as usize;
    let mut spent = 0;
    'lines: while units.marked() != 0 && spent < room {
        spent += 1;
        let end = (at + LINE_WORDS).min(counts.len());
        assert!(
            at < end,
            "the sweep met fewer marked units than the load counted"
        );
        for (word, held) in counts.iter().enumerate().take(end).skip(at) {
            let mut marks = held.load(Ordering::Relaxed) & EACH_OMITTED;
            while marks != 0 {
                if room - spent < bound {
                    break 'lines;
                }
                let place = TailPlace(word as u64 * UNITS + u64::from(marks.trailing_zeros() / 8));
                marks &= marks - 1;
                units.unmark(place);
                if units.byte(place) == 0 {
                    spent += free(tables, pool, place);
                }
            }
        }
        at = end;
    }
    let writes = units.cursor() & WRITES;
    units.0[1].store(CONFIRMED | writes | at as u64, Ordering::Relaxed);
    spent
}

/// `TailPromise` holds one unit in pool escrow and refunds the unit on drop.
#[derive(Debug)]
pub(crate) struct TailPromise<'s>(&'s Pool);

impl<'s> TailPromise<'s> {
    pub(super) fn taken(tables: &mut Tables<'_>, pool: &'s Pool) -> Self {
        pool.telemetry().promise(tables, 1);
        Self(pool)
    }
}

impl Drop for TailPromise<'_> {
    fn drop(&mut self) {
        self.0.telemetry().refund(1);
    }
}

impl<P: Platform> Storage<P> {
    pub(crate) fn tail_payload(&self) -> Option<u64> {
        let pool = self.pool();
        let units = pool.descriptor().geometry.payload_units();
        pool.image.tables.shares_tails().then_some(units)
    }

    fn claims_tail<R>(
        &self,
        budget: &mut WorkBudget,
        claim: impl FnOnce(&mut Tables<'_>, &Pool, &mut WorkBudget) -> Result<R, ReserveError>,
    ) -> Result<R, ReserveError> {
        let live = self.live_pool().ok_or(ReserveError::TornDown)?;
        budget.debit(WorkKind::CoordinationAttempt)?;
        let access = live.try_lock().map_err(ReserveError::Gate)?;
        let mut access = access.poison_on_unwind();
        let refusal = match self.is_closed() {
            true => Some(ReserveError::Closed),
            false => self.readiness.fill_refusal(),
        };
        let stopped = live.fills_stopped().then_some(ReserveError::WritesFailed);
        let refusal = refusal.or(stopped);
        let claimed = match refusal {
            Some(refusal) => Err(refusal),
            None => claim(&mut access.tables(), live, budget),
        };
        access.release();
        claimed
    }

    pub(crate) fn promise_tail_unit(
        &self,
        budget: &mut WorkBudget,
    ) -> Result<TailPromise<'_>, ReserveError> {
        self.claims_tail(budget, |tables, live, budget| {
            budget.debit(WorkKind::Update)?;
            match claim_refusal(tables, live, 1) {
                Some(refusal) => Err(refusal),
                None => {
                    live.telemetry().promise(tables, 1);
                    Ok(())
                }
            }
        })?;
        Ok(TailPromise(self.pool()))
    }

    pub(crate) fn open_tail_unit(
        &self,
        rows: u8,
        promise: &mut Option<TailPromise<'_>>,
        budget: &mut WorkBudget,
    ) -> Result<TailPlace, ReserveError> {
        assert!(
            (1..=TAIL_ROWS).contains(&rows),
            "{rows} rows of a tail page"
        );
        self.claims_tail(budget, |tables, live, budget| {
            budget.debit(WorkKind::Update)?;
            let refusal = match promise {
                Some(_) => None,
                None => claim_refusal(tables, live, 1),
            };
            if let Some(refusal) = refusal {
                return Err(refusal);
            }
            let place = claim(tables, live, budget)?;
            live.tail_units().open(place, rows + 1);
            if let Some(promised) = promise.take() {
                live.telemetry().settle(tables, 1);
                std::mem::forget(promised);
            }
            Ok(place)
        })
    }
}

fn claim(
    tables: &mut Tables<'_>,
    live: &Pool,
    budget: &mut WorkBudget,
) -> Result<TailPlace, ReserveError> {
    let first = claim_unit(tables, live, budget)?;
    if first.unit() != 0 {
        return Ok(first);
    }
    let second = claim_unit(tables, live, budget);
    let extents = &mut tables.extents();
    release_extent(extents, first.locator(), HeldPhase::Reserved, 0);
    second
}

fn claim_unit(
    tables: &mut Tables<'_>,
    live: &Pool,
    budget: &mut WorkBudget,
) -> Result<TailPlace, ReserveError> {
    let (bound, limit) = (live.tail_units().bound(), live.image.extent_bound);
    match tables.extents().reserve_unit_below(bound, limit, budget) {
        Ok(unit) => Ok(TailPlace(unit.start_unit())),
        Err(ExtentRefusal::NoFit { .. }) => Err(ReserveError::PayloadFull),
        Err(ExtentRefusal::BudgetExhausted) => Err(ReserveError::BudgetExhausted),
        Err(ExtentRefusal::Length { .. } | ExtentRefusal::Ledger) => {
            panic!("a claim of one free unit refused for a reason the free units rule out")
        }
    }
}

const PAGE_KEY: [u8; 32] = *b"IMGCTAIL\0\0\0\0\0\0\0\0\0\0\0\0\0\0\0\0\0\0\0\0\0\0\0\0";
const COUNT: usize = 2;
const WORD: usize = 8;
const LEN: usize = 2;

fn page_record() -> ValidRecordConfig {
    let config = RecordConfig {
        chunk_len: IO_UNIT as u32,
    };
    (config.validate()).unwrap_or_else(|_| unreachable!("one unit is a window"))
}

pub(crate) fn page_identity(place: TailPlace, session: u64) -> RecordIdentity {
    RecordIdentity {
        key: PAGE_KEY,
        allocation: place.unit(),
        session,
        version: place.unit(),
    }
}

#[derive(Debug, Clone, Copy, Default, PartialEq, Eq)]
pub(crate) struct OpenPage {
    rows: u8,
    filled: u16,
}

impl OpenPage {
    pub(crate) fn rows(&self) -> u8 {
        self.rows
    }

    pub(crate) fn is_full(&self) -> bool {
        let row = usize::from(self.filled) / usize::from(self.rows.max(1));
        let end = self.layout().record_len() as usize;
        self.rows == TAIL_ROWS || (self.rows > 0 && end + row > IO_UNIT)
    }

    fn layout(self) -> RecordLayout {
        page_record().layout(0, (COUNT + usize::from(self.filled)) as u32)
    }

    pub(crate) fn push(&mut self, page: &mut [u8], word: u64, tail: &[u8]) -> bool {
        debug_assert!((1..=KEPT_MAX).contains(&tail.len()));
        let end = self.layout().record_len() as usize;
        let row = WORD + LEN + tail.len();
        if self.rows == TAIL_ROWS || end + row > IO_UNIT {
            return false;
        }
        let (words, rest) = page[end..end + row].split_at_mut(WORD);
        let (len, bytes) = rest.split_at_mut(LEN);
        words.copy_from_slice(&word.to_le_bytes());
        len.copy_from_slice(&(tail.len() as u16).to_le_bytes());
        bytes.copy_from_slice(tail);
        self.rows += 1;
        self.filled += row as u16;
        true
    }

    pub(crate) fn seal(self, crc: Crc32c, identity: &RecordIdentity, page: &mut [u8]) {
        let layout = self.layout();
        let (start, end) = (layout.header_bytes(), layout.record_len() as usize);
        page[start..start + COUNT].copy_from_slice(&u16::from(self.rows).to_le_bytes());
        page[end..IO_UNIT].fill(0);
        let sum = crc.checksum(&page[start..end]);
        put_chunk_crc(page, &layout, 0, sum);
        seal_header(crc, &layout, identity, ExtentPosition::FIRST, page);
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) enum RowMismatch {
    Header(HeaderMismatch),
    Chunk,
    Rows,
    Member,
}

pub(crate) fn open_row(
    crc: Crc32c,
    page: &[u8],
    place: TailPlace,
    word: u64,
    session: u64,
    len: u8,
) -> Result<&[u8], RowMismatch> {
    row_of(
        page_payload(crc, page, place, session)?,
        word,
        usize::from(len),
    )
}

/// `stated_rows` uses `stated.allocation` and `stated.session` to check the page and passes each row's slot word and bytes to `each`.
pub(crate) fn stated_rows(
    crc: Crc32c,
    page: &[u8],
    stated: &RecordIdentity,
    each: impl FnMut(u64, &[u8]),
) -> Result<(), RowMismatch> {
    let place = TailPlace::new(stated.allocation).ok_or(RowMismatch::Rows)?;
    rows(page_payload(crc, page, place, stated.session)?, each)
}

pub(crate) fn names_page(key: &[u8]) -> bool {
    key == PAGE_KEY
}

fn page_payload(
    crc: Crc32c,
    page: &[u8],
    place: TailPlace,
    session: u64,
) -> Result<&[u8], RowMismatch> {
    let config = page_record();
    let expected = ExpectedHeader {
        identity: page_identity(place, session),
        reader: session,
        position: ExtentPosition::FIRST,
        len_units: 1,
        lengths: None,
    };
    let header = verify_header(crc, &config, page, &expected).map_err(RowMismatch::Header)?;
    let layout = (config.claimed_layout(page, 0, 1, None)).map_err(RowMismatch::Header)?;
    let start = layout.header_bytes();
    let payload = (page.get(start..start + layout.payload_len() as usize))
        .filter(|_| layout.chunk_count() == 1)
        .ok_or(RowMismatch::Rows)?;
    if crc.checksum(payload) != header.chunk_crc(0) {
        return Err(RowMismatch::Chunk);
    }
    Ok(payload)
}

fn row_of(payload: &[u8], word: u64, len: usize) -> Result<&[u8], RowMismatch> {
    let mut found = None;
    rows(payload, |named, tail| {
        if named == word && tail.len() == len {
            found = Some(tail);
        }
    })?;
    found.ok_or(RowMismatch::Member)
}

fn rows<'a>(payload: &'a [u8], mut each: impl FnMut(u64, &'a [u8])) -> Result<(), RowMismatch> {
    let (count, mut rows) = payload.split_first_chunk::<2>().ok_or(RowMismatch::Rows)?;
    let count = u16::from_le_bytes(*count);
    if count > u16::from(TAIL_ROWS) {
        return Err(RowMismatch::Rows);
    }
    for _ in 0..count {
        let (named, rest) = rows.split_first_chunk::<8>().ok_or(RowMismatch::Rows)?;
        let (held, rest) = rest.split_first_chunk::<2>().ok_or(RowMismatch::Rows)?;
        let held = usize::from(u16::from_le_bytes(*held));
        let (tail, rest) = (rest.split_at_checked(held))
            .filter(|_| (1..=KEPT_MAX).contains(&held))
            .ok_or(RowMismatch::Rows)?;
        each(u64::from_le_bytes(*named), tail);
        rows = rest;
    }
    match rows {
        [] => Ok(()),
        _ => Err(RowMismatch::Rows),
    }
}
