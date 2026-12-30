//! The rewrite in place: a hit at its slot's bar writes the record it verified back over the units it read.

use std::sync::atomic::Ordering;

use super::super::allocation::AllocationId;
use super::super::device::{
    AttachShape, Buffer, CommandToken, DeviceRange, Disk, IO_UNIT, Rejected, Terminal,
};
use super::super::extent::ExtentLocator;
use super::super::ledger::{EngineBudget, EngineBudgetExceeded};
use super::super::os::Platform;
use super::super::owner::Storage;
use super::super::word;
use super::attach::{Owner, Volume, map_token};
use super::read::{Place, ReadOp, ReadRecord, ReadStatus, Stage, Tail};
use super::tick::{WithdrawOnUnwind, lost};
use super::touches::Touches;
use crate::failover::serving::Token;

pub(super) const REWRITES: usize = 2;

pub(super) const REWRITE_WAIT: u64 = 2_000;

const FEW_READS: u32 = 8;

pub(super) const PARTS: usize = 2;

const LAST: usize = PARTS - 1;

#[derive(Debug, Clone, Copy)]
pub(super) struct Rewrite {
    read: ReadOp,
    object: AllocationId,
    span: ExtentLocator,
    ranges: [Option<DeviceRange>; PARTS],
    due: u64,
    tokens: [Option<CommandToken>; PARTS],
    slots: u32,
    released: bool,
    unwritten: bool,
    unsent: bool,
    submitting: bool,
    quarantined: bool,
}

impl Rewrite {
    pub(super) fn of(
        read: ReadOp,
        (object, span): (AllocationId, ExtentLocator),
        ranges: [Option<DeviceRange>; PARTS],
        due: u64,
    ) -> Self {
        Self {
            read,
            object,
            span,
            ranges,
            due,
            tokens: [None; PARTS],
            slots: if ranges[0].is_some() { 2 } else { 1 },
            released: false,
            unwritten: false,
            unsent: false,
            submitting: false,
            quarantined: false,
        }
    }

    fn gathers(&self) -> bool {
        self.ranges[LAST].is_none()
    }

    fn out(&self) -> bool {
        self.tokens.iter().any(Option::is_some)
    }

    fn parts(&self) -> u32 {
        self.ranges.iter().flatten().count() as u32
    }
}

