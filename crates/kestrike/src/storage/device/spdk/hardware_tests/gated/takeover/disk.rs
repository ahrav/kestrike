//! The recording disk: the driver of an armed tenure, which passes the cache's commands through, records the
//! reservation commands among them, and writes and reads the named extents when a command asks.
//!
//! Invariants, beside those of the module:
//!
//! - OWN-TOKENS: a command of the disk carries [`token`] of its extent, whose low 16 bits lie past every slot of a
//!   command table, and each extent has at most one command with the driver. So no token of the disk equals one of
//!   the cache's outstanding tokens.
//! - BUFFER-HELD: the buffer of a command goes back to its pool behind the command's terminal or behind a proven
//!   stop of the driver, and not before. A buffer whose command has neither when the driver is handed back stays
//!   with [`Shared`] until the adapter has the rig's stop.
//! - STREAM-FIRST: the disk begins an overwrite or a readback only once its own stream has no write with the
//!   driver, so none of its own writes can land behind the verified ones.
//! - OWN-RANGE: each command of the disk covers one named extent whole. The driver below the disk is not capped, and
//!   the ranges are fixed from the owner's byte bound at the wrap, so none reaches past that bound.

use std::cell::RefCell;
use std::collections::BTreeMap;
use std::mem::ManuallyDrop;
use std::path::PathBuf;
use std::rc::Rc;

use serde::Serialize;

use super::super::super::cell::commands::told;
use super::super::super::cell::exercise::record_name;
use super::super::super::cell::inputs::Base;
use super::super::super::cell::measure::inside;
use super::super::super::cell::state;
use super::super::super::cell::tools::sha256_of;
use super::super::instants::{ASK_PERIOD_US, line, recorded};
use super::block::{Block, Tag, extents};
use super::fence::{Command, Fence, Issuer, Kind, Lost, Report};
use super::form::{EXTENTS, UNIT};
use super::records::{
    ASK, Act, Ask, Ended, Of, Overwrite, Pending, Raw, Readback, Reread, Terminals, Written,
};
use crate::failover::evidence::Pair;
use crate::storage::owner_fixture::TestPlatform;
use crate::storage::{
    AttachFacts, Buffer, BufferArena, Classification, CommandToken, Completion, CompletionSink,
    DeviceGeometry, DeviceRange, DeviceStatus, Disk, DmaRange, Fenced, LossWord, PoolKind,
    QuiesceStatus, ReportError, ReservationCommand, ReservationLimits, SingleReach, SubmitRefusal,
};

/// How long the disk waits for the terminals of its own writes when the tenure hands its driver back.
pub(crate) const PATIENCE_US: u64 = 1_000_000;

/// What arms a tenure's disk: where its records go and whose they are, the owner's byte bound, the clock its records
/// state and [`PATIENCE_US`], which a case shortens where nothing runs its device at the hand-back.
pub(crate) struct Armed {
    pub(crate) dir: PathBuf,
    pub(crate) base: Base,
    pub(crate) ordinal: u64,
    pub(crate) bound: u64,
    pub(crate) clock: fn() -> Option<u64>,
    pub(crate) patience_us: u64,
}

/// What the drivers of one tenure share: the fence so far, the asks answered, and the buffers of commands that had
/// no terminal when their driver was handed back. `admitted` is set at the first gate pass.
pub(super) struct Shared<'a> {
    armed: Armed,
    commands: Vec<Command>,
    serving: u64,
    lost: Option<Lost>,
    admitted: bool,
    answered: u64,
    looked_us: u64,
    /// Whether the refusal of an ask that does not read was told: the disk tells the first alone.
    refused: bool,
    pub(super) kept: Vec<ManuallyDrop<Buffer<'a>>>,
}

