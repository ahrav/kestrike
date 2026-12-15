//! [`HoldAt`] is a [`Disk`] that forwards each method to an inner driver and keeps `cell-writes`, the synced
//! record of the writes it passes on and of the write completions it hands to its caller. [`Recording`] puts it
//! inside the cap of the gated owner's driver.
//!
//! Invariants:
//!
//! - RECORD-AHEAD: A write reaches the inner driver only behind the synced line that states it, and a write's
//!   completion reaches the caller's sink only behind the synced line that states it. A read that starts in the
//!   root area has its line appended ahead of it, and a write the inner driver refused has one behind the refusal.
//! - LATCH: Behind a line that could not be appended and synced, the wrapper refuses every write ahead of the inner
//!   driver, hands on no write's completion and reports the device lost, so the cache sees no write taken and no
//!   write completed that the record lacks. A read and an inner refusal pass on without their line.
//! - PASS-THROUGH: With no latch, every call reaches the inner driver unchanged, and each completion is handed on
//!   at most once, with the status and in the order the inner driver gave it.
//! - ONE-RECORD-A-CYCLE: Under an instant, a tenure records only where no entry stands at the record's name, and
//!   runs unrecorded beside the record of its own run, cycle and instant; any other entry there is a refused
//!   input. A command that names no instant reads no record.

use std::cell::RefCell;
use std::collections::VecDeque;
use std::fs::File;
use std::io::{self, BufRead, Write};
use std::os::unix::fs::OpenOptionsExt;
use std::path::Path;
use std::rc::Rc;

use serde_json::{Value, json};

use super::super::cell::cap::Capped;
use super::super::cell::owner::CellRig;
use super::super::cell::rules::Composition;
use super::super::cell::state;
use super::super::cell::tools::sha256_of;
use super::instant::Instant;
use super::owner::{Gated, Inside, Tenured};
use crate::bind::FreshRecords;
use crate::failover::evidence::Pair;
use crate::failover::records::ROOT_UNITS;
use crate::storage::{
    AttachFacts, Classification, CommandToken, Completion, CompletionSink, DeviceGeometry,
    DeviceRange, DeviceStatus, Disk, DmaRange, Fenced, IO_UNIT, QuiesceStatus, RefusalReason,
    ReportError, ReservationCommand, ReservationLimits, SingleReach, SubmitRefusal,
};

/// The name of the writes record in the state directory.
pub(crate) const WRITES: &str = "cell-writes";
/// The bytes one digest of a write's line covers; a write's last piece is shorter where its length is no multiple.
pub(crate) const PIECE: usize = IO_UNIT;
const FORM: u64 = 1;
const HEADER_LIMIT: u64 = 4096;

/// The first line of the writes record: the record's name, the start that wrote it and the instant.
#[derive(Debug, Clone, PartialEq, Eq)]
pub(crate) struct Header {
    pub(crate) run: String,
    pub(crate) cycle: u64,
    pub(crate) ordinal: u64,
    pub(crate) instant: Instant,
}

impl Header {
    pub(crate) fn line(&self) -> String {
        let (authority, coverage) = Composition::Cache { named: None }.words();
        let value = json!({
            "record": WRITES,
            "form": FORM,
            "run": self.run,
            "cycle": self.cycle,
            "ordinal": self.ordinal,
            "authority": authority,
            "coverage": coverage,
            "instant": self.instant.name(),
            "piece": PIECE,
        });
        format!("{value}\n")
    }

    /// `parse` reads a header line, with its line feed: `None` for a line of another record, form, composition
    /// or piece length, and for one that lacks a member or its line feed.
    pub(crate) fn parse(line: &str) -> Option<Self> {
        let value: Value = serde_json::from_str(line.strip_suffix('\n')?).ok()?;
        let (authority, coverage) = Composition::Cache { named: None }.words();
        let stated = value["record"] == WRITES
            && value["form"] == FORM
            && value["authority"] == authority
            && value["coverage"] == coverage
            && value["piece"] == PIECE;
        stated.then_some(())?;
        Some(Self {
            run: value["run"].as_str()?.to_owned(),
            cycle: value["cycle"].as_u64()?,
            ordinal: value["ordinal"].as_u64()?,
            instant: Instant::parse(value["instant"].as_str()?)?,
        })
    }
}

