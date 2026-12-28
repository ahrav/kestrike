//! The recording disk: the driver of an armed tenure, which passes the cache's commands through, records the
//! reservation commands among them, and writes and reads the named extents when a command asks.
//!
//! Invariants, beside those of the module:
//!
//! - OWN-TOKENS: a command of the disk carries [`token`] of its extent, whose low 16 bits read 65,535. No table has a
//!   slot of that number, since a table's depth is at most 65,535, and the disk refuses a command that another caller
//!   submits under one of the four tokens. The greatest raw value is none of them: the driver's own canary read carries
//!   it. Each extent has at most one command with the driver. So no token of the disk
//!   equals an outstanding token of the cache.
//! - BUFFER-HELD: the buffer of a command goes back to its pool behind the command's terminal or behind a proven
//!   stop of the driver, and not before. A buffer whose command has neither when the driver is handed back stays
//!   in [`Kept`] until the adapter has the rig's stop.
//! - STREAM-FIRST: the disk begins an overwrite or a readback only once its own stream has no write with the
//!   driver, and a stream begun later drops the verified blocks. So no readback meets a write of its own tenure.
//! - OWN-RANGE: each command of the disk covers one named extent whole. The extents are the units directly below the cap
//!   of the driver the disk stands on, which refuses a range that ends past it.
//! - ONE-STREAM: the first status that deposes the owner, on a command of the disk or of the cache, ends the stream for
//!   the rest of the tenure, and so does the driver's loss or its proven stop. No later ask begins another. An ask for
//!   an overwrite or a readback ends the stream that runs, and a later ask can begin another behind it.
//! - LIVE-ANSWER: the disk states the stream's record for an ask only while the driver holds a write that it took for
//!   each named extent, behind a pick that offered them to the device. So the record shows four writes out at that
//!   pick, and nothing of a later moment.

use std::cell::{Cell, RefCell};
use std::collections::BTreeMap;
use std::mem::ManuallyDrop;
use std::panic::{AssertUnwindSafe, catch_unwind, resume_unwind};
use std::path::PathBuf;
use std::rc::Rc;

use super::super::super::cell::commands::told;
use super::super::super::cell::exercise::{opening, record_name};
use super::super::super::cell::inputs::Base;
use super::super::super::cell::measure::inside;
use super::super::super::cell::owner::Opened;
use super::super::super::cell::state;
use super::super::super::cell::tools::sha256_of;
use super::super::instants::{ASK_PERIOD_US, line, recorded};
use super::super::successor::Report;
use super::block::{Block, Tag, extents};
use super::fence::{Issuer, Noted};
use super::form::{EXTENTS, UNIT};
use super::records::{
    ASK, Act, Answer, Ask, Ended, Of, Overwrite, Pending, Raw, Readback, Reread, Terminals, Written,
};
use crate::failover::evidence::Pair;
use crate::storage::owner_fixture::TestPlatform;
use crate::storage::{
    AttachFacts, Buffer, BufferArena, Classification, CommandToken, Completion, CompletionSink,
    DeviceGeometry, DeviceRange, DeviceStatus, Disk, DmaRange, Fenced, LossWord, PoolKind,
    QuiesceStatus, RefusalReason, ReportError, ReservationCommand, ReservationLimits, SingleReach,
    SubmitRefusal,
};

/// How long the disk waits for the terminals of its own writes when the tenure hands its driver back.
pub(crate) const PATIENCE_US: u64 = 1_000_000;

/// What arms a tenure's disk: where its records go and whose they are, the end of the tenure's shape in bytes, the
/// clock its records state and [`PATIENCE_US`], which a case shortens where nothing runs its device at the hand-back.
/// `unconfirmed` is set once a record's publication failed. The disk publishes nothing behind that, since the entry at
/// the record's name can then be another writer's.
pub(crate) struct Armed {
    pub(crate) dir: PathBuf,
    pub(crate) base: Base,
    pub(crate) ordinal: u64,
    pub(crate) ends: u64,
    pub(crate) clock: fn() -> Option<u64>,
    pub(crate) patience_us: u64,
    pub(crate) unconfirmed: Rc<Cell<bool>>,
}

/// The buffers of commands that had no terminal when the tenure's driver was handed back.
pub(super) type Kept<'a> = Rc<RefCell<Vec<ManuallyDrop<Buffer<'a>>>>>;