impl Shared<'_> {
    pub(super) fn new(armed: Armed) -> Self {
        Self {
            armed,
            commands: Vec::new(),
            serving: 0,
            lost: None,
            admitted: false,
            answered: 0,
            looked_us: 0,
            refused: false,
            kept: Vec::new(),
        }
    }

    /// `issued` notes a reservation command that the driver took ahead of the gate pass, and returns its place.
    fn issued(&mut self, command: ReservationCommand, own: &Issuer) -> Option<usize> {
        if self.admitted {
            return None;
        }
        self.commands.push(Command::of(command, own));
        Some(self.commands.len() - 1)
    }

    /// `reported` takes what a Report listed: into the last Report of the open that has a terminal and lists
    /// nothing yet, and behind the gate pass into the count of serving Reports.
    fn reported(&mut self, bytes: &[u8], own: &Issuer) {
        let report = Report::of(bytes);
        if self.admitted {
            self.serving += 1;
            if let Some(report) = report.filter(|report| !report.held_by(own))
                && self.lost.is_none()
            {
                let at_us = (self.armed.clock)();
                self.lost = Some(Lost { at_us, report });
            }
            return;
        }
        let read = |command: &&mut Command| {
            command.kind == Kind::Report && command.status.is_some() && command.report.is_none()
        };
        if let Some(command) = self.commands.iter_mut().rfind(read) {
            command.report = report;
        }
    }

    fn published(&self, act: Act, record: &impl Serialize) {
        let name = record_name(act.kind(), self.armed.ordinal);
        if let Err(error) = state::publish(&self.armed.dir, &name, line(record).as_bytes()) {
            told(format_args!("{name}: {:?}", error.kind()));
        }
    }
}

/// One named extent with the buffer of its commands. `out` is set from a command's submit to its terminal.
struct Slot<'a> {
    range: DeviceRange,
    buffer: ManuallyDrop<Buffer<'a>>,
    out: bool,
}

/// The stream of `pending` writes. `begun` marks the extents that had a write submitted, `shown` that the record
/// stands under the ask of `of`, and `over` that no further write is submitted: behind a deposing status, the ask
/// for a check or the hand-back.
struct Stream {
    of: Of,
    first: u64,
    submitted: u64,
    begun: [bool; EXTENTS],
    terminals: BTreeMap<Raw, u64>,
    shown: bool,
    over: bool,
}

/// What an extent's check submits next, or has with the driver while the extent's slot is out.
#[derive(Clone, Copy, PartialEq, Eq)]
enum Due {
    Write,
    Read,
    Nothing,
}

/// One extent of a check: the block it holds the extent to, and what its commands gave.
struct Step {
    block: Block,
    due: Due,
    write: Option<Raw>,
    read: Reread,
}

/// An overwrite or a readback under way. `read_us` is the reading at its first read's submit.
struct Check {
    of: Of,
    act: Act,
    steps: [Step; EXTENTS],
    read_us: Option<u64>,
}

/// The token of the disk's command on the extent `extent`.
fn token(extent: usize) -> CommandToken {
    CommandToken::from_raw(u64::MAX - extent as u64)
}

fn extent_of(token: CommandToken) -> Option<usize> {
    let extent = usize::try_from(u64::MAX - token.raw()).ok()?;
    (extent < EXTENTS).then_some(extent)
}

/// The driver of an armed tenure. It holds buffers of the arena only while a stream or a check runs. `verified` is
/// what the tenure's last overwrite left: the reading behind its last read, and its blocks. `reserved` holds each
/// reservation command with the driver and its place in the fence, or none behind the gate pass.
pub(super) struct Recorder<'a, D> {
    disk: D,
    own: Issuer,
    reserved: Vec<(CommandToken, Option<usize>)>,
    arena: &'a BufferArena<TestPlatform>,
    shared: Rc<RefCell<Shared<'a>>>,
    fresh: Vec<Completion>,
    slots: Vec<Slot<'a>>,
    sequence: u64,
    stream: Option<Stream>,
    check: Option<Check>,
    verified: Option<(u64, [Block; EXTENTS])>,
    stopped: bool,
}

impl<'a, D: Disk> Recorder<'a, D> {
    pub(super) fn new(
        disk: D,
        pair: Pair,
        arena: &'a BufferArena<TestPlatform>,
        shared: Rc<RefCell<Shared<'a>>>,
    ) -> Self {
        let depth = disk.geometry().queue_depth as usize;
        Self {
            disk,
            own: pair.into(),
            reserved: Vec::new(),
            arena,
            shared,
            fresh: Vec::with_capacity(depth.max(1)),
            slots: Vec::new(),
            sequence: 0,
            stream: None,
            check: None,
            verified: None,
            stopped: false,
        }
    }

