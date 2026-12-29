use std::cell::RefCell;
use std::num::NonZeroUsize;
use std::path::{Path, PathBuf};

use super::cell::binding::{OwnerTurn, label};
use super::cell::clocked::{Clocked, Clocks};
use super::cell::ops::{
    Compared, Drained, Local, Op, Outcome, Pool, STAGED_LIMIT, Written, overstaged,
};
use super::cell::owner::{
    Attach, CellRig, Cut, OpenRecord, Opened, Storages, Tenure, Turn, clean_stop, idle, open, stop,
    warm_reads_peak, zero, zero_held,
};
use super::cell::phases::{
    self, Busy, End, Journals, Plan, REFILL_OPENS, SERVE_OPENS, Step, Stretch, released, rows_most,
    spent,
};
use super::cell::samples::{Samples, unwritten};
use super::cell::sim::Sim;
use super::cell::timed::{Bounds, Ends, Mode, Row, Sample, Turns, forward, placed};
use super::file::{Figures, Lines, Phased};
use super::input::{Fills, Member};
use super::ops::{Counted, Ended, Kept, Tally, Word, taken};
use super::plan::{marked, planned};
use super::rig::{Budgeted, Composed, Opening};
use super::tape::Taped;
use crate::storage::Storage;
use crate::storage::test_platform::TestPlatform;

const SECOND_US: u64 = 1_000_000;
const UNOBSERVED: &str = "open: no attach reading";

pub(super) struct Given<'g> {
    pub(super) plan: &'g Plan,
    pub(super) tape: &'g Taped,
    /// The planned owner's turn the run takes, or `None` for the cell's.
    pub(super) turn: Option<OwnerTurn>,
    pub(super) member: Option<Member>,
    pub(super) fills: Fills,
    pub(super) end: End,
    pub(super) pool: Option<&'g Pool>,
    pub(super) clocks: Option<&'g Clocks>,
}

pub(super) struct Ran {
    pub(super) cell: phases::Ran,
    pub(super) composed: Option<String>,
    pub(super) settings: Option<serde_json::Value>,
    pub(super) commands: Vec<(&'static str, [u64; 2])>,
    /// Each entry counts `Word::Get` samples with `sample.key < plan.population` and `Outcome::Miss` for one `Mode::Open` phase with `lines` present.
    pub(super) missed: Vec<(&'static str, u64)>,
    /// The record's `full.population` of a run under the planned turn, `None` under the cell's.
    pub(super) population: Option<serde_json::Value>,
}

pub(super) trait Bench<'a> {
    fn admits(&self, dir: &Path) -> Result<PathBuf, Cut> {
        Ok(dir.to_owned())
    }

    fn held(&self) -> Option<PathBuf> {
        None
    }

    fn over<C: FnMut() -> Option<u64>>(
        &mut self,
        run: &mut Runner<'_, C>,
        stretch: Stretch,
    ) -> Result<(), Cut>;

    fn draw(&mut self, opens: usize) -> Result<(), Cut>;
}

impl<'a> Bench<'a> for Sim<'a> {
    fn over<C: FnMut() -> Option<u64>>(
        &mut self,
        run: &mut Runner<'_, C>,
        stretch: Stretch,
    ) -> Result<(), Cut> {
        run.stretch(self, stretch)
    }

    fn draw(&mut self, _: usize) -> Result<(), Cut> {
        Ok(())
    }
}

