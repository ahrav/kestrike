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

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) enum Run {
    One,
    /// Microseconds from the submission of the Report before the first delayed one to the end of the run.
    Until(u64),
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) struct Plan {
    from: u64,
    each_us: u64,
    run: Run,
}

impl Plan {
    pub(crate) fn new(from: u64, each_us: u64, run: Run) -> Result<Self, String> {
        if from < 2 {
            return Err(format!(
                "the first held Report is numbered {from}, below 2: a run's end counts from the Report ahead of it"
            ));
        }
        if each_us == 0 || run == Run::Until(0) {
            return Err("a length of zero holds no completion".to_owned());
        }
        Ok(Self { from, each_us, run })
    }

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

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) struct Line {
    pub(crate) number: u64,
    pub(crate) submitted_us: Option<u64>,
    pub(crate) release_us: Option<u64>,
    /// A reading behind the inner driver's pick that gave the completion.
    pub(crate) ended_us: Option<u64>,
    /// A reading behind the last push of the pick that gave the caller the completion.
    pub(crate) handed_us: Option<u64>,
    /// Delivery sets `handed` to `true` even when a clock read that fails or unwinds leaves `handed_us` as `None`.
    pub(crate) handed: bool,
}

pub(crate) type Clock = Box<dyn Fn() -> Option<u64>>;

/// The shortest stretch between two completion picks that [`Reports::away`] lists.
const AWAY_US: u64 = 5_000;

pub(crate) struct Reports {
    plan: Plan,
    clock: Clock,
    lines: Vec<Line>,
    /// Submission time of the Report before the first delayed one.
    base: Option<u64>,
    armed: Option<Arc<AtomicBool>>,
    ahead: Option<u64>,
    picked_us: Option<u64>,
    away: Vec<(u64, u64)>,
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
            picked_us: None,
            away: Vec::new(),
        }
    }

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

    fn picks(&mut self) {
        let Some(now) = (self.clock)() else {
            return;
        };
        let before = self.picked_us.replace(now);
        self.away.extend(
            before
                .map(|from| (from, now))
                .filter(|(from, now)| now.saturating_sub(*from) >= AWAY_US),
        );
    }

    /// The stretches of [`AWAY_US`] or more between two completion picks, as the clock's readings at both picks.
    pub(crate) fn away(&self) -> &[(u64, u64)] {
        &self.away
    }
}

/// Token, index into [`Reports::lines`], and release time.
type Pending = (CommandToken, usize, Option<u64>);

pub(crate) struct Late<D> {
    disk: D,
    reports: Rc<RefCell<Reports>>,
    pending: Vec<Pending>,
    /// Completion, release time, and index into [`Reports::lines`].
    held: VecDeque<(Completion, u64, usize)>,
    fresh: Vec<Completion>,
    /// Indices into [`Reports::lines`] of the Reports that the standing pick pushed and has yet to date.
    pushed: Vec<usize>,
}

impl<D: Disk> Late<D> {
    pub(crate) fn new(disk: D, reports: Rc<RefCell<Reports>>) -> Self {
        Self {
            disk,
            reports,
            pending: Vec::new(),
            held: VecDeque::new(),
            fresh: Vec::new(),
            pushed: Vec::new(),
        }
    }

    pub(crate) fn into_inner(self) -> D {
        self.disk
    }

    /// `submitted` lists an accepted Report ahead of its reading of the clock, so one that unwinds there keeps its number
    /// and its entry. Its submission stays unread: it gets no release, and the caller gets it in the pick that takes it.
    fn submitted(&mut self, token: CommandToken) {
        let mut reports = self.reports.borrow_mut();
        let line = reports.lines.len();
        let number = line as u64 + 1;
        let counted = reports.counted(number);
        reports.lines.push(Line {
            number,
            submitted_us: None,
            release_us: None,
            ended_us: None,
            handed_us: None,
            handed: false,
        });
        self.pending.push((token, line, None));
        let submitted_us = (reports.clock)();
        if counted.is_some_and(|counted| counted + 1 == reports.plan.from) {
            reports.base = submitted_us;
        }
        let release_us = (counted.zip(submitted_us))
            .and_then(|(counted, at)| reports.plan.release(counted, at, reports.base));
        let stated = &mut reports.lines[line];
        (stated.submitted_us, stated.release_us) = (submitted_us, release_us);
        if let Some((.., release)) = self.pending.last_mut() {
            *release = release_us;
        }
    }

