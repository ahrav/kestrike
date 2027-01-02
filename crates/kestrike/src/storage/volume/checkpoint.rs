//! The tenure's checkpoint-unit commands: a capture's unit writes and read-backs through the metadata owner's unit
//! cells, which hold one checkpoint-unit command at a time, or two while the pass pairs them, each admitted only
//! while the serving table admits the checkpoint-unit kind, which it does in Serving alone, and a write only of a
//! staged checkpoint's retained unit bytes to the slot the tenure's possibly-named set reserved for that stage, before
//! its Publish (`ReservedBeforeWrite`, `SlotNotOverwrittenWhileNamed`). A unit command runs once: a device failure, a
//! refusal or the volume's end yields `UnitDone::Failed`, and a retry stages the same retained bytes again.
//!
//! [`Volume::stage_unit_run`] stages one write command for consecutive units in the stage's reserved slot, and
//! [`Volume::stage_unit_read_run`] stages one read-back command for consecutive units; each carries at most
//! [`Volume::pass_run`] units. A read-back's staging zeroes its buffer over the whole run, and
//! [`Volume::take_unit_at`] compares each unit of the run with the stage's unit of that number.
//!
//! RUN-BY-TURNS: a staging or a [`Volume::take_unit_at`] moves at most [`TURN_UNITS`] units of a run between the stage
//! and a buffer, so a longer run keeps the owner's thread no longer in one turn. A write goes to the device once its
//! buffer holds every unit, and a read-back's result is given once every unit is compared.
//!
//! JOINED-RUNS: on a device whose kind joins runs (`AttachShape::joins_runs`) the pass holds a run's read-back until
//! the write of the run behind it has its buffer full, so the two leave in one tick, the read-back first. The recovery
//! I/O share then has bulk room for both.
//!
//! The journal cell carries the tenure's suffix blocks beside the unit cells, so a block write and a unit command
//! can be outstanding together (UNIT-BESIDE-JOURNAL, the `metadata` module). A block write is admitted under the checkpoint-unit kind, its failure keeps the block queued with
//! its payload for the next stage, which encodes the same bytes (UNIQUE-BLOCK), and only its `Written` terminal,
//! which the persistence profile makes the block's persistence, advances the log's durable prefix, which the tick
//! then publishes to the journal words' prefix word (HOLD-UNTIL-DURABLE).
//! `stage_delta` tests the log's pair once, ahead of every use of the log: it gives a block's result and its next stage to a log whose `tenure()` is the volume's `tenure_pair()`, or `None` for a log that never opened, and whose `layout()` is `None` or a layout the volume admits. For a log opened under a different pair or over another layout, and for a log that opened and holds no pair, it ends the metadata `MetadataFailed` ahead of both and ahead of the cleanup of a poisoned capture mutex, which closes the log.
//!
//! Prefix unit `u` lies at byte `u * UNIT_LEN` of the metadata area, and the possibly-named set's recorded layout
//! maps unit `j` of slot `k` to prefix unit `9 + k * S + j` (`FIRST_SLOT_UNIT + k * S + j`). A unit command and a
//! suffix block take their address only from the layout [`Volume::admits_layout`] admits: the one layout the
//! attach bound, which is the layout of the volume record the tenure's restart, takeover or fresh activation
//! judged, and the layout a warm load reads under. A volume whose attach bound no layout stages no unit command
//! and drains no suffix block.
//!
//! A capture's whole-cut encode runs as one recovery-helper job ([`Volume::encode`]). The owner thread reserves the
//! stage's slot in the tenure's possibly-named set before the dispatch, and the job carries that reservation and
//! the cut alone, so the set stays with the thread that holds it (`PossNamedCoversStore`) while the encode runs.

use std::sync::atomic::Ordering;

use crate::failover::records::Layout;
use crate::failover::serving::MetadataKind;
use crate::net::ownership::Shard;

use super::super::capture::RESTS;
#[cfg(test)]
use super::super::checkpoint::PossiblyNamed;
use super::super::checkpoint::{Cut, Reservation, StageRefusal, StagedCheckpoint, UnitTerms};
use super::super::device::{AttachShape, BlockWrite, Buffer, DeviceRange, Disk, PoolKind};
use super::super::ledger::EngineBudget;
use super::super::os::Platform;
use super::super::record::Crc32c;
use super::super::recovery::IoClass;
use super::super::recovery::checkpoint::{UNIT_LEN, Units};
use super::super::recovery::io_share::RESERVE;
use super::attach::Volume;
pub(crate) use super::helpers::Panicked;
use super::helpers::{Charge, Helpers, Job, Output};
use super::metadata::{Command, JOURNAL, ROOT, Target, UNITS};

/// The most units one call copies into a run's buffer or compares with the stage (RUN-BY-TURNS): a whole run on `ebs`
/// and `nvme`, whose longest command is 262,144 bytes.
pub(super) const TURN_UNITS: u32 = 64;