/// `standing` returns the header of the writes record in `dir`, or `None` where no entry stands at its name.
///
/// # Errors
///
/// The reason, for a first line that is no header of the record, which a creation cut ahead of the header's line
/// feed leaves, and for an entry that does not open or read.
pub(crate) fn standing(dir: &Path) -> Result<Option<Header>, String> {
    let unread = |error: io::Error| format!("{WRITES} does not read: {:?}", error.kind());
    let opened = std::fs::OpenOptions::new()
        .read(true)
        .custom_flags(libc::O_NOFOLLOW)
        .open(dir.join(WRITES));
    let file = match opened {
        Ok(file) => file,
        Err(error) if error.kind() == io::ErrorKind::NotFound => return Ok(None),
        Err(error) => return Err(unread(error)),
    };
    let mut line = String::new();
    let mut head = io::BufReader::new(io::Read::take(file, HEADER_LIMIT));
    head.read_line(&mut line).map_err(unread)?;
    let header = Header::parse(&line);
    header
        .map(Some)
        .ok_or_else(|| format!("{WRITES} opens with no header of the record"))
}

/// What a command's tenure does with the writes record of its state directory.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) enum Armed {
    /// The command names no instant: the tenure runs unrecorded.
    Nothing,
    /// No writes record stands: the tenure of this start is the cycle's first under the instant, and records.
    First(Instant),
    /// The cycle's writes record stands: a later tenure of the cycle, which runs unrecorded.
    Later(Instant),
}

impl Armed {
    pub(crate) fn instant(self) -> Option<Instant> {
        match self {
            Self::Nothing => None,
            Self::First(instant) | Self::Later(instant) => Some(instant),
        }
    }
}

/// `armed` reads what a command that names `named` arms beside the writes record of `dir`, for the command's
/// `(run, cycle)`. A command that names no instant reads no record.
///
/// # Errors
///
/// The reason, as [`standing`] and for a record of another run or cycle or of another instant than `named`.
pub(crate) fn armed(
    named: Option<Instant>,
    dir: &Path,
    (run, cycle): (&str, u64),
) -> Result<Armed, String> {
    let Some(instant) = named else {
        return Ok(Armed::Nothing);
    };
    match standing(dir)? {
        None => Ok(Armed::First(instant)),
        Some(header) if (header.run.as_str(), header.cycle) != (run, cycle) => Err(format!(
            "{WRITES} is of run {} and cycle {}: the wipe removes it ahead of a cycle's first start",
            header.run, header.cycle
        )),
        Some(header) if header.instant != instant => Err(format!(
            "{WRITES} states the instant {}: both starts of a cycle take the same words",
            header.instant.name()
        )),
        Some(_) => Ok(Armed::Later(instant)),
    }
}

/// The file of a writes record as [`Writes`] drives it. `sync` returns once every appended byte is on stable
/// storage. [`Writes::line`] calls both while the wrapper holds the record's one borrow, so an implementation
/// reads nothing of the wrapper or its adapter.
pub(crate) trait Journal {
    fn append(&mut self, bytes: &[u8]) -> io::Result<()>;

    fn sync(&mut self) -> io::Result<()>;
}

impl Journal for File {
    fn append(&mut self, bytes: &[u8]) -> io::Result<()> {
        self.write_all(bytes)
    }

    fn sync(&mut self) -> io::Result<()> {
        self.sync_data()
    }
}

/// The writes record of one tenure. A line is on stable storage before [`Writes::line`] returns `true` for it; a
/// latched record may end in a line that did not sync, whole or in part.
pub(crate) struct Writes {
    journal: Box<dyn Journal>,
    next: u64,
    latched: bool,
}

