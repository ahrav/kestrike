//! The recording disk: the driver of an armed tenure, which passes the cache's commands through, records the
//! reservation commands of its open and what each Report lists, and writes and reads the named extents when a command
//! asks.
//!
//! Invariants, beside those of the module:
//!
//! - OWN-TOKENS: a command of the disk carries [`token`] of its extent, whose low 16 bits read 65,535. No table has a
//!   slot of that number, since a table's depth is at most 65,535, and the disk refuses a command that another caller
//!   submits under one of the four tokens. The greatest raw value is none of them: the driver's own canary read carries
//!   it. Each extent has at most one command with the driver. So no token of the disk
//!   equals an outstanding token of the cache.
//! - BUFFER-HELD: the buffer of a command goes back to its pool behind the command's terminal or behind a proven
//!   stop of the driver, and not before. A buffer whose command has neither when the driver is handed back stays in
//!   [`Kept`] until the adapter has the rig's stop. So does the buffer of each command that is out as a pick of the
//!   driver unwinds: neither a terminal behind that pick nor the driver's own word of a stop returns it.
//! - STREAM-FIRST: the disk begins an overwrite or a readback only once its own stream has no write with the
//!   driver, and a stream begun later drops the verified blocks. So no readback meets a write of its own tenure.
//! - OWN-RANGE: each command of the disk covers one named extent whole. The extents are the units directly below the cap
//!   of the driver the disk stands on, which refuses a range that ends past it.
//! - ONE-STREAM: the first status that deposes the owner, on a command of the disk or of the cache, ends the stream for
//!   the rest of the tenure, and so does the driver's loss, a pick of the driver that unwinds, the first request for
//!   its stop, whatever the driver answers it, or a record of the disk that its worker could not confirm, from the
//!   owner's turn that takes the worker's answer. Behind each of these the disk submits no further command of its own
//!   and takes no ask for a stream, an overwrite or a readback. An ask for an overwrite ends the stream that runs, and
//!   a later ask can begin another behind it. An ask for a readback beside a stream begins nothing.
//! - CUT-SHORT: a check that is under way as the owner is deposed, the driver is lost or a record is not confirmed ends
//!   behind the terminals of its commands that are out, and its record states each extent it did not read as unequal. A
//!   lost driver can give no such terminal: the check then stays under way to the hand-back and states no record. Behind
//!   a record that was not confirmed the worker has ended, so the check's record is not published. Behind a request for
//!   the driver's stop or an unwound pick the check states none either.
//! - FAILED-STAYS: the first check of a tenure that finds an extent unequal is its last. The disk notes that ahead of
//!   the record's publication, so it takes no ask for another check either where that ask stood before the record did.
//! - NAMED-OVERWRITE: a readback begins only where its ask names the overwrite whose blocks the disk holds, by the number
//!   of that overwrite's ask, and its record states the number that the disk holds. A further overwrite replaces the
//!   number with the blocks, and a stream drops both.
//! - COUNTED: a stream that ended still counts each terminal of its writes, once, until the last one or the driver's
//!   hand-back. A write that its record states as outstanding had no terminal that the disk counted. It may have
//!   landed: neither an unwound pick nor a stop is a terminal.
//! - LIVE-ANSWER: the disk states the stream's record for an ask only while the driver holds a write that it took for
//!   each named extent, behind a pick that offered them to the device. So the record shows four writes out at that
//!   pick, and nothing of a later moment. That finding alone sets `together` in the stream's record, which keeps it
//!   through a further ask and the stream's end. An end with no such pick ahead of it leaves the member false.
//! - OFF-PICK: no call that the cache makes of the disk reads or writes the state directory. The disk takes an ask from
//!   its [`Desk`](super::desk::Desk) and leaves its records there. The owner's turn hands the look for the one and the
//!   publication of the other to the tenure's worker and waits for neither, so neither holds up a pick or a Report,
//!   however slow the state directory is. The owner waits for the worker at the driver's hand-back alone, behind which
//!   no turn comes.
//! - LATE-LAST: the disk of a former armed `refused` submits one write and behind its terminal one read of each named
//!   extent as the tenure hands its driver back, the one exception to ONE-STREAM. It does so only where a Report behind
//!   the gate pass listed no registration of the own pair, so each comes behind that Report. A driver that was asked for
//!   its stop, that is lost or that still has a command of the stream gets none, and the record states none. A disk with
//!   a record that its worker could not confirm, or whose worker is gone, sends none either, since nothing could state
//!   them. The rig's stop comes behind them. The second host's disk sends none in any form: its named extents hold the
//!   blocks that it verified.

