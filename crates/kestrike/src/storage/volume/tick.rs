//! The bounded tick: apply terminals, verify arrived bytes, deliver outcomes, then submit the next commands of kept grants.
//!
//! One call applies at most `terminal_burst` terminals while the output has at least two spare slots and submits at most `submit_burst` commands.
//! A tick can submit one joined command per open run in addition to the commands covered by `submit_burst`, up to the payload commands left in an owner turn's allowance where `begin_write_turn` set one. `TickReport::submitted` counts both groups.
//! `serve` folds at most `validate_bytes` bytes of arrived reads per call into their running header and chunk checksums.
//! The call preserves the output's capacity; the `volume` module's Tick bounds invariant states the stages that allocate and their per-tick work.
//! The attach bootstrap folds root blocks into checksums outside that budget: the block of a root probe's terminal, the root positions of an atomic area's root area copy (`elsewhere` in `recovery::root`) and the RESET root the metadata step seals.
//! After the terminals, the metadata step submits the bootstrap's staged command, also on a tick with no read and no terminal; reads take the rest of the submit burst.
//! A submit that the device queue refuses as full ends the call's submits: behind a run the flush keeps, a Report, a reservation command of the gate or a metadata command refused so, the stages that follow submit nothing in that call. A run that the flush keeps on a volume whose attach facts hold shares ends the flush alone (SHARE-HELD, the `write` module): the stages that follow submit until the queue refuses one of their own commands. Where a refused submit ends the call's submits, the stages that follow have no quota, at which the second read of a failed read still leaves. On a volume with shares the flush ends alone only behind the device queue's own refusal, and a queue that is still full behind the tick's pick then refuses the later stages' commands in turn: a Report or a metadata command refused so leaves the stages behind it no quota, and a read refused so ends the submits of its read pass.
//! An unmapped terminal is counted stale and changes nothing.
//!
//! A tick at or past an operation's deadline ends it `TimedOut`, also when its command's terminal arrives in that tick, and cancels its current command and every command ahead it has outstanding while the table holds each pending with admission open or lost; an operation with nothing outstanding frees at once.
//! Volume loss ends an operation `Lost` when it has no outstanding command or is verifying arrived bytes, including while a command ahead is outstanding. An operation awaiting its current command ends `Lost` at that command's terminal. An expired deadline takes precedence with `TimedOut`.
//! A command whose submit unwound ends only at the proven stop: the first tick after the table proved a stop, delivered every record and had every taken terminal applied.
//! A tick marks itself armed for its length, so a tick that unwinds leaves the volume lost.
//! A read waiting for a grant waits outside the ready set with its deadline under `next_deadline`; a read whose kept grant's submit found no room, for its next command or for a command ahead, waits in the waiting set, and a tick submits from that set only while the read share has a free slot (`share_full` is false), stopping at the first submit refused as full.
//! The waiting pass submits in slot order from a cursor of its own, which moves to the slot after each read it submits and stays on every other call, so a waiting read is attempted within the kept commands of `read_ops - 1` other reads, wherever the tick's cursor stands.
//! SIDE-BY-SIDE: a volume whose row joins adjoining commands keeps a waiting read's grants apart, one for each command, and the waiting pass submits them one behind another ahead of the next slot. A read whose kept commands do not all find a slot of the share and a buffer ends the pass, first in the next one and marked as waiting for the share, so every read that comes later waits behind it until they do.
//! While another read waits in the waiting set for a command of the read share, `read` queues the first command there, a grant queues any command it would otherwise submit in that call, and the tick's scan queues a kept grant's next command and a hand-off's command ahead for the waiting pass of the same call; a read whose own submit found the share with room, and which waits for its locator, a buffer, the table or the device queue, delays none of them.
//! A read that joins the waiting set in a tick that makes no submit of it, because an earlier submit of the call found no room or the call's submit burst is spent, waits for a command of the read share until a submit of it finds the share with room; a read already in the set keeps the mark it has through a tick that found a command of the share free and makes no submit of it.
//! A tick that finds the read share full (`share_full`) moves every waiting read into that subset, and a terminals call whose output has room for terminals does the same before it takes them from the table, so a read whose submit found the share with room is passed by later reads only until the share is full again.
//! `close` puts both back into the ready set and later ticks end them `Quiesced` as output room allows, and a lost volume's tick with output room visits the live records in slot order from the cursor while two output slots stay spare, which ends each one free to end `Lost`.
//! Reads take the byte budget in slot order from a cursor that moves one slot only on a call that serves them, so a call without output room keeps every read's turn.

use std::mem;
use std::ops::Range;

use super::super::device::{
    Admission, CommandTable, CommandToken, ControllerEvent, Disk, Failure, IO_UNIT, Operation,
    PoolKind, Refusal, RefusalReason, SubmitRefusal, Terminal, slot_of,
};
use super::super::failed_writes::ReadFault;
use super::super::geometry::extent_count;
use super::super::image::PoolDescriptor;
use super::super::kept::{Kept, kept_len};
use super::super::os::Platform;
use super::super::prefetch::{LINE, hint_read};
use super::super::record::{Crc32c, HeaderMismatch, ValidRecordConfig, check_header, feed_header};
#[cfg(test)]
use super::super::record::{ExpectedHeader, RecordIdentity, claim_header};
use super::super::tail_page::{RowMismatch, TailPlace, open_row};
use super::attach::{Owner, TickReport, Volume, VolumeReport};
use super::hit_checks::{HitChecks, Lent, Settled};
use super::read::{
    Carried, ChunkFold, ChunkTables, Command, Failed, Place, Plain, ReadEvent, ReadOp, ReadRecord,
    ReadStatus, Row, Stage, Tail, VerifiedReadInfo, Verifying, exposed,
};
use super::rewrite::{Rewrite, listed};
use super::touches::Touches;
use super::write::Ending;

const ARRIVAL_HINTS: usize = 2;

/// `WithdrawOnUnwind` withdraws readiness while the call it guards unwinds.
pub(super) struct WithdrawOnUnwind<'w>(pub(super) &'w super::super::readiness::Word);

impl WithdrawOnUnwind<'_> {
    /// `returned` disarms the guard after the guarded call returns.
    pub(super) fn returned(self) {
        std::mem::forget(self);
    }
}

impl Drop for WithdrawOnUnwind<'_> {
    fn drop(&mut self) {
        let _ = self.0.apply(super::super::readiness::Event::Withdraw);
    }
}

fn spare<T>(out: &Vec<T>) -> usize {
    out.capacity() - out.len()
}

/// What one [`Volume::take_arrived`] call did.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) struct Taken {
    /// The terminals the call applied, of any owner's command, an abandoned command's among them. A completion that matches no command is no terminal and counts nothing.
    pub(crate) terminals: u32,
    /// Whether the call left a terminal it took unapplied, or a read in the ready set, with arrived bytes to verify or a decided outcome to deliver. A call whose output keeps two spare slots through its last pass leaves neither.
    pub(crate) waiting: bool,
    /// The entries the call's pick took from the device's queue, as [`Disk::pick_arrived`] counts them: an entry that matched no command and one that ended no command, such as one the driver's layer answered by writing its command again, count here and in no terminal. 0 where the call made no pick or the queue held no entry, and a poll of the driver that failed adds nothing. The shipped SPDK driver connects with a transport retry count of 0, so its layer writes no command again.
    pub(crate) reaped: usize,
}

