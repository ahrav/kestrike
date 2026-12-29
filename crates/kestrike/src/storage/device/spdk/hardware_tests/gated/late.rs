//! [`Late`] forwards [`Disk`] calls to the inner driver and delays delivery of the Report completions its [`Plan`]
//! selects. [`Kept`] places [`Late`] inside the gated owner's driver cap.
//!
//! Invariants:
//!
//! - COMPLETION-ALONE: each submit reaches the inner driver unchanged in the call that made it, so a held Report
//!   runs on the device and returns the device's bytes. The same pick delivers each read, write and non-Report
//!   reservation completion it receives.
//! - ONCE: each completion is delivered at most once, with the inner driver's token and status.
//! - RELEASE: the first pick with room at or after a held completion's release reading delivers that completion.
//!   A pick whose clock read fails delivers every held completion.
//! - LINE: each submitted Report has one [`Line`]. The numbers count the Reports of one [`Kept`] from 1, across
//!   the drivers that [`Kept`] wraps.
//! - COUNT: the plan counts the Reports from 1. Under [`Kept::armed_by`] the count starts at the first Report
//!   submitted after the flag is set, so a plan's first Report stands a known count of Reports into a load.

use std::cell::RefCell;
use std::collections::VecDeque;
use std::rc::Rc;
use std::sync::Arc;
use std::sync::atomic::{AtomicBool, Ordering};

use super::super::cell::cap::Capped;
use super::super::cell::owner::{CellRig, Refused};
use super::owner::{Admitting, Attacher, Inside, Restarting, Stored};
use crate::bind::FreshRecords;
use crate::failover::evidence::Pair;
use crate::failover::records::Layout;
use crate::storage::{
    AttachFacts, CommandToken, Completion, CompletionSink, DeviceGeometry, DeviceRange, Disk,
    DmaRange, Fenced, LossWord, QuiesceStatus, ReportError, ReservationCommand, ReservationLimits,
    SingleReach, SubmitRefusal,
};

/// The Reports a [`Plan`] holds, counted from its first.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) enum Run {
    /// The plan's first Report.
    One,
    /// Each Report submitted before the run's end. The end is this many microseconds after the submission of the
    /// Report that precedes the plan's first.
    Until(u64),
}

/// Selects the Reports whose completions a [`Late`] holds and sets each release reading.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) struct Plan {
    from: u64,
    each_us: u64,
    run: Run,
}

impl Plan {
    /// The plan holds Reports from its count `from`. A held completion's release reading is its Report's
    /// submission plus `each_us`, capped at the run's end.
    ///
    /// # Errors
    ///
    /// Returns the broken rule: `from` is at least 2, because the run's end counts from the preceding Report's
    /// submission, and `each_us` and the run's length are positive.
    pub(crate) fn new(from: u64, each_us: u64, run: Run) -> Result<Self, String> {
        if from < 2 {
            return Err(format!("the first held Report is numbered {from}, below 2"));
        }
        if each_us == 0 || run == Run::Until(0) {
            return Err("a length of zero holds no completion".to_owned());
        }
        Ok(Self { from, each_us, run })
    }

    /// Parses `<from>,<each_us>,one` or `<from>,<each_us>,<run_us>`, each number in decimal digits.
    ///
    /// # Errors
    ///
    /// Returns the word with the two forms, or the rule of [`Plan::new`].
    pub(crate) fn parse(word: &str) -> Result<Self, String> {
        let form =
            || format!("{word:?} is no <from>,<each_us>,one and no <from>,<each_us>,<run_us>");
        let number = |part: &str| {
            let digits = !part.is_empty() && part.bytes().all(|byte| byte.is_ascii_digit());
            (digits.then(|| part.parse::<u64>().ok()).flatten()).ok_or_else(form)
        };
        let parts: Vec<&str> = word.split(',').collect();
        let &[from, each, run] = parts.as_slice() else {
            return Err(form());
        };
        let run = match run {
            "one" => Run::One,
            run => Run::Until(number(run)?),
        };
        Self::new(number(from)?, number(each)?, run)
    }

