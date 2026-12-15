//! The count of a gated tenure's late terminals: the variable of the I/O timeout, the wrapper of the disk that
//! counts against it, what the owner's watch keeps and what the owner's record states.
//!
//! Invariants:
//!
//! - PASS-THROUGH: [`Timed`] hands each call to the driver it holds and each completion to the sink it is given,
//!   unchanged and in their order, inside the pick that took it from the driver.
//! - TERMINAL-COUNTED: [`Timed`] counts a command at its terminal alone, and only where the terminal's reading of
//!   the clock lies more than the timeout behind the reading of its submit.
//! - ONE-TIMEOUT: the timeout stands in [`Counts`] alone, so the wrapper that counts against it and the record
//!   that states it read one value.

use std::cell::Cell;
use std::rc::Rc;

use serde::{Deserialize, Serialize};

use super::super::super::MIN_FIS_TIMEOUT_US;
use super::super::super::cell::commands::Var;
use crate::storage::{
    AttachFacts, CommandToken, Completion, CompletionSink, DeviceGeometry, DeviceRange, Disk,
    DmaRange, Fenced, QuiesceStatus, ReportError, ReservationCommand, ReservationLimits,
    SingleReach, SubmitRefusal,
};

/// The variable of the driver's I/O timeout, in microseconds: the one the driver's fault cases read.
pub(crate) const TIMEOUT: &str = "KESTRIKE_FIS_TIMEOUT_US";

/// `timeout` reads [`TIMEOUT`]. An unset or empty variable gives no timeout, and the gated owner then runs the
/// cell's own rig.
///
/// # Errors
///
/// `timeout` names the variable for text that is no whole number of microseconds and for a value below the floor
/// of the driver's fault cases.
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
    Ok(Some(micros))
}

/// The late terminals of one tenure, which the tenure's [`Timed`] raises and the owner's watch states: the
/// timeout they are counted against, the writes, the reads and the commands of other kinds that ended later than
/// it, and the driver's own count of timeout reports as the wrapper last read it.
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

/// The boot clock in microseconds, the clock of the owner's turns: a tenure's [`Timed`] reads its commands on it.
pub(crate) fn boot_micros() -> Micros {
    Rc::new(|| crate::storage::os::clock_ticks(libc::CLOCK_BOOTTIME).map(|ticks| ticks / 1_000))
}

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
/// command whose submit or terminal finds the clock unreadable is counted in none.
pub(crate) struct Timed<D> {
    disk: D,
    clock: Micros,
    /// Reads the driver's own count of timeout reports.
    reports: fn(&mut D) -> u64,
    counts: Rc<Counts>,
    /// The commands the driver accepted and has not handed a terminal for.
    issued: Vec<(CommandToken, Kind, u64)>,
    picked: Vec<Completion>,
}

impl<D: Disk> Timed<D> {
    pub(crate) fn over(
        disk: D,
        clock: Micros,
        reports: fn(&mut D) -> u64,
        counts: Rc<Counts>,
    ) -> Self {
        Self {
            disk,
            clock,
            reports,
            counts,
            issued: Vec::new(),
            picked: Vec::new(),
        }
    }

    pub(crate) fn into_inner(self) -> D {
        self.disk
    }

    /// `accepted` keeps the submit time of a command the driver accepted. A token names one outstanding command,
    /// so an entry that still stands under `token` is replaced.
    fn accepted(&mut self, token: CommandToken, kind: Kind, submitted: &Result<(), SubmitRefusal>) {
        if submitted.is_err() {
            return;
        }
        self.issued.retain(|(held, ..)| *held != token);
        if let Some(now_us) = (self.clock)() {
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
}

// SAFETY: `Timed<D>` passes each unsafe submission's arguments unchanged to `D`, so the caller's `Disk` obligations
// cover the inner call. It hands the caller's sink every completion the driver handed it, unchanged, inside the
// same pick, a pick that unwinds included, and it holds none between two picks.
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
        // SAFETY: The caller must satisfy the inner driver's `submit_read` preconditions for the unchanged `token`, `device`, and `memory`.
        let submitted = unsafe { self.disk.submit_read(token, device, memory) };
        self.accepted(token, Kind::Read, &submitted);
        submitted
    }

    unsafe fn submit_write(
        &mut self,
        token: CommandToken,
        device: DeviceRange,
        memory: DmaRange,
    ) -> Result<(), SubmitRefusal> {
        // SAFETY: The caller must satisfy the inner driver's `submit_write` preconditions for the unchanged `token`, `device`, and `memory`.
        let submitted = unsafe { self.disk.submit_write(token, device, memory) };
        self.accepted(token, Kind::Write, &submitted);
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
        let submitted = unsafe { self.disk.submit_reservation(token, command, memory) };
        self.accepted(token, Kind::Other, &submitted);
        submitted
    }

    /// The driver picks into the wrapper's own vector under the sink's room, and the sink takes each completion
    /// the driver handed out ahead of any reading of the clock. Where the driver's pick unwinds, the sink takes
    /// what the driver pushed ahead of the unwind, the commands are counted, and the unwind goes on. The clock
    /// is read once for a pick that handed out a completion.
    fn pick_completions(&mut self, sink: &mut CompletionSink<'_>) {
        let room = sink.remaining();
        let mut picked = std::mem::take(&mut self.picked);
        picked.clear();
        picked.reserve(room);
        let unwound = std::panic::catch_unwind(std::panic::AssertUnwindSafe(|| {
            self.disk
                .pick_completions(&mut CompletionSink::new(&mut picked, room));
        }));
        for completion in &picked {
            let pushed = sink.push(*completion);
            debug_assert!(pushed.is_ok(), "the sink holds room for each pick");
        }
        let now_us = (!picked.is_empty()).then(|| (self.clock)()).flatten();
        for completion in picked.drain(..) {
            self.ended(completion.token, now_us);
        }
        self.picked = picked;
        if let Err(payload) = unwound {
            std::panic::resume_unwind(payload);
        }
        self.counts.reports.set((self.reports)(&mut self.disk));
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

    fn lost(&self) -> bool {
        self.disk.lost()
    }

    fn attach_facts(&self) -> Option<&AttachFacts> {
        self.disk.attach_facts()
    }
}

/// What the record of a tenure that was given `late` states of its late terminals: the timeout they are counted
/// against, the writes, the reads and the commands of other kinds that ended later than it, the driver's own
/// count of timeout reports, and whether the serving window closed since the start.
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