impl<'a, P: Platform, D: Disk> Volume<'_, 'a, P, D> {
    /// Advances every operation by one bounded step and pushes its events into `out`.
    ///
    /// The call applies at most `terminal_burst` terminals and submits at most `submit_burst` commands.
    /// A tick can submit one joined command per open run in addition to the commands covered by `submit_burst`, up to the payload commands left in an owner turn's allowance where `begin_write_turn` set one. `TickReport::submitted` counts both groups.
    /// `validate_bytes` limits the bytes of arrived reads one call folds into their running header and chunk checksums.
    /// Operations share the byte budget in slot order, starting one slot later each call that serves: a call with at least two spare output slots, a live operation and work to do (a taken terminal, a ready read, a waiting read the share has room for, a sweep, the proven stop, or a metadata command the call submits).
    /// A call with fewer than two spare output slots, or with room and nothing to do, leaves the cursor, so every ready operation is visited within `read_ops` calls that have room, however many calls without room fall between them.
    /// The call visits the operations with work, and every live operation at or past `next_deadline`, after a proven stop or once the volume is lost; on a lost volume every call that serves visits the live operations in slot order while two output slots stay spare, so every live operation free to end, one with nothing outstanding or verifying arrived bytes, ends `Lost` within as many calls with room as operations are live.
    /// `now` is a tick value on the timeline of every read's deadline; an operation whose deadline is at or below it ends `TimedOut` before it verifies or submits.
    /// `now` also drains the recovery I/O share's bucket and opens its report windows, both of which `HostShare::interval` counts in its ticks, so every volume on a host polls with one nondecreasing clock of the same unit and rate.
    pub fn poll_storage(&mut self, now: u64, out: &mut Vec<ReadEvent<'a>>) -> TickReport {
        self.poll_storage_turn(now, out, true, &mut Plain)
    }

    pub(crate) fn holds_terminals(&self) -> bool {
        !self.scratch.is_empty()
    }

    /// Bit `slot % 64` in word `slot / 64` marks a read waiting for its next command.
    pub(crate) fn waiting_reads(&self) -> &[u64] {
        self.waiting.words()
    }

    /// Applies deadlines and certified terminals before network receives while
    /// output has two spare slots; loss halts metadata before terminals apply.
    /// Ahead of the terminals it marks the waiting reads as a tick does, so a read admitted or granted between this call and the turn's tick waits behind every read that waited while the read share was full.
    pub(crate) fn poll_terminals(&mut self, now: u64, out: &Vec<ReadEvent<'a>>) {
        let armed = self.armed.replace(true);
        let withdrawal = WithdrawOnUnwind(&self.storage.readiness);
        if armed || self.lost_at_turn(out) {
            self.lost = true;
        }
        self.authority_deadlines();
        self.recovery.tick_at(now);
        self.tails_at(now);
        self.observe_transition();
        if self.lost {
            self.halt_metadata();
        }
        self.return_ended_lent();
        self.flush_runs();
        if spare(out) >= 2 {
            self.mark_waiting_at_full_share();
            let picked = self.table.poll(&mut self.scratch);
            self.report.stale += picked.stale as u64;
            self.observe_recorded_loss();
            // Collected terminals apply after a deadline pass that follows their collection.
            if !self.scratch.is_empty() {
                self.authority_deadlines();
            }
            while let Some(terminal) = self.scratch.pop() {
                self.apply(terminal, now);
            }
        }
        withdrawal.returned();
        self.armed.set(false);
    }

    /// Requires `poll_terminals` earlier in this turn, whose deadline sample this call keeps. Polls the device again, so a command that completed since `poll_terminals` applies in this turn with the terminals that call collected, then advances work; the work step samples the deadlines again before it applies a terminal or submits a Report.
    #[cfg(test)]
    pub(crate) fn poll_storage_prepared(
        &mut self,
        now: u64,
        out: &mut Vec<ReadEvent<'a>>,
    ) -> TickReport {
        self.poll_storage_turn(now, out, false, &mut Plain)
    }

    /// This variant of [`poll_storage_prepared`](Self::poll_storage_prepared) hands each run of a chunk's bytes to `fold`, which folds them into the running checksum that verifies the chunk.
    pub(crate) fn poll_storage_folding(
        &mut self,
        now: u64,
        out: &mut Vec<ReadEvent<'a>>,
        fold: &mut dyn ChunkFold,
    ) -> TickReport {
        self.poll_storage_turn(now, out, false, fold)
    }

    /// Takes the terminals the device hands over, applies each, verifies what is verifiable of the reads that arrived and delivers the outcomes, and its pick releases no submission.
    ///
    /// The soak's deadline collection is its one caller: behind a poll at or past a read's deadline, and behind the close's poll ahead of its cancels, the soak calls it a bounded number of times and then judges its reads, and no call's pick releases a submission. The calls can end at their bound with a completion still posted at the device (`collect_ready` of `crates/kestrike/src/soak/mod.rs`).
    /// The call makes one pick where its output has two spare slots, of at most `terminal_burst` terminals, through the table's reaping poll ([`CommandTable::poll_arrived`]): the driver's [`pick_arrived`](Disk::pick_arrived) reaps the device's completions and releases no command the driver holds written and not yet released, one that the poll ahead of the call submitted among them. The call applies each terminal it took while the output has two spare slots.
    /// It then serves the reads with a submit quota of zero, pass after pass, until the ready set is empty, the output has fewer than two spare slots, or a pass pushed no event and folded no byte; each earlier pass pushed an event or folded a byte, and both are finite.
    /// It is no bounded tick: one call folds every arrived byte, at the most `read_ops * (1 + read_ahead)` read-response buffers, and on a volume that shares tails one tail page for each read besides, so the owner's turn does not call it.
    ///
    /// The call submits no joined run, no Report, no metadata command, no command of a kept grant or of a waiting read and no following read, and it grants no read a command.
    /// It can write one kind of command: the second read ([`second_read`](Self::second_read)) of a read that failed its check or, on the kinds `nvme` and `hdd`, that the device failed or cut short. That submit is the take's own and stands apart from its pick, which releases no submission that waits (I13 of [`Disk`]). On a driver that defers what it accepts, as the shipped SPDK driver does, the second read waits for the next ordinary poll of its queue pair or a `ring`, and no take releases it. A driver that hands a command to its device at the submit sends this one within the take: the trait binds the pick and asks no driver to hold a new submit.
    /// Applying the terminal of a second read that failed as its first read did can change the pool's table of failed ranges (`FailedWrites::record_read`), while the volume is open, not lost and admits the read's authority. For the bytes that failed the check, read again, or for an Unrecovered Read Error, the table can take the command's range and its object. For another failure of the device that is no controller event, or for a short read, it can take a mark of the range's first unit, or the object where a mark of that unit is old enough. The take evicts nothing. A later maintenance call tries to evict an object the table names; where a replacement or another removal took the object first, that call clears the entry and evicts nothing.
    /// It ends a command in two ways, each a local expiry with no submission and no driver abort. Its deadline passes abandon a Report past its deadline ([`authority_deadlines`](Self::authority_deadlines)). A pass ends a read as a tick's does: `TimedOut` at or past the read's own deadline, which detaches that read's outstanding commands in the table, `Lost` on a lost volume and `Quiesced` on a closed one.
    /// The next whole tick keeps the authority's readiness step ([`authority_ready`](Self::authority_ready)), the return of the lent pairs whose fill ended ([`return_ended_lent`](Self::return_ended_lent)), the tails' turn ([`turn_of_tails`](Self::turn_of_tails)), the flush of the open runs, a due Report, the metadata step, a following read, the rewrites' step ([`rewrite_step`](Self::rewrite_step)), and the proof of a quiesce with the failing of the unwound writes behind it. A rewrite's terminal is not left with that step: the take applies it as it applies each terminal it took. This list of what that tick keeps is not whole: it leaves out the command of a kept grant or of a waiting read, which this paragraph opens with, and the tails' clock ([`tails_at`](Self::tails_at)), among others.
    /// A loss the call observes withdraws readiness where it halts the metadata. The call can observe one at its start, behind its pick and where it applies a terminal, and this list of those terminals is not whole: a metadata terminal that loses the volume (`apply_metadata`), and a joined write's `Written` terminal and a Report's terminal, behind each of which the call asks the driver for a loss (`observe_driver_loss`). It can observe one as well behind a second read's submit that the table accepted with a loss recorded. A second read's submit that the device's loss refuses withdraws readiness itself (`lose`), and the call halts no metadata behind it.
    /// `now` is a tick value as [`poll_storage`](Self::poll_storage) takes it.
    pub(crate) fn take_arrived(&mut self, now: u64, out: &mut Vec<ReadEvent<'a>>) -> Taken {
        let armed = self.armed.replace(true);
        let withdrawal = WithdrawOnUnwind(&self.storage.readiness);
        if armed || self.lost_at_turn(out) {
            self.lost = true;
        }
        self.authority_deadlines();
        self.recovery.tick_at(now);
        self.observe_transition();
        if self.lost {
            self.halt_metadata();
        }
        let mut terminals = 0;
        let mut reaped = 0;
        if spare(out) >= 2 {
            self.mark_waiting_at_full_share();
            let (picked, taken) = self.table.poll_arrived(&mut self.scratch);
            self.report.stale += picked.stale as u64;
            reaped = taken;
            self.observe_recorded_loss();
            // Collected terminals apply after a deadline pass that follows their collection.
            if !self.scratch.is_empty() {
                self.authority_deadlines();
            }
            while let Some(terminal) = self.scratch.pop() {
                terminals += 1;
                self.apply(terminal, now);
            }
        }
        while spare(out) >= 2 && self.ready.any() {
            let before = (out.len(), self.report.validated_bytes);
            let (count, first) = (self.reads.len(), self.cursor);
            self.cursor = if first + 1 == count { 0 } else { first + 1 };
            self.serve(now, first, false, 0, out, &mut Plain);
            if before == (out.len(), self.report.validated_bytes) {
                break;
            }
        }
        withdrawal.returned();
        self.armed.set(false);
        self.observe_recovery();
        Taken {
            terminals,
            waiting: !self.scratch.is_empty() || self.ready.any(),
            reaped,
        }
    }

    fn poll_storage_turn(
        &mut self,
        now: u64,
        out: &mut Vec<ReadEvent<'a>>,
        sample: bool,
        fold: &mut dyn ChunkFold,
    ) -> TickReport {
        let armed = self.armed.replace(true);
        let withdrawal = WithdrawOnUnwind(&self.storage.readiness);
        if sample {
            self.authority_deadlines();
        }
        self.authority_ready();
        self.recovery.tick_at(now);
        self.tails_at(now);
        self.observe_transition();
        // Stored only on its transition, so a tick on a live volume reads the flag and writes nothing to it.
        if armed || self.lost_at_turn(out) {
            self.lost = true;
        }
        if self.lost {
            self.halt_metadata();
        }
        let report = self.tick(now, out, fold);
        withdrawal.returned();
        self.armed.set(false);
        if self.lost {
            let _ = self
                .storage
                .readiness
                .apply(super::super::readiness::Event::Withdraw);
        }
        self.observe_recovery();
        report
    }

    /// Whether a turn's call starts on a lost device.
    /// A call whose output has room for a poll reads the table's record: its poll asks the driver once and records the answer ahead of any terminal.
    /// A call with no room for a poll asks the driver here (`CommandTable::lost`), so a call of a turn asks an open table's driver whether or not its output has room.
    #[inline]
    fn lost_at_turn(&self, out: &Vec<ReadEvent<'a>>) -> bool {
        self.table.recorded_loss()
            || (((spare(out) < 2) | (spare(&self.scratch) == 0)) && self.table.lost())
    }

    /// When `observe_recorded_loss` first observes a recorded loss, it sets `self.lost` and calls `halt_metadata`. Later calls return `true` immediately.
    /// `observe_recorded_loss` reads `CommandTable::recorded_loss`, which a poll, an accepted submit, or a quiesce can populate. [`observe_driver_loss`](Self::observe_driver_loss) queries the driver for any loss latched since the last of those operations.
    #[inline]
    pub(crate) fn observe_recorded_loss(&mut self) -> bool {
        self.observe_loss(CommandTable::recorded_loss)
    }

    /// Like [`observe_recorded_loss`](Self::observe_recorded_loss), `observe_driver_loss` halts metadata on newly observed loss. It queries the driver through `CommandTable::lost` to detect loss latched since the table's last record.
    /// `observe_driver_loss` checks the driver after a potentially refused Report or preempt, after driver housekeeping, and after the confirming read samples authority before returning a stored answer.
    pub(super) fn observe_driver_loss(&mut self) -> bool {
        self.observe_loss(CommandTable::lost)
    }

    #[inline]
    fn observe_loss(&mut self, probe: impl FnOnce(&CommandTable<'a, D>) -> bool) -> bool {
        if !self.lost && probe(&self.table) {
            self.lost = true;
            self.halt_metadata();
        }
        self.lost
    }

    /// [`observe_driver_loss`](Self::observe_driver_loss) for a caller outside a turn, for which an unwound tick or close counts as a loss.
    pub(crate) fn observe_loss_between_ticks(&mut self) -> bool {
        if !self.lost && self.is_lost() {
            self.lost = true;
            self.halt_metadata();
        }
        self.lost
    }

    /// Between ticks, an unwound tick or `close` counts as a volume loss.
    pub(super) fn observe_unwound(&mut self) -> bool {
        let armed = self.armed.get();
        self.observe_loss(|_| armed)
    }

    /// If `call` unwinds inside `with_arm`, the volume reads lost from then on.
    /// When `call` returns normally, `with_arm` disarms the withdrawal and restores the arm's prior value.
    pub(super) fn with_arm<V, R>(mut volume: V, call: impl FnOnce(&mut V) -> R) -> R
    where
        V: std::ops::Deref<Target = Self>,
    {
        let storage = volume.storage;
        let earlier = volume.armed.replace(true);
        let withdrawal = WithdrawOnUnwind(&storage.readiness);
        let result = call(&mut volume);
        withdrawal.returned();
        volume.armed.set(earlier);
        result
    }

    /// `lose` records a submit refused for the device's loss and withdraws the attempt.
    pub(super) fn lose(&mut self) {
        self.lost = true;
        let _ = self
            .storage
            .readiness
            .apply(super::super::readiness::Event::Withdraw);
    }

    /// Moves every waiting read into the subset that waits for a command of the read share while the share is full (`share_full`), whatever each read's last submit waited for.
    /// Each call that applies terminals runs this before it takes them from the table, so a command a terminal frees from a full share finds every waiting read marked, and a first submit, a grant or a scan submit that follows waits behind them.
    #[inline]
    fn mark_waiting_at_full_share(&mut self) {
        if self.waiting.any() && self.share_full() {
            self.waiting.share_all();
        }
    }

    /// `pick` returns `true` when a poll with a positive limit finds zero completions and the driver reports its queue drained.
    #[inline(always)]
    pub(super) fn pick(&mut self) -> bool {
        let picked = self.table.poll(&mut self.scratch);
        self.report.stale += picked.stale as u64;
        picked.limit > 0 && picked.delivered + picked.stale == 0 && picked.drained
    }

    fn tick(
        &mut self,
        now: u64,
        out: &mut Vec<ReadEvent<'a>>,
        fold: &mut dyn ChunkFold,
    ) -> TickReport {
        self.parts_due = false;
        self.return_ended_lent();
        self.turn_of_tails();
        let (flushed, full) = self.flush_runs();
        self.mark_waiting_at_full_share();
        let room = spare(out) >= 2;
        let mut drained = false;
        if room {
            drained = self.pick();
            self.observe_recorded_loss();
        }
        self.pick_drained.set(drained);
        // Only `close` moves the table toward `Stopped`, so an open volume skips the proof.
        if self.closed && !self.quiesced {
            let table = self.table.report();
            if table.admission == Admission::Stopped && table.pending + table.abandoned == 0 {
                self.quiesced = true;
            }
        }
        if !room
            || !self.scratch.is_empty()
            || self.quiesced
            || (!self.closed && !self.lost && self.metadata_ready())
            || self.has_step(now)
            || self.authority_report_due()
            || self.rewrites.pending()
        {
            let mut report = self.work(now, out, full, fold);
            report.submitted += flushed;
            report
        } else {
            TickReport {
                submitted: flushed,
                ..TickReport::default()
            }
        }
    }

    /// Whether some read has a step to take: a member of the ready set, a member of the waiting set while the share has room, a deadline a record outside the sets may have reached, or any live record of a lost volume.
    fn has_step(&self, now: u64) -> bool {
        self.reads.live() > 0 && (self.sweeps(now) || self.ready.any() || self.room())
    }

    /// Whether a waiting read may submit: one is waiting and the read share has a free slot (`share_full` is false).
    fn room(&self) -> bool {
        self.waiting.any() && !self.share_full()
    }

    /// Whether a tick visits every live record: at or past `next_deadline`, or once the volume was lost, which ends a read waiting for a grant `Lost`.
    fn sweeps(&self, now: u64) -> bool {
        now >= self.next_deadline || self.lost
    }

    /// Applies the taken terminals, fails the unwound writes once the stop is proven, then, when the call serves, with output room and a live read, advances the cursor and serves the reads from its old value while the output has room.
    /// Out of line so a tick with nothing to do stays a short straight path.
    /// When `flush_runs` returns `full` as true, Report, metadata, and read submissions share a zero budget for the rest of the tick.
    #[inline(never)]
    fn work(
        &mut self,
        now: u64,
        out: &mut Vec<ReadEvent<'a>>,
        full: bool,
        fold: &mut dyn ChunkFold,
    ) -> TickReport {
        let taken = !self.scratch.is_empty();
        // Deadlines precede collected terminals and a due Report's submission.
        if taken || self.authority_report_due() {
            self.authority_deadlines();
        }
        // The counts stay in registers and the report is built once at the end: a field read back from a freshly zeroed report waits on store forwarding.
        let mut terminals = 0;
        while terminals < self.tick.terminal_burst && spare(out) >= 2 {
            let Some(terminal) = self.scratch.pop() else {
                break;
            };
            terminals += 1;
            self.apply(terminal, now);
        }
        // After a proven stop every mapped terminal was applied once the scratch vector is empty, so a command whose submit unwound came back unmapped.
        let stopped = self.quiesced && self.scratch.is_empty();
        if stopped {
            self.fail_unwound_writes();
        }
        if self.rewrites.any() {
            self.rewrite_step(now, stopped, 0);
        }
        // Metadata submits share the burst ahead of reads, after every terminal of this tick applied.
        let burst = if full { 0 } else { self.tick.submit_burst };
        self.queue_full = false;
        let reports = if full { 0 } else { self.authority_reports() };
        // A Report or a metadata command that the device queue refuses as full ends the tick's submits, as a flush that returned `full` does: the metadata step and the reads behind it submit nothing in this call. The second read of a failed read is the exception: it leaves at a quota of zero.
        let mut refused = std::mem::take(&mut self.queue_full);
        let quota = if refused { 0 } else { burst - reports };
        let metadata = self.metadata_step(quota);
        refused |= std::mem::take(&mut self.queue_full);
        self.observe_recorded_loss();
        let reads = if refused {
            0
        } else {
            burst - metadata - reports
        };
        let (submitted, validated_bytes) = if spare(out) >= 2
            && self.reads.live() > 0
            && (taken || self.quiesced || metadata > 0 || self.has_step(now))
        {
            let (count, first) = (self.reads.len(), self.cursor);
            self.cursor = if first + 1 == count { 0 } else { first + 1 };
            self.serve(now, first, stopped, reads, out, fold)
        } else {
            (0, 0)
        };
        // A second read of a failed one leaves at a quota of zero, so `submitted` can stand one above `reads`.
        let left = reads.saturating_sub(submitted);
        let followed = self.follow(left);
        let rewritten = match self.rewrites.any() {
            true => self.rewrite_step(now, stopped, left.saturating_sub(followed)),
            false => 0,
        };
        TickReport {
            submitted: submitted + metadata + reports + followed + rewritten,
            terminals,
            validated_bytes,
        }
    }

    /// Serves the operations in slot order from `first`, wrapping once, while `out` has at least two spare slots: the ready set, or every live record when `now` reached `next_deadline`, so a `Reading` record, one waiting for a grant or one whose submit unwound can time out, when the volume was lost, so a read waiting for a grant can end, or when `stopped`, so a record whose submit unwound can end.
    /// Then, on an open volume with submit quota left, it submits waiting reads in slot order from the waiting pass's cursor while the read share has a free slot, until a submit finds no room.
    ///
    /// Each visited slot keeps its ready bit only while its stage still has work and moves to the waiting set when its granted command found no room or another read waits for a command of the read share; the call returns the commands it submitted and the bytes its running header and chunk folds took from the budget.
    ///
    /// [`Submission::Busy`] ends submission attempts for the call while verification and outcome delivery continue.
    #[inline(always)]
    fn serve(
        &mut self,
        now: u64,
        first: u32,
        stopped: bool,
        mut quota: u32,
        out: &mut Vec<ReadEvent<'a>>,
        fold: &mut dyn ChunkFold,
    ) -> (u32, usize) {
        let mut budget = self.tick.validate_bytes;
        let mut submitted = 0;
        let kept = self.storage.live_pool().map(|pool| pool.kept());
        let per_read = self.max_chunks as usize;
        let count = self.reads.len();
        let closed = self.closed;
        let every = stopped || self.sweeps(now);
        let mut unvisited = self.reads.live();
        // The lowest deadline of the live records this scan leaves outside the ready set, exact only when the scan visits every live record.
        let mut bound = if every { u64::MAX } else { self.next_deadline };
        let mut finished = true;
        // Slots from the cursor to the end, then from the start up to the cursor.
        let (mut from, mut end) = (first, count);
        loop {
            if spare(out) < 2 || unvisited == 0 {
                finished = unvisited == 0;
                break;
            }
            let next = if every {
                (from < end).then_some(from)
            } else {
                self.ready.next(from, end)
            };
            let Some(slot) = next else {
                if end == first {
                    break;
                }
                (from, end) = (0, first);
                continue;
            };
            from = slot + 1;
            let verifying = self
                .reads
                .generation_of(slot)
                .and_then(|generation| self.reads.get(slot, generation))
                .filter(|record| matches!(record.stage, Stage::Verifying(_) | Stage::Verified(_)))
                .map(|record| {
                    let unlisted = matches!(record.stage, Stage::Verified(_))
                        && !(record.right).is_some_and(|id| listed(self.storage, id));
                    (record.authority, unlisted)
                });
            let authorized = verifying.is_none_or(|(authority, _)| {
                self.admit_authority_at_sample(crate::failover::serving::Operation::Read, authority)
                    .is_ok()
            });
            let unlisted = verifying.is_some_and(|(_, unlisted)| unlisted);
            let verdict = match self.touches.is_some() {
                true => (self.reads.slot(slot))
                    .filter(|record| {
                        matches!(record.stage, Stage::Verifying(_)) && self.rewrite_due(record)
                    })
                    .map(|record| record.right.and_then(|id| self.rewrite_admits(id))),
                false => None,
            };
            let Some((generation, record)) = self.reads.slot_mut(slot) else {
                debug_assert!(every, "a slot with work holds an operation");
                continue;
            };
            unvisited -= 1;
            let deadline = record.deadline;
            if matches!(record.stage, Stage::Reading) && deadline > now {
                debug_assert!(
                    record.token.is_some(),
                    "a reading record holds its command's mapped token"
                );
                bound = bound.min(deadline);
                continue;
            }
            let op = ReadOp { slot, generation };
            record.unmapped &= !stopped;
            if matches!(record.stage, Stage::Ended) {
                record.settle(self.hits.as_mut());
            }
            let outstanding = record.outstanding();
            match record.stage {
                Stage::Ending(_) => {}
                Stage::Ended => {
                    if !outstanding {
                        self.free_read(slot);
                        continue;
                    }
                }
                _ if deadline <= now => {
                    let token = record.token;
                    record.end(ReadStatus::TimedOut);
                    quarantine(&mut self.table, &mut self.report, token);
                    for ahead in record.ahead.tokens() {
                        quarantine(&mut self.table, &mut self.report, Some(ahead));
                    }
                }
                _ if self.lost && (!outstanding || matches!(record.stage, Stage::Verifying(_))) => {
                    record.end(ReadStatus::Lost);
                }
                Stage::Next if closed && !outstanding => {
                    record.stage = Stage::Ending(ReadStatus::Quiesced);
                }
                Stage::Verifying(_) if !authorized || (closed && record.owes_page()) => {
                    record.end(ReadStatus::Quiesced);
                }
                Stage::Verified(_) if !authorized || closed || unlisted => {
                    record.stage = Stage::Ending(ReadStatus::Quiesced);
                }
                Stage::Verified(_) => {
                    let mut tables = ChunkTables {
                        crcs: &mut self.crcs[slot as usize * per_read..][..per_read],
                        window_crcs: &mut self.window_crcs,
                        windows: self.read_windows as usize,
                    };
                    released(record, &mut tables, op, out);
                }
                Stage::Verifying(_) => {
                    let mut tables = ChunkTables {
                        crcs: &mut self.crcs[slot as usize * per_read..][..per_read],
                        window_crcs: &mut self.window_crcs,
                        windows: self.read_windows as usize,
                    };
                    let hold = verdict == Some(Some(true));
                    let mut checked = verify(
                        record,
                        &mut tables,
                        (&self.record, self.crc, kept),
                        &mut budget,
                        (op, hold),
                        out,
                        (&mut *fold, self.hits.as_mut()),
                    );
                    if record.row_arrived() {
                        checked = match join_row(record, self.crc) {
                            Joined::Row => verify(
                                record,
                                &mut tables,
                                (&self.record, self.crc, kept),
                                &mut budget,
                                (op, hold),
                                out,
                                (&mut *fold, self.hits.as_mut()),
                            ),
                            Joined::Ended(checked) => checked,
                        };
                    }
                    match checked {
                        Checked::Passed => {}
                        Checked::Failed(failed) => self.seconds.note(slot, failed, true),
                        Checked::Again => {
                            record.read_again();
                            if let Some((kept, id)) = kept.zip(record.right) {
                                kept.refuse(id);
                                self.tails.refuse_row(id);
                            }
                            self.report.kept_refused += 1;
                        }
                    }
                    if verdict == Some(Some(false))
                        && matches!(record.stage, Stage::Ending(ReadStatus::Complete))
                        && let Some(touches) = self.touches.as_mut()
                    {
                        touches.gave_up();
                    }
                    if matches!(record.stage, Stage::Rewrite(Some(_))) {
                        let command = record.command;
                        let range = (self.descriptor).device_range(
                            command.start_unit,
                            command.offset,
                            command.len,
                        );
                        let begun = (record.right.zip(command.span()).zip(range)).is_some_and(
                            |((object, span), range)| {
                                self.rewrites.begin(Rewrite {
                                    read: op,
                                    object,
                                    span,
                                    range,
                                    due: now,
                                    token: None,
                                    submitting: false,
                                    quarantined: false,
                                })
                            },
                        );
                        match begun {
                            true => self.write_held += 1,
                            false => {
                                if let Some(buffer) = record.rewrite_buffer() {
                                    record.stage = Stage::Verified(buffer);
                                }
                            }
                        }
                    }
                }
                _ => {}
            }
            // A current command that handed off with chunks left hands the read to its oldest command ahead, which keeps the read's order.
            if matches!(record.stage, Stage::Next)
                && let Some(ahead) = record.ahead.pop_front()
            {
                record.command = ahead.command;
                record.token = ahead.token;
                record.stage = match ahead.arrived {
                    Some(Ok(done)) => Stage::Verifying(Verifying {
                        done,
                        cursor: ahead.command.first,
                        fed: 0,
                        running: self.crc.start(),
                    }),
                    Some(Err(status)) => Stage::Ending(status),
                    None => Stage::Reading,
                };
                // While another read waits for a command of the read share, the command ahead joins the waiting set for the waiting pass.
                let wants = record.granted() && quota > 0 && self.can_read_ahead(slot);
                let behind = wants && self.waiting.share_other(slot);
                let together = self.waits_side_by_side(slot);
                let ahead = (wants && !behind && !together).then(|| self.submit_next_ahead(slot));
                match ahead {
                    Some(Submission::Submitted) => {
                        submitted += 1;
                        quota -= 1;
                    }
                    Some(Submission::Busy) => quota = 0,
                    Some(Submission::Deferred | Submission::Ended) | None => {}
                }
                let Some((_, record)) = self.reads.slot_mut(slot) else {
                    continue;
                };
                let place = record.place(closed);
                let checked = record.checked(self.hits.as_ref()) && fold.holds_another();
                if matches!(record.stage, Stage::Reading) {
                    bound = bound.min(deadline);
                }
                self.place(slot, place);
                match ahead {
                    Some(Submission::Busy) if self.share_full() => self.waiting.wait(slot, true),
                    Some(_) => self.waiting.unshare(slot),
                    None if behind => self.waiting.wait(slot, true),
                    None => {}
                }
                // Revisiting `slot` lets the same call take the next command when its check has already finished.
                if checked {
                    (from, unvisited) = (slot, unvisited + 1);
                }
                continue;
            }
            match record.stage {
                Stage::Ending(status) => {
                    record.grants = 0;
                    let info = record.info();
                    out.push(ReadEvent::Done { op, info, status });
                    let report = &mut self.report;
                    match status {
                        ReadStatus::Cancelled => report.cancelled += 1,
                        ReadStatus::TimedOut => report.timed_out += 1,
                        ReadStatus::HeaderMismatch(mismatch) => {
                            report.header_mismatch += 1;
                            // A first extent's header naming another key: a fingerprint false
                            // positive or a stale record of another key at the extent;
                            // a later extent's locator comes from the object's block.
                            report.lookup_false_positives += u64::from(
                                mismatch == HeaderMismatch::Key
                                    && record.expected.position.index == 0,
                            );
                        }
                        ReadStatus::ChunkMismatch { .. } => report.chunk_mismatch += 1,
                        ReadStatus::Complete => {
                            report.complete += 1;
                            let expected = &record.expected;
                            report.complete_earlier +=
                                u64::from(expected.identity.session != expected.reader);
                            self.recovery.completed_read(&self.storage.readiness);
                        }
                        _ => {}
                    }
                    if !self.seconds.any() {
                        if record.outstanding() || self.rewrites.of_read(slot) {
                            record.ahead.keep_outstanding();
                            record.stage = Stage::Ended;
                            let place = record.place(closed);
                            self.place(slot, place);
                        } else {
                            self.free_read(slot);
                        }
                        continue;
                    }
                    record.stage = Stage::Ended;
                    let sent = self.report.reads_submitted;
                    self.second_read(slot, status);
                    let second = u32::from(self.report.reads_submitted != sent);
                    submitted += second;
                    quota = quota.saturating_sub(second);
                    let reading = self.seconds.reading(slot);
                    match self.reads.slot_mut(slot) {
                        Some((_, record)) if reading || record.outstanding() => {
                            record.ahead.keep_outstanding();
                            let place = record.place(closed);
                            self.place(slot, place);
                        }
                        _ => self.free_read(slot),
                    }
                    continue;
                }
                Stage::Next if !closed && record.granted() && !record.unmapped && quota > 0 => {
                    // While another read waits for a command of the read share, the next command joins the waiting set for the waiting pass.
                    if self.waiting.share_other(slot) {
                        bound = bound.min(deadline);
                        self.place(slot, Place::Waiting);
                        self.waiting.wait(slot, true);
                        continue;
                    }
                    if self.waits_side_by_side(slot) {
                        bound = bound.min(deadline);
                        self.place(slot, Place::Waiting);
                        continue;
                    }
                    let sent = self.report.reads_submitted;
                    let submission = self.submit_next(slot);
                    let place = match submission {
                        Submission::Submitted => {
                            let sent = (self.report.reads_submitted - sent) as u32;
                            submitted += sent;
                            quota = quota.saturating_sub(sent);
                            // The command is outstanding, so the record waits for its terminal under the bound.
                            bound = bound.min(deadline);
                            (self.reads.slot(slot))
                                .map_or(Place::Outside, |read| read.place(closed))
                        }
                        Submission::Busy => {
                            quota = 0;
                            bound = bound.min(deadline);
                            Place::Waiting
                        }
                        Submission::Deferred => {
                            bound = bound.min(deadline);
                            Place::Waiting
                        }
                        // The refusal decided the outcome, which the next tick delivers.
                        Submission::Ended => Place::Ready,
                    };
                    self.place(slot, place);
                    match submission {
                        Submission::Busy if self.share_full() => self.waiting.wait(slot, true),
                        Submission::Busy | Submission::Deferred => self.waiting.unshare(slot),
                        Submission::Submitted | Submission::Ended => {}
                    }
                    continue;
                }
                _ => {}
            }
            // A suspended verification keeps its ready bit; a granted command past the burst or without room waits in the waiting set, for a command of the read share when it joins here; a record waiting for its grant or the proven stop leaves both sets; every record outside the ready set has its deadline in the bound.
            let place = record.place(closed);
            if !matches!(place, Place::Ready) && !matches!(record.stage, Stage::Ended) {
                bound = bound.min(deadline);
            }
            self.place(slot, place);
        }
        if !closed && !self.lost && quota > 0 && self.waiting.any() {
            self.submit_waiting(now, &mut quota, &mut bound, &mut submitted);
        }
        // A full scan that stopped early keeps the old bound, which stays at or below the deadline of every unvisited record outside the ready set.
        self.next_deadline = if every && !finished {
            bound.min(self.next_deadline)
        } else {
            bound
        };
        let validated = self.tick.validate_bytes - budget;
        self.report.validated_bytes += validated as u64;
        (submitted, validated)
    }

    /// Submits waiting reads in slot order from `waiting_cursor`, wrapping once, while `quota` and the read share allow, counting each in `submitted`, and stops at the first submit that finds no room.
    /// Each submit moves `waiting_cursor` to the slot after the submitted read and every other outcome leaves it, so the next call's pass starts at or before the read a refusal stopped at, and the reads this call submitted come last in its order.
    /// On a volume whose reads leave side by side the cursor stays on a read until its kept commands are out, and the pass ends at a read whose kept commands do not all fit the share and the pool, or pass a quota that this call has begun to spend.
    /// A submitted read leaves the waiting set with its deadline in `bound`; a refusal that decided the outcome moves the read to the ready set for the next tick to deliver.
    /// A read whose deadline is at or below `now`, one a sweep that stopped for output room left unvisited, submits nothing and keeps its deadline in `bound`, so a later sweep ends it `TimedOut`.
    #[inline(never)]
    fn submit_waiting(&mut self, now: u64, quota: &mut u32, bound: &mut u64, submitted: &mut u32) {
        let (count, first) = (self.reads.len(), self.waiting_cursor);
        let (mut from, mut end) = (first, count);
        while *quota > 0 && !self.share_full() {
            let Some(slot) = self.waiting.next(from, end) else {
                if end == first {
                    break;
                }
                (from, end) = (0, first);
                continue;
            };
            from = slot + 1;
            let Some((_, record)) = self.reads.slot_mut(slot) else {
                self.waiting.set(slot, false);
                continue;
            };
            let deadline = record.deadline;
            if deadline <= now {
                *bound = (*bound).min(deadline);
                continue;
            }
            let ahead = !matches!(record.stage, Stage::Next);
            debug_assert!(
                ahead || (record.granted() && !record.unmapped),
                "a waiting read holds a kept grant for its next command"
            );
            if ahead && !self.ahead_waits(slot) {
                self.waiting.set(slot, false);
                continue;
            }
            // SIDE-BY-SIDE: a read whose kept commands do not all fit ends the pass and stays first in it, marked, so the slots and buffers that come free gather for it and no other read passes it.
            if self.side_by_side
                && let Some(grants) = self.reads.slot(slot).map(|record| record.grants)
                && grants > 1
            {
                if !self.fits_side_by_side(grants, 0) {
                    self.waiting.wait(slot, true);
                    self.waiting_cursor = slot;
                    break;
                }
                if *quota < u32::from(grants) && *submitted > 0 {
                    self.waiting_cursor = slot;
                    break;
                }
            }
            let sent = self.report.reads_submitted;
            let submission = if ahead {
                self.submit_next_ahead(slot)
            } else {
                self.submit_next(slot)
            };
            match submission {
                Submission::Submitted => {
                    let sent = (self.report.reads_submitted - sent) as u32;
                    *submitted += sent;
                    *quota = quota.saturating_sub(sent);
                    *bound = (*bound).min(deadline);
                    // SIDE-BY-SIDE: the read's further kept commands leave ahead of the next slot's, in this call or, where the quota or the share ends here, first in the next one.
                    if self.side_by_side && self.ahead_waits(slot) {
                        (from, self.waiting_cursor) = (slot, slot);
                        continue;
                    }
                    self.waiting.set(slot, self.ahead_waits(slot));
                    self.waiting_cursor = if slot + 1 == count { 0 } else { slot + 1 };
                }
                // The share had room, so the read waits for the table, the device queue or a buffer.
                Submission::Busy => {
                    self.waiting.unshare(slot);
                    break;
                }
                // The read stays in the waiting set for a later tick, waiting for its locator.
                Submission::Deferred => self.waiting.unshare(slot),
                Submission::Ended if ahead => self.waiting.set(slot, false),
                Submission::Ended => {
                    self.place(slot, Place::Ready);
                    if self.lost {
                        break;
                    }
                }
            }
        }
    }

    /// Records `slot`'s membership in the ready and waiting sets; a read whose kept grant waits for its command ahead stays in the waiting set whatever its place, so a tick with room retries that submit.
    /// A read that joins the waiting set here waits for a command of the read share; the caller clears that mark after a submit of the read that found the share with room.
    #[inline]
    pub(super) fn place(&mut self, slot: u32, place: Place) {
        self.ready.set(slot, matches!(place, Place::Ready));
        self.waiting.set(
            slot,
            matches!(place, Place::Waiting) || self.ahead_waits(slot),
        );
    }

    /// Whether the read in `slot` leaves its commands to the waiting pass, which submits them one behind another.
    #[inline]
    pub(super) fn waits_side_by_side(&self, slot: u32) -> bool {
        self.side_by_side && self.waiting.contains(slot)
    }

    pub(super) fn ahead_waits(&self, slot: u32) -> bool {
        (self.read_ahead > 0 || self.shares_tails)
            && self
                .reads
                .generation_of(slot)
                .and_then(|generation| self.reads.get(slot, generation))
                .is_some_and(|record| record.granted())
            && self.can_read_ahead(slot)
    }

    /// Applies one terminal: a Report of the serving machine or a gate command first, else the record its token maps to; a read whose deadline is at or below `now` ends `TimedOut` whatever the terminal says.
    pub(super) fn apply(&mut self, terminal: Terminal<'a>, now: u64) {
        if self.authority_terminal(&terminal) || self.gate_terminal(&terminal) {
            return;
        }
        let token = terminal.token();
        let entry = &mut self.tokens[usize::from(slot_of(token))];
        let Some(mapped) = entry.take_if(|mapped| mapped.token == token) else {
            self.report.stale += 1;
            return;
        };
        if let Terminal::Failed {
            op,
            failure: Failure::Device | Failure::Short { .. },
            ..
        } = &terminal
        {
            match op {
                Operation::Read => self.report.read_errors += 1,
                Operation::Write => self.report.write_errors += 1,
            }
        }
        match mapped.owner {
            Owner::Read(slot) => self.apply_read(slot, terminal, now),
            Owner::Write { slot, span } => self.apply_write(slot, Ending::of(&terminal), span),
            Owner::Run(index) => self.apply_run(index, Ending::of(&terminal)),
            Owner::Metadata(cell) => self.apply_metadata(cell, terminal),
            Owner::Following => self.apply_following(terminal),
            Owner::Rewrite(index) => self.apply_rewrite(index, terminal),
        }
    }

    fn apply_read(&mut self, slot: u32, terminal: Terminal<'a>, now: u64) {
        let Some((generation, record)) = self.reads.slot_mut(slot) else {
            return;
        };
        let token = terminal.token();
        let own = matches!(
            &terminal,
            Terminal::Failed {
                failure: Failure::Device | Failure::Short { .. },
                status,
                ..
            } if ControllerEvent::of_status(*status).is_none()
        );
        if self.seconds.any()
            && let Some(noted) = self.seconds.ended(slot, token)
        {
            let authority = record.authority;
            let ended = matches!(record.stage, Stage::Ended) && !record.outstanding();
            if let Some((_, _, span)) = noted.reading {
                let command = Command {
                    start_unit: span.start_unit(),
                    len: span.len_units().saturating_mul(IO_UNIT as u32),
                    ..Command::default()
                };
                if let Some(touches) = self.touches.as_mut() {
                    counted(touches, self.descriptor, self.session, record, &command);
                }
            }
            debug_assert!(
                self.read_free < self.read_commands,
                "a read terminal applies to a command the share counts"
            );
            self.read_free += 1;
            let arrived = matches!(terminal, Terminal::Read { .. });
            self.report.reads_done += u64::from(arrived);
            self.report.reads_failed += u64::from(!arrived);
            let fault = match (&terminal, noted.failed.crc) {
                (Terminal::Read { done, .. }, Some(crc)) => {
                    (self.crc.checksum(done.bytes()) == crc).then_some(ReadFault::Check)
                }
                (Terminal::Failed { status, .. }, None) if own => {
                    Some(match status.unrecovered_read() {
                        true => ReadFault::Place,
                        false => ReadFault::Path,
                    })
                }
                _ => None,
            };
            let serving = crate::failover::serving::Operation::Read;
            if let Some((_, object, span)) = noted.reading
                && let Some(fault) = fault
                && !self.lost
                && !self.closed
                && self.admit_authority(serving, authority).is_ok()
            {
                let pool = self.storage.pool();
                let recorded = pool.failed_writes.record_read(span, object, fault, now);
                self.report.pairs_refused += u64::from(!recorded && fault != ReadFault::Path);
            }
            if ended {
                self.free_read(slot);
            }
            return;
        }
        if let Some(command) = record.ahead.command_of(token) {
            if let Some(touches) = self.touches.as_mut() {
                counted(touches, self.descriptor, self.session, record, &command);
            }
            debug_assert!(
                self.read_free < self.read_commands,
                "a read terminal applies to a command the share counts"
            );
            self.read_free += 1;
            let arrived = matches!(terminal, Terminal::Read { .. });
            self.report.reads_done += u64::from(arrived);
            self.report.reads_failed += u64::from(!arrived);
            match record.stage {
                // An ending read returns the bytes uninspected, and an ended one frees once no command of it is outstanding.
                Stage::Ending(_) | Stage::Ended => {
                    record.ahead.remove(token);
                    if matches!(record.stage, Stage::Ended) && !record.outstanding() {
                        self.free_read(slot);
                    }
                }
                _ => {
                    let Some(ahead) = record.ahead.find(token) else {
                        return;
                    };
                    ahead.token = None;
                    let command = ahead.command;
                    ahead.arrived = Some(match terminal {
                        Terminal::Read { done, .. } => Ok(Lent::new(done)),
                        Terminal::Failed {
                            failure: Failure::Short { .. },
                            ..
                        } => {
                            self.report.short += 1;
                            Err(ReadStatus::Short)
                        }
                        Terminal::Failed { .. } => Err(ReadStatus::DeviceError),
                        _ => Err(ReadStatus::Quiesced),
                    });
                    if let (Some(layout), Some(hits)) = (record.layout, self.hits.as_mut()) {
                        let position = record.expected.position;
                        let carried = Carried {
                            note: hits.kept(slot, generation),
                            offset: position.offset,
                            total: record.info().map_or(0, |info| info.payload_len()),
                        };
                        record.ahead.hand(&layout, position.index, hits, &carried);
                    }
                    if own {
                        self.seconds.note(slot, Failed::of(&command, None), false);
                    }
                    let verifying = matches!(record.stage, Stage::Verifying(_));
                    if verifying && command.tail == Tail::Page {
                        self.ready.set(slot, true);
                    }
                }
            }
            return;
        }
        record.token = None;
        if let Some(touches) = self.touches.as_mut() {
            let command = &record.command;
            let at_bar = counted(touches, self.descriptor, self.session, record, command);
            let whole = record.whole() && record.command.tail != Tail::Kept;
            touches.source(at_bar, whole, record.command.len);
        }
        debug_assert!(
            self.read_free < self.read_commands,
            "a read terminal applies to a command the share counts"
        );
        self.read_free += 1;
        if let Some(following) = self.following.as_mut()
            && matches!(record.stage, Stage::Reading)
            && record.whole()
        {
            following.read_ended(record.start_unit, record.command.len);
        }
        let arrived = matches!(terminal, Terminal::Read { .. });
        self.report.reads_done += u64::from(arrived);
        self.report.reads_failed += u64::from(!arrived);
        match (&record.stage, terminal) {
            // A deadline that passed first decides the outcome; the buffer returns uninspected, and every command ahead is quarantined.
            (Stage::Reading, _) if record.deadline <= now => {
                record.stage = Stage::Ending(ReadStatus::TimedOut);
                self.ready.set(slot, true);
                for ahead in record.ahead.tokens() {
                    quarantine(&mut self.table, &mut self.report, Some(ahead));
                }
            }
            // A lost volume ends the operation at its command's terminal; the buffer returns uninspected.
            (Stage::Reading, _) if self.lost => {
                record.stage = Stage::Ending(ReadStatus::Lost);
                self.ready.set(slot, true);
            }
            (Stage::Reading, Terminal::Read { mut done, .. }) => {
                let presented = match record.command.tail {
                    Tail::Kept => done.present(record.command.len),
                    Tail::Apart(Row::Kept(len)) => {
                        done.present(record.command.len + u32::from(len))
                    }
                    _ => true,
                };
                if !presented {
                    record.read_again();
                    self.report.kept_refused += 1;
                    self.ready.set(slot, true);
                    return;
                }
                // Verification of these bytes follows the burst's remaining terminals; the hints request the device-written first lines ahead of it.
                let start = done.bytes().as_ptr();
                for line in 0..ARRIVAL_HINTS {
                    hint_read(start.wrapping_add(line * LINE));
                }
                // The read's last terminal subtracts its right from its object's slot word; the write hint requests that word's line ahead of the verification.
                if let Some(id) = record.right {
                    self.storage.pool().prefetch_record(id.slot().0);
                }
                record.stage = Stage::Verifying(Verifying {
                    done: Lent::new(done),
                    cursor: record.command.first,
                    fed: 0,
                    running: self.crc.start(),
                });
                self.ready.set(slot, true);
            }
            // A failed read's buffer returns uninspected, whatever prefix it holds.
            (Stage::Reading, failed) => {
                if own {
                    self.seconds
                        .note(slot, Failed::of(&record.command, None), true);
                }
                record.stage = Stage::Ending(match failed {
                    Terminal::Failed {
                        failure: Failure::Short { .. },
                        ..
                    } => {
                        self.report.short += 1;
                        ReadStatus::Short
                    }
                    Terminal::Failed { .. } => ReadStatus::DeviceError,
                    _ => ReadStatus::Quiesced,
                });
                self.ready.set(slot, true);
            }
            (Stage::Ended, _) if !record.outstanding() => self.free_read(slot),
            // A cancelled read's terminal arrived before its `Done` was delivered; the delivery frees the record.
            _ => {}
        }
    }

    /// Submits the next command of the operation in `slot`, which holds a grant on an open volume, for the grant itself or for a tick spending a kept grant.
    /// Buffer-pool exhaustion, a full read share, `TableFull` or `QueueFull` keeps the operation waiting for room; `Closed` or `Stopped` ends it `Quiesced`, `DeviceLost` or `DeviceGone` `Lost`, and any other refusal `DeviceError`.
    pub(super) fn submit_next(&mut self, slot: u32) -> Submission {
        if self.share_full() {
            return Submission::Busy;
        }
        let Ok(buffer) = self.table.pools().acquire_unclaimed(PoolKind::ReadResponse) else {
            return Submission::Busy;
        };
        match self.submit_read(slot, buffer) {
            Ok(()) => Submission::Submitted,
            Err(Unsubmitted::Locator | Unsubmitted::Rewrite) => Submission::Deferred,
            Err(Unsubmitted::Behind | Unsubmitted::Buffer) => Submission::Busy,
            Err(Unsubmitted::Refused(refusal)) => self.end_refused(slot, refusal),
        }
    }

    fn end_refused(&mut self, slot: u32, refusal: Refusal) -> Submission {
        let status = match refusal {
            refusal if busy(refusal) => return Submission::Busy,
            Refusal::Closed | Refusal::Stopped => ReadStatus::Quiesced,
            refusal if lost(refusal) => {
                self.lose();
                ReadStatus::Lost
            }
            _ => ReadStatus::DeviceError,
        };
        if let Some((_, record)) = self.reads.slot_mut(slot) {
            record.end(status);
        }
        Submission::Ended
    }

    pub(super) fn ask_page(&mut self, slot: u32) {
        if matches!(self.submit_page(slot), Submission::Busy)
            && let Some((_, record)) = self.reads.slot_mut(slot)
        {
            record.grants = record.grants.max(1);
        }
    }

    fn submit_page(&mut self, slot: u32) -> Submission {
        if self.share_full() {
            return Submission::Busy;
        }
        let spare = (self.reads.slot_mut(slot)).and_then(|(_, record)| record.ahead.take_spare());
        let Some(buffer) = spare else {
            unreachable!("a read that owes its page holds the page's buffer")
        };
        let Err(unsubmitted) = self.submit_ahead(slot, buffer) else {
            return Submission::Submitted;
        };
        let Unsubmitted::Refused(refusal) = unsubmitted else {
            unreachable!("a page's command waits for the share, the table and the queue alone")
        };
        let submission = self.end_refused(slot, refusal);
        if matches!(submission, Submission::Ended) {
            self.ready.set(slot, true);
        }
        submission
    }
}