    /// The release reading of the Report the plan counts as `counted`, submitted at `submitted`; `None` for a
    /// Report the plan passes. `base` is the submission reading of the Report that precedes the plan's first.
    fn release(&self, counted: u64, submitted: u64, base: Option<u64>) -> Option<u64> {
        let each = submitted.saturating_add(self.each_us);
        match self.run {
            Run::One => (counted == self.from).then_some(each),
            Run::Until(run_us) => {
                let end = base?.saturating_add(run_us);
                (counted >= self.from && submitted < end).then_some(each.min(end))
            }
        }
    }
}

/// One submitted Report. Each reading is in microseconds of the wrapper's clock.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) struct Line {
    pub(crate) number: u64,
    /// `None` when the clock read failed at the submit; the plan passes that Report.
    pub(crate) submitted_us: Option<u64>,
    /// The plan's release reading, `None` for a Report the plan passes.
    pub(crate) release_us: Option<u64>,
    /// The reading of the pick that received the completion from the inner driver.
    pub(crate) ended_us: Option<u64>,
    /// The reading of the pick that delivered the completion to the caller.
    pub(crate) handed_us: Option<u64>,
    /// Whether the caller received the completion.
    pub(crate) handed: bool,
}

/// Returns microseconds, or `None` for a failed read.
pub(crate) type Clock = Box<dyn Fn() -> Option<u64>>;

/// The plan, clock and lines that the drivers of one [`Kept`] share.
pub(crate) struct Reports {
    plan: Plan,
    clock: Clock,
    lines: Vec<Line>,
    /// The submission reading of the Report that precedes the plan's first.
    base: Option<u64>,
    /// The flag of [`Kept::armed_by`].
    armed: Option<Arc<AtomicBool>>,
    /// The Reports submitted before the plan's count started, once it has.
    ahead: Option<u64>,
}

impl Reports {
    pub(crate) fn new(plan: Plan, clock: Clock) -> Self {
        Self {
            plan,
            clock,
            lines: Vec::new(),
            base: None,
            armed: None,
            ahead: None,
        }
    }

    /// The plan's count of the Report numbered `number` at its submit; `None` ahead of the count's start.
    fn counted(&mut self, number: u64) -> Option<u64> {
        let Some(armed) = &self.armed else {
            return Some(number);
        };
        if self.ahead.is_none() && armed.load(Ordering::Acquire) {
            self.ahead = Some(number - 1);
        }
        self.ahead.map(|ahead| number - ahead)
    }

    pub(crate) fn lines(&self) -> &[Line] {
        &self.lines
    }
}

/// A Report with the inner driver: its token, its line's index and its release reading.
type Pending = (CommandToken, usize, Option<u64>);

pub(crate) struct Late<D> {
    disk: D,
    reports: Rc<RefCell<Reports>>,
    pending: Vec<Pending>,
    /// Held completions with their release readings and line indexes, in the order the inner driver gave them.
    held: VecDeque<(Completion, u64, usize)>,
    /// What the inner driver's last pick pushed, ahead of its sorting into the caller's sink and `held`.
    fresh: Vec<Completion>,
}

impl<D: Disk> Late<D> {
    pub(crate) fn new(disk: D, reports: Rc<RefCell<Reports>>) -> Self {
        Self {
            disk,
            reports,
            pending: Vec::new(),
            held: VecDeque::new(),
            fresh: Vec::new(),
        }
    }

    pub(crate) fn into_inner(self) -> D {
        self.disk
    }

