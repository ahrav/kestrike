//! [`HoldAt`] is a [`Disk`] that forwards each method to an inner driver and keeps `cell-writes`, the synced
//! record of the writes it passes on and of the write completions it hands to its caller. [`Recording`] puts it
//! inside the cap of the gated owner's driver.
//!
//! Invariants:
//!
//! - RECORD-AHEAD: A write reaches the inner driver only behind the synced line that states it, and a write's
//!   completion reaches the caller's sink only behind the synced line that states it.
//! - LATCH: Behind a line that could not be written and synced, the wrapper refuses every write ahead of the inner
//!   driver and hands on no write's completion, so the cache sees nothing the record lacks.
//! - PASS-THROUGH: Every other call reaches the inner driver unchanged, and each completion is handed on once, with
//!   the status and in the order the inner driver gave it.

use std::cell::{Cell, RefCell};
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

type Synced = Box<dyn FnMut(&str)>;

thread_local! {
    /// `SYNCED` runs behind each line's sync, with the line.
    pub(super) static SYNCED: RefCell<Option<Synced>> = const { RefCell::new(None) };
    /// While `UNSYNCED` is set, a line's append fails on this thread with nothing written.
    pub(super) static UNSYNCED: Cell<bool> = const { Cell::new(false) };
}

/// The first line of a record of the state directory: the record's name, the start that wrote it and the instant.
#[derive(Debug, Clone, PartialEq, Eq)]
pub(crate) struct Header {
    pub(crate) run: String,
    pub(crate) cycle: u64,
    pub(crate) ordinal: u64,
    pub(crate) instant: Instant,
}