/// Whether `refusal` leaves a read's command waiting for room: the read share is full, the table is full, or the device queue is.
pub(super) fn busy(refusal: Refusal) -> bool {
    matches!(
        refusal,
        Refusal::TableFull { .. }
            | Refusal::Device(SubmitRefusal {
                reason: RefusalReason::QueueFull,
                ..
            })
    )
}

pub(super) fn for_good(refusal: Refusal) -> bool {
    matches!(
        refusal,
        Refusal::Device(SubmitRefusal {
            reason: RefusalReason::NotVerified
                | RefusalReason::InvalidRange
                | RefusalReason::Unsupported,
            ..
        })
    )
}

/// Whether `refusal` is the device queue's own: the device holds as many outstanding commands as it can.
pub(super) fn queue_full(refusal: Refusal) -> bool {
    matches!(
        refusal,
        Refusal::Device(SubmitRefusal {
            reason: RefusalReason::QueueFull,
            ..
        })
    )
}

/// Whether `refusal` reports the device lost, which loses the volume.
pub(super) fn lost(refusal: Refusal) -> bool {
    matches!(
        refusal,
        Refusal::DeviceLost
            | Refusal::Device(SubmitRefusal {
                reason: RefusalReason::DeviceGone,
                ..
            })
    )
}

#[derive(Debug, Clone, Copy)]
pub(super) enum Unsubmitted {
    /// The read keeps its command for a later submission while its sequence locator is unavailable.
    Locator,
    /// The read's first command joins the waiting set while another read waits for a command of the read share; the tick's waiting pass submits the set's members in slot order from its own cursor.
    Behind,
    Rewrite,
    Buffer,
    Refused(Refusal),
}