    /// Adds the line of a Report the inner driver accepted under `token`.
    fn submitted(&mut self, token: CommandToken) {
        let mut reports = self.reports.borrow_mut();
        let number = reports.lines.len() as u64 + 1;
        let submitted_us = (reports.clock)();
        let counted = reports.counted(number);
        if counted.is_some_and(|counted| counted + 1 == reports.plan.from) {
            reports.base = submitted_us;
        }
        let release_us = (counted.zip(submitted_us))
            .and_then(|(counted, at)| reports.plan.release(counted, at, reports.base));
        reports.lines.push(Line {
            number,
            submitted_us,
            release_us,
            ended_us: None,
            handed_us: None,
            handed: false,
        });
        self.pending
            .push((token, reports.lines.len() - 1, release_us));
    }

    /// Delivers each held completion whose release reading `now` reached, and every one where `now` is `None`,
    /// while `sink` has room.
    fn released(&mut self, sink: &mut CompletionSink<'_>, now: Option<u64>) {
        let mut at = 0;
        while sink.remaining() > 0 && at < self.held.len() {
            let (completion, release, line) = self.held[at];
            if now.is_some_and(|now| now < release) {
                at += 1;
                continue;
            }
            self.held.remove(at);
            self.delivered(sink, completion, line, now);
        }
    }

    fn delivered(
        &mut self,
        sink: &mut CompletionSink<'_>,
        completion: Completion,
        line: usize,
        now: Option<u64>,
    ) {
        // A sink's remaining room never passes its vector's spare capacity, so a sink with room takes the push.
        let pushed = sink.push(completion);
        debug_assert!(pushed.is_ok(), "a sink with room refused a completion");
        let line = &mut self.reports.borrow_mut().lines[line];
        (line.handed_us, line.handed) = (now, true);
    }

    /// Sorts `fresh` while `sink` has room: a Report's completion ahead of its release reading joins `held`, and
    /// every other completion goes to `sink`.
    fn sorted(&mut self, sink: &mut CompletionSink<'_>, now: &mut dyn FnMut() -> Option<u64>) {
        let mut taken = 0;
        while taken < self.fresh.len() && sink.remaining() > 0 {
            let completion = self.fresh[taken];
            taken += 1;
            let report = (self.pending.iter()).position(|(token, ..)| *token == completion.token);
            let Some(report) = report else {
                let pushed = sink.push(completion);
                debug_assert!(pushed.is_ok(), "a sink with room refused a completion");
                continue;
            };
            let (_, line, release) = self.pending.swap_remove(report);
            let now = now();
            self.reports.borrow_mut().lines[line].ended_us = now;
            match (release, now) {
                (Some(release), Some(now)) if now < release => {
                    self.held.push_back((completion, release, line));
                }
                _ => self.delivered(sink, completion, line, now),
            }
        }
        self.fresh.drain(..taken);
    }
}

// SAFETY: `Late<D>` passes each unsafe submission's arguments unchanged to `D`, so the caller's `Disk` obligations
// cover the inner call.
unsafe impl<D: Disk> Disk for Late<D> {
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

    unsafe fn submit_write_list(
        &mut self,
        token: CommandToken,
        device: DeviceRange,
        pieces: &[DmaRange],
    ) -> Result<(), SubmitRefusal> {
        // SAFETY: The caller must satisfy the inner driver's `submit_write_list` preconditions for the unchanged `token`, `device`, and `pieces`.
        unsafe { self.disk.submit_write_list(token, device, pieces) }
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
        if command.is_report() && submitted.is_ok() {
            self.submitted(token);
        }
        submitted
    }

    fn pick_completions(&mut self, sink: &mut CompletionSink<'_>) {
        let clock = Rc::clone(&self.reports);
        let mut read = None;
        let mut now = move || *read.get_or_insert_with(|| (clock.borrow().clock)());
        if !self.held.is_empty() {
            let now = now();
            self.released(sink, now);
        }
        // What an earlier pick left in `fresh` goes first, so the inner driver's order holds across picks.
        self.sorted(sink, &mut now);
        let room = sink.remaining();
        self.fresh.reserve(room);
        self.disk
            .pick_completions(&mut CompletionSink::new(&mut self.fresh, room));
        self.sorted(sink, &mut now);
    }