impl Writes {
    /// `begin` creates the record in `dir` with `header` as its first line. The header's line feed is appended
    /// and synced behind the sync of the file and of the directory's entry, so a creation cut ahead of either
    /// leaves a first line that [`Header::parse`] refuses.
    ///
    /// # Errors
    ///
    /// `AlreadyExists` where an entry stands at the record's name, and the error of the open, of a write or of a
    /// sync; a record created ahead of a failed step stays.
    pub(crate) fn begin(dir: &Path, header: &Header) -> io::Result<Self> {
        let mut file = std::fs::OpenOptions::new()
            .append(true)
            .create_new(true)
            .custom_flags(libc::O_NOFOLLOW)
            .mode(0o600)
            .open(dir.join(WRITES))?;
        let line = header.line();
        let (stated, feed) = line.split_at(line.len() - 1);
        file.write_all(stated.as_bytes())?;
        file.sync_all()?;
        state::sync_directory(dir)?;
        file.write_all(feed.as_bytes())?;
        file.sync_data()?;
        Ok(Self::over(Box::new(file)))
    }

    /// `over` is the record of the lines appended to `journal` behind a header that stands there.
    pub(crate) fn over(journal: Box<dyn Journal>) -> Self {
        Self {
            journal,
            next: 0,
            latched: false,
        }
    }

    pub(crate) fn latched(&self) -> bool {
        self.latched
    }

    /// `line` appends `value` as one line and syncs it. It returns `false`, and latches, where the record is
    /// latched or the append or the sync fails.
    fn line(&mut self, value: &Value) -> bool {
        if self.latched {
            return false;
        }
        let line = format!("{value}\n");
        let synced = (self.journal.append(line.as_bytes())).and_then(|()| self.journal.sync());
        self.latched = synced.is_err();
        !self.latched
    }
}

fn status(status: DeviceStatus) -> Value {
    match status {
        DeviceStatus::Nvme(raw) => json!({ "nvme": raw }),
        DeviceStatus::Kernel(result) => json!({ "kernel": result }),
    }
}

const LATCHED: SubmitRefusal = SubmitRefusal {
    reason: RefusalReason::DeviceGone,
    code: None,
};

/// One write the wrapper passed on whose completion it has not handed to its caller.
#[derive(Debug, Clone, Copy)]
struct Passed {
    token: CommandToken,
    number: u64,
    len: u32,
}

/// The wrapper of one driver. Drivers of one tenure share the tenure's record, which numbers their writes in one
/// sequence.
pub(crate) struct HoldAt<D> {
    disk: D,
    writes: Rc<RefCell<Writes>>,
    passed: Vec<Passed>,
    /// Completions the inner driver gave that the caller's sink has not taken, in the inner driver's order: a
    /// write's completion whose line did not sync, and what a pick that unwound left in `fresh`.
    picked: VecDeque<Completion>,
    /// The buffer of one pick from the inner driver, of the queue depth's capacity.
    fresh: Vec<Completion>,
}

impl<D: Disk> HoldAt<D> {
    pub(crate) fn new(disk: D, writes: Rc<RefCell<Writes>>) -> Self {
        let depth = disk.geometry().queue_depth as usize;
        Self {
            disk,
            writes,
            passed: Vec::new(),
            picked: VecDeque::new(),
            fresh: Vec::with_capacity(depth.max(1)),
        }
    }

    pub(crate) fn into_inner(self) -> D {
        self.disk
    }

    /// `stated` appends the line of the write `memory` carries to `device` and returns the write's number, or
    /// `None` where the record latched.
    ///
    /// # Safety
    ///
    /// The caller holds `submit_write`'s preconditions for `memory`: its bytes are mapped, no reference to them is
    /// live and no other path writes them during the call.
    unsafe fn stated(&mut self, device: DeviceRange, memory: DmaRange) -> Option<u64> {
        let len = memory.byte_len() as usize;
        // SAFETY: A `DmaRange` is the prefix of one arena buffer, so `len` bytes at `memory.addr()` lie in one
        // mapped allocation, and arena bytes are initialized. The caller's preconditions keep them free of a
        // writer and of a live reference for this call, and the slice ends before the inner driver receives the
        // range.
        let bytes = unsafe { std::slice::from_raw_parts(memory.addr().as_ptr(), len) };
        let digests: Vec<String> = bytes.chunks(PIECE).map(sha256_of).collect();
        let mut writes = self.writes.borrow_mut();
        let number = writes.next;
        let line = json!({
            "write": number,
            "start": device.start(),
            "len": device.byte_len(),
            "sha256": digests,
        });
        writes.line(&line).then(|| {
            writes.next += 1;
            number
        })
    }