pub(super) struct Runner<'r, C> {
    dir: PathBuf,
    held: bool,
    plan: &'r Plan,
    tape: &'r Taped,
    turn: Option<OwnerTurn>,
    member: Option<Member>,
    within: Option<Member>,
    slots: NonZeroUsize,
    apart: Option<[NonZeroUsize; 2]>,
    clock: C,
    samples: Samples,
    lines: Option<Lines>,
    opens: Vec<OpenRecord>,
    peaks: Vec<Option<u32>>,
    drained: Vec<(&'static str, Drained)>,
    written: Vec<(&'static str, Written)>,
    busy: Vec<(&'static str, Busy)>,
    fills: Fills,
    end: End,
    pool: Option<&'r Pool>,
    step: Option<&'r mut Step>,
    fresh: u64,
    settings: Option<serde_json::Value>,
    commands: Vec<(&'static str, [u64; 2])>,
    missed: Vec<(&'static str, u64)>,
    clocks: Option<&'r Clocks>,
    /// The keys the tape means held on the device since its last zeroing, which the planned turn's loops count their unmeant misses against.
    kept: Kept,
    journals: Journals,
    laid: Option<Laid>,
    /// Whether the device still holds what `fills-back` laid: from the phase's end to the next zeroing.
    laying: bool,
    /// The evictions of the load, the first phase of the first tenure.
    load_evicted: Option<u64>,
    /// Each phase's unmeant misses under the planned turn, in execution order.
    unmeant: Vec<(&'static str, u64)>,
}

/// What the record states of the order that `fills-back` laid the population in.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(super) struct Laid {
    /// The keys of the population that no row behind the phase names.
    pub(super) unnamed: u64,
    /// The evictions of the phases behind it on the same device.
    pub(super) evicted: u64,
}

impl Laid {
    /// The record's word for the order: `held` where the keys that no later row names are more than the evictions behind the phase, and `could not hold` at equal counts and below.
    pub(super) fn holds(self) -> &'static str {
        match self.unnamed > self.evicted {
            true => "held",
            false => "could not hold",
        }
    }
}

/// The record's word for the order of `fills-back`.
pub(super) const LAID_ORDER: &str = "by the tape's last use";

#[derive(Clone, Copy)]
struct Span {
    phase: &'static str,
    cap_us: Option<u64>,
    filling: bool,
    fresh: Option<[u64; 2]>,
}

impl Span {
    fn of(phase: &'static str) -> Self {
        Self {
            phase,
            cap_us: None,
            filling: false,
            fresh: None,
        }
    }
}

struct Looped {
    ran: Result<(u64, Turns), Cut>,
    cpu: [Option<u64>; 2],
    drained: Drained,
    written: Written,
    compared: Option<Compared>,
    counts: Option<(Tally, u64)>,
    reads: u64,
    fill_bytes: u64,
    missed: u64,
}

fn reading(clock: &mut (impl FnMut() -> Option<u64> + ?Sized), limit_us: u64) -> Result<u64, Cut> {
    match clock() {
        None => Err(Cut::new("clock")),
        Some(at) if at >= limit_us => Err(Cut::new("limit")),
        Some(at) => Ok(at),
    }
}

fn after(from: u64, seconds: u64) -> Result<u64, Cut> {
    (seconds.checked_mul(SECOND_US))
        .and_then(|span| from.checked_add(span))
        .ok_or_else(|| Cut::new("a span past the clock"))
}

fn processor() -> [Option<u64>; 2] {
    let clocks = [
        libc::CLOCK_PROCESS_CPUTIME_ID,
        libc::CLOCK_THREAD_CPUTIME_ID,
    ];
    clocks.map(crate::storage::os::clock_ticks)
}

fn hits_reported_at_done(phase: &str, drained: Drained) -> Result<(), Cut> {
    match drained.hit {
        0 => Ok(()),
        hits => Err(Cut::new(format!(
            "{phase}: {hits} of its hits reported from the draining state"
        ))),
    }
}

fn compared(tape: &Taped, plan: &Plan, key: u64) -> Option<u64> {
    let row = tape.load().get(usize::try_from(key).ok()?)?;
    let class = plan.shape.classes.get(row.request.class)?;
    u64::try_from(class.staged()).ok()
}

fn halt<'a, R: CellRig<'a>>(rig: &mut R, tenure: Tenure<'_, 'a, R::Disk>, cut: Cut) -> Cut {
    cut.behind(stop(rig, tenure))
}

fn live<'s, 'a, R: CellRig<'a>, T>(
    rig: &mut R,
    tenure: Tenure<'s, 'a, R::Disk>,
    read: Result<T, Cut>,
) -> Result<(Tenure<'s, 'a, R::Disk>, T), Cut> {
    match read {
        Ok(read) => Ok((tenure, read)),
        Err(cut) => Err(halt(rig, tenure, cut)),
    }
}

fn admitting<'c>(
    clock: &'c mut impl FnMut() -> Option<u64>,
    limit_us: u64,
) -> impl FnMut() -> Result<(), Cut> + 'c {
    move || reading(clock, limit_us).map(|_| ())
}

struct Gate<'g, C> {
    clock: &'g mut C,
    limit_us: u64,
    samples: &'g mut Samples,
    commanded: Option<(&'static str, u64)>,
    command: Option<Result<u64, Cut>>,
    warm_s: Option<u64>,
}

impl<C: FnMut() -> Option<u64>> Attach for Gate<'_, C> {
    fn admit(&mut self) -> Result<(), Cut> {
        match &self.command {
            Some(Err(cut)) => Err(cut.clone()),
            _ => reading(self.clock, self.limit_us).map(|_| ()),
        }
    }

    fn observe(&mut self) {
        if self.command.is_some() {
            return;
        }
        let read = reading(self.clock, self.limit_us).and_then(|at| {
            if let Some((phase, begin_us)) = self.commanded {
                self.samples.begin(phase, begin_us, Some(at))?;
            }
            Ok(at)
        });
        self.command = Some(read);
    }

    fn turn(&mut self) -> Turn {
        let Some(span_s) = self.warm_s else {
            return Turn::Patience;
        };
        let until = match &self.command {
            Some(Ok(command_us)) => after(*command_us, span_s),
            Some(Err(cut)) => Err(cut.clone()),
            None => Err(Cut::new(UNOBSERVED)),
        };
        let within = until.and_then(|until| Ok(reading(self.clock, self.limit_us)? < until));
        match within {
            Ok(true) => Turn::Taken,
            Ok(false) => Turn::Over,
            Err(cut) => Turn::Cut(cut),
        }
    }
}

/// `past` returns the first fill key beyond the plan's keys and the keys that open rows name. An open row that names `u64::MAX` yields `u64::MAX`.
pub(super) fn past(plan: &Plan, tape: &Taped) -> u64 {
    let named = (tape.open().iter()).map(|row| row.request.key.saturating_add(1));
    plan.shape.keys.max(named.max().unwrap_or(0))
}

