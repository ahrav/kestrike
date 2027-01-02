//! The count of a gated tenure's late terminals: the variable of the I/O timeout, the wrapper of the disk that
//! counts against it, what the owner's watch keeps and what the owner's record states.
//!
//! Invariants:
//!
//! - PASS-THROUGH: [`Timed`] hands each call to the driver it holds and each completion to the sink it is given,
//!   unchanged and in their order, inside the pick that took it from the driver.
//! - TERMINAL-COUNTED: [`Timed`] counts a command at its terminal alone, and only where the terminal's reading of
//!   the clock lies more than the timeout behind the reading of its submit.
//! - TIMING-APART: a clock or a reader of the driver's count that unwinds changes no call of the driver: the
//!   wrapper takes it as an unreadable clock or an unread count, and the call returns as the driver left it.
//! - ONE-TIMEOUT: the timeout stands in [`Counts`] alone, so the wrapper that counts against it and the record
//!   that states it read one value.

use std::cell::Cell;
use std::panic::{AssertUnwindSafe, catch_unwind, resume_unwind};
use std::rc::Rc;

use serde::{Deserialize, Serialize};

use super::super::super::cell::commands::Var;
use super::super::super::{IO_REPORT_US, MIN_FIS_TIMEOUT_US};
use crate::storage::{
    AttachFacts, CommandToken, Completion, CompletionSink, DeviceGeometry, DeviceRange, Disk,
    DmaRange, Fenced, LossWord, QuiesceStatus, ReportError, ReservationCommand, ReservationLimits,
    SingleReach, SubmitRefusal, contain,
};

/// The variable of the driver's I/O timeout, in microseconds: the one the driver's fault cases read.
pub(crate) const TIMEOUT: &str = "KESTRIKE_FIS_TIMEOUT_US";

/// `timeout` reads [`TIMEOUT`] for a `start` and its owner. An unset or empty variable gives no timeout: a
/// gated owner that was not given `late` then starts its driver through the device rig's own adapter, which
/// registers no timeout report, and one that was given `late` is refused by its launch.
///
/// The largest value it admits is `IO_REPORT_US`, the report threshold of the hardware tests' standing
/// configuration. The driver takes any positive value and its tick conversion checks no range, so a larger
/// value could start the driver with another timeout than the record states.
///
/// # Errors
///
/// `timeout` names the variable for text that is no whole number of microseconds, for a value below the floor
/// of the driver's fault cases and for one above that threshold.
pub(crate) fn timeout(var: Var<'_>) -> Result<Option<u64>, String> {
    let Some(value) = var(TIMEOUT).filter(|value| !value.is_empty()) else {
        return Ok(None);
    };
    let digits = value
        .to_str()
        .filter(|text| text.bytes().all(|byte| byte.is_ascii_digit()));
    let micros = digits
        .and_then(|text| text.parse::<u64>().ok())
        .ok_or_else(|| format!("{TIMEOUT}: a whole number of microseconds"))?;
    if micros < MIN_FIS_TIMEOUT_US {
        return Err(format!(
            "{TIMEOUT}: {micros} lies below the floor of {MIN_FIS_TIMEOUT_US} microseconds"
        ));
    }
    if micros > IO_REPORT_US {
        return Err(format!(
            "{TIMEOUT}: {micros} lies above the report threshold of the hardware tests' standing \
             configuration, {IO_REPORT_US} microseconds"
        ));
    }
    Ok(Some(micros))
}

/// The late terminals of one tenure, which the tenure's [`Timed`] raises and the owner's watch states: the
/// timeout they are counted against, the writes, the reads and the commands of other kinds that ended later than
/// it, and the rise of the driver's own count of timeout reports since the wrapper took the driver.
///
/// The three late counts and `reports` measure different events. A late count times one command on the boot
/// clock, from the wrapper's reading behind the driver's acceptance to its reading behind the pick that handed
/// the terminal out, and counts only a command that reached a terminal. `reports` counts the driver's timeout
/// callbacks on every queue, the admin queue's included, for commands still outstanding at one of its polls. So
/// neither implies the other: a late terminal can come with no report, a report with no late terminal, and one
/// command can raise both.
#[derive(Debug)]
pub(crate) struct Counts {
    timeout_us: u64,
    writes: Cell<u64>,
    reads: Cell<u64>,
    others: Cell<u64>,
    reports: Cell<u64>,
}

