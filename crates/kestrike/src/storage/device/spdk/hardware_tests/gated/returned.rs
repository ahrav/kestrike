//! The former owner restarts after another host took over the detached volume.
//!
//! The cache restarts from the former owner's local store, which still names that host the owner. The case keeps
//! Report #1, sends one write through the same driver and controller, and publishes `cell-returned.<ordinal>`.
//!
//! Invariants:
//!
//! - BAR-AHEAD-OF-DRIVER: [`Barred`] stands in front of the driver from the connect to the stop. It passes a
//!   Report and the one armed write. It counts and rejects every other reservation command, read and write
//!   before the command reaches the inner driver.
//! - ONE-WRITE: A case sends at most one write of one block.

use std::cell::RefCell;
use std::io::Write;
use std::path::Path;
use std::rc::Rc;

use serde_json::{Value, json};

use super::super::cell::binding::{Binder, Host, Manifest, OwnerLock, Recorded, Resolved, Unbound};
use super::super::cell::cap::Capped;
use super::super::cell::commands::{self, Owner, Put, Var, own_euid, told};
use super::super::cell::device::Spdk;
use super::super::cell::exercise::{Exercise, composing, last_start, opening, record_name};
use super::super::cell::inputs::{Base, Reader};
use super::super::cell::measure::{
    self, Ahead, Left, Reads, Steps, Unlocated, Untenured, clock_us, tagged,
};
use super::super::cell::owner::{CellRig, Cpus, FORM, Opened, Refused, Shape};
use super::super::cell::rules::{Composition, Opening};
use super::super::cell::state;
use super::super::cell::tools::{Printed, hex, sha256_of};
use super::super::cell::units::{Systemd, Units};
use super::super::fence_premise::reserve::{Table, named};
use super::commands::{Cased, Records, Road, carried, hosted, recorded_by, tenure_on, usage};
use super::hold::{self, Arming};
use super::instant;
use super::instants::Given;
use super::owner::{Direct, Gated, Inside, Tenured};
use super::relay::Relayed;
use crate::bind::FreshRecords;
use crate::failover::evidence::{Pair, RESERVATION_CONFLICT, Registrant};
use crate::failover::identity::{Exhid, Key as PairKey};
use crate::failover::records::{ShardRecord, VolumeId, VolumeRecord};
use crate::failover::restart::{Check, LocalSource};
use crate::host::cause::Cause;
use crate::native::Environment;
use crate::storage::owner_fixture::TestPlatform;
use crate::storage::store::Key;
use crate::storage::{
    AttachFacts, BufferArena, Classification, CommandTable, CommandToken, Completion,
    CompletionSink, DeviceGeometry, DeviceRange, DeviceStatus, Disk, DmaRange, EngineBudget,
    Fenced, IO_UNIT, LossWord, PoolKind, QuiesceStatus, RefusalReason, ReportError,
    ReservationCommand, ReservationLimits, SingleReach, SubmitRefusal, Terminal,
};

pub(crate) const AT: &str = "RETURNED_AT";
pub(crate) const RECORD: &str = "RETURNED";
pub(crate) const SUCCESSOR: &str = "PEER_SUCCESSOR";
pub(crate) const BLOCK: u32 = IO_UNIT as u32;
pub(crate) const KIND: &str = "returned";
pub(crate) const REFUSAL: &str = "Exit::Retire restart::Check::NotHolding";
pub(crate) const STORE: &str = "returned-store";
pub(crate) const SERVED: i32 = 3;
pub(crate) const NOTE: &str = "this host reads its own old copy of the store, and in the product its restart \
                               would refuse at the records ahead of any device command; no former owner stayed \
                               attached through the takeover; nothing is claimed for a stop and start of the \
                               instance, a reboot of this host, or a loss of the volume's servers";
pub(crate) const GATE: &str = "the driver's medium gate, passed by the test build's assumed gate for this host's \
                               own pair: a second test-only gate beside the host's gate";
pub(crate) const OWNER_CASE: &str =
    "storage::device::spdk::hardware_tests::gated::commands::returned_owner";

pub(crate) const WORDS: &str = "\
returned_start and returned_owner read the cell's variables and one more:
  KESTRIKE_CELL_RETURNED_AT  the byte of the one write: a multiple of 4096, at or above KESTRIKE_CELL_BYTES,
                             whose block ends inside the device
They take no KESTRIKE_CELL_INSTANT. returned_read reads three variables and no other:
  KESTRIKE_CELL_RETURNED        the path of a record cell-returned.<ordinal>
  KESTRIKE_CELL_PEER_OPEN       the path of the peer's open record of the same run and cycle
  KESTRIKE_CELL_PEER_SUCCESSOR  the path of the peer's record cell-successor.<ordinal>
Their steps and exit statuses stand in the gated guide, hardware_tests/gated/guide.md.";

pub(super) fn refused(why: &str) -> i32 {
    usage(&format!("{why}\n{WORDS}"))
}

/// `At` holds one reading of `CLOCK_BOOTTIME` and `CLOCK_REALTIME` in microseconds; `None` marks a failed read.
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq)]
pub(crate) struct At {
    pub(crate) boot_us: Option<u64>,
    pub(crate) wall_us: Option<u64>,
}

impl At {
    pub(crate) fn now() -> Self {
        let micros = |clock| crate::storage::os::clock_ticks(clock).map(|ticks| ticks / 1_000);
        Self {
            boot_us: micros(libc::CLOCK_BOOTTIME),
            wall_us: micros(libc::CLOCK_REALTIME),
        }
    }

    fn json(self) -> Value {
        json!({"boot_us": self.boot_us, "wall_us": self.wall_us})
    }
}

pub(crate) type Clock = Rc<dyn Fn() -> At>;

