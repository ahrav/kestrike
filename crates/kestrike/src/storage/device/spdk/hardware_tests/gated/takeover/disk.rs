//! The recording disk: the driver of an armed tenure, which passes the cache's commands through, and writes the
//! named extents when a command asks.
//!
//! Invariants, beside those of the module:
//!
//! - OWN-TOKENS: a command of the disk carries [`token`] of its extent, whose low 16 bits lie past every slot of a
//!   command table, and each extent has at most one command with the driver. So no token of the disk equals one of
//!   the cache's outstanding tokens.
//! - BUFFER-HELD: the buffer of a command goes back to its pool behind the command's terminal or behind a proven
//!   stop of the driver, and not before. A buffer whose command has neither when the driver is handed back stays
//!   with [`Shared`] until the adapter has the rig's stop.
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
use super::super::instants::{ASK_PERIOD_US, line, recorded};
use super::block::{Block, Tag, extents};
use super::form::{EXTENTS, UNIT};
use super::records::{ASK, Act, Ask, Ended, Of, Pending, Raw, Terminals};
use crate::storage::owner_fixture::TestPlatform;
use crate::storage::{
    AttachFacts, Buffer, BufferArena, CommandToken, Completion, CompletionSink, DeviceGeometry,
    DeviceRange, DeviceStatus, Disk, DmaRange, Fenced, LossWord, PoolKind, QuiesceStatus,
    ReportError, ReservationCommand, ReservationLimits, SingleReach, SubmitRefusal,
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

/// What the drivers of one tenure share: whether the gate passed, the asks answered, and the buffers of commands
/// that had no terminal when their driver was handed back.
pub(super) struct Shared<'a> {
    armed: Armed,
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
            admitted: false,
            answered: 0,
            looked_us: 0,
            refused: false,
            kept: Vec::new(),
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
/// stands under the ask of `of`, and `over` that no further write is submitted: behind a deposing status or the
/// hand-back.
struct Stream {
    of: Of,
    first: u64,
    submitted: u64,
    begun: [bool; EXTENTS],
    terminals: BTreeMap<Raw, u64>,
    shown: bool,
    over: bool,
}

/// The token of the disk's command on the extent `extent`.
fn token(extent: usize) -> CommandToken {
    CommandToken::from_raw(u64::MAX - extent as u64)
}

fn extent_of(token: CommandToken) -> Option<usize> {
    let extent = usize::try_from(u64::MAX - token.raw()).ok()?;
    (extent < EXTENTS).then_some(extent)
}

/// The driver of an armed tenure. It holds buffers of the arena only while a stream runs.
pub(super) struct Recorder<'a, D> {
    disk: D,
    arena: &'a BufferArena<TestPlatform>,
    shared: Rc<RefCell<Shared<'a>>>,
    fresh: Vec<Completion>,
    slots: Vec<Slot<'a>>,
    sequence: u64,
    stream: Option<Stream>,
    stopped: bool,
}

impl<'a, D: Disk> Recorder<'a, D> {
    pub(super) fn new(
        disk: D,
        arena: &'a BufferArena<TestPlatform>,
        shared: Rc<RefCell<Shared<'a>>>,
    ) -> Self {
        let depth = disk.geometry().queue_depth as usize;
        Self {
            disk,
            arena,
            shared,
            fresh: Vec::with_capacity(depth.max(1)),
            slots: Vec::new(),
            sequence: 0,
            stream: None,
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
            None => sink.push(*completion).is_err(),
        });
        self.fresh = fresh;
        own
    }

    fn landed(&mut self, extent: usize, status: DeviceStatus) {
        if let Some(slot) = self.slots.get_mut(extent) {
            slot.out = false;
        }
        if let Some(stream) = &mut self.stream {
            *stream.terminals.entry(status.into()).or_default() += 1;
            stream.over |= status.deposes();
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
        if self.stream.is_none() {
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

    /// `look` reads the directory for an ask at most once in [`ASK_PERIOD_US`]. An ask that finds a stream that is
    /// ending or no free buffer stands for a later look.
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
        if closing || !self.lent() {
            return;
        }
        self.shared.borrow_mut().answered = ask.of.ask;
        self.asked(ask);
    }

    /// `asked` begins the stream, or puts the one that runs under the number of a further ask.
    fn asked(&mut self, Ask { of, act }: Ask) {
        let Act::Pending = act;
        let first = self.sequence + 1;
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
        let slot = &mut self.slots[extent];
        block.fill(&mut slot.buffer.bytes_mut()[..UNIT]);
        let Ok(memory) = slot.buffer.range(UNIT as u32) else {
            return false;
        };
        slot.out = true;
        // SAFETY: `memory` is the prefix of an arena buffer that this slot holds alone, and `slot.out` keeps it out of
        // its pool and out of every reference until the command's terminal or a proven stop (BUFFER-HELD); it is set
        // ahead of the call, so a submit that unwinds leaves it set. `memory` and the slot's range are both one unit,
        // a multiple of the device's block size, and the token is the extent's alone, with no other command out
        // under it (OWN-TOKENS). The disk hands the driver on only through `returned`.
        let submitted = unsafe { self.disk.submit_write(token(extent), slot.range, memory) };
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

    fn check_reservation_report(&self, bytes: &[u8]) -> Result<(), ReportError> {
        self.disk.check_reservation_report(bytes)
    }

    unsafe fn submit_reservation(
        &mut self,
        token: CommandToken,
        command: ReservationCommand,
        memory: DmaRange,
    ) -> Result<(), SubmitRefusal> {
        // SAFETY: The caller must satisfy the inner driver's `submit_reservation` preconditions for the unchanged `token`, `command`, and `memory`.
        unsafe { self.disk.submit_reservation(token, command, memory) }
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

    /// Behind the first gate pass the driver admits the disk's own commands too.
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