use std::cell::RefCell;
use std::collections::BTreeMap;
use std::mem::ManuallyDrop;
use std::panic::{AssertUnwindSafe, catch_unwind, resume_unwind};
use std::rc::Rc;
use std::thread;

use super::super::super::cell::commands::told;
use super::super::super::cell::measure::inside;
use super::super::super::cell::tools::sha256_of;
use super::super::successor::Report;
use super::block::{Block, Tag, extents, start_of};
use super::desk::Shared;
use super::fence::{Issuer, Noted};
use super::form::{EXTENTS, UNIT};
use super::late::{Attempt, Attempts, Late, Terminal};
use super::records::{
    Act, Ask, Ended, Of, Overwrite, Pending, Raw, Readback, Reread, Terminals, Written,
};
use crate::failover::evidence::Pair;
use crate::storage::owner_fixture::TestPlatform;
use crate::storage::{
    AttachFacts, Buffer, BufferArena, Classification, CommandToken, Completion, CompletionSink,
    DeviceGeometry, DeviceRange, DeviceStatus, Disk, DmaRange, Fenced, LossWord, PoolKind,
    QuiesceStatus, RefusalReason, ReportError, ReservationCommand, ReservationLimits, SingleReach,
    SubmitRefusal,
};

/// The buffers of commands that had neither a terminal nor a proven stop when the tenure's driver was handed back, or
/// that were out when a pick of it unwound. The device can still read or write each, so no safe call gives one out, a
/// view of its bytes or its slot of the pool. One that is dropped with buffers in it leaks them.
#[derive(Clone, Default)]
pub(super) struct Kept<'a>(Rc<RefCell<Vec<ManuallyDrop<Buffer<'a>>>>>);

impl<'a> Kept<'a> {
    fn keep(&self, buffer: ManuallyDrop<Buffer<'a>>) {
        self.0.borrow_mut().push(buffer);
    }

    /// The place of each kept buffer in the arena, which tells whose command it serves.
    pub(super) fn offsets(&self) -> Vec<usize> {
        let offset =
            |buffer: &ManuallyDrop<Buffer<'_>>| Some(buffer.range(UNIT as u32).ok()?.offset());
        self.0.borrow().iter().filter_map(offset).collect()
    }

    /// `release` returns each kept buffer to its pool.
    ///
    /// # Safety
    ///
    /// The stop of the driver that the buffers' commands went to is proven, so the device accesses none of them.
    pub(super) unsafe fn release(&self) {
        for buffer in self.0.borrow_mut().drain(..) {
            drop(ManuallyDrop::into_inner(buffer));
        }
    }
}

/// One named extent with the buffer of its commands. `buffer` is `None` once a pick of the driver unwound: the slot then
/// serves the stream's count alone. `out` is set from a command's submit to its terminal, and `taken` from the driver's
/// word that it took the command: a submit that unwound leaves `out` alone.
struct Slot<'a> {
    range: DeviceRange,
    buffer: Option<ManuallyDrop<Buffer<'a>>>,
    out: bool,
    taken: bool,
}