impl From<Refusal> for Unsubmitted {
    fn from(refusal: Refusal) -> Self {
        Self::Refused(refusal)
    }
}

impl Unsubmitted {
    /// The read keeps its command for later submission while its sequence locator is unavailable, while it waits behind a read that waits for room, or when [`busy`] reports a capacity refusal.
    pub(super) fn waits(self) -> bool {
        match self {
            Self::Locator | Self::Behind | Self::Rewrite | Self::Buffer => true,
            Self::Refused(refusal) => busy(refusal),
        }
    }
}

impl<'a, P: Platform, D: Disk> Volume<'_, 'a, P, D> {
    /// Submits the read in `slot`'s next command ahead, after its current command and any already ahead, for a grant or for a kept grant the tick spends.
    /// An empty pool or a submit refused as full is `Busy`; any other refusal is `Ended`, keeps the grant for the read's next command, and `DeviceLost` or `DeviceGone` loses the volume.
    pub(super) fn submit_next_ahead(&mut self, slot: u32) -> Submission {
        if self.shares_tails && self.reads.slot(slot).is_some_and(ReadRecord::owes_page) {
            return self.submit_page(slot);
        }
        let Ok(buffer) = self.table.pools().acquire_unclaimed(PoolKind::ReadResponse) else {
            return Submission::Busy;
        };
        match self.submit_ahead(slot, buffer) {
            Ok(()) => Submission::Submitted,
            Err(Unsubmitted::Locator | Unsubmitted::Rewrite) => Submission::Deferred,
            Err(Unsubmitted::Behind | Unsubmitted::Buffer) => Submission::Busy,
            Err(Unsubmitted::Refused(refusal)) if busy(refusal) => Submission::Busy,
            Err(Unsubmitted::Refused(refusal)) if lost(refusal) => {
                self.lose();
                Submission::Ended
            }
            Err(Unsubmitted::Refused(_)) => Submission::Ended,
        }
    }
}

