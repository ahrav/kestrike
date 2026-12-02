//! The five phases of a measured run (load, steady, saturation, restart, refill) through the one timed loop.

use std::num::NonZeroUsize;
use std::path::Path;

use super::ops::{Local, STAGED_LIMIT};
use super::owner::{
    Attach, CellRig, Cut, OpenRecord, Shape, Storages, Tenure, clean_stop, open, stop, zero,
};
use super::samples::{Samples, unwritten};
use super::tape::Tape;
use super::timed::{Bounds, Ends, Mode, Row, forward, run};

const SECOND_US: u64 = 1_000_000;

#[derive(Debug, Clone, PartialEq, Eq)]
pub(crate) struct Plan {
    pub(crate) shape: Shape,
    pub(crate) run: String,
    pub(crate) population: u64,
    pub(crate) rate: u64,
    pub(crate) steady_s: u64,
    pub(crate) saturation_s: u64,
    pub(crate) restart_span_s: u64,
    pub(crate) refill_cap_s: u64,
    pub(crate) limit_us: u64,
    pub(crate) samples_limit: u64,
}

/// A `cut` of `None` means no step ended the run early; a row in `samples` can still read `refused` or `error`.
pub(crate) struct Ran {
    pub(crate) samples: Samples,
    pub(crate) opens: Vec<OpenRecord>,
    pub(crate) cut: Option<Cut>,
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

struct Runner<'r, 'a, R: CellRig<'a>, C: FnMut() -> Option<u64>> {
    rig: &'r mut R,
    dir: &'r Path,
    plan: &'r Plan,
    tape: &'r Tape,
    slots: NonZeroUsize,
    clock: C,
    samples: Samples,
    opens: Vec<OpenRecord>,
    marker: std::marker::PhantomData<&'a ()>,
}

fn reading(clock: &mut impl FnMut() -> Option<u64>, limit_us: u64) -> Result<u64, Cut> {
    match clock() {
        None => Err(Cut::new("clock")),
        Some(at) if at >= limit_us => Err(Cut::new("limit")),
        Some(at) => Ok(at),
    }
}

struct Gate<'g, C> {
    clock: &'g mut C,
    limit_us: u64,
    samples: &'g mut Samples,
    commanded: Option<(&'static str, u64)>,
    command: Option<Result<u64, Cut>>,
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
}

fn admitting<'c>(
    clock: &'c mut impl FnMut() -> Option<u64>,
    limit_us: u64,
) -> impl FnMut() -> Result<(), Cut> + 'c {
    move || reading(clock, limit_us).map(|_| ())
}

impl<'a, R: CellRig<'a>, C: FnMut() -> Option<u64>> Runner<'_, 'a, R, C> {
    fn now(&mut self) -> Result<u64, Cut> {
        reading(&mut self.clock, self.plan.limit_us)
    }

    fn halt(&mut self, tenure: Tenure<'_, 'a, R::Disk>, cut: Cut) -> Cut {
        cut.behind(stop(self.rig, tenure))
    }