impl Counts {
    /// The counts of a tenure whose commands are late behind `timeout_us` microseconds, all at 0.
    pub(crate) fn against(timeout_us: u64) -> Self {
        Self {
            timeout_us,
            writes: Cell::new(0),
            reads: Cell::new(0),
            others: Cell::new(0),
            reports: Cell::new(0),
        }
    }
}

/// The kind a [`Timed`] keeps a command's submit time by.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum Kind {
    Read,
    Write,
    Other,
}

/// A clock in microseconds, on which [`Timed`] reads a command's submit and its terminal.
pub(crate) type Micros = Rc<dyn Fn() -> Option<u64>>;

/// The I/O timeout of a gated tenure that takes one from [`TIMEOUT`]: the microseconds alone, or the counts its
/// owner keeps where its start was given `late`, which hold the timeout they are counted against.
pub(crate) enum Timeout {
    Plain(u64),
    Counted(Rc<Counts>),
}

impl Timeout {
    /// The timeout in microseconds, which the tenure's driver is started with.
    pub(crate) fn micros(&self) -> u64 {
        match self {
            Self::Plain(micros) => *micros,
            Self::Counted(counts) => counts.timeout_us,
        }
    }
}

/// `Timed` is a [`Disk`] that hands each call to the driver it holds and keeps, for each command the driver
/// accepted, the kind and the clock's reading behind the submit. At a command's terminal it raises the count of
/// the command's kind where the clock reads more than the timeout of its [`Counts`] behind that reading. A
/// command whose submit or terminal finds the clock unreadable is counted in none, and a clock that unwinds
/// reads as an unreadable one.
pub(crate) struct Timed<D> {
    disk: D,
    clock: Micros,
    /// Reads the driver's own count of timeout reports.
    reports: fn(&mut D) -> u64,
    /// The driver's count at the wrapper's last reading of it that returned, and `None` until one does. The
    /// first is taken as the wrapper takes the driver, so the reports of the driver's start count in no tenure.
    seen: Option<u64>,
    counts: Rc<Counts>,
    /// `issued` holds timing samples for commands awaiting a terminal after acceptance or submit unwind.
    issued: Vec<(CommandToken, Kind, u64)>,
    picked: Vec<Completion>,
}

impl<D: Disk> Timed<D> {
    /// The wrapper of `disk` that counts on `clock` into `counts`. It reads the driver's own count of timeout
    /// reports through `reports`, once here and once behind each pick, and adds each rise to `counts`. Where the
    /// reading here unwinds, the next one that returns stands in its place and adds none.
    ///
    /// # Safety
    ///
    /// `reports` only reads the driver's count. It submits, picks, services, admits and stops nothing, and it
    /// neither moves nor replaces the driver, also where it unwinds. The wrapper calls it while commands are
    /// outstanding, and its [`Disk`] guarantees rest on the driver's queue standing as the driver left it.
    pub(crate) unsafe fn over(
        mut disk: D,
        clock: Micros,
        reports: fn(&mut D) -> u64,
        counts: Rc<Counts>,
    ) -> Self {
        let seen = contain(|| reports(&mut disk)).ok();
        Self {
            disk,
            clock,
            reports,
            seen,
            counts,
            issued: Vec::new(),
            picked: Vec::new(),
        }
    }

    pub(crate) fn into_inner(self) -> D {
        self.disk
    }

    /// One reading of the clock. A clock that unwinds reads as an unreadable one, so the wrapper's timing ends
    /// no call of the driver.
    fn now(&self) -> Option<u64> {
        contain(|| (self.clock)()).unwrap_or(None)
    }

    /// A submit that unwinds leaves its command possibly accepted, and a later pick may hand out its terminal.
    /// When `now()` returns a sample, `submitted` records it for both accepted commands and commands whose submit
    /// unwinds. `submitted` resumes the unwind with the original panic payload. A refusal preserves `issued`.
    fn submitted(
        &mut self,
        token: CommandToken,
        kind: Kind,
        submit: impl FnOnce(&mut D) -> Result<(), SubmitRefusal>,
    ) -> Result<(), SubmitRefusal> {
        let disk = &mut self.disk;
        match catch_unwind(AssertUnwindSafe(|| submit(disk))) {
            Ok(Err(refusal)) => Err(refusal),
            Ok(Ok(())) => {
                self.kept(token, kind);
                Ok(())
            }
            Err(payload) => {
                self.kept(token, kind);
                resume_unwind(payload)
            }
        }
    }