fn fits(plan: &Plan, tape: &Taped) -> bool {
    let spans = plan.steady_s.max(plan.restart_span_s);
    let (load, open, saturation) = (tape.load(), tape.open(), tape.saturation());
    let classed = (load.iter().chain(open).chain(saturation))
        .all(|row| row.request.class < plan.shape.classes.len());
    let loaded = |row: &Row| {
        let load = usize::try_from(row.request.key)
            .ok()
            .and_then(|key| load.get(key));
        load.is_some_and(|load| load.request.class == row.request.class)
    };
    let mut misses = 0u64;
    let keyed = open.iter().enumerate().all(|(at, row)| {
        if row.request.key < plan.population {
            return loaded(row);
        }
        let next = plan.population.checked_add(misses) == Some(row.request.key);
        misses += 1;
        next && tape.got(at)
    });
    plan.population > 0
        && tape.rate() == plan.rate
        && plan.rate.checked_mul(spans) == Some(open.len() as u64)
        && load.len() as u64 == plan.population
        && classed
        && keyed
        && saturation.iter().all(loaded)
}

impl<C: FnMut() -> Option<u64>> Runner<'_, C> {
    /// `places` returns the operations a phase's loop keeps in flight: the workload's concurrency, and for a phase of fills alone under the planned turn at most the plan's PUTs (PUTS).
    fn places(&self, fills: bool) -> NonZeroUsize {
        let puts = self.turn.filter(|_| fills).map(|turn| turn.puts as usize);
        let held = puts.and_then(NonZeroUsize::new);
        held.map_or(self.slots, |puts| puts.min(self.slots))
    }

    fn now(&mut self) -> Result<u64, Cut> {
        reading(&mut self.clock, self.plan.limit_us)
    }

    /// When `step` is `Some`, `waited` calls `turn` between release checks at `word` until release or a cut. When `step` is `None`, `waited` returns `Ok(())` immediately.
    fn waited(&mut self, word: &str, turn: &mut dyn FnMut()) -> Result<(), Cut> {
        let Some(step) = self.step.as_deref_mut() else {
            return Ok(());
        };
        let clock: (&mut dyn FnMut() -> Option<u64>, u64) = (&mut self.clock, self.plan.limit_us);
        released(step, word, clock, turn).map(drop)
    }

    /// When `step` is `Some`, `stepped` calls `idle` on the open tenure's volume between release checks at `word`.
    fn stepped<'s, 'a, R: CellRig<'a>>(
        &mut self,
        rig: &mut R,
        mut tenure: Tenure<'s, 'a, R::Disk>,
        word: &str,
    ) -> Result<Tenure<'s, 'a, R::Disk>, Cut> {
        if self.step.is_none() {
            return Ok(tenure);
        }
        let (volume, _) = tenure.parts();
        let mut out = Vec::with_capacity(super::cell::binding::events(volume));
        let waited = self.waited(word, &mut || idle(rig, volume, &mut out));
        live(rig, tenure, waited).map(|(tenure, ())| tenure)
    }

    fn open<'s, 'a, R: CellRig<'a> + Opening>(
        &mut self,
        rig: &mut R,
        storages: &'s Storages,
        commanded: Option<(&'static str, u64)>,
        warm_s: Option<u64>,
    ) -> Result<(Tenure<'s, 'a, R::Disk>, u64), Cut> {
        rig.opening(warm_s.is_some());
        if let Some((phase, _)) = commanded {
            let rows = rows_most(phase, self.plan, self.tape.load().len());
            self.samples.roomed(rows);
        }
        let mut gate = Gate {
            clock: &mut self.clock,
            limit_us: self.plan.limit_us,
            samples: &mut self.samples,
            commanded,
            command: None,
            warm_s,
        };
        let (record, tenure) = open(rig, &self.dir, &self.plan.shape, storages, &mut gate);
        let command = gate.command;
        let refused = match &record.reason {
            Some(reason) => format!("open refused {} {reason}", record.reason_code),
            None => format!("open {} {}", record.open.word(), record.reason_code),
        };
        let cut = record.cut.clone();
        let unproven = record.unproven;
        let stopped = (record.stop.as_deref()).map_or(Ok(()), |stop| Err(Cut::new(stop)));
        if let Some(clocks) = self.clocks {
            let records = tenure
                .as_ref()
                .map(|_| rig.records().map(|records| &*records));
            clocks.noted(records.map(label));
        }
        self.peaks.push(warm_reads_peak(&record, tenure.as_ref()));
        self.opens.push(record);
        match (tenure, command) {
            (Some(tenure), Some(Ok(command_us))) => Ok((tenure, command_us)),
            (Some(tenure), Some(Err(cut))) => Err(halt(rig, tenure, cut)),
            (Some(tenure), None) => Err(halt(rig, tenure, Cut::new(UNOBSERVED))),
            (None, command) => {
                let observed = command.and_then(|read| read.err());
                let mut cut = cut.or(observed).unwrap_or_else(|| Cut::new(refused));
                cut.unproven |= unproven;
                Err(cut.behind(stopped))
            }
        }
    }

    fn begin<'s, 'a, R: CellRig<'a>>(
        &mut self,
        rig: &mut R,
        tenure: Tenure<'s, 'a, R::Disk>,
        phase: &'static str,
    ) -> Result<(Tenure<'s, 'a, R::Disk>, u64), Cut> {
        let rows = rows_most(phase, self.plan, self.tape.load().len());
        self.samples.roomed(rows);
        let begun = self.now().and_then(|begin_us| {
            self.samples.begin(phase, begin_us, None)?;
            Ok(begin_us)
        });
        live(rig, tenure, begun)
    }

    fn looped<'a, R: CellRig<'a>>(
        &mut self,
        mut local: Local<'_, '_, 'a, R>,
        storage: &Storage<TestPlatform>,
        (rows, mode): (&[Row], Mode),
        (bounds, fresh): (Bounds, Option<[u64; 2]>),
    ) -> Looped {
        let (classes, turn) = (self.plan.shape.classes.as_slice(), self.turn);
        let bounds = (bounds, self.apart);
        let clock = RefCell::new(&mut self.clock);
        let mut turn_clock = || {
            let mut held = clock.borrow_mut();
            (*held)()
        };
        let (samples, kept) = (&mut self.samples, &mut self.kept);
        let Some(lines) = self.lines.as_mut() else {
            let tape = (rows, classes);
            let mut take = |sample: Sample| samples.take(sample);
            let ahead = processor();
            let ran = placed(&mut local, &mut turn_clock, tape, mode, bounds, &mut take);
            return Looped {
                ran,
                cpu: spent(ahead, processor()),
                drained: local.drained(),
                written: local.written(),
                compared: local.pool.map(|_| local.compared()),
                counts: None,
                reads: 0,
                fill_bytes: 0,
                missed: 0,
            };
        };
        let ended = Ended::default();
        let mut call_clock = || {
            let mut held = clock.borrow_mut();
            (*held)()
        };
        let retry = bounds.0.filling || fresh.is_some();
        let of = (storage, classes, bounds.0.cut_us);
        let Some(ops) = Counted::over(local, of, &mut call_clock, &ended, retry) else {
            return Looped {
                ran: Err(Cut::new("reader")),
                cpu: [None; 2],
                drained: Drained::default(),
                written: Written::default(),
                compared: None,
                counts: None,
                reads: 0,
                fill_bytes: 0,
                missed: 0,
            };
        };
        let ops = match turn {
            Some(_) => ops.under(turn).keeping(kept),
            None => ops,
        };
        let mut ops = match fresh {
            Some([_, until_us]) => ops.waiting_until(until_us),
            None => ops,
        };
        let (population, missed) = (self.plan.population, std::cell::Cell::new(0u64));
        let mut take = |sample: Sample| {
            let word = taken(&ended, sample.op, sample.key);
            let loaded = word == Some(Word::Get) && sample.key < population;
            if loaded && sample.outcome == Outcome::Miss {
                missed.set(missed.get().saturating_add(1));
            }
            match word {
                Some(Word::Fill) if fresh.is_some() => match sample.outcome {
                    Outcome::Acked | Outcome::Refused => Ok(()),
                    other => Err(Cut::new(format!(
                        "{}: fill of key {} {}",
                        bounds.0.phase,
                        sample.key,
                        other.word()
                    ))),
                },
                Some(Word::Get | Word::Fill) => samples.take(sample),
                Some(word) => lines.row(word, &sample),
                None => Err(Cut::new("composed: a sample of no operation handed on")),
            }
        };
        let tape = (rows, classes);
        let ahead = processor();
        let ran = placed(&mut ops, &mut turn_clock, tape, mode, bounds, &mut take);
        Looped {
            ran: match ops.unread() {
                true => Err(Cut::new("clock")),
                false => ran,
            },
            cpu: spent(ahead, processor()),
            drained: ops.ops.drained(),
            written: ops.ops.written(),
            compared: ops.ops.pool.map(|_| ops.ops.compared()),
            counts: Some((ops.tally.clone(), ops.evicted())),
            reads: ops.reads(),
            fill_bytes: ops.fill_bytes,
            missed: missed.get(),
        }
    }

    fn timed<'s, 'a, R: CellRig<'a>>(
        &mut self,
        rig: &mut R,
        mut tenure: Tenure<'s, 'a, R::Disk>,
        (rows, mode): (&[Row], Mode),
        span: Span,
    ) -> Result<Tenure<'s, 'a, R::Disk>, Cut> {
        let (plan, tape) = (self.plan, self.tape);
        let storage = tenure.volume().storage();
        let open = self.opens.len().saturating_sub(1);
        let (cut_us, cut) = match span.cap_us {
            Some(cap_us) if cap_us < plan.limit_us => (cap_us, "refill-cap"),
            _ => (plan.limit_us, "limit"),
        };
        let bounds = Bounds {
            concurrency: self.places(matches!(mode, Mode::Closed | Mode::Fresh { .. })),
            cut_us,
            cut,
            phase: span.phase,
            filling: span.filling,
            ends: Ends::AtPoll,
        };
        let seed = tape.header().seed;
        let Some(mut local) = Local::new(rig, &mut tenure, seed, &plan.shape.classes) else {
            return Err(halt(rig, tenure, Cut::new("reader")));
        };
        local.pool = self.pool;
        let mut journals = std::mem::take(&mut self.journals);
        local.journal = journals.open.as_mut();
        local.again = self.lines.is_none() && mode == Mode::Closed;
        local.timed = span.phase == "saturation";
        let looped = self.looped(local, storage, (rows, mode), (bounds, span.fresh));
        if let Some(arrival) = self.pool.and_then(|pool| pool.arrival.as_ref()) {
            arrival.closed(span.phase);
        }
        journals.read(span.phase, storage);
        self.journals = journals;
        let Looped {
            ran,
            cpu: [cpu_ns, owner_cpu_ns],
            drained,
            written,
            compared: counted,
            counts,
            reads,
            fill_bytes,
            missed,
        } = looped;
        self.commands.push((span.phase, [reads, written.commands]));
        if self.lines.is_some() && matches!(mode, Mode::Open { .. }) {
            self.missed.push((span.phase, missed));
        }
        if span.fresh.is_none() {
            self.drained.push((span.phase, drained));
            self.written.push((span.phase, written));
        }
        let samples = &mut self.samples;
        let mut elapsed_us = None;
        let ended = match (ran, span.fresh) {
            (Ok((end_us, _)), Some([begin_us, _])) => {
                elapsed_us = Some(end_us.saturating_sub(begin_us));
                let issued = counts.as_ref().map_or(0, |(tally, _)| tally.issued[1]);
                if let Mode::Fresh { .. } = mode {
                    self.fresh = self.fresh.saturating_add(issued);
                }
                Ok(())
            }
            (Err(cut), Some(_)) => Err(cut),
            (Ok((end_us, turns)), None) => {
                let closed = match (span.phase, counted) {
                    ("saturation", Some(counted)) => samples.end_counted(end_us, counted),
                    ("saturation", None) => {
                        samples.end_compared(end_us, &|key| compared(tape, plan, key))
                    }
                    _ => samples.end(end_us),
                };
                if let (Ok(()), Some(spanned)) = (&closed, samples.spanned(span.phase)) {
                    let busy = Busy {
                        turns,
                        span_us: spanned.end_us.saturating_sub(spanned.begin_us),
                        cpu_ns,
                        owner_cpu_ns,
                    };
                    elapsed_us = Some(busy.span_us);
                    self.busy.push((span.phase, busy));
                }
                closed.and_then(|()| hits_reported_at_done(span.phase, drained))
            }
            (Err(cut), None) => Err(unwritten(cut, samples.rows())),
        };
        let ended = match (&mut self.lines, counts) {
            (Some(lines), Some((tally, evicted))) => {
                if span.phase == "load" {
                    self.load_evicted = Some(evicted);
                }
                if let Some(laid) = self.laid.as_mut().filter(|_| self.laying) {
                    laid.evicted = laid.evicted.saturating_add(evicted);
                }
                if let Some(misses) = tally.unmeant_misses {
                    self.unmeant.push((span.phase, misses));
                }
                let phased = Phased {
                    phase: span.phase,
                    open,
                    tally,
                    evicted,
                    elapsed_us,
                    fill_bytes: span.fresh.map(|_| fill_bytes),
                };
                let lined = lines.phase(&phased);
                ended.and(lined)
            }
            _ => ended,
        };
        if let Some(clocks) = self.clocks {
            let closed = elapsed_us.is_some() && (span.fresh.is_none() || ended.is_ok());
            clocks.read(tenure.volume(), closed);
        }
        live(rig, tenure, ended).map(|(tenure, ())| tenure)
    }
}