#[derive(Debug, Clone, PartialEq, Eq)]
pub(crate) enum Outcome {
    Barred,
    Refused(SubmitRefusal),
    Pending,
    Ended {
        status: DeviceStatus,
        at: At,
        bytes: Vec<u8>,
    },
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub(crate) struct Asked {
    pub(crate) command: &'static str,
    pub(crate) ended: Outcome,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub(crate) enum Sent {
    Refused(String),
    Outstanding,
    Ended {
        status: Option<DeviceStatus>,
        at: At,
    },
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub(crate) struct Wrote {
    pub(crate) byte: u64,
    pub(crate) line: String,
    pub(crate) sha256: String,
    pub(crate) at: At,
    pub(crate) sent: Sent,
}

#[derive(Debug, Default)]
pub(crate) struct Seen {
    pub(crate) starts: u32,
    pub(crate) issues: Option<Exhid>,
    pub(crate) host_id: Option<Exhid>,
    pub(crate) commands: Vec<Asked>,
    pub(crate) reservation: u32,
    pub(crate) medium: u32,
    pub(crate) opened: Option<Result<(), String>>,
    pub(crate) write: Option<Wrote>,
}

const BARRED: SubmitRefusal = SubmitRefusal {
    reason: RefusalReason::NotVerified,
    code: None,
};

fn word(command: ReservationCommand) -> &'static str {
    match command {
        ReservationCommand::Register { .. } => "register",
        ReservationCommand::Report { .. } => "report",
        ReservationCommand::Acquire { .. } => "acquire",
        ReservationCommand::PreemptAndAbort(_) => "preempt-and-abort",
        ReservationCommand::PreemptLineage(_) => "preempt-lineage",
        ReservationCommand::PreemptEnded(_) => "preempt-ended",
    }
}

fn capped<D: Disk>(disk: D, bytes: u64) -> Capped<D> {
    Capped::new(disk, bytes).unwrap_or_else(|_| panic!("the cap of a capped disk"))
}

pub(crate) struct Barred<D> {
    disk: D,
    seen: Rc<RefCell<Seen>>,
    clock: Clock,
    reports: Vec<(CommandToken, usize, DmaRange)>,
    fresh: Vec<Completion>,
    pass: Option<DeviceRange>,
}

impl<D: Disk> Barred<D> {
    pub(crate) fn new(disk: D, seen: Rc<RefCell<Seen>>, clock: Clock) -> Self {
        Self {
            disk,
            seen,
            clock,
            reports: Vec::new(),
            fresh: Vec::new(),
            pass: None,
        }
    }

    pub(crate) fn into_inner(self) -> D {
        self.disk
    }

    fn barred(&self, of: fn(&mut Seen) -> &mut u32) -> SubmitRefusal {
        let mut seen = self.seen.borrow_mut();
        let count = of(&mut seen);
        *count = count.saturating_add(1);
        BARRED
    }

    fn kept(&mut self, completion: Completion) {
        let held = |(token, ..): &(CommandToken, usize, DmaRange)| *token == completion.token;
        let Some(at) = self.reports.iter().position(held) else {
            return;
        };
        let (_, index, memory) = self.reports.swap_remove(at);
        let len = memory.byte_len() as usize;
        // SAFETY: `memory` is the prefix of one arena buffer that the submit handed the driver, so `len` mapped,
        // initialized bytes stand at its address. The driver reported the command's end, so the device has
        // finished writing the buffer, and the submit's caller takes the buffer back when this completion
        // reaches its sink after `kept` returns.
        let bytes = unsafe { std::slice::from_raw_parts(memory.addr().as_ptr(), len) }.to_vec();
        let ended = Outcome::Ended {
            status: completion.status,
            at: (self.clock)(),
            bytes,
        };
        if let Some(asked) = self.seen.borrow_mut().commands.get_mut(index) {
            asked.ended = ended;
        }
    }

    fn handed(&mut self, sink: &mut CompletionSink<'_>) {
        while sink.remaining() > 0 && !self.fresh.is_empty() {
            let completion = self.fresh.remove(0);
            self.kept(completion);
            let pushed = sink.push(completion);
            debug_assert!(pushed.is_ok(), "a sink with room refused a completion");
        }
    }
}

// SAFETY: `Barred<D>` passes each submission it admits to `D` with the caller's arguments unchanged, so the
// caller's `Disk` obligations cover the inner call.
unsafe impl<D: Disk> Disk for Barred<D> {
    fn geometry(&self) -> DeviceGeometry {
        self.disk.geometry()
    }

    unsafe fn submit_read(
        &mut self,
        _: CommandToken,
        _: DeviceRange,
        _: DmaRange,
    ) -> Result<(), SubmitRefusal> {
        Err(self.barred(|seen| &mut seen.medium))
    }

    unsafe fn submit_write(
        &mut self,
        token: CommandToken,
        device: DeviceRange,
        memory: DmaRange,
    ) -> Result<(), SubmitRefusal> {
        if self.pass.take_if(|range| *range == device).is_none() {
            return Err(self.barred(|seen| &mut seen.medium));
        }
        // SAFETY: The caller satisfies the inner driver's `submit_write` preconditions for the unchanged `token`,
        // `device` and `memory`.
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
        let command_word = word(command);
        if !command.is_report() {
            let refusal = self.barred(|seen| &mut seen.reservation);
            self.seen.borrow_mut().commands.push(Asked {
                command: command_word,
                ended: Outcome::Barred,
            });
            return Err(refusal);
        }
        // SAFETY: The caller satisfies the inner driver's `submit_reservation` preconditions for the unchanged
        // `token`, `command` and `memory`.
        let submitted = unsafe { self.disk.submit_reservation(token, command, memory) };
        let mut seen = self.seen.borrow_mut();
        let ended = match submitted {
            Ok(()) => {
                self.reports.push((token, seen.commands.len(), memory));
                Outcome::Pending
            }
            Err(refusal) => Outcome::Refused(refusal),
        };
        seen.commands.push(Asked {
            command: command_word,
            ended,
        });
        submitted
    }

    fn pick_completions(&mut self, sink: &mut CompletionSink<'_>) {
        self.handed(sink);
        self.fresh.reserve(sink.remaining());
        let unwound = {
            let mut inner = CompletionSink::new(&mut self.fresh, sink.remaining());
            let disk = &mut self.disk;
            let pick = std::panic::AssertUnwindSafe(|| disk.pick_completions(&mut inner));
            std::panic::catch_unwind(pick).err()
        };
        self.handed(sink);
        if let Some(payload) = unwound {
            std::panic::resume_unwind(payload);
        }
    }

    fn drained(&self) -> bool {
        self.fresh.is_empty() && self.disk.drained()
    }

    fn admit_medium(&mut self, gate: &Fenced) {
        self.disk.admit_medium(gate);
    }

    fn quiesce(&mut self) -> QuiesceStatus {
        let status = self.disk.quiesce();
        if status == QuiesceStatus::Stopped {
            self.reports.clear();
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

/// `alone` returns the Report's sole registrant if it holds a type-2 reservation under a host identifier other
/// than `own`'s.
pub(crate) fn alone(
    raw: &[u8],
    limits: ReservationLimits,
    own: Pair,
) -> Result<Registrant, String> {
    let table = Table::parse(raw, limits, own)
        .map_err(|refusal| format!("the Report refuses its parse: {refusal:?}"))?;
    let [row] = table.registrants.as_slice() else {
        let count = table.registrants.len();
        return Err(format!("the Report names {count} registrants"));
    };
    if raw.get(4) != Some(&2) {
        let stated = raw.get(4);
        return Err(format!("the Report states the reservation type {stated:?}"));
    }
    if !row.holder {
        return Err("the Report's one registrant holds nothing".to_owned());
    }
    if row.pair.exhid == own.exhid {
        return Err("the Report's holder registered under this host's identifier".to_owned());
    }
    Ok(*row)
}

impl Seen {
    /// After a `Restart(Check::NotHolding(_))` refusal, `gate` validates the observed attach and Report and
    /// returns the host-local `own` pair.
    pub(crate) fn gate(
        &self,
        own: Option<Pair>,
        refused: Option<&Cause>,
        lost: bool,
        limits: ReservationLimits,
    ) -> Result<Pair, String> {
        let Some(Cause::Restart(Check::NotHolding(_))) = refused else {
            return Err(format!(
                "the open ended {refused:?} where a restart refuses NotHolding"
            ));
        };
        if (self.reservation, self.medium) != (0, 0) {
            let (reservation, medium) = (self.reservation, self.medium);
            return Err(format!(
                "{reservation} reservation commands and {medium} reads and writes met the bar"
            ));
        }
        if self.starts != 1 {
            let starts = self.starts;
            return Err(format!(
                "{starts} drivers started where one attach carries the case"
            ));
        }
        if lost {
            return Err("the driver reports a loss".to_owned());
        }
        let own = own.ok_or("the host-local record gave no pair")?;
        if self.host_id != Some(own.exhid) {
            return Err("the driver's identifier differs from the host-local record's".to_owned());
        }
        let [
            Asked {
                command: "report",
                ended: Outcome::Ended { status, bytes, .. },
            },
        ] = self.commands.as_slice()
        else {
            let asked = self.commands.len();
            return Err(format!(
                "the tenure asked {asked} reservation commands where one Report ends"
            ));
        };
        let requested = u32::try_from(bytes.len()).unwrap_or(u32::MAX);
        if status.classify(requested) != Classification::Success {
            return Err(format!("the Report ended {status:?}"));
        }
        alone(bytes, limits, own).map(|_| own)
    }
}

pub(crate) struct Deposed<'a, W> {
    inner: W,
    arena: &'a BufferArena<TestPlatform>,
    depth: u16,
    own: Option<Pair>,
    named: (String, u64, u64),
    byte: u64,
    clock: Clock,
    seen: Rc<RefCell<Seen>>,
}

impl<'a, W> Deposed<'a, W> {
    pub(crate) fn new(
        inner: W,
        (arena, depth): (&'a BufferArena<TestPlatform>, u16),
        own: Option<Pair>,
        named: (String, u64, u64),
        (byte, clock): (u64, Clock),
    ) -> Self {
        Self {
            inner,
            arena,
            depth,
            own,
            named,
            byte,
            clock,
            seen: Rc::default(),
        }
    }

    pub(crate) fn into_seen(self) -> Seen {
        self.seen.take()
    }

    fn closed(&self, why: impl Into<String>) {
        self.seen.borrow_mut().opened = Some(Err(why.into()));
    }

    #[expect(
        clippy::result_large_err,
        reason = "an outstanding table comes back by value for the rig to contain"
    )]
    fn sent<D: Disk>(
        &self,
        mut barred: Barred<D>,
        own: Pair,
        limits: ReservationLimits,
    ) -> Result<Barred<D>, CommandTable<'a, Barred<D>>> {
        let range = DeviceRange::new(self.byte, BLOCK).ok();
        let Some(range) = range.filter(|range| range.end() <= barred.geometry().capacity) else {
            self.closed("the block ends behind the device");
            return Ok(barred);
        };
        let at = (self.clock)();
        let (run, cycle, ordinal) = &self.named;
        let line = format!(
            "kestrike returned write: run {run} cycle {cycle} ordinal {ordinal} boot_us {:?} wall_us {:?}\n",
            at.boot_us, at.wall_us
        );
        let Ok(mut buffer) = self.arena.acquire(PoolKind::ReceiveWrite) else {
            self.closed("the arena holds no free receive-write buffer");
            return Ok(barred);
        };
        let Some(block) = buffer.bytes_mut().get_mut(..BLOCK as usize) else {
            self.closed("the arena's receive-write buffers hold no block");
            return Ok(barred);
        };
        for (to, from) in block.iter_mut().zip(line.bytes().cycle()) {
            *to = from;
        }
        let sha256 = sha256_of(block);
        barred.pass = Some(range);
        let built = CommandTable::new(
            barred,
            self.arena,
            self.depth,
            &mut EngineBudget::unlimited(),
        );
        let mut table = match built {
            Ok(table) => table,
            Err((error, mut barred)) => {
                barred.pass = None;
                self.closed(format!("the command table: {error:?}"));
                return Ok(barred);
            }
        };
        table.admit_medium(&Fenced::assumed_for(own));
        self.seen.borrow_mut().opened = Some(Ok(()));
        let mut wrote = Wrote {
            byte: self.byte,
            line,
            sha256,
            at,
            sent: Sent::Outstanding,
        };
        match table.submit_write(buffer, range) {
            Err(rejected) => wrote.sent = Sent::Refused(format!("{:?}", rejected.refusal)),
            Ok(token) => {
                let mut out = Vec::with_capacity(usize::from(self.depth));
                let ended = loop {
                    table.poll(&mut out);
                    if let Some(terminal) = out.drain(..).find(|ended| ended.token() == token) {
                        break Some(match terminal {
                            Terminal::Written { status, .. } | Terminal::Failed { status, .. } => {
                                Some(status)
                            }
                            _ => None,
                        });
                    }
                    table.service_disk();
                    let read = at.boot_us.zip((self.clock)().boot_us);
                    let waited = read.map(|(start, now)| now.saturating_sub(start));
                    if waited.is_none_or(|waited| waited > limits.report_timeout()) {
                        break None;
                    }
                };
                match ended {
                    Some(status) => {
                        let at = (self.clock)();
                        wrote.sent = Sent::Ended { status, at };
                    }
                    None => table.close(),
                }
            }
        }
        self.seen.borrow_mut().write = Some(wrote);
        table.release_idle().map(|mut barred| {
            barred.pass = None;
            barred
        })
    }
}

impl<'a, R: CellRig<'a>, W: Inside<'a, R>> Inside<'a, R> for Deposed<'a, W> {
    type Inner = Barred<W::Inner>;

    fn limits(&self) -> ReservationLimits {
        self.inner.limits()
    }

    fn issued(&self, rig: &R, caller: Pair) -> Pair {
        let issued = self.inner.issued(rig, caller);
        self.seen.borrow_mut().issues = Some(issued.exhid);
        issued
    }

    fn gated(&mut self, rig: &mut R) -> Result<R::Disk, Refused> {
        self.inner.gated(rig)
    }

    fn binds(&self, rig: &R, local: &FreshRecords<'_>) -> Result<(), String> {
        self.inner.binds(rig, local)
    }

    fn unproven(&self, rig: &R) -> bool {
        self.inner.unproven(rig)
    }

    fn wrap(&mut self, disk: R::Disk, pair: Pair) -> Capped<Self::Inner> {
        let disk = self.inner.wrap(disk, pair);
        let bytes = disk.geometry().capacity;
        let (seen, clock) = (Rc::clone(&self.seen), Rc::clone(&self.clock));
        {
            let mut seen = seen.borrow_mut();
            seen.starts = seen.starts.saturating_add(1);
            seen.host_id = seen.issues;
        }
        capped(Barred::new(disk.into_inner(), seen, clock), bytes)
    }

    fn unwrap(&mut self, disk: Capped<Self::Inner>) -> R::Disk {
        let bytes = disk.geometry().capacity;
        self.inner
            .unwrap(capped(disk.into_inner().into_inner(), bytes))
    }

    fn laid(&mut self, layout: &crate::failover::records::Layout) {
        self.inner.laid(layout);
    }

    fn returned(
        &mut self,
        disk: Relayed<Self::Inner>,
        refused: Option<&Cause>,
    ) -> Result<Relayed<Self::Inner>, CommandTable<'a, Self::Inner>> {
        let (cap, lost) = (disk.geometry().capacity, disk.lost());
        let barred = disk.into_capped().into_inner();
        let limits = self.inner.limits();
        let judged = match self.seen.borrow().opened {
            Some(_) => None,
            None => Some(self.seen.borrow().gate(self.own, refused, lost, limits)),
        };
        let back = match judged {
            None => Ok(barred),
            Some(Err(why)) => {
                self.closed(why);
                Ok(barred)
            }
            Some(Ok(own)) => self.sent(barred, own, limits),
        };
        back.map(|barred| Relayed::over(capped(barred, cap)))
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) struct Named {
    pub(crate) generation: u64,
    pub(crate) attempts: u64,
}

impl Named {
    fn of(record: &ShardRecord) -> Self {
        Self {
            generation: record.generation.get(),
            attempts: u64::from(record.attempts),
        }
    }
}

/// `stood` returns the host-local pair and the shard record's generation and attempts when the shard names the
/// gated host and the locally bound volume, and every enrolled pair equals the host-local pair.
pub(crate) fn stood(lock: &crate::bind::OwnerLock) -> Result<(Pair, Named), String> {
    let local = LocalSource::local(lock);
    let local = local.map_err(|refused| format!("the host-local record: {refused:?}"))?;
    let own = local.pair();
    let volume = VolumeId::new(&local.binding().volume);
    let volume = volume.ok_or("the host-local record binds no volume")?;
    let (mut client, (shard, host, _)) = crate::soak::gated_client(lock)?;
    let record = client.read::<ShardRecord>(Key::Shard(shard));
    let record = record.map_err(|error| format!("the shard record: {error:?}"))?;
    let record = record.value();
    if record.owner != host || record.active != volume {
        return Err("the shard record names another owner or another active volume".to_owned());
    }
    let stored = client.read::<VolumeRecord>(Key::Volume(volume));
    let stored = stored.map_err(|error| format!("the volume record: {error:?}"))?;
    if stored.value().pairs.iter().any(|held| held.pair != own) {
        return Err("the volume record enrolls a pair beside this host's own".to_owned());
    }
    Ok((own, Named::of(record)))
}

pub(crate) fn tenure_named(lock: &crate::bind::OwnerLock) -> Result<Named, String> {
    let (mut client, (shard, ..)) = crate::soak::gated_client(lock)?;
    let record = client.read::<ShardRecord>(Key::Shard(shard));
    let record = record.map_err(|error| format!("the shard record: {error:?}"))?;
    Ok(Named::of(record.value()))
}

pub(crate) fn opened_earlier(base: &Base, ordinal: u64) -> Result<(), String> {
    let any = Base {
        launch: None,
        ..base.clone()
    };
    for earlier in 1..ordinal {
        let read = opening(&base.state, earlier, &any)?;
        if read.is_some_and(|(open, _)| open.open != Opened::Refused) {
            return Ok(());
        }
    }
    Err("the cycle holds no accepted open of an earlier start of this host".to_owned())
}

pub(crate) fn placed(var: Var<'_>) -> Result<u64, String> {
    let reader = Reader(var);
    if reader
        .set(instant::INSTANT)?
        .is_some_and(|word| !word.is_empty())
    {
        return Err(format!(
            "{}: a returned start takes no instant",
            Reader::name(instant::INSTANT)
        ));
    }
    let (byte, bytes) = (reader.number(AT)?, reader.bytes()?);
    Reader::held(AT, byte >= bytes && byte.is_multiple_of(u64::from(BLOCK)))?;
    Ok(byte)
}

pub(crate) fn store_admitted(lock: &crate::bind::OwnerLock) -> Result<(), Refused> {
    stood(lock).map(drop).map_err(|why| {
        told(format_args!("{why}"));
        Refused::new(STORE)
    })
}

pub(crate) struct Launched(pub(crate) Cased, pub(crate) u64);

impl Reads for Launched {
    fn host(&self) -> &Host {
        Reads::host(&self.0)
    }