/// A capture pass's whole-cut encode: [`StagedCheckpoint::encode`] of the walk's copy `cut` into the slot
/// `reservation` holds, which the owner thread reserved in the tenure's possibly-named set before the dispatch. The
/// `input` bytes the cut holds outside the capture policy's side-list charge, the encoded units and the kept unit
/// buffers are checked together against `budget`, since the job holds them all.
#[derive(Debug)]
pub(crate) struct Encode {
    pub(crate) reservation: Reservation,
    pub(crate) cut: Cut,
    pub(crate) input: usize,
    pub(crate) budget: EngineBudget,
    /// The unit buffers the tenure kept from its last pass, which the encode writes before it allocates any.
    pub(crate) kept: Units,
}

/// An encode's terminal: the stage, or the refusal with the reservation for the set's holder to release, the cut,
/// emptied, whose chunks the tenure's next walk fills, and the kept unit buffers the stage did not take.
#[derive(Debug)]
pub(crate) struct Encoded {
    pub(crate) staged: Result<StagedCheckpoint, (StageRefusal, Reservation)>,
    pub(crate) cut: Cut,
    /// Empty after a refused stage: a refusal frees the kept buffers on the helper.
    pub(crate) kept: Units,
    /// The name of the thread that ran the encode.
    #[cfg(test)]
    pub(crate) thread: Option<String>,
}

impl Encode {
    pub(super) fn run(mut self, seal: (Crc32c, BlockWrite)) -> Encoded {
        let mut budget = self.budget;
        let staged = match budget.charge(self.input) {
            Ok(()) => StagedCheckpoint::encode(
                seal,
                self.reservation,
                (&self.cut, &mut self.kept),
                &budget,
            ),
            Err(_) => Err((StageRefusal::Memory, self.reservation)),
        };
        if staged.is_err() {
            drop(std::mem::take(&mut self.kept));
        }
        self.cut.recycle();
        Encoded {
            staged,
            cut: self.cut,
            kept: self.kept,
            #[cfg(test)]
            thread: std::thread::current().name().map(str::to_owned),
        }
    }
}

/// A checkpoint-unit command's result.
#[derive(Debug, Clone, PartialEq, Eq)]
pub(crate) enum UnitDone {
    /// `Written` reports one result for `count` consecutive units starting at `unit`.
    Written { slot: u32, unit: u32, count: u32 },
    /// `Read` reports one result for the read-back of `count` consecutive units starting at `unit`;
    /// [`take_unit_at`](Volume::take_unit_at) compares each unit's bytes with the stage's.
    Read { slot: u32, unit: u32, count: u32 },
    /// The device failed or refused the command, or the volume ended, stopped, closed, was lost or withdrew before
    /// its terminal.
    Failed { slot: u32, unit: u32, count: u32 },
}

impl UnitDone {
    fn first(&self) -> u32 {
        match *self {
            Self::Written { unit, .. } | Self::Read { unit, .. } | Self::Failed { unit, .. } => {
                unit
            }
        }
    }
}

/// Why a checkpoint-unit command was not staged.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) enum UnitRefused {
    /// The slot is named, quarantined, or reserved by another stage, or the staged checkpoint's Publish was submitted.
    Unreserved,
    /// The volume is not open, is closed or lost, or its readiness stops metadata, or the serving table refuses the
    /// checkpoint-unit kind: no clock sample, no serving token, or a state other than Serving.
    Unadmitted,
    /// The unit cells hold as many commands and results as the pass may keep, or a read-back waits for another
    /// read-back's result to be taken.
    Busy,
    /// The slot or unit lies outside the layout or the metadata area, or the device profile refuses the unit's
    /// range.
    Range,
    /// No maintenance buffer is free.
    Buffer,
    /// The stage's units use a different block-write verdict from the volume's metadata area.
    Encoding,
    /// The stage and the volume's attached authority differ in shard, session, or both.
    Tenure,
    /// The set's layout is not the layout the volume admits ([`Volume::admits_layout`]), the layout its attach
    /// bound over the volume's metadata units; a volume whose attach bound no layout refuses every set so.
    Layout,
}

impl<'s, 'a, P: Platform, D: Disk> Volume<'s, 'a, P, D> {
    #[cfg(any(test, feature = "measure"))]
    pub(crate) fn checkpoint_run(&self) -> u32 {
        match self.storage().write_join / UNIT_LEN as u32 {
            0 => 1,
            joined => joined.min(self.pass_run),
        }
    }

    /// `pass_run` returns the most units one checkpoint-unit command carries.
    pub(crate) fn pass_run(&self) -> u32 {
        self.pass_run
    }

    /// `unit_share_holds` checks whether the recovery I/O share covers `units` checkpoint units and the unit commands
    /// that wait for their submit at the current tick, and preserves the available share. Waiting for `true` before
    /// staging keeps the unit cells' claims off the fills' write share while the recovery I/O share is short.
    ///
    /// RETRY-FIRST: `unit_share_holds` returns `false` while `metadata.delta_retry.1 > 0` and `metadata.delta_shut`
    /// is `false`.
    /// The room asked is `metadata::unit_room` (JOURNAL-ROOM).
    pub(crate) fn unit_share_holds(&mut self, units: u32) -> bool {
        let staged = |command: &&Command<'_>| command.buffer.is_some();
        let waiting = (self.metadata.unit_commands().filter(staged))
            .map(|command| u64::from(command.recorded.range.byte_len()))
            .sum::<u64>();
        let bytes = u64::from(units) * UNIT_LEN as u64 + waiting;
        let bytes = super::super::recovery::priced(self.metadata.unit_price, bytes);
        let retried = self.metadata.delta_retry.1 > 0 && !self.metadata.delta_shut;
        let facts = self.table.attach_facts();
        let blocks = facts.map_or(0, |facts| {
            AttachShape::unit_beside(facts.kind, self.journal_run)
        });
        let room = super::metadata::unit_room(blocks, &self.recovery_io, bytes);
        !retried && (self.recovery_io).holds(self.recovery.now(), room, IoClass::Bulk)
    }