impl Armed {
    /// `published` returns whether the record's publication is confirmed.
    fn published<T: Answer>(&self, record: &T) -> bool {
        if self.unconfirmed.get() {
            return false;
        }
        let name = record_name(T::ACT.kind(), self.ordinal);
        let published = state::publish(&self.dir, &name, line(record).as_bytes());
        if let Err(error) = &published {
            told(format_args!("{name}: {:?}", error.kind()));
            self.unconfirmed.set(true);
        }
        published.is_ok()
    }
}

/// One named extent with the buffer of its commands. `out` is set from a command's submit to its terminal, and `taken`
/// from the driver's word that it took the command: a submit that unwound leaves `out` alone.
struct Slot<'a> {
    range: DeviceRange,
    buffer: ManuallyDrop<Buffer<'a>>,
    out: bool,
    taken: bool,
}

/// The stream of `pending` writes. `submitted` counts each write that the driver took and each whose submit unwound,
/// `shown` marks that the record stands under the ask of `of`, and `over` that an ask for a check ended the stream.
struct Stream {
    of: Of,
    first: u64,
    submitted: u64,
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
    CommandToken::from_raw(u64::MAX - ((extent as u64 + 1) << 16))
}

fn extent_of(token: CommandToken) -> Option<usize> {
    let above = u64::MAX - token.raw();
    let extent = usize::try_from(above >> 16).ok()?.checked_sub(1)?;
    (above & 0xffff == 0 && extent < EXTENTS).then_some(extent)
}

/// The driver of an armed tenure. It holds buffers of the arena while a stream or a check runs or a command of one
/// is out. `admitted` is set at the first gate pass, `answered` is the number of the last ask the disk took, and
/// `refused` is set once an ask that the disk does not take was told. `verified` is what the last overwrite left where
/// no stream began behind it: the reading behind its last read, and its blocks. `deposed` is set at the first status
/// that deposes the owner. `preempt` is the cache's own Preempt that is with the driver: its status is no verdict on
/// the owner. `reserved` holds each reservation command of the open that is with the driver, by its token and its
/// place in `noted`.
pub(super) struct Recorder<'a, D> {
    disk: D,
    own: Issuer,
    noted: RefCell<Noted>,
    reserved: Vec<(CommandToken, usize)>,
    armed: Armed,
    arena: &'a BufferArena<TestPlatform>,
    kept: Kept<'a>,
    admitted: bool,
    answered: u64,
    looked_us: u64,
    refused: bool,
    fresh: Vec<Completion>,
    slots: Vec<Slot<'a>>,
    sequence: u64,
    stream: Option<Stream>,
    check: Option<Check>,
    verified: Option<(u64, [Block; EXTENTS])>,
    deposed: bool,
    preempt: Option<CommandToken>,
    stopped: bool,
}

impl<'a, D: Disk> Recorder<'a, D> {
    pub(super) fn new(
        disk: D,
        pair: Pair,
        armed: Armed,
        arena: &'a BufferArena<TestPlatform>,
        kept: Kept<'a>,
    ) -> Self {
        let depth = disk.geometry().queue_depth as usize;
        Self {
            disk,
            own: pair.into(),
            noted: RefCell::default(),
            reserved: Vec::new(),
            armed,
            arena,
            kept,
            admitted: false,
            answered: 0,
            looked_us: 0,
            refused: false,
            fresh: Vec::with_capacity(depth.max(1)),
            slots: Vec::new(),
            sequence: 0,
            stream: None,
            check: None,
            verified: None,
            deposed: false,
            preempt: None,
            stopped: false,
        }
    }

    /// `handed` moves what the driver gave to `sink` in its order, takes the disk's own completions out, and
    /// returns their count. What the sink refuses stays for the next pick. It looks at each status first, so a
    /// terminal of the cache that deposes the owner ends the stream ahead of the turn that would refill it.
    fn handed(&mut self, sink: &mut CompletionSink<'_>) -> usize {
        let mut own = 0;
        let mut fresh = std::mem::take(&mut self.fresh);
        fresh.retain(|completion| match extent_of(completion.token) {
            Some(extent) => {
                own += 1;
                self.landed(extent, completion.status);
                false
            }
            None => {
                let preempt = self.preempt == Some(completion.token);
                self.deposed |= self.admitted && !preempt && completion.status.deposes();
                let handed = sink.push(*completion).is_ok();
                if handed {
                    self.preempt = self.preempt.filter(|_| !preempt);
                    self.ended(completion);
                }
                !handed
            }
        });
        self.fresh = fresh;
        own
    }