/// The stream of `pending` writes. `submitted` counts each write that the driver took and each whose submit unwound.
/// `shown` marks that the record under the ask of `of` was left on the desk, `together` that a pick found four writes
/// out for this ask or an earlier one (LIVE-ANSWER), `ended` that the record of the stream's end was left, and `over`
/// that an ask for a check ended the stream.
struct Stream {
    of: Of,
    first: u64,
    submitted: u64,
    terminals: BTreeMap<Raw, u64>,
    shown: bool,
    together: bool,
    ended: bool,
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

/// An overwrite or a readback under way. `read_us` is the reading ahead of its first read that the driver took or whose
/// submit unwound.
struct Check {
    of: Of,
    act: Act,
    steps: [Step; EXTENTS],
    read_us: Option<u64>,
}

/// What the last overwrite left: the number of its ask, the reading behind its last read, and its blocks.
#[derive(Clone, Copy)]
struct Verified {
    ask: u64,
    at_us: u64,
    blocks: [Block; EXTENTS],
}

/// The late commands of a hand-back. `rows` is what their record states. `fresh` holds the status of each command that the
/// last pick ended, until the clock's reading behind that pick tells whether it came inside its wait.
struct Trying {
    rows: [Attempts; EXTENTS],
    fresh: [Option<DeviceStatus>; EXTENTS],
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
/// is out. `admitted` is set at the first gate pass of the own pair. `verified` is what the last overwrite left where no
/// stream began behind it. `failed` is set once a check found an extent unequal.
/// `deposed` is set at the first status that deposes the owner, `halted` at the first request for the driver's stop and
/// behind a pick of it that unwound, and `stopped` behind a proven stop. `preempt` is the cache's own Preempt that is
/// with the driver: its status is no verdict on the owner. `reserved` holds each reservation command of the open that is
/// with the driver, by its token and its place in `noted`. `last` is the last ask that the disk took, and `late` holds
/// the late commands while the hand-back submits them (LATE-LAST).
pub(super) struct Recorder<'a, D> {
    disk: D,
    own: Issuer,
    noted: RefCell<Noted>,
    reserved: Vec<(CommandToken, usize)>,
    pub(super) desk: Shared,
    arena: &'a BufferArena<TestPlatform>,
    kept: Kept<'a>,
    admitted: bool,
    fresh: Vec<Completion>,
    slots: Vec<Slot<'a>>,
    sequence: u64,
    stream: Option<Stream>,
    check: Option<Check>,
    verified: Option<Verified>,
    failed: bool,
    last: Option<Of>,
    late: Option<Trying>,
    deposed: bool,
    preempt: Option<CommandToken>,
    halted: bool,
    stopped: bool,
}

impl<'a, D: Disk> Recorder<'a, D> {
    pub(super) fn new(
        disk: D,
        pair: Pair,
        desk: Shared,
        arena: &'a BufferArena<TestPlatform>,
        kept: Kept<'a>,
    ) -> Self {
        let depth = disk.geometry().queue_depth as usize;
        Self {
            disk,
            own: pair.into(),
            noted: RefCell::default(),
            reserved: Vec::new(),
            desk,
            arena,
            kept,
            admitted: false,
            fresh: Vec::with_capacity(depth.max(1)),
            slots: Vec::new(),
            sequence: 0,
            stream: None,
            check: None,
            verified: None,
            failed: false,
            last: None,
            late: None,
            deposed: false,
            preempt: None,
            halted: false,
            stopped: false,
        }
    }

    /// `handed` moves what the driver gave to `sink` in its order, takes the disk's own completions out, and returns
    /// their count. It looks at each status first, so a terminal of the cache that deposes the owner ends the stream
    /// ahead of the turn that would refill it. The sink has room for each, since [`picked`](Self::picked) asks the
    /// driver for no more than the sink holds.
    fn handed(&mut self, sink: &mut CompletionSink<'_>) -> usize {
        let mut own = 0;
        let mut fresh = std::mem::take(&mut self.fresh);
        for completion in fresh.drain(..) {
            if let Some(extent) = extent_of(completion.token) {
                own += 1;
                self.landed(extent, completion.status);
                continue;
            }
            let preempt = self.preempt == Some(completion.token);
            self.deposed |= self.admitted && !preempt && completion.status.deposes();
            if preempt {
                self.preempt = None;
            }
            self.ended(&completion);
            let handed = sink.push(completion);
            debug_assert!(handed.is_ok(), "a completion with no room in the sink");
        }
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

    /// `landed` takes the terminal of the command on `extent` for the late commands once the hand-back submits them, for
    /// the stream while one is there, also behind the stream's end (COUNTED), and else for the check.
    fn landed(&mut self, extent: usize, status: DeviceStatus) {
        self.deposed |= status.deposes();
        let Some(slot) = self.slots.get_mut(extent) else {
            return;
        };
        (slot.out, slot.taken) = (false, false);
        if let Some(late) = &mut self.late {
            late.fresh[extent] = Some(status);
            return;
        }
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
                let unit = slot.buffer.as_ref().filter(|_| whole);
                let unit = unit.and_then(|buffer| buffer.bytes().first_chunk());
                step.read.read = Some(status.into());
                step.read.differs = unit.and_then(|unit| step.block.differs(unit));
                step.read.equal = unit.is_some() && step.read.differs.is_none();
                step.due = Due::Nothing;
            }
            Due::Nothing => {}
        }
    }

    /// `ceased` is whether the disk submits no further command of its own in this tenure (ONE-STREAM), of a stream or
    /// of a check. It reads the desk, which no caller holds borrowed across the call.
    fn ceased(&self) -> bool {
        self.deposed || self.halted || !self.desk.borrow().confirms() || self.disk.lost()
    }

    /// `ending` is whether the stream that runs takes no further write: it ceased, or an ask for a check ended it.
    fn ending(&self) -> bool {
        self.ceased() || self.stream.as_ref().is_some_and(|stream| stream.over)
    }