    /// `handed` moves what the driver gave to `sink` in its order, takes the disk's own completions out, and
    /// returns their count. What the sink refuses stays for the next pick.
    fn handed(&mut self, sink: &mut CompletionSink<'_>) -> usize {
        let mut own = 0;
        let mut fresh = std::mem::take(&mut self.fresh);
        fresh.retain(|completion| match extent_of(completion.token) {
            Some(extent) => {
                own += 1;
                self.landed(extent, completion.status);
                false
            }
            None if sink.push(*completion).is_ok() => {
                self.ended(completion);
                false
            }
            None => true,
        });
        self.fresh = fresh;
        own
    }

    /// `ended` notes the terminal of a reservation command of the cache.
    fn ended(&mut self, completion: &Completion) {
        let issued = |(token, _): &(CommandToken, _)| *token == completion.token;
        let Some(held) = self.reserved.iter().position(issued) else {
            return;
        };
        if let (_, Some(at)) = self.reserved.swap_remove(held) {
            self.shared.borrow_mut().commands[at].status = Some(completion.status.into());
        }
    }

    /// `landed` takes the terminal of the command on `extent` for the stream while one runs, and else for the check.
    fn landed(&mut self, extent: usize, status: DeviceStatus) {
        let Some(slot) = self.slots.get_mut(extent) else {
            return;
        };
        slot.out = false;
        if let Some(stream) = &mut self.stream {
            *stream.terminals.entry(status.into()).or_default() += 1;
            stream.over |= status.deposes();
            return;
        }
        let Some(check) = &mut self.check else {
            return;
        };
        let step = &mut check.steps[extent];
        let whole = status.classify(UNIT as u32) == Classification::Success;
        match step.due {
            Due::Write => {
                step.write = Some(status.into());
                step.due = if whole { Due::Read } else { Due::Nothing };
            }
            Due::Read => {
                let unit = slot.buffer.bytes().first_chunk().filter(|_| whole);
                step.read.read = Some(status.into());
                step.read.differs = unit.and_then(|unit| step.block.differs(unit));
                step.read.equal = unit.is_some() && step.read.differs.is_none();
                step.due = Due::Nothing;
            }
            Due::Nothing => {}
        }
    }

    /// `turn` runs behind each pick of a serving tenure: it looks for an ask and submits what is due.
    fn turn(&mut self) {
        let (admitted, clock) = {
            let shared = self.shared.borrow();
            (shared.admitted, shared.armed.clock)
        };
        let Some(now) = admitted.then(clock).flatten() else {
            return;
        };
        self.look(now);
        self.streamed();
        self.checked(now);
        if self.stream.is_none() && self.check.is_none() {
            self.freed();
        }
    }

    fn freed(&mut self) {
        for slot in self.slots.drain(..) {
            match slot.out && !self.stopped {
                true => self.shared.borrow_mut().kept.push(slot.buffer),
                false => drop(ManuallyDrop::into_inner(slot.buffer)),
            }
        }
    }

    /// `lent` takes one buffer for each extent, all or none.
    fn lent(&mut self) -> bool {
        if !self.slots.is_empty() {
            return true;
        }
        let starts = extents(self.shared.borrow().armed.bound);
        let slots = starts.into_iter().map(|start| {
            let range = DeviceRange::new(start, UNIT as u32).ok()?;
            let buffer = self.arena.acquire(PoolKind::ReceiveWrite).ok()?;
            Some(Slot {
                range,
                buffer: ManuallyDrop::new(buffer),
                out: false,
            })
        });
        let slots: Vec<Option<Slot<'a>>> = slots.collect();
        let whole = slots.iter().all(Option::is_some);
        self.slots = slots.into_iter().flatten().collect();
        if !whole {
            self.freed();
        }
        whole
    }

    fn outstanding(&self) -> u64 {
        self.slots.iter().filter(|slot| slot.out).count() as u64
    }

