//! The rewrite in place: a hit at its slot's bar writes the record it verified back over the units it read.

use std::sync::atomic::Ordering;

use super::super::allocation::AllocationId;
use super::super::device::{AttachShape, CommandToken, DeviceRange, Disk, Rejected, Terminal};
use super::super::extent::ExtentLocator;
use super::super::failed_writes::ReadFault;
use super::super::ledger::{EngineBudget, EngineBudgetExceeded};
use super::super::os::Platform;
use super::super::owner::Storage;
use super::super::word;
use super::attach::{Owner, Volume, map_token};
use super::read::{ReadOp, ReadRecord, ReadStatus, Stage, Tail};
use super::tick::{WithdrawOnUnwind, lost};
use super::touches::Touches;

pub(super) const REWRITES: usize = 2;

pub(super) const REWRITE_WAIT: u64 = 2_000;

#[derive(Debug, Clone, Copy)]
pub(super) struct Rewrite {
    pub(super) read: ReadOp,
    pub(super) object: AllocationId,
    pub(super) span: ExtentLocator,
    pub(super) range: DeviceRange,
    pub(super) due: u64,
    pub(super) token: Option<CommandToken>,
    pub(super) submitting: bool,
    pub(super) quarantined: bool,
}

pub(super) struct Rewrites {
    held: [Option<Rewrite>; REWRITES],
    count: u8,
}

enum Step {
    Wait,
    Submit,
    GiveUp { waited: bool },
    Gone,
}

