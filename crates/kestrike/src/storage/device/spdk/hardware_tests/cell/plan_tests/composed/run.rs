use std::cell::RefCell;
use std::num::NonZeroUsize;
use std::path::{Path, PathBuf};

use super::cell::ops::{Drained, Local, Op, Request, STAGED_LIMIT, Written, overstaged};
use super::cell::owner::{
    Attach, CellRig, Cut, OpenRecord, Storages, Tenure, Turn, clean_stop, open, stop,
    warm_reads_peak, zero, zero_held,
};
use super::cell::phases::{self, Busy, Plan, REFILL_OPENS, SERVE_OPENS, Stretch, spent};
use super::cell::samples::{Samples, unwritten};
#[cfg(test)]
use super::cell::sim::Sim;
use super::cell::timed::{Bounds, Ends, Mode, Row, Sample, Turns, counted, forward};
use super::file::{Figures, Lines, Phased};
use super::full_run::{Kind, Phase, Seconds, asked, domain_line, volume_line, volume_read, wanted};
use super::input::Member;
use super::ops::{Counted, Ended, Tally, Word, taken};
use super::plan::watermarked;
use super::rig::{Budgeted, Composed, Opening};
use super::tape::Taped;
use crate::storage::Storage;
use crate::storage::seeded::SplitMix64;
use crate::storage::test_platform::TestPlatform;

const SECOND_US: u64 = 1_000_000;
const UNOBSERVED: &str = "open: no attach reading";

pub(super) struct Given<'g> {
    pub(super) plan: &'g Plan,
    pub(super) tape: &'g Taped,
    pub(super) member: Option<Member>,
}