impl<C: FnMut() -> Option<u64>> Runner<'_, C> {
    fn fitted(&mut self) -> Result<(), Cut> {
        let (plan, tape) = (self.plan, self.tape);
        let slots = match self.apart {
            Some([_, fills]) => fills.get(),
            None => self.slots.get(),
        };
        let records = (plan.shape.classes.iter()).map(|class| class.staged());
        if let Some(largest) = overstaged(slots, records) {
            return Err(Cut::new(format!(
                "staged: {slots} fills of {largest} bytes pass {STAGED_LIMIT}"
            )));
        }
        let bodiless = (plan.shape.classes.iter()).position(|class| class.body == 0);
        if let Some(class) = bodiless {
            return Err(Cut::new(format!("class {class}: a body of 0 bytes")));
        }
        let spans = [
            ("saturation_s", plan.saturation_s),
            ("restart_span_s", plan.restart_span_s),
            ("refill_cap_s", plan.refill_cap_s),
        ];
        let past = |&&(_, seconds): &&(&str, u64)| seconds.checked_mul(SECOND_US).is_none();
        if let Some((name, _)) = spans.iter().find(past) {
            return Err(Cut::new(format!("{name}: a span past the clock")));
        }
        let admitted = |row: &Row| match self.member {
            Some(member) => member.admits(row.request.op, row.request.key < plan.population),
            None => row.request.op == Op::Get,
        };
        if !fits(plan, tape) || !tape.open().iter().all(admitted) {
            return Err(Cut::new("tape"));
        }
        let shaped = |refused: String| Cut::new(format!("shape {refused}"));
        plan.shape.prefix().map_err(shaped)?;
        if let Some(member) = self.member {
            let over =
                "composition.attach_budget_bytes: the invalidation history exceeds the budget";
            let attach_budget = member.room(plan.population);
            let attach_budget = attach_budget.ok_or_else(|| Cut::new(over))?;
            self.within = Some(Member {
                attach_budget,
                ..member
            });
            let marks = (member.retired_units, member.spare_slots);
            let held = match self.turn.as_ref() {
                Some(turn) => planned(&plan.shape, false, turn, member.spare_slots)
                    .map(|(held, applied)| (held, Some(applied))),
                None => marked(&plan.shape, false, marks, None).map(|held| (held, None)),
            };
            let (held, applied) = held.map_err(shaped)?;
            let figures = Figures {
                retired_units: member.retired_units,
                reserve_units: held.config.volume().reserve_units,
                low_units: held.low_units[1],
                attach_budget: member.attach_budget,
            };
            let mut settings = serde_json::json!({
                "ends": match self.end {
                    End::Refill => "refill",
                    End::Saturation => "saturation",
                },
                "fills": self.fills.words(),
                "fills_s": self.fills.any().then_some(self.fills.seconds),
                "spare_slots": member.spare_slots,
                "min_free_slots": member.spare_slots.saturating_add(1),
                "retired_units": figures.retired_units,
                "reserve_units": figures.reserve_units,
                "low_units": figures.low_units,
                "attach_budget_bytes": figures.attach_budget,
            });
            // Under the planned turn the storage holds the plan's watermarks in the place of the member's, and the settings state both.
            if let Some(applied) = applied {
                settings["applied"] = applied;
            }
            self.settings = Some(settings);
            self.lines = Some(Lines::begun(tape.header(), &plan.run, &figures));
        }
        Ok(())
    }

    fn zeroed<'a, R: CellRig<'a>>(&mut self, rig: &mut R) -> Result<(), Cut> {
        self.now()?;
        (self.kept, self.laying) = (Kept::default(), false);
        let plan = self.plan;
        let mut admit = admitting(&mut self.clock, plan.limit_us);
        match self.held {
            true => zero_held(rig, &self.dir, &plan.shape, &mut admit),
            false => zero(rig, &self.dir, &plan.shape, &mut admit),
        }
    }

    fn served<'a, R: CellRig<'a> + Opening>(&mut self, rig: &mut R) -> Result<(), Cut> {
        let (tape, plan) = (self.tape, self.plan);
        let steady = (plan.rate * plan.steady_s) as usize;
        let whole = Span {
            filling: true,
            ..Span::of("load")
        };
        self.waited("load", &mut || {})?;
        self.now()?;
        let storages = Storages::default();
        let (tenure, _) = self.open(rig, &storages, None, None)?;
        let tenure = (self.journals).begun(rig, tenure, (plan, &mut self.clock), None)?;
        let (tenure, _) = self.begin(rig, tenure, "load")?;
        let tenure = self.timed(rig, tenure, (tape.load(), Mode::Closed), whole)?;
        let tenure = (self.journals).drained(rig, tenure, (plan, &mut self.clock))?;
        let tenure = match self.fills.load {
            true => {
                let tenure = self.stepped(rig, tenure, "fills-load")?;
                self.filled(rig, tenure, "fills-load")?
            }
            false => tenure,
        };
        let tenure = match self.fills.load && self.backed() {
            true => {
                let tenure = self.stepped(rig, tenure, "fills-back")?;
                self.returned(rig, tenure)?
            }
            false => tenure,
        };
        let tenure = (self.journals).drained(rig, tenure, (plan, &mut self.clock))?;

        let tenure = self.stepped(rig, tenure, "steady")?;
        let (tenure, begin_us) = self.begin(rig, tenure, "steady")?;
        let rows = &tape.open()[..steady];
        let open = Mode::Open {
            begin_us,
            until_us: None,
        };
        let tenure = self.timed(rig, tenure, (rows, open), Span::of("steady"))?;
        let tenure = (self.journals).drained(rig, tenure, (plan, &mut self.clock))?;

        let tenure = self.stepped(rig, tenure, "saturation")?;
        let (tenure, begin_us) = self.begin(rig, tenure, "saturation")?;
        let (tenure, until_us) = live(rig, tenure, after(begin_us, plan.saturation_s))?;
        let cycle = Mode::Cycle { until_us };
        let rows = (tape.saturation(), cycle);
        let tenure = self.timed(rig, tenure, rows, Span::of("saturation"))?;
        let tenure = (self.journals).drained(rig, tenure, (plan, &mut self.clock))?;
        let tenure = match self.fills.reads {
            true => self.filled(rig, tenure, "fills-reads")?,
            false => tenure,
        };
        let tenure = (self.journals).drained(rig, tenure, (plan, &mut self.clock))?;
        let stored = (self.journals).stopped(rig, tenure, (plan, &mut self.clock))?;
        drop(storages);
        if self.end == End::Saturation {
            return Ok(());
        }

        let begin_us = self.now()?;
        after(begin_us, plan.restart_span_s)?;
        let storages = Storages::behind(stored.clone());
        let restart = Some(("restart", begin_us));
        let span_s = Some(plan.restart_span_s);
        let (tenure, command_us) = self.open(rig, &storages, restart, span_s)?;
        let warm = (self.opens.last()).is_some_and(|open| open.open == Opened::Warm);
        let resumed = stored.as_ref().filter(|_| warm);
        let tenure = (self.journals).begun(rig, tenure, (plan, &mut self.clock), resumed)?;
        let (tenure, until) = live(rig, tenure, after(command_us, plan.restart_span_s))?;
        let replay = Mode::Open {
            begin_us: command_us,
            until_us: Some(until),
        };
        let tenure = self.timed(rig, tenure, (tape.open(), replay), Span::of("restart"))?;
        let tenure = (self.journals).drained(rig, tenure, (plan, &mut self.clock))?;
        self.journals.open = None;
        stop(rig, tenure)
    }

    fn filled<'s, 'a, R: CellRig<'a>>(
        &mut self,
        rig: &mut R,
        tenure: Tenure<'s, 'a, R::Disk>,
        phase: &'static str,
    ) -> Result<Tenure<'s, 'a, R::Disk>, Cut> {
        let spanned = self
            .now()
            .and_then(|begin_us| Ok([begin_us, after(begin_us, self.fills.seconds)?]));
        let (tenure, [begin_us, until_us]) = live(rig, tenure, spanned)?;
        let mode = Mode::Fresh {
            first: self.fresh,
            until_us,
        };
        let span = Span {
            fresh: Some([begin_us, until_us]),
            ..Span::of(phase)
        };
        self.timed(rig, tenure, (self.tape.load(), mode), span)
    }

    /// `backed` tells whether the run fills its population back behind the load's phase of fills: its turn is the plan's. Each get of `steady` that the workload means to hit then names a key of the population, since [`fits`] admits a row at or past the population only as a get of the next new key, which the workload means to miss and whose fill stays the fill of that new key.
    fn backed(&self) -> bool {
        self.turn.is_some()
    }

    /// `returned` runs the phase `fills-back`: one fill of each key of the load, closed, in the order of [`laid`](Self::laid), behind a phase of fills that evicted the load's objects. Each fill takes room that an eviction freed and a refused fill asks again to the run's limit. The evictions of each phase behind it on the same device count under [`Laid::evicted`].
    fn returned<'s, 'a, R: CellRig<'a>>(
        &mut self,
        rig: &mut R,
        tenure: Tenure<'s, 'a, R::Disk>,
    ) -> Result<Tenure<'s, 'a, R::Disk>, Cut> {
        let laid = self.laid();
        let (tenure, (rows, unnamed)) = live(rig, tenure, laid)?;
        let begun = self.now();
        let (tenure, begin_us) = live(rig, tenure, begun)?;
        let span = Span {
            fresh: Some([begin_us, self.plan.limit_us]),
            ..Span::of("fills-back")
        };
        let tenure = self.timed(rig, tenure, (&rows, Mode::Closed), span)?;
        (self.laid, self.laying) = (
            Some(Laid {
                unnamed,
                evicted: 0,
            }),
            true,
        );
        Ok(tenure)
    }

    /// `laid` returns the load's rows in the order of the tape's last use, and the count of the population's keys that no later row names. The rows behind `fills-back` are steady's, the saturation's section and, where the run restarts, the restart's. A key that none of them names comes first, in the load's order, and each other key follows by the last of those rows that names it, the earliest first. The rows of the saturation's section share one place, since the phase cycles its section to its cutoff. The policy evicts first in, first out, so the fills behind the phase evict first the keys that the tape reads no more.
    fn laid(&self) -> Result<(Vec<Row>, u64), Cut> {
        let (plan, tape) = (self.plan, self.tape);
        let (load, open) = (tape.load(), tape.open());
        let short = |_| Cut::new("fills-back: no memory for the order of its fills");
        let rows_of = |seconds: u64| {
            let rows = usize::try_from(plan.rate.saturating_mul(seconds)).unwrap_or(usize::MAX);
            &open[..rows.min(open.len())]
        };
        let steady = rows_of(plan.steady_s);
        let restart = match self.end {
            End::Refill => rows_of(plan.restart_span_s),
            End::Saturation => &[],
        };
        let mut last: Vec<usize> = Vec::new();
        last.try_reserve_exact(load.len()).map_err(short)?;
        last.resize(load.len(), 0);
        let cycled = steady.len() + 1;
        let places = (1..cycled)
            .chain(std::iter::repeat_n(cycled, tape.saturation().len()))
            .chain(cycled + 1..);
        let named = steady.iter().chain(tape.saturation()).chain(restart);
        for (place, row) in places.zip(named) {
            let key = usize::try_from(row.request.key).ok();
            if let Some(last) = key.and_then(|key| last.get_mut(key)) {
                *last = place;
            }
        }
        let unnamed = last.iter().filter(|&&place| place == 0).count() as u64;
        let mut order: Vec<usize> = Vec::new();
        order.try_reserve_exact(load.len()).map_err(short)?;
        order.extend(0..load.len());
        order.sort_unstable_by_key(|&key| (last[key], key));
        let mut rows: Vec<Row> = Vec::new();
        rows.try_reserve_exact(load.len()).map_err(short)?;
        rows.extend(order.iter().map(|&key| load[key]));
        Ok((rows, unnamed))
    }

    /// `populated` returns the record's `full.population` of a run under the planned turn: the population, the evictions of its load, each phase's unmeant misses, and what `fills-back` laid. The order held where the keys that no later row names are more than the objects that the phases behind it evicted.
    fn populated(&self) -> Option<serde_json::Value> {
        self.turn?;
        let unmeant: serde_json::Map<String, serde_json::Value> = (self.unmeant.iter())
            .map(|&(phase, misses)| (phase.to_owned(), misses.into()))
            .collect();
        let laid = self.laid.map(|laid| {
            serde_json::json!({
                "order": LAID_ORDER,
                "keys_no_later_row_names": laid.unnamed,
                "evicted_behind": laid.evicted,
                "holds": laid.holds(),
            })
        });
        Some(serde_json::json!({
            "objects": self.plan.population,
            "load_evicted": self.load_evicted,
            "unmeant_misses": unmeant,
            "fills_back": laid,
        }))
    }

    fn refilled<'a, R: CellRig<'a> + Opening>(&mut self, rig: &mut R) -> Result<(), Cut> {
        let (tape, plan) = (self.tape, self.plan);
        let begin_us = self.now()?;
        after(begin_us, plan.refill_cap_s)?;
        let storages = Storages::default();
        let refill = Some(("refill", begin_us));
        let (tenure, command_us) = self.open(rig, &storages, refill, None)?;
        let tenure = (self.journals).begun(rig, tenure, (plan, &mut self.clock), None)?;
        let (tenure, cap) = live(rig, tenure, after(command_us, plan.refill_cap_s))?;
        let span = Span {
            cap_us: Some(cap),
            ..Span::of("refill")
        };
        let tenure = self.timed(rig, tenure, (tape.load(), Mode::Closed), span)?;
        let tenure = (self.journals).drained(rig, tenure, (plan, &mut self.clock))?;
        self.journals.open = None;
        stop(rig, tenure)?;
        self.now().map(|_| ())
    }

    fn over<'a, R: CellRig<'a> + Opening>(
        &mut self,
        rig: &mut R,
        stretch: Stretch,
    ) -> Result<(), Cut> {
        match stretch {
            Stretch::Zero => self.zeroed(rig),
            Stretch::Serve => self.served(rig),
            Stretch::Refill => self.refilled(rig),
        }
    }

    fn readers(&self, opens: usize) -> Result<(), Cut> {
        self.clocks.map_or(Ok(()), |clocks| clocks.draw(opens))
    }

    pub(super) fn stretch<'a, R: Budgeted<'a> + Opening>(
        &mut self,
        rig: &mut R,
        stretch: Stretch,
    ) -> Result<(), Cut> {
        let plan = self.plan;
        match self.member {
            Some(_) => {
                let within = self
                    .within
                    .ok_or_else(|| Cut::new("composition: unfitted"))?;
                let mut composed = Composed::over(rig, &plan.shape, within).clocked(self.clocks);
                composed.turn = self.turn;
                match self.clocks {
                    Some(clocks) => self.over(&mut Clocked::over(&mut composed, clocks), stretch),
                    None => self.over(&mut composed, stretch),
                }
            }
            None => match self.clocks {
                Some(clocks) => self.over(&mut Clocked::over(rig, clocks), stretch),
                None => self.over(rig, stretch),
            },
        }
    }
}