impl Header {
    pub(crate) fn line(&self, record: &str) -> String {
        let (authority, coverage) = Composition::Cache { named: None }.words();
        let value = json!({
            "record": record,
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

    /// `parse` reads a header line of `record`, with its line feed: `None` for a line of another record, form,
    /// composition or piece length, and for one that lacks a member or its line feed.
    pub(crate) fn parse(record: &str, line: &str) -> Option<Self> {
        let value: Value = serde_json::from_str(line.strip_suffix('\n')?).ok()?;
        let (authority, coverage) = Composition::Cache { named: None }.words();
        let stated = value["record"] == record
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

/// `standing` returns whether `dir` holds the writes record of `(run, cycle)`: `false` where no entry stands at the
/// record's name.
///
/// # Errors
///
/// The reason, for a record of another run or cycle, a first line that is no header of the record, and an entry
/// that does not open or read.
pub(crate) fn standing(dir: &Path, (run, cycle): (&str, u64)) -> Result<bool, String> {
    let unread = |error: io::Error| format!("{WRITES} does not read: {:?}", error.kind());
    let opened = std::fs::OpenOptions::new()
        .read(true)
        .custom_flags(libc::O_NOFOLLOW)
        .open(dir.join(WRITES));
    let file = match opened {
        Ok(file) => file,
        Err(error) if error.kind() == io::ErrorKind::NotFound => return Ok(false),
        Err(error) => return Err(unread(error)),
    };
    let mut line = String::new();
    let mut head = io::BufReader::new(io::Read::take(file, HEADER_LIMIT));
    head.read_line(&mut line).map_err(unread)?;
    match Header::parse(WRITES, &line) {
        Some(header) if header.run == run && header.cycle == cycle => Ok(true),
        Some(header) => Err(format!(
            "{WRITES} is of run {} and cycle {}: the wipe removes it ahead of a cycle's first start",
            header.run, header.cycle
        )),
        None => Err(format!("{WRITES} opens with no header of the record")),
    }
}

/// The writes record of one tenure: an append-only file whose every line is synced before [`Writes::line`]
/// returns.
#[derive(Debug)]
pub(crate) struct Writes {
    file: File,
    next: u64,
    latched: bool,
}

impl Writes {
    /// `begin` creates the record in `dir` with `header` as its first line, synced with the directory's entry.
    ///
    /// # Errors
    ///
    /// `AlreadyExists` where an entry stands at the record's name, and the error of the open, the write or either
    /// sync; a record created ahead of a failed sync stays.
    pub(crate) fn begin(dir: &Path, header: &Header) -> io::Result<Self> {
        let mut file = std::fs::OpenOptions::new()
            .append(true)
            .create_new(true)
            .custom_flags(libc::O_NOFOLLOW)
            .mode(0o600)
            .open(dir.join(WRITES))?;
        file.write_all(header.line(WRITES).as_bytes())?;
        file.sync_all()?;
        state::sync_directory(dir)?;
        Ok(Self {
            file,
            next: 0,
            latched: false,
        })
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
        let synced = match UNSYNCED.get() {
            true => Err(io::ErrorKind::Other.into()),
            false => (self.file.write_all(line.as_bytes())).and_then(|()| self.file.sync_data()),
        };
        self.latched = synced.is_err();
        if !self.latched {
            SYNCED.with(|hook| {
                if let Some(hook) = hook.borrow_mut().as_mut() {
                    hook(&line);
                }
            });
        }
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
    /// Completions the inner driver gave that the caller's sink has not taken, in the inner driver's order; the
    /// flag states that the completion's line is synced.
    picked: VecDeque<(Completion, bool)>,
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
        // SAFETY: The caller's preconditions make `len` mapped bytes at `memory.addr()` readable for this call
        // with no writer, and the slice ends before the inner driver receives the range.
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
    /// moves only behind its synced line; behind a latch it stays with the wrapper.
    fn handed(&mut self, sink: &mut CompletionSink<'_>) {
        let mut kept = VecDeque::new();
        while sink.remaining() > 0 {
            let Some((completion, lined)) = self.picked.pop_front() else {
                break;
            };
            let at = (self.passed.iter()).position(|passed| passed.token == completion.token);
            let lined = lined
                || at.is_none_or(|at| {
                    let Passed { number, len, .. } = self.passed[at];
                    let ok = completion.status.classify(len) == Classification::Success;
                    let line = json!({
                        "completed": number,
                        "status": status(completion.status),
                        "ok": ok,
                    });
                    self.writes.borrow_mut().line(&line)
                });
            if !lined {
                kept.push_back((completion, false));
                continue;
            }
            match sink.push(completion) {
                Ok(()) => {
                    if let Some(at) = at {
                        self.passed.swap_remove(at);
                    }
                }
                Err(refused) => {
                    self.picked.push_front((refused, true));
                    break;
                }
            }
        }
        kept.append(&mut self.picked);
        self.picked = kept;
    }
}

// SAFETY: `HoldAt<D>` passes each submission's arguments unchanged to the inner driver, whose contract covers the
// call, and reads a write's memory only inside `submit_write`, ahead of the inner call (I3). It reports a token only
// from a completion the inner driver pushed, once, and drops what it holds at a proven stop (I2, I6). A completion it
// keeps back frees no memory: the caller owns the buffer until a pick or a proven stop (I5).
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
        self.handed(sink);
        self.fresh.clear();
        let mut inner = CompletionSink::new(&mut self.fresh, sink.remaining());
        self.disk.pick_completions(&mut inner);
        let fresh = self.fresh.drain(..).map(|completion| (completion, false));
        self.picked.extend(fresh);
        self.handed(sink);
    }

    fn admit_medium(&mut self, gate: &Fenced) {
        self.disk.admit_medium(gate);
    }

    fn quiesce(&mut self) -> QuiesceStatus {
        let status = self.disk.quiesce();
        if status == QuiesceStatus::Stopped {
            self.picked.clear();
            self.passed.clear();
        }
        status
    }

    fn service(&mut self) {
        self.disk.service();
    }

    fn lost(&self) -> bool {
        self.disk.lost()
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