#[derive(Clone, Copy)]
pub(super) enum Submission {
    Submitted,
    /// No command is outstanding and the operation waits for room: the pool was empty, the read share is full, or the table or the device queue refused the command as full.
    Busy,
    /// The read awaits its sequence locator before submitting a command.
    Deferred,
    /// No command is outstanding and the refusal decided the operation's outcome; for a command ahead, the refusal ended the attempt and the grant stays kept for the read's next command.
    Ended,
}

/// Where verifying a command's arrived bytes stopped.
enum Verdict {
    /// The byte budget ran out before the item in progress was folded.
    Suspended,
    /// The operation ends with the header-check failure this `HeaderMismatch` identifies.
    Header(HeaderMismatch),
    /// Every chunk the command holds verified.
    Verified,
    /// Chunk `index` failed its checksum.
    Mismatch { index: u32 },
}

/// A planted defect of the identity check: an extent index and an assignment from a stored record's identity to the
/// expected one. [`verify`] runs the assignment ahead of `check_header` where the extent's index is at least the
/// planted one and `claim_header` succeeds.
#[cfg(test)]
pub(crate) type Unread = (u32, fn(&mut RecordIdentity, &RecordIdentity));

#[cfg(test)]
thread_local! {
    pub(crate) static UNREAD: std::cell::Cell<Option<Unread>> = const { std::cell::Cell::new(None) };
}