    /// `picked` makes each pick of the driver that the disk makes, for as many completions as `sink` still holds, and
    /// hands them on to `sink`. It returns the count of the disk's own among them.
    ///
    /// # Errors
    ///
    /// The payload of a driver's pick that unwound. By then what the driver pushed ahead of the unwind is handed on, the
    /// stream takes no further write, its record states its end with what it counted so far, and each buffer has left its
    /// slot, the one of a command still out for [`Kept`]. The stream stays and goes on counting (COUNTED). A check is
    /// closed there and states no record.
    fn picked(&mut self, sink: &mut CompletionSink<'_>) -> thread::Result<usize> {
        let (disk, fresh, room) = (&mut self.disk, &mut self.fresh, sink.remaining());
        let pick = || disk.pick_completions(&mut CompletionSink::new(fresh, room));
        let picked = catch_unwind(AssertUnwindSafe(pick));
        let own = self.handed(sink);
        if picked.is_err() {
            self.halted = true;
            self.stated(true);
            if let Some(stream) = &mut self.stream {
                stream.ended = true;
            }
            self.check = None;
            self.parted(false);
        }
        picked.map(|()| own)
    }

    /// `served` is the cache's pick. A pick that took completions of the disk's own asks the driver again for what they
    /// displaced, so the sink holds what a pick of the bare driver would have left there.
    fn served(&mut self, sink: &mut CompletionSink<'_>) -> thread::Result<()> {
        while self.picked(sink)? > 0 {}
        self.turn(sink)
    }

    /// `turn` runs behind each pick of a serving tenure: it takes the ask that the owner's last look left on the desk
    /// and submits what is due. An ask that the disk does not take now, or that finds no buffer free, is dropped here: it
    /// stands in the state directory.
    fn turn(&mut self, sink: &mut CompletionSink<'_>) -> thread::Result<()> {
        if !self.admitted {
            return Ok(());
        }
        let ask = self.desk.borrow_mut().asked.take();
        if let Some(ask) = ask
            && self.takes(ask.act)
            && (ask.act == Act::Fence || self.lent())
        {
            self.desk.borrow_mut().answered = ask.of.ask;
            self.last = Some(ask.of.clone());
            self.asked(ask);
        }
        self.streamed(sink)?;
        self.checked();
        // A pick that unwound closes the check and can leave its commands with the driver.
        let idle = self.stream.is_none() && self.check.is_none();
        if idle && self.outstanding() == 0 {
            self.freed();
        }
        Ok(())
    }

    fn freed(&mut self) {
        self.parted(self.stopped);
        self.slots.clear();
    }

    /// `parted` takes the buffer out of each slot, which stays: that of a command still out goes to [`Kept`], or back to
    /// its pool with every other one where the driver's stop is `proven`.
    fn parted(&mut self, proven: bool) {
        for slot in &mut self.slots {
            let Some(buffer) = slot.buffer.take() else {
                continue;
            };
            match slot.out && !proven {
                true => self.kept.keep(buffer),
                false => drop(ManuallyDrop::into_inner(buffer)),
            }
        }
    }

    /// `lent` takes one buffer for each extent, all or none, and none for a driver whose blocks do not divide a unit.
    fn lent(&mut self) -> bool {
        if !self.slots.is_empty() {
            return true;
        }
        let DeviceGeometry {
            capacity,
            block_size: block,
            ..
        } = self.disk.geometry();
        if !(UNIT as u32).is_multiple_of(block) {
            return false;
        }
        let Some(starts) = extents(capacity) else {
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
            buffer: Some(ManuallyDrop::new(buffer)),
            out: false,
            taken: false,
        };
        self.slots = lent.into_iter().map(slot).collect();
        true
    }

    fn outstanding(&self) -> u64 {
        self.slots.iter().filter(|slot| slot.out).count() as u64
    }

    /// `takes` is whether the disk takes an ask for `act` now. It takes one for the fence at any pick, since that submits
    /// nothing. It takes no other while a check is under way or a stream is ending or once the disk has ceased, and none
    /// for a check behind one that failed (FAILED-STAYS).
    fn takes(&self, act: Act) -> bool {
        let busy = self.check.is_some() || (self.stream.is_some() && self.ending());
        let free = !busy && !self.ceased();
        act == Act::Fence || (free && (act == Act::Pending || !self.failed))
    }