    /// Whether a run's read-back leaves beside the write of the run behind it (JOINED-RUNS).
    pub(crate) fn joins_runs(&self) -> bool {
        self.joins_runs
    }

    /// Whether the buffer of a staged write still lacks units of its run (RUN-BY-TURNS).
    pub(crate) fn unit_write_fills(&self) -> bool {
        (self.metadata.unit_lacks.iter().zip(UNITS))
            .any(|(lacks, cell)| *lacks > 0 && self.metadata.commands[cell].is_some())
    }

    pub(crate) fn price_units(&mut self, price: Option<(u64, u64)>, paired: bool) {
        (self.metadata.unit_price, self.metadata.paired) = (price, paired || self.joins_runs);
        self.recovery_io.price_journal(price);
    }

    #[cfg(test)]
    pub(crate) fn journal_block_charge(&self) -> u64 {
        self.recovery_io.journal_charge(UNIT_LEN as u64)
    }

    /// `unit_share_span` returns the ticks the recovery I/O share needs to admit `units` checkpoint units while the
    /// suffix log charges `blocks` blocks per `over` ticks.
    pub(crate) fn unit_share_span(&self, units: u64, (blocks, over): (u64, u64)) -> u64 {
        let suffix = blocks.saturating_mul(RESERVE);
        (self.recovery_io).span_beside(units.saturating_mul(UNIT_LEN as u64), (suffix, over))
    }

    /// Stages the write of unit `unit` of `staged` into its reserved slot under `possible`'s layout, and records the
    /// write in `staged` once it is staged.
    ///
    /// # Errors
    ///
    /// As [`stage_unit_run`](Self::stage_unit_run).
    #[cfg(test)]
    pub(crate) fn stage_unit_write(
        &mut self,
        possible: &PossiblyNamed,
        staged: &mut StagedCheckpoint,
        unit: u32,
    ) -> Result<(), UnitRefused> {
        self.stage_unit_run(possible, staged, (unit, 1))
    }

    /// `stage_unit_run` stages `staged`'s units `unit..unit + count` in its reserved slot under `possible`'s layout,
    /// and marks the run as written in `staged` after `stage_unit` succeeds.
    ///
    /// # Errors
    ///
    /// `stage_unit_run` returns `Unreserved` if [`UnitTerms::admits`] refuses `staged`, `Tenure` if the tenure pairs
    /// differ, and `Encoding` if the block-write verdicts differ. It returns `Range` if `count` is zero or exceeds
    /// `pass_run()`, `unit + count` overflows, or the run extends past `staged.units()`. It propagates errors
    /// from `stage_unit`: `Unadmitted`, `Busy`, `Layout`, `Range` and `Buffer`, in that order.
    /// See [`stage_unit_read_run`](Self::stage_unit_read_run) for refusal conditions.
    /// Each error returns before `staged` records a unit as written.
    pub(crate) fn stage_unit_run(
        &mut self,
        held: impl Into<UnitTerms>,
        staged: &mut StagedCheckpoint,
        (unit, count): (u32, u32),
    ) -> Result<(), UnitRefused> {
        let held = held.into();
        if !held.admits(staged) {
            return Err(UnitRefused::Unreserved);
        }
        if staged.tenure() != self.tenure_pair() {
            return Err(UnitRefused::Tenure);
        }
        if staged.block_write() != self.metadata.area.block_write() {
            return Err(UnitRefused::Encoding);
        }
        if count == 0 || count > self.pass_run {
            return Err(UnitRefused::Range);
        }
        let end = unit.checked_add(count).ok_or(UnitRefused::Range)?;
        let bytes = staged
            .units()
            .get(unit as usize..end as usize)
            .ok_or(UnitRefused::Range)?;
        self.stage_unit(held.layout(), (staged.slot(), unit), Staging::Write(bytes))?;
        (unit..end).for_each(|at| staged.wrote(at));
        Ok(())
    }

    /// `stage_unit_read` stages the read-back of unit `unit` of slot `slot` under `possible`'s layout.
    ///
    /// # Errors
    ///
    /// As [`stage_unit_read_run`](Self::stage_unit_read_run).
    #[cfg(test)]
    pub(crate) fn stage_unit_read(
        &mut self,
        possible: &PossiblyNamed,
        (slot, unit): (u32, u32),
    ) -> Result<(), UnitRefused> {
        self.stage_unit_read_run(possible, (slot, unit), 1)
    }