    fn released(&mut self, sink: &mut CompletionSink<'_>, now: Option<u64>) {
        let mut at = 0;
        while sink.remaining() > 0 && at < self.held.len() {
            let (completion, release, line) = self.held[at];
            if now.is_some_and(|now| now < release) {
                at += 1;
                continue;
            }
            self.held.remove(at);
            self.delivered(sink, completion, line);
        }
    }

    fn delivered(&mut self, sink: &mut CompletionSink<'_>, completion: Completion, line: usize) {
        let pushed = sink.push(completion);
        debug_assert!(pushed.is_ok(), "a sink with room refused a completion");
        self.reports.borrow_mut().lines[line].handed = true;
        self.pushed.push(line);
    }

    /// `picked` dates the Reports of `fresh` from `before` on, which the standing pick of the inner driver gave. A reading
    /// that unwinds leaves their times unread for good, since the next pick takes them at a later time.
    fn picked(&mut self, before: usize) {
        let line = |completion: &Completion| {
            let held = |(token, ..): &&Pending| *token == completion.token;
            self.pending.iter().find(held).map(|(_, line, _)| *line)
        };
        let lines: Vec<usize> = self.fresh[before..].iter().filter_map(line).collect();
        if lines.is_empty() {
            return;
        }
        let mut reports = self.reports.borrow_mut();
        let now = (reports.clock)();
        for line in lines {
            reports.lines[line].ended_us = now;
        }
    }

    /// `dated` dates the Reports that the standing pick pushed, behind its last push. The time of each stays unread where
    /// the reading unwinds, and where the pick unwound ahead of it.
    fn dated(&mut self) {
        let pushed = std::mem::take(&mut self.pushed);
        if pushed.is_empty() {
            return;
        }
        let mut reports = self.reports.borrow_mut();
        let now = (reports.clock)();
        for line in pushed {
            reports.lines[line].handed_us = now;
        }
    }

    /// `sorted` hands on or holds each completion of `fresh` in the driver's order. For a Report with a release it reads
    /// the clock ahead of its take of the `pending` entry, and a completion leaves `fresh` behind its push or its move to
    /// `held`. A pick that unwinds at the clock therefore keeps the Report and its entry for the next pick, and no pick
    /// hands on a completion twice.
    fn sorted(&mut self, sink: &mut CompletionSink<'_>) {
        while !self.fresh.is_empty() && sink.remaining() > 0 {
            let completion = self.fresh[0];
            let report = (self.pending.iter()).position(|(token, ..)| *token == completion.token);
            let Some(report) = report else {
                let pushed = sink.push(completion);
                debug_assert!(pushed.is_ok(), "a sink with room refused a completion");
                self.fresh.remove(0);
                continue;
            };
            let release = self.pending[report].2;
            let now = release.and_then(|_| (self.reports.borrow().clock)());
            let (_, line, _) = self.pending.swap_remove(report);
            match (release, now) {
                (Some(release), Some(now)) if now < release => {
                    self.held.push_back((completion, release, line));
                }
                _ => self.delivered(sink, completion, line),
            }
            self.fresh.remove(0);
        }
    }
}

// SAFETY: Each unsafe submission passes its arguments unchanged to `D`, so the caller's `Disk` obligations cover the
// inner call.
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
        self.pushed.clear();
        self.reports.borrow_mut().picks();
        if !self.held.is_empty() {
            let now = (self.reports.borrow().clock)();
            self.released(sink, now);
        }
        // Buffered completions get priority over the next batch from `self.disk`.
        self.sorted(sink);
        let (room, before) = (sink.remaining(), self.fresh.len());
        self.fresh.reserve(room);
        self.disk
            .pick_completions(&mut CompletionSink::new(&mut self.fresh, room));
        self.picked(before);
        self.sorted(sink);
        self.dated();
    }

    fn drained(&self) -> bool {
        self.held.is_empty() && self.fresh.is_empty() && self.disk.drained()
    }

    fn admit_medium(&mut self, gate: &Fenced) {
        self.disk.admit_medium(gate);
    }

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

    pub(crate) fn armed_by(self, flag: Arc<AtomicBool>) -> Self {
        self.reports.borrow_mut().armed = Some(flag);
        self
    }

    pub(crate) fn lines(&self) -> Vec<Line> {
        self.reports.borrow().lines().to_vec()
    }

    pub(crate) fn away(&self) -> Vec<(u64, u64)> {
        self.reports.borrow().away().to_vec()
    }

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