    /// `look` reads the directory for an ask at most once in [`ASK_PERIOD_US`]. An ask that writes or reads the
    /// extents and finds a check under way, a stream that is ending or no free buffer stands for a later look.
    fn look(&mut self, now: u64) {
        let ask = {
            let mut shared = self.shared.borrow_mut();
            if now.saturating_sub(shared.looked_us) < ASK_PERIOD_US {
                return;
            }
            shared.looked_us = now;
            let armed = &shared.armed;
            match recorded::<Ask>(&armed.dir, ASK, armed.ordinal, &armed.base) {
                Ok(Some(ask)) if ask.of.ask > shared.answered => ask,
                Ok(_) => return,
                Err(why) => {
                    if !std::mem::replace(&mut shared.refused, true) {
                        told(format_args!("{why}"));
                    }
                    return;
                }
            }
        };
        let closing = self.stream.as_ref().is_some_and(|stream| stream.over);
        if ask.act != Act::Fence && (self.check.is_some() || closing || !self.lent()) {
            return;
        }
        self.shared.borrow_mut().answered = ask.of.ask;
        self.asked(ask);
    }

    /// `asked` begins what the ask names. An ask for the stream puts one that runs under its own number. A check
    /// ends the stream, and a readback holds the extents to the blocks of the tenure's last overwrite.
    fn asked(&mut self, Ask { of, act }: Ask) {
        let first = self.sequence + 1;
        let (blocks, due) = match (act, self.verified) {
            (Act::Fence, _) => {
                let shared = self.shared.borrow();
                let record = Fence {
                    of,
                    commands: shared.commands.clone(),
                    serving: shared.serving,
                    lost: shared.lost.clone(),
                };
                return shared.published(act, &record);
            }
            (Act::Pending, _) => {
                let stream = self.stream.get_or_insert_with(|| Stream {
                    of: of.clone(),
                    first,
                    submitted: 0,
                    begun: [false; EXTENTS],
                    terminals: BTreeMap::new(),
                    shown: false,
                    over: false,
                });
                (stream.of, stream.shown) = (of, false);
                return;
            }
            (Act::Overwrite, _) => {
                self.sequence += EXTENTS as u64;
                let block = |extent| Block {
                    tag: Tag::Verified,
                    session: of.session,
                    extent: extent as u64,
                    sequence: first + extent as u64,
                };
                (std::array::from_fn(block), Due::Write)
            }
            (Act::Readback, Some((_, blocks))) => (blocks, Due::Read),
            (Act::Readback, None) => {
                told(format_args!(
                    "no readback: the tenure overwrote no named extent"
                ));
                return;
            }
        };
        if let Some(stream) = &mut self.stream {
            stream.over = true;
        }
        let steps = std::array::from_fn(|extent| Step {
            block: blocks[extent],
            due,
            write: None,
            read: Reread {
                range: ranged(&self.slots[extent]),
                read: None,
                equal: false,
                differs: None,
            },
        });
        self.check = Some(Check {
            of,
            act,
            steps,
            read_us: None,
        });
    }

    /// `checked` submits the next command of each extent of the check behind the stream's end (STREAM-FIRST), and
    /// states its record once no extent has one left.
    fn checked(&mut self, now: u64) {
        if self.stream.is_some() {
            return;
        }
        let Some(mut check) = self.check.take() else {
            return;
        };
        for extent in 0..EXTENTS {
            if self.slots[extent].out {
                continue;
            }
            match check.steps[extent].due {
                Due::Write => drop(self.written(extent, &check.steps[extent].block)),
                Due::Read if self.reread(extent) => drop(check.read_us.get_or_insert(now)),
                Due::Read | Due::Nothing => {}
            }
        }
        match check.steps.iter().all(|step| step.due == Due::Nothing) {
            true => self.judged(check, now),
            false => self.check = Some(check),
        }
    }

    fn judged(&mut self, check: Check, now: u64) {
        let Check {
            of,
            act,
            steps,
            read_us,
        } = check;
        if act == Act::Readback {
            let begun = read_us.zip(self.verified);
            let record = Readback {
                of,
                waited_us: begun.map_or(0, |(read, (at, _))| read.saturating_sub(at)),
                extents: steps.map(|step| step.read).into(),
            };
            return self.shared.borrow().published(act, &record);
        }
        self.verified = Some((now, std::array::from_fn(|extent| steps[extent].block)));
        let written = |step: Step| Written {
            sequence: step.block.sequence,
            sha256: sha256_of(&step.block.bytes()),
            write: step.write,
            read: step.read,
        };
        let record = Overwrite {
            of,
            at_us: now,
            extents: steps.map(written).into(),
        };
        self.shared.borrow().published(act, &record);
    }