    /// `stage_unit_read_run` stages one read-back of units `unit..unit + count` of slot `slot` under `possible`'s
    /// layout.
    ///
    /// # Errors
    ///
    /// `Range` if `count` is zero or exceeds `pass_run()`. It then propagates errors from `stage_unit`:
    /// `Unadmitted`, `Busy`, `Layout` when [`admits_layout`](Self::admits_layout) returns `false`, `Range` and
    /// `Buffer`, in that order.
    pub(crate) fn stage_unit_read_run(
        &mut self,
        held: impl Into<UnitTerms>,
        (slot, unit): (u32, u32),
        count: u32,
    ) -> Result<(), UnitRefused> {
        if count == 0 || count > self.pass_run {
            return Err(UnitRefused::Range);
        }
        self.stage_unit(held.into().layout(), (slot, unit), Staging::Read(count))
    }

    /// Dispatches `encode` to the volume's capture pool ([`capture_helpers`](Self::capture_helpers)). The job holds no
    /// charge of the pool's byte bounds: [`Encode::run`] checks its input and units against the job's engine budget.
    /// The encode holds the one reservation of the tenure's possibly-named set, so a tenure has one encode in flight,
    /// and [`discard`](Self::discard) leaves it a job of the pool's bound.
    ///
    /// # Errors
    ///
    /// `encode`, undispatched, while the volume is lost or closed, its readiness stops metadata work, or the
    /// metadata is not open; while the pool's job bound is reached; or when the pool cannot start.
    pub(crate) fn encode(&mut self, encode: Encode) -> Result<(), Box<Encode>> {
        let seal = (self.crc, self.metadata.area.block_write());
        let helpers = match self.metadata_admits() {
            true => self.capture_helpers(),
            false => None,
        };
        let Some(helpers) = helpers else {
            return Err(Box::new(encode));
        };
        if !helpers.reserve(Charge::default()) {
            return Err(Box::new(encode));
        }
        helpers.dispatch(Charge::default(), Job::Encode(Box::new(encode), seal));
        Ok(())
    }

    pub(crate) fn discard(&mut self, leftovers: Units) -> bool {
        if leftovers.is_empty() || !self.metadata_admits() {
            return false;
        }
        let Some(helpers) = self.capture_helpers() else {
            return false;
        };
        let taken = helpers.room() >= 2 && helpers.reserve(Charge::default());
        if taken {
            helpers.dispatch(Charge::default(), Job::Discard(leftovers));
        }
        taken
    }

    /// Reports whether the capture pool's helper has finished cleanup for every accepted [`discard`](Self::discard).
    /// The call adopts the terminals that arrived. While the metadata is closed it returns `true` and leaves the
    /// pool's terminals for the warm bootstrap's poll.
    pub(crate) fn discarded(&mut self) -> bool {
        if !self.metadata.is_open() {
            return true;
        }
        (self.metadata.helpers.as_mut()).is_none_or(|helpers| {
            Self::adopt_discards(helpers);
            !helpers.busy()
        })
    }

    /// Adopting completed capture-pool discards releases their jobs. A pass waits for any encode from the same
    /// tenure to finish before dispatching a capture job, so only discard terminals reach this function.
    fn adopt_discards(helpers: &mut Helpers) {
        let mut adopted = 0;
        while let Some(landed) = helpers.poll(&mut adopted) {
            assert!(
                !matches!(landed, Ok(Output::Encoded(_))),
                "a pass dispatches a capture job with no encode in flight"
            );
        }
    }

    /// The pool that runs a serving tenure's encodes and discards, started with one helper when none accepts jobs:
    /// it runs one job at a time. A pool the start replaces, the warm load's cancelled pool, is retired with its
    /// threads still finishing their queued jobs, and the volume's drop joins it; a failed start keeps it retired
    /// and returns `None`. The call adopts the terminals of discards that landed, which releases their jobs: a pass
    /// dispatches a capture job only with no encode of its tenure in flight, so no encode's terminal waits here.
    fn capture_helpers(&mut self) -> Option<&mut Helpers> {
        let accepting = (self.metadata.helpers.as_ref()).is_some_and(Helpers::accepting);
        if !accepting {
            self.record_helper_peaks();
            // Only a pool that exists retires, so a retry after a failed start keeps the retired warm pool; a tenure
            // starts one pool after its warm load's.
            if let Some(replaced) = self.metadata.helpers.take() {
                self.metadata.retired = Some(replaced);
            }
            let limits = super::helpers::RecoveryLimits {
                helpers: 1,
                ..self.storage.recovery
            };
            self.start_helpers(limits).ok()?;
        }
        let helpers = self.metadata.helpers.as_mut()?;
        Self::adopt_discards(helpers);
        Some(helpers)
    }