impl Rewrites {
    pub(super) const fn new() -> Self {
        Self {
            held: [None; REWRITES],
            count: 0,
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
            && (self.held.iter().flatten())
                .any(|rewrite| rewrite.token.is_none() && !rewrite.submitting)
    }

    pub(super) fn names(&self, object: AllocationId) -> bool {
        (self.held.iter().flatten()).any(|rewrite| rewrite.object == object)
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

    fn take(&mut self, index: usize) -> Option<Rewrite> {
        let taken = self.held.get_mut(index)?.take()?;
        self.count -= 1;
        Some(taken)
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
    /// Sets whether the rewrite in place is on and returns the state after the call. Kinds with `read_count` can turn it on.
    ///
    /// The first successful enable charges the `Touches` table to `budget`. Disabling rewriting after that drops the table and keeps rewriting off for the rest of the attach.
    ///
    /// Disabling rewriting discards the `Touches` table's per-slot record of failed and abandoned rewrites.
    ///
    /// # Errors
    ///
    /// [`EngineBudgetExceeded`] if the table exceeds what `budget` has left; the rewrite stays off.
    pub fn rewrite_in_place(
        &mut self,
        on: bool,
        budget: &mut EngineBudget,
    ) -> Result<bool, EngineBudgetExceeded> {
        let kind = self.table.attach_facts().map(|facts| facts.kind);
        let counts = kind.is_some_and(|kind| AttachShape::facts(kind).read_count);
        if !on {
            self.touches = None;
        } else if counts && !self.touches_taken {
            let (slots, volume_bytes) =
                (self.descriptor.slot_count, self.descriptor.raw_bytes as u64);
            budget.charge(Touches::bytes(slots, volume_bytes))?;
            let mut touches = Touches::new(slots, volume_bytes);
            let read = self.report.reads_done + self.report.reads_failed;
            if read > 0 || self.recovery.report().warm.installed > 0 {
                touches.loaded();
            }
            self.touches = Some(touches);
            self.touches_taken = true;
        }
        Ok(self.touches.is_some())
    }

    pub(super) fn rewrite_due(&self, record: &ReadRecord<'_>) -> bool {
        let (Some(touches), Some(id)) = (self.touches.as_ref(), record.right) else {
            return false;
        };
        let object = (id.slot().0, record.expected.len_units);
        let whole = record.whole() && record.command.tail != Tail::Kept;
        touches.due_now(object, self.session, whole, record.command.len)
    }

    pub(super) fn rewrite_admits(&self, object: AllocationId) -> Option<bool> {
        let waits = (0..self.reads.high_water())
            .filter_map(|slot| self.reads.slot(slot))
            .any(|read| read.right == Some(object) && matches!(read.stage, Stage::Next));
        if waits || self.rewrites.names(object) {
            return None;
        }
        Some(
            !self.closed
                && !self.lost
                && !self.rewrites.full()
                && self.rewrite_room()
                && listed(self.storage, object),
        )
    }

    fn rewrite_room(&self) -> bool {
        !(self.fill_waits && self.write_held > 0)
            && self.open_runs.is_empty()
            && self.write_room() > 1
            && self.turn_write_room() > 0
    }

    pub(super) fn rewrite_step(&mut self, now: u64, stopped: bool, most: u32) -> u32 {
        let mut submitted = 0;
        for index in 0..REWRITES {
            let Some(entry) = self.rewrites.held[index] else {
                continue;
            };
            if entry.submitting {
                if stopped {
                    self.rewrites.take(index);
                    self.write_held -= 1;
                    self.free_ended(entry.read.slot);
                }
                continue;
            }
            if let Some(token) = entry.token {
                let (slot, generation) = (entry.read.slot, entry.read.generation);
                let timed_out = (self.reads.get(slot, generation)).is_some_and(|record| {
                    matches!(record.stage, Stage::Rewrite(None)) && record.deadline <= now
                });
                if timed_out && !entry.quarantined && self.table.cancel(token).is_ok() {
                    self.report.quarantines += 1;
                    self.rewrite_unwritten(&entry, true);
                    if let Some(held) = self.rewrites.held[index].as_mut() {
                        held.quarantined = true;
                    }
                }
                continue;
            }
            match self.rewrite_ready(&entry, now, submitted < most) {
                Step::Wait => {}
                Step::Submit => submitted += u32::from(self.rewrite_submit(index, entry)),
                Step::GiveUp { waited } => self.rewrite_give_up(index, entry, waited),
                Step::Gone => {
                    self.rewrites.take(index);
                    self.write_held -= 1;
                    if let Some(touches) = self.touches.as_mut() {
                        touches.gave_up();
                    }
                    self.free_ended(entry.read.slot);
                }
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
        if self.lost || self.closed {
            return Step::GiveUp { waited: false };
        }
        let object = entry.object;
        if !listed(self.storage, object) || self.ending_before_submit(authority).is_some() {
            return Step::GiveUp { waited: false };
        }
        let open = (0..self.reads.high_water())
            .filter(|other| *other != slot)
            .filter_map(|other| self.reads.slot(other))
            .any(|read| read.right == Some(object) && read.outstanding());
        if open || self.seconds.reads(object) || !quota || self.turn_write_room() == 0 {
            let waited = now.saturating_sub(entry.due) >= REWRITE_WAIT;
            return match waited {
                true => Step::GiveUp { waited },
                false => Step::Wait,
            };
        }
        Step::Submit
    }

    fn rewrite_submit(&mut self, index: usize, entry: Rewrite) -> bool {
        let slot = entry.read.slot;
        let Some(record) = self.reads.get_mut(slot, entry.read.generation) else {
            return false;
        };
        let Some(buffer) = record.rewrite_buffer() else {
            return false;
        };
        record.unmapped = true;
        if let Some(held) = self.rewrites.held[index].as_mut() {
            held.submitting = true;
        }
        debug_assert!(self.scratch.is_empty(), "terminals apply before submits");
        let withdrawal = WithdrawOnUnwind(&self.storage.readiness);
        let result = self.table.submit_write(buffer, entry.range);
        withdrawal.returned();
        record.unmapped = false;
        match result {
            Ok(token) => {
                if let Some(held) = self.rewrites.held[index].as_mut() {
                    held.token = Some(token);
                    held.submitting = false;
                }
                map_token(&mut self.tokens, token, Owner::Rewrite(index as u32));
                self.report.writes_submitted += 1;
                self.report.write_members += 1;
                self.count_turn_write();
                self.observe_recorded_loss();
                true
            }
            Err(Rejected { buffer, refusal }) => {
                record.stage = Stage::Verified(buffer);
                self.ready.set(slot, true);
                self.rewrites.take(index);
                self.write_held -= 1;
                self.report.writes_refused += 1;
                if let Some(touches) = self.touches.as_mut() {
                    touches.gave_up();
                }
                if lost(refusal) {
                    self.lose();
                }
                false
            }
        }
    }

    fn rewrite_give_up(&mut self, index: usize, entry: Rewrite, waited: bool) {
        self.rewrites.take(index);
        self.write_held -= 1;
        let slot = entry.read.slot;
        let Some(record) = self.reads.get_mut(slot, entry.read.generation) else {
            return;
        };
        if let Some(touches) = self.touches.as_mut() {
            touches.gave_up();
            if waited {
                let units = record.expected.len_units;
                touches.set_back(entry.object.slot().0, units, self.session);
            }
        }
        if let Some(buffer) = record.rewrite_buffer() {
            record.stage = Stage::Verified(buffer);
            self.ready.set(slot, true);
        }
    }

    pub(super) fn apply_rewrite(&mut self, index: u32, terminal: Terminal<'a>) {
        let Some(entry) = self.rewrites.take(index as usize) else {
            self.report.stale += 1;
            return;
        };
        self.write_held -= 1;
        let (buffer, written) = match terminal {
            Terminal::Written { buffer, .. } => (Some(buffer), true),
            Terminal::Failed { buffer, .. } | Terminal::Quiesced { buffer, .. } => {
                (Some(buffer), false)
            }
            _ => (None, false),
        };
        let (slot, generation) = (entry.read.slot, entry.read.generation);
        if written {
            self.report.writes_done += 1;
            if let Some(touches) = self.touches.as_mut() {
                touches.rewritten(entry.object.slot().0, entry.range.byte_len());
            }
        } else {
            self.report.writes_failed += 1;
            self.rewrite_unwritten(&entry, false);
        }
        let Some(record) = self.reads.get_mut(slot, generation) else {
            return;
        };
        if matches!(record.stage, Stage::Rewrite(None)) {
            record.stage = match buffer {
                Some(buffer) => Stage::Verified(buffer),
                None => Stage::Ending(ReadStatus::Quiesced),
            };
            self.ready.set(slot, true);
        } else {
            self.free_ended(slot);
        }
    }

    fn rewrite_unwritten(&mut self, entry: &Rewrite, at_deadline: bool) {
        let (slot, generation) = (entry.read.slot, entry.read.generation);
        let authority = (self.reads.get(slot, generation)).and_then(|record| record.authority);
        let serving = crate::failover::serving::Operation::Read;
        if !self.lost && !self.closed && self.admit_authority(serving, authority).is_ok() {
            let failed = &self.storage.pool().failed_writes;
            failed.record_read(entry.span, entry.object, ReadFault::Check, 0);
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

    fn free_ended(&mut self, slot: u32) {
        let ended = (self.reads.slot(slot))
            .is_some_and(|record| matches!(record.stage, Stage::Ended) && !record.outstanding());
        if ended {
            self.free_read(slot);
        }
    }
}