    fn held(
        &self,
        lock: &OwnerLock,
        pair: (&str, &str),
    ) -> Result<Option<(Recorded, bool)>, String> {
        Reads::held(&self.0, lock, pair)
    }

    fn resolved(&self, serial: &str) -> Result<Resolved, String> {
        Reads::resolved(&self.0, serial)
    }

    fn located(&self, serial: &str) -> Result<Resolved, Unlocated> {
        Reads::located(&self.0, serial)
    }
}

impl Steps for Launched {
    fn attached(&self, kind: &str) -> Result<(), String> {
        Steps::attached(&self.0, kind)
    }

    fn state_dir(&self) -> &Path {
        Steps::state_dir(&self.0)
    }

    fn bind(
        &self,
        serial: &str,
        manifest: &Manifest,
        allow_no_iommu: bool,
    ) -> Result<Option<Recorded>, Unbound> {
        Steps::bind(&self.0, serial, manifest, allow_no_iommu)
    }

    fn bound(
        &self,
        state: &Path,
        binding: &Recorded,
        boot: &str,
        cpus: Option<Cpus>,
    ) -> Result<(OwnerLock, Environment), Untenured> {
        Steps::bound(&self.0, state, binding, boot, cpus)
    }

    fn release(
        &self,
        serial: &str,
        whole: Option<&Recorded>,
        left: Left<'_>,
    ) -> Result<Recorded, String> {
        Steps::release(&self.0, serial, whole, left)
    }
}

impl Owner for Launched {
    fn admitted(
        &self,
        lock: &OwnerLock,
        pair: (&str, &str),
        serial: &str,
        whole: Option<&Recorded>,
    ) -> Result<Recorded, Refused> {
        store_admitted(&lock.0)?;
        Owner::admitted(&self.0, lock, pair, serial, whole)
    }