    /// The terminal of the last [`encode`](Self::encode), once it landed; `Err` when the job panicked, which drops
    /// the reservation it held. `None` while the metadata is not open, so a warm bootstrap's terminals stay for its
    /// own poll. A discard's terminal that lands before it releases its job and yields nothing. A cancel of the
    /// pool leaves the terminal stale, so the encode never lands and the set keeps its reservation: a withheld
    /// readiness and the metadata's end of an open volume each cancel it, and after either no later checkpoint of
    /// the tenure can publish.
    pub(crate) fn take_encoded(&mut self) -> Option<Result<Encoded, Panicked>> {
        if !self.metadata.is_open() {
            return None;
        }
        let helpers = self.metadata.helpers.as_mut()?;
        let mut adopted = 0;
        loop {
            match helpers.poll(&mut adopted)? {
                Ok(Output::Encoded(encoded)) => return Some(Ok(*encoded)),
                Ok(Output::Freed) => {}
                Ok(Output::Slot(_) | Output::Restored(_)) => {
                    unreachable!("a capture pool runs encodes and discards alone")
                }
                Err(Panicked) => return Some(Err(Panicked)),
            }
        }
    }

    /// Releases every terminal a parked test pool holds, in the order the owner receives them.
    #[cfg(test)]
    pub(crate) fn release_parked(&mut self) {
        if let Some((ran, released)) = (self.metadata.helpers.as_mut()).and_then(Helpers::parked) {
            released.extend(ran.drain(..));
        }
    }

    /// Whether `layout` is the layout the volume's checkpoint and suffix writes use: the layout its attach bound,
    /// equal in every field, where that layout spans the attached metadata prefix. The attach binds the layout of
    /// the volume record its restart, takeover or fresh activation judged, which is the layout a warm source reads
    /// the named slot and the suffix blocks under and the layout a later recovery reads this tenure's writes
    /// under. A volume whose attach bound no layout admits none.
    ///
    /// Every checkpoint-unit command and every suffix block write lands at an address of the layout this admits. A
    /// unit's address comes from a layout alone, and a reservation holds a slot number, so a write under another
    /// layout can land on a unit of the named checkpoint or of a suffix block a replay still reads. The staging of
    /// a unit command, the suffix log's open ([`open_suffix`](super::super::checkpoint::open_suffix)) and the delta
    /// writer each refuse a layout this does not admit before they take an address from it.
    pub(crate) fn admits_layout(&self, layout: &Layout) -> bool {
        let units = self.descriptor.geometry.metadata_units();
        self.journal_words.admits(layout, units)
    }

    /// The admission a capture's unit command and encode share: the volume is neither lost nor closed, its
    /// readiness admits metadata work, and its metadata is open.
    /// `is_lost` applies `Event::Withdraw` to `storage.readiness` before returning `true`.
    fn metadata_admits(&self) -> bool {
        !self.is_lost()
            && !self.closed
            && !self.readiness().stops_metadata()
            && self.metadata.is_open()
    }

    pub(crate) fn loss_word(&self) -> Option<crate::storage::LossWord> {
        self.table.loss_word()
    }

    /// Records `UnitDone::Failed` for a staged, unsubmitted unit command or one whose submit unwound in the driver. A
    /// staged suffix block write is dropped with no result, so its block stays outstanding in the log, which then
    /// refuses appends once the stall bound passes.
    pub(super) fn fail_unmapped_unit(&mut self) {
        self.metadata.unit_owed = false;
        let unwound = self.metadata.unit_unwound.take();
        if unwound.is_some() {
            self.journal_words.stray();
        }
        // A staged command leaves its cell with its buffer; one whose submit unwound gave its buffer to the driver.
        let staged = |command: &Command<'_>| command.buffer.is_some();
        for cell in [ROOT, JOURNAL] {
            let write = (self.metadata.commands).take_if(cell, |command| staged(command));
            self.metadata.staged -= u32::from(write.is_some());
        }
        let unit = |command: &Command<'_>| super::metadata::unit_failed(command.target).is_some();
        for cell in UNITS {
            let ended = (self.metadata.commands).take_if(cell, |command| {
                unit(command) && (unwound == Some(cell) || staged(command))
            });
            if let Some(ended) = ended {
                self.metadata.staged -= u32::from(staged(&ended));
                self.metadata.unit[cell - UNITS[0]] = super::metadata::unit_failed(ended.target);
            }
        }
    }

    #[cfg(any(test, feature = "measure"))]
    pub(crate) fn take_unit(&mut self) -> Option<UnitDone> {
        self.metadata.unit.iter_mut().find_map(Option::take)
    }

    /// [`take_unit_at`](Self::take_unit_at) for the first result that waits.
    #[cfg(test)]
    pub(crate) fn take_unit_for(&mut self, staged: &mut StagedCheckpoint) -> Option<UnitDone> {
        let first = self.metadata.unit.iter().flatten().next()?.first();
        self.take_unit_at(staged, first)
    }