    /// `asked` begins what the ask names. A further ask for the stream leaves one that runs as it is, and the
    /// stream's record then answers that ask. An ask for a readback of another overwrite than the one whose blocks the disk
    /// holds begins nothing (NAMED-OVERWRITE).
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
                    together: false,
                    ended: false,
                    over: false,
                });
                (stream.of, stream.shown) = (of, false);
            }
            Act::Fence => {
                let fence = self.noted.borrow().fence(of);
                self.desk.borrow_mut().put(&fence);
            }
            Act::Overwrite => {
                self.sequence += EXTENTS as u64;
                let start = start_of(&of.started);
                let block = |extent| Block {
                    tag: Tag::Verified,
                    session: of.session,
                    extent: extent as u64,
                    sequence: first + extent as u64,
                    start,
                };
                let blocks = std::array::from_fn(block);
                self.begun(of, act, (blocks, Due::Write));
            }
            Act::Readback { overwrite_ask, .. } => match self.verified {
                Some(held) if held.ask == overwrite_ask => {
                    self.begun(of, act, (held.blocks, Due::Read));
                }
                Some(held) => told(format_args!(
                    "no readback: it is asked behind the overwrite of ask {overwrite_ask}, and the blocks of ask {} stand",
                    held.ask
                )),
                None => told(format_args!(
                    "no readback: no overwrite of this tenure stands, or a stream began behind it"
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
    /// leaves its record on the desk once no extent has one left. The check stays in its place across each submit: one
    /// that unwinds behind the driver's take leaves a command out, whose terminal then lands on the check that issued it,
    /// and no ask is taken meanwhile. Where the clock gives no reading for the record, the check waits for a later pick.
    fn checked(&mut self) {
        if self.stream.is_some() || self.halted || self.check.is_none() {
            return;
        }
        let clock = self.desk.borrow().clock;
        let Some(now) = clock() else {
            return;
        };
        for extent in 0..EXTENTS {
            self.advanced(extent, now);
        }
        let ended = |check: &mut Check| check.steps.iter().all(|step| step.due == Due::Nothing);
        if let Some(check) = self.check.take_if(ended) {
            self.judged(check, now);
        }
    }

    /// `advanced` submits what is due on `extent`, where no command is out there. A disk that ceased submits nothing and
    /// leaves the extent as its commands so far left it (CUT-SHORT). The reading of the first read is noted ahead of its
    /// submit, and a refusal takes it back.
    fn advanced(&mut self, extent: usize, now: u64) {
        let ceased = self.ceased();
        let Some(check) = &mut self.check else {
            return;
        };
        if self.slots[extent].out {
            return;
        }
        let (step, first) = (&mut check.steps[extent], check.read_us);
        if ceased {
            step.due = Due::Nothing;
        }
        let block = step.block;
        match step.due {
            Due::Write => drop(self.written(extent, &block)),
            Due::Read => {
                check.read_us = first.or(Some(now));
                if !self.reread(extent)
                    && let Some(check) = &mut self.check
                {
                    check.read_us = first;
                }
            }
            Due::Nothing => {}
        }
    }

    /// `judged` leaves the record of a check that has no command left, behind the note of an unequal extent
    /// (FAILED-STAYS).
    fn judged(&mut self, check: Check, now: u64) {
        let Check {
            of,
            act,
            steps,
            read_us,
        } = check;
        self.failed |= steps.iter().any(|step| !step.read.equal);
        if let Act::Readback { asked_wait_us, .. } = act {
            // The disk takes no ask while a check is under way, so the blocks that the reads were held to still stand.
            let Some(held) = self.verified else {
                return;
            };
            self.desk.borrow_mut().put(&Readback {
                of,
                asked_wait_us,
                waited_us: read_us.map_or(0, |read| read.saturating_sub(held.at_us)),
                extents: steps.map(|step| step.read),
                overwrite_ask: held.ask,
            });
            return;
        }
        self.verified = Some(Verified {
            ask: of.ask,
            at_us: now,
            blocks: std::array::from_fn(|extent| steps[extent].block),
        });
        let written = |step: Step| Written {
            sequence: step.block.sequence,
            sha256: sha256_of(&step.block.bytes()),
            write: step.write,
            read: step.read,
        };
        self.desk.borrow_mut().put(&Overwrite {
            of,
            at_us: now,
            extents: steps.map(written),
        });
    }

    /// `streamed` submits the next write of each extent whose last one ended, states the record for an ask that waits
    /// (LIVE-ANSWER), and has a stream that ceased state its end.
    fn streamed(&mut self, sink: &mut CompletionSink<'_>) -> thread::Result<()> {
        let of = self.stream.as_ref().map(|stream| &stream.of);
        let Some((session, start)) = of.map(|of| (of.session, start_of(&of.started))) else {
            return Ok(());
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
                start,
            };
            if !self.written(extent, &block) {
                self.sequence -= 1;
                self.attempts(|submitted| submitted - 1);
            }
        }
        if self.stream.as_ref().is_some_and(|stream| !stream.shown) && self.offered(sink)? {
            if let Some(stream) = &mut self.stream {
                (stream.shown, stream.together) = (true, true);
            }
            self.stated(false);
        }
        if self.ending() {
            self.ceasing();
        }
        Ok(())
    }

    fn attempts(&mut self, count: impl FnOnce(u64) -> u64) {
        if let Some(stream) = &mut self.stream {
            stream.submitted = count(stream.submitted);
        }
    }

    /// `offered` is whether the driver holds a write that it took for each extent behind a pick that found the device
    /// with nothing more to report. A driver can keep a write it took to itself until its next pick with room, so this
    /// makes one where the cache's sink still has room. With a full sink the answer waits for a later pick, and what is
    /// ready stays with the driver.
    fn offered(&mut self, sink: &mut CompletionSink<'_>) -> thread::Result<bool> {
        let taken = |slots: &[Slot<'_>]| slots.iter().all(|slot| slot.taken);
        if !taken(&self.slots) || sink.remaining() == 0 {
            return Ok(false);
        }
        self.picked(sink)?;
        Ok(self.disk.drained() && !self.ending() && taken(&self.slots))
    }

    /// `stated` leaves the stream's record on the desk: of a running stream, or of one that `ended`, with what it left
    /// so far.
    fn stated(&self, ended: bool) {
        let Some(stream) = &self.stream else {
            return;
        };
        let left = || Ended {
            submitted: stream.submitted,
            terminals: (stream.terminals.iter())
                .map(|(&status, &count)| Terminals { status, count })
                .collect(),
            outstanding: self.outstanding(),
        };
        let record = Pending {
            of: stream.of.clone(),
            extents: self.slots.iter().map(ranged).collect(),
            first: stream.first,
            together: stream.together,
            ended: ended.then(left),
            store_files: None,
            ledger: None,
            launch: None,
        };
        self.desk.borrow_mut().put(&record);
    }

    /// `ceasing` states the end of a stream that takes no further write as soon as it is called, with each write still
    /// out as outstanding, and once more behind the last terminal, where it closes the stream. So no record of a
    /// running stream stands while the last writes drain.
    fn ceasing(&mut self) {
        if self.outstanding() == 0 {
            self.closed();
        } else if let Some(stream) = &mut self.stream
            && !std::mem::replace(&mut stream.ended, true)
        {
            self.stated(true);
        }
    }

    /// `closed` ends the stream's count and states what it left, also for a stream that no ask has had a record of yet.
    fn closed(&mut self) {
        self.stated(true);
        self.stream = None;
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
        let Some(buffer) = &mut slot.buffer else {
            return false;
        };
        fill(&mut buffer.bytes_mut()[..UNIT]);
        let Ok(memory) = buffer.range(UNIT as u32) else {
            return false;
        };
        slot.out = true;
        // SAFETY: `memory` is the prefix of an arena buffer that this slot holds alone, and `slot.out` keeps it out of
        // its pool and out of every reference until the command's terminal or a proven stop (BUFFER-HELD); it is set
        // ahead of the call, so a submit that unwinds leaves it set. `memory` and the slot's range are both one unit,
        // which `lent` found to be a multiple of the device's block size ahead of the first slot, and a driver's
        // geometry is constant for its life. The token is the extent's alone: `slot.out` was unset, so no
        // other command is out under it (OWN-TOKENS). `returned` alone drops a slot whose command is out, and
        // `last_tried` lends again only where none was. The disk hands the driver on only through `returned`.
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

    /// `returned` gives the driver up for the rig's stop, behind the tenure's last pick and last turn. It has the
    /// worker publish the stream's end, submits nothing more, takes the terminals of the disk's own commands that come
    /// inside the armed patience, and has the worker publish the closing record. It waits for the worker's answer to each
    /// record it hands over and to the one look that can be out, a wait that their count bounds and no clock. A write
    /// that the disk's last turn submitted can still wait in the driver: the first pick here then rings its doorbell, so
    /// it reaches the device behind the tenure's last turn. The cache's table released the driver idle or stopped, so no
    /// completion it picks here is one the cache waits for. A pick of the driver that unwinds here is the last: its
    /// payload comes back beside the driver, which the rig still has to stop. A stream that ended ahead of the hand-back
    /// states here what it counted since. In a start armed `refused` the late commands follow
    /// ([`last_tried`](Self::last_tried)).
    pub(super) fn returned(mut self) -> (D, thread::Result<()>) {
        self.ceasing();
        self.desk.borrow_mut().settled();
        let mut picked = self.awaited(|_, _| {});
        self.closed();
        let idle = picked.is_ok() && self.outstanding() == 0;
        self.freed();
        self.desk.borrow_mut().settled();
        if picked.is_ok() {
            picked = self.last_tried(idle);
        }
        self.freed();
        self.desk.borrow_mut().settled();
        (self.disk, picked)
    }

    /// `awaited` picks for the disk's own commands that are out, inside the armed patience. `behind` runs behind each pick,
    /// one that unwound among them, with whether the clock's reading there is inside that patience too.
    ///
    /// # Errors
    ///
    /// The payload of a pick that unwound, behind which it makes none.
    fn awaited(&mut self, mut behind: impl FnMut(&mut Self, bool)) -> thread::Result<()> {
        let (clock, patience) = {
            let desk = self.desk.borrow();
            (desk.clock, desk.patience_us)
        };
        let mut now = clock();
        let until = now.map_or(0, |now| now.saturating_add(patience));
        let room = self.fresh.capacity();
        let mut unwanted = Vec::with_capacity(room);
        while !self.stopped && self.outstanding() > 0 && inside(now, until) {
            unwanted.clear();
            let picked = self.picked(&mut CompletionSink::new(&mut unwanted, room));
            now = clock();
            behind(self, inside(now, until));
            picked?;
        }
        Ok(())
    }

    /// `last_tried` submits the late commands where LATE-LAST has them, takes the terminals that come inside the armed
    /// patience of the writes and of the reads, and leaves their record on the desk, also where a call of the driver unwound
    /// behind the four places. An `idle` driver holds no command of the disk. With no such Report and with no ask that the
    /// disk took it does nothing.
    ///
    /// # Errors
    ///
    /// The payload of a pick, a submit or a query of the driver that unwound, behind which it submits nothing: the driver
    /// goes back all the same.
    fn last_tried(&mut self, idle: bool) -> thread::Result<()> {
        let (late, limit_us, confirms) = {
            let desk = self.desk.borrow();
            (desk.late, desk.patience_us, desk.confirms())
        };
        let gone = self.noted.get_mut().gone.take();
        let (true, Some(gone), Some(of)) = (late, gone, self.last.take()) else {
            return Ok(());
        };
        let named = || extents(self.disk.geometry().capacity);
        let Some(starts) = catch_unwind(AssertUnwindSafe(named))? else {
            return Ok(());
        };
        let row = |start| Attempts {
            range: [start, start + UNIT as u64],
            write: None,
            read: None,
        };
        self.late = Some(Trying {
            rows: starts.map(row),
            fresh: [None; EXTENTS],
        });
        let sends = idle && confirms && !self.halted;
        let tried = match sends {
            true => catch_unwind(AssertUnwindSafe(|| self.tried(&of))).unwrap_or_else(Err),
            false => Ok(()),
        };
        if let Some(Trying { rows: extents, .. }) = self.late.take() {
            self.desk.borrow_mut().put(&Late {
                of,
                gone,
                limit_us,
                extents,
            });
        }
        tried
    }

    /// `tried` submits the four late writes, and behind their wait a read of each extent whose write ended inside it.
    fn tried(&mut self, of: &Of) -> thread::Result<()> {
        if !self.lent() {
            return Ok(());
        }
        for extent in 0..EXTENTS {
            self.sequence += 1;
            let block = Block {
                tag: Tag::Late,
                session: of.session,
                extent: extent as u64,
                sequence: self.sequence,
                start: start_of(&of.started),
            };
            self.attempted(
                extent,
                |disk| disk.written(extent, &block),
                |row| &mut row.write,
            );
        }
        self.timely(|row| &mut row.write)?;
        for extent in 0..EXTENTS {
            let ended = |late: &Trying| late.rows[extent].write.is_some_and(Attempt::ended);
            if self.late.as_ref().is_some_and(ended) {
                self.attempted(extent, |disk| disk.reread(extent), |row| &mut row.read);
            }
        }
        self.timely(|row| &mut row.read)
    }

    /// `timely` waits for the late commands that stand at `place` of their rows. A terminal counts for one of them where
    /// the clock's reading behind the pick that brought it is inside the wait. Any other, of a write whose own wait is
    /// over among them, gives its extent back and leaves the row as it is.
    fn timely(&mut self, place: fn(&mut Attempts) -> &mut Option<Attempt>) -> thread::Result<()> {
        self.awaited(|disk, inside| {
            let Some(Trying { rows, fresh }) = &mut disk.late else {
                return;
            };
            for (row, status) in rows.iter_mut().zip(fresh) {
                if let (Some(status), Some(attempt), true) = (status.take(), place(row), inside) {
                    attempt.terminal = Raw::from(status).into();
                }
            }
        })
    }

    /// `attempted` notes one late command on `extent` with the clock's reading and has `submit` hand it to the driver. The
    /// note stands ahead of the submit, which can unwind behind the driver's take, and a refusal takes it back. Without a
    /// reading, and for a driver that is lost by then, there is neither.
    fn attempted(
        &mut self,
        extent: usize,
        submit: impl FnOnce(&mut Self) -> bool,
        place: fn(&mut Attempts) -> &mut Option<Attempt>,
    ) {
        let clock = self.desk.borrow().clock;
        let Some(submitted_us) = clock().filter(|_| !self.disk.lost()) else {
            return;
        };
        let note = |disk: &mut Self, attempt| {
            if let Some(late) = &mut disk.late {
                *place(&mut late.rows[extent]) = attempt;
            }
        };
        let terminal = Terminal::NONE;
        note(
            self,
            Some(Attempt {
                submitted_us,
                terminal,
            }),
        );
        if !submit(self) {
            note(self, None);
        }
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
// command's end (BUFFER-HELD). A pick takes the disk's own completions out and asks the driver for no more than the
// caller's sink holds, so each command of the cache is reported once, in the inner driver's order (I2, I5). A pick whose
// inner pick unwinds hands on what that one pushed and resumes the unwind (I12).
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

    unsafe fn submit_write_list(
        &mut self,
        token: CommandToken,
        device: DeviceRange,
        pieces: &[DmaRange],
    ) -> Result<(), SubmitRefusal> {
        self.callers(token)?;
        // SAFETY: The caller must satisfy the inner driver's `submit_write_list` preconditions for the unchanged `token`, `device`, and `pieces`.
        unsafe { self.disk.submit_write_list(token, device, pieces) }
    }

    fn long_write(&self) -> u32 {
        self.disk.long_write()
    }

    fn long_read(&self) -> u32 {
        self.disk.long_read()
    }

    fn reservation_limits(&self) -> Option<ReservationLimits> {
        self.disk.reservation_limits()
    }

    fn single_reach(&self) -> Option<SingleReach<'_>> {
        self.disk.single_reach()
    }

    /// The cache hands each Report that succeeded here once, ahead of its own read of it, in the buffer it was submitted
    /// over. One that the open submitted is noted for that command, also where the gate has passed since.
    fn check_reservation_report(&self, bytes: &[u8]) -> Result<(), ReportError> {
        let report = Report::of(bytes);
        let mut noted = self.noted.borrow_mut();
        let opened = noted.opened(bytes.as_ptr().addr(), report.as_ref());
        if !opened && self.admitted {
            noted.served(report, &self.own, || (self.desk.borrow().clock)());
        }
        drop(noted);
        self.disk.check_reservation_report(bytes)
    }

    unsafe fn submit_reservation(
        &mut self,
        token: CommandToken,
        command: ReservationCommand,
        memory: DmaRange,
    ) -> Result<(), SubmitRefusal> {
        self.callers(token)?;
        let (noted, buffer) = (self.noted.get_mut(), memory.addr().addr().get());
        noted.reused(buffer);
        if !self.admitted {
            let at = noted.issued(command, &self.own, buffer);
            self.reserved.push((token, at));
        }
        // SAFETY: The caller must satisfy the inner driver's `submit_reservation` preconditions for the unchanged `token`, `command`, and `memory`.
        let submitted = unsafe { self.disk.submit_reservation(token, command, memory) };
        if submitted.is_ok() && matches!(command, ReservationCommand::PreemptEnded(_)) {
            self.preempt = Some(token);
        }
        if submitted.is_err() && !self.admitted {
            self.reserved.pop();
            self.noted.get_mut().refused();
        }
        submitted
    }

    /// A pick of the driver that unwinds behind its pushes unwinds here too, once they are handed on and the stream has
    /// ended ([`Recorder::picked`]).
    fn pick_completions(&mut self, sink: &mut CompletionSink<'_>) {
        if let Err(payload) = self.served(sink) {
            resume_unwind(payload);
        }
    }

    fn drained(&self) -> bool {
        self.disk.drained()
    }

    /// Behind the first gate pass of the own pair the driver admits the disk's own commands too, and a Report is a
    /// serving one. A gate of another pair, which the driver leaves without effect, and a call that unwinds are none: the
    /// open goes on behind them.
    fn admit_medium(&mut self, gate: &Fenced) {
        self.disk.admit_medium(gate);
        self.admitted |= Issuer::from(gate.own()) == self.own;
    }

    /// The first call ends the stream (ONE-STREAM).
    fn quiesce(&mut self) -> QuiesceStatus {
        self.halted = true;
        let status = self.disk.quiesce();
        self.stopped |= status == QuiesceStatus::Stopped;
        status
    }

    fn service(&mut self) {
        self.disk.service();
    }

    fn ring(&mut self) -> u32 {
        self.disk.ring()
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

    fn write_lane(&mut self, lane: Option<(u32, u64)>) {
        self.disk.write_lane(lane);
    }
}