    /// `streamed` submits the next write of each extent whose last one ended, states the record once each extent had
    /// one, and ends a stream that is over once no write is out.
    fn streamed(&mut self) {
        let Some(mut stream) = self.stream.take() else {
            return;
        };
        for extent in 0..EXTENTS {
            if stream.over || self.slots[extent].out {
                continue;
            }
            let block = Block {
                tag: Tag::Pending,
                session: stream.of.session,
                extent: extent as u64,
                sequence: self.sequence + 1,
            };
            if self.written(extent, &block) {
                self.sequence += 1;
                stream.submitted += 1;
                stream.begun[extent] = true;
            }
        }
        if !stream.shown && stream.begun == [true; EXTENTS] {
            stream.shown = true;
            self.stated(&stream, None);
        }
        match stream.over && self.outstanding() == 0 {
            true => self.closed(&stream),
            false => self.stream = Some(stream),
        }
    }

    fn stated(&self, stream: &Stream, ended: Option<Ended>) {
        let record = Pending {
            of: stream.of.clone(),
            extents: self.slots.iter().map(ranged).collect(),
            first: stream.first,
            ended,
        };
        self.shared.borrow().published(Act::Pending, &record);
    }

    fn closed(&self, stream: &Stream) {
        if !stream.shown {
            return;
        }
        let terminals = stream.terminals.iter();
        let ended = Ended {
            submitted: stream.submitted,
            terminals: terminals
                .map(|(&status, &count)| Terminals { status, count })
                .collect(),
            outstanding: self.outstanding(),
        };
        self.stated(stream, Some(ended));
    }

    /// `written` submits a write of `block` to its extent, and returns whether the driver took it.
    fn written(&mut self, extent: usize, block: &Block) -> bool {
        block.fill(&mut self.slots[extent].buffer.bytes_mut()[..UNIT]);
        self.submitted(extent, D::submit_write)
    }

    /// `reread` submits a read of the extent over a buffer of zeros, so a read that moved no byte reads as another
    /// block, and returns whether the driver took it.
    fn reread(&mut self, extent: usize) -> bool {
        self.slots[extent].buffer.bytes_mut()[..UNIT].fill(0);
        self.submitted(extent, D::submit_read)
    }

    /// `submitted` hands the driver one command on the whole extent. `submit` is the driver's `submit_write` or its
    /// `submit_read`.
    fn submitted(&mut self, extent: usize, submit: Submit<D>) -> bool {
        let slot = &mut self.slots[extent];
        let Ok(memory) = slot.buffer.range(UNIT as u32) else {
            return false;
        };
        slot.out = true;
        // SAFETY: `memory` is the prefix of an arena buffer that this slot holds alone, and `slot.out` keeps it out of
        // its pool and out of every reference until the command's terminal or a proven stop (BUFFER-HELD); it is set
        // ahead of the call, so a submit that unwinds leaves it set. `memory` and the slot's range are both one unit,
        // a multiple of the device's block size, and the token is the extent's alone, with no other command out
        // under it (OWN-TOKENS). The disk hands the driver on only through `returned`.
        let submitted = unsafe { submit(&mut self.disk, token(extent), slot.range, memory) };
        slot.out = submitted.is_ok();
        slot.out
    }

    /// `returned` gives the driver up for the rig's stop. It submits nothing more, and takes the terminals of the
    /// disk's own commands that come inside the armed patience. The cache's table released the driver idle or
    /// stopped, so no completion it picks here is one the cache waits for.
    pub(super) fn returned(mut self) -> D {
        let (clock, patience) = {
            let shared = self.shared.borrow();
            (shared.armed.clock, shared.armed.patience_us)
        };
        let until = clock().map_or(0, |now| now.saturating_add(patience));
        while !self.stopped && self.outstanding() > 0 && inside(clock(), until) {
            let room = self.fresh.capacity();
            self.disk
                .pick_completions(&mut CompletionSink::new(&mut self.fresh, room));
            for completion in std::mem::take(&mut self.fresh) {
                if let Some(extent) = extent_of(completion.token) {
                    self.landed(extent, completion.status);
                }
            }
            self.fresh.reserve(room);
        }
        if let Some(stream) = self.stream.take() {
            self.closed(&stream);
        }
        self.freed();
        self.disk
    }
}