    /// `take_unit_at` returns the result of the command whose first unit is `first`, once it ended. For a read-back of
    /// `staged`'s slot it first records whether each unit's bytes match its staged bytes. A call moves the command on
    /// by at most [`TURN_UNITS`] units and returns `None` while units are left (RUN-BY-TURNS).
    pub(crate) fn take_unit_at(
        &mut self,
        staged: &mut StagedCheckpoint,
        first: u32,
    ) -> Option<UnitDone> {
        self.fill_unit(staged, first);
        let at = |done: &Option<UnitDone>| done.as_ref().is_some_and(|done| done.first() == first);
        let result = self.metadata.unit.iter().position(at)?;
        if let Some(UnitDone::Read { slot, unit, count }) = self.metadata.unit[result] {
            let from = self.metadata.compared;
            let to = from.saturating_add(TURN_UNITS).min(count);
            let read = match &self.metadata.long_back {
                Some(done) => done.bytes(),
                None => &self.metadata.copies.unit_bytes,
            };
            let read = &read[from as usize * UNIT_LEN..to as usize * UNIT_LEN];
            let (units, _) = read.as_chunks::<UNIT_LEN>();
            for (at, bytes) in (unit + from..).zip(units) {
                staged.read_back((slot, at), bytes);
            }
            self.metadata.compared = to;
            if to < count {
                return None;
            }
            self.metadata.long_back = None;
        }
        let done = self.metadata.unit[result].take()?;
        let waiting = self.metadata.unit.iter().any(Option::is_some);
        if !waiting && self.metadata.unit_commands().next().is_none() {
            staged.returned();
        }
        Some(done)
    }

    /// Copies the next units of `staged` into the buffer of its staged write that begins at unit `first`.
    fn fill_unit(&mut self, staged: &StagedCheckpoint, first: u32) {
        for (cell, lacks) in UNITS.into_iter().zip(&mut self.metadata.unit_lacks) {
            let Some(command) = self.metadata.commands.command_mut(cell) else {
                continue;
            };
            let (Target::UnitWrite { slot, unit, count }, Some(buffer)) =
                (command.target, &mut command.buffer)
            else {
                continue;
            };
            let units = staged.units().get(unit as usize..(unit + count) as usize);
            if let Some(units) = units.filter(|_| (slot, unit) == (staged.slot(), first)) {
                *lacks = fill(buffer, units, *lacks);
            }
        }
    }

    /// The delta writer's one wake condition, which the tick's readiness and the writer share: a delta result waits,
    /// or the journal cell is empty and the log's published due time, and any retry time, passed. An idle log costs
    /// one relaxed load; a waiting one adds one clock sample and no mutex try.
    /// [`stage_delta`](Self::stage_delta) takes that sample in the same tick: nothing of the tick waits between the two, and an older sample only holds a block back until the next tick.
    pub(super) fn delta_wake(&self) -> bool {
        let sampled = std::cell::Cell::new(None);
        let woken = self.delta_woken(|| {
            sampled.set(self.storage.platform.now_ticks());
            sampled.get()
        });
        self.metadata.delta_sampled.set(sampled.get());
        woken.is_some()
    }

    /// [`delta_wake`](Self::delta_wake) with the clock sample `sample` gave: `None` when it does not hold, `Some(None)`
    /// when a delta result waits and no sample was read, and `Some(Some(now))` when the due and retry times passed
    /// at `now`.
    fn delta_woken(&self, sample: impl FnOnce() -> Option<u64>) -> Option<Option<u64>> {
        if self.metadata.delta.is_some() {
            return Some(None);
        }
        let pool = self.storage.live_pool()?;
        let due = pool.suffix_due.load(Ordering::Relaxed);
        if due == u64::MAX || self.metadata.commands[JOURNAL].is_some() {
            return None;
        }
        // The owed root leaves at the log's first record, ahead of that record's due time and beside a block that rests.
        let due = match self.metadata.floor_due() {
            Some(due) => due,
            None if due == RESTS => return None,
            None => due,
        };
        sample()
            .filter(|&now| now >= due.max(self.metadata.delta_retry.0))
            .map(Some)
    }

    pub(crate) fn names_runs(&self) {
        let facts = self.table.attach_facts();
        let kind = facts.map_or(AttachShape::UNMAPPED, |facts| facts.kind);
        self.storage.names_runs(AttachShape::names_runs(kind));
    }

    /// Seals early, on a device kind whose blocks gather for longer than an upload should wait, the open block that
    /// `waiting` uploads wait for ([`Storage::hasten_returns`](crate::storage::Storage::hasten_returns)).
    pub(crate) fn hasten_returns(&self, waiting: u32) {
        let facts = self.table.attach_facts();
        let kind = facts.map_or(AttachShape::UNMAPPED, |facts| facts.kind);
        if AttachShape::suffix_hastens(kind) {
            self.storage.hasten_returns(waiting);
        }
    }