    fn drained(&self) -> bool {
        self.held.is_empty() && self.fresh.is_empty() && self.disk.drained()
    }

    fn admit_medium(&mut self, gate: &Fenced) {
        self.disk.admit_medium(gate);
    }

    /// A proven stop ends every command, so the wrapper drops the completions it holds for delivery.
    fn quiesce(&mut self) -> QuiesceStatus {
        let status = self.disk.quiesce();
        if status == QuiesceStatus::Stopped {
            self.held.clear();
            self.fresh.clear();
            self.pending.clear();
        }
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

/// An adapter of the gated owner. It hands the cache each driver of its inner adapter with [`Late`] inside the
/// cap, and gives the inner adapter that driver back, capped as it came, ahead of the rig's stop.
pub(crate) struct Kept<W> {
    inner: W,
    reports: Rc<RefCell<Reports>>,
}

impl<W> Kept<W> {
    pub(crate) fn new(inner: W, plan: Plan, clock: Clock) -> Self {
        Self {
            inner,
            reports: Rc::new(RefCell::new(Reports::new(plan, clock))),
        }
    }

    /// Starts the plan's count at the first Report submitted after `flag` is set.
    pub(crate) fn armed_by(self, flag: Arc<AtomicBool>) -> Self {
        self.reports.borrow_mut().armed = Some(flag);
        self
    }

    /// The lines of the Reports submitted so far, in submission order.
    pub(crate) fn lines(&self) -> Vec<Line> {
        self.reports.borrow().lines().to_vec()
    }

    /// The reports this adapter's drivers share, for a caller that hands the adapter to a tenure by value.
    pub(crate) fn reports(&self) -> Rc<RefCell<Reports>> {
        Rc::clone(&self.reports)
    }

    pub(crate) fn into_inner(self) -> W {
        self.inner
    }
}

fn recapped<D: Disk>(disk: D, bytes: u64) -> Capped<D> {
    Capped::new(disk, bytes).unwrap_or_else(|_| panic!("the cap of a capped disk"))
}

impl<'a, R: CellRig<'a>, W: Inside<'a, R>> Inside<'a, R> for Kept<W> {
    type Inner = Late<W::Inner>;

    fn limits(&self) -> ReservationLimits {
        self.inner.limits()
    }

    fn issued(&self, rig: &R, caller: Pair) -> Pair {
        self.inner.issued(rig, caller)
    }

    fn gated(&mut self, rig: &mut R) -> Result<R::Disk, Refused> {
        self.inner.gated(rig)
    }

    fn fresh(
        &mut self,
        rig: &mut R,
        local: &FreshRecords<'_>,
        admitted: Admitting,
        storage: &Stored,
    ) -> Result<(R::Disk, Attacher), Refused> {
        self.inner.fresh(rig, local, admitted, storage)
    }

    fn restart(
        &mut self,
        rig: &mut R,
        local: &FreshRecords<'_>,
        held: Restarting<'_>,
        storage: &Stored,
    ) -> Result<(R::Disk, Attacher), Refused> {
        self.inner.restart(rig, local, held, storage)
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
        recapped(
            Late::new(capped.into_inner(), Rc::clone(&self.reports)),
            bytes,
        )
    }

    fn unwrap(&mut self, disk: Capped<Self::Inner>) -> R::Disk {
        let bytes = disk.geometry().capacity;
        let inner = recapped(disk.into_inner().into_inner(), bytes);
        self.inner.unwrap(inner)
    }

    fn single<'s>(
        &self,
        rig: &R,
        local: &FreshRecords<'s>,
    ) -> Result<Option<crate::host::incarnation::Single<'s>>, String> {
        self.inner.single(rig, local)
    }

    fn laid(&mut self, layout: &Layout) {
        self.inner.laid(layout);
    }
}