    /// `handed` moves picked completions into `sink` in their order while it has room. A write's completion
    /// moves only behind its synced line; one whose line did not sync stays with the wrapper.
    fn handed(&mut self, sink: &mut CompletionSink<'_>) {
        let mut withheld = VecDeque::new();
        while sink.remaining() > 0 {
            let Some(completion) = self.picked.pop_front() else {
                break;
            };
            let at = (self.passed.iter()).position(|passed| passed.token == completion.token);
            let lined = match at {
                None => true,
                Some(at) => {
                    let Passed { number, len, .. } = self.passed[at];
                    let ok = completion.status.classify(len) == Classification::Success;
                    let line = json!({
                        "completed": number,
                        "status": status(completion.status),
                        "ok": ok,
                    });
                    self.writes.borrow_mut().line(&line)
                }
            };
            if !lined {
                withheld.push_back(completion);
                continue;
            }
            // A sink's remaining room never passes its vector's spare capacity, so a sink with room takes the push.
            let pushed = sink.push(completion);
            debug_assert!(pushed.is_ok(), "a sink with room refused a completion");
            if let Some(at) = at {
                self.passed.swap_remove(at);
            }
        }
        withheld.append(&mut self.picked);
        self.picked = withheld;
    }
}

// SAFETY: `HoldAt<D>` passes each submission's arguments unchanged to the inner driver, whose contract covers the
// call, and reads a write's memory only inside `submit_write`, ahead of the inner call (I3). Its own refusal, behind
// a latch, returns ahead of the inner call and keeps nothing of the write (I1). It reports a token only from a
// completion the inner driver pushed, at most once, and drops what it holds at a proven stop (I6). It pushes within
// the sink's room and keeps each completion the inner driver pushed, what an unwound pick left included, until it
// hands it on or a stop is proven (I5); a submit that unwinds leaves its `passed` entry, so its completion is
// still stated before it is handed on (I10). Behind a latch
// it never reports a write's completion, which leaves I2's one completion unreported until a proven stop: a
// completion that is not picked leaves its buffer with the caller and frees none, and the wrapper reports the
// device lost, which ends the caller's commands through it.
unsafe impl<D: Disk> Disk for HoldAt<D> {
    fn geometry(&self) -> DeviceGeometry {
        self.disk.geometry()
    }

    unsafe fn submit_read(
        &mut self,
        token: CommandToken,
        device: DeviceRange,
        memory: DmaRange,
    ) -> Result<(), SubmitRefusal> {
        if device.start() < ROOT_UNITS * IO_UNIT as u64 {
            // A read passes on whether or not its line synced: LATCH withholds writes and their completions alone.
            let line = json!({ "read": { "start": device.start(), "len": device.byte_len() } });
            self.writes.borrow_mut().line(&line);
        }
        // SAFETY: The caller must satisfy the inner driver's `submit_read` preconditions for the unchanged `token`, `device`, and `memory`.
        unsafe { self.disk.submit_read(token, device, memory) }
    }