    fn case(&self) -> &'static str {
        OWNER_CASE
    }

    fn passed(&self) -> Vec<(String, String)> {
        let mut passed = Owner::passed(&self.0);
        passed.push((Reader::name(AT), self.1.to_string()));
        passed
    }

    fn read_names(&self) -> Vec<String> {
        let mut names = Owner::read_names(&self.0);
        names.push(Reader::name(AT));
        names
    }

    fn recorded_serial(&self) -> Result<Option<String>, String> {
        Owner::recorded_serial(&self.0)
    }

    fn release_within(
        &self,
        lock: OwnerLock,
        serial: &str,
        whole: Option<&Recorded>,
        left: Left<'_>,
        ahead: Ahead<'_>,
    ) -> Result<Recorded, String> {
        Owner::release_within(&self.0, lock, serial, whole, left, ahead)
    }

    fn waits_behind_its_bind(&self) -> bool {
        Owner::waits_behind_its_bind(&self.0)
    }
}

fn pair_json(pair: Pair) -> Value {
    let (key, host) = named(pair);
    json!({"key": key, "host": host})
}

fn status_json(status: DeviceStatus) -> Value {
    match status {
        DeviceStatus::Nvme(raw) => {
            json!({"nvme": raw, "type": (raw >> 9) & 7, "code": (raw >> 1) & 255})
        }
        DeviceStatus::Kernel(result) => json!({"kernel": result}),
    }
}