pub(super) struct Rewrites<'a> {
    held: [Option<Rewrite>; REWRITES],
    buffers: [[Option<Buffer<'a>>; PARTS]; REWRITES],
    count: u8,
    pub(super) rests: bool,
}

enum Step {
    Wait,
    Submit,
    GiveUp { waited: bool },
    Gone,
}

impl<'a> Rewrites<'a> {
    pub(super) const fn new() -> Self {
        Self {
            held: [None; REWRITES],
            buffers: [const { [const { None }; PARTS] }; REWRITES],
            count: 0,
            rests: false,
        }
    }

    #[inline(always)]
    pub(super) fn any(&self) -> bool {
        self.count != 0
    }

    pub(super) fn full(&self) -> bool {
        usize::from(self.count) == REWRITES
    }

    pub(super) fn pending(&self) -> bool {
        self.any()
            && (self.held.iter().flatten()).any(|rewrite| !rewrite.out() && !rewrite.submitting)
    }

    pub(super) fn names(&self, object: AllocationId) -> bool {
        (self.held.iter().flatten()).any(|rewrite| rewrite.object == object && !rewrite.released)
    }

    pub(super) fn of_read(&self, slot: u32) -> bool {
        self.any() && (self.held.iter().flatten()).any(|rewrite| rewrite.read.slot == slot)
    }

    pub(super) fn begin(&mut self, rewrite: Rewrite) -> bool {
        let Some(free) = self.held.iter_mut().find(|entry| entry.is_none()) else {
            return false;
        };
        *free = Some(rewrite);
        self.count += 1;
        true
    }

    pub(super) fn gathering(&self, slot: u32) -> Option<usize> {
        if !self.any() {
            return None;
        }
        (self.held.iter()).position(|held| {
            held.is_some_and(|rewrite| rewrite.read.slot == slot && rewrite.gathers())
        })
    }

    pub(super) fn keep_first(&mut self, slot: u32, buffer: Buffer<'a>) {
        if let Some(index) = self.gathering(slot) {
            self.buffers[index][0] = Some(buffer);
        }
    }

    pub(super) fn gathered(&mut self, index: usize, range: Option<DeviceRange>) -> bool {
        match self.held[index].as_mut() {
            Some(rewrite) if !rewrite.released && range.is_some() => {
                rewrite.ranges[LAST] = range;
                true
            }
            _ => false,
        }
    }

    pub(super) fn release(&mut self, index: usize) -> Option<Buffer<'a>> {
        self.take(index).and_then(|(_, [first, _])| first)
    }

    fn take(&mut self, index: usize) -> Option<(Rewrite, [Option<Buffer<'a>>; PARTS])> {
        let taken = self.held.get_mut(index)?.take()?;
        self.count -= 1;
        let buffers = self.buffers[index].each_mut().map(Option::take);
        Some((taken, buffers))
    }
}

pub(super) fn listed<P: Platform>(storage: &Storage<P>, object: AllocationId) -> bool {
    let Some(pool) = storage.live_pool() else {
        return false;
    };
    let found = pool.records()[object.slot().0]
        .ident
        .load(Ordering::Acquire);
    word::well_formed(found)
        && word::incarnation(found) == object.incarnation()
        && found & word::ABANDONED == 0
}

impl<'a, P: Platform, D: Disk> Volume<'_, 'a, P, D> {
    /// When `disk` reports a kind with `read_count` and `storage` has a live pool, `read_count_bytes` returns the bytes needed to initialize `Touches` for [`rewrite_in_place`](Self::rewrite_in_place). Otherwise it returns zero.
    pub(crate) fn read_count_bytes(storage: &Storage<P>, disk: &D) -> usize {
        let kind = disk.attach_facts().map(|facts| facts.kind);
        let counts = kind.is_some_and(|kind| AttachShape::facts(kind).read_count);
        let pool = storage.live_pool().filter(|_| counts);
        pool.map_or(0, |pool| {
            let descriptor = pool.descriptor();
            Touches::bytes(descriptor.slot_count, descriptor.raw_bytes as u64)
        })
    }

    pub fn rewrite_in_place(
        &mut self,
        budget: &mut EngineBudget,
    ) -> Result<bool, EngineBudgetExceeded> {
        let kind = self.table.attach_facts().map(|facts| facts.kind);
        let counts = kind.is_some_and(|kind| AttachShape::facts(kind).read_count);
        if counts && self.touches.is_none() {
            let (slots, volume_bytes) =
                (self.descriptor.slot_count, self.descriptor.raw_bytes as u64);
            budget.charge(Touches::bytes(slots, volume_bytes))?;
            let mut touches = Touches::new(slots, volume_bytes);
            let read = self.report.reads_done + self.report.reads_failed;
            if read > 0 || self.recovery.report().warm.installed > 0 {
                touches.loaded();
            }
            self.touches = Some(touches);
        }
        Ok(counts)
    }

    pub(crate) fn rewrites_off(&self) -> bool {
        (self.touches.as_ref()).is_some_and(|touches| !touches.unbroken())
    }

    pub(super) fn rewrite_due(&self, record: &ReadRecord<'_>) -> Option<u32> {
        let (touches, id) = self.touches.as_ref().zip(record.right)?;
        let object = (id.slot().0, record.expected.len_units);
        let two = record.first_of_two();
        let whole = (two || record.whole()) && record.command.tail != Tail::Kept;
        let due = touches.due_now(object, self.session, whole, record.command.len);
        (due && self.rewrite_turn(touches, object)).then_some(1 + u32::from(two))
    }

    fn rewrite_turn(&self, touches: &Touches, object: (usize, u32)) -> bool {
        let few = (self.read_commands / FEW_READS).max(1);
        self.read_commands - self.read_free <= few || touches.overdue(object, self.session)
    }

    pub(super) fn rewrite_admits(
        &mut self,
        asks: u32,
        object: AllocationId,
        parts: u32,
    ) -> Option<bool> {
        if self.rewrites.names(object) {
            return None;
        }
        if self.closed || self.lost || self.rewrites.full() || !self.rewrite_room(parts) {
            return Some(false);
        }
        if self.rewrites.rests {
            return None;
        }
        let waits = (0..self.reads.high_water())
            .filter(|slot| *slot != asks)
            .filter_map(|slot| self.reads.slot(slot))
            .any(|read| read.right == Some(object) && matches!(read.stage, Stage::Next));
        let admits = !waits
            && self.storage.pool().failed_writes.has_two_free()
            && listed(self.storage, object);
        self.rewrites.rests = !admits;
        (!waits).then_some(admits)
    }

    pub(super) fn rewrite_takes_tail(&mut self, slot: u32) -> bool {
        let Some((touches, record)) = self.touches.as_ref().zip(self.reads.slot(slot)) else {
            return false;
        };
        let Some(id) = record.right.filter(|_| record.command.tail == Tail::Open) else {
            return false;
        };
        let units = record.expected.len_units;
        let ahead = units.saturating_sub(1).saturating_mul(IO_UNIT as u32);
        let object = (id.slot().0, units);
        touches.due_now(object, self.session, true, ahead)
            && self.rewrite_turn(touches, object)
            && self.rewrite_admits(slot, id, 1) == Some(true)
    }

    fn rewrite_room(&self, parts: u32) -> bool {
        !(self.fill_waits && self.write_held > 0)
            && self.open_runs.is_empty()
            && self.holding().is_none()
            && self.write_room() > parts
            && self.turn_write_room() >= parts
    }

    pub(super) fn rewrite_bound(&self, now: u64) -> u64 {
        (self.rewrites.held.iter().flatten())
            .filter(|entry| entry.out() && !entry.quarantined)
            .filter_map(|entry| self.reads.get(entry.read.slot, entry.read.generation))
            .map(|record| record.deadline)
            .filter(|deadline| *deadline > now)
            .min()
            .unwrap_or(u64::MAX)
    }

    pub(super) fn rewrite_step(&mut self, now: u64, stopped: bool, most: u32) -> u32 {
        let mut submitted = 0;
        for index in 0..REWRITES {
            let Some(entry) = self.rewrites.held[index] else {
                continue;
            };
            if entry.submitting {
                if stopped {
                    drop(self.rewrite_over(index));
                    self.free_ended(entry.read.slot);
                }
                continue;
            }
            let (slot, generation) = (entry.read.slot, entry.read.generation);
            if entry.out() {
                let timed_out =
                    (self.reads.get(slot, generation)).is_some_and(|record| record.deadline <= now);
                if timed_out && !entry.quarantined {
                    let mut cancelled = 0;
                    for token in entry.tokens.into_iter().flatten() {
                        cancelled += u64::from(self.table.cancel(token).is_ok());
                    }
                    if cancelled > 0 {
                        self.report.quarantines += cancelled;
                        self.rewrite_unwritten(&entry, true);
                        if let Some(held) = self.rewrites.held[index].as_mut() {
                            held.quarantined = true;
                        }
                    }
                }
                continue;
            }
            if entry.gathers() {
                let reads = (self.reads.get(slot, generation)).is_some_and(|record| {
                    matches!(
                        record.stage,
                        Stage::Next
                            | Stage::Reading
                            | Stage::Verifying(_)
                            | Stage::Ending(ReadStatus::DeviceError | ReadStatus::Short)
                    )
                });
                if !reads {
                    self.rewrite_dropped(index, entry);
                } else if !entry.released && now.saturating_sub(entry.due) >= REWRITE_WAIT {
                    self.rewrite_released(index, entry);
                }
                continue;
            }
            match self.rewrite_ready(&entry, now, submitted + entry.parts() <= most) {
                Step::Wait => {}
                Step::Submit => submitted += self.rewrite_submit(index, entry),
                Step::GiveUp { waited } => self.rewrite_give_up(index, entry, waited),
                Step::Gone => self.rewrite_dropped(index, entry),
            }
        }
        submitted
    }

    fn rewrite_ready(&mut self, entry: &Rewrite, now: u64, quota: bool) -> Step {
        let (slot, generation) = (entry.read.slot, entry.read.generation);
        let Some(record) = self.reads.get(slot, generation) else {
            return Step::Gone;
        };
        if !matches!(record.stage, Stage::Rewrite(Some(_))) {
            return Step::Gone;
        }
        let authority = record.authority;
        if !self.rewrite_sends(entry, authority) {
            return Step::GiveUp { waited: false };
        }
        let object = entry.object;
        let open = (0..self.reads.high_water())
            .filter(|other| *other != slot)
            .filter_map(|other| self.reads.slot(other))
            .any(|read| read.right == Some(object) && read.outstanding());
        let parts = entry.parts();
        if open
            || self.seconds.reads(object)
            || !quota
            || self.turn_write_room() < parts
            || !self.table.has_free(parts)
        {
            let waited = now.saturating_sub(entry.due) >= REWRITE_WAIT;
            return match waited {
                true => Step::GiveUp { waited },
                false => Step::Wait,
            };
        }
        Step::Submit
    }

    fn rewrite_sends(&mut self, entry: &Rewrite, authority: Option<Token>) -> bool {
        !self.lost
            && !self.closed
            && listed(self.storage, entry.object)
            && self.ending_before_submit(authority).is_none()
    }

    fn rewrite_submit(&mut self, index: usize, entry: Rewrite) -> u32 {
        let slot = entry.read.slot;
        let Some(record) = self.reads.get_mut(slot, entry.read.generation) else {
            return 0;
        };
        let Some(last) = record.rewrite_buffer() else {
            return 0;
        };
        let authority = record.authority;
        record.unmapped = true;
        self.rewrites.buffers[index][LAST] = Some(last);
        if let Some(held) = self.rewrites.held[index].as_mut() {
            held.submitting = true;
        }
        debug_assert!(self.scratch.is_empty(), "terminals apply before submits");
        let mut submitted = 0;
        let (mut unsent, mut refused) = (false, None);
        for part in (0..PARTS).rev() {
            let Some(range) = entry.ranges[part] else {
                continue;
            };
            if submitted > 0 && !self.rewrite_sends(&entry, authority) {
                unsent = true;
                break;
            }
            let Some(buffer) = self.rewrites.buffers[index][part].take() else {
                break;
            };
            let withdrawal = WithdrawOnUnwind(&self.storage.readiness);
            let result = self.table.submit_write(buffer, range);
            withdrawal.returned();
            match result {
                Ok(token) => {
                    if let Some(held) = self.rewrites.held[index].as_mut() {
                        held.tokens[part] = Some(token);
                    }
                    let owner = Owner::Rewrite((index * PARTS + part) as u32);
                    map_token(&mut self.tokens, token, owner);
                    self.report.writes_submitted += 1;
                    self.report.write_members += 1;
                    self.count_turn_write();
                    submitted += 1;
                }
                Err(Rejected { buffer, refusal }) => {
                    self.rewrites.buffers[index][part] = Some(buffer);
                    self.report.writes_refused += 1;
                    (unsent, refused) = (true, Some(refusal));
                    break;
                }
            }
        }
        if let Some(held) = self.rewrites.held[index].as_mut() {
            held.submitting = false;
            held.unwritten = refused.is_some_and(lost);
            held.unsent = unsent;
        }
        if let Some(record) = self.reads.get_mut(slot, entry.read.generation) {
            record.unmapped = false;
        }
        if unsent && submitted == 0 {
            let [first, last] = self.rewrite_unsent(index);
            self.rewrite_answers(&entry, first, last);
            if let Some(touches) = self.touches.as_mut() {
                touches.gave_up();
            }
        }
        if refused.is_some_and(lost) {
            self.lose();
        }
        self.observe_recorded_loss();
        submitted
    }

    fn rewrite_give_up(&mut self, index: usize, entry: Rewrite, waited: bool) {
        let [first, _] = self.rewrite_unsent(index);
        let last = (self.reads.get_mut(entry.read.slot, entry.read.generation))
            .and_then(ReadRecord::rewrite_buffer);
        self.rewrite_answers(&entry, first, last);
        self.rewrite_gave_up(&entry, waited);
    }

    fn rewrite_gave_up(&mut self, entry: &Rewrite, waited: bool) {
        let Some(touches) = self.touches.as_mut() else {
            return;
        };
        touches.gave_up();
        if waited {
            touches.set_back(entry.object.slot().0, entry.span.len_units(), self.session);
        }
    }

    fn rewrite_released(&mut self, index: usize, entry: Rewrite) {
        self.storage.pool().failed_writes.end_rewrite(entry.span);
        self.write_held -= entry.slots;
        if let Some(held) = self.rewrites.held[index].as_mut() {
            (held.released, held.slots) = (true, 0);
        }
        self.rewrite_gave_up(&entry, true);
    }

    pub(super) fn rewrite_unwound(&mut self, slot: u32) -> Option<Buffer<'a>> {
        let index = self.rewrites.gathering(slot)?;
        let entry = self.rewrites.held[index]?;
        let [first, _] = self.rewrite_unsent(index);
        if !entry.released {
            self.rewrite_gave_up(&entry, true);
        }
        first
    }

    fn rewrite_dropped(&mut self, index: usize, entry: Rewrite) {
        drop(self.rewrite_unsent(index));
        if !entry.released
            && let Some(touches) = self.touches.as_mut()
        {
            touches.gave_up();
        }
        self.free_ended(entry.read.slot);
    }

    fn rewrite_answers(
        &mut self,
        entry: &Rewrite,
        first: Option<Buffer<'a>>,
        last: Option<Buffer<'a>>,
    ) -> bool {
        let slot = entry.read.slot;
        let Some(record) = self.reads.get_mut(slot, entry.read.generation) else {
            return true;
        };
        if !matches!(record.stage, Stage::Rewrite(None)) {
            return false;
        }
        let whole = entry.ranges[0].is_none() || first.is_some();
        record.stage = match last.filter(|_| whole) {
            Some(last) => Stage::Verified(last, first),
            None => Stage::Ending(ReadStatus::Quiesced),
        };
        self.ready.set(slot, true);
        true
    }

    pub(super) fn apply_rewrite(&mut self, owner: u32, terminal: Terminal<'a>) {
        let (index, part) = (owner as usize / PARTS, owner as usize % PARTS);
        let Some(held) = self.rewrites.held.get_mut(index).and_then(Option::as_mut) else {
            self.report.stale += 1;
            return;
        };
        let (buffer, written) = match terminal {
            Terminal::Written { buffer, .. } => (Some(buffer), true),
            Terminal::Failed { buffer, .. } | Terminal::Quiesced { buffer, .. } => {
                (Some(buffer), false)
            }
            _ => (None, false),
        };
        held.tokens[part] = None;
        held.slots -= 1;
        held.unwritten |= !written;
        let (entry, stands) = (*held, held.out() || held.submitting);
        self.write_held -= 1;
        self.rewrites.buffers[index][part] = buffer;
        match written {
            true => self.report.writes_done += 1,
            false => {
                self.report.writes_failed += 1;
                self.write_strayed = true;
            }
        }
        if stands {
            return;
        }
        let [first, last] = self.rewrite_over(index);
        if entry.unwritten {
            self.rewrite_unwritten(&entry, false);
        } else if entry.unsent {
            self.storage.pool().failed_writes.end_rewrite(entry.span);
            self.rewrite_gave_up(&entry, true);
        } else {
            self.storage.pool().failed_writes.end_rewrite(entry.span);
            let len = (entry.ranges.iter().flatten())
                .map(|range| range.byte_len())
                .sum();
            if let Some(touches) = self.touches.as_mut() {
                touches.rewritten(entry.object.slot().0, len);
            }
        }
        if !self.rewrite_answers(&entry, first, last) {
            self.free_ended(entry.read.slot);
        }
    }

    fn rewrite_unwritten(&mut self, entry: &Rewrite, at_deadline: bool) {
        let (slot, generation) = (entry.read.slot, entry.read.generation);
        let authority = (self.reads.get(slot, generation)).and_then(|record| record.authority);
        let serving = crate::failover::serving::Operation::Read;
        let admitted =
            !self.lost && !self.closed && self.admit_authority(serving, authority).is_ok();
        if admitted && !entry.quarantined {
            let failed = &self.storage.pool().failed_writes;
            failed.fail_rewrite(entry.span, entry.object);
        }
        let Some(touches) = self.touches.as_mut() else {
            return;
        };
        match (at_deadline, entry.quarantined) {
            (true, _) => touches.abandoned(entry.object.slot().0),
            (false, false) => touches.failed(entry.object.slot().0),
            (false, true) => {}
        }
    }

    fn rewrite_unsent(&mut self, index: usize) -> [Option<Buffer<'a>>; PARTS] {
        if let Some(entry) = self.rewrites.held[index].filter(|entry| !entry.released) {
            self.storage.pool().failed_writes.end_rewrite(entry.span);
        }
        self.rewrite_over(index)
    }

    fn rewrite_over(&mut self, index: usize) -> [Option<Buffer<'a>>; PARTS] {
        let Some((entry, buffers)) = self.rewrites.take(index) else {
            return [None, None];
        };
        self.write_held -= entry.slots;
        if !listed(self.storage, entry.object) {
            for slot in 0..self.reads.high_water() {
                let Some((_, record)) = self.reads.slot_mut(slot) else {
                    continue;
                };
                let waits = matches!(record.stage, Stage::Next) && !record.outstanding();
                if record.right == Some(entry.object) && waits {
                    record.stage = Stage::Ending(ReadStatus::Quiesced);
                    self.place(slot, Place::Ready);
                }
            }
        }
        buffers
    }

    fn free_ended(&mut self, slot: u32) {
        let ended = (self.reads.slot(slot))
            .is_some_and(|record| matches!(record.stage, Stage::Ended) && !record.outstanding());
        if ended {
            self.free_read(slot);
        }
    }
}