    fn live<'s, T>(
        &mut self,
        tenure: Tenure<'s, 'a, R::Disk>,
        read: Result<T, Cut>,
    ) -> Result<(Tenure<'s, 'a, R::Disk>, T), Cut> {
        match read {
            Ok(read) => Ok((tenure, read)),
            Err(cut) => Err(self.halt(tenure, cut)),
        }
    }

    fn open<'s>(
        &mut self,
        storages: &'s Storages,
        commanded: Option<(&'static str, u64)>,
    ) -> Result<(Tenure<'s, 'a, R::Disk>, u64), Cut> {
        let mut gate = Gate {
            clock: &mut self.clock,
            limit_us: self.plan.limit_us,
            samples: &mut self.samples,
            commanded,
            command: None,
        };
        let (shape, dir) = (&self.plan.shape, self.dir);
        let (record, tenure) = open(self.rig, dir, shape, storages, &mut gate);
        let command = gate.command;
        let refused = match &record.reason {
            Some(reason) => format!("open refused {} {reason}", record.reason_code),
            None => format!("open {} {}", record.open.word(), record.reason_code),
        };
        let cut = record.cut.clone();
        let unproven = record.unproven;
        let stopped = (record.stop.as_deref()).map_or(Ok(()), |stop| Err(Cut::new(stop)));
        self.opens.push(record);
        match (tenure, command) {
            (Some(tenure), Some(Ok(command_us))) => Ok((tenure, command_us)),
            (Some(tenure), Some(Err(cut))) => Err(self.halt(tenure, cut)),
            (Some(tenure), None) => Err(self.halt(tenure, Cut::new("open: no attach reading"))),
            (None, command) => {
                let observed = command.and_then(|read| read.err());
                let mut cut = cut.or(observed).unwrap_or_else(|| Cut::new(refused));
                cut.unproven |= unproven;
                Err(cut.behind(stopped))
            }
        }
    }

    fn begin<'s>(
        &mut self,
        tenure: Tenure<'s, 'a, R::Disk>,
        phase: &'static str,
    ) -> Result<(Tenure<'s, 'a, R::Disk>, u64), Cut> {
        let begun = self.now().and_then(|begin_us| {
            self.samples.begin(phase, begin_us, None)?;
            Ok(begin_us)
        });
        self.live(tenure, begun)
    }

    fn timed<'s>(
        &mut self,
        mut tenure: Tenure<'s, 'a, R::Disk>,
        rows: &[Row],
        mode: Mode,
        span: Span,
    ) -> Result<Tenure<'s, 'a, R::Disk>, Cut> {
        let shape = &self.plan.shape;
        let seed = self.tape.header().seed;
        let Some(mut ops) = Local::new(self.rig, &mut tenure, seed, &shape.classes) else {
            return Err(self.halt(tenure, Cut::new("reader")));
        };
        let limit_us = self.plan.limit_us;
        let (cut_us, cut) = match span.cap_us {
            Some(cap_us) if cap_us < limit_us => (cap_us, "refill-cap"),
            _ => (limit_us, "limit"),
        };
        let bounds = Bounds {
            concurrency: self.slots,
            cut_us,
            cut,
            phase: span.phase,
            filling: span.filling,
            ends: Ends::AtPoll,
        };
        let samples = &mut self.samples;
        let ran = run(
            &mut ops,
            &mut self.clock,
            (rows, &shape.classes),
            mode,
            bounds,
            &mut |sample| samples.take(sample),
        );
        drop(ops);
        let ended = match ran {
            Ok(end_us) => samples.end(end_us),
            Err(cut) => Err(unwritten(cut, samples.rows())),
        };
        self.live(tenure, ended).map(|(tenure, ())| tenure)
    }

    fn fits(&self) -> bool {
        let (tape, plan) = (self.tape, self.plan);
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
        let keyed = open.iter().all(|row| {
            if row.request.key < plan.population {
                return loaded(row);
            }
            let next = plan.population.checked_add(misses) == Some(row.request.key);
            misses += 1;
            next
        });
        plan.population > 0
            && tape.rate() == plan.rate
            && plan.rate.checked_mul(spans) == Some(open.len() as u64)
            && load.len() as u64 == plan.population
            && classed
            && keyed
            && saturation.iter().all(loaded)
    }

    fn all(&mut self) -> Result<(), Cut> {
        let after = |from: u64, seconds: u64| {
            (seconds.checked_mul(SECOND_US))
                .and_then(|span| from.checked_add(span))
                .ok_or_else(|| Cut::new("a span past the clock"))
        };
        let (tape, plan) = (self.tape, self.plan);
        let largest = plan.shape.classes.iter().map(|class| class.staged()).max();
        let (slots, largest) = (self.slots.get(), largest.unwrap_or(0));
        if slots.saturating_mul(largest) > STAGED_LIMIT {
            return Err(Cut::new(format!(
                "staged: {slots} fills of {largest} bytes pass {STAGED_LIMIT}"
            )));
        }
        if let Some(class) = plan.shape.classes.iter().position(|class| class.body == 0) {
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
        if !self.fits() {
            return Err(Cut::new("tape"));
        }
        (plan.shape.prefix()).map_err(|refused| Cut::new(format!("shape {refused}")))?;
        let steady = (plan.rate * plan.steady_s) as usize;
        let whole = Span {
            filling: true,
            ..Span::of("load")
        };
        self.now()?;
        zero(
            self.rig,
            self.dir,
            &plan.shape,
            &mut admitting(&mut self.clock, plan.limit_us),
        )?;
        self.now()?;
        let storages = Storages::default();
        let (tenure, _) = self.open(&storages, None)?;
        let (tenure, _) = self.begin(tenure, "load")?;
        let tenure = self.timed(tenure, tape.load(), Mode::Closed, whole)?;

        let (tenure, begin_us) = self.begin(tenure, "steady")?;
        let rows = &tape.open()[..steady];
        let open = Mode::Open {
            begin_us,
            until_us: None,
        };
        let tenure = self.timed(tenure, rows, open, Span::of("steady"))?;

        let (tenure, begin_us) = self.begin(tenure, "saturation")?;
        let (tenure, until_us) = self.live(tenure, after(begin_us, plan.saturation_s))?;
        let cycle = Mode::Cycle { until_us };
        let tenure = self.timed(tenure, tape.saturation(), cycle, Span::of("saturation"))?;
        clean_stop(
            self.rig,
            tenure,
            &mut admitting(&mut self.clock, plan.limit_us),
        )?;
        drop(storages);

        let begin_us = self.now()?;
        after(begin_us, plan.restart_span_s)?;
        let storages = Storages::default();
        let restart = Some(("restart", begin_us));
        let (tenure, command_us) = self.open(&storages, restart)?;
        let (tenure, until) = self.live(tenure, after(command_us, plan.restart_span_s))?;
        let replay = Mode::Open {
            begin_us: command_us,
            until_us: Some(until),
        };
        let tenure = self.timed(tenure, tape.open(), replay, Span::of("restart"))?;
        stop(self.rig, tenure)?;
        drop(storages);

        self.now()?;
        zero(
            self.rig,
            self.dir,
            &plan.shape,
            &mut admitting(&mut self.clock, plan.limit_us),
        )?;
        let begin_us = self.now()?;
        after(begin_us, plan.refill_cap_s)?;
        let storages = Storages::default();
        let refill = Some(("refill", begin_us));
        let (tenure, command_us) = self.open(&storages, refill)?;
        let (tenure, cap) = self.live(tenure, after(command_us, plan.refill_cap_s))?;
        let span = Span {
            cap_us: Some(cap),
            ..Span::of("refill")
        };
        let tenure = self.timed(tenure, tape.load(), Mode::Closed, span)?;
        stop(self.rig, tenure)?;
        self.now().map(|_| ())
    }
}

/// `five_phases` checks `tape` against `plan`, then runs load, steady, saturation, restart and refill in order. `Ran.cut` names the step that ended the run early, and `Ran.opens` holds every open record in order, refusals included.
pub(crate) fn five_phases<'a, R: CellRig<'a>>(
    rig: &mut R,
    dir: &Path,
    plan: &Plan,
    tape: &Tape,
    clock: impl FnMut() -> Option<u64>,
) -> Ran {
    let samples = Samples::bounded(plan.samples_limit);
    let opens = Vec::new();
    let Some(slots) = NonZeroUsize::new(plan.shape.concurrency as usize) else {
        return Ran {
            samples,
            opens,
            cut: Some(Cut::new("concurrency")),
        };
    };
    let mut runner = Runner {
        rig,
        dir,
        plan,
        tape,
        slots,
        clock: forward(clock),
        samples,
        opens,
        marker: std::marker::PhantomData,
    };
    let cut = (runner.samples.header(tape.header(), &plan.run))
        .and_then(|()| runner.all())
        .err();
    Ran {
        samples: runner.samples,
        opens: runner.opens,
        cut,
    }
}