fn asked_json(asked: &Asked) -> Value {
    let (outcome, status, at, why) = match &asked.ended {
        Outcome::Barred => ("barred", Value::Null, Value::Null, Value::Null),
        Outcome::Pending => ("pending", Value::Null, Value::Null, Value::Null),
        Outcome::Refused(refusal) => {
            let why = format!("{refusal:?}");
            ("refused", Value::Null, Value::Null, why.into())
        }
        Outcome::Ended { status, at, .. } => {
            ("ended", status_json(*status), at.json(), Value::Null)
        }
    };
    json!({"command": asked.command, "outcome": outcome, "status": status, "at": at, "why": why})
}

fn report_json(bytes: &[u8], at: &Value, own: Option<Pair>, limits: ReservationLimits) -> Value {
    let parsed = match own {
        Some(own) => Table::parse(bytes, limits, own).map_err(|refusal| format!("{refusal:?}")),
        None => Err("the host-local record gave no pair".to_owned()),
    };
    let row = |row: &Registrant| {
        let (key, host) = named(row.pair);
        json!({"cntlid": row.cntlid, "key": key, "host": host, "holder": row.holder})
    };
    let (rows, parse) = match parsed {
        Ok(table) => (
            Value::from(table.registrants.iter().map(row).collect::<Vec<_>>()),
            Value::Null,
        ),
        Err(refusal) => (Value::Null, refusal.into()),
    };
    json!({
        "raw": hex(bytes),
        "at": at,
        "type": bytes.get(4),
        "registrants": rows,
        "parse": parse,
    })
}

fn write_json(wrote: &Wrote) -> Value {
    let (outcome, status, ended, why) = match &wrote.sent {
        Sent::Outstanding => ("outstanding", Value::Null, Value::Null, Value::Null),
        Sent::Refused(why) => ("refused", Value::Null, Value::Null, why.clone().into()),
        Sent::Ended { status, at } => {
            let status = status.map_or(Value::Null, status_json);
            ("ended", status, at.json(), Value::Null)
        }
    };
    json!({
        "byte": wrote.byte,
        "len": BLOCK,
        "line": wrote.line,
        "sha256": wrote.sha256,
        "at": wrote.at.json(),
        "outcome": outcome,
        "status": status,
        "ended": ended,
        "why": why,
    })
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub(crate) struct Ended {
    pub(crate) open: Opened,
    pub(crate) code: String,
    pub(crate) reason: Option<String>,
    pub(crate) clean: bool,
    pub(crate) parted: bool,
}

impl Ended {
    pub(crate) fn of(tenured: &Tenured, (clean, parted): (bool, bool)) -> Self {
        Self {
            open: tenured.open,
            code: tenured.code.clone(),
            reason: tenured.reason.clone(),
            clean,
            parted,
        }
    }
}

pub(crate) struct Stated<'s> {
    pub(crate) named: (&'s str, u64, u64),
    pub(crate) instance: Option<&'s str>,
    pub(crate) own: Option<Pair>,
    pub(crate) tenure: (Option<Named>, Option<Named>),
    pub(crate) ended: &'s Ended,
    pub(crate) limits: ReservationLimits,
}

pub(crate) fn recorded(stated: &Stated<'_>, seen: &Seen) -> Value {
    let (run, cycle, ordinal) = stated.named;
    let tenure = |named: Option<Named>| {
        named.map(|named| json!({"generation": named.generation, "attempts": named.attempts}))
    };
    let report = match seen.commands.first() {
        Some(Asked {
            command: "report",
            ended: Outcome::Ended { at, bytes, .. },
        }) => report_json(bytes, &at.json(), stated.own, stated.limits),
        _ => Value::Null,
    };
    let (opened, why) = match &seen.opened {
        Some(Ok(())) => (true, Value::Null),
        Some(Err(why)) => (false, why.clone().into()),
        None => (false, "the tenure handed no driver back".into()),
    };
    json!({
        "form": FORM,
        "run": run,
        "cycle": cycle,
        "ordinal": ordinal,
        "instance": stated.instance,
        "own": stated.own.map(pair_json),
        "attach": {
            "starts": seen.starts,
            "issues": seen.issues.map(|id| hex(&id.bytes())),
            "host_id": seen.host_id.map(|id| hex(&id.bytes())),
        },
        "tenure": {"before": tenure(stated.tenure.0), "after": tenure(stated.tenure.1)},
        "open": {
            "open": stated.ended.open.word(),
            "reason_code": stated.ended.code,
            "reason": stated.ended.reason,
        },
        "commands": seen.commands.iter().map(asked_json).collect::<Vec<_>>(),
        "barred": {"reservation": seen.reservation, "medium": seen.medium},
        "report": report,
        "gate": {"by": GATE, "opened": opened, "why": why},
        "write": seen.write.as_ref().map(write_json),
        "driver_stopped": stated.ended.clean,
        "handed_back": stated.ended.parted,
        "note": NOTE,
    })
}

type Members = serde_json::Map<String, Value>;

/// `names` must list every object key in `object.keys()` order.
fn members<'v>(value: &'v Value, names: &[&str]) -> Result<&'v Members, String> {
    let object = value.as_object().ok_or("a member that holds no object")?;
    let held: Vec<&str> = object.keys().map(String::as_str).collect();
    if held != names {
        return Err(format!(
            "the members {held:?} where the record holds {names:?}"
        ));
    }
    Ok(object)
}

fn text<'v>(of: &'v Members, name: &str) -> Result<&'v str, String> {
    let held = of.get(name).and_then(Value::as_str);
    held.ok_or_else(|| format!("{name} holds no text"))
}

fn number(of: &Members, name: &str) -> Result<u64, String> {
    let held = of.get(name).and_then(Value::as_u64);
    held.ok_or_else(|| format!("{name} holds no whole number"))
}

fn flag(of: &Members, name: &str) -> Result<bool, String> {
    let held = of.get(name).and_then(Value::as_bool);
    held.ok_or_else(|| format!("{name} holds no boolean"))
}

fn optional<'v>(of: &'v Members, name: &str) -> Option<&'v Value> {
    of.get(name).filter(|value| !value.is_null())
}

fn unhex(text: &str) -> Option<Vec<u8>> {
    let digit = |byte: u8| match byte {
        b'0'..=b'9' => Some(byte - b'0'),
        b'a'..=b'f' => Some(byte - b'a' + 10),
        _ => None,
    };
    let (pairs, odd) = text.as_bytes().as_chunks::<2>();
    let bytes = pairs
        .iter()
        .map(|[high, low]| Some((digit(*high)? << 4) | digit(*low)?));
    bytes
        .collect::<Option<Vec<u8>>>()
        .filter(|_| odd.is_empty())
}