    /// `ended` notes the terminal of a reservation command of the open.
    fn ended(&mut self, completion: &Completion) {
        let issued = |(token, _): &(CommandToken, _)| *token == completion.token;
        if let Some(held) = self.reserved.iter().position(issued) {
            let (_, at) = self.reserved.swap_remove(held);
            self.noted.get_mut().ended(at, completion.status.into());
        }
    }

    /// `landed` takes the terminal of the command on `extent` for the stream while one runs, and else for the check.
    fn landed(&mut self, extent: usize, status: DeviceStatus) {
        self.deposed |= status.deposes();
        let Some(slot) = self.slots.get_mut(extent) else {
            return;
        };
        (slot.out, slot.taken) = (false, false);
        if let Some(stream) = &mut self.stream {
            *stream.terminals.entry(status.into()).or_default() += 1;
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

    /// `ceased` is whether the tenure takes no further write of a stream (ONE-STREAM).
    fn ceased(&self) -> bool {
        self.deposed || self.stopped || self.disk.lost()
    }

    /// `ending` is whether the stream that runs takes no further write: it ceased, or an ask for a check ended it.
    fn ending(&self) -> bool {
        self.ceased() || self.stream.as_ref().is_some_and(|stream| stream.over)
    }

    /// `turn` runs behind each pick of a serving tenure: it looks for an ask and submits what is due.
    fn turn(&mut self) {
        if !self.admitted {
            return;
        }
        let now = (self.armed.clock)();
        if let Some(now) = now {
            self.look(now);
        }
        self.streamed();
        if let Some(now) = now {
            self.checked(now);
        }
        // A submit that unwound takes the check with it and can leave a command with the driver.
        let idle = self.stream.is_none() && self.check.is_none();
        if idle && self.outstanding() == 0 {
            self.freed();
        }
    }

    fn freed(&mut self) {
        for slot in self.slots.drain(..) {
            match slot.out && !self.stopped {
                true => self.kept.borrow_mut().push(slot.buffer),
                false => drop(ManuallyDrop::into_inner(slot.buffer)),
            }
        }
    }

    /// `lent` takes one buffer for each extent, all or none.
    fn lent(&mut self) -> bool {
        if !self.slots.is_empty() {
            return true;
        }
        let Some(starts) = extents(self.disk.geometry().capacity) else {
            return false;
        };
        let lent = starts.into_iter().map(|start| {
            let range = DeviceRange::new(start, UNIT as u32).ok()?;
            Some((range, self.arena.acquire(PoolKind::ReceiveWrite).ok()?))
        });
        let Some(lent) = lent.collect::<Option<Vec<_>>>() else {
            return false;
        };
        let slot = |(range, buffer)| Slot {
            range,
            buffer: ManuallyDrop::new(buffer),
            out: false,
            taken: false,
        };
        self.slots = lent.into_iter().map(slot).collect();
        true
    }

    fn outstanding(&self) -> u64 {
        self.slots.iter().filter(|slot| slot.out).count() as u64
    }

    /// `takes` is whether the disk takes an ask for `act` now. It takes one for the fence at any look, no other while a
    /// check is under way or a stream is ending, and none for the stream once it has ceased for the tenure.
    fn takes(&self, act: Act) -> bool {
        let busy = self.check.is_some() || (self.stream.is_some() && self.ending());
        act == Act::Fence || (!busy && (act != Act::Pending || !self.ceased()))
    }

    /// `look` reads the directory for an ask at most once in [`ASK_PERIOD_US`]. An ask stands for a later look where the
    /// start's open record does not stand yet, where no buffer is free, and where the disk does not take it now. An
    /// ask of another session than the accepted open's is told once and taken by no look.
    fn look(&mut self, now: u64) {
        if now.saturating_sub(self.looked_us) < ASK_PERIOD_US {
            return;
        }
        self.looked_us = now;
        match self.due() {
            Ok(Some(ask)) if self.takes(ask.act) && (ask.act == Act::Fence || self.lent()) => {
                self.answered = ask.of.ask;
                self.asked(ask);
            }
            Ok(_) => {}
            Err(why) => {
                if !std::mem::replace(&mut self.refused, true) {
                    told(format_args!("{why}"));
                }
            }
        }
    }

    /// `due` is an ask that the disk has not taken, of the session that the start's accepted open record states.
    fn due(&self) -> Result<Option<Ask>, String> {
        let Armed {
            dir, base, ordinal, ..
        } = &self.armed;
        let ask = recorded::<Ask>(dir, ASK, *ordinal, base)?;
        let Some(ask) = ask.filter(|ask| ask.of.ask > self.answered) else {
            return Ok(None);
        };
        let Some((open, _)) = opening(dir, *ordinal, base)? else {
            return Ok(None);
        };
        if open.open == Opened::Refused || open.session != Some(ask.of.session) {
            let name = record_name(ASK, *ordinal);
            return Err(format!(
                "{name} is of another session than the start's accepted open"
            ));
        }
        Ok(Some(ask))
    }

    /// `asked` begins what the ask names. A further ask for the stream leaves one that runs as it is, and the
    /// stream's record then answers that ask.
    fn asked(&mut self, Ask { of, act }: Ask) {
        let first = self.sequence + 1;
        match act {
            Act::Pending => {
                self.verified = None;
                let stream = self.stream.get_or_insert_with(|| Stream {
                    of: of.clone(),
                    first,
                    submitted: 0,
                    terminals: BTreeMap::new(),
                    shown: false,
                    over: false,
                });
                (stream.of, stream.shown) = (of, false);
            }
            Act::Fence => {
                self.armed.published(&self.noted.borrow().fence(of));
            }
            Act::Overwrite => {
                self.sequence += EXTENTS as u64;
                let block = |extent| Block {
                    tag: Tag::Verified,
                    session: of.session,
                    extent: extent as u64,
                    sequence: first + extent as u64,
                };
                let blocks = std::array::from_fn(block);
                self.begun(of, act, (blocks, Due::Write));
            }
            Act::Readback => match self.verified {
                Some((_, blocks)) => self.begun(of, act, (blocks, Due::Read)),
                None => told(format_args!(
                    "no readback: no overwrite of this tenure stands"
                )),
            },
        }
    }

    /// `begun` ends the stream and holds each extent to its block, from the command `due` on.
    fn begun(&mut self, of: Of, act: Act, (blocks, due): ([Block; EXTENTS], Due)) {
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
        for (extent, step) in check.steps.iter().enumerate() {
            match step.due {
                Due::Write => drop(self.written(extent, &step.block)),
                Due::Read => {
                    if self.reread(extent) {
                        check.read_us.get_or_insert(now);
                    }
                }
                Due::Nothing => {}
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
            self.armed.published(&Readback {
                of,
                waited_us: begun.map_or(0, |(read, (at, _))| read.saturating_sub(at)),
                extents: steps.map(|step| step.read).into(),
            });
            return;
        }
        self.verified = Some((now, std::array::from_fn(|extent| steps[extent].block)));
        let written = |step: Step| Written {
            sequence: step.block.sequence,
            sha256: sha256_of(&step.block.bytes()),
            write: step.write,
            read: step.read,
        };
        self.armed.published(&Overwrite {
            of,
            at_us: now,
            extents: steps.map(written).into(),
        });
    }

    /// `streamed` submits the next write of each extent whose last one ended, states the record for an ask that waits
    /// (LIVE-ANSWER), and ends a stream that has ceased once no write is out.
    fn streamed(&mut self) {
        let Some(session) = self.stream.as_ref().map(|stream| stream.of.session) else {
            return;
        };
        for extent in 0..EXTENTS {
            if self.slots[extent].out || self.ending() {
                continue;
            }
            // The attempt is counted ahead of its submit, which can unwind behind the driver's take: its number is
            // then used up, and its terminal lands on the stream that issued it. A refusal takes both back.
            self.sequence += 1;
            self.attempts(|submitted| submitted + 1);
            let block = Block {
                tag: Tag::Pending,
                session,
                extent: extent as u64,
                sequence: self.sequence,
            };
            if !self.written(extent, &block) {
                self.sequence -= 1;
                self.attempts(|submitted| submitted - 1);
            }
        }
        if self.stream.as_ref().is_some_and(|stream| !stream.shown) && self.offered() {
            let stated = |stream: &Stream| self.stated(stream, None);
            let shown = self.stream.as_ref().is_some_and(stated);
            if let Some(stream) = &mut self.stream {
                stream.shown = shown;
            }
        }
        if self.ending() && self.outstanding() == 0 {
            self.closed();
        }
    }

    fn attempts(&mut self, count: impl FnOnce(u64) -> u64) {
        if let Some(stream) = &mut self.stream {
            stream.submitted = count(stream.submitted);
        }
    }

    /// `offered` is whether the driver holds a write that it took for each extent behind a pick that found the device
    /// with nothing more to report. A driver can keep a write it took to itself until its next pick with room, so this
    /// makes one. What that pick gives the cache stays in `fresh`, ahead of what the cache's next pick gives.
    fn offered(&mut self) -> bool {
        let taken = |slots: &[Slot<'_>]| slots.iter().all(|slot| slot.taken);
        let room = self.fresh.capacity().saturating_sub(self.fresh.len());
        if !taken(&self.slots) || room == 0 {
            return false;
        }
        self.disk
            .pick_completions(&mut CompletionSink::new(&mut self.fresh, room));
        self.handed(&mut CompletionSink::new(&mut Vec::new(), 0));
        self.disk.drained() && !self.ending() && taken(&self.slots)
    }

    fn stated(&self, stream: &Stream, ended: Option<Ended>) -> bool {
        let record = Pending {
            of: stream.of.clone(),
            extents: self.slots.iter().map(ranged).collect(),
            first: stream.first,
            ended,
        };
        self.armed.published(&record)
    }

    /// `closed` ends the stream and states what it left, also for a stream that no ask has had a record of yet.
    fn closed(&mut self) {
        let Some(stream) = self.stream.take() else {
            return;
        };
        let terminals = stream.terminals.iter();
        let ended = Ended {
            submitted: stream.submitted,
            terminals: terminals
                .map(|(&status, &count)| Terminals { status, count })
                .collect(),
            outstanding: self.outstanding(),
        };
        self.stated(&stream, Some(ended));
    }

    /// `written` submits a write of `block` to its extent where no command is out on that extent, and returns whether
    /// the driver took it.
    fn written(&mut self, extent: usize, block: &Block) -> bool {
        self.submitted(extent, D::submit_write, |unit| block.fill(unit))
    }

    /// `reread` submits a read of the extent over a buffer of zeros, so a read that moved no byte reads as another
    /// block.
    fn reread(&mut self, extent: usize) -> bool {
        self.submitted(extent, D::submit_read, |unit| unit.fill(0))
    }

    /// `submitted` has `fill` lay the extent's buffer and hands the driver one command on the whole extent, where
    /// none is out on it, and returns whether the driver took it. `submit` is the driver's `submit_write` or its
    /// `submit_read`.
    fn submitted(
        &mut self,
        extent: usize,
        submit: Submit<D>,
        fill: impl FnOnce(&mut [u8]),
    ) -> bool {
        let slot = &mut self.slots[extent];
        if slot.out {
            return false;
        }
        fill(&mut slot.buffer.bytes_mut()[..UNIT]);
        let Ok(memory) = slot.buffer.range(UNIT as u32) else {
            return false;
        };
        slot.out = true;
        // SAFETY: `memory` is the prefix of an arena buffer that this slot holds alone, and `slot.out` keeps it out of
        // its pool and out of every reference until the command's terminal or a proven stop (BUFFER-HELD); it is set
        // ahead of the call, so a submit that unwinds leaves it set. `memory` and the slot's range are both one unit,
        // a multiple of the device's block size, and the token is the extent's alone: `slot.out` was unset, so no
        // other command is out under it (OWN-TOKENS). The disk hands the driver on only through `returned`.
        let submitted = unsafe { submit(&mut self.disk, token(extent), slot.range, memory) };
        slot.out = submitted.is_ok();
        slot.taken = slot.out;
        slot.out
    }

    /// `callers` refuses a command that another caller submits under a token of the disk: its terminal would be taken
    /// for one of the disk's own. No command table issues such a token.
    fn callers(&self, token: CommandToken) -> Result<(), SubmitRefusal> {
        let reason = match self.stopped {
            true => RefusalReason::DeviceGone,
            false => RefusalReason::NotVerified,
        };
        match extent_of(token) {
            Some(_) => Err(SubmitRefusal { reason, code: None }),
            None => Ok(()),
        }
    }

    /// `returned` gives the driver up for the rig's stop. It submits nothing more, and takes the terminals of the
    /// disk's own commands that come inside the armed patience. The cache's table released the driver idle or
    /// stopped, so no completion it picks here is one the cache waits for.
    pub(super) fn returned(mut self) -> D {
        let (clock, patience) = (self.armed.clock, self.armed.patience_us);
        let until = clock().map_or(0, |now| now.saturating_add(patience));
        let mut fresh = std::mem::take(&mut self.fresh);
        let room = fresh.capacity();
        fresh.clear();
        while !self.stopped && self.outstanding() > 0 && inside(clock(), until) {
            self.disk
                .pick_completions(&mut CompletionSink::new(&mut fresh, room));
            for completion in fresh.drain(..) {
                if let Some(extent) = extent_of(completion.token) {
                    self.landed(extent, completion.status);
                }
            }
        }
        self.closed();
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
// caller's obligations cover the inner call. It refuses a submit under one of its own four tokens ahead of the inner
// driver, which then takes nothing. Its own commands keep the contract as the module's invariants state:
// each token is unique among the driver's (OWN-TOKENS), and each buffer is the disk's alone from the submit to the
// command's end (BUFFER-HELD). A pick takes the disk's own completions out and keeps one the sink refuses for the
// next pick, so each command of the cache is reported once, in the inner driver's order (I2, I5). A pick whose inner
// pick unwinds hands on what that one pushed and resumes the unwind (I12).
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
        self.callers(token)?;
        // SAFETY: The caller must satisfy the inner driver's `submit_read` preconditions for the unchanged `token`, `device`, and `memory`.
        unsafe { self.disk.submit_read(token, device, memory) }
    }

    unsafe fn submit_write(
        &mut self,
        token: CommandToken,
        device: DeviceRange,
        memory: DmaRange,
    ) -> Result<(), SubmitRefusal> {
        self.callers(token)?;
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
        let (mut noted, report) = (self.noted.borrow_mut(), Report::of(bytes));
        match self.admitted {
            true => noted.served(report, &self.own, self.armed.clock),
            false => noted.opened(report),
        }
        self.disk.check_reservation_report(bytes)
    }

    unsafe fn submit_reservation(
        &mut self,
        token: CommandToken,
        command: ReservationCommand,
        memory: DmaRange,
    ) -> Result<(), SubmitRefusal> {
        self.callers(token)?;
        // SAFETY: The caller must satisfy the inner driver's `submit_reservation` preconditions for the unchanged `token`, `command`, and `memory`.
        let submitted = unsafe { self.disk.submit_reservation(token, command, memory) };
        if submitted.is_ok() {
            if matches!(command, ReservationCommand::PreemptEnded(_)) {
                self.preempt = Some(token);
            }
            if !self.admitted {
                let at = self.noted.get_mut().issued(command, &self.own);
                self.reserved.push((token, at));
            }
        }
        submitted
    }

    /// A pick that took completions of the disk's own asks the driver again for what they displaced, so the sink
    /// holds what a pick of the bare driver would have left there. So it does where the driver's pick unwinds behind
    /// its pushes: they are handed on ahead of the unwind, and the disk takes no turn.
    fn pick_completions(&mut self, sink: &mut CompletionSink<'_>) {
        self.handed(sink);
        loop {
            let room = sink.remaining();
            let (disk, fresh) = (&mut self.disk, &mut self.fresh);
            let pick = || disk.pick_completions(&mut CompletionSink::new(fresh, room));
            let unwound = catch_unwind(AssertUnwindSafe(pick)).err();
            let own = self.handed(sink);
            if let Some(payload) = unwound {
                resume_unwind(payload);
            }
            if own == 0 {
                break;
            }
        }
        self.turn();
    }

    /// A completion of the cache that waits here is one the device reported.
    fn drained(&self) -> bool {
        self.fresh.is_empty() && self.disk.drained()
    }

    /// Behind the first gate pass the driver admits the disk's own commands too, and a Report is a serving one.
    fn admit_medium(&mut self, gate: &Fenced) {
        self.admitted = true;
        self.disk.admit_medium(gate);
    }

    /// Behind a proven stop no completion is reported (I6), also none that waits here for the cache's next pick.
    fn quiesce(&mut self) -> QuiesceStatus {
        let status = self.disk.quiesce();
        if status == QuiesceStatus::Stopped {
            self.stopped = true;
            self.fresh.clear();
        }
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