    /// On capture mutex contention, `stage_delta` returns after one nonblocking lock attempt.
    pub(super) fn stage_delta(&mut self) {
        let sampled = self.metadata.delta_sampled.take();
        let sample = || sampled.or_else(|| self.storage.platform.now_ticks());
        let Some(woken_at) = self.delta_woken(sample) else {
            return;
        };
        let Some(pool) = self.storage.live_pool() else {
            return;
        };
        let Ok(found) = pool.capture_membership_lock() else {
            return;
        };
        #[cfg(test)]
        DELTA_TRIES.with(|tries| tries.set(tries.get() + 1));
        // The one test of the log's pair, ahead of every use of the log, the cleanup of a poisoned mutex included.
        let of_another = found.suffix.of_another(self.tenure_pair());
        let layout = found.suffix.layout();
        if of_another || layout.is_some_and(|layout| !self.admits_layout(&layout)) {
            drop(found);
            self.end(super::super::recovery::MetadataOutcome::MetadataFailed);
            return;
        }
        let mut capture = found.settle();
        let log = &mut capture.suffix;
        if self.journal_words.strayed() {
            log.strayed();
        }
        let kind = self.table.attach_facts().map(|facts| facts.kind);
        let most = kind.map_or(1, AttachShape::suffix_run);
        log.runs(
            most.min(u64::from(self.journal_run)) as usize,
            kind.map_or(0, AttachShape::suffix_wait_ns),
        );
        log.joins(kind.is_some_and(AttachShape::suffix_joins));
        let retry_ns = log
            .flush_ns()
            .min(kind.map_or(1, AttachShape::suffix_retry_ns));
        let mut failures = self.metadata.delta_retry.1;
        if let Some((lsn, written)) = self.metadata.delta.take() {
            if written {
                log.written(lsn);
                failures = 0;
                // Release pairs with service's acquire load: a slot returned on this prefix has its block's
                // persistence ordered before the return. The tick is the word's one writer.
                (self.journal_words.prefix).store(log.durable(), Ordering::Release);
            } else {
                log.failed(lsn);
                failures = failures.saturating_add(1);
            }
        }
        // The sample that woke the stage serves it: nothing but the capture mutex's try lies between. A stage woken by a delta result takes its own. A retry lies `retry_ns` nanoseconds behind the sample.
        let now = woken_at.or_else(|| self.storage.platform.now_ticks());
        let mut retry = match now {
            Some(now) => {
                log.flush_due(now);
                0
            }
            None => self.metadata.delta_retry.0,
        };
        // A block past its retries is not taken again, so the end below drops no outstanding write. The pair was
        // tested above, so a pending block is of the volume's own log, and its encoding alone is compared here.
        let mismatched = log.pending() && log.block_write() != self.metadata.area.block_write();
        let mut fatal = failures > u64::from(self.metadata.retries) || mismatched;
        let shut = self.metadata.delta_shut;
        if shut {
            retry = u64::MAX;
        }
        let staging = now.filter(|&now| {
            !fatal && !shut && self.metadata.commands[JOURNAL].is_none() && log.ready(now)
        });
        // FLOOR-BEFORE-JOURNAL: the first block waits for the tenure's root, and no longer than `until`.
        (self.metadata.floor).take_if(|floor| now.is_some_and(|now| now >= floor.until));
        let owed = self.metadata.floor.is_some();
        let held = fatal || shut || self.metadata.commands[ROOT].is_some();
        let root = now.filter(|_| !held && log.due().is_some());
        let staging = if owed { root } else { staging };
        // While `unit_owed` is set, the next eligible journal staging attempt yields so the checkpoint-unit command
        // can retry acquiring a maintenance buffer.
        let staging = staging.filter(|_| !std::mem::take(&mut self.metadata.unit_owed));
        if let Some(now) = staging.filter(|_| owed)
            && !self.stage_floor(now)
        {
            retry = now.saturating_add(retry_ns);
        }
        if let Some(now) = staging.filter(|_| !owed) {
            let buffer = (self.metadata_authorized(MetadataKind::CheckpointUnit))
                .then(|| self.arena.acquire(PoolKind::Maintenance).ok())
                .flatten();
            // The block is taken only with a buffer in hand, so a missing buffer leaves it pending for the next
            // stage; the log charges the block to the recovery I/O share at this tick, and a block the share refuses
            // stays queued.
            let (share, tick) = (&mut self.recovery_io, self.recovery.now());
            let taken = buffer.and_then(|mut buffer| {
                let (lsn, count) = log.take_within(share, tick, buffer.bytes_mut())?;
                Some((buffer, lsn, count))
            });
            match taken {
                Some((buffer, lsn, count)) => {
                    let area = &self.metadata.area;
                    let whole = |at: u64| {
                        let first = area.unit_range(at)?;
                        for next in 1..count as u64 {
                            area.unit_range(at.checked_add(next)?)?;
                        }
                        let len = u32::try_from(count * UNIT_LEN).ok()?;
                        DeviceRange::new(first.start(), len).ok()
                    };
                    match log.unit(lsn).and_then(|at| Some((at, whole(at)?))) {
                        Some((unit, range)) => {
                            let command = Command::unit(Target::Delta(lsn), unit, range, buffer);
                            self.metadata.stage(JOURNAL, command);
                        }
                        // The log's layout is one the volume admits, so the block's unit lies inside the metadata
                        // area: the range is absent where the area's profile qualifies no write of one unit there.
                        None => {
                            log.failed(lsn);
                            fatal = true;
                        }
                    }
                }
                None => retry = now.saturating_add(retry_ns),
            }
        }
        pool.suffix_wake(log);
        drop(capture);
        self.metadata.delta_retry = (retry, failures);
        if fatal {
            self.end(super::super::recovery::MetadataOutcome::MetadataFailed);
        }
    }

    fn tenure_pair(&self) -> (Shard, u64) {
        let session = self.tenure();
        (session.shard(), session.get())
    }