#[cfg(test)]
fn unread(
    mut expected: ExpectedHeader,
    config: &ValidRecordConfig,
    crc: Crc32c,
    bytes: &[u8],
) -> ExpectedHeader {
    if let Some((from, assign)) = UNREAD.get()
        && expected.position.index >= from
        && let Ok(claimed) = claim_header(crc, config, bytes)
    {
        assign(&mut expected.identity, &claimed.identity);
    }
    expected
}

/// What [`verify`] leaves its caller to do.
enum Checked {
    Passed,
    /// The command's check failed, and the volume notes the command for one second read.
    Failed(Failed),
    /// The last chunk failed over the kept bytes, and the read takes the unit from the device.
    Again,
}

/// Verifies the arrived bytes of one operation, folding at most `budget` bytes into its running header and chunk checksums: the header first, then each chunk in order, handing off the buffer's chunks once all of them verified or the first failing one ended the operation; an extent that hands off its last chunk with an extent following advances the read to it.
///
/// The current extent's header fields name its layout, checked against the extent's index and units, any lengths an earlier extent verified, the extent's end, the read's extent count and `config` before its crc is folded over the span they derive; the layout is fixed only once that crc and the identity verified.
fn verify<'a>(
    record: &mut ReadRecord<'a>,
    tables: &mut ChunkTables<'_>,
    (config, crc, kept): (&ValidRecordConfig, Crc32c, Option<Kept<'_>>),
    budget: &mut usize,
    (op, hold): (ReadOp, bool),
    out: &mut Vec<ReadEvent<'a>>,
    (folds, hits): (&mut dyn ChunkFold, Option<&mut HitChecks>),
) -> Checked {
    let follows = record.extent_follows();
    let extents = record
        .sequence
        .map_or(1, |sequence| u64::from(sequence.count));
    let ReadRecord {
        expected,
        end,
        layout,
        next_chunk,
        command,
        stage,
        ahead,
        right,
        ..
    } = &mut *record;
    let Stage::Verifying(verifying) = stage else {
        return Checked::Passed;
    };
    let Verifying {
        done,
        cursor,
        fed,
        running,
    } = verifying;
    let bytes = done.held().bytes();
    let folded = *fed;
    // `fold` returns the CRC once it consumes all of `range`. For `payload = None`, it treats the header CRC field as zero. For `Some(start)`, `start` is the chunk's starting offset in the object payload; `folds.fold` receives each piece's starting offset in that payload.
    let mut fold = |folds: &mut dyn ChunkFold, range: Range<usize>, payload: Option<u64>| {
        let take = (range.len() - *fed).min(*budget);
        let piece = range.start + *fed..range.start + *fed + take;
        match payload {
            None => feed_header(running, &bytes[..range.end], piece),
            Some(start) if take > 0 => {
                folds.fold(op, start + *fed as u64, *fed == 0, &bytes[piece], running)
            }
            Some(_) => {}
        }
        *fed += take;
        *budget -= take;
        if *fed < range.len() {
            return None;
        }
        *fed = 0;
        Some(mem::replace(running, crc.start()).finish())
    };
    let verdict = 'verdict: {
        let (verified, begins) = match *layout {
            Some(verified) => (verified, folded == 0),
            None => {
                let apart = command.tail.apart();
                let claimed = match apart {
                    true => config.claimed_past(bytes, expected.len_units),
                    false => config.claimed_whole(
                        bytes,
                        (expected.position.index, expected.len_units),
                        expected.lengths,
                    ),
                };
                let claimed = match claimed {
                    Ok(claimed) => claimed,
                    Err(mismatch) => break 'verdict Verdict::Header(mismatch),
                };
                // `end` bounds the read. The header's combined metadata and body length must span the object's extent count.
                let len = u64::from(claimed.metadata_len()) + u64::from(claimed.body_len());
                if !apart && (claimed.record_len() > *end || extent_count(len) != extents) {
                    break 'verdict Verdict::Header(HeaderMismatch::Lengths {
                        metadata_len: claimed.metadata_len(),
                        body_len: claimed.body_len(),
                    });
                }
                // A header past the arrived bytes folds what arrived and fails `Truncated` below.
                let span = 0..claimed.header_bytes().min(bytes.len());
                let Some(computed) = fold(&mut *folds, span, None) else {
                    break 'verdict Verdict::Suspended;
                };
                #[cfg(test)]
                let (expected, named) = (&unread(*expected, config, crc, bytes), &mut *expected);
                let header = match check_header(crc, bytes, &claimed, expected, computed) {
                    Ok(header) => header,
                    Err(mismatch) => break 'verdict Verdict::Header(mismatch),
                };
                #[cfg(test)]
                let expected = named;
                expected.lengths = Some((claimed.metadata_len(), claimed.body_len()));
                debug_assert!(claimed.chunk_count() as usize <= tables.crcs.len());
                for (slot, index) in tables.crcs.iter_mut().zip(0..claimed.chunk_count()) {
                    *slot = header.chunk_crc(index);
                }
                command.end = command.chunks_end(&claimed);
                *next_chunk = command.end;
                // Commands submitted ahead in this extent before the header verified each start at the previous command's end window, so their chunks follow in order; a command ahead in a later extent waits for that extent's own header.
                let mut end = command.end;
                let extent = command.extent;
                for ahead in ahead.iter_mut().filter(|ahead| {
                    ahead.command.extent == extent && ahead.command.tail != Tail::Page
                }) {
                    ahead.command.first = end;
                    ahead.command.end = ahead.command.chunks_end(&claimed);
                    end = ahead.command.end;
                }
                *next_chunk = end;
                *layout = Some(claimed);
                (claimed, true)
            }
        };
        match command.tail {
            Tail::Apart(Row::Wanted) => break 'verdict Verdict::Suspended,
            Tail::Apart(Row::Kept(len))
                if verified.record_len() != u64::from(command.len) + u64::from(len) =>
            {
                return Checked::Again;
            }
            _ => {}
        }
        if let Some(hits) = hits {
            let begins = begins && *cursor == command.first && *cursor < command.end;
            let current = begins && command.wants(&verified, *cursor, done);
            let handed = (current || ahead.wants(&verified, command.extent)) && {
                let note = folds.note(op);
                hits.keep(op.slot, op.generation, note);
                let carried = Carried {
                    note,
                    offset: expected.position.offset,
                    total: expected
                        .lengths
                        .map_or(0, |(metadata, body)| u64::from(metadata) + u64::from(body)),
                };
                let handed = current && command.hand(&verified, *cursor, done, hits, &carried);
                ahead.hand(&verified, command.extent, hits, &carried);
                handed
            };
            if handed {
                break 'verdict Verdict::Suspended;
            }
            match done.settle(hits) {
                Settled::Free | Settled::Ended => {}
                Settled::Out => break 'verdict Verdict::Suspended,
                Settled::Back(back) => {
                    debug_assert_eq!(back.sums.len(), (command.end - *cursor) as usize);
                    if let Some(note) = back.note {
                        let span = verified.chunks(*cursor, command.end);
                        let at = expected.position.offset;
                        let range = at + span.start..at + span.end;
                        folds.handed(op, range, note, &back.result(), back.rest().as_ref());
                    }
                    for sum in back.sums {
                        let index = *cursor;
                        if sum.load(std::sync::atomic::Ordering::Relaxed)
                            != tables.crcs[index as usize]
                        {
                            break 'verdict Verdict::Mismatch { index };
                        }
                        *cursor = index + 1;
                    }
                }
            }
        }
        while *cursor < command.end {
            let index = *cursor;
            let span = verified.chunks(index, index + 1);
            let range = command.in_buffer(&verified, &span);
            let start = expected.position.offset + span.start;
            let Some(computed) = fold(&mut *folds, range, Some(start)) else {
                break 'verdict Verdict::Suspended;
            };
            if computed != tables.crcs[index as usize] {
                break 'verdict Verdict::Mismatch { index };
            }
            *cursor = index + 1;
        }
        Verdict::Verified
    };
    let noted = (matches!(verdict, Verdict::Header(_) | Verdict::Mismatch { .. })
        && !(matches!(verdict, Verdict::Header(_)) && config.other_format(bytes)))
    .then(|| {
        let read = match command.tail.apart() {
            true => &bytes[..command.len as usize],
            false => bytes,
        };
        Failed::of(command, Some(crc.checksum(read)))
    });
    let (upto, failed) = match verdict {
        Verdict::Suspended => return Checked::Passed,
        Verdict::Header(mismatch) => {
            *stage = Stage::Ending(ReadStatus::HeaderMismatch(mismatch));
            return noted.map_or(Checked::Passed, Checked::Failed);
        }
        Verdict::Mismatch { index }
            if matches!(command.tail, Tail::Kept | Tail::Apart(Row::Kept(_)))
                && layout.is_some_and(|layout| index + 1 == layout.chunk_count()) =>
        {
            return Checked::Again;
        }
        Verdict::Mismatch { index } => (index, Some(ReadStatus::ChunkMismatch { index })),
        Verdict::Verified => (command.end, None),
    };
    let Some(verified) = *layout else {
        unreachable!("chunks verify only under a verified header")
    };
    let last = upto == verified.chunk_count();
    let units = match command.tail {
        Tail::Open => Some(expected.len_units),
        Tail::Apart(Row::Read) => Some(expected.len_units + 1),
        _ => None,
    };
    if let (None, true, Some(units), Some(kept), Some(id)) = (failed, last, units, kept, *right)
        && command.offset == 0
        && command.first == 0
        && let Some(len) = kept_len(verified.record_len(), units, kept.1)
        && let Some(start) = (verified.record_len() as usize).checked_sub(usize::from(len))
        && let Some(bytes) = bytes.get(start..start + usize::from(len))
    {
        kept.store(id, bytes);
    }
    if hold && failed.is_none() && last && !follows {
        if let Some(verifying) = take(stage, Stage::Next) {
            *stage = Stage::Rewrite(Some(verifying.done.into_held().into_buffer()));
        }
        return Checked::Passed;
    }
    let next = match failed {
        Some(status) => Stage::Ending(status),
        None if last && !follows => Stage::Ending(ReadStatus::Complete),
        None => Stage::Next,
    };
    if let Some((range, chunk)) =
        take(stage, next).and_then(|v| v.hand_off(command, &verified, expected, upto, tables))
    {
        out.push(ReadEvent::Chunk {
            op,
            info: VerifiedReadInfo::new(expected.identity, &verified),
            range,
            chunk,
        });
    }
    // An extent that handed off its last chunk passes the read to the next.
    if failed.is_none() && last && follows {
        record.advance(&verified);
    }
    noted.map_or(Checked::Passed, Checked::Failed)
}