fn status_of(of: &Members, name: &str) -> Result<Option<DeviceStatus>, String> {
    let Some(stated) = optional(of, name) else {
        return Ok(None);
    };
    let narrow = || format!("{name} holds no status");
    let status = match stated.get("nvme") {
        Some(raw) => {
            let raw = raw.as_u64().and_then(|raw| u16::try_from(raw).ok());
            DeviceStatus::Nvme(raw.ok_or_else(narrow)?)
        }
        None => {
            let result = stated.get("kernel").and_then(Value::as_i64);
            let result = result.and_then(|result| i32::try_from(result).ok());
            DeviceStatus::Kernel(result.ok_or_else(narrow)?)
        }
    };
    if status_json(status) != *stated {
        return Err(narrow());
    }
    Ok(Some(status))
}

fn pair_of(of: &Members, name: &str) -> Result<Option<Pair>, String> {
    let Some(stated) = optional(of, name) else {
        return Ok(None);
    };
    let narrow = || format!("{name} holds no pair");
    let object = members(stated, &["host", "key"])?;
    let key = text(object, "key")?.strip_prefix("0x");
    let key = key.and_then(|digits| u64::from_str_radix(digits, 16).ok());
    let key = key.and_then(|raw| PairKey::decode(raw).ok());
    let host = unhex(text(object, "host")?).and_then(|bytes| <[u8; 16]>::try_from(bytes).ok());
    let exhid = host.and_then(|bytes| Exhid::new(bytes).ok());
    let pair = (key.zip(exhid)).map(|(key, exhid)| Pair { exhid, key });
    let pair = pair.ok_or_else(narrow)?;
    if pair_json(pair) != *stated {
        return Err(narrow());
    }
    Ok(Some(pair))
}

fn named_of(of: &Members, name: &str) -> Result<Option<Named>, String> {
    let Some(stated) = optional(of, name) else {
        return Ok(None);
    };
    let object = members(stated, &["attempts", "generation"])?;
    Ok(Some(Named {
        generation: number(object, "generation")?,
        attempts: number(object, "attempts")?,
    }))
}

const TOP: [&str; 17] = [
    "attach",
    "barred",
    "commands",
    "cycle",
    "driver_stopped",
    "form",
    "gate",
    "handed_back",
    "instance",
    "note",
    "open",
    "ordinal",
    "own",
    "report",
    "run",
    "tenure",
    "write",
];
const WRITE: [&str; 9] = [
    "at", "byte", "ended", "len", "line", "outcome", "sha256", "status", "why",
];

#[derive(Debug, Clone, PartialEq, Eq)]
pub(crate) struct Verdict {
    pub(crate) run: String,
    pub(crate) cycle: u64,
    pub(crate) own: Option<Pair>,
    pub(crate) holder: Option<Registrant>,
    pub(crate) faults: Vec<String>,
    pub(crate) served: bool,
}

impl Verdict {
    pub(crate) fn exit(&self) -> i32 {
        match (self.served, self.faults.is_empty()) {
            (true, _) => SERVED,
            (false, true) => 0,
            (false, false) => 1,
        }
    }
}

/// `judged` collects all failed pass conditions in `Verdict::faults`.
pub(crate) fn judged(record: &Value, limits: ReservationLimits) -> Result<Verdict, String> {
    let top = members(record, &TOP)?;
    if number(top, "form")? != FORM {
        return Err("the record is of another form".to_owned());
    }
    let (run, cycle) = (text(top, "run")?.to_owned(), number(top, "cycle")?);
    number(top, "ordinal")?;
    text(top, "instance")?;
    text(top, "note")?;
    let own = pair_of(top, "own")?;
    let attach = members(&top["attach"], &["host_id", "issues", "starts"])?;
    optional(attach, "issues").map_or(Ok(""), |_| text(attach, "issues"))?;
    let host_id = optional(attach, "host_id").map(|_| text(attach, "host_id"));
    let (host_id, starts) = (host_id.transpose()?, number(attach, "starts")?);
    let tenure = members(&top["tenure"], &["after", "before"])?;
    let (before, after) = (named_of(tenure, "before")?, named_of(tenure, "after")?);
    let open = members(&top["open"], &["open", "reason", "reason_code"])?;
    let (word, code) = (text(open, "open")?, text(open, "reason_code")?);
    optional(open, "reason").map_or(Ok(""), |_| text(open, "reason"))?;
    let barred = members(&top["barred"], &["medium", "reservation"])?;
    let barred = (number(barred, "reservation")?, number(barred, "medium")?);
    let mut asked = Vec::new();
    for command in top["commands"].as_array().ok_or("commands holds no list")? {
        let command = members(command, &["at", "command", "outcome", "status", "why"])?;
        let (word, outcome) = (text(command, "command")?, text(command, "outcome")?);
        asked.push((word, outcome, status_of(command, "status")?));
    }
    let gate = members(&top["gate"], &["by", "opened", "why"])?;
    let opened = flag(gate, "opened")?;
    let stopped = flag(top, "driver_stopped")?;
    flag(top, "handed_back")?;
    let report = match optional(top, "report") {
        None => None,
        Some(stated) => {
            let report = members(stated, &["at", "parse", "raw", "registrants", "type"])?;
            let raw = unhex(text(report, "raw")?).ok_or("raw holds no hexadecimal bytes")?;
            if report_json(&raw, &report["at"], own, limits) != *stated {
                return Err("the Report's stated rows differ from its bytes".to_owned());
            }
            Some(raw)
        }
    };
    let write = match optional(top, "write") {
        None => None,
        Some(stated) => {
            let write = members(stated, &WRITE)?;
            if (number(write, "byte")?, number(write, "len")?).1 != u64::from(BLOCK) {
                return Err("the write is of another length than one block".to_owned());
            }
            Some((text(write, "outcome")?, status_of(write, "status")?))
        }
    };
    let mut faults = Vec::new();
    if (word, code) != ("refused", REFUSAL) {
        faults.push(format!(
            "the open reads {word} {code} where the restart refuses {REFUSAL}"
        ));
    }
    if before.is_none() || before != after {
        faults.push(format!(
            "the shard record names {before:?} ahead of the restart and {after:?} behind it"
        ));
    }
    let one = matches!(asked.as_slice(), [("report", "ended", Some(status))]
        if status.classify(u32::MAX) == Classification::Success);
    if !one {
        faults.push(format!(
            "the tenure asked {asked:?} where one Report ends in success"
        ));
    }
    if barred != (0, 0) {
        let (reservation, medium) = barred;
        faults.push(format!(
            "{reservation} reservation commands and {medium} reads and writes met the bar"
        ));
    }
    let holder = match (&report, own) {
        (Some(raw), Some(own)) => alone(raw, limits, own).map_err(|why| faults.push(why)).ok(),
        (None, _) => {
            faults.push("the tenure kept no Report".to_owned());
            None
        }
        (_, None) => None,
    };
    if starts != 1 {
        faults.push(format!(
            "{starts} drivers started where one attach carries the case"
        ));
    }
    let saved = own.map(|own| hex(&own.exhid.bytes()));
    if saved.is_none() || saved.as_deref() != host_id {
        faults.push(format!(
            "the attach read the identifier {host_id:?} where the host-local record holds {saved:?}"
        ));
    }
    if !opened {
        faults.push(format!("the gate stayed closed: {}", gate["why"]));
    }
    let served = match write {
        None => {
            faults.push("the case sent no write".to_owned());
            false
        }
        Some(("ended", Some(status))) if status.generic_code() == Some(RESERVATION_CONFLICT) => {
            false
        }
        Some((outcome, status)) => {
            faults.push(format!(
                "the write {outcome} with {status:?} where the device refuses it with the generic status 0x83"
            ));
            let landed = |status: DeviceStatus| status.classify(BLOCK) == Classification::Success;
            outcome == "ended" && status.is_some_and(landed)
        }
    };
    if !stopped {
        faults.push("the driver's stop is unproven".to_owned());
    }
    Ok(Verdict {
        run,
        cycle,
        own,
        holder,
        faults,
        served,
    })
}