fn ranged(slot: &Slot<'_>) -> [u64; 2] {
    [slot.range.start(), slot.range.end()]
}

/// A driver's `submit_write` or `submit_read`.
type Submit<D> =
    unsafe fn(&mut D, CommandToken, DeviceRange, DmaRange) -> Result<(), SubmitRefusal>;

// SAFETY: `Recorder<D>` hands every call of the cache to the inner driver with its arguments unchanged, so the
// caller's obligations cover the inner call. Its own commands keep the contract as the module's invariants state:
// each token is unique among the driver's (OWN-TOKENS), and each buffer is the disk's alone from the submit to the
// command's end (BUFFER-HELD). A pick takes the disk's own completions out and keeps one the sink refuses for the
// next pick, so each command of the cache is reported once, in the inner driver's order (I2, I5).
unsafe impl<D: Disk> Disk for Recorder<'_, D> {
    fn geometry(&self) -> DeviceGeometry {
        self.disk.geometry()
    }

    unsafe fn submit_read(
        &mut self,
        token: CommandToken,
        device: DeviceRange,
        memory: DmaRange,
    ) -> Result<(), SubmitRefusal> {
        // SAFETY: The caller must satisfy the inner driver's `submit_read` preconditions for the unchanged `token`, `device`, and `memory`.
        unsafe { self.disk.submit_read(token, device, memory) }
    }

    unsafe fn submit_write(
        &mut self,
        token: CommandToken,
        device: DeviceRange,
        memory: DmaRange,
    ) -> Result<(), SubmitRefusal> {
        // SAFETY: The caller must satisfy the inner driver's `submit_write` preconditions for the unchanged `token`, `device`, and `memory`.
        unsafe { self.disk.submit_write(token, device, memory) }
    }

    fn reservation_limits(&self) -> Option<ReservationLimits> {
        self.disk.reservation_limits()
    }

    fn single_reach(&self) -> Option<SingleReach<'_>> {
        self.disk.single_reach()
    }

    /// The cache hands each Report that succeeded here once, ahead of its own read of it.
    fn check_reservation_report(&self, bytes: &[u8]) -> Result<(), ReportError> {
        self.shared.borrow_mut().reported(bytes, &self.own);
        self.disk.check_reservation_report(bytes)
    }

    unsafe fn submit_reservation(
        &mut self,
        token: CommandToken,
        command: ReservationCommand,
        memory: DmaRange,
    ) -> Result<(), SubmitRefusal> {
        // SAFETY: The caller must satisfy the inner driver's `submit_reservation` preconditions for the unchanged `token`, `command`, and `memory`.
        let submitted = unsafe { self.disk.submit_reservation(token, command, memory) };
        if submitted.is_ok() {
            let at = self.shared.borrow_mut().issued(command, &self.own);
            self.reserved.push((token, at));
        }
        submitted
    }

    /// A pick that took completions of the disk's own asks the driver again for what they displaced, so the sink
    /// holds what a pick of the bare driver would have left there.
    fn pick_completions(&mut self, sink: &mut CompletionSink<'_>) {
        self.handed(sink);
        loop {
            let room = sink.remaining();
            self.disk
                .pick_completions(&mut CompletionSink::new(&mut self.fresh, room));
            if self.handed(sink) == 0 {
                break;
            }
        }
        self.turn();
    }

    fn drained(&self) -> bool {
        self.disk.drained()
    }

    /// Behind the first gate pass the driver admits the disk's own commands too, and a Report is a serving one.
    fn admit_medium(&mut self, gate: &Fenced) {
        self.shared.borrow_mut().admitted = true;
        self.disk.admit_medium(gate);
    }

    fn quiesce(&mut self) -> QuiesceStatus {
        let status = self.disk.quiesce();
        self.stopped |= status == QuiesceStatus::Stopped;
        status
    }

    fn service(&mut self) {
        self.disk.service();
    }

    fn lost(&self) -> bool {
        self.disk.lost()
    }

    fn loss_word(&self) -> Option<LossWord> {
        self.disk.loss_word()
    }

    fn attach_facts(&self) -> Option<&AttachFacts> {
        self.disk.attach_facts()
    }
}