enum Joined {
    Row,
    Ended(Checked),
}

/// `join_row` appends the tail-page row after the record's units. On failure, the read ends with the tail page as the failed command.
fn join_row(record: &mut ReadRecord<'_>, crc: Crc32c) -> Joined {
    let (Some(layout), Some(page)) = (record.layout, record.ahead.pop_front()) else {
        unreachable!("the row is joined behind its record's header and its page's arrival")
    };
    let shared = match page.arrived {
        Some(Ok(shared)) => shared.into_held(),
        arrived => {
            record.command = page.command;
            let status = arrived.and_then(Result::err);
            record.end(status.unwrap_or(ReadStatus::DeviceError));
            return Joined::Ended(Checked::Passed);
        }
    };
    let identity = &record.expected.identity;
    let len = layout.record_len() - u64::from(record.command.len);
    let Some(place) = TailPlace::new(page.command.start_unit) else {
        unreachable!("the page's command was planned from a place")
    };
    let (word, session) = (identity.allocation, identity.session);
    let mismatch = match open_row(crc, shared.bytes(), place, word, session, len as u8) {
        Ok(row) => {
            let ReadRecord { stage, command, .. } = record;
            if let Some(verifying) = take(stage, Stage::Next) {
                let mut done = verifying.done.into_held();
                assert!(
                    done.join(row),
                    "the read's admission leaves room behind its units"
                );
                *stage = Stage::Verifying(Verifying {
                    done: Lent::new(done),
                    ..verifying
                });
            }
            command.tail = Tail::Apart(Row::Read);
            return Joined::Row;
        }
        Err(mismatch) => mismatch,
    };
    let failed = Failed::of(&page.command, Some(crc.checksum(shared.bytes())));
    record.command = page.command;
    record.end(ReadStatus::ChunkMismatch { index: 0 });
    Joined::Ended(match mismatch {
        RowMismatch::Header(
            HeaderMismatch::Version { .. } | HeaderMismatch::ChunkParameters { .. },
        ) => Checked::Passed,
        _ => Checked::Failed(failed),
    })
}