pub(super) struct Ran {
    pub(super) cell: phases::Ran,
    pub(super) composed: Option<String>,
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

#[cfg(test)]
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
    member: Option<Member>,
    within: Option<Member>,
    slots: NonZeroUsize,
    clock: C,
    samples: Samples,
    lines: Option<Lines>,
    opens: Vec<OpenRecord>,
    peaks: Vec<Option<u32>>,
    drained: Vec<(&'static str, Drained)>,
    written: Vec<(&'static str, Written)>,
    busy: Vec<(&'static str, Busy)>,
    /// The keys whose fills the phases of a full volume had acknowledged, in that order.
    newest: Vec<u64>,
    /// The keys that those phases read: the newest half at the first of them that reads.
    hot: Vec<u64>,
    /// The next key that no phase has filled.
    fresh: u64,
}

#[derive(Clone, Copy)]
struct Span {
    phase: &'static str,
    cap_us: Option<u64>,
    filling: bool,
}

impl Span {
    fn of(phase: &'static str) -> Self {
        Self {
            phase,
            cap_us: None,
            filling: false,
        }
    }
}

struct Looped {
    ran: Result<(u64, Turns), Cut>,
    cpu: [Option<u64>; 2],
    drained: Drained,
    written: Written,
    counts: Option<(Tally, u64)>,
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
    fn now(&mut self) -> Result<u64, Cut> {
        reading(&mut self.clock, self.plan.limit_us)
    }

    fn open<'s, 'a, R: CellRig<'a> + Opening>(
        &mut self,
        rig: &mut R,
        storages: &'s Storages,
        commanded: Option<(&'static str, u64)>,
        warm_s: Option<u64>,
    ) -> Result<(Tenure<'s, 'a, R::Disk>, u64), Cut> {
        rig.opening(warm_s.is_some());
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
        bounds: Bounds,
    ) -> Looped {
        let classes = self.plan.shape.classes.as_slice();
        let clock = RefCell::new(&mut self.clock);
        let mut turn_clock = || {
            let mut held = clock.borrow_mut();
            (*held)()
        };
        let samples = &mut self.samples;
        let Some(lines) = self.lines.as_mut() else {
            let tape = (rows, classes);
            let mut take = |sample: Sample| samples.take(sample);
            let ahead = processor();
            let ran = counted(&mut local, &mut turn_clock, tape, mode, bounds, &mut take);
            return Looped {
                ran,
                cpu: spent(ahead, processor()),
                drained: local.drained(),
                written: local.written(),
                counts: None,
            };
        };
        let ended = Ended::default();
        let mut call_clock = || {
            let mut held = clock.borrow_mut();
            (*held)()
        };
        let (of, retry) = ((storage, classes, bounds.cut_us), bounds.filling);
        let Some(mut ops) = Counted::over(local, of, &mut call_clock, &ended, retry) else {
            return Looped {
                ran: Err(Cut::new("reader")),
                cpu: [None; 2],
                drained: Drained::default(),
                written: Written::default(),
                counts: None,
            };
        };
        let mut take = |sample: Sample| match taken(&ended, sample.op, sample.key) {
            Some(Word::Get | Word::Fill) => samples.take(sample),
            Some(word) => lines.row(word, &sample),
            None => Err(Cut::new("composed: a sample of no operation handed on")),
        };
        let tape = (rows, classes);
        let ahead = processor();
        let ran = counted(&mut ops, &mut turn_clock, tape, mode, bounds, &mut take);
        Looped {
            ran: match ops.unread() {
                true => Err(Cut::new("clock")),
                false => ran,
            },
            cpu: spent(ahead, processor()),
            drained: ops.ops.drained(),
            written: ops.ops.written(),
            counts: Some((ops.tally.clone(), ops.evicted())),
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
            concurrency: self.slots,
            cut_us,
            cut,
            phase: span.phase,
            filling: span.filling,
            ends: Ends::AtPoll,
        };
        let seed = tape.header().seed;
        let Some(local) = Local::new(rig, &mut tenure, seed, &plan.shape.classes) else {
            return Err(halt(rig, tenure, Cut::new("reader")));
        };
        let looped = self.looped(local, storage, (rows, mode), bounds);
        let Looped {
            ran,
            cpu: [cpu_ns, owner_cpu_ns],
            drained,
            written,
            counts,
        } = looped;
        self.drained.push((span.phase, drained));
        self.written.push((span.phase, written));
        let samples = &mut self.samples;
        let mut elapsed_us = None;
        let ended = match ran {
            Ok((end_us, turns)) => {
                let closed = match span.phase {
                    "saturation" => samples.end_compared(end_us, &|key| compared(tape, plan, key)),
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
            Err(cut) => Err(unwritten(cut, samples.rows())),
        };
        let ended = match (&mut self.lines, counts) {
            (Some(lines), Some((tally, evicted))) => {
                let phased = Phased {
                    phase: span.phase,
                    open,
                    tally,
                    evicted,
                    elapsed_us,
                };
                let lined = lines.phase(&phased);
                ended.and(lined)
            }
            _ => ended,
        };
        live(rig, tenure, ended).map(|(tenure, ())| tenure)
    }
}

impl<C: FnMut() -> Option<u64>> Runner<'_, C> {
    /// One phase of a full volume. A refused fill starts again behind the next maintenance call, as a fill of the load does, and its latency spans every attempt.
    fn phase<'s, 'a, R: CellRig<'a>>(
        &mut self,
        rig: &mut R,
        mut tenure: Tenure<'s, 'a, R::Disk>,
        phase: Phase,
    ) -> Result<Tenure<'s, 'a, R::Disk>, Cut> {
        /// More requests a second than an `st1` volume serves, so no phase names a new key twice.
        const FILLS: u64 = 20_000;
        const GETS: u64 = 5_000;
        /// How long behind its end a phase waits for the fills that stand.
        const GRACE_S: u64 = 30;
        let (plan, tape) = (self.plan, self.tape);
        let (classes, load) = (plan.shape.classes.as_slice(), tape.load());
        let row = |op: Op, key: u64| Row {
            offset_us: None,
            request: Request {
                op,
                key,
                version: 1,
                class: load[(key % load.len() as u64) as usize].request.class,
            },
        };
        if matches!(phase.kind, Kind::Hits | Kind::Mixed) && self.hot.is_empty() {
            let held = self.newest.len();
            let half = held.min(load.len()) / 2;
            self.hot = self.newest[held - half..].to_vec();
        }
        let (hot, fresh) = (self.hot.as_slice(), self.fresh);
        let mut draw = SplitMix64::new(tape.header().seed ^ fresh);
        let mut get = || row(Op::Get, hot[draw.below(hot.len() as u64) as usize]);
        let rows: Vec<Row> = match phase.kind {
            Kind::Load => load.to_vec(),
            Kind::Fills => (0..phase.seconds * FILLS)
                .map(|at| row(Op::Fill, fresh + at))
                .collect(),
            Kind::Hits => (0..phase.seconds * GETS).map(|_| get()).collect(),
            Kind::Mixed => (0..phase.seconds * GETS)
                .map(|at| match at % 20 {
                    0 => row(Op::Fill, fresh + at / 20),
                    _ => get(),
                })
                .collect(),
        };
        let storage = tenure.volume().storage();
        let bounds = Bounds {
            concurrency: self.slots,
            cut_us: plan.limit_us,
            cut: "limit",
            phase: phase.name,
            filling: false,
            ends: Ends::AtPoll,
        };
        let Some(local) = Local::new(rig, &mut tenure, tape.header().seed, classes) else {
            return Err(halt(rig, tenure, Cut::new("reader")));
        };
        let clock = RefCell::new(&mut self.clock);
        let mut turn_clock = || (*clock.borrow_mut())();
        let mut call_clock = || (*clock.borrow_mut())();
        let ended = Ended::default();
        let of = (storage, classes, bounds.cut_us);
        let Some(mut ops) = Counted::over(local, of, &mut call_clock, &ended, true) else {
            return Err(halt(rig, tenure, Cut::new("reader")));
        };
        eprintln!("BEGIN phase={} {}", phase.name, domain_line(storage));
        let ahead = volume_read(&mut ops);
        let began = reading(&mut turn_clock, plan.limit_us)
            .and_then(|begin_us| Ok((begin_us, after(begin_us, phase.seconds)?)));
        let ran = began.and_then(|(begin_us, until_us)| {
            let mode = match phase.kind {
                Kind::Load => Mode::Closed,
                _ => Mode::Cycle { until_us },
            };
            let mut seconds = Seconds::new(phase.name, storage, begin_us, ahead, &mut self.newest);
            let mut take = |sample: Sample| {
                ended.borrow_mut().pop();
                seconds.take(&sample)
            };
            let bounds = match phase.kind {
                Kind::Load => bounds,
                _ => Bounds {
                    cut_us: bounds.cut_us.min(after(until_us, GRACE_S)?),
                    cut: "a phase's fills did not end",
                    ..bounds
                },
            };
            let from = processor();
            let of = (rows.as_slice(), classes);
            let ran = counted(&mut ops, &mut turn_clock, of, mode, bounds, &mut take);
            let [cpu_ns, owner_cpu_ns] = spent(from, processor());
            self.fresh = self.fresh.max(seconds.fresh);
            let end_us = ran.as_ref().map_or(until_us, |(end_us, _)| *end_us);
            eprintln!("{}", seconds.ended(end_us));
            eprintln!(
                "OWNER phase={} cpu_ns={} owner_cpu_ns={} maintain_most_us={} {:?}",
                phase.name,
                cpu_ns.unwrap_or(0),
                owner_cpu_ns.unwrap_or(0),
                ops.longest_us,
                ran.as_ref().ok().map(|(_, turns)| *turns),
            );
            ran.map(drop)
        });
        let behind = match ran.is_ok() {
            true => volume_read(&mut ops),
            false => None,
        };
        let written = ops.ops.written();
        eprintln!(
            "VOLUME phase={} commands={} members={} {}",
            phase.name,
            written.commands,
            written.members,
            volume_line(ahead.as_ref(), behind.as_ref())
        );
        eprintln!("TALLY phase={} {:?}", phase.name, ops.tally);
        drop(ops);
        live(rig, tenure, ran).map(|(tenure, ())| tenure)
    }

    /// The stretches of phases that `O9F_PHASES` asks for: a cold open ahead of the first, a clean stop and a warm open ahead of each other one.
    fn full<'a, R: CellRig<'a> + Opening>(
        &mut self,
        rig: &mut R,
        stretches: &[Vec<Phase>],
    ) -> Result<(), Cut> {
        let last = stretches.len().saturating_sub(1);
        for (at, phases) in stretches.iter().enumerate() {
            let from = self.now()?;
            let storages = Storages::default();
            let warm_s = (at > 0).then_some(self.plan.restart_span_s);
            let (tenure, _) = self.open(rig, &storages, None, warm_s)?;
            let opened = self.now();
            let (mut tenure, opened) = live(rig, tenure, opened)?;
            let word = self.opens.last().map_or("none", |open| open.open.word());
            eprintln!("OPENED at={at} open={word} us={}", opened - from);
            if at > 0 {
                // A warm open requires the suffix log, which this measure never opens, so each fill behind it would end refused with `History`. A new log puts the tenure where the cold one stood: its fills and evictions are recorded nowhere.
                let storage = tenure.volume().storage();
                let renewed =
                    (0..1000).any(|_| storage.with_suffix(|log| *log = Default::default()).is_ok());
                eprintln!("SUFFIX at={at} renewed={renewed}");
            }
            for &phase in phases {
                tenure = self.phase(rig, tenure, phase)?;
            }
            let from = self.now();
            let (tenure, from) = live(rig, tenure, from)?;
            match at == last {
                true => stop(rig, tenure)?,
                false => {
                    let mut admit = admitting(&mut self.clock, self.plan.limit_us);
                    clean_stop(rig, tenure, &mut admit).map(drop)?;
                }
            }
            eprintln!("STOPPED at={at} us={}", self.now()? - from);
        }
        Ok(())
    }

    fn fitted(&mut self) -> Result<(), Cut> {
        let (plan, tape) = (self.plan, self.tape);
        let slots = self.slots.get();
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
            let planned = watermarked(&plan.shape, false, member.retired_units).map_err(shaped)?;
            let figures = Figures {
                retired_units: member.retired_units,
                reserve_units: planned.config.volume().reserve_units,
                low_units: planned.low_units[1],
                attach_budget: member.attach_budget,
            };
            self.lines = Some(Lines::begun(tape.header(), &plan.run, &figures));
        }
        Ok(())
    }

    fn zeroed<'a, R: CellRig<'a>>(&mut self, rig: &mut R) -> Result<(), Cut> {
        self.now()?;
        let plan = self.plan;
        let mut admit = admitting(&mut self.clock, plan.limit_us);
        match self.held {
            true => zero_held(rig, &self.dir, &plan.shape, &mut admit),
            false => zero(rig, &self.dir, &plan.shape, &mut admit),
        }
    }

    fn served<'a, R: CellRig<'a> + Opening>(&mut self, rig: &mut R) -> Result<(), Cut> {
        if wanted() {
            return self.full(rig, &asked()?);
        }
        let (tape, plan) = (self.tape, self.plan);
        let steady = (plan.rate * plan.steady_s) as usize;
        let whole = Span {
            filling: true,
            ..Span::of("load")
        };
        self.now()?;
        let storages = Storages::default();
        let (tenure, _) = self.open(rig, &storages, None, None)?;
        let (tenure, _) = self.begin(rig, tenure, "load")?;
        let tenure = self.timed(rig, tenure, (tape.load(), Mode::Closed), whole)?;

        let (tenure, begin_us) = self.begin(rig, tenure, "steady")?;
        let rows = &tape.open()[..steady];
        let open = Mode::Open {
            begin_us,
            until_us: None,
        };
        let tenure = self.timed(rig, tenure, (rows, open), Span::of("steady"))?;

        let (tenure, begin_us) = self.begin(rig, tenure, "saturation")?;
        let (tenure, until_us) = live(rig, tenure, after(begin_us, plan.saturation_s))?;
        let cycle = Mode::Cycle { until_us };
        let rows = (tape.saturation(), cycle);
        let tenure = self.timed(rig, tenure, rows, Span::of("saturation"))?;
        clean_stop(rig, tenure, &mut admitting(&mut self.clock, plan.limit_us))?;
        drop(storages);

        let begin_us = self.now()?;
        after(begin_us, plan.restart_span_s)?;
        let storages = Storages::default();
        let restart = Some(("restart", begin_us));
        let span_s = Some(plan.restart_span_s);
        let (tenure, command_us) = self.open(rig, &storages, restart, span_s)?;
        let (tenure, until) = live(rig, tenure, after(command_us, plan.restart_span_s))?;
        let replay = Mode::Open {
            begin_us: command_us,
            until_us: Some(until),
        };
        let tenure = self.timed(rig, tenure, (tape.open(), replay), Span::of("restart"))?;
        stop(rig, tenure)
    }

    fn refilled<'a, R: CellRig<'a> + Opening>(&mut self, rig: &mut R) -> Result<(), Cut> {
        let (tape, plan) = (self.tape, self.plan);
        let begin_us = self.now()?;
        after(begin_us, plan.refill_cap_s)?;
        let storages = Storages::default();
        let refill = Some(("refill", begin_us));
        let (tenure, command_us) = self.open(rig, &storages, refill, None)?;
        let (tenure, cap) = live(rig, tenure, after(command_us, plan.refill_cap_s))?;
        let span = Span {
            cap_us: Some(cap),
            ..Span::of("refill")
        };
        let tenure = self.timed(rig, tenure, (tape.load(), Mode::Closed), span)?;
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
                self.over(&mut Composed::over(rig, &plan.shape, within), stretch)
            }
            None => self.over(rig, stretch),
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
    bench.over(run, Stretch::Serve)?;
    if wanted() {
        eprintln!("FULL ENDED");
        return Ok(());
    }
    bench.over(run, Stretch::Zero)?;
    bench.draw(REFILL_OPENS)?;
    bench.over(run, Stretch::Refill)
}

pub(super) fn five_phases<'a, B: Bench<'a>>(
    bench: &mut B,
    dir: &Path,
    given: &Given<'_>,
    clock: impl FnMut() -> Option<u64>,
) -> Ran {
    let Given { plan, tape, member } = *given;
    let slots = NonZeroUsize::new(plan.shape.concurrency as usize);
    let mut runner = Runner {
        dir: dir.to_owned(),
        held: false,
        plan,
        tape,
        member,
        within: None,
        slots: slots.unwrap_or(NonZeroUsize::MIN),
        clock: forward(clock),
        samples: Samples::bounded(plan.samples_limit),
        lines: None,
        opens: Vec::new(),
        peaks: Vec::new(),
        drained: Vec::new(),
        written: Vec::new(),
        busy: Vec::new(),
        newest: Vec::new(),
        hot: Vec::new(),
        fresh: plan.population,
    };
    let cut = match slots {
        None => Some(Cut::new("concurrency")),
        Some(_) => (runner.samples.header(tape.header(), &plan.run))
            .and_then(|()| ordered(bench, &mut runner))
            .err(),
    };
    Ran {
        cell: phases::Ran {
            samples: runner.samples,
            opens: runner.opens,
            peaks: runner.peaks,
            drained: runner.drained,
            written: runner.written,
            restart_wait_us: None,
            busy: runner.busy,
            cut,
        },
        composed: runner.lines.map(Lines::into_text),
    }
}