    /// Reusing `token` can expose a stale timing sample from an earlier submit that unwound before acceptance.
    /// `kept` removes that sample first, so the next terminal of `token` is timed from this submit, and stays
    /// uncounted where this submit finds the clock unreadable.
    fn kept(&mut self, token: CommandToken, kind: Kind) {
        self.issued.retain(|(held, ..)| *held != token);
        if let Some(now_us) = self.now() {
            self.issued.push((token, kind, now_us));
        }
    }

    /// `ended` counts the terminal of `token` where it came more than the timeout behind the submit.
    fn ended(&mut self, token: CommandToken, now_us: Option<u64>) {
        let Some(at) = self.issued.iter().position(|(held, ..)| *held == token) else {
            return;
        };
        let (_, kind, submitted_us) = self.issued.swap_remove(at);
        let timeout_us = self.counts.timeout_us;
        if now_us.is_some_and(|now_us| now_us.saturating_sub(submitted_us) > timeout_us) {
            let count = match kind {
                Kind::Read => &self.counts.reads,
                Kind::Write => &self.counts.writes,
                Kind::Other => &self.counts.others,
            };
            count.set(count.get() + 1);
        }
    }

    /// `sampled` adds the rise of the driver's own count of timeout reports since the wrapper's last reading
    /// of it that returned. A reader that unwinds adds none and leaves that reading as it stands, and the first
    /// reading that returns adds none: it is what the later ones rise over.
    fn sampled(&mut self) {
        let (reports, disk) = (self.reports, &mut self.disk);
        let Ok(read) = contain(|| reports(disk)) else {
            return;
        };
        if let Some(seen) = self.seen {
            let reports = &self.counts.reports;
            reports.set(reports.get().saturating_add(read.saturating_sub(seen)));
        }
        self.seen = Some(read);
    }
}

// SAFETY: `Timed<D>` passes each unsafe submission's arguments unchanged to `D`, so the caller's `Disk` obligations
// cover the inner call. It hands the caller's sink every completion the driver handed it, unchanged, inside the
// same pick, a pick that unwinds included, and it holds none between two picks. Its clock is handed no driver, and
// the caller of `Timed::over` vouched that the reader of the driver's count leaves the driver's queue and stop
// state as they stand, so neither changes what the driver was handed or hands out.
unsafe impl<D: Disk> Disk for Timed<D> {
    fn geometry(&self) -> DeviceGeometry {
        self.disk.geometry()
    }

    unsafe fn submit_read(
        &mut self,
        token: CommandToken,
        device: DeviceRange,
        memory: DmaRange,
    ) -> Result<(), SubmitRefusal> {
        self.submitted(token, Kind::Read, |disk| {
            // SAFETY: The caller must satisfy the inner driver's `submit_read` preconditions for the unchanged `token`, `device`, and `memory`.
            unsafe { disk.submit_read(token, device, memory) }
        })
    }

    unsafe fn submit_write(
        &mut self,
        token: CommandToken,
        device: DeviceRange,
        memory: DmaRange,
    ) -> Result<(), SubmitRefusal> {
        self.submitted(token, Kind::Write, |disk| {
            // SAFETY: The caller must satisfy the inner driver's `submit_write` preconditions for the unchanged `token`, `device`, and `memory`.
            unsafe { disk.submit_write(token, device, memory) }
        })
    }