    /// `stage_unit` stages one command over consecutive units of slot `slot` under `layout`, starting at `unit`: a
    /// write of the units `staging` carries, or a read-back of the count it names. After the volume admits
    /// `layout`, `stage_unit` uses `layout` to resolve each unit's prefix address and checks each address against
    /// the area.
    fn stage_unit(
        &mut self,
        layout: &Layout,
        (slot, unit): (u32, u32),
        staging: Staging<'_>,
    ) -> Result<(), UnitRefused> {
        // The authority's clock reading precedes the loss read, so `metadata_admits` reads a loss latched at that reading.
        let authorized = self.metadata_authorized(MetadataKind::CheckpointUnit);
        if !authorized || !self.metadata_admits() {
            return Err(UnitRefused::Unadmitted);
        }
        let count = match staging {
            Staging::Write(units) => units.len() as u32,
            Staging::Read(count) => count,
        };
        let cell = self.unit_cell(&staging).ok_or(UnitRefused::Busy)?;
        if !self.admits_layout(layout) {
            return Err(UnitRefused::Layout);
        }
        let prefix = layout.prefix_unit(slot, unit).ok_or(UnitRefused::Range)?;
        let start = (self.metadata.area.unit_range(prefix)).ok_or(UnitRefused::Range)?;
        for at in 1..count {
            let next = unit
                .checked_add(at)
                .and_then(|next| layout.prefix_unit(slot, next));
            (next.and_then(|next| self.metadata.area.unit_range(next)))
                .ok_or(UnitRefused::Range)?;
        }
        // The units of one slot have consecutive prefix units, and prefix unit `p` lies at byte `p * UNIT_LEN`, so
        // `range` spans exactly the checked unit ranges.
        let len = count * UNIT_LEN as u32;
        let range = DeviceRange::new(start.start(), len).map_err(|_| UnitRefused::Range)?;
        let buffer = self.arena.acquire(PoolKind::Maintenance);
        self.metadata.unit_owed = buffer.is_err();
        let mut buffer = buffer.map_err(|_| UnitRefused::Buffer)?;
        let (target, lacks) = match staging {
            Staging::Write(units) => {
                let lacks = fill(&mut buffer, units, count);
                (Target::UnitWrite { slot, unit, count }, lacks)
            }
            Staging::Read(_) => {
                // The fill zeroes the whole run, so a read-back that the device reports whole while it moved no
                // byte compares unequal in every unit: an encoded unit opens with its record header, which holds a
                // nonzero byte, and a reused buffer may still hold the staged write's bytes at the same offsets.
                buffer.bytes_mut()[..len as usize].fill(0);
                (Target::UnitRead { slot, unit, count }, 0)
            }
        };
        self.metadata.unit_lacks[cell - UNITS[0]] = lacks;
        (self.metadata).stage(cell, Command::unit(target, prefix, range, buffer));
        Ok(())
    }

    fn unit_cell(&self, staging: &Staging<'_>) -> Option<usize> {
        let metadata = &self.metadata;
        let done = |cell: usize| metadata.unit[cell - UNITS[0]].as_ref();
        let idle = |cell: &usize| metadata.commands[*cell].is_none() && done(*cell).is_none();
        let read = |cell: usize| {
            matches!(done(cell), Some(UnitDone::Read { .. }))
                || (metadata.commands[cell].as_ref())
                    .is_some_and(|command| matches!(command.target, Target::UnitRead { .. }))
        };
        let least = match metadata.paired {
            true => 1,
            false => UNITS.len(),
        };
        let copied = matches!(staging, Staging::Read(_)) && UNITS.into_iter().any(read);
        let free = UNITS.iter().filter(|cell| idle(cell)).count() >= least && !copied;
        // The cells are submitted in order, so a read-back leaves ahead of the write staged beside it.
        let cell = match staging {
            Staging::Read(_) => UNITS.into_iter().find(idle),
            Staging::Write(_) => UNITS.into_iter().rfind(idle),
        };
        cell.filter(|_| free)
    }
}

/// Copies the next [`TURN_UNITS`] of `units`, a whole run whose last `lacks` units `buffer` lacks, and returns the count
/// it lacks behind them.
fn fill(buffer: &mut Buffer<'_>, units: &[Box<[u8; UNIT_LEN]>], lacks: u32) -> u32 {
    let held = units.len() - lacks as usize;
    let turn = lacks.min(TURN_UNITS);
    let (into, _) = buffer.bytes_mut().as_chunks_mut::<UNIT_LEN>();
    let next = into.iter_mut().zip(units).skip(held).take(turn as usize);
    next.for_each(|(into, unit)| *into = **unit);
    lacks - turn
}

/// `Staging` selects a checkpoint-unit command's payload: the units a write copies into its buffer, or the count
/// of units a read-back fills.
enum Staging<'u> {
    Write(&'u [Box<[u8; UNIT_LEN]>]),
    Read(u32),
}

#[cfg(test)]
thread_local! {
    /// Capture-mutex tries the delta writer took on this thread.
    pub(super) static DELTA_TRIES: std::cell::Cell<usize> = const { std::cell::Cell::new(0) };
}