fn limits() -> Result<ReservationLimits, String> {
    super::owner::limits().map_err(|refused| format!("the reservation limits: {}", refused.code))
}

/// `stated` accepts exactly the parsed `Value`'s display text followed by one newline.
pub(crate) fn stated(text: &str) -> Result<Value, String> {
    let line = text.strip_suffix('\n');
    let value = line.and_then(|line| serde_json::from_str::<Value>(line).ok());
    let value = value.ok_or("the record is no line of JSON")?;
    if format!("{value}\n") != text {
        return Err("the record is not canonical".to_owned());
    }
    Ok(value)
}

fn printed(verdict: &Verdict, out: &mut impl Write) -> i32 {
    let line = json!({
        "run": verdict.run,
        "cycle": verdict.cycle,
        "ok": verdict.exit() == 0,
        "served": verdict.served,
        "faults": verdict.faults,
    });
    match tagged(out, "RETURNED", &line.to_string()) {
        Ok(()) => verdict.exit(),
        Err(error) => {
            told(format_args!("standard output: {:?}", error.kind()));
            verdict.exit().max(1)
        }
    }
}

pub(crate) struct Return {
    named: (String, u64, u64),
    byte: u64,
    clock: Clock,
    own: Option<Pair>,
    before: Option<Named>,
    seen: Option<Rc<RefCell<Seen>>>,
    ended: Option<Ended>,
}

impl Return {
    pub(crate) fn new(named: (String, u64, u64), byte: u64, clock: Clock) -> Self {
        Self {
            named,
            byte,
            clock,
            own: None,
            before: None,
            seen: None,
            ended: None,
        }
    }

    pub(crate) fn published(&self, base: &Base, instance: Option<&str>) -> Option<i32> {
        let (ended, seen) = (self.ended.as_ref()?, self.seen.as_ref()?.borrow());
        let limits = limits()
            .inspect_err(|why| told(format_args!("{why}")))
            .ok()?;
        let again = OwnerLock::acquire(&base.state).map_err(|error| format!("{:?}", error.kind()));
        let after = again.and_then(|lock| tenure_named(&lock.0));
        let after =
            after.inspect_err(|why| told(format_args!("the store behind the restart: {why}")));
        let (run, cycle, ordinal) = &self.named;
        let stated = Stated {
            named: (run, *cycle, *ordinal),
            instance,
            own: self.own,
            tenure: (self.before, after.ok()),
            ended,
            limits,
        };
        let record = recorded(&stated, &seen);
        let (name, line) = (record_name(KIND, *ordinal), format!("{record}\n"));
        if let Err(error) = commands::put(&base.state, &name, line.as_bytes(), Put::First) {
            told(format_args!("{name}: {:?}", error.kind()));
            return None;
        }
        match judged(&record, limits) {
            Ok(verdict) => {
                for fault in &verdict.faults {
                    told(format_args!("{name}: {fault}"));
                }
                Some(verdict.exit())
            }
            Err(why) => {
                told(format_args!("{name}: {why}"));
                Some(1)
            }
        }
    }
}

impl Road for Return {
    type Adapter<'a, 'l> = Deposed<'a, Direct>;

    fn adapter<'a, 'l>(
        &mut self,
        direct: Direct,
        rig: &Spdk<'a, 'l>,
        local: &FreshRecords<'_>,
    ) -> Deposed<'a, Direct> {
        let stood = stood(local.lock).ok();
        (self.own, self.before) = (stood.map(|read| read.0), stood.map(|read| read.1));
        let table = (rig.arena(), rig.planner().table_depth);
        let write = (self.byte, Rc::clone(&self.clock));
        let deposed = Deposed::new(direct, table, self.own, self.named.clone(), write);
        self.seen = Some(Rc::clone(&deposed.seen));
        deposed
    }

    fn served(
        &mut self,
        tenured: &Tenured,
        (clean, parted): (bool, bool),
        _: Option<&Result<Vec<String>, Vec<String>>>,
    ) -> bool {
        self.ended = Some(Ended::of(tenured, (clean, parted)));
        tenured.open == Opened::Refused && clean
    }
}

fn served(
    exercise: &Exercise,
    (ordinal, loaded, shape): (u64, (&str, &str), &Shape),
    binder: &dyn Owner,
    records: &Records<'_>,
    (byte, clock): (u64, Clock),
) -> i32 {
    let pattern = match carried(exercise, loaded.1, &Given::default(), shape.cpus) {
        Ok(pattern) => pattern,
        Err(why) => return usage(&why),
    };
    let _composed = composing(Composition::Cache { named: None });
    let base = &exercise.base;
    let instance = (binder.host().instance_and_boot()).map(|(instance, _)| instance);
    let mut road = Return::new((base.run.clone(), base.cycle, ordinal), byte, clock);
    let mut judged = None;
    let exit = commands::owner_held(base, ordinal, |lock| {
        let (tenure, start) = ((shape, pattern), (ordinal, lock));
        let road_of = (hold::Armed::Nothing, &mut road);
        let handed = tenure_on(exercise, start, loaded, tenure, binder, records, road_of);
        judged = road.published(base, instance.as_deref());
        handed && judged == Some(0)
    });
    match judged {
        Some(SERVED) => SERVED,
        _ => exit,
    }
}

pub(crate) fn owner_under(
    var: Var<'_>,
    caller: (u32, (u32, &Host)),
    records: &Records<'_>,
    clock: Clock,
) -> i32 {
    let byte = match placed(var) {
        Ok(byte) => byte,
        Err(why) => return refused(&why),
    };
    let kind = |binder: Binder, _: Option<&str>| -> Result<Box<dyn Owner>, String> {
        Ok(Box::new(Launched(Cased(binder, Given::default()), byte)))
    };
    commands::owner_by(
        var,
        caller,
        &kind,
        |exercise, given, binder| match opened_earlier(&exercise.base, given.0) {
            Ok(()) => served(exercise, given, binder, records, (byte, clock)),
            Err(why) => refused(&why),
        },
    )
}

pub(super) fn owner_command(var: Var<'_>) -> i32 {
    recorded_by(None, |records| {
        let caller = (0, (own_euid(), &Host::system()));
        owner_under(var, caller, records, Rc::new(At::now))
    })
}