fn ordered<'a, B: Bench<'a>, C: FnMut() -> Option<u64>>(
    bench: &mut B,
    run: &mut Runner<'_, C>,
) -> Result<(), Cut> {
    run.fitted()?;
    let admitted = bench.admits(&run.dir)?;
    (run.dir, run.held) = match bench.held() {
        Some(held) => (held, true),
        None => (admitted, false),
    };
    bench.over(run, Stretch::Zero)?;
    bench.draw(SERVE_OPENS)?;
    run.readers(match run.end {
        End::Refill => SERVE_OPENS,
        End::Saturation => 1,
    })?;
    bench.over(run, Stretch::Serve)?;
    if run.end == End::Saturation {
        return Ok(());
    }
    bench.over(run, Stretch::Zero)?;
    bench.draw(REFILL_OPENS)?;
    run.readers(REFILL_OPENS)?;
    bench.over(run, Stretch::Refill)
}

#[cfg(test)]
pub(super) fn five_phases<'a, B: Bench<'a>>(
    bench: &mut B,
    dir: &Path,
    given: &Given<'_>,
    clock: impl FnMut() -> Option<u64>,
) -> Ran {
    gated(bench, dir, given, clock, None)
}

/// When `step` is `Some`, `gated` calls [`Step::end`] even if the run produced a cut. An end error becomes the cut or follows the run's existing cut.
pub(super) fn gated<'a, B: Bench<'a>>(
    bench: &mut B,
    dir: &Path,
    given: &Given<'_>,
    clock: impl FnMut() -> Option<u64>,
    step: Option<&mut Step>,
) -> Ran {
    let Given {
        plan,
        tape,
        turn,
        member,
        fills,
        end,
        pool,
        clocks,
    } = *given;
    let slots = NonZeroUsize::new(plan.shape.concurrency as usize);
    let mut runner = Runner {
        dir: dir.to_owned(),
        held: false,
        plan,
        tape,
        turn,
        member,
        within: None,
        slots: slots.unwrap_or(NonZeroUsize::MIN),
        apart: (plan.shape.values().gets)
            .and_then(|gets| NonZeroUsize::new(gets as usize))
            .zip(NonZeroUsize::new(plan.shape.filling() as usize))
            .map(|(gets, fills)| [gets, fills]),
        clock: forward(clock),
        samples: Samples::bounded(plan.samples_limit),
        lines: None,
        opens: Vec::new(),
        peaks: Vec::new(),
        drained: Vec::new(),
        written: Vec::new(),
        busy: Vec::new(),
        fills,
        end,
        pool,
        step,
        fresh: past(plan, tape),
        settings: None,
        commands: Vec::new(),
        missed: Vec::new(),
        clocks,
        kept: Kept::default(),
        journals: Journals::default(),
        laid: None,
        laying: false,
        load_evicted: None,
        unmeant: Vec::new(),
    };
    let cut = match slots {
        None => Some(Cut::new("concurrency")),
        Some(_) => (runner.samples.header(tape.header(), &plan.run))
            .and_then(|()| ordered(bench, &mut runner))
            .err(),
    };
    let ended = runner.step.as_deref_mut().map_or(Ok(()), Step::end);
    let cut = match cut {
        Some(cut) => Some(cut.behind(ended)),
        None => ended.err(),
    };
    let population = runner.populated();
    Ran {
        cell: phases::Ran {
            samples: runner.samples,
            opens: runner.opens,
            peaks: runner.peaks,
            drained: runner.drained,
            written: runner.written,
            restart_wait_us: None,
            busy: runner.busy,
            concurrency: plan.shape.concurrency,
            fills: plan.shape.filling(),
            journal: runner.journals.stated,
            cut,
        },
        composed: runner.lines.map(Lines::into_text),
        settings: runner.settings,
        commands: runner.commands,
        missed: runner.missed,
        population,
    }
}