    unsafe fn submit_write_list(
        &mut self,
        token: CommandToken,
        device: DeviceRange,
        pieces: &[DmaRange],
    ) -> Result<(), SubmitRefusal> {
        self.submitted(token, Kind::Write, |disk| {
            // SAFETY: The caller must satisfy the inner driver's `submit_write_list` preconditions for the unchanged `token`, `device`, and `pieces`.
            unsafe { disk.submit_write_list(token, device, pieces) }
        })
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

    fn check_reservation_report(&self, bytes: &[u8]) -> Result<(), ReportError> {
        self.disk.check_reservation_report(bytes)
    }

    unsafe fn submit_reservation(
        &mut self,
        token: CommandToken,
        command: ReservationCommand,
        memory: DmaRange,
    ) -> Result<(), SubmitRefusal> {
        self.submitted(token, Kind::Other, |disk| {
            // SAFETY: The caller must satisfy the inner driver's `submit_reservation` preconditions for the unchanged `token`, `command`, and `memory`.
            unsafe { disk.submit_reservation(token, command, memory) }
        })
    }

    /// The driver picks into the wrapper's own vector under the sink's room, and the sink takes each completion
    /// the driver handed out ahead of any reading of the clock. Where the driver's pick unwinds, the sink takes
    /// what the driver pushed ahead of the unwind, the commands are counted, and the unwind goes on. The clock
    /// is read once for a pick that handed out a completion, and the driver's count behind a pick that returned.
    fn pick_completions(&mut self, sink: &mut CompletionSink<'_>) {
        let room = sink.remaining();
        let mut picked = std::mem::take(&mut self.picked);
        debug_assert!(
            picked.is_empty(),
            "no completion stands in the wrapper between two picks"
        );
        picked.reserve(room);
        let unwound = catch_unwind(AssertUnwindSafe(|| {
            self.disk
                .pick_completions(&mut CompletionSink::new(&mut picked, room));
        }));
        for completion in &picked {
            let pushed = sink.push(*completion);
            debug_assert!(pushed.is_ok(), "the sink holds room for each pick");
        }
        let now_us = (!picked.is_empty()).then(|| self.now()).flatten();
        for completion in picked.drain(..) {
            self.ended(completion.token, now_us);
        }
        self.picked = picked;
        if let Err(payload) = unwound {
            resume_unwind(payload);
        }
        self.sampled();
    }

    /// The driver's own statement of its latest pick: the wrapper hands that pick the room of the caller's sink
    /// and the caller every completion of it, so the statement holds for the caller's pick as it stands.
    fn drained(&self) -> bool {
        self.disk.drained()
    }

    fn admit_medium(&mut self, gate: &Fenced) {
        self.disk.admit_medium(gate);
    }

    fn quiesce(&mut self) -> QuiesceStatus {
        self.disk.quiesce()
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

    fn fill_has_place(&mut self) -> bool {
        self.disk.fill_has_place()
    }
}

/// What the record of a tenure that was given `late` states of its late terminals: the timeout they are counted
/// against, the writes, the reads and the commands of other kinds that ended later than it, the rise of the
/// driver's own count of timeout reports over the tenure, and whether the serving window closed since the start.
/// [`Counts`] states how the late counts and `reports` differ.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub(crate) struct Late {
    pub(crate) timeout_us: u64,
    pub(crate) writes: u64,
    pub(crate) reads: u64,
    pub(crate) others: u64,
    pub(crate) reports: u64,
    pub(crate) window_closed: bool,
}

/// What the owner's watch keeps of a tenure that was given `late`: the counts its [`Timed`] raises, with the
/// timeout they are counted against, and the serving window as the turns saw it.
pub(crate) struct Keeping {
    counts: Rc<Counts>,
    opened: bool,
    closed: bool,
}

impl Keeping {
    pub(crate) fn of(counts: Rc<Counts>) -> Self {
        Self {
            counts,
            opened: false,
            closed: false,
        }
    }

    /// `sampled` takes one turn's reading of the serving window: `refused` is whether the read gate refuses.
    /// The window counts as closed once a turn finds it refusing behind a turn that found it open, so the turns
    /// ahead of the tenure's first open window close nothing.
    pub(crate) fn sampled(&mut self, refused: bool) {
        self.closed |= self.opened && refused;
        self.opened |= !refused;
    }

    pub(crate) fn stated(&self) -> Late {
        Late {
            timeout_us: self.counts.timeout_us,
            writes: self.counts.writes.get(),
            reads: self.counts.reads.get(),
            others: self.counts.others.get(),
            reports: self.counts.reports.get(),
            window_closed: self.closed,
        }
    }
}