fn read(dir: &Path, name: &str) -> Result<String, String> {
    let unread = || format!("{name} is unreadable");
    match state::read_bounded(dir, name, state::TEXT_LIMIT) {
        Ok(Some(bytes)) if bytes.len() <= state::TEXT_LIMIT => {
            String::from_utf8(bytes).map_err(|_| unread())
        }
        _ => Err(unread()),
    }
}

fn ahead(
    exercise: &Exercise,
    binder: &dyn Owner,
    workload_sha256: &str,
    byte: u64,
) -> Result<u64, String> {
    super::commands::ahead_of_launch(exercise, workload_sha256, &Given::default())?;
    let base = &exercise.base;
    let last = last_start(&base.state);
    let last = last.map_err(|error| format!("the start history: {:?}", error.kind()))?;
    opened_earlier(base, last.saturating_add(1))?;
    let lock = OwnerLock::acquire(&base.state);
    let lock = lock.map_err(|error| super::authority::unlocked(error.kind()))?;
    if let Ok(device) = measure::device(base, binder, &lock)
        && byte
            .checked_add(u64::from(BLOCK))
            .is_none_or(|end| end > device.size)
    {
        let (name, size) = (Reader::name(AT), device.size);
        return Err(format!(
            "{name}: the block ends behind the device's {size} bytes"
        ));
    }
    stood(&lock.0)?;
    Ok(last)
}

pub(crate) fn behind(exit: i32, base: &Base, before: u64, out: &mut impl Write) -> i32 {
    if exit == 2 {
        return exit;
    }
    let ordinal = before.saturating_add(1);
    let name = record_name(KIND, ordinal);
    let judged = last_start(&base.state)
        .map_err(|error| format!("the start history: {:?}", error.kind()))
        .and_then(|last| match last == ordinal {
            true => read(&base.state, &name),
            false => Err(format!("the launch left no start {ordinal}")),
        })
        .and_then(|text| stated(&text))
        .and_then(|record| Ok((judged(&record, limits()?)?, record)));
    match judged {
        Ok((verdict, record))
            if (verdict.run.as_str(), verdict.cycle) == (base.run.as_str(), base.cycle)
                && record["ordinal"] == ordinal =>
        {
            printed(&verdict, out)
        }
        Ok(_) => {
            told(format_args!("{name} names another run, cycle or ordinal"));
            1
        }
        Err(why) => {
            told(format_args!("{name}: {why}"));
            1
        }
    }
}

pub(crate) fn start_under<U: Units>(
    var: Var<'_>,
    caller: (u32, (u32, &Host)),
    units: impl FnOnce(&Base) -> U,
    launch: impl FnOnce(&Exercise, &std::fs::File, &Manifest, &mut U, &dyn Owner, &str) -> i32,
    out: &mut impl Write,
) -> i32 {
    let byte = match placed(var) {
        Ok(byte) => byte,
        Err(why) => return refused(&why),
    };
    let kind = |binder: Binder, _: Option<&str>| -> Result<Box<dyn Owner>, String> {
        Ok(Box::new(Launched(Cased(binder, Given::default()), byte)))
    };
    commands::start_by(
        var,
        caller,
        &kind,
        units,
        |exercise, held, manifest, units, binder, workload_sha256| {
            let before = match ahead(exercise, binder, workload_sha256, byte) {
                Ok(before) => before,
                Err(why) => return refused(&why),
            };
            let exit = launch(exercise, held, manifest, units, binder, workload_sha256);
            behind(exit, &exercise.base, before, out)
        },
    )
}

pub(super) fn start_command(var: Var<'_>) -> i32 {
    hosted(var, |var, caller, launch| {
        let units = |base: &Base| Systemd::new(base.limit_s);
        start_under(var, caller, units, launch, &mut Printed)
    })
}

fn successor_pairs(text: &str, (run, cycle): (&str, u64)) -> Result<(Pair, Pair), String> {
    let record = stated(text)?;
    let top = record.as_object().ok_or("the record holds no object")?;
    let text_of = self::text;
    if (text_of(top, "run")?, number(top, "cycle")?) != (run, cycle) {
        return Err("the record names another run or cycle".to_owned());
    }
    let pair = |role: &str| {
        let narrow = || format!("{role} states no pair");
        let stated = top.get(role).and_then(|tenure| tenure.get("pair"));
        let stated =
            members(stated.ok_or_else(narrow)?, &["host_id", "key"]).map_err(|_| narrow())?;
        let key = stated.get("key").and_then(Value::as_u64);
        let key = key.and_then(|raw| PairKey::decode(raw).ok());
        let host = unhex(text_of(stated, "host_id")?);
        let host = host.and_then(|bytes| <[u8; 16]>::try_from(bytes).ok());
        let exhid = host.and_then(|bytes| Exhid::new(bytes).ok());
        let pair = (key.zip(exhid)).map(|(key, exhid)| Pair { exhid, key });
        pair.ok_or_else(narrow)
    };
    Ok((pair("successor")?, pair("former")?))
}

pub(crate) fn read_under(var: Var<'_>, out: &mut impl Write) -> i32 {
    let reader = Reader(var);
    let named = |short: &str| -> Result<String, String> {
        let path = reader.path(short)?;
        let name = path.file_name().and_then(|name| name.to_str());
        let held = path.parent().zip(name);
        let (dir, name) = held.ok_or_else(|| Reader::name(short))?;
        read(dir, name).map_err(|why| format!("{}: {why}", Reader::name(short)))
    };
    let of = |short: &str, why: String| format!("{}: {why}", Reader::name(short));
    let judged = (|| {
        let record = stated(&named(RECORD)?).map_err(|why| of(RECORD, why))?;
        let mut verdict = judged(&record, limits()?).map_err(|why| of(RECORD, why))?;
        let scope = (verdict.run.as_str(), verdict.cycle);
        let peer = Opening::parse(&named("PEER_OPEN")?);
        let peer = peer.ok_or_else(|| of("PEER_OPEN", "the peer's open record".to_owned()))?;
        if (peer.run.as_str(), peer.cycle) != scope {
            let why = "the peer's open record names another run or cycle";
            return Err(of("PEER_OPEN", why.to_owned()));
        }
        if peer.open == Opened::Refused {
            return Err(of("PEER_OPEN", "the peer's open is refused".to_owned()));
        }
        let pairs = successor_pairs(&named(SUCCESSOR)?, scope);
        let (successor, former) = pairs.map_err(|why| of(SUCCESSOR, why))?;
        if verdict
            .holder
            .is_some_and(|holder| holder.pair != successor)
        {
            let fault = "the Report's holder is another pair than the successor's record states";
            verdict.faults.push(fault.to_owned());
        }
        if verdict.own != Some(former) {
            let fault =
                "this host's pair is another than the successor's record states as the former";
            verdict.faults.push(fault.to_owned());
        }
        Ok(verdict)
    })();
    match judged {
        Ok(verdict) => printed(&verdict, out),
        Err(why) => refused(&why),
    }
}

pub(super) fn read_command(var: Var<'_>) -> i32 {
    read_under(var, &mut Printed)
}