/// Cancels `token`'s command in `table`, which quarantines its buffer until its terminal, and counts the quarantine in `report`.
/// The table refuses the cancel once its admission is closed or stopped and for a command whose terminal is already in the scratch vector; that command stays attached, and its terminal ends it the same way.
pub(super) fn quarantine<D: Disk>(
    table: &mut CommandTable<'_, D>,
    report: &mut VolumeReport,
    token: Option<CommandToken>,
) {
    if let Some(token) = token
        && table.cancel(token).is_ok()
    {
        report.quarantines += 1;
    }
}

/// Replaces a verifying stage with `next` and returns what it was verifying.
fn take<'a>(stage: &mut Stage<'a>, next: Stage<'a>) -> Option<Verifying<'a>> {
    match mem::replace(stage, next) {
        Stage::Verifying(verifying) => Some(verifying),
        _ => None,
    }
}

fn counted(
    touches: &mut Touches,
    descriptor: &PoolDescriptor,
    session: u64,
    record: &ReadRecord<'_>,
    command: &Command,
) -> bool {
    let len = match command.tail {
        Tail::Kept => record.expected.len_units.saturating_sub(1) * IO_UNIT as u32,
        Tail::Device | Tail::Open | Tail::Apart(_) | Tail::Page => command.len,
    };
    let Some(range) = descriptor.device_range(command.start_unit, command.offset, len) else {
        return false;
    };
    let units = match record.sequence {
        Some(_) => u32::MAX,
        None => record.expected.len_units,
    };
    let object = (record.right)
        .filter(|_| command.tail != Tail::Page)
        .map(|id| (id.slot().0, units));
    touches.read(object, session, range.start(), range.byte_len())
}

fn released<'a>(
    record: &mut ReadRecord<'a>,
    tables: &mut ChunkTables<'_>,
    op: ReadOp,
    out: &mut Vec<ReadEvent<'a>>,
) {
    let Some(layout) = record.layout else {
        record.stage = Stage::Ending(ReadStatus::Quiesced);
        return;
    };
    let Some(buffer) = record.verified_buffer() else {
        return;
    };
    let upto = layout.chunk_count();
    if let Some((range, chunk)) = exposed(
        buffer,
        &record.command,
        &layout,
        &record.expected,
        upto,
        tables,
    ) {
        out.push(ReadEvent::Chunk {
            op,
            info: VerifiedReadInfo::new(record.expected.identity, &layout),
            range,
            chunk,
        });
    }
}