    unsafe fn submit_write(
        &mut self,
        token: CommandToken,
        device: DeviceRange,
        memory: DmaRange,
    ) -> Result<(), SubmitRefusal> {
        // SAFETY: The caller holds `submit_write`'s preconditions for `memory` through this call.
        let Some(number) = (unsafe { self.stated(device, memory) }) else {
            return Err(LATCHED);
        };
        // The write counts as passed on before the inner call, so a submit that unwinds leaves its completion's
        // line owed.
        let len = device.byte_len();
        self.passed.push(Passed { token, number, len });
        // SAFETY: The caller must satisfy the inner driver's `submit_write` preconditions for the unchanged `token`, `device`, and `memory`.
        let submitted = unsafe { self.disk.submit_write(token, device, memory) };
        if let Err(refusal) = submitted {
            self.passed.retain(|passed| passed.number != number);
            let line = json!({ "refused": number, "reason": format!("{:?}", refusal.reason) });
            self.writes.borrow_mut().line(&line);
        }
        submitted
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

    fn pick_completions(&mut self, sink: &mut CompletionSink<'_>) {
        // What an inner pick that unwound left in `fresh` joins the queue ahead of this pick's completions.
        self.picked.extend(self.fresh.drain(..));
        let mut inner = CompletionSink::new(&mut self.fresh, sink.remaining());
        self.disk.pick_completions(&mut inner);
        self.picked.extend(self.fresh.drain(..));
        self.handed(sink);
    }

    fn admit_medium(&mut self, gate: &Fenced) {
        self.disk.admit_medium(gate);
    }

    fn quiesce(&mut self) -> QuiesceStatus {
        let status = self.disk.quiesce();
        if status == QuiesceStatus::Stopped {
            self.fresh.clear();
            self.picked.clear();
            self.passed.clear();
        }
        status
    }

    fn service(&mut self) {
        self.disk.service();
    }

    fn lost(&self) -> bool {
        self.disk.lost() || self.writes.borrow().latched()
    }

    fn attach_facts(&self) -> Option<&AttachFacts> {
        self.disk.attach_facts()
    }
}

/// The gated owner's second adapter. It hands the cache the driver of its inner adapter with [`HoldAt`] inside the
/// cap, and gives the inner adapter that driver back, capped as it came, ahead of the rig's stop.
pub(crate) struct Recording<W> {
    inner: W,
    writes: Rc<RefCell<Writes>>,
}

impl<W> Recording<W> {
    pub(crate) fn new(inner: W, writes: Writes) -> Self {
        Self {
            inner,
            writes: Rc::new(RefCell::new(writes)),
        }
    }

    /// Whether the tenure's record latched: it then lacks a line of something the tenure did.
    pub(crate) fn latched(&self) -> bool {
        self.writes.borrow().latched()
    }
}

fn recapped<D: Disk>(disk: D, bytes: u64) -> Capped<D> {
    Capped::new(disk, bytes).unwrap_or_else(|_| panic!("the cap of a capped disk"))
}

impl<'a, R: CellRig<'a>, W: Inside<'a, R>> Inside<'a, R> for Recording<W> {
    type Inner = HoldAt<W::Inner>;

    fn limits(&self) -> ReservationLimits {
        self.inner.limits()
    }

    fn issued(&self, rig: &R, caller: Pair) -> Pair {
        self.inner.issued(rig, caller)
    }

    fn binds(&self, rig: &R, local: &FreshRecords<'_>) -> Result<(), String> {
        self.inner.binds(rig, local)
    }

    fn unproven(&self, rig: &R) -> bool {
        self.inner.unproven(rig)
    }

    fn wrap(&mut self, capped: R::Disk, pair: Pair) -> Capped<Self::Inner> {
        let capped = self.inner.wrap(capped, pair);
        let bytes = capped.geometry().capacity;
        let held = HoldAt::new(capped.into_inner(), Rc::clone(&self.writes));
        recapped(held, bytes)
    }

    fn unwrap(&mut self, disk: Capped<Self::Inner>) -> R::Disk {
        let bytes = disk.geometry().capacity;
        let inner = recapped(disk.into_inner().into_inner(), bytes);
        self.inner.unwrap(inner)
    }
}

/// `tenured` runs one gated tenure over `rig` with the wrapper inside the cap of each driver `inside` hands out.
/// It returns the tenure's outcome and whether the record latched.
pub(crate) fn tenured<'a, R, W>(
    rig: &mut R,
    inside: W,
    writes: Writes,
    gated: Gated<'_>,
) -> (Tenured, bool)
where
    R: CellRig<'a>,
    W: Inside<'a, R>,
{
    let mut recording = Recording::new(inside, writes);
    let tenured = super::owner::tenure(rig, &mut recording, gated);
    (tenured, recording.latched())
}
